//! The download directory, `updates` in the installation directory, and
//! the files in it (docs/updater.md, "Where it downloads to").
//!
//! The installation directory is in Program Files, where users can create
//! nothing; the updater still refuses it, and `updates`, if either is a
//! link (a reparse point) or owned by anyone but the system account or
//! the administrators, and gives `updates` its own access list on every
//! run: all of it for the system account and administrators, reading for
//! users (the settings program shows the state). An installer is held
//! open against writes and deletion from the moment its SHA-256 is checked
//! until `msiexec` has finished with it.

use super::cng::Hasher;
use super::http::{Got, Session};
use super::wide;
use crate::manifest::Installer;
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, IsWellKnownSid,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, READ_CONTROL, WRITE_DAC,
};

/// The access list of `updates`: the system account and administrators
/// all, users read; protected (nothing inherited).
const UPDATES_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FR;;;BU)";

/// A security descriptor made from SDDL, freed when dropped.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    fn from_sddl(sddl: &str) -> Result<Descriptor, String> {
        let text = wide(sddl);
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: NUL-terminated SDDL; Windows allocates the result.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err("the access list could not be made".into());
        }
        Ok(Descriptor(descriptor))
    }

    fn dacl(&self) -> *mut ACL {
        let (mut present, mut defaulted) = (0, 0);
        let mut dacl: *mut ACL = null_mut();
        // SAFETY: a descriptor Windows made above.
        unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut defaulted) };
        dacl
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by Windows with LocalAlloc, freed once.
        unsafe { LocalFree(self.0 as HLOCAL) };
    }
}

/// Opens a directory itself (not what a link points to), for reading its
/// attributes and access list and, with `change`, writing the latter.
fn open_directory(path: &Path, change: bool) -> Result<File, String> {
    let access = READ_CONTROL | FILE_READ_ATTRIBUTES | if change { WRITE_DAC } else { 0 };
    OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| format!("{} cannot be opened ({error})", path.display()))
}

/// A directory that is no link and is owned by the system account or the
/// administrators.
fn check_directory(path: &Path, change: bool) -> Result<File, String> {
    let directory = open_directory(path, change)?;
    let metadata = directory
        .metadata()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!(
            "{} is a link; nothing is downloaded there",
            path.display()
        ));
    }
    if !metadata.is_dir() {
        return Err(format!("{} is not a directory", path.display()));
    }
    let mut owner: PSID = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: an open handle with READ_CONTROL; Windows allocates the
    // descriptor the owner points into.
    let status = unsafe {
        GetSecurityInfo(
            directory.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(format!(
            "the owner of {} cannot be read (error {status})",
            path.display()
        ));
    }
    // SAFETY: the owner points into the descriptor, alive until freed below.
    let trusted = unsafe {
        IsWellKnownSid(owner, WinLocalSystemSid) != 0
            || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
    };
    // SAFETY: allocated by GetSecurityInfo, freed once.
    unsafe { LocalFree(descriptor as HLOCAL) };
    if !trusted {
        return Err(format!(
            "{} is owned by someone other than the system or the administrators; nothing is downloaded there",
            path.display()
        ));
    }
    Ok(directory)
}

/// The download directory, made or checked (and its access list set).
pub fn prepare(installation: &Path) -> Result<PathBuf, String> {
    check_directory(installation, false)?;
    let updates = installation.join("updates");
    let descriptor = Descriptor::from_sddl(UPDATES_SDDL)?;
    if fs::symlink_metadata(&updates).is_err() {
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let path = wide(&updates.to_string_lossy());
        // SAFETY: a NUL-terminated path; the descriptor lives until after.
        if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
            return Err(format!(
                "{} cannot be made ({})",
                updates.display(),
                std::io::Error::last_os_error()
            ));
        }
    }
    let directory = check_directory(&updates, true)?;
    // SAFETY: an open handle with WRITE_DAC; the DACL lives in the
    // descriptor until after.
    let status = unsafe {
        SetSecurityInfo(
            directory.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            descriptor.dacl(),
            null(),
        )
    };
    if status != 0 {
        return Err(format!(
            "the access list of {} cannot be set (error {status})",
            updates.display()
        ));
    }
    Ok(updates)
}

/// Held for a whole run, so that two runs never download at once.
pub fn lock(updates: &Path) -> Result<File, String> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(updates.join("lock"))
        .map_err(|_| "another check is running".to_string())
}

/// Reads a small file of the directory (`state.txt`): empty when absent.
pub fn read_text(path: &Path) -> String {
    let mut text = String::new();
    if let Ok(mut file) = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        && file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() < 64 * 1024)
    {
        let _ = file.read_to_string(&mut text);
    }
    text
}

/// Writes a small file of the directory whole: a new file, then renamed
/// over the old one.
pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&new)
        .map_err(|error| format!("{}: {error}", new.display()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("{}: {error}", new.display()))?;
    drop(file);
    fs::rename(&new, path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Appends a line to the updater's log, starting it again past 256 KiB.
pub fn log_line(updates: &Path, line: &str) {
    let path = updates.join("update.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = fs::rename(&path, updates.join("update.old.log"));
    }
    if let Ok(mut file) = OpenOptions::new()
        .append(true)
        .create(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
    {
        let _ = writeln!(file, "{line}");
    }
}

/// An installer, checked and held open: others may read it (msiexec
/// does), nobody may write, rename or delete it while this lives.
#[derive(Debug)]
pub struct Held {
    pub file: File,
    pub path: PathBuf,
}

impl Held {
    pub fn handle(&self) -> *mut c_void {
        self.file.as_raw_handle()
    }
}

/// Removes what earlier runs left: installers and partial downloads.
pub fn clean(updates: &Path) {
    if let Ok(entries) = fs::read_dir(updates) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
            if is_file && (name.ends_with(".msi") || name.ends_with(".part")) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    crate::manifest::hex(bytes)
}

/// Downloads an installer, checks its size and SHA-256 as it arrives, and
/// again through the handle it is then held by.
pub fn download(session: &Session, installer: &Installer, updates: &Path) -> Result<Held, String> {
    clean(updates);
    let part = updates.join(format!("{}.part", installer.name));
    let path = updates.join(&installer.name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&part)
        .map_err(|error| format!("{}: {error}", part.display()))?;
    let mut hasher = Hasher::sha256();
    let got = session.get(&installer.url, installer.size, &mut |chunk| {
        hasher.update(chunk);
        file.write_all(chunk)
            .map_err(|error| format!("writing the installer: {error}"))
    })?;
    file.sync_all()
        .map_err(|error| format!("writing the installer: {error}"))?;
    drop(file);
    let size = match got {
        Got::Body(size) => size,
        Got::NotFound => {
            return Err("the installer the manifest names is not in the release".into());
        }
    };
    if size != installer.size {
        return Err(format!(
            "the installer has {size} bytes, the manifest says {}",
            installer.size
        ));
    }
    let sum = hasher.finish();
    if sum != installer.sha256 {
        return Err(format!(
            "the installer's SHA-256 is {}, the manifest's {}",
            hex(&sum),
            hex(&installer.sha256)
        ));
    }
    fs::rename(&part, &path).map_err(|error| format!("{}: {error}", path.display()))?;
    // From here until msiexec has finished: readable, not writable.
    let mut held = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let metadata = held.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() != installer.size
    {
        return Err("the installer changed after it was checked".into());
    }
    let mut again = Hasher::sha256();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = held.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        again.update(&buffer[..read]);
    }
    if again.finish() != installer.sha256 {
        return Err("the installer changed after it was checked".into());
    }
    Ok(Held { file: held, path })
}
