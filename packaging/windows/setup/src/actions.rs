//! The exported custom actions, as Windows Installer calls them: one
//! function per action, `UINT __stdcall Action(MSIHANDLE)`. Deferred
//! actions get their data in the property `CustomActionData`, which the
//! package sets just before each one (`tsubame.wxs`).
//!
//! Each action logs every step into the installation's log and returns
//! success: see the crate's documentation for why none fails the
//! installation.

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
use windows_sys::Win32::Security::{
    GetTokenInformation, IsWellKnownSid, TOKEN_QUERY, TOKEN_USER, TokenUser, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    INSTALLMESSAGE_INFO, MSIHANDLE, MsiCloseHandle, MsiCreateRecord, MsiGetPropertyW,
    MsiProcessMessage, MsiRecordSetStringW,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, REG_MULTI_SZ,
    REG_SAM_FLAGS, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_MULTI_SZ, RRF_RT_REG_SZ, RegCloseKey,
    RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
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

/// Deferred, elevated; before the files of an earlier version are removed
/// (`RemoveExistingProducts`) or this version's are (uninstalling). Data:
/// `<installation directory>|<stamp>`.
#[unsafe(no_mangle)]
pub extern "system" fn SetAsideFiles(handle: MSIHANDLE) -> u32 {
    run(handle, "SetAsideFiles", |install| {
        let data = install.data();
        let (Some(dir), Some(stamp)) = (data.first(), data.get(1)) else {
            install.log("no data");
            return;
        };
        log_moves(install, &files::set_aside(Path::new(dir), stamp));
    })
}

/// Rollback of [`SetAsideFiles`]: the same data.
#[unsafe(no_mangle)]
pub extern "system" fn PutBackFiles(handle: MSIHANDLE) -> u32 {
    run(handle, "PutBackFiles", |install| {
        let data = install.data();
        let (Some(dir), Some(stamp)) = (data.first(), data.get(1)) else {
            install.log("no data");
            return;
        };
        log_moves(install, &files::put_back(Path::new(dir), stamp));
    })
}

/// Deferred, elevated: ends the engine hosts, inference programs and
/// settings windows that run from the installation directory, whoever's
/// they are. The text service starts a new host when it next needs one.
/// Data: `<installation directory>`.
#[unsafe(no_mangle)]
pub extern "system" fn StopPrograms(handle: MSIHANDLE) -> u32 {
    run(handle, "StopPrograms", |install| {
        let data = install.data();
        let Some(dir) = data.first().filter(|dir| !dir.is_empty()) else {
            install.log("no data");
            return;
        };
        stop_programs(install, Path::new(dir));
    })
}

/// Deferred, elevated, after the new files are in place (installing) or
/// the files are removed (uninstalling): deletes the files that were set
/// aside, or has Windows delete them when it next starts if a program
/// still holds them. Uninstalling, the same for everything still in the
/// installation directory, and the directory. Data:
/// `<installation directory>|install` or `...|uninstall`.
#[unsafe(no_mangle)]
pub extern "system" fn RemoveOldFiles(handle: MSIHANDLE) -> u32 {
    run(handle, "RemoveOldFiles", |install| {
        let data = install.data();
        let Some(dir) = data.first().filter(|dir| !dir.is_empty()) else {
            install.log("no data");
            return;
        };
        let dir = PathBuf::from(dir);
        let everything = data.get(1).is_some_and(|mode| mode == "uninstall");
        if everything && !files::is_own_dir(&dir) {
            install.log(&format!(
                "{} is not a directory named tsubame: only renamed files are removed",
                dir.display()
            ));
        }
        let everything = everything && files::is_own_dir(&dir);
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
        if !everything {
            keep_installed_files(install, &dir);
        }
    })
}

/// Takes back the deletions at Windows' next start of files that this
/// installation has just put in `dir`: a removal of tsubame while programs
/// had it loaded (`uninstall.ps1`, which deletes in-use files at their own
/// names) leaves them, and Windows would otherwise delete the new files.
/// See `files::without_deletions_of`.
fn keep_installed_files(install: &Install, dir: &Path) {
    let Some(key) = Key::open_with(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Session Manager",
        KEY_QUERY_VALUE | KEY_SET_VALUE,
    ) else {
        install.log("the list of operations for the next start cannot be opened");
        return;
    };
    let dir = dir.to_string_lossy();
    // `MoveFileEx` adds to the second value instead of the first when the
    // second exists (as it does on a serviced Windows), or when the first
    // has grown too big; Windows carries out both at its next start.
    for name in [
        "PendingFileRenameOperations",
        "PendingFileRenameOperations2",
    ] {
        let Some(value) = key.multi_string(name) else {
            continue;
        };
        let Some((kept, dropped)) =
            files::without_deletions_of(&value, &dir, |path| Path::new(path).is_file())
        else {
            continue;
        };
        let written = if kept.iter().all(|&c| c == 0) {
            key.delete_value(name)
        } else {
            key.set_multi_string(name, &kept)
        };
        for path in &dropped {
            install.log(&format!(
                "{path} was to be deleted when Windows next starts, which would delete the new file: {}",
                if written {
                    "not any more"
                } else {
                    "could not be changed"
                }
            ));
        }
    }
}

/// Deferred, elevated, uninstalling (and installing, for what earlier
/// versions left): the AppContainer profiles of inference processes that
/// engine hosts left behind, for every user of the machine, and the
/// firewall rules of early test builds. Data: `uninstall` when the user
/// uninstalls (not when a newer version replaces this one), which also
/// removes what `regsvr32 /u` left of the text service's registration.
#[unsafe(no_mangle)]
pub extern "system" fn RemoveLeftovers(handle: MSIHANDLE) -> u32 {
    run(handle, "RemoveLeftovers", |install| {
        remove_profiles(install);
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

/// What is left of the text service's registration after the DLL's own
/// `DllUnregisterServer` (which `UnregisterProfile`s it) has run: its class
/// and its key among the text services, in both registry views. The
/// framework can keep the latter with values of its own; `uninstall.ps1`
/// removes the same keys.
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

fn stop_programs(install: &Install, dir: &Path) {
    let prefix = format!("{}\\", dir.display().to_string().trim_end_matches('\\')).to_lowercase();
    // SAFETY: the snapshot and process handles are opened and closed here;
    // every buffer is as long as announced.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            install.log("the processes could not be listed");
            return;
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
            if crate::PROGRAMS.contains(&name.as_str()) {
                found.push((entry.th32ProcessID, name));
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        let mut stopped = 0;
        for (pid, name) in found {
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
        install.log(&format!("{stopped} program(s) of the installation stopped"));
    }
}

/// A registry key, closed when dropped.
struct Key(HKEY);

impl Key {
    fn open(parent: HKEY, path: &str) -> Option<Key> {
        Key::open_with(parent, path, KEY_READ)
    }

    fn open_with(parent: HKEY, path: &str, access: REG_SAM_FLAGS) -> Option<Key> {
        let path = wide(path);
        let mut key: HKEY = null_mut();
        // SAFETY: the path is NUL-terminated; the key is closed on drop.
        let status = unsafe { RegOpenKeyExW(parent, path.as_ptr(), 0, access, &mut key) };
        (status == ERROR_SUCCESS).then_some(Key(key))
    }

    /// A multi-string value as it is stored, empty strings included (which
    /// `PendingFileRenameOperations` has), if there is one.
    fn multi_string(&self, name: &str) -> Option<Vec<u16>> {
        let name = wide(name);
        let mut size = 0u32;
        // SAFETY: the name is NUL-terminated; with no buffer, the call
        // only says how many bytes the value has.
        let status = unsafe {
            RegGetValueW(
                self.0,
                null(),
                name.as_ptr(),
                RRF_RT_REG_MULTI_SZ,
                null_mut(),
                null_mut(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        // Room for the value growing between the two calls.
        let mut buffer = vec![0u16; size as usize / 2 + 1024];
        let mut size = (buffer.len() * 2) as u32;
        // SAFETY: as above; the buffer is `size` bytes long.
        let status = unsafe {
            RegGetValueW(
                self.0,
                null(),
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
        buffer.truncate(size as usize / 2);
        Some(buffer)
    }

    fn set_multi_string(&self, name: &str, value: &[u16]) -> bool {
        let name = wide(name);
        // SAFETY: the name is NUL-terminated; the data is `value`, whose
        // length in bytes is passed.
        unsafe {
            RegSetValueExW(
                self.0,
                name.as_ptr(),
                0,
                REG_MULTI_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            ) == ERROR_SUCCESS
        }
    }

    fn delete_value(&self, name: &str) -> bool {
        let name = wide(name);
        // SAFETY: the name is NUL-terminated.
        unsafe { RegDeleteValueW(self.0, name.as_ptr()) == ERROR_SUCCESS }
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

fn starts_with_prefix(name: &str) -> bool {
    name.len() >= crate::PROFILE_PREFIX.len()
        && name[..crate::PROFILE_PREFIX.len()].eq_ignore_ascii_case(crate::PROFILE_PREFIX)
}

/// An AppContainer profile has a folder in its user's
/// `AppData\Local\Packages` and two keys in the user's classes hive. The
/// folders are found through the machine's list of profiles; the keys
/// where the user's hive is loaded (the user who uninstalls, users signed
/// in), as `uninstall.ps1` does.
fn remove_profiles(install: &Install) {
    let mut removed = 0;
    if let Some(list) = Key::open(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList",
    ) {
        for sid in list.subkeys() {
            let Some(home) = list.string(&sid, "ProfileImagePath") else {
                continue;
            };
            let packages = Path::new(&home).join(r"AppData\Local\Packages");
            let Ok(entries) = std::fs::read_dir(&packages) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if starts_with_prefix(&name) && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    match std::fs::remove_dir_all(entry.path()) {
                        Ok(()) => removed += 1,
                        Err(error) => install.log(&format!(
                            "{} could not be removed: {error}",
                            entry.path().display()
                        )),
                    }
                }
            }
        }
    }
    let container = r"Local Settings\Software\Microsoft\Windows\CurrentVersion\AppContainer";
    if let Some(users) = Key::open(HKEY_USERS, "") {
        for hive in users
            .subkeys()
            .into_iter()
            .filter(|name| name.ends_with("_Classes"))
        {
            if let Some(mappings) = Key::open(HKEY_USERS, &format!(r"{hive}\{container}\Mappings"))
            {
                for sid in mappings.subkeys() {
                    if mappings
                        .string(&sid, "Moniker")
                        .is_some_and(|moniker| starts_with_prefix(&moniker))
                        && mappings.delete_tree(&sid)
                    {
                        removed += 1;
                    }
                }
            }
            if let Some(storage) = Key::open(HKEY_USERS, &format!(r"{hive}\{container}\Storage")) {
                for name in storage
                    .subkeys()
                    .into_iter()
                    .filter(|name| starts_with_prefix(name))
                {
                    if storage.delete_tree(&name) {
                        removed += 1;
                    }
                }
            }
        }
    }
    install.log(&format!(
        "{removed} folder(s) and key(s) of inference processes' AppContainer profiles removed"
    ));
}

fn remove_firewall_rules(install: &Install) {
    let Some(root) = std::env::var_os("SystemRoot") else {
        return;
    };
    let netsh = PathBuf::from(root).join(r"System32\netsh.exe");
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
