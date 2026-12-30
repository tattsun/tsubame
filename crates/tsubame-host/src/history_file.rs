//! The input history's file (`input-history.tsv`), and that of what the user
//! took off the suggestions (`hidden-suggestions.tsv`), which is kept the
//! same way ([`Names`]): in plain text on macOS and Linux, encrypted for the user on Windows (`docs/user-data.md`,
//! "Encryption"; the form is `tsubame_ipc::store::sealed`).
//!
//! What is encrypted is the text the history is kept as everywhere
//! (`tsubame_core::user::history`), whole, with its count and checksum, so
//! everything that is checked of the text still is.
//!
//! # From plain text to encrypted
//!
//! Versions up to 0.5.2 wrote the text itself on Windows too. A history
//! found in plain text is loaded as it always was, and then:
//!
//! 1. it is encrypted in memory, decrypted again and compared;
//! 2. it takes the place of the plain file, under the same name, in one
//!    rename ([`PrivateDir::write`]). Before it there is the whole plain
//!    file, after it the whole encrypted one, and nothing in between;
//! 3. what else is there in plain text is deleted: a damaged file set aside
//!    by an earlier version, and temporary copies left by one that was
//!    killed.
//!
//! Whatever stops this, the next start finds one of the two files whole and
//! goes on from there: step 3 looks at the folder, not at what an earlier
//! run did. A plain file that is itself damaged is encrypted as it is, set
//! aside, and then deleted; it, too, is there until its copy is.
//!
//! # When it cannot be opened
//!
//! That the system does not unwrap the key may pass, or not (a password
//! that was reset, another PC), and which it is is not something it says.
//! So the file stays where it is at first ([`Found::Locked`]), the host
//! starts with an empty history, and the saving thread tries again
//! [`TRIES`] times within a little more than one of its intervals
//! ([`HistoryFile::open_again`]): two and a half seconds. What it then
//! opens goes under what was typed meanwhile. Until then the history is
//! not saved, because that would write over the file; a host that stops
//! before leaves it for the next one. After the last try it is set aside,
//! as a file that is damaged is at once.
//!
//! # When it cannot be encrypted
//!
//! The history is then not written at all: never in plain text instead.
//! What is on disk stays, what is in memory goes on being used, and the
//! host tries again, at longer and longer intervals ([`Backoff`]). All of
//! it happens on the saving thread, which no keystroke waits for. After a
//! few failures in a row an empty file, [`HISTORY_UNSAVED_FILE`], tells the
//! settings program, until the history is saved.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tsubame_core::user::hidden;
use tsubame_core::user::history::MAX_FILE_BYTES;
use tsubame_ipc::store::sealed::{self, Crypto, MAX_OVERHEAD, SealError, Secret};
use tsubame_ipc::store::{PrivateDir, StoreError};

use crate::userdata::{
    DAMAGED_HIDDEN_FILE, DAMAGED_HISTORY_FILE, HIDDEN_FILE, HISTORY_FILE, HISTORY_UNSAVED_FILE,
    reason,
};

/// The longest wait before saving the history is tried again.
const LONGEST_WAIT: Duration = Duration::from_secs(5 * 60);
/// How often a file whose key the system did not unwrap is tried again.
const TRIES: u32 = 4;
/// Failures in a row after which the settings program is told. A file that
/// a virus scanner has open for a moment is no reason to.
const TELL_AFTER: u32 = 3;

/// How long to wait before trying again something that failed: twice as
/// long after each failure in a row, up to [`LONGEST_WAIT`].
#[derive(Debug, Default)]
struct Backoff {
    failures: u32,
    until: Option<Instant>,
}

impl Backoff {
    fn waiting(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }

    /// After a failure at `now`; `first` is the wait after the first.
    fn failed(&mut self, now: Instant, first: Duration) {
        let doubled = 1u32.checked_shl(self.failures).unwrap_or(u32::MAX);
        let wait = first.saturating_mul(doubled).min(LONGEST_WAIT);
        self.failures = self.failures.saturating_add(1);
        self.until = Some(now + wait);
    }

    fn succeeded(&mut self) {
        *self = Backoff::default();
    }
}

/// The names of a file kept as this module says, and the most bytes of its
/// text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Names {
    pub(crate) file: &'static str,
    /// Where one that could not be used is moved.
    pub(crate) damaged: &'static str,
    /// The empty file that tells the settings program that it is not being
    /// saved. What keeps one of the two files from being saved keeps the
    /// other from it too, so the history's speaks for both.
    unsaved: Option<&'static str>,
    most: usize,
}

impl Names {
    /// The input history.
    pub(crate) const HISTORY: Names = Names {
        file: HISTORY_FILE,
        damaged: DAMAGED_HISTORY_FILE,
        unsaved: Some(HISTORY_UNSAVED_FILE),
        most: MAX_FILE_BYTES,
    };
    /// What the user took off the suggestions.
    pub(crate) const HIDDEN: Names = Names {
        file: HIDDEN_FILE,
        damaged: DAMAGED_HIDDEN_FILE,
        unsaved: None,
        most: hidden::MAX_FILE_BYTES,
    };
}

/// What the history is when it is saved.
pub(crate) struct Current<'a> {
    /// The revision, read before anything else of the history: a change in
    /// between is written now and again next time, never missed.
    pub(crate) revision: u64,
    /// Whether there is nothing to keep, and so no file.
    pub(crate) empty: bool,
    /// The history as text.
    pub(crate) text: &'a dyn Fn() -> String,
}

/// What [`HistoryFile::load`] found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// No file, or one that was loaded.
    Loaded,
    /// The system does not unwrap the key now. The file is where it was;
    /// [`HistoryFile::open_again`] is to be called.
    Locked,
    /// A file that could not be used; `set_aside` says whether it has been
    /// moved out of the way.
    Damaged { set_aside: bool },
}

/// Why the history was not saved.
#[derive(Debug)]
pub(crate) enum Failed {
    /// The file could not be encrypted.
    Seal(SealError),
    /// Or not be written.
    Store(StoreError),
    /// It failed before, and is not tried again yet.
    Waiting,
    /// A test stopped here.
    #[cfg(test)]
    Stopped,
}

impl Failed {
    /// What the log says.
    pub(crate) fn reason(&self) -> &'static str {
        match self {
            Failed::Seal(error) => error.reason(),
            Failed::Store(error) => reason(error),
            Failed::Waiting => "it failed before",
            #[cfg(test)]
            Failed::Stopped => "stopped",
        }
    }
}

impl From<SealError> for Failed {
    fn from(error: SealError) -> Self {
        Failed::Seal(error)
    }
}

impl From<StoreError> for Failed {
    fn from(error: StoreError) -> Self {
        Failed::Store(error)
    }
}

/// A file whose key is tried again ([`HistoryFile::open_again`]).
#[derive(Debug)]
struct Locked {
    bytes: Secret,
    /// How often it was tried again.
    tried: u32,
    /// When it is next.
    at: Instant,
}

/// The input history's file, and what is still to be done about it.
#[derive(Debug)]
pub(crate) struct HistoryFile {
    names: Names,
    /// What it is encrypted with; `None`: it is plain text.
    crypto: Option<Arc<dyn Crypto>>,
    /// The revision of the history that is on disk.
    saved: u64,
    /// Whether what is on disk is in plain text and is to be encrypted,
    /// changed or not.
    in_plain: bool,
    /// A damaged file in plain text that is still under its name: to be
    /// encrypted and set aside before anything takes its place.
    damaged: Option<Secret>,
    /// An encrypted file whose key the system did not unwrap yet.
    locked: Option<Locked>,
    /// Whether to look for what else is there in plain text.
    look_for_plain: bool,
    /// Whether the file of [`Names::unsaved`] may be there: from this run, or an
    /// earlier one.
    told: bool,
    saving: Backoff,
    tidying: Backoff,
    /// The wait after a first failure.
    interval: Duration,
    /// A test's: how many steps to take before stopping, as if killed.
    #[cfg(test)]
    steps_left: Option<u32>,
}

impl HistoryFile {
    /// `interval` is how often the host saves.
    pub(crate) fn new(
        names: Names,
        crypto: Option<Arc<dyn Crypto>>,
        interval: Duration,
    ) -> HistoryFile {
        let sealing = crypto.is_some();
        HistoryFile {
            names,
            crypto,
            saved: 0,
            in_plain: false,
            damaged: None,
            locked: None,
            look_for_plain: sealing,
            told: sealing && names.unsaved.is_some(),
            saving: Backoff::default(),
            tidying: Backoff::default(),
            interval,
            #[cfg(test)]
            steps_left: None,
        }
    }

    /// Moves a file that cannot be used out of the way.
    fn set_aside(&self, dir: &PrivateDir) -> Found {
        Found::Damaged {
            set_aside: dir
                .set_aside(self.names.file, self.names.damaged)
                .unwrap_or(false),
        }
    }

    /// Reads the file and gives its text to `load`, which says whether it
    /// could use it. To be followed by [`HistoryFile::loaded`], unless what
    /// was made of the text is to be written in its place.
    ///
    /// The limits are those of the text, in either form: a file whose text
    /// is larger than [`Names::most`] is [`StoreError::TooLarge`], which
    /// is known before anything is decrypted, and `load` holds the text to
    /// the others.
    pub(crate) fn load(
        &mut self,
        dir: &PrivateDir,
        load: impl FnOnce(&str) -> bool,
    ) -> Result<Found, StoreError> {
        let most = match self.crypto {
            Some(_) => self.names.most + MAX_OVERHEAD,
            None => self.names.most,
        };
        let Some(bytes) = dir.read(self.names.file, most)?.map(Secret::from) else {
            return Ok(Found::Loaded);
        };
        let load = |text: &[u8]| std::str::from_utf8(text).is_ok_and(load);
        let usable = match &self.crypto {
            Some(crypto) if sealed::is_sealed(&bytes) => {
                match sealed::unseal(&**crypto, &bytes, self.names.most) {
                    Ok(text) => load(&text),
                    Err(SealError::TooLarge) => return Err(StoreError::TooLarge),
                    // It may in a moment. Why it does not now is not told
                    // apart: which error Windows gives is not something to
                    // rely on.
                    Err(SealError::Key) => {
                        self.locked = Some(Locked {
                            bytes,
                            tried: 0,
                            at: Instant::now() + self.try_after(0),
                        });
                        return Ok(Found::Locked);
                    }
                    Err(_) => false,
                }
            }
            Some(_) if bytes.len() > self.names.most => return Err(StoreError::TooLarge),
            Some(_) => {
                self.in_plain = load(&bytes);
                if !self.in_plain {
                    self.damaged = Some(bytes);
                    let set_aside = self.set_damaged_aside(dir).is_ok();
                    return Ok(Found::Damaged { set_aside });
                }
                true
            }
            None => load(&bytes),
        };
        if usable {
            return Ok(Found::Loaded);
        }
        Ok(self.set_aside(dir))
    }

    /// The wait before a locked file is tried for the `tried + 1`st time:
    /// with the host's interval of two seconds 250, 500, 750 and 1,000 ms.
    fn try_after(&self, tried: u32) -> Duration {
        self.interval * (tried + 1) / 8
    }

    /// How long from `now` until [`HistoryFile::open_again`] has something
    /// to do; `None`: it has not.
    pub(crate) fn opens_again_in(&self, now: Instant) -> Option<Duration> {
        let locked = self.locked.as_ref()?;
        Some(locked.at.saturating_duration_since(now))
    }

    /// Tries a locked file again if it is time, or if the host is stopping
    /// (`last`). `load` is that of [`HistoryFile::load`], for a history that
    /// was gone on with. `None`: nothing was found out.
    pub(crate) fn open_again(
        &mut self,
        dir: &PrivateDir,
        now: Instant,
        last: bool,
        load: impl FnOnce(&str) -> bool,
    ) -> Option<Found> {
        let crypto = self.crypto.clone()?;
        let mut locked = self.locked.take_if(|locked| last || now >= locked.at)?;
        let text = match sealed::unseal(&*crypto, &locked.bytes, self.names.most) {
            Err(SealError::Key) if last || locked.tried + 1 < TRIES => {
                locked.tried += 1;
                locked.at = now + self.try_after(locked.tried);
                self.locked = Some(locked);
                return None;
            }
            text => text.ok(),
        };
        if text.is_some_and(|text| std::str::from_utf8(&text).is_ok_and(load)) {
            Some(Found::Loaded)
        } else {
            Some(self.set_aside(dir))
        }
    }

    /// The history at `revision` is what was read from the disk.
    pub(crate) fn loaded(&mut self, revision: u64) {
        self.saved = revision;
    }

    /// Writes the history if it changed since it was written, or is on disk
    /// in plain text and should not be. `last`: the host is stopping, so
    /// this is not put off. `Ok(false)`: written, but without the mark that
    /// keeps it out of backups ([`PrivateDir::write_excluded_from_backups`]).
    pub(crate) fn save(
        &mut self,
        dir: &PrivateDir,
        current: &Current<'_>,
        now: Instant,
        last: bool,
    ) -> Result<bool, Failed> {
        let changed = current.revision != self.saved || self.in_plain;
        if self.crypto.is_none() {
            let mut marked = true;
            if changed && current.empty {
                dir.remove(self.names.file)?;
            } else if changed {
                marked =
                    dir.write_excluded_from_backups(self.names.file, (current.text)().as_bytes())?;
            }
            self.saved = current.revision;
            return Ok(marked);
        }
        if self.locked.is_some() {
            // Not over a file that may still open.
            return Ok(true);
        }

        if changed && current.empty && self.damaged.is_none() {
            // Cleared: that takes no encryption, and does not wait for it.
            dir.remove(self.names.file)?;
            self.saved = current.revision;
            self.in_plain = false;
            self.saving.succeeded();
        } else if changed || self.damaged.is_some() {
            if self.saving.waiting(now) && !last {
                return Err(Failed::Waiting);
            }
            if let Err(error) = self.write_sealed(dir, current, changed) {
                self.saving.failed(now, self.interval);
                if self.saving.failures >= TELL_AFTER
                    && let Some(unsaved) = self.names.unsaved
                {
                    self.told = true;
                    // If this cannot be written either, nothing can be said.
                    let _ = dir.write(unsaved, b"");
                }
                return Err(error);
            }
            self.saving.succeeded();
        }
        if self.told
            && let Some(unsaved) = self.names.unsaved
            && dir.remove(unsaved).is_ok()
        {
            self.told = false;
        }

        // Only now: first the history is safe, then what is left over goes.
        if self.look_for_plain {
            if self.tidying.waiting(now) && !last {
                return Err(Failed::Waiting);
            }
            if let Err(error) = self.remove_plain(dir) {
                self.tidying.failed(now, self.interval);
                return Err(error);
            }
            self.look_for_plain = false;
        }
        Ok(true)
    }

    /// Forgets a damaged file, set aside or not yet, and a locked one: what
    /// it holds was cleared.
    pub(crate) fn forget_damaged(&mut self, dir: &PrivateDir) -> Result<(), StoreError> {
        if self.damaged.is_some() || self.locked.is_some() {
            dir.remove(self.names.file)?;
            self.damaged = None;
            self.locked = None;
        }
        dir.remove(self.names.damaged).map(|_| ())
    }

    fn write_sealed(
        &mut self,
        dir: &PrivateDir,
        current: &Current<'_>,
        changed: bool,
    ) -> Result<(), Failed> {
        self.set_damaged_aside(dir)?;
        if changed && !current.empty {
            let crypto = self.crypto.clone().ok_or(SealError::Encrypt)?;
            let text = Secret::from((current.text)().into_bytes());
            let file = sealed::seal(&*crypto, &text)?;
            if self.in_plain {
                // The plain file is about to go for this one: make sure
                // that it can be read, by this user, with this system.
                let back = sealed::unseal(&*crypto, &file, self.names.most)?;
                if back != text {
                    return Err(SealError::Altered.into());
                }
            }
            drop(text);
            self.step()?;
            dir.write(self.names.file, &file)?;
            self.in_plain = false;
            self.step()?;
        }
        self.saved = current.revision;
        Ok(())
    }

    /// Encrypts a damaged plain file as it is, sets that aside, and deletes
    /// the plain one.
    fn set_damaged_aside(&mut self, dir: &PrivateDir) -> Result<(), Failed> {
        let (Some(bytes), Some(crypto)) = (&self.damaged, &self.crypto) else {
            return Ok(());
        };
        let copy = sealed::seal(&**crypto, bytes)?;
        self.step()?;
        dir.write(self.names.damaged, &copy)?;
        self.step()?;
        dir.remove(self.names.file)?;
        self.damaged = None;
        self.step()
    }

    /// Deletes what earlier versions left in plain text besides the file.
    fn remove_plain(&mut self, dir: &PrivateDir) -> Result<(), Failed> {
        match dir.is_plain(self.names.damaged) {
            Ok(true) => {
                dir.remove(self.names.damaged)?;
            }
            // Not a file, so nothing the host put there.
            Ok(false) | Err(StoreError::Untrusted(_)) => {}
            Err(error) => return Err(error.into()),
        }
        self.step()?;
        for file in [self.names.file, self.names.damaged] {
            dir.remove_plain_leftovers(file)?;
        }
        self.step()
    }

    /// Between two steps that change the folder: where a test stops.
    fn step(&mut self) -> Result<(), Failed> {
        #[cfg(test)]
        if let Some(left) = &mut self.steps_left {
            if *left == 0 {
                return Err(Failed::Stopped);
            }
            *left -= 1;
        }
        Ok(())
    }
}

// Windows' own cryptography on Windows, a stand-in elsewhere.
#[cfg(test)]
#[path = "../../tsubame-ipc/tests/common/sealing.rs"]
mod sealing;

#[cfg(test)]
mod tests {
    use super::sealing::{Fault, Faulty, crypto, plain_history as history, text_of};
    use super::*;
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use tsubame_core::user::history::{History, MAX_ENTRIES};

    /// In every text of these tests: what must not be readable on disk.
    const TYPED: &str = "お世話になっております";
    const INTERVAL: Duration = Duration::from_secs(2);

    /// A data folder, removed when the test ends.
    struct Folder(PrivateDir);

    impl Folder {
        fn new(name: &str) -> Folder {
            let path = std::env::temp_dir().join(format!(
                "tsubame-history-file-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            Folder(PrivateDir::open(path).unwrap())
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn plant(&self, name: &str, bytes: &[u8]) {
            std::fs::write(self.path(name), bytes).unwrap();
        }

        fn files(&self) -> BTreeMap<String, Vec<u8>> {
            std::fs::read_dir(self.0.path())
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    let bytes = std::fs::read(entry.path()).unwrap();
                    (entry.file_name().into_string().unwrap(), bytes)
                })
                .collect()
        }

        /// The files in which what was typed can be read.
        fn readable(&self) -> Vec<String> {
            let typed = TYPED.as_bytes();
            self.files()
                .into_iter()
                .filter(|(_, bytes)| bytes.windows(typed.len()).any(|window| window == typed))
                .map(|(name, _)| name)
                .collect()
        }

        /// What the file `name` holds, encrypted or not.
        fn text(&self, name: &str) -> Option<String> {
            let bytes = self.files().remove(name)?;
            Some(String::from_utf8(text_of(&bytes).unwrap()).unwrap())
        }

        fn is_sealed(&self, name: &str) -> bool {
            sealed::is_sealed(&self.files()[name])
        }

        /// A host's start, which stops after `steps` steps if it is given
        /// any: what it loaded, and the file.
        fn start(
            &self,
            crypto: Option<Arc<dyn Crypto>>,
            steps: Option<u32>,
        ) -> (Option<String>, Found, HistoryFile) {
            let mut file = HistoryFile::new(Names::HISTORY, crypto, INTERVAL);
            file.steps_left = steps;
            let mut loaded = None;
            let found = file
                .load(&self.0, |text| {
                    let usable = History::parse(text).is_ok();
                    if usable {
                        loaded = Some(text.to_string());
                    }
                    usable
                })
                .unwrap();
            file.loaded(1);
            (loaded, found, file)
        }

        /// One turn of the saving thread, with `text` in memory.
        fn save(
            &self,
            file: &mut HistoryFile,
            revision: u64,
            text: Option<&str>,
            now: Instant,
            last: bool,
        ) -> Result<bool, Failed> {
            let current = Current {
                revision,
                empty: text.is_none(),
                text: &|| text.unwrap().to_string(),
            };
            file.save(&self.0, &current, now, last)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.path());
        }
    }

    fn typed() -> String {
        history([("あした", "明日"), ("おせわになっております", TYPED)])
    }

    /// The steps of the move from plain text to encrypted, each cut short,
    /// and the next start cut short at each of its steps too. At every
    /// point the history is on disk whole, the next start has all of it,
    /// and once one has run through, nothing can be read any more.
    #[test]
    fn a_plain_history_is_encrypted_whatever_cuts_it_short() {
        let text = typed();
        let folder = Folder::new("moved");
        // As an earlier version left it: the history, a damaged one it had
        // set aside, and copies it was killed in the middle of writing.
        let plant = || {
            for name in folder.files().keys() {
                std::fs::remove_file(folder.path(name)).unwrap();
            }
            folder.plant(HISTORY_FILE, text.as_bytes());
            folder.plant(DAMAGED_HISTORY_FILE, &text.as_bytes()[..text.len() - 9]);
            folder.plant(".input-history.tsv.17.tmp", text.as_bytes());
            folder.plant(
                ".input-history.tsv.18.tmp",
                &text.as_bytes()[..text.len() - 30],
            );
            assert_eq!(folder.readable().len(), 4);
        };
        // Starts, loads the history and saves until done or stopped.
        let run = |steps: Option<u32>| {
            let (loaded, found, mut file) = folder.start(Some(crypto()), steps);
            assert_eq!(found, Found::Loaded);
            assert_eq!(loaded.as_ref(), Some(&text), "nothing was lost");
            let stopped = match folder.save(&mut file, 1, Some(&text), Instant::now(), false) {
                Ok(_) => false,
                Err(Failed::Stopped) => true,
                Err(error) => panic!("{error:?}"),
            };
            assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&text));
            stopped
        };
        let done = || {
            assert_eq!(folder.readable(), [""; 0]);
            assert!(folder.is_sealed(HISTORY_FILE));
            assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&text));
            assert_eq!(folder.files().len(), 1, "{:?}", folder.files().keys());
        };

        let mut first = 0;
        loop {
            plant();
            if !run(Some(first)) {
                break;
            }
            let mut second = 0;
            while {
                plant();
                assert!(run(Some(first)));
                run(Some(second))
            } {
                assert!(!run(None));
                done();
                second += 1;
            }
            done();
            first += 1;
        }
        done();
        // Before the rename, after it, and after each of the two kinds of
        // left-overs went.
        assert_eq!(first, 4);
        // Nothing is left to do.
        let before = folder.files();
        assert!(!run(None));
        assert_eq!(folder.files(), before);
    }

    /// Killed inside the write itself: the temporary file is there in part
    /// or whole, and the plain file is untouched.
    #[test]
    fn a_write_cut_short_leaves_the_plain_history_to_start_from() {
        let text = typed();
        let new = sealed::seal(&*crypto(), text.as_bytes()).unwrap();
        for written in [0, 1, 7, 8, 100, new.len() / 2, new.len() - 1, new.len()] {
            let folder = Folder::new("cut-write");
            folder.plant(HISTORY_FILE, text.as_bytes());
            folder.plant(".input-history.tsv.4242.tmp", &new[..written]);
            let (loaded, _, mut file) = folder.start(Some(crypto()), None);
            assert_eq!(loaded.as_ref(), Some(&text));
            folder
                .save(&mut file, 1, Some(&text), Instant::now(), false)
                .unwrap();
            assert_eq!(folder.readable(), [""; 0]);
            assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&text));
        }
    }

    /// A plain file that is damaged is set aside encrypted, as it is; at
    /// every point where that is cut short one of the two holds it.
    #[test]
    fn a_damaged_plain_history_is_set_aside_encrypted() {
        let text = typed();
        let damaged = &text[..text.len() - 9];
        let mut steps = 0;
        loop {
            let folder = Folder::new("damaged-plain");
            folder.plant(HISTORY_FILE, damaged.as_bytes());
            let (loaded, found, _) = folder.start(Some(crypto()), Some(steps));
            assert_eq!(loaded, None);
            let stopped = found == Found::Damaged { set_aside: false };
            assert!(
                [HISTORY_FILE, DAMAGED_HISTORY_FILE]
                    .iter()
                    .any(|name| folder.text(name).as_deref() == Some(damaged)),
                "after {steps} steps"
            );
            // The next start finishes it, if there is anything to finish.
            let (_, _, mut file) = folder.start(Some(crypto()), None);
            folder
                .save(&mut file, 1, None, Instant::now(), false)
                .unwrap();
            assert_eq!(folder.readable(), [""; 0]);
            assert!(folder.is_sealed(DAMAGED_HISTORY_FILE));
            assert_eq!(folder.text(DAMAGED_HISTORY_FILE).as_deref(), Some(damaged));
            assert_eq!(folder.files().len(), 1);
            if !stopped {
                break;
            }
            steps += 1;
        }
        assert_eq!(steps, 3);
    }

    /// While a damaged plain file cannot be encrypted it stays where it is,
    /// and nothing new is written over it; clearing the history deletes it.
    #[test]
    fn a_damaged_plain_history_waits_for_its_encryption() {
        let text = typed();
        let damaged = &text[..text.len() - 9];
        let folder = Folder::new("damaged-waits");
        folder.plant(HISTORY_FILE, damaged.as_bytes());
        let faulty = Faulty::new(Some(Fault::Wrap));
        let (_, found, mut file) = folder.start(Some(faulty.clone()), None);
        assert_eq!(found, Found::Damaged { set_aside: false });
        let now = Instant::now();
        let newer = history([("ねこ", "猫")]);
        // Typed, and typed and taken back: neither may cost the old file.
        for (revision, text) in [(2, Some(newer.as_str())), (3, None)] {
            assert!(folder.save(&mut file, revision, text, now, true).is_err());
            assert_eq!(folder.text(HISTORY_FILE).as_deref(), Some(damaged));
        }
        faulty.set(None);
        folder
            .save(&mut file, 4, Some(&newer), now + LONGEST_WAIT, false)
            .unwrap();
        assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&newer));
        assert_eq!(folder.text(DAMAGED_HISTORY_FILE).as_deref(), Some(damaged));
        assert_eq!(folder.readable(), [""; 0]);

        // The same, but cleared meanwhile.
        folder.plant(HISTORY_FILE, damaged.as_bytes());
        faulty.set(Some(Fault::Wrap));
        let (_, _, mut file) = folder.start(Some(faulty), None);
        file.forget_damaged(&folder.0).unwrap();
        folder.save(&mut file, 2, None, now, false).unwrap();
        assert!(folder.files().is_empty(), "{:?}", folder.files().keys());
    }

    /// Whatever the system refuses, or gets wrong, the plain file and all
    /// else stay as they were, and nothing new is written in plain text.
    #[test]
    fn what_cannot_be_encrypted_is_not_written() {
        let text = typed();
        for fault in [
            Fault::Random,
            Fault::Wrap,
            Fault::Encrypt,
            // The plain file goes only for one that was read back.
            Fault::Unwrap,
            Fault::EncryptWrongly,
        ] {
            let folder = Folder::new("refused");
            folder.plant(HISTORY_FILE, text.as_bytes());
            folder.plant(DAMAGED_HISTORY_FILE, TYPED.as_bytes());
            let before = folder.files();
            let faulty = Faulty::new(Some(fault));
            let (loaded, _, mut file) = folder.start(Some(faulty.clone()), None);
            assert_eq!(loaded.as_ref(), Some(&text), "loaded all the same");
            let now = Instant::now();
            assert!(folder.save(&mut file, 1, Some(&text), now, false).is_err());
            assert_eq!(folder.files(), before, "{fault:?}");
            faulty.set(None);
            folder
                .save(&mut file, 1, Some(&text), now + INTERVAL, false)
                .unwrap();
            assert_eq!(folder.readable(), [""; 0], "{fault:?}");
            assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&text));
        }
    }

    /// Failing goes on being tried at longer and longer intervals, five
    /// minutes at most; the settings program is told after the third time,
    /// and untold when it works again.
    #[test]
    fn a_failing_save_is_tried_less_and_less_often() {
        let text = typed();
        let folder = Folder::new("backoff");
        let faulty = Faulty::new(Some(Fault::Random));
        let (_, _, mut file) = folder.start(Some(faulty.clone()), None);
        let start = Instant::now();
        // The saving thread's turns, every two seconds for an hour.
        let mut tried = Vec::new();
        for turn in 0..1800u64 {
            let at = 2 * turn;
            let before = faulty.begun();
            // The user goes on typing: that alone is no reason to try.
            let result = folder.save(
                &mut file,
                2 + turn,
                Some(&text),
                start + Duration::from_secs(at),
                false,
            );
            assert!(result.is_err());
            if faulty.begun() > before {
                tried.push(at);
            }
            let told = folder.path(HISTORY_UNSAVED_FILE).exists();
            assert_eq!(told, tried.len() >= 3, "after {at} s");
            assert!(!folder.path(HISTORY_FILE).exists());
        }
        let waits: Vec<u64> = tried.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert_eq!(waits[..8], [2, 4, 8, 16, 32, 64, 128, 256]);
        assert!(waits[8..].iter().all(|&wait| wait == 300), "{waits:?}");

        // The host's last save does not wait.
        let last = start + Duration::from_secs(3600);
        let before = faulty.begun();
        assert!(folder.save(&mut file, 2, Some(&text), last, true).is_err());
        assert_eq!(faulty.begun(), before + 1);

        // It works again: saved at the next try, and nothing is said.
        faulty.set(None);
        assert!(matches!(
            folder.save(&mut file, 2, Some(&text), last + INTERVAL, false),
            Err(Failed::Waiting)
        ));
        folder
            .save(&mut file, 2, Some(&text), last + LONGEST_WAIT, false)
            .unwrap();
        assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&text));
        assert_eq!(folder.files().len(), 1);
        // And the next failure starts from the short wait.
        faulty.set(Some(Fault::Random));
        let later = last + LONGEST_WAIT * 2;
        assert!(
            folder
                .save(&mut file, 3, Some(&text), later, false)
                .is_err()
        );
        faulty.set(None);
        folder
            .save(&mut file, 3, Some(&text), later + INTERVAL, false)
            .unwrap();
    }

    /// Clearing takes no encryption, so it does not wait for it to work;
    /// and what an earlier run said of itself is taken back.
    #[test]
    fn a_cleared_history_goes_while_encryption_fails() {
        let text = typed();
        let folder = Folder::new("cleared");
        folder.plant(HISTORY_FILE, text.as_bytes());
        folder.plant(HISTORY_UNSAVED_FILE, b"");
        let faulty = Faulty::new(Some(Fault::Encrypt));
        let (_, _, mut file) = folder.start(Some(faulty), None);
        let now = Instant::now();
        for _ in 0..4 {
            assert!(folder.save(&mut file, 1, Some(&text), now, true).is_err());
        }
        assert!(folder.path(HISTORY_UNSAVED_FILE).exists());
        folder.save(&mut file, 2, None, now, false).unwrap();
        assert!(folder.files().is_empty(), "{:?}", folder.files().keys());

        // Said by a run that ended: gone at the first turn of the next.
        folder.plant(HISTORY_UNSAVED_FILE, b"");
        let (_, _, mut file) = folder.start(Some(crypto()), None);
        folder.save(&mut file, 1, None, now, false).unwrap();
        assert!(folder.files().is_empty());
    }

    /// Back in 0.5.2 for a while: it set the encrypted history aside, as a
    /// file it could not read, and wrote one of its own. That one is
    /// encrypted, and the other stays, encrypted as it was.
    #[test]
    fn what_an_earlier_version_set_aside_encrypted_stays() {
        let (old, newer) = (typed(), history([("ねこ", TYPED)]));
        let folder = Folder::new("back-and-forth");
        let aside = sealed::seal(&*crypto(), old.as_bytes()).unwrap();
        folder.plant(DAMAGED_HISTORY_FILE, &aside);
        folder.plant(HISTORY_FILE, newer.as_bytes());
        let (loaded, _, mut file) = folder.start(Some(crypto()), None);
        assert_eq!(loaded.as_ref(), Some(&newer));
        folder
            .save(&mut file, 1, Some(&newer), Instant::now(), false)
            .unwrap();
        assert_eq!(folder.files()[DAMAGED_HISTORY_FILE], aside);
        assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&newer));
        assert_eq!(folder.readable(), [""; 0]);
    }

    /// Tries a locked file until something is found out, on a clock of its
    /// own: what that is, and when each try came.
    fn try_again(folder: &Folder, file: &mut HistoryFile) -> (Option<Found>, Vec<Instant>) {
        let (mut now, mut tried) = (Instant::now(), Vec::new());
        while let Some(wait) = file.opens_again_in(now) {
            now += wait;
            tried.push(now);
            let found = file.open_again(&folder.0, now, false, |text| History::parse(text).is_ok());
            if found.is_some() {
                return (found, tried);
            }
        }
        (None, tried)
    }

    /// An encrypted file that was cut short or changed, or whose key this
    /// user does not have, is set aside as it is.
    #[test]
    fn an_encrypted_history_that_cannot_be_read_is_set_aside() {
        let whole = sealed::seal(&*crypto(), typed().as_bytes()).unwrap();
        let mut files: Vec<Vec<u8>> = [9, 24, 60, whole.len() / 2, whole.len() - 1]
            .iter()
            .map(|&len| whole[..len].to_vec())
            .collect();
        for at in [8, 10, 12, 30, whole.len() / 2, whole.len() - 1] {
            let mut changed = whole.clone();
            changed[at] ^= 1;
            files.push(changed);
        }
        // Whole, and this user's, but no history.
        files.push(sealed::seal(&*crypto(), b"\xff\xfe").unwrap());
        files.push(sealed::seal(&*crypto(), &typed().as_bytes()[..40]).unwrap());
        files.push(sealed::seal(&sealing::StandIn { user: 1 }, typed().as_bytes()).unwrap());
        let mut locked = 0;
        for bytes in files {
            let folder = Folder::new("unreadable");
            folder.plant(HISTORY_FILE, &bytes);
            let (loaded, mut found, mut file) = folder.start(Some(crypto()), None);
            assert_eq!(loaded, None);
            if found == Found::Locked {
                locked += 1;
                assert_eq!(folder.files()[HISTORY_FILE], bytes);
                found = try_again(&folder, &mut file).0.unwrap();
            }
            assert_eq!(found, Found::Damaged { set_aside: true });
            folder
                .save(&mut file, 1, None, Instant::now(), false)
                .unwrap();
            let files = folder.files();
            assert_eq!(files.len(), 1);
            assert_eq!(files[DAMAGED_HISTORY_FILE], bytes);
        }
        // At least the one with a changed key and the other user's.
        assert!((2..6).contains(&locked), "{locked}");
    }

    /// A key that the system does not unwrap is tried again four times in
    /// two and a half seconds. The file is not touched meanwhile, whatever
    /// is typed, and what it opens to at any of them is used.
    #[test]
    fn a_history_that_does_not_open_at_once_is_tried_again() {
        let whole = sealed::seal(&*crypto(), typed().as_bytes()).unwrap();
        let newer = history([("ねこ", "猫")]);
        let locked = |name: &str| {
            let folder = Folder::new(name);
            folder.plant(HISTORY_FILE, &whole);
            let faulty = Faulty::new(Some(Fault::Unwrap));
            let (loaded, found, file) = folder.start(Some(faulty.clone()), None);
            assert_eq!((loaded, found), (None, Found::Locked));
            (folder, faulty, file)
        };

        let before = Instant::now();
        let (folder, _, mut file) = locked("locked-for-good");
        for last in [false, true] {
            folder
                .save(&mut file, 2, Some(&newer), Instant::now(), last)
                .unwrap();
            assert_eq!(folder.files()[HISTORY_FILE], whole);
            assert_eq!(folder.files().len(), 1);
        }
        let (found, tried) = try_again(&folder, &mut file);
        assert_eq!(found, Some(Found::Damaged { set_aside: true }));
        assert_eq!(folder.files()[DAMAGED_HISTORY_FILE], whole);
        let waits: Vec<Duration> = tried.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert_eq!(waits, [500, 750, 1000].map(Duration::from_millis));
        assert!(tried[0] - before >= Duration::from_millis(250));
        folder
            .save(&mut file, 2, Some(&newer), Instant::now(), false)
            .unwrap();
        assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&newer));

        // It opens at the third try.
        let (folder, faulty, mut file) = locked("locked-for-a-while");
        let mut text = None;
        let mut now = Instant::now();
        for turn in 0..3 {
            if turn == 2 {
                faulty.set(None);
            }
            let mut load = |found: &str| {
                text = Some(found.to_string());
                true
            };
            // Not before its time.
            assert_eq!(file.open_again(&folder.0, now, false, &mut load), None);
            now += file.opens_again_in(now).unwrap();
            let found = file.open_again(&folder.0, now, false, &mut load);
            assert_eq!(found, (turn == 2).then_some(Found::Loaded));
        }
        assert_eq!(text, Some(typed()));
        assert_eq!(file.opens_again_in(now), None);
        folder
            .save(&mut file, 2, Some(&typed()), now, false)
            .unwrap();
        assert_eq!(folder.text(HISTORY_FILE), Some(typed()));
        assert_eq!(folder.files().len(), 1);

        // The host stops: tried once more, and left for the next start.
        let (folder, faulty, mut file) = locked("locked-at-the-end");
        let now = Instant::now();
        assert_eq!(file.open_again(&folder.0, now, true, |_| true), None);
        folder.save(&mut file, 2, Some(&newer), now, true).unwrap();
        assert_eq!(folder.files()[HISTORY_FILE], whole);
        faulty.set(None);
        assert_eq!(
            file.open_again(&folder.0, now, true, |_| true),
            Some(Found::Loaded)
        );

        // Cleared meanwhile: it goes, and is not tried again.
        let (folder, _, mut file) = locked("locked-and-cleared");
        file.forget_damaged(&folder.0).unwrap();
        assert!(folder.files().is_empty());
        assert_eq!(file.opens_again_in(now), None);
        folder.save(&mut file, 2, Some(&newer), now, false).unwrap();
        assert_eq!(folder.text(HISTORY_FILE).as_ref(), Some(&newer));
    }

    /// The limits of the plain text hold for the encrypted one: its size,
    /// before it is decrypted, and its number of pairs.
    #[test]
    fn the_limits_hold_in_either_form() {
        let load = |bytes: &[u8]| {
            let folder = Folder::new("limits");
            folder.plant(HISTORY_FILE, bytes);
            let mut kept = None;
            let mut file = HistoryFile::new(Names::HISTORY, Some(crypto()), INTERVAL);
            let found = file.load(&folder.0, |text| {
                kept = History::parse(text).ok().map(|history| history.len());
                kept.is_some()
            });
            // One that is too large is left where it is.
            if matches!(found, Err(StoreError::TooLarge)) {
                assert_eq!(folder.files()[HISTORY_FILE].len(), bytes.len());
            }
            (found, kept)
        };
        let seal = |text: &[u8]| sealed::seal(&*crypto(), text).unwrap();

        let large = vec![b'a'; MAX_FILE_BYTES + 1];
        for bytes in [large.clone(), seal(&large), vec![0x89; 2 * MAX_FILE_BYTES]] {
            assert!(matches!(load(&bytes), (Err(StoreError::TooLarge), None)));
        }
        // As large as may be: read, and then found to be no history.
        for bytes in [large[1..].to_vec(), seal(&large[1..])] {
            assert!(matches!(load(&bytes), (Ok(Found::Damaged { .. }), None)));
        }

        let words: Vec<String> = (0..MAX_ENTRIES + 500).map(|n| format!("ご{n}")).collect();
        let many = history(words.iter().map(|word| (word.as_str(), "語")));
        for bytes in [many.clone().into_bytes(), seal(many.as_bytes())] {
            let (found, kept) = load(&bytes);
            assert!(matches!(found, Ok(Found::Loaded)));
            assert_eq!(kept, Some(MAX_ENTRIES));
        }
    }

    /// Where the system has no encryption for it (macOS, Linux), nothing
    /// changes: plain text, written as before, and nothing is tidied away.
    #[test]
    fn without_encryption_the_file_is_the_text() {
        let text = typed();
        let folder = Folder::new("plain");
        folder.plant(HISTORY_FILE, text.as_bytes());
        folder.plant(DAMAGED_HISTORY_FILE, b"damaged before");
        folder.plant(".input-history.tsv.17.tmp", text.as_bytes());
        let before = folder.files();
        let (loaded, _, mut file) = folder.start(None, None);
        assert_eq!(loaded.as_ref(), Some(&text));
        let now = Instant::now();
        folder.save(&mut file, 1, Some(&text), now, false).unwrap();
        assert_eq!(folder.files(), before);
        let newer = history([("ねこ", "猫")]);
        folder.save(&mut file, 2, Some(&newer), now, false).unwrap();
        assert_eq!(folder.files()[HISTORY_FILE], newer.as_bytes());
        folder.save(&mut file, 3, None, now, false).unwrap();
        assert!(!folder.path(HISTORY_FILE).exists());

        // One from Windows is not text: set aside, like any other.
        let foreign = sealed::seal(&*crypto(), text.as_bytes()).unwrap();
        folder.plant(HISTORY_FILE, &foreign);
        let (loaded, found, _) = folder.start(None, None);
        assert_eq!((loaded, found), (None, Found::Damaged { set_aside: true }));
        assert_eq!(folder.files()[DAMAGED_HISTORY_FILE], foreign);
    }
}
