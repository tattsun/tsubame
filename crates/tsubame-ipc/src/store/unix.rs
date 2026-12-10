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
        return Some(home()?.join("Library/Application Support/tsubame"));
    }
    match std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        Some(data) if data.is_absolute() => Some(data.join("tsubame")),
        _ => Some(home()?.join(".local/share/tsubame")),
    }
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

pub(super) fn write_file(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    file.write_all(bytes)?;
    // On disk before the rename makes it the file: otherwise a crash could
    // leave the new name pointing at data that was never written.
    file.sync_all()?;
    Ok(())
}

pub(super) fn replace(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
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
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::PathBuf;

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
}
