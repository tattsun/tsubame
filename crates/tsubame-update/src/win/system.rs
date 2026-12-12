//! What the updater asks Windows: who it runs as, the machine's answer
//! and policy in the registry, where it is, and msiexec.

use super::wide;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{
    GetTokenInformation, IsWellKnownSid, TOKEN_QUERY, TOKEN_USER, TokenUser, WinLocalSystemSid,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD,
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The key with the machine's answer (installer: tsubame.wxs).
pub const ANSWER_KEY: &str = r"SOFTWARE\tsubame\Update";
/// The policy an organisation sets (docs/updater.md, "Switching it off").
pub const POLICY_KEY: &str = r"SOFTWARE\Policies\tsubame";

/// Whether this process runs as the local system account.
pub fn is_local_system() -> bool {
    let mut token: HANDLE = null_mut();
    // SAFETY: the pseudo-handle of this process; a token handle out.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let mut buffer = vec![0u64; 64];
    let mut length = 0u32;
    // SAFETY: a buffer of the given size, aligned for TOKEN_USER.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr() as *mut c_void,
            (buffer.len() * 8) as u32,
            &mut length,
        )
    } != 0;
    let system = ok && {
        let user = buffer.as_ptr() as *const TOKEN_USER;
        // SAFETY: GetTokenInformation filled a TOKEN_USER whose SID points
        // into the same buffer.
        unsafe { IsWellKnownSid((*user).User.Sid, WinLocalSystemSid) != 0 }
    };
    // SAFETY: opened above, closed once.
    unsafe { CloseHandle(token) };
    system
}

/// A registry key of the 64-bit view, closed when dropped.
struct Key(HKEY);

impl Key {
    fn open(path: &str, write: bool) -> Option<Key> {
        let path = wide(path);
        let mut key: HKEY = null_mut();
        let access = KEY_QUERY_VALUE | KEY_WOW64_64KEY | if write { KEY_SET_VALUE } else { 0 };
        // SAFETY: a NUL-terminated path; a key handle out.
        let status =
            unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, access, &mut key) };
        (status == 0).then_some(Key(key))
    }

    /// A REG_DWORD value of exactly four bytes; anything else is `None`.
    fn dword(&self, name: &str) -> Option<u32> {
        let name = wide(name);
        let mut kind = 0u32;
        let mut data = [0u8; 8];
        let mut size = data.len() as u32;
        // SAFETY: a live key; a buffer of the size given.
        let status = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null_mut(),
                &mut kind,
                data.as_mut_ptr(),
                &mut size,
            )
        };
        (status == 0 && kind == REG_DWORD && size == 4)
            .then(|| u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
    }

    fn delete(&self, name: &str) {
        let name = wide(name);
        // SAFETY: a live key opened for setting values.
        unsafe { RegDeleteValueW(self.0, name.as_ptr()) };
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: opened above, closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

fn yes_or_no(value: Option<u32>) -> Option<bool> {
    match value {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    }
}

/// The organisation's policy: `Updates` = 0 off, 1 on; otherwise none.
pub fn policy() -> Option<bool> {
    yes_or_no(Key::open(POLICY_KEY, false).and_then(|key| key.dword("Updates")))
}

/// The machine's answer: `Automatic` = 1 yes, 0 no; otherwise none yet.
pub fn answer() -> Option<bool> {
    yes_or_no(Key::open(ANSWER_KEY, false).and_then(|key| key.dword("Automatic")))
}

/// Whether a user pressed *Check now* (the settings program sets
/// `CheckNow` = 1 before it starts the task); the request is used up.
pub fn take_check_now() -> bool {
    let Some(key) = Key::open(ANSWER_KEY, true) else {
        return false;
    };
    let asked = key.dword("CheckNow") == Some(1);
    key.delete("CheckNow");
    asked
}

/// Windows' System32.
pub fn system32() -> PathBuf {
    let mut buffer = [0u16; 260];
    // SAFETY: a buffer of the length given.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    PathBuf::from(String::from_utf16_lossy(
        &buffer[..length.min(buffer.len())],
    ))
}

/// The directory this program is installed in.
pub fn own_directory() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|error| format!("where am I? {error}"))?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "where am I?".to_string())
}

/// Installs a package silently, logging into `log`; msiexec's exit code.
pub fn msiexec(package: &Path, log: &Path) -> Result<i32, String> {
    let system = system32();
    let status = Command::new(system.join("msiexec.exe"))
        .arg("/i")
        .arg(package)
        .args(["/qn", "/norestart", "/l*v"])
        .arg(log)
        .current_dir(&system)
        .status()
        .map_err(|error| format!("msiexec could not be started: {error}"))?;
    Ok(status.code().unwrap_or(-1))
}
