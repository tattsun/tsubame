//! The composition state machine: what a key does, and what is displayed.
//!
//! One [`Machine`] belongs to one place the user types into (on Windows:
//! one text service instance, which serves one thread). It is driven by
//! events — keys, focus changes, the application ending the composition —
//! and answers each with an [`Outcome`]; what to display afterwards is read
//! from [`Machine::preedit`] and [`Machine::candidates`]. It never touches
//! a document, a window or the operating system.
//!
//! # The flow
//!
//! ```text
//!            a character                 Space
//!   Idle ───────────────▶ Composing ───────────────▶ Converting
//!    ▲   Esc, or Backspace    │  ▲     Esc, Backspace    │
//!    │   on the last key      │  └───────────────────────┘
//!    │                        │ Enter                    │ Enter, or a
//!    └────────────────────────┴──────────────────────────┘ character
//!                      text is committed
//! ```
//!
//! * **Composing**: the kana typed so far, plus the keys that do not form a
//!   kana yet. Nothing is converted until the user asks.
//! * **Converting**: the reading split into segments, each with a list of
//!   candidates. One segment has the focus; Space and the arrow keys walk
//!   its candidates, Left and Right move the focus. Segments cannot be
//!   resized yet.
//!
//! # Eaten keys
//!
//! Windows asks twice about every key: first whether the input method
//! *would* take it, then to actually take it, and the two answers must
//! agree. [`Machine::would_eat`] is the first question; it reads the state
//! and changes nothing. [`Machine::key_down`] starts by asking it and, once
//! the answer is yes, the key is consumed whatever happens next, including
//! the engine failing halfway.
//!
//! # When the engine is not there
//!
//! The engine host keeps the composition of each connection and forgets it
//! when the connection ends. The machine therefore keeps its own copy of
//! the kana and the pending keys, taken from the host's replies, and
//! remembers which connection it last agreed with. Before any request that
//! builds on earlier ones it checks the connection; if it is a new one, the
//! composition is sent again (`SET_READING` with the kana, `INPUT` with the
//! pending keys) and typing continues as if nothing had happened.
//!
//! While there is no engine at all:
//!
//! * with nothing composed, keys are not eaten: the user types direct
//!   input, and each key release asks once more whether the engine is back;
//! * with a composition on screen, keys are still eaten. Typed characters
//!   are appended to the pending keys as they are and backspace removes
//!   them again, so nothing is lost; when the engine returns they are sent
//!   to it together. Enter commits what is displayed. If the engine stays
//!   away for more than [`MAX_UNSENT_KEYS`] keys, the text is committed as
//!   it stands.

use std::fmt;

use tsubame_ipc::proto::{Candidate, Composition, Want};

use crate::engine::{Engine, EngineError};
use crate::kana::{Script, script, to_katakana};
use crate::key::{Key, KeyEvent};
use crate::view::{CandidatePage, Preedit, Size, Span, SpanStyle};

/// Candidates shown at once. They are picked with the keys 1 to 9.
pub const PAGE_SIZE: usize = 9;

/// How many keys a composition may collect while the engine is away before
/// it is committed as it stands.
pub const MAX_UNSENT_KEYS: usize = 24;

/// Candidates requested for a segment.
const SEGMENT_CANDIDATES: u8 = 64;

/// What may be done in the place that has the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// An ordinary text field.
    Normal,
    /// A field whose contents should leave no trace (a private browsing
    /// window): composition works, but the engine is told that the
    /// composition was abandoned rather than what was committed, so that it
    /// has nothing to learn from.
    Private,
    /// A password field, or a place that accepts no text: nothing is
    /// composed, no key is eaten, and nothing is sent to the engine.
    Disabled,
}

/// What an event did.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    /// For key events: whether the key was consumed. Always what
    /// [`Machine::would_eat`] said just before.
    pub eaten: bool,
    /// Text that is final. It replaces the text of the composition, if
    /// there is one, and the composition ends; otherwise it is inserted at
    /// the cursor.
    pub commit: Option<String>,
    /// Whether [`Machine::preedit`] or [`Machine::candidates`] may differ
    /// from before the event. After a commit, a preedit that is there
    /// belongs to a new composition.
    pub changed: bool,
    /// Whether [`Machine::is_open`] changed.
    pub mode_changed: bool,
}

impl Outcome {
    fn add_commit(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.commit.get_or_insert_with(String::new).push_str(text);
        self.changed = true;
    }
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outcome")
            .field("eaten", &self.eaten)
            .field("commit", &self.commit.as_deref().map(Size))
            .field("changed", &self.changed)
            .field("mode_changed", &self.mode_changed)
            .finish()
    }
}

/// What has been typed and not converted.
#[derive(Clone, PartialEq, Eq, Default)]
struct Typing {
    /// Kana produced so far.
    kana: String,
    /// Keys that do not form a kana yet.
    pending: String,
    /// What would be converted: the kana and the pending keys resolved as
    /// far as they can be.
    reading: String,
    /// The host's revision of this reading, if the host has it. Pushed
    /// updates (live conversion, later) are matched against it.
    revision: Option<u32>,
}

impl Typing {
    fn is_empty(&self) -> bool {
        self.kana.is_empty() && self.pending.is_empty()
    }

    fn display(&self) -> String {
        format!("{}{}", self.kana, self.pending)
    }

    fn adopt(&mut self, composition: Composition) {
        self.kana = composition.kana;
        self.pending = composition.pending;
        self.reading = composition.reading;
        self.revision = Some(composition.revision);
    }

    /// Brings `reading` up to date after a change the host did not make.
    fn changed_locally(&mut self) {
        self.revision = None;
        self.reading.clone_from(&self.kana);
        // The one resolution every romaji table shares; the host does it
        // properly when it is back.
        self.reading.push_str(match self.pending.as_str() {
            "n" => "ん",
            pending => pending,
        });
    }
}

/// One segment of a conversion.
#[derive(Clone, PartialEq, Eq)]
struct Segment {
    reading: String,
    /// Ways to write it; never empty.
    candidates: Vec<String>,
    selected: usize,
    /// Whether the engine has been asked for the full list.
    complete: bool,
}

impl Segment {
    fn new(reading: String, text: String) -> Self {
        Segment {
            reading,
            candidates: vec![text],
            selected: 0,
            complete: false,
        }
    }

    fn text(&self) -> &str {
        &self.candidates[self.selected]
    }

    /// Makes `text` a candidate if it is not one, and returns its index.
    fn offer(&mut self, text: String) -> usize {
        if text.is_empty() {
            return self.selected;
        }
        match self.candidates.iter().position(|c| *c == text) {
            Some(index) => index,
            None => {
                self.candidates.push(text);
                self.candidates.len() - 1
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Conversion {
    /// What was typed, to return to on Escape.
    typing: Typing,
    /// Never empty.
    segments: Vec<Segment>,
    focus: usize,
    /// Whether the candidate window is open.
    listing: bool,
}

impl Conversion {
    fn text(&self) -> String {
        self.segments.iter().map(Segment::text).collect()
    }
}

#[derive(Clone, PartialEq, Eq)]
enum State {
    Idle,
    Composing(Typing),
    Converting(Conversion),
}

/// The state of one composition context. See the module documentation.
#[derive(Clone)]
pub struct Machine {
    /// Japanese input (true) or direct input (false).
    open: bool,
    policy: Policy,
    /// Whether the engine could convert when last asked. Decides whether a
    /// key that would start a composition is eaten; only changed where that
    /// cannot split the two questions asked about one key.
    engine_ok: bool,
    state: State,
    /// The connection on which the host's composition equals ours.
    synced: Option<u64>,
    /// The host's left context is from another document.
    stale_context: bool,
}

impl fmt::Debug for Machine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match &self.state {
            State::Idle => "idle",
            State::Composing(_) => "composing",
            State::Converting(_) => "converting",
        };
        f.debug_struct("Machine")
            .field("open", &self.open)
            .field("policy", &self.policy)
            .field("engine_ok", &self.engine_ok)
            .field("state", &state)
            .finish_non_exhaustive()
    }
}

/// Which of the three states a machine is in, for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nothing is being composed.
    Idle,
    /// Kana are being typed.
    Composing,
    /// Candidates are being chosen.
    Converting,
}

impl Machine {
    /// A machine with nothing composed. `open` says whether it starts in
    /// Japanese input. It assumes there is no engine until it has asked
    /// ([`Machine::enter`]).
    pub fn new(open: bool) -> Self {
        Machine {
            open,
            policy: Policy::Normal,
            engine_ok: false,
            state: State::Idle,
            synced: None,
            stale_context: false,
        }
    }

    /// Whether Japanese input is on.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The policy of the place that has the focus.
    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// Which state the machine is in.
    pub fn phase(&self) -> Phase {
        match self.state {
            State::Idle => Phase::Idle,
            State::Composing(_) => Phase::Composing,
            State::Converting(_) => Phase::Converting,
        }
    }

    /// Whether the engine could convert when last asked.
    pub fn engine_available(&self) -> bool {
        self.engine_ok
    }

    /// The composition text to display, if a composition is in progress.
    pub fn preedit(&self) -> Option<Preedit> {
        let spans = match &self.state {
            State::Idle => return None,
            State::Composing(typing) => vec![Span {
                text: typing.display(),
                style: SpanStyle::Input,
            }],
            State::Converting(conversion) => conversion
                .segments
                .iter()
                .enumerate()
                .map(|(index, segment)| Span {
                    text: segment.text().to_string(),
                    style: if index == conversion.focus {
                        SpanStyle::Focused
                    } else {
                        SpanStyle::Converted
                    },
                })
                .collect(),
        };
        Some(Preedit { spans })
    }

    /// The candidates to display, if the candidate window is open.
    pub fn candidates(&self) -> Option<CandidatePage> {
        let State::Converting(conversion) = &self.state else {
            return None;
        };
        if !conversion.listing {
            return None;
        }
        let segment = &conversion.segments[conversion.focus];
        let first = segment.selected / PAGE_SIZE * PAGE_SIZE;
        let last = (first + PAGE_SIZE).min(segment.candidates.len());
        Some(CandidatePage {
            items: segment.candidates[first..last].to_vec(),
            selected: segment.selected - first,
            position: segment.selected + 1,
            total: segment.candidates.len(),
        })
    }

    /// Whether [`Machine::key_down`] would consume this key. Changes
    /// nothing.
    pub fn would_eat(&self, event: &KeyEvent) -> bool {
        if self.policy == Policy::Disabled {
            return false;
        }
        match event.key {
            Key::Modifier | Key::Other => return false,
            Key::ToggleMode | Key::ModeOn | Key::ModeOff => return true,
            _ => {}
        }
        if !self.open || event.alt {
            return false;
        }
        match &self.state {
            // Only a key that starts a composition, and only if there is an
            // engine to compose with.
            State::Idle => matches!(event.key, Key::Char(_)) && !event.ctrl && self.engine_ok,
            // With a composition on screen every key is ours: one that
            // reached the application would act on a document that has
            // unfinished text in it.
            State::Composing(_) | State::Converting(_) => true,
        }
    }

    /// Handles a key press.
    pub fn key_down(&mut self, event: &KeyEvent, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        if !self.would_eat(event) {
            return out;
        }
        out.eaten = true;
        match event.key {
            Key::ToggleMode => self.switch_mode(!self.open, engine, &mut out),
            Key::ModeOn => self.switch_mode(true, engine, &mut out),
            Key::ModeOff => self.switch_mode(false, engine, &mut out),
            _ => {
                self.state = match std::mem::replace(&mut self.state, State::Idle) {
                    State::Idle => self.key_idle(event, engine, &mut out),
                    State::Composing(typing) => self.key_composing(typing, event, engine, &mut out),
                    State::Converting(conversion) => {
                        self.key_converting(conversion, event, engine, &mut out)
                    }
                };
            }
        }
        out
    }

    /// Handles a key release. Never consumes it. This is where a machine
    /// without an engine asks whether there is one again: between the
    /// release of one key and the press of the next, nobody is in the
    /// middle of asking about a key.
    pub fn key_up(&mut self, engine: &mut dyn Engine) {
        if self.policy != Policy::Disabled && self.open && !self.engine_ok {
            self.engine_ok = engine.ready();
        }
    }

    /// The focus has moved to another place to type, with this policy. Any
    /// composition should have been finished first ([`Machine::finish`],
    /// applied to the place that lost the focus); one that is still there
    /// is dropped.
    pub fn enter(&mut self, policy: Policy, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        if self.state != State::Idle {
            self.state = State::Idle;
            self.abandon(engine);
            out.changed = true;
        }
        self.policy = policy;
        self.stale_context = true;
        if policy != Policy::Disabled {
            self.engine_ok = engine.ready();
        }
        out
    }

    /// Commits what is displayed, as Enter would. For a focus change or a
    /// mode switch in the middle of a composition.
    pub fn finish(&mut self, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => {}
            State::Composing(typing) => self.commit(typing.reading.clone(), engine, &mut out),
            State::Converting(conversion) => self.commit_conversion(conversion, engine, &mut out),
        }
        out
    }

    /// The application ended the composition on its own (a click elsewhere,
    /// for example). The text that was displayed stays in the document as
    /// it is; the machine only forgets it.
    pub fn composition_terminated(&mut self, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        let text = match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => return out,
            State::Composing(typing) => typing.display(),
            State::Converting(mut conversion) => {
                let _ = self.synchronise(&mut conversion.typing, engine);
                conversion.text()
            }
        };
        self.tell_committed(&text, engine);
        out.changed = true;
        out
    }

    /// Something other than a key switched between Japanese and direct
    /// input (the system's mode indicator, an application).
    pub fn set_open(&mut self, open: bool, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        self.switch_mode(open, engine, &mut out);
        out
    }

    fn switch_mode(&mut self, open: bool, engine: &mut dyn Engine, out: &mut Outcome) {
        if self.state != State::Idle {
            let finished = self.finish(engine);
            if let Some(text) = &finished.commit {
                out.add_commit(text);
            }
            out.changed = true;
        }
        if self.open != open {
            self.open = open;
            out.mode_changed = true;
        }
        if open && self.policy != Policy::Disabled {
            self.engine_ok = engine.ready();
        }
    }

    // -- Idle ---------------------------------------------------------------

    fn key_idle(&mut self, event: &KeyEvent, engine: &mut dyn Engine, out: &mut Outcome) -> State {
        let Key::Char(c) = event.key else {
            return State::Idle;
        };
        if self.stale_context && engine.set_left_context("").is_ok() {
            self.stale_context = false;
        }
        self.type_char(Typing::default(), c, engine, out)
    }

    // -- Composing ----------------------------------------------------------

    fn key_composing(
        &mut self,
        mut typing: Typing,
        event: &KeyEvent,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if event.ctrl {
            // No shortcuts inside a composition yet; the key is swallowed
            // so that it does not act on the document underneath.
            return State::Composing(typing);
        }
        match event.key {
            Key::Char(c) => self.type_char(typing, c, engine, out),
            Key::Backspace => {
                match self.with_engine(&mut typing, engine, |engine| engine.backspace(Want::NONE)) {
                    Ok(composition) => typing.adopt(composition),
                    Err(EngineError::Refused) => {}
                    Err(EngineError::Unavailable) => {
                        self.engine_ok = false;
                        // What the host would have done: the last pending
                        // key, or else the last kana.
                        if typing.pending.pop().is_none() {
                            typing.kana.pop();
                        }
                        typing.changed_locally();
                    }
                }
                out.changed = true;
                if typing.is_empty() {
                    State::Idle
                } else {
                    State::Composing(typing)
                }
            }
            Key::Enter => {
                self.commit(typing.reading.clone(), engine, out);
                State::Idle
            }
            Key::Escape => {
                self.abandon(engine);
                out.changed = true;
                State::Idle
            }
            Key::Space | Key::Convert => self.convert(typing, engine, out),
            Key::Hiragana => self.convert_to_kana(typing, false, out),
            Key::Katakana | Key::NonConvert => self.convert_to_kana(typing, true, out),
            // Moving the cursor inside the composition is not supported
            // yet; the keys are swallowed.
            _ => State::Composing(typing),
        }
    }

    /// Appends a typed character to the composition.
    fn type_char(
        &mut self,
        mut typing: Typing,
        c: char,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        let mut buffer = [0u8; 4];
        let keys: &str = c.encode_utf8(&mut buffer);
        match self.with_engine(&mut typing, engine, |engine| engine.input(keys, Want::NONE)) {
            Ok(composition) => {
                typing.adopt(composition);
                out.changed = true;
            }
            // A limit of the composition: the key is dropped.
            Err(EngineError::Refused) => {}
            Err(EngineError::Unavailable) => {
                self.engine_ok = false;
                if typing.is_empty() {
                    // Nothing is composed and nothing can be: the key does
                    // what it would in direct input.
                    out.add_commit(keys);
                    return State::Idle;
                }
                if typing.pending.chars().count() >= MAX_UNSENT_KEYS {
                    let mut text = typing.display();
                    text.push(c);
                    out.add_commit(&text);
                    return State::Idle;
                }
                typing.pending.push(c);
                typing.changed_locally();
                out.changed = true;
            }
        }
        if typing.is_empty() {
            State::Idle
        } else {
            State::Composing(typing)
        }
    }

    /// Space: asks the engine to convert the reading.
    fn convert(&mut self, mut typing: Typing, engine: &mut dyn Engine, out: &mut Outcome) -> State {
        let want = Want::BEST.with_segments();
        match self.with_engine(&mut typing, engine, |engine| engine.candidates(want, "")) {
            Ok(list) => {
                let segments = segments_of(list.candidates.first(), &typing.reading);
                out.changed = true;
                State::Converting(Conversion {
                    typing,
                    segments,
                    focus: 0,
                    listing: false,
                })
            }
            Err(EngineError::Unavailable) => {
                // No conversion without the engine; the kana stay as they
                // are and Enter still commits them.
                self.engine_ok = false;
                out.changed = true;
                State::Composing(typing)
            }
            Err(EngineError::Refused) => State::Composing(typing),
        }
    }

    /// F6 and F7: the whole reading as kana, as a conversion of one
    /// segment. Needs no engine.
    fn convert_to_kana(&mut self, typing: Typing, katakana: bool, out: &mut Outcome) -> State {
        let reading = typing.reading.clone();
        let mut segment = Segment::new(reading.clone(), reading);
        if katakana {
            segment.selected = segment.offer(to_katakana(&segment.reading));
        }
        out.changed = true;
        State::Converting(Conversion {
            typing,
            segments: vec![segment],
            focus: 0,
            listing: false,
        })
    }

    // -- Converting ---------------------------------------------------------

    fn key_converting(
        &mut self,
        mut conversion: Conversion,
        event: &KeyEvent,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if event.ctrl {
            return State::Converting(conversion);
        }
        let last = conversion.segments.len() - 1;
        match event.key {
            Key::Space | Key::Convert => {
                let step = if event.shift { -1 } else { 1 };
                self.step(&mut conversion, step, engine, out);
            }
            Key::Down => self.step(&mut conversion, 1, engine, out),
            Key::Up => self.step(&mut conversion, -1, engine, out),
            Key::PageDown => self.turn_page(&mut conversion, 1, engine, out),
            Key::PageUp => self.turn_page(&mut conversion, -1, engine, out),
            // Shift with an arrow would resize the segment; not yet.
            Key::Left if !event.shift => {
                move_focus(&mut conversion, |focus| focus.saturating_sub(1), out)
            }
            Key::Right if !event.shift => {
                move_focus(&mut conversion, |focus| (focus + 1).min(last), out);
            }
            Key::Home => move_focus(&mut conversion, |_| 0, out),
            Key::End => move_focus(&mut conversion, |_| last, out),
            Key::Hiragana | Key::Katakana | Key::NonConvert => {
                let segment = &mut conversion.segments[conversion.focus];
                let kana = if event.key == Key::Hiragana {
                    segment.reading.clone()
                } else {
                    to_katakana(&segment.reading)
                };
                segment.selected = segment.offer(kana);
                out.changed = true;
            }
            Key::Enter => {
                self.commit_conversion(conversion, engine, out);
                return State::Idle;
            }
            Key::Escape | Key::Backspace => {
                out.changed = true;
                return State::Composing(conversion.typing);
            }
            Key::Char(c) => {
                if conversion.listing
                    && let Some(digit) = c.to_digit(10)
                    && digit >= 1
                {
                    // Picks from the page on screen; a digit with nothing
                    // behind it does nothing.
                    let segment = &mut conversion.segments[conversion.focus];
                    let index = segment.selected / PAGE_SIZE * PAGE_SIZE + digit as usize - 1;
                    if index < segment.candidates.len() {
                        segment.selected = index;
                        conversion.listing = false;
                        conversion.focus = (conversion.focus + 1).min(last);
                        out.changed = true;
                    }
                } else {
                    // Typing on accepts the conversion and starts the next
                    // composition.
                    self.commit_conversion(conversion, engine, out);
                    return self.type_char(Typing::default(), c, engine, out);
                }
            }
            _ => {}
        }
        State::Converting(conversion)
    }

    /// Moves the selection of the focused segment by one, opening the
    /// candidate window.
    fn step(
        &mut self,
        conversion: &mut Conversion,
        by: isize,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        self.load_candidates(&mut conversion.segments[conversion.focus], engine);
        let segment = &mut conversion.segments[conversion.focus];
        let count = segment.candidates.len() as isize;
        segment.selected = (segment.selected as isize + by).rem_euclid(count) as usize;
        conversion.listing = true;
        out.changed = true;
    }

    /// Moves the selection to the first candidate of the next or previous
    /// page, if there is one.
    fn turn_page(
        &mut self,
        conversion: &mut Conversion,
        by: isize,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        self.load_candidates(&mut conversion.segments[conversion.focus], engine);
        let segment = &mut conversion.segments[conversion.focus];
        let page = (segment.selected / PAGE_SIZE) as isize + by;
        if page >= 0 && (page as usize) * PAGE_SIZE < segment.candidates.len() {
            segment.selected = page as usize * PAGE_SIZE;
        }
        conversion.listing = true;
        out.changed = true;
    }

    /// Asks the engine for the ways to write a segment, once.
    ///
    /// The protocol has no request for "candidates of this other reading",
    /// so the segment's reading is made the reading of the connection for a
    /// moment. The composition the host had is put back before anything
    /// builds on it again ([`Machine::synchronise`]).
    fn load_candidates(&mut self, segment: &mut Segment, engine: &mut dyn Engine) {
        if segment.complete {
            return;
        }
        if engine.connection().is_some() {
            self.synced = None;
            match engine.set_reading(&segment.reading, Want::top(SEGMENT_CANDIDATES)) {
                Ok(composition) => {
                    for candidate in composition.candidates {
                        segment.offer(candidate.text);
                    }
                    segment.complete = true;
                }
                Err(EngineError::Refused) => segment.complete = true,
                // Asked again the next time the list is opened.
                Err(EngineError::Unavailable) => self.engine_ok = false,
            }
        }
        // Always on offer, engine or not: the reading itself, both ways.
        segment.offer(segment.reading.clone());
        segment.offer(to_katakana(&segment.reading));
    }

    fn commit_conversion(
        &mut self,
        mut conversion: Conversion,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        // The host should see the commit against the reading it was made
        // from, not against the segment that was looked up last.
        let _ = self.synchronise(&mut conversion.typing, engine);
        self.commit(conversion.text(), engine, out);
    }

    // -- Talking to the engine ----------------------------------------------

    /// Makes the host's composition equal to `typing` if it is not: after a
    /// new connection, after typing without the engine, after a segment's
    /// candidates were looked up.
    fn synchronise(
        &mut self,
        typing: &mut Typing,
        engine: &mut dyn Engine,
    ) -> Result<(), EngineError> {
        let Some(connection) = engine.connection() else {
            self.synced = None;
            return Err(EngineError::Unavailable);
        };
        if self.synced == Some(connection) {
            return Ok(());
        }
        self.synced = None;
        if typing.kana.is_empty() {
            engine.cancel()?;
        } else {
            engine.set_reading(&typing.kana, Want::NONE)?;
        }
        if !typing.pending.is_empty() {
            // The host may make kana of keys that were typed while it was
            // away; what it answers is the composition from here on.
            let pending = std::mem::take(&mut typing.pending);
            match engine.input(&pending, Want::NONE) {
                Ok(composition) => typing.adopt(composition),
                Err(error) => {
                    typing.pending = pending;
                    return Err(error);
                }
            }
        }
        self.synced = Some(connection);
        Ok(())
    }

    /// Runs a request that builds on the composition, bringing the host up
    /// to date first. If the connection turns out to be dead, tries once
    /// more on a new one: a host that was restarted while the user paused
    /// is found again without losing a key.
    fn with_engine<R>(
        &mut self,
        typing: &mut Typing,
        engine: &mut dyn Engine,
        request: impl Fn(&mut dyn Engine) -> Result<R, EngineError>,
    ) -> Result<R, EngineError> {
        let mut result = Err(EngineError::Unavailable);
        for _ in 0..2 {
            result = self
                .synchronise(typing, engine)
                .and_then(|()| request(engine));
            match result {
                Err(EngineError::Unavailable) => self.synced = None,
                _ => break,
            }
        }
        result
    }

    /// Makes `text` final and tells the engine.
    fn commit(&mut self, text: String, engine: &mut dyn Engine, out: &mut Outcome) {
        if text.is_empty() {
            self.abandon(engine);
            out.changed = true;
            return;
        }
        out.add_commit(&text);
        self.tell_committed(&text, engine);
    }

    /// Tells the engine that the composition ended with `text` in the
    /// document. Best effort: the text is in the document either way.
    fn tell_committed(&mut self, text: &str, engine: &mut dyn Engine) {
        let connection = engine.connection();
        let told = match self.policy {
            // Nothing to learn from: the engine only hears that the
            // composition is over.
            Policy::Private | Policy::Disabled => engine.cancel(),
            Policy::Normal => engine.commit(text),
        };
        // Either request leaves the host with an empty composition, as
        // here.
        self.synced = connection.filter(|_| told.is_ok());
    }

    /// Tells the engine that the composition was given up.
    fn abandon(&mut self, engine: &mut dyn Engine) {
        let connection = engine.connection();
        let told = engine.cancel();
        self.synced = connection.filter(|_| told.is_ok());
    }
}

fn move_focus(conversion: &mut Conversion, to: impl FnOnce(usize) -> usize, out: &mut Outcome) {
    conversion.focus = to(conversion.focus);
    conversion.listing = false;
    out.changed = true;
}

/// Splits a conversion into the segments the user walks through.
///
/// The engine's segments are words, particles and endings included, which
/// is finer than anyone wants to step through. Words are grouped into
/// phrases with a rule of thumb: a word written only in hiragana belongs to
/// the phrase before it, and punctuation stands alone. The engine has the
/// information to do this properly (word classes); the protocol does not
/// carry it yet.
fn segments_of(best: Option<&Candidate>, reading: &str) -> Vec<Segment> {
    let whole = |text: &str| vec![Segment::new(reading.to_string(), text.to_string())];
    let Some(best) = best else {
        return whole(reading);
    };
    if best.text.is_empty() {
        return whole(reading);
    }
    let consistent = !best.segments.is_empty()
        && best
            .segments
            .iter()
            .all(|s| !s.reading.is_empty() && !s.surface.is_empty())
        && best
            .segments
            .iter()
            .map(|s| s.reading.as_str())
            .collect::<String>()
            == reading
        && best
            .segments
            .iter()
            .map(|s| s.surface.as_str())
            .collect::<String>()
            == best.text;
    if !consistent {
        return whole(&best.text);
    }

    let mut segments: Vec<Segment> = Vec::new();
    let mut previous = Script::Punctuation;
    for word in &best.segments {
        let kind = script(&word.surface);
        let joins = kind == Script::Hiragana && previous != Script::Punctuation;
        match segments.last_mut() {
            Some(segment) if joins => {
                segment.reading.push_str(&word.reading);
                segment.candidates[0].push_str(&word.surface);
            }
            _ => segments.push(Segment::new(word.reading.clone(), word.surface.clone())),
        }
        previous = kind;
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsubame_ipc::proto::Segment as Word;

    fn candidate(words: &[(&str, &str)]) -> Candidate {
        Candidate {
            text: words.iter().map(|(_, surface)| *surface).collect(),
            cost: 0,
            segments: words
                .iter()
                .map(|(reading, surface)| Word {
                    reading: reading.to_string(),
                    surface: surface.to_string(),
                    known: true,
                })
                .collect(),
        }
    }

    fn shape(segments: &[Segment]) -> Vec<(String, String)> {
        segments
            .iter()
            .map(|s| (s.reading.clone(), s.text().to_string()))
            .collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected
            .iter()
            .map(|(reading, text)| (reading.to_string(), text.to_string()))
            .collect()
    }

    #[test]
    fn words_are_grouped_into_phrases() {
        let best = candidate(&[
            ("きょう", "今日"),
            ("は", "は"),
            ("いい", "いい"),
            ("てんき", "天気"),
            ("です", "です"),
            ("ね", "ね"),
        ]);
        assert_eq!(
            shape(&segments_of(Some(&best), "きょうはいいてんきですね")),
            pairs(&[
                ("きょうはいい", "今日はいい"),
                ("てんきですね", "天気ですね")
            ])
        );
    }

    #[test]
    fn punctuation_stands_alone_and_hiragana_can_lead() {
        let best = candidate(&[
            ("そう", "そう"),
            ("です", "です"),
            ("、", "、"),
            ("たべ", "食べ"),
            ("ます", "ます"),
            ("。", "。"),
        ]);
        assert_eq!(
            shape(&segments_of(Some(&best), "そうです、たべます。")),
            pairs(&[
                ("そうです", "そうです"),
                ("、", "、"),
                ("たべます", "食べます"),
                ("。", "。"),
            ])
        );
        // Hiragana right after punctuation starts a phrase of its own.
        let best = candidate(&[("、", "、"), ("は", "は"), ("ねこ", "猫")]);
        assert_eq!(
            shape(&segments_of(Some(&best), "、はねこ")),
            pairs(&[("、", "、"), ("は", "は"), ("ねこ", "猫")])
        );
    }

    #[test]
    fn a_candidate_that_does_not_add_up_is_one_segment() {
        // No segments at all.
        let mut best = candidate(&[("ねこ", "猫")]);
        best.segments.clear();
        assert_eq!(
            shape(&segments_of(Some(&best), "ねこ")),
            pairs(&[("ねこ", "猫")])
        );
        // Readings that are not the reading.
        let best = candidate(&[("ねこ", "猫"), ("が", "が")]);
        assert_eq!(
            shape(&segments_of(Some(&best), "ねこを")),
            pairs(&[("ねこを", "猫が")])
        );
        // Surfaces that are not the text.
        let mut best = candidate(&[("ねこ", "猫")]);
        best.text = "犬".to_string();
        assert_eq!(
            shape(&segments_of(Some(&best), "ねこ")),
            pairs(&[("ねこ", "犬")])
        );
        // An empty word.
        let best = candidate(&[("ねこ", "猫"), ("", "")]);
        assert_eq!(
            shape(&segments_of(Some(&best), "ねこ")),
            pairs(&[("ねこ", "猫")])
        );
        // Nothing from the engine: the reading itself.
        assert_eq!(
            shape(&segments_of(None, "ねこ")),
            pairs(&[("ねこ", "ねこ")])
        );
    }

    #[test]
    fn outcomes_print_sizes() {
        let mut out = Outcome::default();
        out.add_commit("秘密");
        let printed = format!("{out:?}");
        assert!(!printed.contains("秘密"), "{printed}");
        assert!(printed.contains("<6 bytes>"), "{printed}");
    }
}
