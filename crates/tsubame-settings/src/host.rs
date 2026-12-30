//! The engine host, as the windows need it: the user's data and the
//! switches that apply to it, and nothing else.
//!
//! Everything goes through the host's protocol (`docs/ipc-protocol.md`),
//! never through its files: the host holds the data in memory and writes
//! the files itself, so a program that wrote them behind its back would be
//! overwritten, or would overwrite what the host learned meanwhile.
//!
//! [`UserDataHost`] is the seam. The real one is the protocol client
//! ([`Client`]); tests can put anything behind it.

use std::collections::HashSet;
use std::fmt;
use std::time::Duration;

use tsubame_core::UserEntry;
use tsubame_core::user::listing::Search;
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::{self, ErrorCode, LessonKind, NeuralState};
use tsubame_ipc::settings::{SUGGEST_HIDDEN, hidden_pairs, without_hidden};
use tsubame_ipc::transport::{Endpoint, TransportError};

use crate::learned::{List, Mark, Row};

/// What the host keeps for the user, in counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    /// The host keeps user data at all. An elevated host, or one whose data
    /// directory failed its checks, does not.
    pub available: bool,
    /// Learning is switched on.
    pub learning: bool,
    /// Entries in the user dictionary.
    pub entries: u32,
    /// Reading-spelling pairs learned.
    pub lessons: u32,
}

/// What the neural lane is doing, as far as a settings page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neural {
    pub state: NeuralState,
    /// The model's name in the list the host pins (printable ASCII), if
    /// the host reports one.
    pub model: String,
    /// What was taken away from the inference process, as it reports it
    /// (the bits of `tsubame_ipc::worker::restriction`); 0 unless it runs.
    pub restrictions: u16,
}

/// Why a request to the host failed, in the terms a window explains to the
/// user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostError {
    /// No host is running (or none that may be trusted).
    NotRunning,
    /// The host keeps no user data.
    NoUserData,
    /// The host is still loading its dictionary.
    Starting,
    /// The host speaks a version of the protocol that does not have the
    /// request, or does not know the setting.
    TooOld,
    /// The user dictionary has reached its limit.
    Full,
    /// The host refused the entry (empty once trimmed, too long, a control
    /// character).
    Refused,
    /// The connection broke, or the host did not answer in time.
    Lost,
    /// Anything else; not expected.
    Other,
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

impl std::error::Error for HostError {}

impl From<ClientError> for HostError {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::Connect(TransportError::NotRunning) => HostError::NotRunning,
            ClientError::Connect(_) => HostError::NotRunning,
            ClientError::TimedOut | ClientError::Disconnected | ClientError::Protocol(_) => {
                HostError::Lost
            }
            ClientError::Host(ErrorCode::UserDataUnavailable) => HostError::NoUserData,
            ClientError::Host(ErrorCode::NotReady) => HostError::Starting,
            ClientError::Host(ErrorCode::Unsupported) => HostError::TooOld,
            ClientError::Host(ErrorCode::DictionaryFull) => HostError::Full,
            ClientError::Host(ErrorCode::InvalidSetting) | ClientError::InvalidRequest(_) => {
                HostError::Refused
            }
            ClientError::Host(_) => HostError::Other,
        }
    }
}

/// The requests the windows make. One implementation talks to the engine
/// host; the model is written against this trait only.
pub trait UserDataHost {
    fn status(&self) -> Result<Status, HostError>;
    fn set_learning(&self, on: bool) -> Result<(), HostError>;
    fn clear_learning(&self) -> Result<(), HostError>;
    /// Adds an entry. `false` if the dictionary had it already (same
    /// reading, word and part of speech); its comment is then replaced.
    fn add(&self, entry: &UserEntry) -> Result<bool, HostError>;
    /// Removes every entry with this reading and this word, whatever its
    /// part of speech. Returns how many there were.
    fn remove(&self, reading: &str, word: &str) -> Result<u32, HostError>;
    /// Every entry, in the order they were added.
    fn entries(&self) -> Result<Vec<UserEntry>, HostError>;
    /// What the neural lane is doing. [`HostError::TooOld`] from a host
    /// before protocol version 3, which has no lane.
    fn neural(&self) -> Result<Neural, HostError>;
    /// The value of one of the user's settings (`tsubame_ipc::settings`
    /// names them; `GET_SETTING`). A host that keeps no user data answers
    /// with the default. [`HostError::TooOld`] from a host before protocol
    /// version 5, or one that does not know the setting.
    fn setting(&self, name: &str) -> Result<String, HostError>;
    /// Changes one of the user's settings (`SET_SETTING`); the empty value
    /// is the default. [`HostError::NoUserData`] from a host that keeps no
    /// user data, which changes none.
    fn set_setting(&self, name: &str, value: &str) -> Result<(), HostError>;
    /// How many entries the input history has (`SUGGESTION_STATUS`): a
    /// count, never what is in it. [`HostError::TooOld`] from a host
    /// before protocol version 6, which has no history; the default says
    /// the same.
    fn history(&self) -> Result<u32, HostError> {
        Err(HostError::TooOld)
    }
    /// Forgets the whole input history (`CLEAR_HISTORY`).
    fn clear_history(&self) -> Result<(), HostError> {
        Err(HostError::TooOld)
    }
    /// One of the lists of what was learned, whole, the last used first,
    /// with the rows that match `search` only (protocol version 9:
    /// `LIST_LESSONS`, `LIST_HISTORY`; what was taken off the suggestions is
    /// the setting `suggest.hidden`, the last taken off first).
    /// [`HostError::TooOld`] from an older host; the default says the same.
    fn learned(&self, list: List, search: &str) -> Result<Vec<Row>, HostError> {
        let _ = (list, search);
        Err(HostError::TooOld)
    }
    /// How many pairs a list has, whatever a search would show.
    fn learned_total(&self, list: List) -> Result<u32, HostError> {
        let _ = list;
        Err(HostError::TooOld)
    }
    /// Forgets one pair of a list (`FORGET_LESSON`, or `FORGET_SUGGESTION`
    /// for the input history; [`UserDataHost::offer_again`] for what was
    /// taken off the suggestions). Returns how many pairs went: 0 if the
    /// host had no such pair.
    fn forget(&self, list: List, reading: &str, text: &str) -> Result<u32, HostError> {
        let _ = (list, reading, text);
        Err(HostError::TooOld)
    }
    /// Lets these rows of [`List::Hidden`] be suggested again. Returns how
    /// many of them were on the list.
    ///
    /// The host offers again whatever a new value of the setting lacks, so
    /// the list is read right before it is written: what the user took off
    /// the suggestions since the window showed it stays off.
    fn offer_again(&self, rows: &[Row]) -> Result<u32, HostError> {
        let value = self.setting(SUGGEST_HIDDEN)?;
        let back: HashSet<(&str, &str)> = rows
            .iter()
            .map(|row| (row.reading.as_str(), row.text.as_str()))
            .collect();
        let (stay, found) = without_hidden(&value, |reading, text| back.contains(&(reading, text)));
        if found > 0 {
            self.set_setting(SUGGEST_HIDDEN, &stay)?;
        }
        Ok(found as u32)
    }
}

/// The kind of lesson a list of what was learned shows; `None` for the
/// lists of what is suggested.
fn kind_of(list: List) -> Option<LessonKind> {
    match list {
        List::Spellings => Some(LessonKind::Spellings),
        List::Words => Some(LessonKind::Words),
        List::History | List::Hidden => None,
    }
}

/// Connects to the user's engine host (or the one of `endpoint`), with
/// deadlines that suit a window: long enough for a busy machine, short
/// enough that a hung host is reported rather than waited for.
pub fn connect(endpoint: &Endpoint) -> Result<Client, HostError> {
    let options = ClientOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(5),
        ..ClientOptions::default()
    };
    let client = Client::connect(endpoint, options)?;
    if client.protocol_version() < 2 {
        return Err(HostError::TooOld);
    }
    Ok(client)
}

fn to_proto(entry: &UserEntry) -> proto::UserEntry {
    proto::UserEntry {
        reading: entry.reading.clone(),
        word: entry.word.clone(),
        pos: entry.pos.clone(),
        comment: entry.comment.clone(),
    }
}

impl UserDataHost for Client {
    fn status(&self) -> Result<Status, HostError> {
        let status = self.user_data()?;
        Ok(Status {
            available: status.available,
            learning: status.learning,
            entries: status.entries,
            lessons: status.lessons,
        })
    }

    fn set_learning(&self, on: bool) -> Result<(), HostError> {
        Ok(Client::set_learning(self, on)?)
    }

    fn clear_learning(&self) -> Result<(), HostError> {
        Ok(Client::clear_learning(self)?)
    }

    fn add(&self, entry: &UserEntry) -> Result<bool, HostError> {
        Ok(self.add_entry(&to_proto(entry))?)
    }

    fn remove(&self, reading: &str, word: &str) -> Result<u32, HostError> {
        Ok(self.remove_entry(reading, word)?)
    }

    fn entries(&self) -> Result<Vec<UserEntry>, HostError> {
        // The host sends what it stored; an entry it sends that would not
        // pass the checks here (a newer host's rules) is shown as it is.
        Ok(Client::entries(self)?
            .into_iter()
            .map(|e| UserEntry {
                reading: e.reading,
                word: e.word,
                pos: e.pos,
                comment: e.comment,
            })
            .collect())
    }

    fn neural(&self) -> Result<Neural, HostError> {
        if self.protocol_version() < 3 {
            return Err(HostError::TooOld);
        }
        let status = self.neural_status()?;
        Ok(Neural {
            state: status.state,
            model: status.model,
            restrictions: status.restrictions,
        })
    }

    fn setting(&self, name: &str) -> Result<String, HostError> {
        if self.protocol_version() < 5 {
            return Err(HostError::TooOld);
        }
        Ok(Client::setting(self, name)?.value)
    }

    fn set_setting(&self, name: &str, value: &str) -> Result<(), HostError> {
        if self.protocol_version() < 5 {
            return Err(HostError::TooOld);
        }
        Ok(Client::set_setting(self, name, value)?)
    }

    fn history(&self) -> Result<u32, HostError> {
        if self.protocol_version() < 6 {
            return Err(HostError::TooOld);
        }
        let status = self.suggestion_status()?;
        if !status.stored {
            return Err(HostError::NoUserData);
        }
        Ok(status.history)
    }

    fn clear_history(&self) -> Result<(), HostError> {
        if self.protocol_version() < 6 {
            return Err(HostError::TooOld);
        }
        Ok(Client::clear_history(self)?)
    }

    fn learned(&self, list: List, search: &str) -> Result<Vec<Row>, HostError> {
        if self.protocol_version() < 9 {
            return Err(HostError::TooOld);
        }
        if list == List::Hidden {
            let search = Search::new(search);
            let value = UserDataHost::setting(self, SUGGEST_HIDDEN)?;
            return Ok(hidden_pairs(&value)
                .filter(|(reading, text)| search.matches(reading, text))
                .map(|(reading, text)| Row {
                    reading: reading.to_string(),
                    text: text.to_string(),
                    mark: None,
                })
                .collect());
        }
        Ok(match kind_of(list) {
            Some(kind) => self
                .lessons(kind, search)?
                .into_iter()
                .map(|lesson| Row {
                    mark: (list == List::Spellings).then(|| Mark::of(lesson.weight)),
                    reading: lesson.reading,
                    text: lesson.surface,
                })
                .collect(),
            None => self
                .history_entries(search)?
                .into_iter()
                .map(|entry| Row {
                    reading: entry.reading,
                    text: entry.text,
                    mark: None,
                })
                .collect(),
        })
    }

    fn learned_total(&self, list: List) -> Result<u32, HostError> {
        if self.protocol_version() < 9 {
            return Err(HostError::TooOld);
        }
        if list == List::Hidden {
            let value = UserDataHost::setting(self, SUGGEST_HIDDEN)?;
            return Ok(hidden_pairs(&value).count() as u32);
        }
        Ok(match kind_of(list) {
            Some(kind) => self.list_lessons(kind, "", 0, 0)?.total,
            None => self.list_history("", 0, 0)?.total,
        })
    }

    fn forget(&self, list: List, reading: &str, text: &str) -> Result<u32, HostError> {
        if self.protocol_version() < 9 {
            return Err(HostError::TooOld);
        }
        if list == List::Hidden {
            return self.offer_again(&[Row {
                reading: reading.to_string(),
                text: text.to_string(),
                mark: None,
            }]);
        }
        Ok(match kind_of(list) {
            Some(_) => self.forget_lesson(reading, text)?,
            None => self.forget_suggestion(reading, text)?,
        })
    }
}
