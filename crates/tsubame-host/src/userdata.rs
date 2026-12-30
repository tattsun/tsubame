//! The user's dictionary and learning data: loading them at start, saving
//! them when they change.
//!
//! Files in a directory only the user can read (`tsubame_ipc::store`
//! makes sure of that; `docs/user-data.md` says where it is and how to
//! delete it):
//!
//! * `user-dictionary.tsv`: the user dictionary, in the tab-separated
//!   format Google Japanese Input and Mozc export. Lines that are not an
//!   entry are skipped, so a damaged file loses those lines and nothing
//!   else. Before tsubame rewrites a file that had such lines, it keeps the
//!   original as `user-dictionary.tsv.before-repair`.
//! * `learning.tsv`: what was learned. It ends in a checksum; a file that
//!   was cut short or altered is moved aside to `learning.tsv.damaged` and
//!   learning starts empty.
//! * `learning.off`: an empty file that is there while learning is switched
//!   off, so that the switch survives a restart. (Creating it by hand works
//!   too.)
//! * `input-history.tsv`: what was committed, for suggestions while typing.
//!   It ends in a checksum and is handled like `learning.tsv`
//!   (`input-history.tsv.damaged`). It is not there while it is empty. On
//!   Windows it is encrypted for the user (`src/history_file.rs`).
//! * `input-history.unsaved`: an empty file, Windows only, that is there
//!   while the input history cannot be saved, for the settings program.
//! * `hidden-suggestions.tsv`: the dictionaries' words the user took off the
//!   suggestions (`tsubame_core::user::hidden`), kept in every respect like
//!   the input history (`hidden-suggestions.tsv.damaged`).
//! * `settings.tsv` and `keys.tsv`: the user's settings, the suggestion
//!   settings among them (see [`crate::settings`]). They are read here with
//!   the rest and written by the same thread.
//! * `private.session`: the record of private mode, which has a component
//!   of its own ([`crate::private`]).
//!
//! Neither failure stops the host or changes how it converts with the
//! system dictionary.
//!
//! **Saving never waits on a keystroke and no keystroke waits on it.** The
//! connection threads only change the data in memory, which bumps a
//! counter. One thread of its own looks at the counters every
//! [`UserDataOptions::save_interval`] and writes the files that changed,
//! each atomically. A host that is killed therefore loses at most that
//! interval of learning, and never half a file.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use tsubame_core::user::listing::LessonKind as Kind;
use tsubame_core::user::{dictionary, learning};
use tsubame_core::{Dictionary, UserData};
use tsubame_ipc::proto::codec::{PAGE_OVERHEAD, history_entry_len, listed_lesson_len};
use tsubame_ipc::proto::{
    HistoryEntry, HistoryPage, LessonKind, LessonPage, ListedLesson, MAX_FRAME_LEN,
    MAX_LISTED_BYTES,
};
use tsubame_ipc::settings::{self, Invalid, SUGGEST_HIDDEN};
use tsubame_ipc::store::sealed::{self, Crypto};
use tsubame_ipc::store::{PrivateDir, StoreError};

use crate::event::Event;
use crate::history_file::{Current, Found, HistoryFile};
use crate::private::Keeper;
use crate::settings::{Refused, Settings};
use crate::{Shared, lock};

/// File of the user dictionary.
pub const DICTIONARY_FILE: &str = "user-dictionary.tsv";
/// File of the learning data.
pub const LEARNING_FILE: &str = "learning.tsv";
/// The file whose presence means that learning is switched off.
pub const LEARNING_OFF_FILE: &str = "learning.off";
/// Where a learning file that could not be used is moved.
pub const DAMAGED_LEARNING_FILE: &str = "learning.tsv.damaged";
/// Where a dictionary file that is not text is moved.
pub const DAMAGED_DICTIONARY_FILE: &str = "user-dictionary.tsv.damaged";
/// The copy kept of a dictionary file with unreadable lines.
pub const UNREPAIRED_DICTIONARY_FILE: &str = "user-dictionary.tsv.before-repair";
/// File of the input history that suggestions come from.
pub const HISTORY_FILE: &str = "input-history.tsv";
/// Where a history file that could not be used is moved.
pub const DAMAGED_HISTORY_FILE: &str = "input-history.tsv.damaged";
/// File of what the user took off the suggestions. A file of its own and
/// not a part of [`HISTORY_FILE`]: an earlier version, installed again,
/// would find a history file it does not know, and set all of it aside.
/// Its name is the setting's
/// ([`SUGGEST_HIDDEN`]), so
/// [`files`] has it.
pub const HIDDEN_FILE: &str = "hidden-suggestions.tsv";
/// Where one that could not be used is moved.
pub const DAMAGED_HIDDEN_FILE: &str = "hidden-suggestions.tsv.damaged";
/// The file whose presence tells the settings program that the input
/// history is not being saved, because it cannot be encrypted or written
/// (Windows). A file and not a message of the protocol: it is said while
/// something is wrong, to one program that reads the folder anyway.
pub const HISTORY_UNSAVED_FILE: &str = "input-history.unsaved";

/// The files that backups are to leave out (macOS: Time Machine; see
/// `docs/user-data.md`, "Backups"): the input history, which is what the
/// user wrote, sentence by sentence, what they took off the suggestions,
/// and the set-aside copies of both. The history fills again as the user
/// types. The lessons, the user dictionary and the
/// settings stay in backups: they are what the user taught and chose, and
/// a restore without them would cost the user that work.
pub const EXCLUDED_FROM_BACKUPS: &[&str] = &[
    HISTORY_FILE,
    DAMAGED_HISTORY_FILE,
    HIDDEN_FILE,
    DAMAGED_HIDDEN_FILE,
];

/// Every file the host keeps in the data directory, for moving the
/// directory (`src/moving.rs`): the files above, the settings and the
/// files of the settings that are tables. Not [`HISTORY_UNSAVED_FILE`],
/// which is only there on Windows, where nothing is moved.
pub fn files() -> Vec<&'static str> {
    let mut files = vec![
        DICTIONARY_FILE,
        LEARNING_FILE,
        LEARNING_OFF_FILE,
        DAMAGED_LEARNING_FILE,
        DAMAGED_DICTIONARY_FILE,
        UNREPAIRED_DICTIONARY_FILE,
        HISTORY_FILE,
        DAMAGED_HISTORY_FILE,
        DAMAGED_HIDDEN_FILE,
        crate::settings::SETTINGS_FILE,
        crate::private::RECORD_FILE,
    ];
    for spec in tsubame_ipc::settings::ALL {
        if let tsubame_ipc::settings::Kind::Table { file, .. } = spec.kind {
            files.push(file);
        }
    }
    files
}

/// Whether, and where, the host keeps user data.
#[derive(Debug, Clone)]
pub struct UserDataOptions {
    /// The directory. `None`: no user dictionary and no learning; the host
    /// keeps and reads no user data.
    pub dir: Option<PathBuf>,
    /// The directory an earlier version kept the data in, if that is not
    /// `dir`: the data is moved from there into `dir` once, before it is
    /// loaded (`src/moving.rs`). A macOS release moves it from
    /// `~/Library/Application Support/tsubame` into its app group's
    /// container. `None`: nothing to move.
    pub moved_from: Option<PathBuf>,
    /// How often changed data is written to disk.
    pub save_interval: Duration,
    /// What the input history is encrypted with on disk; `None` keeps it
    /// in plain text. By default what the system has for it
    /// ([`sealed::system`]): Windows' cryptography, and none elsewhere.
    pub sealing: Option<Arc<dyn Crypto>>,
}

impl Default for UserDataOptions {
    /// No user data. Tests, benchmarks and development hosts must not read
    /// or change what the person at the keyboard has taught their input
    /// method; the installed host asks for the real directory explicitly.
    fn default() -> Self {
        UserDataOptions {
            dir: None,
            moved_from: None,
            save_interval: Duration::from_secs(2),
            sealing: sealed::system(),
        }
    }
}

/// The user data of a running host, and where it is saved.
pub(crate) struct Store {
    pub(crate) user: Arc<UserData>,
    pub(crate) settings: Settings,
    private: Keeper,
    dir: PrivateDir,
    /// What is on disk.
    saved: Mutex<Saved>,
    /// The input history's file, which has more to it, and that of what was
    /// taken off the suggestions, in this order.
    typed: Mutex<[HistoryFile; 2]>,
    /// Set to ask the saving thread to look now instead of at its next
    /// turn.
    hurry: Mutex<bool>,
    wake: Condvar,
    /// Whether the last save failed, so that a disk that stays full is
    /// reported once and not every two seconds.
    failing: AtomicBool,
    /// Whether a file was saved without its backup mark this run, so that
    /// it is said once ([`Event::BackupMarkFailed`]).
    unmarked: AtomicBool,
    /// Set-aside copies to delete at the next save, because what they hold
    /// was cleared ([`Store::forget_set_asides`]).
    forget: Mutex<Vec<&'static str>>,
}

/// The state of the files: the revisions of the data they hold, and whether
/// the file that switches learning off is there.
struct Saved {
    dictionary: u64,
    learning: u64,
    learning_on: bool,
    /// The generation of the settings on disk.
    settings: u32,
}

pub(crate) fn reason(error: &StoreError) -> &'static str {
    match error {
        StoreError::Untrusted(why) => why,
        StoreError::Io(_) => "the data directory cannot be read or written",
        StoreError::TooLarge => "a data file is too large",
        StoreError::InvalidName => "a data file has an invalid name",
    }
}

impl Store {
    /// Opens the directory and loads what is there. `None`, after an event
    /// that says why, if the directory cannot be trusted or used: the host
    /// then runs without user data rather than with data somebody else may
    /// have written. `private` is private mode if it was read already.
    pub(crate) fn open(
        shared: &Shared,
        dictionary: &Arc<Dictionary>,
        path: PathBuf,
        [mut history, mut hidden]: [HistoryFile; 2],
        private: Option<Keeper>,
    ) -> Option<Arc<Store>> {
        let dir = match PrivateDir::open(path) {
            Ok(dir) => dir,
            Err(e) => {
                shared.emit(&Event::UserDataUnavailable { reason: reason(&e) });
                return None;
            }
        };
        let private = private.unwrap_or_else(|| Keeper::open(shared, &dir));
        let user = UserData::new(Arc::clone(dictionary));

        match dir.read(DICTIONARY_FILE, dictionary::MAX_FILE_BYTES) {
            Ok(None) => {}
            Ok(Some(bytes)) => match dictionary::decode_text(&bytes) {
                Some(text) => {
                    let report = user.load_entries(&text);
                    if report.invalid_lines > 0 || report.over_limit > 0 {
                        // The next save writes only what was understood;
                        // keep what the user had.
                        let kept = dir.write(UNREPAIRED_DICTIONARY_FILE, &bytes).is_ok();
                        shared.emit(&Event::UserDictionaryRepaired {
                            skipped_lines: report.invalid_lines + report.over_limit,
                            original_kept: kept,
                        });
                    }
                }
                None => {
                    let kept = dir
                        .set_aside(DICTIONARY_FILE, DAMAGED_DICTIONARY_FILE)
                        .unwrap_or(false);
                    shared.emit(&Event::UserDataDamaged {
                        file: DICTIONARY_FILE,
                        set_aside: kept,
                    });
                }
            },
            Err(e) => {
                // Unreadable, or not ours: do not use it and do not write
                // over it either.
                shared.emit(&Event::UserDataUnavailable { reason: reason(&e) });
                return None;
            }
        }

        match dir.read(LEARNING_FILE, learning::MAX_FILE_BYTES) {
            Ok(None) => {}
            Ok(Some(bytes)) => {
                let loaded = std::str::from_utf8(&bytes)
                    .ok()
                    .is_some_and(|text| user.load_learning(text).is_ok());
                if !loaded {
                    let kept = dir
                        .set_aside(LEARNING_FILE, DAMAGED_LEARNING_FILE)
                        .unwrap_or(false);
                    shared.emit(&Event::UserDataDamaged {
                        file: LEARNING_FILE,
                        set_aside: kept,
                    });
                }
            }
            Err(e) => {
                shared.emit(&Event::UserDataUnavailable { reason: reason(&e) });
                return None;
            }
        }

        // Written by a version that did not mark them, or moved here.
        // Failing to mark one is not worth going without the data for; the
        // log says so, once (a file that is not the user's is said
        // elsewhere, when it is read).
        let mut unmarked = false;
        for file in EXCLUDED_FROM_BACKUPS {
            if let Err(StoreError::Io(_)) = dir.exclude_from_backups(file)
                && !unmarked
            {
                unmarked = true;
                shared.emit(&Event::BackupMarkFailed { file });
            }
        }
        let mut as_on_disk = true;
        let load = |text: &str| match user.load_history(text) {
            Ok(dropped) => {
                as_on_disk = !dropped;
                true
            }
            Err(_) => false,
        };
        match history.load(&dir, load) {
            Ok(Found::Loaded) => {}
            // Read by the saving thread, if it can be read in a moment.
            Ok(Found::Locked) => user.expect_older_history(true),
            Ok(Found::Damaged { set_aside }) => shared.emit(&Event::UserDataDamaged {
                file: HISTORY_FILE,
                set_aside,
            }),
            Err(e) => {
                shared.emit(&Event::UserDataUnavailable { reason: reason(&e) });
                return None;
            }
        }
        if as_on_disk {
            history.loaded(user.history_revision());
        }
        match hidden.load(&dir, |text| user.load_hidden(text).is_ok()) {
            Ok(Found::Loaded) => {}
            Ok(Found::Locked) => user.expect_older_hidden(true),
            Ok(Found::Damaged { set_aside }) => shared.emit(&Event::UserDataDamaged {
                file: HIDDEN_FILE,
                set_aside,
            }),
            Err(e) => {
                shared.emit(&Event::UserDataUnavailable { reason: reason(&e) });
                return None;
            }
        }
        hidden.loaded(user.hidden_revision());

        // Anything there, readable or not, means off: when in doubt, do not
        // learn.
        let learning_on = matches!(dir.read(LEARNING_OFF_FILE, 0), Ok(None));
        user.set_learning(learning_on);

        let settings = Settings::load(&dir, |ignored| {
            shared.emit(&Event::SettingIgnored {
                file: ignored.file,
                reason: ignored.reason,
            })
        });
        if shared.romaji.follow(&settings).is_err() {
            shared.emit(&Event::SettingIgnored {
                file: crate::romaji::file(),
                reason: "it is not a romaji table tsubame can type with",
            });
        }
        private.begin(&settings);
        settings.follow_private(shared.private_flag());

        shared.emit(&Event::UserDataReady {
            entries: user.entry_count(),
            lessons: user.lesson_count(),
        });
        Some(Arc::new(Store {
            // What was just loaded is what is on disk.
            saved: Mutex::new(Saved {
                dictionary: user.dictionary_revision(),
                learning: user.learning_revision(),
                learning_on,
                settings: settings.generation(),
            }),
            typed: Mutex::new([history, hidden]),
            user,
            settings,
            private,
            dir,
            hurry: Mutex::new(false),
            wake: Condvar::new(),
            failing: AtomicBool::new(false),
            unmarked: AtomicBool::new(unmarked),
            forget: Mutex::new(Vec::new()),
        }))
    }

    /// Deletes, at the next save, the set-aside copies of a damaged
    /// learning file, of a damaged history file and of what was taken off
    /// the suggestions ([`DAMAGED_LEARNING_FILE`], [`DAMAGED_HISTORY_FILE`],
    /// [`DAMAGED_HIDDEN_FILE`]); with `learning` false, only the last two,
    /// which are cleared together. To be called when the
    /// user clears learning (which clears the history too) or the history:
    /// such a copy holds what was typed as much as the file it was, and
    /// "clear" forgets it on disk too. A copy that is merely there, after a
    /// damaged file was found at start, stays until the user clears or
    /// deletes it.
    pub(crate) fn forget_set_asides(&self, learning: bool) {
        let mut forget = lock(&self.forget);
        for file in [
            DAMAGED_LEARNING_FILE,
            DAMAGED_HISTORY_FILE,
            DAMAGED_HIDDEN_FILE,
        ] {
            if (learning || file != DAMAGED_LEARNING_FILE) && !forget.contains(&file) {
                forget.push(file);
            }
        }
        drop(forget);
        self.save_soon();
    }

    /// The value of a setting, whether the user set it, and the generation:
    /// [`Settings::get_as`].
    pub(crate) fn setting(&self, name: &str, sandboxed: bool) -> Option<(String, bool, u32)> {
        let found = self.settings.get_as(name, sandboxed)?;
        if name == SUGGEST_HIDDEN && !sandboxed {
            let list = self.user.hidden().list();
            let any = !list.is_empty();
            return Some((list, any, found.2));
        }
        Some(found)
    }

    /// Changes a setting. Private mode is on disk when this returns; the
    /// others are written by the saving thread.
    pub(crate) fn set_setting(&self, name: &str, value: &str) -> Result<(), Refused> {
        if Keeper::keeps(name) {
            self.private.set(&self.settings, &self.dir, name, value)
        } else if name == SUGGEST_HIDDEN {
            let spec = settings::spec(name).ok_or(Refused::Unknown)?;
            spec.check(value).map_err(Refused::Invalid)?;
            if self.user.keep_hidden(value) {
                Ok(())
            } else {
                Err(Refused::Invalid(Invalid::NotPairs))
            }
        } else {
            self.settings.set(name, value)
        }
    }

    /// Asks for changed data to be written now rather than at the saving
    /// thread's next turn. Returns at once.
    pub(crate) fn save_soon(&self) {
        *lock(&self.hurry) = true;
        self.wake.notify_all();
    }

    /// Writes the files whose data changed since they were last written.
    /// `last`: the host is stopping, and there is no next time.
    fn save(&self, shared: &Shared, last: bool) {
        let mut saved = lock(&self.saved);
        let mut failed = None;

        // First, because the others may take a while.
        if let Err(e) = self.private.save(&self.dir) {
            failed = Some((crate::private::RECORD_FILE, reason(&e)));
        }

        // The revision is read before the data: a change in between is
        // written now and again next time, never missed.
        let learning_on = self.user.learning_enabled();
        if learning_on != saved.learning_on {
            let result = if learning_on {
                self.dir.remove(LEARNING_OFF_FILE).map(|_| ())
            } else {
                self.dir.write(LEARNING_OFF_FILE, b"")
            };
            match result {
                Ok(()) => saved.learning_on = learning_on,
                Err(e) => failed = Some((LEARNING_OFF_FILE, reason(&e))),
            }
        }
        let revision = self.user.dictionary_revision();
        if revision != saved.dictionary {
            match self
                .dir
                .write(DICTIONARY_FILE, self.user.dictionary_file().as_bytes())
            {
                Ok(()) => saved.dictionary = revision,
                Err(e) => failed = Some((DICTIONARY_FILE, reason(&e))),
            }
        }
        let generation = self.settings.generation();
        if generation != saved.settings {
            let mut ok = true;
            for (file, contents) in self.settings.files() {
                let result = match contents {
                    Some(text) => self.dir.write(file, text.as_bytes()),
                    None => self.dir.remove(file).map(|_| ()),
                };
                if let Err(e) = result {
                    failed = Some((file, reason(&e)));
                    ok = false;
                }
            }
            if ok {
                saved.settings = generation;
            }
        }
        let revision = self.user.learning_revision();
        if revision != saved.learning {
            let result = if self.user.lesson_count() == 0 {
                // Nothing learned, or everything forgotten: no file, rather
                // than an empty one.
                self.dir.remove(LEARNING_FILE).map(|_| ())
            } else {
                self.dir
                    .write(LEARNING_FILE, self.user.learning_file().as_bytes())
            };
            match result {
                Ok(()) => saved.learning = revision,
                Err(e) => failed = Some((LEARNING_FILE, reason(&e))),
            }
        }
        // Taken after the data's revisions were read above, so that the
        // cleared data is written (or its file removed) in this same save.
        let forget = std::mem::take(&mut *lock(&self.forget));
        let mut typed = lock(&self.typed);
        let [history, hidden] = &mut *typed;
        for file in forget {
            let result = match file {
                DAMAGED_HISTORY_FILE => history.forget_damaged(&self.dir),
                DAMAGED_HIDDEN_FILE => hidden.forget_damaged(&self.dir),
                _ => self.dir.remove(file).map(|_| ()),
            };
            if let Err(e) = result {
                failed = Some((file, reason(&e)));
                // Tried again at the next save.
                let mut forget = lock(&self.forget);
                if !forget.contains(&file) {
                    forget.push(file);
                }
            }
        }
        let now = Instant::now();
        let user = &*self.user;
        let damaged = |file, set_aside| {
            shared.emit(&Event::UserDataDamaged { file, set_aside });
        };
        let load = |text: &str| user.load_older_history(text).is_ok();
        if let Some(Found::Damaged { set_aside }) = history.open_again(&self.dir, now, last, load) {
            user.expect_older_history(false);
            damaged(HISTORY_FILE, set_aside);
        }
        let load = |text: &str| user.load_older_hidden(text).is_ok();
        if let Some(Found::Damaged { set_aside }) = hidden.open_again(&self.dir, now, last, load) {
            user.expect_older_hidden(false);
            damaged(HIDDEN_FILE, set_aside);
        }
        let of_history = Current {
            revision: user.history_revision(),
            empty: user.history_count() == 0,
            text: &|| user.history_file(),
        };
        let of_hidden = Current {
            revision: user.hidden_revision(),
            empty: user.hidden().is_empty(),
            text: &|| user.hidden().file(),
        };
        for (name, file, current) in [
            (HISTORY_FILE, history, &of_history),
            (HIDDEN_FILE, hidden, &of_hidden),
        ] {
            match file.save(&self.dir, current, now, last) {
                Ok(marked) => {
                    // Saved even where it cannot be marked: losing what was
                    // written would be worse than its being in a backup.
                    if !marked && !self.unmarked.swap(true, Ordering::SeqCst) {
                        shared.emit(&Event::BackupMarkFailed { file: name });
                    }
                }
                Err(e) => failed = Some((name, e.reason())),
            }
        }
        drop(typed);
        match failed {
            Some((file, reason)) => {
                if !self.failing.swap(true, Ordering::SeqCst) {
                    shared.emit(&Event::UserDataSaveFailed { file, reason });
                }
            }
            None => self.failing.store(false, Ordering::SeqCst),
        }
    }
}

/// The saving thread: once the engine is warm, writes what changed, every
/// `interval` or when asked to hurry, until the host stops; then once more.
/// It also opens the input history if that could not be done at the start
/// (`src/history_file.rs`).
/// Ends at once if the host keeps no user data.
pub(crate) fn run(shared: &Shared, interval: Duration) {
    let Some(store) = shared.store_when_warm() else {
        return;
    };
    loop {
        // Read before saving: a stop that arrives during the save is seen
        // at the next turn, after one more save.
        let stopping = shared.is_stopping();
        store.save(shared, stopping);
        if stopping {
            return;
        }
        // Sooner than the next turn while one of them is still to be opened.
        let now = Instant::now();
        let opens = lock(&store.typed)
            .iter()
            .filter_map(|file| file.opens_again_in(now))
            .min();
        let wait = opens.map_or(interval, |opens| opens.min(interval));
        let mut hurry = lock(&store.hurry);
        if !*hurry {
            hurry = store
                .wake
                .wait_timeout(hurry, wait)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        *hurry = false;
    }
}

// ----- the lists of what was learned (protocol 9) ---------------------------

/// A page of what was learned (`LIST_LESSONS`): as many of the pairs asked
/// for as fit in a frame.
///
/// The generation is read before the list, so that a change made while the
/// page is made shows on the next page as a new generation, and the client
/// fetches the list again.
pub(crate) fn lesson_page(
    store: &Store,
    kind: LessonKind,
    search: &str,
    start: u32,
    count: u16,
) -> LessonPage {
    let generation = store.user.learning_revision() as u32;
    let kind = match kind {
        LessonKind::Spellings => Kind::Spellings,
        LessonKind::Words => Kind::Words,
    };
    let page = store
        .user
        .lessons(kind, search, start as usize, usize::from(count));
    let mut used = PAGE_OVERHEAD;
    let lessons = page
        .items
        .into_iter()
        .map(|lesson| ListedLesson {
            reading: lesson.reading,
            surface: lesson.surface,
            weight: lesson.weight,
        })
        .take_while(|lesson| {
            used += listed_lesson_len(lesson);
            used <= MAX_FRAME_LEN && fits(&lesson.reading) && fits(&lesson.surface)
        })
        .collect();
    LessonPage {
        generation,
        total: u32::try_from(page.total).unwrap_or(u32::MAX),
        start,
        lessons,
    }
}

/// A page of the input history (`LIST_HISTORY`), as [`lesson_page`] is of
/// what was learned.
pub(crate) fn history_page(store: &Store, search: &str, start: u32, count: u16) -> HistoryPage {
    let generation = store.user.history_revision() as u32;
    let page = store
        .user
        .history_entries(search, start as usize, usize::from(count));
    let mut used = PAGE_OVERHEAD;
    let entries = page
        .items
        .into_iter()
        .map(|entry| HistoryEntry {
            reading: entry.reading,
            text: entry.text,
        })
        .take_while(|entry| {
            used += history_entry_len(entry);
            used <= MAX_FRAME_LEN && fits(&entry.reading) && fits(&entry.text)
        })
        .collect();
    HistoryPage {
        generation,
        total: u32::try_from(page.total).unwrap_or(u32::MAX),
        start,
        entries,
    }
}

/// Whether a reading or text of a listed pair can be sent. Always, for
/// what the core keeps (192 bytes at most, no control characters); a pair
/// that could not would end the page early rather than make it fail.
fn fits(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_LISTED_BYTES && !text.chars().any(char::is_control)
}

/// Forgets one pair of what was learned (`FORGET_LESSON`), and has it
/// forgotten on disk now rather than at the next turn of the saving
/// thread. The copy of a damaged learning file, if there is one, is not
/// touched: forgetting one pair is not clearing (docs/user-data.md).
pub(crate) fn forget_lesson(store: &Store, reading: &str, surface: &str) -> bool {
    let forgotten = store.user.forget_lesson(reading, surface);
    if forgotten {
        store.save_soon();
    }
    forgotten
}
