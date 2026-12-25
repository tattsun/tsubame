//! Private files on Windows: an owner check, a protected access-control
//! list, and an integrity label that keeps sandboxed processes from reading.
//!
//! Every `unsafe` block in this file is a call into the Windows API; each
//! says what makes it sound.

use std::ffi::c_void;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    GetNamedSecurityInfoW, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, EqualSid, GetSecurityDescriptorDacl, GetSecurityDescriptorSacl,
    LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSID,
};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

use super::StoreError;
use crate::transport::windows::{SecurityDescriptor, own_sid};

pub(super) fn default_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("tsubame"))
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path contains a NUL",
        ));
    }
    Ok(wide.into_iter().chain([0]).collect())
}

/// The descriptor of a private directory: owned by the user, with a
/// protected list whose one entry gives the user full control and is
/// inherited by the files (`OI`) and folders (`CI`) inside.
///
/// And a medium integrity label that forbids reading and writing from
/// below (`NRNW`), inherited the same way. The access list alone admits
/// every process of the user, and a process at low integrity (a browser's
/// sandbox, for one) is a process of the user: without the label it could
/// read the user dictionary and what was learned straight from the files,
/// whatever the host refuses it. Windows' default label for a file forbids
/// writing from below, not reading. (AppContainers are not on the access
/// list at all.)
fn descriptor(sid: &str) -> io::Result<SecurityDescriptor> {
    SecurityDescriptor::from_sddl(&format!(
        "O:{sid}D:P(A;OICI;FA;;;{sid})S:(ML;OICI;NRNW;;;ME)"
    ))
}

/// The SID of the local Administrators group, `S-1-5-32-544`, in binary
/// form: revision 1, two sub-authorities, authority 5, then 32 and 544.
const ADMINISTRATORS: [u8; 16] = [1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 0x02, 0, 0];

/// Whether the object at `path` is owned by the user with binary SID `sid`,
/// or by the Administrators group.
///
/// The group is accepted because it is what Windows records as the owner of
/// anything an *elevated* process of the user creates, and because refusing
/// it would protect nothing: an administrator can take any file. What the
/// check is for is another ordinary user who created the directory first
/// and, as its owner, could open it again later.
fn owned_by(path: &[u16], sid: &[u8]) -> io::Result<bool> {
    let mut owner: PSID = ptr::null_mut();
    let mut descriptor: *mut c_void = ptr::null_mut();
    // SAFETY: `path` is NUL-terminated; the two out-parameters are valid for
    // writes and the others may be null when their information is not asked
    // for.
    let status = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &raw mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    // SAFETY: on success `owner` points into `descriptor`, which is alive
    // until the LocalFree below; `sid` and `ADMINISTRATORS` hold complete
    // SIDs. EqualSid only reads its arguments. The descriptor is freed
    // exactly once.
    let same = unsafe {
        let same = !owner.is_null()
            && (EqualSid(owner, sid.as_ptr().cast_mut().cast()) != 0
                || EqualSid(owner, ADMINISTRATORS.as_ptr().cast_mut().cast()) != 0);
        LocalFree(descriptor);
        same
    };
    Ok(same)
}

/// Gives the directory at `path`, and what is in it, the integrity label in
/// `descriptor`.
fn set_label(path: &[u16], descriptor: &SecurityDescriptor) -> io::Result<()> {
    let mut present = 0;
    let mut defaulted = 0;
    let mut sacl: *mut ACL = ptr::null_mut();
    // SAFETY: `descriptor` owns a valid self-relative security descriptor;
    // the out-parameters are valid for writes.
    let ok = unsafe {
        GetSecurityDescriptorSacl(
            descriptor.as_ptr(),
            &raw mut present,
            &raw mut sacl,
            &raw mut defaulted,
        )
    };
    if ok == 0 || present == 0 || sacl.is_null() {
        return Err(io::Error::other("the descriptor has no label"));
    }
    // SAFETY: `path` is NUL-terminated; `sacl` points into `descriptor`,
    // which outlives the call; owner, group and DACL are not being set, so
    // null is allowed for them. Only the label is set
    // (LABEL_SECURITY_INFORMATION), which needs no privilege for a label
    // at or below the caller's own level; the inheritable label is passed
    // on to the files already in the directory.
    let status = unsafe {
        SetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            sacl,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}

/// Replaces the access-control list of the directory at `path` by the one in
/// `descriptor`, protected from inheritance.
fn set_access(path: &[u16], descriptor: &SecurityDescriptor) -> io::Result<()> {
    let mut present = 0;
    let mut defaulted = 0;
    let mut acl: *mut ACL = ptr::null_mut();
    // SAFETY: `descriptor` owns a valid self-relative security descriptor;
    // the out-parameters are valid for writes.
    let ok = unsafe {
        GetSecurityDescriptorDacl(
            descriptor.as_ptr(),
            &raw mut present,
            &raw mut acl,
            &raw mut defaulted,
        )
    };
    if ok == 0 || present == 0 || acl.is_null() {
        return Err(io::Error::other("the descriptor has no access list"));
    }
    // SAFETY: `path` is NUL-terminated; `acl` points into `descriptor`,
    // which outlives the call; owner, group and SACL are not being set, so
    // null is allowed for them.
    let status = unsafe {
        SetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl,
            ptr::null(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}

pub(super) fn open_dir(path: &Path) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (sid, sid_string) = own_sid()?;
    let descriptor = descriptor(&sid_string)?;
    let wide = wide_path(path)?;
    let attributes = descriptor.attributes();
    // SAFETY: `wide` is NUL-terminated and `attributes` points to a valid
    // security descriptor that outlives the call.
    let created = unsafe { CreateDirectoryW(wide.as_ptr(), &raw const attributes) } != 0;
    if created {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_ALREADY_EXISTS as i32) {
        return Err(StoreError::Io(error));
    }
    // Something is there already. A link or a junction in the directory's
    // place is itself the finding, so it is not followed.
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(StoreError::Untrusted(
            "the data directory is not a directory",
        ));
    }
    if !owned_by(&wide, &sid)? {
        return Err(StoreError::Untrusted(
            "the data directory belongs to another user",
        ));
    }
    // The user's own directory, whatever access it had: close it.
    set_access(&wide, &descriptor)?;
    // And label it: a directory that was not created above may have no
    // label. Not a reason to refuse it if that fails: Windows refuses to
    // replace a label above the caller's own level (which nothing of
    // tsubame sets), and the directory is no more open than it was. The
    // host's tests check that a directory it creates is labelled.
    let _ = set_label(&wide, &descriptor);
    Ok(())
}

pub(super) fn read_file(path: &Path, max_bytes: usize) -> Result<Option<Vec<u8>>, StoreError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(StoreError::Io(e)),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(StoreError::Untrusted("the file is not a regular file"));
    }
    let (sid, _) = own_sid()?;
    if !owned_by(&wide_path(path)?, &sid)? {
        return Err(StoreError::Untrusted("the file belongs to another user"));
    }
    if meta.len() > max_bytes as u64 {
        return Err(StoreError::TooLarge);
    }
    let file = match OpenOptions::new().read(true).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(StoreError::Io(e)),
    };
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // The file can grow between the check and the read.
    file.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(StoreError::TooLarge);
    }
    Ok(Some(bytes))
}

/// `_unbacked`: macOS marks such a file for Time Machine; Windows has no
/// such mark that every backup program follows, so nothing is done here.
pub(super) fn write_file(path: &Path, bytes: &[u8], _unbacked: bool) -> Result<bool, StoreError> {
    // The new file takes its access-control list from the directory.
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(true)
}

/// [`write_file`] without waiting for the disk.
pub(super) fn write_file_soon(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    Ok(file.write_all(bytes)?)
}

/// Nothing to mark on Windows (see [`write_file`]).
pub(super) fn exclude_from_backups(path: &Path) -> Result<bool, StoreError> {
    Ok(path.is_file())
}

pub(super) fn is_excluded_from_backups(_path: &Path) -> Result<bool, StoreError> {
    Ok(false)
}

/// Renames `from` over `to`.
///
/// Windows refuses while another process has `to` open without sharing
/// deletion (a virus scanner or a backup reading it, typically for
/// milliseconds), so this tries a few times before giving up. The caller
/// keeps the old file in that case and tries again at its next save.
pub(super) fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && attempt < 5 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(20 * attempt));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Opens, creating it if need be, the file `path` and holds it for this
/// process alone: opened sharing nothing, which no other process can do
/// while it is open. Waits at most `wait` for another to close it; `None`
/// if it did not in that time.
pub(super) fn lock_file(path: &Path, wait: Duration) -> Result<Option<fs::File>, StoreError> {
    use std::os::windows::fs::OpenOptionsExt;
    /// ERROR_SHARING_VIOLATION: another process has the file open.
    const SHARING_VIOLATION: i32 = 32;
    if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err(StoreError::Untrusted("the file is not a regular file"));
    }
    let deadline = std::time::Instant::now() + wait;
    loop {
        // The new file takes its access-control list from the directory.
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(path);
        match opened {
            Ok(file) => return Ok(Some(file)),
            Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => {
                if std::time::Instant::now() >= deadline {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(StoreError::Io(e)),
        }
    }
}

/// NTFS records a rename in its journal; there is no directory to flush.
pub(super) fn sync_dir(_dir: &Path) {}

#[cfg(test)]
mod tests {
    use super::super::PrivateDir;
    use super::*;
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, GetAce, GetSidSubAuthority, GetSidSubAuthorityCount,
        SYSTEM_MANDATORY_LABEL_ACE,
    };

    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const SYSTEM_MANDATORY_LABEL_ACE_TYPE: u8 = 0x11;
    const FILE_ALL_ACCESS: u32 = 0x001f_01ff;
    /// Medium integrity, forbidding reading and writing from below.
    const MEDIUM_NO_READ_NO_WRITE_UP: (u32, u32) = (0x2000, 0x3);

    /// The integrity label of `path`: its level and its policy (1 forbids
    /// writing from below, 2 reading, 4 executing), if it has one.
    fn label_of(path: &Path) -> Option<(u32, u32)> {
        let wide = wide_path(path).unwrap();
        let mut sacl: *mut ACL = ptr::null_mut();
        let mut descriptor: *mut c_void = ptr::null_mut();
        // SAFETY: as in `owned_by`, asking for the label instead.
        let status = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &raw mut sacl,
                &raw mut descriptor,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        let mut found = None;
        // SAFETY: `sacl` (if not null) points into `descriptor`, alive until
        // the LocalFree below; GetAce returns entries inside it; a label
        // entry has the layout of SYSTEM_MANDATORY_LABEL_ACE with its SID
        // at SidStart, and an integrity SID has one sub-authority.
        unsafe {
            if !sacl.is_null() {
                for index in 0..u32::from((*sacl).AceCount) {
                    let mut ace: *mut c_void = ptr::null_mut();
                    assert_ne!(GetAce(sacl, index, &raw mut ace), 0);
                    let ace = ace.cast::<SYSTEM_MANDATORY_LABEL_ACE>();
                    if (*ace).Header.AceType != SYSTEM_MANDATORY_LABEL_ACE_TYPE {
                        continue;
                    }
                    let sid: PSID = (&raw mut (*ace).SidStart).cast();
                    let count = u32::from(*GetSidSubAuthorityCount(sid));
                    let level = *GetSidSubAuthority(sid, count - 1);
                    found = Some((level, (*ace).Mask));
                }
            }
            LocalFree(descriptor);
        }
        found
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tsubame-store-windows-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The entries of the access-control list of `path`: for each, whether
    /// it is an allow entry for the user with SID `sid`, and its access
    /// mask.
    fn access_entries(path: &Path, sid: &[u8]) -> Vec<(bool, u32)> {
        let wide = wide_path(path).unwrap();
        let mut acl: *mut ACL = ptr::null_mut();
        let mut descriptor: *mut c_void = ptr::null_mut();
        // SAFETY: as in `owned_by`, asking for the access list instead.
        let status = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &raw mut acl,
                ptr::null_mut(),
                &raw mut descriptor,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
        assert!(
            !acl.is_null(),
            "a file without an access list is open to all"
        );
        let mut entries = Vec::new();
        // SAFETY: `acl` points into `descriptor`, alive until the LocalFree
        // below. GetAce returns a pointer to an entry inside it for every
        // index below AceCount; an allow entry has the layout of
        // ACCESS_ALLOWED_ACE, with its SID starting at SidStart.
        unsafe {
            for index in 0..u32::from((*acl).AceCount) {
                let mut ace: *mut c_void = ptr::null_mut();
                assert_ne!(GetAce(acl, index, &raw mut ace), 0);
                let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
                let allow = (*ace).Header.AceType == ACCESS_ALLOWED_ACE_TYPE;
                let who: PSID = (&raw mut (*ace).SidStart).cast();
                let ours = allow && EqualSid(who, sid.as_ptr().cast_mut().cast()) != 0;
                entries.push((ours, (*ace).Mask));
            }
            LocalFree(descriptor);
        }
        entries
    }

    #[test]
    fn only_the_user_is_on_the_access_list() {
        let root = scratch("acl");
        let (sid, _) = own_sid().unwrap();
        let dir = PrivateDir::open(root.join("data")).unwrap();
        assert_eq!(access_entries(dir.path(), &sid), [(true, FILE_ALL_ACCESS)]);
        dir.write("learning.tsv", b"x").unwrap();
        dir.write("learning.tsv", b"y").unwrap();
        // Inherited by the file, and by its replacement.
        assert_eq!(
            access_entries(&dir.path().join("learning.tsv"), &sid),
            [(true, FILE_ALL_ACCESS)]
        );
        // So is the label.
        assert_eq!(label_of(dir.path()), Some(MEDIUM_NO_READ_NO_WRITE_UP));
        assert_eq!(
            label_of(&dir.path().join("learning.tsv")),
            Some(MEDIUM_NO_READ_NO_WRITE_UP)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_existing_directory_is_closed() {
        let root = scratch("existing");
        let (sid, _) = own_sid().unwrap();
        // Created the ordinary way: it inherits whatever the temporary
        // directory grants, which is more than one entry.
        let path = root.join("data");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("learning.tsv"), b"x").unwrap();
        let dir = PrivateDir::open(&path).unwrap();
        assert_eq!(access_entries(&path, &sid), [(true, FILE_ALL_ACCESS)]);
        assert_eq!(dir.read("learning.tsv", 10).unwrap().unwrap(), b"x");
        // The file that was already there now inherits the closed list,
        // and the label.
        assert_eq!(
            access_entries(&path.join("learning.tsv"), &sid),
            [(true, FILE_ALL_ACCESS)]
        );
        assert_eq!(label_of(&path), Some(MEDIUM_NO_READ_NO_WRITE_UP));
        assert_eq!(
            label_of(&path.join("learning.tsv")),
            Some(MEDIUM_NO_READ_NO_WRITE_UP)
        );
        let _ = fs::remove_dir_all(&root);
    }
}
