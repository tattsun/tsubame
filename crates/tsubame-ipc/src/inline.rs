//! The frontend's side of the protocol without any threads.
//!
//! [`crate::client`] keeps a thread reading from the host and another one
//! reconnecting. That is the right shape for a frontend that owns its
//! process. It is the wrong one for a frontend that is a library inside
//! somebody else's process, which is what a Windows text service is: a DLL
//! loaded into every application the user types in. A thread there
//!
//! * outlives nothing safely: the library can be unloaded while the thread
//!   still runs its code, and joining it from the unload notification
//!   deadlocks on the loader lock;
//! * is killed without warning when the process exits, whatever lock it
//!   holds at that moment;
//! * is a surprise to its host: sandboxed processes restrict what threads
//!   may do, and some applications count or inspect their own threads.
//!
//! So this module does everything on the thread that calls it:
//!
//! * [`InlineClient`] is one connection. A call writes the request and reads
//!   on the calling thread until the reply arrives or the deadline passes.
//!   A host that has died is noticed by the call that finds the connection
//!   broken, at once, not at the deadline. Pushed [`Update`]s are picked up
//!   while a call waits for its reply, and otherwise only when the frontend
//!   asks with [`InlineClient::poll_update`], which never waits (from a
//!   timer of the application's message loop, for example).
//! * [`Link`] owns an `InlineClient` and replaces it when it fails. It has
//!   no clock of its own and never sleeps: the caller passes the current
//!   time into [`Link::poll`] and [`Link::with`], and a pause before the
//!   next attempt is simply "not before that instant". Starting the host is
//!   left to a callback, so that the frontend decides where that work runs.
//!
//! The protocol rules are the ones [`crate::client::Client`] follows: one
//! request at a time, a deadline on every call, the connection given up
//! when a deadline passes or the host breaks the protocol, and pushed
//! updates kept only while they are for the revision the frontend last saw.
//!
//! # What a call can cost
//!
//! Everything here runs on a thread that belongs to an application,
//! typically the one that paints its windows, so the defaults are short:
//! [`InlineOptions::default`] allows a call 150 ms and connecting 100 ms.
//! A healthy host answers in well under a millisecond. A host that hangs
//! costs one deadline; after that the connection is gone, calls fail
//! immediately, and [`Link`] stays away from that host for a second, then
//! two, doubling up to a minute, and gives each new connection to it only a
//! fraction of the usual deadline until a call has been answered again
//! ([`LinkOptions::probation_timeout`]). A host that is absent, or dies, is
//! another matter and is looked for much sooner: see [`Link`].

use std::fmt;
use std::time::{Duration, Instant};

use crate::client::{
    ClientError, Death, HEALTHY_AFTER, LinkState, SPAWN_GRACE, SPAWN_PAUSE_MAX, describe,
};
use crate::proto::codec::{decode_reply, encode_request};
use crate::proto::frame::FrameBuffer;
use crate::proto::{
    CHOSEN_VERSION, CandidateList, Chosen, Composition, Display, Edit, EngineState, ErrorCode,
    FixedPhrase, MIN_PROTOCOL_VERSION, PUSH_SEQ, PhraseList, Reconversion, Reply, Request, Setting,
    SettingValue, Status, TextList, TextPage, Update, UserDataStatus, Want,
};
use crate::transport::{Connection, Endpoint, TransportError};

/// The newest protocol version this client speaks. Against an older host
/// the requests it lacks (version 2: phrases, undo, secure input; version
/// 4: reconversion; version 5: the user's settings; version 6:
/// suggestions; version 7: live conversion; version 8: lists paged
/// through) are answered with [`ErrorCode::Unsupported`] and the
/// connection stays usable; [`InlineClient::protocol_version`] says which
/// it is. Versions 3 and 9 added nothing a frontend sends (9: the lists of
/// what was learned, for the settings program); version 10 lets the host
/// mark the phrases the model was unsure of in a display, and version 11
/// those it changed. Version 12 adds [`Request::CommitChosen`], for a
/// commit the user chose. Version 13 adds to `STATUS` what the host took
/// away from itself ([`crate::proto::Protections`]); the text service does
/// not ask for it, the test probe does.
const MAX_VERSION: u16 = 13;

/// Most reads [`InlineClient::poll_update`] does in one go. A host that
/// pushes faster than the frontend polls must not keep the caller's thread
/// reading for ever; what is left is picked up by the next poll or call.
const MAX_READS_PER_POLL: usize = 8;

/// Settings of an [`InlineClient`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineOptions {
    /// Longest a call waits for the host's reply. When it expires the
    /// connection is closed, because the host's state is no longer known.
    pub call_timeout: Duration,
    /// Longest connecting and the handshake may take together.
    pub connect_timeout: Duration,
}

impl Default for InlineOptions {
    /// 150 ms for a call and 100 ms to connect. Short on purpose: both are
    /// spent on an application's own thread (see the module documentation).
    fn default() -> Self {
        InlineOptions {
            call_timeout: Duration::from_millis(150),
            connect_timeout: Duration::from_millis(100),
        }
    }
}

/// One connection to the engine host, one composition context, no threads.
///
/// Calls take `&mut self`: there is one request at a time by construction.
pub struct InlineClient {
    connection: Connection,
    frames: FrameBuffer,
    /// Where reads land before they are split into frames.
    chunk: Vec<u8>,
    /// The request being sent, kept to reuse its allocation.
    frame: Vec<u8>,
    next_seq: u32,
    call_timeout: Duration,
    version: u16,
    dead: Option<Death>,
    /// Revision of the composition as of the last reply; `None` while a call
    /// that changes the reading is in flight, or before the first reply.
    revision: Option<u32>,
    /// The newest update for `revision` that has not been handed out.
    update: Option<Update>,
    /// The newest pushed display for `revision` that has not been handed
    /// out.
    display: Option<Display>,
    stale_updates: u64,
    engine: EngineState,
}

impl fmt::Debug for InlineClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InlineClient")
            .field("version", &self.version)
            .field("connected", &self.is_connected())
            .finish_non_exhaustive()
    }
}

impl InlineClient {
    /// Connects to the host at `endpoint`, checks that it is this user's
    /// host, and negotiates the protocol version. Takes at most
    /// [`InlineOptions::connect_timeout`].
    pub fn connect(endpoint: &Endpoint, options: InlineOptions) -> Result<Self, ClientError> {
        Self::connect_up_to(endpoint, options, MAX_VERSION)
    }

    /// Like [`InlineClient::connect`], but offers the host no protocol
    /// version newer than `newest` (which is clamped to the versions this
    /// client speaks): what a frontend built before that version existed
    /// does. For tests of how a host serves such a frontend.
    pub fn connect_up_to(
        endpoint: &Endpoint,
        options: InlineOptions,
        newest: u16,
    ) -> Result<Self, ClientError> {
        let newest = newest.clamp(MIN_PROTOCOL_VERSION, MAX_VERSION);
        let started = Instant::now();
        let connection =
            Connection::connect(endpoint, options.connect_timeout).map_err(ClientError::Connect)?;
        let mut client = InlineClient {
            connection,
            frames: FrameBuffer::new(),
            chunk: vec![0u8; 16 * 1024],
            frame: Vec::new(),
            next_seq: 1,
            call_timeout: options.call_timeout,
            version: 0,
            dead: None,
            revision: None,
            update: None,
            display: None,
            stale_updates: 0,
            engine: EngineState::Warming,
        };

        let hello = Request::Hello {
            min_version: MIN_PROTOCOL_VERSION,
            max_version: newest,
        };
        let budget = options
            .connect_timeout
            .saturating_sub(started.elapsed())
            .max(Duration::from_millis(1));
        match client.call_with_timeout(&hello, budget)? {
            Reply::HelloAck { version, state }
                if (MIN_PROTOCOL_VERSION..=newest).contains(&version) =>
            {
                client.version = version;
                client.engine = state;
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
        self.connection.peer().pid
    }

    /// Whether the connection is still usable. A host that died while the
    /// frontend was idle is noticed by the next call or
    /// [`InlineClient::poll_update`], not before.
    pub fn is_connected(&self) -> bool {
        self.dead.is_none()
    }

    /// The host's engine state as far as this connection has seen: from the
    /// handshake, the last [`InlineClient::status`] call, or what the last
    /// conversion request ran into ("still warming up", "no dictionary") or
    /// did not.
    pub fn engine_state(&self) -> EngineState {
        self.engine
    }

    /// Feeds typed keys through the host's romaji composer.
    pub fn input(&mut self, keys: &str, want: Want) -> Result<Composition, ClientError> {
        self.composition(&Request::Input {
            keys: keys.to_string(),
            want,
        })
    }

    /// Deletes the last pending key or kana.
    pub fn backspace(&mut self, want: Want) -> Result<Composition, ClientError> {
        self.composition(&Request::Backspace { want })
    }

    /// Replaces the reading, bypassing the romaji composer.
    pub fn set_reading(&mut self, reading: &str, want: Want) -> Result<Composition, ClientError> {
        self.composition(&Request::SetReading {
            reading: reading.to_string(),
            want,
        })
    }

    /// Asks for candidates for the current reading; with a non-empty
    /// `prefix`, only those whose text starts with it.
    pub fn candidates(&mut self, want: Want, prefix: &str) -> Result<CandidateList, ClientError> {
        let request = Request::Candidates {
            want,
            prefix: prefix.to_string(),
        };
        match self.call(&request)? {
            Reply::Candidates(list) => {
                self.engine = EngineState::Ready;
                Ok(list)
            }
            _ => Err(self.protocol_error("unexpected reply to a candidates request")),
        }
    }

    /// Tells the host that `text` was committed, ending the composition.
    pub fn commit(&mut self, text: &str) -> Result<(), ClientError> {
        self.ack(&Request::Commit {
            text: text.to_string(),
        })
    }

    /// Tells the host that `text` was committed, ending the composition,
    /// and that the user chose it (`how`) rather than accepted what was
    /// shown: protocol 12, [`Request::CommitChosen`]. On a connection that
    /// agreed on an older version the host would refuse that, and this is
    /// a plain [`Self::commit`].
    pub fn commit_chosen(&mut self, text: &str, how: Chosen) -> Result<(), ClientError> {
        if self.version < CHOSEN_VERSION {
            return self.commit(text);
        }
        self.ack(&Request::CommitChosen {
            text: text.to_string(),
            how,
        })
    }

    /// Abandons the composition.
    pub fn cancel(&mut self) -> Result<(), ClientError> {
        self.ack(&Request::Cancel)
    }

    /// Sets the text before the cursor.
    pub fn set_left_context(&mut self, text: &str) -> Result<(), ClientError> {
        self.ack(&Request::SetLeftContext {
            text: text.to_string(),
        })
    }

    /// Changes a setting of this connection.
    pub fn configure(&mut self, setting: Setting) -> Result<(), ClientError> {
        self.ack(&Request::Configure(setting))
    }

    /// Takes back the last commit made on this connection: what it taught
    /// is unlearned and the left context is as before it.
    ///
    /// This and the calls below need protocol 2; an older host refuses them
    /// with [`ErrorCode::Unsupported`] and the connection stays usable.
    pub fn undo_commit(&mut self) -> Result<(), ClientError> {
        self.ack(&Request::UndoCommit)
    }

    /// The current reading as phrases, the first ones as `fixed` says. With
    /// `fixed` empty: the best conversion, in phrases. Does not change the
    /// reading.
    pub fn phrases(&mut self, fixed: &[FixedPhrase]) -> Result<PhraseList, ClientError> {
        let request = Request::Phrases {
            fixed: fixed.to_vec(),
        };
        match self.call(&request)? {
            Reply::Phrases(list) => {
                self.engine = EngineState::Ready;
                Ok(list)
            }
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
    pub fn reconvert(
        &mut self,
        text: &str,
        start: u16,
        end: u16,
    ) -> Result<Reconversion, ClientError> {
        let request = Request::Reconvert {
            text: text.to_string(),
            start,
            end,
        };
        match self.call(&request)? {
            Reply::Reconversion(reconversion) => {
                self.engine = EngineState::Ready;
                Ok(reconversion)
            }
            _ => Err(self.protocol_error("unexpected reply to a reconvert request")),
        }
    }

    /// Up to `count` ways to write the last phrase of `fixed`, given the
    /// phrases before it. Does not change the reading.
    pub fn phrase_candidates(
        &mut self,
        fixed: &[FixedPhrase],
        count: u8,
    ) -> Result<TextList, ClientError> {
        let request = Request::PhraseCandidates {
            fixed: fixed.to_vec(),
            count,
        };
        match self.call(&request)? {
            Reply::Texts(list) => {
                self.engine = EngineState::Ready;
                Ok(list)
            }
            _ => Err(self.protocol_error("unexpected reply to a phrase candidates request")),
        }
    }

    /// One page of the ways to write the last phrase of `fixed`, from the
    /// `start`th on (protocol 8; see [`Request::PhrasePage`]). The page
    /// starts at `start`, or at 0 if the host began a new list, and has at
    /// most `count` texts; any other reply ends the connection.
    pub fn phrase_page(
        &mut self,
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
                self.engine = EngineState::Ready;
                Ok(page)
            }
            _ => Err(self.protocol_error("unexpected reply to a phrase page request")),
        }
    }

    /// Tells the host whether this connection is in a place whose text must
    /// not be kept (on Windows, a private window; in a password field
    /// nothing is sent at all). While it is, nothing committed here is
    /// learned from or kept.
    pub fn set_secure_input(&mut self, on: bool) -> Result<(), ClientError> {
        self.configure(Setting::SecureInput(on))
    }

    /// Protocol 6. Takes `text` for `reading` off the suggestions, as
    /// Shift+Delete on one does. Returns 1, or 0 if there was nothing to
    /// take off: a host of version 0.5.5 or before does nothing about a
    /// word that came from a dictionary.
    pub fn forget_suggestion(&mut self, reading: &str, text: &str) -> Result<u32, ClientError> {
        let request = Request::ForgetSuggestion {
            reading: reading.to_string(),
            text: text.to_string(),
        };
        match self.call(&request)? {
            Reply::Count { count } => Ok(count),
            _ => Err(self.protocol_error("unexpected reply to a forget request")),
        }
    }

    /// What the host keeps for the user (counts only), and whether this
    /// connection is in secure input.
    pub fn user_data(&mut self) -> Result<UserDataStatus, ClientError> {
        match self.call(&Request::UserData)? {
            Reply::UserData(status) => Ok(status),
            _ => Err(self.protocol_error("unexpected reply to a user data request")),
        }
    }

    /// A setting of the user's (protocol 5; [`crate::settings`] lists
    /// them). A frontend reads the ones it needs when it connects and when
    /// [`SettingValue::generation`] says they may have changed.
    pub fn setting(&mut self, name: &str) -> Result<SettingValue, ClientError> {
        let request = Request::GetSetting {
            name: name.to_string(),
        };
        match self.call(&request)? {
            Reply::Setting(setting) => Ok(setting),
            _ => Err(self.protocol_error("unexpected reply to a setting request")),
        }
    }

    /// Changes a setting of the user's, for every connection of the host
    /// (protocol 5). A frontend does when a key switches something the
    /// user would otherwise set with the command-line tool (kana input).
    pub fn set_setting(&mut self, name: &str, value: &str) -> Result<(), ClientError> {
        self.ack(&Request::SetSetting {
            name: name.to_string(),
            value: value.to_string(),
        })
    }

    /// Protocol 6. Forgets the whole input history: the macOS input
    /// method's 入力履歴を消去… does it on its own connection.
    pub fn clear_history(&mut self) -> Result<(), ClientError> {
        self.ack(&Request::ClearHistory)
    }

    /// Makes the host forget everything it has learned: the macOS input
    /// method's 学習した内容を消去….
    pub fn clear_learning(&mut self) -> Result<(), ClientError> {
        self.ack(&Request::ClearLearning)
    }

    /// Changes how long the calls made from now on wait for their reply.
    /// [`Link`] shortens it for a connection to a host that has just failed
    /// to answer in time.
    pub fn set_call_timeout(&mut self, timeout: Duration) {
        self.call_timeout = timeout;
    }

    /// Asks the host for its state.
    pub fn status(&mut self) -> Result<Status, ClientError> {
        match self.call(&Request::Status)? {
            Reply::Status(status) => {
                self.engine = status.state;
                Ok(status)
            }
            _ => Err(self.protocol_error("unexpected reply to a status request")),
        }
    }

    /// Looks, without waiting, for an update the host has pushed since the
    /// last call or poll, and returns the newest one for the composition as
    /// the frontend last saw it. Updates for other revisions are discarded.
    ///
    /// This is also where a host that died while the frontend was idle is
    /// noticed: afterwards [`InlineClient::is_connected`] is false.
    pub fn poll_update(&mut self) -> Option<Update> {
        self.pump();
        match &self.update {
            Some(update) if Some(update.revision) == self.revision => self.update.take(),
            _ => {
                self.update = None;
                None
            }
        }
    }

    /// Like [`InlineClient::poll_update`], for the displays of a live
    /// conversion (protocol 7): the newest one pushed for the composition
    /// as the frontend last saw it.
    pub fn poll_display(&mut self) -> Option<Display> {
        self.pump();
        match &self.display {
            Some(display) if Some(display.revision) == self.revision => self.display.take(),
            _ => {
                self.display = None;
                None
            }
        }
    }

    /// Changes the composition at the caret (protocol 7). The reply says
    /// what to show.
    pub fn edit(&mut self, edit: Edit) -> Result<Display, ClientError> {
        self.display(&Request::Edit(edit))
    }

    /// Tells the host how the user decided the start of the composition is
    /// written (protocol 7).
    pub fn decide(&mut self, fixed: &[FixedPhrase]) -> Result<Display, ClientError> {
        self.display(&Request::Decide {
            fixed: fixed.to_vec(),
        })
    }

    /// Tells the host whether the candidate list of a live conversion is
    /// open (protocol 7).
    pub fn converting(&mut self, on: bool) -> Result<Display, ClientError> {
        self.display(&Request::Converting { on })
    }

    fn display(&mut self, request: &Request) -> Result<Display, ClientError> {
        match self.call(request)? {
            Reply::Display(display) => {
                self.engine = EngineState::Ready;
                Ok(display)
            }
            _ => Err(self.protocol_error("unexpected reply to an edit")),
        }
    }

    /// Reads, without waiting, what the host pushed since the last call.
    fn pump(&mut self) {
        if self.dead.is_none() {
            // A call returns as soon as it has its reply; frames that came
            // in the same read are still in the buffer.
            let mut outcome = self.take_pushed();
            let mut reads = 0;
            while outcome.is_ok() && reads < MAX_READS_PER_POLL {
                reads += 1;
                match self.connection.try_read(&mut self.chunk) {
                    Ok(None) => break,
                    Ok(Some(0)) | Err(_) => outcome = Err(Death::Disconnected),
                    Ok(Some(n)) => {
                        self.frames.extend(&self.chunk[..n]);
                        outcome = self.take_pushed();
                    }
                }
            }
            if let Err(death) = outcome {
                self.die(death);
            }
        }
    }

    /// Number of pushed updates discarded on arrival because the composition
    /// had moved on.
    pub fn stale_updates(&self) -> u64 {
        self.stale_updates
    }

    /// Closes the connection. Later calls fail with
    /// [`ClientError::Disconnected`].
    pub fn close(&mut self) {
        self.die(Death::Disconnected);
    }

    fn composition(&mut self, request: &Request) -> Result<Composition, ClientError> {
        match self.call(request)? {
            Reply::Composition(composition) => {
                self.engine = EngineState::Ready;
                Ok(composition)
            }
            _ => Err(self.protocol_error("unexpected reply to an input request")),
        }
    }

    fn ack(&mut self, request: &Request) -> Result<(), ClientError> {
        match self.call(request)? {
            Reply::Ack { .. } => Ok(()),
            _ => Err(self.protocol_error("unexpected reply")),
        }
    }

    /// Marks the connection dead (the first cause wins) and closes it.
    fn die(&mut self, death: Death) {
        if self.dead.is_none() {
            self.dead = Some(death);
            self.update = None;
            self.display = None;
        }
        self.connection.shutdown();
    }

    fn protocol_error(&mut self, why: &'static str) -> ClientError {
        self.die(Death::Protocol(why));
        ClientError::Protocol(why)
    }

    /// Keeps or discards a pushed update, by the frontend's rule: it counts
    /// only if it is for the revision of the last reply, and no revision is
    /// current while a request that changes the reading is outstanding.
    fn pushed(&mut self, reply: Reply) -> Result<(), &'static str> {
        match reply {
            Reply::Update(update) if Some(update.revision) == self.revision => {
                self.update = Some(update);
            }
            Reply::Display(display) if Some(display.revision) == self.revision => {
                self.display = Some(display);
            }
            Reply::Update(_) | Reply::Display(_) => self.stale_updates += 1,
            _ => return Err("the host pushed something that is not an update"),
        }
        Ok(())
    }

    /// Handles every complete frame in the buffer while no call is
    /// outstanding: only pushed updates may arrive then.
    fn take_pushed(&mut self) -> Result<(), Death> {
        loop {
            let body = match self.frames.next_frame() {
                Ok(Some(body)) => body,
                Ok(None) => return Ok(()),
                Err(_) => return Err(Death::Protocol("the host sent a malformed frame")),
            };
            let Ok((seq, reply)) = decode_reply(body) else {
                return Err(Death::Protocol(
                    "the host sent a message that does not decode",
                ));
            };
            if seq != PUSH_SEQ {
                return Err(Death::Protocol(
                    "the host answered a request that was not asked",
                ));
            }
            self.pushed(reply).map_err(Death::Protocol)?;
        }
    }

    /// The next frame that is a reply to request `seq`, handling pushed
    /// updates on the way. `Ok(None)` when the buffer holds no further
    /// complete frame.
    fn next_reply(&mut self, seq: u32) -> Result<Option<Reply>, &'static str> {
        loop {
            let body = match self.frames.next_frame() {
                Ok(Some(body)) => body,
                Ok(None) => return Ok(None),
                Err(_) => return Err("the host sent a malformed frame"),
            };
            let Ok((got, reply)) = decode_reply(body) else {
                return Err("the host sent a message that does not decode");
            };
            if got == PUSH_SEQ {
                self.pushed(reply)?;
                continue;
            }
            if got != seq {
                return Err("the host answered a request that was not asked");
            }
            match &reply {
                Reply::Composition(composition) => self.revision = Some(composition.revision),
                Reply::Candidates(list) => self.revision = Some(list.revision),
                Reply::Ack { revision } => self.revision = Some(*revision),
                Reply::Update(_) => return Err("the host sent an update as a reply"),
                Reply::Phrases(list) => self.revision = Some(list.revision),
                Reply::Texts(list) => self.revision = Some(list.revision),
                Reply::TextPage(page) => self.revision = Some(page.revision),
                Reply::Display(display) => self.revision = Some(display.revision),
                Reply::LiveStatus(_) => {}
                Reply::Reconversion(reconversion) => self.revision = Some(reconversion.revision),
                Reply::HelloAck { .. }
                | Reply::Status(_)
                | Reply::Error(_)
                | Reply::UserData(_) => {}
                Reply::Setting(_) => {}
                // A count answers a request to forget a suggestion. The
                // user dictionary, the state of the neural lane, the size
                // of the input history and the lists of what was learned
                // are not a frontend's business: this client asks for none
                // of them, and the call that receives one refuses it as
                // unexpected.
                Reply::Count { .. }
                | Reply::Entries(_)
                | Reply::NeuralStatus(_)
                | Reply::Suggestions(_)
                | Reply::Lessons(_)
                | Reply::History(_) => {}
            }
            return Ok(Some(reply));
        }
    }

    fn call(&mut self, request: &Request) -> Result<Reply, ClientError> {
        self.call_with_timeout(request, self.call_timeout)
    }

    fn call_with_timeout(
        &mut self,
        request: &Request,
        timeout: Duration,
    ) -> Result<Reply, ClientError> {
        let deadline = Instant::now() + timeout;
        if let Some(death) = self.dead {
            return Err(death.error());
        }
        let seq = self.next_seq;
        self.frame.clear();
        encode_request(seq, request, &mut self.frame).map_err(ClientError::InvalidRequest)?;
        self.next_seq = match seq.wrapping_add(1) {
            PUSH_SEQ => 1,
            next => next,
        };

        let previous_revision = self.revision;
        if request.changes_reading() {
            // From here until the reply, no pushed update can be for the
            // composition the frontend is about to display.
            self.revision = None;
            self.update = None;
            self.display = None;
        }

        if let Err(e) = self.connection.write_all(&self.frame, timeout) {
            return Err(if e.kind() == std::io::ErrorKind::TimedOut {
                self.die(Death::TimedOut);
                ClientError::TimedOut
            } else {
                self.die(Death::Disconnected);
                ClientError::Disconnected
            });
        }

        let reply = loop {
            match self.next_reply(seq) {
                Ok(Some(reply)) => break reply,
                Ok(None) => {}
                Err(why) => return Err(self.protocol_error(why)),
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.die(Death::TimedOut);
                return Err(ClientError::TimedOut);
            }
            match self.connection.read(&mut self.chunk, Some(remaining)) {
                Ok(0) => {
                    self.die(Death::Disconnected);
                    return Err(ClientError::Disconnected);
                }
                Ok(n) => self.frames.extend(&self.chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                    self.die(Death::TimedOut);
                    return Err(ClientError::TimedOut);
                }
                Err(_) => {
                    self.die(Death::Disconnected);
                    return Err(ClientError::Disconnected);
                }
            }
        };
        match reply {
            Reply::Error(code) => {
                if self.revision.is_none() {
                    // A refused request leaves the composition as it was.
                    self.revision = previous_revision;
                }
                match code {
                    ErrorCode::NotReady => self.engine = EngineState::Warming,
                    ErrorCode::EngineUnavailable => self.engine = EngineState::Failed,
                    _ => {}
                }
                if code.is_fatal() {
                    // The host is about to close the connection.
                    self.die(Death::Disconnected);
                }
                Err(ClientError::Host(code))
            }
            reply => Ok(reply),
        }
    }
}

impl Drop for InlineClient {
    fn drop(&mut self) {
        self.connection.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Link
// ---------------------------------------------------------------------------

/// Settings of a [`Link`].
pub struct LinkOptions {
    /// Where the host listens.
    pub endpoint: Endpoint,
    /// Options for each connection.
    pub client: InlineOptions,
    /// Settings applied to every new connection, in order. A setting that
    /// is newer than the host's protocol is left out, and so is one the host
    /// refuses to this connection with [`ErrorCode::NotPermitted`].
    pub settings: Vec<Setting>,
    /// Shortest pause between attempts to connect.
    pub retry_min: Duration,
    /// Longest pause between attempts to connect.
    pub retry_max: Duration,
    /// Shortest pause after a host failed to answer in time (a call or the
    /// handshake ran into its deadline). Such a host is running and stuck,
    /// which a new connection does not cure, and every attempt costs the
    /// thread of the application the user is typing in a deadline: so the
    /// pauses are long, and double from here.
    pub stall_min: Duration,
    /// Longest pause after a host failed to answer in time.
    pub stall_max: Duration,
    /// The deadline for connecting to, and for each call on, a connection
    /// to a host that last failed to answer in time, until one call has
    /// been answered. A healthy host needs a fraction of it.
    pub probation_timeout: Duration,
    /// Called when no host is running and one should be started. `None`
    /// means never start one (something else is responsible).
    ///
    /// The callback runs on the thread that called [`Link::poll`] or
    /// [`Link::with`] and must return quickly: it should hand the work to
    /// wherever the frontend can afford to create a process (see
    /// [`crate::transport::spawn_host`]), not do it in place. The link
    /// limits how often it is called.
    ///
    /// It returns whether a start was asked for. `false` means "not yet":
    /// a frontend that starts the host only once it is needed for typing
    /// (see [`crate::transport::children_stay_in_job`]) declines the
    /// attempts made before that. A declined start costs no pause between
    /// starts: the next attempt to connect asks again, and meanwhile the
    /// link counts a host as on its way ([`Link::host_starting`]), since
    /// one comes as soon as the frontend lets it, so that the first key is
    /// held instead of let through.
    pub start_host: Option<Box<dyn FnMut() -> bool + Send>>,
}

impl LinkOptions {
    /// Options for `endpoint` that only connect, never start a host.
    pub fn new(endpoint: Endpoint) -> Self {
        LinkOptions {
            endpoint,
            client: InlineOptions::default(),
            settings: Vec::new(),
            retry_min: Duration::from_millis(50),
            retry_max: Duration::from_secs(5),
            stall_min: Duration::from_secs(1),
            stall_max: Duration::from_secs(60),
            probation_timeout: Duration::from_millis(30),
            start_host: None,
        }
    }
}

impl fmt::Debug for LinkOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkOptions")
            .field("endpoint", &self.endpoint)
            .field("client", &self.client)
            .field("settings", &self.settings)
            .field("retry_min", &self.retry_min)
            .field("retry_max", &self.retry_max)
            .field("stall_min", &self.stall_min)
            .field("stall_max", &self.stall_max)
            .field("probation_timeout", &self.probation_timeout)
            .field("start_host", &self.start_host.is_some())
            .finish()
    }
}

/// Keeps a frontend connected to the host without threads and without ever
/// sleeping: the thread-free counterpart of [`crate::client::Supervisor`].
///
/// The link does its work inside [`Link::poll`] and [`Link::with`], on the
/// caller's thread, and is told the time by the caller. While there is no
/// usable connection, [`Link::with`] fails immediately with
/// [`ClientError::Disconnected`] and the frontend lets keys through
/// unconverted. An attempt to connect is made only when the pause since the
/// last failure is over, so a host that is absent or broken costs a
/// keystroke nothing most of the time and one short connection attempt now
/// and then.
///
/// * **No host is running.** [`LinkOptions::start_host`], if set, is called
///   (the first time at once, then with pauses doubling from one second to
///   a minute), and the endpoint is tried every [`LinkOptions::retry_min`]
///   for three seconds afterwards. Otherwise attempts are spaced from
///   `retry_min`, doubling, up to [`LinkOptions::retry_max`].
/// * **The endpoint fails the trust checks.** [`LinkState::Blocked`]; looked
///   at again every `retry_max`; no host is started.
/// * **This process may not use a host** (sandboxed, for example).
///   [`LinkState::Blocked`] for good: who the process is does not change.
/// * **A connection dies.** The first time, the next poll reconnects at
///   once. If connections keep dying young (under 30 seconds), the pauses
///   apply, so that a host that greets and then drops its frontends is not
///   reconnected to in a tight loop.
/// * **The host does not answer in time** (a call or the handshake hits its
///   deadline). The host is there and stuck. Nothing is tried for
///   [`LinkOptions::stall_min`], then twice as long, up to
///   [`LinkOptions::stall_max`]; and the connection made after such a pause
///   is on probation: connecting and every call get only
///   [`LinkOptions::probation_timeout`] until one call has been answered.
///   A host that hangs for good therefore costs the caller's thread one
///   full deadline, and after that a short one at ever longer intervals.
///
/// A new connection is a new composition context: the host kept nothing
/// from the old one. [`Link::generation`] changes whenever that happens, so
/// a frontend can resend what it needs.
pub struct Link {
    options: LinkOptions,
    client: Option<InlineClient>,
    state: LinkState,
    /// Incremented for every new connection.
    generation: u64,
    last_error: Option<&'static str>,
    /// No attempt to connect before this instant; `None` means at once.
    not_before: Option<Instant>,
    /// Set when this process turned out not to be allowed to use a host.
    forbidden: bool,
    /// The pause the next failure will be followed by.
    pause: Duration,
    /// Connections in a row that did not last [`HEALTHY_AFTER`].
    short_lived: u32,
    connected_at: Option<Instant>,
    last_spawn: Option<Instant>,
    spawn_pause: Duration,
    /// When this link first lost its connection, or asked for a host to be
    /// started, since it last had a connection; only if it may start one.
    starting_since: Option<Instant>,
    /// The frontend declined the last start the link would have asked for
    /// (see [`LinkOptions::start_host`]) and has asked for none since.
    declined: bool,
    /// The pause that followed the last time the host did not answer in
    /// time; zero if it has been answering.
    stall_pause: Duration,
    /// The host last failed to answer in time and has not answered a call
    /// since: connections to it get short deadlines.
    probation: bool,
    /// Number of times the host did not answer in time.
    stalls: u64,
    /// The latest time the caller has told us.
    last_now: Instant,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link")
            .field("state", &self.state())
            .field("generation", &self.generation)
            .field("last_error", &self.last_error)
            .finish_non_exhaustive()
    }
}

impl Link {
    /// A link that has not tried anything yet. Does no I/O.
    pub fn new(options: LinkOptions) -> Link {
        let pause = options.retry_min;
        Link {
            options,
            client: None,
            state: LinkState::Connecting,
            generation: 0,
            last_error: None,
            not_before: None,
            forbidden: false,
            pause,
            short_lived: 0,
            connected_at: None,
            last_spawn: None,
            spawn_pause: Duration::ZERO,
            starting_since: None,
            declined: false,
            stall_pause: Duration::ZERO,
            probation: false,
            stalls: 0,
            last_now: Instant::now(),
        }
    }

    /// Looks after the connection: notices one that has died and, if there
    /// is none and the pause since the last failure is over, tries to
    /// connect (which takes at most [`InlineOptions::connect_timeout`], and
    /// next to nothing when no host is listening).
    pub fn poll(&mut self, now: Instant) -> LinkState {
        self.last_now = now;
        match &self.client {
            Some(client) if client.is_connected() => return LinkState::Connected,
            Some(_) => self.connection_ended(now),
            None => {}
        }
        if self.forbidden || self.not_before.is_some_and(|at| now < at) {
            return self.state;
        }
        let mut options = self.options.client;
        if self.probation {
            options.call_timeout = options.call_timeout.min(self.options.probation_timeout);
            options.connect_timeout = options.connect_timeout.min(self.options.probation_timeout);
        }
        let attempt =
            InlineClient::connect(&self.options.endpoint, options).and_then(|mut client| {
                for setting in &self.options.settings {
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
        match attempt {
            Ok(client) => self.connected(now, client),
            Err(error) => self.failed(now, &error),
        }
        self.state
    }

    /// Runs `call` on the current connection, after a [`Link::poll`].
    ///
    /// Fails immediately with [`ClientError::Disconnected`] if there is no
    /// connection. If `call` fails in a way that ends the connection, the
    /// connection is dropped; a later poll sets up a new one.
    pub fn with<R>(
        &mut self,
        now: Instant,
        call: impl FnOnce(&mut InlineClient) -> Result<R, ClientError>,
    ) -> Result<R, ClientError> {
        self.poll(now);
        let Some(client) = self.client.as_mut() else {
            return Err(ClientError::Disconnected);
        };
        let result = call(client);
        if matches!(&result, Err(ClientError::TimedOut)) {
            self.stalled(now);
        } else if matches!(&result, Err(e) if e.is_fatal()) || !client.is_connected() {
            self.connection_ended(now);
        } else if result.is_ok() {
            if self.probation {
                // It answers again: the usual deadline from here on.
                self.probation = false;
                client.set_call_timeout(self.options.client.call_timeout);
            }
            if self
                .connected_at
                .is_some_and(|since| now.saturating_duration_since(since) >= HEALTHY_AFTER)
            {
                self.stall_pause = Duration::ZERO;
            }
        }
        result
    }

    /// What the link currently has.
    pub fn state(&self) -> LinkState {
        match &self.client {
            Some(client) if !client.is_connected() => LinkState::Connecting,
            _ => self.state,
        }
    }

    /// A number that changes every time a new connection replaces an old
    /// one.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Where the link connects: [`Endpoint::is_sandboxed`] tells whether
    /// the host serves it as a sandboxed process.
    pub fn endpoint(&self) -> &Endpoint {
        &self.options.endpoint
    }

    /// Why the last attempt to connect failed, if it did. A fixed
    /// description; never contains user data.
    pub fn last_error(&self) -> Option<&'static str> {
        self.last_error
    }

    /// The host's engine state as the current connection has seen it, if
    /// there is a connection.
    pub fn engine_state(&self) -> Option<EngineState> {
        self.client
            .as_ref()
            .filter(|client| client.is_connected())
            .map(InlineClient::engine_state)
    }

    /// The current connection, if there is a usable one. Does not poll.
    pub fn client(&mut self) -> Option<&mut InlineClient> {
        self.client.as_mut().filter(|client| client.is_connected())
    }

    /// Number of times the host was there and did not answer in time, since
    /// this link was created.
    pub fn stalls(&self) -> u64 {
        self.stalls
    }

    /// Whether a host is on its way that is not connected yet: this link
    /// may start one, and less than the grace period (three seconds) before
    /// `now` it asked for one to be started, or lost its connection and
    /// will ask for one within the grace period (the grace then counts from
    /// when it will ask). A link that keeps losing young hosts asks for the
    /// next one only after a pause that grows to a minute; while that pause
    /// is longer than the grace, no host is on its way. A frontend can hold
    /// on to what is typed meanwhile instead of letting it through as
    /// direct input. Starting it again later does not make it any more
    /// likely to come: that is not counted. A host is also on its way while
    /// the frontend declines to have one started yet: it comes when the
    /// frontend lets it (see [`LinkOptions::start_host`]).
    pub fn host_starting(&self, now: Instant) -> bool {
        !self.forbidden
            && self
                .client
                .as_ref()
                .is_none_or(|client| !client.is_connected())
            && (self.declined
                || self
                    .starting_since
                    .is_some_and(|at| now.saturating_duration_since(at) < SPAWN_GRACE))
    }

    /// When a [`Link::poll`] would next try to connect: `None` while there
    /// is a connection, and also when the link is blocked for good. An
    /// instant that is not in the future means "at the next poll".
    pub fn next_attempt(&self) -> Option<Instant> {
        if self.forbidden || self.client.as_ref().is_some_and(|c| c.is_connected()) {
            return None;
        }
        Some(self.not_before.unwrap_or(self.last_now))
    }

    fn connected(&mut self, now: Instant, client: InlineClient) {
        self.client = Some(client);
        self.state = LinkState::Connected;
        self.generation += 1;
        self.last_error = None;
        self.not_before = None;
        self.connected_at = Some(now);
        self.starting_since = None;
        self.declined = false;
    }

    /// Forgets a connection that has ended and decides when the next one
    /// may be attempted.
    fn connection_ended(&mut self, now: Instant) {
        self.client = None;
        if self.state == LinkState::Connected {
            self.state = LinkState::Connecting;
        }
        if let Some(since) = self.connected_at.take() {
            if now.saturating_duration_since(since) >= HEALTHY_AFTER {
                // The host that served it counts as healthy again.
                self.short_lived = 0;
                self.pause = self.options.retry_min;
                self.spawn_pause = Duration::ZERO;
                self.stall_pause = Duration::ZERO;
                self.not_before = None;
            } else {
                // A connection that did not last. Once is an accident, and
                // the frontend should have its host back at the next key.
                // More often than that, a host that greets and then drops
                // its frontends must not be reconnected to in a tight loop:
                // wait, and longer each time.
                if self.short_lived == 0 {
                    self.not_before = None;
                } else {
                    self.not_before = Some(now + self.pause);
                    self.pause = (self.pause * 2).min(self.options.retry_max);
                }
                self.short_lived = self.short_lived.saturating_add(1);
            }
        }
        if self.options.start_host.is_some() {
            // A host is started at an attempt to come, unless one is found
            // first: soon, or after the pause between starts.
            let start = self.next_start(now);
            if start <= now + SPAWN_GRACE {
                self.starting_since = Some(start);
            }
        }
    }

    /// When this link will next ask for a host to be started if it finds
    /// none: at its next attempt to connect, but not within the grace
    /// period of the last start, nor before the pause between starts is
    /// over (see [`Link::failed`]).
    fn next_start(&self, now: Instant) -> Instant {
        let attempt = self.not_before.map_or(now, |at| at.max(now));
        match self.last_spawn {
            Some(at) => attempt.max(at + self.spawn_pause.max(SPAWN_GRACE)),
            None => attempt,
        }
    }

    /// The host is there and did not answer within the deadline. The
    /// connection, if there was one, is gone (the state of the composition
    /// on the host is unknown); the next one is not attempted for a long
    /// while and gets short deadlines.
    fn stalled(&mut self, now: Instant) {
        self.client = None;
        self.connected_at = None;
        self.state = LinkState::Connecting;
        self.stalls += 1;
        self.probation = true;
        self.stall_pause =
            (self.stall_pause * 2).clamp(self.options.stall_min, self.options.stall_max);
        self.not_before = Some(now + self.stall_pause);
    }

    /// Records a failed attempt to connect and decides when the next one
    /// may be made.
    fn failed(&mut self, now: Instant, error: &ClientError) {
        self.last_error = Some(describe(error));
        self.state = LinkState::Connecting;
        match error {
            // The host exists and does not answer: the handshake or one of
            // the settings ran into its deadline.
            ClientError::TimedOut | ClientError::Connect(TransportError::TimedOut) => {
                self.stalled(now);
            }
            // This process must not use a host, and will not become another
            // process: there is nothing to wait for.
            ClientError::Connect(TransportError::Forbidden(_)) => {
                self.forbidden = true;
                self.state = LinkState::Blocked;
                self.not_before = None;
            }
            // Somebody else's endpoint: never start a host next to it, and
            // look again rarely.
            ClientError::Connect(TransportError::Untrusted(_)) => {
                self.state = LinkState::Blocked;
                self.not_before = Some(now + self.options.retry_max);
            }
            ClientError::Connect(TransportError::NotRunning)
                if self.options.start_host.is_some() =>
            {
                let since_spawn = self.last_spawn.map(|at| now.saturating_duration_since(at));
                let starting = since_spawn.is_some_and(|since| since < SPAWN_GRACE);
                let allowed = since_spawn.is_none_or(|since| since >= self.spawn_pause);
                if !starting
                    && allowed
                    && let Some(start_host) = &mut self.options.start_host
                {
                    self.declined = !start_host();
                    if !self.declined {
                        self.last_spawn = Some(now);
                        self.starting_since.get_or_insert(now);
                        self.spawn_pause =
                            (self.spawn_pause * 2).clamp(Duration::from_secs(1), SPAWN_PAUSE_MAX);
                    }
                }
                let starting = self
                    .last_spawn
                    .is_some_and(|at| now.saturating_duration_since(at) < SPAWN_GRACE);
                if starting || self.declined {
                    // A host that is starting is looked for often, so that
                    // the frontend is connected as soon as it listens; and
                    // one the frontend did not let start yet is asked for
                    // again soon, at the latest when it is needed.
                    self.not_before = Some(now + self.options.retry_min);
                } else {
                    // It did not come up (a wrong path, a host that exits
                    // at once): look less and less often.
                    self.back_off(now);
                }
            }
            _ => self.back_off(now),
        }
    }

    fn back_off(&mut self, now: Instant) {
        self.not_before = Some(now + self.pause);
        self.pause = (self.pause * 2).min(self.options.retry_max);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn new_link(start_host: bool) -> (Link, Arc<AtomicUsize>) {
        let starts = Arc::new(AtomicUsize::new(0));
        let mut options = LinkOptions::new(Endpoint::new());
        if start_host {
            let counter = Arc::clone(&starts);
            options.start_host = Some(Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                true
            }));
        }
        (Link::new(options), starts)
    }

    fn not_running() -> ClientError {
        ClientError::Connect(TransportError::NotRunning)
    }

    const MS: Duration = Duration::from_millis(1);

    /// The pause that follows a failure at `at`.
    fn pause_after(link: &mut Link, at: Instant, error: &ClientError) -> Duration {
        link.failed(at, error);
        link.next_attempt().expect("an attempt is planned") - at
    }

    #[test]
    fn a_new_link_tries_at_the_first_poll() {
        let (link, _) = new_link(false);
        assert_eq!(link.state(), LinkState::Connecting);
        assert_eq!(link.generation(), 0);
        assert!(link.last_error().is_none());
        assert!(link.next_attempt().is_some_and(|at| at <= Instant::now()));
    }

    #[test]
    fn failures_without_a_way_to_start_the_host_back_off() {
        let (mut link, starts) = new_link(false);
        let t = Instant::now();
        let pauses: Vec<Duration> = (0..9)
            .map(|_| pause_after(&mut link, t, &not_running()))
            .collect();
        assert_eq!(
            pauses,
            [50, 100, 200, 400, 800, 1600, 3200, 5000, 5000].map(|ms| ms * MS)
        );
        assert_eq!(link.state(), LinkState::Connecting);
        assert_eq!(link.last_error(), Some("no engine host is running"));
        assert_eq!(starts.load(Ordering::SeqCst), 0);

        // Other failures (a host that breaks the protocol) do the same.
        let (mut link, _) = new_link(false);
        let broken = ClientError::Protocol("the test says so");
        assert_eq!(pause_after(&mut link, t, &broken), 50 * MS);
        assert_eq!(pause_after(&mut link, t, &broken), 100 * MS);
    }

    #[test]
    fn a_host_that_does_not_answer_is_left_alone_for_ever_longer() {
        let (mut link, starts) = new_link(true);
        let t = Instant::now();
        let sec = Duration::from_secs(1);
        // Whether it is the handshake or the transport that ran out of
        // time: seconds, not milliseconds, and doubling up to a minute.
        let busy = ClientError::Connect(TransportError::TimedOut);
        let pauses: Vec<Duration> = [
            &ClientError::TimedOut,
            &busy,
            &ClientError::TimedOut,
            &busy,
            &busy,
            &busy,
            &busy,
            &busy,
        ]
        .into_iter()
        .map(|error| pause_after(&mut link, t, error))
        .collect();
        assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 60, 60].map(|s| s * sec));
        assert_eq!(link.stalls(), 8);
        assert!(link.probation);
        // A host that is there is not started a second time.
        assert_eq!(starts.load(Ordering::SeqCst), 0);
        assert_eq!(link.state(), LinkState::Connecting);

        // A call that times out on a live connection counts the same.
        let (mut link, _) = new_link(false);
        link.connected_at = Some(t);
        link.state = LinkState::Connected;
        link.stalled(t + sec);
        assert_eq!(link.next_attempt(), Some(t + 2 * sec));
        assert!(link.probation);
        // A connection that then lasts makes the next stall a first one.
        link.connected_at = Some(t + 2 * sec);
        link.state = LinkState::Connected;
        link.connection_ended(t + 40 * sec);
        link.stalled(t + 41 * sec);
        assert_eq!(link.next_attempt(), Some(t + 42 * sec));
    }

    #[test]
    fn the_host_is_started_at_once_and_then_ever_more_rarely() {
        let (mut link, starts) = new_link(true);
        let t = Instant::now();
        let sec = Duration::from_secs(1);

        // Started on the first failure, then polled quickly while it comes
        // up, without being started again.
        assert_eq!(pause_after(&mut link, t, &not_running()), 50 * MS);
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert_eq!(pause_after(&mut link, t + sec, &not_running()), 50 * MS);
        assert_eq!(
            pause_after(&mut link, t + 2900 * MS, &not_running()),
            50 * MS
        );
        assert_eq!(starts.load(Ordering::SeqCst), 1);

        // It did not come up within the grace period: once more.
        assert_eq!(pause_after(&mut link, t + 3 * sec, &not_running()), 50 * MS);
        assert_eq!(starts.load(Ordering::SeqCst), 2);

        // The pause between starts is now two seconds and then four, which
        // is longer than the grace period: between the two, the endpoint is
        // looked at less and less often and nothing is started.
        assert_eq!(pause_after(&mut link, t + 6 * sec, &not_running()), 50 * MS);
        assert_eq!(starts.load(Ordering::SeqCst), 3);
        assert_eq!(pause_after(&mut link, t + 9 * sec, &not_running()), 50 * MS);
        assert_eq!(
            pause_after(&mut link, t + 9 * sec, &not_running()),
            100 * MS
        );
        assert_eq!(starts.load(Ordering::SeqCst), 3);
        assert_eq!(
            pause_after(&mut link, t + 10 * sec, &not_running()),
            50 * MS
        );
        assert_eq!(starts.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn a_start_the_frontend_declines_is_asked_for_again_without_a_pause() {
        // A frontend that lets a host start only once it is needed for
        // typing, as the text service in a job that keeps its children.
        let typed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let starts = Arc::new(AtomicUsize::new(0));
        let mut options = LinkOptions::new(Endpoint::new());
        let (seen, counter) = (Arc::clone(&typed), Arc::clone(&starts));
        options.start_host = Some(Box::new(move || {
            let go = seen.load(Ordering::SeqCst);
            if go {
                counter.fetch_add(1, Ordering::SeqCst);
            }
            go
        }));
        let mut link = Link::new(options);
        let t = Instant::now();
        let sec = Duration::from_secs(1);

        // Declined, again and again: no start, no growing pause, and a host
        // counts as on its way however long it takes, so that the first key
        // is held.
        for at in [0, 1, 10, 100] {
            assert_eq!(
                pause_after(&mut link, t + at * sec, &not_running()),
                50 * MS
            );
            assert!(link.host_starting(t + at * sec));
        }
        assert_eq!(starts.load(Ordering::SeqCst), 0);
        assert_eq!(link.spawn_pause, Duration::ZERO);

        // The first key: the next attempt asks, and the frontend lets it.
        typed.store(true, Ordering::SeqCst);
        assert_eq!(
            pause_after(&mut link, t + 101 * sec, &not_running()),
            50 * MS
        );
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        assert!(link.host_starting(t + 103 * sec));
        // From here on it is a host like any other: not on its way once
        // the grace period is over without it.
        assert!(!link.host_starting(t + 105 * sec));
    }

    #[test]
    fn a_host_is_on_its_way_for_the_grace_period_after_it_was_started() {
        let (mut link, _) = new_link(true);
        let t = Instant::now();
        let sec = Duration::from_secs(1);
        assert!(!link.host_starting(t));
        link.failed(t, &not_running());
        assert!(link.host_starting(t));
        assert!(link.host_starting(t + 2900 * MS));
        assert!(!link.host_starting(t + 3 * sec));
        // Started again, it is not counted as coming any more.
        link.failed(t + 3 * sec, &not_running());
        assert!(!link.host_starting(t + 3 * sec));
        // A connection starts the count afresh; losing it starts one, also
        // before the next attempt to connect, which may be a while (here:
        // the second connection in a row that did not last), and the grace
        // counts from when the link will ask for a host: here a second
        // after the loss, when the pause between starts (two seconds after
        // two starts, at least the grace) is over.
        for at in [4, 5] {
            link.connected_at = Some(t + at * sec);
            link.state = LinkState::Connected;
            link.starting_since = None;
            link.connection_ended(t + 5 * sec);
        }
        assert!(link.host_starting(t + 5 * sec));
        assert!(link.next_attempt().is_some_and(|at| at > t + 5 * sec));
        link.failed(t + 6 * sec, &not_running());
        assert!(link.host_starting(t + 8 * sec));
        assert!(!link.host_starting(t + 9 * sec));

        // A link that keeps losing hosts it started waits longer and longer
        // before it starts the next one; while that wait is longer than
        // the grace, a lost connection means that no host is on its way.
        let (mut link, starts) = new_link(true);
        link.failed(t, &not_running());
        let mut now = t;
        for _ in 0..4 {
            // The host it asked for comes, lasts a second and dies; the
            // link asks for the next one as soon as it may.
            link.connected_at = Some(now + sec);
            link.state = LinkState::Connected;
            link.starting_since = None;
            link.connection_ended(now + 2 * sec);
            now = link.next_start(now + 2 * sec);
            link.failed(now, &not_running());
        }
        assert_eq!(starts.load(Ordering::SeqCst), 5);
        assert_eq!(link.spawn_pause, 16 * sec);
        link.connected_at = Some(now + sec);
        link.state = LinkState::Connected;
        link.starting_since = None;
        link.connection_ended(now + 2 * sec);
        assert!(!link.host_starting(now + 2 * sec));
        // When the pause is over it asks for one, and that one is on its
        // way.
        link.failed(now + 16 * sec, &not_running());
        assert_eq!(starts.load(Ordering::SeqCst), 6);
        assert!(link.host_starting(now + 16 * sec));

        // Without a way to start one, none is ever on its way.
        let (mut link, _) = new_link(false);
        link.failed(t, &not_running());
        assert!(!link.host_starting(t));
        link.connected_at = Some(t);
        link.state = LinkState::Connected;
        link.connection_ended(t + sec);
        assert!(!link.host_starting(t + sec));

        // Nor for a process that may not use a host.
        let (mut link, _) = new_link(true);
        link.failed(t, &not_running());
        link.failed(
            t,
            &ClientError::Connect(TransportError::Forbidden("the test says so")),
        );
        assert!(!link.host_starting(t));
    }

    #[test]
    fn an_untrusted_endpoint_blocks_and_never_starts_a_host() {
        let (mut link, starts) = new_link(true);
        let t = Instant::now();
        let untrusted = ClientError::Connect(TransportError::Untrusted("the test says so"));
        assert_eq!(
            pause_after(&mut link, t, &untrusted),
            Duration::from_secs(5)
        );
        assert_eq!(link.state(), LinkState::Blocked);
        assert_eq!(link.last_error(), Some("the test says so"));
        assert_eq!(
            pause_after(&mut link, t, &untrusted),
            Duration::from_secs(5)
        );
        assert_eq!(starts.load(Ordering::SeqCst), 0);

        // It is not for ever: when the endpoint is free again the link
        // carries on as usual.
        link.failed(t + Duration::from_secs(5), &not_running());
        assert_eq!(link.state(), LinkState::Connecting);
        assert_eq!(starts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_process_that_may_not_use_a_host_is_blocked_for_good() {
        let (mut link, starts) = new_link(true);
        let t = Instant::now();
        link.failed(
            t,
            &ClientError::Connect(TransportError::Forbidden("the test says so")),
        );
        assert_eq!(link.state(), LinkState::Blocked);
        assert_eq!(link.last_error(), Some("the test says so"));
        assert!(link.next_attempt().is_none());
        assert_eq!(starts.load(Ordering::SeqCst), 0);

        // Polling does nothing from now on: no connection attempt (which
        // would reset the state), no host started, at any time.
        for hours in [0, 1, 100] {
            let later = t + Duration::from_secs(3600 * hours);
            assert_eq!(link.poll(later), LinkState::Blocked);
            assert!(matches!(
                link.with(later, |client| client.cancel()),
                Err(ClientError::Disconnected)
            ));
        }
        assert_eq!(link.last_error(), Some("the test says so"));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn connections_that_die_young_are_replaced_at_once_only_the_first_time() {
        let (mut link, _) = new_link(false);
        let t = Instant::now();
        let sec = Duration::from_secs(1);

        // The bookkeeping of a connection, without one.
        let live_and_die = |link: &mut Link, from: Instant, to: Instant| {
            link.connected_at = Some(from);
            link.state = LinkState::Connected;
            link.connection_ended(to);
            assert_eq!(link.state(), LinkState::Connecting);
            link.next_attempt().expect("an attempt is planned") - to
        };

        // The first death: the next poll reconnects.
        assert!(live_and_die(&mut link, t, t + sec) <= Duration::ZERO);
        // Dying again and again: growing pauses.
        assert_eq!(live_and_die(&mut link, t + sec, t + 2 * sec), 50 * MS);
        assert_eq!(live_and_die(&mut link, t + 2 * sec, t + 3 * sec), 100 * MS);
        assert_eq!(live_and_die(&mut link, t + 3 * sec, t + 4 * sec), 200 * MS);
        // A connection that lasted makes the next death an accident again.
        assert!(live_and_die(&mut link, t + 4 * sec, t + 40 * sec) <= Duration::ZERO);
        assert!(live_and_die(&mut link, t + 40 * sec, t + 41 * sec) <= Duration::ZERO);
        assert_eq!(live_and_die(&mut link, t + 41 * sec, t + 42 * sec), 50 * MS);
    }
}
