//! The applications that still run an older version of tsubame's text
//! service, as the 更新 page names them (docs/updater.md).
//!
//! An update cannot replace a text service that a program has loaded: the
//! installer renames it to `tsubame_tsf.dll.old-<stamp>` in `x64` or `x86`
//! of the installation, puts the new one in its place, and has Windows
//! delete the old file when it next starts (docs/installer.md). A program
//! that was open keeps the old one until it is restarted. The text service
//! says so itself under its first list (`tsubame-tsf`'s `notice`), but not
//! in every program (one that draws its lists itself shows no note, and an
//! older version may not have it); the page names those too.
//!
//! Windows' Restart Manager says which programs have those files loaded
//! (`RmGetList`, which Windows Installer also asks which programs use a
//! file); nothing is read from another process's memory. Of what it
//! reports, only the programs of this user in this Windows session are
//! named: the session is Restart Manager's, the user is the one in the
//! process's token, which is opened for nothing but reading who it is. A
//! program whose user cannot be read (one run as administrator, from an
//! ordinary settings program) is left out. The name is the program file's
//! description from its version information (`メモ帳`, `Microsoft Edge`),
//! else the file's name: never a window's title, which can name a document
//! or a page. The list is made when the page is read, kept only as long as
//! it is shown, and goes nowhere else.
//!
//! The file uses nothing of the settings program, so that
//! `tsubame-settings-check --older-apps` can include it too.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_MORE_DATA, ERROR_SUCCESS, FILETIME, HANDLE,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_VER_GET_LOCALISED, GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess, OpenProcessToken,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

/// What the installers call a text service they set aside.
const ASIDE: &str = "tsubame_tsf.dll.old-";

/// A program of this user, in this session, that has an older text service
/// of tsubame loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Older {
    pub pid: u32,
    /// What the page calls it.
    pub name: String,
}

/// The text services of the installation in `install_dir` that an update
/// set aside and that are still there (until Windows next starts).
pub fn set_aside(install_dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for kind in ["x64", "x86"] {
        let Ok(entries) = std::fs::read_dir(install_dir.join(kind)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(ASIDE)
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                found.push(entry.path());
            }
        }
    }
    found.sort();
    found
}

/// The programs of this user, in this session, that have one of the text
/// services set aside in `install_dir` loaded, as Restart Manager reports
/// them. Empty, without asking it anything, when none is set aside; `Err`
/// with Windows' code when it cannot be asked.
pub fn running(install_dir: &Path) -> Result<Vec<Older>, u32> {
    let files = set_aside(install_dir);
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let reported = holders(&files)?;
    let Some(me) = Me::now() else {
        return Ok(Vec::new());
    };
    let mut older: Vec<Older> = reported
        .iter()
        .filter(|info| info.TSSessionId == me.session)
        .filter_map(|info| me.examine(info))
        .collect();
    older.sort_by(|a, b| a.name.cmp(&b.name).then(a.pid.cmp(&b.pid)));
    older.dedup_by_key(|app| app.pid);
    Ok(older)
}

/// The names to show, each once, in order.
pub fn names(older: &[Older]) -> Vec<String> {
    let mut names: Vec<String> = older.iter().map(|app| app.name.clone()).collect();
    names.sort();
    names.dedup();
    names
}

/// What Restart Manager reports of the processes that use `files`.
fn holders(files: &[PathBuf]) -> Result<Vec<RM_PROCESS_INFO>, u32> {
    let mut session = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the key buffer has the documented size; the handle is
    // valid for writes.
    let started = unsafe { RmStartSession(&mut session, 0, key.as_mut_ptr()) };
    if started != ERROR_SUCCESS {
        return Err(started);
    }
    let result = (|| {
        let names: Vec<Vec<u16>> = files.iter().map(|file| wide_path(file)).collect();
        let pointers: Vec<*const u16> = names.iter().map(|name| name.as_ptr()).collect();
        // SAFETY: NUL-terminated paths that outlive the call; no
        // applications or services are registered.
        let registered = unsafe {
            RmRegisterResources(
                session,
                pointers.len() as u32,
                pointers.as_ptr(),
                0,
                core::ptr::null(),
                0,
                core::ptr::null(),
            )
        };
        if registered != ERROR_SUCCESS {
            return Err(registered);
        }
        let mut room = 16usize;
        // Programs can start between two calls: a few attempts.
        for _ in 0..4 {
            let mut list = vec![RM_PROCESS_INFO::default(); room];
            let mut needed = 0u32;
            let mut count = room as u32;
            let mut reasons = 0u32;
            // SAFETY: the array has `count` elements; the other pointers
            // are valid for writes.
            let listed = unsafe {
                RmGetList(
                    session,
                    &mut needed,
                    &mut count,
                    list.as_mut_ptr(),
                    &mut reasons,
                )
            };
            match listed {
                ERROR_SUCCESS => {
                    list.truncate(count as usize);
                    return Ok(list);
                }
                ERROR_MORE_DATA => room = needed as usize + 8,
                error => return Err(error),
            }
        }
        Err(ERROR_MORE_DATA)
    })();
    // SAFETY: the session started above, ended once.
    unsafe { RmEndSession(session) };
    result
}

/// This process: its session and its user.
struct Me {
    session: u32,
    user: Vec<u8>,
}

impl Me {
    fn now() -> Option<Me> {
        let mut session = 0u32;
        // SAFETY: plain calls; the out pointer is valid.
        if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == 0 {
            return None;
        }
        // SAFETY: the pseudo handle of this process is always valid.
        let user = unsafe { user_of(GetCurrentProcess()) }?;
        Some(Me { session, user })
    }

    /// The program Restart Manager reported, if it is still the process
    /// it reported (same start), of this user and this session.
    fn examine(&self, info: &RM_PROCESS_INFO) -> Option<Older> {
        let pid = info.Process.dwProcessId;
        let mut session = 0u32;
        // SAFETY: plain call; the out pointer is valid.
        if unsafe { ProcessIdToSessionId(pid, &mut session) } == 0 || session != self.session {
            return None;
        }
        // SAFETY: opened for reading who it is and its file's name only;
        // closed below.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return None;
        }
        let process = Handle(process);
        // SAFETY: a live process handle with the right these calls need.
        unsafe {
            if !same_start(process.0, &info.Process.ProcessStartTime) {
                return None;
            }
            let user = user_of(process.0)?;
            if EqualSid(user.as_ptr() as _, self.user.as_ptr() as _) == 0 {
                return None;
            }
            let path = image_of(process.0)?;
            let name = description(&path).unwrap_or_else(|| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            (!name.is_empty()).then_some(Older { pid, name })
        }
    }
}

/// Closes a handle when dropped.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle this module opened, closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Whether the process started when Restart Manager says the one it
/// reported did (a process id can be used again).
///
/// # Safety
/// `process` must be a live handle with `PROCESS_QUERY_LIMITED_INFORMATION`.
unsafe fn same_start(process: HANDLE, reported: &FILETIME) -> bool {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: as the caller promises; four valid out pointers.
    let read =
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) };
    read != 0
        && created.dwLowDateTime == reported.dwLowDateTime
        && created.dwHighDateTime == reported.dwHighDateTime
}

/// The user of a process, as the bytes of its SID.
///
/// # Safety
/// `process` must be a live handle with `PROCESS_QUERY_LIMITED_INFORMATION`.
unsafe fn user_of(process: HANDLE) -> Option<Vec<u8>> {
    let mut token: HANDLE = core::ptr::null_mut();
    // SAFETY: as the caller promises; `token` is valid for writes.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let token = Handle(token);
    let mut size = 0u32;
    // SAFETY: asks for the size only.
    unsafe { GetTokenInformation(token.0, TokenUser, core::ptr::null_mut(), 0, &mut size) };
    if size == 0 {
        return None;
    }
    // Aligned for the structure at its start.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: the buffer holds `size` bytes.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return None;
    }
    // SAFETY: the buffer starts with the TOKEN_USER Windows wrote; its SID
    // points into the buffer, and is as long as its sub-authorities say.
    unsafe {
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let sid = user.User.Sid as *const u8;
        if sid.is_null() {
            return None;
        }
        let count = usize::from(*sid.add(1));
        let length = 8 + 4 * count;
        Some(core::slice::from_raw_parts(sid, length).to_vec())
    }
}

/// The program file of a process.
///
/// # Safety
/// `process` must be a live handle with `PROCESS_QUERY_LIMITED_INFORMATION`.
unsafe fn image_of(process: HANDLE) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 1024];
    let mut size = buffer.len() as u32;
    // SAFETY: as the caller promises; the buffer holds `size` units.
    if unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut size)
    } == 0
    {
        return None;
    }
    Some(PathBuf::from(OsString::from_wide(&buffer[..size as usize])))
}

/// The version in a program file's version information, `a.b.c`.
pub fn version(path: &Path) -> Option<String> {
    let data = version_information(path)?;
    let fixed = query(&data, "\\")?;
    // VS_FIXEDFILEINFO: its mark, its own version, then the file's version
    // in two parts of two numbers each.
    let word = |at: usize| {
        let bytes = fixed.get(at * 4..at * 4 + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    if word(0)? != 0xFEEF_04BD {
        return None;
    }
    let (high, low) = (word(2)?, word(3)?);
    Some(format!("{}.{}.{}", high >> 16, high & 0xFFFF, low >> 16))
}

/// The description in a program file's version information, in the
/// user's language where the file has it.
fn description(path: &Path) -> Option<String> {
    let data = version_information(path)?;
    let translations = query(&data, "\\VarFileInfo\\Translation")?;
    // Pairs of 16-bit language and code page.
    let pairs: Vec<(u16, u16)> = translations
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[a, b, c, d]| (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d])))
        .collect();
    for (language, page) in pairs
        .into_iter()
        .chain([(0x0409, 0x04b0), (0x0409, 0x04e4)])
    {
        let key = format!("\\StringFileInfo\\{language:04x}{page:04x}\\FileDescription");
        if let Some(bytes) = query(&data, &key) {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&unit| u16::from_le_bytes(unit))
                .take_while(|&unit| unit != 0)
                .collect();
            let text = String::from_utf16_lossy(&units).trim().to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

/// A program file's version information, for [`query`].
fn version_information(path: &Path) -> Option<Vec<u8>> {
    let path = wide_path(path);
    let mut ignored = 0u32;
    // SAFETY: a NUL-terminated path; the out pointer is valid.
    let size =
        unsafe { GetFileVersionInfoSizeExW(FILE_VER_GET_LOCALISED, path.as_ptr(), &mut ignored) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: the buffer holds `size` bytes.
    if unsafe {
        GetFileVersionInfoExW(
            FILE_VER_GET_LOCALISED,
            path.as_ptr(),
            0,
            size,
            data.as_mut_ptr().cast(),
        )
    } == 0
    {
        return None;
    }
    Some(data)
}

/// A value of version information `data`, as bytes (a string's are its
/// UTF-16 units, NUL included).
fn query<'a>(data: &'a [u8], key: &str) -> Option<&'a [u8]> {
    let string = key.starts_with("\\StringFileInfo");
    let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
    let mut value: *mut core::ffi::c_void = core::ptr::null_mut();
    let mut length = 0u32;
    // SAFETY: `data` is version information Windows filled in; the value
    // points into it, and its length is in bytes for the binary
    // translation table and in characters for a string.
    unsafe {
        if VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut value, &mut length) == 0
            || value.is_null()
            || length == 0
        {
            return None;
        }
        let start = value as usize - data.as_ptr() as usize;
        let bytes = if string {
            length as usize * 2
        } else {
            length as usize
        };
        data.get(start..start.checked_add(bytes)?)
    }
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_set_aside_text_services_are_looked_for() {
        let dir = std::env::temp_dir().join(format!("tsubame-older-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for kind in ["x64", "x86"] {
            std::fs::create_dir_all(dir.join(kind)).unwrap();
            std::fs::write(dir.join(kind).join("tsubame_tsf.dll"), b"").unwrap();
        }
        std::fs::write(dir.join("x64").join("tsubame_tsf.dll.old-{ABC}"), b"").unwrap();
        std::fs::write(dir.join("x86").join("tsubame_tsf.dll.old-20261211"), b"").unwrap();
        std::fs::write(dir.join("x64").join("tsubame_tsf.dll.this"), b"").unwrap();
        std::fs::write(dir.join("tsubame-host.exe.old-{ABC}"), b"").unwrap();
        let found = set_aside(&dir);
        assert_eq!(
            found,
            vec![
                dir.join("x64").join("tsubame_tsf.dll.old-{ABC}"),
                dir.join("x86").join("tsubame_tsf.dll.old-20261211"),
            ]
        );
        // Nobody has these loaded.
        assert_eq!(running(&dir), Ok(Vec::new()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(running(&dir), Ok(Vec::new()));
    }

    #[test]
    fn names_are_given_once_in_order() {
        let older = [
            Older {
                pid: 3,
                name: "メモ帳".into(),
            },
            Older {
                pid: 1,
                name: "Microsoft Edge".into(),
            },
            Older {
                pid: 2,
                name: "Microsoft Edge".into(),
            },
        ];
        assert_eq!(names(&older), ["Microsoft Edge", "メモ帳"]);
    }

    #[test]
    fn this_program_has_a_description_or_a_file_name() {
        // SAFETY: the pseudo handle of this process is always valid.
        let path = unsafe { image_of(GetCurrentProcess()) }.unwrap();
        assert!(path.is_absolute());
        // Whether a test program has version information or not, asking
        // is harmless.
        let _ = description(&path);
        let notepad = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("notepad.exe");
        if notepad.is_file() {
            assert!(description(&notepad).is_some_and(|name| !name.is_empty()));
        }
        // SAFETY: as above.
        assert!(unsafe { user_of(GetCurrentProcess()) }.is_some_and(|sid| sid.len() >= 12));
    }
}
