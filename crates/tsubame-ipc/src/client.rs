//! The frontend's side of the protocol.
//!
//! Two layers:
//!
//! * [`Client`] is one connection to the host and one composition context.
//!   Every call has a deadline. A background thread reads from the host, so a
//!   dead host is noticed at once (a call in flight fails immediately rather
//!   than at its deadline) and pushed [`Update`]s are received while the
//!   frontend is idle.
//! * [`Supervisor`] owns a `Client` and replaces it when it fails:
//!   reconnecting, and starting the host program if none is running, on a
//!   background thread with back-off. While there is no usable connection its
//!   calls fail immediately, and the frontend lets keys through unconverted.
//!
//! The intended use in a frontend is: create one [`Supervisor`] per input
//! context, call [`Supervisor::with`] for each keystroke, and treat any error
//! as "no conversion right now". Nothing in the keystroke path waits longer
//! than [`ClientOptions::call_timeout`].
//!
//! # Pushed updates and stale ones
//!
//! The host may send better candidates for a reading a little after it
//! answered the keystroke that produced it. Each state of the reading has a
//! *revision* number, carried by every reply and every update. The client
//! keeps the revision of the last reply and discards an update for any other
//! revision, including one that arrives while a call that changes the reading
//! is in flight. What [`Client::take_update`] returns is therefore always for
//! the composition the frontend is displaying. Pushed [`Display`]s of a live
//! conversion (protocol 7, [`Client::take_display`]) follow the same rule.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use crate::proto::codec::{EncodeError, decode_reply, encode_request};
use crate::proto::frame::FrameBuffer;
use crate::proto::{
    CHOSEN_VERSION, CandidateList, Chosen, Composition, Display, Edit, EngineState, EntryList,
    ErrorCode, FixedPhrase, HistoryEntry, HistoryPage, LessonKind, LessonPage, ListedLesson,
    LiveStatus, MAX_PAGE_ITEMS, MIN_PROTOCOL_VERSION, NeuralStatus, PROTOCOL_VERSION, PUSH_SEQ,
    PhraseList, Reconversion, Reply, Request, Setting, SettingValue, Status, SuggestionStatus,
    TextList, TextPage, Update, UserDataStatus, UserEntry, Want,
};
use crate::transport::{self, Connection, Endpoint, SpawnedHost, TransportError};

/// Most pairs [`Client::lessons`] and [`Client::history_entries`] take from
/// a host: more than either list holds (21,250 lessons and 10,312 pairs of
/// history at most), so that a host that keeps sending cannot fill memory.
const MAX_LISTED_PAIRS: usize = 1 << 16;

/// Every page of a list (protocol 9). `fetch(start)` gives a page as
/// (generation, total, pairs). The pages are fetched again from the start,
/// twice at most, when the generation moves between them; the third time
/// whatever comes is taken.
fn all_pages<T>(
    fetch: impl Fn(u32) -> Result<(u32, u32, Vec<T>), ClientError>,
) -> Result<Vec<T>, ClientError> {
    let mut attempt = 0;
    'again: loop {
        attempt += 1;
        let strict = attempt < 3;
        let (generation, total, mut items) = fetch(0)?;
        let total = (total as usize).min(MAX_LISTED_PAIRS);
        while items.len() < total {
            let (now, _, more) = fetch(items.len() as u32)?;
            if more.is_empty() {
                // Fewer than the first page said: some went meanwhile.
                break;
            }
            if strict && now != generation {
                continue 'again;
            }
            items.extend(more);
        }
        items.truncate(MAX_LISTED_PAIRS);
        return Ok(items);
    }
}

/// A callback invoked from the client's reader thread or, for a
/// disconnect, from whichever thread noticed it first (which can be the one
/// making a call). It must return quickly and must not call back into the
/// client: post a message to the frontend's own thread and return.
pub type Callback = Arc<dyn Fn() + Send + Sync>;

/// Settings of a [`Client`].
#[derive(Clone)]
pub struct ClientOptions {
    /// Longest a call waits for the host's reply. When it expires the
    /// connection is closed, because the host's state is no longer known.
    pub call_timeout: Duration,
    /// Longest connecting and the handshake may take.
    pub connect_timeout: Duration,
    /// Called when an update arrives that [`Client::take_update`] would
    /// return.
    pub on_update: Option<Callback>,
    /// Called once when the connection ends for any reason.
    pub on_disconnect: Option<Callback>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        ClientOptions {
            call_timeout: Duration::from_millis(250),
            connect_timeout: Duration::from_millis(500),
            on_update: None,
            on_disconnect: None,
        }
    }
}

impl fmt::Debug for ClientOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientOptions")
            .field("call_timeout", &self.call_timeout)
            .field("connect_timeout", &self.connect_timeout)
            .field("on_update", &self.on_update.is_some())
            .field("on_disconnect", &self.on_disconnect.is_some())
            .finish()
    }
}

/// Why a call to the host failed. Carries no typed text.
#[derive(Debug)]
pub enum ClientError {
    /// No trustworthy host could be reached.
    Connect(TransportError),
    /// The host did not answer in time. The connection has been closed.
    TimedOut,
    /// The connection is gone: the host exited or crashed, or an earlier
    /// failure closed it.
    Disconnected,
    /// The host answered with an error.
    Host(ErrorCode),
    /// The host sent something the protocol does not allow. The connection
    /// has been closed.
    Protocol(&'static str),
    /// The request could not be sent because it breaks a protocol limit (an
    /// over-long string, for example). The connection is unaffected.
    InvalidRequest(EncodeError),
}

impl ClientError {
    /// Whether the connection is unusable after this error.
    pub fn is_fatal(&self) -> bool {
        match self {
            ClientError::Connect(_)
            | ClientError::TimedOut
            | ClientError::Disconnected
            | ClientError::Protocol(_) => true,
            ClientError::Host(code) => code.is_fatal(),
            ClientError::InvalidRequest(_) => false,
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Connect(e) => write!(f, "cannot connect to the engine host: {e}"),
            ClientError::TimedOut => f.write_str("the engine host did not answer in time"),
            ClientError::Disconnected => f.write_str("the connection to the engine host is gone"),
            ClientError::Host(code) => write!(f, "{code}"),
            ClientError::Protocol(why) => write!(f, "protocol error: {why}"),
            ClientError::InvalidRequest(e) => write!(f, "invalid request: {e}"),
        }
    }
}

impl std::error::Error for ClientError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ClientError::Connect(e) => Some(e),
            ClientError::InvalidRequest(e) => Some(e),
            _ => None,
        }
    }
}

/// How a connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Death {
    Disconnected,
    TimedOut,
    Protocol(&'static str),
}

impl Death {
    pub(crate) fn error(self) -> ClientError {
        match self {
            // A later call on a connection that timed out earlier reports
            // that the connection is gone, not a new timeout.
            Death::Disconnected | Death::TimedOut => ClientError::Disconnected,
            Death::Protocol(why) => ClientError::Protocol(why),
        }
    }
}

#[derive(Debug, Default)]
struct State {
    /// Sequence number of the call waiting for a reply.
    waiting: Option<u32>,
    reply: Option<Reply>,
    dead: Option<Death>,
    /// Revision of the composition as of the last reply; `None` while a call
    /// that changes the reading is in flight, or before the first reply.
    revision: Option<u32>,
    /// The newest update for `revision` that has not been taken.
    update: Option<Update>,
    /// The newest pushed display for `revision` that has not been taken.
    display: Option<Display>,
    stale_updates: u64,
    engine: Option<EngineState>,
}

struct Shared {
    connection: Connection,
    state: Mutex<State>,
    wake: Condvar,
    on_update: Option<Callback>,
    on_disconnect: Option<Callback>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        // A panic while the lock was held can only have come from a callback;
        // the state itself is still consistent.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Marks the connection dead (the first cause wins), closes it and wakes
    /// a waiting call.
    fn die(&self, death: Death) {
        let first = {
            let mut state = self.state();
            let first = state.dead.is_none();
            if first {
                state.dead = Some(death);
                state.update = None;
                state.display = None;
            }
            first
        };
        self.connection.shutdown();
        self.wake.notify_all();
        if first && let Some(callback) = &self.on_disconnect {
            callback();
        }
    }
}

#[derive(Debug)]
struct Calls {
    next_seq: u32,
    frame: Vec<u8>,
}

/// One connection to the engine host: one composition context.
///
/// Calls may be made from any thread; they are serialised.
pub struct Client {
    shared: Arc<Shared>,
    calls: Mutex<Calls>,
    call_timeout: Duration,
    version: u16,
    reader: Option<JoinHandle<()>>,
    reader_thread: ThreadId,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("version", &self.version)
            .field("connected", &self.is_connected())
            .finish_non_exhaustive()
    }
}

impl Client {
    /// Connects to the host at `endpoint`, checks that it is this user's
    /// host, and negotiates the protocol version.
    pub fn connect(endpoint: &Endpoint, options: ClientOptions) -> Result<Client, ClientError> {
        let started = Instant::now();
        let connection =
            Connection::connect(endpoint, options.connect_timeout).map_err(ClientError::Connect)?;
        let shared = Arc::new(Shared {
            connection,
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            on_update: options.on_update,
            on_disconnect: options.on_disconnect,
        });
        let reader = {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("tsubame-ipc-reader".to_string())
                .spawn(move || read_loop(&shared))
        };
        let reader = match reader {
            Ok(reader) => reader,
            Err(e) => {
                shared.connection.shutdown();
                return Err(ClientError::Connect(TransportError::Io(e)));
            }
        };
        let mut client = Client {
            shared,
            calls: Mutex::new(Calls {
                next_seq: 1,
                frame: Vec::new(),
            }),
            call_timeout: options.call_timeout,
            version: 0,
            reader_thread: reader.thread().id(),
            reader: Some(reader),
        };

        let hello = Request::Hello {
            min_version: MIN_PROTOCOL_VERSION,
            max_version: PROTOCOL_VERSION,
        };
        let budget = options
            .connect_timeout
            .saturating_sub(started.elapsed())
            .max(Duration::from_millis(1));
        match client.call_with_timeout(&hello, budget)? {
            Reply::HelloAck { version, state }
                if (MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&version) =>
            {
                client.version = version;
                client.shared.state().engine = Some(state);
                Ok(client)
            }
            Reply::HelloAck { .. } => {
                Err(client.protocol_error("the host chose a version that was not offered"))
            }
            _ => Err(client.protocol_error("unexpected reply to the handshake")),
        }
    }

    /// The protocol version negotiated with the host.
    pub fn protocol_version(&self) -> u16 {
        self.version
    }

    /// Process id of the host, where the platform reports it. For
    /// diagnostics; nothing is decided from it.
    pub fn host_pid(&self) -> Option<u32> {
        self.shared.connection.peer().pid
    }

    /// Whether the connection is still usable.
    pub fn is_connected(&self) -> bool {
        self.shared.state().dead.is_none()
    }

    /// The host's engine state as of the handshake or the last
    /// [`Client::status`] call.
    pub fn engine_state(&self) -> EngineState {
        self.shared.state().engine.unwrap_or(EngineState::Warming)
    }

    /// Feeds typed keys through the host's romaji composer.
    pub fn input(&self, keys: &str, want: Want) -> Result<Composition, ClientError> {
        self.composition(&Request::Input {
            keys: keys.to_string(),
            want,
        })
    }

    /// Deletes the last pending key or kana.
    pub fn backspace(&self, want: Want) -> Result<Composition, ClientError> {
        self.composition(&Request::Backspace { want })
    }

    /// Replaces the reading, bypassing the romaji composer.
    pub fn set_reading(&self, reading: &str, want: Want) -> Result<Composition, ClientError> {
        self.composition(&Request::SetReading {
            reading: reading.to_string(),
            want,
        })
    }

    /// Asks for candidates for the current reading; with a non-empty
    /// `prefix`, only those whose text starts with it.
    pub fn candidates(&self, want: Want, prefix: &str) -> Result<CandidateList, ClientError> {
        let request = Request::Candidates {
            want,
            prefix: prefix.to_string(),
        };
        match self.call(&request)? {
            Reply::Candidates(list) => Ok(list),
            _ => Err(self.protocol_error("unexpected reply to a candidates request")),
        }
    }

    /// Tells the host that `text` was committed, ending the composition.
    pub fn commit(&self, text: &str) -> Result<(), ClientError> {
        self.ack(&Request::Commit {
            text: text.to_string(),
        })
    }

    /// Tells the host that `text` was committed, ending the composition,
    /// and that the user chose it (`how`) rather than accepted what was
    /// shown: protocol 12, [`Request::CommitChosen`]. On a connection that
    /// agreed on an older version the host would refuse that, and this is
    /// a plain [`Self::commit`].
    pub fn commit_chosen(&self, text: &str, how: Chosen) -> Result<(), ClientError> {
        if self.version < CHOSEN_VERSION {
            return self.commit(text);
        }
        self.ack(&Request::CommitChosen {
            text: text.to_string(),
            how,
        })
    }

    /// Abandons the composition.
    pub fn cancel(&self) -> Result<(), ClientError> {
        self.ack(&Request::Cancel)
    }

    /// Sets the text before the cursor.
    pub fn set_left_context(&self, text: &str) -> Result<(), ClientError> {
        self.ack(&Request::SetLeftContext {
            text: text.to_string(),
        })
    }

    /// Changes a setting of this connection.
    pub fn configure(&self, setting: Setting) -> Result<(), ClientError> {
        self.ack(&Request::Configure(setting))
    }

    /// Asks the host for its state.
    pub fn status(&self) -> Result<Status, ClientError> {
        match self.call(&Request::Status)? {
            Reply::Status(status) => {
                self.shared.state().engine = Some(status.state);
                Ok(status)
            }
            _ => Err(self.protocol_error("unexpected reply to a status request")),
        }
    }

    /// Takes back the last commit made on this connection: what it taught
    /// is unlearned and the left context is as before it. Call it when the
    /// user deletes what they have just committed.
    ///
    /// This and the calls below need protocol 2; an older host refuses them
    /// with [`ErrorCode::Unsupported`]
    /// and the connection stays usable.
    pub fn undo_commit(&self) -> Result<(), ClientError> {
        self.ack(&Request::UndoCommit)
    }

    /// The current reading as phrases (文節), the first ones as `fixed`
    /// says. With `fixed` empty: the best conversion, in phrases. To resize
    /// a phrase, pass the phrases before it as they are shown and then the
    /// phrase with its new length and no text.
    pub fn phrases(&self, fixed: &[FixedPhrase]) -> Result<PhraseList, ClientError> {
        let request = Request::Phrases {
            fixed: fixed.to_vec(),
        };
        match self.call(&request)? {
            Reply::Phrases(list) => Ok(list),
            _ => Err(self.protocol_error("unexpected reply to a phrases request")),
        }
    }

    /// Makes text that is already in the document the composition again
    /// (再変換): `text` is a stretch of one line, `start..end` the
    /// selection in characters of it, or the caret if empty, where the host
    /// chooses the phrase. What was being composed is dropped. The reply
    /// says which characters were taken and how they read, in phrases;
    /// [`Self::commit`] of a text for it learns only what the user changed.
    /// Needs protocol 4.
    pub fn reconvert(&self, text: &str, start: u16, end: u16) -> Result<Reconversion, ClientError> {
        let request = Request::Reconvert {
            text: text.to_string(),
            start,
            end,
        };
        match self.call(&request)? {
            Reply::Reconversion(reconversion) => Ok(reconversion),
            _ => Err(self.protocol_error("unexpected reply to a reconvert request")),
        }
    }

    /// Up to `count` ways to write the last phrase of `fixed`, given the
    /// phrases before it.
    pub fn phrase_candidates(
        &self,
        fixed: &[FixedPhrase],
        count: u8,
    ) -> Result<TextList, ClientError> {
        let request = Request::PhraseCandidates {
            fixed: fixed.to_vec(),
            count,
        };
        match self.call(&request)? {
            Reply::Texts(list) => Ok(list),
            _ => Err(self.protocol_error("unexpected reply to a phrase candidates request")),
        }
    }

    /// One page of the ways to write the last phrase of `fixed`, from the
    /// `start`th on (protocol 8; see [`Request::PhrasePage`]). The page
    /// starts at `start`, or at 0 if the host began a new list, and has at
    /// most `count` texts; any other reply ends the connection.
    pub fn phrase_page(
        &self,
        fixed: &[FixedPhrase],
        start: u16,
        count: u8,
    ) -> Result<TextPage, ClientError> {
        let request = Request::PhrasePage {
            fixed: fixed.to_vec(),
            start,
            count,
        };
        match self.call(&request)? {
            Reply::TextPage(page)
                if (page.start == start || page.start == 0)
                    && page.texts.len() <= usize::from(count) =>
            {
                Ok(page)
            }
            _ => Err(self.protocol_error("unexpected reply to a phrase page request")),
        }
    }

    /// What the host keeps for the user, and whether this connection is in
    /// secure input.
    pub fn user_data(&self) -> Result<UserDataStatus, ClientError> {
        match self.call(&Request::UserData)? {
            Reply::UserData(status) => Ok(status),
            _ => Err(self.protocol_error("unexpected reply to a user data request")),
        }
    }

    /// What the host's neural lane is doing (protocol 3).
    pub fn neural_status(&self) -> Result<NeuralStatus, ClientError> {
        match self.call(&Request::NeuralStatus)? {
            Reply::NeuralStatus(status) => Ok(status),
            _ => Err(self.protocol_error("unexpected reply to a neural status request")),
        }
    }

    /// A setting of the user's (protocol 5; [`crate::settings`] lists
    /// them).
    pub fn setting(&self, name: &str) -> Result<SettingValue, ClientError> {
        let request = Request::GetSetting {
            name: name.to_string(),
        };
        match self.call(&request)? {
            Reply::Setting(setting) => Ok(setting),
            _ => Err(self.protocol_error("unexpected reply to a setting request")),
        }
    }

    /// Changes a setting of the user's, for every connection of the host
    /// (protocol 5). An empty value goes back to the default.
    pub fn set_setting(&self, name: &str, value: &str) -> Result<(), ClientError> {
        self.ack(&Request::SetSetting {
            name: name.to_string(),
            value: value.to_string(),
        })
    }

    /// Tells the host whether this connection is in a place whose text must
    /// not be kept (password fields and, on Windows, private windows). While
    /// it is, nothing committed here is learned from or kept.
    pub fn set_secure_input(&self, on: bool) -> Result<(), ClientError> {
        self.configure(Setting::SecureInput(on))
    }

    /// Switches learning on or off for the whole host.
    pub fn set_learning(&self, on: bool) -> Result<(), ClientError> {
        self.ack(&Request::SetLearning { on })
    }

    /// Makes the host forget everything it has learned.
    pub fn clear_learning(&self) -> Result<(), ClientError> {
        self.ack(&Request::ClearLearning)
    }

    /// Adds an entry to the user dictionary. Returns false if it was there
    /// already.
    pub fn add_entry(&self, entry: &UserEntry) -> Result<bool, ClientError> {
        Ok(self.count(&Request::AddEntry(entry.clone()))? > 0)
    }

    /// Removes every user-dictionary entry with this reading and word.
    /// Returns how many there were.
    pub fn remove_entry(&self, reading: &str, word: &str) -> Result<u32, ClientError> {
        self.count(&Request::RemoveEntry {
            reading: reading.to_string(),
            word: word.to_string(),
        })
    }

    /// Protocol 6. How many suggestions this connection can show with each
    /// composition: 0 (the default) for none.
    pub fn set_suggestions(&self, count: u8) -> Result<(), ClientError> {
        self.configure(Setting::Suggestions(count))
    }

    /// Protocol 6. The size of the input history. The suggestion settings
    /// are read and changed as any of the user's ([`Client::setting`]).
    pub fn suggestion_status(&self) -> Result<SuggestionStatus, ClientError> {
        match self.call(&Request::SuggestionStatus)? {
            Reply::Suggestions(status) => Ok(status),
            _ => Err(self.protocol_error("unexpected reply to a suggestion status request")),
        }
    }

    /// Protocol 6. Takes `text` for `reading` off the suggestions: out of
    /// the input history, and out of what the dictionaries suggest. Returns
    /// 1, or 0 if nothing suggests it.
    pub fn forget_suggestion(&self, reading: &str, text: &str) -> Result<u32, ClientError> {
        self.count(&Request::ForgetSuggestion {
            reading: reading.to_string(),
            text: text.to_string(),
        })
    }

    /// Protocol 6. Forgets the whole input history.
    pub fn clear_history(&self) -> Result<(), ClientError> {
        self.ack(&Request::ClearHistory)
    }

    /// One frame's worth of the user dictionary, from entry `start` on.
    pub fn list_entries(&self, start: u32) -> Result<EntryList, ClientError> {
        match self.call(&Request::ListEntries { start })? {
            Reply::Entries(list) => Ok(list),
            _ => Err(self.protocol_error("unexpected reply to a list request")),
        }
    }

    /// The whole user dictionary, fetched frame by frame.
    pub fn entries(&self) -> Result<Vec<UserEntry>, ClientError> {
        let mut entries = Vec::new();
        loop {
            let list = self.list_entries(entries.len() as u32)?;
            if list.entries.is_empty() {
                return Ok(entries);
            }
            entries.extend(list.entries);
        }
    }

    /// Protocol 9. One page of what was learned, of one kind: the pairs
    /// whose reading or spelling contains `search`, most recently used
    /// first, from the `start`th, at most `count` (fewer if they would not
    /// fit in a frame; 0 for the total alone).
    pub fn list_lessons(
        &self,
        kind: LessonKind,
        search: &str,
        start: u32,
        count: u16,
    ) -> Result<LessonPage, ClientError> {
        let request = Request::ListLessons {
            kind,
            search: search.to_string(),
            start,
            count,
        };
        match self.call(&request)? {
            Reply::Lessons(page) => Ok(page),
            _ => Err(self.protocol_error("unexpected reply to a list request")),
        }
    }

    /// Protocol 9. Every pair of one kind that matches `search`, fetched
    /// page by page, in the list's order. If what was learned changes while
    /// the pages are fetched (the user commits in another application), the
    /// list is fetched again, so that it is one list and not two halves.
    pub fn lessons(
        &self,
        kind: LessonKind,
        search: &str,
    ) -> Result<Vec<ListedLesson>, ClientError> {
        all_pages(|start| {
            let page = self.list_lessons(kind, search, start, MAX_PAGE_ITEMS as u16)?;
            Ok((page.generation, page.total, page.lessons))
        })
    }

    /// Protocol 9. Forgets what was learned about writing `reading` as
    /// `surface`. Returns 1, or 0 if nothing was learned about the pair.
    pub fn forget_lesson(&self, reading: &str, surface: &str) -> Result<u32, ClientError> {
        self.count(&Request::ForgetLesson {
            reading: reading.to_string(),
            surface: surface.to_string(),
        })
    }

    /// Protocol 9. One page of the input history, as
    /// [`Client::list_lessons`] is of what was learned. A pair is forgotten
    /// with [`Client::forget_suggestion`].
    pub fn list_history(
        &self,
        search: &str,
        start: u32,
        count: u16,
    ) -> Result<HistoryPage, ClientError> {
        let request = Request::ListHistory {
            search: search.to_string(),
            start,
            count,
        };
        match self.call(&request)? {
            Reply::History(page) => Ok(page),
            _ => Err(self.protocol_error("unexpected reply to a list request")),
        }
    }

    /// Protocol 9. Every pair of the input history that matches `search`,
    /// as [`Client::lessons`] fetches what was learned.
    pub fn history_entries(&self, search: &str) -> Result<Vec<HistoryEntry>, ClientError> {
        all_pages(|start| {
            let page = self.list_history(search, start, MAX_PAGE_ITEMS as u16)?;
            Ok((page.generation, page.total, page.entries))
        })
    }

    /// The newest pushed update for the composition as the frontend last saw
    /// it, if one arrived. Updates for earlier revisions have already been
    /// discarded.
    pub fn take_update(&self) -> Option<Update> {
        let mut state = self.shared.state();
        match &state.update {
            Some(update) if Some(update.revision) == state.revision => state.update.take(),
            _ => {
                state.update = None;
                None
            }
        }
    }

    /// The newest pushed display for the composition as the frontend last
    /// saw it, if one arrived (protocol 7).
    pub fn take_display(&self) -> Option<Display> {
        let mut state = self.shared.state();
        match &state.display {
            Some(display) if Some(display.revision) == state.revision => state.display.take(),
            _ => {
                state.display = None;
                None
            }
        }
    }

    /// What a live composition that starts now gets: the user's settings
    /// as the host reads them, and the time constants after adapting
    /// (protocol 7). The settings are changed with [`Self::set_setting`].
    pub fn live_status(&self) -> Result<LiveStatus, ClientError> {
        match self.call(&Request::LiveStatus)? {
            Reply::LiveStatus(status) => Ok(status),
            _ => Err(self.protocol_error("unexpected reply to a live status request")),
        }
    }

    /// Changes the composition at the caret (protocol 7).
    pub fn edit(&self, edit: Edit) -> Result<Display, ClientError> {
        self.display(&Request::Edit(edit))
    }

    /// Tells the host how the user decided the start of the composition is
    /// written (protocol 7).
    pub fn decide(&self, fixed: &[FixedPhrase]) -> Result<Display, ClientError> {
        self.display(&Request::Decide {
            fixed: fixed.to_vec(),
        })
    }

    /// Tells the host whether the candidate list of a live conversion is
    /// open (protocol 7).
    pub fn converting(&self, on: bool) -> Result<Display, ClientError> {
        self.display(&Request::Converting { on })
    }

    fn display(&self, request: &Request) -> Result<Display, ClientError> {
        match self.call(request)? {
            Reply::Display(display) => Ok(display),
            _ => Err(self.protocol_error("unexpected reply to an edit")),
        }
    }

    /// Number of pushed updates discarded because the composition had moved
    /// on by the time they arrived.
    pub fn stale_updates(&self) -> u64 {
        self.shared.state().stale_updates
    }

    /// Closes the connection. Calls in flight fail with
    /// [`ClientError::Disconnected`].
    pub fn close(&self) {
        self.shared.die(Death::Disconnected);
    }

    fn composition(&self, request: &Request) -> Result<Composition, ClientError> {
        match self.call(request)? {
            Reply::Composition(composition) => Ok(composition),
            _ => Err(self.protocol_error("unexpected reply to an input request")),
        }
    }

    fn count(&self, request: &Request) -> Result<u32, ClientError> {
        match self.call(request)? {
            Reply::Count { count } => Ok(count),
            _ => Err(self.protocol_error("unexpected reply")),
        }
    }

    fn ack(&self, request: &Request) -> Result<(), ClientError> {
        match self.call(request)? {
            Reply::Ack { .. } => Ok(()),
            _ => Err(self.protocol_error("unexpected reply")),
        }
    }

    fn protocol_error(&self, why: &'static str) -> ClientError {
        self.shared.die(Death::Protocol(why));
        ClientError::Protocol(why)
    }

    fn call(&self, request: &Request) -> Result<Reply, ClientError> {
        self.call_with_timeout(request, self.call_timeout)
    }

    fn call_with_timeout(
        &self,
        request: &Request,
        timeout: Duration,
    ) -> Result<Reply, ClientError> {
        let deadline = Instant::now() + timeout;
        let mut calls = self
            .calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let seq = calls.next_seq;
        calls.next_seq = match seq.wrapping_add(1) {
            PUSH_SEQ => 1,
            next => next,
        };
        calls.frame.clear();
        encode_request(seq, request, &mut calls.frame).map_err(ClientError::InvalidRequest)?;
        // The deadline covers waiting for another thread's call as well. If
        // that used it up, nothing has been sent and the connection is
        // still good.
        let to_send = deadline.saturating_duration_since(Instant::now());
        if to_send.is_zero() {
            return Err(ClientError::TimedOut);
        }

        let previous_revision = {
            let mut state = self.shared.state();
            if let Some(death) = state.dead {
                return Err(death.error());
            }
            state.waiting = Some(seq);
            state.reply = None;
            let previous = state.revision;
            if request.changes_reading() {
                // From here until the reply, no pushed update can be for the
                // composition the frontend is about to display.
                state.revision = None;
                state.update = None;
                state.display = None;
            }
            previous
        };

        if let Err(e) = self.shared.connection.write_all(&calls.frame, to_send) {
            let death = if e.kind() == std::io::ErrorKind::TimedOut {
                Death::TimedOut
            } else {
                Death::Disconnected
            };
            self.shared.die(death);
            return Err(match death {
                Death::TimedOut => ClientError::TimedOut,
                _ => ClientError::Disconnected,
            });
        }

        let mut state = self.shared.state();
        let reply = loop {
            if let Some(reply) = state.reply.take() {
                break reply;
            }
            if let Some(death) = state.dead {
                return Err(death.error());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                drop(state);
                self.shared.die(Death::TimedOut);
                return Err(ClientError::TimedOut);
            }
            state = self
                .shared
                .wake
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        };
        match reply {
            Reply::Error(code) => {
                if state.revision.is_none() {
                    // A refused request leaves the composition as it was.
                    state.revision = previous_revision;
                }
                drop(state);
                if code.is_fatal() {
                    // The host is about to close the connection; do not let
                    // another call race with that.
                    self.shared.die(Death::Disconnected);
                }
                Err(ClientError::Host(code))
            }
            reply => Ok(reply),
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shared.die(Death::Disconnected);
        if let Some(reader) = self.reader.take() {
            // The reader ends as soon as the connection is shut down. If the
            // client is dropped from one of its own callbacks, which run on
            // the reader thread, joining would wait for itself.
            if thread::current().id() != self.reader_thread {
                let _ = reader.join();
            }
        }
    }
}

/// Body of the reader thread: decodes everything the host sends.
fn read_loop(shared: &Shared) {
    let mut frames = FrameBuffer::new();
    let mut chunk = vec![0u8; 16 * 1024];
    let death = 'outer: loop {
        match shared.connection.read(&mut chunk, None) {
            Ok(0) | Err(_) => break Death::Disconnected,
            Ok(n) => frames.extend(&chunk[..n]),
        }
        loop {
            let body = match frames.next_frame() {
                Ok(Some(body)) => body,
                Ok(None) => break,
                Err(_) => break 'outer Death::Protocol("the host sent a malformed frame"),
            };
            let Ok((seq, reply)) = decode_reply(body) else {
                break 'outer Death::Protocol("the host sent a message that does not decode");
            };
            if let Err(why) = deliver(shared, seq, reply) {
                break 'outer Death::Protocol(why);
            }
        }
    };
    shared.die(death);
}

fn deliver(shared: &Shared, seq: u32, reply: Reply) -> Result<(), &'static str> {
    if seq == PUSH_SEQ {
        let fresh = {
            let mut state = shared.state();
            match reply {
                Reply::Update(update) if Some(update.revision) == state.revision => {
                    state.update = Some(update);
                    true
                }
                Reply::Display(display) if Some(display.revision) == state.revision => {
                    state.display = Some(display);
                    true
                }
                Reply::Update(_) | Reply::Display(_) => {
                    state.stale_updates += 1;
                    false
                }
                _ => return Err("the host pushed something that is not an update"),
            }
        };
        if fresh && let Some(callback) = &shared.on_update {
            callback();
        }
        return Ok(());
    }

    let mut state = shared.state();
    if state.waiting != Some(seq) {
        return Err("the host answered a request that was not asked");
    }
    state.waiting = None;
    match &reply {
        Reply::Composition(composition) => state.revision = Some(composition.revision),
        Reply::Candidates(list) => state.revision = Some(list.revision),
        Reply::Ack { revision } => state.revision = Some(*revision),
        Reply::Update(_) => return Err("the host sent an update as a reply"),
        Reply::Phrases(list) => state.revision = Some(list.revision),
        Reply::Texts(list) => state.revision = Some(list.revision),
        Reply::TextPage(page) => state.revision = Some(page.revision),
        Reply::Display(display) => state.revision = Some(display.revision),
        Reply::Reconversion(reconversion) => state.revision = Some(reconversion.revision),
        Reply::HelloAck { .. }
        | Reply::LiveStatus(_)
        | Reply::Status(_)
        | Reply::Count { .. }
        | Reply::Entries(_)
        | Reply::UserData(_)
        | Reply::NeuralStatus(_)
        | Reply::Setting(_)
        | Reply::Suggestions(_)
        | Reply::Lessons(_)
        | Reply::History(_)
        | Reply::Error(_) => {}
    }
    state.reply = Some(reply);
    drop(state);
    shared.wake.notify_all();
    Ok(())
}

// ---------------------------------------------------------------------------
// Supervisor
// ---------------------------------------------------------------------------

/// Settings of a [`Supervisor`].
#[derive(Debug, Clone)]
pub struct SupervisorOptions {
    /// Where the host listens.
    pub endpoint: Endpoint,
    /// Options for each connection.
    pub client: ClientOptions,
    /// The host program to start when none is running. `None` means never
    /// start one (something else, such as a login item, is responsible).
    ///
    /// The path must not be writable by anyone less privileged than this
    /// process: whatever is there will run as this user.
    pub host_program: Option<PathBuf>,
    /// Arguments for the host program besides the endpoint (for example
    /// `--dict <file>`).
    pub host_args: Vec<OsString>,
    /// Settings applied to every new connection, in order. A setting that
    /// is newer than the host's protocol is left out, and so is one the host
    /// refuses to this connection with [`ErrorCode::NotPermitted`].
    pub settings: Vec<Setting>,
    /// Shortest pause between attempts to connect.
    pub retry_min: Duration,
    /// Longest pause between attempts to connect.
    pub retry_max: Duration,
}

impl SupervisorOptions {
    /// Options for `endpoint` that only connect, never start a host.
    pub fn new(endpoint: Endpoint) -> Self {
        SupervisorOptions {
            endpoint,
            client: ClientOptions::default(),
            host_program: None,
            host_args: Vec::new(),
            settings: Vec::new(),
            retry_min: Duration::from_millis(50),
            retry_max: Duration::from_secs(5),
        }
    }
}

/// What a [`Supervisor`] currently has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
    /// No connection yet, or reconnecting after a failure.
    Connecting,
    /// Connected to a host.
    Connected,
    /// The endpoint cannot be used at all (it failed the trust checks, or
    /// this process is not allowed to use a host). Retried only slowly.
    Blocked,
}

#[derive(Debug)]
struct Link {
    client: Option<Arc<Client>>,
    state: LinkState,
    /// Incremented for every new connection.
    generation: u64,
    stop: bool,
    /// Set by a failed call or the disconnect callback to wake the thread.
    kick: bool,
    last_error: Option<&'static str>,
}

struct SupervisorShared {
    link: Mutex<Link>,
    wake: Condvar,
}

impl SupervisorShared {
    /// Waits for `wait`, or less if the supervisor is told to stop, in
    /// which case it returns false.
    fn pause(&self, wait: Duration) -> bool {
        let mut link = self.link();
        let deadline = Instant::now() + wait;
        loop {
            if link.stop {
                return false;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return true;
            }
            link = self
                .wake
                .wait_timeout(link, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }

    fn link(&self) -> MutexGuard<'_, Link> {
        self.link
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn kick(&self) {
        self.link().kick = true;
        self.wake.notify_all();
    }
}

/// Keeps a frontend connected to the host without ever making it wait.
///
/// The supervisor connects on a background thread. While there is no usable
/// connection, [`Supervisor::with`] fails immediately with
/// [`ClientError::Disconnected`]; the frontend then inserts what was typed
/// unconverted. When a connection fails it is dropped and replaced, and if
/// [`SupervisorOptions::host_program`] is set and no host is running, one is
/// started (with a growing pause between attempts if it keeps dying).
///
/// A new connection is a new composition context: the host kept nothing from
/// the old one. [`Supervisor::generation`] changes whenever that happens, so
/// a frontend can discard its own composition state to match.
pub struct Supervisor {
    shared: Arc<SupervisorShared>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for Supervisor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Supervisor")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

impl Supervisor {
    /// Starts connecting in the background and returns at once.
    pub fn start(options: SupervisorOptions) -> std::io::Result<Supervisor> {
        let shared = Arc::new(SupervisorShared {
            link: Mutex::new(Link {
                client: None,
                state: LinkState::Connecting,
                generation: 0,
                stop: false,
                kick: false,
                last_error: None,
            }),
            wake: Condvar::new(),
        });
        let thread = {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("tsubame-ipc-supervisor".to_string())
                .spawn(move || supervise(&shared, options))?
        };
        Ok(Supervisor {
            shared,
            thread: Some(thread),
        })
    }

    /// Runs `call` on the current connection.
    ///
    /// Fails immediately with [`ClientError::Disconnected`] if there is none.
    /// If `call` fails in a way that ends the connection, the connection is
    /// dropped and a new one is set up in the background.
    pub fn with<R>(
        &self,
        call: impl FnOnce(&Client) -> Result<R, ClientError>,
    ) -> Result<R, ClientError> {
        let client = self.shared.link().client.clone();
        let Some(client) = client else {
            return Err(ClientError::Disconnected);
        };
        let result = call(&client);
        if matches!(&result, Err(e) if e.is_fatal()) || !client.is_connected() {
            let mut link = self.shared.link();
            if link
                .client
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &client))
            {
                link.client = None;
                link.state = LinkState::Connecting;
            }
            link.kick = true;
            drop(link);
            self.shared.wake.notify_all();
        }
        result
    }

    /// What the supervisor currently has.
    pub fn state(&self) -> LinkState {
        let link = self.shared.link();
        match &link.client {
            Some(client) if !client.is_connected() => LinkState::Connecting,
            _ => link.state,
        }
    }

    /// A number that changes every time a new connection replaces an old one.
    pub fn generation(&self) -> u64 {
        self.shared.link().generation
    }

    /// Why the last attempt to connect failed, if it did. A fixed
    /// description; never contains user data.
    pub fn last_error(&self) -> Option<&'static str> {
        self.shared.link().last_error
    }

    /// Waits until a connection exists, up to `timeout`. For start-up code
    /// and tests; the keystroke path should not wait.
    pub fn wait_connected(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut link = self.shared.link();
        loop {
            if link.client.as_ref().is_some_and(|c| c.is_connected()) {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            link = self
                .shared
                .wake
                .wait_timeout(link, remaining.min(Duration::from_millis(20)))
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        let client = {
            let mut link = self.shared.link();
            link.stop = true;
            link.client.take()
        };
        self.shared.wake.notify_all();
        drop(client);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// How long a connection must have lasted for the host that served it to
/// count as healthy again.
pub(crate) const HEALTHY_AFTER: Duration = Duration::from_secs(30);
/// Longest pause between two attempts to start the host.
pub(crate) const SPAWN_PAUSE_MAX: Duration = Duration::from_secs(60);
/// How long a host that was just started is given to begin listening.
pub(crate) const SPAWN_GRACE: Duration = Duration::from_secs(3);

/// A fixed description of why connecting failed; never contains user data.
pub(crate) fn describe(error: &ClientError) -> &'static str {
    match error {
        ClientError::Connect(TransportError::NotRunning) => "no engine host is running",
        ClientError::Connect(TransportError::Untrusted(why)) => why,
        ClientError::Connect(TransportError::Forbidden(why)) => why,
        ClientError::Connect(TransportError::TimedOut) => "the engine host is busy",
        ClientError::Connect(_) => "connecting to the engine host failed",
        ClientError::TimedOut => "the engine host did not answer the handshake",
        ClientError::Disconnected => "the engine host closed the connection",
        ClientError::Host(ErrorCode::VersionUnsupported) => {
            "the engine host speaks an incompatible protocol version"
        }
        ClientError::Host(_) => "the engine host refused the connection",
        ClientError::Protocol(why) => why,
        ClientError::InvalidRequest(_) => "a configured setting is not valid",
    }
}

fn supervise(shared: &Arc<SupervisorShared>, options: SupervisorOptions) {
    let mut children: Vec<SpawnedHost> = Vec::new();
    let mut pause = options.retry_min;
    let mut spawn_pause = Duration::ZERO;
    let mut last_spawn: Option<Instant> = None;
    let mut connected_at: Option<Instant> = None;

    loop {
        // Wait while the current connection is alive.
        {
            let mut link = shared.link();
            loop {
                if link.stop {
                    return;
                }
                link.kick = false;
                match &link.client {
                    Some(client) if client.is_connected() => {}
                    _ => break,
                }
                // Reap hosts that exited (one that found another already
                // running, for instance) while the link is healthy too.
                children.retain_mut(|child| !child.has_exited());
                link = shared
                    .wake
                    .wait_timeout(link, Duration::from_secs(1))
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0;
            }
            let dead = link.client.take();
            if link.state == LinkState::Connected {
                link.state = LinkState::Connecting;
            }
            drop(link);
            // Dropped outside the lock: dropping a client joins its reader
            // thread, which may be waiting for this lock in a callback.
            drop(dead);
        }
        match connected_at.take() {
            Some(at) if at.elapsed() >= HEALTHY_AFTER => {
                spawn_pause = Duration::ZERO;
                pause = options.retry_min;
            }
            // A connection that did not last: a host that greets and then
            // drops its frontends must not be reconnected to in a tight
            // loop. Wait, and longer each time.
            Some(_) => {
                if !shared.pause(pause) {
                    return;
                }
                pause = (pause * 2).min(options.retry_max);
            }
            None => {}
        }
        children.retain_mut(|child| !child.has_exited());

        let mut client_options = options.client.clone();
        let user_callback = client_options.on_disconnect.take();
        let kicker = Arc::downgrade(shared);
        client_options.on_disconnect = Some(Arc::new(move || {
            if let Some(shared) = kicker.upgrade() {
                shared.kick();
            }
            if let Some(callback) = &user_callback {
                callback();
            }
        }));

        let attempt = Client::connect(&options.endpoint, client_options).and_then(|client| {
            for setting in &options.settings {
                // A host older than the setting goes without it, and so does a
                // connection the host does not permit it (a sandboxed one).
                let request = Request::Configure(setting.clone());
                if request.min_version() <= client.protocol_version() {
                    match client.configure(setting.clone()) {
                        Err(ClientError::Host(ErrorCode::NotPermitted)) => {}
                        result => result?,
                    }
                }
            }
            Ok(client)
        });
        let mut wait = pause;
        match attempt {
            Ok(client) => {
                let mut link = shared.link();
                if link.stop {
                    return;
                }
                link.client = Some(Arc::new(client));
                link.state = LinkState::Connected;
                link.generation += 1;
                link.last_error = None;
                drop(link);
                shared.wake.notify_all();
                connected_at = Some(Instant::now());
                continue;
            }
            Err(error) => {
                let blocked = matches!(
                    &error,
                    ClientError::Connect(
                        TransportError::Untrusted(_) | TransportError::Forbidden(_)
                    )
                );
                {
                    let mut link = shared.link();
                    link.last_error = Some(describe(&error));
                    link.state = if blocked {
                        LinkState::Blocked
                    } else {
                        LinkState::Connecting
                    };
                }
                if blocked {
                    // Somebody else's endpoint, or a process that must not
                    // use a host: never start one, and look again rarely.
                    wait = options.retry_max;
                } else if matches!(&error, ClientError::Connect(TransportError::NotRunning))
                    && let Some(program) = &options.host_program
                {
                    let starting = last_spawn.is_some_and(|at| at.elapsed() < SPAWN_GRACE);
                    let allowed = last_spawn.is_none_or(|at| at.elapsed() >= spawn_pause);
                    if !starting && allowed {
                        if let Ok(child) = spawn_host(program, &options) {
                            children.push(child);
                        }
                        last_spawn = Some(Instant::now());
                        spawn_pause =
                            (spawn_pause * 2).clamp(Duration::from_secs(1), SPAWN_PAUSE_MAX);
                    }
                    if last_spawn.is_some_and(|at| at.elapsed() < SPAWN_GRACE) {
                        // A host that is starting is polled quickly so that
                        // the frontend is connected as soon as it listens.
                        wait = options.retry_min;
                    } else {
                        // It did not come up (a wrong path, a host that
                        // exits at once): look less and less often.
                        pause = (pause * 2).min(options.retry_max);
                    }
                } else {
                    pause = (pause * 2).min(options.retry_max);
                }
            }
        }

        if !shared.pause(wait) {
            return;
        }
    }
}

/// Starts the host program detached from this process's terminal and
/// standard streams.
fn spawn_host(program: &Path, options: &SupervisorOptions) -> std::io::Result<SpawnedHost> {
    let mut args = options.endpoint.host_args();
    args.extend(options.host_args.iter().cloned());
    transport::spawn_host(program, &args)
}
