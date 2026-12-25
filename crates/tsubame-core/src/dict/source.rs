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
use super::names::{NameLists, NamesReport};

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
/// * `cforms.def`, if it is there: the endings of conjugating words, for the
///   verbs and adjectives of a user dictionary.
///
/// Words that the lexicon writes with one kanji twice and nowhere with `々`
/// (`赤赤`) are given that spelling too (`赤々`; see
/// [`super::repeat`]), and the dictionary's metadata says how many entries
/// that added (`iteration_marks=`).
///
/// [`MozcSource::load_with_names`] adds words from other lists (see
/// [`super::names`]).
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

    /// What [`DictionarySource::load`] reads, and the words of `names` that
    /// Mozc does not have, with the report of what was done with the lists.
    pub fn load_with_names(
        &self,
        names: &NameLists,
    ) -> Result<(SourceData, NamesReport), BuildError> {
        let (data, report) = self.read(Some(names))?;
        Ok((data, report.expect("names were given")))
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

/// What identifies a dictionary's word classes: a hash of `id.def`'s lines,
/// which give each class id its name. Two dictionaries with the same value
/// mean the same by every class id, so a class id the user's learning file
/// recorded with one can be used with the other (see
/// [`super::Dictionary::class_table`]).
pub fn class_table_id(id_def: &str) -> String {
    let mut lines = String::with_capacity(id_def.len());
    for line in id_def
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        lines.push_str(line);
        lines.push('\n');
    }
    format!("{:016x}", super::fnv1a64(lines.as_bytes()))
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

/// A conjugation type of user-dictionary verbs and adjectives (see
/// [`MOZC_CONJUGATIONS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConjugationType {
    /// The name stored in the dictionary's metadata (`conj.<name>=`).
    pub name: &'static str,
    /// The type in Mozc's `cforms.def`.
    pub mozc_type: &'static str,
    /// The class name in `id.def`, with `<cform>` where the form's name goes.
    pub class: &'static str,
    /// The ending of the dictionary form, in the written word and in the
    /// reading (`来る`, `くる`). A word that does not end so does not
    /// conjugate.
    pub value_ending: &'static str,
    pub key_ending: &'static str,
}

const fn conj(
    name: &'static str,
    mozc_type: &'static str,
    class: &'static str,
    value_ending: &'static str,
    key_ending: &'static str,
) -> ConjugationType {
    ConjugationType {
        name,
        mozc_type,
        class,
        value_ending,
        key_ending,
    }
}

/// The conjugation types a user-dictionary verb or adjective can have.
/// [`parse_mozc_conjugations`] makes a table of endings from each.
///
/// The rows and classes are Mozc's own (`src/data/rules/user_pos.def`),
/// with three differences: `カ変` has the class of each form (Mozc gives
/// every form of a user's `カ変` verb the class of `仮定形`) and a kana
/// table for verbs written `くる`; adjectives whose stem ends in an `い`-row
/// kana (`美しい`) get the `イ段` table, as in the system dictionary; and
/// `カ行促音便` (`行く`, `行った`) and `ワ行ウ音便` (`問う`, `問うた`), which
/// conjugate unlike the rest of their rows, are types of their own, as in the
/// dictionaries that Microsoft IME exports.
#[rustfmt::skip]
pub const MOZC_CONJUGATIONS: &[ConjugationType] = &[
    conj("godan-wa", "五段・ワ行促音便", "動詞,自立,*,*,五段・ワ行促音便,<cform>,*", "う", "う"),
    conj("godan-wa-u", "五段・ワ行ウ音便", "動詞,自立,*,*,五段・ワ行ウ音便,<cform>,*", "う", "う"),
    conj("godan-ka", "五段・カ行イ音便", GODAN_CLASS, "く", "く"),
    // `id.def` has this type's classes only as those of `行く` itself.
    conj("godan-ka-tsu", "五段・カ行促音便", "動詞,自立,*,*,五段・カ行促音便,<cform>,", "く", "く"),
    conj("godan-sa", "五段・サ行", GODAN_CLASS, "す", "す"),
    conj("godan-ta", "五段・タ行", GODAN_CLASS, "つ", "つ"),
    conj("godan-na", "五段・ナ行", GODAN_CLASS, "ぬ", "ぬ"),
    conj("godan-ma", "五段・マ行", GODAN_CLASS, "む", "む"),
    conj("godan-ra", "五段・ラ行", GODAN_CLASS, "る", "る"),
    conj("godan-ga", "五段・ガ行", GODAN_CLASS, "ぐ", "ぐ"),
    conj("godan-ba", "五段・バ行", GODAN_CLASS, "ぶ", "ぶ"),
    conj("yodan-ha", "四段・ハ行", GODAN_CLASS, "ふ", "ふ"),
    conj("ichidan", "一段", "動詞,自立,*,*,一段,<cform>,*", "る", "る"),
    conj("kahen", "カ変・来ル", "動詞,自立,*,*,カ変・来ル,<cform>,*", "来る", "くる"),
    conj("kahen-kana", "カ変・クル", "動詞,自立,*,*,カ変・クル,<cform>,*", "くる", "くる"),
    conj("sahen", "サ変・−スル", "動詞,自立,*,*,サ変,<cform>,*", "する", "する"),
    conj("zahen", "サ変・−ズル", "動詞,自立,*,*,サ変,<cform>,*", "ずる", "ずる"),
    conj("rahen", "ラ変", "動詞,自立,*,*,ラ変,<cform>,*", "り", "り"),
    conj("adjective", "形容詞・アウオ段", "形容詞,自立,*,*,形容詞・アウオ段,<cform>,*", "い", "い"),
    conj("adjective-i", "形容詞・イ段", "形容詞,自立,*,*,形容詞・イ段,<cform>,*", "い", "い"),
];

/// The file of Mozc's conjugation endings (`src/data/rules/cforms.def`),
/// read from the source directory if it is there.
pub const MOZC_CONJUGATION_FILE: &str = "cforms.def";

/// The classes Mozc gives the forms of most user `五段` verbs.
const GODAN_CLASS: &str = "動詞,自立,*,*,五段動詞,<cform>,*";

/// Makes the conjugation tables of [`MOZC_CONJUGATIONS`] from Mozc's
/// `cforms.def` (`type form value-ending key-ending pronunciation`, `*`
/// for no ending; the first form of a type is its dictionary form) and
/// `id.def`: one metadata line `conj.<name>=` per type, with the endings of
/// its forms separated by spaces, each `value-ending,key-ending,class`, the
/// dictionary form first.
///
/// As in Mozc, a form's class is the first in `id.def` whose name starts
/// with the pattern, and forms without a class are left out; so is a type
/// whose dictionary form has none. A type whose dictionary form does not
/// end as [`MOZC_CONJUGATIONS`] says is an error: the user dictionary
/// relies on that ending.
pub fn parse_mozc_conjugations(
    cforms: &str,
    path: &Path,
    id_def: &str,
) -> Result<String, BuildError> {
    let classes: Vec<(&str, u16)> = id_def
        .lines()
        .filter_map(|line| {
            let (id, name) = line.split_once(' ')?;
            Some((name, id.parse().ok()?))
        })
        .collect();
    let class_of = |name: &str| {
        classes
            .iter()
            .find(|(class, _)| class.starts_with(name))
            .map(|&(_, id)| id)
    };
    let mut rows: Vec<[&str; 4]> = Vec::new();
    for (n, line) in cforms.lines().enumerate() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let &[kind, form, value, key, ..] = &fields[..] else {
            return parse_error(path, n, "expected `type form value key …`");
        };
        let plain = |s: &str| !s.contains([',', '=']);
        if !plain(value) || !plain(key) {
            return parse_error(path, n, "an ending has `,` or `=`");
        }
        rows.push([kind, form, value, key]);
    }
    let unstar = |s: &str| if s == "*" { "" } else { s }.to_string();
    let mut lines = String::new();
    for kind in MOZC_CONJUGATIONS {
        let mut endings: Vec<String> = Vec::new();
        let forms = rows.iter().filter(|row| row[0] == kind.mozc_type);
        for (index, [_, form, value, key]) in forms.enumerate() {
            if index == 0 && (unstar(value) != kind.value_ending || unstar(key) != kind.key_ending)
            {
                return Err(BuildError::Parse(format!(
                    "{}: the dictionary form of {} ends in {value} ({key}), not {} ({})",
                    path.display(),
                    kind.mozc_type,
                    kind.value_ending,
                    kind.key_ending
                )));
            }
            let Some(class) = class_of(&kind.class.replace("<cform>", form)) else {
                if index == 0 {
                    break;
                }
                continue;
            };
            let ending = format!("{},{},{class}", unstar(value), unstar(key));
            if !endings.contains(&ending) {
                endings.push(ending);
            }
        }
        if !endings.is_empty() {
            lines.push_str(&format!("conj.{}={}\n", kind.name, endings.join(" ")));
        }
    }
    Ok(lines)
}

/// What kind of word a class of Mozc's `id.def` is, from the first fields
/// of its name: bits of [`crate::dict::class`].
fn mozc_class_flags(name: &str) -> u8 {
    use crate::dict::class::{DEPENDENT, FUNCTION, NUMBER, PERSON, PREFIX, PROPER};
    let mut fields = name.split(',');
    let major = fields.next().unwrap_or("");
    let minor = fields.next().unwrap_or("");
    let third = fields.next().unwrap_or("");
    match (major, minor) {
        ("助詞" | "助動詞", _) => DEPENDENT | FUNCTION,
        ("動詞" | "形容詞" | "名詞", "非自立" | "接尾") => DEPENDENT,
        ("記号", "句点" | "読点" | "括弧閉") => DEPENDENT,
        ("接頭詞", _) | ("記号", "括弧開") => PREFIX,
        ("名詞", "数") => NUMBER,
        ("名詞", "固有名詞") if third == "人名" => PROPER | PERSON,
        ("名詞", "固有名詞") => PROPER,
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
        Ok(self.read(None)?.0)
    }
}

impl MozcSource {
    fn read(
        &self,
        names: Option<&NameLists>,
    ) -> Result<(SourceData, Option<NamesReport>), BuildError> {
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
        // `赤々` where Mozc has only `赤赤` (see `super::repeat`).
        let marked = super::repeat::iteration_mark_spellings(&entries, &class_flags);
        let marked_count = marked.len();
        // From other lists, what neither Mozc nor the line above has.
        let class_of = |name: &str| {
            let id = pos_lines.lines().find_map(|line| {
                line.strip_prefix("pos.")?
                    .strip_prefix(name)?
                    .strip_prefix('=')
            });
            id?.parse().ok()
        };
        let is_name = |class: u16| {
            let flags = class_flags.get(usize::from(class)).copied();
            flags.unwrap_or(0) & super::class::PROPER != 0
        };
        // The names, and beside that the dictionary without them, which says
        // which of them sound like a phrase and have to cost more.
        let without_names = || {
            super::phrases::dictionary(SourceData {
                entries: entries.iter().chain(&marked).cloned().collect(),
                num_classes,
                connection: connection.clone(),
                bos_id,
                eos_id: bos_id,
                unknown_id,
                description: String::new(),
                class_flags: class_flags.clone(),
            })
        };
        let added = match names {
            None => None,
            Some(names) => Some(std::thread::scope(|scope| {
                let dictionary = scope.spawn(without_names);
                let (mut words, mut report) = names.words(&entries, &marked, class_of, is_name)?;
                let dictionary = match dictionary.join() {
                    Ok(dictionary) => dictionary?,
                    Err(panic) => std::panic::resume_unwind(panic),
                };
                let parts = super::phrases::parts(&id_text, num_classes);
                let raised = super::phrases::raise(&mut words, dictionary, &parts);
                report.raised(&words, &raised);
                Ok::<_, BuildError>((words, report))
            })?),
        };
        entries.extend(marked);
        // Optional: without it, user-dictionary verbs and adjectives are
        // converted in the form they are written in only.
        let cforms_path = self.dir.join(MOZC_CONJUGATION_FILE);
        let conjugation_lines = if cforms_path.exists() {
            parse_mozc_conjugations(&read_text(&cforms_path)?, &cforms_path, &id_text)?
        } else {
            String::new()
        };

        let mut description = String::from("source=mozc-oss\n");
        description.push_str(&self.extra_description);
        description.push_str(&format!("classes={}\n", class_table_id(&id_text)));
        description.push_str(&pos_lines);
        description.push_str(&conjugation_lines);
        description.push_str(&format!("iteration_marks={marked_count}\n"));
        let mut report = None;
        if let Some((words, names)) = added {
            entries.extend(words);
            description.push_str(&names.description());
            report = Some(names);
        }
        let data = SourceData {
            entries,
            num_classes,
            connection,
            bos_id,
            eos_id: bos_id,
            unknown_id,
            description,
            class_flags,
        };
        Ok((data, report))
    }
}
