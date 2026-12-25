//! Automatic updates, as the settings window sees them (docs/updater.md):
//! the machine's answer in `HKLM\SOFTWARE\tsubame\Update` (whose access
//! list lets users set its values), an organisation's policy, what the
//! updater last found, what a run of it is doing, and *Check now*.
//!
//! Nothing here goes on the network, and nothing of the updater is linked:
//! *Check now* asks Windows' task scheduler to run the updater's task
//! (`schtasks /Run`, which the task's access list allows every user), with
//! a request in the same key that lets that run go ahead even after three
//! failed installations. The task takes no argument from here.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, ERROR_SUCCESS, SYSTEMTIME};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD,
    RRF_RT_REG_DWORD, RRF_SUBKEY_WOW6464KEY, RegCloseKey, RegGetValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

use tsubame_settings::settings::{LastCheck, Updates};
use tsubame_settings::updating::{Phase, Progress, Seen, is_time};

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
        .and_then(|text| LastCheck::parse(&text))
        .map(|last| LastCheck {
            local: local_time(&last.checked),
            ..last
        });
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

/// The updater's `YYYY-MM-DDTHH:MM:SSZ` by the machine's clock, as
/// `YYYY-MM-DD HH:MM`; `None` for anything else.
fn local_time(utc: &str) -> Option<String> {
    if !is_time(utc) {
        return None;
    }
    let part = |from: usize, to: usize| utc[from..to].parse::<u16>().ok();
    let utc = SYSTEMTIME {
        wYear: part(0, 4)?,
        wMonth: part(5, 7)?,
        wDay: part(8, 10)?,
        wHour: part(11, 13)?,
        wMinute: part(14, 16)?,
        wSecond: part(17, 19)?,
        ..Default::default()
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: both times are valid for the call; no time zone given: the
    // machine's.
    let known =
        unsafe { SystemTimeToTzSpecificLocalTime(core::ptr::null(), &utc, &mut local) } != 0;
    known.then(|| {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
        )
    })
}

/// What a run of the updater is doing, or how the last one left its file
/// (docs/updater.md, "What a run is doing"); `None` without a file that
/// can be read. Every file is closed again at once: the updater opens it
/// anew at its next start.
pub fn run(install_dir: Option<&Path>) -> Option<Seen> {
    let file = install_dir?.join("updates").join("progress.txt");
    let progress = progress(&file)?;
    if progress.phase == Phase::Ended {
        return Some(Seen {
            progress,
            running: false,
        });
    }
    if held(&file) {
        return Some(Seen {
            progress,
            running: true,
        });
    }
    // Nobody writes it: the run was cut off, unless it ended, or another
    // began, since it was read. (One that began is looked at again.)
    let now = self::progress(&file)?;
    let running = now != progress && now.phase != Phase::Ended;
    Some(Seen {
        progress: now,
        running,
    })
}

/// Whether the updater runs the installer now.
pub fn installing(install_dir: &Path) -> bool {
    run(Some(install_dir))
        .is_some_and(|seen| seen.running && seen.progress.phase == Phase::Installing)
}

/// The file's content, if it is what the updater writes: 256 bytes, of
/// which no more than a few times as many are read.
fn progress(file: &Path) -> Option<Progress> {
    let mut text = String::new();
    // Shared with everyone, for everything, as `File::open` does.
    let opened = std::fs::File::open(file).ok()?;
    opened.take(1024).read_to_string(&mut text).ok()?;
    Progress::parse(&text)
}

/// Whether someone has the file open for writing, which only the updater
/// can (users may read it, no more): opened for a moment in a way that
/// does not go together with a writer.
fn held(file: &Path) -> bool {
    let opened = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(file);
    matches!(opened, Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;

    /// A directory of its own, removed when dropped.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("tsubame-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("updates")).unwrap();
            Dir(dir)
        }

        /// The file as the updater has it: open for writing, others read.
        fn hold(&self, text: &str) -> File {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .share_mode(FILE_SHARE_READ)
                .open(self.0.join("updates").join("progress.txt"))
                .unwrap();
            file.write_all(text.as_bytes()).unwrap();
            file
        }
    }

    /// Opens a file no other handle to which may be there: a scanner of
    /// new files may have it for a moment.
    fn alone(options: &mut OpenOptions, file: &Path) -> File {
        for _ in 0..200 {
            match options.share_mode(0).open(file) {
                Ok(file) => return file,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
            }
        }
        panic!("{} stays in use", file.display());
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const CHECKING: &str = "started 2026-12-25T01:23:45Z\nphase checking\nend\n";
    const INSTALLING: &str = "started 2026-12-25T01:23:45Z\nphase installing\nend\n";
    const ENDED: &str = "started 2026-12-25T01:23:45Z\nphase ended\nend\n";

    /// A run goes on for as long as its file is open, and no longer,
    /// whatever it says.
    #[test]
    fn a_run_goes_on_while_its_file_is_held() {
        let dir = Dir::new("updates-held");
        assert_eq!(run(Some(&dir.0)), None);
        assert_eq!(run(None), None);
        let updater = dir.hold(CHECKING);
        let seen = run(Some(&dir.0)).unwrap();
        assert!(seen.running);
        assert_eq!(seen.progress.phase, Phase::Checking);
        assert!(!installing(&dir.0));
        // The updater is gone, without a word.
        drop(updater);
        let seen = run(Some(&dir.0)).unwrap();
        assert!(!seen.running);
        assert_eq!(seen.progress.phase, Phase::Checking);
        let updater = dir.hold(INSTALLING);
        assert!(installing(&dir.0));
        drop(updater);
        assert!(!installing(&dir.0));
        // It ended, and closes the file a moment later.
        let updater = dir.hold(ENDED);
        assert!(!run(Some(&dir.0)).unwrap().running);
        drop(updater);
        assert!(!run(Some(&dir.0)).unwrap().running);
    }

    /// Looking leaves nothing open: the updater can put a new file in its
    /// place at once.
    #[test]
    fn looking_leaves_the_file_free() {
        let dir = Dir::new("updates-free");
        drop(dir.hold(CHECKING));
        let file = dir.0.join("updates").join("progress.txt");
        for _ in 0..50 {
            run(Some(&dir.0)).unwrap();
            drop(alone(OpenOptions::new().write(true), &file));
        }
    }

    /// Another program that reads the file is not taken for the updater.
    #[test]
    fn a_reader_is_not_taken_for_the_updater() {
        let dir = Dir::new("updates-reader");
        drop(dir.hold(CHECKING));
        let file = dir.0.join("updates").join("progress.txt");
        for share in [FILE_SHARE_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, 7] {
            let reader = OpenOptions::new()
                .read(true)
                .share_mode(share)
                .open(&file)
                .unwrap();
            assert!(!run(Some(&dir.0)).unwrap().running, "{share}");
            drop(reader);
        }
        // One that shares it with nobody: nothing can be read.
        let reader = alone(OpenOptions::new().read(true), &file);
        assert_eq!(run(Some(&dir.0)), None);
        drop(reader);
    }

    #[test]
    fn times_are_the_machines() {
        let local = local_time("2026-12-25T01:23:45Z").unwrap();
        assert_eq!(local.len(), "2026-12-25 10:23".len(), "{local}");
        assert!(local.starts_with("2026-12-2"), "{local}");
        assert_eq!(local_time("2026-13-25T01:23:45Z"), None);
        assert_eq!(local_time("soon"), None);
    }
}
