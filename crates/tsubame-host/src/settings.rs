//! The user's settings (`tsubame_ipc::settings` says which there are):
//! loaded with the rest of the user data, changed by `SET_SETTING`, written
//! by the saving thread.
//!
//! Files in the user-data directory, both optional:
//!
//! * `settings.tsv`: one `name<TAB>value` line per setting that is a
//!   choice or a line (`keys.preset<TAB>atok`, `live.policy<TAB>calm`).
//!   Lines starting with `#` are comments. A line that is not a known
//!   setting with a value it takes is ignored, and reported (without its
//!   content).
//! * one file per setting that is a table (`keys.tsv`): the table as the
//!   user gave it. One that is too long or has control characters in it is
//!   ignored and reported.
//!
//! Neither can stop the host or affect anything but the setting itself:
//! what is wrong falls back to the default.
//!
//! A setting that is not saved ([`Spec::saved`]) is in neither: a line
//! naming it in `settings.tsv` is ignored like any other that cannot be
//! used, and it is never written. What keeps private mode across a restart
//! of the host is `src/private.rs`; what was taken off the suggestions is
//! the user data's, and never gets here ([`crate::userdata`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tsubame_ipc::settings::{self, Ended, Invalid, Kind, Spec};
use tsubame_ipc::store::{PrivateDir, StoreError};

use crate::lock;

/// The file of the settings that are a choice.
pub const SETTINGS_FILE: &str = "settings.tsv";
/// Longest `settings.tsv` read.
const MAX_SETTINGS_FILE_BYTES: usize = 16 * 1024;

/// A setting the host could not use when it loaded them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ignored {
    /// The file.
    pub(crate) file: &'static str,
    /// Why, in a fixed phrase.
    pub(crate) reason: &'static str,
}

/// Why a change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// There is no setting of that name.
    Unknown,
    /// The setting does not take that value.
    Invalid(Invalid),
}

/// The user's settings in memory.
pub(crate) struct Settings {
    state: Mutex<State>,
}

struct State {
    /// What the user set; a setting that is not here has its default.
    values: BTreeMap<&'static str, String>,
    /// Counts changes; starts at 1.
    generation: u32,
    /// Counts changes of the settings a sandboxed connection may read
    /// ([`crate::sandbox::READABLE_SETTINGS`]); starts at 1. What such a
    /// connection is told, instead of `generation`, which would tell it
    /// when the user changed anything (private mode, above all).
    readable_generation: u32,
    /// Told whether private mode is on, under the same lock as the value,
    /// so that it never disagrees with it (see [`Settings::follow_private`]).
    private: Option<Arc<AtomicBool>>,
}

impl State {
    fn private_on(&self) -> bool {
        self.values
            .get(settings::PRIVATE)
            .is_some_and(|value| value == "on")
    }
}

impl Settings {
    /// Reads the files, keeping what is valid. `ignored` hears about the
    /// rest.
    pub(crate) fn load(dir: &PrivateDir, mut ignored: impl FnMut(Ignored)) -> Settings {
        let mut values = BTreeMap::new();
        match read_text(dir, SETTINGS_FILE, MAX_SETTINGS_FILE_BYTES) {
            Ok(Some(text)) => {
                let mut bad = false;
                for line in text.lines() {
                    let line = line.trim_end_matches('\r');
                    if line.trim().is_empty() || line.starts_with('#') {
                        continue;
                    }
                    let parsed = line.split_once('\t').and_then(|(name, value)| {
                        let spec = settings::spec(name.trim())?;
                        let value = value.trim();
                        (spec.is_inline() && spec.saved && spec.check(value).is_ok())
                            .then_some((spec.name, value))
                    });
                    match parsed {
                        Some((name, value)) => {
                            values.insert(name, value.to_string());
                        }
                        None => bad = true,
                    }
                }
                if bad {
                    ignored(Ignored {
                        file: SETTINGS_FILE,
                        reason: "a line is not a setting with a value it takes",
                    });
                }
            }
            Ok(None) => {}
            Err(reason) => ignored(Ignored {
                file: SETTINGS_FILE,
                reason,
            }),
        }
        for spec in settings::ALL.iter().filter(|spec| spec.saved) {
            let Kind::Table { max_bytes, file } = spec.kind else {
                continue;
            };
            match read_text(dir, file, max_bytes) {
                Ok(Some(text)) if text.is_empty() => {}
                Ok(Some(text)) => match spec.check(&text) {
                    Ok(()) => {
                        values.insert(spec.name, text);
                    }
                    Err(_) => ignored(Ignored {
                        file,
                        reason: "it has control characters in it",
                    }),
                },
                Ok(None) => {}
                Err(reason) => ignored(Ignored { file, reason }),
            }
        }
        Settings {
            state: Mutex::new(State {
                values,
                generation: 1,
                readable_generation: 1,
                private: None,
            }),
        }
    }

    /// The value of a setting, whether the user set it, and the
    /// generation; `None` for a name that is not a setting.
    pub(crate) fn get(&self, name: &str) -> Option<(String, bool, u32)> {
        self.get_as(name, false)
    }

    /// [`Settings::get`], for a sandboxed connection if `sandboxed`: the
    /// generation is then that of the settings such a connection may read.
    pub(crate) fn get_as(&self, name: &str, sandboxed: bool) -> Option<(String, bool, u32)> {
        let spec = settings::spec(name)?;
        let state = lock(&self.state);
        let generation = if sandboxed {
            state.readable_generation
        } else {
            state.generation
        };
        Some(match state.values.get(spec.name) {
            Some(value) => (value.clone(), true, generation),
            None => (spec.default.to_string(), false, generation),
        })
    }

    /// Changes a setting; the empty value goes back to the default.
    pub(crate) fn set(&self, name: &str, value: &str) -> Result<(), Refused> {
        let spec = settings::spec(name).ok_or(Refused::Unknown)?;
        let value = match spec.kind {
            Kind::Choice(_) | Kind::Line { .. } => value.trim(),
            Kind::Table { .. } => value,
        };
        if !value.is_empty() {
            spec.check(value).map_err(Refused::Invalid)?;
        }
        let mut state = lock(&self.state);
        let before = if value.is_empty() || (value == spec.default && is_choice(spec)) {
            state.values.remove(spec.name)
        } else {
            state.values.insert(spec.name, value.to_string())
        };
        if before.as_deref() != Some(value) {
            state.generation = state.generation.wrapping_add(1).max(1);
            if crate::sandbox::READABLE_SETTINGS.contains(&spec.name) {
                state.readable_generation = state.readable_generation.wrapping_add(1).max(1);
            }
        }
        if let Some(flag) = &state.private {
            flag.store(state.private_on(), Ordering::SeqCst);
        }
        Ok(())
    }

    /// Private mode, and whether it ended without being switched off, as
    /// [`crate::private`] has them: one change, if it is one.
    pub(crate) fn set_private(&self, on: bool, ended: Ended) {
        let mut state = lock(&self.state);
        let mut changed = false;
        for (name, value) in [
            (settings::PRIVATE, on.then_some("on")),
            (
                settings::PRIVATE_ENDED,
                (ended != Ended::No).then_some(ended.word()),
            ),
        ] {
            let before = match value {
                Some(value) => state.values.insert(name, value.to_string()),
                None => state.values.remove(name),
            };
            changed |= before.as_deref() != value;
        }
        if changed {
            state.generation = state.generation.wrapping_add(1).max(1);
        }
        if let Some(flag) = &state.private {
            flag.store(state.private_on(), Ordering::SeqCst);
        }
    }

    /// Keeps `flag` equal to whether private mode is on, from now on. The
    /// host checks private mode on every request and while it holds other
    /// locks; it reads `flag` there rather than taking this lock.
    pub(crate) fn follow_private(&self, flag: Arc<AtomicBool>) {
        let mut state = lock(&self.state);
        flag.store(state.private_on(), Ordering::SeqCst);
        state.private = Some(flag);
    }

    /// The number of changes so far.
    pub(crate) fn generation(&self) -> u32 {
        lock(&self.state).generation
    }

    /// The files as they should be now, and their contents: `None` for a
    /// file that should not be there.
    pub(crate) fn files(&self) -> Vec<(&'static str, Option<String>)> {
        let state = lock(&self.state);
        let mut choices = String::new();
        let mut files = Vec::new();
        for spec in settings::ALL.iter().filter(|spec| spec.saved) {
            let value = state.values.get(spec.name);
            match spec.kind {
                Kind::Choice(_) | Kind::Line { .. } => {
                    if let Some(value) = value {
                        choices.push_str(spec.name);
                        choices.push('\t');
                        choices.push_str(value);
                        choices.push('\n');
                    }
                }
                Kind::Table { file, .. } => files.push((file, value.cloned())),
            }
        }
        let choices = (!choices.is_empty()).then(|| {
            format!("# tsubame's settings: `tsubame settings` shows and changes them.\n{choices}")
        });
        files.push((SETTINGS_FILE, choices));
        files
    }
}

fn is_choice(spec: &Spec) -> bool {
    spec.is_inline()
}

/// A file as text, if it is there; a fixed phrase if it cannot be used.
fn read_text(
    dir: &PrivateDir,
    file: &'static str,
    max_bytes: usize,
) -> Result<Option<String>, &'static str> {
    match dir.read(file, max_bytes) {
        Ok(None) => Ok(None),
        Ok(Some(bytes)) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| "it is not UTF-8 text"),
        Err(StoreError::TooLarge) => Err("it is longer than the setting allows"),
        Err(_) => Err("it cannot be read"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsubame_ipc::settings::{DEFAULT_KEYS_PRESET, KEYS_PRESET, KEYS_TABLE, PRIVATE};

    fn dir() -> (tempdir::Dir, PrivateDir) {
        let temp = tempdir::Dir::new();
        let dir = PrivateDir::open(temp.path.join("data")).unwrap();
        (temp, dir)
    }

    /// A directory under the system's temporary directory, removed at the
    /// end of the test.
    mod tempdir {
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicU32, Ordering};

        pub struct Dir {
            pub path: PathBuf,
        }

        impl Dir {
            pub fn new() -> Dir {
                static NEXT: AtomicU32 = AtomicU32::new(0);
                let path = std::env::temp_dir().join(format!(
                    "tsubame-settings-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::SeqCst)
                ));
                std::fs::create_dir_all(&path).unwrap();
                Dir { path }
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }

    fn save(settings: &Settings, dir: &PrivateDir) {
        for (file, contents) in settings.files() {
            match contents {
                Some(text) => dir.write(file, text.as_bytes()).unwrap(),
                None => {
                    dir.remove(file).unwrap();
                }
            }
        }
    }

    #[test]
    fn defaults_until_set_and_back_with_the_empty_value() {
        let (_temp, dir) = dir();
        let settings = Settings::load(&dir, |_| panic!("nothing to ignore"));
        assert_eq!(
            settings.get(KEYS_PRESET),
            Some((DEFAULT_KEYS_PRESET.to_string(), false, 1))
        );
        assert_eq!(settings.get("keys"), None);
        settings.set(KEYS_PRESET, "atok").unwrap();
        assert_eq!(
            settings.get(KEYS_PRESET),
            Some(("atok".to_string(), true, 2))
        );
        // The same value again is no change.
        settings.set(KEYS_PRESET, "atok").unwrap();
        assert_eq!(settings.generation(), 2);
        settings.set(KEYS_PRESET, "").unwrap();
        assert_eq!(
            settings.get(KEYS_PRESET),
            Some((DEFAULT_KEYS_PRESET.to_string(), false, 3))
        );
        assert_eq!(settings.set("keys", "x"), Err(Refused::Unknown));
        assert_eq!(
            settings.set(KEYS_PRESET, "emacs"),
            Err(Refused::Invalid(Invalid::NotAChoice))
        );
        assert_eq!(
            settings.set(KEYS_TABLE, "a\u{7}"),
            Err(Refused::Invalid(Invalid::ControlCharacter))
        );
        assert_eq!(settings.generation(), 3, "refusals change nothing");
    }

    #[test]
    fn what_is_saved_is_loaded() {
        let (_temp, dir) = dir();
        let settings = Settings::load(&dir, |_| panic!());
        let table = "Composition\tCtrl k\tCommit\nConversion\tCtrl k\tCommit\n";
        settings.set(KEYS_PRESET, "kotoeri").unwrap();
        settings.set(KEYS_TABLE, table).unwrap();
        save(&settings, &dir);
        let again = Settings::load(&dir, |_| panic!());
        assert_eq!(again.get(KEYS_PRESET).unwrap().0, "kotoeri");
        assert_eq!(again.get(KEYS_TABLE).unwrap(), (table.to_string(), true, 1));
        // Back to the defaults: no files.
        again.set(KEYS_PRESET, "").unwrap();
        again.set(KEYS_TABLE, "").unwrap();
        save(&again, &dir);
        assert_eq!(dir.read(SETTINGS_FILE, 1024).unwrap(), None);
        assert_eq!(dir.read("keys.tsv", 1024).unwrap(), None);
    }

    #[test]
    fn private_mode_is_never_on_disk() {
        let (_temp, dir) = dir();
        // Written by hand: not taken.
        dir.write(SETTINGS_FILE, b"private\ton\n").unwrap();
        let mut reported = Vec::new();
        let settings = Settings::load(&dir, |ignored| reported.push(ignored));
        assert_eq!(settings.get(PRIVATE), Some(("off".to_string(), false, 1)));
        assert_eq!(reported.len(), 1);
        // Switched on: in memory, and not in what is written.
        settings.set(PRIVATE, "on").unwrap();
        assert_eq!(settings.get(PRIVATE), Some(("on".to_string(), true, 2)));
        settings.set(KEYS_PRESET, "atok").unwrap();
        save(&settings, &dir);
        let written = dir.read(SETTINGS_FILE, 1024).unwrap().unwrap();
        let written = String::from_utf8(written).unwrap();
        assert!(written.contains("keys.preset\tatok"));
        assert!(!written.contains("private"));
        // A host that starts again has it off.
        let again = Settings::load(&dir, |_| panic!("nothing to ignore"));
        assert_eq!(again.get(PRIVATE).unwrap().0, "off");
        assert_eq!(again.get(KEYS_PRESET).unwrap().0, "atok");
    }

    #[test]
    fn live_conversion_is_on_until_switched_off_and_an_off_is_kept() {
        use tsubame_ipc::settings::LIVE;

        // A new installation, and a user who never chose: on.
        let (_temp, dir) = dir();
        let settings = Settings::load(&dir, |_| panic!("nothing to ignore"));
        assert_eq!(settings.get(LIVE), Some(("on".to_string(), false, 1)));
        // Switched off: kept, and written.
        settings.set(LIVE, "off").unwrap();
        assert_eq!(settings.get(LIVE), Some(("off".to_string(), true, 2)));
        save(&settings, &dir);
        let written = String::from_utf8(dir.read(SETTINGS_FILE, 1024).unwrap().unwrap()).unwrap();
        assert!(written.contains("live\toff\n"), "{written}");
        // The next host, of this version or a later one, has it off.
        let again = Settings::load(&dir, |_| panic!("nothing to ignore"));
        assert_eq!(again.get(LIVE), Some(("off".to_string(), true, 1)));
        // On again is the default again: nothing is kept.
        again.set(LIVE, "on").unwrap();
        assert_eq!(again.get(LIVE), Some(("on".to_string(), false, 2)));
        save(&again, &dir);
        assert_eq!(dir.read(SETTINGS_FILE, 1024).unwrap(), None);

        // An off written into the file by hand counts as the user's.
        dir.write(SETTINGS_FILE, b"keys.preset\tatok\nlive\toff\n")
            .unwrap();
        let by_hand = Settings::load(&dir, |_| panic!("nothing to ignore"));
        assert_eq!(by_hand.get(LIVE), Some(("off".to_string(), true, 1)));
        // A file that does not say, as an earlier version may have left it,
        // gives the default, as for a user who never chose.
        dir.write(SETTINGS_FILE, b"keys.preset\tatok\n").unwrap();
        let earlier = Settings::load(&dir, |_| panic!("nothing to ignore"));
        assert_eq!(earlier.get(LIVE), Some(("on".to_string(), false, 1)));
    }

    #[test]
    fn what_cannot_be_used_is_ignored_and_reported() {
        let (_temp, dir) = dir();
        dir.write(
            SETTINGS_FILE,
            b"# comment\r\nkeys.preset\tatok\r\nkeys.preset\tnothing\nkeys.table\tx\nnonsense\n",
        )
        .unwrap();
        dir.write("keys.tsv", &vec![b'x'; settings::MAX_KEY_TABLE_BYTES + 1])
            .unwrap();
        let mut reported = Vec::new();
        let settings = Settings::load(&dir, |ignored| reported.push(ignored));
        // The valid line counts; the others are ignored, once.
        assert_eq!(settings.get(KEYS_PRESET).unwrap().0, "atok");
        assert_eq!(settings.get(KEYS_TABLE).unwrap(), (String::new(), false, 1));
        assert_eq!(
            reported.iter().map(|i| i.file).collect::<Vec<_>>(),
            [SETTINGS_FILE, "keys.tsv"]
        );

        dir.write(SETTINGS_FILE, &[0xff, 0xfe, 0x00]).unwrap();
        dir.write("keys.tsv", b"Composition\tCtrl k\tCommit\x00\n")
            .unwrap();
        let mut reported = Vec::new();
        let settings = Settings::load(&dir, |ignored| reported.push(ignored));
        assert_eq!(settings.get(KEYS_PRESET).unwrap().0, DEFAULT_KEYS_PRESET);
        assert!(!settings.get(KEYS_TABLE).unwrap().1);
        assert_eq!(reported.len(), 2);
    }
}
