//! The user dictionary: the user's own words, and the text format they are
//! kept in.
//!
//! The format is the tab-separated one that Google Japanese Input and Mozc
//! export, so that a dictionary can be brought over, and taken back, without
//! conversion:
//!
//! ```text
//! reading <TAB> word <TAB> part of speech <TAB> comment
//! ```
//!
//! The part of speech is one of the Japanese names those programs show
//! (`名詞`, `人名`, `動詞ラ行五段`, …). [`pos_kind`] maps each to a class of the
//! Mozc dictionary data tsubame converts with; see there for what happens to
//! the ones that do not map.

use std::collections::HashMap;
use std::fmt;

use crate::dict::source::{ConjugationType, MOZC_CONJUGATIONS};
use crate::kana::to_hiragana;

/// Longest reading or word of an entry, in bytes of UTF-8 (the limit Mozc
/// uses).
pub const MAX_FIELD_BYTES: usize = 300;
/// Longest part-of-speech name, in bytes.
pub const MAX_POS_BYTES: usize = 64;
/// Most entries a user dictionary may hold.
pub const MAX_ENTRIES: usize = 100_000;
/// Most entries one reading may have. Each entry added to a reading is
/// compared with the others of that reading, so without a limit an import
/// of many words under one reading took time that grew with the square of
/// their number (16,000 took most of a minute, and 100,000 would have taken
/// half an hour, holding the dictionary all the while). Ordinary
/// dictionaries have a handful per reading.
pub const MAX_ENTRIES_PER_READING: usize = 1_024;
/// Most characters the readings of all entries together may have. Each
/// character of a reading that no other entry shares costs a node of the
/// index (some hundreds of bytes with the forms of a conjugated word), and
/// the index is built again at every start: 100,000 entries with readings
/// of the longest allowed length took some 4.6 GiB. A million characters
/// (ten per entry for a full dictionary, about twice what an ordinary one
/// has) keeps the worst case near what a full ordinary dictionary takes.
pub const MAX_READING_CHARS: usize = 1_000_000;
/// Largest user-dictionary file that is read, in bytes.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;

/// First line of a file written by tsubame. A comment as far as Mozc's
/// importer is concerned.
const HEADER: &str = "# tsubame user dictionary: reading<TAB>word<TAB>part of speech<TAB>comment";

/// One entry of the user dictionary.
#[derive(Clone, PartialEq, Eq)]
pub struct UserEntry {
    /// How the word is typed, in hiragana.
    pub reading: String,
    /// How the word is written.
    pub word: String,
    /// The part of speech as the user's dictionary names it (`名詞`, `人名`,
    /// …). Kept verbatim, also when tsubame does not know the name.
    pub pos: String,
    /// Free text; not used for conversion.
    pub comment: String,
}

/// The user's words are the user's typing: print sizes, never contents.
impl fmt::Debug for UserEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserEntry")
            .field("reading_bytes", &self.reading.len())
            .field("word_bytes", &self.word.len())
            .finish_non_exhaustive()
    }
}

/// Why an entry was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryError {
    /// The reading or the word is empty.
    Empty,
    /// A field is longer than [`MAX_FIELD_BYTES`] (or [`MAX_POS_BYTES`]).
    TooLong,
    /// A field contains a tab, a line break or another control character.
    ControlCharacter,
    /// The dictionary already holds [`MAX_ENTRIES`] entries, or the
    /// reading [`MAX_ENTRIES_PER_READING`], or the readings together
    /// [`MAX_READING_CHARS`] characters.
    Full,
    /// The reading starts with `#` or `!`. The file format reads a line
    /// that starts so as a comment, so the entry would be lost the next
    /// time the file is read. (Typing never produces such a reading: in
    /// Japanese input those keys give `＃` and `！`.)
    CommentMarker,
}

impl fmt::Display for EntryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EntryError::Empty => "the reading and the word must not be empty",
            EntryError::TooLong => "a field is too long",
            EntryError::ControlCharacter => "a field contains a control character",
            EntryError::Full => "the user dictionary is full",
            EntryError::CommentMarker => "the reading must not start with # or !",
        })
    }
}

impl std::error::Error for EntryError {}

impl UserEntry {
    /// An entry with the given reading, word and part of speech, and no
    /// comment. Katakana in the reading is folded to hiragana.
    pub fn new(reading: &str, word: &str, pos: &str) -> Result<Self, EntryError> {
        Self::with_comment(reading, word, pos, "")
    }

    /// Like [`UserEntry::new`], with a comment.
    pub fn with_comment(
        reading: &str,
        word: &str,
        pos: &str,
        comment: &str,
    ) -> Result<Self, EntryError> {
        let entry = UserEntry {
            reading: to_hiragana(reading.trim()),
            word: word.trim().to_string(),
            pos: pos.trim().to_string(),
            comment: comment.trim().to_string(),
        };
        entry.validate()?;
        Ok(entry)
    }

    fn validate(&self) -> Result<(), EntryError> {
        if self.reading.is_empty() || self.word.is_empty() {
            return Err(EntryError::Empty);
        }
        if self.reading.len() > MAX_FIELD_BYTES
            || self.word.len() > MAX_FIELD_BYTES
            || self.comment.len() > MAX_FIELD_BYTES
            || self.pos.len() > MAX_POS_BYTES
        {
            return Err(EntryError::TooLong);
        }
        let fields = [&self.reading, &self.word, &self.pos, &self.comment];
        if fields.iter().any(|f| f.chars().any(char::is_control)) {
            return Err(EntryError::ControlCharacter);
        }
        if self.reading.starts_with(['#', '!']) {
            return Err(EntryError::CommentMarker);
        }
        Ok(())
    }

    /// What the entry's part of speech means to tsubame.
    pub fn kind(&self) -> PosKind {
        pos_kind(&self.pos)
    }

    /// How the entry conjugates, if it is a verb or an adjective whose word
    /// and reading end as the dictionary form of its type does and are
    /// longer than that ending. `None` for every other entry: a noun, or
    /// `走り` given as `動詞ラ行五段`, which is converted as written only.
    pub fn conjugation(&self) -> Option<&'static ConjugationType> {
        let name = conjugation_name(&self.pos, &self.word, &self.reading)?;
        let kind = MOZC_CONJUGATIONS.iter().find(|kind| kind.name == name)?;
        let stem = |text: &str, ending: &str| {
            text.strip_suffix(ending)
                .is_some_and(|stem| !stem.is_empty())
        };
        (stem(&self.word, kind.value_ending) && stem(&self.reading, kind.key_ending))
            .then_some(kind)
    }

    /// Whether the part of speech is a verb's or an adjective's.
    pub fn is_verb_or_adjective(&self) -> bool {
        conjugation_name(&self.pos, "", "").is_some()
    }
}

/// The conjugation type ([`MOZC_CONJUGATIONS`]) of a verb or adjective of
/// part of speech `pos` written `word` and read `reading`.
fn conjugation_name(pos: &str, word: &str, reading: &str) -> Option<&'static str> {
    Some(match pos {
        "動詞ワ行五段" => "godan-wa",
        "動詞ワ行ウ音便" => "godan-wa-u",
        "動詞カ行五段" => "godan-ka",
        "動詞カ行促音便" => "godan-ka-tsu",
        "動詞サ行五段" => "godan-sa",
        "動詞タ行五段" => "godan-ta",
        "動詞ナ行五段" => "godan-na",
        "動詞マ行五段" => "godan-ma",
        "動詞ラ行五段" => "godan-ra",
        "動詞ガ行五段" => "godan-ga",
        "動詞バ行五段" => "godan-ba",
        "動詞ハ行四段" => "yodan-ha",
        "動詞一段" => "ichidan",
        "動詞カ変" if word.ends_with("くる") => "kahen-kana",
        "動詞カ変" => "kahen",
        "動詞サ変" => "sahen",
        "動詞ザ変" => "zahen",
        "動詞ラ変" => "rahen",
        // As the system dictionary has them: `美しい`, `大きい` (stem in
        // `し`, `き`) are of the `イ段` type, `高い`, `青い` are not. The
        // two differ in the form before ございます (`美しゅう`, `高う`) and
        // in their classes.
        "形容詞" => {
            let stem_end = reading
                .strip_suffix('い')
                .and_then(|stem| stem.chars().last());
            if stem_end.is_some_and(|c| "いきぎしじちぢにひびぴみりゐ".contains(c)) {
                "adjective-i"
            } else {
                "adjective"
            }
        }
        _ => return None,
    })
}

/// What a part-of-speech name of a user dictionary means to tsubame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PosKind {
    /// An ordinary word of the class the dictionary's metadata lists under
    /// this name (`pos.<name>`; see `MOZC_POS_CLASSES`).
    Class(&'static str),
    /// `サジェストのみ`: a word to suggest while typing but never to convert
    /// to. tsubame has no suggestions, so the entry is kept in the file and
    /// not used.
    SuggestionOnly,
    /// `抑制単語`: not a word to add but one to take away. The system
    /// dictionary's entries with this reading and this spelling are never
    /// offered.
    Suppress,
    /// A name tsubame does not know. The entry is kept under its name and
    /// converted as a plain noun.
    Unknown,
}

/// Maps a part-of-speech name as Google Japanese Input and Mozc export it.
///
/// Every name of their list is known. What tsubame does with each:
///
/// * Nouns, names, numerals, symbols, adverbs, prefixes, suffixes and the
///   other words that do not conjugate get the class Mozc gives them.
/// * `品詞なし` is a noun that takes する and `短縮よみ` a plain noun, as in
///   Mozc; `顔文字` and `独立語` are general symbols, as in Mozc.
/// * **Verbs and adjectives conjugate**, as in Mozc: `走る` entered as
///   `動詞ラ行五段` makes `走ら`, `走り`, `走っ`, `走れ`, `走ろ`… with the
///   class of each form, so `走った` and `走らない` convert
///   ([`UserEntry::conjugation`]). The dictionary form has the class of
///   its row here; the other forms come from the dictionary's tables. A
///   verb whose word or reading does not end as its dictionary form does
///   is registered in the form written only.
/// * `動詞カ行促音便` (`行く`: `行った`) and `動詞ワ行ウ音便` (`問う`:
///   `問うた`) are tsubame's names for two types Microsoft IME has and
///   Google Japanese Input does not (it conjugates them as `動詞カ行五段`
///   and `動詞ワ行五段`, `行いた`, `問った`).
/// * `サジェストのみ` is kept and not used; `抑制単語` hides system entries
///   ([`PosKind`]).
/// * An empty name is a noun. **Any other name is kept as written and
///   treated as a noun** ([`PosKind::Unknown`]); imports count these and
///   report the names.
pub fn pos_kind(name: &str) -> PosKind {
    let class = match name {
        "" | "名詞" | "短縮よみ" => "noun",
        "品詞なし" | "名詞サ変" => "suru-noun",
        "固有名詞" => "proper",
        "人名" => "person",
        "姓" => "family-name",
        "名" => "given-name",
        "組織" => "organization",
        "地名" => "place",
        "名詞形動" => "adjectival-noun",
        "数" => "number",
        "アルファベット" => "alphabet",
        "記号" | "顔文字" | "独立語" => "symbol",
        "副詞" => "adverb",
        "連体詞" => "adnominal",
        "接続詞" => "conjunction",
        "感動詞" => "interjection",
        "接頭語" => "prefix",
        "助数詞" => "counter",
        "接尾一般" => "suffix",
        "接尾人名" => "person-suffix",
        "接尾地名" => "place-suffix",
        "動詞ワ行五段" | "動詞ワ行ウ音便" => "verb-wa",
        // One class for these rows, as in Mozc.
        "動詞カ行五段"
        | "動詞カ行促音便"
        | "動詞サ行五段"
        | "動詞タ行五段"
        | "動詞ナ行五段"
        | "動詞マ行五段"
        | "動詞ラ行五段"
        | "動詞ガ行五段"
        | "動詞バ行五段"
        | "動詞ハ行四段" => "verb-godan",
        "動詞一段" => "verb-ichidan",
        "動詞カ変" => "verb-kuru",
        "動詞サ変" | "動詞ザ変" => "verb-suru",
        "動詞ラ変" => "verb-ra",
        "形容詞" => "adjective",
        "終助詞" => "final-particle",
        "句読点" => "punctuation",
        "サジェストのみ" => return PosKind::SuggestionOnly,
        "抑制単語" => return PosKind::Suppress,
        _ => return PosKind::Unknown,
    };
    PosKind::Class(class)
}

/// What reading a file of entries came to.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Entries added.
    pub added: usize,
    /// Entries that were already there (same reading, word and part of
    /// speech).
    pub duplicates: usize,
    /// Lines that are not an entry: too few fields, an empty or over-long
    /// field, a control character.
    pub invalid_lines: usize,
    /// Entries left out at one of the dictionary's limits ([`MAX_ENTRIES`],
    /// [`MAX_ENTRIES_PER_READING`], [`MAX_READING_CHARS`]); the import goes
    /// on with the next, as the settings program's and `tsubame userdict
    /// import` do.
    pub over_limit: usize,
    /// Of the entries added, how many are kept but not used (`サジェストのみ`).
    pub unused: usize,
    /// Of the entries added, how many hide system entries (`抑制単語`).
    pub suppressions: usize,
    /// Part-of-speech names that are not known, with how many added entries
    /// carry each. Those entries are treated as nouns.
    pub unknown_pos: Vec<(String, usize)>,
    /// Where each name is in `unknown_pos`: a file can carry as many names
    /// as entries, and a search per entry was quadratic.
    unknown_at: HashMap<String, usize>,
}

/// Part-of-speech names are the user's text too.
impl fmt::Debug for ImportReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportReport")
            .field("added", &self.added)
            .field("duplicates", &self.duplicates)
            .field("invalid_lines", &self.invalid_lines)
            .field("over_limit", &self.over_limit)
            .field("unused", &self.unused)
            .field("suppressions", &self.suppressions)
            .field("unknown_pos_names", &self.unknown_pos.len())
            .finish()
    }
}

impl ImportReport {
    pub(crate) fn count_added(&mut self, entry: &UserEntry) {
        self.added += 1;
        match entry.kind() {
            PosKind::Class(_) => {}
            PosKind::SuggestionOnly => self.unused += 1,
            PosKind::Suppress => self.suppressions += 1,
            PosKind::Unknown => match self.unknown_at.get(&entry.pos) {
                Some(&at) => self.unknown_pos[at].1 += 1,
                None => {
                    self.unknown_at
                        .insert(entry.pos.clone(), self.unknown_pos.len());
                    self.unknown_pos.push((entry.pos.clone(), 1));
                }
            },
        }
    }
}

/// Decodes the bytes of a dictionary file: UTF-8, with or without a byte
/// order mark, or UTF-16 with one (Microsoft's input method exports that).
/// `None` if the bytes are neither.
pub fn decode_text(bytes: &[u8]) -> Option<String> {
    let utf16 = |bytes: &[u8], big_endian: bool| -> Option<String> {
        if !bytes.len().is_multiple_of(2) {
            return None;
        }
        let units = bytes.as_chunks::<2>().0.iter().map(|&pair| {
            if big_endian {
                u16::from_be_bytes(pair)
            } else {
                u16::from_le_bytes(pair)
            }
        });
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .ok()
    };
    match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => std::str::from_utf8(rest).ok().map(str::to_string),
        [0xff, 0xfe, rest @ ..] => utf16(rest, false),
        [0xfe, 0xff, rest @ ..] => utf16(rest, true),
        _ => std::str::from_utf8(bytes).ok().map(str::to_string),
    }
}

/// One line of a dictionary file.
pub(crate) enum Line {
    /// Empty, or a comment (`#…`, or `!…` as Microsoft's exports use).
    Skip,
    Entry(UserEntry),
    Invalid,
}

pub(crate) fn parse_line(line: &str) -> Line {
    let line = line.trim_end_matches('\r');
    if line.trim().is_empty() || line.starts_with('#') || line.starts_with('!') {
        return Line::Skip;
    }
    let mut fields = line.split('\t');
    let (Some(reading), Some(word)) = (fields.next(), fields.next()) else {
        return Line::Invalid;
    };
    let pos = fields.next().unwrap_or("");
    let comment = fields.next().unwrap_or("");
    match UserEntry::with_comment(reading, word, pos, comment) {
        Ok(entry) => Line::Entry(entry),
        Err(_) => Line::Invalid,
    }
}

/// tsubame's names for two verb types that Google Japanese Input does not
/// have, each with the name of the type it conjugates such verbs as.
/// Mozc's importer drops an entry whose part of speech it does not know
/// (read in its source; not tried with Google Japanese Input).
const GOOGLE_NAMES: [(&str, &str); 2] = [
    ("動詞カ行促音便", "動詞カ行五段"),
    ("動詞ワ行ウ音便", "動詞ワ行五段"),
];

/// Start of the comment [`export_entries`] writes before an entry it gave
/// Google Japanese Input's name: the rest of the line is tsubame's.
const NAME_NOTE: &str = "#tsubame-pos\t";

/// Reads the lines of a dictionary file in order, as [`parse_line`] does,
/// and gives an entry that [`export_entries`] wrote under Google Japanese
/// Input's name its own back.
#[derive(Default)]
pub(crate) struct LineReader {
    /// tsubame's name and Google's, from a note on the line before.
    note: Option<(&'static str, &'static str)>,
}

impl LineReader {
    pub(crate) fn read(&mut self, line: &str) -> Line {
        let note = self.note.take();
        if let Some(name) = line.trim_end_matches('\r').strip_prefix(NAME_NOTE) {
            self.note = GOOGLE_NAMES.into_iter().find(|(ours, _)| *ours == name);
            return Line::Skip;
        }
        match parse_line(line) {
            Line::Entry(mut entry) => {
                // Only for the entry right after the note, and only if it
                // still has the name the note goes with.
                if let Some((ours, google)) = note
                    && entry.pos == google
                {
                    entry.pos = ours.to_string();
                }
                Line::Entry(entry)
            }
            other => other,
        }
    }
}

/// The entries of a dictionary file, in the order of the file, and the
/// numbers (from 1) of the lines that are neither an entry, a comment nor
/// empty.
///
/// For tools that want to show what an import would do before doing it;
/// [`crate::UserData::import_entries`] reads a file in one step.
pub fn parse_entries(text: &str) -> (Vec<UserEntry>, Vec<usize>) {
    let mut entries = Vec::new();
    let mut invalid = Vec::new();
    let mut reader = LineReader::default();
    for (number, line) in text.lines().enumerate() {
        match reader.read(line) {
            Line::Skip => {}
            Line::Entry(entry) => entries.push(entry),
            Line::Invalid => invalid.push(number + 1),
        }
    }
    (entries, invalid)
}

/// Writes entries in the format [`parse_entries`] reads, under tsubame's
/// names, with a header line that is a comment to Google Japanese Input
/// too. The host keeps its file in this form; a file for a person to take
/// elsewhere is [`export_entries`].
pub fn format_entries<'a>(entries: impl Iterator<Item = &'a UserEntry>) -> String {
    let mut out = String::from(HEADER);
    out.push('\n');
    for entry in entries {
        push_line(&mut out, entry, &entry.pos);
    }
    out
}

/// Writes entries for Google Japanese Input (or Mozc) to import, and for
/// tsubame to read back as they were.
///
/// The format of [`format_entries`], except for `動詞カ行促音便` and
/// `動詞ワ行ウ音便`, which Google Japanese Input does not have: such an
/// entry is written under the name of the type it conjugates those verbs
/// as (`動詞カ行五段`, `動詞ワ行五段`), after a comment line that gives
/// tsubame's name back to the line after it. Mozc's importer skips lines
/// that start with `#` in this format (read in its source; not tried with
/// Google Japanese Input).
pub fn export_entries<'a>(entries: impl Iterator<Item = &'a UserEntry>) -> String {
    let mut out = String::from(HEADER);
    out.push('\n');
    for entry in entries {
        export_entry(&mut out, entry);
    }
    out
}

/// One entry as [`export_entries`] writes it: a line, or two.
pub fn export_entry(out: &mut String, entry: &UserEntry) {
    match GOOGLE_NAMES.iter().find(|(ours, _)| *ours == entry.pos) {
        Some((ours, google)) => {
            out.push_str(NAME_NOTE);
            out.push_str(ours);
            out.push('\n');
            push_line(out, entry, google);
        }
        None => push_line(out, entry, &entry.pos),
    }
}

fn push_line(out: &mut String, entry: &UserEntry, pos: &str) {
    for field in [entry.reading.as_str(), entry.word.as_str(), pos] {
        out.push_str(field);
        out.push('\t');
    }
    out.push_str(&entry.comment);
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_mozc_exports_is_known() {
        // The names of Mozc's user dictionary, in the order its tool lists
        // them.
        let names = [
            "品詞なし",
            "名詞",
            "短縮よみ",
            "サジェストのみ",
            "固有名詞",
            "人名",
            "姓",
            "名",
            "組織",
            "地名",
            "名詞サ変",
            "名詞形動",
            "数",
            "アルファベット",
            "記号",
            "顔文字",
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
            "動詞カ行五段",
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
        ];
        for name in names {
            assert_ne!(pos_kind(name), PosKind::Unknown, "{name}");
        }
        // Every class name used is one the dictionary builder records.
        let recorded: Vec<&str> = crate::dict::source::MOZC_POS_CLASSES
            .iter()
            .map(|(key, _)| *key)
            .collect();
        for name in names {
            if let PosKind::Class(key) = pos_kind(name) {
                assert!(recorded.contains(&key), "{name} maps to unrecorded {key}");
            }
        }
        assert_eq!(pos_kind("名詞"), PosKind::Class("noun"));
        assert_eq!(pos_kind(""), PosKind::Class("noun"));
        assert_eq!(pos_kind("抑制単語"), PosKind::Suppress);
        assert_eq!(pos_kind("サジェストのみ"), PosKind::SuggestionOnly);
        assert_eq!(pos_kind("さ変名詞"), PosKind::Unknown);
    }

    #[test]
    fn entries_are_validated_and_normalised() {
        let entry = UserEntry::with_comment(" ツバメ ", "燕", "名詞", " 鳥 ").unwrap();
        assert_eq!(
            (&*entry.reading, &*entry.word, &*entry.pos, &*entry.comment),
            ("つばめ", "燕", "名詞", "鳥")
        );
        assert_eq!(UserEntry::new("", "x", ""), Err(EntryError::Empty));
        assert_eq!(UserEntry::new("あ", " ", ""), Err(EntryError::Empty));
        assert_eq!(
            UserEntry::new("あ", &"漢".repeat(101), ""),
            Err(EntryError::TooLong)
        );
        assert_eq!(
            UserEntry::new("あ", "a\u{7}b", ""),
            Err(EntryError::ControlCharacter)
        );
        assert_eq!(
            UserEntry::new("あ", "a", &"名".repeat(30)),
            Err(EntryError::TooLong)
        );
        // A reading that the file would read back as a comment.
        assert_eq!(
            UserEntry::new(" #たぐ", "a", ""),
            Err(EntryError::CommentMarker)
        );
        assert_eq!(
            UserEntry::new("!!", "a", ""),
            Err(EntryError::CommentMarker)
        );
        assert!(UserEntry::new("＃たぐ", "#tag", "").is_ok());
        // Contents never reach a debug print.
        let printed = format!("{entry:?}");
        assert!(
            !printed.contains("つばめ") && !printed.contains('燕'),
            "{printed}"
        );
    }

    #[test]
    fn lines_parse_as_mozc_writes_them() {
        let entry = |line: &str| match parse_line(line) {
            Line::Entry(entry) => Some(entry),
            _ => None,
        };
        let full = entry("つばめ\t燕\t名詞\t鳥の名前\r").unwrap();
        assert_eq!(full.comment, "鳥の名前");
        // The comment, and even the part of speech, may be missing.
        assert_eq!(entry("つばめ\t燕\t名詞").unwrap().comment, "");
        assert_eq!(entry("つばめ\t燕").unwrap().pos, "");
        // Further columns are ignored.
        assert!(entry("つばめ\t燕\t名詞\tc\tmore").is_some());
        assert!(matches!(parse_line("つばめ"), Line::Invalid));
        assert!(matches!(parse_line("\t燕\t名詞"), Line::Invalid));
        for skipped in ["", "   ", "# comment", "!Microsoft IME Dictionary Tool"] {
            assert!(matches!(parse_line(skipped), Line::Skip), "{skipped:?}");
        }
        let text = format_entries([full.clone()].iter());
        let mut lines = text.lines();
        assert!(matches!(parse_line(lines.next().unwrap()), Line::Skip));
        assert_eq!(entry(lines.next().unwrap()).unwrap(), full);
    }

    #[test]
    fn exports_use_google_names_and_read_back_as_they_were() {
        let entries = [
            UserEntry::new("いく", "行く", "動詞カ行促音便").unwrap(),
            UserEntry::with_comment("とう", "問う", "動詞ワ行ウ音便", "メモ").unwrap(),
            UserEntry::new("かく", "書く", "動詞カ行五段").unwrap(),
            UserEntry::new("つばめ", "燕", "名詞").unwrap(),
        ];
        let text = export_entries(entries.iter());
        // What Google Japanese Input would read: its own names. Mozc's
        // importer skips the lines starting with `#` (in its source).
        let read_by_google: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(
            read_by_google,
            [
                "いく\t行く\t動詞カ行五段\t",
                "とう\t問う\t動詞ワ行五段\tメモ",
                "かく\t書く\t動詞カ行五段\t",
                "つばめ\t燕\t名詞\t",
            ]
        );
        // What tsubame reads: the entries as they were, with either line end.
        assert_eq!(parse_entries(&text), (entries.to_vec(), vec![]));
        let crlf = text.replace('\n', "\r\n");
        assert_eq!(parse_entries(&crlf), (entries.to_vec(), vec![]));
        // The host's own file keeps tsubame's names, without notes.
        let kept = format_entries(entries.iter());
        assert!(kept.contains("いく\t行く\t動詞カ行促音便\t\n"));
        assert!(!kept.contains(NAME_NOTE));
        // A note goes with the line right after it, and with the name it
        // is for.
        for text in [
            "#tsubame-pos\t動詞カ行促音便\n\nいく\t行く\t動詞カ行五段\n",
            "#tsubame-pos\t動詞カ行促音便\n# comment\nいく\t行く\t動詞カ行五段\n",
            "#tsubame-pos\t動詞カ行促音便\nいく\n\nいく\t行く\t動詞カ行五段\n",
            "#tsubame-pos\t動詞ワ行ウ音便\nいく\t行く\t動詞カ行五段\n",
            "#tsubame-pos\t名詞\nいく\t行く\t動詞カ行五段\n",
            "#tsubame-pos\t動詞カ行促音便 \nいく\t行く\t動詞カ行五段\n",
        ] {
            let (entries, _) = parse_entries(text);
            assert_eq!(entries[0].pos, "動詞カ行五段", "{text:?}");
        }
    }

    #[test]
    fn decodes_the_encodings_exports_come_in() {
        let text = "つばめ\t燕\t名詞\t\n";
        assert_eq!(decode_text(text.as_bytes()).as_deref(), Some(text));
        let mut bom = vec![0xef, 0xbb, 0xbf];
        bom.extend_from_slice(text.as_bytes());
        assert_eq!(decode_text(&bom).as_deref(), Some(text));
        let mut little = vec![0xff, 0xfe];
        let mut big = vec![0xfe, 0xff];
        for unit in text.encode_utf16() {
            little.extend_from_slice(&unit.to_le_bytes());
            big.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(decode_text(&little).as_deref(), Some(text));
        assert_eq!(decode_text(&big).as_deref(), Some(text));
        assert_eq!(decode_text(&[0xff, 0xfe, 0x00]), None);
        assert_eq!(decode_text(&[0xff, 0xfe, 0x00, 0xd8]), None);
        assert_eq!(
            decode_text(&[0x82, 0xa0]),
            None,
            "Shift_JIS is not accepted"
        );
    }
}
