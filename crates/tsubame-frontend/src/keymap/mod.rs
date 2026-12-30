//! Key bindings as data: which action a key performs at each stage of a
//! composition.
//!
//! A [`Keymap`] is a table of `(stage, key with modifiers) → action`. The
//! state machine asks it about every key that is not a plain character
//! (a character typed without Ctrl or Alt is always typed). A key it has no
//! binding for does nothing in the middle of a composition and is the
//! application's otherwise; one with Alt, a function key, Insert, Caps Lock
//! and the mode keys of a Japanese keyboard are then the application's at
//! every stage.
//!
//! # The format
//!
//! Tables are text, one binding per line, three fields separated by tabs:
//!
//! ```text
//! status<TAB>key<TAB>command
//! Composition<TAB>Ctrl u<TAB>ConvertToHiragana
//! ```
//!
//! This is the format in which Google Japanese Input (and Mozc, its open
//! source base) exports a keymap, with its names for the stages, the keys
//! and the commands, so that such an export can be read. tsubame adds a
//! few commands of its own, and `None`, which removes a binding. A line
//! whose first field is `status`, an empty line and a line starting with
//! `#` are skipped.
//!
//! Commands tsubame does not have (the configuration dialogs, …), stages
//! it does not have (`ZeroQuerySuggestion`) and keys it cannot tell apart
//! are reported as [`Problem`]s and the line is left out; the rest of the
//! table is used.
//!
//! # The suggestion stages
//!
//! Two stages, with the meaning they have in the format, are about the list
//! of suggestions under the composition. `Suggestion` is while the list is
//! shown and no entry is selected; a key without a binding there is looked
//! up at `Composition`. `Prediction` is while an entry is selected; a key
//! without a binding there is looked up at `Conversion`, so that the keys
//! that walk the candidates of a conversion walk the list.
//!
//! # Presets and the user's table
//!
//! A [`Preset`] is a complete table that ships with tsubame: Microsoft
//! IME's keys, ATOK's and Kotoeri's as Google Japanese Input has them, and
//! an empty one ([`Preset::default`] says which is the default). On a Mac
//! the first three have one line more ([`Preset::keymap_on`]). The user's
//! own table is laid over one: each of its lines replaces the preset's
//! binding of the same key at the same stage, or adds one. Everything else
//! stays as the preset has it; only the keys that take a suggestion off the
//! list with Shift, which came later than the tables users have, also make
//! way for a line of the user's about the same key at `Conversion`, which is
//! what the key did in the list before. A complete table exported from Google
//! Japanese Input is best laid over the empty preset, so that it says
//! everything.
//!
//! # Untrusted input
//!
//! The user's table reaches the text service through the engine host, and
//! the text service runs in every application. It is parsed with a bound
//! on its size and its number of lines; nothing in it can make the parser
//! loop, allocate without a bound, or fail in a way that affects anything
//! but that line.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, OnceLock};

use crate::key::{Key, KeyEvent};

/// The longest table that is read, in bytes: the longest the setting
/// takes, several times the size of a complete table.
pub const MAX_TABLE_BYTES: usize = tsubame_ipc::settings::MAX_KEY_TABLE_BYTES;

/// The most lines of a table that are read.
pub const MAX_TABLE_LINES: usize = 1024;

/// The most problems reported for one table; the rest are counted.
const MAX_PROBLEMS: usize = 64;

/// Where the state machine is when a key arrives: the stages of Google
/// Japanese Input's keymaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Japanese input is off (`DirectInput`).
    Direct,
    /// Japanese input is on and nothing is being typed
    /// (`Precomposition`).
    Idle,
    /// Kana are being typed (`Composition`).
    Composing,
    /// Candidates are being chosen (`Conversion`).
    Converting,
    /// Kana are being typed and suggestions are shown under them, none
    /// selected (`Suggestion`). Falls back to [`Stage::Composing`].
    Suggestion,
    /// A suggestion is selected (`Prediction`). Falls back to
    /// [`Stage::Converting`].
    Prediction,
}

impl Stage {
    /// Every stage.
    pub const ALL: [Stage; 6] = [
        Stage::Direct,
        Stage::Idle,
        Stage::Composing,
        Stage::Converting,
        Stage::Suggestion,
        Stage::Prediction,
    ];

    /// The name in a table.
    pub fn name(self) -> &'static str {
        match self {
            Stage::Direct => "DirectInput",
            Stage::Idle => "Precomposition",
            Stage::Composing => "Composition",
            Stage::Converting => "Conversion",
            Stage::Suggestion => "Suggestion",
            Stage::Prediction => "Prediction",
        }
    }

    /// The stage whose bindings apply where this one has none.
    pub fn falls_back_to(self) -> Option<Stage> {
        match self {
            Stage::Suggestion => Some(Stage::Composing),
            Stage::Prediction => Some(Stage::Converting),
            _ => None,
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }

    fn parse(name: &str) -> Option<Stage> {
        Stage::ALL
            .into_iter()
            .find(|stage| stage.name().eq_ignore_ascii_case(name))
    }
}

/// What a key does. Each action has a meaning at the stages listed for it
/// ([`Action::applies_at`]); a table that binds it elsewhere is told so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    /// Switch Japanese input on (finishing what is being typed).
    ImeOn,
    /// Switch Japanese input off, committing what is being typed.
    ImeOff,
    /// With nothing typed: a full-width space.
    InsertSpace,
    /// With nothing typed, right after a commit: the commit becomes the
    /// composition it was (Ctrl+Backspace).
    Undo,
    /// Convert what was typed.
    Convert,
    /// Commit what is shown.
    Commit,
    /// While typing: discard it. While converting: back to what was
    /// typed.
    Cancel,
    /// One level back: close the candidate list if it is open, else as
    /// [`Action::Cancel`].
    StepBack,
    /// Delete in front of the cursor.
    Backspace,
    /// Delete behind the cursor.
    Delete,
    /// Move the cursor one character to the left.
    CursorLeft,
    /// Move the cursor one character to the right.
    CursorRight,
    /// Move the cursor to the start.
    CursorHome,
    /// Move the cursor to the end.
    CursorEnd,
    /// Write the reading (or the focused phrase) in hiragana.
    ToHiragana,
    /// … in katakana.
    ToKatakana,
    /// … in half-width katakana.
    ToHalfKatakana,
    /// … as the keys typed, in full-width letters.
    ToFullAlphanumeric,
    /// … as the keys typed.
    ToHalfAlphanumeric,
    /// … as hiragana, katakana, half-width katakana in turn.
    CycleKana,
    /// The next candidate; a reading that a function key wrote out is
    /// converted first (the space bar).
    ConvertNext,
    /// The previous candidate; a reading that a function key wrote out is
    /// converted first.
    ConvertPrev,
    /// The next candidate in the list.
    CandidateNext,
    /// The previous candidate in the list.
    CandidatePrev,
    /// The first candidate of the next page.
    PageNext,
    /// The first candidate of the previous page.
    PagePrev,
    /// Focus the phrase to the left.
    FocusLeft,
    /// Focus the phrase to the right.
    FocusRight,
    /// Focus the first phrase.
    FocusFirst,
    /// Focus the last phrase.
    FocusLast,
    /// Make the focused phrase one character shorter.
    Shrink,
    /// Make the focused phrase one character longer.
    Expand,
    /// Discard what is being typed or converted, and switch Japanese input
    /// off.
    CancelAndImeOff,
    /// Hiragana mode, switching Japanese input on.
    ModeHiragana,
    /// Katakana mode, switching Japanese input on.
    ModeKatakana,
    /// Half-width katakana mode, switching Japanese input on.
    ModeHalfKatakana,
    /// Full-width alphanumeric mode, switching Japanese input on.
    ModeFullAlphanumeric,
    /// Half-width alphanumeric: direct input, as [`Action::ImeOff`].
    ModeHalfAlphanumeric,
    /// Hiragana, katakana, half-width katakana in turn (hiragana from any
    /// other mode).
    ModeCycleKana,
    /// Half-width alphanumeric from a kana mode, hiragana from anything
    /// else.
    ModeToggleAlphanumeric,
    /// Half-width alphanumeric from full-width, full-width from anything
    /// else.
    ModeToggleWidth,
    /// Hiragana from direct input, full-width alphanumeric from any kana
    /// mode, half-width alphanumeric (direct input) from full-width.
    ModeCycleAlphanumeric,
    /// Reconversion (再変換): the selection, or with only a caret the
    /// phrase there, becomes a conversion again; switches Japanese input
    /// on.
    Reconvert,
    /// Japanese input on, and the selection, if there is one,
    /// reconverted: 変換 in direct input.
    ImeOnReconvertSelection,
    /// Kana input if romaji input is in use, romaji input if kana input
    /// is ([`crate::kana_input`]); a choice the platform layer keeps as
    /// the user's setting.
    ToggleKanaInput,
    /// Private mode on if it is off, off if it is on
    /// ([`crate::private`]), where the platform layer has a key for that
    /// ([`Machine::set_private_mode_key`](crate::Machine::set_private_mode_key)).
    /// What is being typed stays.
    TogglePrivateMode,
    /// With suggestions shown: select the first. While converting, and in
    /// the list: as [`Action::ConvertNext`].
    PredictAndConvert,
    /// With suggestions shown: select the last. While converting, and in
    /// the list: as [`Action::ConvertPrev`].
    PredictAndConvertPrev,
    /// With suggestions shown: commit the first.
    CommitFirstSuggestion,
    /// In the list: remove the selected entry from the input history, if
    /// it came from there.
    DeleteSelectedCandidate,
    /// In a live conversion: go to the next phrase the language model was
    /// unsure of, with its candidates open (the model's alternative just
    /// below what is shown). Does nothing where nothing is marked.
    NextUnsure,
}

const DIRECT: u8 = 1 << Stage::Direct as u8;
const IDLE: u8 = 1 << Stage::Idle as u8;
const COMPOSING: u8 = 1 << Stage::Composing as u8;
const CONVERTING: u8 = 1 << Stage::Converting as u8;
const SUGGESTION: u8 = 1 << Stage::Suggestion as u8;
const PREDICTION: u8 = 1 << Stage::Prediction as u8;
const ANY: u8 = DIRECT | IDLE | COMPOSING | CONVERTING | SUGGESTION | PREDICTION;

/// Every action: its name in a table, other names it is read under, and
/// the stages where it means something. An action that means something at
/// `Composition` means it at `Suggestion` too, and one at `Conversion` at
/// `Prediction` ([`Action::applies_at`]).
const ACTIONS: &[(Action, &str, &[&str], u8)] = &[
    (Action::ImeOn, "IMEOn", &[], ANY),
    (Action::ImeOff, "IMEOff", &[], ANY),
    (Action::InsertSpace, "InsertSpace", &[], IDLE),
    (Action::Undo, "Undo", &[], IDLE),
    (Action::Reconvert, "Reconvert", &[], DIRECT | IDLE),
    (Action::Convert, "Convert", &[], COMPOSING),
    (Action::Commit, "Commit", &[], COMPOSING | CONVERTING),
    (Action::Cancel, "Cancel", &[], COMPOSING | CONVERTING),
    (Action::StepBack, "StepBack", &[], COMPOSING | CONVERTING),
    (Action::Backspace, "Backspace", &[], COMPOSING),
    (Action::Delete, "Delete", &[], COMPOSING),
    (Action::CursorLeft, "MoveCursorLeft", &[], COMPOSING),
    (Action::CursorRight, "MoveCursorRight", &[], COMPOSING),
    (Action::CursorHome, "MoveCursorToBeginning", &[], COMPOSING),
    (Action::CursorEnd, "MoveCursorToEnd", &[], COMPOSING),
    (
        Action::ToHiragana,
        "ConvertToHiragana",
        &["DisplayAsHiragana"],
        COMPOSING | CONVERTING,
    ),
    (
        Action::ToKatakana,
        "ConvertToFullKatakana",
        &["DisplayAsFullKatakana"],
        COMPOSING | CONVERTING,
    ),
    (
        Action::ToHalfKatakana,
        "ConvertToHalfWidth",
        &[
            "ConvertToHalfKatakana",
            "DisplayAsHalfWidth",
            "DisplayAsHalfKatakana",
        ],
        COMPOSING | CONVERTING,
    ),
    (
        Action::ToFullAlphanumeric,
        "ConvertToFullAlphanumeric",
        &["DisplayAsFullAlphanumeric"],
        COMPOSING | CONVERTING,
    ),
    (
        Action::ToHalfAlphanumeric,
        "ConvertToHalfAlphanumeric",
        &["DisplayAsHalfAlphanumeric"],
        COMPOSING | CONVERTING,
    ),
    (
        Action::CycleKana,
        "SwitchKanaType",
        &[],
        COMPOSING | CONVERTING,
    ),
    (Action::ConvertNext, "ConvertNext", &[], CONVERTING),
    (Action::ConvertPrev, "ConvertPrev", &[], CONVERTING),
    (Action::CandidateNext, "CandidateNext", &[], CONVERTING),
    (Action::CandidatePrev, "CandidatePrev", &[], CONVERTING),
    (Action::PageNext, "ConvertNextPage", &[], CONVERTING),
    (Action::PagePrev, "ConvertPrevPage", &[], CONVERTING),
    (Action::FocusLeft, "SegmentFocusLeft", &[], CONVERTING),
    (Action::FocusRight, "SegmentFocusRight", &[], CONVERTING),
    (Action::FocusFirst, "SegmentFocusFirst", &[], CONVERTING),
    (Action::FocusLast, "SegmentFocusLast", &[], CONVERTING),
    (Action::Shrink, "SegmentWidthShrink", &[], CONVERTING),
    (Action::Expand, "SegmentWidthExpand", &[], CONVERTING),
    (Action::CancelAndImeOff, "CancelAndIMEOff", &[], ANY),
    (
        Action::ModeHiragana,
        "InputModeHiragana",
        &["CompositionModeHiragana"],
        ANY,
    ),
    (
        Action::ModeKatakana,
        "InputModeFullKatakana",
        &["CompositionModeFullKatakana"],
        ANY,
    ),
    (
        Action::ModeHalfKatakana,
        "InputModeHalfKatakana",
        &["CompositionModeHalfKatakana"],
        ANY,
    ),
    (
        Action::ModeFullAlphanumeric,
        "InputModeFullAlphanumeric",
        &["CompositionModeFullAlphanumeric"],
        ANY,
    ),
    (
        Action::ModeHalfAlphanumeric,
        "InputModeHalfAlphanumeric",
        &["CompositionModeHalfAlphanumeric"],
        ANY,
    ),
    (
        Action::ModeCycleKana,
        "InputModeSwitchKanaType",
        &["CompositionModeSwitchKanaType"],
        ANY,
    ),
    (
        Action::ModeToggleAlphanumeric,
        "ToggleAlphanumericMode",
        &[],
        ANY,
    ),
    // tsubame's own commands: the mode keys of Microsoft IME's templates
    // that the format has no command for, and 変換 in direct input.
    (Action::ModeToggleWidth, "ToggleAlphanumericWidth", &[], ANY),
    (
        Action::ImeOnReconvertSelection,
        "IMEOnAndReconvertSelection",
        &[],
        DIRECT,
    ),
    (
        Action::ModeCycleAlphanumeric,
        "CycleAlphanumericMode",
        &[],
        ANY,
    ),
    (Action::ToggleKanaInput, "ToggleKanaInput", &[], ANY),
    (Action::TogglePrivateMode, "TogglePrivateMode", &[], ANY),
    // The list of suggestions: the format's commands, and one of tsubame's
    // for the keys of Microsoft IME that enter the list from its end.
    (
        Action::PredictAndConvert,
        "PredictAndConvert",
        &[],
        COMPOSING | CONVERTING,
    ),
    (
        Action::PredictAndConvertPrev,
        "PredictAndConvertPrev",
        &[],
        COMPOSING | CONVERTING,
    ),
    (
        Action::CommitFirstSuggestion,
        "CommitFirstSuggestion",
        &[],
        SUGGESTION,
    ),
    (
        Action::DeleteSelectedCandidate,
        "DeleteSelectedCandidate",
        &[],
        PREDICTION,
    ),
    // tsubame's own: the phrases of a live conversion that the model was
    // unsure of.
    (
        Action::NextUnsure,
        "FocusUnsurePhrase",
        &[],
        COMPOSING | CONVERTING,
    ),
];

/// Commands of Google Japanese Input that tsubame does not have. A line
/// with one of them is reported as such, not as a typing mistake.
const NOT_HERE: &[&str] = &[
    "CommitOnlyFirstSegment",
    "ConvertWithoutHistory",
    "InsertAlternateSpace",
    "InsertFullSpace",
    "InsertHalfSpace",
    "LaunchConfigDialog",
    "LaunchDictionaryTool",
    "LaunchWordRegisterDialog",
    "ReportBug",
    "Revert",
    "ZeroQuerySuggestion",
];

impl Action {
    /// The name in a table.
    pub fn name(self) -> &'static str {
        ACTIONS
            .iter()
            .find(|(action, ..)| *action == self)
            .map_or("", |(_, name, ..)| name)
    }

    /// Whether the action means something at `stage`: there, or at the
    /// stage it falls back to.
    pub fn applies_at(self, stage: Stage) -> bool {
        let fallback = stage.falls_back_to().map_or(0, Stage::bit);
        ACTIONS
            .iter()
            .find(|(action, ..)| *action == self)
            .is_some_and(|(.., stages)| stages & (stage.bit() | fallback) != 0)
    }

    fn parse(name: &str) -> Option<Action> {
        ACTIONS.iter().find_map(|(action, main, others, _)| {
            (main.eq_ignore_ascii_case(name) || others.iter().any(|o| o.eq_ignore_ascii_case(name)))
                .then_some(*action)
        })
    }
}

/// A key with the modifiers that matter for a binding.
///
/// A character key is named by its character. With Ctrl held a letter is
/// named in lower case, with Shift as a modifier (`Ctrl Shift r`); any
/// other character already says whether Shift was held (`@`), so Shift is
/// not part of its name. 半角/全角 is bound without modifiers, as Windows
/// reports it with whatever was held; so are Hiragana, Katakana (what the
/// カタカナ/ひらがな key reports with Shift) and Eisu. The ON and OFF keys
/// are bound with their modifiers, as Microsoft's template has them; a
/// table that never names a modifier with one of them gets what the key
/// does alone ([`Keymap::action`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chord {
    /// The key.
    pub key: Key,
    /// Shift is held.
    pub shift: bool,
    /// Ctrl is held.
    pub ctrl: bool,
    /// Alt is held.
    pub alt: bool,
}

impl Chord {
    /// The chord a key press is looked up as.
    pub fn of(event: &KeyEvent) -> Chord {
        let mut chord = Chord {
            key: event.key,
            shift: event.shift,
            ctrl: event.ctrl,
            alt: event.alt,
        };
        match event.key {
            Key::ToggleMode => {
                chord.shift = false;
                chord.ctrl = false;
                chord.alt = false;
            }
            // A Japanese layout makes these keys out of a modifier and a
            // key, and the modifier is still held when they arrive: Shift
            // with the カタカナ/ひらがな key is カタカナ, Ctrl with Caps
            // Lock is ひらがな. They count as pressed alone, as the tables
            // of Google Japanese Input expect.
            Key::HiraganaKey | Key::KatakanaKey | Key::Eisu => {
                chord.shift = false;
                chord.ctrl = false;
                chord.alt = false;
            }
            Key::Char(c) if c.is_ascii_alphabetic() => {
                chord.key = Key::Char(c.to_ascii_lowercase());
            }
            Key::Char(_) => chord.shift = false,
            _ => {}
        }
        chord
    }

    /// Parses Google Japanese Input's notation: modifiers, then the key,
    /// separated by spaces (`Ctrl Shift Space`).
    fn parse(text: &str) -> Result<Chord, Why> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let Some((name, modifiers)) = words.split_last() else {
            return Err(Why::NoKey);
        };
        let mut chord = Chord {
            key: key_named(name).ok_or_else(|| Why::UnknownKey(name.to_string()))?,
            shift: false,
            ctrl: false,
            alt: false,
        };
        for modifier in modifiers {
            match modifier.to_ascii_lowercase().as_str() {
                "shift" | "leftshift" | "rightshift" => chord.shift = true,
                "ctrl" | "control" | "leftctrl" | "rightctrl" => chord.ctrl = true,
                "alt" | "leftalt" | "rightalt" => chord.alt = true,
                other => return Err(Why::UnknownModifier(other.to_string())),
            }
        }
        // A capital letter is the letter with Shift.
        if let Key::Char(c) = chord.key
            && c.is_ascii_uppercase()
        {
            chord.shift = true;
        }
        let normal = Chord::of(&KeyEvent {
            key: chord.key,
            shift: chord.shift,
            ctrl: chord.ctrl,
            alt: chord.alt,
            kana: None,
        });
        if let Key::Char(_) = normal.key
            && !normal.ctrl
            && !normal.alt
        {
            return Err(Why::CharacterWithoutCtrl);
        }
        // Alt with a key is the application's (its menus), except with the
        // ON and OFF keys: Microsoft's template has Alt+あ.
        if normal.alt && !matches!(normal.key, Key::ModeOn | Key::ModeOff) {
            return Err(Why::WithAlt);
        }
        Ok(normal)
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl ")?;
        }
        if self.shift {
            f.write_str("Shift ")?;
        }
        if self.alt {
            f.write_str("Alt ")?;
        }
        match self.key {
            Key::Char(c) => write!(f, "{c}"),
            key => f.write_str(key_name(key)),
        }
    }
}

/// The names of the keys that are not characters, as Google Japanese Input
/// writes them; the first name of a key is the one tsubame writes.
const KEY_NAMES: &[(Key, &[&str])] = &[
    (Key::Space, &["Space"]),
    (Key::Enter, &["Enter", "Return"]),
    (Key::Escape, &["ESC", "Escape"]),
    (Key::Backspace, &["Backspace", "BS"]),
    (Key::Tab, &["Tab"]),
    (Key::Delete, &["Delete", "Del"]),
    (Key::Insert, &["Insert"]),
    (Key::Left, &["Left"]),
    (Key::Right, &["Right"]),
    (Key::Up, &["Up"]),
    (Key::Down, &["Down"]),
    (Key::PageUp, &["PageUp"]),
    (Key::PageDown, &["PageDown"]),
    (Key::Home, &["Home"]),
    (Key::End, &["End"]),
    (Key::Convert, &["Henkan"]),
    (Key::NonConvert, &["Muhenkan"]),
    (Key::Hiragana, &["F6"]),
    (Key::Katakana, &["F7"]),
    (Key::HalfKatakana, &["F8"]),
    (Key::FullAlphanumeric, &["F9"]),
    (Key::HalfAlphanumeric, &["F10"]),
    (
        Key::ToggleMode,
        &["Hankaku/Zenkaku", "Hankaku", "Zenkaku", "Kanji"],
    ),
    (Key::ModeOn, &["ON"]),
    (Key::ModeOff, &["OFF"]),
    (Key::HiraganaKey, &["Hiragana", "Kana"]),
    (Key::KatakanaKey, &["Katakana"]),
    (Key::Eisu, &["Eisu"]),
    (Key::CapsLock, &["CapsLock"]),
];

fn key_named(name: &str) -> Option<Key> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return c.is_ascii_graphic().then_some(Key::Char(c));
    }
    if let Some(found) = KEY_NAMES
        .iter()
        .find(|(_, names)| names.iter().any(|n| n.eq_ignore_ascii_case(name)))
    {
        return Some(found.0);
    }
    let number = name
        .strip_prefix(['F', 'f'])
        .and_then(|n| n.parse::<u8>().ok())?;
    match number {
        1..=5 | 11..=24 => Some(Key::Function(number)),
        _ => None,
    }
}

fn key_name(key: Key) -> &'static str {
    const F: [&str; 25] = [
        "", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13",
        "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
    ];
    if let Key::Function(n) = key {
        return F.get(usize::from(n)).copied().unwrap_or("");
    }
    KEY_NAMES
        .iter()
        .find(|(k, _)| *k == key)
        .and_then(|(_, names)| names.first())
        .copied()
        .unwrap_or("")
}

/// A line of a table that was left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// 1-based line number; 0 for the table as a whole.
    pub line: usize,
    /// What is wrong with it, in English: what the command line prints.
    pub message: String,
    /// The same, for a program that words it itself (the settings window,
    /// in Japanese).
    pub why: Why,
}

/// Why a line of a key table is left out. The texts it names come from the
/// table: they are the user's, untrusted, and may be long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// The table is longer than [`MAX_TABLE_BYTES`]; the rest is left out.
    TooLong,
    /// The table has more than [`MAX_TABLE_LINES`] lines; the rest is left
    /// out.
    TooManyLines,
    /// Not three fields separated by tabs.
    NotThreeFields,
    /// A stage (Google Japanese Input's "status") tsubame does not have.
    UnknownStage(String),
    /// `ZeroQuerySuggestion` (as the table writes it): tsubame suggests
    /// nothing before a key is typed.
    NoZeroQuery(String),
    /// `ASCII` or `TextInput` bound to anything but `InsertCharacter`.
    TypingKey,
    /// No key in the key field.
    NoKey,
    /// A key name tsubame does not know.
    UnknownKey(String),
    /// A modifier tsubame does not know.
    UnknownModifier(String),
    /// A key that types a character, without Ctrl.
    CharacterWithoutCtrl,
    /// A key with Alt: the application's.
    WithAlt,
    /// A command of Google Japanese Input that tsubame does not have.
    NotHere(String),
    /// A command nobody has.
    UnknownCommand(String),
    /// A command that does nothing at the line's stage.
    NothingAt {
        /// The command, as the table writes it.
        command: String,
        /// The line's stage.
        stage: Stage,
    },
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Why::TooLong => write!(
                f,
                "the table is longer than {MAX_TABLE_BYTES} bytes; the rest is left out"
            ),
            Why::TooManyLines => write!(
                f,
                "the table has more than {MAX_TABLE_LINES} lines; the rest is left out"
            ),
            Why::NotThreeFields => {
                f.write_str("expected three fields separated by tabs: status, key, command")
            }
            Why::UnknownStage(stage) => write!(f, "unknown status `{stage}`"),
            Why::NoZeroQuery(stage) => write!(
                f,
                "tsubame has no `{stage}` stage (it suggests nothing before a key is typed)"
            ),
            Why::TypingKey => f.write_str("keys that type a character always type it"),
            Why::NoKey => f.write_str("no key"),
            Why::UnknownKey(key) => write!(f, "unknown key `{key}`"),
            Why::UnknownModifier(modifier) => write!(f, "unknown modifier `{modifier}`"),
            Why::CharacterWithoutCtrl => {
                f.write_str("a key that types a character cannot be bound without Ctrl")
            }
            Why::WithAlt => f.write_str("keys with Alt are the application's"),
            Why::NotHere(command) => write!(f, "tsubame does not have `{command}`"),
            Why::UnknownCommand(command) => write!(f, "unknown command `{command}`"),
            Why::NothingAt { command, stage } => {
                write!(f, "`{command}` does nothing at `{}`", stage.name())
            }
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            f.write_str(&self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

/// A key table that ships with tsubame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Microsoft IME's keys: the default, except on macOS.
    MsIme,
    /// ATOK's keys, as Google Japanese Input has them, with the mode keys
    /// of Microsoft IME's ATOK template.
    Atok,
    /// Kotoeri's keys (macOS), as Google Japanese Input has them: the
    /// default on macOS.
    Kotoeri,
    /// No keys at all: for a complete table of the user's own, such as
    /// one exported from Google Japanese Input.
    None,
}

/// The keys of the system tsubame runs on: Kotoeri's on macOS, where
/// people know them from the input method that comes with it, Microsoft
/// IME's elsewhere. The same as the default of the host's `keys.preset`
/// setting ([`tsubame_ipc::settings::DEFAULT_KEYS_PRESET`]), which a
/// frontend uses until it has asked the host, and for a name it does not
/// know.
impl Default for Preset {
    fn default() -> Preset {
        if cfg!(target_os = "macos") {
            Preset::Kotoeri
        } else {
            Preset::MsIme
        }
    }
}

/// Whose keyboard the keys are on, where that makes a difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// A Mac. Its delete key is the key other keyboards call Backspace;
    /// [`Key::Delete`] takes the fn key too on most of them.
    MacOs,
    /// Any other.
    Other,
}

impl System {
    /// The system this was built for.
    pub const THIS: System = if cfg!(target_os = "macos") {
        System::MacOs
    } else {
        System::Other
    };
}

/// What every preset has on a Mac besides its table: the delete key takes a
/// suggestion off the list with Shift, as [`Key::Delete`] does everywhere.
/// On other keyboards Shift+Backspace goes back to what was typed.
const ON_A_MAC: &str = "Prediction\tShift Backspace\tDeleteSelectedCandidate\n";

impl Preset {
    /// Every preset.
    pub const ALL: [Preset; 4] = [Preset::MsIme, Preset::Atok, Preset::Kotoeri, Preset::None];

    /// The name a setting gives it.
    pub fn name(self) -> &'static str {
        match self {
            Preset::MsIme => "ms-ime",
            Preset::Atok => "atok",
            Preset::Kotoeri => "kotoeri",
            Preset::None => "none",
        }
    }

    /// The preset with this name.
    pub fn parse(name: &str) -> Option<Preset> {
        Preset::ALL
            .into_iter()
            .find(|preset| preset.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The preset as a table, in the format of this module: what is the
    /// same on every system.
    pub fn table(self) -> &'static str {
        match self {
            Preset::MsIme => include_str!("ms-ime.tsv"),
            Preset::Atok => include_str!("atok.tsv"),
            Preset::Kotoeri => include_str!("kotoeri.tsv"),
            Preset::None => "",
        }
    }

    /// The preset's key map on this system.
    pub fn keymap(self) -> Arc<Keymap> {
        self.keymap_on(System::THIS)
    }

    /// The preset's key map on `system`, built once. The empty preset is
    /// empty everywhere.
    pub fn keymap_on(self, system: System) -> Arc<Keymap> {
        const PRESETS: usize = Preset::ALL.len();
        static MAPS: [[OnceLock<Arc<Keymap>>; PRESETS]; 2] =
            [const { [const { OnceLock::new() }; PRESETS] }; 2];
        let cell = &MAPS[system as usize][self as usize];
        Arc::clone(cell.get_or_init(|| {
            let (keymap, _) = Keymap::default().overlaid(self.table());
            Arc::new(match (self, system) {
                (Preset::None, _) | (_, System::Other) => keymap,
                (_, System::MacOs) => keymap.overlaid(ON_A_MAC).0,
            })
        }))
    }
}

/// A key table: which action each key performs at each stage.
#[derive(Clone, Default)]
pub struct Keymap {
    bindings: BTreeMap<(Stage, Chord), Action>,
    /// The same bindings laid out by [`place`], so that a key press is
    /// looked up with one read. Built by [`Keymap::index`].
    fast: Vec<Option<Action>>,
    /// The modifiers the bindings name with the ON key (`[0]`) and the
    /// OFF key (`[1]`), at any stage: one bit for each combination, as
    /// [`modifier_bits`] numbers them. Built by [`Keymap::index`].
    named_with: [u8; 2],
}

/// The combination of modifiers of a chord, as a number from 0 to 7.
fn modifier_bits(chord: Chord) -> usize {
    usize::from(chord.shift) | usize::from(chord.ctrl) << 1 | usize::from(chord.alt) << 2
}

/// Which entry of [`Keymap::named_with`] a key has.
fn on_or_off(key: Key) -> Option<usize> {
    match key {
        Key::ModeOn => Some(0),
        Key::ModeOff => Some(1),
        _ => None,
    }
}

impl PartialEq for Keymap {
    fn eq(&self, other: &Keymap) -> bool {
        self.bindings == other.bindings
    }
}

impl Eq for Keymap {}

/// Places for the keys that are not characters, after the 128 ASCII
/// characters and the 25 function key numbers.
const NAMED_KEYS: usize = 32;
/// Places for one stage and one combination of modifiers.
const KEY_PLACES: usize = 128 + 25 + NAMED_KEYS;
/// Places in [`Keymap::fast`].
const PLACES: usize = Stage::ALL.len() * 8 * KEY_PLACES;

/// Where a chord's binding at a stage is in [`Keymap::fast`]. Keys that
/// cannot be bound have no place.
fn place(stage: Stage, chord: Chord) -> Option<usize> {
    let key = match chord.key {
        Key::Char(c) => c.is_ascii().then_some(c as usize)?,
        Key::Function(n) => (n <= 24).then_some(128 + usize::from(n))?,
        named => {
            let number = match named {
                Key::Space => 0,
                Key::Enter => 1,
                Key::Escape => 2,
                Key::Backspace => 3,
                Key::Tab => 4,
                Key::Delete => 5,
                Key::Insert => 6,
                Key::Left => 7,
                Key::Right => 8,
                Key::Up => 9,
                Key::Down => 10,
                Key::PageUp => 11,
                Key::PageDown => 12,
                Key::Home => 13,
                Key::End => 14,
                Key::Convert => 15,
                Key::NonConvert => 16,
                Key::Hiragana => 17,
                Key::Katakana => 18,
                Key::HalfKatakana => 19,
                Key::FullAlphanumeric => 20,
                Key::HalfAlphanumeric => 21,
                Key::ToggleMode => 22,
                Key::ModeOn => 23,
                Key::ModeOff => 24,
                Key::HiraganaKey => 25,
                Key::KatakanaKey => 26,
                Key::Eisu => 27,
                Key::CapsLock => 28,
                Key::Modifier | Key::Other | Key::Char(_) | Key::Function(_) => return None,
            };
            128 + 25 + number
        }
    };
    Some(((stage as usize) * 8 + modifier_bits(chord)) * KEY_PLACES + key)
}

impl fmt::Debug for Keymap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keymap")
            .field("bindings", &self.bindings.len())
            .finish()
    }
}

impl Keymap {
    /// The action of a key press at a stage, if it has one there or at
    /// the stage it falls back to.
    ///
    /// The ON and OFF keys with modifiers are what the table says they
    /// are; a table that names no binding of the key with those modifiers,
    /// at any stage, gets what the key does alone. Microsoft's template
    /// gives Shift, Ctrl and Alt with them actions of their own, a table
    /// exported from Google Japanese Input names none, and Windows reports
    /// the keys with whatever is held.
    pub fn action(&self, stage: Stage, event: &KeyEvent) -> Option<Action> {
        let found = self.action_here(stage, event);
        match stage.falls_back_to() {
            Some(other) if found.is_none() => self.action_here(other, event),
            _ => found,
        }
    }

    fn action_here(&self, stage: Stage, event: &KeyEvent) -> Option<Action> {
        let chord = Chord::of(event);
        let found = self.bound(stage, chord);
        if found.is_none()
            && let Some(which) = on_or_off(chord.key)
            && self.named_with[which] & (1 << modifier_bits(chord)) == 0
        {
            let alone = Chord {
                shift: false,
                ctrl: false,
                alt: false,
                ..chord
            };
            return self.bound(stage, alone);
        }
        found
    }

    fn bound(&self, stage: Stage, chord: Chord) -> Option<Action> {
        // Keys without a place cannot be bound.
        let at = place(stage, chord)?;
        self.fast.get(at).copied().flatten()
    }

    /// Lays the bindings out in `fast` again; called whenever they
    /// change.
    fn index(&mut self) {
        self.fast.clear();
        self.fast.resize(PLACES, None);
        self.named_with = [0; 2];
        for (&(stage, chord), &action) in &self.bindings {
            if let Some(slot) = place(stage, chord).and_then(|at| self.fast.get_mut(at)) {
                *slot = Some(action);
            }
            if let Some(which) = on_or_off(chord.key) {
                self.named_with[which] |= 1 << modifier_bits(chord);
            }
        }
    }

    /// The bindings, in order of stage and key.
    pub fn bindings(&self) -> impl Iterator<Item = (Stage, Chord, Action)> + '_ {
        self.bindings
            .iter()
            .map(|(&(stage, chord), &action)| (stage, chord, action))
    }

    /// Number of bindings.
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// Whether there are no bindings.
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// This table with the lines of `table` laid over it, and what was
    /// wrong with the lines that were left out. Never fails as a whole:
    /// a table that is too long is read up to its limits.
    pub fn overlaid(&self, table: &str) -> (Keymap, Vec<Problem>) {
        let mut keymap = self.clone();
        // What the table itself has a line about.
        let mut said = BTreeSet::new();
        let mut problems = Vec::new();
        let report = |problems: &mut Vec<Problem>, line: usize, why: Why| {
            if problems.len() < MAX_PROBLEMS {
                problems.push(Problem {
                    line,
                    message: why.to_string(),
                    why,
                });
            }
        };
        let mut text = table;
        if text.len() > MAX_TABLE_BYTES {
            report(&mut problems, 0, Why::TooLong);
            let mut end = MAX_TABLE_BYTES;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text = &text[..end];
        }
        for (index, line) in text.lines().enumerate() {
            let number = index + 1;
            if index >= MAX_TABLE_LINES {
                report(&mut problems, 0, Why::TooManyLines);
                break;
            }
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').map(str::trim).collect();
            let [stage, key, command] = fields[..] else {
                report(&mut problems, number, Why::NotThreeFields);
                continue;
            };
            if stage.eq_ignore_ascii_case("status") {
                continue;
            }
            let Some(stage) = Stage::parse(stage) else {
                let why = if stage.eq_ignore_ascii_case("ZeroQuerySuggestion") {
                    Why::NoZeroQuery(stage.to_string())
                } else {
                    Why::UnknownStage(stage.to_string())
                };
                report(&mut problems, number, why);
                continue;
            };
            if key.eq_ignore_ascii_case("ASCII") || key.eq_ignore_ascii_case("TextInput") {
                // Typing characters is not a binding in tsubame: they are
                // always typed.
                if !command.eq_ignore_ascii_case("InsertCharacter") {
                    report(&mut problems, number, Why::TypingKey);
                }
                continue;
            }
            let chord = match Chord::parse(key) {
                Ok(chord) => chord,
                Err(why) => {
                    report(&mut problems, number, why);
                    continue;
                }
            };
            if command.eq_ignore_ascii_case("None") {
                said.insert((stage, chord));
                keymap.bindings.remove(&(stage, chord));
                continue;
            }
            let Some(action) = Action::parse(command) else {
                let why = if NOT_HERE.iter().any(|c| c.eq_ignore_ascii_case(command)) {
                    Why::NotHere(command.to_string())
                } else {
                    Why::UnknownCommand(command.to_string())
                };
                report(&mut problems, number, why);
                continue;
            };
            if !action.applies_at(stage) {
                let why = Why::NothingAt {
                    command: command.to_string(),
                    stage,
                };
                report(&mut problems, number, why);
                continue;
            }
            said.insert((stage, chord));
            keymap.bindings.insert((stage, chord), action);
        }
        // A key the user gave something to do while converting did that in
        // the list too, until the presets had it take a suggestion off: the
        // user's line still holds there.
        for &(stage, chord) in &said {
            let in_list = (Stage::Prediction, chord);
            if stage == Stage::Converting
                && chord.shift
                && !said.contains(&in_list)
                && self.bindings.get(&in_list) == Some(&Action::DeleteSelectedCandidate)
            {
                keymap.bindings.remove(&in_list);
            }
        }
        keymap.index();
        (keymap, problems)
    }

    /// The table in the format it is read in, one binding per line, with
    /// a header line.
    pub fn to_table(&self) -> String {
        let mut out = String::from("status\tkey\tcommand\n");
        for (stage, chord, action) in self.bindings() {
            out.push_str(stage.name());
            out.push('\t');
            out.push_str(&chord.to_string());
            out.push('\t');
            out.push_str(action.name());
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(key: Key, shift: bool, ctrl: bool, alt: bool) -> KeyEvent {
        KeyEvent {
            key,
            shift,
            ctrl,
            alt,
            kana: None,
        }
    }

    #[test]
    fn every_preset_is_read_without_a_problem() {
        for preset in Preset::ALL {
            let (keymap, problems) = Keymap::default().overlaid(preset.table());
            assert_eq!(problems, [], "{}", preset.name());
            assert_eq!(keymap.is_empty(), preset == Preset::None);
            assert_eq!(*preset.keymap_on(System::Other), keymap);
            // On a Mac a line is added, and takes the place of none.
            let on_a_mac = preset.keymap_on(System::MacOs);
            let added = usize::from(preset != Preset::None);
            assert_eq!(on_a_mac.len(), keymap.len() + added);
            assert_eq!(*preset.keymap(), *preset.keymap_on(System::THIS));
            assert_eq!(Preset::parse(preset.name()), Some(preset));
            // No line is overridden by a later one that says something
            // else (two names of one key may say the same).
            let mut bound = std::collections::HashMap::new();
            for line in preset.table().lines() {
                let (one, _) = Keymap::default().overlaid(line);
                for (stage, chord, action) in one.bindings() {
                    let before = bound.insert((stage, chord), action);
                    assert!(
                        before.is_none_or(|before| before == action),
                        "{}: {line}",
                        preset.name()
                    );
                }
            }
            assert_eq!(bound.len(), keymap.len(), "{}", preset.name());
        }
    }

    #[test]
    fn the_presets_are_the_choices_of_the_setting() {
        use tsubame_ipc::settings::{KEYS_PRESET, spec};
        let setting = spec(KEYS_PRESET).unwrap();
        let names: Vec<&str> = Preset::ALL.iter().map(|p| p.name()).collect();
        assert_eq!(setting.choices(), names);
        assert_eq!(setting.default, Preset::default().name());
    }

    #[test]
    fn every_action_has_a_name_that_reads_back() {
        for (action, name, others, stages) in ACTIONS {
            assert_eq!(Action::parse(name), Some(*action));
            assert_eq!(action.name(), *name);
            for other in *others {
                assert_eq!(Action::parse(other), Some(*action));
            }
            assert_ne!(*stages, 0);
            assert!(!NOT_HERE.contains(name), "{name}");
        }
        assert_eq!(Action::parse("convertnext"), Some(Action::ConvertNext));
        assert_eq!(Action::parse("Reconvert"), Some(Action::Reconvert));
        assert_eq!(Action::parse("Revert"), None);
    }

    #[test]
    fn a_table_reads_back_as_it_was_written() {
        let keymap = Preset::MsIme.keymap();
        let (again, problems) = Keymap::default().overlaid(&keymap.to_table());
        assert_eq!(problems, []);
        assert_eq!(again, *keymap);
    }

    #[test]
    fn the_quick_lookup_agrees_with_the_table() {
        let keys = KEY_NAMES
            .iter()
            .map(|(key, _)| *key)
            .chain((0..=25).map(Key::Function))
            .chain((0..=127u8).map(|b| Key::Char(char::from(b))))
            .chain([Key::Char('あ'), Key::Modifier, Key::Other]);
        let mut places = std::collections::HashSet::new();
        for key in keys {
            for stage in Stage::ALL {
                for m in 0..8 {
                    let chord = Chord {
                        key,
                        shift: m & 1 != 0,
                        ctrl: m & 2 != 0,
                        alt: m & 4 != 0,
                    };
                    match place(stage, chord) {
                        Some(at) => {
                            assert!(at < PLACES, "{chord:?}");
                            assert!(places.insert(at), "{chord:?} shares a place");
                        }
                        // Only what no table can bind has no place.
                        None => assert!(
                            matches!(key, Key::Modifier | Key::Other | Key::Function(25))
                                || matches!(key, Key::Char(c) if !c.is_ascii()),
                            "{chord:?}"
                        ),
                    }
                }
            }
        }
        for preset in Preset::ALL {
            let keymap = preset.keymap();
            for (stage, chord, action) in keymap.bindings() {
                let event = KeyEvent {
                    key: chord.key,
                    shift: chord.shift,
                    ctrl: chord.ctrl,
                    alt: chord.alt,
                    kana: None,
                };
                assert_eq!(keymap.action(stage, &event), Some(action), "{chord:?}");
            }
        }
        // A table that was never laid out answers nothing, and does not
        // fail.
        let empty = Keymap::default();
        assert_eq!(
            empty.action(Stage::Idle, &event(Key::Space, false, false, false)),
            None
        );
    }

    #[test]
    fn chords_are_named_as_google_japanese_input_names_them() {
        for (text, chord) in [
            ("Ctrl Shift Space", event(Key::Space, true, true, false)),
            ("ctrl u", event(Key::Char('u'), false, true, false)),
            ("Ctrl U", event(Key::Char('u'), true, true, false)),
            ("Ctrl @", event(Key::Char('@'), false, true, false)),
            ("Ctrl Shift @", event(Key::Char('@'), false, true, false)),
            (
                "Hankaku/Zenkaku",
                event(Key::ToggleMode, false, false, false),
            ),
            ("Kanji", event(Key::ToggleMode, false, false, false)),
            ("Shift Henkan", event(Key::Convert, true, false, false)),
            ("F10", event(Key::HalfAlphanumeric, false, false, false)),
            ("F12", event(Key::Function(12), false, false, false)),
            ("ESC", event(Key::Escape, false, false, false)),
        ] {
            assert_eq!(Chord::parse(text), Ok(Chord::of(&chord)), "{text}");
        }
        for text in [
            "",
            "a",
            "Shift a",
            "Ctrl Nowhere",
            "Hyper a",
            "Alt Space",
            "F25",
        ] {
            assert!(Chord::parse(text).is_err(), "{text}");
        }
        // How a chord is written reads back as the same chord.
        for text in [
            "Ctrl Shift Space",
            "Ctrl u",
            "Ctrl Shift u",
            "Henkan",
            "Ctrl @",
        ] {
            let chord = Chord::parse(text).unwrap();
            assert_eq!(chord.to_string(), text);
        }
    }

    #[test]
    fn what_a_key_press_is_looked_up_as() {
        // A letter with Ctrl, whatever the case it came in.
        let upper = Chord::of(&event(Key::Char('U'), true, true, false));
        let lower = Chord::of(&event(Key::Char('u'), true, true, false));
        assert_eq!(upper, lower);
        assert_eq!(upper.key, Key::Char('u'));
        // The mode keys without their modifiers.
        let toggle = Chord::of(&event(Key::ToggleMode, true, true, true));
        assert_eq!(toggle, Chord::of(&KeyEvent::plain(Key::ToggleMode)));
    }

    #[test]
    fn a_users_table_is_laid_over_the_preset() {
        let base = Preset::MsIme.keymap();
        let f7 = KeyEvent::plain(Key::Katakana);
        let ctrl_k = event(Key::Char('k'), false, true, false);
        assert_eq!(base.action(Stage::Composing, &f7), Some(Action::ToKatakana));
        assert_eq!(base.action(Stage::Composing, &ctrl_k), None);
        let (keymap, problems) = base.overlaid(
            "# mine\n\
             status\tkey\tcommand\n\
             Composition\tCtrl k\tMoveCursorLeft\n\
             Composition\tF7\tNone\n\
             \n",
        );
        assert_eq!(problems, []);
        assert_eq!(keymap.action(Stage::Composing, &f7), None);
        assert_eq!(
            keymap.action(Stage::Composing, &ctrl_k),
            Some(Action::CursorLeft)
        );
        // Elsewhere the preset is untouched.
        assert_eq!(
            keymap.action(Stage::Converting, &f7),
            Some(Action::ToKatakana)
        );
        assert_eq!(keymap.len(), base.len());
    }

    #[test]
    fn what_is_wrong_is_said_and_left_out() {
        let (keymap, problems) = Keymap::default().overlaid(
            "Composition\tCtrl k\tMoveCursorLeft\n\
             Composition\tCtrl j\n\
             Nowhere\tCtrl j\tCommit\n\
             ZeroQuerySuggestion\tDown\tPredictAndConvert\n\
             Composition\tCtrl Nothing\tCommit\n\
             Composition\tCtrl j\tRevert\n\
             Composition\tCtrl j\tFlyAway\n\
             DirectInput\tCtrl j\tCommit\n\
             Composition\ta\tCommit\n\
             Composition\tASCII\tInsertCharacter\n\
             Composition\tAlt a\tCommit\n",
        );
        assert_eq!(keymap.len(), 1);
        let lines: Vec<usize> = problems.iter().map(|p| p.line).collect();
        assert_eq!(lines, [2, 3, 4, 5, 6, 7, 8, 9, 11]);
        let whys: Vec<&Why> = problems.iter().map(|p| &p.why).collect();
        assert_eq!(
            whys,
            [
                &Why::NotThreeFields,
                &Why::UnknownStage("Nowhere".to_string()),
                &Why::NoZeroQuery("ZeroQuerySuggestion".to_string()),
                &Why::UnknownKey("Nothing".to_string()),
                &Why::NotHere("Revert".to_string()),
                &Why::UnknownCommand("FlyAway".to_string()),
                &Why::NothingAt {
                    command: "Commit".to_string(),
                    stage: Stage::Direct
                },
                &Why::CharacterWithoutCtrl,
                &Why::WithAlt,
            ]
        );
        // The command line prints the message; the reason says the same.
        for problem in &problems {
            assert_eq!(problem.message, problem.why.to_string());
        }
        assert!(
            problems[2].message.contains("ZeroQuerySuggestion"),
            "{}",
            problems[2]
        );
        assert!(
            problems[3].message.contains("unknown key"),
            "{}",
            problems[3]
        );
        assert!(
            problems[4].message.contains("does not have"),
            "{}",
            problems[4]
        );
        assert!(
            problems[5].message.contains("unknown command"),
            "{}",
            problems[5]
        );
        assert!(
            problems[6].message.contains("does nothing"),
            "{}",
            problems[6]
        );
    }

    #[test]
    fn the_suggestion_stages_fall_back_as_in_google_japanese_input() {
        let (keymap, problems) = Keymap::default().overlaid(
            "Composition\tTab\tPredictAndConvert\n\
             Composition\tEnter\tCommit\n\
             Composition\tDown\tCommit\n\
             Suggestion\tDown\tPredictAndConvert\n\
             Suggestion\tShift Enter\tCommitFirstSuggestion\n\
             Conversion\tSpace\tConvertNext\n\
             Conversion\tTab\tPredictAndConvert\n\
             Prediction\tCtrl Delete\tDeleteSelectedCandidate\n\
             Prediction\tUp\tConvertPrev\n",
        );
        assert_eq!(problems, []);
        let at = |stage, key, shift, ctrl| keymap.action(stage, &event(key, shift, ctrl, false));
        // Suggestion: its own lines first, then Composition's.
        assert_eq!(
            at(Stage::Suggestion, Key::Down, false, false),
            Some(Action::PredictAndConvert)
        );
        assert_eq!(
            at(Stage::Composing, Key::Down, false, false),
            Some(Action::Commit)
        );
        assert_eq!(
            at(Stage::Suggestion, Key::Tab, false, false),
            Some(Action::PredictAndConvert)
        );
        assert_eq!(
            at(Stage::Suggestion, Key::Enter, false, false),
            Some(Action::Commit)
        );
        assert_eq!(
            at(Stage::Suggestion, Key::Enter, true, false),
            Some(Action::CommitFirstSuggestion)
        );
        assert_eq!(at(Stage::Composing, Key::Enter, true, false), None);
        // Prediction: its own lines first, then Conversion's; never
        // Composition's.
        assert_eq!(
            at(Stage::Prediction, Key::Space, false, false),
            Some(Action::ConvertNext)
        );
        assert_eq!(
            at(Stage::Prediction, Key::Up, false, false),
            Some(Action::ConvertPrev)
        );
        assert_eq!(at(Stage::Converting, Key::Up, false, false), None);
        assert_eq!(
            at(Stage::Prediction, Key::Delete, false, true),
            Some(Action::DeleteSelectedCandidate)
        );
        assert_eq!(at(Stage::Prediction, Key::Down, false, false), None);
        // A command where it means nothing is said so.
        let (keymap, problems) = Keymap::default().overlaid(
            "Suggestion\tSpace\tConvertNext\n\
             Composition\tShift Enter\tDeleteSelectedCandidate\n\
             Prediction\tShift Enter\tCommitFirstSuggestion\n\
             Precomposition\tTab\tPredictAndConvert\n",
        );
        assert!(keymap.is_empty());
        assert_eq!(problems.len(), 4);
        assert!(problems.iter().all(|p| p.message.contains("does nothing")));
    }

    #[test]
    fn every_preset_binds_the_suggestion_keys() {
        // What each preset is documented to do (docs/suggestions.md).
        let enter_list = [
            (Preset::MsIme, Key::Tab, false, false),
            (Preset::MsIme, Key::Down, false, false),
            (Preset::Atok, Key::Tab, false, false),
            (Preset::Atok, Key::Down, false, false),
            (Preset::Atok, Key::Down, false, true),
            (Preset::Kotoeri, Key::Tab, false, false),
            (Preset::Kotoeri, Key::Down, false, false),
            (Preset::Kotoeri, Key::Char('n'), false, true),
        ];
        for (preset, key, shift, ctrl) in enter_list {
            let keymap = preset.keymap();
            assert_eq!(
                keymap.action(Stage::Suggestion, &event(key, shift, ctrl, false)),
                Some(Action::PredictAndConvert),
                "{} {key:?}",
                preset.name()
            );
        }
        for key in [Key::Tab, Key::Up] {
            assert_eq!(
                Preset::MsIme.keymap().action(
                    Stage::Suggestion,
                    &event(key, key == Key::Tab, false, false)
                ),
                Some(Action::PredictAndConvertPrev),
                "{key:?}"
            );
        }
        for preset in [Preset::MsIme, Preset::Atok, Preset::Kotoeri] {
            let keymap = preset.keymap();
            let name = preset.name();
            let ctrl_delete = event(Key::Delete, false, true, false);
            let shift_delete = event(Key::Delete, true, false, false);
            let shift_backspace = event(Key::Backspace, true, false, false);
            for system in [System::MacOs, System::Other] {
                let keymap = preset.keymap_on(system);
                for key in [&ctrl_delete, &shift_delete] {
                    assert_eq!(
                        keymap.action(Stage::Prediction, key),
                        Some(Action::DeleteSelectedCandidate),
                        "{name} {system:?} {key:?}"
                    );
                }
                // The delete key of a Mac; elsewhere what it was.
                let before = keymap.action(Stage::Converting, &shift_backspace);
                assert_eq!(
                    keymap.action(Stage::Prediction, &shift_backspace),
                    match system {
                        System::MacOs => Some(Action::DeleteSelectedCandidate),
                        System::Other => before,
                    },
                    "{name} {system:?}"
                );
                assert_eq!(
                    before,
                    (preset == Preset::MsIme).then_some(Action::Cancel),
                    "{name}"
                );
                // With nothing selected none of them takes anything off.
                for key in [&ctrl_delete, &shift_delete, &shift_backspace] {
                    assert_ne!(
                        keymap.action(Stage::Suggestion, key),
                        Some(Action::DeleteSelectedCandidate)
                    );
                }
            }
            // In the list: Space and Tab move on, Enter commits, Esc leaves.
            let next = keymap.action(Stage::Prediction, &KeyEvent::plain(Key::Space));
            assert!(
                matches!(next, Some(Action::ConvertNext | Action::CandidateNext)),
                "{name}"
            );
            let tab = keymap.action(Stage::Prediction, &KeyEvent::plain(Key::Tab));
            assert!(
                matches!(tab, Some(Action::PredictAndConvert | Action::CandidateNext)),
                "{name}"
            );
            assert_eq!(
                keymap.action(Stage::Prediction, &KeyEvent::plain(Key::Enter)),
                Some(Action::Commit),
                "{name}"
            );
            assert!(
                matches!(
                    keymap.action(Stage::Prediction, &KeyEvent::plain(Key::Escape)),
                    Some(Action::Cancel | Action::StepBack)
                ),
                "{name}"
            );
            let shift_enter = event(Key::Enter, true, false, false);
            let first = keymap.action(Stage::Suggestion, &shift_enter);
            if preset == Preset::MsIme {
                // Here Shift+Enter commits what was typed, as it does
                // without suggestions.
                assert_eq!(first, Some(Action::Commit));
            } else {
                assert_eq!(first, Some(Action::CommitFirstSuggestion), "{name}");
            }
        }
        assert_eq!(
            Preset::Atok
                .keymap()
                .action(Stage::Suggestion, &event(Key::Enter, false, true, false)),
            Some(Action::CommitFirstSuggestion)
        );
    }

    /// A user's own line decides what a key does in the list, also one about
    /// converting, which held in the list before the presets had a line for
    /// the key there.
    #[test]
    fn a_users_line_comes_before_the_keys_that_take_a_suggestion_off() {
        let delete = event(Key::Delete, true, false, false);
        let backspace = event(Key::Backspace, true, false, false);
        let ctrl_delete = event(Key::Delete, false, true, false);
        let removes = Some(Action::DeleteSelectedCandidate);
        let table = |table: &str| {
            let (keymap, problems) = Preset::Kotoeri.keymap_on(System::MacOs).overlaid(table);
            assert_eq!(problems, []);
            let in_list = |key| keymap.action(Stage::Prediction, key);
            [in_list(&delete), in_list(&backspace), in_list(&ctrl_delete)]
        };
        assert_eq!(table(""), [removes; 3]);
        // At the list's own stage.
        assert_eq!(
            table("Prediction\tShift Delete\tNone\nPrediction\tShift Backspace\tCancel\n"),
            [None, Some(Action::Cancel), removes]
        );
        // While converting; Ctrl+Delete was the list's before and stays so.
        assert_eq!(
            table(
                "Conversion\tShift Delete\tCommit\n\
                 Conversion\tShift Backspace\tCancel\n\
                 Conversion\tCtrl Delete\tCancel\n"
            ),
            [Some(Action::Commit), Some(Action::Cancel), removes]
        );
        // Both, in either order: the list's own line.
        for lines in [
            "Prediction\tShift Delete\tDeleteSelectedCandidate\nConversion\tShift Delete\tCommit\n",
            "Conversion\tShift Delete\tCommit\nPrediction\tShift Delete\tDeleteSelectedCandidate\n",
        ] {
            assert_eq!(table(lines), [removes; 3]);
        }
        // Another stage's line is about something else.
        assert_eq!(
            table("Composition\tShift Delete\tDelete\nComposition\tShift Backspace\tBackspace\n"),
            [removes; 3]
        );
        // The empty preset has no keys but the table's: a table exported
        // from Google Japanese Input, which binds Ctrl+Delete only.
        let (keymap, _) = Preset::None
            .keymap_on(System::MacOs)
            .overlaid("Prediction\tCtrl Delete\tDeleteSelectedCandidate\n");
        assert_eq!(keymap.action(Stage::Prediction, &ctrl_delete), removes);
        assert_eq!(keymap.action(Stage::Prediction, &delete), None);
        assert_eq!(keymap.action(Stage::Prediction, &backspace), None);
    }

    #[test]
    fn every_preset_jumps_to_an_unsure_phrase_with_a_key_no_one_else_uses() {
        let jump = event(Key::Char('.'), false, true, false);
        for preset in [Preset::MsIme, Preset::Atok, Preset::Kotoeri] {
            let keymap = preset.keymap();
            let name = preset.name();
            for stage in [Stage::Composing, Stage::Converting] {
                assert_eq!(
                    keymap.action(stage, &jump),
                    Some(Action::NextUnsure),
                    "{name} {stage:?}"
                );
            }
            // Without a composition the key is the application's.
            for stage in [Stage::Direct, Stage::Idle] {
                assert_eq!(keymap.action(stage, &jump), None, "{name} {stage:?}");
            }
            // The preset binds the key to nothing else, and nothing else to
            // the command.
            for (stage, chord, action) in keymap.bindings() {
                if action == Action::NextUnsure {
                    assert!(
                        matches!(stage, Stage::Composing | Stage::Converting),
                        "{name} {stage:?}"
                    );
                    assert_eq!(chord.to_string(), "Ctrl .", "{name}");
                } else {
                    assert_ne!(chord.to_string(), "Ctrl .", "{name} {action:?}");
                }
            }
        }
    }

    #[test]
    fn a_table_is_read_within_its_limits() {
        // Too many lines: the first ones count.
        let line = "Composition\tCtrl k\tCommit\n";
        assert!(line.len() * (MAX_TABLE_LINES + 10) < MAX_TABLE_BYTES);
        let (keymap, problems) = Keymap::default().overlaid(&line.repeat(MAX_TABLE_LINES + 10));
        assert_eq!(keymap.len(), 1);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, 0);
        // Too long: cut, and never in the middle of a character.
        let long = format!("{}\n", "#あ".repeat(MAX_TABLE_BYTES));
        let (keymap, problems) = Keymap::default().overlaid(&long);
        assert!(keymap.is_empty());
        assert_eq!(problems.len(), 1);
        // Garbage of every kind: lines are left out, nothing more.
        let garbage: String = (0u32..2000)
            .filter_map(|n| char::from_u32(n * 37 % 0x3100))
            .collect();
        let (_, problems) = Keymap::default().overlaid(&garbage);
        assert!(problems.len() <= MAX_PROBLEMS);
    }
}
