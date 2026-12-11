//! One connection: reading frames, handling requests, writing replies.
//!
//! Each connection has its own thread, its own composition state and its own
//! settings. Nothing a frontend sends can reach the composition of another
//! connection. What connections share are the read-only dictionary, the
//! late-update thread, the neural lane, and the user's own data: the user
//! dictionary and what commits have taught, which every connection of the
//! user converts with.
//! Changing that data only touches memory; a thread of its own writes it to
//! disk (`userdata`), so no request waits for a file.
//!
//! The limits a peer cannot get around:
//!
//! * a frame larger than the protocol allows is refused from its length
//!   prefix alone, before its body is read;
//! * a peer that connects and says nothing, or starts a frame and does not
//!   finish it, is disconnected after a fixed time;
//! * a peer that does not read what the host writes is disconnected after a
//!   fixed time;
//! * the reading of a composition, and everything derived from it, is
//!   bounded, so the memory held per connection is bounded;
//! * a panic while handling a request ends that connection only.
//!
//! A connection from the sandboxed endpoint is untrusted and has further
//! rules: see [`crate::sandbox`].

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use tsubame_core::{AddedWord, Composer, EntryError, RomajiTable, Session, SuggestOptions};
use tsubame_ipc::proto::codec::{
    DecodeError, ENTRY_LIST_OVERHEAD, LIST_OVERHEAD, PHRASE_LIST_OVERHEAD, RECONVERSION_OVERHEAD,
    UPDATE_OVERHEAD, composition_overhead, decode_request, encode_reply, entry_len, fit_candidates,
    fit_texts, phrase_len,
};
use tsubame_ipc::proto::frame::FrameBuffer;
use tsubame_ipc::proto::{
    Candidate, CandidateList, Composition, EngineState, EntryList, ErrorCode, FixedPhrase,
    MAX_CONTEXT_BYTES, MAX_ENTRIES_PER_MESSAGE, MAX_FRAME_LEN, MAX_PHRASES, MAX_READING_BYTES,
    MAX_SUGGESTION_BYTES, MAX_TEXT_BYTES, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION, PUSH_SEQ, Phrase,
    PhraseList, Reconversion, Reply, Request, Segment, Setting, SettingValue, Status, Suggestion,
    SuggestionSource, SuggestionStatus, TextList, Update, UpdateSource, UserDataStatus, UserEntry,
    Want,
};
use tsubame_ipc::settings::{ROMAJI_TABLE, Suggest};
use tsubame_ipc::transport::Connection;

use crate::event::{CloseReason, Event};
use crate::late::JobSpec;
use crate::neural::NeuralRequest;
use crate::sandbox::{self, Application, Budget};
use crate::settings::Refused;
use crate::userdata::Store;
use crate::{Engine, Shared, lock};

/// Converts a candidate from the core's type to the protocol's.
pub(crate) fn to_wire(candidate: tsubame_core::Candidate, segments: bool) -> Candidate {
    Candidate {
        text: candidate.text,
        cost: candidate.cost,
        segments: if segments {
            candidate
                .segments
                .into_iter()
                .map(|s| Segment {
                    reading: s.reading,
                    surface: s.surface,
                    known: s.known,
                })
                .collect()
        } else {
            Vec::new()
        },
    }
}

/// Converts a suggestion from the core's type to the protocol's.
fn suggestion_to_wire(suggestion: tsubame_core::Suggestion) -> Suggestion {
    Suggestion {
        text: suggestion.text,
        reading: suggestion.reading,
        source: match suggestion.source {
            tsubame_core::SuggestionSource::History => SuggestionSource::History,
            tsubame_core::SuggestionSource::UserDictionary => SuggestionSource::UserDictionary,
            tsubame_core::SuggestionSource::Dictionary => SuggestionSource::Dictionary,
        },
    }
}

/// The romaji composer and the conversion session of one connection.
struct Core {
    composer: Composer,
    session: Session,
}

/// Everything the host keeps for one connection.
struct State {
    /// Negotiated protocol version; `None` until the handshake.
    version: Option<u16>,
    /// Created on the first request that needs the dictionary.
    core: Option<Core>,
    table: Arc<RomajiTable>,
    /// The generation of the host's table that `table` is; see
    /// [`State::follow_table`].
    table_generation: u64,
    /// The frontend gave the connection a table of its own (`CONFIGURE`),
    /// which the user's does not replace.
    own_table: bool,
    /// The part of the reading that was set directly rather than typed.
    base: String,
    left_context: String,
    revision: u32,
    /// What the frontend wants in pushed updates; none by default.
    late: Want,
    /// The frontend is in a place whose text must not be kept.
    secure: bool,
    /// How many suggestions the frontend can show; none by default.
    suggest: u8,
    /// The user's suggestion settings as last read, with the generation of
    /// the settings they were read at (0: the defaults of a host without
    /// user data).
    suggest_settings: Option<(u32, Suggest)>,
    /// The suggestions sent with the current revision, as (reading, text):
    /// a commit of one of the texts is a commit of its whole reading.
    offered: Vec<(String, String)>,
    /// The part of the reading that the neural lane verifies: the reading
    /// without keys that are not a kana yet. See [`lane_part`].
    lane_reading: String,
    /// Counts every change that makes what the neural lane has done for
    /// this connection worthless: another lane reading, another left
    /// context, secure input or late updates switched. What the lane does
    /// is tagged with it.
    generation: u64,
    /// What the neural lane found for the current generation.
    verified: Option<VerifiedResult>,
    /// The composition is text of the document made a composition again
    /// (protocol 4), until the reading changes.
    reconverted: Option<Reconverted>,
}

/// A composition that [`Request::Reconvert`] made from text of the
/// document.
struct Reconverted {
    /// The revision of the reading it made. A commit for it is learned from
    /// as a reconversion; any change of the reading ends it.
    revision: u32,
    /// The text that was in the document. Held only while the reconversion
    /// lasts; never logged, never learned from as such.
    original: String,
}

/// A conversion the neural lane has verified.
struct VerifiedResult {
    /// The conversion of the lane reading.
    candidate: tsubame_core::Candidate,
    /// When the frontend was first given it, if it was.
    told: Option<Instant>,
}

impl VerifiedResult {
    /// The verified conversion as it applies to the connection's reading
    /// at this moment: itself, or, when keys that are not a kana yet follow
    /// the part that was verified, the best conversion of the whole that
    /// starts with it. `None` if there is no such conversion.
    fn now(&self, lane_reading: &str, session: &mut Session) -> Option<tsubame_core::Candidate> {
        if session.reading() == lane_reading {
            return Some(self.candidate.clone());
        }
        session
            .candidates_with_prefix(&self.candidate.text, 1)
            .pop()
    }
}

/// The part of `reading` that the neural lane is asked about.
///
/// Keys that are not a kana yet (`pending`: the `k` of a `か` to come) are
/// part of the reading the dictionary lane converts, because the frontend
/// shows them, but the next key replaces them. Verifying them would be
/// work thrown away, and worse, it would end the verification of the kana
/// before them just when the user is typing fastest. They are left out: a
/// key that is not a kana yet leaves the lane to its work.
fn lane_part<'a>(reading: &'a str, pending: &str) -> &'a str {
    if pending.is_empty() {
        return reading;
    }
    // A lone `n` is in the reading as `ん` already: nothing to leave out.
    reading.strip_suffix(pending).unwrap_or(reading)
}

/// A connection as the rest of the host sees it.
pub(crate) struct Conn {
    pub id: u64,
    connection: Connection,
    /// Serialises frames written by the connection's own thread (replies)
    /// and by the late-update thread (pushes).
    writer: Mutex<()>,
    state: Mutex<State>,
    /// Copy of `State::revision` readable without the lock.
    revision: AtomicU32,
    /// Copy of `State::generation` readable without the lock.
    generation: AtomicU64,
    closed: AtomicBool,
    /// Whether the connection came through the sandboxed endpoint: an
    /// untrusted client (see [`crate::sandbox`]). Fixed for its lifetime.
    pub sandboxed: bool,
    /// The application a sandboxed connection counts against, once the
    /// client has been identified.
    application: OnceLock<Application>,
}

impl Conn {
    pub(crate) fn new(
        id: u64,
        connection: Connection,
        table: (u64, Arc<RomajiTable>),
        sandboxed: bool,
    ) -> Self {
        let (table_generation, table) = table;
        Conn {
            id,
            sandboxed,
            application: OnceLock::new(),
            connection,
            writer: Mutex::new(()),
            state: Mutex::new(State {
                version: None,
                core: None,
                table,
                table_generation,
                own_table: false,
                base: String::new(),
                left_context: String::new(),
                revision: 0,
                late: Want::NONE,
                secure: false,
                suggest: 0,
                suggest_settings: None,
                offered: Vec::new(),
                lane_reading: String::new(),
                generation: 0,
                verified: None,
                reconverted: None,
            }),
            revision: AtomicU32::new(0),
            generation: AtomicU64::new(0),
            closed: AtomicBool::new(false),
        }
    }

    pub(crate) fn peer_pid(&self) -> Option<u32> {
        self.connection.peer().pid
    }

    /// The application this sandboxed connection counts against, if known.
    pub(crate) fn application(&self) -> Option<Application> {
        self.application.get().copied()
    }

    /// Records the application; see [`Shared::admit_sandboxed`].
    pub(crate) fn set_application(&self, application: Application) {
        let _ = self.application.set(application);
    }

    /// Longest reading this connection may have, in bytes.
    fn max_reading_bytes(&self) -> usize {
        if self.sandboxed {
            sandbox::MAX_READING_BYTES
        } else {
            MAX_READING_BYTES
        }
    }

    /// Ends the connection and wakes its thread.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.connection.shutdown();
    }

    /// Whether work done for `revision` can no longer be used.
    pub(crate) fn is_stale(&self, revision: u32) -> bool {
        self.closed.load(Ordering::SeqCst) || self.revision.load(Ordering::SeqCst) != revision
    }

    /// Encodes and writes one frame. Returns false, and closes the
    /// connection, if that fails.
    pub(crate) fn send(&self, seq: u32, reply: &Reply, timeout: Duration) -> bool {
        let mut frame = Vec::new();
        if encode_reply(seq, reply, &mut frame).is_err() {
            self.close();
            return false;
        }
        let _guard = lock(&self.writer);
        if self.connection.write_all(&frame, timeout).is_err() {
            self.close();
            return false;
        }
        true
    }

    /// Writes one frame the frontend did not ask for, giving up after
    /// `timeout` in total. Unlike [`Conn::send`] this never waits behind a
    /// reply that the frontend is slow to read: the late-update thread
    /// serves every connection, and one frontend that does not read must
    /// not hold up the others. Returns false if nothing was sent.
    pub(crate) fn push(&self, reply: &Reply, timeout: Duration) -> bool {
        let mut frame = Vec::new();
        if encode_reply(PUSH_SEQ, reply, &mut frame).is_err() {
            return false;
        }
        let deadline = Instant::now() + timeout;
        let _guard = loop {
            match self.writer.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    if self.closed.load(Ordering::SeqCst) || Instant::now() >= deadline {
                        // The update is dropped; the connection is left to
                        // whoever is writing to it.
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        if self.connection.write_all(&frame, remaining).is_err() {
            // Part of the frame may be on the wire: the stream is no longer
            // usable.
            self.close();
            return false;
        }
        true
    }

    /// Whether the frontend has completed the handshake.
    fn greeted(&self) -> bool {
        self.state
            .lock()
            .map(|state| state.version.is_some())
            .unwrap_or(false)
    }

    /// Gives the frontend a moment to read the last reply and close its
    /// end, before this end is closed. Closing first can discard a reply
    /// the frontend has not read yet (a Windows pipe does), and the reply
    /// is how the frontend learns why it was refused.
    fn linger(&self, patience: Duration) {
        let deadline = Instant::now() + patience;
        let mut sink = [0u8; 512];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            match self.connection.read(&mut sink, Some(remaining)) {
                // Whatever else it sends is not looked at.
                Ok(n) if n > 0 => {}
                _ => return,
            }
        }
    }

    /// The late-update thread's re-search of this connection's reading.
    pub(crate) fn search(
        &self,
        revision: u32,
        prefix: &str,
        n: usize,
    ) -> Option<Vec<tsubame_core::Candidate>> {
        // A poisoned lock means a request panicked; the connection is being
        // closed and its state must not be touched.
        let mut state = self.state.lock().ok()?;
        if self.closed.load(Ordering::SeqCst) || state.revision != revision {
            return None;
        }
        let core = state.core.as_mut()?;
        Some(core.session.candidates_with_prefix(prefix, n))
    }

    /// Whether work done for `generation` can no longer be used.
    pub(crate) fn is_outdated(&self, generation: u64) -> bool {
        self.closed.load(Ordering::SeqCst) || self.generation.load(Ordering::SeqCst) != generation
    }

    /// Takes what the neural lane found for `generation`: keeps it for
    /// later requests and pushes it to the frontend, the verified
    /// conversion first and the dictionary's own candidates after it.
    /// `added` are the words the lane's lattice has that the dictionary
    /// does not; the connection's lattice gets them too, so that it can
    /// produce the verified conversion itself and so that a commit of it
    /// teaches the word. Returns false, doing nothing, if the connection
    /// has moved on.
    pub(crate) fn deliver_verified(
        &self,
        shared: &Shared,
        generation: u64,
        reading: &str,
        candidate: tsubame_core::Candidate,
        added: &[AddedWord],
    ) -> bool {
        let update = {
            let Ok(mut state) = self.state.lock() else {
                return false;
            };
            if self.closed.load(Ordering::SeqCst)
                || state.generation != generation
                || state.secure
                || shared.private_mode()
                || state.lane_reading != reading
            {
                return false;
            }
            let state = &mut *state;
            let want = state.late;
            let wanted = usize::from(want.candidates);
            let Some(core) = state.core.as_mut() else {
                return false;
            };
            for word in added {
                core.session
                    .add_word(word.start, word.end, &word.surface, word.class);
            }
            let mut verified = VerifiedResult {
                candidate,
                told: None,
            };
            let update = match verified.now(&state.lane_reading, &mut core.session) {
                Some(first) if wanted > 0 => {
                    let mut candidates = vec![to_wire(first.clone(), want.segments)];
                    candidates.extend(
                        core.session
                            .candidates(wanted)
                            .into_iter()
                            .filter(|other| other.text != first.text)
                            .take(wanted - 1)
                            .map(|other| to_wire(other, want.segments)),
                    );
                    let truncated = fit_candidates(&mut candidates, UPDATE_OVERHEAD);
                    Some(Reply::Update(Update {
                        revision: state.revision,
                        source: UpdateSource::Neural,
                        candidates,
                        truncated,
                        last: true,
                    }))
                }
                // Nothing to say about the reading as it is now; kept for
                // when the keys after the verified part are gone.
                _ => None,
            };
            // Told from before it is on the wire, not from after: the
            // frontend can answer an update the moment it has it, and a
            // commit that arrives then has to find the conversion told.
            // Recording it after the push left a gap in which such a commit
            // was not taken as a correction of what the frontend had.
            let told = update.as_ref().map(|_| Instant::now());
            verified.told = told;
            state.verified = Some(verified);
            update.map(|update| (update, told))
        };
        let Some((update, told)) = update else {
            return true;
        };
        // Checked again as late as possible; the frontend's client makes
        // the final decision, because the two can still cross on the wire.
        if self.is_outdated(generation) || !self.push(&update, shared.timeouts.push) {
            // Not told after all. (A connection that moved on has dropped
            // the result already.)
            if let Ok(mut state) = self.state.lock()
                && state.generation == generation
                && let Some(verified) = &mut state.verified
                && verified.told == told
            {
                verified.told = None;
            }
            return false;
        }
        true
    }
}

/// What handling one request produced.
struct Outcome {
    reply: Reply,
    /// A job for the late-update thread, if the request started a new
    /// revision that the frontend wants updates for.
    late: Option<LateRequest>,
}

struct LateRequest {
    revision: u32,
    reading: String,
    left_context: String,
    draft: Vec<tsubame_core::Candidate>,
    want: Want,
}

impl Outcome {
    fn reply(reply: Reply) -> Self {
        Outcome { reply, late: None }
    }

    fn error(code: ErrorCode) -> Self {
        Outcome::reply(Reply::Error(code))
    }
}

/// Keeps the end of `text`, at most `max` bytes, cut at a character
/// boundary.
fn tail(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

impl State {
    /// Starts a new revision. What the neural lane found, or is finding,
    /// is not affected: that depends on [`State::touch`].
    fn renumber(&mut self, conn: &Conn) -> u32 {
        // A reconversion lasts as long as the reading it made.
        self.reconverted = None;
        self.revision = self.revision.wrapping_add(1);
        conn.revision.store(self.revision, Ordering::SeqCst);
        self.revision
    }

    /// Marks everything the neural lane has done or is doing for this
    /// connection as outdated.
    fn touch(&mut self, conn: &Conn) {
        self.generation += 1;
        conn.generation.store(self.generation, Ordering::SeqCst);
        self.verified = None;
    }

    fn set_left_context(&mut self, conn: &Conn, text: &str) {
        let text = tail(text, MAX_CONTEXT_BYTES);
        if text == self.left_context {
            return;
        }
        self.left_context = text.to_string();
        if let Some(core) = &mut self.core {
            core.session.set_left_context(&self.left_context);
        }
        self.touch(conn);
    }

    /// Whether nothing of this connection may be kept: it is in secure
    /// input, or the user has private mode on.
    fn keeps_nothing(&self, shared: &Shared) -> bool {
        self.secure || shared.private_mode()
    }

    /// What the neural lane should look at in the connection's current
    /// state, if anything: a reading, of a frontend that wants updates and
    /// is not in secure input (or private mode).
    fn neural_request(&self, shared: &Shared) -> Option<NeuralRequest> {
        if self.late.candidates == 0 || self.keeps_nothing(shared) || self.lane_reading.is_empty() {
            return None;
        }
        Some(NeuralRequest {
            reading: self.lane_reading.clone(),
            position: self.core.as_ref()?.session.position(),
        })
    }

    /// Ends the composition: nothing typed, nothing to convert.
    fn clear_composition(&mut self, conn: &Conn) -> u32 {
        self.base.clear();
        self.offered.clear();
        if let Some(core) = &mut self.core {
            core.composer.clear();
            core.session.set_reading("");
        }
        self.lane_reading.clear();
        self.touch(conn);
        self.renumber(conn)
    }

    /// Takes the host's romaji table (the user's, or the built-in one) if
    /// it changed, unless the frontend gave the connection one of its own
    /// or keys are being composed with the old one: a table changes
    /// between words, never within one. Costs a load of the generation.
    fn follow_table(&mut self, shared: &Shared) {
        if self.own_table || shared.romaji.generation() == self.table_generation {
            return;
        }
        if self
            .core
            .as_ref()
            .is_some_and(|core| !core.composer.is_empty())
        {
            return;
        }
        let (generation, table) = shared.romaji.current();
        self.table_generation = generation;
        self.table = Arc::clone(&table);
        if let Some(core) = &mut self.core {
            core.composer = Composer::with_table(table);
        }
    }

    /// The core, created on first use; an error code if the engine cannot
    /// convert (yet).
    fn core(&mut self, shared: &Shared, conn: &Conn) -> Result<&mut Core, ErrorCode> {
        if self.core.is_none() {
            let mut session = match &*lock(&shared.engine) {
                Engine::Ready {
                    store: Some(store), ..
                } => Session::with_user_data(Arc::clone(&store.user)),
                Engine::Ready { dictionary, .. } => Session::new(Arc::clone(dictionary)),
                Engine::Warming => return Err(ErrorCode::NotReady),
                Engine::Failed => return Err(ErrorCode::EngineUnavailable),
            };
            session.set_private(self.keeps_nothing(shared));
            // A sandboxed client converts with what the user taught but
            // teaches nothing (see `crate::sandbox`).
            session.set_teaching(!conn.sandboxed);
            session.set_left_context(&self.left_context);
            self.core = Some(Core {
                composer: Composer::with_table(Arc::clone(&self.table)),
                session,
            });
        }
        Ok(self.core.as_mut().expect("the core was just created"))
    }

    /// Converts the current reading, starts a new revision and builds the
    /// reply for a request that changed the reading.
    fn composition(&mut self, shared: &Shared, conn: &Conn, want: Want) -> Outcome {
        let base = &self.base;
        let core = self.core.as_mut().expect("callers have created the core");
        let reading = format!("{base}{}", core.composer.reading());
        let kana = format!("{base}{}", core.composer.kana());
        let pending = core.composer.pending().to_string();

        core.session.set_reading(&reading);
        let draft = if want.candidates == 0 || reading.is_empty() {
            Vec::new()
        } else {
            core.session.candidates(usize::from(want.candidates))
        };
        let lane_reading = lane_part(&reading, &pending);
        if self.lane_reading != lane_reading {
            self.lane_reading.clear();
            self.lane_reading.push_str(lane_reading);
            self.touch(conn);
        }
        let revision = self.renumber(conn);
        // The best there is at this moment. For a new reading that is the
        // dictionary's draft; after a key that is not a kana yet (or when
        // such a key was taken back) it may already be what the neural
        // lane verified for the kana before it.
        let mut shown = draft.clone();
        if want.candidates > 0
            && let (Some(verified), Some(core)) = (&mut self.verified, &mut self.core)
            && let Some(first) = verified.now(&self.lane_reading, &mut core.session)
        {
            shown.retain(|other| other.text != first.text);
            shown.insert(0, first);
            shown.truncate(usize::from(want.candidates));
            verified.told.get_or_insert_with(Instant::now);
        }

        // Nothing of a sandboxed connection goes to another lane.
        let late = (self.late.candidates > 0
            && shared.late.is_some()
            && !reading.is_empty()
            && !conn.sandboxed)
            .then(|| LateRequest {
                revision,
                reading: reading.clone(),
                left_context: self.left_context.clone(),
                draft: draft.clone(),
                want: self.late,
            });
        let suggestions = self.suggestions(shared, &kana, &pending);
        let mut composition = Composition {
            revision,
            kana,
            pending,
            reading,
            candidates: shown
                .into_iter()
                .map(|c| to_wire(c, want.segments))
                .collect(),
            truncated: false,
            suggestions,
        };
        let overhead = composition_overhead(&composition);
        composition.truncated = fit_candidates(&mut composition.candidates, overhead);
        Outcome {
            reply: Reply::Composition(composition),
            late,
        }
    }

    /// The user's suggestion settings, read again only after a change.
    fn suggest_settings(&mut self, shared: &Shared) -> Suggest {
        let store = store(shared).ok();
        let generation = store
            .as_ref()
            .map_or(0, |store| store.settings.generation());
        if let Some((seen, settings)) = self.suggest_settings
            && seen == generation
        {
            return settings;
        }
        let settings = match &store {
            Some(store) => Suggest::read(|name| store.settings.get(name).map(|(value, ..)| value)),
            None => Suggest::default(),
        };
        self.suggest_settings = Some((generation, settings));
        settings
    }

    /// Suggestions for what the user has typed (`kana`, then keys that are
    /// not a kana yet), as the frontend can show them and the user's
    /// settings allow, and remembers them for the commit. None in secure
    /// input, and none while the user has private mode on: the same promise
    /// (nothing kept, nothing of the history shown), so not even the system
    /// dictionary's.
    fn suggestions(&mut self, shared: &Shared, kana: &str, pending: &str) -> Vec<Suggestion> {
        self.offered.clear();
        if self.suggest == 0 || self.keeps_nothing(shared) || kana.is_empty() {
            return Vec::new();
        }
        let settings = self.suggest_settings(shared);
        if !settings.show {
            return Vec::new();
        }
        let next = (!pending.is_empty()).then(|| self.table.next_kana(pending));
        let options = SuggestOptions {
            count: usize::from(settings.count.min(self.suggest)),
            min_chars: usize::from(settings.min_chars),
            history: settings.history,
            dictionary: settings.dictionary,
            ..SuggestOptions::default()
        };
        let Some(core) = self.core.as_mut() else {
            return Vec::new();
        };
        let suggestions: Vec<Suggestion> = core
            .session
            .suggest(kana, next.as_deref(), &options)
            .into_iter()
            .filter(|s| s.text.len().max(s.reading.len()) <= MAX_SUGGESTION_BYTES)
            .map(suggestion_to_wire)
            .collect();
        self.offered.extend(
            suggestions
                .iter()
                .map(|s| (s.reading.clone(), s.text.clone())),
        );
        suggestions
    }

    fn handle(&mut self, shared: &Shared, conn: &Conn, request: Request) -> Outcome {
        let version = match (&request, self.version) {
            (
                Request::Hello {
                    min_version,
                    max_version,
                },
                None,
            ) => {
                let version = (*max_version).min(PROTOCOL_VERSION);
                if version < (*min_version).max(MIN_PROTOCOL_VERSION) {
                    return Outcome::error(ErrorCode::VersionUnsupported);
                }
                self.version = Some(version);
                return Outcome::reply(Reply::HelloAck {
                    version,
                    state: shared.engine_state(),
                });
            }
            // A second handshake, or anything before the first.
            (Request::Hello { .. }, Some(_)) | (_, None) => {
                return Outcome::error(ErrorCode::HandshakeRequired);
            }
            (_, Some(version)) => version,
        };
        if conn.sandboxed && !sandbox::may(&request) {
            return Outcome::error(ErrorCode::NotPermitted);
        }
        if request.min_version() > version {
            // Not part of the version this connection agreed on.
            return Outcome::error(ErrorCode::Unsupported);
        }
        // Private mode may have been switched by another connection since
        // the last request: the session follows before it does anything.
        let keeps_nothing = self.keeps_nothing(shared);
        if let Some(core) = &mut self.core {
            core.session.set_private(keeps_nothing);
        }

        match request {
            Request::Hello { .. } => unreachable!("handled above"),
            Request::Status => {
                let dictionary_entries = match &*lock(&shared.engine) {
                    Engine::Ready { dictionary, .. } => dictionary.num_entries(),
                    _ => 0,
                };
                // A sandboxed client is not told how many others use the
                // host (which says when the user types elsewhere), and has
                // no late updates to be told about.
                let connections = if conn.sandboxed {
                    0
                } else {
                    shared.connection_count().min(usize::from(u16::MAX)) as u16
                };
                let late_updates_available = !conn.sandboxed
                    && (shared.late.is_some()
                        || shared
                            .neural
                            .as_ref()
                            .is_some_and(|lane| lane.is_available()));
                Outcome::reply(Reply::Status(Status {
                    state: shared.engine_state(),
                    protocol_version: version,
                    host_version: env!("CARGO_PKG_VERSION").to_string(),
                    dictionary_entries,
                    connections,
                    late_updates_available,
                }))
            }
            Request::NeuralStatus => Outcome::reply(Reply::NeuralStatus(
                shared
                    .neural
                    .as_ref()
                    .map(|lane| lane.status())
                    .unwrap_or_default(),
            )),
            Request::Input { keys, want } => {
                self.follow_table(shared);
                let base_len = self.base.len();
                let core = match self.core(shared, conn) {
                    Ok(core) => core,
                    Err(code) => return Outcome::error(code),
                };
                let before = core.composer.clone();
                core.composer.push_str(&keys);
                let reading = base_len + core.composer.reading().len();
                let preedit = base_len + core.composer.kana().len() + core.composer.pending().len();
                if reading.max(preedit) > conn.max_reading_bytes() {
                    core.composer = before;
                    return Outcome::error(ErrorCode::LimitExceeded);
                }
                self.composition(shared, conn, want)
            }
            Request::Backspace { want } => {
                let core = match self.core(shared, conn) {
                    Ok(core) => core,
                    Err(code) => return Outcome::error(code),
                };
                if !core.composer.backspace() {
                    self.base.pop();
                }
                self.composition(shared, conn, want)
            }
            Request::SetReading { reading, want } => {
                if reading.len() > conn.max_reading_bytes() {
                    return Outcome::error(ErrorCode::LimitExceeded);
                }
                let core = match self.core(shared, conn) {
                    Ok(core) => core,
                    Err(code) => return Outcome::error(code),
                };
                core.composer.clear();
                self.base = reading;
                self.composition(shared, conn, want)
            }
            Request::Candidates { want, prefix } => {
                if let Err(code) = self.core(shared, conn) {
                    return Outcome::error(code);
                }
                let core = self.core.as_mut().expect("the core was just created");
                let mut found = if want.candidates == 0 {
                    Vec::new()
                } else {
                    core.session
                        .candidates_with_prefix(&prefix, usize::from(want.candidates))
                };
                // The best there is at this moment: what the neural lane
                // verified for this reading, if it has and it fits what was
                // asked for.
                if want.candidates > 0
                    && let Some(verified) = &mut self.verified
                    && let Some(first) = verified.now(&self.lane_reading, &mut core.session)
                    && first.text.starts_with(&prefix)
                {
                    found.retain(|other| other.text != first.text);
                    found.insert(0, first);
                    found.truncate(usize::from(want.candidates));
                    verified.told.get_or_insert_with(Instant::now);
                }
                let mut candidates: Vec<Candidate> = found
                    .into_iter()
                    .map(|c| to_wire(c, want.segments))
                    .collect();
                let truncated = fit_candidates(&mut candidates, LIST_OVERHEAD);
                Outcome::reply(Reply::Candidates(CandidateList {
                    revision: self.revision,
                    candidates,
                    truncated,
                }))
            }
            Request::Commit { text } => {
                // A reconversion teaches only what the user changed in the
                // text (and nothing in secure input).
                if let Some(reconverted) = self.reconverted.take()
                    && reconverted.revision == self.revision
                    && let Some(core) = &mut self.core
                {
                    core.session
                        .commit_reconversion(&text, &reconverted.original);
                    self.left_context.clear();
                    self.left_context.push_str(core.session.left_context());
                    let revision = self.clear_composition(conn);
                    return Outcome::reply(Reply::Ack { revision });
                }
                match &mut self.core {
                    // The session learns from the commit (unless learning is
                    // off or the connection is in secure input), remembers
                    // the class of the last word, and extends its context.
                    Some(core) => {
                        // A suggestion the frontend was given is the
                        // conversion of its whole reading, not of the part
                        // typed: that is what is learned and remembered.
                        let suggested = self
                            .offered
                            .iter()
                            .find(|(reading, offered)| {
                                *offered == text && *reading != core.session.reading()
                            })
                            .map(|(reading, _)| reading.clone());
                        // If the frontend has had a verified conversion for
                        // long enough to have shown it, a commit of
                        // something else is a correction of that too.
                        let patience = shared.neural.as_ref().map(|lane| lane.shown_after());
                        let shown = self.verified.as_ref().and_then(|verified| {
                            let told = verified.told?;
                            if suggested.is_some() || told.elapsed() < patience? {
                                return None;
                            }
                            verified.now(&self.lane_reading, &mut core.session)
                        });
                        if let Some(reading) = suggested {
                            core.session.set_reading(&reading);
                        }
                        core.session
                            .commit_shown(&text, shown.as_ref().map(|shown| shown.text.as_str()));
                        self.left_context.clear();
                        self.left_context.push_str(core.session.left_context());
                    }
                    // Nothing was converted on this connection yet.
                    None if keeps_nothing => self.left_context.clear(),
                    None => {
                        let context = format!("{}{text}", self.left_context);
                        self.left_context = tail(&context, MAX_CONTEXT_BYTES).to_string();
                    }
                }
                let revision = self.clear_composition(conn);
                Outcome::reply(Reply::Ack { revision })
            }
            Request::UndoCommit => {
                if let Some(core) = &mut self.core
                    && core.session.undo_commit()
                {
                    self.left_context.clear();
                    self.left_context.push_str(core.session.left_context());
                    // What is before the cursor is not what it was.
                    self.touch(conn);
                }
                Outcome::reply(Reply::Ack {
                    revision: self.revision,
                })
            }
            Request::Phrases { fixed } => {
                let revision = self.revision;
                let core = match self.core(shared, conn) {
                    Ok(core) => core,
                    Err(code) => return Outcome::error(code),
                };
                let found = core.session.phrases(&fixed_of(&fixed));
                let mut list = PhraseList {
                    revision,
                    found: found.is_some(),
                    phrases: found
                        .unwrap_or_default()
                        .into_iter()
                        .map(|phrase| Phrase {
                            reading: phrase.reading,
                            text: phrase.text,
                        })
                        .collect(),
                };
                let size: usize = list.phrases.iter().map(phrase_len).sum();
                let fits = list.phrases.len() <= MAX_PHRASES
                    && PHRASE_LIST_OVERHEAD + size <= MAX_FRAME_LEN
                    && list
                        .phrases
                        .iter()
                        .all(|p| p.reading.len().max(p.text.len()) <= MAX_TEXT_BYTES);
                if !fits {
                    // Half a sentence in phrases is of no use to anyone.
                    list.phrases.clear();
                    return Outcome::error(ErrorCode::LimitExceeded);
                }
                Outcome::reply(Reply::Phrases(list))
            }
            Request::PhraseCandidates { fixed, count } => {
                let revision = self.revision;
                let core = match self.core(shared, conn) {
                    Ok(core) => core,
                    Err(code) => return Outcome::error(code),
                };
                let mut texts = if count == 0 {
                    Vec::new()
                } else {
                    core.session
                        .phrase_candidates(&fixed_of(&fixed), usize::from(count))
                };
                let truncated = fit_texts(&mut texts);
                Outcome::reply(Reply::Texts(TextList {
                    revision,
                    texts,
                    truncated,
                }))
            }
            Request::UserData => {
                let store = match store(shared) {
                    Ok(store) => Some(store),
                    // Not known yet: the data is loaded with the dictionary.
                    Err(ErrorCode::NotReady) => return Outcome::error(ErrorCode::NotReady),
                    Err(_) => None,
                };
                Outcome::reply(Reply::UserData(UserDataStatus {
                    available: store.is_some(),
                    learning: store.as_ref().is_some_and(|s| s.user.learning_enabled()),
                    secure_input: self.secure,
                    entries: store.as_ref().map_or(0, |s| count(s.user.entry_count())),
                    lessons: store.as_ref().map_or(0, |s| count(s.user.lesson_count())),
                }))
            }
            Request::SetLearning { on } => match store(shared) {
                Ok(store) => {
                    store.user.set_learning(on);
                    store.save_soon();
                    Outcome::reply(Reply::Ack {
                        revision: self.revision,
                    })
                }
                Err(code) => Outcome::error(code),
            },
            Request::ClearLearning => match store(shared) {
                Ok(store) => {
                    store.user.clear_learning();
                    // Forgotten on disk too, now rather than in a moment.
                    store.save_soon();
                    Outcome::reply(Reply::Ack {
                        revision: self.revision,
                    })
                }
                Err(code) => Outcome::error(code),
            },
            Request::AddEntry(entry) => {
                let store = match store(shared) {
                    Ok(store) => store,
                    Err(code) => return Outcome::error(code),
                };
                let entry = tsubame_core::UserEntry::with_comment(
                    &entry.reading,
                    &entry.word,
                    &entry.pos,
                    &entry.comment,
                );
                let added = match entry.and_then(|entry| store.user.add_entry(entry)) {
                    Ok(added) => added,
                    Err(EntryError::Full) => return Outcome::error(ErrorCode::DictionaryFull),
                    // The decoder has checked what the protocol requires of
                    // an entry; this is an entry of nothing but spaces.
                    Err(_) => return Outcome::error(ErrorCode::InvalidSetting),
                };
                // Saved at the saving thread's next turn: an import adds
                // thousands of entries, one request each.
                Outcome::reply(Reply::Count {
                    count: u32::from(added),
                })
            }
            Request::RemoveEntry { reading, word } => match store(shared) {
                Ok(store) => {
                    let removed = store.user.remove_entry(&reading, &word);
                    Outcome::reply(Reply::Count {
                        count: count(removed),
                    })
                }
                Err(code) => Outcome::error(code),
            },
            Request::ListEntries { start } => match store(shared) {
                Ok(store) => {
                    let all = store.user.entries();
                    let mut used = ENTRY_LIST_OVERHEAD;
                    let entries: Vec<UserEntry> = all
                        .iter()
                        .skip(start as usize)
                        .take(MAX_ENTRIES_PER_MESSAGE)
                        .map(|entry| UserEntry {
                            reading: entry.reading.clone(),
                            word: entry.word.clone(),
                            pos: entry.pos.clone(),
                            comment: entry.comment.clone(),
                        })
                        .take_while(|entry| {
                            used += entry_len(entry);
                            used <= MAX_FRAME_LEN
                        })
                        .collect();
                    Outcome::reply(Reply::Entries(EntryList {
                        total: count(all.len()),
                        start: start.min(count(all.len())),
                        entries,
                    }))
                }
                Err(code) => Outcome::error(code),
            },
            Request::Configure(Setting::Suggestions(count)) => {
                self.suggest = count;
                Outcome::reply(Reply::Ack {
                    revision: self.revision,
                })
            }
            Request::SuggestionStatus => {
                let stored = match store(shared) {
                    Ok(store) => Some(store),
                    // Not loaded yet: the history comes with the user data.
                    Err(ErrorCode::NotReady) => return Outcome::error(ErrorCode::NotReady),
                    Err(_) => None,
                };
                Outcome::reply(Reply::Suggestions(SuggestionStatus {
                    stored: stored.is_some(),
                    secure_input: self.secure,
                    history: stored.map_or(0, |s| count(s.user.history_count())),
                }))
            }
            Request::ForgetSuggestion { reading, text } => match store(shared) {
                Ok(store) => {
                    let removed = store.user.forget_history(&reading, &text);
                    if removed > 0 {
                        // Forgotten on disk too, now rather than in a moment.
                        store.save_soon();
                    }
                    Outcome::reply(Reply::Count {
                        count: count(removed),
                    })
                }
                Err(code) => Outcome::error(code),
            },
            Request::ClearHistory => match store(shared) {
                Ok(store) => {
                    store.user.clear_history();
                    store.save_soon();
                    Outcome::reply(Reply::Ack {
                        revision: self.revision,
                    })
                }
                Err(code) => Outcome::error(code),
            },
            Request::Configure(Setting::SecureInput(on)) => {
                if self.secure != on {
                    self.secure = on;
                    self.touch(conn);
                }
                let keeps_nothing = self.keeps_nothing(shared);
                if let Some(core) = &mut self.core {
                    core.session.set_private(keeps_nothing);
                }
                Outcome::reply(Reply::Ack {
                    revision: self.revision,
                })
            }
            Request::Cancel => {
                // A reconversion that is cancelled puts the text that was
                // there back, before the cursor: it is left context again,
                // as if committed, but it teaches nothing.
                if let Some(reconverted) = self.reconverted.take()
                    && reconverted.revision == self.revision
                    && !self.secure
                {
                    let context = format!("{}{}", self.left_context, reconverted.original);
                    self.set_left_context(conn, &context);
                }
                let revision = self.clear_composition(conn);
                Outcome::reply(Reply::Ack { revision })
            }
            Request::Reconvert { text, start, end } => {
                if let Err(code) = self.core(shared, conn) {
                    return Outcome::error(code);
                }
                // Whatever was being composed is given up.
                let revision = self.clear_composition(conn);
                let not_found = Outcome::reply(Reply::Reconversion(Reconversion {
                    revision,
                    ..Reconversion::default()
                }));
                let core = self.core.as_mut().expect("the core was just created");
                let Some((range, found)) =
                    core.session
                        .reconvert_in(&text, usize::from(start), usize::from(end))
                else {
                    return not_found;
                };
                let phrases: Vec<Phrase> = found
                    .phrases
                    .into_iter()
                    .map(|phrase| Phrase {
                        reading: phrase.reading,
                        text: phrase.text,
                    })
                    .collect();
                let size: usize = phrases.iter().map(phrase_len).sum();
                // A sandboxed connection's reading is shorter, however it
                // came about.
                let fits = found.reading.len() <= conn.max_reading_bytes()
                    && phrases.len() <= MAX_PHRASES
                    && RECONVERSION_OVERHEAD + size <= MAX_FRAME_LEN
                    && phrases
                        .iter()
                        .all(|p| p.reading.len().max(p.text.len()) <= MAX_TEXT_BYTES);
                if !fits {
                    // Nothing changes but the composition, given up above:
                    // the text before stays what the frontend last said.
                    core.session.set_reading("");
                    core.session.set_left_context(&self.left_context);
                    return Outcome::error(ErrorCode::LimitExceeded);
                }
                self.base = found.reading;
                // In secure input the text around is not kept, as a commit
                // there is not: the reconversion has no left context.
                if self.secure {
                    core.session.set_left_context("");
                }
                self.left_context.clear();
                self.left_context.push_str(core.session.left_context());
                let original: String = text.chars().skip(range.start).take(range.len()).collect();
                // The reading is new, and so is what is before it.
                self.touch(conn);
                let revision = self.renumber(conn);
                self.reconverted = Some(Reconverted { revision, original });
                Outcome::reply(Reply::Reconversion(Reconversion {
                    revision,
                    found: true,
                    // Within `text`, which has at most 2048 characters.
                    start: range.start as u16,
                    end: range.end as u16,
                    phrases,
                }))
            }
            Request::SetLeftContext { text } => {
                self.set_left_context(conn, &text);
                Outcome::reply(Reply::Ack {
                    revision: self.revision,
                })
            }
            Request::Configure(Setting::LateUpdates(want)) => {
                if self.late != want {
                    self.late = want;
                    self.touch(conn);
                }
                Outcome::reply(Reply::Ack {
                    revision: self.revision,
                })
            }
            Request::Configure(Setting::RomajiTable(text)) => {
                let table = if text.is_empty() {
                    // The user's table, or the built-in one.
                    let (generation, table) = shared.romaji.current();
                    self.table_generation = generation;
                    self.own_table = false;
                    table
                } else {
                    match RomajiTable::from_tsv(&text) {
                        Ok(table) => {
                            self.own_table = true;
                            Arc::new(table)
                        }
                        Err(_) => return Outcome::error(ErrorCode::InvalidSetting),
                    }
                };
                self.table = Arc::clone(&table);
                if let Some(core) = &mut self.core {
                    core.composer = Composer::with_table(table);
                }
                let revision = self.clear_composition(conn);
                Outcome::reply(Reply::Ack { revision })
            }
            Request::GetSetting { name } => {
                let (value, user_set, generation) = match store(shared) {
                    Ok(store) => match store.settings.get(&name) {
                        Some(found) => found,
                        None => return Outcome::error(ErrorCode::Unsupported),
                    },
                    Err(ErrorCode::NotReady) => return Outcome::error(ErrorCode::NotReady),
                    // A host that keeps no user data (an elevated one, for
                    // one) has the defaults, and they never change.
                    Err(_) => match tsubame_ipc::settings::spec(&name) {
                        Some(spec) => (spec.default.to_string(), false, 0),
                        None => return Outcome::error(ErrorCode::Unsupported),
                    },
                };
                Outcome::reply(Reply::Setting(SettingValue {
                    generation,
                    user_set,
                    value,
                }))
            }
            Request::SetSetting { name, value } => {
                let store = match store(shared) {
                    Ok(store) => store,
                    Err(code) => return Outcome::error(code),
                };
                // A romaji table is refused unless it can be typed with.
                if name == ROMAJI_TABLE
                    && !value.is_empty()
                    && crate::romaji::user_table(&value).is_err()
                {
                    return Outcome::error(ErrorCode::InvalidSetting);
                }
                match store.settings.set(&name, &value) {
                    Ok(()) => {
                        if name == ROMAJI_TABLE {
                            // Checked above; the built-in table otherwise.
                            let _ = shared.romaji.follow(&store.settings);
                        }
                        // Private mode applies to this connection at once;
                        // the others follow at their next request.
                        let keeps_nothing = self.keeps_nothing(shared);
                        if let Some(core) = &mut self.core {
                            core.session.set_private(keeps_nothing);
                        }
                        // On disk now rather than at the next turn.
                        store.save_soon();
                        Outcome::reply(Reply::Ack {
                            revision: self.revision,
                        })
                    }
                    Err(Refused::Unknown) => Outcome::error(ErrorCode::Unsupported),
                    Err(Refused::Invalid(_)) => Outcome::error(ErrorCode::InvalidSetting),
                }
            }
        }
    }
}

/// The user's data, or the error that says the host keeps none.
fn store(shared: &Shared) -> Result<Arc<Store>, ErrorCode> {
    match &*lock(&shared.engine) {
        Engine::Ready {
            store: Some(store), ..
        } => Ok(Arc::clone(store)),
        Engine::Ready { store: None, .. } => Err(ErrorCode::UserDataUnavailable),
        Engine::Warming => Err(ErrorCode::NotReady),
        Engine::Failed => Err(ErrorCode::EngineUnavailable),
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn fixed_of(fixed: &[FixedPhrase]) -> Vec<tsubame_core::FixedPhrase<'_>> {
    fixed
        .iter()
        .map(|phrase| tsubame_core::FixedPhrase {
            chars: usize::from(phrase.chars),
            text: phrase.text.as_deref(),
        })
        .collect()
}

/// How long a refused frontend is given to read the refusal.
const LINGER: Duration = Duration::from_millis(200);

/// What to do after one frame.
enum Next {
    Continue,
    Close(CloseReason),
}

fn handle_frame(shared: &Shared, conn: &Arc<Conn>, body: &[u8]) -> Next {
    let (seq, request) = match decode_request(body) {
        Ok(decoded) => decoded,
        // Unknown but well-formed: say so and carry on, so that a newer
        // frontend can probe for features.
        Err(DecodeError::UnknownType { seq, .. } | DecodeError::UnknownSetting { seq }) => {
            if !conn.greeted() {
                // Probing is for frontends that have said hello.
                let code = ErrorCode::HandshakeRequired;
                conn.send(seq, &Reply::Error(code), shared.timeouts.reply);
                return Next::Close(CloseReason::Refused(code));
            }
            return if conn.send(
                seq,
                &Reply::Error(ErrorCode::Unsupported),
                shared.timeouts.reply,
            ) {
                Next::Continue
            } else {
                Next::Close(CloseReason::WriteFailed)
            };
        }
        Err(_) => {
            // The sequence number of a message that does not decode is not
            // trustworthy either; the reply uses zero.
            conn.send(
                0,
                &Reply::Error(ErrorCode::InvalidMessage),
                shared.timeouts.reply,
            );
            return Next::Close(CloseReason::Malformed);
        }
    };

    // The state lock is released before anything is written, so a frontend
    // that reads slowly never holds up the late-update thread's searches.
    let (outcome, neural) = {
        let Ok(mut state) = conn.state.lock() else {
            return Next::Close(CloseReason::Panicked);
        };
        let before = state.generation;
        let outcome = catch_unwind(AssertUnwindSafe(|| state.handle(shared, conn, request)));
        if outcome.is_err() {
            // Marked before the lock is released, so that the late-update
            // thread never searches a half-updated session.
            conn.closed.store(true, Ordering::SeqCst);
        }
        // Something changed that the neural lane's work depends on: what
        // it is doing for this connection is to be dropped, and what it
        // should do instead is this.
        let neural = (outcome.is_ok()
            && shared.neural.is_some()
            && !conn.sandboxed
            && state.generation != before)
            .then(|| (state.generation, state.neural_request(shared)));
        (outcome, neural)
    };
    let Ok(outcome) = outcome else {
        // The composition state may be half-updated; drop the connection so
        // that the frontend starts again with a clean one.
        conn.send(
            seq,
            &Reply::Error(ErrorCode::Internal),
            shared.timeouts.reply,
        );
        return Next::Close(CloseReason::Panicked);
    };

    if !conn.send(seq, &outcome.reply, shared.timeouts.reply) {
        return Next::Close(CloseReason::WriteFailed);
    }
    if let Reply::Error(code) = outcome.reply
        && code.is_fatal()
    {
        return Next::Close(CloseReason::Refused(code));
    }
    if let (Some(late), Some(lane)) = (outcome.late, &shared.late) {
        lane.schedule(JobSpec {
            conn: Arc::clone(conn),
            revision: late.revision,
            reading: late.reading,
            left_context: late.left_context,
            draft: late.draft,
            want: late.want,
        });
    }
    // After the reply is on its way: the frontend does not wait for this.
    if let (Some((generation, request)), Some(lane)) = (neural, &shared.neural) {
        lane.submit(shared, conn, generation, request);
    }
    Next::Continue
}

/// Body of a connection's thread.
pub(crate) fn serve(shared: &Shared, conn: &Arc<Conn>) {
    let reason = read_loop(shared, conn);
    if matches!(
        reason,
        CloseReason::Refused(_) | CloseReason::Malformed | CloseReason::Panicked
    ) {
        // An error reply has just been written.
        conn.linger(LINGER);
    }
    conn.close();
    if let Some(lane) = &shared.neural {
        lane.forget(conn.id);
    }
    shared.remove_connection(conn.id);
    shared.emit(&Event::ConnectionClosed {
        id: conn.id,
        reason,
    });
}

/// Waits until a sandboxed connection may make its next request. Returns
/// false if the connection or the host closed meanwhile.
fn pace(shared: &Shared, conn: &Conn, budget: &mut Budget) -> bool {
    loop {
        if conn.closed.load(Ordering::SeqCst) || shared.is_stopping() {
            return false;
        }
        let wait = budget.wait(Instant::now());
        if wait.is_zero() {
            return true;
        }
        // In steps, so that closing the connection is noticed.
        std::thread::sleep(wait.min(Duration::from_millis(50)));
    }
}

fn read_loop(shared: &Shared, conn: &Arc<Conn>) -> CloseReason {
    let mut frames = FrameBuffer::new();
    let mut chunk = vec![0u8; 8 * 1024];
    let opened = Instant::now();
    let mut greeted = false;
    let mut announced = false;
    let mut budget = conn.sandboxed.then(|| Budget::new(opened));
    // When the frame currently being received must be complete.
    let mut frame_deadline: Option<Instant> = None;

    loop {
        // An idle connection may wait for ever; one that owes a handshake or
        // the rest of a frame may not.
        let deadline = if greeted {
            frame_deadline
        } else {
            Some(opened + shared.timeouts.handshake)
        };
        let timeout = match deadline {
            None => None,
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return if greeted {
                        CloseReason::Stalled
                    } else {
                        CloseReason::HandshakeTimeout
                    };
                }
                Some(remaining)
            }
        };
        let n = match conn.connection.read(&mut chunk, timeout) {
            Ok(0) => {
                return if shared.is_stopping() {
                    CloseReason::Shutdown
                } else {
                    CloseReason::PeerClosed
                };
            }
            Ok(n) => n,
            Err(e) => {
                return match e.kind() {
                    std::io::ErrorKind::TimedOut if greeted => CloseReason::Stalled,
                    std::io::ErrorKind::TimedOut => CloseReason::HandshakeTimeout,
                    std::io::ErrorKind::PermissionDenied => {
                        shared.count_rejected();
                        CloseReason::PeerRejected("the client failed the identity check")
                    }
                    _ => CloseReason::ReadFailed,
                };
            }
        };
        if !announced {
            // On Windows the frontend's identity is only confirmed by the
            // first successful read, so the connection is announced here.
            announced = true;
            if conn.sandboxed {
                // Only now is it known which application it belongs to.
                let application = Application::of(conn.connection.peer());
                if !shared.admit_sandboxed(conn, application) {
                    shared.emit(&Event::SandboxedLimit {
                        limit: "connections of one sandboxed application",
                    });
                    return CloseReason::TooMany;
                }
                shared.emit(&Event::SandboxedConnectionOpened {
                    id: conn.id,
                    pid: conn.peer_pid(),
                });
            } else {
                shared.emit(&Event::ConnectionOpened {
                    id: conn.id,
                    pid: conn.peer_pid(),
                });
            }
        }
        frames.extend(&chunk[..n]);
        let mut completed_a_frame = false;
        loop {
            let body = match frames.next_frame() {
                Ok(Some(body)) => body,
                Ok(None) => break,
                Err(_) => {
                    conn.send(
                        0,
                        &Reply::Error(ErrorCode::InvalidMessage),
                        shared.timeouts.reply,
                    );
                    return CloseReason::Malformed;
                }
            };
            completed_a_frame = true;
            if let Some(budget) = &mut budget
                && !pace(shared, conn, budget)
            {
                return if shared.is_stopping() {
                    CloseReason::Shutdown
                } else {
                    CloseReason::PeerClosed
                };
            }
            let started = Instant::now();
            let next = handle_frame(shared, conn, body);
            if let Some(budget) = &mut budget {
                budget.charge(Instant::now(), started.elapsed());
            }
            match next {
                // Only frames of a frontend that has said hello get this
                // far, so the handshake deadline no longer applies.
                Next::Continue => greeted = true,
                Next::Close(reason) => return reason,
            }
        }
        if !frames.has_partial_frame() {
            frame_deadline = None;
        } else if completed_a_frame || frame_deadline.is_none() {
            // The clock for a frame starts when its first bytes arrive and
            // is not extended by later ones, so trickling bytes does not
            // help.
            frame_deadline = Some(Instant::now() + shared.timeouts.frame);
        }
    }
}

impl Shared {
    pub(crate) fn engine_state(&self) -> EngineState {
        match &*lock(&self.engine) {
            Engine::Warming => EngineState::Warming,
            Engine::Ready { .. } => EngineState::Ready,
            Engine::Failed => EngineState::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_the_end_at_a_character_boundary() {
        assert_eq!(tail("abc", 10), "abc");
        assert_eq!(tail("abcdef", 3), "def");
        // Each kana is three bytes; a cut inside one moves forward.
        assert_eq!(tail("あいう", 4), "う");
        assert_eq!(tail("あいう", 6), "いう");
        assert_eq!(tail("あいう", 0), "");
    }
}
