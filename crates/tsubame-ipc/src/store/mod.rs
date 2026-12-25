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
//!   control for the user, inherited by the files in it. "Protected" means
//!   that nothing is inherited from the folder above.
//!
//! Files are replaced atomically: the new contents are written to a
//! temporary file in the same directory, flushed to disk, and renamed over
//! the old file. A crash or a full disk leaves the old file or the new one,
//! never half of one. The files are read into memory and never
//! memory-mapped: Windows cannot replace a file that is mapped.
//!
//! This module lives in the IPC crate because the checks need the same
//! operating-system calls as the transport's ("is this the same user?"), and
//! the engine host allows no `unsafe` code of its own. There is no network
//! code here either.
//!
//! [`sealed`] is the form of a file that is encrypted for the user as well,
//! which the host uses for the input history on Windows.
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

#[cfg(windows)]
#[allow(unsafe_code)]
mod cng;
pub mod sealed;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{group_container, info_string};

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

/// New contents of a file, on the disk under another name
/// ([`PrivateDir::prepare`]). Deleted if they are not put in place.
#[derive(Debug)]
pub struct Prepared {
    temporary: PathBuf,
    target: PathBuf,
}

impl Prepared {
    /// Makes them the file's contents, atomically and without writing
    /// anything more.
    pub fn put_in_place(self) -> Result<(), StoreError> {
        Ok(sys::replace(&self.temporary, &self.target)?)
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        // Gone already if they were put in place.
        let _ = std::fs::remove_file(&self.temporary);
    }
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

/// The home folder of the user this process runs as, as the user database
/// has it (Unix), whatever `$HOME` says. `None` if it has none.
#[cfg(unix)]
pub fn account_home() -> Option<PathBuf> {
    sys::account_home()
}

/// For a program that must not let its environment choose its files: sets
/// `$HOME` to the account's home folder ([`account_home`]), which the
/// system's frameworks take too, and removes the variables `drop` (Unix).
/// Returns the home folder.
///
/// Call it before the process has a second thread: the environment is not
/// safe to change while another thread may read it, so once the process
/// has had one this changes nothing and returns an error.
#[cfg(unix)]
pub fn pin_home(drop: &[&str]) -> Result<PathBuf, StoreError> {
    sys::pin_home(drop)
}

/// Where the engine host keeps the user's data on macOS, in the home
/// folder `home`, for a build whose app group is `group`
/// ([`crate::transport::signing::group_id`]): a release's in the group's
/// container, `~/Library/Group Containers/<group>`, which macOS lets only
/// the team's programs, and those the user gave Full Disk Access, open
/// without asking the user; a development build's (no group) in
/// `~/Library/Application Support/tsubame` (`docs/user-data.md`). The host
/// itself has the system name and make the container (`group_container`,
/// macOS); this is the same path, for whoever only shows it: the settings
/// app, whose sandbox keeps it from looking the container up.
pub fn macos_data_dir(home: &Path, group: Option<&str>) -> PathBuf {
    match group {
        Some(group) => home.join("Library/Group Containers").join(group),
        None => home.join("Library/Application Support/tsubame"),
    }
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

    /// Deletes the temporary copies of the file `name` (see
    /// [`PrivateDir::write`]) that a killed process left in plain text,
    /// however young: those that begin with something else than a
    /// [`sealed`] file does. For a file that is written sealed: another
    /// host's write that is under way is either sealed as well or, so far,
    /// too short to tell, and stays.
    pub fn remove_plain_leftovers(&self, name: &str) -> Result<(), StoreError> {
        check_name(name)?;
        for entry in std::fs::read_dir(&self.path)? {
            let entry = entry?;
            let temporary = entry.file_name();
            let Some(temporary) = temporary.to_str() else {
                continue;
            };
            let of_this_file = is_leftover(temporary)
                && temporary[1..]
                    .strip_suffix(".tmp")
                    .and_then(|rest| rest.rsplit_once('.'))
                    .is_some_and(|(file, _)| file == name);
            if !of_this_file {
                continue;
            }
            let start = match read_start(&entry.path(), sealed::MAGIC.len()) {
                Ok(Some(start)) => start,
                Ok(None) | Err(StoreError::Untrusted(_)) => continue,
                Err(e) => return Err(e),
            };
            if start.len() < sealed::MAGIC.len() || sealed::is_sealed(&start) {
                continue;
            }
            match std::fs::remove_file(entry.path()) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(StoreError::Io(e)),
            }
        }
        Ok(())
    }

    /// Whether the file `name` is in plain text: whether it holds something
    /// and does not begin as a [`sealed`] file does. `false` if there is no
    /// such file.
    pub fn is_plain(&self, name: &str) -> Result<bool, StoreError> {
        check_name(name)?;
        let start = read_start(&self.path.join(name), sealed::MAGIC.len())?;
        Ok(start.is_some_and(|start| !start.is_empty() && !sealed::is_sealed(&start)))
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
        self.write_file(name, bytes, false).map(|_| ())
    }

    /// [`PrivateDir::write`] without waiting until the disk has it, for a
    /// change that a request waits for. A process that is killed right
    /// after this has written the file all the same: the system has it. A
    /// machine that stops then may not have, so the caller writes it again
    /// ([`PrivateDir::write`], [`PrivateDir::prepare`]) once nobody waits.
    pub fn write_soon(&self, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
        check_name(name)?;
        let temporary = self.temporary(name);
        let _ = std::fs::remove_file(&temporary);
        let result = sys::write_file_soon(&temporary, bytes)
            .and_then(|()| sys::replace(&temporary, &self.path.join(name)).map_err(StoreError::Io));
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result
    }

    /// The first half of [`PrivateDir::write`], the one that takes as long
    /// as the disk does: `bytes` are on it when this returns, and the file
    /// `name` is as before until [`Prepared::put_in_place`]. For a file that
    /// [`PrivateDir::write_soon`] writes too: the caller decides in between
    /// whether these are still the bytes to have there. One at a time.
    pub fn prepare(&self, name: &str, bytes: &[u8]) -> Result<Prepared, StoreError> {
        check_name(name)?;
        let next = format!("{name}.next");
        check_name(&next)?;
        let prepared = Prepared {
            // Not the name that `write_soon` may be using meanwhile.
            temporary: self.temporary(&next),
            target: self.path.join(name),
        };
        let _ = std::fs::remove_file(&prepared.temporary);
        sys::write_file(&prepared.temporary, bytes, false)?;
        Ok(prepared)
    }

    /// Where a file is written before it takes the place of `name`.
    fn temporary(&self, name: &str) -> PathBuf {
        self.path
            .join(format!(".{name}.{}.tmp", std::process::id()))
    }

    /// [`PrivateDir::write`], for a file that backups are to leave out: on
    /// macOS the new file is marked as Time Machine's own exclusion does it
    /// (`tmutil addexclusion`, the attribute
    /// `com.apple.metadata:com_apple_backup_excludeItem`) before it takes
    /// the old one's place, so that there is no moment without the mark.
    /// The same as `write` elsewhere.
    ///
    /// `Ok(false)`: written, but not marked, because the file system keeps
    /// no such mark (no extended attributes). The data matters more than
    /// the mark, so that does not stop the write; the caller may say so.
    pub fn write_excluded_from_backups(
        &self,
        name: &str,
        bytes: &[u8],
    ) -> Result<bool, StoreError> {
        self.write_file(name, bytes, true)
    }

    /// Marks the file `name` as backups are to leave it out (see
    /// [`PrivateDir::write_excluded_from_backups`]): for a file written
    /// before it was marked, or moved here. `Ok(false)` if there is no
    /// such file; a file that is not a regular file of the user's is
    /// [`StoreError::Untrusted`] and left alone. Nothing happens elsewhere
    /// than on macOS.
    pub fn exclude_from_backups(&self, name: &str) -> Result<bool, StoreError> {
        check_name(name)?;
        sys::exclude_from_backups(&self.path.join(name))
    }

    /// Whether the file `name` is marked as backups are to leave it out.
    /// Always `false` elsewhere than on macOS.
    pub fn is_excluded_from_backups(&self, name: &str) -> Result<bool, StoreError> {
        check_name(name)?;
        sys::is_excluded_from_backups(&self.path.join(name))
    }

    fn write_file(&self, name: &str, bytes: &[u8], unbacked: bool) -> Result<bool, StoreError> {
        check_name(name)?;
        let target = self.path.join(name);
        let temporary = self.temporary(name);
        // Left behind by a run that was killed in the middle of this.
        let _ = std::fs::remove_file(&temporary);
        let result = sys::write_file(&temporary, bytes, unbacked).and_then(|marked| {
            sys::replace(&temporary, &target)
                .map(|()| marked)
                .map_err(StoreError::Io)
        });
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

    /// Deletes the file `name` if what it holds (at most `max_bytes`) is
    /// what `unchanged` takes it for, and leaves it as it is otherwise.
    ///
    /// The file is first taken out of its name, renamed to
    /// `.<name>.moving`, and only then read and judged, so that what was
    /// judged is what is deleted: another program that replaces the file
    /// meanwhile, as [`PrivateDir::write`] does, puts its file under the
    /// name, where it stays. A file judged changed is put back, unless the
    /// name holds a file again by then: that one was written after it and
    /// would have replaced it anyway. A run cut short between the renames
    /// leaves the file aside, and the next call for the name puts it back
    /// the same way before anything else.
    pub fn remove_unchanged(
        &self,
        name: &str,
        max_bytes: usize,
        unchanged: impl FnOnce(&[u8]) -> bool,
    ) -> Result<Removal, StoreError> {
        check_name(name)?;
        let path = self.path.join(name);
        let aside = self.path.join(format!(".{name}.moving"));
        if std::fs::symlink_metadata(&aside).is_ok() {
            put_back(&aside, &path);
        }
        match std::fs::rename(&path, &aside) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Removal::Gone),
            Err(e) => return Err(StoreError::Io(e)),
        }
        let same =
            matches!(sys::read_file(&aside, max_bytes), Ok(Some(bytes)) if unchanged(&bytes));
        if !same {
            put_back(&aside, &path);
            return Ok(Removal::Changed);
        }
        match std::fs::remove_file(&aside) {
            Ok(()) => Ok(Removal::Removed),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Removal::Removed),
            Err(e) => {
                put_back(&aside, &path);
                Err(StoreError::Io(e))
            }
        }
    }

    /// Locks the file `name` (created, empty, if it is not there) for this
    /// process alone until the lock is dropped, waiting at most `wait` for
    /// another process to let go of it: for work on the directory that two
    /// processes must not do at once. `Ok(None)` if the other did not let
    /// go in that time. Another process can still read and write the
    /// directory meanwhile: only those that take the same lock wait.
    pub fn lock(
        &self,
        name: &str,
        wait: std::time::Duration,
    ) -> Result<Option<DirLock>, StoreError> {
        check_name(name)?;
        Ok(sys::lock_file(&self.path.join(name), wait)?.map(|file| DirLock { _file: file }))
    }
}

/// The first `len` bytes of the file at `path`, or all of a shorter one.
/// `None` if there is no such file.
fn read_start(path: &Path, len: usize) -> Result<Option<Vec<u8>>, StoreError> {
    use std::io::Read as _;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(StoreError::Untrusted("the file is not a regular file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(StoreError::Io(e)),
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(StoreError::Io(e)),
    };
    let mut start = Vec::with_capacity(len);
    file.take(len as u64).read_to_end(&mut start)?;
    Ok(Some(start))
}

/// Puts the file `aside` back under `path` (see
/// [`PrivateDir::remove_unchanged`]) unless something is there, which was
/// written after it: then `aside` is deleted, as that write would have
/// replaced it.
fn put_back(aside: &Path, path: &Path) {
    match std::fs::hard_link(aside, path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        // A file system without hard links: renamed back, if the name is
        // still free.
        Err(_) => {
            if std::fs::symlink_metadata(path).is_err() {
                let _ = std::fs::rename(aside, path);
                return;
            }
        }
    }
    let _ = std::fs::remove_file(aside);
}

/// What [`PrivateDir::remove_unchanged`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// The file was deleted.
    Removed,
    /// The file holds something else, or could not be read: it is kept.
    Changed,
    /// There was no such file.
    Gone,
}

/// A lock that [`PrivateDir::lock`] took, held until this is dropped.
#[derive(Debug)]
pub struct DirLock {
    _file: std::fs::File,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A release's data in its group's container; a development build's in
    /// Application Support.
    #[test]
    fn the_macos_data_folder_follows_the_build() {
        let home = Path::new("/Users/someone");
        assert_eq!(
            macos_data_dir(home, Some("ABCDE12345.io.github.tattsun.tsubame")),
            Path::new(
                "/Users/someone/Library/Group Containers/ABCDE12345.io.github.tattsun.tsubame"
            )
        );
        assert_eq!(
            macos_data_dir(home, None),
            Path::new("/Users/someone/Library/Application Support/tsubame")
        );
    }

    /// The account's home folder comes from the user database; the
    /// environment is left alone once the process has a second thread (a
    /// test binary always has: another one is held here to be sure).
    #[cfg(unix)]
    #[test]
    fn the_home_folder_is_pinned_only_in_a_process_of_one_thread() {
        let home = account_home().expect("the user database names a home folder");
        assert!(home.is_absolute(), "{home:?}");
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || stopped.recv());
        let before = std::env::var_os("HOME");
        assert!(pin_home(&["TSUBAME_TEST_NEVER_SET"]).is_err());
        assert_eq!(std::env::var_os("HOME"), before);
        stop.send(()).unwrap();
        other.join().unwrap().unwrap();
    }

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

    /// What was prepared is there once it is put in place and not before,
    /// another write in between is not touched by it, and nothing is left
    /// behind either way.
    #[test]
    fn prepared_contents_wait_to_be_put_in_place() {
        let root = scratch("prepared");
        let dir = PrivateDir::open(root.join("data")).unwrap();
        let there = || dir.read("private.session", 100).unwrap();
        dir.prepare("private.session", b"first")
            .unwrap()
            .put_in_place()
            .unwrap();
        assert_eq!(there().unwrap(), b"first");

        let prepared = dir.prepare("private.session", b"second").unwrap();
        assert_eq!(there().unwrap(), b"first");
        dir.write_soon("private.session", b"third").unwrap();
        assert_eq!(there().unwrap(), b"third");
        drop(prepared);
        assert_eq!(there().unwrap(), b"third");
        let files = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(files, 1);

        // One that a killed process left is taken for what it is.
        let left = dir.temporary("private.session.next");
        assert!(is_leftover(left.file_name().unwrap().to_str().unwrap()));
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

    /// A file is deleted only if it holds what the caller takes it for,
    /// judged once it is out of its name; a changed one stays as it is,
    /// and so does one that another program wrote under the name while
    /// it was being judged. A file left aside by a run cut short is put
    /// back first.
    #[test]
    fn a_file_is_deleted_only_while_it_holds_what_was_expected() {
        let root = scratch("remove-unchanged");
        let dir = PrivateDir::open(&root).unwrap();
        let names = |dir: &PrivateDir| {
            let mut names: Vec<String> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        dir.write("learning.tsv", b"lessons").unwrap();
        dir.write("settings.tsv", b"changed since").unwrap();
        let removed = dir.remove_unchanged("learning.tsv", 100, |bytes| bytes == b"lessons");
        assert_eq!(removed.unwrap(), Removal::Removed);
        let kept = dir.remove_unchanged("settings.tsv", 100, |bytes| bytes == b"as copied");
        assert_eq!(kept.unwrap(), Removal::Changed);
        assert_eq!(
            dir.read("settings.tsv", 100).unwrap().as_deref(),
            Some(&b"changed since"[..])
        );
        let gone = dir.remove_unchanged("learning.tsv", 100, |_| true);
        assert_eq!(gone.unwrap(), Removal::Gone);
        assert_eq!(names(&dir), ["settings.tsv"]);

        // Written anew while it was being judged: the new file stays.
        dir.write("romaji.tsv", b"old").unwrap();
        let path = dir.path().join("romaji.tsv");
        let raced = dir.remove_unchanged("romaji.tsv", 100, |bytes| {
            assert_eq!(bytes, b"old", "the file that was taken aside");
            std::fs::write(&path, b"written meanwhile").unwrap();
            true
        });
        assert_eq!(raced.unwrap(), Removal::Removed);
        assert_eq!(
            dir.read("romaji.tsv", 100).unwrap().as_deref(),
            Some(&b"written meanwhile"[..])
        );
        // The same, for a file judged changed: the newer one stays.
        let raced = dir.remove_unchanged("romaji.tsv", 100, |_| {
            std::fs::write(&path, b"newer still").unwrap();
            false
        });
        assert_eq!(raced.unwrap(), Removal::Changed);
        assert_eq!(
            dir.read("romaji.tsv", 100).unwrap().as_deref(),
            Some(&b"newer still"[..])
        );
        assert_eq!(names(&dir), ["romaji.tsv", "settings.tsv"]);

        // Left aside by a run cut short: put back, then judged.
        std::fs::rename(
            dir.path().join("settings.tsv"),
            dir.path().join(".settings.tsv.moving"),
        )
        .unwrap();
        let back = dir.remove_unchanged("settings.tsv", 100, |bytes| bytes == b"as copied");
        assert_eq!(back.unwrap(), Removal::Changed);
        assert_eq!(names(&dir), ["romaji.tsv", "settings.tsv"]);
        // Too large to judge: kept.
        let large = dir.remove_unchanged("settings.tsv", 3, |_| true);
        assert_eq!(large.unwrap(), Removal::Changed);
        assert!(matches!(
            dir.remove_unchanged("../x", 1, |_| true),
            Err(StoreError::InvalidName)
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// One process at a time holds a lock; another waits until it is let
    /// go, or gives up after the time it was given.
    #[test]
    fn a_lock_is_held_by_one_at_a_time() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};
        let root = scratch("lock");
        let dir = PrivateDir::open(&root).unwrap();
        let held = dir.lock("moving.lock", Duration::ZERO).unwrap();
        assert!(held.is_some());
        // Another open of the file, as another process's would be. A slow
        // machine only makes the time longer.
        let started = Instant::now();
        let other = dir.lock("moving.lock", Duration::from_millis(100)).unwrap();
        assert!(other.is_none());
        assert!(started.elapsed() >= Duration::from_millis(100));

        // Judged by the order of things and not by how long they took: a
        // thread can start, or go on, as late as the machine likes.
        let let_go = Arc::new(AtomicBool::new(false));
        let (refused, was_refused) = std::sync::mpsc::channel();
        let waiting = {
            let (dir, let_go) = (dir.clone(), Arc::clone(&let_go));
            std::thread::spawn(move || {
                let first = dir.lock("moving.lock", Duration::ZERO).unwrap();
                refused.send(first.is_none()).unwrap();
                // Far longer than the test takes: only a lock that is never
                // handed on gets there.
                let lock = dir.lock("moving.lock", Duration::from_secs(300)).unwrap();
                (lock.is_some(), let_go.load(Ordering::SeqCst))
            })
        };
        assert!(
            was_refused.recv().unwrap(),
            "the other thread got a lock that is held"
        );
        // It asks again now, and waits. This is time for a lock that does
        // not hold to let it in, which the flag then shows; if the machine
        // is too slow for that, nothing fails.
        std::thread::sleep(Duration::from_millis(100));
        let_go.store(true, Ordering::SeqCst);
        drop(held);
        let (taken, after) = waiting.join().unwrap();
        assert!(taken, "the lock was let go, but not handed on");
        assert!(after, "the other thread got the lock before it was let go");
        assert!(dir.lock("../x", Duration::ZERO).is_err());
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
