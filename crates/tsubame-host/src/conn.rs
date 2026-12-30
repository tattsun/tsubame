//! One connection: reading frames, handling requests, writing replies.
//!
//! Each connection has its own thread, its own composition state and its own
//! settings. Nothing a frontend sends can reach the composition of another
//! connection. What connections share are the read-only dictionary, the
//! late-update thread, the neural lane and its measured speed, the user's
//! settings (the romaji table and private mode among them), and the user's
//! own data: the user dictionary and what commits have taught, which every
//! connection of the user converts with.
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

use std::borrow::Cow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use tsubame_core::live::{Decided, Live, Order, Pending, State as Shown};
use tsubame_core::{AddedWord, Composer, EntryError, Made, RomajiTable, Session, SuggestOptions};
use tsubame_ipc::proto::codec::{
    DecodeError, ENTRY_LIST_OVERHEAD, LIST_OVERHEAD, PHRASE_LIST_OVERHEAD, RECONVERSION_OVERHEAD,
    UPDATE_OVERHEAD, composition_overhead, decode_request, display_len, encode_reply, entry_len,
    fit_candidates, fit_page, fit_texts, phrase_len,
};
use tsubame_ipc::proto::frame::FrameBuffer;
use tsubame_ipc::proto::{
    Candidate, CandidateList, Composition, Display, DisplayPiece, Edit, EngineState, EntryList,
    ErrorCode, FixedPhrase, MAX_CONTEXT_BYTES, MAX_ENTRIES_PER_MESSAGE, MAX_FRAME_LEN, MAX_LISTED,
    MAX_PHRASES, MAX_READING_BYTES, MAX_SUGGESTION_BYTES, MAX_TEXT_BYTES, MIN_PROTOCOL_VERSION,
    MODEL_CHANGED_VERSION, PROTECTIONS_VERSION, PROTOCOL_VERSION, PUSH_SEQ, Phrase, PhraseList,
    PieceState, Reconversion, Reply, Request, Segment, Setting, SettingValue, Status, Suggestion,
    SuggestionSource, SuggestionStatus, TextList, TextPage, UNSURE_VERSION, Update, UpdateSource,
    UserDataStatus, UserEntry, Want,
};
use tsubame_ipc::settings::{ROMAJI_TABLE, Suggest};
use tsubame_ipc::transport::Connection;
use tsubame_neural::Verified;

use crate::event::{CloseReason, Event};
use crate::late::JobSpec;
use crate::live::{Chosen, Composing, Marks, in_our_width};
use crate::neural::{LiveOrder, NeuralRequest};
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

/// Most bytes of text that the list a connection pages through holds
/// (protocol 8): with its first page (64 KiB at most, a frame), the rest
/// gets at least as much again. Only the list of a long phrase reaches it;
/// that of `こう`, the longest of a single word, is under 3 KiB.
pub(crate) const MAX_LIST_BYTES: usize = 128 * 1024;

/// The list of a phrase that a connection pages through with
/// [`Request::PhrasePage`]: one per connection, for one revision.
///
/// It holds what was sent first, and once a later page is asked for, the
/// rest of the phrase's list after it: the texts the first page did not
/// have, in the whole list's order, up to [`MAX_LISTED`] and
/// [`MAX_LIST_BYTES`]. What the frontend shows never changes under it: a
/// lesson learned on another connection in between moves nothing that was
/// sent, and the rest comes from the state at the time it is asked for.
struct Paged {
    revision: u32,
    /// The request's phrases, compared as they are.
    fixed: Vec<FixedPhrase>,
    /// How many the first page asked for: the whole list is searched at
    /// least as widely, so that the two agree.
    first: usize,
    texts: Vec<String>,
    /// `texts` is the whole list.
    whole: bool,
}

impl Paged {
    /// Adds the rest of the list, `all` of it as the session now has it,
    /// after what is there: what is not there yet, in its order.
    fn complete(&mut self, all: Vec<String>) {
        let mut bytes: usize = self.texts.iter().map(String::len).sum();
        let mut seen: std::collections::HashSet<String> = self.texts.iter().cloned().collect();
        for text in all {
            if self.texts.len() >= MAX_LISTED {
                break;
            }
            if text.is_empty() || text.len() > MAX_TEXT_BYTES || seen.contains(&text) {
                continue;
            }
            if bytes + text.len() > MAX_LIST_BYTES {
                break;
            }
            bytes += text.len();
            seen.insert(text.clone());
            self.texts.push(text);
        }
        self.whole = true;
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
    /// The connection came through the sandboxed endpoint (as
    /// [`Conn::sandboxed`]).
    sandboxed: bool,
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
    /// The user is at work on the conversion of the current generation: has
    /// opened a phrase's list or moved where a phrase ends. The frontends
    /// show no update after that.
    updates_over: bool,
    /// The user has pressed Space on the current generation: the frontend
    /// has a conversion on screen, and replaces it with an update.
    converting: bool,
    /// A result for the current generation waits for the one after it; see
    /// [`Delivery::Later`].
    withheld: bool,
    /// The live conversion of the current composition (protocol 7): from
    /// its first [`Request::Edit`] until it ends.
    live: Option<Composing>,
    /// The kana after the caret, in a composition edited with
    /// [`Request::Edit`]. Always empty otherwise.
    after: String,
    /// The composition is text of the document made a composition again
    /// (protocol 4), until the reading changes.
    reconverted: Option<Reconverted>,
    /// The list being paged through (protocol 8), until the reading
    /// changes.
    paged: Option<Paged>,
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
    /// Whether the text may become left context when the reconversion is
    /// cancelled: not if it was read in secure input or private mode, even
    /// if that is switched off by then.
    may_keep: bool,
}

/// What the neural lane found for a reading.
pub(crate) struct Found {
    pub(crate) candidate: tsubame_core::Candidate,
    /// The words the lane's lattice has for it that the dictionary does not.
    pub(crate) added: Vec<AddedWord>,
}

/// What became of a result ([`Conn::deliver_verified`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// The connection has it.
    Done,
    /// Not now: the user is looking at a conversion, which is to change once
    /// and not twice. The lane hands it over again when it is the last.
    Later,
    /// It is of no use to the connection, which has moved on.
    Refused,
}

/// A conversion the neural lane has verified.
struct VerifiedResult {
    /// The conversion of the lane reading.
    candidate: tsubame_core::Candidate,
    /// When the frontend was first given it, if it was.
    told: Option<Instant>,
    /// The result it replaced, which the frontend had been given before: a
    /// verification that was not done when its time was used up has two.
    earlier: Option<Box<VerifiedResult>>,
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

    /// The verified conversion that the user had on screen when they
    /// committed `text`, if they had one.
    ///
    /// That is the one that says `text`: a commit of what was shown, even
    /// if the next result crossed it on the wire or came too late to be
    /// shown. Otherwise, and for a text `chosen` from a list over the
    /// newest, it is the newest that has been there for `patience`.
    fn on_screen(
        &self,
        text: &str,
        chosen: bool,
        patience: Duration,
        lane_reading: &str,
        session: &mut Session,
    ) -> Option<String> {
        let told: Vec<(Instant, String)> =
            std::iter::successors(Some(self), |result| result.earlier.as_deref())
                .filter_map(|result| Some((result.told?, result.now(lane_reading, session)?.text)))
                .collect();
        let accepted = if chosen { told.get(..1)? } else { &told };
        accepted
            .iter()
            .find(|(_, shown)| shown == text)
            .or_else(|| {
                told.iter()
                    .find(|(at, shown)| at.elapsed() >= patience || shown == text)
            })
            .map(|(_, shown)| shown.clone())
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
    /// The revision of the last reply written. A display is not pushed for
    /// a revision whose reply is not on the wire yet: the frontend would
    /// take the push for one of an older composition and drop it.
    replied: AtomicU32,
    closed: AtomicBool,
    /// Whether the connection came through the sandboxed endpoint, or is
    /// [`Conn::outside`]: an untrusted client (see [`crate::sandbox`]).
    /// Fixed for its lifetime.
    pub sandboxed: bool,
    /// Whether the connection came through the socket of a host that
    /// answers it only with its status ([`crate::HostOptions::socket_status_only`]):
    /// held to the rules of a sandboxed connection, and allowed less still
    /// ([`sandbox::may_from_outside`]).
    pub outside: bool,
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
        outside: bool,
    ) -> Self {
        let (table_generation, table) = table;
        Conn {
            id,
            sandboxed,
            outside,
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
                sandboxed,
                suggest: 0,
                suggest_settings: None,
                offered: Vec::new(),
                lane_reading: String::new(),
                generation: 0,
                verified: None,
                updates_over: false,
                converting: false,
                withheld: false,
                live: None,
                after: String::new(),
                reconverted: None,
                paged: None,
            }),
            revision: AtomicU32::new(0),
            generation: AtomicU64::new(0),
            replied: AtomicU32::new(0),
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

    /// What this connection may be sent of `reply`: all of it, or for a
    /// sandboxed connection the reply without what would tell where its
    /// candidates come from ([`sandbox::neutral`]). Every frame goes
    /// through here.
    fn told<'a>(&self, reply: &'a Reply) -> Cow<'a, Reply> {
        if self.sandboxed {
            sandbox::neutral(reply)
        } else {
            Cow::Borrowed(reply)
        }
    }

    /// Encodes and writes one frame. Returns false, and closes the
    /// connection, if that fails.
    pub(crate) fn send(&self, seq: u32, reply: &Reply, timeout: Duration) -> bool {
        let mut frame = Vec::new();
        if encode_reply(seq, &self.told(reply), &mut frame).is_err() {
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
        if encode_reply(PUSH_SEQ, &self.told(reply), &mut frame).is_err() {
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

    /// Whether another result for `generation` would be shown.
    pub(crate) fn takes_updates(&self, generation: u64) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.generation == generation && !state.updates_over)
    }

    /// Takes what the neural lane found for `generation`: keeps it for
    /// later requests and pushes it to the frontend, the verified
    /// conversion first and the dictionary's own candidates after it. The
    /// connection's lattice gets the words that were added in the lane's,
    /// so that it can produce the verified conversion itself and so that a
    /// commit of it teaches the word.
    ///
    /// The lane does this once for a generation, or twice: first with a
    /// result that it goes on to look into (not `last`), and then with the
    /// last one, if that is another. The second replaces the first, unless
    /// the user is at work on the conversion by then: a frontend shows no
    /// update any more, and what it was told first is still what the user
    /// sees.
    ///
    /// After Space a conversion on screen changes once at the most. So a
    /// first result that comes after Space is not taken
    /// ([`Delivery::Later`]): the last one alone is shown.
    pub(crate) fn deliver_verified(
        &self,
        shared: &Shared,
        generation: u64,
        reading: &str,
        found: &Found,
        last: bool,
    ) -> Delivery {
        let update = {
            let Ok(mut state) = self.state.lock() else {
                return Delivery::Refused;
            };
            if self.closed.load(Ordering::SeqCst)
                || state.generation != generation
                || state.secure
                || shared.private_mode()
                || state.lane_reading != reading
            {
                return Delivery::Refused;
            }
            let state = &mut *state;
            if !last && state.converting && !state.updates_over {
                state.withheld = true;
                return Delivery::Later;
            }
            let told = |earlier: &mut VerifiedResult| earlier.told.is_some();
            if state.updates_over && (state.withheld || state.verified.as_mut().is_some_and(told)) {
                return Delivery::Refused;
            }
            let earlier = state.verified.take_if(told);
            let want = state.late;
            let wanted = usize::from(want.candidates);
            let Some(core) = state.core.as_mut() else {
                return Delivery::Refused;
            };
            for word in &found.added {
                core.session
                    .add_word(word.start, word.end, &word.surface, word.class);
            }
            let mut verified = VerifiedResult {
                candidate: found.candidate.clone(),
                told: None,
                earlier: earlier.map(Box::new),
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
                        last,
                    }))
                }
                // Nothing to say about the reading as it is now; kept for
                // when the keys after the verified part are gone.
                _ => None,
            };
            // Told from before it is on the wire, not from after: the
            // frontend can answer an update the moment it has it, and a
            // commit that arrives then has to find the conversion told, or
            // it is not taken as a correction of what the frontend had.
            let told = update.as_ref().map(|_| Instant::now());
            verified.told = told;
            state.verified = Some(verified);
            update.map(|update| (update, told))
        };
        let Some((update, told)) = update else {
            return Delivery::Done;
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
                if let Some(earlier) = verified.earlier.take() {
                    *verified = *earlier;
                }
            }
            return Delivery::Refused;
        }
        Delivery::Done
    }

    /// Takes a result the neural lane found for a live composition's
    /// order: the display policy uses it as far as it still applies to the
    /// reading, which may have changed since. A changed display is pushed
    /// by the live thread. Returns false if the connection has moved on to
    /// another composition (or context) since the order.
    pub(crate) fn deliver_live(
        self: &Arc<Self>,
        shared: &Shared,
        generation: u64,
        verified: &Verified,
    ) -> bool {
        let (changed, wake, order) = {
            let Ok(mut state) = self.state.lock() else {
                return false;
            };
            if self.closed.load(Ordering::SeqCst)
                || state.generation != generation
                || state.keeps_nothing(shared)
            {
                return false;
            }
            let state = &mut *state;
            let (Some(core), Some(composing)) = (state.core.as_mut(), state.live.as_mut()) else {
                return false;
            };
            if let Some(took) = composing.answered(verified.revision, Instant::now()) {
                shared.live.answered(took);
            }
            let Some(policy) = composing.policy.as_mut() else {
                return false;
            };
            let Some(verification) = verified.verification() else {
                return false;
            };
            verified.admit_into(&mut core.session);
            let step = policy.verified(shared.live.now(), &mut core.session, &verification);
            composing.wake = step.wake;
            let order = step
                .verify
                .map(|order| lane_request(&core.session, composing, order));
            (step.changed, step.wake, order)
        };
        if changed {
            shared.live.schedule(self, Instant::now());
        }
        if let Some(at) = wake {
            shared.live.schedule(self, shared.live.instant(at));
        }
        if let (Some(request), Some(lane)) = (order, &shared.neural) {
            lane.submit(shared, self, generation, Some(request));
        }
        true
    }

    /// The live thread's turn for this connection: the policy's timer, if
    /// it is due (if not, it is asked for again), and a push of the display
    /// if it is not what the frontend was last sent.
    pub(crate) fn live_wake(self: &Arc<Self>, shared: &Shared) {
        let (push, wake, order) = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if self.closed.load(Ordering::SeqCst) {
                return;
            }
            let generation = state.generation;
            let keeps_nothing = state.keeps_nothing(shared);
            let state = &mut *state;
            let (Some(core), Some(composing)) = (state.core.as_mut(), state.live.as_mut()) else {
                return;
            };
            let now = shared.live.now();
            let mut wake = composing.wake;
            let mut order = None;
            if let Some(policy) = composing.policy.as_mut()
                && composing.wake.is_some_and(|at| at <= now)
            {
                // Private mode switched on since the last key: nothing
                // more goes to the model, and nothing is waited for.
                if keeps_nothing && policy.verification() {
                    composing.ordered.clear();
                    policy.set_verification(false);
                }
                let step = policy.tick(now, &mut core.session);
                composing.wake = step.wake;
                wake = step.wake;
                order = step
                    .verify
                    .map(|order| (generation, lane_request(&core.session, composing, order)));
            }
            let push = if state.revision != self.replied.load(Ordering::SeqCst) {
                // The reply for this revision is still on its way; its
                // thread asks again once it is written.
                if let Some(composing) = state.live.as_mut() {
                    composing.deferred = true;
                }
                None
            } else {
                state.display_to_push()
            };
            (push, wake, order)
        };
        if let Some(display) = push {
            self.push(&Reply::Display(display), shared.timeouts.push);
        }
        if let Some(at) = wake {
            shared.live.schedule(self, shared.live.instant(at));
        }
        if let (Some((generation, request)), Some(lane)) = (order, &shared.neural) {
            lane.submit(shared, self, generation, Some(request));
        }
    }

    /// After a reply was written: a push that was held back for it is due
    /// now.
    fn replied(self: &Arc<Self>, shared: &Shared, revision: u32) {
        self.replied.store(revision, Ordering::SeqCst);
        let deferred = self.state.lock().is_ok_and(|mut state| {
            state
                .live
                .as_mut()
                .is_some_and(|composing| std::mem::take(&mut composing.deferred))
        });
        if deferred {
            shared.live.schedule(self, Instant::now());
        }
    }
}

/// The neural lane's request for a live composition's order.
fn lane_request(session: &Session, composing: &mut Composing, order: Order) -> NeuralRequest {
    composing.ordered(order.revision, Instant::now());
    NeuralRequest {
        reading: session.reading(),
        position: session.position(),
        live: Some(LiveOrder {
            revision: order.revision,
            locked: order.locked,
            interrupt: order.interrupt,
            budget: order.budget,
            doubts: composing.unsure,
        }),
    }
}

/// The revision a reply carries, if it carries one.
fn revision_of(reply: &Reply) -> Option<u32> {
    match reply {
        Reply::Composition(composition) => Some(composition.revision),
        Reply::Candidates(list) => Some(list.revision),
        Reply::Ack { revision } => Some(*revision),
        Reply::Phrases(list) => Some(list.revision),
        Reply::Texts(list) => Some(list.revision),
        Reply::Display(display) => Some(display.revision),
        _ => None,
    }
}

fn piece_state(state: Shown) -> PieceState {
    match state {
        Shown::Kana => PieceState::Kana,
        Shown::Draft => PieceState::Draft,
        Shown::Verified => PieceState::Verified,
        Shown::Manual => PieceState::Manual,
    }
}

/// What handling one request produced.
struct Outcome {
    reply: Reply,
    /// A job for the late-update thread, if the request started a new
    /// revision that the frontend wants updates for.
    late: Option<LateRequest>,
    /// What a live composition's policy asked for: a verification (with
    /// the generation it is for) and a wake-up.
    live: Option<LiveFollowUp>,
}

struct LiveFollowUp {
    order: Option<(u64, NeuralRequest)>,
    wake: Option<Duration>,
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
        Outcome {
            reply,
            late: None,
            live: None,
        }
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
        // A reconversion lasts as long as the reading it made, and so does
        // a list being paged through.
        self.reconverted = None;
        self.paged = None;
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
        self.updates_over = false;
        self.converting = false;
        self.withheld = false;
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

    /// The frontend shows no more updates; see [`State::updates_over`].
    fn end_updates(&mut self, shared: &Shared, conn: &Conn) {
        if !std::mem::replace(&mut self.updates_over, true)
            && let Some(lane) = &shared.neural
        {
            lane.no_more(conn.id);
        }
    }

    /// Whether nothing of what is typed may be kept: in secure input, and
    /// while the user has private mode on. Not private mode for a sandboxed
    /// connection, which keeps and teaches nothing in any case: otherwise
    /// it could tell from how its own conversions come out whether the
    /// user has private mode on.
    fn keeps_nothing(&self, shared: &Shared) -> bool {
        self.secure || (!self.sandboxed && shared.private_mode())
    }

    /// What the neural lane should look at in the connection's current
    /// state, if anything: a reading, of a frontend that wants updates and
    /// is not in secure input (or private mode).
    fn neural_request(&self, shared: &Shared) -> Option<NeuralRequest> {
        // A live composition's policy orders its own verifications.
        if self.late.candidates == 0
            || self.keeps_nothing(shared)
            || self.lane_reading.is_empty()
            || self.live.is_some()
        {
            return None;
        }
        Some(NeuralRequest {
            reading: self.lane_reading.clone(),
            position: self.core.as_ref()?.session.position(),
            live: None,
        })
    }

    /// Ends the composition: nothing typed, nothing to convert.
    fn clear_composition(&mut self, conn: &Conn) -> u32 {
        self.base.clear();
        self.after.clear();
        self.live = None;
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
        if conn.sandboxed {
            // Before the candidates are fitted to a frame, so that how many
            // fit depends on their texts alone; sending does it again.
            sandbox::neutral_candidates(&mut composition.candidates);
        }
        let overhead = composition_overhead(&composition);
        composition.truncated = fit_candidates(&mut composition.candidates, overhead);
        Outcome {
            reply: Reply::Composition(composition),
            late,
            live: None,
        }
    }

    /// What the frontend shows for the composition: the policy's pieces
    /// for a live one, the reading as typed otherwise.
    fn display(&self) -> Display {
        let screen = self
            .live
            .as_ref()
            .and_then(|composing| composing.policy.as_ref())
            .zip(self.core.as_ref())
            .filter(|(policy, core)| policy.reading() == core.session.reading())
            .map(|(policy, _)| policy.screen());
        let live = screen.is_some();
        let unsure = self.live.as_ref().is_some_and(|composing| composing.unsure);
        let model_changed = self
            .live
            .as_ref()
            .is_some_and(|composing| composing.model_changed);
        let (reading, caret, pending, pieces) = match screen {
            Some(screen) => {
                let pieces = screen
                    .pieces
                    .into_iter()
                    .map(|piece| DisplayPiece {
                        chars: (piece.end - piece.start) as u16,
                        state: piece_state(piece.state),
                        settled: piece.settled,
                        unsure: unsure && piece.unsure,
                        model_changed: model_changed && piece.model_changed,
                        text: piece.text,
                    })
                    .collect();
                (screen.reading, screen.caret, screen.pending, pieces)
            }
            None => {
                let (kana, pending) = match &self.core {
                    Some(core) => (core.composer.kana(), core.composer.pending()),
                    None => ("", ""),
                };
                let before = format!("{}{kana}", self.base);
                let reading = format!("{before}{}", self.after);
                let pieces = if reading.is_empty() {
                    Vec::new()
                } else {
                    vec![DisplayPiece {
                        chars: reading.chars().count() as u16,
                        state: PieceState::Kana,
                        settled: false,
                        unsure: false,
                        model_changed: false,
                        text: reading.clone(),
                    }]
                };
                (reading, before.chars().count(), pending.to_string(), pieces)
            }
        };
        let mut display = Display {
            revision: self.revision,
            live,
            changed: false,
            more: self.live.as_ref().is_some_and(Composing::expects_more),
            caret: caret as u16,
            reading,
            pending,
            pieces,
            suggestions: self
                .live
                .as_ref()
                .map(|composing| composing.suggestions.clone())
                .unwrap_or_default(),
        };
        // Suggestions begin with what was typed and are at most 1024 bytes,
        // so they come with short readings only; this holds the frame limit
        // whatever the pieces are.
        if display_len(&display) > MAX_FRAME_LEN {
            display.suggestions.clear();
        }
        display
    }

    /// The display, marked as changed if it is not the one the frontend
    /// was last given; remembered as given.
    fn display_reply(&mut self) -> Display {
        let mut display = self.display();
        if let Some(composing) = &mut self.live {
            display.changed = composing
                .shown
                .as_ref()
                .is_none_or(|old| !same(old, &display));
            composing.shown = Some(display.clone());
            composing.replaced = None;
        }
        display
    }

    /// The display, if it changed since the frontend was last given one.
    fn display_to_push(&mut self) -> Option<Display> {
        let display = self.display();
        let composing = self.live.as_mut()?;
        if composing
            .shown
            .as_ref()
            .is_some_and(|old| same(old, &display))
        {
            return None;
        }
        if let Some(old) = &composing.shown
            && old.text() != display.text()
        {
            composing.replaced = Some((old.clone(), Instant::now()));
        }
        composing.shown = Some(Display {
            changed: true,
            ..display
        });
        composing.shown.clone()
    }

    /// Makes pending keys part of the kana before the caret, as they stand
    /// (a trailing `n` is `ん`, anything else stays as typed).
    fn settle(&mut self) {
        if let Some(core) = &mut self.core
            && !core.composer.is_empty()
        {
            self.base.push_str(&core.composer.reading());
            core.composer.clear();
        }
    }

    /// Before a request of protocol 1 to 3 that changes the reading: a live
    /// composition is one no longer, with the caret at the end.
    fn leave_live(&mut self) {
        if !self.after.is_empty() {
            self.settle();
            let after = std::mem::take(&mut self.after);
            self.base.push_str(&after);
        }
        self.live = None;
    }

    /// Whether the policy of a live composition should wait for the model:
    /// not in secure input or private mode, where nothing is given to it.
    fn verification(&self, shared: &Shared) -> bool {
        !self.keeps_nothing(shared) && shared.neural.as_ref().is_some_and(|lane| lane.is_ready())
    }

    /// [`Request::Edit`].
    fn edit(&mut self, shared: &Shared, conn: &Conn, edit: Edit) -> Outcome {
        // The user's romaji table, as for `INPUT`: between words.
        self.follow_table(shared);
        if let Err(code) = self.core(shared, conn) {
            return Outcome::error(code);
        }
        if self.live.is_none() {
            let chosen = live_chosen(shared);
            let config = shared.live.config_for_new_composition(&chosen);
            // The marks need a frontend that knows their flags.
            let version = self.version.unwrap_or(0);
            let marks = Marks {
                unsure: chosen.unsure && version >= UNSURE_VERSION,
                model_changed: version >= MODEL_CHANGED_VERSION,
            };
            self.live = Some(Composing::new(config, self.verification(shared), marks));
        }
        let core = self.core.as_mut().expect("the core was just created");
        let saved = (self.base.clone(), core.composer.clone(), self.after.clone());
        let pending_before = core.composer.pending().to_string();
        let key = matches!(edit, Edit::Insert(_) | Edit::Backspace | Edit::Delete);
        match &edit {
            Edit::Insert(keys) => core.composer.push_str(keys),
            Edit::Backspace => {
                if !core.composer.backspace() {
                    self.base.pop();
                }
            }
            Edit::Delete => {
                self.settle();
                if let Some(c) = self.after.chars().next() {
                    self.after.drain(..c.len_utf8());
                }
            }
            Edit::Caret(to) => {
                self.settle();
                let all = format!("{}{}", self.base, self.after);
                let at = all
                    .char_indices()
                    .nth(usize::from(*to))
                    .map_or(all.len(), |(at, _)| at);
                self.after = all[at..].to_string();
                self.base = all[..at].to_string();
            }
            Edit::SetReading { reading, caret } => {
                core.composer.clear();
                let at = reading
                    .char_indices()
                    .nth(usize::from(*caret))
                    .map_or(reading.len(), |(at, _)| at);
                self.base = reading[..at].to_string();
                self.after = reading[at..].to_string();
            }
            Edit::Flush => {}
        }
        let core = self.core.as_mut().expect("the core exists");
        let kana = core.composer.kana();
        let pending = core.composer.pending().to_string();
        let alone = core.composer.alone().to_string();
        // The policy may make the pending keys part of the reading, as the
        // kana they are alone.
        let keys = pending.len().max(alone.len());
        if self.base.len() + kana.len() + keys + self.after.len() > MAX_READING_BYTES {
            (self.base, core.composer, self.after) = saved;
            return Outcome::error(ErrorCode::LimitExceeded);
        }
        let before = format!("{}{kana}", self.base);
        let reading = format!("{before}{}", self.after);
        let caret = before.chars().count();
        let at_end = self.after.is_empty();
        // The policy may have taken the pending keys up already, when the
        // user rested: a flush leaves its reading as it is, a key gives it
        // the reading without them again.
        let taken_up = matches!(edit, Edit::Flush)
            && self
                .live
                .as_ref()
                .and_then(|composing| composing.policy.as_ref())
                .is_some_and(Live::has_taken_up);
        let changed = !taken_up && core.session.reading() != reading;
        if changed {
            core.session.set_reading(&reading);
        }
        self.renumber(conn);
        // As for a composition of the earlier requests, with the kana
        // before the caret, while the caret is at the end: a suggestion
        // completes what is typed, it does not replace text after it.
        let suggestions = if at_end {
            self.suggestions(shared, &before, &pending)
        } else {
            self.offered.clear();
            Vec::new()
        };

        let verification = self.verification(shared);
        let generation = self.generation;
        let core = self.core.as_mut().expect("the core exists");
        let composing = self
            .live
            .as_mut()
            .expect("the composition was just started");
        composing.suggestions = suggestions;
        let now = Instant::now();
        if key {
            if let Some(last) = composing.last_key {
                shared.live.key_gap(now.saturating_duration_since(last));
            }
            composing.last_key = Some(now);
        }
        let mut follow = LiveFollowUp {
            order: None,
            wake: None,
        };
        if let Some(policy) = composing.policy.as_mut() {
            if policy.verification() && !verification {
                composing.ordered.clear();
            }
            policy.set_verification(verification);
            let clock = shared.live.now();
            let caret = (!at_end).then_some(caret);
            let step = if matches!(edit, Edit::Flush) {
                policy.flush(clock, &mut core.session)
            } else if key || changed || pending != pending_before {
                let revision = policy.revision() + u64::from(changed);
                let pending = Pending {
                    keys: &pending,
                    alone: &alone,
                };
                policy.set_caret(caret);
                policy.typed(clock, &mut core.session, revision, pending)
            } else {
                policy.moved(clock, &mut core.session, caret)
            };
            composing.wake = step.wake;
            follow.wake = step.wake;
            follow.order = step
                .verify
                .map(|order| (generation, lane_request(&core.session, composing, order)));
        }
        let display = self.display_reply();
        Outcome {
            reply: Reply::Display(display),
            late: None,
            live: Some(follow),
        }
    }

    /// [`Request::Decide`] and [`Request::Converting`]: the user took the
    /// display in hand.
    fn take_in_hand(
        &mut self,
        shared: &Shared,
        conn: &Conn,
        decide: Option<&[FixedPhrase]>,
        selecting: Option<bool>,
    ) -> Outcome {
        if let Err(code) = self.core(shared, conn) {
            return Outcome::error(code);
        }
        self.renumber(conn);
        let generation = self.generation;
        let mut follow = LiveFollowUp {
            order: None,
            wake: None,
        };
        let core = self.core.as_mut().expect("the core was just created");
        let mut settled = false;
        if let Some(composing) = self.live.as_mut()
            && let Some(policy) = composing.policy.as_mut()
        {
            let taken_up = policy.has_taken_up();
            let clock = shared.live.now();
            let step = match (decide, selecting) {
                (Some(fixed), _) => {
                    let phrases: Vec<Decided<'_>> = fixed
                        .iter()
                        .map(|phrase| Decided {
                            chars: usize::from(phrase.chars),
                            text: phrase.text.as_deref().unwrap_or_default(),
                        })
                        .collect();
                    policy.decide(clock, &mut core.session, &phrases)
                }
                (None, Some(on)) => policy.set_selecting(clock, &mut core.session, on),
                (None, None) => policy.tick(clock, &mut core.session),
            };
            settled = taken_up && !policy.has_taken_up();
            composing.wake = step.wake;
            follow.wake = step.wake;
            follow.order = step
                .verify
                .map(|order| (generation, lane_request(&core.session, composing, order)));
        }
        if settled {
            // The policy has the pending keys as a kana for good.
            self.settle();
        }
        let display = self.display_reply();
        Outcome {
            reply: Reply::Display(display),
            late: None,
            live: Some(follow),
        }
    }

    /// Has the policy convert the whole of a live composition that is
    /// committed as `text` while keys were pending, those keys included, if
    /// they are a kana as they stand. Returns whether `text` is that
    /// conversion of `reading`.
    fn finish_as(&mut self, shared: &Shared, reading: &str, text: &str) -> bool {
        let (Some(core), Some(policy)) = (
            self.core.as_mut(),
            self.live
                .as_mut()
                .and_then(|composing| composing.policy.as_mut()),
        ) else {
            return false;
        };
        policy.flush(shared.live.now(), &mut core.session);
        let planned = policy.planned_text();
        policy.reading() == reading && in_our_width(reading, text, &planned) == planned
    }

    /// The phrases of a live composition as it is planned: the decided
    /// phrases as the user left them and the rest as the policy would show
    /// it, so that asking for phrases does not change a character, whatever
    /// the text is made of ([`tsubame_core::Session::phrases_shown`]).
    /// `None` if it is not a live composition.
    fn live_phrases(&mut self) -> Option<Vec<tsubame_core::Phrase>> {
        let policy = self.live.as_ref()?.policy.as_ref()?;
        let core = self.core.as_mut()?;
        if policy.reading() != core.session.reading() {
            return None;
        }
        let decided: Vec<tsubame_core::FixedPhrase<'_>> = policy
            .decided()
            .into_iter()
            .map(|phrase| tsubame_core::FixedPhrase {
                chars: phrase.chars,
                text: Some(phrase.text),
            })
            .collect();
        let planned = policy.planned_words();
        let planned: Vec<tsubame_core::FixedPhrase<'_>> = planned
            .iter()
            .map(|(chars, text)| tsubame_core::FixedPhrase {
                chars: *chars,
                text: Some(text),
            })
            .collect();
        core.session.phrases_shown(&decided, &planned)
    }

    /// The model's alternative for the last phrase of `fixed` (protocol
    /// 10): in a live composition whose display marks a stretch of that
    /// phrase as one the model was unsure of, the phrase as planned with
    /// that stretch written as the model would write it. It goes first in
    /// the phrase's candidates, so that the next one after what is shown
    /// is the model's. `None` if there is no such stretch, or the phrases
    /// asked about are not the ones the display has.
    fn unsure_alternative(&mut self, fixed: &[FixedPhrase]) -> Option<String> {
        let composing = self.live.as_ref()?;
        if !composing.unsure {
            return None;
        }
        let (last, before) = fixed.split_last()?;
        let start: usize = before.iter().map(|phrase| usize::from(phrase.chars)).sum();
        let end = start + usize::from(last.chars);
        let policy = composing.policy.as_ref()?;
        let planned = policy.planned_text();
        let mark = policy
            .unsure()
            .into_iter()
            .find(|mark| start <= mark.start && mark.end <= end && mark.alternative.is_some())?;
        let phrases = self.live_phrases()?;
        if phrases
            .iter()
            .map(|phrase| phrase.text.as_str())
            .collect::<String>()
            != planned
        {
            return None;
        }
        let (mut chars, mut bytes) = (0, 0);
        for phrase in phrases {
            let length = phrase.reading.chars().count();
            if chars == start && chars + length == end {
                let from = mark.bytes.start.checked_sub(bytes)?;
                let to = mark.bytes.end.checked_sub(bytes)?;
                let mut text = phrase.text.get(..from)?.to_string();
                text.push_str(mark.alternative.as_deref()?);
                text.push_str(phrase.text.get(to..)?);
                return (text != phrase.text).then_some(text);
            }
            chars += length;
            bytes += phrase.text.len();
        }
        None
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
        if (conn.sandboxed && !sandbox::may(&request))
            || (conn.outside && !sandbox::may_from_outside(&request))
        {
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
        // A commit the user chose (12) is a commit; what it teaches counts
        // as their choice (`Session::commit_chosen`).
        let (request, chosen) = match request {
            Request::CommitChosen { text, .. } => (Request::Commit { text }, true),
            request => (request, false),
        };
        // A commit, learned from as `chosen` says.
        let learn = |session: &mut tsubame_core::Session, text: &str, shown: Option<&str>| {
            if chosen {
                session.commit_chosen(text, shown);
            } else {
                session.commit_shown(text, shown);
            }
        };

        match request {
            Request::Hello { .. } => unreachable!("handled above"),
            Request::CommitChosen { .. } => unreachable!("made a commit above"),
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
                // What the host took away from itself is the host's, not
                // the user's; still, a sandboxed client is not told what
                // stands in its way.
                let protections = (version >= PROTECTIONS_VERSION && !conn.sandboxed)
                    .then_some(shared.protections);
                Outcome::reply(Reply::Status(Status {
                    state: shared.engine_state(),
                    protocol_version: version,
                    host_version: env!("CARGO_PKG_VERSION").to_string(),
                    dictionary_entries,
                    connections,
                    late_updates_available,
                    protections,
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
                self.leave_live();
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
                self.leave_live();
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
                self.leave_live();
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
                if conn.sandboxed {
                    // As in a composition: before fitting.
                    sandbox::neutral_candidates(&mut candidates);
                }
                let truncated = fit_candidates(&mut candidates, LIST_OVERHEAD);
                Outcome::reply(Reply::Candidates(CandidateList {
                    revision: self.revision,
                    candidates,
                    truncated,
                }))
            }
            Request::Commit { text } => {
                // A reconversion teaches only what the user changed in the
                // text (and nothing in secure input or private mode).
                if let Some(reconverted) = self.reconverted.take()
                    && reconverted.revision == self.revision
                    && let Some(core) = &mut self.core
                {
                    if chosen {
                        core.session
                            .commit_reconversion_chosen(&text, &reconverted.original);
                    } else {
                        core.session
                            .commit_reconversion(&text, &reconverted.original);
                    }
                    self.left_context.clear();
                    self.left_context.push_str(core.session.left_context());
                    let revision = self.clear_composition(conn);
                    return Outcome::reply(Reply::Ack { revision });
                }
                // Enter in a live composition with keys still pending (the
                // `n` of `にほn`) commits them with what is shown. The
                // session's reading is without them, so the text would look
                // like something else than what was on screen: like a
                // suggestion of the same spelling, if one was offered, and
                // that would teach it. The user accepted a word they had
                // not even finished: it teaches nothing and is not
                // recorded; the next word goes on from it.
                //
                // Unless those keys are a kana as they stand (that `n`) and
                // the text is what all of it is converted to: then it is
                // what the same word typed to its end would have committed,
                // and is treated so, below.
                let unfinished = self
                    .live
                    .as_ref()
                    .filter(|_| !chosen)
                    .and_then(|composing| composing.unfinished_as(&text, Instant::now()))
                    .filter(|(reading, _)| !self.finish_as(shared, reading, &text));
                if let (Some(core), Some((reading, shown))) = (&mut self.core, unfinished) {
                    core.session.set_reading(&reading);
                    core.session.commit_written(&text, &shown, Made::Unlearned);
                    self.left_context.clear();
                    self.left_context.push_str(core.session.left_context());
                    let revision = self.clear_composition(conn);
                    return Outcome::reply(Reply::Ack { revision });
                }
                // In a live composition, a commit of what was on screen
                // teaches nothing: the user accepted it, which says nothing
                // about the spellings it passed over, and while part of it
                // was still kana, the policy held those words back. What
                // was on screen is what the policy displays, what the
                // frontend was given, or for a moment after a push the
                // display it replaced (not for a text the user chose: that
                // is never what they accepted). A commit of something else
                // corrects what the policy would have shown. Where the
                // model wrote the display, a commit of it cancels the
                // lessons it contradicts that are not the user's choices
                // (`Session::commit_verified`). The frontend shows typed
                // digits full-width and commits them so: all of this
                // compares the texts in this host's width
                // (`in_our_width`), or no text with a digit in it would
                // ever be what was on screen.
                let live = self.live.as_ref().and_then(|composing| {
                    let policy = composing.policy.as_ref()?;
                    let displayed = policy.text();
                    let planned = policy.planned_text();
                    let reading = policy.reading();
                    let is_text = |ours: &str| in_our_width(&reading, &text, ours) == ours;
                    let accepted = if is_text(&displayed) {
                        Some(displayed.clone())
                    } else if chosen {
                        None
                    } else {
                        composing.displayed_as(is_text, Instant::now())
                    };
                    let corrected = in_our_width(&reading, &text, &planned);
                    let model: Vec<(usize, usize)> = policy
                        .pieces()
                        .into_iter()
                        .filter(|piece| piece.model_changed)
                        .map(|piece| (piece.start, piece.end))
                        .collect();
                    Some((displayed, planned, accepted, corrected, model))
                });
                if let (Some(core), Some((displayed, planned, accepted, corrected, model))) =
                    (&mut self.core, live)
                {
                    // A suggestion it was given is taken for its whole
                    // reading, as outside live conversion.
                    let suggested = self
                        .offered
                        .iter()
                        .find(|(reading, offered)| {
                            *offered == text && *reading != core.session.reading()
                        })
                        .map(|(reading, _)| reading.clone());
                    if let Some(reading) = suggested {
                        core.session.set_reading(&reading);
                        learn(&mut core.session, &text, None);
                    } else {
                        let (written, made) = match &accepted {
                            Some(shown) if *shown == displayed && displayed != planned => {
                                (shown, Made::Unlearned)
                            }
                            Some(shown) if *shown == displayed && !model.is_empty() => {
                                (shown, Made::Verified(&model))
                            }
                            Some(shown) => (shown, Made::Shown(Some(shown))),
                            None if chosen => (&corrected, Made::Chosen(Some(&planned))),
                            None => (&corrected, Made::Shown(Some(&planned))),
                        };
                        core.session.commit_written(&text, written, made);
                    }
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
                        // something else is a correction of that too. A
                        // commit of the verified conversion itself, once
                        // the frontend was told it, is a commit of what
                        // was shown, and teaches nothing; it only cancels
                        // the lessons it contradicts that are not the
                        // user's choices (`Session::commit_verified`).
                        let patience = shared.neural.as_ref().map(|lane| lane.shown_after());
                        let shown = (self.verified.as_ref())
                            .filter(|_| suggested.is_none())
                            .and_then(|verified| {
                                let reading = &self.lane_reading;
                                verified.on_screen(
                                    &text,
                                    chosen,
                                    patience?,
                                    reading,
                                    &mut core.session,
                                )
                            });
                        if let Some(reading) = suggested {
                            core.session.set_reading(&reading);
                        }
                        match shown.as_deref() {
                            Some(shown) if shown == text => {
                                let all = core.session.reading().chars().count();
                                core.session.commit_verified(&text, &[(0, all)]);
                            }
                            shown => learn(&mut core.session, &text, shown),
                        }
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
                if let Err(code) = self.core(shared, conn) {
                    return Outcome::error(code);
                }
                if fixed.is_empty() {
                    self.converting = true;
                } else {
                    self.end_updates(shared, conn);
                }
                let found = if fixed.is_empty()
                    && let Some(phrases) = self.live_phrases()
                {
                    Some(phrases)
                } else {
                    let core = self.core.as_mut().expect("the core was just created");
                    core.session.phrases(&fixed_of(&fixed))
                };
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
                if let Err(code) = self.core(shared, conn) {
                    return Outcome::error(code);
                }
                self.end_updates(shared, conn);
                let alternative = self.unsure_alternative(&fixed);
                let core = self.core.as_mut().expect("the core was just created");
                let mut texts = if count == 0 {
                    Vec::new()
                } else {
                    core.session
                        .phrase_candidates(&fixed_of(&fixed), usize::from(count))
                };
                if count > 0 {
                    put_first(&mut texts, alternative, usize::from(count));
                }
                let truncated = fit_texts(&mut texts);
                Outcome::reply(Reply::Texts(TextList {
                    revision,
                    texts,
                    truncated,
                }))
            }
            Request::PhrasePage {
                fixed,
                start,
                count,
            } => {
                let revision = self.revision;
                if let Err(code) = self.core(shared, conn) {
                    return Outcome::error(code);
                }
                self.end_updates(shared, conn);
                let count = usize::from(count);
                let continued = start > 0
                    && self
                        .paged
                        .as_ref()
                        .is_some_and(|paged| paged.revision == revision && paged.fixed == fixed);
                let alternative = if continued {
                    None
                } else {
                    self.unsure_alternative(&fixed)
                };
                let core = self.core.as_mut().expect("the core was just created");
                if !continued {
                    // A first page, of a new list: what PHRASE_CANDIDATES
                    // gives, at its cost.
                    let mut texts = core.session.phrase_candidates(&fixed_of(&fixed), count);
                    put_first(&mut texts, alternative, count);
                    let full = texts.len() >= count;
                    texts.retain(|text| !text.is_empty() && text.len() <= MAX_TEXT_BYTES);
                    let sent = fit_page(&texts);
                    let more = sent > 0 && (full || sent < texts.len());
                    texts.truncate(sent);
                    self.paged = Some(Paged {
                        revision,
                        fixed,
                        first: count,
                        texts: texts.clone(),
                        whole: !more,
                    });
                    return Outcome::reply(Reply::TextPage(TextPage {
                        revision,
                        start: 0,
                        texts,
                        more,
                    }));
                }
                let paged = self.paged.as_mut().expect("checked above");
                if !paged.whole {
                    paged.complete(core.session.phrase_list(
                        &fixed_of(&paged.fixed),
                        paged.first,
                        MAX_LISTED,
                    ));
                }
                let from = usize::from(start).min(paged.texts.len());
                let to = (from + count).min(paged.texts.len());
                let to = from + fit_page(&paged.texts[from..to]);
                Outcome::reply(Reply::TextPage(TextPage {
                    revision,
                    start,
                    texts: paged.texts[from..to].to_vec(),
                    more: to < paged.texts.len(),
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
                    // Forgotten on disk too, set-aside copies included, now
                    // rather than in a moment.
                    store.forget_set_asides(true);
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
                    // While nothing is to be kept, nothing is put on the list
                    // of what is not suggested either.
                    let taken = if self.keeps_nothing(shared) {
                        store.user.forget_history(&reading, &text) > 0
                    } else {
                        store.user.forget_suggestion(&reading, &text)
                    };
                    if taken {
                        // Forgotten on disk too, now rather than in a moment.
                        store.save_soon();
                    }
                    Outcome::reply(Reply::Count {
                        count: u32::from(taken),
                    })
                }
                Err(code) => Outcome::error(code),
            },
            Request::ClearHistory => match store(shared) {
                Ok(store) => {
                    store.user.clear_history();
                    store.forget_set_asides(false);
                    Outcome::reply(Reply::Ack {
                        revision: self.revision,
                    })
                }
                Err(code) => Outcome::error(code),
            },
            // Protocol 9: the lists of what was learned and committed, for
            // the settings program (the allow-list refuses them to a
            // sandboxed caller).
            Request::ListLessons {
                kind,
                search,
                start,
                count,
            } => match store(shared) {
                Ok(store) => Outcome::reply(Reply::Lessons(crate::userdata::lesson_page(
                    &store, kind, &search, start, count,
                ))),
                Err(code) => Outcome::error(code),
            },
            Request::ListHistory {
                search,
                start,
                count,
            } => match store(shared) {
                Ok(store) => Outcome::reply(Reply::History(crate::userdata::history_page(
                    &store, &search, start, count,
                ))),
                Err(code) => Outcome::error(code),
            },
            Request::ForgetLesson { reading, surface } => match store(shared) {
                Ok(store) => Outcome::reply(Reply::Count {
                    count: u32::from(crate::userdata::forget_lesson(&store, &reading, &surface)),
                }),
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
                // as if committed, but it teaches nothing. Where nothing may
                // be kept it is not: neither now nor when the text was read.
                if let Some(reconverted) = self.reconverted.take()
                    && reconverted.revision == self.revision
                    && reconverted.may_keep
                    && !keeps_nothing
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
                // Whatever was being composed is given up, a live
                // composition too. The reconverted composition is not live:
                // the user asked for this conversion, so no display policy
                // runs on it and nothing is pushed for it.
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
                // In secure input and private mode the text around is not
                // kept, as a commit there is not: the reconversion has no
                // left context.
                if keeps_nothing {
                    core.session.set_left_context("");
                }
                self.left_context.clear();
                self.left_context.push_str(core.session.left_context());
                let original: String = text.chars().skip(range.start).take(range.len()).collect();
                // The reading is new, and so is what is before it.
                self.touch(conn);
                let revision = self.renumber(conn);
                self.reconverted = Some(Reconverted {
                    revision,
                    original,
                    may_keep: !keeps_nothing,
                });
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
            Request::LiveStatus => match shared.engine_state() {
                // The settings are read with the user's data.
                EngineState::Warming => Outcome::error(ErrorCode::NotReady),
                _ => {
                    let mut status = shared.live.status(&live_chosen(shared));
                    // Without a model nothing waits for one.
                    if !shared
                        .neural
                        .as_ref()
                        .is_some_and(|lane| lane.is_available())
                    {
                        status.patience_millis = 0;
                    }
                    Outcome::reply(Reply::LiveStatus(status))
                }
            },
            Request::Edit(edit) => self.edit(shared, conn, edit),
            Request::Decide { fixed } => self.take_in_hand(shared, conn, Some(&fixed), None),
            Request::Converting { on } => self.take_in_hand(shared, conn, None, Some(on)),
            Request::GetSetting { name } => {
                let (value, user_set, generation) = match store(shared) {
                    Ok(store) => match store.setting(&name, conn.sandboxed) {
                        Some(found) => found,
                        None => return Outcome::error(ErrorCode::Unsupported),
                    },
                    Err(ErrorCode::NotReady) => return Outcome::error(ErrorCode::NotReady),
                    // A host that keeps no user data (an elevated one, for
                    // one) has the defaults, live conversion off, and they
                    // never change.
                    Err(_) => match tsubame_ipc::settings::spec(&name) {
                        Some(spec) => (spec.without_user_data().to_string(), false, 0),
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
                // A display policy is taken only if the core can read it.
                if name == tsubame_ipc::settings::LIVE_POLICY
                    && !value.trim().is_empty()
                    && crate::live::parse_policy(value.trim()).is_none()
                {
                    return Outcome::error(ErrorCode::InvalidSetting);
                }
                // A romaji table is refused unless it can be typed with.
                if name == ROMAJI_TABLE
                    && !value.is_empty()
                    && crate::romaji::user_table(&value).is_err()
                {
                    return Outcome::error(ErrorCode::InvalidSetting);
                }
                match store.set_setting(&name, &value) {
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

/// Puts `first`, if there is one, at the start of `texts`, which then has
/// it once and at most `count` texts.
fn put_first(texts: &mut Vec<String>, first: Option<String>, count: usize) {
    if let Some(first) = first {
        texts.retain(|text| *text != first);
        texts.insert(0, first);
        texts.truncate(count);
    }
}

/// Whether two displays show the same.
fn same(a: &Display, b: &Display) -> bool {
    a.reading == b.reading && a.caret == b.caret && a.pending == b.pending && a.pieces == b.pieces
}

/// What the user's settings say about live conversion; off for a host
/// without user data.
fn live_chosen(shared: &Shared) -> Chosen {
    let store = store(shared).ok();
    Chosen::of(store.as_ref().map(|store| &store.settings))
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
    if let Some(revision) = revision_of(&outcome.reply) {
        conn.replied(shared, revision);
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
    if let Some(follow) = outcome.live {
        if let (Some((generation, request)), Some(lane)) = (follow.order, &shared.neural) {
            lane.submit(shared, conn, generation, Some(request));
        }
        if let Some(at) = follow.wake {
            shared.live.schedule(conn, shared.live.instant(at));
        }
    }
    Next::Continue
}

/// Body of a connection's thread.
pub(crate) fn serve(shared: &Shared, conn: &Arc<Conn>) {
    let mut budget = None;
    let reason = read_loop(shared, conn, &mut budget);
    if let (Some(budget), Some(application)) = (budget, conn.application()) {
        shared.give_back_budget(application, budget);
    }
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

/// Waits until a sandboxed connection may make its next request: until
/// both its own budget and the one all sandboxed connections share
/// ([`sandbox::SHARE`]) are out of debt. Returns false if the connection or
/// the host closed meanwhile.
fn pace(shared: &Shared, conn: &Conn, budget: &mut Budget) -> bool {
    loop {
        if conn.closed.load(Ordering::SeqCst) || shared.is_stopping() {
            return false;
        }
        let now = Instant::now();
        let wait = budget.wait(now).max(shared.sandboxed_wait(now));
        if wait.is_zero() {
            return true;
        }
        // In steps, so that closing the connection is noticed.
        std::thread::sleep(wait.min(Duration::from_millis(50)));
    }
}

/// `budget` is the time budget of a sandboxed connection, from the moment
/// it is known which application it belongs to; the caller keeps what is
/// left of it when the connection closes.
fn read_loop(shared: &Shared, conn: &Arc<Conn>, budget: &mut Option<Budget>) -> CloseReason {
    let mut frames = FrameBuffer::new();
    let mut chunk = vec![0u8; 8 * 1024];
    let opened = Instant::now();
    let mut greeted = false;
    let mut announced = false;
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
                if let Err(limit) = shared.admit_sandboxed(conn, application) {
                    shared.emit(&Event::SandboxedLimit { limit });
                    return CloseReason::TooMany;
                }
                // No frame has been handled yet, so nothing was charged.
                *budget = Some(shared.take_budget(application));
                shared.emit(&if conn.outside {
                    Event::OutsideConnectionOpened {
                        id: conn.id,
                        pid: conn.peer_pid(),
                    }
                } else {
                    Event::SandboxedConnectionOpened {
                        id: conn.id,
                        pid: conn.peer_pid(),
                    }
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
            if let Some(budget) = budget.as_mut()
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
            if let Some(budget) = budget.as_mut() {
                let now = Instant::now();
                let took = now.saturating_duration_since(started);
                budget.charge(now, took);
                shared.charge_sandboxed(now, took);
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
