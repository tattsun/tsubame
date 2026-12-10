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
//!   (`input-history.tsv.damaged`). It is not there while it is empty.
//! * `suggestions.txt`: the suggestion settings, `key=value` lines. A line
//!   that is not understood is passed over and that setting keeps its
//!   default. It is not there until a setting is changed.
//! * `settings.tsv` and `keys.tsv`: the user's settings (see
//!   [`crate::settings`]). They are read here with the rest and written by
//!   the same thread.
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
use std::time::Duration;

use tsubame_core::user::{dictionary, history, learning};
use tsubame_core::{Dictionary, UserData};
use tsubame_ipc::proto::SuggestionSettings;
use tsubame_ipc::store::{PrivateDir, StoreError};

use crate::event::Event;
use crate::settings::Settings;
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
/// File of the suggestion settings.
pub const SUGGESTIONS_FILE: &str = "suggestions.txt";
/// Largest settings file read.
const MAX_SETTINGS_BYTES: usize = 4096;

/// The suggestion settings as `suggestions.txt` holds them.
fn settings_file(settings: &SuggestionSettings) -> String {
    format!(
        "# tsubame: suggestions while typing\non={}\ncount={}\nmin_chars={}\nhistory={}\ndictionary={}\n",
        u8::from(settings.on),
        settings.count,
        settings.min_chars,
        u8::from(settings.history),
        u8::from(settings.dictionary),
    )
}

/// Reads `suggestions.txt`. Every setting the file gets right is taken; any
/// other keeps its default. Returns the settings and whether every line was
/// understood.
pub(crate) fn parse_settings(text: &str) -> (SuggestionSettings, bool) {
    let mut settings = SuggestionSettings::default();
    let mut clean = true;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            clean = false;
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let flag = match value {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let number = value.parse::<u8>().ok();
        let mut next = settings;
        let known = match (key, flag, number) {
            ("on", Some(on), _) => {
                next.on = on;
                true
            }
            ("history", Some(on), _) => {
                next.history = on;
                true
            }
            ("dictionary", Some(on), _) => {
                next.dictionary = on;
                true
            }
            ("count", _, Some(count)) => {
                next.count = count;
                true
            }
            ("min_chars", _, Some(chars)) => {
                next.min_chars = chars;
                true
            }
            _ => false,
        };
        if known && next.is_valid() {
            settings = next;
        } else {
            clean = false;
        }
    }
    (settings, clean)
}

/// Whether, and where, the host keeps user data.
#[derive(Debug, Clone)]
pub struct UserDataOptions {
    /// The directory. `None`: no user dictionary and no learning; the host
    /// reads and writes no file but the system dictionary.
    pub dir: Option<PathBuf>,
    /// How often changed data is written to disk.
    pub save_interval: Duration,
}

impl Default for UserDataOptions {
    /// No user data. Tests, benchmarks and development hosts must not read
    /// or change what the person at the keyboard has taught their input
    /// method; the installed host asks for the real directory explicitly.
    fn default() -> Self {
        UserDataOptions {
            dir: None,
            save_interval: Duration::from_secs(2),
        }
    }
}

/// The user data of a running host, and where it is saved.
pub(crate) struct Store {
    pub(crate) user: Arc<UserData>,
    pub(crate) settings: Settings,
    dir: PrivateDir,
    /// What is on disk.
    saved: Mutex<Saved>,
    /// Set to ask the saving thread to look now instead of at its next
    /// turn.
    hurry: Mutex<bool>,
    wake: Condvar,
    /// Whether the last save failed, so that a disk that stays full is
    /// reported once and not every two seconds.
    failing: AtomicBool,
}

/// The state of the files: the revisions of the data they hold, and whether
/// the file that switches learning off is there.
struct Saved {
    dictionary: u64,
    learning: u64,
    learning_on: bool,
    history: u64,
    suggestions: u64,
    /// The generation of the settings on disk.
    settings: u32,
}

fn reason(error: &StoreError) -> &'static str {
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
    /// have written.
    pub(crate) fn open(
        shared: &Shared,
        dictionary: &Arc<Dictionary>,
        path: PathBuf,
    ) -> Option<Arc<Store>> {
        let dir = match PrivateDir::open(path) {
            Ok(dir) => dir,
            Err(e) => {
                shared.emit(&Event::UserDataUnavailable { reason: reason(&e) });
                return None;
            }
        };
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

        match dir.read(HISTORY_FILE, history::MAX_FILE_BYTES) {
            Ok(None) => {}
            Ok(Some(bytes)) => {
                let loaded = std::str::from_utf8(&bytes)
                    .ok()
                    .is_some_and(|text| user.load_history(text).is_ok());
                if !loaded {
                    let kept = dir
                        .set_aside(HISTORY_FILE, DAMAGED_HISTORY_FILE)
                        .unwrap_or(false);
                    shared.emit(&Event::UserDataDamaged {
                        file: HISTORY_FILE,
                        set_aside: kept,
                    });
                }
            }
            Err(e) => {
                shared.emit(&Event::UserDataUnavailable { reason: reason(&e) });
                return None;
            }
        }

        // A settings file that cannot be read leaves the defaults: it holds
        // nothing private, and suggestions are on by default anyway.
        if let Ok(Some(bytes)) = dir.read(SUGGESTIONS_FILE, MAX_SETTINGS_BYTES)
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            *lock(&shared.suggestions) = parse_settings(text).0;
        }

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
                history: user.history_revision(),
                suggestions: shared.suggestions_revision.load(Ordering::SeqCst),
                settings: settings.generation(),
            }),
            user,
            settings,
            dir,
            hurry: Mutex::new(false),
            wake: Condvar::new(),
            failing: AtomicBool::new(false),
        }))
    }

    /// Asks for changed data to be written now rather than at the saving
    /// thread's next turn. Returns at once.
    pub(crate) fn save_soon(&self) {
        *lock(&self.hurry) = true;
        self.wake.notify_all();
    }

    /// Writes the files whose data changed since they were last written.
    fn save(&self, shared: &Shared) {
        let mut saved = lock(&self.saved);
        let mut failed = None;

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
        let revision = self.user.history_revision();
        if revision != saved.history {
            let result = if self.user.history_count() == 0 {
                self.dir.remove(HISTORY_FILE).map(|_| ())
            } else {
                self.dir
                    .write(HISTORY_FILE, self.user.history_file().as_bytes())
            };
            match result {
                Ok(()) => saved.history = revision,
                Err(e) => failed = Some((HISTORY_FILE, reason(&e))),
            }
        }
        let revision = shared.suggestions_revision.load(Ordering::SeqCst);
        if revision != saved.suggestions {
            let settings = *lock(&shared.suggestions);
            match self
                .dir
                .write(SUGGESTIONS_FILE, settings_file(&settings).as_bytes())
            {
                Ok(()) => saved.suggestions = revision,
                Err(e) => failed = Some((SUGGESTIONS_FILE, reason(&e))),
            }
        }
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
/// Ends at once if the host keeps no user data.
pub(crate) fn run(shared: &Shared, interval: Duration) {
    let Some(store) = shared.store_when_warm() else {
        return;
    };
    loop {
        // Read before saving: a stop that arrives during the save is seen
        // at the next turn, after one more save.
        let stopping = shared.is_stopping();
        store.save(shared);
        if stopping {
            return;
        }
        let mut hurry = lock(&store.hurry);
        if !*hurry {
            hurry = store
                .wake
                .wait_timeout(hurry, interval)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        *hurry = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_files_round_trip_and_bad_lines_keep_defaults() {
        let changed = SuggestionSettings {
            on: false,
            count: 9,
            min_chars: 3,
            history: false,
            dictionary: true,
        };
        assert_eq!(parse_settings(&settings_file(&changed)), (changed, true));
        let defaults = SuggestionSettings::default();
        assert_eq!(parse_settings(""), (defaults, true));
        let (settings, clean) =
            parse_settings("count=0\nmin_chars=x\non=2\nunknown=1\nno equals sign\ncount=7\n");
        assert!(!clean);
        assert_eq!(
            settings,
            SuggestionSettings {
                count: 7,
                ..defaults
            }
        );
    }
}
