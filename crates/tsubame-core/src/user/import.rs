//! Reading a dictionary file that a person brings from another input
//! method: Microsoft IME's export, Google Japanese Input's (and Mozc's),
//! macOS's (its text replacements, read in `user/plist.rs`), or
//! tsubame's own.
//!
//! The file is untrusted input. [`read`] is bounded in what it accepts and
//! in what it keeps, never panics, and refuses rather than guesses when the
//! bytes are not text in an encoding these programs write.
//!
//! # What the other programs write
//!
//! * **Google Japanese Input / Mozc**: tab-separated `reading, word, part of
//!   speech, comment`, UTF-8, `#` comments; the part-of-speech names are
//!   the ones [`pos_kind`](super::dictionary::pos_kind) knows. tsubame writes the same.
//! * **Microsoft IME** (its dictionary tool, Tools → 一覧の出力): the same
//!   columns, header lines starting with `!` (the first is
//!   `!Microsoft IME Dictionary Tool`), its own part-of-speech names, and
//!   UTF-16 (little-endian) when the export dialog's "Unicode" box is
//!   ticked, Shift_JIS (code page 932) when it is not. Files written by hand
//!   for its "register from a text file" have no header.
//!
//! Mozc's format is taken from its importer
//! (<https://github.com/google/mozc/blob/2b9916deb8204f121a91e6ddad7bf88f0567d706/src/client/user_dictionary/user_dictionary_importer.cc>).
//! Microsoft IME's is taken from the same importer and from two published
//! descriptions, of the text files
//! (<https://atmarkit.itmedia.co.jp/ait/articles/1911/15/news013.html>) and
//! of the "Unicode" box
//! (<https://maywork.net/computer/windows10-ime-add-word/>); it has not been
//! confirmed with a file exported by Microsoft IME itself. The tests use
//! files written to match this description.

use std::collections::HashMap;
use std::fmt;

use super::cp932;
use super::dictionary::{Line, LineReader, MAX_ENTRIES, MAX_FILE_BYTES, PosKind, UserEntry};
use super::plist;

/// How many line numbers of lines that are not entries are kept for the
/// report. The rest are counted.
pub const MAX_REPORTED_LINES: usize = 1000;

/// The encoding a file turned out to be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    /// Shift_JIS as Windows writes it (code page 932).
    ShiftJis,
}

impl Encoding {
    /// The usual name of the encoding.
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf16Le => "UTF-16LE",
            Encoding::Utf16Be => "UTF-16BE",
            Encoding::ShiftJis => "Shift_JIS",
        }
    }
}

/// Which program the file looks like it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The first line is Microsoft IME's header (`!Microsoft IME …`).
    MicrosoftIme,
    /// Anything else that is tab-separated text: Google Japanese Input,
    /// Mozc, tsubame, or a file without a header (which Microsoft IME also
    /// accepts).
    Tabbed,
    /// An XML property list: what macOS writes when its text replacements,
    /// which are its Japanese user dictionary, are exported
    /// (`Text Substitutions.plist`).
    MacTextReplacements,
}

/// Formats of other input methods that are recognised and not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherFormat {
    /// JustSystems ATOK (`!!DICUT…`, `!!ATOK_TANGO_TEXT_HEADER…`).
    Atok,
    /// Apple's Kotoeri (quoted, comma-separated).
    Kotoeri,
}

/// Why a file could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge,
    /// Not text in UTF-8, UTF-16 or Shift_JIS.
    NotText,
    /// A format of another program that tsubame does not read.
    Unsupported(OtherFormat),
    /// A property list in binary form. macOS exports text replacements as
    /// XML; only that form is read.
    BinaryPlist,
    /// An XML property list that is not a list of text replacements, or
    /// is not well formed.
    NotReplacements,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ReadError::TooLarge => "too large to be a user dictionary",
            ReadError::NotText => "not text (expected UTF-8, UTF-16 or Shift_JIS)",
            ReadError::Unsupported(OtherFormat::Atok) => {
                "an ATOK dictionary, which tsubame does not read"
            }
            ReadError::Unsupported(OtherFormat::Kotoeri) => {
                "a Kotoeri dictionary, which tsubame does not read"
            }
            ReadError::BinaryPlist => "a binary property list (an export of macOS is XML)",
            ReadError::NotReplacements => {
                "a property list that is not an export of macOS text replacements"
            }
        })
    }
}

impl std::error::Error for ReadError {}

/// What a file contains, ready to be added entry by entry.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ImportFile {
    pub encoding: Option<Encoding>,
    pub source: Option<Source>,
    /// The entries, in the order of the file, at most [`MAX_ENTRIES`]. Parts
    /// of speech that Microsoft IME names differently are already given
    /// tsubame's (Google Japanese Input's) names.
    pub entries: Vec<UserEntry>,
    /// Entries after the first [`MAX_ENTRIES`], which no user dictionary
    /// can hold. Not kept.
    pub beyond_limit: usize,
    /// Lines that are neither an entry, a comment nor empty. In a
    /// property list, items that are not an entry.
    pub invalid_lines: usize,
    /// Their numbers (from 1), the first [`MAX_REPORTED_LINES`] of them.
    pub invalid_line_numbers: Vec<usize>,
    /// Text replacements whose reading is ASCII only (`omw` for
    /// `On my way!`): they are for typing in English. Not kept.
    pub latin_readings: usize,
    /// Microsoft IME's part-of-speech names that were given another name,
    /// with the name given and the number of entries, in order of first
    /// appearance.
    pub renamed: Vec<(String, &'static str, usize)>,
    /// Names that are not known: the entries keep them, and are converted
    /// as nouns. Most frequent first.
    pub unmapped: Vec<(String, usize)>,
    /// `サジェストのみ`: suggested, never converted to.
    pub suggestion_only: usize,
    /// `抑制単語`: hide words of the system dictionary.
    pub suppressions: usize,
    /// Verbs and adjectives whose word or reading does not end as the
    /// dictionary form of their part of speech does (`走り` as
    /// `動詞ラ行五段`): registered in the form written only. The others
    /// conjugate ([`UserEntry::conjugation`]).
    pub unconjugated: usize,
}

/// Counts and names only: the entries are the user's words.
impl fmt::Debug for ImportFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportFile")
            .field("encoding", &self.encoding)
            .field("source", &self.source)
            .field("entries", &self.entries.len())
            .field("beyond_limit", &self.beyond_limit)
            .field("invalid_lines", &self.invalid_lines)
            .field("latin_readings", &self.latin_readings)
            .field("renamed", &self.renamed.len())
            .field("unmapped", &self.unmapped.len())
            .finish_non_exhaustive()
    }
}

/// Reads the bytes of a dictionary file: finds the encoding and the
/// program it came from, and parses it.
pub fn read(bytes: &[u8]) -> Result<ImportFile, ReadError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(ReadError::TooLarge);
    }
    if plist::is_binary(bytes) {
        return Err(ReadError::BinaryPlist);
    }
    let (text, encoding) = decode(bytes)?;
    let (source, mut file) = if plist::is_xml(&text) {
        let file = plist::parse(&text).map_err(|_| ReadError::NotReplacements)?;
        (Source::MacTextReplacements, file)
    } else {
        (source_of(&text)?, parse(&text))
    };
    file.encoding = Some(encoding);
    file.source = Some(source);
    Ok(file)
}

/// Decodes the bytes of a dictionary file, in the first of these that
/// applies:
///
/// 1. a byte order mark says UTF-8, UTF-16LE or UTF-16BE;
/// 2. there are zero bytes, which no UTF-8 or Shift_JIS text has: UTF-16
///    without a byte order mark, in the byte order that puts the zeros
///    where ASCII characters would have them;
/// 3. the file starts with Microsoft IME's header: Shift_JIS, which is what
///    that program writes when it does not write UTF-16, else UTF-8 (the
///    file was saved again by an editor);
/// 4. UTF-8, else Shift_JIS.
///
/// Every decoder is strict: one invalid sequence and the encoding is
/// rejected. Japanese text in Shift_JIS is almost never valid UTF-8 and
/// the other way round, so the order matters only for short files; a file of
/// ASCII only reads the same in both.
pub fn decode(bytes: &[u8]) -> Result<(String, Encoding), ReadError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(ReadError::TooLarge);
    }
    let utf8 = |bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .ok()
            .map(|s| (s.to_string(), Encoding::Utf8))
    };
    let sjis = |bytes: &[u8]| cp932::decode(bytes).map(|s| (s, Encoding::ShiftJis));
    let decoded = match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => utf8(rest),
        [0xff, 0xfe, rest @ ..] => utf16(rest, false),
        [0xfe, 0xff, rest @ ..] => utf16(rest, true),
        _ if bytes.contains(&0) => {
            let pairs = bytes.as_chunks::<2>().0;
            let high_zeros = pairs.iter().filter(|p| p[1] == 0).count();
            let low_zeros = pairs.iter().filter(|p| p[0] == 0).count();
            utf16(bytes, low_zeros > high_zeros)
        }
        _ if starts_with_ignoring_case(bytes, b"!microsoft ime") => {
            sjis(bytes).or_else(|| utf8(bytes))
        }
        _ => utf8(bytes).or_else(|| sjis(bytes)),
    };
    decoded.ok_or(ReadError::NotText)
}

fn utf16(bytes: &[u8], big_endian: bool) -> Option<(String, Encoding)> {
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
    let text = char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()?;
    // A zero character is not text; it means the guess was wrong.
    if text.contains('\0') {
        return None;
    }
    let encoding = if big_endian {
        Encoding::Utf16Be
    } else {
        Encoding::Utf16Le
    };
    Some((text, encoding))
}

fn starts_with_ignoring_case(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Which program the text came from, judged by its first line that is not
/// empty, as Mozc's importer judges it.
fn source_of(text: &str) -> Result<Source, ReadError> {
    let Some(first) = text.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return Ok(Source::Tabbed);
    };
    let lower = first.to_ascii_lowercase();
    if lower.starts_with("!microsoft ime") {
        return Ok(Source::MicrosoftIme);
    }
    if lower.starts_with("!!dicut") || lower.starts_with("!!atok_tango_text_header") {
        return Err(ReadError::Unsupported(OtherFormat::Atok));
    }
    if first.len() > 1 && first.starts_with('"') && first.ends_with('"') && !first.contains('\t') {
        return Err(ReadError::Unsupported(OtherFormat::Kotoeri));
    }
    Ok(Source::Tabbed)
}

/// Parses decoded text. Lines are read as [`LineReader`] reads them (the
/// host reads its own file the same way); then part-of-speech names that
/// tsubame does not know but Microsoft IME uses are given tsubame's name.
fn parse(text: &str) -> ImportFile {
    let mut file = ImportFile::default();
    let mut reader = LineReader::default();
    // Where each unknown name is in `file.unmapped`: a file can carry as
    // many names as entries, and a search per entry would be quadratic.
    let mut unmapped_at: HashMap<String, usize> = HashMap::new();
    for (number, line) in text.lines().enumerate() {
        let mut entry = match reader.read(line) {
            Line::Skip => continue,
            Line::Invalid => {
                file.invalid_lines += 1;
                if file.invalid_line_numbers.len() < MAX_REPORTED_LINES {
                    file.invalid_line_numbers.push(number + 1);
                }
                continue;
            }
            Line::Entry(entry) => entry,
        };
        if file.entries.len() >= MAX_ENTRIES {
            file.beyond_limit += 1;
            continue;
        }
        if entry.kind() == PosKind::Unknown
            && let Some(name) = msime_pos(&entry.pos)
        {
            count_renamed(&mut file.renamed, &entry.pos, name);
            entry.pos = name.to_string();
        }
        match entry.kind() {
            PosKind::SuggestionOnly => file.suggestion_only += 1,
            PosKind::Suppress => file.suppressions += 1,
            PosKind::Class(_) if entry.is_verb_or_adjective() && entry.conjugation().is_none() => {
                file.unconjugated += 1;
            }
            PosKind::Class(_) => {}
            PosKind::Unknown => match unmapped_at.get(&entry.pos) {
                Some(&at) => file.unmapped[at].1 += 1,
                None => {
                    unmapped_at.insert(entry.pos.clone(), file.unmapped.len());
                    file.unmapped.push((entry.pos.clone(), 1));
                }
            },
        }
        file.entries.push(entry);
    }
    file.unmapped
        .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    file
}

fn count_renamed(renamed: &mut Vec<(String, &'static str, usize)>, from: &str, to: &'static str) {
    match renamed.iter_mut().find(|(n, _, _)| n == from) {
        Some((_, _, count)) => *count += 1,
        None => renamed.push((from.to_string(), to, 1)),
    }
}

/// The name tsubame (and Google Japanese Input) gives a part of speech
/// that Microsoft IME names `name`, for the names that differ. `None` for a
/// name that is the same in both (`名詞`, `人名`, `地名`, …) or that is not
/// Microsoft IME's.
///
/// The list is Microsoft IME's section of Mozc's part-of-speech map
/// (<https://github.com/google/mozc/blob/2b9916deb8204f121a91e6ddad7bf88f0567d706/src/data/rules/third_party_pos_map.def>):
/// the names its dictionary tool writes, and the finer names the IME uses
/// internally.
/// Names Mozc writes with half-width katakana or full-width digits are
/// listed in both forms, since Mozc folds them before looking them up.
///
/// Two names differ from Mozc's list: `か行促音便` (`行く`, `行った`) and
/// `あわ行う音便` (`問う`, `問うた`) conjugate differently from the other
/// verbs of their row, and get tsubame's names for those types
/// (`動詞カ行促音便`, `動詞ワ行ウ音便`) where Mozc gives them the row's.
pub fn msime_pos(name: &str) -> Option<&'static str> {
    Some(match name {
        // What its dictionary tool shows and writes.
        "形容動詞" | "形動名詞" | "さ変形動名詞" | "さ変形動" => "名詞形動",
        "接尾語" => "接尾一般",
        "さ変名詞" | "ざ変名詞" => "名詞サ変",
        "副詞的名詞" | "その他自立語" => "名詞",
        "地名その他" => "地名",
        "あわ行五段" | "あわ行" => "動詞ワ行五段",
        "あわ行う音便" => "動詞ワ行ウ音便",
        "か行五段" | "か行" => "動詞カ行五段",
        "か行促音便" => "動詞カ行促音便",
        "が行五段" | "が行" => "動詞ガ行五段",
        "さ行五段" | "さ行" => "動詞サ行五段",
        "た行五段" | "た行" => "動詞タ行五段",
        "な行五段" | "な行" => "動詞ナ行五段",
        "ば行五段" | "ば行" => "動詞バ行五段",
        "ま行五段" | "ま行" => "動詞マ行五段",
        "ら行五段" | "ら行" => "動詞ラ行五段",
        "ら行変格" => "動詞ラ変",
        "ハ行四段" => "動詞ハ行四段",
        "一段動詞" => "動詞一段",
        "姓名接頭語" | "地名接頭語" | "人名接頭語" | "固有接頭語" | "前置助数詞" => {
            "接頭語"
        }
        "丁寧１接頭語" | "丁寧２接頭語" | "丁寧３接頭語" | "丁寧1接頭語" | "丁寧2接頭語"
        | "丁寧3接頭語" => "接頭語",
        "姓名接尾語" | "人名接尾語" => "接尾人名",
        "地名接尾語" => "接尾地名",
        "慣用句" => "独立語",
        // Finer names of the IME itself.
        "国" | "県" | "郡" | "区" | "市" | "町" | "村" | "駅" => "地名",
        "社名" | "建築物" => "組織",
        "物品" => "固有名詞",
        "代名詞" | "人称代名詞" | "指示代名詞" | "単漢字" | "解析不能文字" | "短縮語" => {
            "名詞"
        }
        "数量" | "数詞" => "数",
        "形容詞ｶﾞﾙ" | "形容詞ｹﾞ" | "形容詞ﾒ" | "形容詞ｭｳ" | "形容詞ｳ" | "形容詞ガル" | "形容詞ゲ"
        | "形容詞メ" | "形容詞ュウ" | "形容詞ウ" => "形容詞",
        "形容動詞ﾉ"
        | "形容動詞ﾀﾙ"
        | "形容動詞ｶﾞﾙ"
        | "形容動詞ノ"
        | "形容動詞タル"
        | "形容動詞ガル" => "名詞形動",
        "さ変副詞" | "副詞ﾆ" | "副詞ﾅ" | "副詞ﾀﾞ" | "副詞ﾄ" | "副詞ﾄさ変" | "副詞ニ" | "副詞ナ"
        | "副詞ダ" | "副詞ト" | "副詞トさ変" => "副詞",
        "指示連体詞" => "連体詞",
        "固有接尾語" | "社名接尾語" | "組織接尾語" | "建築物接尾語" | "連用接尾語"
        | "丁寧接尾語" | "複数接尾語" => "接尾一般",
        "丁寧１接尾語" | "丁寧２接尾語" | "丁寧３接尾語" | "丁寧４接尾語" | "丁寧1接尾語"
        | "丁寧2接尾語" | "丁寧3接尾語" | "丁寧4接尾語" => "接尾一般",
        "後置助数詞" | "後置助数詞＋" | "後置助数詞+" | "時間助数詞" | "時間助数詞＋"
        | "時間助数詞+" => "助数詞",
        "顔" => "顔文字",
        "英字" => "アルファベット",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::super::dictionary::pos_kind;
    use super::*;

    /// A Microsoft IME export as the module documentation describes it. The
    /// words are made up for the test.
    const MSIME_EXPORT: &str = "!Microsoft IME Dictionary Tool\r\n\
        !Version:\r\n\
        !Format:WORDLIST\r\n\
        !User Dictionary Name: (path left out)\r\n\
        !Output File Name: (path left out)\r\n\
        !DateTime: 2026/12/10 10:00:00\r\n\
        \r\n\
        つばめ\t燕\t名詞\r\n\
        やまだ\t山田\t姓\r\n\
        たろう\t太郎\t名\r\n\
        きたちょう\t北町\t地名その他\r\n\
        てすと\tテスト\tさ変名詞\t試すこと\r\n\
        しずか\t静か\t形容動詞\r\n\
        はしる\t走る\tら行五段\r\n\
        かお\t(^_^)\t顔文字\r\n\
        よろ\tよろしくお願いします\t短縮よみ\r\n\
        ふるい\t古語\tナ変動詞\r\n\
        いみ\t意味\tさ変名詞\r\n";

    fn utf16le_with_bom(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xfe];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    /// The same text in code page 932, by a small encoder for the
    /// characters the tests use (the reverse of the decoder's table).
    fn shift_jis(text: &str) -> Vec<u8> {
        let mut reverse = std::collections::HashMap::new();
        for lead in (0x81..=0x9fu8).chain(0xe0..=0xfc) {
            for trail in (0x40..=0x7eu8).chain(0x80..=0xfc) {
                if let Some(s) = cp932::decode(&[lead, trail]) {
                    reverse.entry(s).or_insert([lead, trail]);
                }
            }
        }
        let mut out = Vec::new();
        for c in text.chars() {
            if c.is_ascii() {
                out.push(c as u8);
            } else {
                let pair = reverse[&c.to_string()];
                out.extend_from_slice(&pair);
            }
        }
        out
    }

    fn check_export(file: &ImportFile) {
        assert_eq!(file.source, Some(Source::MicrosoftIme));
        assert_eq!(file.entries.len(), 11);
        assert_eq!(file.invalid_lines, 0);
        let pos: Vec<&str> = file.entries.iter().map(|e| e.pos.as_str()).collect();
        assert_eq!(
            pos,
            [
                "名詞",
                "姓",
                "名",
                "地名",
                "名詞サ変",
                "名詞形動",
                "動詞ラ行五段",
                "顔文字",
                "短縮よみ",
                "ナ変動詞",
                "名詞サ変"
            ]
        );
        assert_eq!(file.entries[4].comment, "試すこと");
        assert_eq!(
            file.renamed,
            [
                ("地名その他".to_string(), "地名", 1),
                ("さ変名詞".to_string(), "名詞サ変", 2),
                ("形容動詞".to_string(), "名詞形動", 1),
                ("ら行五段".to_string(), "動詞ラ行五段", 1),
            ]
        );
        assert_eq!(file.unmapped, [("ナ変動詞".to_string(), 1)]);
        // `走る` conjugates.
        assert_eq!(file.unconjugated, 0);
    }

    #[test]
    fn verbs_keep_the_conjugation_microsoft_ime_gives_them() {
        let text = "!Microsoft IME Dictionary Tool\r\n\r\n\
            いく\t行く\tか行促音便\r\n\
            とう\t問う\tあわ行う音便\r\n\
            かく\t書く\tか行五段\r\n\
            かう\t買う\tあわ行五段\r\n\
            はしり\t走り\tら行五段\r\n\
            あかい\t赤い\t形容詞\r\n\
            うつくしい\t美しい\t形容詞ｭｳ\r\n";
        let file = read(text.as_bytes()).unwrap();
        let found: Vec<(&str, Option<&str>)> = file
            .entries
            .iter()
            .map(|e| (e.pos.as_str(), e.conjugation().map(|kind| kind.name)))
            .collect();
        assert_eq!(
            found,
            [
                ("動詞カ行促音便", Some("godan-ka-tsu")),
                ("動詞ワ行ウ音便", Some("godan-wa-u")),
                ("動詞カ行五段", Some("godan-ka")),
                ("動詞ワ行五段", Some("godan-wa")),
                // Not the dictionary form: converted as written.
                ("動詞ラ行五段", None),
                ("形容詞", Some("adjective")),
                ("形容詞", Some("adjective-i")),
            ]
        );
        assert_eq!(file.unconjugated, 1);
    }

    #[test]
    fn tsubame_exports_keep_the_two_types_google_lacks() {
        let entries = [
            UserEntry::new("いく", "行く", "動詞カ行促音便").unwrap(),
            UserEntry::new("とう", "問う", "動詞ワ行ウ音便").unwrap(),
        ];
        let text = super::super::dictionary::export_entries(entries.iter());
        let file = read(text.as_bytes()).unwrap();
        assert_eq!(file.source, Some(Source::Tabbed));
        assert_eq!(file.entries, entries);
        assert!(file.renamed.is_empty() && file.unmapped.is_empty());
    }

    #[test]
    fn a_microsoft_ime_export_in_utf16_is_read() {
        let file = read(&utf16le_with_bom(MSIME_EXPORT)).unwrap();
        assert_eq!(file.encoding, Some(Encoding::Utf16Le));
        check_export(&file);
    }

    #[test]
    fn a_microsoft_ime_export_in_shift_jis_is_read() {
        let bytes = shift_jis(MSIME_EXPORT);
        assert!(std::str::from_utf8(&bytes).is_err());
        let file = read(&bytes).unwrap();
        assert_eq!(file.encoding, Some(Encoding::ShiftJis));
        check_export(&file);
    }

    #[test]
    fn utf16_without_a_byte_order_mark_is_recognised() {
        let little = utf16le_with_bom(MSIME_EXPORT)[2..].to_vec();
        let file = read(&little).unwrap();
        assert_eq!(file.encoding, Some(Encoding::Utf16Le));
        check_export(&file);
        let big: Vec<u8> = MSIME_EXPORT
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let file = read(&big).unwrap();
        assert_eq!(file.encoding, Some(Encoding::Utf16Be));
        check_export(&file);
        let mut with_bom = vec![0xfe, 0xff];
        with_bom.extend_from_slice(&big);
        assert_eq!(read(&with_bom).unwrap().encoding, Some(Encoding::Utf16Be));
    }

    #[test]
    fn an_export_saved_again_as_utf8_is_read() {
        let file = read(MSIME_EXPORT.as_bytes()).unwrap();
        assert_eq!(file.encoding, Some(Encoding::Utf8));
        check_export(&file);
        let mut bom = vec![0xef, 0xbb, 0xbf];
        bom.extend_from_slice(MSIME_EXPORT.as_bytes());
        check_export(&read(&bom).unwrap());
    }

    #[test]
    fn a_hand_written_file_without_a_header_is_read_in_either_encoding() {
        let text = "めーる\tmail@example.com\t短縮よみ\nかんたん\t簡単\t形容動詞\n";
        for (bytes, encoding) in [
            (text.as_bytes().to_vec(), Encoding::Utf8),
            (shift_jis(text), Encoding::ShiftJis),
            (utf16le_with_bom(text), Encoding::Utf16Le),
        ] {
            let file = read(&bytes).unwrap();
            assert_eq!(file.encoding, Some(encoding));
            assert_eq!(file.source, Some(Source::Tabbed));
            assert_eq!(file.entries.len(), 2);
            assert_eq!(file.entries[1].pos, "名詞形動");
        }
    }

    #[test]
    fn google_japanese_input_exports_are_read() {
        let text = "# comment\nつばめ\t燕\t名詞\t鳥\nぐぐる\tググる\t動詞ラ行五段\n";
        let file = read(text.as_bytes()).unwrap();
        assert_eq!(file.source, Some(Source::Tabbed));
        assert_eq!(file.encoding, Some(Encoding::Utf8));
        assert_eq!(file.entries.len(), 2);
        assert!(file.renamed.is_empty() && file.unmapped.is_empty());
        assert_eq!(file.unconjugated, 0);
    }

    #[test]
    fn other_programs_and_other_bytes_are_refused_with_a_reason() {
        assert_eq!(
            read(b"!!ATOK_TANGO_TEXT_HEADER_1\nabc\tdef\tnoun\n"),
            Err(ReadError::Unsupported(OtherFormat::Atok))
        );
        assert_eq!(
            read(b"!!DICUT11\n"),
            Err(ReadError::Unsupported(OtherFormat::Atok))
        );
        assert_eq!(
            read("\"あ\",\"亜\",\"名詞\"\n".as_bytes()),
            Err(ReadError::Unsupported(OtherFormat::Kotoeri))
        );
        // Neither UTF-8 nor code page 932: a lead byte without its trail.
        assert_eq!(read(&[b'a', b'\t', 0x82]), Err(ReadError::NotText));
        // Zero bytes that are not UTF-16.
        assert_eq!(read(&[0, 0, 0, 0xd8]), Err(ReadError::NotText));
        assert_eq!(read(&[b'a', 0, b'b']), Err(ReadError::NotText));
        // A PNG header.
        assert_eq!(
            read(&[
                0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d
            ]),
            Err(ReadError::NotText)
        );
        assert_eq!(
            read(&vec![b'a'; MAX_FILE_BYTES + 1]),
            Err(ReadError::TooLarge)
        );
        let empty = read(b"").unwrap();
        assert!(empty.entries.is_empty());
        assert_eq!(empty.source, Some(Source::Tabbed));
    }

    #[test]
    fn a_macos_export_is_read_as_its_text_replacements() {
        let text = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
            <plist version=\"1.0\"><array>\
            <dict><key>phrase</key><string>燕</string>\
            <key>shortcut</key><string>つばめ</string></dict>\
            </array></plist>\n";
        let file = read(text.as_bytes()).unwrap();
        assert_eq!(file.source, Some(Source::MacTextReplacements));
        assert_eq!(file.encoding, Some(Encoding::Utf8));
        assert_eq!(file.entries.len(), 1);
        assert_eq!(file.entries[0].pos, "名詞");
        // In UTF-16, as an editor may save it again.
        let file = read(&utf16le_with_bom(text)).unwrap();
        assert_eq!(file.source, Some(Source::MacTextReplacements));
        assert_eq!(file.entries.len(), 1);
        assert_eq!(
            read(b"<plist><dict></dict></plist>"),
            Err(ReadError::NotReplacements)
        );
        assert_eq!(
            read(b"bplist00\xd1\x01\x02\x00"),
            Err(ReadError::BinaryPlist)
        );
    }

    #[test]
    fn what_is_kept_of_a_huge_file_is_bounded() {
        let mut text = String::new();
        for i in 0..MAX_ENTRIES + 10 {
            text.push_str(&format!("よみ{i}\t語{i}\n"));
        }
        for _ in 0..MAX_REPORTED_LINES + 5 {
            text.push_str("no tab here\n");
        }
        let file = read(text.as_bytes()).unwrap();
        assert_eq!(file.entries.len(), MAX_ENTRIES);
        assert_eq!(file.beyond_limit, 10);
        assert_eq!(file.invalid_lines, MAX_REPORTED_LINES + 5);
        assert_eq!(file.invalid_line_numbers.len(), MAX_REPORTED_LINES);
        // Nothing of the words in a debug print.
        assert!(!format!("{file:?}").contains("よみ"));
    }

    #[test]
    fn every_name_given_is_one_tsubame_knows() {
        let names = [
            "形容動詞",
            "接尾語",
            "さ変名詞",
            "副詞的名詞",
            "地名その他",
            "あわ行五段",
            "か行五段",
            "が行五段",
            "さ行五段",
            "た行五段",
            "な行五段",
            "ば行五段",
            "ま行五段",
            "ら行五段",
            "ら行変格",
            "ハ行四段",
            "か行促音便",
            "あわ行う音便",
            "一段動詞",
            "姓名接頭語",
            "丁寧１接頭語",
            "姓名接尾語",
            "地名接尾語",
            "慣用句",
            "駅",
            "社名",
            "物品",
            "代名詞",
            "数詞",
            "形容詞ｶﾞﾙ",
            "形容詞ガル",
            "形容動詞ﾀﾙ",
            "副詞ﾄさ変",
            "指示連体詞",
            "丁寧４接尾語",
            "時間助数詞＋",
            "顔",
            "英字",
        ];
        for name in names {
            let to = msime_pos(name).unwrap_or_else(|| panic!("{name}"));
            assert_ne!(pos_kind(to), PosKind::Unknown, "{name} -> {to}");
            // A name is only given where tsubame does not know the file's.
            assert_eq!(pos_kind(name), PosKind::Unknown, "{name}");
        }
        // Names that are the same in both programs are left alone.
        for same in [
            "名詞",
            "人名",
            "姓",
            "名",
            "地名",
            "固有名詞",
            "顔文字",
            "短縮よみ",
        ] {
            assert_eq!(msime_pos(same), None, "{same}");
            assert_ne!(pos_kind(same), PosKind::Unknown, "{same}");
        }
    }
}
