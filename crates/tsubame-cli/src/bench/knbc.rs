//! Derives tsubame's evaluation set from the KNB corpus.
//!
//! The KNB corpus (Kyoto University and NTT Blog Corpus, version 1.0) is 249
//! blog articles written for the corpus by 81 students, segmented into words
//! by hand with a reading for every word. `scripts/fetch-data.sh` downloads
//! it; this module turns its `corpus1` directory into two files in
//! AJIMEE-Bench's JSON layout, one item per annotated sentence:
//!
//! * `input`: the sentence's reading, as someone would type it;
//! * `expected_output`: how the author wrote it;
//! * `context_text`: the text of the article before it.
//!
//! The derivation is a pure function of the corpus files. Its rules are
//! written down in `docs/evaluation.md`; the short version:
//!
//! * A word written in kana and kanji is read as annotated. A word with
//!   neither (digits, Latin letters, symbols) is typed as it is written.
//! * A sentence is left out if a reading is not in kana, if the typed form of
//!   a word cannot be recovered from its reading (`２万` read `にまん`), or
//!   if nothing in it needs converting.
//! * Authors with an even number form the dev set, the others the held-out
//!   set, so the two share no author.

use std::collections::BTreeMap;
use std::path::Path;

use super::stats::fnv1a64;
use tsubame_core::kana::{to_hiragana, to_katakana};

/// Name of the derivation rules. Change it, and the checksums below, whenever
/// a rule changes: numbers from different versions are not comparable.
pub const VERSION: &str = "tsubame-knbc-1";

/// FNV-1a 64 of the files derived from `KNBC_v1.0_090925_utf8.tar.bz2`.
const DEV_CHECKSUM: u64 = 0x0939_1e38_28f1_878e;
const HELDOUT_CHECKSUM: u64 = 0xfa4c_3cc7_fdd7_2c22;

pub const DEV_FILE: &str = "knbc-dev.json";
pub const HELDOUT_FILE: &str = "knbc-heldout.json";

/// Characters of preceding text kept as an item's left context.
const CONTEXT_CHARS: usize = 100;

/// Readings the corpus gives that nobody would type for the word, found while
/// checking a sample of the derived items by hand: (surface, reading in the
/// corpus, reading as typed).
const READING_FIXES: [(&str, &str, &str); 2] = [
    // 18 occurrences; `ぎょーざ` is how the corpus's dictionary spells it.
    ("餃子", "ぎょーざ", "ぎょうざ"),
    // `体中`: modern spelling is `じゅう`.
    ("中", "ぢゅう", "じゅう"),
];

/// Counters whose reading after a number is a native Japanese one (`２４日`
/// is `にじゅうよっ` + `か`, `２人` is `ふた` + `り`). With the digits typed as
/// digits, nobody types `24か` or `2り`, and what they do type instead cannot
/// be told from the annotation.
const NATIVE_COUNTERS: [(&str, &str); 3] = [("日", "か"), ("日", "たち"), ("人", "り")];

/// One word of the corpus.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Morpheme {
    surface: String,
    reading: String,
}

/// Where a parenthesised remark was cut out of its sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bracket {
    /// Offset in characters into the sentence, counting remarks already put
    /// back.
    at: usize,
    open: String,
    close: String,
}

/// One annotated unit: a sentence, or a parenthesised remark that the corpus
/// stores separately from the sentence it was written in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unit {
    id: String,
    /// The three numbers at the end of the id; the last one is 1 for the
    /// sentence itself and counts up for its remarks.
    position: (u32, u32, u32),
    bracket: Option<Bracket>,
    morphemes: Vec<Morpheme>,
}

impl Unit {
    fn text(&self) -> String {
        self.morphemes.iter().map(|m| m.surface.as_str()).collect()
    }
}

/// One blog article.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Article {
    /// For example `KN012`.
    author: String,
    author_number: u32,
    /// `Keitai`, `Kyoto`, `Sports` or `Gourmet`.
    topic: String,
    units: Vec<Unit>,
}

/// One derived evaluation item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    pub index: String,
    pub context: String,
    /// The reading in hiragana.
    pub reading: String,
    pub expected: Vec<String>,
    pub topic: String,
    pub author: String,
}

/// Why a unit did not become an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dropped {
    /// A word in kana or kanji whose reading field is not kana, for example
    /// `笑` left as `笑`.
    ReadingNotKana,
    /// A word mixing kana or kanji with digits, letters or symbols that its
    /// reading spells out, for example `２万` read `にまん`: what was typed
    /// cannot be told from the reading.
    TypedFormUnknown,
    /// No kana in the reading: a URL, a number, a row of dots.
    NothingToConvert,
}

impl Dropped {
    fn describe(self) -> &'static str {
        match self {
            Dropped::ReadingNotKana => "a reading is not in kana",
            Dropped::TypedFormUnknown => "the typed form of a word cannot be recovered",
            Dropped::NothingToConvert => "nothing to convert",
        }
    }
}

/// The result of deriving the whole corpus.
#[derive(Debug, Default)]
pub struct Derivation {
    pub articles: usize,
    pub units: usize,
    pub dev: Vec<Derived>,
    pub heldout: Vec<Derived>,
    pub dropped: BTreeMap<Dropped, usize>,
}

fn is_kana(c: char) -> bool {
    matches!(c,
        '\u{3041}'..='\u{3096}'   // hiragana
        | '\u{309d}' | '\u{309e}' // ゝゞ
        | '\u{30a1}'..='\u{30fa}' // katakana
        | '\u{30fc}'..='\u{30fe}' // ーヽヾ
    )
}

fn is_kanji(c: char) -> bool {
    matches!(c,
        '\u{4e00}'..='\u{9fff}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{f900}'..='\u{faff}'
        | '々' | '〆' | '〇'
    )
}

/// Full-width digits and Latin letters to ASCII. The corpus stores every
/// character full-width, so the width its authors typed is not known.
fn fold_alnum(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => {
                char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
            }
            _ => c,
        })
        .collect()
}

/// The reading of one word as typed, in hiragana.
fn typed_reading(morpheme: &Morpheme) -> Result<String, Dropped> {
    let written = |c: char| is_kana(c) || is_kanji(c);
    let surface = &morpheme.surface;
    if !surface.chars().any(written) {
        // Digits, letters, symbols: typed as written, whatever the reading
        // field says (the corpus reads `１５００` as `せんごひゃく` and `ａｕ` as
        // `えーゆー`, but nobody types those to get digits or letters).
        return Ok(fold_alnum(surface));
    }
    let other = |s: &str| -> String { s.chars().filter(|&c| !written(c)).collect() };
    if other(&morpheme.reading) != other(surface) {
        // The reading spells out something that is not kana or kanji, or
        // carries a character the surface does not have.
        return Err(if surface.chars().all(written) {
            Dropped::ReadingNotKana
        } else {
            Dropped::TypedFormUnknown
        });
    }
    if morpheme.reading.chars().any(is_kanji) {
        return Err(Dropped::ReadingNotKana);
    }
    let reading = READING_FIXES
        .iter()
        .find(|(s, r, _)| *s == surface && *r == morpheme.reading)
        .map_or(morpheme.reading.as_str(), |(_, _, typed)| typed);
    Ok(fold_alnum(&to_hiragana(reading)))
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| matches!(c, '０'..='９' | '0'..='9'))
}

fn derive_unit(unit: &Unit, context: &str, article: &Article) -> Result<Derived, Dropped> {
    let mut reading = String::new();
    for (n, morpheme) in unit.morphemes.iter().enumerate() {
        let after_digits = n > 0 && is_digits(&unit.morphemes[n - 1].surface);
        if after_digits
            && NATIVE_COUNTERS.contains(&(morpheme.surface.as_str(), morpheme.reading.as_str()))
        {
            return Err(Dropped::TypedFormUnknown);
        }
        reading.push_str(&typed_reading(morpheme)?);
    }
    if !reading.chars().any(is_kana) {
        return Err(Dropped::NothingToConvert);
    }
    let text = unit.text();
    let folded = fold_alnum(&text);
    let mut expected = vec![text];
    if folded != expected[0] {
        expected.push(folded);
    }
    let skip = context.chars().count().saturating_sub(CONTEXT_CHARS);
    Ok(Derived {
        index: unit.id.clone(),
        context: context.chars().skip(skip).collect(),
        reading,
        expected,
        topic: article.topic.clone(),
        author: article.author.clone(),
    })
}

/// Derives every article. Articles must be in a fixed order for the output
/// to be reproducible; [`read_corpus`] sorts them by name.
fn derive(articles: &[Article]) -> Derivation {
    let mut out = Derivation {
        articles: articles.len(),
        ..Derivation::default()
    };
    for article in articles {
        // The article's text before the sentence being derived.
        let mut before = String::new();
        let mut index = 0;
        while index < article.units.len() {
            // A sentence and the remarks cut out of it share the first two
            // position numbers.
            let key = (
                article.units[index].position.0,
                article.units[index].position.1,
            );
            let end = article.units[index..]
                .iter()
                .position(|u| (u.position.0, u.position.1) != key)
                .map_or(article.units.len(), |n| index + n);
            // The sentence as the author wrote it, rebuilt as remarks are
            // put back where they were.
            let mut sentence = String::new();
            // The remarks put back so far.
            let mut restored: Vec<Restored> = Vec::new();
            for unit in &article.units[index..end] {
                out.units += 1;
                let text = unit.text();
                let context = match &unit.bracket {
                    None => {
                        let context = format!("{before}{sentence}");
                        sentence.push_str(&text);
                        context
                    }
                    Some(bracket) => {
                        let chars = written_position(bracket.at, &restored);
                        let at = sentence
                            .char_indices()
                            .nth(chars)
                            .map_or(sentence.len(), |(byte, _)| byte);
                        let context = format!("{before}{}{}", &sentence[..at], bracket.open);
                        let insert = format!("{}{text}{}", bracket.open, bracket.close);
                        sentence.insert_str(at, &insert);
                        restored.push(Restored {
                            at: bracket.at,
                            chars: text.chars().count(),
                            open: bracket.open.chars().count(),
                            close: bracket.close.chars().count(),
                        });
                        context
                    }
                };
                match derive_unit(unit, &context, article) {
                    Ok(item) => {
                        if article.author_number % 2 == 0 {
                            out.dev.push(item);
                        } else {
                            out.heldout.push(item);
                        }
                    }
                    Err(reason) => *out.dropped.entry(reason).or_default() += 1,
                }
            }
            before.push_str(&sentence);
            index = end;
        }
    }
    out
}

/// A remark already put back into its sentence.
#[derive(Debug, Clone, Copy)]
struct Restored {
    /// Where it went, as the corpus counts.
    at: usize,
    /// Lengths in characters of its text and of its two brackets.
    chars: usize,
    open: usize,
    close: usize,
}

/// Turns a bracket position of the corpus into a character offset in the
/// sentence rebuilt so far.
///
/// The corpus counts in the sentence with the earlier remarks back in place
/// and **each bracket as one character**, whatever its width: with the
/// two-character `——` the second remark of a sentence is otherwise put back
/// two characters early for each bracket before it.
fn written_position(at: usize, restored: &[Restored]) -> usize {
    let mut position = at;
    for earlier in restored {
        if at >= earlier.at + earlier.chars + 2 {
            // After the earlier remark.
            position += earlier.open + earlier.close - 2;
        } else if at > earlier.at {
            // Inside it.
            position += earlier.open - 1;
        }
    }
    position
}

/// Whether a line of a sentence file starts a phrase (`* 1D ...`) or a tag
/// unit (`+ 1D ...`) rather than being a word written `*` or `+`.
fn is_marker(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("* ").or_else(|| line.strip_prefix("+ ")) else {
        return false;
    };
    let target = rest.split(' ').next().unwrap_or("");
    let number = target.trim_end_matches(|c: char| c.is_ascii_uppercase());
    number.len() < target.len() && number.parse::<i32>().is_ok()
}

/// Parses one sentence file in KNP format. Returns `None` for a file without
/// words.
fn parse_unit(id: &str, position: (u32, u32, u32), text: &str) -> Result<Option<Unit>, String> {
    let mut bracket_at = None;
    let (mut open, mut close) = (String::new(), String::new());
    let mut morphemes = Vec::new();
    for line in text.lines() {
        if line == "EOS" {
            break;
        }
        if let Some(header) = line.strip_prefix("# ") {
            for field in header.split(' ') {
                if let Some(value) = field.strip_prefix("括弧位置:") {
                    bracket_at = Some(
                        value
                            .parse::<usize>()
                            .map_err(|_| format!("{id}: bad bracket position `{value}`"))?,
                    );
                } else if let Some(value) = field.strip_prefix("括弧始:") {
                    open = value.to_string();
                } else if let Some(value) = field.strip_prefix("括弧終:") {
                    close = value.to_string();
                }
            }
            continue;
        }
        // `*` starts a phrase and `+` a tag unit; everything else is a word:
        // surface, reading, lemma, part of speech, ...
        if is_marker(line) || line.is_empty() {
            continue;
        }
        let mut fields = line.split(' ');
        match (fields.next(), fields.next(), fields.next()) {
            (Some(surface), Some(reading), Some(_))
                if !surface.is_empty() && !reading.is_empty() =>
            {
                morphemes.push(Morpheme {
                    surface: surface.to_string(),
                    reading: reading.to_string(),
                });
            }
            _ => return Err(format!("{id}: cannot read the word line `{line}`")),
        }
    }
    if morphemes.is_empty() {
        return Ok(None);
    }
    Ok(Some(Unit {
        id: id.to_string(),
        position,
        bracket: bracket_at.map(|at| Bracket { at, open, close }),
        morphemes,
    }))
}

/// `KN012_Kyoto_03` → (`KN012`, 12, `Kyoto`).
fn parse_article_name(name: &str) -> Option<(String, u32, String)> {
    let mut parts = name.split('_');
    let (author, topic, _serial) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let number = author.strip_prefix("KN")?.parse().ok()?;
    Some((author.to_string(), number, topic.to_string()))
}

/// `KN012_Kyoto_03-1-12-02` in article `KN012_Kyoto_03` → (1, 12, 2).
fn parse_position(article: &str, file: &str) -> Option<(u32, u32, u32)> {
    let rest = file.strip_prefix(article)?.strip_prefix('-')?;
    let mut numbers = rest.split('-').map(str::parse::<u32>);
    let position = (
        numbers.next()?.ok()?,
        numbers.next()?.ok()?,
        numbers.next()?.ok()?,
    );
    numbers.next().is_none().then_some(position)
}

fn sorted_names(dir: &Path) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        if let Some(name) = entry.file_name().to_str() {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}

/// Reads the corpus's `corpus1` directory: one directory per article, one
/// file per sentence.
fn read_corpus(dir: &Path) -> Result<Vec<Article>, String> {
    let mut articles = Vec::new();
    for name in sorted_names(dir)? {
        let Some((author, author_number, topic)) = parse_article_name(&name) else {
            continue;
        };
        let article_dir = dir.join(&name);
        if !article_dir.is_dir() {
            continue;
        }
        let mut units = Vec::new();
        for file in sorted_names(&article_dir)? {
            // Skips the per-article index (`fileinfos`) and stray files.
            let Some(position) = parse_position(&name, &file) else {
                continue;
            };
            let path = article_dir.join(&file);
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if let Some(unit) = parse_unit(&file, position, &text)? {
                units.push(unit);
            }
        }
        units.sort_by_key(|u| u.position);
        articles.push(Article {
            author,
            author_number,
            topic,
            units,
        });
    }
    if articles.is_empty() {
        return Err(format!(
            "{}: no KNB corpus articles here; expected the `corpus1` directory \
             of KNBC_v1.0_090925_utf8 (see scripts/fetch-data.sh)",
            dir.display()
        ));
    }
    Ok(articles)
}

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Serialises items in AJIMEE-Bench's layout (an array of objects with
/// `index`, `context_text`, `input` in katakana and `expected_output`), one
/// item per line, plus `category` and `cluster` for tsubame's own report.
pub fn to_json(items: &[Derived]) -> String {
    let mut out = String::from("[\n");
    for (n, item) in items.iter().enumerate() {
        let field = |out: &mut String, name: &str, value: &str, last: bool| {
            push_json_string(out, name);
            out.push_str(": ");
            push_json_string(out, value);
            if !last {
                out.push_str(", ");
            }
        };
        out.push('{');
        field(&mut out, "index", &item.index, false);
        field(&mut out, "context_text", &item.context, false);
        field(&mut out, "input", &to_katakana(&item.reading), false);
        out.push_str("\"expected_output\": [");
        for (k, expected) in item.expected.iter().enumerate() {
            if k > 0 {
                out.push_str(", ");
            }
            push_json_string(&mut out, expected);
        }
        out.push_str("], ");
        field(&mut out, "category", &item.topic, false);
        field(&mut out, "cluster", &item.author, true);
        out.push('}');
        out.push_str(if n + 1 < items.len() { ",\n" } else { "\n" });
    }
    out.push_str("]\n");
    out
}

fn authors(items: &[Derived]) -> usize {
    let mut names: Vec<&str> = items.iter().map(|i| i.author.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    names.len()
}

/// Reads the corpus in `corpus_dir`, writes the dev and held-out sets into
/// `output_dir` and prints what was done.
///
/// Fails if the result is not the set this version of tsubame expects, unless
/// `allow_mismatch` is set: a different corpus release or a changed rule would
/// otherwise silently produce numbers that cannot be compared with anyone
/// else's.
pub fn run(corpus_dir: &str, output_dir: &str, allow_mismatch: bool) -> Result<(), String> {
    let articles = read_corpus(Path::new(corpus_dir))?;
    let derivation = derive(&articles);
    let output_dir = Path::new(output_dir);

    println!(
        "KNB corpus: {} articles, {} annotated sentences and remarks",
        derivation.articles, derivation.units
    );
    let kept = derivation.dev.len() + derivation.heldout.len();
    let dropped: usize = derivation.dropped.values().sum();
    println!("kept {kept}, left out {dropped}:");
    for (reason, count) in &derivation.dropped {
        println!("  {count:>5}  {}", reason.describe());
    }
    let files = [
        (DEV_FILE, &derivation.dev, DEV_CHECKSUM),
        (HELDOUT_FILE, &derivation.heldout, HELDOUT_CHECKSUM),
    ]
    .map(|(file, items, expected)| {
        let json = to_json(items);
        let checksum = fnv1a64(json.as_bytes());
        (file, items, json, checksum, expected)
    });
    // Nothing is written under the reference set's file names unless it is
    // the reference set or the caller asked for it.
    let matches = files
        .iter()
        .all(|(_, _, _, checksum, expected)| checksum == expected);
    if !matches && !allow_mismatch {
        return Err(format!(
            "the derived files would not be the reference set {VERSION} \
             (checksums {:016x} and {:016x}, expected {DEV_CHECKSUM:016x} and \
             {HELDOUT_CHECKSUM:016x}), so nothing was written; is this \
             KNBC_v1.0_090925_utf8? Pass --allow-mismatch to write them anyway",
            files[0].3, files[1].3
        ));
    }
    std::fs::create_dir_all(output_dir).map_err(|e| format!("{}: {e}", output_dir.display()))?;
    for (file, items, json, checksum, _) in &files {
        let path = output_dir.join(file);
        std::fs::write(&path, json).map_err(|e| format!("{}: {e}", path.display()))?;
        println!(
            "wrote {}: {} items by {} authors, checksum {checksum:016x}",
            path.display(),
            items.len(),
            authors(items)
        );
    }
    if matches {
        println!("this is the reference set {VERSION}");
    } else {
        println!("warning: this is NOT the reference set {VERSION}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The sentences below were written for these tests in the corpus's file
    // format; none is taken from the corpus.

    fn word(surface: &str, reading: &str) -> String {
        format!("{surface} {reading} {surface} 名詞 6 普通名詞 1 * 0 * 0 NIL\n")
    }

    fn file(id: &str, extra_header: &str, words: &[(&str, &str)]) -> String {
        let mut text =
            format!("# S-ID:{id}{extra_header} KNP:2008/02/25 SCORE:-1.0\n* -1D <文頭>\n");
        for (n, (surface, reading)) in words.iter().enumerate() {
            if n > 0 && n % 2 == 0 {
                text.push_str("+ -1D <体言>\n");
            }
            text.push_str(&word(surface, reading));
        }
        text.push_str("EOS\n");
        text
    }

    fn unit(id: &str, position: (u32, u32, u32), header: &str, words: &[(&str, &str)]) -> Unit {
        parse_unit(id, position, &file(id, header, words))
            .unwrap()
            .unwrap()
    }

    fn article(author: u32, units: Vec<Unit>) -> Article {
        Article {
            author: format!("KN{author:03}"),
            author_number: author,
            topic: "Gourmet".to_string(),
            units,
        }
    }

    #[test]
    fn parses_names() {
        assert_eq!(
            parse_article_name("KN012_Kyoto_03"),
            Some(("KN012".to_string(), 12, "Kyoto".to_string()))
        );
        assert_eq!(parse_article_name("fileinfos"), None);
        assert_eq!(parse_article_name("KNxx_Kyoto_1"), None);
        assert_eq!(
            parse_position("KN012_Kyoto_03", "KN012_Kyoto_03-1-12-02"),
            Some((1, 12, 2))
        );
        assert_eq!(parse_position("KN012_Kyoto_03", "fileinfos"), None);
        assert_eq!(parse_position("KN012_Kyoto_03", "2"), None);
        assert_eq!(parse_position("KN012_Kyoto_03", "KN012_Kyoto_03-1-2"), None);
    }

    #[test]
    fn parses_a_sentence_file() {
        let text = file(
            "KN001_Gourmet_1-1-2-02",
            " 括弧タイプ:その他 括弧位置:3 括弧始:（ 括弧終:）",
            &[("駅前", "えきまえ"), ("の", "の"), ("店", "みせ")],
        );
        let unit = parse_unit("KN001_Gourmet_1-1-2-02", (1, 2, 2), &text)
            .unwrap()
            .unwrap();
        assert_eq!(unit.text(), "駅前の店");
        assert_eq!(unit.morphemes[0].reading, "えきまえ");
        assert_eq!(
            unit.bracket,
            Some(Bracket {
                at: 3,
                open: "（".to_string(),
                close: "）".to_string()
            })
        );
        // A file with no words, as a failed analysis leaves behind.
        assert_eq!(
            parse_unit("2", (0, 0, 0), "# S-ID:2 ERROR:Cannot make mrph\nEOS\n"),
            Ok(None)
        );
        assert!(parse_unit("x", (0, 0, 0), "# S-ID:x\n駅前\nEOS\n").is_err());
    }

    #[test]
    fn tells_markers_from_words() {
        assert!(is_marker("* -1D <文頭>"));
        assert!(is_marker("+ 12D <体言>"));
        assert!(is_marker("* 3P"));
        assert!(!is_marker("* * * 特殊 1 記号 5 * 0 * 0 NIL"));
        assert!(!is_marker("+ + + 特殊 1 記号 5 * 0 * 0 NIL"));
        assert!(!is_marker("山 やま 山 名詞 6 普通名詞 1 * 0 * 0 NIL"));

        let id = "KN002_Gourmet_1-1-1-01";
        let text = format!(
            "# S-ID:{id}\n* -1D\n{}* * * 特殊 1 記号 5 * 0 * 0 NIL\n{}EOS\n",
            word("山", "やま"),
            word("川", "かわ")
        );
        let unit = parse_unit(id, (1, 1, 1), &text).unwrap().unwrap();
        assert_eq!(unit.text(), "山*川");

        // A word without a reading is a broken file, not a silent word.
        let text = format!("# S-ID:{id}\n* -1D\n山  山 名詞 6 普通名詞 1 * 0 * 0 NIL\nEOS\n");
        assert!(parse_unit(id, (1, 1, 1), &text).is_err());
    }

    #[test]
    fn counts_each_bracket_as_one_character() {
        // Nothing put back yet: the position is the offset.
        assert_eq!(written_position(4, &[]), 4);
        let round = Restored {
            at: 2,
            chars: 3,
            open: 1,
            close: 1,
        };
        let dashes = Restored {
            at: 2,
            chars: 3,
            open: 2,
            close: 2,
        };
        // Before an earlier remark, inside it and after it.
        assert_eq!(written_position(1, &[round]), 1);
        assert_eq!(written_position(9, &[round]), 9);
        assert_eq!(written_position(2, &[dashes]), 2);
        assert_eq!(written_position(4, &[dashes]), 5);
        assert_eq!(written_position(9, &[dashes]), 11);
    }

    #[test]
    fn puts_remarks_in_wide_brackets_back_in_place() {
        let dashes = " 括弧タイプ:その他 括弧位置:";
        let items = derive(&[article(
            2,
            vec![
                unit(
                    "KN002_Gourmet_1-1-1-01",
                    (1, 1, 1),
                    "",
                    &[("山", "やま"), ("、", "、"), ("川", "かわ"), ("。", "。")],
                ),
                unit(
                    "KN002_Gourmet_1-1-1-02",
                    (1, 1, 2),
                    &format!("{dashes}1 括弧始:—— 括弧終:——"),
                    &[("高い", "たかい")],
                ),
                // `山——高い——、川` counts as 7 characters in the corpus.
                unit(
                    "KN002_Gourmet_1-1-1-03",
                    (1, 1, 3),
                    &format!("{dashes}7 括弧始:—— 括弧終:——"),
                    &[("深い", "ふかい")],
                ),
                unit("KN002_Gourmet_1-1-2-01", (1, 2, 1), "", &[("海", "うみ")]),
            ],
        )])
        .dev;
        assert_eq!(items[2].context, "山——高い——、川——");
        assert_eq!(items[3].context, "山——高い——、川——深い——。");
    }

    #[test]
    fn reads_words_as_typed() {
        let typed = |surface: &str, reading: &str| {
            typed_reading(&Morpheme {
                surface: surface.to_string(),
                reading: reading.to_string(),
            })
        };
        assert_eq!(typed("駅前", "えきまえ"), Ok("えきまえ".to_string()));
        // Katakana in a reading is the same key presses as hiragana.
        assert_eq!(typed("ラーメン", "ラーメン"), Ok("らーめん".to_string()));
        // Digits, letters and symbols are typed as written.
        assert_eq!(typed("１５００", "せんごひゃく"), Ok("1500".to_string()));
        assert_eq!(typed("Ｗｅｂ", "うぇぶ"), Ok("Web".to_string()));
        assert_eq!(typed("％", "ぱーせんと"), Ok("％".to_string()));
        assert_eq!(typed("！？", "！？"), Ok("！？".to_string()));
        // Symbols inside a word are fine when the reading keeps them.
        assert_eq!(typed("ね〜", "ね〜"), Ok("ね〜".to_string()));
        assert_eq!(typed("第２", "だい２"), Ok("だい2".to_string()));
        // The reading spells out a digit or letter: the typed form is unknown.
        assert_eq!(typed("２万", "にまん"), Err(Dropped::TypedFormUnknown));
        assert_eq!(
            typed("Ｔシャツ", "てぃーしゃつ"),
            Err(Dropped::TypedFormUnknown)
        );
        // The reading was never filled in, or has stray characters.
        assert_eq!(typed("笑", "笑"), Err(Dropped::ReadingNotKana));
        assert_eq!(typed("山", "やま　"), Err(Dropped::ReadingNotKana));
        assert_eq!(typed("初", "?"), Err(Dropped::ReadingNotKana));
        // Readings corrected to what is typed.
        assert_eq!(typed("餃子", "ぎょーざ"), Ok("ぎょうざ".to_string()));
        assert_eq!(typed("中", "ぢゅう"), Ok("じゅう".to_string()));
        assert_eq!(typed("中", "なか"), Ok("なか".to_string()));
    }

    #[test]
    fn leaves_out_native_counters_after_digits() {
        let derive_one = |words: &[(&str, &str)]| {
            let unit = unit("KN002_Gourmet_1-1-1-01", (1, 1, 1), "", words);
            derive_unit(&unit, "", &article(2, Vec::new())).map(|item| item.reading)
        };
        assert_eq!(
            derive_one(&[("２４", "にじゅうよっ"), ("日", "か")]),
            Err(Dropped::TypedFormUnknown)
        );
        assert_eq!(
            derive_one(&[("２", "ふた"), ("人", "り")]),
            Err(Dropped::TypedFormUnknown)
        );
        // Regular counters keep their reading, sound changes included.
        assert_eq!(
            derive_one(&[("１５", "じゅうご"), ("日", "にち")]),
            Ok("15にち".to_string())
        );
        assert_eq!(
            derive_one(&[("１０", "じゅっ"), ("分", "ぷん")]),
            Ok("10ぷん".to_string())
        );
        assert_eq!(
            derive_one(&[("３", "さん"), ("人", "にん")]),
            Ok("3にん".to_string())
        );
        // Not after digits: an ordinary word.
        assert_eq!(
            derive_one(&[("二", "ふた"), ("人", "り")]),
            Ok("ふたり".to_string())
        );
    }

    #[test]
    fn derives_items_with_context_and_split() {
        let even = article(
            2,
            vec![
                unit(
                    "KN002_Gourmet_1-1-1-01",
                    (1, 1, 1),
                    "",
                    &[
                        ("駅前", "えきまえ"),
                        ("の", "の"),
                        ("店", "みせ"),
                        ("。", "。"),
                    ],
                ),
                unit(
                    "KN002_Gourmet_1-1-2-01",
                    (1, 2, 1),
                    "",
                    &[
                        ("ラーメン", "らーめん"),
                        ("が", "が"),
                        ("８００", "はっぴゃく"),
                        ("円", "えん"),
                        ("。", "。"),
                    ],
                ),
                // A remark cut out of the sentence above, after `ラーメン`.
                unit(
                    "KN002_Gourmet_1-1-2-02",
                    (1, 2, 2),
                    " 括弧タイプ:その他 括弧位置:4 括弧始:（ 括弧終:）",
                    &[("大盛り", "おおもり")],
                ),
                unit(
                    "KN002_Gourmet_1-1-3-01",
                    (1, 3, 1),
                    "",
                    &[("うまい", "うまい"), ("笑", "笑")],
                ),
                unit(
                    "KN002_Gourmet_1-1-4-01",
                    (1, 4, 1),
                    "",
                    &[(
                        "ｈｔｔｐ：／／ｅｘａｍｐｌｅ．ｊｐ／",
                        "ｈｔｔｐ：／／ｅｘａｍｐｌｅ．ｊｐ／",
                    )],
                ),
                unit(
                    "KN002_Gourmet_1-1-5-01",
                    (1, 5, 1),
                    "",
                    &[("２万", "にまん"), ("円", "えん")],
                ),
                unit(
                    "KN002_Gourmet_1-1-6-01",
                    (1, 6, 1),
                    "",
                    &[("また", "また"), ("行く", "いく")],
                ),
            ],
        );
        let odd = article(
            7,
            vec![unit(
                "KN007_Gourmet_1-1-1-01",
                (1, 1, 1),
                "",
                &[("今日", "きょう"), ("は", "は"), ("雨", "あめ")],
            )],
        );
        let derivation = derive(&[even, odd]);
        assert_eq!(derivation.articles, 2);
        assert_eq!(derivation.units, 8);

        let dev = &derivation.dev;
        assert_eq!(dev.len(), 4);
        assert_eq!(dev[0].index, "KN002_Gourmet_1-1-1-01");
        assert_eq!(dev[0].reading, "えきまえのみせ。");
        assert_eq!(dev[0].expected, ["駅前の店。"]);
        assert_eq!(dev[0].context, "");
        assert_eq!(
            (dev[0].topic.as_str(), dev[0].author.as_str()),
            ("Gourmet", "KN002")
        );

        // Digits are typed as digits; both widths are accepted.
        assert_eq!(dev[1].reading, "らーめんが800えん。");
        assert_eq!(
            dev[1].expected,
            ["ラーメンが８００円。", "ラーメンが800円。"]
        );
        assert_eq!(dev[1].context, "駅前の店。");

        // The remark's context ends with the bracket it was written in.
        assert_eq!(dev[2].reading, "おおもり");
        assert_eq!(dev[2].context, "駅前の店。ラーメン（");

        // Later context has the remark back in place, and includes the
        // sentences that were left out as items.
        assert_eq!(dev[3].reading, "またいく");
        assert_eq!(
            dev[3].context,
            "駅前の店。ラーメン（大盛り）が８００円。うまい笑ｈｔｔｐ：／／ｅｘａｍｐｌｅ．ｊｐ／２万円"
        );

        assert_eq!(derivation.dropped[&Dropped::ReadingNotKana], 1);
        assert_eq!(derivation.dropped[&Dropped::NothingToConvert], 1);
        assert_eq!(derivation.dropped[&Dropped::TypedFormUnknown], 1);

        // Odd author numbers are held out.
        assert_eq!(derivation.heldout.len(), 1);
        assert_eq!(derivation.heldout[0].author, "KN007");
    }

    #[test]
    fn context_is_capped() {
        let long = "あ".repeat(CONTEXT_CHARS + 20);
        let units = vec![
            unit("KN002_Gourmet_1-1-1-01", (1, 1, 1), "", &[(&long, &long)]),
            unit("KN002_Gourmet_1-1-2-01", (1, 2, 1), "", &[("店", "みせ")]),
        ];
        let derivation = derive(&[article(2, units)]);
        assert_eq!(derivation.dev[1].context.chars().count(), CONTEXT_CHARS);
    }

    #[test]
    fn writes_ajimee_compatible_json() {
        let items = vec![Derived {
            index: "KN002_Gourmet_1-1-2-01".to_string(),
            context: "彼は\"店\"\\と\n言った".to_string(),
            reading: "らーめんが800えん。".to_string(),
            expected: vec![
                "ラーメンが８００円。".to_string(),
                "ラーメンが800円。".to_string(),
            ],
            topic: "Gourmet".to_string(),
            author: "KN002".to_string(),
        }];
        let json = to_json(&items);
        assert_eq!(
            json,
            "[\n{\"index\": \"KN002_Gourmet_1-1-2-01\", \
             \"context_text\": \"彼は\\\"店\\\"\\\\と\\n言った\", \
             \"input\": \"ラーメンガ800エン。\", \
             \"expected_output\": [\"ラーメンが８００円。\", \"ラーメンが800円。\"], \
             \"category\": \"Gourmet\", \"cluster\": \"KN002\"}\n]\n"
        );
        // The benchmark's own loader reads it back.
        let loaded = crate::bench::parse_items(&json).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].reading, "らーめんが800えん。");
        assert_eq!(loaded[0].context, "彼は\"店\"\\と\n言った");
        assert_eq!(loaded[0].expected, items[0].expected);
        assert_eq!(loaded[0].category, "Gourmet");
        assert_eq!(loaded[0].cluster, "KN002");
        assert_eq!(to_json(&[]), "[\n]\n");
    }

    #[test]
    fn reads_a_corpus_directory() {
        let root = std::env::temp_dir().join(format!("tsubame-knbc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let article = root.join("KN004_Kyoto_1");
        std::fs::create_dir_all(&article).unwrap();
        // Written out of order: the reader sorts numerically, so 2 < 10.
        for (name, words) in [
            ("KN004_Kyoto_1-1-10-01", &[("寺", "てら")][..]),
            ("KN004_Kyoto_1-1-2-01", &[("朝", "あさ")][..]),
        ] {
            std::fs::write(article.join(name), file(name, "", words)).unwrap();
        }
        std::fs::write(article.join("fileinfos"), "# S-ID:KN004_Kyoto_1-1-2-01\n").unwrap();
        std::fs::write(root.join("README.txt"), "not an article").unwrap();

        let articles = read_corpus(&root).unwrap();
        assert_eq!(articles.len(), 1);
        assert_eq!(articles[0].author_number, 4);
        assert_eq!(articles[0].topic, "Kyoto");
        let ids: Vec<&str> = articles[0].units.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids, ["KN004_Kyoto_1-1-2-01", "KN004_Kyoto_1-1-10-01"]);

        // A synthetic corpus is not the reference set.
        let out = root.join("out");
        let run_in = |allow| run(&root.to_string_lossy(), &out.to_string_lossy(), allow);
        assert!(run_in(false).unwrap_err().contains(VERSION));
        run_in(true).unwrap();
        let dev = std::fs::read_to_string(out.join(DEV_FILE)).unwrap();
        assert!(dev.contains("\"input\": \"アサ\""), "{dev}");
        assert_eq!(
            std::fs::read_to_string(out.join(HELDOUT_FILE)).unwrap(),
            "[\n]\n"
        );

        assert!(read_corpus(&root.join("out")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
