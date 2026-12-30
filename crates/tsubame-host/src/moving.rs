//! Moving the user's data, once, from where an earlier version kept it.
//!
//! A macOS release keeps the user's data in its app group's container,
//! which a program its team did not sign opens only if the user lets it or
//! gave it Full Disk Access. Earlier versions kept it in
//! `~/Library/Application Support/tsubame`, which any program of the user
//! can read. The first host of a release that starts moves the data, before
//! it loads any of it (`docs/user-data.md`, "Moving from the earlier
//! folder"):
//!
//! 1. **Begin.** The record ([`RECORD_FILE`]) is written into the new
//!    folder, saying that a move is under way.
//! 2. **Copy.** Each of the host's files ([`userdata::files`]) in the old
//!    folder is written into the new one, atomically as every save is, and
//!    read back and compared with what was read. A file of the host's that
//!    the old folder does not have is deleted from the new one: it is a
//!    copy left by an earlier attempt, of something the user has deleted
//!    since.
//! 3. **Commit.** The record is written again, saying that the data was
//!    moved, with the name, length and checksum of each file copied. From
//!    this moment the new folder holds the data.
//! 4. **Remove.** Each file the record names is deleted from the old
//!    folder if it still holds what was copied (checked once it is out of
//!    its name, so that what was checked is what is deleted), and then the
//!    folder, if nothing else is in it. The record is written once more,
//!    naming only what is still to be deleted: nothing, unless a deletion
//!    failed.
//!
//! One host at a time does any of it: it locks [`LOCK_FILE`] in the new
//! folder first, and reads the record once it holds the lock. Two hosts
//! of the user can share both folders (two sessions, or a host started
//! with another runtime directory), and one that read the record before
//! the other's move was committed must not begin it again. A host that
//! cannot have the lock in [`LOCK_WAIT`] runs without the user's data
//! that time. Once a record says that the data was moved and nothing is
//! left to delete, a start uses the new folder without the lock: no host
//! writes over such a record.
//!
//! Any of it can be cut short (the host killed, the power gone), and the
//! next start finishes it. **While the record says a move is under way,
//! the new folder is not used**: what it holds are copies of a move that
//! has not finished, and the old folder is the truth. So a start that
//! finds it so does steps 2 to 4 again from the old folder as it is then,
//! and a host that cannot finish them (a file that does not read back as
//! it was written, a disk that is full) keeps the data in the old folder
//! for that run, and says so in its log. **Once the record says the data
//! was moved, it is not moved again**: a later start only deletes
//! from the old folder the files that the record still names and that
//! still hold what was copied (step 4 cut short). Anything else there,
//! such as what a development build of tsubame, which keeps its data in
//! the old folder, writes there later, is left alone; so is a file that
//! something wrote there between steps 2 and 4.
//!
//! A file of the old folder that cannot be had from it is left there, the
//! rest is moved, and the log counts it: one too large for the host to
//! read, one that is not a regular file of the user's, or one the system
//! does not let the host read (its permissions). Another error reading
//! one (the disk) stops the move for that run; the next start tries again.
//! `tsubame-host status` says when the old folder still holds files of
//! the host's.
//!
//! **Without a record, a file of the host's in the new folder is the
//! user's data**, since every move begins with the record: the user, or a
//! restore from a backup, may have deleted the record or left it out.
//! Then nothing is moved, nothing is deleted in either folder, and the new
//! folder is used. A record that cannot be made sense of (damaged, or a
//! later version's) is taken for none. A new folder that is there but
//! cannot be opened, or whose files or record cannot be read, may hold
//! the data: the host runs without the user's data that time, and changes
//! nothing.
//!
//! Nothing is deleted from the old folder before its copy has been read
//! back and the move committed, nothing in the new folder is written over
//! or deleted unless a move is under way, and nothing of either folder
//! that is not one of the host's files is touched.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tsubame_ipc::store::{PrivateDir, Removal, StoreError};

use crate::event::Event;
use crate::userdata;

/// The record of the move, in the new folder: a comment line, then
/// [`COPYING`] while a move is under way, or [`MOVED`] once it was made
/// followed by `<name> TAB <length> TAB <FNV-1a 64 of the bytes, hex>`
/// for each file still to be deleted from the old folder. Names, lengths
/// and checksums only: nothing that was typed.
pub const RECORD_FILE: &str = "moved-in.tsv";

/// The file in the new folder that a host locks while it moves the data or
/// finishes a move, so that no other host of the user does it at the same
/// time. Empty.
pub const LOCK_FILE: &str = "moving.lock";

/// How long a host waits for another's move: far longer than one takes.
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// The record's line while a move is under way.
const COPYING: &str = "copying";

/// The record's line once the data was moved.
const MOVED: &str = "moved";

/// Longest record read: far more than the lines of every file there is.
const MAX_RECORD_BYTES: usize = 64 * 1024;

/// Longest file moved: as long as the longest the host reads (the user
/// dictionary's limit). A longer one could not be loaded anyway; it stays
/// where it is.
const MAX_FILE_BYTES: usize = tsubame_core::user::dictionary::MAX_FILE_BYTES;

/// The first line of the record.
const RECORD_HEADER: &str =
    "# tsubame: the user's data, moved here from the folder earlier versions kept it in\n";

/// Where the host keeps the user's data after [`settle`], and what to tell
/// the log.
#[derive(Debug)]
pub(crate) struct Settled {
    /// The directory to use: the new one, the old one if the move could not
    /// be finished this time, or none if neither can be used.
    pub(crate) dir: Option<PathBuf>,
    /// What happened, if anything worth saying.
    pub(crate) event: Option<Event>,
}

impl Settled {
    fn new(dir: &Path, event: Option<Event>) -> Self {
        Settled {
            dir: Some(dir.to_path_buf()),
            event,
        }
    }

    fn none(reason: &'static str) -> Self {
        Settled {
            dir: None,
            event: Some(Event::UserDataUnavailable { reason }),
        }
    }
}

/// FNV-1a 64: tells a changed file from the one copied, not an attacker's
/// (whoever can write the old folder can write anything there anyway).
fn checksum(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// One file of the record.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Moved {
    name: &'static str,
    len: usize,
    checksum: u64,
}

impl Moved {
    fn of(name: &'static str, bytes: &[u8]) -> Self {
        Moved {
            name,
            len: bytes.len(),
            checksum: checksum(bytes),
        }
    }

    fn matches(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.len && checksum(bytes) == self.checksum
    }
}

/// What a record says.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Record {
    /// A move is under way: the new folder holds copies, not the data.
    Copying,
    /// The data was moved; these files are still to be deleted from the
    /// old folder.
    Moved(Vec<Moved>),
}

fn record_text(record: &Record) -> String {
    let mut text = RECORD_HEADER.to_string();
    match record {
        Record::Copying => {
            text.push_str(COPYING);
            text.push('\n');
        }
        Record::Moved(files) => {
            text.push_str(MOVED);
            text.push('\n');
            for file in files {
                text.push_str(&format!(
                    "{}\t{}\t{:016x}\n",
                    file.name, file.len, file.checksum
                ));
            }
        }
    }
    text
}

/// What a record says; `None` if it cannot be made sense of. Lines of a
/// moved record that are not one of the host's files are skipped: they
/// only ever lead to deleting such a file from the old folder, and only
/// one that still holds what they say.
fn parse_record(bytes: &[u8], known: &[&'static str]) -> Option<Record> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines().filter(|line| !line.starts_with('#'));
    match lines.next()? {
        COPYING => Some(Record::Copying),
        MOVED => Some(Record::Moved(
            lines
                .filter_map(|line| {
                    let mut fields = line.split('\t');
                    let name = fields.next()?;
                    let len = fields.next()?.parse().ok()?;
                    let checksum = u64::from_str_radix(fields.next()?, 16).ok()?;
                    if fields.next().is_some() {
                        return None;
                    }
                    let name = *known.iter().find(|known| **known == name)?;
                    Some(Moved {
                        name,
                        len,
                        checksum,
                    })
                })
                .collect(),
        )),
        _ => None,
    }
}

fn write_record(dir: &PrivateDir, record: &Record) -> Result<(), StoreError> {
    dir.write(RECORD_FILE, record_text(record).as_bytes())
}

/// Writes `bytes` as `name` in `dir`, the way the host saves that file.
fn write(dir: &PrivateDir, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
    if userdata::EXCLUDED_FROM_BACKUPS.contains(&name) {
        // Unmarked where the file system keeps no mark: the data is
        // moved all the same, as it is saved (see `userdata`).
        dir.write_excluded_from_backups(name, bytes).map(|_| ())
    } else {
        dir.write(name, bytes)
    }
}

/// The old folder, as the move finds it.
enum Source {
    /// Not there.
    Missing,
    /// There, and passes the checks.
    Here(PrivateDir),
    /// A link, a file, or somebody else's folder in its place: not the
    /// user's data to move.
    Refused(&'static str),
}

fn source(from: &Path) -> Result<Source, StoreError> {
    match std::fs::symlink_metadata(from) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Source::Missing),
        _ => match PrivateDir::open(from) {
            Ok(dir) => Ok(Source::Here(dir)),
            Err(StoreError::Untrusted(reason)) => Ok(Source::Refused(reason)),
            Err(e) => Err(e),
        },
    }
}

/// Moves the user's data from `from` into `into` if that has not been
/// done (see the module's documentation), and says which directory to use.
pub(crate) fn settle(from: &Path, into: &Path) -> Settled {
    settle_waiting(from, into, LOCK_WAIT)
}

/// [`settle`], waiting at most `wait` for another host's move.
fn settle_waiting(from: &Path, into: &Path, wait: Duration) -> Settled {
    if from == into {
        return Settled::new(into, None);
    }
    let known = userdata::files();
    let target = match PrivateDir::open(into) {
        Ok(dir) => dir,
        Err(e) => return unopened(from, into, &e),
    };
    // The data was moved, and nothing is left to do: the record says so
    // from then on, and no host writes over it (a move under way is only
    // begun without a record, or over one that says a move is under way).
    let peeked = read_record(&target, &known);
    if matches!(&peeked, Ok(Some(Record::Moved(pending))) if pending.is_empty()) {
        return Settled::new(into, None);
    }
    // Everything else is done by one host at a time, with the record read
    // again once it is this host's turn: two hosts of the user (two
    // sessions, or one started with another runtime directory) share the
    // folders.
    let _lock = match target.lock(LOCK_FILE, wait) {
        Ok(Some(lock)) => lock,
        Ok(None) | Err(_) if matches!(peeked, Ok(Some(Record::Moved(_)))) => {
            // The data was moved; deleting what is left of it in the old
            // folder waits for a later start.
            return Settled::new(into, None);
        }
        Ok(None) => return Settled::none("another host is moving the user's data"),
        Err(e) => return unlocked(from, into, &target, &known, peeked, &e),
    };
    let record = match read_record(&target, &known) {
        Ok(record) => record,
        // Which folder holds the data cannot be told: neither is used
        // this time, and nothing is changed.
        Err(e) => return Settled::none(why(&e, "the record of the move cannot be read")),
    };
    match record {
        Some(Record::Moved(pending)) => return finish(from, into, &target, &pending),
        Some(Record::Copying) => {}
        // No record, or one that cannot be made sense of (damaged, or a
        // later version's): a file of the host's here is the user's.
        None => match holds_data(&target, &known) {
            Ok(false) => {}
            Ok(true) => {
                return keep(
                    from,
                    into,
                    &target,
                    Some("the new folder holds the user's data already"),
                );
            }
            Err(reason) => return Settled::none(reason),
        },
    }
    let source = match source(from) {
        Ok(Source::Here(dir)) => dir,
        // Nothing to move. Copies of a move under way whose old folder has
        // gone since are kept: they may be all that is left.
        Ok(Source::Missing) => return keep(from, into, &target, None),
        Ok(Source::Refused(reason)) => return keep(from, into, &target, Some(reason)),
        Err(e) => {
            return Settled::none(why(&e, "the folder earlier versions used cannot be read"));
        }
    };
    if write_record(&target, &Record::Copying).is_err() {
        return Settled::new(
            from,
            Some(Event::UserDataNotMoved {
                reason: "the record of the move cannot be written",
            }),
        );
    }
    let (moved, unreadable) = match copy(&source, &target, &known) {
        Ok(copied) => copied,
        Err(reason) => return Settled::new(from, Some(Event::UserDataNotMoved { reason })),
    };
    if write_record(&target, &Record::Moved(moved.clone())).is_err() {
        return Settled::new(
            from,
            Some(Event::UserDataNotMoved {
                reason: "the record of the move cannot be written",
            }),
        );
    }
    let removal = remove(&source, &target, &moved);
    let folder_removed = std::fs::remove_dir(from).is_ok();
    Settled::new(
        into,
        Some(Event::UserDataMoved {
            files: moved.len(),
            left: unreadable + removal.left,
            folder_removed,
        }),
    )
}

/// The new folder cannot be locked (it cannot be written, or its file
/// system has no locks), so no host can move anything into it: the record
/// read without the lock is the truth, and nothing is written. Without a
/// move made, the data is used where it is, as before.
fn unlocked(
    from: &Path,
    into: &Path,
    target: &PrivateDir,
    known: &[&'static str],
    record: Result<Option<Record>, StoreError>,
    error: &StoreError,
) -> Settled {
    let not_moved = || {
        Settled::new(
            from,
            Some(Event::UserDataNotMoved {
                reason: why(error, "the new folder cannot be locked"),
            }),
        )
    };
    match record {
        Ok(Some(Record::Moved(_))) => Settled::new(into, None),
        Ok(Some(Record::Copying)) => not_moved(),
        Ok(None) => match holds_data(target, known) {
            Ok(true) => Settled::new(into, None),
            Ok(false) => not_moved(),
            Err(reason) => Settled::none(reason),
        },
        Err(e) => Settled::none(why(&e, "the record of the move cannot be read")),
    }
}

/// The new folder could not be opened. If it is not there, no move was
/// ever made into it (the record would be there): the data stays where it
/// is, and is used there, as before. If something is there that cannot be
/// opened, a move may have been made into it, and the old folder may hold
/// only what was left of the data: neither is used this time.
fn unopened(from: &Path, into: &Path, error: &StoreError) -> Settled {
    match std::fs::symlink_metadata(into) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settled::new(
            from,
            Some(Event::UserDataNotMoved {
                reason: why(error, "the new folder cannot be made"),
            }),
        ),
        _ => Settled::none(why(error, "the new folder cannot be opened")),
    }
}

/// The record in `target`: `Ok(None)` if there is none, or none that can
/// be made sense of.
fn read_record(target: &PrivateDir, known: &[&'static str]) -> Result<Option<Record>, StoreError> {
    Ok(target
        .read(RECORD_FILE, MAX_RECORD_BYTES)?
        .and_then(|bytes| parse_record(&bytes, known)))
}

/// Whether `target` holds a file of the host's: one that reads, or one
/// too large to (still the user's). Not a link, or anything else that
/// fails the checks: the host would not read it either. An error, with
/// why, if a file cannot be read: whose data the folder holds cannot be
/// told.
fn holds_data(target: &PrivateDir, known: &[&'static str]) -> Result<bool, &'static str> {
    for name in known {
        match target.read(name, MAX_FILE_BYTES) {
            Ok(Some(_)) | Err(StoreError::TooLarge) => return Ok(true),
            Ok(None) | Err(StoreError::Untrusted(_)) => {}
            Err(_) => return Err("a file in the new folder cannot be read"),
        }
    }
    Ok(false)
}

/// The new folder is used as it is, the old one left as it is, and the
/// record says that nothing is to be moved or deleted; with a reason, the
/// log says why the old folder was left alone.
fn keep(from: &Path, into: &Path, target: &PrivateDir, reason: Option<&'static str>) -> Settled {
    if write_record(target, &Record::Moved(Vec::new())).is_err() {
        return Settled::none("the record of the move cannot be written");
    }
    let event = match reason {
        Some(reason) if from.exists() => Some(Event::FormerUserDataRefused { reason }),
        _ => None,
    };
    Settled::new(into, event)
}

/// Step 2: copies each of the host's files from `source` into `target`
/// and checks each copy. The files copied, and how many of the host's
/// files were left in the old folder because they cannot be had from it:
/// too large, not files of the user's (the host would not have read them
/// either), or refused by the system (their permissions). An error, with
/// why, if the new folder is not to be used yet: a file of the old folder
/// that cannot be read for another reason (the disk), which may well read
/// at the next start, or a copy that cannot be written or checked.
fn copy(
    source: &PrivateDir,
    target: &PrivateDir,
    known: &[&'static str],
) -> Result<(Vec<Moved>, usize), &'static str> {
    let mut moved = Vec::new();
    let mut left = 0;
    for &name in known {
        let bytes = match source.read(name, MAX_FILE_BYTES) {
            Ok(bytes) => bytes,
            Err(StoreError::TooLarge | StoreError::Untrusted(_)) => {
                left += 1;
                None
            }
            Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                left += 1;
                None
            }
            Err(_) => return Err("a file in the folder earlier versions used cannot be read"),
        };
        let Some(bytes) = bytes else {
            // Not to be had from the old folder: neither in the new one,
            // where it can only be a copy of a move under way.
            target
                .remove(name)
                .map_err(|_| "a file left in the new folder cannot be deleted")?;
            continue;
        };
        let there = target.read(name, MAX_FILE_BYTES).ok().flatten();
        if there.as_deref() != Some(&bytes[..]) {
            write(target, name, &bytes)
                .map_err(|_| "a file cannot be written in the new folder")?;
            let back = target
                .read(name, MAX_FILE_BYTES)
                .map_err(|_| "a file written in the new folder cannot be read back")?;
            if back.as_deref() != Some(&bytes[..]) {
                return Err("a file written in the new folder did not read back as it was");
            }
        } else if userdata::EXCLUDED_FROM_BACKUPS.contains(&name) {
            let _ = target.exclude_from_backups(name);
        }
        moved.push(Moved::of(name, &bytes));
    }
    Ok((moved, left))
}

/// What step 4 did.
struct Removed {
    /// Files deleted from the old folder.
    removed: usize,
    /// Files left there: changed since they were copied, or not deleted
    /// this time (the record still names those).
    left: usize,
}

/// Step 4: deletes from `source` each file of `moved` that still holds
/// what was copied ([`PrivateDir::remove_unchanged`]), and writes the
/// record again with what is still to be deleted: the files whose
/// deletion failed. A file that something else wrote in the old folder
/// since it was copied is that program's (a development build of
/// tsubame, which keeps its data there, or an earlier version still
/// running), and is left there for good, as anything written there later
/// is.
fn remove(source: &PrivateDir, target: &PrivateDir, moved: &[Moved]) -> Removed {
    let mut removed = 0;
    let mut left = 0;
    let mut pending = Vec::new();
    for file in moved {
        match source.remove_unchanged(file.name, MAX_FILE_BYTES, |bytes| file.matches(bytes)) {
            Ok(Removal::Removed) => removed += 1,
            Ok(Removal::Changed) => left += 1,
            Ok(Removal::Gone) => {}
            Err(_) => {
                left += 1;
                pending.push(file.clone());
            }
        }
    }
    // Should this fail, the next start deletes again what still holds what
    // was copied.
    let _ = write_record(target, &Record::Moved(pending));
    Removed { removed, left }
}

/// A later start: the data was moved. Deletes what step 4 left of it.
fn finish(from: &Path, into: &Path, target: &PrivateDir, pending: &[Moved]) -> Settled {
    if pending.is_empty() {
        return Settled::new(into, None);
    }
    let event = match source(from) {
        Ok(Source::Here(source)) => match remove(&source, target, pending) {
            Removed {
                removed: 0,
                left: 0,
            } => None,
            Removed { removed, left } => Some(Event::FormerUserDataRemoved {
                files: removed,
                left,
                folder_removed: std::fs::remove_dir(from).is_ok(),
            }),
        },
        // Gone, or no longer the user's folder: nothing is left to delete.
        Ok(Source::Missing | Source::Refused(_)) => {
            let _ = write_record(target, &Record::Moved(Vec::new()));
            None
        }
        // Cannot be told this time: the record stays as it is, and a later
        // start tries again.
        Err(_) => None,
    };
    Settled::new(into, event)
}

fn why(error: &StoreError, otherwise: &'static str) -> &'static str {
    match error {
        StoreError::Untrusted(why) => why,
        _ => otherwise,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::userdata::{DICTIONARY_FILE, HISTORY_FILE, LEARNING_FILE, LEARNING_OFF_FILE};
    use std::fs;

    /// A scratch directory with the old folder (`old`) and the new (`new`)
    /// in it, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("tsubame-moving-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
        fn old(&self) -> PathBuf {
            self.0.join("old")
        }
        fn new_dir(&self) -> PathBuf {
            self.0.join("new")
        }
        /// The old folder as an earlier version left it.
        fn plant(&self, files: &[(&str, &[u8])]) {
            let old = PrivateDir::open(self.old()).unwrap();
            for (name, bytes) in files {
                old.write(name, bytes).unwrap();
            }
        }
        fn settle(&self) -> Settled {
            settle(&self.old(), &self.new_dir())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What the record in the new folder says.
    fn record(scratch: &Scratch) -> Option<Record> {
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        let bytes = new.read(RECORD_FILE, MAX_RECORD_BYTES).unwrap()?;
        parse_record(&bytes, &userdata::files())
    }

    /// The names in `dir`, sorted; none if it is not there.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = match fs::read_dir(dir) {
            Ok(entries) => entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => Vec::new(),
        };
        names.sort();
        names
    }

    const DATA: &[(&str, &[u8])] = &[
        (
            DICTIONARY_FILE,
            b"\xe3\x81\xa4\xe3\x81\xb0\xe3\x82\x81\t\xe7\x87\x95\t\xe5\x90\x8d\xe8\xa9\x9e\t\n",
        ),
        (LEARNING_FILE, b"lessons\n"),
        (LEARNING_OFF_FILE, b""),
        (HISTORY_FILE, b"what was written\n"),
        ("settings.tsv", b"keys.preset\tatok\n"),
        ("romaji.tsv", b"a\t\xe3\x81\x82\n"),
    ];

    /// The first start of a release: every file of the host's is copied,
    /// checked and recorded, then deleted in the old folder; what is not
    /// the host's stays, and so does the folder while it holds it. The
    /// input history keeps out of backups in its new place (macOS).
    #[test]
    fn the_data_is_copied_recorded_and_removed() {
        let scratch = Scratch::new("first");
        scratch.plant(DATA);
        fs::write(scratch.old().join("notes.txt"), b"the user's own").unwrap();

        let settled = scratch.settle();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(
            matches!(
                settled.event,
                Some(Event::UserDataMoved {
                    files: 6,
                    left: 0,
                    folder_removed: false
                })
            ),
            "{:?}",
            settled.event
        );
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        for (name, bytes) in DATA {
            assert_eq!(
                new.read(name, 1024).unwrap().as_deref(),
                Some(*bytes),
                "{name}"
            );
        }
        assert_eq!(names(&scratch.old()), ["notes.txt"]);
        assert_eq!(record(&scratch), Some(Record::Moved(Vec::new())));
        assert_eq!(
            new.is_excluded_from_backups(HISTORY_FILE).unwrap(),
            cfg!(target_os = "macos")
        );
        assert!(!new.is_excluded_from_backups(LEARNING_FILE).unwrap());

        // Once only: the next start finds the record and changes nothing.
        let again = scratch.settle();
        assert_eq!(again.dir, Some(scratch.new_dir()));
        assert!(again.event.is_none(), "{:?}", again.event);
        for (name, bytes) in DATA {
            assert_eq!(
                new.read(name, 1024).unwrap().as_deref(),
                Some(*bytes),
                "{name}"
            );
        }

        // With nothing else in it, the old folder goes too.
        let scratch = Scratch::new("first-empty");
        scratch.plant(DATA);
        let settled = scratch.settle();
        assert!(matches!(
            settled.event,
            Some(Event::UserDataMoved {
                files: 6,
                left: 0,
                folder_removed: true
            })
        ));
        assert!(!scratch.old().exists());
    }

    /// Cut short while copying: the record says a move is under way, and
    /// the new folder holds copies, one of them older than the old
    /// folder's file (the host used the old folder meanwhile, and the user
    /// taught it something), and one of a file the user has removed since
    /// (learning switched back on). The next start copies again from the
    /// old folder as it is.
    #[test]
    fn a_move_cut_short_while_copying_is_done_again() {
        let scratch = Scratch::new("before-record");
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        write_record(&new, &Record::Copying).unwrap();
        new.write(LEARNING_FILE, b"older lessons\n").unwrap();
        new.write(LEARNING_OFF_FILE, b"").unwrap();
        new.write(DICTIONARY_FILE, DATA[0].1).unwrap();
        scratch.plant(&[
            (LEARNING_FILE, b"newer lessons\n"),
            (DICTIONARY_FILE, DATA[0].1),
        ]);

        let settled = scratch.settle();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(matches!(
            settled.event,
            Some(Event::UserDataMoved {
                files: 2,
                left: 0,
                ..
            })
        ));
        assert_eq!(
            new.read(LEARNING_FILE, 100).unwrap().as_deref(),
            Some(&b"newer lessons\n"[..])
        );
        assert_eq!(
            new.read(LEARNING_OFF_FILE, 0).unwrap(),
            None,
            "learning is on"
        );
        assert_eq!(
            new.read(DICTIONARY_FILE, 1024).unwrap().as_deref(),
            Some(DATA[0].1)
        );
        assert!(!scratch.old().exists());
        assert_eq!(record(&scratch), Some(Record::Moved(Vec::new())));
    }

    /// Cut short while copying, and the old folder deleted since: the
    /// copies may be all that is left of the data. They are kept and used.
    #[test]
    fn copies_whose_old_folder_has_gone_are_kept() {
        let scratch = Scratch::new("old-gone");
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        write_record(&new, &Record::Copying).unwrap();
        new.write(LEARNING_FILE, b"lessons\n").unwrap();
        let settled = scratch.settle();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(settled.event.is_none(), "{:?}", settled.event);
        assert_eq!(
            new.read(LEARNING_FILE, 100).unwrap().as_deref(),
            Some(&b"lessons\n"[..])
        );
        assert_eq!(record(&scratch), Some(Record::Moved(Vec::new())));
    }

    /// No record, and the new folder holds files of the host's: they are
    /// the user's data (every move begins with its record, so no move made
    /// them; the record was deleted, or left out of a restore). Neither
    /// folder is changed, and the new one is used. A record that cannot be
    /// made sense of is taken the same way.
    #[test]
    fn without_a_record_what_the_new_folder_holds_is_kept() {
        for garbled in [
            None,
            Some(&b"\xff\xfe"[..]),
            Some(&b"# tsubame\nsomething else\n"[..]),
        ] {
            let scratch = Scratch::new("no-record");
            scratch.plant(&[(LEARNING_FILE, b"a development build's lessons\n")]);
            let new = PrivateDir::open(scratch.new_dir()).unwrap();
            new.write(LEARNING_FILE, b"the release's lessons\n")
                .unwrap();
            new.write(HISTORY_FILE, b"what was written\n").unwrap();
            if let Some(bytes) = garbled {
                new.write(RECORD_FILE, bytes).unwrap();
            }

            let settled = scratch.settle();
            assert_eq!(settled.dir, Some(scratch.new_dir()), "{garbled:?}");
            assert_eq!(
                new.read(LEARNING_FILE, 100).unwrap().as_deref(),
                Some(&b"the release's lessons\n"[..])
            );
            assert_eq!(
                new.read(HISTORY_FILE, 100).unwrap().as_deref(),
                Some(&b"what was written\n"[..])
            );
            assert_eq!(names(&scratch.old()), [LEARNING_FILE]);
            assert_eq!(
                fs::read(scratch.old().join(LEARNING_FILE)).unwrap(),
                b"a development build's lessons\n"
            );
            assert_eq!(record(&scratch), Some(Record::Moved(Vec::new())));
            assert!(
                matches!(
                    settled.event,
                    Some(Event::FormerUserDataRefused {
                        reason: "the new folder holds the user's data already"
                    })
                ),
                "{garbled:?}: {:?}",
                settled.event
            );
            // And the next start leaves it so.
            let again = scratch.settle();
            assert_eq!(again.dir, Some(scratch.new_dir()));
            assert!(again.event.is_none(), "{:?}", again.event);
            assert_eq!(names(&scratch.old()), [LEARNING_FILE]);
        }
    }

    /// A record that cannot be made sense of, and nothing of the host's in
    /// the new folder: the data is moved, as without a record.
    #[test]
    fn a_record_that_makes_no_sense_is_taken_for_none() {
        for garbled in [&b"\xff\xfe"[..], &b"# tsubame\nsomething else\n"[..]] {
            let scratch = Scratch::new("garbled");
            scratch.plant(DATA);
            let new = PrivateDir::open(scratch.new_dir()).unwrap();
            new.write(RECORD_FILE, garbled).unwrap();
            let settled = scratch.settle();
            assert_eq!(settled.dir, Some(scratch.new_dir()));
            assert!(
                matches!(
                    settled.event,
                    Some(Event::UserDataMoved {
                        files: 6,
                        left: 0,
                        folder_removed: true
                    })
                ),
                "{:?}",
                settled.event
            );
            for (name, bytes) in DATA {
                assert_eq!(new.read(name, 1024).unwrap().as_deref(), Some(*bytes));
            }
            assert_eq!(record(&scratch), Some(Record::Moved(Vec::new())));
        }
    }

    /// Two hosts of the user start at once, sharing both folders. The
    /// second read no record, and waits for the first's move (here the
    /// test's, with the lock held) before it does anything: by then the
    /// data was moved and deleted from the old folder, which stays because
    /// something else is in it. The second uses the new folder and deletes
    /// nothing, the copies least of all.
    #[test]
    fn a_host_waits_for_another_hosts_move() {
        let scratch = Scratch::new("two-hosts");
        scratch.plant(DATA);
        fs::write(scratch.old().join(".DS_Store"), b"Finder's").unwrap();
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        let lock = new.lock(LOCK_FILE, Duration::ZERO).unwrap().unwrap();
        let second = {
            let (old, into) = (scratch.old(), scratch.new_dir());
            std::thread::spawn(move || settle(&old, &into))
        };
        std::thread::sleep(Duration::from_millis(300));
        assert!(!second.is_finished(), "it waits");
        assert_eq!(record(&scratch), None, "and has not begun");
        assert_eq!(names(&scratch.new_dir()), [LOCK_FILE]);

        // The first host's move, all of it.
        let old = PrivateDir::open(scratch.old()).unwrap();
        let moved = DATA
            .iter()
            .map(|(name, bytes)| {
                new.write(name, bytes).unwrap();
                old.remove(name).unwrap();
                let name = *userdata::files().iter().find(|n| *n == name).unwrap();
                Moved::of(name, bytes)
            })
            .collect::<Vec<_>>();
        assert_eq!(moved.len(), DATA.len());
        write_record(&new, &Record::Moved(Vec::new())).unwrap();
        drop(lock);

        let settled = second.join().unwrap();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(settled.event.is_none(), "{:?}", settled.event);
        for (name, bytes) in DATA {
            assert_eq!(
                new.read(name, 1024).unwrap().as_deref(),
                Some(*bytes),
                "{name}"
            );
        }
        assert_eq!(names(&scratch.old()), [".DS_Store"]);
        assert_eq!(record(&scratch), Some(Record::Moved(Vec::new())));
    }

    /// Another host holds the lock for longer than a host waits: one with
    /// a move to make runs without the user's data that time, and changes
    /// nothing; one whose record says the data was moved uses the new
    /// folder and leaves the deleting for later.
    #[test]
    fn a_host_that_cannot_have_its_turn_changes_nothing() {
        let scratch = Scratch::new("lock-held");
        scratch.plant(DATA);
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        let _lock = new.lock(LOCK_FILE, Duration::ZERO).unwrap().unwrap();
        let wait = Duration::from_millis(100);
        let settled = settle_waiting(&scratch.old(), &scratch.new_dir(), wait);
        assert_eq!(settled.dir, None);
        assert!(matches!(
            settled.event,
            Some(Event::UserDataUnavailable {
                reason: "another host is moving the user's data"
            })
        ));
        assert_eq!(names(&scratch.new_dir()), [LOCK_FILE]);
        assert_eq!(names(&scratch.old()).len(), DATA.len());

        let pending = vec![Moved::of(LEARNING_FILE, DATA[1].1)];
        new.write(LEARNING_FILE, DATA[1].1).unwrap();
        write_record(&new, &Record::Moved(pending.clone())).unwrap();
        let settled = settle_waiting(&scratch.old(), &scratch.new_dir(), wait);
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(settled.event.is_none());
        assert!(
            scratch.old().join(LEARNING_FILE).exists(),
            "not deleted yet"
        );
        assert_eq!(record(&scratch), Some(Record::Moved(pending)));
    }

    /// Something is where the new folder should be and cannot be opened as
    /// it: a move may have been made into it, so the old folder may hold
    /// only what was left. Neither is used, and nothing changes. A new
    /// folder that is not there and cannot be made has had no move made
    /// into it: the old folder is used, as before.
    #[cfg(unix)]
    #[test]
    fn a_new_folder_that_cannot_be_opened_does_not_send_the_host_back() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let scratch = Scratch::new("unopened");
        scratch.plant(DATA);
        fs::write(scratch.new_dir(), b"a file").unwrap();
        let settled = scratch.settle();
        assert_eq!(settled.dir, None);
        assert!(matches!(
            settled.event,
            Some(Event::UserDataUnavailable { .. })
        ));
        assert_eq!(fs::read(scratch.new_dir()).unwrap(), b"a file");
        fs::remove_file(scratch.new_dir()).unwrap();

        let elsewhere = scratch.0.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, scratch.new_dir()).unwrap();
        assert_eq!(scratch.settle().dir, None);
        assert_eq!(names(&elsewhere), Vec::<String>::new());
        fs::remove_file(scratch.new_dir()).unwrap();
        assert_eq!(names(&scratch.old()).len(), DATA.len(), "nothing moved");

        let parent = scratch.0.join("closed");
        fs::create_dir(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
        if fs::create_dir(parent.join("probe")).is_ok() {
            eprintln!("SKIPPED: this user writes where the folder's mode says nobody may");
            return;
        }
        let settled = settle(&scratch.old(), &parent.join("new"));
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(settled.dir, Some(scratch.old()));
        assert!(matches!(
            settled.event,
            Some(Event::UserDataNotMoved { .. })
        ));
    }

    /// Without a record, a file of the host's in the new folder that
    /// cannot be read: whether the folder holds the user's data cannot be
    /// told, so neither folder is used or changed.
    #[cfg(unix)]
    #[test]
    fn a_new_folder_that_cannot_be_read_is_not_taken_for_empty() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("unreadable-new");
        scratch.plant(DATA);
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        new.write(LEARNING_FILE, b"the release's lessons\n")
            .unwrap();
        let file = scratch.new_dir().join(LEARNING_FILE);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&file).is_ok() {
            eprintln!("SKIPPED: this user reads what the file's mode says nobody may");
            return;
        }
        let settled = scratch.settle();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(settled.dir, None);
        assert!(matches!(
            settled.event,
            Some(Event::UserDataUnavailable {
                reason: "a file in the new folder cannot be read"
            })
        ));
        assert_eq!(record(&scratch), None);
        assert_eq!(
            new.read(LEARNING_FILE, 100).unwrap().as_deref(),
            Some(&b"the release's lessons\n"[..])
        );
        assert_eq!(names(&scratch.old()).len(), DATA.len());
    }

    /// A file of the old folder that the system does not let the host read
    /// (its permissions) is left there, and the rest is moved: otherwise
    /// every start would stop at it, and the data would stay where other
    /// programs can read it.
    #[cfg(unix)]
    #[test]
    fn a_file_the_host_may_not_read_is_left_and_the_rest_moved() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("unreadable-old");
        scratch.plant(DATA);
        let file = scratch.old().join(HISTORY_FILE);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&file).is_ok() {
            eprintln!("SKIPPED: this user reads what the file's mode says nobody may");
            return;
        }
        let settled = scratch.settle();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(
            matches!(
                settled.event,
                Some(Event::UserDataMoved {
                    files: 5,
                    left: 1,
                    folder_removed: false
                })
            ),
            "{:?}",
            settled.event
        );
        assert_eq!(names(&scratch.old()), [HISTORY_FILE]);
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        assert_eq!(new.read(HISTORY_FILE, 100).unwrap(), None);
        assert_eq!(
            new.read(LEARNING_FILE, 100).unwrap().as_deref(),
            Some(DATA[1].1)
        );
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }

    /// The old folder cannot be looked at when a later start is to finish
    /// deleting from it: the record stays as it is, and the start after
    /// that deletes what is left.
    #[cfg(unix)]
    #[test]
    fn deleting_what_is_left_waits_while_the_old_folder_cannot_be_read() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("finish-later");
        let closed = scratch.0.join("closed");
        let from = closed.join("old");
        let old = PrivateDir::open(&from).unwrap();
        old.write(LEARNING_FILE, DATA[1].1).unwrap();
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        new.write(LEARNING_FILE, DATA[1].1).unwrap();
        let pending = vec![Moved::of(LEARNING_FILE, DATA[1].1)];
        write_record(&new, &Record::Moved(pending.clone())).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(&closed).is_ok() {
            fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
            eprintln!("SKIPPED: this user reads what the folder's mode says nobody may");
            return;
        }
        let settled = settle(&from, &scratch.new_dir());
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(settled.event.is_none(), "{:?}", settled.event);
        assert_eq!(record(&scratch), Some(Record::Moved(pending)));

        let settled = settle(&from, &scratch.new_dir());
        assert!(matches!(
            settled.event,
            Some(Event::FormerUserDataRemoved {
                files: 1,
                left: 0,
                folder_removed: true
            })
        ));
        assert!(!from.exists());
        assert_eq!(record(&scratch), Some(Record::Moved(Vec::new())));
    }

    /// Cut short after the record, while the old files were being deleted:
    /// the next start deletes what the record names and still holds what
    /// was copied, and leaves alone what changed there since (a
    /// development build of tsubame keeps its data in the old folder) and
    /// whatever it does not name. Nothing in the new folder is written
    /// over.
    #[test]
    fn a_move_cut_short_after_its_record_is_finished() {
        let scratch = Scratch::new("after-record");
        scratch.plant(DATA);
        let new = PrivateDir::open(scratch.new_dir()).unwrap();
        for (name, bytes) in DATA {
            new.write(name, bytes).unwrap();
        }
        let moved: Vec<Moved> = DATA
            .iter()
            .map(|(name, bytes)| {
                let name = *userdata::files()
                    .iter()
                    .find(|known| *known == name)
                    .unwrap();
                Moved::of(name, bytes)
            })
            .collect();
        write_record(&new, &Record::Moved(moved)).unwrap();
        // Since then: the new folder's learning moved on, and something
        // wrote the old folder's history anew.
        new.write(LEARNING_FILE, b"lessons, and more\n").unwrap();
        let old = PrivateDir::open(scratch.old()).unwrap();
        old.write(HISTORY_FILE, b"written by a development build\n")
            .unwrap();
        old.write("keys.tsv", b"not moved\n").unwrap();

        let settled = scratch.settle();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(
            matches!(
                settled.event,
                Some(Event::FormerUserDataRemoved {
                    files: 5,
                    left: 1,
                    folder_removed: false
                })
            ),
            "{:?}",
            settled.event
        );
        assert_eq!(names(&scratch.old()), [HISTORY_FILE, "keys.tsv"]);
        assert_eq!(
            new.read(LEARNING_FILE, 100).unwrap().as_deref(),
            Some(&b"lessons, and more\n"[..])
        );
        assert_eq!(
            new.read(HISTORY_FILE, 100).unwrap().as_deref(),
            Some(DATA[3].1)
        );
        assert_eq!(new.read("keys.tsv", 100).unwrap(), None);
        assert_eq!(record(&scratch), Some(Record::Moved(Vec::new())));

        // What a development build writes in the old folder later is left
        // alone, even a file the same as one that was moved (learning
        // switched off there: an empty learning.off).
        fs::write(scratch.old().join(LEARNING_OFF_FILE), b"").unwrap();
        let later = scratch.settle();
        assert!(later.event.is_none(), "{:?}", later.event);
        assert_eq!(
            names(&scratch.old()),
            [HISTORY_FILE, "keys.tsv", LEARNING_OFF_FILE]
        );
    }

    /// No old folder: nothing to move, the new folder is used and the
    /// record says so; an old folder that appears later is not moved.
    #[test]
    fn without_an_old_folder_the_new_one_is_used_from_the_start() {
        let scratch = Scratch::new("no-old");
        let settled = scratch.settle();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(settled.event.is_none());
        assert_eq!(names(&scratch.new_dir()), [RECORD_FILE, LOCK_FILE]);
        assert!(!scratch.old().exists(), "not created");

        scratch.plant(&[(LEARNING_FILE, b"a development build's\n")]);
        let later = scratch.settle();
        assert!(later.event.is_none());
        assert_eq!(names(&scratch.old()), [LEARNING_FILE]);
        assert_eq!(names(&scratch.new_dir()), [RECORD_FILE, LOCK_FILE]);
    }

    /// An old folder that fails the checks is neither read nor changed:
    /// a link to somewhere else, or a file of the host's that is a link.
    #[cfg(unix)]
    #[test]
    fn what_fails_the_checks_is_left_alone() {
        use std::os::unix::fs::symlink;
        let scratch = Scratch::new("links");
        let elsewhere = scratch.0.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join(LEARNING_FILE), b"not the user's").unwrap();
        symlink(&elsewhere, scratch.old()).unwrap();
        let settled = scratch.settle();
        assert_eq!(settled.dir, Some(scratch.new_dir()));
        assert!(matches!(
            settled.event,
            Some(Event::FormerUserDataRefused { .. })
        ));
        assert_eq!(names(&elsewhere), [LEARNING_FILE]);
        assert_eq!(names(&scratch.new_dir()), [RECORD_FILE, LOCK_FILE]);

        let scratch = Scratch::new("file-link");
        scratch.plant(&[(DICTIONARY_FILE, DATA[0].1)]);
        symlink(
            elsewhere.join(LEARNING_FILE),
            scratch.old().join(LEARNING_FILE),
        )
        .unwrap();
        let settled = scratch.settle();
        assert!(matches!(
            settled.event,
            Some(Event::UserDataMoved {
                files: 1,
                left: 1,
                folder_removed: false
            })
        ));
        assert_eq!(names(&scratch.old()), [LEARNING_FILE]);
        assert_eq!(
            fs::read(elsewhere.join(LEARNING_FILE)).unwrap(),
            b"not the user's"
        );
        assert_eq!(
            names(&scratch.new_dir()),
            [RECORD_FILE, LOCK_FILE, DICTIONARY_FILE]
        );
    }

    /// A new folder that cannot be written: the data stays and is used
    /// where it is, and nothing there changes.
    #[cfg(unix)]
    #[test]
    fn a_move_that_cannot_be_done_keeps_the_old_folder() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("read-only");
        scratch.plant(DATA);
        fs::create_dir(scratch.new_dir()).unwrap();
        fs::set_permissions(scratch.new_dir(), fs::Permissions::from_mode(0o500)).unwrap();
        if fs::write(scratch.new_dir().join("probe"), b"").is_ok() {
            eprintln!("SKIPPED: this user writes where the folder's mode says nobody may");
            return;
        }
        let settled = scratch.settle();
        fs::set_permissions(scratch.new_dir(), fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(settled.dir, Some(scratch.old()));
        assert!(matches!(
            settled.event,
            Some(Event::UserDataNotMoved { .. })
        ));
        let old = PrivateDir::open(scratch.old()).unwrap();
        for (name, bytes) in DATA {
            assert_eq!(
                old.read(name, 1024).unwrap().as_deref(),
                Some(*bytes),
                "{name}"
            );
        }
        assert_eq!(names(&scratch.new_dir()), Vec::<String>::new());

        // Writable again: the next start moves it.
        let settled = scratch.settle();
        assert!(matches!(
            settled.event,
            Some(Event::UserDataMoved { files: 6, .. })
        ));
        assert_eq!(settled.dir, Some(scratch.new_dir()));
    }

    #[test]
    fn a_record_reads_back_as_it_was_written() {
        let known = userdata::files();
        let moved = vec![
            Moved::of(userdata::LEARNING_FILE, b"lessons"),
            Moved::of(userdata::LEARNING_OFF_FILE, b""),
        ];
        let text = record_text(&Record::Moved(moved.clone()));
        assert!(text.starts_with("# "));
        assert_eq!(
            parse_record(text.as_bytes(), &known),
            Some(Record::Moved(moved.clone()))
        );
        let copying = record_text(&Record::Copying);
        assert_eq!(
            parse_record(copying.as_bytes(), &known),
            Some(Record::Copying)
        );
        // Not the host's file, or not a line of the record: skipped.
        let odd = format!("{text}notes.txt\t3\t0\nlearning.tsv\tx\t0\nlearning.tsv\t1\t0\t0\n");
        assert_eq!(
            parse_record(odd.as_bytes(), &known),
            Some(Record::Moved(moved))
        );
        // Nothing to make sense of.
        assert_eq!(parse_record(&[0xff, 0xfe], &known), None);
        assert_eq!(parse_record(b"# only a comment\n", &known), None);
        assert_eq!(parse_record(b"", &known), None);
        assert_eq!(parse_record(b"learning.tsv\t1\t0\n", &known), None);
    }

    #[test]
    fn every_file_of_the_host_is_moved() {
        let files = userdata::files();
        for name in [
            "user-dictionary.tsv",
            "learning.tsv",
            "learning.off",
            "input-history.tsv",
            "settings.tsv",
            "keys.tsv",
            "romaji.tsv",
            "learning.tsv.damaged",
            "user-dictionary.tsv.damaged",
            "user-dictionary.tsv.before-repair",
            "input-history.tsv.damaged",
            "hidden-suggestions.tsv",
            "hidden-suggestions.tsv.damaged",
        ] {
            assert!(files.contains(&name), "{name}");
        }
        assert!(!files.contains(&RECORD_FILE));
    }
}
