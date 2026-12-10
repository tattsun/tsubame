//! The composition state machine: what a key does, and what is displayed.
//!
//! One [`Machine`] belongs to one place the user types into (on Windows:
//! one text service instance, which serves one thread). It is driven by
//! events — keys, focus changes, the application ending the composition,
//! a timer tick — and answers each with an [`Outcome`]; what to display
//! afterwards is read from [`Machine::preedit`] and
//! [`Machine::candidates`]. It never touches a document, a window or the
//! operating system.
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
//! * **Converting**: the reading split into phrases (文節) by the engine,
//!   each with a list of candidates that is fetched when it is first
//!   needed. One phrase has the focus; Space, Tab and the arrow keys walk
//!   its candidates, Left and Right move the focus, Shift with Left or
//!   Right makes the phrase shorter or longer, after which the engine
//!   converts everything from that phrase on again.
//!
//! The keys, stage by stage, are in the table of `docs/windows-testing.md`,
//! which the tests of this crate follow.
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
//!   it stands;
//! * a conversion that is on screen stays; what needs the engine (another
//!   phrase's candidates, resizing) does nothing until it is back.
//!
//! # What the engine is told, and what it is not
//!
//! * In a place with [`Policy::Disabled`] (a password field) nothing is
//!   sent at all.
//! * In a place with [`Policy::Private`] the connection is put into the
//!   protocol's *secure input* before the first key, and taken out of it
//!   before the first key somewhere else. The host then keeps nothing of
//!   what is committed. A host that does not know the setting (protocol
//!   version 1) is told that each composition was abandoned instead.
//! * A commit that the user takes back at once is taken back on the host
//!   too (`UNDO_COMMIT`), so that a slip does not teach it anything; see
//!   [`Machine::key_passed`].
//!
//! # Pushed updates
//!
//! The host may push better candidates for a reading it has already
//! answered. [`Machine::poll`] applies one to a conversion on screen only
//! while the user has done nothing to that conversion: no candidate
//! chosen, no focus moved, nothing resized. From the first such key on,
//! nothing the user sees is replaced. While typing (before Space) updates
//! are not looked at: live conversion is not built here.

use std::fmt;

use tsubame_ipc::proto::{Candidate, Composition, FixedPhrase, Phrase, Update, Want};

use crate::engine::{Engine, EngineError};
use crate::kana::{letter_cases, to_full_width_ascii, to_half_width, to_katakana};
use crate::key::{Key, KeyEvent};
use crate::view::{CandidatePage, Preedit, Size, Span, SpanStyle};

/// Candidates shown at once. They are picked with the keys 1 to 9.
pub const PAGE_SIZE: usize = 9;

/// How many keys a composition may collect while the engine is away before
/// it is committed as it stands.
pub const MAX_UNSENT_KEYS: usize = 24;

/// Candidates requested for a phrase.
const PHRASE_CANDIDATES: u8 = 64;

/// Most phrases a request may pin (the protocol's limit).
const MAX_FIXED: usize = 1024;

/// What Space types when nothing is being composed in Japanese input: the
/// full-width space. Shift+Space is left to the application, which types
/// the ordinary one.
const FULL_WIDTH_SPACE: &str = "\u{3000}";

/// What may be done in the place that has the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// An ordinary text field.
    Normal,
    /// A field whose contents should leave no trace (a private browsing
    /// window): composition works as usual, and the engine is told to keep
    /// nothing of what is committed (the protocol's secure input).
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

/// Things a machine has done, for diagnostics. Counts only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    /// Pushed updates that replaced a conversion on screen.
    pub updates_applied: u32,
    /// Pushed updates that arrived for a conversion on screen and changed
    /// nothing: the user had already worked on it, or it said the same.
    pub updates_ignored: u32,
    /// Commits taken back on the host because the user took them back.
    pub commits_undone: u32,
    /// Phrases made shorter or longer.
    pub resizes: u32,
}

/// The keys that produced a stretch of kana.
#[derive(Clone, PartialEq, Eq)]
struct Chunk {
    /// The keys as typed; empty if they are no longer known (part of the
    /// kana they produced was deleted).
    keys: String,
    /// How many characters of kana they produced.
    kana: usize,
}

/// How a composition changed, for keeping track of the typed keys.
#[derive(Clone, Copy)]
enum Change<'a> {
    /// These keys were typed.
    Typed(&'a str),
    /// The last key or kana was deleted.
    Erased,
    /// Nothing was typed: the host caught up with what it had missed.
    CaughtUp,
}

fn count(text: &str) -> usize {
    text.chars().count()
}

/// The characters `from..to` of `text`; less if it is shorter.
fn slice(text: &str, from: usize, to: usize) -> String {
    text.chars()
        .skip(from)
        .take(to.saturating_sub(from))
        .collect()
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
    /// The connection that has this reading and the host's revision of it
    /// there, if the host has it. Pushed updates are matched against it.
    revision: Option<(u64, u32)>,
    /// The typed keys behind `kana`, in order (F9 and F10 write them).
    chunks: Vec<Chunk>,
    /// The typed keys behind `pending`.
    loose: String,
}

impl Typing {
    fn is_empty(&self) -> bool {
        self.kana.is_empty() && self.pending.is_empty()
    }

    fn display(&self) -> String {
        format!("{}{}", self.kana, self.pending)
    }

    /// Takes over what the host says the composition is now.
    fn adopt(&mut self, composition: Composition, connection: Option<u64>, change: Change<'_>) {
        let before = count(&self.kana);
        let after = count(&composition.kana);
        let pending = count(&composition.pending);
        if let Change::Typed(keys) = change {
            self.loose.push_str(keys);
        }
        if after > before {
            // The keys that are no longer pending are the ones that made
            // the new kana.
            let used = count(&self.loose).saturating_sub(pending);
            let keys = slice(&self.loose, 0, used);
            self.loose = slice(&self.loose, used, usize::MAX);
            self.chunks.push(Chunk {
                keys,
                kana: after - before,
            });
        } else {
            self.forget_kana(before - after);
        }
        let loose = count(&self.loose);
        if loose > pending {
            self.loose = match change {
                // Deleting takes the last key away.
                Change::Erased => slice(&self.loose, 0, pending),
                _ => slice(&self.loose, loose - pending, usize::MAX),
            };
        } else if loose < pending {
            // Pending keys we did not see typed: what the host shows is
            // all there is to know about them.
            self.loose.clone_from(&composition.pending);
        }
        self.kana = composition.kana;
        self.pending = composition.pending;
        self.reading = composition.reading;
        self.revision = connection.map(|connection| (connection, composition.revision));
    }

    /// Drops the record of the keys behind the last `chars` kana.
    fn forget_kana(&mut self, mut chars: usize) {
        while chars > 0 {
            let Some(last) = self.chunks.last_mut() else {
                return;
            };
            if last.kana <= chars {
                chars -= last.kana;
                self.chunks.pop();
            } else {
                // Which of its keys made the kana that are left cannot be
                // told any more.
                last.kana -= chars;
                last.keys.clear();
                chars = 0;
            }
        }
    }

    /// Appends a key the host has not seen.
    fn type_locally(&mut self, c: char) {
        self.pending.push(c);
        self.loose.push(c);
        self.changed_locally();
    }

    /// What the host does for a backspace: the last pending key goes, or
    /// else the last kana.
    fn erase_locally(&mut self) {
        if self.pending.pop().is_some() {
            self.loose.pop();
        } else if self.kana.pop().is_some() {
            self.forget_kana(1);
        }
        self.changed_locally();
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

    /// The keys that were typed for the characters `from..to` of the
    /// reading. Where they are not known (a kana produced together with
    /// one that is outside the range, or with one that was deleted), the
    /// reading itself stands in.
    fn keys_of(&self, from: usize, to: usize) -> String {
        let mut out = String::new();
        let mut at = 0;
        for chunk in &self.chunks {
            let end = at + chunk.kana;
            if end > from && at < to {
                if at >= from && end <= to && !chunk.keys.is_empty() {
                    out.push_str(&chunk.keys);
                } else {
                    out.push_str(&slice(&self.reading, at.max(from), end.min(to)));
                }
            }
            at = end;
        }
        // What follows the kana with known keys: kana without a record (a
        // host that was caught up), then what the pending keys resolve to.
        let kana = count(&self.kana).max(at);
        if kana > at && kana > from && at < to {
            out.push_str(&slice(&self.reading, at.max(from), kana.min(to)));
        }
        let total = count(&self.reading);
        if to > kana && total > kana {
            if from <= kana && to >= total && !self.loose.is_empty() {
                out.push_str(&self.loose);
            } else {
                out.push_str(&slice(&self.reading, kana.max(from), to));
            }
        }
        out
    }
}

/// One phrase of a conversion.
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
        self.candidates
            .get(self.selected)
            .or(self.candidates.first())
            .map_or("", String::as_str)
    }

    fn chars(&self) -> usize {
        count(&self.reading)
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

    fn fixed(&self, with_text: bool) -> FixedPhrase {
        FixedPhrase {
            chars: u16::try_from(self.chars()).unwrap_or(u16::MAX),
            text: with_text.then(|| self.text().to_string()),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Conversion {
    /// What was typed, to return to on Escape.
    typing: Typing,
    /// Never empty; their readings, in order, are the reading.
    segments: Vec<Segment>,
    /// Which segment has the focus; always a valid index.
    focus: usize,
    /// `Some` while the candidate window is open: the candidate the
    /// focused segment had when it opened, which Escape goes back to.
    listing: Option<usize>,
    /// The user has done something to this conversion. From then on no
    /// pushed update changes it.
    touched: bool,
    /// The whole reading written out by a function key, not converted by
    /// the engine: Space converts it.
    plain: bool,
    /// The host may still push something for this conversion.
    awaiting: bool,
}

impl Conversion {
    fn text(&self) -> String {
        self.segments.iter().map(Segment::text).collect()
    }

    /// The segment that has the focus.
    fn focused(&mut self) -> Option<&mut Segment> {
        self.segments.get_mut(self.focus)
    }

    /// Where the focused segment starts and ends, in characters of the
    /// reading.
    fn focus_range(&self) -> (usize, usize) {
        let start: usize = self
            .segments
            .iter()
            .take(self.focus)
            .map(Segment::chars)
            .sum();
        let len = self.segments.get(self.focus).map_or(0, Segment::chars);
        (start, start + len)
    }

    /// The segments before the focus as pinned phrases, then the focused
    /// one with `chars` characters and no text. `None` if that is more
    /// than a request can carry.
    fn pins(&self, chars: usize, with_text: bool) -> Option<Vec<FixedPhrase>> {
        if self.focus >= MAX_FIXED {
            return None;
        }
        let mut fixed: Vec<FixedPhrase> = self
            .segments
            .iter()
            .take(self.focus)
            .map(|segment| segment.fixed(with_text))
            .collect();
        fixed.push(FixedPhrase {
            chars: u16::try_from(chars).ok()?,
            text: None,
        });
        Some(fixed)
    }

    /// Whether the segments still add up to the reading.
    fn adds_up(&self) -> bool {
        !self.segments.is_empty()
            && self.focus < self.segments.len()
            && self
                .segments
                .iter()
                .map(|segment| segment.reading.as_str())
                .collect::<String>()
                == self.typing.reading
    }
}

#[derive(Clone, PartialEq, Eq)]
enum State {
    Idle,
    Composing(Typing),
    Converting(Conversion),
}

/// What the host has been told about secure input on a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Secure {
    connection: u64,
    on: bool,
    /// False for a host that does not know the setting.
    supported: bool,
}

/// A commit that can still be taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Undo {
    /// The connection that was told.
    connection: u64,
    /// Characters committed.
    total: usize,
    /// How many of them have not been deleted again.
    left: usize,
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
    secure: Option<Secure>,
    undo: Option<Undo>,
    stats: Stats,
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
            secure: None,
            undo: None,
            stats: Stats::default(),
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

    /// Counts of what the machine has done.
    pub fn stats(&self) -> Stats {
        self.stats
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
        conversion.listing?;
        let segment = conversion.segments.get(conversion.focus)?;
        let first = segment.selected / PAGE_SIZE * PAGE_SIZE;
        let last = (first + PAGE_SIZE).min(segment.candidates.len());
        Some(CandidatePage {
            items: segment.candidates.get(first..last)?.to_vec(),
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
            // 変換 in direct input switches Japanese input on: the key has
            // no other use there, and it is where the thumb already is.
            Key::Convert if !self.open => return !event.ctrl && !event.alt,
            _ => {}
        }
        if !self.open || event.alt {
            return false;
        }
        match &self.state {
            // Only a key that starts a composition, or the space bar, and
            // only if there is an engine to compose with: without one the
            // user is typing direct input, spaces included.
            State::Idle => {
                !event.ctrl
                    && self.engine_ok
                    && match event.key {
                        Key::Char(_) => true,
                        Key::Space => !event.shift,
                        _ => false,
                    }
            }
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
        // Whatever was committed last, this key is not taking it back.
        self.undo = None;
        match event.key {
            Key::ToggleMode => self.switch_mode(!self.open, engine, &mut out),
            Key::ModeOn => self.switch_mode(true, engine, &mut out),
            Key::ModeOff => self.switch_mode(false, engine, &mut out),
            Key::Convert if !self.open => self.switch_mode(true, engine, &mut out),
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

    /// A key press that was not consumed has gone to the application.
    ///
    /// This is how the machine notices that the user takes back what they
    /// have just committed: Ctrl+Z as the very next key, or as many
    /// Backspaces in a row as the commit had characters. The host is then
    /// told to take the commit back as well (`UNDO_COMMIT`), so that what
    /// the commit taught it is unlearned. Any other key ends the chance;
    /// modifiers on their own do not count as keys.
    pub fn key_passed(&mut self, event: &KeyEvent, engine: &mut dyn Engine) {
        let Some(mut undo) = self.undo else {
            return;
        };
        let taken_back = match event.key {
            Key::Modifier => return,
            Key::Backspace if !event.ctrl && !event.alt => {
                undo.left = undo.left.saturating_sub(1);
                undo.left == 0
            }
            Key::Char('z' | 'Z') if event.ctrl && !event.alt && !event.shift => {
                if undo.left != undo.total {
                    // Part of it is deleted already; what the application
                    // undoes now is that deletion.
                    self.undo = None;
                    return;
                }
                true
            }
            _ => {
                self.undo = None;
                return;
            }
        };
        if !taken_back {
            self.undo = Some(undo);
            return;
        }
        self.undo = None;
        if engine.connection() == Some(undo.connection) && engine.undo_commit().is_ok() {
            self.stats.commits_undone += 1;
        }
    }

    /// Whether [`Machine::poll`] has something to wait for: a conversion on
    /// screen that the user has not worked on, for which the host may still
    /// push a better answer.
    pub fn wants_poll(&self) -> bool {
        matches!(&self.state, State::Converting(conversion)
            if conversion.awaiting && !conversion.touched)
    }

    /// Looks for a pushed update, without waiting, and applies it to the
    /// conversion on screen if the user has not worked on that conversion.
    /// Call it from a timer while [`Machine::wants_poll`] holds. Outside a
    /// conversion it does nothing, and takes nothing from the engine.
    pub fn poll(&mut self, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        if let State::Converting(conversion) = &mut self.state {
            Self::take_update(&mut self.stats, self.synced, conversion, engine, &mut out);
        }
        out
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
        self.undo = None;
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
        // Where the cursor is now is anybody's guess: nothing to take back.
        self.undo = None;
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
        match event.key {
            Key::Char(c) => self.type_char(Typing::default(), c, engine, out),
            Key::Space => {
                out.add_commit(FULL_WIDTH_SPACE);
                State::Idle
            }
            _ => State::Idle,
        }
    }

    // -- Composing ----------------------------------------------------------

    fn key_composing(
        &mut self,
        mut typing: Typing,
        event: &KeyEvent,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if event.ctrl && matches!(event.key, Key::Char(_) | Key::Space) {
            // No shortcuts inside a composition; the key is swallowed so
            // that it does not act on the document underneath.
            return State::Composing(typing);
        }
        match event.key {
            Key::Char(c) => self.type_char(typing, c, engine, out),
            Key::Backspace => {
                let erased =
                    self.with_engine(&mut typing, engine, |engine| engine.backspace(Want::NONE));
                match erased {
                    Ok(composition) => typing.adopt(composition, self.synced, Change::Erased),
                    Err(EngineError::Refused | EngineError::Unsupported) => {}
                    Err(EngineError::Unavailable) => {
                        self.engine_ok = false;
                        typing.erase_locally();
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
            Key::Hiragana
            | Key::Katakana
            | Key::HalfKatakana
            | Key::FullAlphanumeric
            | Key::HalfAlphanumeric
            | Key::NonConvert => {
                // The whole reading written another way, as a conversion
                // of one phrase. Needs no engine.
                let reading = typing.reading.clone();
                let keys = typing.keys_of(0, count(&reading));
                let mut segment = Segment::new(reading.clone(), reading.clone());
                segment.selected = segment.offer(rewritten(event.key, &reading, &keys, &reading));
                out.changed = true;
                State::Converting(Conversion {
                    typing,
                    segments: vec![segment],
                    focus: 0,
                    listing: None,
                    touched: true,
                    plain: true,
                    awaiting: false,
                })
            }
            // Moving the cursor inside the composition is not supported,
            // and there are no predictions for Tab to pick from: the keys
            // are swallowed.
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
                typing.adopt(composition, self.synced, Change::Typed(keys));
                out.changed = true;
            }
            // A limit of the composition: the key is dropped.
            Err(EngineError::Refused | EngineError::Unsupported) => {}
            Err(EngineError::Unavailable) => {
                self.engine_ok = false;
                if typing.is_empty() {
                    // Nothing is composed and nothing can be: the key does
                    // what it would in direct input.
                    out.add_commit(keys);
                    return State::Idle;
                }
                if count(&typing.pending) >= MAX_UNSENT_KEYS {
                    let mut text = typing.display();
                    text.push(c);
                    out.add_commit(&text);
                    return State::Idle;
                }
                typing.type_locally(c);
                out.changed = true;
            }
        }
        if typing.is_empty() {
            State::Idle
        } else {
            State::Composing(typing)
        }
    }

    /// Space: asks the engine to convert the reading into phrases.
    fn convert(&mut self, mut typing: Typing, engine: &mut dyn Engine, out: &mut Outcome) -> State {
        let asked = self.with_engine(&mut typing, engine, |engine| engine.phrases(&[]));
        let segments = match asked {
            Ok(list) => segments_from(list.phrases, &typing.reading)
                .filter(|_| list.found)
                // No phrases for this reading (it is not kana, for one):
                // it is shown as typed and can still be committed.
                .unwrap_or_else(|| whole(&typing.reading, None)),
            Err(EngineError::Unavailable) => {
                // No conversion without the engine; the kana stay as they
                // are and Enter still commits them.
                self.engine_ok = false;
                out.changed = true;
                return State::Composing(typing);
            }
            // A host that has no phrases (protocol version 1), or more
            // phrases than a reply can carry: the best conversion as one
            // phrase.
            Err(EngineError::Unsupported | EngineError::Refused) => {
                let best = self.with_engine(&mut typing, engine, |engine| {
                    engine.candidates(Want::BEST, "")
                });
                match best {
                    Ok(list) => whole(&typing.reading, list.candidates.first()),
                    Err(EngineError::Unavailable) => {
                        self.engine_ok = false;
                        out.changed = true;
                        return State::Composing(typing);
                    }
                    Err(_) => {
                        out.changed = true;
                        return State::Composing(typing);
                    }
                }
            }
        };
        out.changed = true;
        let mut conversion = Conversion {
            typing,
            segments,
            focus: 0,
            listing: None,
            touched: false,
            plain: false,
            awaiting: true,
        };
        // A better answer that arrived while the user was still typing
        // this reading is used from the start.
        Self::take_update(&mut self.stats, self.synced, &mut conversion, engine, out);
        State::Converting(conversion)
    }

    // -- Converting ---------------------------------------------------------

    fn key_converting(
        &mut self,
        mut conversion: Conversion,
        event: &KeyEvent,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if event.ctrl && matches!(event.key, Key::Char(_) | Key::Space) {
            return State::Converting(conversion);
        }
        let last = conversion.segments.len().saturating_sub(1);
        match event.key {
            Key::Space | Key::Convert if conversion.plain => {
                // What a function key wrote out is converted for real.
                out.changed = true;
                return self.convert(conversion.typing, engine, out);
            }
            Key::Space | Key::Convert | Key::Tab => {
                let step = if event.shift { -1 } else { 1 };
                self.step(&mut conversion, step, engine, out);
            }
            Key::Down => self.step(&mut conversion, 1, engine, out),
            Key::Up => self.step(&mut conversion, -1, engine, out),
            Key::PageDown => self.turn_page(&mut conversion, 1, engine, out),
            Key::PageUp => self.turn_page(&mut conversion, -1, engine, out),
            Key::Left if event.shift => self.resize(&mut conversion, -1, engine, out),
            Key::Right if event.shift => self.resize(&mut conversion, 1, engine, out),
            Key::Left => move_focus(&mut conversion, |focus| focus.saturating_sub(1), out),
            Key::Right => move_focus(&mut conversion, |focus| (focus + 1).min(last), out),
            Key::Home => move_focus(&mut conversion, |_| 0, out),
            Key::End => move_focus(&mut conversion, |_| last, out),
            Key::Hiragana
            | Key::Katakana
            | Key::HalfKatakana
            | Key::FullAlphanumeric
            | Key::HalfAlphanumeric
            | Key::NonConvert => {
                let (from, to) = conversion.focus_range();
                let keys = conversion.typing.keys_of(from, to);
                if let Some(segment) = conversion.focused() {
                    let text = rewritten(event.key, &segment.reading, &keys, segment.text());
                    segment.selected = segment.offer(text);
                    conversion.touched = true;
                    out.changed = true;
                }
            }
            Key::Enter => {
                self.commit_conversion(conversion, engine, out);
                return State::Idle;
            }
            Key::Escape if conversion.listing.is_some() => {
                // The first level: the list closes and the phrase is
                // written as it was before the list was opened.
                let before = conversion.listing.take();
                if let (Some(segment), Some(before)) = (conversion.focused(), before)
                    && before < segment.candidates.len()
                {
                    segment.selected = before;
                }
                out.changed = true;
            }
            Key::Escape | Key::Backspace => {
                out.changed = true;
                return State::Composing(conversion.typing);
            }
            Key::Char(c) => {
                if conversion.listing.is_some()
                    && let Some(digit) = c.to_digit(10)
                    && digit >= 1
                {
                    // Picks from the page on screen; a digit with nothing
                    // behind it does nothing.
                    if let Some(segment) = conversion.focused() {
                        let index = segment.selected / PAGE_SIZE * PAGE_SIZE + digit as usize - 1;
                        if index < segment.candidates.len() {
                            segment.selected = index;
                            conversion.listing = None;
                            conversion.focus = (conversion.focus + 1).min(last);
                            conversion.touched = true;
                            out.changed = true;
                        }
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
        self.load_candidates(conversion, engine);
        let Some(segment) = conversion.segments.get_mut(conversion.focus) else {
            return;
        };
        let before = segment.selected;
        let total = segment.candidates.len().max(1) as isize;
        segment.selected = (segment.selected as isize + by).rem_euclid(total) as usize;
        conversion.listing.get_or_insert(before);
        conversion.touched = true;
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
        self.load_candidates(conversion, engine);
        let Some(segment) = conversion.segments.get_mut(conversion.focus) else {
            return;
        };
        let before = segment.selected;
        let page = (segment.selected / PAGE_SIZE) as isize + by;
        if page >= 0 && (page as usize) * PAGE_SIZE < segment.candidates.len() {
            segment.selected = page as usize * PAGE_SIZE;
        }
        conversion.listing.get_or_insert(before);
        conversion.touched = true;
        out.changed = true;
    }

    /// Asks the engine for the ways to write the focused segment, once.
    /// The phrases before it are sent along as they are shown: they are
    /// the context the candidates are ranked in.
    fn load_candidates(&mut self, conversion: &mut Conversion, engine: &mut dyn Engine) {
        let Some(segment) = conversion.segments.get(conversion.focus) else {
            return;
        };
        if segment.complete {
            return;
        }
        let chars = segment.chars();
        let kana = [segment.reading.clone(), to_katakana(&segment.reading)];
        let alone = conversion.segments.len() == 1;
        let mut found: Vec<String> = Vec::new();
        let mut complete = true;
        // With the texts before it as shown. A host that cannot spell one
        // of them (a phrase written out by a function key) answers with
        // the kana alone; it is then asked with their lengths only.
        for with_text in [true, false] {
            let Some(fixed) = conversion.pins(chars, with_text) else {
                break;
            };
            let asked = self.with_engine(&mut conversion.typing, engine, |engine| {
                engine.phrase_candidates(&fixed, PHRASE_CANDIDATES)
            });
            match asked {
                Ok(texts)
                    if with_text
                        && conversion.focus > 0
                        && texts.iter().all(|text| kana.contains(text)) =>
                {
                    found = texts;
                }
                Ok(texts) => {
                    found = texts;
                    break;
                }
                // A host without phrases shows one, the whole reading,
                // whose candidates it does have.
                Err(EngineError::Unsupported) if alone => {
                    let asked = self.with_engine(&mut conversion.typing, engine, |engine| {
                        engine.candidates(Want::top(PHRASE_CANDIDATES), "")
                    });
                    match asked {
                        Ok(list) => found = list.candidates.into_iter().map(|c| c.text).collect(),
                        Err(EngineError::Unavailable) => {
                            self.engine_ok = false;
                            complete = false;
                        }
                        Err(_) => {}
                    }
                    break;
                }
                Err(EngineError::Unsupported | EngineError::Refused) => break,
                // Asked again the next time the list is opened.
                Err(EngineError::Unavailable) => {
                    self.engine_ok = false;
                    complete = false;
                    break;
                }
            }
        }
        if !conversion.adds_up() {
            // Catching a new host up changed the reading under the
            // conversion. It should not; if it does, what it offers is for
            // another reading.
            found.clear();
        }
        let Some(segment) = conversion.segments.get_mut(conversion.focus) else {
            return;
        };
        for text in found {
            segment.offer(text);
        }
        segment.complete = complete;
        // Always on offer, engine or not: the reading itself, both ways.
        segment.offer(segment.reading.clone());
        segment.offer(to_katakana(&segment.reading));
    }

    /// Shift with an arrow: makes the focused phrase one character shorter
    /// or longer. The phrases before it stay as they are; the engine
    /// converts the rest again.
    fn resize(
        &mut self,
        conversion: &mut Conversion,
        by: isize,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        conversion.touched = true;
        let (start, end) = conversion.focus_range();
        let total = count(&conversion.typing.reading);
        let Some(chars) = (end - start).checked_add_signed(by) else {
            return;
        };
        if chars < 1 || start + chars > total {
            return;
        }
        for with_text in [true, false] {
            let Some(fixed) = conversion.pins(chars, with_text) else {
                return;
            };
            let asked = self.with_engine(&mut conversion.typing, engine, |engine| {
                engine.phrases(&fixed)
            });
            let phrases = match asked {
                Ok(list) if list.found => list.phrases,
                // Not with these spellings in front; perhaps without.
                Ok(_) => continue,
                Err(EngineError::Unavailable) => {
                    self.engine_ok = false;
                    return;
                }
                Err(_) => return,
            };
            let Some(mut segments) = segments_from(phrases, &conversion.typing.reading) else {
                return;
            };
            // The reply must keep what was pinned: the same phrases in
            // front, and the resized one as long as asked.
            let kept = segments
                .iter()
                .zip(&conversion.segments)
                .take(conversion.focus)
                .all(|(new, old)| new.reading == old.reading);
            let resized = segments
                .get(conversion.focus)
                .is_some_and(|segment| segment.chars() == chars);
            if !kept || !resized || !conversion.adds_up() {
                return;
            }
            // In front of the focus: ours, with the choices made there.
            conversion.segments.truncate(conversion.focus);
            conversion
                .segments
                .extend(segments.drain(conversion.focus..));
            conversion.listing = None;
            self.stats.resizes += 1;
            out.changed = true;
            return;
        }
    }

    fn commit_conversion(
        &mut self,
        mut conversion: Conversion,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        // The host should see the commit against the reading it was made
        // from, also when it is a new host that never saw that reading.
        let _ = self.synchronise(&mut conversion.typing, engine);
        self.commit(conversion.text(), engine, out);
    }

    /// Applies a pushed update to a conversion, if one has arrived for its
    /// reading and the user has not worked on it.
    fn take_update(
        stats: &mut Stats,
        synced: Option<u64>,
        conversion: &mut Conversion,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        if !conversion.awaiting {
            return;
        }
        if conversion.touched {
            // Whatever arrives now is too late; it is left with the engine,
            // which drops it when the reading changes.
            conversion.awaiting = false;
            return;
        }
        let Some((connection, update)) = engine.poll_update() else {
            return;
        };
        if synced != Some(connection)
            || conversion.typing.revision != Some((connection, update.revision))
        {
            stats.updates_ignored += 1;
            return;
        }
        conversion.awaiting = !update.last;
        if apply_update(conversion, &update) {
            stats.updates_applied += 1;
            out.changed = true;
        } else {
            stats.updates_ignored += 1;
        }
    }

    // -- Talking to the engine ----------------------------------------------

    /// What must be right on a connection before anything is composed on
    /// it: whether the host keeps what is committed, and that its left
    /// context is not another document's.
    fn prepare(&mut self, connection: u64, engine: &mut dyn Engine) -> Result<(), EngineError> {
        let private = self.policy == Policy::Private;
        // A connection the host has not been told anything on starts out
        // of secure input.
        let told = self
            .secure
            .filter(|secure| secure.connection == connection)
            .unwrap_or(Secure {
                connection,
                on: false,
                supported: true,
            });
        if told.on != private && told.supported {
            let on = match engine.set_secure(private) {
                Ok(()) => Secure {
                    connection,
                    on: private,
                    supported: true,
                },
                // A host from before the setting existed. Commits in a
                // private place are then not reported to it at all.
                Err(EngineError::Unsupported | EngineError::Refused) => Secure {
                    connection,
                    on: false,
                    supported: false,
                },
                Err(EngineError::Unavailable) => return Err(EngineError::Unavailable),
            };
            self.secure = Some(on);
        } else {
            self.secure = Some(told);
        }
        if self.stale_context && engine.set_left_context("").is_ok() {
            self.stale_context = false;
        }
        Ok(())
    }

    /// Whether the host keeps nothing of what is committed on `connection`.
    fn is_secure(&self, connection: u64) -> bool {
        self.secure
            .is_some_and(|secure| secure.connection == connection && secure.on)
    }

    /// Makes the host's composition equal to `typing` if it is not: after a
    /// new connection, or after typing without the engine.
    fn synchronise(
        &mut self,
        typing: &mut Typing,
        engine: &mut dyn Engine,
    ) -> Result<(), EngineError> {
        let Some(connection) = engine.connection() else {
            self.synced = None;
            return Err(EngineError::Unavailable);
        };
        self.prepare(connection, engine)?;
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
                Ok(composition) => {
                    typing.adopt(composition, Some(connection), Change::CaughtUp);
                }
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
        // Whether the host has the reading this text was made from.
        let in_step = connection.is_some() && connection == self.synced;
        let commit = match self.policy {
            Policy::Normal => true,
            // Only to a host that has been told to keep nothing of it.
            Policy::Private => in_step && connection.is_some_and(|id| self.is_secure(id)),
            Policy::Disabled => false,
        };
        let told = if commit {
            engine.commit(text)
        } else {
            // The engine only hears that the composition is over.
            engine.cancel()
        };
        // Either request leaves the host with an empty composition, as
        // here.
        self.synced = connection.filter(|_| told.is_ok());
        self.undo = match connection {
            Some(connection)
                if told.is_ok() && in_step && commit && self.policy == Policy::Normal =>
            {
                let total = count(text);
                Some(Undo {
                    connection,
                    total,
                    left: total,
                })
            }
            _ => None,
        };
    }

    /// Tells the engine that the composition was given up.
    fn abandon(&mut self, engine: &mut dyn Engine) {
        let connection = engine.connection();
        let told = engine.cancel();
        self.synced = connection.filter(|_| told.is_ok());
    }
}

fn move_focus(conversion: &mut Conversion, to: impl FnOnce(usize) -> usize, out: &mut Outcome) {
    conversion.focus = to(conversion.focus).min(conversion.segments.len().saturating_sub(1));
    conversion.listing = None;
    conversion.touched = true;
    out.changed = true;
}

/// The reading as one segment, written as `best` says if it says anything.
fn whole(reading: &str, best: Option<&Candidate>) -> Vec<Segment> {
    let text = match best {
        Some(best) if !best.text.is_empty() => best.text.clone(),
        _ => reading.to_string(),
    };
    vec![Segment::new(reading.to_string(), text)]
}

/// The engine's phrases as segments, if they are a split of `reading`:
/// none empty, and their readings, in order, the reading.
fn segments_from(phrases: Vec<Phrase>, reading: &str) -> Option<Vec<Segment>> {
    let sound = !phrases.is_empty()
        && phrases
            .iter()
            .all(|phrase| !phrase.reading.is_empty() && !phrase.text.is_empty())
        && phrases
            .iter()
            .map(|phrase| phrase.reading.as_str())
            .collect::<String>()
            == reading;
    sound.then(|| {
        phrases
            .into_iter()
            .map(|phrase| Segment::new(phrase.reading, phrase.text))
            .collect()
    })
}

/// What a function key makes of a phrase: `reading` is its kana, `keys`
/// the keys typed for it, `current` how it is written now. Keys that have
/// several spellings step to the next one each time they are pressed.
fn rewritten(key: Key, reading: &str, keys: &str, current: &str) -> String {
    let next = |spellings: Vec<String>| {
        let at = spellings.iter().position(|spelling| spelling == current);
        let index = at.map_or(0, |at| (at + 1) % spellings.len().max(1));
        spellings.get(index).cloned().unwrap_or_default()
    };
    match key {
        Key::Katakana => to_katakana(reading),
        Key::HalfKatakana => to_half_width(reading),
        Key::FullAlphanumeric => next(
            letter_cases(keys)
                .iter()
                .map(|case| to_full_width_ascii(case))
                .collect(),
        ),
        Key::HalfAlphanumeric => next(letter_cases(keys)),
        // 無変換 steps through the kana: hiragana, katakana, half-width.
        Key::NonConvert => next(vec![
            reading.to_string(),
            to_katakana(reading),
            to_half_width(reading),
        ]),
        _ => reading.to_string(),
    }
}

/// Makes a conversion the user has not worked on show the first candidate
/// of a pushed update. Returns whether anything changed.
///
/// An update carries a whole conversion and the words it is made of, not
/// phrases. The phrases on screen are kept wherever the update's words
/// allow it: a boundary between two phrases stays if it is also a boundary
/// between two words of the update. Where it is not, the phrases on both
/// sides become one. Nothing is guessed: with an update that has no usable
/// words the conversion becomes a single phrase, which the user can still
/// make shorter.
fn apply_update(conversion: &mut Conversion, update: &Update) -> bool {
    let Some(best) = update.candidates.first() else {
        return false;
    };
    if best.text.is_empty() || best.text == conversion.text() {
        return false;
    }
    let reading = &conversion.typing.reading;
    let words_add_up = !best.segments.is_empty()
        && best
            .segments
            .iter()
            .all(|word| !word.reading.is_empty() && !word.surface.is_empty())
        && best
            .segments
            .iter()
            .map(|word| word.reading.as_str())
            .collect::<String>()
            == *reading
        && best
            .segments
            .iter()
            .map(|word| word.surface.as_str())
            .collect::<String>()
            == best.text;

    let mut segments: Vec<Segment> = Vec::new();
    if words_add_up {
        // Walk both splits of the reading; cut where both have a boundary.
        let mut words = best.segments.iter().peekable();
        let mut word_end = 0;
        let mut phrase_end = 0;
        let mut pending = Segment::new(String::new(), String::new());
        let mut previous = String::new();
        for old in &conversion.segments {
            phrase_end += old.chars();
            pending.reading.push_str(&old.reading);
            previous.push_str(old.text());
            while word_end < phrase_end {
                let Some(word) = words.next() else {
                    break;
                };
                word_end += count(&word.reading);
                if let Some(text) = pending.candidates.first_mut() {
                    text.push_str(&word.surface);
                }
            }
            if word_end == phrase_end {
                // What was shown stays on offer as the second candidate.
                pending.offer(std::mem::take(&mut previous));
                segments.push(std::mem::replace(
                    &mut pending,
                    Segment::new(String::new(), String::new()),
                ));
            }
        }
        let sound = pending.reading.is_empty()
            && words.peek().is_none()
            && segments
                .iter()
                .all(|segment| !segment.reading.is_empty() && !segment.text().is_empty());
        if !sound {
            segments.clear();
        }
    }
    if segments.is_empty() {
        let mut segment = Segment::new(reading.clone(), best.text.clone());
        segment.offer(conversion.text());
        segments.push(segment);
    }
    conversion.segments = segments;
    conversion.focus = 0;
    conversion.listing = None;
    true
}
