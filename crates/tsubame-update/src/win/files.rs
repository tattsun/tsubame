//! The download directory, `updates` in the installation directory, and
//! the files in it (docs/updater.md, "The download directory").
//!
//! The installation directory is in Program Files, where users can create
//! nothing; the updater still refuses it, and `updates`, if either is a
//! link (a reparse point) or owned by anyone but the system account or
//! the administrators, and gives `updates` its own access list on every
//! run: the system account and administrators only, inherited by what is
//! made in it, so that no user can open, hold or lock the lock file, the
//! state, the log or an installer. The one exception is `status.txt`,
//! what the settings program shows, written with an access list of its
//! own that lets users read it (they open it by its full path; Windows
//! lets everyone pass through a directory they cannot list). An installer
//! is held open against writes and deletion from the moment its SHA-256
//! is checked until `msiexec` has finished with it.

use super::cng::Hasher;
use super::http::{Got, Session};
use super::wide;
use crate::manifest::Installer;
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    GENERIC_WRITE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
};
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
    CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL, WRITE_DAC,
};

/// The access list of `updates`: the system account and administrators
/// all, nobody else anything; protected (nothing inherited), and handed
/// down to what is made in it.
const UPDATES_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// The access list of `status.txt`: the same, and users read.
pub const STATUS_SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;BU)";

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

/// Windows' error for a file another program has open.
pub const SHARING_VIOLATION: i32 = 32;

/// Held for a whole run, so that two runs never download at once (a file
/// of the directory, which only the system account and administrators can
/// open; no named object, which anyone could take first). The error: its
/// code and what it says.
pub fn lock(updates: &Path) -> Result<File, (i32, String)> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(updates.join("lock"))
        .map_err(|error| (error.raw_os_error().unwrap_or(0), error.to_string()))
}

/// Reads a small file of the directory (`state.txt`): empty when there is
/// none, and an error when there is one that cannot be read whole.
pub fn read_text(path: &Path) -> Result<String, String> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(format!("{} cannot be read ({error})", path.display())),
    };
    let metadata = file
        .metadata()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() > 64 * 1024
    {
        return Err(format!("{} is not a small file", path.display()));
    }
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|error| format!("{} cannot be read ({error})", path.display()))?;
    Ok(text)
}

/// Makes a new file with the access list `sddl`, for writing alone.
fn create_with(path: &Path, sddl: &str) -> Result<File, String> {
    let descriptor = Descriptor::from_sddl(sddl)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let name = wide(&path.to_string_lossy());
    // SAFETY: a NUL-terminated path; the descriptor lives until after.
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(format!(
            "{}: {}",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: a handle CreateFileW just opened, owned by the File from now.
    Ok(unsafe { File::from_raw_handle(handle as _) })
}

/// Writes a small file of the directory whole: a new file, then renamed
/// over the old one. With `sddl`, the file has that access list instead
/// of the directory's.
pub fn write_text(path: &Path, text: &str, sddl: Option<&str>) -> Result<(), String> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut file = match sddl {
        Some(sddl) => create_with(&new, sddl)?,
        None => OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&new)
            .map_err(|error| format!("{}: {error}", new.display()))?,
    };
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

/// Why a download came to nothing.
#[derive(Debug)]
pub enum Failed {
    /// The connection or this computer: may well work next time.
    Trouble(String),
    /// What arrived was refused (not in the release, a wrong size or
    /// SHA-256): counted as a failed installation, so that the same
    /// download is not made every day.
    Refused(String),
}

/// Downloads an installer, checks its size and SHA-256 as it arrives, and
/// again through the handle it is then held by.
pub fn download(session: &Session, installer: &Installer, updates: &Path) -> Result<Held, Failed> {
    fetch(session, installer, updates).map_err(|(refused, why)| {
        if refused {
            Failed::Refused(why)
        } else {
            Failed::Trouble(why)
        }
    })
}

fn fetch(session: &Session, installer: &Installer, updates: &Path) -> Result<Held, (bool, String)> {
    let trouble = |why: String| (false, why);
    let refused = |why: String| (true, why);
    clean(updates);
    let part = updates.join(format!("{}.part", installer.name));
    let path = updates.join(&installer.name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&part)
        .map_err(|error| trouble(format!("{}: {error}", part.display())))?;
    let mut hasher = Hasher::sha256();
    let got = session
        .get(&installer.url, installer.size, &mut |chunk| {
            hasher.update(chunk);
            file.write_all(chunk)
                .map_err(|error| format!("writing the installer: {error}"))
        })
        .map_err(trouble)?;
    file.sync_all()
        .map_err(|error| trouble(format!("writing the installer: {error}")))?;
    drop(file);
    let size = match got {
        Got::Body(size) => size,
        Got::NotFound => {
            return Err(refused(
                "the installer the manifest names is not in the release".into(),
            ));
        }
    };
    if size != installer.size {
        return Err(refused(format!(
            "the installer has {size} bytes, the manifest says {}",
            installer.size
        )));
    }
    let sum = hasher.finish();
    if sum != installer.sha256 {
        return Err(refused(format!(
            "the installer's SHA-256 is {}, the manifest's {}",
            hex(&sum),
            hex(&installer.sha256)
        )));
    }
    fs::rename(&part, &path).map_err(|error| trouble(format!("{}: {error}", path.display())))?;
    hold(path, installer.size, &installer.sha256)
}

/// Opens an installer that is already there and holds it, as a downloaded
/// one is held, if its size and SHA-256 are the manifest's
/// (`verify-release`).
pub fn open_checked(path: &Path, installer: &Installer) -> Result<Held, String> {
    hold(path.to_path_buf(), installer.size, &installer.sha256).map_err(|(refused, why)| {
        if refused {
            "not a plain file with the manifest's size and SHA-256".to_string()
        } else {
            why
        }
    })
}

/// Opens a checked installer again and holds it, from here until msiexec
/// has finished: readable, not writable, not deletable. Hashed again
/// through that handle.
fn hold(path: PathBuf, size: u64, sha256: &[u8]) -> Result<Held, (bool, String)> {
    let mut held = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
        .map_err(|error| (false, format!("{}: {error}", path.display())))?;
    let metadata = held
        .metadata()
        .map_err(|error| (false, error.to_string()))?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() != size
    {
        return Err((true, "the installer changed after it was checked".into()));
    }
    let mut again = Hasher::sha256();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = held
            .read(&mut buffer)
            .map_err(|error| (false, error.to_string()))?;
        if read == 0 {
            break;
        }
        again.update(&buffer[..read]);
    }
    if again.finish().as_slice() != sha256 {
        return Err((true, "the installer changed after it was checked".into()));
    }
    Ok(Held { file: held, path })
}

/// An installer from a file instead of a download (`install-file`, CI's
/// test of an update): copied into the directory, hashed as it is copied,
/// and held as a downloaded one is.
pub fn copy_in(source: &Path, updates: &Path) -> Result<Held, String> {
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| name.to_ascii_lowercase().ends_with(".msi"))
        .ok_or_else(|| format!("{} is not an .msi file", source.display()))?;
    clean(updates);
    let part = updates.join(format!("{name}.part"));
    let path = updates.join(name);
    let mut from = File::open(source).map_err(|error| format!("{}: {error}", source.display()))?;
    let mut to = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&part)
        .map_err(|error| format!("{}: {error}", part.display()))?;
    let mut hasher = Hasher::sha256();
    let mut buffer = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let read = from
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", source.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        to.write_all(&buffer[..read])
            .map_err(|error| format!("{}: {error}", part.display()))?;
        size += read as u64;
    }
    to.sync_all()
        .map_err(|error| format!("{}: {error}", part.display()))?;
    drop(to);
    fs::rename(&part, &path).map_err(|error| format!("{}: {error}", path.display()))?;
    hold(path, size, &hasher.finish()).map_err(|(_, why)| why)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The updater's own hold, without msiexec: while it lasts, the
    /// installer can be read (msiexec reads it) and not written, renamed or
    /// deleted; once it ends, it can be written again. (CI's test of an
    /// update probes the hold while msiexec runs, when msiexec's own handle
    /// could be what refuses a writer.)
    #[test]
    fn a_held_installer_refuses_writers_until_it_is_released() {
        let dir = std::env::temp_dir().join(format!("tsubame-update-hold-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let updates = dir.join("updates");
        fs::create_dir_all(&updates).unwrap();
        let source = dir.join("tsubame-test.msi");
        fs::write(&source, b"an installer").unwrap();

        let held = copy_in(&source, &updates).unwrap();
        let path = held.path.clone();
        assert_eq!(path, updates.join("tsubame-test.msi"));
        assert!(!updates.join("tsubame-test.msi.part").exists());
        assert_eq!(fs::read(&path).unwrap(), b"an installer");
        let writer = OpenOptions::new().write(true).open(&path);
        assert_eq!(
            writer.map(drop).map_err(|error| error.raw_os_error()),
            Err(Some(SHARING_VIOLATION))
        );
        assert!(fs::remove_file(&path).is_err());
        assert!(fs::rename(&path, dir.join("moved.msi")).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"an installer");

        drop(held);
        let mut writer = OpenOptions::new().write(true).open(&path).unwrap();
        writer.write_all(b"changed").unwrap();
        drop(writer);
        clean(&updates);
        assert!(!path.exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
