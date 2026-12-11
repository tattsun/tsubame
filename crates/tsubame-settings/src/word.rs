//! The word registration window: four fields, checked before anything is
//! sent, and the parts of speech offered.

use tsubame_core::kana::to_hiragana;
use tsubame_core::user::dictionary::{MAX_FIELD_BYTES, MAX_POS_BYTES, pos_kind};
use tsubame_core::{EntryError, PosKind, UserEntry};

use crate::host::{HostError, UserDataHost};

/// The parts of speech the window offers, in its order: the ones people
/// register most (names, places, abbreviations, emoticons) first, as
/// Microsoft IME's window offers them, then the rest of the names Google
/// Japanese Input uses, in its order, with tsubame's two verb types that
/// Google Japanese Input does not have (`動詞ワ行ウ音便`, `動詞カ行促音便`)
/// after their rows. Every one is a name tsubame knows.
pub const POS_CHOICES: &[&str] = &[
    "名詞",
    "人名",
    "姓",
    "名",
    "地名",
    "組織",
    "固有名詞",
    "短縮よみ",
    "顔文字",
    "記号",
    "品詞なし",
    "名詞サ変",
    "名詞形動",
    "数",
    "アルファベット",
    "副詞",
    "連体詞",
    "接続詞",
    "感動詞",
    "接頭語",
    "助数詞",
    "接尾一般",
    "接尾人名",
    "接尾地名",
    "動詞ワ行五段",
    "動詞ワ行ウ音便",
    "動詞カ行五段",
    "動詞カ行促音便",
    "動詞サ行五段",
    "動詞タ行五段",
    "動詞ナ行五段",
    "動詞マ行五段",
    "動詞ラ行五段",
    "動詞ガ行五段",
    "動詞バ行五段",
    "動詞ハ行四段",
    "動詞一段",
    "動詞カ変",
    "動詞サ変",
    "動詞ザ変",
    "動詞ラ変",
    "形容詞",
    "終助詞",
    "句読点",
    "独立語",
    "抑制単語",
    "サジェストのみ",
];

/// The part of speech chosen when the window opens.
pub const DEFAULT_POS: &str = "名詞";

/// What is wrong with the fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormError {
    NoWord,
    NoReading,
    /// A field is longer than the protocol and the file allow.
    TooLong,
    /// A tab, a line break or another control character.
    ControlCharacter,
    /// The reading has characters that typing never produces (kanji):
    /// the word could never be converted to.
    ReadingNotTypable,
    /// The reading starts with `#` or `!`, which the dictionary file would
    /// read back as a comment.
    ReadingCommentMarker,
}

/// The contents of the word registration window.
#[derive(Clone, PartialEq, Eq)]
pub struct WordForm {
    pub word: String,
    pub reading: String,
    pub pos: String,
    pub comment: String,
}

/// The user's words: sizes only.
impl std::fmt::Debug for WordForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WordForm")
            .field("word_bytes", &self.word.len())
            .field("reading_bytes", &self.reading.len())
            .field("pos", &self.pos.len())
            .finish_non_exhaustive()
    }
}

impl Default for WordForm {
    fn default() -> Self {
        WordForm {
            word: String::new(),
            reading: String::new(),
            pos: DEFAULT_POS.to_string(),
            comment: String::new(),
        }
    }
}

/// The longest selection taken into the form, in characters. Longer
/// selections are not a word; the form then starts empty.
pub const MAX_SELECTION_CHARS: usize = 64;

impl WordForm {
    /// The form as it opens with `selection` (the text selected in the
    /// application, if any) filled in, as Microsoft IME and Google Japanese
    /// Input do.
    ///
    /// The selection is the word. If it is all kana it is also the reading
    /// (in hiragana). Otherwise the reading is left for the user: finding
    /// the reading of a written word is the reverse lookup that
    /// reconversion is adding to the engine, and this form will use it
    /// once it exists. A selection of more than one line, or longer than
    /// [`MAX_SELECTION_CHARS`], is not taken.
    pub fn from_selection(selection: &str) -> WordForm {
        let mut form = WordForm::default();
        let text = selection.trim();
        if text.is_empty()
            || text.chars().count() > MAX_SELECTION_CHARS
            || text.chars().any(char::is_control)
        {
            return form;
        }
        form.word = text.to_string();
        if text.chars().all(is_kana) {
            form.reading = to_hiragana(text);
        }
        form
    }

    /// Checks the fields and makes the entry to send. The same checks the
    /// host makes, plus one of its own: a reading with kanji in it.
    pub fn entry(&self) -> Result<UserEntry, FormError> {
        if self.word.trim().is_empty() {
            return Err(FormError::NoWord);
        }
        if self.reading.trim().is_empty() {
            return Err(FormError::NoReading);
        }
        if self.reading.chars().any(is_kanji) {
            return Err(FormError::ReadingNotTypable);
        }
        if self.pos.len() > MAX_POS_BYTES {
            return Err(FormError::TooLong);
        }
        UserEntry::with_comment(&self.reading, &self.word, &self.pos, &self.comment).map_err(
            |error| match error {
                EntryError::Empty => FormError::NoWord,
                EntryError::TooLong | EntryError::Full => FormError::TooLong,
                EntryError::ControlCharacter => FormError::ControlCharacter,
                EntryError::CommentMarker => FormError::ReadingCommentMarker,
            },
        )
    }

    /// Whether a field is over the limit, for a window that wants to say so
    /// while the user types.
    pub fn too_long(&self) -> bool {
        [&self.word, &self.reading, &self.comment]
            .iter()
            .any(|f| f.trim().len() > MAX_FIELD_BYTES)
    }

    /// Whether the chosen part of speech is one tsubame converts with as
    /// named (rather than as a noun).
    pub fn pos_is_known(&self) -> bool {
        pos_kind(&self.pos) != PosKind::Unknown
    }

    /// Registers the word.
    pub fn register(&self, host: &dyn UserDataHost) -> Result<Registered, RegisterError> {
        let entry = self.entry().map_err(RegisterError::Form)?;
        match host.add(&entry) {
            Ok(true) => Ok(Registered::Added),
            Ok(false) => Ok(Registered::AlreadyThere),
            Err(error) => Err(RegisterError::Host(error)),
        }
    }
}

/// What registering did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registered {
    Added,
    /// The dictionary had the word with this reading and part of speech;
    /// its comment is now the one in the form.
    AlreadyThere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterError {
    Form(FormError),
    Host(HostError),
}

fn is_kana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ' | 'ー' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ')
}

fn is_kanji(c: char) -> bool {
    matches!(c,
        '\u{3400}'..='\u{4dbf}'   // CJK Unified Ideographs Extension A
        | '\u{4e00}'..='\u{9fff}' // CJK Unified Ideographs
        | '\u{f900}'..='\u{faff}' // CJK Compatibility Ideographs
        | '\u{20000}'..='\u{3134f}' // Extensions B to H
        | '々' | '〆')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_is_a_known_part_of_speech() {
        for name in POS_CHOICES {
            assert_ne!(pos_kind(name), PosKind::Unknown, "{name}");
        }
        assert_eq!(POS_CHOICES[0], DEFAULT_POS);
        let mut sorted = POS_CHOICES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), POS_CHOICES.len(), "no name twice");
    }

    #[test]
    fn a_selection_fills_in_the_form() {
        let form = WordForm::from_selection("  燕三条  ");
        assert_eq!((&*form.word, &*form.reading), ("燕三条", ""));
        assert_eq!(form.pos, DEFAULT_POS);
        let form = WordForm::from_selection("ツバメ");
        assert_eq!((&*form.word, &*form.reading), ("ツバメ", "つばめ"));
        let form = WordForm::from_selection("すーぱー");
        assert_eq!(form.reading, "すーぱー");
        // Not a word: several lines, or a paragraph.
        assert_eq!(
            WordForm::from_selection("一行目\n二行目"),
            WordForm::default()
        );
        assert_eq!(
            WordForm::from_selection(&"あ".repeat(MAX_SELECTION_CHARS + 1)),
            WordForm::default()
        );
        assert_eq!(WordForm::from_selection(""), WordForm::default());
    }

    #[test]
    fn the_fields_are_checked_before_anything_is_sent() {
        let form = |word: &str, reading: &str| WordForm {
            word: word.to_string(),
            reading: reading.to_string(),
            ..WordForm::default()
        };
        assert_eq!(form("", "つばめ").entry(), Err(FormError::NoWord));
        assert_eq!(form("燕", " ").entry(), Err(FormError::NoReading));
        assert_eq!(form("燕", "燕").entry(), Err(FormError::ReadingNotTypable));
        assert_eq!(
            form("燕", &"つ".repeat(101)).entry(),
            Err(FormError::TooLong)
        );
        assert!(form("燕", &"つ".repeat(101)).too_long());
        assert_eq!(
            form("燕\tx", "つばめ").entry(),
            Err(FormError::ControlCharacter)
        );
        // Katakana readings are folded, as everywhere.
        let entry = form("燕", "ツバメ").entry().unwrap();
        assert_eq!(entry.reading, "つばめ");
        // Readings that are not kana but can be typed are allowed: short
        // forms like `@@` for an address.
        assert!(form("someone@example.com", "@@").entry().is_ok());
        assert!(
            !WordForm {
                pos: "謎".to_string(),
                ..form("x", "x")
            }
            .pos_is_known()
        );
    }
}
