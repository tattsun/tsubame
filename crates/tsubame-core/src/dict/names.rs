//! Names added to the dictionary source: a table made from Wikidata and three
//! small lists of VTubers, voice actors and game characters
//! (`docs/names.md`).
//!
//! The lists are data that others keep, so nothing in them is taken as it
//! is. This module decides which rows become words, and gives each its word
//! class and cost from the source's own entries, so that the lists go with
//! any version of Mozc's dictionary. It only ever adds: a word the source
//! has, in any class, stays as it is, with its cost.
//!
//! A row becomes a word unless one of these holds ([`Reason`]), in this
//! order: the list marks its reading as an abbreviation; the reading is not
//! 2 to 32 kana; the name has characters that names do not have; there is
//! nothing to convert; the reading does not fit the name's own kana and the
//! number of its kanji; the reading includes a note in brackets that is not
//! part of the name; the reading is that of a part of the name only; the
//! source has the word; the name is in Latin letters and its reading two
//! kana that are an ordinary word of the source.
//!
//! The cost of a word is the median of the source's entries of its class,
//! plus, for Wikidata, how widely the thing is known: 500 for an item that
//! no site has a page about, 100 less for each site, down to -1000. A name
//! that sounds like an everyday phrase then gets a higher one (`phrases.rs`).
//!
//! [`NamesReport`] counts what was dropped and compares each list's readings
//! with the other sources'. [`NamesReport::check`] refuses lists that do not
//! agree with them, so that a list that went bad is seen when its pin is
//! raised.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

use super::builder::BuildError;
use super::phrases::Raised;
use super::source::RawEntry;
use crate::kana::{char_to_hiragana, is_kanji};

/// One of the lists. The order is the order of precedence: a word that
/// several have gets its class from the first, and the lowest of their
/// costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum List {
    /// The table `scripts/wikidata-names.py` makes.
    Wikidata,
    /// buimei-dict (ぶいめい辞書).
    Buimei,
    /// VTuberDictionary.
    VtuberDictionary,
    /// otaku-game-ime-dict.
    OtakuGame,
}

impl List {
    pub const ALL: [List; 4] = [
        List::Wikidata,
        List::Buimei,
        List::VtuberDictionary,
        List::OtakuGame,
    ];

    /// The name in the dictionary's metadata, and in [`VERSIONS_FILE`].
    pub fn name(self) -> &'static str {
        match self {
            List::Wikidata => "wikidata",
            List::Buimei => "buimei-dict",
            List::VtuberDictionary => "vtuber-dictionary",
            List::OtakuGame => "otaku-game-ime-dict",
        }
    }

    /// The file in the directory, as `scripts/fetch-data.sh` stores it.
    pub fn file(self) -> &'static str {
        match self {
            List::Wikidata => "wikidata.tsv",
            List::Buimei => "buimei-dict.txt",
            List::VtuberDictionary => "vtuber-dictionary.tsv",
            List::OtakuGame => "otaku-game-ime-dict.txt",
        }
    }

    /// Whether a reading of `self` says something about a name's other
    /// readings in `other`: Wikidata on its own, the small lists together.
    fn same_group(self, other: List) -> bool {
        (self == List::Wikidata) == (other == List::Wikidata)
    }
}

/// The versions of the lists, `<name>=<version>` a line, beside them.
/// Optional; recorded in the dictionary's metadata.
pub const VERSIONS_FILE: &str = "versions.txt";

/// What a name is the name of, as far as word classes go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    /// A person's full name, or a fictional person's.
    Person,
    Family,
    Given,
    Place,
    Organization,
    /// A proper noun of any other kind.
    Proper,
    /// An ordinary noun.
    Noun,
}

impl Kind {
    /// The word class, by its name in
    /// [`MOZC_POS_CLASSES`](super::source::MOZC_POS_CLASSES).
    fn pos(self) -> &'static str {
        match self {
            Kind::Person => "person",
            Kind::Family => "family-name",
            Kind::Given => "given-name",
            Kind::Place => "place",
            Kind::Organization => "organization",
            Kind::Proper => "proper",
            Kind::Noun => "noun",
        }
    }

    fn is_personal(self) -> bool {
        matches!(self, Kind::Person | Kind::Family | Kind::Given)
    }
}

/// Why a row did not become a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    /// The list itself says the reading is an abbreviation.
    Abbreviation,
    /// The reading is not kana, or not 2 to 32 of them.
    Reading,
    /// Emoji, brackets, tags, other scripts.
    Characters,
    /// The name is its reading: there is nothing to convert.
    Hiragana,
    /// The name's kana are not in the reading in their order, or a kanji
    /// would have no kana or more than seven.
    Misaligned,
    /// The reading goes on with that of a note in brackets, which is not
    /// part of the name.
    Bracket,
    /// The reading of a part of the name.
    Part,
    /// The source has the word.
    Known,
    /// Written in Latin letters, with a reading as short as an ordinary
    /// word of the source that sounds the same.
    ShortLatin,
    /// Another row gave the same word.
    Duplicate,
}

impl Reason {
    /// A word for reports.
    pub fn name(self) -> &'static str {
        match self {
            Reason::Abbreviation => "abbreviation",
            Reason::Reading => "reading",
            Reason::Characters => "characters",
            Reason::Hiragana => "hiragana",
            Reason::Misaligned => "misaligned",
            Reason::Bracket => "bracket",
            Reason::Part => "part-of-name",
            Reason::Known => "in-source",
            Reason::ShortLatin => "short-latin",
            Reason::Duplicate => "duplicate",
        }
    }
}

/// Rows that are wrong and that no rule finds: the reading, the name in the
/// list, and what is written instead. One that matches no row is reported, to
/// be taken out here.
const CORRECTIONS: &[(&str, &str, &str)] = &[("ぶいちゅーばー", "Vtuber", "VTuber")];

/// Kana a reading has at least and at most.
const READING_KANA: std::ops::RangeInclusive<usize> = 2..=32;
/// Kana one kanji is read as, at most.
const KANA_PER_KANJI: usize = 7;
/// Characters a person's name has at least for its beginning and end to be
/// looked up as names of their own.
const FULL_NAME_CHARS: usize = 3;
/// Up to how many kana a name in Latin letters gives way to an ordinary word
/// of the same reading. `あい` is the reading of `AI`, too, and the model of
/// the neural lane takes that up in the middle of a sentence about love,
/// whatever it costs. At three kana the names of services that people do
/// write would go (`LINE`, `Suica`).
const SHORT_LATIN_KANA: usize = 2;
/// The cost of an item of Wikidata that no site has a page about, over the
/// median of its class; what each site takes off; and how many count.
const UNKNOWN_COST: i32 = 500;
const SITELINK_COST: i32 = -100;
const MOST_SITELINKS: u32 = 15;

/// Of a list's names that another source has too, how many must have a
/// reading in common with it, in percent; checked from this many names on.
/// The lists that tsubame is built with have 96 to 99.
pub const AGREEMENT_FLOOR: f64 = 92.0;
const AGREEMENT_NAMES: usize = 50;

/// A row of a list, its reading and name cleaned.
#[derive(Debug, Clone)]
struct Row {
    list: List,
    /// In hiragana, without spaces and separators.
    reading: String,
    /// Without a note in brackets at the end and without spaces between
    /// Japanese characters.
    name: String,
    /// What was in the brackets.
    note: Option<String>,
    /// The name as the list has it, for reports.
    written: String,
    kind: Kind,
    /// Added to the median cost of the class.
    cost: i32,
    /// The list says that the reading is an abbreviation.
    abbreviation: bool,
}

/// The rows of all lists and their versions.
#[derive(Debug, Clone, Default)]
pub struct NameLists {
    rows: Vec<Row>,
    versions: Vec<(List, String)>,
}

impl NameLists {
    /// Reads the lists from `dir`, where every one of them must be.
    pub fn read(dir: &Path) -> Result<NameLists, BuildError> {
        let read = |file: &str| {
            let path = dir.join(file);
            fs::read_to_string(&path)
                .map_err(|e| BuildError::Io(format!("reading {}", path.display()), e))
        };
        let mut lists = NameLists::default();
        for list in List::ALL {
            lists.parse(list, &read(list.file())?, &dir.join(list.file()))?;
        }
        if dir.join(VERSIONS_FILE).exists() {
            lists.parse_versions(&read(VERSIONS_FILE)?, &dir.join(VERSIONS_FILE))?;
        }
        Ok(lists)
    }

    /// Adds the rows of `text`, a file of `list` (`path`, for messages).
    ///
    /// All four are tab-separated, reading first and name second. Wikidata's
    /// has a kind and a number of sites after them; `otaku-game-ime-dict` a
    /// part of speech, of which one says that the reading is an
    /// abbreviation; the others at most a comment. Lines that start with `#`
    /// or `!` are comments in the small lists.
    pub fn parse(&mut self, list: List, text: &str, path: &Path) -> Result<(), BuildError> {
        let error = |line: usize, message: String| {
            BuildError::Parse(format!("{}:{}: {message}", path.display(), line + 1))
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (n, line) in text.lines().enumerate() {
            if line.is_empty() || (list != List::Wikidata && line.starts_with(['#', '!'])) {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let &[reading, written, ref rest @ ..] = &fields[..] else {
                return Err(error(n, "expected a reading, a tab and a name".to_string()));
            };
            let (mut cost, mut abbreviation) = (0, false);
            let kind = match list {
                List::Buimei | List::VtuberDictionary => Kind::Person,
                List::Wikidata => {
                    let &[kind, sitelinks] = rest else {
                        return Err(error(n, "expected four fields".to_string()));
                    };
                    let Ok(sitelinks) = sitelinks.parse::<u32>() else {
                        return Err(error(n, format!("`{sitelinks}` is not a number")));
                    };
                    cost = UNKNOWN_COST + SITELINK_COST * sitelinks.min(MOST_SITELINKS) as i32;
                    match kind {
                        "human" | "character" => Kind::Person,
                        "family" => Kind::Family,
                        "given" => Kind::Given,
                        "station" | "place" => Kind::Place,
                        "org" => Kind::Organization,
                        "work" | "other" => Kind::Proper,
                        _ => return Err(error(n, format!("unknown kind `{kind}`"))),
                    }
                }
                List::OtakuGame => match rest.first().copied().unwrap_or("") {
                    "人名" => Kind::Person,
                    "姓" => Kind::Family,
                    "名" => Kind::Given,
                    "地名" => Kind::Place,
                    "組織" => Kind::Organization,
                    "固有名詞" => Kind::Proper,
                    "名詞" => Kind::Noun,
                    "短縮よみ" => {
                        abbreviation = true;
                        Kind::Proper
                    }
                    other => return Err(error(n, format!("unknown part of speech `{other}`"))),
                },
            };
            let (name, note) = clean_name(written);
            self.rows.push(Row {
                list,
                reading: clean_reading(reading),
                name,
                note,
                written: written.to_string(),
                kind,
                cost,
                abbreviation,
            });
        }
        Ok(())
    }

    fn parse_versions(&mut self, text: &str, path: &Path) -> Result<(), BuildError> {
        for line in text.lines().filter(|line| !line.is_empty()) {
            let known = line.split_once('=').and_then(|(name, version)| {
                let list = List::ALL.into_iter().find(|list| list.name() == name)?;
                let plain = !version.is_empty()
                    && version.len() <= 64
                    && version
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'));
                plain.then(|| (list, version.to_string()))
            });
            let Some(known) = known else {
                return Err(BuildError::Parse(format!(
                    "{}: `{line}` is not `<list>=<version>`",
                    path.display()
                )));
            };
            self.versions.push(known);
        }
        Ok(())
    }

    /// The words to add to `source`, sorted by reading and name, and what
    /// was done with each row.
    ///
    /// `made` are entries that tsubame itself made from the source's
    /// (`赤々` from `赤赤`): known words too, but not counted for the costs.
    /// `class_of` gives the class id of a name of
    /// [`MOZC_POS_CLASSES`](super::source::MOZC_POS_CLASSES), `is_name` says
    /// whether a class is one of proper nouns.
    pub fn words(
        &self,
        source: &[RawEntry],
        made: &[RawEntry],
        class_of: impl Fn(&str) -> Option<u16>,
        is_name: impl Fn(u16) -> bool,
    ) -> Result<(Vec<RawEntry>, NamesReport), BuildError> {
        let mut known: HashMap<&str, Vec<&str>> = HashMap::with_capacity(source.len());
        for entry in source.iter().chain(made) {
            let readings = known.entry(&entry.surface).or_default();
            if !readings.contains(&entry.reading.as_str()) {
                readings.push(&entry.reading);
            }
        }
        let known_readings = |name: &str| known.get(name).map_or(&[][..], Vec::as_slice);
        let short = |reading: &str| reading.chars().count() <= SHORT_LATIN_KANA;
        let short_words: HashSet<&str> = source
            .iter()
            .filter(|entry| short(&entry.reading) && !is_name(entry.left_id))
            .map(|entry| entry.reading.as_str())
            .collect();

        let mut report = NamesReport::new(&self.versions);
        // What each row says by itself.
        let mut corrected = HashSet::new();
        let mut kept: Vec<(&Row, &str)> = Vec::with_capacity(self.rows.len());
        let mut rows: Vec<&Row> = self.rows.iter().collect();
        rows.sort_by_key(|row| row.list);
        for row in rows {
            report.list(row.list).rows += 1;
            let mut name = row.name.as_str();
            for (index, &(reading, wrong, right)) in CORRECTIONS.iter().enumerate() {
                if row.reading == reading && name == wrong {
                    name = right;
                    corrected.insert(index);
                }
            }
            match row.fault(name) {
                Some(reason) => report.drop(row, reason),
                None => kept.push((row, name)),
            }
        }
        report.unused_corrections = CORRECTIONS
            .iter()
            .enumerate()
            .filter(|(index, _)| !corrected.contains(index))
            .map(|(_, &(reading, wrong, _))| format!("{reading} {wrong}"))
            .collect();

        // What a name's other readings say. First the rows whose reading
        // goes on into a note, whose readings then no longer count.
        let given = readings_by_name(&kept);
        kept.retain(|&(row, name)| {
            let Some(note) = &row.note else { return true };
            let others = given[name]
                .iter()
                .filter(|(list, _)| list.same_group(row.list))
                .map(|&(_, reading)| reading);
            let reads_note = known_readings(name)
                .iter()
                .copied()
                .chain(others)
                .filter_map(|other| row.reading.strip_prefix(other))
                .any(|rest| !rest.is_empty() && aligned(note, rest));
            if reads_note {
                report.drop(row, Reason::Bracket);
            }
            !reads_note
        });
        let given = readings_by_name(&kept);
        kept.retain(|&(row, name)| {
            // Wikidata's family names and places do have readings that end
            // alike (`えち`, `おち`): there, people only.
            let longer = (row.list != List::Wikidata || row.kind == Kind::Person)
                && given[name].iter().any(|&(list, other)| {
                    list.same_group(row.list)
                        && other != row.reading
                        && (other.starts_with(&row.reading) || other.ends_with(&row.reading))
                });
            let part = longer
                || (row.kind == Kind::Person
                    && name.chars().count() >= FULL_NAME_CHARS
                    && name.char_indices().skip(1).any(|(at, _)| {
                        known_readings(&name[..at]).contains(&row.reading.as_str())
                            || known_readings(&name[at..]).contains(&row.reading.as_str())
                    }));
            if part {
                report.drop(row, Reason::Part);
            }
            !part
        });
        report.compare(&readings_by_name(&kept), known_readings);

        // Classes and costs.
        let mut medians: HashMap<Kind, (u16, i32)> = HashMap::new();
        let mut words: BTreeMap<(&str, &str), (u16, i32)> = BTreeMap::new();
        for (row, name) in kept {
            if known_readings(name).contains(&row.reading.as_str()) {
                report.drop(row, Reason::Known);
                continue;
            }
            if short_words.contains(row.reading.as_str()) && is_latin(name) {
                report.drop(row, Reason::ShortLatin);
                continue;
            }
            let (class, median) = match medians.get(&row.kind) {
                Some(&found) => found,
                None => {
                    let found = median_cost(source, row.kind, &class_of)?;
                    medians.insert(row.kind, found);
                    found
                }
            };
            let cost = median + row.cost;
            match words.entry((&row.reading, name)) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert((class, cost));
                    report.list(row.list).added += 1;
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().1 = cost.min(entry.get().1);
                    report.drop(row, Reason::Duplicate);
                }
            }
        }
        let words = words
            .into_iter()
            .map(|((reading, name), (class, cost))| RawEntry {
                reading: reading.to_string(),
                surface: name.to_string(),
                left_id: class,
                right_id: class,
                cost: cost.clamp(i16::MIN.into(), i16::MAX.into()) as i16,
            })
            .collect();
        Ok((words, report))
    }
}

/// The readings that rows give each name, with the lists they are from.
fn readings_by_name<'a>(rows: &[(&'a Row, &'a str)]) -> HashMap<&'a str, Vec<(List, &'a str)>> {
    let mut given: HashMap<&str, Vec<(List, &str)>> = HashMap::with_capacity(rows.len());
    for &(row, name) in rows {
        let readings = given.entry(name).or_default();
        let this = (row.list, row.reading.as_str());
        if !readings.contains(&this) {
            readings.push(this);
        }
    }
    given
}

/// The class id of `kind` and the median cost of the source's words in it.
fn median_cost(
    source: &[RawEntry],
    kind: Kind,
    class_of: &impl Fn(&str) -> Option<u16>,
) -> Result<(u16, i32), BuildError> {
    let missing = || {
        BuildError::Parse(format!(
            "the dictionary source has no words of the class `{}`, which added names need",
            kind.pos()
        ))
    };
    let class = class_of(kind.pos()).ok_or_else(missing)?;
    let mut costs: Vec<i32> = source
        .iter()
        .filter(|entry| entry.left_id == class)
        .map(|entry| entry.cost.into())
        .collect();
    costs.sort_unstable();
    let half = costs.len() / 2;
    match costs.len() {
        0 => Err(missing()),
        n if n % 2 == 1 => Ok((class, costs[half])),
        _ => Ok((class, (costs[half - 1] + costs[half]) / 2)),
    }
}

impl Row {
    /// What is wrong with the row by itself, with `name` as its name.
    fn fault(&self, name: &str) -> Option<Reason> {
        if self.abbreviation {
            return Some(Reason::Abbreviation);
        }
        if !READING_KANA.contains(&self.reading.chars().count())
            || !self.reading.chars().all(is_reading_kana)
        {
            return Some(Reason::Reading);
        }
        if name.is_empty() || !name.chars().all(|c| is_name_char(c, self.kind)) {
            return Some(Reason::Characters);
        }
        if name == self.reading {
            return Some(Reason::Hiragana);
        }
        (!aligned(name, &self.reading)).then_some(Reason::Misaligned)
    }
}

/// Hiragana (but no iteration mark) or the prolonged sound mark.
fn is_reading_kana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | 'ー')
}

/// Kanji and the marks that are read as one.
fn is_kanji_like(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '々' | '〆' | 'ヶ') || (is_kanji(c) && c < '\u{20000}')
}

/// Kana of either kind, but for `ヶ`.
fn is_name_kana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30f5}' | '\u{30f7}'..='\u{30fa}' | 'ー')
}

fn is_letter(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '\u{c0}'..='\u{24f}')
}

/// Whether a name is written in Latin letters, with digits and marks at most.
fn is_latin(name: &str) -> bool {
    name.contains(|c: char| is_letter(c) && !c.is_ascii_digit())
        && !name.contains(|c: char| is_kanji_like(c) || is_name_kana(c))
}

/// Whether a name can have `c`. A title can have more marks than a person,
/// where they are decoration.
fn is_name_char(c: char, kind: Kind) -> bool {
    // The ideographs of the compatibility block stand for others (Unicode's
    // NFC replaces them), but for the twelve that are ideographs of their
    // own. The lists are in NFC.
    let replaced = matches!(c, '\u{f900}'..='\u{faff}')
        && !matches!(
            c,
            '\u{fa0e}'
                | '\u{fa0f}'
                | '\u{fa11}'
                | '\u{fa13}'
                | '\u{fa14}'
                | '\u{fa1f}'
                | '\u{fa21}'
                | '\u{fa23}'
                | '\u{fa24}'
                | '\u{fa27}'..='\u{fa29}'
        );
    if (is_kanji_like(c) && !replaced) || is_name_kana(c) || is_letter(c) {
        return true;
    }
    "・＝=.'’- ".contains(c)
        || (!kind.is_personal() && "ゝゞヽヾ!！?？,、。&＆:：−–~〜+＋×☆★♪♡/".contains(c))
}

/// A reading in hiragana, without spaces and separators.
fn clean_reading(reading: &str) -> String {
    reading
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '・' | '=' | '＝'))
        .map(|c| match c {
            'ヽ' | 'ヾ' => c,
            _ => char_to_hiragana(c),
        })
        .collect()
}

/// The name without the note in brackets at its end (`…（歌手）`) and without
/// spaces between Japanese characters, and the note.
fn clean_name(written: &str) -> (String, Option<String>) {
    let text = written.replace('\u{3000}', " ");
    let mut text = text.trim();
    let mut note = None;
    if let Some(inner) = text.strip_suffix([')', '）'])
        && let Some(open) = inner.rfind(['(', '（', ')', '）'])
        && let Some(found) = inner[open..].strip_prefix(['(', '（'])
    {
        note = Some(found.trim().to_string());
        text = text[..open].trim_end();
    }
    let japanese = |c: char| is_kanji_like(c) || is_name_kana(c);
    let mut name = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(' ') {
        name.push_str(&rest[..at]);
        let after = rest[at..].trim_start_matches(' ');
        if !(name.ends_with(japanese) && after.starts_with(japanese)) {
            name.push_str(&rest[at..rest.len() - after.len()]);
        }
        rest = after;
    }
    name.push_str(rest);
    (name, note)
}

/// Whether `reading` can be how `name` is read: the name's kana are in it in
/// their order, with 1 to [`KANA_PER_KANJI`] kana for each kanji between
/// them and at least one for a run of letters or digits.
fn aligned(name: &str, reading: &str) -> bool {
    #[derive(Clone, Copy, PartialEq)]
    enum Part {
        Kana,
        Kanji,
        Other,
    }
    let part_of = |c: char| match c {
        _ if is_name_kana(c) => Part::Kana,
        _ if is_kanji_like(c) => Part::Kanji,
        _ => Part::Other,
    };
    let name: Vec<char> = name.chars().collect();
    let reading: Vec<char> = reading.chars().collect();
    let n = reading.len();
    // Where in the reading the parts so far can end.
    let mut ends = vec![false; n + 1];
    ends[0] = true;
    for part in name.chunk_by(|&a, &b| part_of(a) == part_of(b)) {
        let mut next = vec![false; n + 1];
        let kana: Vec<char> = part.iter().map(|&c| char_to_hiragana(c)).collect();
        let kind = part_of(part[0]);
        if kind == Part::Kana && kana.iter().all(|&c| is_reading_kana(c)) {
            for at in (0..=n).filter(|&at| ends[at] && reading[at..].starts_with(&kana)) {
                next[at + kana.len()] = true;
            }
        } else if kind == Part::Kanji {
            for at in (0..=n).filter(|&at| ends[at]) {
                let last = n.min(at + KANA_PER_KANJI * part.len());
                for end in next.iter_mut().take(last + 1).skip(at + part.len()) {
                    *end = true;
                }
            }
        } else if let Some(first) = ends.iter().position(|&end| end) {
            let read = part
                .iter()
                .any(|&c| is_letter(c) || matches!(c, '&' | '＆' | '+' | '＋' | '×'));
            for end in &mut next[(first + usize::from(read)).min(n + 1)..] {
                *end = true;
            }
        }
        ends = next;
    }
    ends[n]
}

/// What was done with one list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListReport {
    pub list: List,
    pub rows: usize,
    /// Words that this list was the first to have.
    pub added: usize,
    pub dropped: BTreeMap<Reason, usize>,
    /// Names of three characters or more with a kanji that another source
    /// has too, and those of them with a reading in common with it. A
    /// difference is not always a mistake: two people can write one name
    /// and read it differently.
    pub compared: usize,
    pub agreeing: usize,
}

impl ListReport {
    /// The share of `agreeing`, in percent.
    pub fn agreement(&self) -> f64 {
        100.0 * self.agreeing as f64 / self.compared.max(1) as f64
    }
}

/// What was done with the lists' rows, for whoever builds the dictionary
/// and for whoever raises a pin.
#[derive(Debug, Clone)]
pub struct NamesReport {
    pub lists: Vec<ListReport>,
    versions: Vec<(List, String)>,
    /// Corrections (`CORRECTIONS`) that no row matched.
    pub unused_corrections: Vec<String>,
    /// How many names sound like an everyday phrase and cost more for it.
    pub like_phrases: usize,
    /// One tab-separated line for each row that was dropped (`dropped`, the
    /// reason, the list, the reading, the name as the list has it), for
    /// each name read differently elsewhere (`differs`, the list, the name,
    /// its readings, the others') and for each that sounds like a phrase
    /// (`phrase`, the reading, the name, the phrase, the cost before and
    /// after).
    pub details: Vec<String>,
}

impl NamesReport {
    fn new(versions: &[(List, String)]) -> NamesReport {
        let lists = List::ALL.map(|list| ListReport {
            list,
            rows: 0,
            added: 0,
            dropped: BTreeMap::new(),
            compared: 0,
            agreeing: 0,
        });
        NamesReport {
            lists: lists.into(),
            versions: versions.to_vec(),
            unused_corrections: Vec::new(),
            like_phrases: 0,
            details: Vec::new(),
        }
    }

    fn list(&mut self, list: List) -> &mut ListReport {
        &mut self.lists[list as usize]
    }

    fn drop(&mut self, row: &Row, reason: Reason) {
        *self.list(row.list).dropped.entry(reason).or_default() += 1;
        self.details.push(format!(
            "dropped\t{}\t{}\t{}\t{}",
            reason.name(),
            row.list.name(),
            row.reading,
            row.written
        ));
    }

    /// Notes which of `words` were made dearer.
    pub(super) fn raised(&mut self, words: &[RawEntry], raised: &[Raised]) {
        self.like_phrases = raised.len();
        self.details.extend(raised.iter().map(|raised| {
            let word = &words[raised.index];
            format!(
                "phrase\t{}\t{}\t{}\t{}\t{}",
                word.reading, word.surface, raised.phrase, raised.cost, word.cost
            )
        }));
    }

    /// Compares the readings that the lists give a name with each other's
    /// and with the source's.
    fn compare<'a>(
        &mut self,
        given: &HashMap<&'a str, Vec<(List, &'a str)>>,
        known_readings: impl Fn(&str) -> &'a [&'a str],
    ) {
        let mut names: Vec<&str> = given
            .keys()
            .copied()
            .filter(|name| name.chars().count() >= 3 && name.contains(is_kanji_like))
            .collect();
        names.sort_unstable();
        for name in names {
            let readings = &given[name];
            for list in List::ALL {
                let own: Vec<&str> = readings
                    .iter()
                    .filter(|&&(from, _)| from == list)
                    .map(|&(_, reading)| reading)
                    .collect();
                let others: Vec<(&str, &str)> = readings
                    .iter()
                    .filter(|&&(from, _)| from != list)
                    .map(|&(from, reading)| (from.name(), reading))
                    .chain(
                        known_readings(name)
                            .iter()
                            .map(|&reading| ("source", reading)),
                    )
                    .collect();
                if own.is_empty() || others.is_empty() {
                    continue;
                }
                self.list(list).compared += 1;
                if others.iter().any(|(_, reading)| own.contains(reading)) {
                    self.list(list).agreeing += 1;
                } else {
                    let others: Vec<String> = others
                        .iter()
                        .map(|(from, reading)| format!("{from}:{reading}"))
                        .collect();
                    self.details.push(format!(
                        "differs\t{}\t{name}\t{}\t{}",
                        list.name(),
                        own.join(" "),
                        others.join(" ")
                    ));
                }
            }
        }
    }

    /// An error if a list gave no word at all, or if too few of its readings
    /// are those of the other sources ([`AGREEMENT_FLOOR`]): its format or
    /// its content is not what it was when its pin was set.
    pub fn check(&self) -> Result<(), BuildError> {
        for report in &self.lists {
            let name = report.list.name();
            if report.added == 0 {
                return Err(BuildError::Parse(format!(
                    "none of the {} rows of {name} became a word",
                    report.rows
                )));
            }
            if report.compared >= AGREEMENT_NAMES && report.agreement() < AGREEMENT_FLOOR {
                return Err(BuildError::Parse(format!(
                    "{name}: only {:.1}% of the {} names that another source has too are read \
                     as there (at least {AGREEMENT_FLOOR}% expected)",
                    report.agreement(),
                    report.compared
                )));
            }
        }
        Ok(())
    }

    /// `names.<list>=<words added>`, `names_like_phrases=<words>` and
    /// `names_version.<list>=<version>` lines for the dictionary's metadata.
    pub fn description(&self) -> String {
        let mut lines = String::new();
        for report in &self.lists {
            lines.push_str(&format!("names.{}={}\n", report.list.name(), report.added));
        }
        lines.push_str(&format!("names_like_phrases={}\n", self.like_phrases));
        for (list, version) in &self.versions {
            lines.push_str(&format!("names_version.{}={version}\n", list.name()));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every name here was made up for these tests.

    const PERSON: u16 = 1;
    const FAMILY: u16 = 2;
    const GIVEN: u16 = 3;
    const PLACE: u16 = 4;
    const PROPER: u16 = 5;
    const NOUN: u16 = 6;

    fn is_name(class: u16) -> bool {
        class != NOUN
    }

    fn class_of(name: &str) -> Option<u16> {
        Some(match name {
            "person" => PERSON,
            "family-name" => FAMILY,
            "given-name" => GIVEN,
            "place" => PLACE,
            "proper" => PROPER,
            "noun" => NOUN,
            _ => return None,
        })
    }

    fn entry(reading: &str, surface: &str, class: u16, cost: i16) -> RawEntry {
        RawEntry {
            reading: reading.to_string(),
            surface: surface.to_string(),
            left_id: class,
            right_id: class,
            cost,
        }
    }

    /// A source with a few words of each class; the medians are 5000 for
    /// people, 7000 for family names, 6000 for the rest.
    fn source() -> Vec<RawEntry> {
        vec![
            entry("みほんだにさんぷる", "見本谷さんぷる", PERSON, 4000),
            entry("ためしざわれい", "試沢例", PERSON, 5000),
            entry("かりのなまえ", "仮野名前", PERSON, 9000),
            entry("みほんだに", "見本谷", FAMILY, 6900),
            entry("ためしざわ", "試沢", FAMILY, 7100),
            entry("れい", "例", GIVEN, 6000),
            entry("ためしまち", "試町", PLACE, 6000),
            entry("ためしごう", "試号", PROPER, 6000),
            entry("れいだい", "例題", NOUN, 6000),
        ]
    }

    fn lists(rows: &[(List, &str)]) -> NameLists {
        let mut lists = NameLists::default();
        for (list, text) in rows {
            lists.parse(*list, text, Path::new("list")).unwrap();
        }
        lists
    }

    /// The words of `rows` as `reading name class cost`.
    fn words(rows: &[(List, &str)]) -> (Vec<String>, NamesReport) {
        let (words, report) = lists(rows)
            .words(&source(), &[], class_of, is_name)
            .unwrap();
        let words = words
            .iter()
            .map(|w| format!("{} {} {} {}", w.reading, w.surface, w.left_id, w.cost))
            .collect();
        (words, report)
    }

    /// Why the only row of `text` was dropped, if it was.
    fn reason(list: List, text: &str) -> Option<Reason> {
        let (_, report) = words(&[(list, text)]);
        report.lists[list as usize].dropped.keys().next().copied()
    }

    #[test]
    fn names_and_readings_are_cleaned() {
        let name = |written: &str| clean_name(written).0;
        assert_eq!(name("見本谷　れい"), "見本谷れい");
        assert_eq!(name(" 見本谷  れい "), "見本谷れい");
        assert_eq!(name("Sample Name"), "Sample Name");
        assert_eq!(name("見本谷 Rei"), "見本谷 Rei");
        assert_eq!(
            clean_name("見本谷れい（見本）"),
            ("見本谷れい".to_string(), Some("見本".to_string()))
        );
        assert_eq!(name("見本谷れい (1号)"), "見本谷れい");
        // Only at the end, and only one.
        assert_eq!(name("見本（谷）れい"), "見本（谷）れい");
        assert_eq!(name("見本谷（一）（二）"), "見本谷（一）");
        assert_eq!(name("見本谷）"), "見本谷）");
        assert_eq!(clean_reading("ミホンダニ　れい"), "みほんだにれい");
        assert_eq!(
            clean_reading("サンプル・ネーム＝れい"),
            "さんぷるねーむれい"
        );
    }

    #[test]
    fn a_reading_fits_the_kana_and_the_number_of_kanji() {
        assert!(aligned("見本谷れい", "みほんだにれい"));
        assert!(aligned("見本谷レイ", "みほんだにれい"));
        // Without the given name, or with another.
        assert!(!aligned("見本谷れい", "みほんだに"));
        assert!(!aligned("見本谷れい", "みほんだにれいこ"));
        // Seven kana for a kanji, not eight; at least one.
        assert!(aligned("例", "あいうえおかき"));
        assert!(!aligned("例", "あいうえおかきく"));
        assert!(!aligned("見本谷", "みほ"));
        // Letters are read somehow, marks need not be.
        assert!(aligned("Sample例", "さんぷるれい"));
        assert!(!aligned("例Z", "れ"));
        assert!(aligned("例☆れい", "れいれい"));
        assert!(!aligned("れい", ""));
    }

    #[test]
    fn a_row_that_is_not_a_name_is_dropped() {
        use List::{Buimei, OtakuGame, Wikidata};
        let cases = [
            (
                OtakuGame,
                "みほ\t見本谷みほ\t短縮よみ\t",
                Reason::Abbreviation,
            ),
            (Buimei, "mihon\t見本", Reason::Reading),
            (Buimei, "み\t見", Reason::Reading),
            (Buimei, "みほん\t見本🍅", Reason::Characters),
            (Buimei, "みほん\t見本★", Reason::Characters),
            (Buimei, "みほん\t", Reason::Characters),
            (Wikidata, "みほん\t\u{f900}\twork\t0", Reason::Characters),
            (Buimei, "みほん\tみほん", Reason::Hiragana),
            (Buimei, "みほんだに\t見本谷さんぷる", Reason::Misaligned),
            // The source has `試沢` as `ためしざわ`: this is a part of it.
            (Buimei, "ためしざわ\t試沢例子", Reason::Part),
            (Buimei, "ためしざわれい\t試沢例", Reason::Known),
            // In whatever class.
            (OtakuGame, "れいだい\t例題\t人名\t", Reason::Known),
        ];
        for (list, text, expected) in cases {
            assert_eq!(reason(list, text), Some(expected), "{text}");
        }
        assert_eq!(reason(Buimei, "みほんだにれいこ\t見本谷例子"), None);
        // A title can have marks that a person's name cannot.
        assert_eq!(reason(Wikidata, "みほん\t見本★\twork\t0"), None);
    }

    #[test]
    fn a_reading_of_a_part_is_dropped_if_the_list_has_the_whole() {
        let (added, _) = words(&[(
            List::Buimei,
            "かくうざき\t架空崎零子\nかくうざきれいこ\t架空崎零子\n",
        )]);
        assert_eq!(added, ["かくうざきれいこ 架空崎零子 1 5000"]);
        // Two places can be written the same and read alike at the end.
        let (added, _) = words(&[(
            List::Wikidata,
            "おち\t架地\tplace\t0\nかおち\t架地\tplace\t0\n",
        )]);
        assert_eq!(added.len(), 2);
    }

    #[test]
    fn the_reading_of_a_note_in_brackets_is_no_reading_of_the_name() {
        // `れいだい` is `例題`: the rest is `（追加）`.
        assert_eq!(
            reason(List::OtakuGame, "れいだいついか\t例題（追加）\t人名\t"),
            Some(Reason::Bracket)
        );
        // A reading without the note, or one the note cannot account for.
        assert_eq!(
            reason(List::OtakuGame, "れいだい\t例題（追加）\t人名\t"),
            Some(Reason::Known)
        );
        assert_eq!(
            reason(List::Wikidata, "れいだいこ\t例題 (見本作家)\thuman\t0"),
            None
        );
        // The wrong reading does not make the right one a part of a name.
        let (added, _) = words(&[(
            List::Wikidata,
            "かくうざき\t架空崎\thuman\t0\nかくうざきにだいめ\t架空崎 (2代目)\thuman\t0\n",
        )]);
        assert_eq!(added, ["かくうざき 架空崎 1 5500"]);
    }

    #[test]
    fn costs_are_the_median_of_the_class_and_how_known_the_item_is() {
        let (added, _) = words(&[(
            List::Wikidata,
            "ああ\t亜亜\tfamily\t0\n\
             いい\t亜伊\tcharacter\t3\n\
             うう\t亜宇\tstation\t15\n\
             ええ\t亜江\tother\t400\n",
        )]);
        assert_eq!(
            added,
            [
                "ああ 亜亜 2 7500",
                "いい 亜伊 1 5200",
                "うう 亜宇 4 5000",
                "ええ 亜江 5 5000",
            ]
        );
    }

    #[test]
    fn the_first_list_gives_the_class_and_the_lowest_cost_counts() {
        let (added, report) = words(&[
            (List::OtakuGame, "かくうざきれいこ\t架空崎零子\t人名\t\n"),
            (List::Wikidata, "かくうざきれいこ\t架空崎零子\tfamily\t0\n"),
        ]);
        assert_eq!(added, ["かくうざきれいこ 架空崎零子 2 5000"]);
        assert_eq!(report.lists[List::Wikidata as usize].added, 1);
        assert_eq!(report.lists[List::OtakuGame as usize].added, 0);
    }

    #[test]
    fn a_known_mistake_is_corrected() {
        let (added, report) = words(&[(List::OtakuGame, "ぶいちゅーばー\tVtuber\t名詞\t\n")]);
        assert_eq!(added, ["ぶいちゅーばー VTuber 6 6000"]);
        assert!(report.unused_corrections.is_empty());
        let (_, report) = words(&[(List::OtakuGame, "ああ\t亜亜\t名詞\t\n")]);
        assert_eq!(report.unused_corrections, ["ぶいちゅーばー Vtuber"]);
    }

    #[test]
    fn entries_made_from_the_source_are_known_but_do_not_count_for_costs() {
        let text = "れいれい\t例々\t名詞\t\nああ\t亜亜\t名詞\t\n";
        let made = [entry("れいれい", "例々", NOUN, -30000)];
        let (words, _) = lists(&[(List::OtakuGame, text)])
            .words(&source(), &made, class_of, is_name)
            .unwrap();
        assert_eq!(words, [entry("ああ", "亜亜", NOUN, 6000)]);
    }

    #[test]
    fn a_short_name_in_latin_letters_gives_way_to_an_ordinary_word() {
        let mut source = source();
        source.push(entry("ほん", "本", NOUN, 6000));
        source.push(entry("かかく", "価格", NOUN, 6000));
        let reason = |row: &str| {
            let (_, report) = lists(&[(List::Wikidata, &format!("{row}\tother\t0\n"))])
                .words(&source, &[], class_of, is_name)
                .unwrap();
            let dropped = &report.lists[List::Wikidata as usize].dropped;
            dropped.keys().next().copied()
        };
        for row in ["ほん\tHON", "ほん\thon", "ほん\tHö-N", "ほん\tHON2"] {
            assert_eq!(reason(row), Some(Reason::ShortLatin), "{row}");
        }
        for row in [
            // Three kana; Japanese letters; digits alone.
            "かかく\tKAKAKU",
            "ほん\t翻",
            "ほん\tHん",
            "ほん\t42",
            // Only a given name is read like this, or nothing at all.
            "れい\tREI",
            "ぽぬ\tPONU",
        ] {
            assert_eq!(reason(row), None, "{row}");
        }
    }

    #[test]
    fn a_class_without_words_is_an_error() {
        let one = lists(&[(List::Wikidata, "ああ\t亜亜\torg\t0\n")]);
        let error = one.words(&source(), &[], class_of, is_name).unwrap_err();
        assert!(error.to_string().contains("organization"), "{error}");
    }

    #[test]
    fn a_malformed_list_is_an_error() {
        for (list, text) in [
            (List::Buimei, "reading only\n"),
            (List::Wikidata, "ああ\t亜亜\thuman\n"),
            (List::Wikidata, "ああ\t亜亜\thuman\tmany\n"),
            (List::Wikidata, "ああ\t亜亜\trobot\t1\n"),
            (List::OtakuGame, "ああ\t亜亜\t動詞\t\n"),
        ] {
            let parsed = NameLists::default().parse(list, text, Path::new("list"));
            let error = parsed.unwrap_err().to_string();
            assert!(error.contains("list:1:"), "{text}: {error}");
        }
        // Comments, a byte order mark and Windows' line ends are not.
        let text = "\u{feff}# a comment\r\n! another\r\n\r\nああ\t亜亜\t名詞\tnote\r\n";
        assert_eq!(words(&[(List::OtakuGame, text)]).0, ["ああ 亜亜 6 6000"]);
    }

    /// `count` names, each with one kanji and three kana; the reading of the
    /// kanji is `kanji`.
    fn made_up(count: u32, kanji: &str) -> String {
        let kana = |n: u32| char::from_u32(0x30a2 + 2 * (n % 5)).unwrap();
        (0..count)
            .map(|n| {
                let rest: String = [kana(n), kana(n / 5), kana(n / 25)].iter().collect();
                format!("{kanji}{}\t架{rest}\n", crate::kana::to_hiragana(&rest))
            })
            .collect()
    }

    #[test]
    fn lists_that_disagree_with_each_other_are_refused() {
        let other = "ああ\t亜亜\t名詞\t\n";
        let wikidata = |text: &str| text.replace('\n', "\thuman\t1\n") + "いい\t亜亜\tplace\t0\n";
        let with = |vtubers: &str| {
            words(&[
                (List::Wikidata, &wikidata(&made_up(100, "か"))),
                (List::Buimei, vtubers),
                (List::VtuberDictionary, "うう\t亜亜\n"),
                (List::OtakuGame, other),
            ])
            .1
        };
        let agreeing = with(&(made_up(100, "か") + "ええ\t亜亜\n"));
        let list = &agreeing.lists[List::Buimei as usize];
        assert_eq!((list.compared, list.agreeing), (100, 100));
        agreeing.check().unwrap();

        let differing = with(&(made_up(90, "か") + &made_up(100, "きょ")[..]));
        let list = &differing.lists[List::Buimei as usize];
        assert_eq!((list.compared, list.agreeing), (100, 90));
        assert!(
            differing
                .details
                .iter()
                .any(|line| line.starts_with("differs\tbuimei-dict\t"))
        );
        let error = differing.check().unwrap_err().to_string();
        assert!(error.contains("90.0%"), "{error}");
    }

    #[test]
    fn a_list_without_any_word_is_refused() {
        let (_, report) = words(&[(List::Buimei, "ああ\t亜亜\n")]);
        let error = report.check().unwrap_err().to_string();
        assert!(error.contains("wikidata"), "{error}");
    }
}
