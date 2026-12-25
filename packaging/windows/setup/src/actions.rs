//! The exported custom actions, as Windows Installer calls them: one
//! function per action, `UINT __stdcall Action(MSIHANDLE)`. Deferred
//! actions get their data in the property `CustomActionData`, which the
//! package sets just before each one (`tsubame.wxs`).
//!
//! Each action logs every step into the installation's log and returns
//! success: see the crate's documentation for why none fails the
//! installation.
//!
//! The actions that run elevated (`Impersonate="no"`: as the local system
//! account) touch only the installation directory, after checking that it
//! is `tsubame` in Program Files ([`installation_dir`]), the machine's
//! registry and firewall rules, and processes running from the installation
//! directory. What is in a user's profile or registry is done by an
//! impersonated action, as that user ([`RemoveOwnProfiles`]), or not at all.

use core::ptr::{null, null_mut};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Globalization::{
    GetUserDefaultUILanguage, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
};
use windows_sys::Win32::Security::Isolation::DeleteAppContainerProfile;
use windows_sys::Win32::Security::{
    GetTokenInformation, IsWellKnownSid, TOKEN_QUERY, TOKEN_USER, TokenUser, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    INSTALLMESSAGE_INFO, MSIHANDLE, MsiCloseHandle, MsiCreateRecord, MsiGetPropertyW,
    MsiProcessMessage, MsiRecordSetStringW, MsiSetPropertyW,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_MULTI_SZ,
    RRF_RT_REG_SZ, RegCloseKey, RegDeleteTreeW, RegEnumKeyExW, RegGetValueW, RegOpenCurrentUser,
    RegOpenKeyExW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcess, OpenProcessToken, OpenThreadToken,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};

use crate::files::{self, Moved};

/// A string as Windows wants it: UTF-16, NUL-terminated.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// The installation that runs an action.
struct Install(MSIHANDLE);

impl Install {
    /// A property; for deferred actions only `CustomActionData` (and a few
    /// others) can be read.
    fn property(&self, name: &str) -> String {
        let name = wide(name);
        let mut buffer = vec![0u16; 1024];
        loop {
            let mut length = buffer.len() as u32;
            // SAFETY: the name is NUL-terminated; the buffer is as long as
            // announced, in characters.
            let status =
                unsafe { MsiGetPropertyW(self.0, name.as_ptr(), buffer.as_mut_ptr(), &mut length) };
            if status == ERROR_MORE_DATA {
                buffer = vec![0u16; length as usize + 1];
                continue;
            }
            if status != ERROR_SUCCESS {
                return String::new();
            }
            return String::from_utf16_lossy(&buffer[..length as usize]);
        }
    }

    /// Sets a property; only immediate actions can.
    fn set_property(&self, name: &str, value: &str) {
        let (name_w, value_w) = (wide(name), wide(value));
        // SAFETY: both strings are NUL-terminated.
        let status = unsafe { MsiSetPropertyW(self.0, name_w.as_ptr(), value_w.as_ptr()) };
        if status != ERROR_SUCCESS {
            self.log(&format!("could not set {name} (error {status})"));
        }
    }

    /// The parts of `CustomActionData`, separated by `|`.
    fn data(&self) -> Vec<String> {
        self.property("CustomActionData")
            .split('|')
            .map(|part| part.trim().to_string())
            .collect()
    }

    /// A line in the installation's log.
    fn log(&self, message: &str) {
        // SAFETY: the record is created, filled with NUL-terminated
        // strings, used and closed here. Field 0 is the template; the
        // message goes into field 1 so that brackets in it are not
        // interpreted.
        unsafe {
            let record = MsiCreateRecord(1);
            if record == 0 {
                return;
            }
            let template = wide("tsubame setup: [1]");
            let text = wide(message);
            MsiRecordSetStringW(record, 0, template.as_ptr());
            MsiRecordSetStringW(record, 1, text.as_ptr());
            MsiProcessMessage(self.0, INSTALLMESSAGE_INFO, record);
            MsiCloseHandle(record);
        }
    }
}

/// Runs an action: catches a panic (it must not unwind into Windows
/// Installer) and always reports success.
fn run(handle: MSIHANDLE, name: &str, body: impl FnOnce(&Install)) -> u32 {
    let install = Install(handle);
    install.log(&format!("{name}: start"));
    if catch_unwind(AssertUnwindSafe(|| body(&install))).is_err() {
        install.log(&format!(
            "{name}: stopped by an internal error; the installation goes on"
        ));
    } else {
        install.log(&format!("{name}: done"));
    }
    ERROR_SUCCESS
}

fn log_moves(install: &Install, moved: &[Moved]) {
    for item in moved {
        match item {
            Moved::Done(from, to) => {
                install.log(&format!("renamed {} -> {}", from.display(), to.display()))
            }
            Moved::Failed(file, why) => {
                install.log(&format!("could not rename {}: {why}", file.display()))
            }
        }
    }
    if moved.is_empty() {
        install.log("nothing to rename");
    }
}

/// The installation directory given to an elevated action, if it is the
/// one the package fixes: `tsubame` in Program Files, as the machine's
/// registry records Program Files (`files::is_installation_dir`). The
/// package does not let it be changed (`InstallDir` is a private
/// property); this is the action's own check. For any other directory the
/// action logs why and does nothing.
fn installation_dir(install: &Install, given: Option<&String>) -> Option<PathBuf> {
    let given = given.map_or("", String::as_str);
    let program_files = Key::open(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion",
    )
    .and_then(|key| key.string("", "ProgramFilesDir"));
    match program_files {
        Some(base) if files::is_installation_dir(given, &base) => Some(PathBuf::from(given)),
        Some(base) => {
            install.log(&format!(
                "'{given}' is not {}\\{}: nothing done",
                base.trim_end_matches('\\'),
                files::DIR_NAME
            ));
            None
        }
        None => {
            install.log("Program Files is not in the machine's registry: nothing done");
            None
        }
    }
}

/// Deferred, elevated; before this version's files are removed (uninstalling,
/// or a newer version replacing it), and before they are written, for files
/// that are no package's (an installation by install.ps1). Data:
/// `<installation directory>|<stamp>`.
#[unsafe(no_mangle)]
pub extern "system" fn SetAsideFiles(handle: MSIHANDLE) -> u32 {
    run(handle, "SetAsideFiles", |install| {
        let data = install.data();
        let Some(dir) = installation_dir(install, data.first()) else {
            return;
        };
        let Some(stamp) = data.get(1) else {
            install.log("no stamp");
            return;
        };
        log_moves(install, &files::set_aside(&dir, stamp));
    })
}

/// Rollback of [`SetAsideFiles`]: the same data.
#[unsafe(no_mangle)]
pub extern "system" fn PutBackFiles(handle: MSIHANDLE) -> u32 {
    run(handle, "PutBackFiles", |install| {
        let data = install.data();
        let Some(dir) = installation_dir(install, data.first()) else {
            return;
        };
        let Some(stamp) = data.get(1) else {
            install.log("no stamp");
            return;
        };
        log_moves(install, &files::put_back(&dir, stamp));
    })
}

/// Deferred, elevated: ends the engine hosts, inference programs and,
/// unless a newer version replaces an older one, settings windows that run
/// from the installation directory, whoever's they are. The text service
/// starts a new host when it next needs one. Data:
/// `<installation directory>|<product code>`: the code of the other version
/// when one replaces the other, else nothing.
#[unsafe(no_mangle)]
pub extern "system" fn StopPrograms(handle: MSIHANDLE) -> u32 {
    run(handle, "StopPrograms", |install| {
        let data = install.data();
        if let Some(dir) = installation_dir(install, data.first()) {
            let upgrade = data.get(1).is_some_and(|other| !other.is_empty());
            stop_programs(install, &dir, upgrade);
        }
    })
}

/// Commit, elevated, after the new files are in place (installing) or
/// the files are removed (uninstalling): deletes the files that were set
/// aside, or has Windows delete them when it next starts if a program
/// still holds them. Uninstalling, the same for everything still in the
/// installation directory, and the directory. Data:
/// `<installation directory>|install` or `...|uninstall`.
#[unsafe(no_mangle)]
pub extern "system" fn RemoveOldFiles(handle: MSIHANDLE) -> u32 {
    run(handle, "RemoveOldFiles", |install| {
        let data = install.data();
        let Some(dir) = installation_dir(install, data.first()) else {
            return;
        };
        let everything = data.get(1).is_some_and(|mode| mode == "uninstall");
        let (mut deleted, mut later) = (0, 0);
        for file in files::files_under(&dir) {
            let name = file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if !everything && !files::is_aside(name) {
                continue;
            }
            match files::delete(&file) {
                Ok(()) => deleted += 1,
                Err(_) => {
                    let path = wide_path(&file);
                    // SAFETY: the path is NUL-terminated; a null target
                    // with this flag means "delete at the next start".
                    let ok =
                        unsafe { MoveFileExW(path.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) }
                            != 0;
                    install.log(&format!(
                        "{} is in use: {}",
                        file.display(),
                        if ok {
                            "deleted when Windows next starts"
                        } else {
                            "could not be scheduled for deletion"
                        }
                    ));
                    later += 1;
                }
            }
        }
        if everything {
            for sub in files::dirs_under(&dir) {
                if std::fs::remove_dir(&sub).is_err() && sub.exists() {
                    let path = wide_path(&sub);
                    // SAFETY: as above; a directory is removed at the start
                    // if it is empty by then, after the files scheduled
                    // before it.
                    unsafe { MoveFileExW(path.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
                }
            }
        }
        install.log(&format!(
            "{deleted} file(s) deleted, {later} left for the next start of Windows"
        ));
    })
}

/// Deferred, elevated, installing or upgrading (not repairing) and
/// uninstalling: the firewall rules that older versions added (the
/// machine's firewall policy). Data: `uninstall` when the user uninstalls
/// (not when a newer version replaces this one), which also removes what
/// `regsvr32 /u` left of the text service's registration in the machine's
/// registry. Nothing in users' profiles: see [`RemoveOwnProfiles`].
#[unsafe(no_mangle)]
pub extern "system" fn RemoveLeftovers(handle: MSIHANDLE) -> u32 {
    run(handle, "RemoveLeftovers", |install| {
        remove_firewall_rules(install);
        if install
            .data()
            .first()
            .is_some_and(|mode| mode == "uninstall")
        {
            remove_registration(install);
        }
    })
}

/// Deferred, impersonated (as the user who installs or uninstalls),
/// installing or upgrading (not repairing) and uninstalling: the
/// AppContainer profiles of inference processes that this user's engine
/// hosts left behind. They are found by their names among the profiles
/// registered in the user's own registry and removed by Windows
/// (`DeleteAppContainerProfile`), as the user: nothing here can reach what
/// the user could not remove themselves. A profile whose engine host still
/// runs is left alone. Other users' profiles are not the installer's
/// (docs/installer.md, "What runs elevated"): a host replaces a left-over
/// profile when it gets the same process id.
#[unsafe(no_mangle)]
pub extern "system" fn RemoveOwnProfiles(handle: MSIHANDLE) -> u32 {
    run(handle, "RemoveOwnProfiles", remove_own_profiles)
}

/// What is left of the text service's registration after the DLL's own
/// `DllUnregisterServer` (which `UnregisterProfile`s it) has run: its class
/// and its key among the text services, in both registry views. The latter
/// can still be there after `regsvr32 /u`; `uninstall.ps1` removes the same
/// keys.
fn remove_registration(install: &Install) {
    let clsid = crate::CLSID;
    let mut removed = 0;
    for root in ["SOFTWARE", r"SOFTWARE\WOW6432Node"] {
        for parent in [r"Classes\CLSID", r"Microsoft\CTF\TIP"] {
            let path = format!("{root}\\{parent}");
            let Some(key) = Key::open(HKEY_LOCAL_MACHINE, &path) else {
                continue;
            };
            if key
                .subkeys()
                .iter()
                .any(|name| name.eq_ignore_ascii_case(clsid))
            {
                let gone = key.delete_tree(clsid);
                install.log(&format!(
                    "HKLM\\{path}\\{clsid}: {}",
                    if gone {
                        "removed"
                    } else {
                        "could not be removed"
                    }
                ));
                removed += usize::from(gone);
            }
        }
    }
    install.log(&format!(
        "{removed} key(s) of the registration left over removed"
    ));
}

/// Deferred, as the user who installs (impersonated), after the text
/// service is registered: adds tsubame to that user's keyboards.
#[unsafe(no_mangle)]
pub extern "system" fn EnableForUser(handle: MSIHANDLE) -> u32 {
    run(handle, "EnableForUser", |install| enable(install, true))
}

/// Deferred, as the user who uninstalls, before the text service is
/// unregistered: takes tsubame out of that user's keyboards.
#[unsafe(no_mangle)]
pub extern "system" fn DisableForUser(handle: MSIHANDLE) -> u32 {
    run(handle, "DisableForUser", |install| enable(install, false))
}

/// Immediate, in the pages' sequence only (as the user who runs the
/// installer, before the first page): sets `TsuJa` when the user's display
/// language is Japanese, which puts the pages in Japanese (`pages.wxs`).
/// See [`crate::japanese_pages`] for what counts, and why Windows
/// Installer's own search cannot do this. It only reads.
#[unsafe(no_mangle)]
pub extern "system" fn PickLanguage(handle: MSIHANDLE) -> u32 {
    run(handle, "PickLanguage", |install| {
        let choice = Key::current_user()
            .and_then(|user| user.strings(r"Control Panel\Desktop", "PreferredUILanguages"))
            .and_then(|names| names.into_iter().next());
        // SAFETY: no arguments; it only reads.
        let display = unsafe { GetUserDefaultUILanguage() };
        let japanese = crate::japanese_pages(choice.as_deref(), display);
        install.log(&format!(
            "the user's choice {}; Windows' display language {display:#06x} ({}): the pages in {}",
            choice.as_deref().unwrap_or("none"),
            preferred_languages(),
            if japanese { "Japanese" } else { "English" }
        ));
        if japanese {
            install.set_property("TsuJa", "1");
        }
    })
}

/// The user's display languages by name, in order, for the log.
fn preferred_languages() -> String {
    let mut count = 0u32;
    let mut length = 0u32;
    // SAFETY: a null buffer with a zero length asks for the length needed.
    let asked = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, null_mut(), &mut length)
    };
    if asked == 0 || length == 0 {
        return "unknown".to_string();
    }
    let mut buffer = vec![0u16; length as usize];
    // SAFETY: the buffer is as long as announced, in characters.
    let read = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            buffer.as_mut_ptr(),
            &mut length,
        )
    };
    if read == 0 {
        return "unknown".to_string();
    }
    let names: Vec<String> = buffer
        .split(|&unit| unit == 0)
        .filter(|name| !name.is_empty())
        .map(String::from_utf16_lossy)
        .collect();
    names.join(", ")
}

/// Whether this code runs as the local system account: an installation
/// pushed by management software, with no user to enable tsubame for.
fn is_system() -> bool {
    // SAFETY: the token handles are opened and closed here; the buffer
    // holds a TOKEN_USER of the size the system reported, and the SID it
    // points to lives inside the buffer.
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) == 0
            && OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0
        {
            return false;
        }
        let mut size = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut size);
        let mut buffer = vec![0u64; (size as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        ) != 0;
        CloseHandle(token);
        if !ok {
            return false;
        }
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        IsWellKnownSid(user.User.Sid, WinLocalSystemSid) != 0
    }
}

type InstallLayoutOrTip = unsafe extern "system" fn(*const u16, u32) -> i32;
const ILOT_UNINSTALL: u32 = 0x0000_0001;

fn enable(install: &Install, on: bool) {
    if is_system() {
        install.log("running as the system account: there is no user to change the keyboards of");
        return;
    }
    // SAFETY: input.dll is loaded from System32 only; the function has the
    // documented signature (Microsoft: "InstallLayoutOrTip", loaded with
    // GetProcAddress); the string is NUL-terminated.
    unsafe {
        let library = LoadLibraryExW(
            wide("input.dll").as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if library.is_null() {
            install.log("input.dll could not be loaded");
            return;
        }
        let Some(function) = GetProcAddress(library, c"InstallLayoutOrTip".as_ptr().cast()) else {
            install.log("input.dll has no InstallLayoutOrTip");
            return;
        };
        let function: InstallLayoutOrTip = core::mem::transmute(function);
        let tip = wide(&crate::tip());
        let ok = function(tip.as_ptr(), if on { 0 } else { ILOT_UNINSTALL }) != 0;
        install.log(&format!(
            "InstallLayoutOrTip({}{}): {}",
            crate::tip(),
            if on { "" } else { ", ILOT_UNINSTALL" },
            if ok { "done" } else { "failed" }
        ));
    }
}

/// The processes running one of the installation's programs, wherever
/// from: process id and program. `None` if they could not be listed.
fn programs_running() -> Option<Vec<(u32, &'static str)>> {
    // SAFETY: the snapshot is opened and closed here; the entry's size is
    // set as the functions require.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..core::mem::zeroed()
        };
        let mut found = Vec::new();
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let length = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..length]).to_lowercase();
            if let Some(program) = crate::program(&name) {
                found.push((entry.th32ProcessID, program));
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        Some(found)
    }
}

fn stop_programs(install: &Install, dir: &Path, upgrade: bool) {
    let prefix = format!("{}\\", dir.display().to_string().trim_end_matches('\\')).to_lowercase();
    let Some(found) = programs_running() else {
        install.log("the processes could not be listed");
        return;
    };
    let mut stopped = 0;
    // SAFETY: each process handle is opened and closed here; the buffer is
    // as long as announced.
    unsafe {
        for (pid, name) in found {
            if !crate::is_stopped(name, upgrade) {
                install.log(&format!("{name} (pid {pid}) stays open"));
                continue;
            }
            let process = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                0,
                pid,
            );
            if process.is_null() {
                install.log(&format!("{name} (pid {pid}) could not be opened"));
                continue;
            }
            let mut path = vec![0u16; 1024];
            let mut length = path.len() as u32;
            let image = if QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                path.as_mut_ptr(),
                &mut length,
            ) != 0
            {
                OsString::from_wide(&path[..length as usize])
                    .to_string_lossy()
                    .to_lowercase()
            } else {
                String::new()
            };
            if image.starts_with(&prefix) {
                let ok = TerminateProcess(process, 1) != 0;
                WaitForSingleObject(process, Duration::from_secs(5).as_millis() as u32);
                install.log(&format!(
                    "{name} (pid {pid}, {image}): {}",
                    if ok {
                        "stopped"
                    } else {
                        "could not be stopped"
                    }
                ));
                stopped += 1;
            } else {
                install.log(&format!(
                    "{name} (pid {pid}) runs from elsewhere ({image}): left alone"
                ));
            }
            CloseHandle(process);
        }
    }
    install.log(&format!("{stopped} program(s) of the installation stopped"));
}

/// A registry key, closed when dropped.
struct Key(HKEY);

impl Key {
    /// Opens a key for reading, in the 64-bit view of the registry.
    fn open(parent: HKEY, path: &str) -> Option<Key> {
        let path = wide(path);
        let mut key: HKEY = null_mut();
        // SAFETY: the path is NUL-terminated; the key is closed on drop.
        let status = unsafe {
            RegOpenKeyExW(
                parent,
                path.as_ptr(),
                0,
                KEY_READ | KEY_WOW64_64KEY,
                &mut key,
            )
        };
        (status == ERROR_SUCCESS).then_some(Key(key))
    }

    /// The registry of the user this code runs as.
    fn current_user() -> Option<Key> {
        let mut key: HKEY = null_mut();
        // SAFETY: the key is closed on drop.
        let status = unsafe { RegOpenCurrentUser(KEY_READ, &mut key) };
        (status == ERROR_SUCCESS).then_some(Key(key))
    }

    fn subkeys(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut index = 0;
        loop {
            let mut name = [0u16; 512];
            let mut length = name.len() as u32;
            // SAFETY: the buffer is as long as announced; the other
            // out-parameters are optional and null.
            let status = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    name.as_mut_ptr(),
                    &mut length,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&name[..length as usize]));
            index += 1;
        }
        names
    }

    /// A string value (an expandable one expanded), if there is one.
    fn string(&self, subkey: &str, name: &str) -> Option<String> {
        let subkey = wide(subkey);
        let name = wide(name);
        let mut buffer = vec![0u16; 1024];
        let mut size = (buffer.len() * 2) as u32;
        // SAFETY: the strings are NUL-terminated; the buffer is `size`
        // bytes long.
        let status = unsafe {
            RegGetValueW(
                self.0,
                subkey.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let length = (size as usize / 2).saturating_sub(1).min(buffer.len());
        Some(
            String::from_utf16_lossy(&buffer[..length])
                .trim_end_matches('\0')
                .to_string(),
        )
    }

    /// A list of strings (`REG_MULTI_SZ`), its empty entries left out, if
    /// there is one.
    fn strings(&self, subkey: &str, name: &str) -> Option<Vec<String>> {
        let subkey = wide(subkey);
        let name = wide(name);
        let mut buffer = vec![0u16; 1024];
        let mut size = (buffer.len() * 2) as u32;
        // SAFETY: the strings are NUL-terminated; the buffer is `size`
        // bytes long.
        let status = unsafe {
            RegGetValueW(
                self.0,
                subkey.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_MULTI_SZ,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let length = (size as usize / 2).min(buffer.len());
        Some(
            buffer[..length]
                .split(|&unit| unit == 0)
                .filter(|entry| !entry.is_empty())
                .map(String::from_utf16_lossy)
                .collect(),
        )
    }

    fn delete_tree(&self, subkey: &str) -> bool {
        let subkey = wide(subkey);
        // SAFETY: the name is NUL-terminated.
        unsafe { RegDeleteTreeW(self.0, subkey.as_ptr()) == ERROR_SUCCESS }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `open` and is closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

/// Where Windows registers a user's AppContainer profiles: one key per
/// profile, named by its SID, with the profile's name as `Moniker`.
const MAPPINGS: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppContainer\Mappings";

fn remove_own_profiles(install: &Install) {
    let Some(mappings) = Key::current_user().and_then(|user| Key::open(user.0, MAPPINGS)) else {
        install.log("the user has no AppContainer profiles");
        return;
    };
    let Some(running) = programs_running() else {
        install.log("the processes could not be listed: nothing done");
        return;
    };
    let hosts: Vec<u32> = running
        .into_iter()
        .filter(|(_, name)| *name == "tsubame-host.exe")
        .map(|(pid, _)| pid)
        .collect();
    let (mut removed, mut kept) = (0, 0);
    for sid in mappings.subkeys() {
        let Some(moniker) = mappings.string(&sid, "Moniker") else {
            continue;
        };
        let Some(host) = crate::host_of(&moniker) else {
            continue;
        };
        if hosts.contains(&host) {
            install.log(&format!(
                "{moniker}: its engine host may still run: left alone"
            ));
            kept += 1;
            continue;
        }
        let name = wide(&moniker);
        // SAFETY: the name is NUL-terminated. Windows removes the profile
        // of this name of the user this code runs as, and nothing else.
        let result = unsafe { DeleteAppContainerProfile(name.as_ptr()) };
        if result >= 0 {
            removed += 1;
        } else {
            install.log(&format!(
                "{moniker} could not be removed ({:#010x})",
                result as u32
            ));
        }
    }
    install.log(&format!(
        "{removed} AppContainer profile(s) of inference processes removed, {kept} left alone"
    ));
}

/// Windows' system directory, as Windows reports it (not from the
/// environment, which the process inherits).
fn system_dir() -> Option<PathBuf> {
    let mut buffer = vec![0u16; 260];
    loop {
        // SAFETY: the buffer is as long as announced, in characters.
        let length =
            unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if length == 0 {
            return None;
        }
        if length >= buffer.len() {
            buffer = vec![0u16; length + 1];
            continue;
        }
        return Some(PathBuf::from(OsString::from_wide(&buffer[..length])));
    }
}

fn remove_firewall_rules(install: &Install) {
    let Some(system) = system_dir() else {
        install.log("the system directory is unknown: the firewall rules are left");
        return;
    };
    let netsh = system.join("netsh.exe");
    for rule in crate::OLD_FIREWALL_RULES {
        // No window: CREATE_NO_WINDOW.
        let result = std::process::Command::new(&netsh)
            .args(["advfirewall", "firewall", "delete", "rule"])
            .arg(format!("name={rule}"))
            .creation_flags(0x0800_0000)
            .output();
        match result {
            Ok(output) if output.status.success() => install.log(&format!(
                "firewall rule {rule} of an earlier version removed"
            )),
            Ok(_) => {}
            Err(error) => install.log(&format!("netsh could not be run: {error}")),
        }
    }
}
