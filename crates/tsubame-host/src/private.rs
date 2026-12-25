//! Private mode across a restart of the host: the record that says it is
//! on.
//!
//! Private mode lasts until the user switches it off or signs out
//! (`docs/user-data.md`). A host may end before that: it crashed, or an
//! update replaced it. The next one must then neither learn what is typed
//! nor drop private mode without a word. So the host writes down, in a
//! small file of its own in the user-data directory ([`RECORD_FILE`]),
//! that private mode is on and in which sign-in, before it answers the
//! request that switched it on; and a host that starts reads that file
//! before anything else, and serves everybody as in private mode until it
//! has.
//!
//! The record is one line of a fixed length:
//!
//! ```text
//! on 000000000005a3f1 0000000069493a40
//! ```
//!
//! a word (`Word`), the number of the sign-in and the time the machine
//! was started ([`Logon`]), both in hexadecimal. Nothing about the user is
//! in it, and nothing typed.
//!
//! What a host makes of the record it finds:
//!
//! | record | this sign-in | another sign-in |
//! |---|---|---|
//! | `on` | private mode is on | it ended with the sign-in, which is still to be shown |
//! | `off` | the user switched it off | nothing |
//! | `lost` | it ended, still to be shown | as `on` |
//! | `lost-noted` | it ended, the note was shown | nothing |
//! | `signed-out-noted` | it ended with the sign-in before, the note was shown | nothing |
//! | none | nothing; a frontend may know better ([`Ended`]) | |
//! | damaged | **on**: when in doubt, keep nothing | |
//!
//! `off` is written rather than the file deleted, so that a host can tell
//! "switched off" from "no record", and take a frontend's word that private
//! mode was lost in the second case only.
//!
//! Without a [`Logon`] (macOS, Linux) there is no record: private mode is
//! in memory only.

use std::sync::Mutex;
use std::sync::atomic::Ordering;

use tsubame_ipc::logon::Logon;
use tsubame_ipc::settings::{self, Ended, PRIVATE, PRIVATE_ENDED};
use tsubame_ipc::store::{PrivateDir, StoreError};

use crate::event::Event;
use crate::settings::{Refused, Settings};
use crate::{Shared, lock};

/// The file of the record.
pub const RECORD_FILE: &str = "private.session";
/// The longest file read. A record is much shorter; more is damage.
const MAX_RECORD_BYTES: usize = 64;

/// What a record says of the sign-in it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Word {
    /// Private mode is on.
    On,
    /// The user switched it off, or has seen that it ended.
    Off,
    /// It ended although the user is still signed in.
    Lost { noted: bool },
    /// It ended with the sign-in before this one, and the note was shown.
    SignedOutNoted,
}

impl Word {
    const ALL: [(Word, &'static str); 5] = [
        (Word::On, "on"),
        (Word::Off, "off"),
        (Word::Lost { noted: false }, "lost"),
        (Word::Lost { noted: true }, "lost-noted"),
        (Word::SignedOutNoted, "signed-out-noted"),
    ];

    fn name(self) -> &'static str {
        Word::ALL
            .iter()
            .find(|(word, _)| *word == self)
            .map_or("on", |(_, name)| name)
    }
}

/// The line of a record.
fn write(word: Word, logon: Logon) -> String {
    format!("{} {:016x} {:016x}\n", word.name(), logon.id, logon.started)
}

/// What a file says; `None` if it is not a whole record.
fn read(bytes: &[u8]) -> Option<(Word, Logon)> {
    let line = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
    let mut fields = line.split(' ');
    let (word, id, started) = (fields.next()?, fields.next()?, fields.next()?);
    let (word, _) = Word::ALL.into_iter().find(|(_, name)| *name == word)?;
    let number = |field: &str| {
        let whole = field.len() == 16 && field.bytes().all(|b| b.is_ascii_hexdigit());
        whole.then(|| u64::from_str_radix(field, 16).ok()).flatten()
    };
    let logon = Logon {
        id: number(id)?,
        started: number(started)?,
    };
    fields.next().is_none().then_some((word, logon))
}

/// Private mode as this host has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct State {
    on: bool,
    ended: Ended,
    /// Whether the host knows what became of private mode in this sign-in.
    /// If not, a frontend that had it on is believed.
    known: bool,
    /// What the file is still to become.
    owed: Owed,
}

/// What the file is still to become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owed {
    /// It is as it should be.
    Nothing,
    /// The record is to be written, or written again so that the disk has
    /// it.
    Record,
    /// The file is to go: it is of another sign-in and says nothing more.
    Removal,
}

impl State {
    const OFF: State = State {
        on: false,
        ended: Ended::No,
        known: false,
        owed: Owed::Nothing,
    };

    /// What a host that starts in the sign-in `now` makes of `found`: the
    /// record, or `Err` for a file that is not one.
    fn begin(found: Result<Option<(Word, Logon)>, ()>, now: Logon) -> State {
        let Ok(record) = found else {
            return State {
                on: true,
                known: true,
                owed: Owed::Record,
                ..State::OFF
            };
        };
        let Some((word, logon)) = record else {
            return State::OFF;
        };
        let state = State {
            known: true,
            ..State::OFF
        };
        if logon.is_same(&now) {
            return match word {
                Word::On => State { on: true, ..state },
                Word::Off => state,
                Word::Lost { noted } => State {
                    ended: Ended::Lost { noted },
                    ..state
                },
                Word::SignedOutNoted => State {
                    ended: Ended::SignedOut { noted: true },
                    ..state
                },
            };
        }
        match word {
            // The file stays as it is until the note was shown: a host that
            // ends before that leaves the next one the same.
            Word::On | Word::Lost { noted: false } => State {
                ended: Ended::SignedOut { noted: false },
                ..State::OFF
            },
            Word::Off | Word::Lost { noted: true } | Word::SignedOutNoted => State {
                owed: Owed::Removal,
                ..State::OFF
            },
        }
    }

    /// The state after the setting `name` is given `value`, one of its
    /// words; the same if that changes nothing.
    fn after(self, name: &str, value: &str) -> State {
        let changed = State {
            known: true,
            owed: Owed::Record,
            ..self
        };
        if name == PRIVATE {
            let on = value == "on";
            return if (self.on, self.ended) == (on, Ended::No) {
                self
            } else {
                State {
                    on,
                    ended: Ended::No,
                    ..changed
                }
            };
        }
        let asked = Ended::parse(value).unwrap_or_default();
        // Only forward: told by a frontend (`lost`), shown in a list, seen.
        let forward = !self.on
            && match asked {
                Ended::No => self.ended != Ended::No,
                Ended::Lost { noted: false } => !self.known,
                _ => asked != self.ended && asked == self.ended.noted(),
            };
        if forward {
            State {
                ended: asked,
                ..changed
            }
        } else {
            self
        }
    }

    /// The word the record has for this state; `None` while the file is
    /// left as it was found.
    fn word(self) -> Option<Word> {
        if self.on {
            return Some(Word::On);
        }
        match self.ended {
            Ended::No => Some(Word::Off),
            Ended::Lost { noted } => Some(Word::Lost { noted }),
            Ended::SignedOut { noted: true } => Some(Word::SignedOutNoted),
            Ended::SignedOut { noted: false } => None,
        }
    }
}

/// Keeps private mode, and the record of it.
pub(crate) struct Keeper {
    /// The sign-in this host runs in; `None`: no record.
    logon: Option<Logon>,
    /// Held while the file is replaced, so that it has the last of two
    /// changes made at once, and not while the disk writes: requests wait
    /// for it.
    state: Mutex<State>,
    /// Tests: called once while the disk writes the record.
    #[cfg(test)]
    while_writing: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Keeper {
    /// Reads the record in `dir`, if this host keeps one, and tells
    /// `shared` whether private mode is on.
    pub(crate) fn open(shared: &Shared, dir: &PrivateDir) -> Keeper {
        let logon = shared.logon;
        let state = logon.map_or(State::OFF, |now| {
            let found = match dir.read(RECORD_FILE, MAX_RECORD_BYTES) {
                Ok(None) => Ok(None),
                Ok(Some(bytes)) => read(&bytes).map(Some).ok_or(()),
                Err(_) => Err(()),
            };
            if found.is_err() {
                shared.emit(&Event::PrivateRecordDamaged);
            }
            State::begin(found, now)
        });
        shared.private_flag().store(state.on, Ordering::SeqCst);
        Keeper {
            logon,
            state: Mutex::new(state),
            #[cfg(test)]
            while_writing: Mutex::new(None),
        }
    }

    /// Gives `settings`, which have just been loaded, private mode as it
    /// is.
    pub(crate) fn begin(&self, settings: &Settings) {
        let state = lock(&self.state);
        settings.set_private(state.on, state.ended);
    }

    /// Changes one of the two settings kept here ([`Keeper::keeps`]). The
    /// record has been written when this returns, unless `dir` refused:
    /// then private mode is as asked all the same, and [`Keeper::save`]
    /// tries again.
    pub(crate) fn set(
        &self,
        settings: &Settings,
        dir: &PrivateDir,
        name: &str,
        value: &str,
    ) -> Result<(), Refused> {
        let spec = settings::spec(name).ok_or(Refused::Unknown)?;
        let value = match value.trim() {
            "" => spec.default,
            value => value,
        };
        spec.check(value).map_err(Refused::Invalid)?;
        let mut state = lock(&self.state);
        let after = state.after(name, value);
        if after == *state {
            return Ok(());
        }
        *state = after;
        // First in memory, where it stops learning at once, then in the
        // file.
        settings.set_private(after.on, after.ended);
        if let (Some(logon), Some(word)) = (self.logon, after.word()) {
            // What fails here is still owed.
            let written = dir.write_soon(RECORD_FILE, write(word, logon).as_bytes());
            if written.is_err() && word == Word::On {
                // An older record says that it is off. Without one the next
                // host believes the frontends, and private mode does not end
                // without a word.
                let _ = dir.remove(RECORD_FILE);
            }
        }
        Ok(())
    }

    /// Whether the setting `name` is kept here.
    pub(crate) fn keeps(name: &str) -> bool {
        name == PRIVATE || name == PRIVATE_ENDED
    }

    /// Writes what the file is still to become, so that the disk has it.
    /// For the saving thread. If private mode changes meanwhile, the file
    /// has that already, and this is for the next turn to do.
    pub(crate) fn save(&self, dir: &PrivateDir) -> Result<(), StoreError> {
        let Some(logon) = self.logon else {
            return Ok(());
        };
        let before = *lock(&self.state);
        // The disk may take long, and a request that switches private mode
        // waits for the state: it is not held while the disk writes.
        let record = match (before.owed, before.word()) {
            (Owed::Record, Some(word)) => {
                Some(dir.prepare(RECORD_FILE, write(word, logon).as_bytes())?)
            }
            _ => None,
        };
        #[cfg(test)]
        if let Some(meanwhile) = lock(&self.while_writing).take() {
            meanwhile();
        }
        let mut state = lock(&self.state);
        if *state != before {
            return Ok(());
        }
        if let Some(record) = record {
            record.put_in_place()?;
        } else if state.owed == Owed::Removal {
            dir.remove(RECORD_FILE)?;
        }
        state.owed = Owed::Nothing;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use super::*;

    const NOW: Logon = Logon {
        id: 0x5_a3f1,
        started: 1_766_406_720,
    };
    const BEFORE: Logon = Logon {
        id: 0x4_0000,
        ..NOW
    };
    const SIGNED_OUT: Ended = Ended::SignedOut { noted: false };
    const SIGNED_OUT_NOTED: Ended = Ended::SignedOut { noted: true };
    const LOST: Ended = Ended::Lost { noted: false };
    const LOST_NOTED: Ended = Ended::Lost { noted: true };

    /// A host that starts and finds `word` of the sign-in `logon`.
    fn found(word: Word, logon: Logon) -> State {
        State::begin(Ok(Some((word, logon))), NOW)
    }

    #[test]
    fn a_record_is_the_word_the_sign_in_and_nothing_else() {
        assert_eq!(
            write(Word::On, NOW),
            "on 000000000005a3f1 0000000069493a40\n"
        );
        for (word, _) in Word::ALL {
            let line = write(word, NOW);
            assert_eq!(read(line.as_bytes()), Some((word, NOW)));
            assert!(line.len() <= MAX_RECORD_BYTES);
            // Cut short anywhere, or with anything more: not a record.
            for end in 0..line.len() {
                assert_eq!(read(&line.as_bytes()[..end]), None, "{end} of {line}");
            }
            assert_eq!(read(format!("{line}\n").as_bytes()), None);
            assert_eq!(read(format!("{line}x").as_bytes()), None);
        }
        for damaged in [
            &b""[..],
            b"\n",
            b"maybe 000000000005a3f1 0000000069493a40\n",
            b"on 5a3f1 69493a40\n",
            b"on +00000000005a3f1 0000000069493a40\n",
            b"on 000000000005a3f1 0000000069493a40 x\n",
            &[0; 37],
            &[0xff; 37],
        ] {
            assert_eq!(read(damaged), None, "{damaged:?}");
        }
    }

    #[test]
    fn it_goes_on_in_the_same_sign_in_and_ends_with_it() {
        let same = found(Word::On, NOW);
        assert!(same.on && same.known);
        assert_eq!(same.ended, Ended::No);

        let other = found(Word::On, BEFORE);
        assert!(!other.on);
        assert_eq!(other.ended, SIGNED_OUT);
        // Until the note was shown, the file says so to the next host too.
        assert_eq!((other.owed, other.word()), (Owed::Nothing, None));
        // A restart is a sign-out, whatever number the next sign-in gets.
        let restarted = Logon {
            started: NOW.started - 86_400,
            ..NOW
        };
        assert_eq!(found(Word::On, restarted).ended, SIGNED_OUT);

        // Switched off: nothing to say, then or later.
        assert_eq!(found(Word::Off, NOW).ended, Ended::No);
        assert!(found(Word::Off, NOW).known);
        let old = found(Word::Off, BEFORE);
        assert_eq!((old.ended, old.owed), (Ended::No, Owed::Removal));
        assert!(!old.known);
    }

    #[test]
    fn a_file_that_is_no_record_means_on_until_it_is_switched_off() {
        let damaged = State::begin(Err(()), NOW);
        assert!(damaged.on);
        assert_eq!(damaged.owed, Owed::Record);
        let off = damaged.after(PRIVATE, "off");
        assert!(!off.on);
        assert_eq!((off.ended, off.word()), (Ended::No, Some(Word::Off)));
    }

    #[test]
    fn what_ended_is_told_once_and_only_goes_forward() {
        for (from, noted) in [(SIGNED_OUT, SIGNED_OUT_NOTED), (LOST, LOST_NOTED)] {
            let state = State {
                ended: from,
                ..State::OFF
            };
            // Another frontend's old news changes nothing.
            let other = if from == LOST { SIGNED_OUT } else { LOST };
            assert_eq!(state.after(PRIVATE_ENDED, other.noted().word()), state);
            assert_eq!(state.after(PRIVATE_ENDED, "signed-out"), state);
            let told = state.after(PRIVATE_ENDED, noted.word());
            assert_eq!(told.ended, noted);
            assert_eq!(told.after(PRIVATE_ENDED, noted.word()), told);
            assert_eq!(told.after(PRIVATE_ENDED, from.word()), told);
            // The user saw it, with or without the note.
            for seen in [state, told] {
                let seen = seen.after(PRIVATE_ENDED, "no");
                assert_eq!((seen.on, seen.ended), (false, Ended::No));
                assert_eq!(seen.word(), Some(Word::Off));
            }
            // Switching it on is an answer too.
            let on = told.after(PRIVATE, "on");
            assert_eq!((on.on, on.ended), (true, Ended::No));
            assert_eq!(on.word(), Some(Word::On));
        }
    }

    #[test]
    fn a_frontend_is_believed_only_if_there_is_no_record() {
        // No record of this sign-in: the frontend that had it on knows.
        for state in [
            State::begin(Ok(None), NOW),
            found(Word::Off, BEFORE),
            found(Word::On, BEFORE),
        ] {
            let told = state.after(PRIVATE_ENDED, "lost");
            assert_eq!((told.on, told.ended), (false, LOST));
            assert_eq!(told.word(), Some(Word::Lost { noted: false }));
        }
        // It is on, or the user switched it off elsewhere.
        for state in [
            found(Word::On, NOW),
            found(Word::Off, NOW),
            State::OFF.after(PRIVATE, "on").after(PRIVATE, "off"),
        ] {
            assert_eq!(state.after(PRIVATE_ENDED, "lost"), state);
        }
    }

    #[test]
    fn what_was_not_shown_yet_outlives_the_host_and_the_sign_in() {
        // The next host in the same sign-in.
        assert_eq!(found(Word::Lost { noted: false }, NOW).ended, LOST);
        assert_eq!(found(Word::Lost { noted: true }, NOW).ended, LOST_NOTED);
        assert_eq!(found(Word::SignedOutNoted, NOW).ended, SIGNED_OUT_NOTED);
        // After the next sign-in it is no more than what a sign-out says,
        // and nothing if the note was shown.
        assert_eq!(found(Word::Lost { noted: false }, BEFORE).ended, SIGNED_OUT);
        for told in [Word::Lost { noted: true }, Word::SignedOutNoted] {
            let state = found(told, BEFORE);
            assert_eq!((state.ended, state.owed), (Ended::No, Owed::Removal));
        }
    }

    #[test]
    fn switching_off_what_is_off_writes_nothing() {
        assert_eq!(State::OFF.after(PRIVATE, "off"), State::OFF);
        assert_eq!(State::OFF.after(PRIVATE_ENDED, "no"), State::OFF);
    }

    /// The disk may take long to have the record. A request that comes
    /// meanwhile does not wait for it, and what it asked for is what the
    /// file says in the end.
    #[test]
    fn a_disk_that_takes_long_keeps_no_request_waiting() {
        let path = std::env::temp_dir().join(format!("tsubame-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let dir = PrivateDir::open(&path).unwrap();
        let settings = Arc::new(Settings::load(&dir, |_| panic!("nothing to ignore")));
        let keeper = Arc::new(Keeper {
            logon: Some(NOW),
            state: Mutex::new(State::OFF),
            while_writing: Mutex::new(None),
        });
        let recorded = || {
            let bytes = dir.read(RECORD_FILE, MAX_RECORD_BYTES).unwrap().unwrap();
            read(&bytes).unwrap()
        };
        keeper.set(&settings, &dir, PRIVATE, "on").unwrap();
        assert_eq!(recorded(), (Word::On, NOW));

        let (answered, answer) = mpsc::channel();
        let answers = Arc::new(Mutex::new(None));
        *lock(&keeper.while_writing) = Some(Box::new({
            let (keeper, settings, dir) = (keeper.clone(), settings.clone(), dir.clone());
            let answers = answers.clone();
            move || {
                std::thread::spawn(move || {
                    keeper.set(&settings, &dir, PRIVATE, "off").unwrap();
                    let _ = answered.send(());
                });
                *lock(&answers) = Some(answer.recv_timeout(Duration::from_secs(5)));
            }
        }));
        keeper.save(&dir).unwrap();
        assert_eq!(*lock(&answers), Some(Ok(())), "the request waited");
        assert_eq!(recorded(), (Word::Off, NOW));
        assert_eq!(lock(&keeper.state).owed, Owed::Record);

        // The next turn has the disk hold that too.
        keeper.save(&dir).unwrap();
        assert_eq!(recorded(), (Word::Off, NOW));
        assert_eq!(lock(&keeper.state).owed, Owed::Nothing);
        let names: Vec<_> = std::fs::read_dir(&path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [RECORD_FILE]);
        let _ = std::fs::remove_dir_all(&path);
    }
}
