//! The tsubame IPC protocol, versions 1 to 13: message types and limits.
//!
//! The normative description is `docs/ipc-protocol.md`; this module and
//! [`codec`] are its implementation. Everything here is plain data and safe
//! code with no I/O, so the decoder can be fuzzed in isolation.
//!
//! # Typed text never appears in `Debug` output
//!
//! Requests carry what the user types and replies carry what it converts to.
//! The `Debug` implementations of every type in this module print the *size*
//! of such text, never the text, in every build profile. A stray `{:?}` in a
//! log line therefore cannot turn the host or a frontend into a keylogger.

pub mod codec;
pub mod frame;

use std::fmt;

/// Protocol version this build speaks by default.
pub const PROTOCOL_VERSION: u16 = 13;
/// The first protocol version whose [`DisplayPiece`] may be
/// [`DisplayPiece::unsure`]: the host sets the flag only on a connection
/// that agreed on this version or a later one.
pub const UNSURE_VERSION: u16 = 10;
/// The first protocol version whose [`DisplayPiece`] may be
/// [`DisplayPiece::model_changed`], as for [`UNSURE_VERSION`].
pub const MODEL_CHANGED_VERSION: u16 = 11;
/// The first protocol version with [`Request::CommitChosen`].
pub const CHOSEN_VERSION: u16 = 12;
/// The first protocol version whose [`Status`] may carry the host's
/// [`Protections`]: the host sends them only on a connection that agreed on
/// this version or a later one.
pub const PROTECTIONS_VERSION: u16 = 13;
/// Oldest protocol version this build still speaks.
pub const MIN_PROTOCOL_VERSION: u16 = 1;
/// First bytes of the `Hello` payload; lets either side reject a peer that is
/// not speaking this protocol at all.
pub const HELLO_MAGIC: [u8; 4] = *b"TSBM";

/// Bytes of the length prefix in front of every frame.
pub const FRAME_HEADER_LEN: usize = 4;
/// Largest frame body, in bytes, in either direction.
pub const MAX_FRAME_LEN: usize = 65_536;
/// Smallest frame body: message type (1 byte) and sequence number (4 bytes).
pub const MIN_FRAME_LEN: usize = 5;

/// Longest `keys` of one [`Request::Input`], in bytes.
pub const MAX_KEYS_BYTES: usize = 64;
/// Longest reading of a composition, in bytes of UTF-8 (about 1300 kana).
pub const MAX_READING_BYTES: usize = 4096;
/// Longest left context, in bytes.
pub const MAX_CONTEXT_BYTES: usize = 4096;
/// Longest prefix constraint, in bytes.
pub const MAX_PREFIX_BYTES: usize = 4096;
/// Longest committed text, in bytes.
pub const MAX_COMMIT_BYTES: usize = 16_384;
/// Longest romaji table sent as a setting, in bytes.
pub const MAX_ROMAJI_TABLE_BYTES: usize = 49_152;
/// Most candidates in one message.
pub const MAX_CANDIDATES: usize = 64;
/// Most candidates one list of a phrase holds over all its pages
/// ([`Request::PhrasePage`], protocol 8): sixteen messages. Every single
/// kanji of every reading in Mozc's table fits, the most demanding reading
/// needing 722 places.
pub const MAX_LISTED: usize = 1024;
/// Most segments in one candidate.
pub const MAX_SEGMENTS: usize = 1024;
/// Longest single string in a message from the host, in bytes.
pub const MAX_TEXT_BYTES: usize = 32_768;
/// Longest version string in a status reply, in bytes.
pub const MAX_VERSION_BYTES: usize = 32;
/// Longest model name in a neural status reply, in bytes.
pub const MAX_MODEL_NAME_BYTES: usize = 64;
/// Longest description of the model runtime in a neural status reply, in
/// bytes.
pub const MAX_RUNTIME_BYTES: usize = 255;

/// Most phrases in one message.
pub const MAX_PHRASES: usize = 1024;
/// Longest reading, word or comment of a user-dictionary entry, in bytes.
pub const MAX_ENTRY_FIELD_BYTES: usize = 300;
/// Longest part-of-speech name of a user-dictionary entry, in bytes.
pub const MAX_ENTRY_POS_BYTES: usize = 64;
/// Most user-dictionary entries in one message.
pub const MAX_ENTRIES_PER_MESSAGE: usize = 1024;
/// Maximum length of the text of a [`Request::Reconvert`], in bytes.
pub const MAX_RECONVERT_BYTES: usize = 4096;
/// Maximum length of the text of a [`Request::Reconvert`], in characters:
/// the offsets in it are 16-bit.
pub const MAX_RECONVERT_CHARS: usize = 2048;
/// Longest name of a user setting (protocol 5).
pub const MAX_SETTING_NAME_BYTES: usize = 64;
/// Longest value of a user setting (protocol 5): a table fits.
pub const MAX_SETTING_VALUE_BYTES: usize = 49_152;
/// Most suggestions in one message (protocol 6).
pub const MAX_SUGGESTIONS: usize = 16;
/// Longest reading or text of a suggestion, in bytes (protocol 6).
pub const MAX_SUGGESTION_BYTES: usize = 1024;
/// Most pairs in one page of what was learned or committed (protocol 9:
/// [`Request::ListLessons`], [`Request::ListHistory`]).
pub const MAX_PAGE_ITEMS: usize = 1024;
/// Longest reading, spelling or text of a pair in such a page, and of a
/// pair to forget, in bytes (protocol 9). The host keeps none longer than
/// 192.
pub const MAX_LISTED_BYTES: usize = 256;
/// Longest search that narrows such a page, in bytes (protocol 9).
pub const MAX_SEARCH_BYTES: usize = 256;

/// Longest display policy in [`LiveStatus`], in bytes: the longest the
/// setting takes ([`crate::settings::MAX_LIVE_POLICY_BYTES`]).
pub const MAX_POLICY_BYTES: usize = crate::settings::MAX_LIVE_POLICY_BYTES;
/// Most pieces in one [`Display`]. A piece is at least one character of a
/// reading of at most [`MAX_READING_BYTES`].
pub const MAX_PIECES: usize = MAX_READING_BYTES;

/// Sequence number of messages the host sends without being asked.
pub const PUSH_SEQ: u32 = 0;

/// How many candidates a request wants back, and in how much detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Want {
    /// Number of candidates, at most [`MAX_CANDIDATES`]. Zero means none.
    pub candidates: u8,
    /// Whether each candidate should list the words it is made of.
    pub segments: bool,
}

impl Want {
    /// No candidates at all.
    pub const NONE: Want = Want {
        candidates: 0,
        segments: false,
    };

    /// The single best candidate, without segments.
    pub const BEST: Want = Want {
        candidates: 1,
        segments: false,
    };

    /// `n` candidates without segments.
    pub const fn top(n: u8) -> Want {
        Want {
            candidates: n,
            segments: false,
        }
    }

    /// The same number of candidates, with segments.
    pub const fn with_segments(mut self) -> Want {
        self.segments = true;
        self
    }
}

/// A per-connection setting. Settings never affect other connections.
#[derive(Clone, PartialEq, Eq)]
pub enum Setting {
    /// Whether, and with how many candidates, the host should push
    /// [`Update`]s for this connection. Off (`Want::NONE`) by default.
    LateUpdates(Want),
    /// Replaces the romaji table of this connection (tab-separated
    /// `input<TAB>output[<TAB>pending]` lines). An empty string restores the
    /// built-in table. The current composition is cleared.
    RomajiTable(String),
    /// Protocol 2. Whether this connection is in a place whose text must not
    /// be kept: a password field, a private browsing window. While set,
    /// nothing committed on this connection is learned from, and the host
    /// keeps nothing of it. Off by default.
    SecureInput(bool),
    /// Protocol 6. How many suggestions this frontend can show while the
    /// user types, at most [`MAX_SUGGESTIONS`]; 0 (the default) for none.
    /// The host sends at most this many, and fewer, or none, as the user's
    /// settings say (`suggest.*` in [`crate::settings`]).
    Suggestions(u8),
}

impl fmt::Debug for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Setting::LateUpdates(want) => f.debug_tuple("LateUpdates").field(want).finish(),
            Setting::RomajiTable(table) => {
                f.debug_tuple("RomajiTable").field(&Size(table)).finish()
            }
            Setting::SecureInput(on) => f.debug_tuple("SecureInput").field(on).finish(),
            Setting::Suggestions(count) => f.debug_tuple("Suggestions").field(count).finish(),
        }
    }
}

/// How the user chose the text of a [`Request::CommitChosen`] (protocol 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chosen {
    /// From the candidate list, or from a phrase's candidates.
    List,
    /// With a key that converts the whole composition or a phrase: to
    /// hiragana, katakana or Latin letters, full or half width (F6–F10 and
    /// the like).
    Key,
}

impl Chosen {
    /// The byte on the wire.
    pub fn code(self) -> u8 {
        match self {
            Chosen::List => 1,
            Chosen::Key => 2,
        }
    }

    /// The value of a byte from the wire, if it is one.
    pub fn from_code(code: u8) -> Option<Chosen> {
        match code {
            1 => Some(Chosen::List),
            2 => Some(Chosen::Key),
            _ => None,
        }
    }
}

/// A message from a frontend to the host. Every request gets exactly one
/// reply with the same sequence number.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Must be the first message on a connection. Offers the range of
    /// protocol versions the client speaks.
    Hello {
        /// Oldest version the client speaks.
        min_version: u16,
        /// Newest version the client speaks.
        max_version: u16,
    },
    /// Asks for the host's state. Replied to with [`Reply::Status`].
    Status,
    /// Feeds typed keys through the romaji composer.
    Input {
        /// One or more typed characters; no control characters.
        keys: String,
        /// Candidates to return for the new reading.
        want: Want,
    },
    /// Deletes the last pending key, or the last kana.
    Backspace {
        /// Candidates to return for the new reading.
        want: Want,
    },
    /// Replaces the reading directly, bypassing the romaji composer (kana
    /// keyboards, reconversion of existing text).
    SetReading {
        /// The new reading, in hiragana.
        reading: String,
        /// Candidates to return for the new reading.
        want: Want,
    },
    /// Asks for candidates for the current reading without changing it.
    Candidates {
        /// How many, and whether with segments.
        want: Want,
        /// If non-empty, only candidates whose text starts with this.
        prefix: String,
    },
    /// The frontend committed `text` for the current composition. Ends the
    /// composition and appends `text` to the left context.
    Commit {
        /// What was inserted into the application.
        text: String,
    },
    /// Protocol 12. [`Request::Commit`], for a text the user chose rather
    /// than accepted: from the candidate list or a phrase's candidates, or
    /// with a conversion key (F6–F10 and the like). The host learns from it
    /// as from a commit, and counts it as a choice of the user's, which is
    /// what lets a lesson hold against the neural lane once it has been made
    /// twice. Replied to with [`Reply::Ack`].
    CommitChosen {
        /// What was inserted into the application.
        text: String,
        /// How the user chose it.
        how: Chosen,
    },
    /// The composition was abandoned. Ends it; the left context is kept.
    Cancel,
    /// Sets the text before the cursor.
    SetLeftContext {
        /// The text; the host keeps at most the last [`MAX_CONTEXT_BYTES`].
        text: String,
    },
    /// Changes a setting of this connection.
    Configure(Setting),
    /// Protocol 2. Takes back the last [`Request::Commit`] of this
    /// connection: what it taught is unlearned and the left context is what
    /// it was before. For when the user deletes what they just committed.
    UndoCommit,
    /// Protocol 2. Asks for the current reading as phrases (文節), the first
    /// ones as the user fixed them. Replied to with [`Reply::Phrases`].
    Phrases {
        /// The phrases whose extent, and possibly spelling, are decided.
        fixed: Vec<FixedPhrase>,
    },
    /// Protocol 2. Asks for ways to write the last phrase of `fixed`, given
    /// the ones before it. Replied to with [`Reply::Texts`].
    PhraseCandidates {
        /// The phrases up to and including the one asked about.
        fixed: Vec<FixedPhrase>,
        /// How many candidates, at most [`MAX_CANDIDATES`].
        count: u8,
    },
    /// Protocol 2. Asks what the host keeps for the user. Replied to with
    /// [`Reply::UserData`].
    UserData,
    /// Protocol 2. Switches learning on or off, for every connection of
    /// this host. Off means nothing is learned and nothing learned is
    /// applied; what was learned is kept.
    SetLearning {
        /// The new state.
        on: bool,
    },
    /// Protocol 2. Forgets everything that was learned, for every
    /// connection of this host, and deletes it from disk.
    ClearLearning,
    /// Protocol 2. Adds an entry to the user dictionary. Replied to with
    /// [`Reply::Count`]: 1, or 0 if the entry was already there.
    AddEntry(UserEntry),
    /// Protocol 2. Removes every user-dictionary entry with this reading
    /// and word. Replied to with [`Reply::Count`]: how many there were.
    RemoveEntry {
        /// The entry's reading.
        reading: String,
        /// The entry's word.
        word: String,
    },
    /// Protocol 2. Asks for the user dictionary from entry `start` on.
    /// Replied to with [`Reply::Entries`], which holds as many entries as
    /// fit in a frame.
    ListEntries {
        /// Index of the first entry wanted.
        start: u32,
    },
    /// Protocol 3. Asks about the host's neural lane: whether it runs, and
    /// if not, why not. Replied to with [`Reply::NeuralStatus`].
    NeuralStatus,
    /// Protocol 7. Asks what a live composition that starts now gets: the
    /// user's settings as the host reads them (they are settings of
    /// [`crate::settings`]: `live`, `live.preset`, `live.policy`), and
    /// the time constants after adapting. Replied to with
    /// [`Reply::LiveStatus`].
    LiveStatus,
    /// Protocol 7. Changes the composition at the caret, which the host
    /// keeps. Replied to with [`Reply::Display`]: what to show.
    Edit(Edit),
    /// Protocol 7. The user decided how the start of the composition is
    /// written: these phrases, from its first character, each with its
    /// text. Nothing automatic changes them afterwards. Replied to with
    /// [`Reply::Display`].
    Decide {
        /// The phrases; every one has a text.
        fixed: Vec<FixedPhrase>,
    },
    /// Protocol 7. The user opened (`on`) or closed the candidate list of a
    /// live conversion: while it is open nothing automatic changes the
    /// display. Replied to with [`Reply::Display`].
    Converting {
        /// Whether the list is open.
        on: bool,
    },
    /// Protocol 4. Makes text that is already in the document the
    /// composition again (再変換), in place of whatever composition there
    /// was. Replied to with [`Reply::Reconversion`].
    ///
    /// `text` is a stretch of one line of the document, no control
    /// characters, and `start..end` a range of its characters: the
    /// selection, or, if empty, the caret. A selection is reconverted as it
    /// is; at a caret the host chooses the phrase there. The text before
    /// the range is the left context.
    Reconvert {
        /// The selection with what surrounds it on its line.
        text: String,
        /// Where the selection starts, in characters of `text`.
        start: u16,
        /// Where it ends; `start` for a caret.
        end: u16,
    },
    /// Protocol 5. Asks for a setting of the user's (see
    /// [`crate::settings`]). Replied to with [`Reply::Setting`].
    GetSetting {
        /// The setting's name: printable ASCII.
        name: String,
    },
    /// Protocol 5. Changes a setting of the user's, for every connection
    /// of this host, and saves it. An empty value goes back to the
    /// default. Replied to with [`Reply::Ack`].
    SetSetting {
        /// The setting's name: printable ASCII.
        name: String,
        /// The new value.
        value: String,
    },
    /// Protocol 6. Takes a suggestion off the list (Shift+Delete on it):
    /// removes `text` for `reading` from the user's input history, and if a
    /// dictionary offers it too, does not suggest it from there any more
    /// ([`SUGGEST_HIDDEN`](crate::settings::SUGGEST_HIDDEN)). Conversions
    /// and the user dictionary stay as they are. Replied to with
    /// [`Reply::Count`]: 1 if it was suggested or is off already, 0 if
    /// nothing suggests it.
    ///
    /// A host of version 0.5.5 or before knows the input history only, and
    /// answers 0 for a word that came from a dictionary.
    ForgetSuggestion {
        /// The suggestion's reading.
        reading: String,
        /// The suggestion's text.
        text: String,
    },
    /// Protocol 6. Asks for the size of the input history. Replied to with
    /// [`Reply::Suggestions`]. The suggestion settings are settings of the
    /// user's like any other ([`Request::GetSetting`]).
    SuggestionStatus,
    /// Protocol 6. Forgets the whole input history, in memory and on disk.
    /// Replied to with [`Reply::Ack`].
    ClearHistory,
    /// Protocol 8. One page of the ways to write the last phrase of
    /// `fixed`, as [`Request::PhraseCandidates`] lists them, from the
    /// `start`th on. Replied to with [`Reply::TextPage`].
    ///
    /// With `start` 0 the page is what `PhraseCandidates` with the same
    /// `count` returns, at the same cost, and the host keeps it as the
    /// start of the connection's list. With `start` above 0 it continues
    /// that list, if it is the list of the same `fixed` at the same
    /// revision: the first page as it was sent, then the rest of the
    /// phrase's candidates in their order, each once, [`MAX_LISTED`] at
    /// most. Otherwise (another phrase, a reading that changed, a host that
    /// was restarted) the reply is the first page of a new list, with
    /// `start` 0.
    PhrasePage {
        /// The phrases up to and including the one asked about.
        fixed: Vec<FixedPhrase>,
        /// Index of the first candidate wanted; below [`MAX_LISTED`].
        start: u16,
        /// How many, 1 to [`MAX_CANDIDATES`].
        count: u8,
    },
    /// Protocol 9. One page of what was learned, of one kind: the pairs
    /// whose reading or spelling contains `search` (every pair if it is
    /// empty), the most recently used first, from the `start`th. Replied to
    /// with [`Reply::Lessons`]. For the user's own eyes (the settings
    /// program); a sandboxed connection is refused it.
    ListLessons {
        /// Which lessons.
        kind: LessonKind,
        /// Narrows the list; at most [`MAX_SEARCH_BYTES`].
        search: String,
        /// Index of the first pair wanted.
        start: u32,
        /// How many at most, up to [`MAX_PAGE_ITEMS`]; the host sends
        /// fewer if they would not fit in a frame. 0 asks for the total
        /// alone.
        count: u16,
    },
    /// Protocol 9. Forgets what was learned about writing `reading` as
    /// `surface` (a learned word included), in memory at once and on disk
    /// at the next save. Replied to with [`Reply::Count`]: 1, or 0 if
    /// nothing was learned about the pair.
    ForgetLesson {
        /// The pair's reading; 1 to [`MAX_LISTED_BYTES`].
        reading: String,
        /// The pair's spelling; 1 to [`MAX_LISTED_BYTES`].
        surface: String,
    },
    /// Protocol 9. One page of the input history: the pairs whose reading
    /// or text contains `search`, the most recently used first, from the
    /// `start`th. Replied to with [`Reply::History`]. One pair is forgotten
    /// with [`Request::ForgetSuggestion`].
    ListHistory {
        /// Narrows the list; at most [`MAX_SEARCH_BYTES`].
        search: String,
        /// Index of the first pair wanted.
        start: u32,
        /// How many at most, up to [`MAX_PAGE_ITEMS`]; 0 asks for the
        /// total alone.
        count: u16,
    },
}

/// Which of the lessons [`Request::ListLessons`] lists (protocol 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LessonKind {
    /// What commits taught about spellings the dictionaries have: one the
    /// user chose (a negative weight), or one the user chose another
    /// spelling over (positive).
    Spellings,
    /// Words learned from commits that no dictionary has.
    Words,
}

/// What Enter does while part of a live conversion is still shown as
/// typed: the setting `live.enter`, which the frontend acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnterMode {
    /// Commit what is on screen.
    Shown,
    /// Convert what is still kana, and commit the result.
    Convert,
    /// Convert what is still kana and show it; a second Enter commits. If
    /// converting changed nothing, the first Enter commits. The default.
    #[default]
    Twice,
}

impl EnterMode {
    /// Every mode, the default first.
    pub const ALL: [EnterMode; 3] = [EnterMode::Twice, EnterMode::Shown, EnterMode::Convert];

    /// The mode's name in settings and on the command line.
    pub fn name(self) -> &'static str {
        match self {
            EnterMode::Shown => "shown",
            EnterMode::Convert => "convert",
            EnterMode::Twice => "twice",
        }
    }

    /// The mode called `name`.
    pub fn from_name(name: &str) -> Option<EnterMode> {
        EnterMode::ALL.into_iter().find(|mode| mode.name() == name)
    }
}

/// Protocol 7. The reply to [`Request::LiveStatus`]: what a live
/// composition that starts now gets on this host.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LiveStatus {
    /// Whether it is live: the setting `live`.
    pub enabled: bool,
    /// The display policy it gets, before adapting: `live.policy` if it is
    /// set and parses, else `live.preset`. Printable ASCII, at most
    /// [`MAX_POLICY_BYTES`].
    pub policy: String,
    /// How long a word waits for the model in a composition that starts
    /// now, in milliseconds, after adapting to how fast the model has
    /// answered; 0 if it does not wait or live conversion is off.
    pub patience_millis: u32,
    /// How long without a key counts as a pause, in milliseconds, after
    /// adapting to how fast the user types; 0 if live conversion is off.
    pub pause_millis: u32,
    /// How many answers of the model the adaptation has measured.
    pub answers: u16,
    /// How many gaps between keys it has measured.
    pub gaps: u16,
}

/// Protocol 7. A change of the composition at the caret ([`Request::Edit`]).
///
/// The host keeps the reading and the caret: the kana before the caret, the
/// keys there that are not kana yet, and the kana after it. Positions count
/// characters of the reading (kana before and after the caret, pending keys
/// not included).
#[derive(Clone, PartialEq, Eq)]
pub enum Edit {
    /// Typed keys, at the caret. The same rules as [`Request::Input`].
    Insert(String),
    /// Deletes the last pending key, or else the kana before the caret.
    Backspace,
    /// Deletes the kana after the caret. Pending keys are settled first.
    Delete,
    /// Moves the caret to this position (clamped to the reading). Pending
    /// keys are settled first: what makes no kana stays in the reading as
    /// typed.
    Caret(u16),
    /// Replaces the reading, bypassing the romaji composer, and puts the
    /// caret at this position (kana keyboards, reconversion, a frontend
    /// that reconnects).
    SetReading {
        /// The new reading.
        reading: String,
        /// Where the caret goes.
        caret: u16,
    },
    /// The user wants the conversion now: everything held back is shown
    /// converted, until the next key.
    Flush,
}

impl fmt::Debug for Edit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Edit::Insert(keys) => f.debug_tuple("Insert").field(&Size(keys)).finish(),
            Edit::Backspace => f.write_str("Backspace"),
            Edit::Delete => f.write_str("Delete"),
            Edit::Caret(to) => f.debug_tuple("Caret").field(to).finish(),
            Edit::SetReading { reading, caret } => f
                .debug_struct("SetReading")
                .field("reading", &Size(reading))
                .field("caret", caret)
                .finish(),
            Edit::Flush => f.write_str("Flush"),
        }
    }
}

/// Protocol 7. How a piece of a [`Display`] is shown, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceState {
    /// As typed: the text is the reading.
    Kana,
    /// The dictionary's conversion; the model has not confirmed it.
    Draft,
    /// The model agreed with it.
    Verified,
    /// The user decided it.
    Manual,
}

/// Protocol 7. One piece of a [`Display`]: a stretch of the reading and
/// what to show for it.
#[derive(Clone, PartialEq, Eq)]
pub struct DisplayPiece {
    /// Characters of the reading it covers; at least 1.
    pub chars: u16,
    /// See [`PieceState`].
    pub state: PieceState,
    /// Nothing automatic changes it any more: decided by hand, or frozen.
    pub settled: bool,
    /// Protocol 10. The language model was unsure of it: the frontend
    /// marks it. Only ever set on a converted piece, and only on a
    /// connection of protocol 10 or later ([`UNSURE_VERSION`]).
    pub unsure: bool,
    /// Protocol 11. The language model changed it: the dictionary's own
    /// conversion wrote this part of the reading otherwise, and the
    /// frontend marks it. Only ever set on a piece the model verified
    /// ([`PieceState::Verified`]), and only on a connection of protocol 11
    /// or later ([`MODEL_CHANGED_VERSION`]).
    pub model_changed: bool,
    /// What to show.
    pub text: String,
}

impl fmt::Debug for DisplayPiece {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DisplayPiece")
            .field("chars", &self.chars)
            .field("state", &self.state)
            .field("settled", &self.settled)
            .field("unsure", &self.unsure)
            .field("model_changed", &self.model_changed)
            .field("text", &Size(&self.text))
            .finish()
    }
}

/// Protocol 7. What to show for the composition: the reply to the requests
/// of protocol 7 that touch it, and pushed (sequence number [`PUSH_SEQ`])
/// when the display changes without a key. A frontend shows a pushed one
/// only if its revision is the current one.
///
/// The pieces cover the reading in order; the pending keys are shown at the
/// caret, which lies between two pieces or inside a piece shown as kana.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Display {
    /// The revision of the reading.
    pub revision: u32,
    /// Whether live conversion is on for this composition. Off, the reading
    /// is shown as typed, in one piece.
    pub live: bool,
    /// The display is not what the previous one for this composition was.
    pub changed: bool,
    /// The display may still change without a key: the host will push it.
    pub more: bool,
    /// The whole reading, before and after the caret, pending keys not
    /// included.
    pub reading: String,
    /// Characters of `reading` before the caret.
    pub caret: u16,
    /// Keys at the caret that are not kana yet.
    pub pending: String,
    /// The display, piece by piece.
    pub pieces: Vec<DisplayPiece>,
    /// What the user may be about to type, as a [`Composition`] of the
    /// same reading would carry it ([`Composition::suggestions`]); only
    /// while the caret is at the end. Empty unless the connection asked
    /// for suggestions.
    pub suggestions: Vec<Suggestion>,
}

impl Display {
    /// The text shown, without the pending keys.
    pub fn text(&self) -> String {
        self.pieces
            .iter()
            .map(|piece| piece.text.as_str())
            .collect()
    }

    /// The reading before the caret, and after it.
    pub fn split_reading(&self) -> (&str, &str) {
        let at = self
            .reading
            .char_indices()
            .nth(usize::from(self.caret))
            .map_or(self.reading.len(), |(at, _)| at);
        self.reading.split_at(at)
    }
}

impl fmt::Debug for Display {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Display")
            .field("revision", &self.revision)
            .field("live", &self.live)
            .field("changed", &self.changed)
            .field("more", &self.more)
            .field("reading", &Size(&self.reading))
            .field("caret", &self.caret)
            .field("pending", &Size(&self.pending))
            .field("pieces", &self.pieces)
            .field("suggestions", &self.suggestions)
            .finish()
    }
}

/// What [`Request::Input`] carries for a symbol key typed in Japanese
/// input: the symbol's full-width form, as frontends show it. `None` for
/// everything that goes as it is: letters, digits, and the keys every
/// romaji table has its own rule for (`-` `,` `.` `[` `]` `/` `~`, which
/// become `ー` `、` `。` `「` `」` `・` `〜`).
///
/// Frontends send keys this way, and the host reads a user's romaji table,
/// which is written with the keys as they are pressed, through it: a rule
/// for `t'i` is one for `t’i`.
#[inline]
pub fn input_symbol(key: char) -> Option<char> {
    match key {
        '-' | ',' | '.' | '[' | ']' | '/' | '~' => None,
        // What the key in that place types on a Japanese keyboard, and
        // what the quotes look like in Japanese text.
        '\\' => Some('￥'),
        '\'' => Some('’'),
        '"' => Some('”'),
        c if c.is_ascii_punctuation() => char::from_u32(c as u32 + 0xFEE0),
        _ => None,
    }
}

impl Request {
    /// Whether the request changes the reading of the composition, so that
    /// the reply starts a new revision. The requests of protocols 4 and 7 that
    /// touch a composition all start one, also those that change only what
    /// is shown: a display pushed before them must not be taken for one
    /// after.
    pub fn changes_reading(&self) -> bool {
        matches!(
            self,
            Request::Input { .. }
                | Request::Backspace { .. }
                | Request::SetReading { .. }
                | Request::Commit { .. }
                | Request::CommitChosen { .. }
                | Request::Cancel
                | Request::Configure(Setting::RomajiTable(_))
                | Request::Edit(_)
                | Request::Decide { .. }
                | Request::Converting { .. }
                | Request::Reconvert { .. }
        )
    }

    /// The oldest protocol version that has this request.
    pub fn min_version(&self) -> u16 {
        match self {
            Request::Hello { .. }
            | Request::Status
            | Request::Input { .. }
            | Request::Backspace { .. }
            | Request::SetReading { .. }
            | Request::Candidates { .. }
            | Request::Commit { .. }
            | Request::Cancel
            | Request::SetLeftContext { .. }
            | Request::Configure(Setting::LateUpdates(_) | Setting::RomajiTable(_)) => 1,
            Request::Configure(Setting::SecureInput(_))
            | Request::UndoCommit
            | Request::Phrases { .. }
            | Request::PhraseCandidates { .. }
            | Request::UserData
            | Request::SetLearning { .. }
            | Request::ClearLearning
            | Request::AddEntry(_)
            | Request::RemoveEntry { .. }
            | Request::ListEntries { .. } => 2,
            Request::NeuralStatus => 3,
            Request::LiveStatus
            | Request::Edit(_)
            | Request::Decide { .. }
            | Request::Converting { .. } => 7,
            Request::Reconvert { .. } => 4,
            Request::GetSetting { .. } | Request::SetSetting { .. } => 5,
            Request::Configure(Setting::Suggestions(_))
            | Request::ForgetSuggestion { .. }
            | Request::SuggestionStatus
            | Request::ClearHistory => 6,
            Request::PhrasePage { .. } => 8,
            Request::ListLessons { .. }
            | Request::ForgetLesson { .. }
            | Request::ListHistory { .. } => 9,
            Request::CommitChosen { .. } => CHOSEN_VERSION,
        }
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Request::Hello {
                min_version,
                max_version,
            } => f
                .debug_struct("Hello")
                .field("min_version", min_version)
                .field("max_version", max_version)
                .finish(),
            Request::Status => f.write_str("Status"),
            Request::Input { keys, want } => f
                .debug_struct("Input")
                .field("keys", &Size(keys))
                .field("want", want)
                .finish(),
            Request::Backspace { want } => f.debug_struct("Backspace").field("want", want).finish(),
            Request::SetReading { reading, want } => f
                .debug_struct("SetReading")
                .field("reading", &Size(reading))
                .field("want", want)
                .finish(),
            Request::Candidates { want, prefix } => f
                .debug_struct("Candidates")
                .field("want", want)
                .field("prefix", &Size(prefix))
                .finish(),
            Request::CommitChosen { text, how } => f
                .debug_struct("CommitChosen")
                .field("text", &Size(text))
                .field("how", how)
                .finish(),
            Request::Commit { text } => {
                f.debug_struct("Commit").field("text", &Size(text)).finish()
            }
            Request::Cancel => f.write_str("Cancel"),
            Request::SetLeftContext { text } => f
                .debug_struct("SetLeftContext")
                .field("text", &Size(text))
                .finish(),
            Request::Configure(setting) => f.debug_tuple("Configure").field(setting).finish(),
            Request::UndoCommit => f.write_str("UndoCommit"),
            Request::Phrases { fixed } => f.debug_struct("Phrases").field("fixed", fixed).finish(),
            Request::PhraseCandidates { fixed, count } => f
                .debug_struct("PhraseCandidates")
                .field("fixed", fixed)
                .field("count", count)
                .finish(),
            Request::UserData => f.write_str("UserData"),
            Request::NeuralStatus => f.write_str("NeuralStatus"),
            Request::SetLearning { on } => f.debug_struct("SetLearning").field("on", on).finish(),
            Request::ClearLearning => f.write_str("ClearLearning"),
            Request::AddEntry(entry) => f.debug_tuple("AddEntry").field(entry).finish(),
            Request::RemoveEntry { reading, word } => f
                .debug_struct("RemoveEntry")
                .field("reading", &Size(reading))
                .field("word", &Size(word))
                .finish(),
            Request::ListEntries { start } => {
                f.debug_struct("ListEntries").field("start", start).finish()
            }
            Request::LiveStatus => f.write_str("LiveStatus"),
            Request::Edit(edit) => f.debug_tuple("Edit").field(edit).finish(),
            Request::Decide { fixed } => f.debug_struct("Decide").field("fixed", fixed).finish(),
            Request::Converting { on } => f.debug_struct("Converting").field("on", on).finish(),
            Request::Reconvert { text, start, end } => f
                .debug_struct("Reconvert")
                .field("text", &Size(text))
                .field("start", start)
                .field("end", end)
                .finish(),
            Request::GetSetting { name } => {
                f.debug_struct("GetSetting").field("name", name).finish()
            }
            Request::SetSetting { name, value } => f
                .debug_struct("SetSetting")
                .field("name", name)
                .field("value", &Size(value))
                .finish(),
            Request::ForgetSuggestion { reading, text } => f
                .debug_struct("ForgetSuggestion")
                .field("reading", &Size(reading))
                .field("text", &Size(text))
                .finish(),
            Request::SuggestionStatus => f.write_str("SuggestionStatus"),
            Request::ClearHistory => f.write_str("ClearHistory"),
            Request::PhrasePage {
                fixed,
                start,
                count,
            } => f
                .debug_struct("PhrasePage")
                .field("fixed", fixed)
                .field("start", start)
                .field("count", count)
                .finish(),
            Request::ListLessons {
                kind,
                search,
                start,
                count,
            } => f
                .debug_struct("ListLessons")
                .field("kind", kind)
                .field("search", &Size(search))
                .field("start", start)
                .field("count", count)
                .finish(),
            Request::ForgetLesson { reading, surface } => f
                .debug_struct("ForgetLesson")
                .field("reading", &Size(reading))
                .field("surface", &Size(surface))
                .finish(),
            Request::ListHistory {
                search,
                start,
                count,
            } => f
                .debug_struct("ListHistory")
                .field("search", &Size(search))
                .field("start", start)
                .field("count", count)
                .finish(),
        }
    }
}

/// A phrase whose extent the user has decided (protocol 2).
#[derive(Clone, PartialEq, Eq)]
pub struct FixedPhrase {
    /// Length of the phrase in characters of the reading; at least 1.
    pub chars: u16,
    /// How the phrase is written, if the user has decided that too. Only
    /// the leading phrases of a list can have one.
    pub text: Option<String>,
}

impl fmt::Debug for FixedPhrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FixedPhrase")
            .field("chars", &self.chars)
            .field("text", &self.text.as_deref().map(Size))
            .finish()
    }
}

/// One phrase (文節) of a conversion (protocol 2).
#[derive(Clone, PartialEq, Eq)]
pub struct Phrase {
    /// The part of the reading the phrase covers.
    pub reading: String,
    /// How the phrase is written.
    pub text: String,
}

impl fmt::Debug for Phrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Phrase")
            .field("reading", &Size(&self.reading))
            .field("text", &Size(&self.text))
            .finish()
    }
}

/// The reply to [`Request::Phrases`].
#[derive(Clone, PartialEq, Eq, Default)]
pub struct PhraseList {
    /// The revision of the reading the phrases are for.
    pub revision: u32,
    /// False if there is no conversion with the phrases as fixed (they are
    /// longer than the reading, or ask for a spelling the reading does not
    /// have). `phrases` is empty then.
    pub found: bool,
    /// The whole reading in phrases, in order.
    pub phrases: Vec<Phrase>,
}

impl fmt::Debug for PhraseList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhraseList")
            .field("revision", &self.revision)
            .field("found", &self.found)
            .field("phrases", &self.phrases.len())
            .finish()
    }
}

/// The reply to [`Request::Reconvert`] (protocol 4).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Reconversion {
    /// The revision of the reading the host now has.
    pub revision: u32,
    /// False if nothing in the range could be read back (too long, or
    /// nothing at the caret). The host's composition is then empty, and the
    /// rest of the reply is zero.
    pub found: bool,
    /// The characters of the request's text that were made the
    /// composition: the selection, or the phrase the host chose at the
    /// caret.
    pub start: u16,
    /// Where they end.
    pub end: u16,
    /// Those characters in phrases, each written as in the text; their
    /// readings in order are the composition's reading. From here on the
    /// composition is like any other: [`Request::Phrases`] and
    /// [`Request::PhraseCandidates`] work on it.
    pub phrases: Vec<Phrase>,
}

impl fmt::Debug for Reconversion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reconversion")
            .field("revision", &self.revision)
            .field("found", &self.found)
            .field("start", &self.start)
            .field("end", &self.end)
            .field("phrases", &self.phrases.len())
            .finish()
    }
}

/// The reply to [`Request::PhraseCandidates`].
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TextList {
    /// The revision of the reading the texts are for.
    pub revision: u32,
    /// Ways to write the phrase, best first.
    pub texts: Vec<String>,
    /// True if the list was cut short to fit a frame.
    pub truncated: bool,
}

impl fmt::Debug for TextList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextList")
            .field("revision", &self.revision)
            .field("texts", &self.texts.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// The reply to [`Request::PhrasePage`] (protocol 8): one page of a list.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TextPage {
    /// The revision of the reading the list is for.
    pub revision: u32,
    /// Index of the first text in the list: as asked, or 0 for the first
    /// page of a new list.
    pub start: u16,
    /// Ways to write the phrase, in the list's order; at most
    /// [`MAX_CANDIDATES`], fewer if they would not fit in a frame. `start`
    /// plus their number is at most [`MAX_LISTED`].
    pub texts: Vec<String>,
    /// The list may go on after these: ask from `start` plus their number.
    /// After a first page it means only that the page is full; a later
    /// page may then be empty. Never set on a page without texts.
    pub more: bool,
}

impl fmt::Debug for TextPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextPage")
            .field("revision", &self.revision)
            .field("start", &self.start)
            .field("texts", &self.texts.len())
            .field("more", &self.more)
            .finish()
    }
}

/// The reply to [`Request::ListLessons`] (protocol 9): one page of what
/// was learned.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct LessonPage {
    /// Changes whenever what was learned changes; the same number on two
    /// pages of one connection means nothing changed between them, so that
    /// they fit together. It counts from where the host started.
    pub generation: u32,
    /// How many pairs match the search, on all pages together.
    pub total: u32,
    /// Index of the first pair in `lessons`: the `start` asked for.
    pub start: u32,
    /// The pairs, in the list's order. `start` plus their number is at
    /// most `total`.
    pub lessons: Vec<ListedLesson>,
}

impl fmt::Debug for LessonPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LessonPage")
            .field("generation", &self.generation)
            .field("total", &self.total)
            .field("start", &self.start)
            .field("lessons", &self.lessons.len())
            .finish()
    }
}

/// One pair of a [`LessonPage`].
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ListedLesson {
    /// The reading. Not empty.
    pub reading: String,
    /// The spelling, or the learned word. Not empty.
    pub surface: String,
    /// What was learned, after fading: negative if the user chose this
    /// spelling, positive if the user chose another one over it. A learned
    /// word may have 0.
    pub weight: i32,
}

impl fmt::Debug for ListedLesson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListedLesson")
            .field("reading", &Size(&self.reading))
            .field("surface", &Size(&self.surface))
            .field("weight", &self.weight)
            .finish()
    }
}

/// The reply to [`Request::ListHistory`] (protocol 9): one page of the
/// input history.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct HistoryPage {
    /// As in [`LessonPage::generation`], for the input history.
    pub generation: u32,
    /// How many pairs match the search, on all pages together.
    pub total: u32,
    /// Index of the first pair in `entries`: the `start` asked for.
    pub start: u32,
    /// The pairs, in the list's order. `start` plus their number is at
    /// most `total`.
    pub entries: Vec<HistoryEntry>,
}

impl fmt::Debug for HistoryPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryPage")
            .field("generation", &self.generation)
            .field("total", &self.total)
            .field("start", &self.start)
            .field("entries", &self.entries.len())
            .finish()
    }
}

/// One pair of a [`HistoryPage`]: what the user committed.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct HistoryEntry {
    /// The reading. Not empty.
    pub reading: String,
    /// What was committed for it. Not empty.
    pub text: String,
}

impl fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("reading", &Size(&self.reading))
            .field("text", &Size(&self.text))
            .finish()
    }
}

/// An entry of the user dictionary (protocol 2).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct UserEntry {
    /// How the word is typed, in kana. Not empty.
    pub reading: String,
    /// How the word is written. Not empty.
    pub word: String,
    /// The part of speech, by the name Google Japanese Input and Mozc use
    /// (`名詞`, `人名`, …). Empty means a noun.
    pub pos: String,
    /// Free text.
    pub comment: String,
}

impl UserEntry {
    /// Whether the entry can be sent: reading and word are not empty, no
    /// field is over its limit or contains a control character.
    pub fn is_valid(&self) -> bool {
        let fields = [&self.reading, &self.word, &self.pos, &self.comment];
        !self.reading.is_empty()
            && !self.word.is_empty()
            && self.reading.len() <= MAX_ENTRY_FIELD_BYTES
            && self.word.len() <= MAX_ENTRY_FIELD_BYTES
            && self.comment.len() <= MAX_ENTRY_FIELD_BYTES
            && self.pos.len() <= MAX_ENTRY_POS_BYTES
            && !fields.iter().any(|f| f.chars().any(char::is_control))
    }
}

/// The user's words are the user's typing: sizes only.
impl fmt::Debug for UserEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserEntry")
            .field("reading", &Size(&self.reading))
            .field("word", &Size(&self.word))
            .field("pos", &Size(&self.pos))
            .field("comment", &Size(&self.comment))
            .finish()
    }
}

/// The reply to [`Request::ListEntries`].
#[derive(Clone, PartialEq, Eq, Default)]
pub struct EntryList {
    /// Number of entries in the user dictionary.
    pub total: u32,
    /// Index of the first entry in `entries`.
    pub start: u32,
    /// As many entries from `start` on as fit in a frame. Empty once
    /// `start` has reached `total`.
    pub entries: Vec<UserEntry>,
}

impl fmt::Debug for EntryList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntryList")
            .field("total", &self.total)
            .field("start", &self.start)
            .field("entries", &self.entries.len())
            .finish()
    }
}

/// The reply to [`Request::UserData`]: what the host keeps for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UserDataStatus {
    /// Whether the host has a user dictionary and learning at all. A host
    /// started without a data directory, or whose directory failed its
    /// checks, converts with the system dictionary alone.
    pub available: bool,
    /// Whether learning is on.
    pub learning: bool,
    /// Whether this connection is in secure input.
    pub secure_input: bool,
    /// Entries in the user dictionary.
    pub entries: u32,
    /// (reading, spelling) pairs learned.
    pub lessons: u32,
}

/// The reply to [`Request::SuggestionStatus`] (protocol 6). Counts only:
/// what is in the input history is listed by [`Request::ListHistory`]
/// (protocol 9), for the user's own eyes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SuggestionStatus {
    /// Whether the host keeps user data: without, there is no history.
    pub stored: bool,
    /// Whether this connection is in secure input, where nothing is
    /// suggested.
    pub secure_input: bool,
    /// (reading, text) pairs in the input history.
    pub history: u32,
}

/// Where a [`Suggestion`] comes from (protocol 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionSource {
    /// What the user committed before: it can be forgotten
    /// ([`Request::ForgetSuggestion`]).
    History,
    /// The user's own dictionary.
    UserDictionary,
    /// The system dictionary.
    Dictionary,
    /// A source this build does not know by name.
    Other(u8),
}

impl SuggestionSource {
    pub(crate) fn to_wire(self) -> u8 {
        match self {
            SuggestionSource::History => 1,
            SuggestionSource::UserDictionary => 2,
            SuggestionSource::Dictionary => 3,
            SuggestionSource::Other(value) => value,
        }
    }

    pub(crate) fn from_wire(value: u8) -> Self {
        match value {
            1 => SuggestionSource::History,
            2 => SuggestionSource::UserDictionary,
            3 => SuggestionSource::Dictionary,
            other => SuggestionSource::Other(other),
        }
    }
}

/// Something the user may be about to type, offered while they type it
/// (protocol 6).
#[derive(Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// The text to commit.
    pub text: String,
    /// Its whole reading, which begins with the kana typed.
    pub reading: String,
    /// Where it comes from.
    pub source: SuggestionSource,
}

impl fmt::Debug for Suggestion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Suggestion")
            .field("text", &Size(&self.text))
            .field("reading", &Size(&self.reading))
            .field("source", &self.source)
            .finish()
    }
}

/// What the host's neural lane is doing, in a [`NeuralStatus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NeuralState {
    /// The host was started without the lane.
    #[default]
    Off,
    /// The inference process is being started, or is loading the model.
    Starting,
    /// Conversions are verified.
    Ready,
    /// No model is installed where the host looks for one.
    NoModel,
    /// The model file is not the pinned one: its hash is wrong.
    WrongModel,
    /// The inference program is missing, or was built without a runtime.
    NoRuntime,
    /// The inference process could not give up its rights, and so was not
    /// given anything to do.
    NoSandbox,
    /// The model works, but one pass over a short sentence takes longer
    /// than a verification may; the lane stays off on this machine. Only
    /// older hosts send it: this one rests the lane instead ([`Paused`]).
    ///
    /// [`Paused`]: NeuralState::Paused
    TooSlow,
    /// The inference process ended or stopped answering; the host waits
    /// before it starts another.
    Restarting,
    /// Verifications kept running out of time, or the pass at start-up
    /// did not fit the time one gets; the lane rests for a few seconds and
    /// then tries again.
    Paused,
    /// The inference process cannot be started at all.
    Failed,
    /// The inference program was built for a newer processor than this
    /// machine's; the lane stays off.
    OldProcessor,
}

impl NeuralState {
    /// Whether the host converts with the dictionary alone and nothing will
    /// change that until it is restarted or the model is installed.
    pub fn is_off(self) -> bool {
        !matches!(
            self,
            NeuralState::Starting
                | NeuralState::Ready
                | NeuralState::Restarting
                | NeuralState::Paused
        )
    }

    /// A short description, for status output.
    pub fn describe(self) -> &'static str {
        match self {
            NeuralState::Off => "off",
            NeuralState::Starting => "starting",
            NeuralState::Ready => "ready",
            NeuralState::NoModel => "no model installed",
            NeuralState::WrongModel => "the model file is not the pinned one",
            NeuralState::NoRuntime => "no inference program",
            NeuralState::NoSandbox => "the inference process could not be confined",
            NeuralState::TooSlow => "this machine is too slow for the model",
            NeuralState::Restarting => "restarting the inference process",
            NeuralState::Paused => "resting: verifications did not fit their time",
            NeuralState::Failed => "the inference process cannot be started",
            NeuralState::OldProcessor => "this processor is too old for the inference program",
        }
    }
}

/// The reply to [`Request::NeuralStatus`]. Numbers and names of things the
/// host was configured with; nothing about what was typed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NeuralStatus {
    /// What the lane is doing.
    pub state: NeuralState,
    /// What was taken away from the inference process, as the process
    /// itself reports it: the bits of `tsubame_ipc::worker::restriction`.
    /// 0 unless it is running.
    pub restrictions: u16,
    /// Threads the model computes with at most; the inference process uses
    /// fewer while they do not all get to run.
    pub threads: u16,
    /// Process id of the inference process, 0 if there is none.
    pub worker_pid: u32,
    /// How many times an inference process was started.
    pub starts: u32,
    /// How many times one ended, hung or misbehaved and was replaced.
    pub faults: u32,
    /// Verifications that ran out of time before a single pass finished.
    pub timeouts: u32,
    /// Verifications that finished with a result.
    pub verified: u32,
    /// Of those, the ones whose result was not the dictionary's first
    /// candidate.
    pub changed: u32,
    /// Verifications abandoned because the reading moved on.
    pub abandoned: u32,
    /// The time one verification may take, in milliseconds; 0 if unlimited.
    pub budget_millis: u32,
    /// From starting the latest inference process to its being ready.
    pub start_millis: u32,
    /// Of that, hashing the model file.
    pub hash_millis: u32,
    /// Of that, loading the model.
    pub load_millis: u32,
    /// One pass over a sentence of the size of a long composition once the
    /// model was warm, in microseconds.
    pub warm_micros: u32,
    /// How long the latest verification took, in microseconds.
    pub last_micros: u32,
    /// The longest any verification ran, however it ended, in microseconds.
    pub longest_micros: u32,
    /// The longest a verification took to stop after its reading had moved
    /// on, in microseconds.
    pub cancel_micros: u32,
    /// Name of the model, from the list this build pins. Printable ASCII.
    pub model: String,
    /// What the inference process says about its runtime. Printable ASCII.
    pub runtime: String,
}

/// One word of a candidate.
#[derive(Clone, PartialEq, Eq)]
pub struct Segment {
    /// The part of the reading this word covers.
    pub reading: String,
    /// How the word is written.
    pub surface: String,
    /// False if the word is not in the dictionary.
    pub known: bool,
}

impl fmt::Debug for Segment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Segment")
            .field("reading", &Size(&self.reading))
            .field("surface", &Size(&self.surface))
            .field("known", &self.known)
            .finish()
    }
}

/// One way to write the whole reading.
#[derive(Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The converted text.
    pub text: String,
    /// Cost of the path; lower is better. Comparable only between candidates
    /// of the same message.
    pub cost: i32,
    /// The words the text is made of; empty unless segments were asked for.
    pub segments: Vec<Segment>,
}

impl fmt::Debug for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Candidate")
            .field("text", &Size(&self.text))
            .field("segments", &self.segments.len())
            .finish_non_exhaustive()
    }
}

/// The state of a composition after a request that changed it.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Composition {
    /// Identifies this state of the reading. Changes with every request that
    /// changes the reading; compare for equality only.
    pub revision: u32,
    /// Kana produced so far.
    pub kana: String,
    /// Typed keys that do not form a kana yet (shown after the kana).
    pub pending: String,
    /// The reading that was converted: the kana plus the pending keys
    /// resolved as far as they can be (a trailing `n` counts as `ん`).
    pub reading: String,
    /// Candidates for `reading`, best first.
    pub candidates: Vec<Candidate>,
    /// True if fewer candidates than available were sent because the frame
    /// would have been too large.
    pub truncated: bool,
    /// Protocol 6: what the user may be about to type, best first. Empty
    /// unless the connection asked for suggestions ([`Setting::Suggestions`]).
    pub suggestions: Vec<Suggestion>,
}

impl fmt::Debug for Composition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Composition")
            .field("revision", &self.revision)
            .field("kana", &Size(&self.kana))
            .field("pending", &Size(&self.pending))
            .field("reading", &Size(&self.reading))
            .field("candidates", &self.candidates.len())
            .field("truncated", &self.truncated)
            .field("suggestions", &self.suggestions.len())
            .finish()
    }
}

/// Candidates for the current reading.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct CandidateList {
    /// The revision of the reading the candidates are for.
    pub revision: u32,
    /// Best first.
    pub candidates: Vec<Candidate>,
    /// True if the list was cut short to fit a frame.
    pub truncated: bool,
}

impl fmt::Debug for CandidateList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CandidateList")
            .field("revision", &self.revision)
            .field("candidates", &self.candidates.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// Which part of the engine produced a pushed [`Update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateSource {
    /// The neural verification lane.
    Neural,
    /// A stand-in used for tests and frontend development.
    Stub,
    /// A source this build does not know by name.
    Other(u8),
}

impl UpdateSource {
    pub(crate) fn to_wire(self) -> u8 {
        match self {
            UpdateSource::Neural => 1,
            UpdateSource::Stub => 0x7f,
            UpdateSource::Other(value) => value,
        }
    }

    pub(crate) fn from_wire(value: u8) -> Self {
        match value {
            1 => UpdateSource::Neural,
            0x7f => UpdateSource::Stub,
            other => UpdateSource::Other(other),
        }
    }
}

/// Better candidates for a reading the host has already answered, sent
/// without being asked.
///
/// An update replaces the candidates shown for revision `revision`. A
/// frontend must ignore it if the composition has moved on to another
/// revision; [`crate::client::Client`] does this before handing updates out.
#[derive(Clone, PartialEq, Eq)]
pub struct Update {
    /// The revision of the reading the candidates are for.
    pub revision: u32,
    /// Where the candidates come from.
    pub source: UpdateSource,
    /// Replacement candidates, best first.
    pub candidates: Vec<Candidate>,
    /// True if the list was cut short to fit a frame.
    pub truncated: bool,
    /// True if no further update will be sent for this revision.
    pub last: bool,
}

impl fmt::Debug for Update {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Update")
            .field("revision", &self.revision)
            .field("source", &self.source)
            .field("candidates", &self.candidates.len())
            .field("truncated", &self.truncated)
            .field("last", &self.last)
            .finish()
    }
}

/// Whether the host can convert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineState {
    /// The dictionary is still being opened and verified. Conversion requests
    /// are refused with [`ErrorCode::NotReady`].
    Warming,
    /// Conversion works.
    Ready,
    /// The dictionary could not be opened or failed verification. Conversion
    /// requests are refused with [`ErrorCode::EngineUnavailable`].
    Failed,
}

/// The reply to [`Request::Status`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Whether the host can convert.
    pub state: EngineState,
    /// Protocol version negotiated on this connection.
    pub protocol_version: u16,
    /// Version of the host program.
    pub host_version: String,
    /// Number of entries in the loaded dictionary (0 unless ready).
    pub dictionary_entries: u32,
    /// Number of connected frontends, including this one.
    pub connections: u16,
    /// Whether the host has a source of late updates.
    pub late_updates_available: bool,
    /// Protocol 13. What the host took away from itself as it started, and
    /// what it found in force when it looked. Sent only on a connection that
    /// agreed on [`PROTECTIONS_VERSION`] or later, and never on a sandboxed
    /// one; `None` otherwise.
    pub protections: Option<Protections>,
}

/// What the engine host took away from itself as it started (protocol 13),
/// as bits of [`crate::confine::protection`]. On Windows the host gives up
/// its privileges and takes mitigation policies; on macOS it applies a
/// sandbox that refuses IP networking, unless it starts programs of its
/// own. A host that takes nothing away, as on Linux, has both sets empty.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Protections {
    /// What the host asked for.
    pub wanted: u16,
    /// What it found in force when it checked from inside, afterwards. A
    /// bit can be here that is not in `wanted` (something else put the
    /// policy in force); one of `wanted` that is missing did not take.
    pub held: u16,
    /// How many privileges the host's token has left; 255 if more, or if
    /// they could not be read. On Windows the one it keeps is the right to
    /// pass through directories (`SeChangeNotifyPrivilege`).
    pub privileges: u8,
}

/// Why the host refused a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// The message type or setting is not known to this host. The connection
    /// stays usable.
    Unsupported,
    /// The message could not be decoded or broke a rule of the protocol. The
    /// host closes the connection.
    InvalidMessage,
    /// A request other than `Hello` arrived first, or `Hello` arrived twice.
    /// The host closes the connection.
    HandshakeRequired,
    /// No protocol version in common. The host closes the connection.
    VersionUnsupported,
    /// The host is still warming up; try again shortly.
    NotReady,
    /// The host has no usable dictionary.
    EngineUnavailable,
    /// The request would exceed a limit (for example a reading longer than
    /// [`MAX_READING_BYTES`]). The composition is unchanged.
    LimitExceeded,
    /// A setting's value was rejected (for example a romaji table that does
    /// not parse). The setting is unchanged.
    InvalidSetting,
    /// The host hit an internal error handling this request. The host closes
    /// the connection.
    Internal,
    /// Protocol 2. The host keeps no user data (it was started without, or
    /// its data directory failed the checks), so there is no user
    /// dictionary to change and no learning to control.
    UserDataUnavailable,
    /// Protocol 2. A user-dictionary entry was refused: the dictionary is
    /// full.
    DictionaryFull,
    /// This connection may not make this request: it came through the
    /// sandboxed endpoint, where a client may type and nothing else, or on
    /// macOS through the host's socket, where a client may ask for the
    /// status and nothing else (`docs/ipc-security.md`). The connection
    /// stays usable. Sent by hosts that serve the sandboxed endpoint or
    /// such a socket, whatever protocol version the connection uses; an
    /// older frontend sees it as [`ErrorCode::Other`]`(12)`.
    NotPermitted,
    /// A code this build does not know.
    Other(u16),
}

impl ErrorCode {
    pub(crate) fn to_wire(self) -> u16 {
        match self {
            ErrorCode::Unsupported => 1,
            ErrorCode::InvalidMessage => 2,
            ErrorCode::HandshakeRequired => 3,
            ErrorCode::VersionUnsupported => 4,
            ErrorCode::NotReady => 5,
            ErrorCode::EngineUnavailable => 6,
            ErrorCode::LimitExceeded => 7,
            ErrorCode::InvalidSetting => 8,
            ErrorCode::Internal => 9,
            ErrorCode::UserDataUnavailable => 10,
            ErrorCode::DictionaryFull => 11,
            ErrorCode::NotPermitted => 12,
            ErrorCode::Other(code) => code,
        }
    }

    pub(crate) fn from_wire(code: u16) -> Self {
        match code {
            1 => ErrorCode::Unsupported,
            2 => ErrorCode::InvalidMessage,
            3 => ErrorCode::HandshakeRequired,
            4 => ErrorCode::VersionUnsupported,
            5 => ErrorCode::NotReady,
            6 => ErrorCode::EngineUnavailable,
            7 => ErrorCode::LimitExceeded,
            8 => ErrorCode::InvalidSetting,
            9 => ErrorCode::Internal,
            10 => ErrorCode::UserDataUnavailable,
            11 => ErrorCode::DictionaryFull,
            12 => ErrorCode::NotPermitted,
            other => ErrorCode::Other(other),
        }
    }

    /// Whether the host closes the connection after sending this error.
    pub fn is_fatal(self) -> bool {
        matches!(
            self,
            ErrorCode::InvalidMessage
                | ErrorCode::HandshakeRequired
                | ErrorCode::VersionUnsupported
                | ErrorCode::Internal
        )
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            ErrorCode::Unsupported => "the host does not support this request",
            ErrorCode::InvalidMessage => "the host could not decode the request",
            ErrorCode::HandshakeRequired => "the connection has not completed its handshake",
            ErrorCode::VersionUnsupported => "no protocol version in common with the host",
            ErrorCode::NotReady => "the host is still warming up",
            ErrorCode::EngineUnavailable => "the host has no usable dictionary",
            ErrorCode::LimitExceeded => "the request exceeds a protocol limit",
            ErrorCode::InvalidSetting => "the host rejected the setting's value",
            ErrorCode::Internal => "the host hit an internal error",
            ErrorCode::UserDataUnavailable => "the host keeps no user data",
            ErrorCode::DictionaryFull => "the user dictionary is full",
            ErrorCode::NotPermitted => "this connection may not make this request",
            ErrorCode::Other(code) => return write!(f, "host error code {code}"),
        };
        f.write_str(text)
    }
}

/// The value of a user setting (protocol 5).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct SettingValue {
    /// Counts the changes to the user's settings since the host started;
    /// the same number in two replies means nothing changed in between.
    /// 0 from a host that keeps no user data.
    pub generation: u32,
    /// Whether the user set it. If not, `value` is the default (from a host
    /// that keeps no user data, `Spec::without_user_data`).
    pub user_set: bool,
    /// The value.
    pub value: String,
}

impl fmt::Debug for SettingValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingValue")
            .field("generation", &self.generation)
            .field("user_set", &self.user_set)
            .field("value", &Size(&self.value))
            .finish()
    }
}

/// A message from the host to a frontend: the reply to a request, or a push.
#[derive(Clone, PartialEq, Eq)]
pub enum Reply {
    /// Reply to [`Request::Hello`].
    HelloAck {
        /// The protocol version both sides will use.
        version: u16,
        /// Whether the host can convert yet.
        state: EngineState,
    },
    /// Reply to [`Request::Status`].
    Status(Status),
    /// Reply to [`Request::Input`], [`Request::Backspace`] and
    /// [`Request::SetReading`]. With suggestions (protocol 6) it travels as
    /// a message type of its own.
    Composition(Composition),
    /// Reply to [`Request::Candidates`].
    Candidates(CandidateList),
    /// Reply to [`Request::Commit`], [`Request::Cancel`],
    /// [`Request::SetLeftContext`] and [`Request::Configure`].
    Ack {
        /// The revision of the composition after the request.
        revision: u32,
    },
    /// A push: better candidates for an earlier revision. Always sent with
    /// sequence number [`PUSH_SEQ`].
    Update(Update),
    /// Protocol 2. Reply to [`Request::Phrases`].
    Phrases(PhraseList),
    /// Protocol 2. Reply to [`Request::PhraseCandidates`].
    Texts(TextList),
    /// Protocol 2. Reply to [`Request::AddEntry`] and
    /// [`Request::RemoveEntry`]: how many entries were added or removed.
    Count {
        /// The number.
        count: u32,
    },
    /// Protocol 2. Reply to [`Request::ListEntries`].
    Entries(EntryList),
    /// Protocol 2. Reply to [`Request::UserData`].
    UserData(UserDataStatus),
    /// Protocol 3. Reply to [`Request::NeuralStatus`].
    NeuralStatus(NeuralStatus),
    /// Protocol 7. Reply to [`Request::LiveStatus`].
    LiveStatus(LiveStatus),
    /// Protocol 7. Reply to [`Request::Edit`], [`Request::Decide`] and
    /// [`Request::Converting`]; also pushed, with sequence number
    /// [`PUSH_SEQ`].
    Display(Display),
    /// Protocol 4. Reply to [`Request::Reconvert`].
    Reconversion(Reconversion),
    /// Protocol 5. Reply to [`Request::GetSetting`].
    Setting(SettingValue),
    /// Protocol 6. Reply to [`Request::SuggestionStatus`].
    Suggestions(SuggestionStatus),
    /// Protocol 8. Reply to [`Request::PhrasePage`].
    TextPage(TextPage),
    /// Protocol 9. Reply to [`Request::ListLessons`].
    Lessons(LessonPage),
    /// Protocol 9. Reply to [`Request::ListHistory`].
    History(HistoryPage),
    /// The request was refused.
    Error(ErrorCode),
}

impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reply::HelloAck { version, state } => f
                .debug_struct("HelloAck")
                .field("version", version)
                .field("state", state)
                .finish(),
            Reply::Status(status) => status.fmt(f),
            Reply::Composition(composition) => composition.fmt(f),
            Reply::Candidates(list) => list.fmt(f),
            Reply::Ack { revision } => f.debug_struct("Ack").field("revision", revision).finish(),
            Reply::Update(update) => update.fmt(f),
            Reply::Phrases(list) => list.fmt(f),
            Reply::Texts(list) => list.fmt(f),
            Reply::Count { count } => f.debug_struct("Count").field("count", count).finish(),
            Reply::Entries(list) => list.fmt(f),
            Reply::UserData(status) => status.fmt(f),
            Reply::NeuralStatus(status) => status.fmt(f),
            Reply::LiveStatus(status) => status.fmt(f),
            Reply::Display(display) => display.fmt(f),
            Reply::Reconversion(reconversion) => reconversion.fmt(f),
            Reply::Setting(setting) => setting.fmt(f),
            Reply::Suggestions(status) => status.fmt(f),
            Reply::TextPage(page) => page.fmt(f),
            Reply::Lessons(page) => page.fmt(f),
            Reply::History(page) => page.fmt(f),
            Reply::Error(code) => f.debug_tuple("Error").field(code).finish(),
        }
    }
}

/// Prints the length of a string instead of its contents.
#[derive(Clone, Copy)]
struct Size<'a>(&'a str);

impl fmt::Debug for Size<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} bytes>", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "hunter2ひみつ秘密";

    fn candidate() -> Candidate {
        Candidate {
            text: SECRET.to_string(),
            cost: 1,
            segments: vec![Segment {
                reading: SECRET.to_string(),
                surface: SECRET.to_string(),
                known: true,
            }],
        }
    }

    fn entry() -> UserEntry {
        UserEntry {
            reading: SECRET.to_string(),
            word: SECRET.to_string(),
            pos: SECRET.to_string(),
            comment: SECRET.to_string(),
        }
    }

    #[test]
    fn debug_output_never_contains_text() {
        let want = Want::BEST;
        let requests = [
            Request::Input {
                keys: SECRET.to_string(),
                want,
            },
            Request::SetReading {
                reading: SECRET.to_string(),
                want,
            },
            Request::Candidates {
                want,
                prefix: SECRET.to_string(),
            },
            Request::Commit {
                text: SECRET.to_string(),
            },
            Request::CommitChosen {
                text: SECRET.to_string(),
                how: Chosen::List,
            },
            Request::SetLeftContext {
                text: SECRET.to_string(),
            },
            Request::Configure(Setting::RomajiTable(SECRET.to_string())),
            Request::Phrases {
                fixed: vec![FixedPhrase {
                    chars: 3,
                    text: Some(SECRET.to_string()),
                }],
            },
            Request::PhraseCandidates {
                fixed: vec![FixedPhrase {
                    chars: 3,
                    text: Some(SECRET.to_string()),
                }],
                count: 5,
            },
            Request::AddEntry(entry()),
            Request::RemoveEntry {
                reading: SECRET.to_string(),
                word: SECRET.to_string(),
            },
            Request::Edit(Edit::Insert(SECRET.to_string())),
            Request::Edit(Edit::SetReading {
                reading: SECRET.to_string(),
                caret: 1,
            }),
            Request::Decide {
                fixed: vec![FixedPhrase {
                    chars: 3,
                    text: Some(SECRET.to_string()),
                }],
            },
            Request::Reconvert {
                text: SECRET.to_string(),
                start: 0,
                end: 3,
            },
            Request::ForgetSuggestion {
                reading: SECRET.to_string(),
                text: SECRET.to_string(),
            },
            Request::PhrasePage {
                fixed: vec![FixedPhrase {
                    chars: 3,
                    text: Some(SECRET.to_string()),
                }],
                start: 64,
                count: 64,
            },
            Request::ListLessons {
                kind: LessonKind::Spellings,
                search: SECRET.to_string(),
                start: 3,
                count: 100,
            },
            Request::ForgetLesson {
                reading: SECRET.to_string(),
                surface: SECRET.to_string(),
            },
            Request::ListHistory {
                search: SECRET.to_string(),
                start: 3,
                count: 100,
            },
        ];
        let replies = [
            Reply::Composition(Composition {
                revision: 7,
                kana: SECRET.to_string(),
                pending: SECRET.to_string(),
                reading: SECRET.to_string(),
                candidates: vec![candidate()],
                truncated: false,
                suggestions: vec![Suggestion {
                    text: SECRET.to_string(),
                    reading: SECRET.to_string(),
                    source: SuggestionSource::History,
                }],
            }),
            Reply::Candidates(CandidateList {
                revision: 7,
                candidates: vec![candidate()],
                truncated: false,
            }),
            Reply::Update(Update {
                revision: 7,
                source: UpdateSource::Neural,
                candidates: vec![candidate()],
                truncated: false,
                last: true,
            }),
            Reply::Phrases(PhraseList {
                revision: 7,
                found: true,
                phrases: vec![Phrase {
                    reading: SECRET.to_string(),
                    text: SECRET.to_string(),
                }],
            }),
            Reply::Texts(TextList {
                revision: 7,
                texts: vec![SECRET.to_string()],
                truncated: false,
            }),
            Reply::Entries(EntryList {
                total: 1,
                start: 0,
                entries: vec![entry()],
            }),
            Reply::Display(Display {
                revision: 7,
                live: true,
                changed: true,
                more: false,
                reading: SECRET.to_string(),
                caret: 2,
                pending: SECRET.to_string(),
                pieces: vec![DisplayPiece {
                    chars: 3,
                    state: PieceState::Draft,
                    settled: false,
                    unsure: false,
                    model_changed: false,
                    text: SECRET.to_string(),
                }],
                suggestions: vec![Suggestion {
                    text: SECRET.to_string(),
                    reading: SECRET.to_string(),
                    source: SuggestionSource::History,
                }],
            }),
            Reply::Reconversion(Reconversion {
                revision: 7,
                found: true,
                start: 0,
                end: 3,
                phrases: vec![Phrase {
                    reading: SECRET.to_string(),
                    text: SECRET.to_string(),
                }],
            }),
            Reply::TextPage(TextPage {
                revision: 7,
                start: 64,
                texts: vec![SECRET.to_string()],
                more: true,
            }),
            Reply::Lessons(LessonPage {
                generation: 7,
                total: 1,
                start: 0,
                lessons: vec![ListedLesson {
                    reading: SECRET.to_string(),
                    surface: SECRET.to_string(),
                    weight: -900,
                }],
            }),
            Reply::History(HistoryPage {
                generation: 7,
                total: 1,
                start: 0,
                entries: vec![HistoryEntry {
                    reading: SECRET.to_string(),
                    text: SECRET.to_string(),
                }],
            }),
        ];
        let mut printed = String::new();
        for request in &requests {
            printed.push_str(&format!("{request:?}\n{request:#?}\n"));
        }
        for reply in &replies {
            printed.push_str(&format!("{reply:?}\n{reply:#?}\n"));
        }
        printed.push_str(&format!("{:?}{:?}", candidate(), candidate().segments));
        printed.push_str(&format!("{:?}", entry()));
        printed.push_str(&format!(
            "{:?}{:?}",
            ListedLesson {
                reading: SECRET.to_string(),
                surface: SECRET.to_string(),
                weight: 1,
            },
            HistoryEntry {
                reading: SECRET.to_string(),
                text: SECRET.to_string(),
            }
        ));
        for needle in ["hunter2", "ひみつ", "秘密"] {
            assert!(!printed.contains(needle), "{printed}");
        }
        // The sizes are there instead.
        assert!(printed.contains(&format!("<{} bytes>", SECRET.len())));
    }

    #[test]
    fn error_codes_round_trip() {
        for code in 0..=20u16 {
            assert_eq!(ErrorCode::from_wire(code).to_wire(), code);
        }
        assert!(ErrorCode::InvalidMessage.is_fatal());
        assert!(!ErrorCode::NotReady.is_fatal());
        assert!(!ErrorCode::Other(999).is_fatal());
        assert_eq!(ErrorCode::from_wire(12), ErrorCode::NotPermitted);
        assert!(!ErrorCode::NotPermitted.is_fatal());
    }
}
