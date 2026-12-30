//! The composition state machine: what a key does, and what is displayed.
//!
//! One [`Machine`] belongs to one place the user types into (on Windows:
//! one text service instance, which serves one thread). Keys, focus
//! changes, the application ending the composition and a timer tick drive
//! it. It answers each with an [`Outcome`]; [`Machine::preedit`] and
//! [`Machine::candidates`] say what to display afterwards. It never touches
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
//!   kana yet. Nothing is converted until the user asks. Left, Right, Home
//!   and End move the cursor inside what was typed; keys are typed, and
//!   Backspace and Delete delete, where it is.
//! * **Converting**: the reading split into phrases (文節) by the engine,
//!   each with a list of candidates that is fetched when it is first
//!   needed. Space, Tab, Up and Down walk the candidates of the phrase
//!   that has the focus. Left and Right move the focus. Shift with
//!   Left or Right makes the phrase shorter or longer, after which the
//!   engine converts everything from that phrase on again.
//!
//! The keys named here are those of the Microsoft IME preset; the key table
//! in use decides ([`crate::keymap`]). `docs/windows-testing.md` lists the
//! preset's keys, stage by stage; the tests of this crate follow it.
//!
//! # Suggestions
//!
//! A host that is asked to (`HostEngine::suggestion_setting`) sends with
//! each composition what the user may be about to type: phrases they
//! committed before, and dictionary words that begin with what is typed.
//! They are listed under the composition ([`Machine::suggestions`]) while
//! typing in hiragana mode in an ordinary field, with the cursor at the end
//! and outside a Latin run.
//!
//! Tab or Down enters the list at the first suggestion, Shift+Tab or Up at
//! the last; there they move the selection, as Space does, and the
//! composition shows the selected suggestion. Enter, or the digit of a
//! suggestion, commits it; typing on commits the selected one and starts
//! the next composition. Shift+Delete takes it off the list for good (on a
//! Mac the delete key does, which is Backspace elsewhere; Ctrl+Delete does
//! too): out of the input history, and out of what the dictionaries
//! suggest. Escape and Backspace go back to what was typed; most
//! other keys leave the list and then do what they do while typing.
//!
//! The host takes a committed suggestion for its whole reading, so that it
//! is learned and remembered like a conversion.
//!
//! # Widths, and Latin words
//!
//! In Japanese input a symbol key types the full-width symbol (`？`).
//! Digits are shown full-width while they are typed, and committed that way
//! unless they are converted. The engine is given the digits as typed, so
//! that its conversions have them half-width (`2024年`), and the symbols
//! full-width, as the text is to contain them. In a live composition the
//! digits on screen keep their width when Space asks for the phrases
//! (`２０２４年`, `Live::keep_on_screen`); the host's form follows among the
//! candidates.
//!
//! A capital letter starts a *Latin run*: from there on the keys go into
//! the composition as they are (`Windows11`), without the host, until the
//! composition ends or the cursor moves. After two capitals or more in a
//! row (`PC`), the next small letter is kana again (`PCを`). The run is
//! part of the reading and is converted with it.
//!
//! # The cursor
//!
//! The host's composer only appends and deletes at the end. The machine
//! therefore gives the host what is in front of the cursor and keeps what
//! is behind it to itself. Moving the cursor costs one `SET_READING` at the
//! next key; the whole reading is sent before a conversion or a commit.
//!
//! # Taking a commit back
//!
//! Ctrl+Backspace as the very next key after Enter puts the composition
//! back as it was before the Enter, if the document still has the committed
//! text in front of the cursor ([`Outcome::retract`]). The host is told to
//! forget what the commit taught it.
//!
//! # Reconversion
//!
//! 変換 with nothing composed makes text that is already in the document a
//! conversion again (再変換): the selection, or with only a caret, the
//! phrase there. The machine cannot read the document: it asks the platform
//! layer to ([`Outcome::reconvert`]), is given the text
//! ([`Machine::reconvert`]) and answers which part of it is the composition
//! now ([`Outcome::reconverted`]). An application can start the same through
//! the platform (on Windows, `ITfFnReconversion`).
//!
//! From there it is an ordinary conversion, shown as the text was written,
//! with the candidate list of the first phrase open. Escape closes the
//! list, then shows the reading, then puts the original text back. A
//! commit teaches the host only what the user changed. Nothing is taught by
//! a reconversion that is cancelled or committed unchanged, nor by one
//! whose host was lost on the way: the new host cannot tell it from typing.
//! In direct input 変換 switches Japanese input on and reconverts a
//! selection, but not the phrase at a caret.
//!
//! # Eaten keys
//!
//! Windows asks twice about every key: first whether the input method
//! *would* take it, then to actually take it, and the two answers must
//! agree. [`Machine::would_eat`] is the first question; it changes nothing.
//! [`Machine::key_down`] decides the same way, and a key it takes is
//! consumed whatever happens next, including the engine failing halfway.
//!
//! # When the engine is not there
//!
//! The engine host keeps the composition of each connection and forgets it
//! when the connection ends. The machine therefore keeps its own copy of
//! the kana and the pending keys, taken from the host's replies, and
//! remembers which connection it last agreed with. Before any request that
//! builds on earlier ones it checks the connection; on a new one it sends
//! the composition again (`SET_READING` with the kana, `INPUT` with the
//! pending keys), and typing continues as if nothing had happened.
//!
//! While there is no engine at all:
//!
//! * with nothing composed, keys are not eaten: the user types direct
//!   input, and each key release asks once more whether the engine is back.
//!   Only if one is on its way ([`Engine::coming`]) does typing start a
//!   composition, which the engine is given when it is there;
//! * with a composition on screen, keys are still eaten. Typed characters
//!   are appended to the pending keys as they are and Backspace removes
//!   them again, so nothing is lost; the engine is given them together when
//!   it returns. Enter commits what is displayed, or with an engine on its
//!   way waits until that has made kana of the pending keys. If the engine
//!   stays away for more than [`MAX_UNSENT_KEYS`] keys, the text is
//!   committed as it stands;
//! * a conversion that is on screen stays. A list that was not fetched
//!   before has only the text shown and the forms of its phrase until the
//!   engine is back, and resizing does nothing.
//!
//! # What the engine is told, and what it is not
//!
//! * In a place with [`Policy::Disabled`] (a password field) nothing is
//!   sent at all.
//! * In a place with [`Policy::Private`] the connection is put into the
//!   protocol's *secure input* before the first key, and taken out of it
//!   before the first key somewhere else. The host then keeps nothing of
//!   what is committed. A host that does not know the setting (protocol 1)
//!   is told that each composition was abandoned instead.
//! * A commit that the user takes back at once is taken back on the host
//!   too (`UNDO_COMMIT`), so that a slip does not teach it anything; see
//!   [`Machine::key_passed`].
//!
//! # Pushed updates
//!
//! The host may push better candidates for a reading it has already
//! answered. [`Machine::poll`] applies them to a conversion on screen only
//! until the user chooses a candidate, moves the focus or resizes a phrase:
//! from then on nothing the user sees is replaced.
//!
//! # Live conversion
//!
//! With live conversion on (the setting `live`, which the host keeps;
//! `docs/live-conversion.md`), a composition typed in hiragana mode is a
//! *live* one: the host converts while the user types, and says what to
//! show. The host then owns the reading: every key goes to it as an edit at
//! the caret (`EDIT`), and the reply is what is displayed, word by word.
//! Between keys the host pushes new displays (a pause converted the last
//! word, the model answered), which [`Machine::poll`] takes. The keys are
//! the key table's for a composition:
//!
//! * characters, Backspace, Delete and the caret moves act at the caret;
//! * Convert (Space) opens the conversion of what is displayed, phrase by
//!   phrase, as it is on screen. Cancel or step back (Escape, Backspace)
//!   goes back to live typing. Typing on commits the conversion: what the
//!   user chose is never replaced;
//! * Commit (Enter) commits what is shown, or first converts what is still
//!   kana, as the setting `live.enter` says ([`EnterMode`]);
//! * Cancel (Escape) abandons the composition.
//!
//! Writing the reading another way (F6 to F10, 無変換), switching to another
//! input mode and losing the host end live conversion for the composition.
//! It continues as an ordinary one, from its reading (what was converted
//! shows as kana again; Space converts it), and keys typed without a host
//! are kept as above. A capital letter starts a Latin run as above, which
//! goes into the reading as typed ([`Edit::SetReading`]) and is converted
//! with it.
//!
//! The settings are read (`GET_SETTING` of `live`, and of `live.enter` when
//! the settings' generation moved) when the focus comes to a place and when
//! a key is released with nothing composed, once per composition, so that
//! the key that starts a composition does not wait for them. A change
//! therefore takes effect with the composition after the next such moment,
//! or after [`Machine::settings_changed`]. A host without live conversion
//! (protocol 6 and older) is not asked again on that connection. A
//! sandboxed process ([`Engine::sandboxed`]: a Store application, the Start
//! menu) is never asked and has no live conversion, whatever the setting
//! says: the host does not serve it to sandboxed connections
//! (`docs/ipc-security.md`).

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use tsubame_ipc::proto::codec::is_reconvert_range;
use tsubame_ipc::proto::{
    Candidate, Chosen, Composition, Display, Edit, EnterMode, FixedPhrase, MAX_READING_BYTES,
    MAX_RECONVERT_BYTES, Phrase, PieceState, Suggestion, SuggestionSource, Update, Want,
};
use tsubame_ipc::settings::{LIVE, LIVE_ENTER};

use crate::engine::{Engine, EngineError};
use crate::hints::Hints;
use crate::kana::{
    Form, digit_runs, forms, full_width_symbol, letter_cases, to_full_width_ascii,
    to_full_width_digit, to_half_width, to_katakana, widen_digits,
};
use crate::kana_input::{is_sound_mark, with_sound_mark};
use crate::key::{Key, KeyEvent};
use crate::keymap::{Action, Keymap, Preset, Stage, System};
use crate::mode::InputMode;
use crate::view::{CandidatePage, Preedit, Size, Span, SpanStyle, SuggestionList, WholeList};

/// Candidates shown at once, and suggestions at most. They are picked with
/// the keys 1 to 9.
pub const PAGE_SIZE: usize = 9;

/// How many keys a composition may collect while the engine is away before
/// it is committed as it stands.
pub const MAX_UNSENT_KEYS: usize = 24;

/// How long a composition may get by keys that are not sent to the host
/// one by one (a Latin run). Short of what the host accepts as a reading,
/// so that it can still be converted.
const MAX_COMPOSED_BYTES: usize = MAX_READING_BYTES / 4;

/// Candidates requested for a phrase, in one request: the first page of
/// its list, and each page after it (protocol 8).
const PHRASE_CANDIDATES: u8 = 64;

/// Most requests one key makes for the next page of a list: a host that
/// starts the list again (it was restarted, or the phrase's list changed)
/// answers with its first page, which may bring nothing new.
const PAGE_TRIES: usize = 3;

/// Most phrases a request may pin (the protocol's limit).
const MAX_FIXED: usize = 1024;

/// Characters on each side of a selection that a reconversion sends to the
/// host along with it: the text before it is context, and at a caret the
/// phrase is found among them.
pub const RECONVERT_CONTEXT_CHARS: usize = 64;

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
    /// Whether [`Machine::is_open`], [`Machine::input_mode`] or
    /// [`Machine::kana_input`] changed.
    pub mode_changed: bool,
    /// The user switched between kana input and romaji input
    /// ([`Machine::kana_input`]). The platform layer keeps the choice as
    /// the user's setting.
    pub kana_input_changed: bool,
    /// The user pressed the key that switches private mode
    /// ([`Action::TogglePrivateMode`]). The platform layer switches it
    /// ([`crate::private`]).
    pub toggle_private_mode: bool,
    /// The last commit is taken back (Ctrl+Backspace): this is the text
    /// it put into the document. If it is still right in front of the
    /// cursor, the platform layer makes it the composition again, showing
    /// [`Machine::preedit`] in its place. If not, or if the document
    /// cannot be read, the platform layer leaves the document alone and
    /// calls [`Machine::composition_terminated`]: the text stays committed.
    pub retract: Option<String>,
    /// The user asked for a reconversion. The platform layer reads the
    /// text around the cursor and passes it to [`Machine::reconvert`]
    /// before the next event: with [`Reach::Selection`] only if something
    /// is selected. If the document cannot be read, nothing happens.
    pub reconvert: Option<Reach>,
    /// After [`Machine::reconvert`]: the characters of the text it was
    /// given that are now the composition. The platform layer makes them
    /// the composition, showing [`Machine::preedit`] in their place (which
    /// reads the same until the user changes something).
    pub reconverted: Option<Range<usize>>,
    /// After [`Machine::reconvert`] that took nothing: why, for
    /// diagnostics.
    pub missed: Option<Missed>,
}

/// Why [`Machine::reconvert`] took nothing ([`Outcome::missed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missed {
    /// Nothing may be composed here, or something is being composed.
    NotIdle,
    /// The text given has nothing to convert on the line of the selection.
    NoText,
    /// The host could not be asked: no connection, bringing it up to date
    /// failed, or the request failed for want of an engine.
    HostAway,
    /// The host does not reconvert (an older protocol) or refused the text.
    HostRefused,
    /// The host found nothing to convert there.
    NotFound,
    /// The host's phrases do not spell the text: it is left alone.
    Mismatch,
}

/// What a reconversion may take from the document ([`Outcome::reconvert`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The selection; with only a caret, nothing.
    Selection,
    /// The selection or, with only a caret, the phrase there.
    SelectionOrCaret,
}

/// Text of the document for a reconversion, as the platform layer read
/// it: the selection with what surrounds it.
#[derive(Clone, PartialEq, Eq)]
pub struct Surrounding {
    /// The selection and the text around it. Only the line it is on is
    /// used, and of that only some characters on each side.
    pub text: String,
    /// Where the selection starts, in characters of `text`.
    pub start: usize,
    /// Where it ends; `start` if there is only a caret.
    pub end: usize,
}

impl fmt::Debug for Surrounding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Surrounding")
            .field("text", &Size(&self.text))
            .field("start", &self.start)
            .field("end", &self.end)
            .finish()
    }
}

impl Surrounding {
    /// The text of a document in UTF-16, with the selection at `start..end`
    /// in UTF-16 units. A broken surrogate becomes U+FFFD (one unit stays
    /// one character), which no reconversion takes. `None` if the selection
    /// is outside the text or cuts a character in two.
    pub fn from_utf16(units: &[u16], start: usize, end: usize) -> Option<Surrounding> {
        let text: String = char::decode_utf16(units.iter().copied())
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
        let offsets = utf16_offsets(&text);
        let start = offsets.binary_search(&start).ok()?;
        let end = offsets.binary_search(&end).ok()?;
        (start <= end).then_some(Surrounding { text, start, end })
    }

    /// Where the characters `chars` of the text are in UTF-16 units: how a
    /// platform that counts so finds [`Outcome::reconverted`]. `None` if
    /// they are not within the text.
    pub fn utf16_range(&self, chars: Range<usize>) -> Option<Range<usize>> {
        let offsets = utf16_offsets(&self.text);
        let start = *offsets.get(chars.start)?;
        let end = *offsets.get(chars.end)?;
        (start <= end).then_some(start..end)
    }

    /// What is sent to the host: the line the selection is on, at most
    /// [`RECONVERT_CONTEXT_CHARS`] on each side of it, and the selection in
    /// it. Also the number of characters cut off in front. `None` if the
    /// selection is not within the text, spans a line break, or is too
    /// long to send.
    fn line(&self) -> Option<(String, u16, u16, usize)> {
        let chars: Vec<char> = self.text.chars().collect();
        if self.start > self.end || self.end > chars.len() {
            return None;
        }
        if chars[self.start..self.end].iter().copied().any(breaks) {
            return None;
        }
        let line_start = chars[..self.start]
            .iter()
            .copied()
            .rposition(breaks)
            .map_or(0, |at| at + 1);
        let line_end = chars[self.end..]
            .iter()
            .copied()
            .position(breaks)
            .map_or(chars.len(), |at| self.end + at);
        let from = line_start.max(self.start.saturating_sub(RECONVERT_CONTEXT_CHARS));
        let to = line_end.min(self.end + RECONVERT_CONTEXT_CHARS);
        let text: String = chars[from..to].iter().collect();
        let start = u16::try_from(self.start - from).ok()?;
        let end = u16::try_from(self.end - from).ok()?;
        (text.len() <= MAX_RECONVERT_BYTES && is_reconvert_range(&text, start, end))
            .then_some((text, start, end, from))
    }
}

/// Where each character of `text` starts in UTF-16 units, and where the
/// text ends: one more entry than there are characters, in rising order.
fn utf16_offsets(text: &str) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(text.len() + 1);
    let mut at = 0;
    offsets.push(at);
    for c in text.chars() {
        at += c.len_utf16();
        offsets.push(at);
    }
    offsets
}

/// Whether `c` ends the text a reconversion may see: a line break or other
/// control character; U+FFFC, an object embedded in the document (a
/// picture, say), which writing the text back would destroy; U+FFFD, a
/// broken surrogate; and the Unicode line and paragraph separators.
fn breaks(c: char) -> bool {
    c.is_control() || matches!(c, '\u{fffc}' | '\u{fffd}' | '\u{2028}' | '\u{2029}')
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
            .field("kana_input_changed", &self.kana_input_changed)
            .field("toggle_private_mode", &self.toggle_private_mode)
            .field("retract", &self.retract.as_deref().map(Size))
            .field("reconvert", &self.reconvert)
            .field("reconverted", &self.reconverted)
            .field("missed", &self.missed)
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
    /// Commits made a composition again (Ctrl+Backspace).
    pub retractions: u32,
    /// Displays of a live composition pushed by the host and taken.
    pub displays: u32,
    /// Live compositions that ended as ordinary ones (a function key,
    /// another input mode, the host gone).
    pub left_live: u32,
    /// Texts of the document made a composition again (再変換).
    pub reconversions: u32,
    /// Suggestions committed.
    pub suggestions_committed: u32,
    /// Suggestions taken off the list for good (Shift+Delete).
    pub suggestions_forgotten: u32,
    /// Pages of a candidate list after its first that brought candidates
    /// (protocol 8): the user moved past the last there was.
    pub pages: u32,
    /// Jumps to a phrase the model was unsure of (protocol 10).
    pub unsure_jumps: u32,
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
///
/// The host only has what is in front of the cursor (`kana` and `pending`),
/// where its composer appends the next key and its backspace deletes. What
/// is behind the cursor (`after`) is kept here and joins the rest before
/// anything is converted ([`Typing::gather`]).
#[derive(Clone, PartialEq, Eq, Default)]
struct Typing {
    /// Kana produced so far, up to the cursor.
    kana: String,
    /// Keys in front of the cursor that do not form a kana yet.
    pending: String,
    /// What would be converted: the kana, the pending keys resolved as far
    /// as they can be, and what is behind the cursor.
    reading: String,
    /// The connection that has this reading and the host's revision of it
    /// there, if the host has it. Pushed updates are matched against it.
    revision: Option<(u64, u32)>,
    /// The typed keys behind `kana` and `after`, in order (F9 and F10
    /// write them). Their kana add up to the length of the two.
    chunks: Vec<Chunk>,
    /// The typed keys behind `pending`.
    loose: String,
    /// What is behind the cursor, as it would be converted.
    after: String,
    /// A Latin run is being typed: keys are inserted as they are.
    latin: Option<Latin>,
    /// The composition was made from text of the document.
    source: Option<Source>,
    /// What the host suggested with its last reply, best first. Only while
    /// the cursor is at the end and outside a Latin run, and gone with any
    /// change the host did not make.
    suggestions: Vec<Suggestion>,
    /// Which suggestion is selected, once the user has entered the list.
    chosen: Option<usize>,
    /// Enter was pressed while the engine was on its way and had not made
    /// kana of all keys: the composition is committed when it has, or as it
    /// stands once no engine is expected ([`Machine::poll`]). Any other key
    /// that acts on the composition takes this back.
    commit_waiting: bool,
}

/// Where a composition made by reconversion came from.
#[derive(Clone, PartialEq, Eq)]
struct Source {
    /// The text that was in the document, which Escape puts back.
    original: String,
    /// The connection the host made it on.
    connection: u64,
    /// The host has the reconversion (the connection has not been caught up
    /// since), so that a commit teaches only what the user changed.
    /// Otherwise the host would take the commit for typing, and is told
    /// only that the composition is over.
    on_host: bool,
}

/// A Latin word in the middle of Japanese input (`Windows`), started by a
/// capital letter. The keys of a run go into the composition as typed.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Latin {
    /// How many characters the composition had in front of the run.
    start: usize,
    /// How many capital letters have just been typed in a row.
    capitals: usize,
}

/// What pending keys count as when nothing more is typed after them: the
/// one resolution every romaji table shares. The host does it properly
/// when it is asked.
fn resolved(pending: &str) -> &str {
    match pending {
        "n" => "ん",
        pending => pending,
    }
}

/// Pending keys as they are shown and, if no host takes them, made kana:
/// a sound mark joins the kana before it (か ゛ → が), as the host's
/// composer joins them. Only kana input types sound marks. (One typed
/// right after the kana is joined to it at once: [`Typing::type_locally`].)
fn joined(pending: &str) -> Cow<'_, str> {
    if !pending.chars().any(is_sound_mark) {
        return Cow::Borrowed(pending);
    }
    let mut out = String::with_capacity(pending.len());
    for c in pending.chars() {
        match out
            .chars()
            .next_back()
            .and_then(|before| with_sound_mark(before, c))
        {
            Some(joined) => {
                out.pop();
                out.push(joined);
            }
            None => out.push(c),
        }
    }
    Cow::Owned(out)
}

impl Typing {
    fn is_empty(&self) -> bool {
        self.kana.is_empty() && self.pending.is_empty() && self.after.is_empty()
    }

    /// Whether there is nothing in front of the cursor.
    fn at_start(&self) -> bool {
        self.kana.is_empty() && self.pending.is_empty()
    }

    /// What is shown while typing.
    fn display(&self) -> String {
        let text = widen_digits(&format!("{}{}", self.kana, self.after));
        let at = count(&self.kana);
        let mut out: String = text.chars().take(at).collect();
        out.push_str(&joined(&self.pending));
        out.extend(text.chars().skip(at));
        out
    }

    /// Where the cursor is in [`Typing::display`], in characters.
    fn caret(&self) -> usize {
        count(&self.kana) + count(&joined(&self.pending))
    }

    /// What Enter makes of it.
    fn text(&self) -> String {
        widen_digits(&self.reading)
    }

    /// Takes over what the host says is in front of the cursor now.
    fn adopt(&mut self, composition: Composition, connection: Option<u64>, change: Change<'_>) {
        self.repair();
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
            self.record(before, keys, after - before);
        } else if after == before {
            // The kana in front of the cursor changed and none was added: a
            // sound mark joined it (か ゛ → が), typed now or while the host
            // was away. Its keys belong to that kana. (A key that is still
            // pending changed nothing yet.)
            if matches!(change, Change::Typed(_) | Change::CaughtUp)
                && before > 0
                && count(&self.loose) > pending
                && composition.kana != self.kana
            {
                let used = count(&self.loose) - pending;
                let keys = slice(&self.loose, 0, used);
                self.loose = slice(&self.loose, used, usize::MAX);
                self.extend(before - 1, &keys);
            }
        } else {
            for at in (after..before).rev() {
                self.forget(at);
            }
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
        self.suggestions = if self.after.is_empty() && self.latin.is_none() {
            composition.suggestions
        } else {
            Vec::new()
        };
        self.suggestions.truncate(PAGE_SIZE);
        self.chosen = None;
        self.kana = composition.kana;
        self.pending = composition.pending;
        self.reading = composition.reading;
        self.reading.push_str(&self.after);
        self.revision = connection.map(|connection| (connection, composition.revision));
    }

    /// Forgets what the host suggested: it was for something else.
    fn drop_suggestions(&mut self) {
        self.suggestions.clear();
        self.chosen = None;
    }

    /// The selected suggestion, if the user has entered the list.
    fn suggestion(&self) -> Option<&Suggestion> {
        self.suggestions.get(self.chosen?)
    }

    /// Makes the record of the keys cover the text again if it does not:
    /// nothing is known about any of it then.
    fn repair(&mut self) {
        let total = count(&self.kana) + count(&self.after);
        let recorded: usize = self.chunks.iter().map(|chunk| chunk.kana).sum();
        if recorded != total {
            self.chunks.clear();
            if total > 0 {
                self.chunks.push(Chunk {
                    keys: String::new(),
                    kana: total,
                });
            }
        }
    }

    /// Records that `keys` are about to put `kana` characters at character
    /// `at` of the text (`kana` and `after` together). Keys whose kana end
    /// up on both sides of it are no longer known.
    fn record(&mut self, at: usize, keys: String, kana: usize) {
        self.repair();
        let mut start = 0;
        let mut index = 0;
        while let Some(chunk) = self.chunks.get_mut(index) {
            if at <= start {
                break;
            }
            let end = start + chunk.kana;
            if at < end {
                chunk.kana = at - start;
                chunk.keys.clear();
                index += 1;
                self.chunks.insert(
                    index,
                    Chunk {
                        keys: String::new(),
                        kana: end - at,
                    },
                );
                break;
            }
            start = end;
            index += 1;
        }
        self.chunks.insert(index, Chunk { keys, kana });
    }

    /// Adds `keys` to the keys that made the kana at character `at`, if
    /// they are known.
    fn extend(&mut self, at: usize, keys: &str) {
        self.repair();
        let mut start = 0;
        for chunk in &mut self.chunks {
            let end = start + chunk.kana;
            if at < end {
                if !chunk.keys.is_empty() {
                    chunk.keys.push_str(keys);
                }
                return;
            }
            start = end;
        }
    }

    /// Records that character `at` of the text is about to be deleted.
    /// The record must cover the text ([`Typing::repair`]).
    fn forget(&mut self, at: usize) {
        let mut start = 0;
        let mut index = 0;
        while let Some(chunk) = self.chunks.get_mut(index) {
            let end = start + chunk.kana;
            if at < end {
                if chunk.kana <= 1 {
                    self.chunks.remove(index);
                } else {
                    // Which of its keys made the kana that are left cannot
                    // be told.
                    chunk.kana -= 1;
                    chunk.keys.clear();
                }
                return;
            }
            start = end;
            index += 1;
        }
    }

    /// Appends a key the host has not seen: `sent` is what the host would
    /// have been given for it.
    fn type_locally(&mut self, key: char, sent: char) {
        if self.pending.is_empty()
            && let Some(last) = self.kana.chars().next_back()
            && let Some(joined) = with_sound_mark(last, sent)
        {
            // A sound mark joins the kana in front of it here, as in the
            // host's composer: the host joins no mark to a reading it is
            // given when it is back.
            self.extend(count(&self.kana) - 1, key.encode_utf8(&mut [0; 4]));
            self.kana.pop();
            self.kana.push(joined);
            self.changed_locally();
            return;
        }
        self.pending.push(sent);
        self.loose.push(key);
        self.changed_locally();
    }

    /// What the host does for a backspace: the last pending key goes, or
    /// else the last kana. A sound mark goes with the kana it is shown
    /// joined to, as the host deletes が whole.
    fn erase_locally(&mut self) {
        if let Some(last) = self.pending.pop() {
            self.loose.pop();
            // (A mark right after the kana was joined to it when typed.)
            if is_sound_mark(last)
                && self
                    .pending
                    .chars()
                    .next_back()
                    .is_some_and(|before| with_sound_mark(before, last).is_some())
            {
                self.pending.pop();
                self.loose.pop();
            }
        } else if !self.kana.is_empty() {
            self.erase_kana();
        }
        self.changed_locally();
    }

    /// Deletes the last kana in front of the cursor.
    fn erase_kana(&mut self) {
        self.repair();
        self.forget(count(&self.kana) - 1);
        self.kana.pop();
    }

    /// Brings `reading` up to date after a change the host did not make.
    fn changed_locally(&mut self) {
        self.drop_suggestions();
        self.revision = None;
        self.reading.clone_from(&self.kana);
        self.reading.push_str(&joined(resolved(&self.pending)));
        self.reading.push_str(&self.after);
    }

    /// Makes the pending keys part of the kana as they stand. Returns
    /// whether there were any; the host then has something else.
    fn settle(&mut self) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        let pending = std::mem::take(&mut self.pending);
        let text = joined(resolved(&pending));
        let keys = std::mem::take(&mut self.loose);
        self.record(count(&self.kana), keys, count(&text));
        self.kana.push_str(&text);
        self.changed_locally();
        true
    }

    /// Puts `c` in front of the cursor as it is. The host has something
    /// else afterwards.
    fn insert(&mut self, c: char) {
        self.settle();
        self.record(count(&self.kana), c.to_string(), 1);
        self.kana.push(c);
        self.changed_locally();
    }

    /// Moves the cursor one character towards the start. Returns whether
    /// anything changed; the host then has something else.
    fn move_left(&mut self) -> bool {
        let settled = self.settle();
        let Some(c) = self.kana.pop() else {
            return settled;
        };
        self.drop_suggestions();
        self.after.insert(0, c);
        self.latin = None;
        self.revision = None;
        true
    }

    /// Moves the cursor one character towards the end. Returns whether
    /// anything changed; the host then has something else.
    fn move_right(&mut self) -> bool {
        let settled = self.settle();
        let Some(c) = self.after.chars().next() else {
            return settled;
        };
        self.after.drain(..c.len_utf8());
        self.kana.push(c);
        self.latin = None;
        self.revision = None;
        true
    }

    /// Deletes the character behind the cursor. Returns whether there was
    /// one. The host is not concerned: it has what is in front.
    fn delete(&mut self) -> bool {
        let Some(c) = self.after.chars().next() else {
            return false;
        };
        self.repair();
        self.forget(count(&self.kana));
        self.after.drain(..c.len_utf8());
        self.changed_locally();
        true
    }

    /// Puts the cursor at the end, so that the whole reading is in front
    /// of it. Returns whether anything changed; the host then has
    /// something else.
    fn gather(&mut self) -> bool {
        if self.after.is_empty() {
            return false;
        }
        self.settle();
        let after = std::mem::take(&mut self.after);
        self.kana.push_str(&after);
        self.latin = None;
        self.changed_locally();
        true
    }

    /// The keys that were typed for the characters `from..to` of the
    /// reading, with the cursor at the end ([`Typing::gather`]). The
    /// reading stands in where they are not known: for a kana produced
    /// together with one outside the range, or with one that was deleted.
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
///
/// Its list is `candidates` and then `forms`, the block of character forms
/// that ends every list; an index (`selected`, `keyed`, the conversion's
/// `listing`) counts through both.
#[derive(Clone, PartialEq, Eq)]
struct Segment {
    reading: String,
    /// Ways to write it; never empty. Candidates are only ever added at
    /// their end, so that an index keeps meaning the text it was shown with
    /// (one in the block below moves down with it: [`Segment::offer`]).
    candidates: Vec<String>,
    /// The block at the bottom of the list, once the list has been asked
    /// for: each form and its text ([`crate::kana::forms`]). It may repeat
    /// a candidate above it.
    forms: Vec<(Form, String)>,
    selected: usize,
    /// Whether the engine has been asked for the list.
    complete: bool,
    /// Where the engine's list goes on, if it may (protocol 8): asked for
    /// when the user moves past the last candidate there is.
    more: Option<More>,
    /// The candidate a conversion key (F6–F10) wrote, if one did.
    keyed: Option<usize>,
}

/// The rest of a phrase's list, which the host has and has not sent yet.
#[derive(Clone, PartialEq, Eq)]
struct More {
    /// The phrases the list was asked for with.
    fixed: Vec<FixedPhrase>,
    /// Index in the host's list of the first candidate not received.
    next: u16,
}

impl Segment {
    fn new(reading: String, text: String) -> Self {
        Segment {
            reading,
            candidates: vec![text],
            forms: Vec::new(),
            selected: 0,
            complete: false,
            more: None,
            keyed: None,
        }
    }

    fn text(&self) -> &str {
        self.entry(self.selected)
            .or(self.candidates.first().map(String::as_str))
            .unwrap_or("")
    }

    fn chars(&self) -> usize {
        count(&self.reading)
    }

    /// How many entries the list has: the candidates and the block.
    fn len(&self) -> usize {
        self.candidates.len() + self.forms.len()
    }

    /// The text of entry `index` of the list.
    fn entry(&self, index: usize) -> Option<&str> {
        match index.checked_sub(self.candidates.len()) {
            None => self.candidates.get(index).map(String::as_str),
            Some(form) => self.forms.get(form).map(|(_, text)| text.as_str()),
        }
    }

    /// The label beside entry `index`: the name of its form, for an entry
    /// of the block.
    fn label(&self, index: usize) -> Option<&'static str> {
        let form = index.checked_sub(self.candidates.len())?;
        self.forms.get(form).map(|(form, _)| form.label())
    }

    /// The entries `range` of the list, with their labels.
    fn entries(&self, range: Range<usize>) -> (Vec<String>, Vec<Option<&'static str>>) {
        range
            .filter_map(|index| Some((self.entry(index)?.to_string(), self.label(index))))
            .unzip()
    }

    /// Whether the entry selected was written by a conversion key, or
    /// taken from the block, which writes what those keys write.
    fn is_keyed(&self) -> bool {
        self.keyed == Some(self.selected) || self.selected >= self.candidates.len()
    }

    /// Makes `text` a candidate if it is not one, and returns its index.
    /// A new one goes after the other candidates, above the block; indices
    /// into the block move down with it.
    fn offer(&mut self, text: String) -> usize {
        if text.is_empty() {
            return self.selected;
        }
        match self.candidates.iter().position(|c| *c == text) {
            Some(index) => index,
            None => {
                let at = self.candidates.len();
                self.candidates.push(text);
                for index in [Some(&mut self.selected), self.keyed.as_mut()]
                    .into_iter()
                    .flatten()
                {
                    if *index >= at {
                        *index += 1;
                    }
                }
                at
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
    /// Opened from live typing, to go back to on Escape (boxed: most
    /// conversions have none).
    live: Option<Box<Live>>,
}

impl Conversion {
    fn text(&self) -> String {
        self.segments.iter().map(Segment::text).collect()
    }

    /// Whether the user chose this text, and how: with a conversion key, or
    /// from the candidates of a phrase. `None`: every phrase is as the
    /// engine first wrote it, which the user accepted.
    fn chosen(&self) -> Option<Chosen> {
        if self.plain
            || self
                .segments
                .iter()
                .any(|s| s.selected != 0 && s.is_keyed())
        {
            Some(Chosen::Key)
        } else if self.segments.iter().any(|s| s.selected != 0) {
            Some(Chosen::List)
        } else {
            None
        }
    }

    /// The segment that has the focus.
    fn focused(&mut self) -> Option<&mut Segment> {
        self.segments.get_mut(self.focus)
    }

    /// [`Segment::offer`] for the focused segment, whose entry the list
    /// was opened at (`listing`) moves down with the block too.
    fn offer(&mut self, text: String) -> Option<usize> {
        let segment = self.segments.get_mut(self.focus)?;
        let at = segment.candidates.len();
        let index = segment.offer(text);
        if segment.candidates.len() > at
            && let Some(before) = self.listing.as_mut()
            && *before >= at
        {
            *before += 1;
        }
        Some(index)
    }

    /// Adds `texts`, the host's candidates for the focused segment. In a
    /// conversion opened from live typing, a candidate with a typed number
    /// that the screen had full-width comes in that width first, then as
    /// the host has it: choosing another word must not change the width of
    /// the number beside it, but the other width stays a choice.
    fn offer_all(&mut self, texts: Vec<String>) {
        let (start, _) = self.focus_range();
        for text in texts {
            if let Some(live) = &self.live
                && let Some(segment) = self.segments.get(self.focus)
            {
                let shown = live.as_shown(start, &segment.reading, &text);
                self.offer(shown);
            }
            self.offer(text);
        }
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

    /// Which segments lie over a stretch the model was unsure of, in the
    /// live composition this conversion was opened from, and still have
    /// the text that composition showed. None for any other conversion.
    fn unsure(&self) -> Vec<bool> {
        let Some(live) = &self.live else {
            return vec![false; self.segments.len()];
        };
        let marks = live.unsure();
        let mut at = 0;
        self.segments
            .iter()
            .map(|segment| {
                let (start, end) = (at, at + segment.chars());
                at = end;
                segment.selected == 0 && marks.iter().any(|&(from, to)| from < end && start < to)
            })
            .collect()
    }

    /// How the model wrote each segment where it changed the dictionary's
    /// conversion: the text the live composition this conversion was opened
    /// from showed for it, if whole pieces make up the segment and one of
    /// them is marked as the model's change. `None` for every other
    /// segment, and in any other conversion.
    fn model_texts(&self) -> Vec<Option<String>> {
        let Some(live) = &self.live else {
            return vec![None; self.segments.len()];
        };
        let changes = live.model_changed();
        let mut at = 0;
        self.segments
            .iter()
            .map(|segment| {
                let (start, end) = (at, at + segment.chars());
                at = end;
                if !changes.iter().any(|&(from, to)| from < end && start < to) {
                    return None;
                }
                live.shown_between(start, end)
            })
            .collect()
    }

    /// Which segments show what the model wrote where it changed the
    /// dictionary's conversion ([`Conversion::model_texts`]): not those the
    /// user has given another candidate, or other edges.
    fn model_changed(&self) -> Vec<bool> {
        self.model_texts()
            .into_iter()
            .zip(&self.segments)
            .map(|(model, segment)| model.is_some_and(|model| model == segment.text()))
            .collect()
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

/// A live composition: the host has the reading and says what to show.
#[derive(Clone, PartialEq, Eq)]
struct Live {
    /// What the host said to show, last.
    display: Display,
    /// The connection that has the composition.
    connection: u64,
    /// What Enter does while part of the text is still kana.
    enter: EnterMode,
    /// Enter converted what was left (with [`EnterMode::Twice`]): the next
    /// Enter commits.
    flushed: bool,
    /// A Latin run is being typed: keys go into the reading as they are.
    latin: Option<Latin>,
    /// The entry of the list of suggestions (`display.suggestions`) that is
    /// selected, as [`Typing::chosen`].
    chosen: Option<usize>,
    /// The keys typed for the reading, recorded as an ordinary composition
    /// records them ([`Typing::adopt`]), for F9, F10 and the block of the
    /// candidate list. Its `kana` is the whole reading. It follows keys
    /// typed and deleted at the end; after an edit elsewhere the keys are
    /// not known.
    typed: Typing,
}

impl Live {
    fn chars(&self) -> usize {
        count(&self.display.reading)
    }

    fn caret(&self) -> usize {
        usize::from(self.display.caret).min(self.chars())
    }

    fn is_empty(&self) -> bool {
        self.display.reading.is_empty() && self.display.pending.is_empty()
    }

    /// Whether there is nothing in front of the caret.
    fn at_start(&self) -> bool {
        self.caret() == 0 && self.display.pending.is_empty()
    }

    /// Takes what the host says to show in reply to a request, which made
    /// `change`. The entry selected in the list of suggestions stays
    /// selected while the list is the same; the list is one page, as while
    /// typing.
    fn show(&mut self, mut display: Display, change: Change<'_>) {
        display.suggestions.truncate(PAGE_SIZE);
        if display.suggestions != self.display.suggestions {
            self.chosen = None;
        }
        let at_end = self.caret() == self.chars();
        self.display = display;
        self.track(at_end, change);
    }

    /// Brings the record of the typed keys up to date with the display,
    /// after `change` (`at_end`: the caret was at the end before it).
    fn track(&mut self, at_end: bool, change: Change<'_>) {
        let reading = &self.display.reading;
        let pending = &self.display.pending;
        if self.typed.kana == *reading && self.typed.pending == *pending {
            // Nothing typed or deleted: the caret moved, or the host only
            // showed the same reading another way. Or a key that says what
            // the text has already: the second `n` of an `ん` the host has
            // converted.
            if let Change::Typed(keys) = change
                && at_end
                && pending.is_empty()
                && let Some(last) = count(reading).checked_sub(1)
            {
                self.typed.extend(last, keys);
            }
            return;
        }
        if at_end && self.caret() == self.chars() {
            let mut resolved_reading = reading.clone();
            resolved_reading.push_str(resolved(pending));
            self.typed.adopt(
                Composition {
                    revision: 0,
                    kana: reading.clone(),
                    pending: pending.clone(),
                    reading: resolved_reading,
                    candidates: Vec::new(),
                    truncated: false,
                    suggestions: Vec::new(),
                },
                None,
                change,
            );
            return;
        }
        // Changed elsewhere than at the end: which keys made what is not
        // known ([`Typing::repair`] says so of all of it).
        self.typed = Typing {
            kana: reading.clone(),
            pending: pending.clone(),
            loose: pending.clone(),
            ..Typing::default()
        };
        self.typed.repair();
    }

    /// Takes a display the host pushed for the current revision, but keeps
    /// the list of suggestions as the user has it (an entry selected, one
    /// forgotten): the pushed one only repeats the reply's. A pending `n` may
    /// have become the `ん` of a converted word in it: the record of the typed
    /// keys follows. Returns whether anything shown changed.
    fn show_pushed(&mut self, mut display: Display) -> bool {
        display.suggestions.clone_from(&self.display.suggestions);
        let changed = display != self.display;
        let at_end = self.caret() == self.chars();
        self.display = display;
        self.track(at_end, Change::CaughtUp);
        changed
    }

    /// The suggestion selected in the list, if one is.
    fn suggestion(&self) -> Option<&Suggestion> {
        self.display.suggestions.get(self.chosen?)
    }

    /// The text of each piece as shown, and whether it is shown as typed:
    /// a piece in kana, or converted to its own reading. Digits shown as
    /// typed are full-width, as while composing: not those of a Latin word
    /// (`Windows11`), also where the host has the word in several pieces.
    fn texts(&self) -> Vec<(String, bool)> {
        let as_typed = widen_digits(&self.display.reading);
        let mut at = 0;
        self.display
            .pieces
            .iter()
            .map(|piece| {
                let chars = usize::from(piece.chars);
                let typed = piece.state == PieceState::Kana
                    || piece.text == slice(&self.display.reading, at, at + chars);
                let text = if typed {
                    slice(&as_typed, at, at + chars)
                } else {
                    piece.text.clone()
                };
                at += chars;
                (text, typed)
            })
            .collect()
    }

    /// Makes `segments`, the host's phrases for this composition, write
    /// what is on screen: the host has the digits as typed half-width, the
    /// screen full-width ([`Live::texts`]), and asking for phrases must not
    /// change them.
    fn keep_on_screen(&self, segments: &mut [Segment]) {
        let theirs: String = segments.iter().map(Segment::text).collect();
        if theirs == self.display.text() {
            // Everything was converted already: character for character.
            let shown: String = self.texts().into_iter().map(|(text, _)| text).collect();
            let mut shown = shown.chars();
            for segment in segments {
                let chars = count(segment.text());
                let text = shown.by_ref().take(chars).collect();
                *segment = Segment::new(std::mem::take(&mut segment.reading), text);
            }
            return;
        }
        let mut at = 0;
        for segment in segments {
            let text = self.as_shown(at, &segment.reading, segment.text());
            at += segment.chars();
            *segment = Segment::new(std::mem::take(&mut segment.reading), text);
        }
    }

    /// `text`, a way to write `reading` (which begins at character `start`
    /// of this composition's reading), with the typed numbers that the
    /// screen shows full-width written so. One that `text` writes another
    /// way (`百`) is left as it is.
    fn as_shown(&self, start: usize, reading: &str, text: &str) -> String {
        let mut wide: Vec<bool> = Vec::new();
        for ((shown, _), piece) in self.texts().iter().zip(&self.display.pieces) {
            let from = wide.len();
            wide.extend(shown.chars().map(|c| ('０'..='９').contains(&c)));
            // A piece written otherwise than typed says nothing about the
            // digits typed for it (`12月`).
            if count(shown) != usize::from(piece.chars) {
                wide.truncate(from);
            }
            wide.resize(from + usize::from(piece.chars), false);
        }
        let reading: Vec<char> = reading.chars().collect();
        let mut out: Vec<char> = text.chars().collect();
        let mut runs = digit_runs(&out).into_iter();
        for typed in digit_runs(&reading) {
            let mut ahead = runs.clone();
            let Some(found) = ahead.find(|run| out[run.clone()] == reading[typed.clone()]) else {
                continue;
            };
            runs = ahead;
            if wide.get(start + typed.start) == Some(&true) {
                for c in &mut out[found] {
                    *c = to_full_width_digit(*c);
                }
            }
        }
        out.into_iter().collect()
    }

    /// The spans to display and where the caret is in them, in characters:
    /// the pieces in order, the pending keys at the caret.
    fn spans(&self) -> (Vec<Span>, usize) {
        let (spans, _, caret) = self.marked_spans();
        (spans, caret)
    }

    /// [`Live::spans`], with one flag per span: it shows what the model
    /// changed.
    fn marked_spans(&self) -> (Vec<Span>, Vec<bool>, usize) {
        fn push(
            spans: &mut Vec<Span>,
            marks: &mut Vec<bool>,
            text: String,
            style: SpanStyle,
            changed: bool,
        ) {
            if text.is_empty() {
                return;
            }
            match spans.last_mut() {
                Some(last) if last.style == style && style == SpanStyle::Input && !changed => {
                    last.text.push_str(&text);
                }
                _ => {
                    spans.push(Span { text, style });
                    marks.push(changed);
                }
            }
        }
        let caret = self.caret();
        let pending = &self.display.pending;
        let mut spans: Vec<Span> = Vec::new();
        let mut marks: Vec<bool> = Vec::new();
        let mut at = 0;
        let mut shown = 0;
        let mut caret_at = None;
        for ((text, kana), piece) in self.texts().into_iter().zip(&self.display.pieces) {
            let chars = usize::from(piece.chars);
            // What the model was unsure of, or changed, is marked, also
            // where it is written as its own reading.
            let converted = piece.state != PieceState::Kana;
            let changed = piece.model_changed && converted;
            let style = if piece.unsure && converted {
                SpanStyle::Unsure
            } else if kana && !changed {
                SpanStyle::Input
            } else {
                SpanStyle::Converted
            };
            if caret_at.is_none() && at < caret && caret < at + chars {
                // The caret is inside a word (shown as kana, as the host
                // shows a word the caret is in).
                let split = caret - at;
                let (before, after) = (
                    text.chars().take(split).collect(),
                    text.chars().skip(split).collect(),
                );
                push(&mut spans, &mut marks, before, style, changed);
                push(
                    &mut spans,
                    &mut marks,
                    pending.clone(),
                    SpanStyle::Input,
                    false,
                );
                caret_at = Some(shown + split + count(pending));
                push(&mut spans, &mut marks, after, style, changed);
            } else {
                if caret_at.is_none() && at == caret {
                    push(
                        &mut spans,
                        &mut marks,
                        pending.clone(),
                        SpanStyle::Input,
                        false,
                    );
                    caret_at = Some(shown + count(pending));
                }
                push(&mut spans, &mut marks, text, style, changed);
            }
            at += chars;
            shown = spans.iter().map(|span| count(&span.text)).sum();
        }
        let caret_at = match caret_at {
            Some(caret_at) => caret_at,
            None => {
                push(
                    &mut spans,
                    &mut marks,
                    pending.clone(),
                    SpanStyle::Input,
                    false,
                );
                spans.iter().map(|span| count(&span.text)).sum()
            }
        };
        (spans, marks, caret_at)
    }

    /// The stretches of the reading the model changed, in characters, in
    /// order: converted pieces marked as such, side by side ones together.
    fn model_changed(&self) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        let mut at = 0;
        for piece in &self.display.pieces {
            let end = at + usize::from(piece.chars);
            if piece.model_changed && piece.state != PieceState::Kana {
                match out.last_mut() {
                    Some(last) if last.1 == at => last.1 = end,
                    _ => out.push((at, end)),
                }
            }
            at = end;
        }
        out
    }

    /// What the display shows for characters `start..end` of the reading,
    /// if pieces begin at `start` and end at `end`.
    fn shown_between(&self, start: usize, end: usize) -> Option<String> {
        let mut at = 0;
        let mut text = None::<String>;
        for ((shown, _), piece) in self.texts().into_iter().zip(&self.display.pieces) {
            if at == start {
                text = Some(String::new());
            }
            let next = at + usize::from(piece.chars);
            if let Some(text) = &mut text {
                text.push_str(&shown);
            }
            if next == end {
                return text;
            }
            if next > end {
                return None;
            }
            at = next;
        }
        None
    }

    /// The stretches of the reading the model was unsure of, in
    /// characters, in order: converted pieces marked as such, side by side
    /// ones together.
    fn unsure(&self) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        let mut at = 0;
        for piece in &self.display.pieces {
            let end = at + usize::from(piece.chars);
            if piece.unsure && piece.state != PieceState::Kana {
                match out.last_mut() {
                    Some(last) if last.1 == at => last.1 = end,
                    _ => out.push((at, end)),
                }
            }
            at = end;
        }
        out
    }

    /// What is on screen as one phrase, for when there are no phrases.
    fn in_one_phrase(&self) -> Vec<Segment> {
        vec![Segment::new(
            self.display.reading.clone(),
            self.texts().into_iter().map(|(text, _)| text).collect(),
        )]
    }

    /// The edit that puts `c` into the reading as it is, if it belongs to a
    /// Latin run (as in [`Machine::type_char`]: a capital letter starts
    /// one; after two capitals or more a small letter is kana again).
    /// `None` if it is typed as any other key.
    fn latin_edit(&mut self, c: char) -> Option<Edit> {
        let caret = self.caret();
        let mut before = slice(&self.display.reading, 0, caret);
        let after = slice(&self.display.reading, caret, usize::MAX);
        if !self.display.pending.is_empty() {
            before.push_str(resolved(&self.display.pending));
        }
        if self.latin.is_none() && c.is_ascii_uppercase() {
            self.latin = Some(Latin {
                start: count(&before),
                capitals: 0,
            });
        }
        let mut latin = self.latin.take()?;
        if !c.is_ascii_graphic() || (c.is_ascii_lowercase() && latin.capitals >= 2) {
            return None;
        }
        latin.capitals = if c.is_ascii_uppercase() {
            latin.capitals + 1
        } else {
            0
        };
        self.latin = Some(latin);
        before.push(c);
        let caret = u16::try_from(count(&before)).unwrap_or(u16::MAX);
        before.push_str(&after);
        Some(Edit::SetReading {
            reading: before,
            caret,
        })
    }

    /// Where an arrow key, Home or End puts the caret, as `EDIT` counts:
    /// the pending keys are settled first, as far as they make kana (the
    /// host keeps the rest as typed). `None` if the key changes nothing.
    fn caret_target(&self, action: Action) -> Option<u16> {
        let pending = &self.display.pending;
        let settled = if pending.is_empty() {
            0
        } else {
            count(resolved(pending))
        };
        let here = self.caret() + settled;
        let end = self.chars() + settled;
        let to = match action {
            Action::CursorLeft => here.checked_sub(1)?,
            Action::CursorRight => (here + 1).min(end),
            Action::CursorHome => 0,
            _ => end,
        };
        if to == here && settled == 0 {
            return None;
        }
        Some(u16::try_from(to).unwrap_or(u16::MAX))
    }

    /// What Enter commits without converting: what is shown, the pending
    /// keys resolved as far as they go.
    fn shown_text(&self) -> String {
        let mut live = self.clone();
        live.display.pending = resolved(&self.display.pending).to_string();
        let (spans, _) = live.spans();
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    /// The same composition as an ordinary one, for when live conversion
    /// ends in the middle of it. The host does not have it as such.
    fn to_typing(&self) -> Typing {
        let caret = self.caret();
        let kana = slice(&self.display.reading, 0, caret);
        let after = slice(&self.display.reading, caret, self.chars());
        let pending = self.display.pending.clone();
        let total = count(&kana) + count(&after);
        // The keys behind the kana, as far as they are known.
        let mut typed = self.typed.clone();
        typed.repair();
        let known = typed.kana == self.display.reading
            && typed.pending == pending
            && typed.after.is_empty();
        let (chunks, loose) = if known {
            (typed.chunks, typed.loose)
        } else if total > 0 {
            (
                vec![Chunk {
                    keys: String::new(),
                    kana: total,
                }],
                pending.clone(),
            )
        } else {
            (Vec::new(), pending.clone())
        };
        Typing {
            reading: format!("{kana}{}{after}", resolved(&pending)),
            kana,
            loose,
            pending,
            revision: None,
            chunks,
            after,
            latin: None,
            source: None,
            commit_waiting: false,
            // The host suggested for the live composition, which it no
            // longer has as such.
            suggestions: Vec::new(),
            chosen: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum State {
    Idle,
    Composing(Typing),
    Converting(Conversion),
    Live(Live),
}

/// What a host said about live conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LiveKnown {
    /// The connection it was asked on.
    connection: u64,
    /// The generation of the settings it was read at.
    generation: u32,
    /// Whether the user has switched it on.
    enabled: bool,
    enter: EnterMode,
    /// False for a host without live conversion (protocol 6 and older) and
    /// in a sandboxed process: not asked again.
    supported: bool,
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

/// The last commit, for as long as it can be made a composition again.
#[derive(Clone, PartialEq, Eq)]
struct Last {
    /// What it put into the document.
    text: String,
    /// What was on screen before it.
    state: State,
}

/// The state of one composition context. See the module documentation.
#[derive(Clone)]
pub struct Machine {
    /// Japanese input (true) or direct input (false).
    open: bool,
    /// What typing produces while Japanese input is on. Half-width
    /// alphanumeric is direct input whatever `open` says.
    mode: InputMode,
    policy: Policy,
    /// Whether the engine could convert when last asked. Decides whether a
    /// key that would start a composition is eaten; only changed where that
    /// cannot split the two questions asked about one key.
    engine_ok: bool,
    /// Whether, with no engine that can convert, one is on its way
    /// ([`Engine::coming`]): typed keys are then composed rather than let
    /// through. Changed where `engine_ok` is.
    engine_coming: bool,
    state: State,
    /// The connection on which the host's composition equals ours.
    synced: Option<u64>,
    /// The host's left context is from another document.
    stale_context: bool,
    secure: Option<Secure>,
    undo: Option<Undo>,
    /// Set by Enter, gone with the next key.
    last: Option<Last>,
    /// What the host last said about live conversion.
    live_known: Option<LiveKnown>,
    /// [`Machine::live_known`] was asked for since the last composition
    /// started, and the settings are not known to have changed since.
    live_fresh: bool,
    stats: Stats,
    /// What the keys do.
    keymap: Arc<Keymap>,
    /// Whose keyboard the keys are on.
    system: System,
    /// What the line under the list of suggestions says, with `keymap`.
    hints: Arc<Hints>,
    /// The connection on which the host said that it cannot take a
    /// dictionary's word off the suggestions ([`Machine::forget`]).
    words_stay: Option<u64>,
    /// Keys type the kana printed on them, not romaji.
    kana_input: bool,
    /// There is a private mode that a key can switch here.
    private_mode_key: bool,
}

/// What a key press comes to, decided before anything is done with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    /// The key is the application's.
    Pass,
    /// The key is consumed and does nothing.
    Swallow,
    /// A character is typed: the key's character, and its kana in kana
    /// input.
    Type(char, Option<char>),
    /// The key table's action.
    Act(Action),
    /// The key table's action at `Prediction` that acts on the list of
    /// suggestions while an entry is selected ([`acts_on_list`]).
    Listed(Action),
}

/// Whether an action, bound at `Prediction` or at `Conversion` below it,
/// acts on the list of suggestions while an entry is selected. Any other
/// key leaves the list and does what it does with the list shown.
fn acts_on_list(action: Action) -> bool {
    matches!(
        action,
        Action::ConvertNext
            | Action::CandidateNext
            | Action::PredictAndConvert
            | Action::ConvertPrev
            | Action::CandidatePrev
            | Action::PredictAndConvertPrev
            | Action::PageNext
            | Action::PagePrev
            | Action::Commit
            | Action::Cancel
            | Action::StepBack
            | Action::DeleteSelectedCandidate
    )
}

/// What a key of the list of suggestions does while entry `at` of `total`
/// is selected, in an ordinary or a live composition.
enum ListStep {
    /// Another entry is selected, or none (back to what was typed).
    Select(Option<usize>),
    /// The entry is committed.
    Commit,
    /// The entry is taken off the list for good.
    Forget,
    /// Nothing: the list is one page.
    Stay,
}

fn list_step(action: Action, at: usize, total: usize) -> ListStep {
    match action {
        Action::ConvertNext | Action::CandidateNext | Action::PredictAndConvert => {
            ListStep::Select(Some((at + 1) % total))
        }
        Action::ConvertPrev | Action::CandidatePrev | Action::PredictAndConvertPrev => {
            ListStep::Select(Some((at + total - 1) % total))
        }
        Action::Commit => ListStep::Commit,
        // Back to what was typed.
        Action::Cancel | Action::StepBack => ListStep::Select(None),
        Action::DeleteSelectedCandidate => ListStep::Forget,
        _ => ListStep::Stay,
    }
}

impl fmt::Debug for Machine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match &self.state {
            State::Idle => "idle",
            State::Composing(_) => "composing",
            State::Converting(_) => "converting",
            State::Live(_) => "live",
        };
        f.debug_struct("Machine")
            .field("open", &self.open)
            .field("policy", &self.policy)
            .field("engine_ok", &self.engine_ok)
            .field("engine_coming", &self.engine_coming)
            .field("state", &state)
            .finish_non_exhaustive()
    }
}

/// What a machine is doing, for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nothing is being composed.
    Idle,
    /// Kana are being typed, with live conversion or without.
    Composing,
    /// Candidates are being chosen.
    Converting,
}

impl Machine {
    /// A machine with nothing composed. `open` says whether it starts in
    /// Japanese input. It assumes there is no engine until it has asked
    /// ([`Machine::enter`]).
    pub fn new(open: bool) -> Self {
        Self::on(System::THIS, open)
    }

    /// [`Machine::new`], for a keyboard of `system`.
    pub fn on(system: System, open: bool) -> Self {
        let keymap = Preset::default().keymap_on(system);
        Machine {
            open,
            mode: InputMode::default(),
            policy: Policy::Normal,
            engine_ok: false,
            engine_coming: false,
            state: State::Idle,
            synced: None,
            stale_context: false,
            secure: None,
            undo: None,
            last: None,
            live_known: None,
            live_fresh: false,
            stats: Stats::default(),
            hints: Arc::new(Hints::of(&keymap, system)),
            system,
            keymap,
            words_stay: None,
            kana_input: false,
            private_mode_key: false,
        }
    }

    /// Uses this key table from the next key on.
    pub fn set_keymap(&mut self, keymap: Arc<Keymap>) {
        self.hints = Arc::new(Hints::of(&keymap, self.system));
        self.keymap = keymap;
    }

    /// The key table in use.
    pub fn keymap(&self) -> &Arc<Keymap> {
        &self.keymap
    }

    /// Kana input (true) or romaji input from the next key on: the user's
    /// setting. Returns whether that is a change.
    pub fn set_kana_input(&mut self, on: bool) -> bool {
        let changed = self.kana_input != on;
        self.kana_input = on;
        changed
    }

    /// Whether [`Action::TogglePrivateMode`] is to be reported
    /// ([`Outcome::toggle_private_mode`]) from the next key on. False at
    /// first, and where private mode cannot be switched (a sandboxed or
    /// elevated program, macOS): its key then belongs to the application.
    pub fn set_private_mode_key(&mut self, on: bool) {
        self.private_mode_key = on;
    }

    /// The user's settings in the host are at `generation` (as
    /// [`UserKeys::refresh`](crate::user_keys::UserKeys::refresh) found
    /// them). If live conversion's were read at another, they are asked for
    /// again before the next composition, at once if nothing is composed:
    /// a change made elsewhere (`tsubame live`, the settings window) is
    /// used without waiting for the focus to move.
    pub fn settings_changed(&mut self, generation: u32, engine: &mut dyn Engine) {
        let Some(connection) = engine.connection() else {
            return;
        };
        let current = self.live_known.is_some_and(|known| {
            known.connection == connection && (known.generation == generation || !known.supported)
        });
        if !current {
            self.live_fresh = false;
            self.refresh_live(engine);
        }
    }

    /// Whether keys type the kana printed on them (kana input) rather
    /// than spelling kana in romaji.
    pub fn kana_input(&self) -> bool {
        self.kana_input
    }

    /// Whether the next key press should come with what it types in kana
    /// input ([`KeyEvent::kana`]): kana input is in use, and the input mode
    /// types kana. The platform layer asks the keyboard layout only then.
    pub fn wants_kana(&self) -> bool {
        self.kana_input && self.typing_japanese() && self.mode.is_kana()
    }

    /// The stage keys are looked up at.
    fn stage(&self) -> Stage {
        if !self.typing_japanese() {
            return Stage::Direct;
        }
        match &self.state {
            State::Idle => Stage::Idle,
            State::Composing(typing) if self.listing(typing) => match typing.chosen {
                Some(_) => Stage::Prediction,
                None => Stage::Suggestion,
            },
            State::Live(live) if self.listing_live(live) => match live.chosen {
                Some(_) => Stage::Prediction,
                None => Stage::Suggestion,
            },
            // A live composition takes the keys of any composition.
            State::Composing(_) | State::Live(_) => Stage::Composing,
            State::Converting(_) => Stage::Converting,
        }
    }

    /// Whether the list of suggestions is shown under this composition:
    /// there are some, in an ordinary field, typing hiragana.
    fn listing(&self, typing: &Typing) -> bool {
        !typing.suggestions.is_empty()
            && self.policy == Policy::Normal
            && self.mode == InputMode::Hiragana
    }

    /// The same for a live composition: the host sends a list only while
    /// the caret is at the end, and none goes with a Latin run.
    fn listing_live(&self, live: &Live) -> bool {
        !live.display.suggestions.is_empty()
            && live.latin.is_none()
            && live.caret() >= live.chars()
            && self.policy == Policy::Normal
            && self.mode == InputMode::Hiragana
    }

    /// What a key press comes to now. Changes nothing.
    fn decide(&self, event: &KeyEvent) -> Input {
        if self.policy == Policy::Disabled {
            return Input::Pass;
        }
        if matches!(event.key, Key::Modifier | Key::Other) {
            return Input::Pass;
        }
        let stage = self.stage();
        if stage == Stage::Prediction {
            if let Some(action) = self.keymap.action(stage, event)
                && acts_on_list(action)
            {
                return Input::Listed(action);
            }
            // Any other key leaves the list ([`Machine::key_composing`])
            // and does what it does with the list shown.
            return self.decide_at(Stage::Suggestion, event);
        }
        self.decide_at(stage, event)
    }

    /// What a key press comes to at `stage`.
    fn decide_at(&self, stage: Stage, event: &KeyEvent) -> Input {
        if let Some(action) = self.keymap.action(stage, event) {
            return match action {
                // Taking back the commit that was just made.
                Action::Undo if self.last.is_none() => Input::Pass,
                // Without an engine the user is typing direct input,
                // spaces included.
                Action::InsertSpace if !self.composes() => Input::Pass,
                // Nor is there anything to reconvert with.
                Action::Reconvert if stage == Stage::Idle && !self.engine_ok => Input::Pass,
                // Where private mode cannot be switched the key is the
                // application's.
                Action::TogglePrivateMode
                    if !self.private_mode_key && matches!(stage, Stage::Direct | Stage::Idle) =>
                {
                    Input::Pass
                }
                action => Input::Act(action),
            };
        }
        if event.alt {
            return Input::Pass;
        }
        match (stage, event.key) {
            (Stage::Direct, _) => Input::Pass,
            (_, Key::Char(c)) if !event.ctrl => match stage {
                // Only if there is an engine to compose with, or one on
                // its way.
                Stage::Idle if !self.composes() => Input::Pass,
                _ => Input::Type(c, event.kana.filter(|_| self.wants_kana())),
            },
            // Keys that a table leaves unbound stay the application's (and
            // the system's: Caps Lock), at every stage.
            (
                _,
                Key::Function(_)
                | Key::Insert
                | Key::CapsLock
                | Key::HiraganaKey
                | Key::KatakanaKey
                | Key::Eisu,
            ) => Input::Pass,
            // With a composition on screen every other key is ours: one
            // that reached the application would act on a document that
            // has unfinished text in it.
            (Stage::Composing | Stage::Converting | Stage::Suggestion | Stage::Prediction, _) => {
                Input::Swallow
            }
            (Stage::Idle, _) => Input::Pass,
        }
    }

    /// Whether typing composes: there is an engine, or one is on its way.
    fn composes(&self) -> bool {
        self.engine_ok || self.engine_coming
    }

    /// Whether Japanese input is on. In half-width alphanumeric mode it
    /// may be on and type nothing but direct input
    /// ([`Machine::typing_japanese`]).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The input mode: what typing produces while Japanese input is on.
    pub fn input_mode(&self) -> InputMode {
        self.mode
    }

    /// Whether keys are composed: Japanese input is on, in a mode other
    /// than half-width alphanumeric (or a composition is still on screen).
    pub fn typing_japanese(&self) -> bool {
        self.open && (self.mode != InputMode::HalfAlphanumeric || self.state != State::Idle)
    }

    /// The policy of the place that has the focus.
    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// Which state the machine is in.
    pub fn phase(&self) -> Phase {
        match self.state {
            State::Idle => Phase::Idle,
            State::Composing(_) | State::Live(_) => Phase::Composing,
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
        let (spans, caret) = match &self.state {
            State::Idle => return None,
            State::Composing(typing) => match typing.suggestion() {
                // A suggestion in place of what was typed, as a conversion
                // would be shown.
                Some(suggestion) => (
                    vec![Span {
                        text: suggestion.text.clone(),
                        style: SpanStyle::Converted,
                    }],
                    None,
                ),
                None => {
                    let (text, caret) = self.shown(typing);
                    (
                        vec![Span {
                            text,
                            style: SpanStyle::Input,
                        }],
                        Some(caret),
                    )
                }
            },
            State::Converting(conversion) => {
                let unsure = conversion.unsure();
                (
                    conversion
                        .segments
                        .iter()
                        .enumerate()
                        .map(|(index, segment)| Span {
                            text: segment.text().to_string(),
                            style: if index == conversion.focus {
                                SpanStyle::Focused
                            } else if unsure[index] {
                                SpanStyle::Unsure
                            } else {
                                SpanStyle::Converted
                            },
                        })
                        .collect(),
                    None,
                )
            }
            State::Live(live) => match live.suggestion() {
                // As in an ordinary composition.
                Some(suggestion) => (
                    vec![Span {
                        text: suggestion.text.clone(),
                        style: SpanStyle::Converted,
                    }],
                    None,
                ),
                None => {
                    let (spans, caret) = live.spans();
                    (spans, Some(caret))
                }
            },
        };
        Some(Preedit { spans, caret })
    }

    /// The candidates to display, if the candidate window is open.
    pub fn candidates(&self) -> Option<CandidatePage> {
        let State::Converting(conversion) = &self.state else {
            return None;
        };
        conversion.listing?;
        let segment = conversion.segments.get(conversion.focus)?;
        let first = segment.selected / PAGE_SIZE * PAGE_SIZE;
        let last = (first + PAGE_SIZE).min(segment.len());
        let (items, labels) = segment.entries(first..last);
        if items.is_empty() {
            return None;
        }
        Some(CandidatePage {
            items,
            selected: segment.selected - first,
            position: segment.selected + 1,
            total: segment.len(),
            more: segment.more.is_some(),
            labels,
        })
    }

    /// The whole list of the focused segment while the candidate window is
    /// open, for an application that draws it itself: every candidate the
    /// machine has, not only the page [`Machine::candidates`] shows.
    pub fn candidate_list(&self) -> Option<WholeList> {
        let State::Converting(conversion) = &self.state else {
            return None;
        };
        conversion.listing?;
        let segment = conversion.segments.get(conversion.focus)?;
        Some(WholeList {
            items: segment.entries(0..segment.len()).0,
            selected: segment.selected,
            more: segment.more.is_some(),
        })
    }

    /// Which spans of [`Machine::preedit`] show what the language model
    /// changed, one flag per span, for the frontend to mark: the phrases
    /// of a live composition that the model wrote otherwise than the
    /// dictionary (protocol 11), and in a conversion opened from one, the
    /// segments that still show what the model wrote.
    pub fn model_changed(&self) -> Option<Vec<bool>> {
        let marks = match &self.state {
            State::Idle => return None,
            State::Composing(_) => vec![false],
            State::Converting(conversion) => conversion.model_changed(),
            State::Live(live) => match live.suggestion() {
                Some(_) => vec![false],
                None => live.marked_spans().1,
            },
        };
        Some(marks)
    }

    /// While the candidate window is open: which entry of the page that
    /// [`Machine::candidates`] gives is the language model's, whichever is
    /// selected. `None` on a page without it, and for a segment where the
    /// model changed nothing ([`Machine::model_changed`]).
    pub fn model_candidate(&self) -> Option<usize> {
        let State::Converting(conversion) = &self.state else {
            return None;
        };
        conversion.listing?;
        let model = conversion
            .model_texts()
            .into_iter()
            .nth(conversion.focus)??;
        let segment = conversion.segments.get(conversion.focus)?;
        let first = segment.selected / PAGE_SIZE * PAGE_SIZE;
        // Among the candidates: the block below them writes the phrase
        // another way, whatever the model chose.
        let last = (first + PAGE_SIZE).min(segment.candidates.len());
        segment
            .candidates
            .get(first..last)?
            .iter()
            .position(|candidate| *candidate == model)
    }

    /// The suggestions to display under the composition, if there are any.
    /// Only while typing in an ordinary field: never in a private one.
    pub fn suggestions(&self) -> Option<SuggestionList> {
        let (suggestions, chosen, connection) = match &self.state {
            State::Composing(typing) if self.listing(typing) => {
                (&typing.suggestions, typing.chosen, self.synced)
            }
            State::Live(live) if self.listing_live(live) => (
                &live.display.suggestions,
                live.chosen,
                Some(live.connection),
            ),
            _ => return None,
        };
        let words_stay = self.words_stay.is_some() && self.words_stay == connection;
        Some(SuggestionList {
            items: suggestions
                .iter()
                .map(|suggestion| suggestion.text.clone())
                .collect(),
            selected: chosen,
            removable: suggestions
                .iter()
                .map(|suggestion| suggestion.source == SuggestionSource::History || !words_stay)
                .collect(),
            hints: Arc::clone(&self.hints),
        })
    }

    /// Chooses entry `index` of the list on screen, as a click on it does.
    /// In the candidate window, the phrase takes candidate `index` of the
    /// page shown and the next phrase gets the focus, as with its digit. In
    /// the list of suggestions, that suggestion is committed. With nothing
    /// listed, or nothing at `index`, nothing happens.
    pub fn choose(&mut self, index: usize, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        self.state = match std::mem::replace(&mut self.state, State::Idle) {
            State::Converting(mut conversion) if conversion.listing.is_some() => {
                pick_on_page(&mut conversion, index, &mut out);
                State::Converting(conversion)
            }
            State::Composing(mut typing)
                if self.listing(&typing) && index < typing.suggestions.len() =>
            {
                self.undo = None;
                self.last = None;
                typing.chosen = Some(index);
                self.commit_chosen(typing, engine, &mut out)
            }
            State::Live(mut live)
                if self.listing_live(&live) && index < live.display.suggestions.len() =>
            {
                self.undo = None;
                self.last = None;
                live.chosen = Some(index);
                self.commit_chosen_live(live, engine, &mut out)
            }
            other => other,
        };
        out
    }

    /// Selects entry `index` of the list on screen without choosing it, as
    /// the arrow keys do: candidate `index` of the whole list
    /// ([`Machine::candidate_list`]) while the candidate window is open, or
    /// suggestion `index`. An index past the list does nothing.
    pub fn select_listed(&mut self, index: usize) -> Outcome {
        let mut out = Outcome::default();
        let listing_typing =
            matches!(&self.state, State::Composing(typing) if self.listing(typing));
        let listing_live = matches!(&self.state, State::Live(live) if self.listing_live(live));
        let (chosen, total) = match &mut self.state {
            State::Converting(conversion) if conversion.listing.is_some() => {
                if let Some(segment) = conversion.segments.get_mut(conversion.focus)
                    && index < segment.len()
                    && segment.selected != index
                {
                    segment.selected = index;
                    conversion.touched = true;
                    out.changed = true;
                }
                return out;
            }
            State::Composing(typing) if listing_typing => {
                (&mut typing.chosen, typing.suggestions.len())
            }
            State::Live(live) if listing_live => (&mut live.chosen, live.display.suggestions.len()),
            _ => return out,
        };
        if index < total && *chosen != Some(index) {
            *chosen = Some(index);
            out.changed = true;
        }
        out
    }

    /// Leaves the list on screen as Escape does: the candidate window
    /// closes and the phrase is written as before it opened; in the list of
    /// suggestions nothing is selected and what was typed is shown again.
    pub fn leave_list(&mut self) -> Outcome {
        let mut out = Outcome::default();
        match &mut self.state {
            State::Converting(conversion) => {
                if let Some(before) = conversion.listing.take() {
                    if let Some(segment) = conversion.focused()
                        && before < segment.len()
                    {
                        segment.selected = before;
                    }
                    out.changed = true;
                }
            }
            State::Composing(Typing { chosen, .. }) | State::Live(Live { chosen, .. }) => {
                if chosen.take().is_some() {
                    out.changed = true;
                }
            }
            State::Idle => {}
        }
        out
    }

    /// Turns the page of the candidate window by `by` (1 is the next), as
    /// Page Down and Page Up do: the selection moves to the first candidate
    /// of that page, if there is one. With no candidate window, nothing
    /// happens.
    pub fn turn_candidate_page(&mut self, by: isize, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        self.state = match std::mem::replace(&mut self.state, State::Idle) {
            State::Converting(mut conversion) if conversion.listing.is_some() => {
                self.turn_page(&mut conversion, by, engine, &mut out);
                State::Converting(conversion)
            }
            other => other,
        };
        out
    }

    /// Whether [`Machine::key_down`] would consume this key. Changes
    /// nothing.
    pub fn would_eat(&self, event: &KeyEvent) -> bool {
        self.decide(event) != Input::Pass
    }

    /// Handles a key press.
    pub fn key_down(&mut self, event: &KeyEvent, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        let input = self.decide(event);
        if input == Input::Pass {
            return out;
        }
        out.eaten = true;
        // Whatever was committed last, only Ctrl+Backspace takes it back.
        let undo = self.undo.take();
        let last = self.last.take();
        let mode_after = match input {
            Input::Act(action) => self.mode_after(action),
            _ => None,
        };
        if let Some(target) = mode_after {
            self.switch_input_mode(target, engine, &mut out);
            return out;
        }
        match input {
            Input::Act(Action::ImeOn) => {
                // Finishes what is being typed, also when already on.
                self.switch_mode(true, engine, &mut out);
                self.switch_on(engine, &mut out);
            }
            // 変換 in direct input: on, and a selection reconverted.
            Input::Act(Action::ImeOnReconvertSelection) => {
                self.switch_on(engine, &mut out);
                out.reconvert = Some(Reach::Selection);
            }
            Input::Act(Action::Reconvert) => {
                self.switch_on(engine, &mut out);
                if self.state == State::Idle {
                    out.reconvert = Some(Reach::SelectionOrCaret);
                }
            }
            Input::Act(Action::ImeOff) => self.switch_mode(false, engine, &mut out),
            // What follows is typed the other way; what was typed stays.
            Input::Act(Action::ToggleKanaInput) => {
                self.kana_input = !self.kana_input;
                out.kana_input_changed = true;
                out.mode_changed = true;
            }
            Input::Act(Action::TogglePrivateMode) => out.toggle_private_mode = true,
            Input::Act(Action::CancelAndImeOff) => {
                if self.state != State::Idle {
                    self.state = State::Idle;
                    self.abandon(engine);
                    out.changed = true;
                }
                self.switch_mode(false, engine, &mut out);
            }
            _ => {
                self.state = match std::mem::replace(&mut self.state, State::Idle) {
                    State::Idle => match (input, last) {
                        (Input::Act(Action::Undo), Some(last)) => {
                            self.retract(last, undo, engine, &mut out)
                        }
                        _ => self.key_idle(input, engine, &mut out),
                    },
                    State::Composing(typing) => self.key_composing(typing, input, engine, &mut out),
                    State::Converting(conversion) => {
                        self.key_converting(conversion, input, engine, &mut out)
                    }
                    State::Live(live) => self.key_live(live, input, engine, &mut out),
                };
            }
        }
        out
    }

    /// Handles a key release. Never consumes it. This is where a machine
    /// without an engine asks whether there is one again: the answer cannot
    /// change here between the two questions about one key.
    pub fn key_up(&mut self, engine: &mut dyn Engine) {
        if self.policy != Policy::Disabled && self.open && !self.engine_ok {
            self.ask_engine(engine);
        }
        self.refresh_live(engine);
    }

    /// The live conversion setting, for the next composition: asked with
    /// nothing composed, once per composition (or after the settings
    /// changed), so that the key that starts one does not wait for it.
    fn refresh_live(&mut self, engine: &mut dyn Engine) {
        if self.policy != Policy::Disabled
            && self.open
            && self.engine_ok
            && !self.live_fresh
            && self.state == State::Idle
        {
            let _ = self.ask_live(engine);
        }
    }

    /// Asks whether the engine can convert, and if not whether one is on
    /// its way.
    fn ask_engine(&mut self, engine: &mut dyn Engine) {
        self.engine_ok = engine.ready();
        self.engine_coming = !self.engine_ok && engine.coming();
    }

    /// A key press that was not consumed has gone to the application.
    ///
    /// This is how the machine notices that the user takes back what they
    /// have just committed: Ctrl+Z as the very next key, or as many
    /// Backspaces in a row as the commit had characters. The host is then
    /// told to unlearn the commit (`UNDO_COMMIT`). Any other key ends the
    /// chance; modifiers on their own do not count as keys.
    pub fn key_passed(&mut self, event: &KeyEvent, engine: &mut dyn Engine) {
        if event.key != Key::Modifier {
            // The document is no longer as the commit left it.
            self.last = None;
        }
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

    /// Whether a live composition is on screen (and not converted with
    /// Space).
    pub fn is_live(&self) -> bool {
        matches!(self.state, State::Live(_))
    }

    /// Whether [`Machine::poll`] has something to wait for: a better answer
    /// for a conversion the user has not worked on, a new display of a live
    /// composition, or an engine on its way
    /// ([`Machine::waits_for_engine`]).
    pub fn wants_poll(&self) -> bool {
        match &self.state {
            State::Converting(conversion) => conversion.awaiting && !conversion.touched,
            State::Live(live) => live.display.more,
            State::Composing(_) => self.waits_for_engine(),
            State::Idle => false,
        }
    }

    /// Whether a composition has keys typed without an engine that one is to
    /// make kana of, or a commit that waits for that: until the engine is
    /// caught up, as long as it can convert or one is on its way
    /// ([`Engine::coming`]: a host is starting, or loading its dictionary).
    /// A live composition that lost its host goes on as such a composition.
    pub fn waits_for_engine(&self) -> bool {
        match &self.state {
            State::Composing(typing) => {
                typing.commit_waiting
                    || (self.synced.is_none()
                        && !typing.pending.is_empty()
                        && (self.engine_ok || self.engine_coming))
            }
            _ => false,
        }
    }

    /// Looks for what has arrived, without waiting: a pushed update for a
    /// conversion the user has not worked on, a pushed display for a live
    /// composition, or the engine a composition waits for, which is then
    /// given what it missed, and the commit that was asked for is made.
    /// Call it from a timer while [`Machine::wants_poll`] holds; otherwise
    /// it does nothing, and takes nothing from the engine.
    pub fn poll(&mut self, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        if self.waits_for_engine() {
            self.catch_up(engine, &mut out);
            return out;
        }
        match &mut self.state {
            State::Converting(conversion) => {
                Self::take_update(&mut self.stats, self.synced, conversion, engine, &mut out);
            }
            State::Live(live) => {
                if let Some((connection, display)) = engine.poll_display()
                    && connection == live.connection
                    && self.synced == Some(connection)
                    && display.revision == live.display.revision
                {
                    self.stats.displays += 1;
                    if live.show_pushed(display) {
                        out.changed = true;
                    }
                }
            }
            _ => {}
        }
        out
    }

    /// The composition was typed while the engine was away. If the engine can
    /// convert now, it is given what it missed. A commit that was asked for
    /// meanwhile is made then, or as the composition stands once no engine
    /// is expected.
    fn catch_up(&mut self, engine: &mut dyn Engine, out: &mut Outcome) {
        let State::Composing(mut typing) = std::mem::replace(&mut self.state, State::Idle) else {
            return;
        };
        if !self.engine_ok {
            self.ask_engine(engine);
        }
        if self.engine_ok {
            let before = self.shown(&typing);
            match self.synchronise(&mut typing, engine) {
                Ok(()) => out.changed |= self.shown(&typing) != before,
                Err(EngineError::Unavailable) => {
                    // Gone again since it was asked.
                    self.engine_ok = false;
                    self.engine_coming = engine.coming();
                }
                Err(_) => {}
            }
        }
        if typing.commit_waiting && (self.engine_ok || !self.engine_coming) {
            typing.commit_waiting = false;
            let before = State::Composing(typing.clone());
            self.commit_typing(typing, engine, out);
            self.remember(before, out);
            return;
        }
        self.state = State::Composing(typing);
    }

    /// The focus has moved to another place to type, with this policy. A
    /// composition that was not finished in the old place
    /// ([`Machine::finish`]) is dropped.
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
        self.last = None;
        if policy != Policy::Disabled {
            self.ask_engine(engine);
            if self.engine_ok {
                let _ = self.ask_live(engine);
            }
        }
        out
    }

    /// Commits what is displayed, as Enter would. For a focus change or a
    /// mode switch in the middle of a composition.
    pub fn finish(&mut self, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        self.last = None;
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => {}
            State::Composing(typing) if typing.chosen.is_some() => {
                self.commit_suggestion(typing, engine, &mut out);
            }
            State::Composing(typing) => self.commit_typing(typing, engine, &mut out),
            State::Converting(conversion) => self.commit_conversion(conversion, engine, &mut out),
            State::Live(live) if live.chosen.is_some() => {
                self.commit_suggestion_live(live, engine, &mut out);
            }
            State::Live(live) => self.commit_live(&live, live.shown_text(), engine, &mut out),
        }
        out
    }

    /// The application ended the composition on its own (a click elsewhere,
    /// for example). The text that was displayed stays in the document as
    /// it is; the machine only forgets it.
    pub fn composition_terminated(&mut self, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        self.last = None;
        let (text, teach, chosen) = match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => return out,
            State::Composing(mut typing) => {
                let text = match typing.suggestion() {
                    Some(suggestion) => suggestion.text.clone(),
                    None => self.shown(&typing).0,
                };
                if typing.gather() {
                    self.synced = None;
                }
                let _ = self.synchronise(&mut typing, engine);
                (text, teaches(&typing, self.synced), None)
            }
            State::Converting(mut conversion) => {
                let _ = self.synchronise(&mut conversion.typing, engine);
                let chosen = conversion.chosen();
                (
                    conversion.text(),
                    teaches(&conversion.typing, self.synced),
                    chosen,
                )
            }
            State::Live(live) => {
                self.sync_live(&live, engine);
                (live.shown_text(), true, None)
            }
        };
        self.tell_committed(&text, teach, chosen, engine);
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

    /// Something other than a key (the system, an application, the mode
    /// indicator) chose Japanese input in `mode`, or direct input (`None`).
    /// Switches Japanese input on or off as needed, as the mode keys do.
    pub fn choose_mode(&mut self, mode: Option<InputMode>, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        self.switch_input_mode(mode, engine, &mut out);
        out
    }

    /// Something other than a key chose an input mode (the system's mode
    /// indicator, an application). Unlike a key it does not switch
    /// Japanese input on: that is [`Machine::set_open`]'s business.
    pub fn set_input_mode(&mut self, mode: InputMode, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        if mode == self.mode {
            return out;
        }
        if mode == InputMode::HalfAlphanumeric && self.state != State::Idle {
            // Direct input from here: what was typed is committed, as
            // switching off commits it.
            let finished = self.finish(engine);
            if let Some(text) = &finished.commit {
                out.add_commit(text);
            }
            out.changed = true;
        }
        self.restyle(mode, &mut out);
        out
    }

    /// Where a mode action goes from the mode the machine is in: a mode,
    /// or `None` for direct input. Not a mode action: `None` at the outer
    /// level.
    fn mode_after(&self, action: Action) -> Option<Option<InputMode>> {
        use InputMode::{FullAlphanumeric, FullKatakana, HalfKatakana, Hiragana};
        let current = self.typing_japanese().then_some(self.mode);
        let kana = current.is_some_and(InputMode::is_kana);
        Some(match action {
            Action::ModeHiragana => Some(Hiragana),
            Action::ModeKatakana => Some(FullKatakana),
            Action::ModeHalfKatakana => Some(HalfKatakana),
            Action::ModeFullAlphanumeric => Some(FullAlphanumeric),
            Action::ModeHalfAlphanumeric => None,
            Action::ModeCycleKana => Some(match current {
                Some(mode) if kana => mode.next_kana(),
                _ => Hiragana,
            }),
            Action::ModeToggleAlphanumeric => (!kana).then_some(Hiragana),
            Action::ModeToggleWidth => {
                (current != Some(FullAlphanumeric)).then_some(FullAlphanumeric)
            }
            Action::ModeCycleAlphanumeric => match current {
                Some(FullAlphanumeric) => None,
                Some(_) => Some(FullAlphanumeric),
                None => Some(Hiragana),
            },
            _ => return None,
        })
    }

    /// A mode key: switches to `target`, switching Japanese input on for
    /// it, or off for direct input (`None`).
    fn switch_input_mode(
        &mut self,
        target: Option<InputMode>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        let Some(mode) = target else {
            self.switch_mode(false, engine, out);
            return;
        };
        if !self.open {
            self.switch_mode(true, engine, out);
        }
        self.restyle(mode, out);
    }

    /// Takes `mode` on. A composition on screen stays, and is shown in the
    /// new mode from now on.
    fn restyle(&mut self, mode: InputMode, out: &mut Outcome) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        out.mode_changed = true;
        if mode != InputMode::Hiragana {
            // Live conversion is for hiragana: a live composition goes on
            // as an ordinary one, shown in the new mode.
            match &mut self.state {
                State::Live(live) => {
                    self.state = State::Composing(live.to_typing());
                    self.synced = None;
                    self.stats.left_live += 1;
                }
                State::Converting(conversion) if conversion.live.is_some() => {
                    // Escape goes back to ordinary typing.
                    conversion.live = None;
                    self.synced = None;
                    self.stats.left_live += 1;
                }
                _ => {}
            }
        }
        if let State::Composing(typing) = &mut self.state {
            if mode != InputMode::FullAlphanumeric {
                // Keys are kana again from here.
                typing.latin = None;
            }
            if mode != InputMode::Hiragana {
                // Suggestions are for hiragana: the list goes.
                typing.chosen = None;
            }
            out.changed = true;
        }
    }

    /// A composition's text and caret as the input mode shows them.
    fn shown(&self, typing: &Typing) -> (String, usize) {
        let text = typing.display();
        let caret = typing.caret();
        if self.mode == InputMode::Hiragana {
            return (text, caret);
        }
        // Each character is shown on its own, so the part in front of the
        // cursor is shown as the front of the whole.
        let before: String = text.chars().take(caret).collect();
        (self.mode.show(&text), count(&self.mode.show(&before)))
    }

    /// Switches Japanese input on, if it is not, and out of half-width
    /// alphanumeric: on means typing Japanese.
    fn switch_on(&mut self, engine: &mut dyn Engine, out: &mut Outcome) {
        if !self.open {
            self.switch_mode(true, engine, out);
        }
        if self.mode == InputMode::HalfAlphanumeric {
            self.mode = InputMode::Hiragana;
            out.mode_changed = true;
        }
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
            if open {
                // The setting may have changed while Japanese input was off
                // (`tsubame live`, typed in this very terminal). Asked again
                // when the key that switched it on is released, not now.
                self.live_fresh = false;
            }
        }
        if open && self.policy != Policy::Disabled {
            self.ask_engine(engine);
        }
    }

    // -- Idle ---------------------------------------------------------------

    fn key_idle(&mut self, input: Input, engine: &mut dyn Engine, out: &mut Outcome) -> State {
        match input {
            Input::Type(c, kana) => self.start_typing(c, kana, engine, out),
            Input::Act(Action::InsertSpace) => {
                out.add_commit(FULL_WIDTH_SPACE);
                State::Idle
            }
            _ => State::Idle,
        }
    }

    /// Makes text of the document a conversion again (再変換): the
    /// selection of `surrounding`, or with only a caret the phrase the host
    /// finds there. Called by the platform layer after
    /// [`Outcome::reconvert`], or when an application asks for a
    /// reconversion. Switches Japanese input on.
    ///
    /// [`Outcome::reconverted`] says which characters of `surrounding.text`
    /// the platform layer is to make the composition. If nothing was
    /// reconverted, [`Outcome::missed`] says why: a host older than protocol
    /// 4 does not reconvert, for one.
    pub fn reconvert(&mut self, surrounding: &Surrounding, engine: &mut dyn Engine) -> Outcome {
        let mut out = Outcome::default();
        if self.policy == Policy::Disabled || self.state != State::Idle {
            out.missed = Some(Missed::NotIdle);
            return out;
        }
        if !self.open {
            self.switch_mode(true, engine, &mut out);
        }
        let Some((text, start, end, from)) = surrounding.line() else {
            out.missed = Some(Missed::NoText);
            return out;
        };
        let Some(connection) = engine.connection() else {
            self.engine_ok = false;
            out.missed = Some(Missed::HostAway);
            return out;
        };
        if self.prepare(connection, engine).is_err() {
            self.engine_ok = false;
            out.missed = Some(Missed::HostAway);
            return out;
        }
        let reply = match engine.reconvert(&text, start, end) {
            Ok(reply) => reply,
            Err(EngineError::Unavailable) => {
                self.engine_ok = false;
                self.synced = None;
                out.missed = Some(Missed::HostAway);
                return out;
            }
            // A host older than reconversion; or text it refuses.
            Err(EngineError::Unsupported | EngineError::Refused) => {
                out.missed = Some(Missed::HostRefused);
                return out;
            }
        };
        // Whatever the host had, it has this now (or nothing).
        self.synced = Some(connection);
        if !reply.found {
            out.missed = Some(Missed::NotFound);
            return out;
        }
        let (taken_start, taken_end) = (usize::from(reply.start), usize::from(reply.end));
        let original = slice(&text, taken_start, taken_end);
        let reading: String = reply.phrases.iter().map(|p| p.reading.as_str()).collect();
        let segments = segments_from(reply.phrases, &reading).filter(|segments| {
            // The host must show the text as it is, or what is put back is
            // not what is there.
            count(&original) == taken_end - taken_start
                && segments.iter().map(Segment::text).collect::<String>() == original
        });
        let Some(segments) = segments else {
            self.abandon(engine);
            out.missed = Some(Missed::Mismatch);
            return out;
        };
        let typing = Typing {
            kana: reading.clone(),
            reading,
            revision: Some((connection, reply.revision)),
            source: Some(Source {
                original,
                connection,
                on_host: true,
            }),
            ..Typing::default()
        };
        let mut conversion = Conversion {
            typing,
            segments,
            focus: 0,
            listing: None,
            touched: false,
            plain: false,
            // The host pushes nothing for it.
            awaiting: false,
            // Not live, whatever the setting: nothing automatic rewrites a
            // conversion the user asked for, and Escape and Backspace never
            // lead from it to a live composition.
            live: None,
        };
        // The candidates of the first phrase, on screen at once.
        self.step(&mut conversion, 0, engine, &mut out);
        self.state = State::Converting(conversion);
        self.undo = None;
        self.last = None;
        self.stats.reconversions += 1;
        out.reconverted = Some(from + taken_start..from + taken_end);
        out.changed = true;
        out
    }

    /// Ctrl+Backspace right after a commit: what was on screen before it is
    /// on screen again, and the host forgets what the commit taught it. The
    /// platform layer takes the text out of the document
    /// ([`Outcome::retract`]).
    fn retract(
        &mut self,
        last: Last,
        undo: Option<Undo>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if let Some(undo) = undo
            && undo.left == undo.total
            && engine.connection() == Some(undo.connection)
            && engine.undo_commit().is_ok()
        {
            self.stats.commits_undone += 1;
        }
        // The host has no composition now; it is given this one again
        // with the next request.
        self.synced = None;
        self.stats.retractions += 1;
        out.retract = Some(last.text);
        out.changed = true;
        match last.state {
            State::Composing(mut typing) => {
                typing.revision = None;
                typing.chosen = None;
                State::Composing(typing)
            }
            State::Converting(mut conversion) => {
                conversion.typing.revision = None;
                // Nothing more is pushed for it.
                conversion.touched = true;
                conversion.awaiting = false;
                // The host has forgotten the live composition: Escape goes
                // back to ordinary typing.
                conversion.live = None;
                State::Converting(conversion)
            }
            // The host has forgotten it: it comes back as an ordinary
            // composition, with the text as it was.
            State::Live(live) => State::Composing(live.to_typing()),
            State::Idle => State::Idle,
        }
    }

    // -- Composing ----------------------------------------------------------

    fn key_composing(
        &mut self,
        mut typing: Typing,
        input: Input,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if input != Input::Act(Action::Commit) {
            // The user goes on with the composition that is on screen.
            typing.commit_waiting = false;
        }
        if let Input::Listed(action) = input {
            return self.key_listed(typing, action, engine, out);
        }
        if typing.chosen.is_some() {
            if let Input::Type(c, kana) = input {
                return self.type_listed(typing, c, kana, engine, out);
            }
            // Any other key leaves the list, then does what it does while
            // typing.
            typing.chosen = None;
            out.changed = true;
        }
        let action = match input {
            Input::Type(c, kana) => return self.type_char(typing, c, kana, engine, out),
            Input::Act(action) => action,
            // No shortcuts inside a composition; the key is swallowed so
            // that it does not act on the document underneath.
            Input::Pass | Input::Swallow | Input::Listed(_) => return State::Composing(typing),
        };
        match action {
            // Into the list of suggestions, at its first or last entry.
            Action::PredictAndConvert | Action::PredictAndConvertPrev if self.listing(&typing) => {
                typing.chosen = Some(match action {
                    Action::PredictAndConvert => 0,
                    _ => typing.suggestions.len() - 1,
                });
                out.changed = true;
                State::Composing(typing)
            }
            Action::CommitFirstSuggestion if self.listing(&typing) => {
                typing.chosen = Some(0);
                self.commit_chosen(typing, engine, out)
            }
            // Nothing in front of the cursor to delete.
            Action::Backspace if typing.at_start() => State::Composing(typing),
            Action::Backspace => {
                if let Some(latin) = typing.latin {
                    // A Latin run is ours alone until it is converted.
                    typing.erase_locally();
                    self.synced = None;
                    if count(&typing.kana) <= latin.start {
                        typing.latin = None;
                    }
                } else {
                    let erased = self
                        .with_engine(&mut typing, engine, |engine| engine.backspace(Want::NONE));
                    match erased {
                        Ok(composition) => typing.adopt(composition, self.synced, Change::Erased),
                        Err(EngineError::Refused | EngineError::Unsupported) => {}
                        Err(EngineError::Unavailable) => {
                            self.engine_ok = false;
                            typing.erase_locally();
                        }
                    }
                }
                out.changed = true;
                self.composing_or_idle(typing, engine)
            }
            Action::Delete => {
                if typing.delete() {
                    out.changed = true;
                }
                self.composing_or_idle(typing, engine)
            }
            Action::CursorLeft | Action::CursorRight | Action::CursorHome | Action::CursorEnd => {
                let mut moved = false;
                match action {
                    Action::CursorLeft => moved = typing.move_left(),
                    Action::CursorRight => moved = typing.move_right(),
                    Action::CursorHome => {
                        while typing.move_left() {
                            moved = true;
                        }
                    }
                    _ => {
                        while typing.move_right() {
                            moved = true;
                        }
                    }
                }
                if moved {
                    // The host has what was in front of the cursor before.
                    self.synced = None;
                    out.changed = true;
                }
                State::Composing(typing)
            }
            Action::Commit => {
                if self.waits_for_kana(&mut typing, engine) {
                    // Keys the host has not made kana of are not committed
                    // as typed while it is on its way: the commit is made
                    // when it is back (see `poll`).
                    typing.commit_waiting = true;
                    return State::Composing(typing);
                }
                let before = State::Composing(typing.clone());
                self.commit_typing(typing, engine, out);
                self.remember(before, out);
                State::Idle
            }
            Action::Cancel | Action::StepBack => {
                self.abandon(engine);
                out.changed = true;
                // A reconversion given up: what was there is put back.
                if let Some(source) = typing.source {
                    out.add_commit(&source.original);
                }
                State::Idle
            }
            Action::Convert => self.convert(typing, None, engine, out),
            Action::ToHiragana
            | Action::ToKatakana
            | Action::ToHalfKatakana
            | Action::ToFullAlphanumeric
            | Action::ToHalfAlphanumeric
            | Action::CycleKana => {
                // The whole reading written another way, as a conversion
                // of one phrase. Needs no engine.
                if typing.gather() {
                    self.synced = None;
                }
                typing.latin = None;
                let reading = typing.reading.clone();
                let keys = typing.keys_of(0, count(&reading));
                let mut segment = Segment::new(reading.clone(), reading.clone());
                segment.selected = segment.offer(rewritten(action, &reading, &keys, &reading));
                segment.keyed = Some(segment.selected);
                out.changed = true;
                State::Converting(Conversion {
                    typing,
                    segments: vec![segment],
                    focus: 0,
                    listing: None,
                    touched: true,
                    plain: true,
                    awaiting: false,
                    live: None,
                })
            }
            // What only means something while converting, and the keys of
            // the suggestion list when none is shown.
            _ => State::Composing(typing),
        }
    }

    /// A key of the list of suggestions while an entry is selected.
    fn key_listed(
        &mut self,
        mut typing: Typing,
        action: Action,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        let total = typing.suggestions.len();
        let Some(at) = typing.chosen.filter(|&at| at < total) else {
            return State::Composing(typing);
        };
        match list_step(action, at, total) {
            ListStep::Select(to) => {
                typing.chosen = to;
                out.changed = true;
            }
            ListStep::Commit => return self.commit_chosen(typing, engine, out),
            ListStep::Forget => {
                self.forget(&mut typing.suggestions, &mut typing.chosen, at, engine, out);
            }
            ListStep::Stay => {}
        }
        State::Composing(typing)
    }

    /// A character typed while a suggestion is selected: a digit of an
    /// entry commits that entry (in kana input too, as in the candidate
    /// list); anything else commits the selected one and starts the next
    /// composition, with the key's kana in kana input.
    fn type_listed(
        &mut self,
        mut typing: Typing,
        c: char,
        kana: Option<char>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        match c.to_digit(10) {
            Some(digit) if (1..=typing.suggestions.len()).contains(&(digit as usize)) => {
                typing.chosen = Some(digit as usize - 1);
                self.commit_chosen(typing, engine, out)
            }
            _ => {
                self.commit_suggestion(typing, engine, out);
                self.type_char(Typing::default(), c, kana, engine, out)
            }
        }
    }

    /// Commits the selected suggestion, as Enter does.
    fn commit_chosen(
        &mut self,
        typing: Typing,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        let before = State::Composing(Typing {
            chosen: None,
            ..typing.clone()
        });
        self.commit_suggestion(typing, engine, out);
        self.remember(before, out);
        State::Idle
    }

    /// Commits the selected suggestion. The host takes it for the reading
    /// it was suggested for, if it still has the composition it suggested
    /// it with.
    fn commit_suggestion(
        &mut self,
        mut typing: Typing,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        let Some(text) = typing
            .suggestion()
            .map(|suggestion| suggestion.text.clone())
        else {
            self.commit_typing(typing, engine, out);
            return;
        };
        let _ = self.synchronise(&mut typing, engine);
        let teach = teaches(&typing, self.synced);
        self.commit_as(text, teach, engine, out);
        self.stats.suggestions_committed += 1;
    }

    /// Shift+Delete on suggestion `at`: the host takes it out of the input
    /// history and out of what the dictionaries suggest, and it goes from
    /// the list. The selection is on what takes its place, on the last if it
    /// was the last, and on nothing once the list is empty.
    ///
    /// A word of a dictionary stays if the host took nothing off: one that is
    /// older than this frontend and knows the input history only, or one
    /// that keeps no user data.
    fn forget(
        &mut self,
        suggestions: &mut Vec<Suggestion>,
        chosen: &mut Option<usize>,
        at: usize,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        let Some(suggestion) = suggestions.get(at) else {
            return;
        };
        let typed_before = suggestion.source == SuggestionSource::History;
        let (reading, text) = (suggestion.reading.clone(), suggestion.text.clone());
        let answer = engine.forget_suggestion(&reading, &text);
        if !typed_before {
            // For the line under the list, which no longer offers it.
            let stays = !answer.as_ref().is_ok_and(|&taken| taken > 0);
            self.words_stay = engine.connection().filter(|_| stays);
            if stays {
                out.changed = true;
                return;
            }
        }
        if answer.is_err() {
            return;
        }
        self.stats.suggestions_forgotten += 1;
        suggestions.remove(at);
        *chosen = match suggestions.len() {
            0 => None,
            left => Some(at.min(left - 1)),
        };
        out.changed = true;
    }

    /// The state after something was deleted while typing.
    fn composing_or_idle(&mut self, typing: Typing, engine: &mut dyn Engine) -> State {
        if !typing.is_empty() {
            return State::Composing(typing);
        }
        if self.synced.is_none() || self.synced != engine.connection() {
            // The host may still have what it was last given.
            self.abandon(engine);
        }
        State::Idle
    }

    /// Remembers the commit `out` carries, made from `before`, so that
    /// Ctrl+Backspace can take it back.
    fn remember(&mut self, before: State, out: &Outcome) {
        self.last = out.commit.clone().map(|text| Last {
            text,
            state: before,
        });
    }

    /// Whether a commit of `typing` should wait: it has keys the host has
    /// not made kana of, the host cannot take them now, and one is on its
    /// way.
    fn waits_for_kana(&mut self, typing: &mut Typing, engine: &mut dyn Engine) -> bool {
        if typing.pending.is_empty() || self.synchronise(typing, engine).is_ok() {
            return false;
        }
        self.engine_ok = false;
        self.engine_coming = engine.coming();
        self.engine_coming
    }

    /// Commits what was typed as it is displayed, as Enter does.
    fn commit_typing(&mut self, mut typing: Typing, engine: &mut dyn Engine, out: &mut Outcome) {
        if typing.gather() {
            self.synced = None;
        }
        // The host should see the commit against the reading it was made
        // from: after a Latin run or a move of the cursor it has less.
        let _ = self.synchronise(&mut typing, engine);
        if self.mode == InputMode::Hiragana {
            let text = typing.text();
            let teach = teaches(&typing, self.synced);
            self.commit_as(text, teach, engine, out);
        } else {
            // The mode chose the spelling, not the user: the host is told
            // that the composition is over, and learns nothing from it.
            out.add_commit(&self.mode.show(&typing.text()));
            out.changed = true;
            self.abandon(engine);
            self.undo = None;
        }
    }

    /// Appends a typed character to the composition.
    fn type_char(
        &mut self,
        mut typing: Typing,
        c: char,
        kana: Option<char>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if let Some(kana) = kana {
            // Kana input: the kana goes to the engine, and the key is
            // what F9 and F10 write for it. Shift types the key's other
            // kana, never a Latin run.
            typing.latin = None;
            return self.send_typed(typing, c, kana, engine, out);
        }
        // A capital letter starts a Latin run; after two capitals or more
        // (`PC`, `USB`) the next small letter is kana again. In full-width
        // alphanumeric mode everything is one run.
        let alphanumeric = self.mode == InputMode::FullAlphanumeric;
        if typing.latin.is_none() && (c.is_ascii_uppercase() || alphanumeric) {
            typing.latin = Some(Latin {
                start: typing.caret(),
                capitals: 0,
            });
        }
        if let Some(mut latin) = typing.latin.take() {
            let over = c.is_ascii_lowercase() && latin.capitals >= 2 && !alphanumeric;
            if c.is_ascii_graphic() && !over {
                latin.capitals = match c {
                    'A'..='Z' => latin.capitals + 1,
                    _ => 0,
                };
                typing.latin = Some(latin);
                if typing.reading.len() < MAX_COMPOSED_BYTES {
                    typing.insert(c);
                    self.synced = None;
                    out.changed = true;
                }
                return State::Composing(typing);
            }
        }
        // Symbols are typed in their full-width forms.
        self.send_typed(typing, c, full_width_symbol(c).unwrap_or(c), engine, out)
    }

    /// Sends a typed character to the engine: `c` is the key's own
    /// character, `sent` what it types.
    fn send_typed(
        &mut self,
        mut typing: Typing,
        c: char,
        sent: char,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        let mut buffer = [0u8; 4];
        let keys: &str = c.encode_utf8(&mut buffer);
        let mut buffer = [0u8; 4];
        let sent: &str = sent.encode_utf8(&mut buffer);
        match self.with_engine(&mut typing, engine, |engine| engine.input(sent, Want::NONE)) {
            Ok(composition) => {
                typing.adopt(composition, self.synced, Change::Typed(keys));
                out.changed = true;
            }
            // A limit of the composition: the key is dropped.
            Err(EngineError::Refused | EngineError::Unsupported) => {}
            Err(EngineError::Unavailable) => {
                self.engine_ok = false;
                self.engine_coming = engine.coming();
                if typing.is_empty() && !self.engine_coming {
                    // Nothing is composed and nothing can be: the key does
                    // what it would in direct input.
                    out.add_commit(keys);
                    return State::Idle;
                }
                let sent = sent.chars().next().unwrap_or(c);
                if count(&typing.pending) >= MAX_UNSENT_KEYS {
                    typing.type_locally(c, sent);
                    out.add_commit(&self.shown(&typing).0);
                    return State::Idle;
                }
                typing.type_locally(c, sent);
                out.changed = true;
            }
        }
        if typing.is_empty() {
            State::Idle
        } else {
            State::Composing(typing)
        }
    }

    /// Space: asks the engine to convert the reading into phrases. `live`:
    /// the live composition the reading is from, whose text stays as it is
    /// on screen.
    fn convert(
        &mut self,
        mut typing: Typing,
        live: Option<&Live>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if typing.gather() {
            self.synced = None;
        }
        typing.latin = None;
        let asked = self.with_engine(&mut typing, engine, |engine| engine.phrases(&[]));
        let segments = match asked {
            Ok(list) => {
                let found = segments_from(list.phrases, &typing.reading).filter(|_| list.found);
                match (found, live) {
                    (Some(mut segments), Some(live)) => {
                        live.keep_on_screen(&mut segments);
                        segments
                    }
                    (Some(segments), None) => segments,
                    (None, Some(live)) => live.in_one_phrase(),
                    // No phrases for this reading (it is not kana, for
                    // one): it is shown as typed and can still be committed.
                    (None, None) => whole(&typing.reading, None),
                }
            }
            Err(EngineError::Unavailable) => {
                // No conversion without the engine; the kana stay as they
                // are and Enter still commits them.
                self.engine_ok = false;
                out.changed = true;
                return State::Composing(typing);
            }
            // More phrases than a reply can carry: the text on screen, as
            // one phrase.
            Err(EngineError::Unsupported | EngineError::Refused) if live.is_some() => {
                live.map(Live::in_one_phrase).unwrap_or_default()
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
            live: None,
        };
        // A better answer that arrived while the user was still typing
        // this reading is used from the start.
        Self::take_update(&mut self.stats, self.synced, &mut conversion, engine, out);
        State::Converting(conversion)
    }

    // -- Live ---------------------------------------------------------------

    /// The first key of a composition: a live one if the user has switched
    /// live conversion on and the host has it, an ordinary one otherwise.
    fn start_typing(
        &mut self,
        c: char,
        kana: Option<char>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if let Some(live) = self.start_live(engine) {
            return match self.key_live(live, Input::Type(c, kana), engine, out) {
                // The key made nothing (a limit): nothing is composed.
                State::Live(live) if live.is_empty() => {
                    self.abandon(engine);
                    State::Idle
                }
                state => state,
            };
        }
        self.type_char(Typing::default(), c, kana, engine, out)
    }

    /// An empty live composition, if live conversion is on. `None` if it is
    /// not, if the input mode is not hiragana, or if the host cannot be
    /// asked: the key is then typed as in any other composition.
    fn start_live(&mut self, engine: &mut dyn Engine) -> Option<Live> {
        if self.mode != InputMode::Hiragana {
            return None;
        }
        let connection = engine.connection()?;
        // As asked when a key was last released with nothing composed, or
        // when the focus came here; asked now only on a new connection.
        let known = match self.live_known {
            Some(known) if known.connection == connection => known,
            _ => self.ask_live(engine)?,
        };
        self.live_fresh = false;
        if !known.enabled {
            return None;
        }
        self.prepare(connection, engine).ok()?;
        if self.synced != Some(connection) {
            // The host may still have a composition of its own.
            self.synced = None;
            engine.cancel().ok()?;
            self.synced = Some(connection);
        }
        Some(Live {
            display: Display::default(),
            connection,
            enter: known.enter,
            flushed: false,
            latin: None,
            chosen: None,
            typed: Typing::default(),
        })
    }

    /// Asks the host whether live conversion is on (the settings `live`
    /// and `live.enter`), unless it is a host without it. Enter is asked
    /// for only when the settings' generation says they changed.
    fn ask_live(&mut self, engine: &mut dyn Engine) -> Option<LiveKnown> {
        let connection = engine.connection()?;
        let before = self
            .live_known
            .filter(|known| known.connection == connection);
        if let Some(known) = before
            && !known.supported
        {
            return Some(known);
        }
        // A sandboxed process has no live conversion, whatever the user's
        // setting says, and may not read it: not asked.
        let asked = if engine.sandboxed() {
            Err(EngineError::Unsupported)
        } else {
            engine.setting(LIVE)
        };
        let known = match asked {
            Ok(live) => {
                let enter = match before {
                    // Nothing has changed since: Enter is as it was.
                    Some(known) if known.generation == live.generation => known.enter,
                    _ => match engine.setting(LIVE_ENTER) {
                        Ok(enter) if enter.generation == live.generation => {
                            EnterMode::from_name(&enter.value).unwrap_or_default()
                        }
                        // Changed between the two answers, or not
                        // answered: asked again at the next moment.
                        Ok(_) | Err(_) => return None,
                    },
                };
                LiveKnown {
                    connection,
                    generation: live.generation,
                    enabled: live.value == "on",
                    enter,
                    supported: true,
                }
            }
            // A host without settings or without live conversion (protocol
            // 6 and older), or a sandboxed process.
            Err(EngineError::Unsupported) => LiveKnown {
                connection,
                generation: 0,
                enabled: false,
                enter: EnterMode::default(),
                supported: false,
            },
            Err(_) => return None,
        };
        self.live_known = Some(known);
        self.live_fresh = true;
        Some(known)
    }

    fn key_live(
        &mut self,
        mut live: Live,
        input: Input,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        // The list of suggestions, as in an ordinary composition.
        if let Input::Listed(action) = input {
            return self.key_listed_live(live, action, engine, out);
        }
        if live.chosen.is_some() {
            if let Input::Type(c, kana) = input {
                return self.type_listed_live(live, c, kana, engine, out);
            }
            // Any other key leaves the list, then does what it does while
            // typing.
            live.chosen = None;
            out.changed = true;
        }
        let action = match input {
            // Kana input: the key's kana, never a Latin run; the host joins
            // a sound mark to the kana before it.
            Input::Type(_, Some(kana)) => {
                live.latin = None;
                let edit = Edit::Insert(kana.to_string());
                return self.live_edit(live, edit, input, engine, out);
            }
            Input::Type(c, None) => {
                let edit = match live.latin_edit(c) {
                    Some(edit) => edit,
                    // Symbols are typed in their full-width forms.
                    None => Edit::Insert(full_width_symbol(c).unwrap_or(c).to_string()),
                };
                return self.live_edit(live, edit, input, engine, out);
            }
            Input::Act(action) => action,
            // No shortcuts inside a composition.
            Input::Pass | Input::Swallow | Input::Listed(_) => return State::Live(live),
        };
        let edit = match action {
            Action::Backspace if live.at_start() => return State::Live(live),
            Action::Backspace => Edit::Backspace,
            Action::Delete if live.caret() >= live.chars() => return State::Live(live),
            Action::Delete => Edit::Delete,
            Action::CursorLeft | Action::CursorRight | Action::CursorHome | Action::CursorEnd => {
                match live.caret_target(action) {
                    Some(to) => {
                        // A Latin run ends where the caret moves.
                        live.latin = None;
                        Edit::Caret(to)
                    }
                    None => return State::Live(live),
                }
            }
            // Into the list of suggestions, at its first or last entry.
            Action::PredictAndConvert | Action::PredictAndConvertPrev
                if self.listing_live(&live) =>
            {
                live.chosen = Some(match action {
                    Action::PredictAndConvert => 0,
                    _ => live.display.suggestions.len() - 1,
                });
                out.changed = true;
                return State::Live(live);
            }
            Action::CommitFirstSuggestion if self.listing_live(&live) => {
                live.chosen = Some(0);
                return self.commit_chosen_live(live, engine, out);
            }
            Action::Commit => return self.live_enter(live, engine, out),
            Action::Cancel | Action::StepBack => {
                self.abandon(engine);
                out.changed = true;
                return State::Idle;
            }
            Action::Convert => return self.live_convert(live, input, engine, out),
            // Nothing marked: nothing to go to.
            Action::NextUnsure if live.unsure().is_empty() => return State::Live(live),
            Action::NextUnsure => {
                return match self.live_convert(live, input, engine, out) {
                    State::Converting(mut conversion) => {
                        self.next_unsure(&mut conversion, None, engine, out);
                        State::Converting(conversion)
                    }
                    state => state,
                };
            }
            // The reading written another way: as in any composition.
            Action::ToHiragana
            | Action::ToKatakana
            | Action::ToHalfKatakana
            | Action::ToFullAlphanumeric
            | Action::ToHalfAlphanumeric
            | Action::CycleKana => return self.leave_live(live, input, engine, out),
            // What only means something while converting.
            _ => return State::Live(live),
        };
        self.live_edit(live, edit, input, engine, out)
    }

    /// Sends `edit`, made of `input`, for the live composition.
    fn live_edit(
        &mut self,
        mut live: Live,
        edit: Edit,
        input: Input,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        // What the edit does to the reading, for the record of the keys.
        let mut buffer = [0u8; 4];
        let change = match input {
            Input::Type(c, _) => Change::Typed(c.encode_utf8(&mut buffer)),
            Input::Act(Action::Backspace) => Change::Erased,
            _ => Change::CaughtUp,
        };
        match self.live_call(&mut live, engine, change, |engine| engine.edit(edit)) {
            Ok(()) => {
                live.flushed = false;
                out.changed = true;
                if live.latin.is_some_and(|latin| live.caret() <= latin.start) {
                    // Deleted back to where the run started.
                    live.latin = None;
                }
            }
            // A limit of the composition: the key is dropped.
            Err(EngineError::Refused | EngineError::Unsupported) => return State::Live(live),
            // The key goes on as in an ordinary composition, which keeps
            // it until there is a host again.
            Err(EngineError::Unavailable) => return self.leave_live(live, input, engine, out),
        }
        if live.is_empty() {
            self.abandon(engine);
            return State::Idle;
        }
        State::Live(live)
    }

    /// A request about the live composition, on the connection that has
    /// it, which makes `change` to the reading. Its reply is what to show.
    fn live_call(
        &mut self,
        live: &mut Live,
        engine: &mut dyn Engine,
        change: Change<'_>,
        request: impl FnOnce(&mut dyn Engine) -> Result<Display, EngineError>,
    ) -> Result<(), EngineError> {
        if self.synced != Some(live.connection) || engine.connection() != Some(live.connection) {
            // The host no longer has the composition.
            self.synced = None;
            return Err(EngineError::Unavailable);
        }
        match request(engine) {
            Ok(display) => {
                live.show(display, change);
                Ok(())
            }
            Err(EngineError::Unavailable) => {
                self.synced = None;
                Err(EngineError::Unavailable)
            }
            Err(error) => Err(error),
        }
    }

    /// Ends live conversion for this composition and handles `input` as in
    /// an ordinary one, with the text as it was. The host is given the
    /// reading again with the next request.
    fn leave_live(
        &mut self,
        live: Live,
        input: Input,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        self.synced = None;
        self.stats.left_live += 1;
        out.changed = true;
        self.key_composing(live.to_typing(), input, engine, out)
    }

    /// Enter in a live composition: commits what is shown, or first
    /// converts what is still kana, as the user's setting says.
    fn live_enter(&mut self, mut live: Live, engine: &mut dyn Engine, out: &mut Outcome) -> State {
        let before = State::Live(live.clone());
        let convert = match live.enter {
            EnterMode::Shown => false,
            EnterMode::Convert => true,
            EnterMode::Twice => !live.flushed,
        };
        if convert {
            let shown = live.shown_text();
            let flushed = self.live_call(&mut live, engine, Change::CaughtUp, |engine| {
                engine.edit(Edit::Flush)
            });
            if flushed.is_ok() && live.enter == EnterMode::Twice && live.shown_text() != shown {
                // Shown converted; the next Enter commits.
                live.flushed = true;
                out.changed = true;
                return State::Live(live);
            }
            // Otherwise (also without a host) committed as it is shown.
        }
        let text = live.shown_text();
        self.commit_live(&live, text, engine, out);
        self.remember(before, out);
        State::Idle
    }

    /// Space in a live composition: the conversion of what is displayed,
    /// phrase by phrase, with the candidates of each, as an ordinary
    /// conversion. Escape comes back.
    fn live_convert(
        &mut self,
        mut live: Live,
        input: Input,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        // The whole reading in front of the caret, as an ordinary
        // conversion has it.
        if !live.display.pending.is_empty() || live.caret() < live.chars() {
            match self.live_call(&mut live, engine, Change::CaughtUp, |engine| {
                engine.edit(Edit::Caret(u16::MAX))
            }) {
                Ok(()) => live.flushed = false,
                Err(EngineError::Unavailable) => return self.leave_live(live, input, engine, out),
                Err(_) => return State::Live(live),
            }
        }
        // Nothing automatic changes the display while it is converted.
        match self.live_call(&mut live, engine, Change::CaughtUp, |engine| {
            engine.converting(true)
        }) {
            Ok(()) => {}
            Err(EngineError::Unavailable) => return self.leave_live(live, input, engine, out),
            Err(_) => return State::Live(live),
        }
        // The host answers PHRASES for a live composition with what it
        // shows, the words still kana converted.
        match self.convert(live.to_typing(), Some(&live), engine, out) {
            State::Converting(mut conversion) => {
                // Nothing is pushed for it: the display stands still.
                conversion.awaiting = false;
                conversion.live = Some(Box::new(live));
                State::Converting(conversion)
            }
            state => {
                self.synced = None;
                self.stats.left_live += 1;
                state
            }
        }
    }

    /// Commits `text`, made from a live composition. A host that lost the
    /// composition is given its reading first, as for any commit.
    fn commit_live(
        &mut self,
        live: &Live,
        text: String,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        self.sync_live(live, engine);
        // A live composition is typed, never reconverted: it teaches.
        self.commit_as(text, true, engine, out);
    }

    /// A key of the list of suggestions of a live composition while an
    /// entry is selected: as [`Machine::key_listed`].
    fn key_listed_live(
        &mut self,
        mut live: Live,
        action: Action,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        let total = live.display.suggestions.len();
        let Some(at) = live.chosen.filter(|&at| at < total) else {
            return State::Live(live);
        };
        match list_step(action, at, total) {
            ListStep::Select(to) => {
                live.chosen = to;
                out.changed = true;
            }
            ListStep::Commit => return self.commit_chosen_live(live, engine, out),
            ListStep::Forget => {
                self.forget(
                    &mut live.display.suggestions,
                    &mut live.chosen,
                    at,
                    engine,
                    out,
                );
            }
            ListStep::Stay => {}
        }
        State::Live(live)
    }

    /// A character typed while a suggestion of a live composition is
    /// selected: as [`Machine::type_listed`], the next composition live
    /// again.
    fn type_listed_live(
        &mut self,
        mut live: Live,
        c: char,
        kana: Option<char>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        match c.to_digit(10) {
            Some(digit) if (1..=live.display.suggestions.len()).contains(&(digit as usize)) => {
                live.chosen = Some(digit as usize - 1);
                self.commit_chosen_live(live, engine, out)
            }
            _ => {
                self.commit_suggestion_live(live, engine, out);
                self.start_typing(c, kana, engine, out)
            }
        }
    }

    /// Commits the selected suggestion of a live composition, as Enter
    /// does.
    fn commit_chosen_live(
        &mut self,
        live: Live,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        let before = State::Live(Live {
            chosen: None,
            ..live.clone()
        });
        self.commit_suggestion_live(live, engine, out);
        self.remember(before, out);
        State::Idle
    }

    /// Commits the selected suggestion of a live composition (what is
    /// shown if none is). The host takes it for the reading it suggested
    /// it for, as outside live conversion.
    fn commit_suggestion_live(&mut self, live: Live, engine: &mut dyn Engine, out: &mut Outcome) {
        let Some(text) = live.suggestion().map(|suggestion| suggestion.text.clone()) else {
            let text = live.shown_text();
            self.commit_live(&live, text, engine, out);
            return;
        };
        self.commit_live(&live, text, engine, out);
        self.stats.suggestions_committed += 1;
    }

    /// Gives the host the reading of a live composition it lost, so that a
    /// commit is told against it.
    fn sync_live(&mut self, live: &Live, engine: &mut dyn Engine) {
        if self.synced == Some(live.connection) && engine.connection() == Some(live.connection) {
            return;
        }
        self.synced = None;
        let mut typing = live.to_typing();
        typing.gather();
        let _ = self.synchronise(&mut typing, engine);
    }

    // -- Converting ---------------------------------------------------------

    fn key_converting(
        &mut self,
        mut conversion: Conversion,
        input: Input,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        let action = match input {
            Input::Type(c, kana) => {
                return self.type_converting(conversion, c, kana, engine, out);
            }
            // What Tab is bound to while converting in some key tables.
            Input::Act(Action::PredictAndConvert) => Action::ConvertNext,
            Input::Act(Action::PredictAndConvertPrev) => Action::ConvertPrev,
            Input::Act(action) => action,
            Input::Pass | Input::Swallow | Input::Listed(_) => {
                return State::Converting(conversion);
            }
        };
        let last = conversion.segments.len().saturating_sub(1);
        match action {
            Action::ConvertNext | Action::ConvertPrev if conversion.plain => {
                // What a function key wrote out is converted for real.
                out.changed = true;
                return self.convert(conversion.typing, None, engine, out);
            }
            Action::ConvertNext | Action::CandidateNext => {
                self.step(&mut conversion, 1, engine, out);
            }
            Action::ConvertPrev | Action::CandidatePrev => {
                self.step(&mut conversion, -1, engine, out);
            }
            Action::PageNext => self.turn_page(&mut conversion, 1, engine, out),
            Action::PagePrev => self.turn_page(&mut conversion, -1, engine, out),
            Action::Shrink => self.resize(&mut conversion, -1, engine, out),
            Action::Expand => self.resize(&mut conversion, 1, engine, out),
            Action::FocusLeft => {
                move_focus(&mut conversion, |focus| focus.saturating_sub(1), out);
            }
            Action::FocusRight => {
                move_focus(&mut conversion, |focus| (focus + 1).min(last), out);
            }
            Action::FocusFirst => move_focus(&mut conversion, |_| 0, out),
            Action::FocusLast => move_focus(&mut conversion, |_| last, out),
            Action::NextUnsure => {
                let from = Some(conversion.focus);
                self.next_unsure(&mut conversion, from, engine, out);
            }
            Action::ToHiragana
            | Action::ToKatakana
            | Action::ToHalfKatakana
            | Action::ToFullAlphanumeric
            | Action::ToHalfAlphanumeric
            | Action::CycleKana => {
                let (from, to) = conversion.focus_range();
                let keys = conversion.typing.keys_of(from, to);
                if let Some(segment) = conversion.segments.get(conversion.focus) {
                    let text = rewritten(action, &segment.reading, &keys, segment.text());
                    if let Some(index) = conversion.offer(text)
                        && let Some(segment) = conversion.focused()
                    {
                        segment.selected = index;
                        segment.keyed = Some(index);
                    }
                    conversion.touched = true;
                    out.changed = true;
                }
            }
            Action::Commit => {
                let before = State::Converting(conversion.clone());
                self.commit_conversion(conversion, engine, out);
                self.remember(before, out);
                return State::Idle;
            }
            Action::StepBack if conversion.listing.is_some() => {
                // The first level: the list closes and the phrase is
                // written as it was before the list was opened.
                let before = conversion.listing.take();
                if let (Some(segment), Some(before)) = (conversion.focused(), before)
                    && before < segment.len()
                {
                    segment.selected = before;
                }
                out.changed = true;
            }
            Action::StepBack | Action::Cancel => {
                out.changed = true;
                if let Some(mut live) = conversion.live.take() {
                    // Back to live typing, as the host shows it again.
                    let back = self.live_call(&mut live, engine, Change::CaughtUp, |engine| {
                        engine.converting(false)
                    });
                    if back.is_ok() && !live.is_empty() {
                        return State::Live(*live);
                    }
                    // As an ordinary composition, given to the host again.
                    self.synced = None;
                    self.stats.left_live += 1;
                }
                return State::Composing(conversion.typing);
            }
            // What only means something while typing.
            _ => {}
        }
        State::Converting(conversion)
    }

    /// A character typed while converting.
    fn type_converting(
        &mut self,
        mut conversion: Conversion,
        c: char,
        kana: Option<char>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) -> State {
        if conversion.listing.is_some()
            && let Some(digit) = c.to_digit(10)
            && digit >= 1
        {
            // Picks from the page on screen; a digit with nothing behind
            // it does nothing.
            pick_on_page(&mut conversion, digit as usize - 1, out);
            return State::Converting(conversion);
        }
        // Typing on accepts the conversion and starts the next
        // composition.
        self.commit_conversion(conversion, engine, out);
        self.start_typing(c, kana, engine, out)
    }

    /// Focuses the first segment after `from` (from the start if `None`,
    /// round to the start after the last) that the model was unsure of, and
    /// opens its candidates with what is shown selected: the model's
    /// alternative, which the host lists first, is the next one. Nothing
    /// happens if no segment is marked.
    fn next_unsure(
        &mut self,
        conversion: &mut Conversion,
        from: Option<usize>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        let unsure = conversion.unsure();
        let count = unsure.len();
        let start = from.map_or(0, |focus| focus + 1);
        let Some(target) = (0..count)
            .map(|offset| (start + offset) % count)
            .find(|&index| unsure[index])
        else {
            return;
        };
        if target != conversion.focus {
            move_focus(conversion, |_| target, out);
        }
        self.load_candidates(conversion, engine);
        if let Some(segment) = conversion.segments.get(conversion.focus) {
            conversion.listing = Some(segment.selected);
        }
        conversion.touched = true;
        out.changed = true;
        self.stats.unsure_jumps += 1;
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
        if by > 0
            && let Some(segment) = conversion.segments.get(conversion.focus)
            && segment.selected + 1 == segment.candidates.len()
        {
            // Past the last candidate there is: the next page, if the host
            // has one; else into the block, and from its end round to the
            // first. (Up from the first goes round to the block's end at
            // once, without asking for the pages between.)
            self.load_more(conversion, engine);
        }
        let Some(segment) = conversion.segments.get_mut(conversion.focus) else {
            return;
        };
        let before = segment.selected;
        let total = segment.len().max(1) as isize;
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
        if by > 0
            && let Some(segment) = conversion.segments.get(conversion.focus)
            && segment.selected < segment.candidates.len()
            && (segment.selected / PAGE_SIZE + 1) * PAGE_SIZE >= segment.candidates.len()
        {
            // The page with the last candidate there is: the next, if the
            // host has one. (Its candidates come above the block: from the
            // block itself there is nothing to ask for.)
            self.load_more(conversion, engine);
        }
        let Some(segment) = conversion.segments.get_mut(conversion.focus) else {
            return;
        };
        let before = segment.selected;
        let page = (segment.selected / PAGE_SIZE) as isize + by;
        if page >= 0 && (page as usize) * PAGE_SIZE < segment.len() {
            segment.selected = page as usize * PAGE_SIZE;
        }
        conversion.listing.get_or_insert(before);
        conversion.touched = true;
        out.changed = true;
    }

    /// Asks the engine for the ways to write the focused segment, once: the
    /// first page of its list. The phrases before it are sent along as
    /// they are shown: they are the context the candidates are ranked in.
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
        let mut more = None;
        let mut complete = true;
        // With the texts before it as shown. A host that cannot spell one
        // of them (a phrase written out by a function key) answers with
        // the kana alone; it is then asked with their lengths only.
        for with_text in [true, false] {
            let Some(fixed) = conversion.pins(chars, with_text) else {
                break;
            };
            let asked = self.with_engine(&mut conversion.typing, engine, |engine| {
                first_page(engine, &fixed)
            });
            match asked {
                Ok((texts, _))
                    if with_text
                        && conversion.focus > 0
                        && texts.iter().all(|text| kana.contains(text)) =>
                {
                    found = texts;
                }
                Ok((texts, goes_on)) => {
                    more = goes_on.then_some(More {
                        next: texts.len() as u16,
                        fixed,
                    });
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
            // Catching a new host up should not change the reading under
            // the conversion. If it does, what the host offers is for
            // another reading.
            found.clear();
            more = None;
        }
        // The block at the bottom, engine or not: the phrase's forms, the
        // ones that spell keys only if the keys were typed in romaji and
        // are all known (else they would spell kana keys, or the kana).
        let (from, to) = conversion.focus_range();
        let keys = conversion.typing.keys_of(from, to);
        let spelled =
            !self.kana_input && !keys.is_empty() && keys.chars().all(|c| c.is_ascii_graphic());
        let Some(segment) = conversion.segments.get(conversion.focus) else {
            return;
        };
        let block = forms(&segment.reading, spelled.then_some(keys.as_str()));
        let reading = segment.reading.clone();
        conversion.offer_all(found);
        let Some(segment) = conversion.segments.get_mut(conversion.focus) else {
            return;
        };
        segment.complete = complete;
        segment.more = more;
        segment.forms = block;
        // On offer as candidates as well, engine or not: the reading
        // itself both ways, where the block does not have it (digits are
        // full-width there, as they were shown while typing).
        for text in [reading.clone(), to_katakana(&reading)] {
            let in_block = conversion
                .segments
                .get(conversion.focus)
                .is_some_and(|segment| segment.forms.iter().any(|(_, form)| *form == text));
            if !in_block {
                conversion.offer(text);
            }
        }
    }

    /// Asks the engine for the next page of the focused segment's list, if
    /// it has one (protocol 8), and adds what is new of it after the
    /// candidates there are: no candidate shown changes its place.
    ///
    /// A host that has started the list again (it was restarted, or another
    /// phrase's list came in between) answers with its first page. If that
    /// has nothing new, the next page is asked for, [`PAGE_TRIES`] times at
    /// most.
    fn load_more(&mut self, conversion: &mut Conversion, engine: &mut dyn Engine) {
        for _ in 0..PAGE_TRIES {
            let Some(more) = conversion
                .segments
                .get(conversion.focus)
                .and_then(|segment| segment.more.clone())
            else {
                return;
            };
            let asked = self.with_engine(&mut conversion.typing, engine, |engine| {
                engine.phrase_page(&more.fixed, more.next, PHRASE_CANDIDATES)
            });
            let adds_up = conversion.adds_up();
            let Some(segment) = conversion.segments.get_mut(conversion.focus) else {
                return;
            };
            let page = match asked {
                Ok(page) if adds_up => page,
                // Asked again at the next move past the end.
                Err(EngineError::Unavailable) => {
                    self.engine_ok = false;
                    return;
                }
                // Refused, or for a reading the conversion no longer has:
                // the list ends where it is.
                _ => {
                    segment.more = None;
                    return;
                }
            };
            let before = segment.candidates.len();
            let next = usize::from(page.start) + page.texts.len();
            segment.more = page.more.then_some(More {
                fixed: more.fixed,
                next: next as u16,
            });
            conversion.offer_all(page.texts);
            let Some(segment) = conversion.segments.get(conversion.focus) else {
                return;
            };
            if segment.candidates.len() > before {
                self.stats.pages += 1;
                return;
            }
        }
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
            if let Some(live) = &conversion.live {
                // Typed digits stay as wide as they are.
                let mut at = 0;
                for segment in &mut segments {
                    let text = live.as_shown(at, &segment.reading, segment.text());
                    at += segment.chars();
                    *segment = Segment::new(std::mem::take(&mut segment.reading), text);
                }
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
        let teach = teaches(&conversion.typing, self.synced);
        let chosen = conversion.chosen();
        self.commit_with(conversion.text(), teach, chosen, engine, out);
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
                // An older host, without the setting. Commits in a private
                // place are then not reported to it at all.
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
        if let Some(source) = &mut typing.source {
            // The host is given the reading as if it had been typed.
            source.on_host = false;
        }
        if typing.kana.is_empty() {
            engine.cancel()?;
        } else {
            let composition = engine.set_reading(&typing.kana, Want::NONE)?;
            if composition.kana == typing.kana && typing.pending.is_empty() {
                // What the host pushes for this reading from now on is
                // for what is on screen.
                typing.revision = Some((connection, composition.revision));
            }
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
    /// more on a new one, so that a host restarted while the user paused
    /// costs no key.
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

    /// Makes `text` final and tells the engine; `teach` false: tells it
    /// only that the composition is over.
    fn commit_as(&mut self, text: String, teach: bool, engine: &mut dyn Engine, out: &mut Outcome) {
        self.commit_with(text, teach, None, engine, out);
    }

    /// [`Self::commit_as`], saying whether (and how) the user chose `text`.
    fn commit_with(
        &mut self,
        text: String,
        teach: bool,
        chosen: Option<Chosen>,
        engine: &mut dyn Engine,
        out: &mut Outcome,
    ) {
        if text.is_empty() {
            self.abandon(engine);
            out.changed = true;
            return;
        }
        out.add_commit(&text);
        self.tell_committed(&text, teach, chosen, engine);
    }

    /// Tells the engine that the composition ended with `text` in the
    /// document, and with `chosen` that the user chose it; with `teach`
    /// false, only that the composition is over. Best effort: the text is
    /// in the document either way.
    fn tell_committed(
        &mut self,
        text: &str,
        teach: bool,
        chosen: Option<Chosen>,
        engine: &mut dyn Engine,
    ) {
        let connection = engine.connection();
        // Whether the host has the reading this text was made from.
        let in_step = connection.is_some() && connection == self.synced;
        let commit = teach
            && match self.policy {
                Policy::Normal => true,
                // Only to a host that has been told to keep nothing of it.
                Policy::Private => in_step && connection.is_some_and(|id| self.is_secure(id)),
                Policy::Disabled => false,
            };
        let told = if commit {
            match chosen {
                Some(how) => engine.commit_chosen(text, how),
                None => engine.commit(text),
            }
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

/// Whether a commit of `typing` may teach the host, which is in step with
/// the machine on `synced`: not if it was reconverted and the host does
/// not know that.
fn teaches(typing: &Typing, synced: Option<u64>) -> bool {
    typing
        .source
        .as_ref()
        .is_none_or(|source| source.on_host && synced == Some(source.connection))
}

/// Candidate `index` of the page on screen becomes the focused
/// phrase's, the window closes and the next phrase gets the focus. An
/// index with nothing behind it does nothing.
fn pick_on_page(conversion: &mut Conversion, index: usize, out: &mut Outcome) {
    let last = conversion.segments.len().saturating_sub(1);
    if index < PAGE_SIZE
        && let Some(segment) = conversion.focused()
    {
        let index = segment.selected / PAGE_SIZE * PAGE_SIZE + index;
        if index < segment.len() {
            segment.selected = index;
            conversion.listing = None;
            conversion.focus = (conversion.focus + 1).min(last);
            conversion.touched = true;
            out.changed = true;
        }
    }
}

/// The first page of the list of the last phrase of `fixed`, and whether
/// the list may go on: from a host of protocol 8, which pages; else the
/// list a host of protocol 2 gives in one piece.
fn first_page(
    engine: &mut dyn Engine,
    fixed: &[FixedPhrase],
) -> Result<(Vec<String>, bool), EngineError> {
    match engine.phrase_page(fixed, 0, PHRASE_CANDIDATES) {
        Ok(page) => Ok((page.texts, page.more)),
        Err(EngineError::Unsupported) => engine
            .phrase_candidates(fixed, PHRASE_CANDIDATES)
            .map(|texts| (texts, false)),
        Err(error) => Err(error),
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
fn rewritten(action: Action, reading: &str, keys: &str, current: &str) -> String {
    let next = |spellings: Vec<String>| {
        let at = spellings.iter().position(|spelling| spelling == current);
        let index = at.map_or(0, |at| (at + 1) % spellings.len().max(1));
        spellings.get(index).cloned().unwrap_or_default()
    };
    // The kana keys keep the digits as they were shown while typing. The
    // block at the bottom of the list writes the same (`Form::write`).
    let shown = Form::Hiragana.write(reading, keys);
    match action {
        Action::ToKatakana => Form::Katakana.write(reading, keys),
        Action::ToHalfKatakana => to_half_width(reading),
        Action::ToFullAlphanumeric => next(
            letter_cases(keys)
                .iter()
                .map(|case| to_full_width_ascii(case))
                .collect(),
        ),
        Action::ToHalfAlphanumeric => next(letter_cases(keys)),
        // 無変換 steps through the kana: hiragana, katakana, half-width.
        Action::CycleKana => next(vec![
            shown.clone(),
            to_katakana(&shown),
            to_half_width(reading),
        ]),
        _ => shown,
    }
}

/// Makes a conversion the user has not worked on show the first candidate
/// of a pushed update. Returns whether anything changed.
///
/// An update carries a whole conversion and the words it is made of, not
/// phrases. A boundary between two phrases on screen stays if it is also
/// one between two words of the update; otherwise the phrases on both sides
/// become one. With an update that has no usable words the conversion
/// becomes a single phrase, which the user can still make shorter.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// What a key does with Microsoft IME's keys, written out without a
    /// table: the preset must give the same for every key, modifier and
    /// stage compared below.
    fn before_tables(stage: Stage, event: &KeyEvent, last: bool, engine_ok: bool) -> Input {
        use Action as A;
        let (shift, ctrl, alt) = (event.shift, event.ctrl, event.alt);
        match event.key {
            Key::Modifier | Key::Other => return Input::Pass,
            Key::ToggleMode if stage == Stage::Direct => return Input::Act(A::ImeOn),
            Key::ToggleMode | Key::ModeOff => return Input::Act(A::ImeOff),
            Key::ModeOn => return Input::Act(A::ImeOn),
            // The table leaves these to the application.
            Key::Function(_) | Key::Insert => return Input::Pass,
            _ => {}
        }
        if stage == Stage::Direct {
            return if event.key == Key::Convert && !ctrl && !alt {
                Input::Act(A::ImeOnReconvertSelection)
            } else {
                Input::Pass
            };
        }
        if alt {
            return Input::Pass;
        }
        // The letters that stand in for keys with Ctrl.
        let stand_in = match event.key {
            Key::Char(c) if ctrl && !shift => match c {
                'h' => Some(Key::Backspace),
                'm' => Some(Key::Enter),
                'u' => Some(Key::Hiragana),
                'i' => Some(Key::Katakana),
                'o' => Some(Key::HalfKatakana),
                'p' => Some(Key::FullAlphanumeric),
                't' => Some(Key::HalfAlphanumeric),
                _ => None,
            },
            _ => None,
        };
        let key = stand_in.unwrap_or(event.key);
        let form = |key: Key| match key {
            Key::Hiragana => Some(A::ToHiragana),
            Key::Katakana => Some(A::ToKatakana),
            Key::HalfKatakana => Some(A::ToHalfKatakana),
            Key::FullAlphanumeric => Some(A::ToFullAlphanumeric),
            Key::HalfAlphanumeric => Some(A::ToHalfAlphanumeric),
            Key::NonConvert => Some(A::CycleKana),
            _ => None,
        };
        match stage {
            Stage::Direct | Stage::Suggestion | Stage::Prediction => Input::Pass,
            Stage::Idle => match key {
                // (Not Ctrl+H, which stands in for Backspace while typing:
                // with nothing typed it is the application's shortcut.)
                Key::Backspace if ctrl && !shift && stand_in.is_none() && last => {
                    Input::Act(A::Undo)
                }
                Key::Char(c) if !ctrl && engine_ok => Input::Type(c, None),
                Key::Space if !ctrl && !shift && engine_ok => Input::Act(A::InsertSpace),
                // Reconversion of what is selected, or at the caret.
                Key::Convert if !ctrl && !shift && engine_ok => Input::Act(A::Reconvert),
                _ => Input::Pass,
            },
            Stage::Composing => {
                if stand_in.is_none() && ctrl && matches!(key, Key::Char(_) | Key::Space) {
                    return Input::Swallow;
                }
                match key {
                    Key::Char(c) => Input::Type(c, None),
                    Key::Backspace => Input::Act(A::Backspace),
                    Key::Delete => Input::Act(A::Delete),
                    Key::Left if !shift && !ctrl => Input::Act(A::CursorLeft),
                    Key::Right if !shift && !ctrl => Input::Act(A::CursorRight),
                    Key::Home if !shift && !ctrl => Input::Act(A::CursorHome),
                    Key::End if !shift && !ctrl => Input::Act(A::CursorEnd),
                    Key::Enter => Input::Act(A::Commit),
                    Key::Escape => Input::Act(A::Cancel),
                    Key::Space | Key::Convert => Input::Act(A::Convert),
                    key => form(key).map_or(Input::Swallow, Input::Act),
                }
            }
            Stage::Converting => {
                if stand_in.is_none() && ctrl && matches!(key, Key::Char(_) | Key::Space) {
                    return Input::Swallow;
                }
                match key {
                    Key::Space | Key::Convert if shift => Input::Act(A::ConvertPrev),
                    Key::Space | Key::Convert => Input::Act(A::ConvertNext),
                    Key::Tab if shift => Input::Act(A::CandidatePrev),
                    Key::Tab | Key::Down => Input::Act(A::CandidateNext),
                    Key::Up => Input::Act(A::CandidatePrev),
                    Key::PageDown => Input::Act(A::PageNext),
                    Key::PageUp => Input::Act(A::PagePrev),
                    Key::Left if shift => Input::Act(A::Shrink),
                    Key::Right if shift => Input::Act(A::Expand),
                    Key::Left => Input::Act(A::FocusLeft),
                    Key::Right => Input::Act(A::FocusRight),
                    Key::Home => Input::Act(A::FocusFirst),
                    Key::End => Input::Act(A::FocusLast),
                    Key::Enter => Input::Act(A::Commit),
                    Key::Escape => Input::Act(A::StepBack),
                    Key::Backspace => Input::Act(A::Cancel),
                    Key::Char(c) => Input::Type(c, None),
                    key => form(key).map_or(Input::Swallow, Input::Act),
                }
            }
        }
    }

    fn machine_at(stage: Stage, last: bool, engine_ok: bool) -> Machine {
        let mut machine = Machine::new(stage != Stage::Direct);
        // Set explicitly: it is not the default on macOS.
        machine.set_keymap(Preset::MsIme.keymap());
        machine.engine_ok = engine_ok;
        let typing = Typing {
            kana: "ね".to_string(),
            reading: "ね".to_string(),
            ..Typing::default()
        };
        machine.state = match stage {
            Stage::Direct | Stage::Idle => State::Idle,
            Stage::Composing | Stage::Suggestion | Stage::Prediction => State::Composing(typing),
            Stage::Converting => State::Converting(Conversion {
                segments: vec![Segment::new("ね".to_string(), "根".to_string())],
                typing,
                focus: 0,
                listing: None,
                touched: false,
                plain: false,
                awaiting: false,
                live: None,
            }),
        };
        if last {
            machine.last = Some(Last {
                text: "根".to_string(),
                state: State::Idle,
            });
        }
        machine
    }

    #[test]
    fn microsoft_imes_table_does_what_is_written_out_here() {
        let mut keys = vec![
            Key::Space,
            Key::Enter,
            Key::Escape,
            Key::Backspace,
            Key::Tab,
            Key::Delete,
            Key::Insert,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::PageUp,
            Key::PageDown,
            Key::Home,
            Key::End,
            Key::Convert,
            Key::NonConvert,
            Key::Hiragana,
            Key::Katakana,
            Key::HalfKatakana,
            Key::FullAlphanumeric,
            Key::HalfAlphanumeric,
            Key::Function(1),
            Key::Function(12),
            Key::ToggleMode,
            Key::ModeOn,
            Key::ModeOff,
            Key::Modifier,
            Key::Other,
        ];
        keys.extend("abhimoptuzsAZ019@[;-/ ".chars().map(Key::Char));
        let mut compared = 0;
        // The stages of the suggestion list are in tests/suggestions.rs.
        for stage in [
            Stage::Direct,
            Stage::Idle,
            Stage::Composing,
            Stage::Converting,
        ] {
            for (last, engine_ok) in [(false, true), (true, true), (false, false), (true, false)] {
                let machine = machine_at(stage, last, engine_ok);
                assert_eq!(machine.stage(), stage);
                for &key in &keys {
                    for bits in 0..8u8 {
                        let event = KeyEvent {
                            key,
                            shift: bits & 1 != 0,
                            ctrl: bits & 2 != 0,
                            alt: bits & 4 != 0,
                            kana: None,
                        };
                        // A letter with Ctrl arrives in lower case.
                        let event = match key {
                            Key::Char(c) if event.ctrl && !event.alt => KeyEvent {
                                key: Key::Char(c.to_ascii_lowercase()),
                                ..event
                            },
                            _ => event,
                        };
                        // Not compared, but tested in tests/modes.rs: with
                        // nothing typed, 無変換 cycles the kana modes and
                        // Shift+無変換 the alphanumeric widths (from direct
                        // input too), as Microsoft documents its key
                        // template.
                        let nonconvert = key == Key::NonConvert && !event.ctrl && !event.alt;
                        if nonconvert
                            && (stage == Stage::Idle || (stage == Stage::Direct && event.shift))
                        {
                            continue;
                        }
                        // Nor these, as in that template: ImeOn (あ) is
                        // hiragana, and Shift, Ctrl and Alt with ImeOn or
                        // ImeOff have actions of their own.
                        if matches!(key, Key::ModeOn | Key::ModeOff)
                            && (key == Key::ModeOn || event.shift || event.ctrl || event.alt)
                        {
                            continue;
                        }
                        // Nor Tab and Shift+Tab, which select from the
                        // list of suggestions and do nothing without one
                        // (tests/suggestions.rs).
                        if key == Key::Tab && stage == Stage::Composing && !event.ctrl && !event.alt
                        {
                            continue;
                        }
                        assert_eq!(
                            machine.decide(&event),
                            before_tables(stage, &event, last, engine_ok),
                            "{stage:?} {event:?} last={last} engine={engine_ok}"
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert!(compared > 4000);
    }
}
