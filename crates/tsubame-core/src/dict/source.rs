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
///   class for unknown words.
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
        let (bos_id, unknown_id) = parse_mozc_id_def(&read_text(&id_path)?, &id_path)?;

        let mut description = String::from("source=mozc-oss\n");
        description.push_str(&self.extra_description);
        Ok(SourceData {
            entries,
            num_classes,
            connection,
            bos_id,
            eos_id: bos_id,
            unknown_id,
            description,
        })
    }
}
