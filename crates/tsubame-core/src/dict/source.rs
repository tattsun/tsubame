//! Dictionary sources: where lexicon entries and connection costs come from.
//!
//! The binary format and the converter only need what [`SourceData`]
//! describes: words with a reading, a surface, left/right context ids and a
//! cost, plus a matrix of connection costs between context ids. Any dictionary
//! that can be expressed that way (Mozc's, or a MeCab-style dictionary such as
//! SudachiDict) can be plugged in by implementing [`DictionarySource`].

use std::fs;
use std::path::{Path, PathBuf};

use super::builder::BuildError;

/// One lexicon entry as read from a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEntry {
    /// Reading, in hiragana.
    pub reading: String,
    /// Written form.
    pub surface: String,
    /// Context id when the word is on the right of a connection.
    pub left_id: u16,
    /// Context id when the word is on the left of a connection.
    pub right_id: u16,
    /// Word cost; lower is more likely.
    pub cost: i16,
}

/// Everything the builder needs from a dictionary source.
#[derive(Debug, Clone)]
pub struct SourceData {
    /// Lexicon entries, in any order.
    pub entries: Vec<RawEntry>,
    /// Number of context classes; ids are `0..num_classes`.
    pub num_classes: usize,
    /// Connection costs, `num_classes * num_classes` cells in row-major order:
    /// `connection[left_word.right_id * num_classes + right_word.left_id]`.
    pub connection: Vec<i16>,
    /// Right id of the beginning-of-sentence pseudo word.
    pub bos_id: u16,
    /// Left id of the end-of-sentence pseudo word.
    pub eos_id: u16,
    /// Class id to give words that are not in the dictionary.
    pub unknown_id: u16,
    /// `key=value` lines describing the source, stored in the dictionary.
    pub description: String,
    /// What kind of word each class is (bits of [`crate::dict::class`]), one
    /// byte per class, or empty if the source does not say.
    pub class_flags: Vec<u8>,
}

/// A dictionary format that can be compiled.
pub trait DictionarySource {
    /// Reads the source into memory.
    fn load(&self) -> Result<SourceData, BuildError>;
}

/// Mozc's open-source dictionary (`src/data/dictionary_oss` in the Mozc
/// repository).
///
/// Reads, from one directory:
///
/// * `dictionary*.txt`: tab-separated `reading, left id, right id, cost,
///   surface`, optionally followed by an attribute column. Entries tagged
///   `SPELLING_CORRECTION` (deliberately misspelled readings) are skipped.
/// * `connection_single_column.txt`: the class count on the first line, then
///   one cost per line, the cell for (left word's right id `r`, right word's
///   left id `l`) at line `r * count + l`.
/// * `id.def`: `id name` per line, used to find the BOS/EOS class and the
///   class for unknown words, the kind of each class (for phrase
///   segmentation) and the classes that user-dictionary parts of speech map
///   to.
#[derive(Debug, Clone)]
pub struct MozcSource {
    dir: PathBuf,
    /// Extra `key=value` lines to record in the dictionary (for example the
    /// upstream commit the data was fetched at).
    pub extra_description: String,
}

impl MozcSource {
    /// A source reading from `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        MozcSource {
            dir: dir.into(),
            extra_description: String::new(),
        }
    }

    /// The directory the source reads from.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

fn read_text(path: &Path) -> Result<String, BuildError> {
    fs::read_to_string(path).map_err(|e| BuildError::Io(format!("reading {}", path.display()), e))
}

fn parse_error<T>(path: &Path, line: usize, msg: &str) -> Result<T, BuildError> {
    Err(BuildError::Parse(format!(
        "{}:{}: {msg}",
        path.display(),
        line + 1
    )))
}

/// Parses Mozc lexicon text (`dictionary*.txt`).
pub fn parse_mozc_lexicon(
    text: &str,
    path: &Path,
    entries: &mut Vec<RawEntry>,
) -> Result<(), BuildError> {
    for (n, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split('\t');
        let (Some(reading), Some(left), Some(right), Some(cost), Some(surface)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return parse_error(path, n, "expected at least 5 tab-separated fields");
        };
        if fields.next() == Some("SPELLING_CORRECTION") {
            continue;
        }
        let (Ok(left_id), Ok(right_id), Ok(cost)) = (
            left.parse::<u16>(),
            right.parse::<u16>(),
            cost.parse::<i16>(),
        ) else {
            return parse_error(path, n, "ids and cost must be 16-bit integers");
        };
        entries.push(RawEntry {
            reading: reading.to_string(),
            surface: surface.to_string(),
            left_id,
            right_id,
            cost,
        });
    }
    Ok(())
}

/// Parses `connection_single_column.txt` into (class count, row-major matrix).
pub fn parse_mozc_connection(text: &str, path: &Path) -> Result<(usize, Vec<i16>), BuildError> {
    let mut lines = text.lines();
    let count: usize = match lines.next().map(|l| l.trim().parse()) {
        Some(Ok(n)) => n,
        _ => return parse_error(path, 0, "first line must be the class count"),
    };
    if count == 0 || count > usize::from(u16::MAX) + 1 {
        return parse_error(path, 0, "class count out of range");
    }
    let mut matrix = Vec::with_capacity(count * count);
    for (n, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        match line.trim().parse::<i16>() {
            Ok(v) => matrix.push(v),
            Err(_) => return parse_error(path, n + 1, "cost must be a 16-bit integer"),
        }
    }
    if matrix.len() != count * count {
        return Err(BuildError::Parse(format!(
            "{}: expected {} costs for {count} classes, found {}",
            path.display(),
            count * count,
            matrix.len()
        )));
    }
    Ok((count, matrix))
}

/// Finds the BOS/EOS id and the unknown-word id in Mozc's `id.def`.
///
/// Unknown words get the first id whose name starts with `名詞,サ変接続,`
/// (a noun that can also take する), which is the class Mozc itself uses for
/// words it knows nothing about.
pub fn parse_mozc_id_def(text: &str, path: &Path) -> Result<(u16, u16), BuildError> {
    let mut bos = None;
    let mut unknown = None;
    for (n, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let Some((id, name)) = line.split_once(' ') else {
            return parse_error(path, n, "expected `id name`");
        };
        let Ok(id) = id.parse::<u16>() else {
            return parse_error(path, n, "id must be a 16-bit integer");
        };
        if bos.is_none() && name.starts_with("BOS/EOS") {
            bos = Some(id);
        }
        if unknown.is_none() && name.starts_with("名詞,サ変接続,") {
            unknown = Some(id);
        }
    }
    match (bos, unknown) {
        (Some(bos), Some(unknown)) => Ok((bos, unknown)),
        _ => Err(BuildError::Parse(format!(
            "{}: could not find the BOS/EOS and 名詞,サ変接続 classes",
            path.display()
        ))),
    }
}

/// The parts of speech a user dictionary can name, as (name stored in the
/// dictionary's metadata, start of the class name in Mozc's `id.def`). Each
/// maps to the first class whose name starts that way. Conjugating words
/// (verbs, adjectives) map to the class of their dictionary form.
pub const MOZC_POS_CLASSES: &[(&str, &str)] = &[
    ("noun", "名詞,一般,*,*,*,*,*"),
    ("proper", "名詞,固有名詞,一般,*,*,*,*"),
    ("person", "名詞,固有名詞,人名,一般,*,*,*"),
    ("family-name", "名詞,固有名詞,人名,姓,*,*,*"),
    ("given-name", "名詞,固有名詞,人名,名,*,*,*"),
    ("organization", "名詞,固有名詞,組織,*,*,*,*"),
    ("place", "名詞,固有名詞,地域,一般,*,*,*"),
    ("suru-noun", "名詞,サ変接続,*,*,*,*,*"),
    ("adjectival-noun", "名詞,形容動詞語幹,*,*,*,*,*"),
    ("number", "名詞,数,アラビア数字,*,*,*,*"),
    ("alphabet", "記号,アルファベット,*,*,*,*,*"),
    ("symbol", "記号,一般,*,*,*,*,*"),
    ("adverb", "副詞,一般,*,*,*,*,*"),
    ("adnominal", "連体詞,*,*,*,*,*,*"),
    ("conjunction", "接続詞,*,*,*,*,*,*"),
    ("interjection", "感動詞,*,*,*,*,*,*"),
    ("prefix", "接頭詞,名詞接続,*,*,*,*,*"),
    ("counter", "名詞,接尾,助数詞,*,*,*,*"),
    ("suffix", "名詞,接尾,一般,*,*,*,*"),
    ("person-suffix", "名詞,接尾,人名,*,*,*,*"),
    ("place-suffix", "名詞,接尾,地域,*,*,*,*"),
    ("verb-wa", "動詞,自立,*,*,五段・ワ行促音便,基本形,*"),
    ("verb-godan", "動詞,自立,*,*,五段動詞,基本形,*"),
    ("verb-ichidan", "動詞,自立,*,*,一段,基本形,*"),
    ("verb-kuru", "動詞,自立,*,*,カ変・来ル,基本形,*"),
    ("verb-suru", "動詞,自立,*,*,サ変,基本形,*"),
    ("verb-ra", "動詞,自立,*,*,ラ変,基本形,*"),
    ("adjective", "形容詞,自立,*,*,形容詞・アウオ段,基本形,*"),
    ("final-particle", "助詞,終助詞,*,*,*,*,ね"),
    ("punctuation", "記号,読点,"),
];

/// What kind of word a class of Mozc's `id.def` is, from the first two
/// fields of its name: bits of [`crate::dict::class`].
fn mozc_class_flags(name: &str) -> u8 {
    use crate::dict::class::{DEPENDENT, FUNCTION, NUMBER, PREFIX};
    let mut fields = name.split(',');
    let major = fields.next().unwrap_or("");
    let minor = fields.next().unwrap_or("");
    match (major, minor) {
        ("助詞" | "助動詞", _) => DEPENDENT | FUNCTION,
        ("動詞" | "形容詞" | "名詞", "非自立" | "接尾") => DEPENDENT,
        ("記号", "句点" | "読点" | "括弧閉") => DEPENDENT,
        ("接頭詞", _) | ("記号", "括弧開") => PREFIX,
        ("名詞", "数") => NUMBER,
        _ => 0,
    }
}

/// Reads what Mozc's `id.def` says about the classes beyond the special ids:
/// the kind of each class, and `pos.<name>=<id>` metadata lines for the
/// parts of speech of [`MOZC_POS_CLASSES`] that the file has.
///
/// Classes that `id.def` does not list (ids below `num_classes` without a
/// line) count as ordinary words.
pub fn parse_mozc_class_info(
    text: &str,
    path: &Path,
    num_classes: usize,
) -> Result<(Vec<u8>, String), BuildError> {
    let mut flags = vec![0u8; num_classes];
    let mut found: Vec<Option<u16>> = vec![None; MOZC_POS_CLASSES.len()];
    for (n, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let Some((id, name)) = line.split_once(' ') else {
            return parse_error(path, n, "expected `id name`");
        };
        let Ok(id) = id.parse::<u16>() else {
            return parse_error(path, n, "id must be a 16-bit integer");
        };
        let Some(slot) = flags.get_mut(usize::from(id)) else {
            return parse_error(path, n, "id is not below the class count");
        };
        *slot = mozc_class_flags(name);
        for (slot, (_, prefix)) in found.iter_mut().zip(MOZC_POS_CLASSES) {
            if slot.is_none() && name.starts_with(prefix) {
                *slot = Some(id);
            }
        }
    }
    let mut lines = String::new();
    for (id, (key, _)) in found.iter().zip(MOZC_POS_CLASSES) {
        if let Some(id) = id {
            lines.push_str(&format!("pos.{key}={id}\n"));
        }
    }
    Ok((flags, lines))
}

impl DictionarySource for MozcSource {
    fn load(&self) -> Result<SourceData, BuildError> {
        let listing = fs::read_dir(&self.dir)
            .map_err(|e| BuildError::Io(format!("listing {}", self.dir.display()), e))?;
        let mut lexicon_files: Vec<PathBuf> = Vec::new();
        for item in listing {
            let item =
                item.map_err(|e| BuildError::Io(format!("listing {}", self.dir.display()), e))?;
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("dictionary") && name.ends_with(".txt") {
                lexicon_files.push(item.path());
            }
        }
        lexicon_files.sort();
        if lexicon_files.is_empty() {
            return Err(BuildError::Parse(format!(
                "no dictionary*.txt files in {}",
                self.dir.display()
            )));
        }

        let mut entries = Vec::new();
        for path in &lexicon_files {
            parse_mozc_lexicon(&read_text(path)?, path, &mut entries)?;
        }

        let connection_path = self.dir.join("connection_single_column.txt");
        let (num_classes, connection) =
            parse_mozc_connection(&read_text(&connection_path)?, &connection_path)?;

        let id_path = self.dir.join("id.def");
        let id_text = read_text(&id_path)?;
        let (bos_id, unknown_id) = parse_mozc_id_def(&id_text, &id_path)?;
        let (class_flags, pos_lines) = parse_mozc_class_info(&id_text, &id_path, num_classes)?;

        let mut description = String::from("source=mozc-oss\n");
        description.push_str(&self.extra_description);
        description.push_str(&pos_lines);
        Ok(SourceData {
            entries,
            num_classes,
            connection,
            bos_id,
            eos_id: bos_id,
            unknown_id,
            description,
            class_flags,
        })
    }
}
