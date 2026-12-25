//! Private files on Unix: ownership and permission bits.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::StoreError;
use crate::transport::effective_uid;

pub(super) fn default_path() -> Option<PathBuf> {
    let home = || {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
    };
    if cfg!(target_os = "macos") {
        return Some(super::macos_data_dir(&home()?, None));
    }
    match std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        Some(data) if data.is_absolute() => Some(data.join("tsubame")),
        _ => Some(home()?.join(".local/share/tsubame")),
    }
}

/// The home folder of the user this process runs as, from the user
/// database (`getpwuid_r`), not from `$HOME`: the folder the system's own
/// frameworks take, whatever the environment says.
#[allow(unsafe_code)]
pub(super) fn account_home() -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;

    let mut size = 4096;
    while size <= 1 << 20 {
        let mut buffer = vec![0u8; size];
        // SAFETY: an all-zero `passwd` is a valid value for the call to
        // fill in (pointers null, numbers zero).
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: `entry` and `found` are valid places to write; `buffer`
        // is writable for the length passed, and the strings `entry` points
        // to live in it until it is dropped, after they are copied.
        let rc = unsafe {
            libc::getpwuid_r(
                effective_uid(),
                &raw mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &raw mut found,
            )
        };
        if rc == libc::ERANGE {
            size *= 4;
            continue;
        }
        if rc != 0 || found.is_null() || entry.pw_dir.is_null() {
            return None;
        }
        // SAFETY: a non-null `pw_dir` is a NUL-terminated string in `buffer`.
        let dir = unsafe { CStr::from_ptr(entry.pw_dir) };
        let home = PathBuf::from(std::ffi::OsStr::from_bytes(dir.to_bytes()));
        return home.is_absolute().then_some(home);
    }
    None
}

/// Whether this process has only ever had the one thread that asks: then
/// no other can read the environment while it is changed.
#[allow(unsafe_code)]
fn one_thread() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            /// `<pthread.h>` (Darwin): non-zero once the process has made a
            /// second thread.
            fn pthread_is_threaded_np() -> std::ffi::c_int;
        }
        // SAFETY: takes no argument and reads a flag of the thread library.
        unsafe { pthread_is_threaded_np() == 0 }
    }
    #[cfg(not(target_os = "macos"))]
    {
        fs::read_dir("/proc/self/task").is_ok_and(|threads| threads.count() == 1)
    }
}

/// Sets `$HOME` to the account's home folder ([`account_home`]) and removes
/// the variables `drop`. See [`super::pin_home`].
#[allow(unsafe_code)]
pub(super) fn pin_home(drop: &[&str]) -> Result<PathBuf, StoreError> {
    if !one_thread() {
        return Err(StoreError::Untrusted(
            "the environment is changed only while the process has a single thread",
        ));
    }
    let home = account_home().ok_or(StoreError::Untrusted(
        "the user database names no home folder for this user",
    ))?;
    // SAFETY: this process has no thread but this one (checked above), and
    // this one makes none meanwhile, so nothing else reads or writes the
    // environment while it is changed.
    unsafe {
        std::env::set_var("HOME", &home);
        for name in drop {
            std::env::remove_var(name);
        }
    }
    Ok(home)
}

pub(super) fn open_dir(path: &Path) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(StoreError::Io(e)),
    }
    // symlink_metadata: a symbolic link in the directory's place is itself
    // the finding, so it must not be followed.
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_dir() {
        return Err(StoreError::Untrusted(
            "the data directory is not a directory",
        ));
    }
    if meta.uid() != effective_uid() {
        return Err(StoreError::Untrusted(
            "the data directory belongs to another user",
        ));
    }
    if meta.mode() & 0o077 != 0 {
        // The user's own directory, open wider than it should be (created
        // by hand, or restored from a backup): close it.
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub(super) fn read_file(path: &Path, max_bytes: usize) -> Result<Option<Vec<u8>>, StoreError> {
    // O_NOFOLLOW: a symbolic link is not followed (the open fails).
    // O_NONBLOCK: opening a FIFO somebody put there does not hang.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match file {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return Err(StoreError::Untrusted("the file is a symbolic link"));
        }
        Err(e) => return Err(StoreError::Io(e)),
    };
    // About the file that was opened, not about whatever the name refers to
    // by now.
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(StoreError::Untrusted("the file is not a regular file"));
    }
    if meta.uid() != effective_uid() {
        return Err(StoreError::Untrusted("the file belongs to another user"));
    }
    if meta.mode() & 0o077 != 0 {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    if meta.len() > max_bytes as u64 {
        return Err(StoreError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // The file can grow between the check and the read.
    file.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(StoreError::TooLarge);
    }
    Ok(Some(bytes))
}

/// Writes `bytes` as the new file `path`; `unbacked`: marked first so
/// that backups leave it out (macOS). Whether it was marked, if asked:
/// `false` if the file system keeps no such mark (no extended
/// attributes), which does not stop the write: the data matters more.
pub(super) fn write_file(path: &Path, bytes: &[u8], unbacked: bool) -> Result<bool, StoreError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let marked = !unbacked || mark_unbacked(&file).is_ok();
    file.write_all(bytes)?;
    // On disk before the rename makes it the file: otherwise a crash could
    // leave the new name pointing at data that was never written.
    file.sync_all()?;
    Ok(marked)
}

/// [`write_file`] without waiting for the disk.
pub(super) fn write_file_soon(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    Ok(file.write_all(bytes)?)
}

pub(super) fn replace(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// The extended attribute by which Time Machine leaves an item out of its
/// backups wherever it is: what `tmutil addexclusion` (without `-p`) and
/// Foundation's "excluded from backup" resource value set.
#[cfg(target_os = "macos")]
const EXCLUDE_ITEM: &std::ffi::CStr = c"com.apple.metadata:com_apple_backup_excludeItem";

/// Its value: the string `com.apple.backupd` as a binary property list,
/// byte for byte what `tmutil addexclusion` writes.
#[cfg(target_os = "macos")]
const EXCLUDE_VALUE: &[u8] = b"bplist00\x5f\x10\x11com.apple.backupd\x08\
    \x00\x00\x00\x00\x00\x00\x01\x01\
    \x00\x00\x00\x00\x00\x00\x00\x01\
    \x00\x00\x00\x00\x00\x00\x00\x00\
    \x00\x00\x00\x00\x00\x00\x00\x1c";

/// Marks the open `file` so that backups leave it out.
fn mark_unbacked(file: &File) -> io::Result<()> {
    #[cfg(test)]
    if tests::MARK_FAILS.with(std::cell::Cell::get) {
        return Err(io::Error::from_raw_os_error(libc::ENOTSUP));
    }
    set_mark(file)
}

/// Marks the open `file` so that Time Machine leaves it out (macOS).
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn set_mark(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is open and owned by `file`; the name is a
    // NUL-terminated string and the value a slice of the length given,
    // both outliving the call.
    let rc = unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            EXCLUDE_ITEM.as_ptr(),
            EXCLUDE_VALUE.as_ptr().cast(),
            EXCLUDE_VALUE.len(),
            0,
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Nothing marks a file for every backup program on Linux.
#[cfg(not(target_os = "macos"))]
fn set_mark(_file: &File) -> io::Result<()> {
    Ok(())
}

/// Opens `path` to look at or mark it: not through a symbolic link, and
/// only a regular file of the user's. `None` if there is no such file.
fn open_own(path: &Path) -> Result<Option<File>, StoreError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match file {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return Err(StoreError::Untrusted("the file is a symbolic link"));
        }
        Err(e) => return Err(StoreError::Io(e)),
    };
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(StoreError::Untrusted("the file is not a regular file"));
    }
    if meta.uid() != effective_uid() {
        return Err(StoreError::Untrusted("the file belongs to another user"));
    }
    Ok(Some(file))
}

pub(super) fn exclude_from_backups(path: &Path) -> Result<bool, StoreError> {
    match open_own(path)? {
        Some(file) => {
            mark_unbacked(&file)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(super) fn is_excluded_from_backups(path: &Path) -> Result<bool, StoreError> {
    use std::os::fd::AsRawFd;
    let Some(file) = open_own(path)? else {
        return Ok(false);
    };
    let mut value = [0u8; 128];
    // SAFETY: the descriptor is open and owned by `file`; the name is
    // NUL-terminated; the buffer is writable for the length given.
    let n = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            EXCLUDE_ITEM.as_ptr(),
            value.as_mut_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if n < 0 {
        let e = io::Error::last_os_error();
        return if e.raw_os_error() == Some(libc::ENOATTR) {
            Ok(false)
        } else {
            Err(StoreError::Io(e))
        };
    }
    Ok(value.get(..n as usize) == Some(EXCLUDE_VALUE))
}

#[cfg(not(target_os = "macos"))]
pub(super) fn is_excluded_from_backups(path: &Path) -> Result<bool, StoreError> {
    open_own(path).map(|_| false)
}

/// Opens, creating it if need be, the file `path` and locks it for this
/// process alone (`flock`), waiting at most `wait` for another to let go.
/// `None` if it did not in that time. The lock goes with the file when it
/// is closed, and with the process.
#[allow(unsafe_code)]
pub(super) fn lock_file(
    path: &Path,
    wait: std::time::Duration,
) -> Result<Option<File>, StoreError> {
    use std::os::fd::AsRawFd;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match file {
        Ok(file) => file,
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return Err(StoreError::Untrusted("the file is a symbolic link"));
        }
        Err(e) => return Err(StoreError::Io(e)),
    };
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(StoreError::Untrusted("the file is not a regular file"));
    }
    if meta.uid() != effective_uid() {
        return Err(StoreError::Untrusted("the file belongs to another user"));
    }
    let deadline = std::time::Instant::now() + wait;
    loop {
        // SAFETY: the descriptor is open and owned by `file` for the call.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Ok(Some(file));
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EWOULDBLOCK) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Some(libc::EWOULDBLOCK) => return Ok(None),
            Some(libc::EINTR) => {}
            _ => return Err(StoreError::Io(e)),
        }
    }
}

/// Makes the rename itself durable. Best effort: the data is safe either
/// way, a crash right now could only bring the old file back.
pub(super) fn sync_dir(dir: &Path) {
    if let Ok(dir) = File::open(dir) {
        let _ = dir.sync_all();
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PrivateDir, StoreError};
    use std::cell::Cell;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::PathBuf;

    thread_local! {
        /// Tests: the backup mark fails on this thread, as it does on a
        /// file system without extended attributes.
        pub(super) static MARK_FAILS: Cell<bool> = const { Cell::new(false) };
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tsubame-store-unix-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mode(path: &std::path::Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o777
    }

    #[test]
    fn the_directory_and_its_files_are_closed_to_others() {
        let root = scratch("modes");
        let dir = PrivateDir::open(root.join("data")).unwrap();
        assert_eq!(mode(dir.path()), 0o700);
        dir.write("user-dictionary.tsv", b"x").unwrap();
        assert_eq!(mode(&dir.path().join("user-dictionary.tsv")), 0o600);
        // Replacing keeps it that way.
        dir.write("user-dictionary.tsv", b"y").unwrap();
        assert_eq!(mode(&dir.path().join("user-dictionary.tsv")), 0o600);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wider_permissions_are_narrowed() {
        let root = scratch("narrow");
        let path = root.join("data");
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(path.join("learning.tsv"), b"x").unwrap();
        fs::set_permissions(path.join("learning.tsv"), fs::Permissions::from_mode(0o644)).unwrap();
        let dir = PrivateDir::open(&path).unwrap();
        assert_eq!(mode(&path), 0o700);
        assert_eq!(dir.read("learning.tsv", 10).unwrap().unwrap(), b"x");
        assert_eq!(mode(&path.join("learning.tsv")), 0o600);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn symbolic_links_are_not_followed() {
        let root = scratch("links");
        let elsewhere = root.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("secret"), b"not ours to read").unwrap();

        // In the directory's place.
        symlink(&elsewhere, root.join("data")).unwrap();
        assert!(matches!(
            PrivateDir::open(root.join("data")),
            Err(StoreError::Untrusted(_))
        ));

        // In a file's place: not read, and replaced rather than written
        // through.
        let dir = PrivateDir::open(root.join("real")).unwrap();
        symlink(elsewhere.join("secret"), dir.path().join("learning.tsv")).unwrap();
        assert!(matches!(
            dir.read("learning.tsv", 100),
            Err(StoreError::Untrusted(_))
        ));
        dir.write("learning.tsv", b"new").unwrap();
        assert_eq!(
            fs::read(elsewhere.join("secret")).unwrap(),
            b"not ours to read"
        );
        assert_eq!(dir.read("learning.tsv", 100).unwrap().unwrap(), b"new");

        // Not a regular file.
        fs::create_dir(dir.path().join("user-dictionary.tsv")).unwrap();
        assert!(dir.read("user-dictionary.tsv", 100).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    /// A file that backups are to leave out is marked as Time Machine's
    /// own exclusion marks it, from its first byte, and keeps the mark when
    /// it is written again; an ordinary file is not marked. Elsewhere than
    /// on macOS nothing is marked, and nothing fails.
    #[test]
    fn a_file_kept_out_of_backups_is_marked_so() {
        let root = scratch("backups");
        let dir = PrivateDir::open(root.join("data")).unwrap();
        assert!(
            dir.write_excluded_from_backups("input-history.tsv", b"x")
                .unwrap()
        );
        dir.write("learning.tsv", b"y").unwrap();
        let macos = cfg!(target_os = "macos");
        assert_eq!(
            dir.is_excluded_from_backups("input-history.tsv").unwrap(),
            macos
        );
        assert!(!dir.is_excluded_from_backups("learning.tsv").unwrap());
        assert!(
            dir.write_excluded_from_backups("input-history.tsv", b"xx")
                .unwrap()
        );
        assert_eq!(
            dir.is_excluded_from_backups("input-history.tsv").unwrap(),
            macos
        );
        assert_eq!(dir.read("input-history.tsv", 10).unwrap().unwrap(), b"xx");
        assert_eq!(mode(&dir.path().join("input-history.tsv")), 0o600);

        // A file written before it was to be left out, marked afterwards.
        assert!(dir.exclude_from_backups("learning.tsv").unwrap());
        assert_eq!(dir.is_excluded_from_backups("learning.tsv").unwrap(), macos);
        assert!(!dir.exclude_from_backups("no-such-file.tsv").unwrap());
        assert!(!dir.is_excluded_from_backups("no-such-file.tsv").unwrap());
        // Not through a link.
        symlink(dir.path().join("learning.tsv"), dir.path().join("link.tsv")).unwrap();
        assert!(matches!(
            dir.exclude_from_backups("link.tsv"),
            Err(StoreError::Untrusted(_))
        ));

        // macOS: Time Machine agrees.
        #[cfg(target_os = "macos")]
        if std::path::Path::new("/usr/bin/tmutil").exists() {
            let out = std::process::Command::new("/usr/bin/tmutil")
                .arg("isexcluded")
                .arg(dir.path().join("input-history.tsv"))
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            eprintln!("tmutil isexcluded: {text}");
            let excluded = |name: &str| {
                text.lines()
                    .any(|line| line.contains("[Excluded]") && line.ends_with(name))
            };
            assert!(excluded("input-history.tsv"), "{text}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// Where the mark cannot be set (a file system without extended
    /// attributes), the file is written all the same, whole and closed to
    /// others, and the write says that it is not marked.
    #[test]
    fn a_file_is_written_where_it_cannot_be_marked() {
        let root = scratch("no-mark");
        let dir = PrivateDir::open(root.join("data")).unwrap();
        dir.write("input-history.tsv", b"before").unwrap();
        MARK_FAILS.with(|fails| fails.set(true));
        let written = dir.write_excluded_from_backups("input-history.tsv", b"after");
        MARK_FAILS.with(|fails| fails.set(false));
        assert!(!written.unwrap(), "not marked");
        assert_eq!(
            dir.read("input-history.tsv", 10).unwrap().as_deref(),
            Some(&b"after"[..])
        );
        assert_eq!(mode(&dir.path().join("input-history.tsv")), 0o600);
        assert!(!dir.is_excluded_from_backups("input-history.tsv").unwrap());
        // Nothing is left behind.
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["input-history.tsv"]);
        let _ = fs::remove_dir_all(&root);
    }

    /// The mark is the binary property list of one string,
    /// `com.apple.backupd`: its header, the string, an offset table of one
    /// entry pointing at it, and the trailer that says where that table
    /// is.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_mark_is_the_binary_property_list_tmutil_writes() {
        let value = super::EXCLUDE_VALUE;
        assert_eq!(value.len(), 61);
        assert_eq!(&value[..8], b"bplist00");
        assert_eq!(&value[8..11], &[0x5f, 0x10, 17]);
        assert_eq!(&value[11..28], b"com.apple.backupd");
        assert_eq!(value[28], 8, "the offset of the one object");
        let trailer = &value[29..];
        assert_eq!(trailer.len(), 32);
        assert_eq!(&trailer[6..8], &[1, 1], "offset and reference sizes");
        assert_eq!(&trailer[8..16], &1u64.to_be_bytes(), "one object");
        assert_eq!(&trailer[16..24], &0u64.to_be_bytes(), "the top object");
        assert_eq!(&trailer[24..32], &28u64.to_be_bytes(), "the offset table");
    }
}
