//! Files that only the user may read: where the engine host keeps the user
//! dictionary and what it has learned.
//!
//! What a person types is theirs. The host therefore keeps its files in a
//! directory that the operating system closes to every other user, and
//! checks that this is so every time it opens the directory:
//!
//! * **Unix (macOS, Linux):** the directory must be a real directory (not a
//!   symbolic link) owned by the user. It is created with mode `0700`, and a
//!   directory found with wider permissions is narrowed to that before it is
//!   used. Files are created with mode `0600`; a file that is not a regular
//!   file owned by the user is not read.
//! * **Windows:** the directory must be owned by the user (or by the
//!   Administrators group, the owner of what an elevated process creates)
//!   and is given a protected access-control list with a single entry, full
//!   control for the user, inherited by the files in it. "Protected" means that nothing
//!   is inherited from the folder above.
//!
//! Files are replaced atomically: the new contents are written to a
//! temporary file in the same directory, flushed to disk, and renamed over
//! the old file. A crash or a full disk leaves the old file or the new one,
//! never half of one. The files are read into memory and never
//! memory-mapped: Windows cannot replace a file that is mapped.
//!
//! This module lives in the IPC crate because the checks need the same
//! operating-system calls as the transport's ("is this the same user?"), and
//! this is the one crate that is allowed to make them. There is no network
//! code here either.
//!
//! What the checks do not cover is in `docs/ipc-security.md`.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as sys;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
#[cfg(windows)]
use windows as sys;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

/// Why a private directory or a file in it could not be used.
#[derive(Debug)]
pub enum StoreError {
    /// The system refused.
    Io(io::Error),
    /// Something is there that fails the checks: it belongs to another user
    /// or is not what it should be. It is left alone and not used.
    Untrusted(&'static str),
    /// The file is larger than the caller allows.
    TooLarge,
    /// The file name is not one this module accepts.
    InvalidName,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "{e}"),
            StoreError::Untrusted(why) => f.write_str(why),
            StoreError::TooLarge => f.write_str("the file is too large"),
            StoreError::InvalidName => f.write_str("not a valid file name"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        StoreError::Io(e)
    }
}

/// A directory that only the user can use.
#[derive(Debug, Clone)]
pub struct PrivateDir {
    path: PathBuf,
}

/// File names are chosen by the host, never by a frontend: plain names only.
fn check_name(name: &str) -> Result<(), StoreError> {
    let plain = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if plain {
        Ok(())
    } else {
        Err(StoreError::InvalidName)
    }
}

/// How old a temporary file of [`PrivateDir::write`] must be before it is
/// taken for one that a killed process left behind.
const LEFTOVER_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether `name` is that of a temporary file of [`PrivateDir::write`]:
/// `.<a valid name>.<digits>.tmp`.
fn is_leftover(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('.').and_then(|r| r.strip_suffix(".tmp")) else {
        return false;
    };
    let Some((file, pid)) = rest.rsplit_once('.') else {
        return false;
    };
    !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && check_name(file).is_ok()
}

impl PrivateDir {
    /// Where tsubame keeps a user's data unless told otherwise:
    ///
    /// * Linux: `$XDG_DATA_HOME/tsubame`, or `~/.local/share/tsubame`;
    /// * macOS: `~/Library/Application Support/tsubame`;
    /// * Windows: `%LOCALAPPDATA%\tsubame`.
    ///
    /// `None` if the environment does not say where the user's files live.
    pub fn default_path() -> Option<PathBuf> {
        sys::default_path()
    }

    /// Opens the directory at `path`, creating it if it does not exist, and
    /// makes sure that only the user can use it (see the module
    /// documentation). The folders above it are created as ordinary folders
    /// if they are missing.
    pub fn open(path: impl Into<PathBuf>) -> Result<PrivateDir, StoreError> {
        let path = path.into();
        if !path.is_absolute() {
            return Err(StoreError::Untrusted(
                "the data directory must be an absolute path",
            ));
        }
        sys::open_dir(&path)?;
        let dir = PrivateDir { path };
        dir.remove_leftovers();
        Ok(dir)
    }

    /// Deletes what writes that were cut short (the process was killed in
    /// the middle of [`PrivateDir::write`]) left behind: whole copies of a
    /// file, named `.<name>.<process id>.tmp`, which nothing else would
    /// ever delete, with what was typed in them. Only those older than
    /// [`LEFTOVER_AGE`]: a younger one may be another process's write that
    /// is under way (two hosts of the same user, in two sessions, share the
    /// directory). Done when the directory is opened and after each write.
    fn remove_leftovers(&self) {
        let Ok(entries) = std::fs::read_dir(&self.path) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_str().is_some_and(is_leftover) {
                continue;
            }
            // Not followed if it is a link: only a file goes.
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let old = meta
                .modified()
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age >= LEFTOVER_AGE);
            if meta.is_file() && old {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// The directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the file `name`. `Ok(None)` if there is no such file.
    ///
    /// A file that is not a regular file of the user's is
    /// [`StoreError::Untrusted`]; one larger than `max_bytes` is
    /// [`StoreError::TooLarge`].
    pub fn read(&self, name: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, StoreError> {
        check_name(name)?;
        sys::read_file(&self.path.join(name), max_bytes)
    }

    /// Replaces the file `name` by `bytes`, atomically: readers see the old
    /// contents or the new, and so does the next start after a crash.
    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
        check_name(name)?;
        let target = self.path.join(name);
        let temporary = self
            .path
            .join(format!(".{name}.{}.tmp", std::process::id()));
        // Left behind by a run that was killed in the middle of this.
        let _ = std::fs::remove_file(&temporary);
        let result = sys::write_file(&temporary, bytes)
            .and_then(|()| sys::replace(&temporary, &target).map_err(StoreError::Io));
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        } else {
            sys::sync_dir(&self.path);
            self.remove_leftovers();
        }
        result
    }

    /// Moves the file `name` out of the way, to `aside`, replacing what was
    /// there: for a file that could not be read, so that it is neither used
    /// nor destroyed. `Ok(false)` if there is no such file.
    pub fn set_aside(&self, name: &str, aside: &str) -> Result<bool, StoreError> {
        check_name(name)?;
        check_name(aside)?;
        match sys::replace(&self.path.join(name), &self.path.join(aside)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(StoreError::Io(e)),
        }
    }

    /// Deletes the file `name`. `Ok(false)` if there is no such file.
    pub fn remove(&self, name: &str) -> Result<bool, StoreError> {
        check_name(name)?;
        match std::fs::remove_file(self.path.join(name)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(StoreError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A write that was cut short leaves a whole copy behind; the next
    /// open, or the next write, deletes it once it is a minute old, and
    /// leaves alone what may be another process's write under way and
    /// whatever is not such a copy.
    #[test]
    fn copies_left_by_a_killed_write_are_deleted() {
        let root = scratch("leftovers");
        let dir = PrivateDir::open(root.join("data")).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        let plant = |name: &str, aged: bool| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"typed text").unwrap();
            if aged {
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(old)
                    .unwrap();
            }
        };
        plant(".learning.tsv.4242.tmp", true);
        plant(".input-history.tsv.17.tmp", false);
        plant(".notes.tmp", true);
        plant("learning.tsv.4242.tmp", true);
        plant(".learning.tsv.x1.tmp", true);
        let names = |dir: &PrivateDir| {
            let mut names: Vec<String> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let dir = PrivateDir::open(dir.path()).unwrap();
        assert_eq!(
            names(&dir),
            [
                ".input-history.tsv.17.tmp",
                ".learning.tsv.x1.tmp",
                ".notes.tmp",
                "learning.tsv.4242.tmp"
            ]
        );
        plant(".user-dictionary.tsv.99.tmp", true);
        dir.write("learning.tsv", b"x").unwrap();
        assert!(!names(&dir).contains(&".user-dictionary.tsv.99.tmp".to_string()));
        assert!(names(&dir).contains(&".input-history.tsv.17.tmp".to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tsubame-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn files_are_written_whole_and_read_back() {
        let root = scratch("round-trip");
        let dir = PrivateDir::open(root.join("nested").join("data")).unwrap();
        assert_eq!(dir.read("learning.tsv", 100).unwrap(), None);
        dir.write("learning.tsv", b"first").unwrap();
        assert_eq!(dir.read("learning.tsv", 100).unwrap().unwrap(), b"first");
        dir.write("learning.tsv", b"second, longer").unwrap();
        assert_eq!(
            dir.read("learning.tsv", 100).unwrap().unwrap(),
            b"second, longer"
        );
        // Nothing but the file is left behind.
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["learning.tsv"]);

        assert!(matches!(
            dir.read("learning.tsv", 5),
            Err(StoreError::TooLarge)
        ));
        // Opening again finds the same files.
        let again = PrivateDir::open(dir.path()).unwrap();
        assert!(again.read("learning.tsv", 100).unwrap().is_some());

        assert!(
            dir.set_aside("learning.tsv", "learning.tsv.damaged")
                .unwrap()
        );
        assert!(
            !dir.set_aside("learning.tsv", "learning.tsv.damaged")
                .unwrap()
        );
        assert_eq!(dir.read("learning.tsv", 100).unwrap(), None);
        assert_eq!(
            dir.read("learning.tsv.damaged", 100).unwrap().unwrap(),
            b"second, longer"
        );
        assert!(dir.remove("learning.tsv.damaged").unwrap());
        assert!(!dir.remove("learning.tsv.damaged").unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_cannot_leave_the_directory() {
        let root = scratch("names");
        let dir = PrivateDir::open(&root).unwrap();
        for name in ["", ".hidden", "../x", "a/b", "a\\b", "c:x", "x\0y", "名前"] {
            assert!(
                matches!(dir.write(name, b"x"), Err(StoreError::InvalidName)),
                "{name:?}"
            );
            assert!(matches!(dir.read(name, 1), Err(StoreError::InvalidName)));
            assert!(matches!(dir.remove(name), Err(StoreError::InvalidName)));
        }
        assert!(matches!(
            PrivateDir::open("relative/path"),
            Err(StoreError::Untrusted(_))
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_in_the_directorys_place_is_refused() {
        let root = scratch("not-a-dir");
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("data");
        std::fs::write(&file, b"x").unwrap();
        assert!(PrivateDir::open(&file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"x", "left alone");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_default_location_exists() {
        // Whatever the environment of the test run, the answer is absolute.
        if let Some(path) = PrivateDir::default_path() {
            assert!(path.is_absolute());
            assert!(path.ends_with("tsubame"));
        }
    }
}
