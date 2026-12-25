//! Automatic updates, as the settings window sees them (docs/updater.md):
//! the machine's answer in `HKLM\SOFTWARE\tsubame\Update` (whose access
//! list lets users set its values), an organisation's policy, what the
//! updater last found, and *Check now*.
//!
//! Nothing here goes on the network, and nothing of the updater is linked:
//! *Check now* asks Windows' task scheduler to run the updater's task
//! (`schtasks /Run`, which the task's access list allows every user), with
//! a request in the same key that lets that run go ahead even after three
//! failed installations. The task takes no argument from here.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD,
    RRF_RT_REG_DWORD, RRF_SUBKEY_WOW6464KEY, RegCloseKey, RegGetValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use tsubame_settings::settings::{LastCheck, Updates};

use super::wide;

/// The machine's answer (`Automatic`) and the request to check now
/// (`CheckNow`): the installer makes the key, with its access list.
const KEY: &str = "SOFTWARE\\tsubame\\Update";
/// An organisation's policy (`Updates`), which decides instead.
const POLICY_KEY: &str = "SOFTWARE\\Policies\\tsubame";
/// The updater's scheduled task (packaging/windows/installer/update-task.xml).
const TASK: &str = "tsubame-update";

/// A DWORD value of a key of the machine; `Err` with Windows' code if it
/// cannot be read (2: no such key or value).
fn dword(key: &str, name: &str) -> Result<u32, u32> {
    let key = wide(key);
    let name = wide(name);
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: NUL-terminated strings; a DWORD buffer with its size.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD | RRF_SUBKEY_WOW6464KEY,
            core::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(value)
    } else {
        Err(status)
    }
}

/// 1 yes, 0 no, anything else no answer (as the updater reads it).
fn yes_or_no(value: Result<u32, u32>) -> Option<bool> {
    match value {
        Ok(1) => Some(true),
        Ok(0) => Some(false),
        _ => None,
    }
}

/// What the machine says now.
pub fn read(install_dir: Option<&Path>) -> Updates {
    let answer = dword(KEY, "Automatic");
    // Without the key, the updater was not installed with tsubame.
    let installed = answer.is_ok() || key_exists();
    let last = install_dir
        .and_then(|dir| std::fs::read_to_string(dir.join("updates").join("status.txt")).ok())
        .and_then(|text| LastCheck::parse(&text));
    // The programs that still have an older text service loaded: asked
    // of Windows only when an update set one aside (win/older.rs).
    let older = install_dir
        .and_then(|dir| super::older::running(dir).ok())
        .map(|older| super::older::names(&older))
        .unwrap_or_default();
    Updates {
        answer: yes_or_no(answer),
        policy: yes_or_no(dword(POLICY_KEY, "Updates")),
        installed,
        last,
        older,
        now: None,
    }
}

/// Whether the installer's key is there: opening it for nothing but
/// reading its values.
fn key_exists() -> bool {
    match open(KEY_QUERY_VALUE) {
        Ok(key) => {
            // SAFETY: a key opened above, closed once.
            unsafe { RegCloseKey(key) };
            true
        }
        Err(_) => false,
    }
}

fn open(access: u32) -> Result<HKEY, u32> {
    let path = wide(KEY);
    let mut key: HKEY = core::ptr::null_mut();
    // SAFETY: a NUL-terminated path; the key is returned through `key`.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            0,
            access | KEY_WOW64_64KEY,
            &mut key,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(key)
    } else {
        Err(status)
    }
}

/// Sets a DWORD value of the key: what users may do in it.
fn set(name: &str, value: u32) -> Result<(), String> {
    let key =
        open(KEY_SET_VALUE).map_err(|code| format!("the key cannot be opened (error {code})"))?;
    let name = wide(name);
    // SAFETY: an open key, a NUL-terminated name and a DWORD with its size;
    // the key is closed once.
    let status = unsafe {
        let status = RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            REG_DWORD,
            (&raw const value).cast(),
            size_of::<u32>() as u32,
        );
        RegCloseKey(key);
        status
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("the value cannot be set (error {status})"))
    }
}

/// The switch: the machine's answer, for every user.
pub fn set_answer(on: bool) -> Result<(), String> {
    set("Automatic", u32::from(on))
}

/// Windows' own System32, from Windows rather than from the environment
/// (which a user's settings can change, even for an elevated program).
fn system_directory() -> Result<std::path::PathBuf, String> {
    let mut buffer = [0u16; 260];
    // SAFETY: the buffer and its length in characters.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err("the system directory is not known".into());
    }
    Ok(std::path::PathBuf::from(String::from_utf16_lossy(
        &buffer[..length],
    )))
}

/// *Check now*: the request, then the task started.
pub fn check_now() -> Result<(), String> {
    set("CheckNow", 1)?;
    let system = system_directory()?;
    let output = Command::new(system.join("schtasks.exe"))
        .args(["/Run", "/TN", TASK])
        .current_dir(&system)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("schtasks: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    // schtasks writes in the system's language and code page: shown as it
    // is, lossily.
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said.trim();
    Err(if said.is_empty() {
        format!("schtasks: {}", output.status)
    } else {
        format!("schtasks: {said}")
    })
}
