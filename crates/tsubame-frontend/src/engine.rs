//! The engine as the state machine sees it, and the implementation that
//! talks to the engine host.
//!
//! [`Engine`] is the handful of requests of the IPC protocol the state
//! machine uses. A host may speak an older version of the protocol
//! (`docs/ipc-protocol.md` says which version each message needs), and the
//! state machine does without what the host does not have.
//!
//! Every call is expected to return quickly whether or not the host is
//! there: [`HostEngine`] makes them with the thread-free client of
//! `tsubame-ipc`, whose calls have short deadlines and which never waits
//! for a host that is absent.

use std::time::{Duration, Instant};

use tsubame_ipc::client::{ClientError, LinkState};
use tsubame_ipc::inline::{InlineClient, Link, LinkOptions};
use tsubame_ipc::proto::{
    CandidateList, Chosen, Composition, Display, Edit, EngineState, ErrorCode, FixedPhrase,
    PhraseList, Reconversion, Request, Setting, SettingValue, TextPage, Update, Want,
};

/// Why the engine did not do what it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineError {
    /// There is no engine to ask right now: no host, a host that is still
    /// loading its dictionary, a connection that just failed. Whatever the
    /// host knew about the composition may be gone.
    Unavailable,
    /// The engine is there and refused this request (a limit, most likely).
    /// Its state is unchanged.
    Refused,
    /// The engine is there and does not know this request: a host that
    /// speaks an older version of the protocol, or one that does not serve
    /// it to this connection (a sandboxed process; `NotPermitted`). Its
    /// state is unchanged.
    Unsupported,
}

/// Why a request to the engine host failed, for diagnostics: a little
/// finer than the [`EngineError`] the state machine is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// There was no connection to send it on: none yet, or the pause after
    /// a host that did not answer.
    NotConnected,
    /// The host did not answer in time. The link waits before it connects
    /// again.
    TimedOut,
    /// The connection was gone or broke during the request, or the host
    /// sent something the protocol does not allow.
    Disconnected,
    /// The host answered that its engine cannot convert now (still
    /// loading, or its dictionary failed).
    NotReady,
    /// The host does not serve the request: an older protocol, or not to
    /// this connection.
    Unsupported,
    /// The host refused it, or the request broke a protocol limit and was
    /// not sent.
    Refused,
}

impl Failure {
    fn of(error: &ClientError) -> Failure {
        match error {
            ClientError::TimedOut => Failure::TimedOut,
            ClientError::Host(ErrorCode::NotReady | ErrorCode::EngineUnavailable) => {
                Failure::NotReady
            }
            ClientError::Host(ErrorCode::Unsupported | ErrorCode::NotPermitted) => {
                Failure::Unsupported
            }
            ClientError::InvalidRequest(_) => Failure::Refused,
            error if error.is_fatal() => Failure::Disconnected,
            _ => Failure::Refused,
        }
    }
}

/// The requests the state machine makes. They mirror the IPC protocol
/// (`docs/ipc-protocol.md`), where their meaning is specified.
pub trait Engine {
    /// Identifies the connection the next request would use, connecting
    /// first if there is none and it is time to try. `None` if there is no
    /// connection. The host keeps the composition per connection, so a new
    /// number means that the host knows nothing of the current composition.
    fn connection(&mut self) -> Option<u64>;

    /// Whether the engine can convert right now. May ask the host, with the
    /// usual short deadline.
    fn ready(&mut self) -> bool;

    /// Whether an engine that cannot convert right now is expected shortly:
    /// a host was just started and does not listen yet, or it listens and
    /// is still loading its dictionary. Asks nothing. While it holds, the
    /// machine keeps what is typed in the composition instead of letting
    /// it through as direct input. An engine that knows nothing of hosts
    /// starting never says so.
    fn coming(&mut self) -> bool {
        false
    }

    /// `INPUT`: appends typed keys.
    fn input(&mut self, keys: &str, want: Want) -> Result<Composition, EngineError>;

    /// `BACKSPACE`: removes the last pending key, or else the last kana.
    fn backspace(&mut self, want: Want) -> Result<Composition, EngineError>;

    /// `SET_READING`: replaces the composition with a reading in kana.
    fn set_reading(&mut self, reading: &str, want: Want) -> Result<Composition, EngineError>;

    /// `CANDIDATES`: candidates for the current reading.
    fn candidates(&mut self, want: Want, prefix: &str) -> Result<CandidateList, EngineError>;

    /// `COMMIT`: `text` was inserted into the document.
    fn commit(&mut self, text: &str) -> Result<(), EngineError>;

    /// `COMMIT_CHOSEN` (protocol 12): `text` was inserted into the
    /// document, and the user chose it (`how`) rather than accepted what
    /// was shown. An engine that cannot say so commits it plainly.
    fn commit_chosen(&mut self, text: &str, how: Chosen) -> Result<(), EngineError> {
        let _ = how;
        self.commit(text)
    }

    /// `CANCEL`: the composition was abandoned.
    fn cancel(&mut self) -> Result<(), EngineError>;

    /// `SET_LEFT_CONTEXT`: the text before the cursor.
    fn set_left_context(&mut self, text: &str) -> Result<(), EngineError>;

    /// `PHRASES` (protocol 2): the current reading in phrases, the first
    /// ones as `fixed` says.
    fn phrases(&mut self, fixed: &[FixedPhrase]) -> Result<PhraseList, EngineError>;

    /// `PHRASE_CANDIDATES` (protocol 2): ways to write the last phrase of
    /// `fixed`, best first.
    fn phrase_candidates(
        &mut self,
        fixed: &[FixedPhrase],
        count: u8,
    ) -> Result<Vec<String>, EngineError>;

    /// `PHRASE_PAGE` (protocol 8): one page of the list of the last phrase
    /// of `fixed`, from its `start`th candidate on. A page that starts at
    /// 0 when more was asked for is the first page of a new list. An
    /// engine that does not page answers [`EngineError::Unsupported`],
    /// without asking a host.
    fn phrase_page(
        &mut self,
        fixed: &[FixedPhrase],
        start: u16,
        count: u8,
    ) -> Result<TextPage, EngineError> {
        let _ = (fixed, start, count);
        Err(EngineError::Unsupported)
    }

    /// `UNDO_COMMIT` (protocol 2): takes the last commit back.
    fn undo_commit(&mut self) -> Result<(), EngineError>;

    /// `CONFIGURE` secure input (protocol 2): whether what is committed on
    /// this connection must leave no trace.
    fn set_secure(&mut self, on: bool) -> Result<(), EngineError>;

    /// `RECONVERT` (protocol 4): makes text of the document the
    /// composition, in place of whatever the host had: the characters
    /// `start..end` of `text`, a stretch of one line, or the phrase at the
    /// caret `start` if the range is empty.
    fn reconvert(&mut self, text: &str, start: u16, end: u16) -> Result<Reconversion, EngineError>;

    /// `FORGET_SUGGESTION` (protocol 6): takes a suggestion off the list,
    /// whichever source it came from. Returns 1, or 0 if there was nothing
    /// to take off (an older host knows only what the user typed before).
    /// An engine without suggestions has nothing to forget.
    fn forget_suggestion(&mut self, reading: &str, text: &str) -> Result<u32, EngineError> {
        let _ = (reading, text);
        Err(EngineError::Unsupported)
    }

    /// A pushed update for the composition as the last reply described it,
    /// if one has arrived, with the connection it arrived on (as
    /// [`Engine::connection`] numbers them). Never waits, never connects.
    fn poll_update(&mut self) -> Option<(u64, Update)>;

    /// Whether the engine serves this process as a sandboxed one (an
    /// AppContainer or low integrity,
    /// [`tsubame_ipc::transport::Endpoint::sandboxed`]): conversions as
    /// anywhere else, with the user's dictionary and what they taught, and
    /// the settings of the keys; but no live conversion, no suggestions, and
    /// no other way to read the user's data. Known without asking.
    fn sandboxed(&self) -> bool {
        false
    }

    /// `GET_SETTING` (protocol 5): one of the user's settings
    /// ([`tsubame_ipc::settings`]). An engine without settings, or without
    /// this one, answers [`EngineError::Unsupported`].
    fn setting(&mut self, name: &str) -> Result<SettingValue, EngineError> {
        let _ = name;
        Err(EngineError::Unsupported)
    }

    /// `EDIT` (protocol 7): changes the composition at the caret.
    fn edit(&mut self, edit: Edit) -> Result<Display, EngineError> {
        let _ = edit;
        Err(EngineError::Unsupported)
    }

    /// `CONVERTING` (protocol 7): the candidate list of a live composition
    /// opened or closed.
    fn converting(&mut self, on: bool) -> Result<Display, EngineError> {
        let _ = on;
        Err(EngineError::Unsupported)
    }

    /// A pushed display for the live composition as the last reply
    /// described it, with the connection it arrived on. Never waits, never
    /// connects.
    fn poll_display(&mut self) -> Option<(u64, Display)> {
        None
    }
}

/// The engine host, reached through a [`Link`].
#[derive(Debug)]
pub struct HostEngine {
    link: Link,
    /// When the host was last asked whether it is ready.
    asked: Option<Instant>,
    /// Told of every request that failed.
    on_failure: Option<fn(Failure)>,
    /// The connection the host's version was asked on, and what it said
    /// (`None`: it did not answer).
    version: Option<(u64, Option<String>)>,
}

/// Shortest time between two questions to a host that is not ready: asking
/// on every key release would be harmless but pointless.
const ASK_AGAIN_AFTER: Duration = Duration::from_millis(40);

impl HostEngine {
    /// An engine that will connect as described by `options`. Does no I/O.
    pub fn new(options: LinkOptions) -> Self {
        HostEngine {
            link: Link::new(options),
            asked: None,
            on_failure: None,
            version: None,
        }
    }

    /// Has `hook` called with every request to the host that fails, for
    /// diagnostics, from inside the call that failed.
    pub fn on_failure(&mut self, hook: fn(Failure)) {
        self.on_failure = Some(hook);
    }

    fn failed(&self, failure: Failure) {
        if let Some(hook) = self.on_failure {
            hook(failure);
        }
    }

    /// The link, for diagnostics.
    pub fn link(&self) -> &Link {
        &self.link
    }

    /// The link, for requests that are not the state machine's (a test
    /// asking what the host has learned).
    pub fn link_mut(&mut self) -> &mut Link {
        &mut self.link
    }

    /// The version of tsubame the host on the current connection is, as
    /// its `STATUS` says (every protocol version has it, for sandboxed
    /// processes too). Asked the first time this is called on a
    /// connection, and kept for it: a new host (after an update, say) is
    /// asked again. `None` while there is no connection, and on one whose
    /// host did not answer. Never connects.
    pub fn host_version(&mut self) -> Option<&str> {
        if self.link.state() != LinkState::Connected {
            return None;
        }
        let connection = self.link.generation();
        if self
            .version
            .as_ref()
            .is_none_or(|(on, _)| *on != connection)
        {
            let said = match self.link.with(Instant::now(), |client| client.status()) {
                Ok(status) => Some(status.host_version),
                Err(error) => {
                    self.failed(Failure::of(&error));
                    None
                }
            };
            self.version = Some((connection, said));
        }
        self.version.as_ref().and_then(|(_, said)| said.as_deref())
    }

    /// The setting that makes the host push better candidates for a
    /// reading it has already answered, as the state machine consumes
    /// them: the best one, with the words it is made of. Put it into
    /// [`LinkOptions::settings`].
    pub fn update_setting() -> Setting {
        Setting::LateUpdates(Want::BEST.with_segments())
    }

    /// The setting that makes the host send suggestions with each
    /// composition, as many as the state machine shows. The host sends
    /// fewer, or none, as the user's own settings say. Put it into
    /// [`LinkOptions::settings`]; a host older than suggestions is not
    /// asked.
    pub fn suggestion_setting() -> Setting {
        Setting::Suggestions(crate::machine::PAGE_SIZE as u8)
    }

    fn call<R>(
        &mut self,
        call: impl FnOnce(&mut InlineClient) -> Result<R, ClientError>,
    ) -> Result<R, EngineError> {
        // Never connect here: a request made on a fresh connection would
        // act on an empty composition. The state machine asks for the
        // connection first (`Engine::connection`) and brings a new one up
        // to date before it sends anything that builds on earlier requests.
        if self.link.state() != LinkState::Connected {
            self.failed(Failure::NotConnected);
            return Err(EngineError::Unavailable);
        }
        let result = self.link.with(Instant::now(), call);
        if let Err(error) = &result {
            self.failed(Failure::of(error));
        }
        result.map_err(|error| match error {
            ClientError::Host(ErrorCode::NotReady | ErrorCode::EngineUnavailable) => {
                EngineError::Unavailable
            }
            ClientError::Host(ErrorCode::Unsupported | ErrorCode::NotPermitted) => {
                EngineError::Unsupported
            }
            ClientError::InvalidRequest(_) => EngineError::Refused,
            error if error.is_fatal() => EngineError::Unavailable,
            _ => EngineError::Refused,
        })
    }
}

impl Engine for HostEngine {
    fn connection(&mut self) -> Option<u64> {
        match self.link.poll(Instant::now()) {
            LinkState::Connected => Some(self.link.generation()),
            _ => None,
        }
    }

    fn ready(&mut self) -> bool {
        let now = Instant::now();
        if self.link.poll(now) != LinkState::Connected {
            return false;
        }
        match self.link.engine_state() {
            Some(EngineState::Ready) => true,
            // A dictionary that failed verification stays failed until the
            // host is restarted, which shows as a new connection.
            Some(EngineState::Failed) => false,
            _ => {
                if self
                    .asked
                    .is_some_and(|at| now.saturating_duration_since(at) < ASK_AGAIN_AFTER)
                {
                    return false;
                }
                self.asked = Some(now);
                match self.link.with(now, |client| client.status()) {
                    Ok(status) => status.state == EngineState::Ready,
                    Err(error) => {
                        self.failed(Failure::of(&error));
                        false
                    }
                }
            }
        }
    }

    fn coming(&mut self) -> bool {
        self.link.host_starting(Instant::now())
            || self.link.engine_state() == Some(EngineState::Warming)
    }

    fn input(&mut self, keys: &str, want: Want) -> Result<Composition, EngineError> {
        self.call(|client| client.input(keys, want))
    }

    fn backspace(&mut self, want: Want) -> Result<Composition, EngineError> {
        self.call(|client| client.backspace(want))
    }

    fn set_reading(&mut self, reading: &str, want: Want) -> Result<Composition, EngineError> {
        self.call(|client| client.set_reading(reading, want))
    }

    fn candidates(&mut self, want: Want, prefix: &str) -> Result<CandidateList, EngineError> {
        self.call(|client| client.candidates(want, prefix))
    }

    fn commit(&mut self, text: &str) -> Result<(), EngineError> {
        self.call(|client| client.commit(text))
    }

    fn commit_chosen(&mut self, text: &str, how: Chosen) -> Result<(), EngineError> {
        // A host before protocol 12 is sent a plain commit.
        self.call(|client| client.commit_chosen(text, how))
    }

    fn cancel(&mut self) -> Result<(), EngineError> {
        self.call(|client| client.cancel())
    }

    fn set_left_context(&mut self, text: &str) -> Result<(), EngineError> {
        self.call(|client| client.set_left_context(text))
    }

    fn phrases(&mut self, fixed: &[FixedPhrase]) -> Result<PhraseList, EngineError> {
        self.call(|client| client.phrases(fixed))
    }

    fn phrase_candidates(
        &mut self,
        fixed: &[FixedPhrase],
        count: u8,
    ) -> Result<Vec<String>, EngineError> {
        self.call(|client| client.phrase_candidates(fixed, count))
            .map(|list| list.texts)
    }

    fn phrase_page(
        &mut self,
        fixed: &[FixedPhrase],
        start: u16,
        count: u8,
    ) -> Result<TextPage, EngineError> {
        let request = Request::PhrasePage {
            fixed: Vec::new(),
            start,
            count,
        };
        // A host of an older protocol is not asked: it would only refuse.
        if self
            .link
            .client()
            .is_some_and(|client| client.protocol_version() < request.min_version())
        {
            return Err(EngineError::Unsupported);
        }
        self.call(|client| client.phrase_page(fixed, start, count))
    }

    fn undo_commit(&mut self) -> Result<(), EngineError> {
        self.call(|client| client.undo_commit())
    }

    fn set_secure(&mut self, on: bool) -> Result<(), EngineError> {
        self.call(|client| client.set_secure_input(on))
    }

    fn reconvert(&mut self, text: &str, start: u16, end: u16) -> Result<Reconversion, EngineError> {
        self.call(|client| client.reconvert(text, start, end))
    }

    fn forget_suggestion(&mut self, reading: &str, text: &str) -> Result<u32, EngineError> {
        self.call(|client| client.forget_suggestion(reading, text))
    }

    fn poll_update(&mut self) -> Option<(u64, Update)> {
        let connection = self.link.generation();
        let update = self.link.client()?.poll_update()?;
        Some((connection, update))
    }

    fn sandboxed(&self) -> bool {
        self.link.endpoint().is_sandboxed()
    }

    fn setting(&mut self, name: &str) -> Result<SettingValue, EngineError> {
        self.call(|client| client.setting(name))
    }

    fn edit(&mut self, edit: Edit) -> Result<Display, EngineError> {
        self.call(|client| client.edit(edit))
    }

    fn converting(&mut self, on: bool) -> Result<Display, EngineError> {
        self.call(|client| client.converting(on))
    }

    fn poll_display(&mut self) -> Option<(u64, Display)> {
        let connection = self.link.generation();
        let display = self.link.client()?.poll_display()?;
        Some((connection, display))
    }
}
