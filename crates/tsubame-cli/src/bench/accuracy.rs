//! Conversion accuracy on an evaluation set in AJIMEE-Bench's layout.
//!
//! Follows the benchmark's own definitions: an item counts as correct when the
//! best candidate is exactly one of the accepted outputs, and the character
//! error rate of an item is the smallest edit distance to any accepted output
//! divided by that output's length.
//!
//! On top of the totals the report gives a 95% confidence interval for every
//! proportion, breaks the items down by context, length, category and content,
//! and sorts the failures into rough kinds by asking the converter whether it
//! could have produced the expected text at all (see [`ErrorKind`]).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use super::Item;
use super::stats::{cluster_bootstrap, sign_test, wilson};
use tsubame_core::{Candidate, Dictionary, Request, Segment, Session, UserData};

/// Upper bounds (inclusive, in characters of the reading) of the length
/// buckets; the same ones the latency report uses.
const BUCKETS: [(usize, &str); 5] = [
    (10, "1-10"),
    (20, "11-20"),
    (30, "21-30"),
    (60, "31-60"),
    (usize::MAX, "61+"),
];

fn bucket_of(length: usize) -> usize {
    BUCKETS
        .iter()
        .position(|&(max, _)| length <= max)
        .unwrap_or(BUCKETS.len() - 1)
}

/// Levenshtein distance between two strings, in characters.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, &ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let substitute = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// Smallest character error rate of `output` against any reference.
pub fn min_cer(references: &[String], output: &str) -> f64 {
    references
        .iter()
        .filter(|r| !r.is_empty())
        .map(|r| edit_distance(r, output) as f64 / r.chars().count() as f64)
        .fold(f64::INFINITY, f64::min)
}

/// A rough reason for a wrong best candidate.
///
/// Found mechanically, by searching the lattice again under the constraint
/// that the result be the expected text and comparing that path with the best
/// one. It says what the dictionary lane would have needed, not what a person
/// would call the mistake; `docs/evaluation.md` discusses how far to trust it.
/// An item with several differences is filed under the first kind that
/// applies, in the order below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ErrorKind {
    /// No path through the lattice spells an accepted output.
    Unreachable,
    /// Reachable only by spelling a stretch character by character, because
    /// no dictionary word covers it.
    MissingWord,
    /// The dictionary has the words, but the best path cuts the reading at
    /// different places.
    Segmentation,
    /// Same stretch of reading, different kanji.
    Homophone,
    /// The expected text has kanji where the output has kana.
    KanjiExpected,
    /// The expected text has kana where the output has kanji.
    KanaExpected,
    /// The same number written in digits on one side and kanji on the other.
    Numeral,
    /// Hiragana against katakana.
    KanaScript,
    /// Same kanji, different kana around them (mostly okurigana).
    Okurigana,
    /// None of the above (for example symbol variants).
    Other,
}

impl ErrorKind {
    pub const ALL: [ErrorKind; 10] = [
        ErrorKind::Unreachable,
        ErrorKind::MissingWord,
        ErrorKind::Segmentation,
        ErrorKind::Homophone,
        ErrorKind::KanjiExpected,
        ErrorKind::KanaExpected,
        ErrorKind::Numeral,
        ErrorKind::KanaScript,
        ErrorKind::Okurigana,
        ErrorKind::Other,
    ];

    /// The name used in the per-item dump.
    pub fn name(self) -> &'static str {
        match self {
            ErrorKind::Unreachable => "unreachable",
            ErrorKind::MissingWord => "missing-word",
            ErrorKind::Segmentation => "segmentation",
            ErrorKind::Homophone => "homophone",
            ErrorKind::KanjiExpected => "kanji-expected",
            ErrorKind::KanaExpected => "kana-expected",
            ErrorKind::Numeral => "numeral",
            ErrorKind::KanaScript => "kana-script",
            ErrorKind::Okurigana => "okurigana",
            ErrorKind::Other => "other",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            ErrorKind::Unreachable => "cannot be produced at all",
            ErrorKind::MissingWord => "needs a word not in the dictionary",
            ErrorKind::Segmentation => "different segmentation",
            ErrorKind::Homophone => "different kanji, same reading",
            ErrorKind::KanjiExpected => "kana where kanji was expected",
            ErrorKind::KanaExpected => "kanji where kana was expected",
            ErrorKind::Numeral => "digits or kanji for a number",
            ErrorKind::KanaScript => "hiragana or katakana",
            ErrorKind::Okurigana => "same kanji, different kana",
            ErrorKind::Other => "other",
        }
    }
}

/// What happened to one item.
#[derive(Debug, Clone)]
pub struct Outcome {
    /// 1 if the best candidate is accepted, otherwise the 1-based position of
    /// the first accepted candidate among those requested, if any.
    pub rank: Option<usize>,
    pub output: String,
    /// The candidates as a frontend would list them, `output` first.
    pub ranked: Vec<String>,
    pub cer: f64,
    /// For failures, when classification was requested.
    pub kind: Option<ErrorKind>,
    /// What the kind was decided on: the differing stretch, the missing word.
    pub detail: String,
    /// Whether the best candidate is accepted or differs from an accepted
    /// output only in spelling ([`super::spelling`]); `None` until
    /// [`Report::judge_spelling`] has been run.
    pub spelling: Option<bool>,
}

impl Outcome {
    pub fn correct(&self) -> bool {
        self.rank == Some(1)
    }
}

/// How to run the evaluation.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Candidates to request; the report includes top-`n_best` accuracy.
    pub n_best: usize,
    /// Pass each item's left context to the converter.
    pub use_context: bool,
    /// Sort failures into [`ErrorKind`]s (a few extra searches per failure).
    pub classify: bool,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub n_best: usize,
    pub outcomes: Vec<Outcome>,
}

pub(crate) fn is_kanji(c: char) -> bool {
    matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' | '\u{f900}'..='\u{faff}' | '々' | '〆' | '〇')
}

fn is_hiragana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | '\u{309d}' | '\u{309e}')
}

pub(crate) fn is_katakana(c: char) -> bool {
    matches!(c, '\u{30a1}'..='\u{30fa}' | '\u{30fd}' | '\u{30fe}')
}

pub(crate) fn surface(segments: &[Segment]) -> String {
    segments.iter().map(|s| s.surface.as_str()).collect()
}

/// Splits two segmentations of the same reading at the boundaries they share.
pub(crate) fn chunks<'a>(
    a: &'a [Segment],
    b: &'a [Segment],
) -> Vec<(&'a [Segment], &'a [Segment])> {
    let len = |s: &Segment| s.reading.chars().count();
    let (mut i, mut j, mut i0, mut j0) = (0, 0, 0, 0);
    let (mut end_a, mut end_b) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() || j < b.len() {
        if i < a.len() && (end_a <= end_b || j == b.len()) {
            end_a += len(&a[i]);
            i += 1;
        } else {
            end_b += len(&b[j]);
            j += 1;
        }
        if end_a == end_b {
            out.push((&a[i0..i], &b[j0..j]));
            (i0, j0) = (i, j);
        }
    }
    if i0 < a.len() || j0 < b.len() {
        out.push((&a[i0..], &b[j0..]));
    }
    out
}

/// The stretches where two strings differ, as (part of `a`, part of `b`)
/// pairs, from a longest-common-subsequence alignment of their characters.
pub(crate) fn differences(a: &str, b: &str) -> Vec<(String, String)> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    // lcs[i][j]: length of the longest common subsequence of a[i..], b[j..].
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let (mut only_a, mut only_b) = (String::new(), String::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            if !(only_a.is_empty() && only_b.is_empty()) {
                out.push((std::mem::take(&mut only_a), std::mem::take(&mut only_b)));
            }
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && lcs[i + 1][j] >= lcs[i][j + 1]) {
            only_a.push(a[i]);
            i += 1;
        } else {
            only_b.push(b[j]);
            j += 1;
        }
    }
    if !(only_a.is_empty() && only_b.is_empty()) {
        out.push((only_a, only_b));
    }
    out
}

/// Whether `output` differs from `expected` only in how words are written:
/// every stretch where the two differ has kanji on one side and kana alone
/// on the other (`時`/`とき`, `下さい`/`ください`). Found from the two texts
/// alone, without the lattice, so that it applies to results that came from
/// elsewhere (the engine host); like the kinds of [`classify`] it is
/// mechanical.
pub fn spelling_only(output: &str, expected: &str) -> bool {
    let chunks = differences(output, expected);
    !chunks.is_empty()
        && chunks.iter().all(|(out, exp)| {
            matches!(
                difference_kind(out, exp),
                ErrorKind::KanaExpected | ErrorKind::KanjiExpected
            )
        })
}

/// The kind of one difference between the output and the expected text.
fn difference_kind(output: &str, expected: &str) -> ErrorKind {
    let digit = |c: char| matches!(c, '0'..='9' | '０'..='９');
    let kanji_numeral = |c: char| "〇一二三四五六七八九十百千万億".contains(c);
    // Digits stand for a word just as kanji do.
    let written = |s: &str| s.chars().any(|c| is_kanji(c) || digit(c));
    let kana = |s: &str| {
        s.chars()
            .all(|c| is_hiragana(c) || is_katakana(c) || c == 'ー')
    };
    match (written(output), written(expected)) {
        (true, true) => {
            let number = |s: &str| s.chars().all(|c| digit(c) || kanji_numeral(c));
            let digits = |s: &str| s.chars().any(digit);
            if number(output) && number(expected) && (digits(output) || digits(expected)) {
                ErrorKind::Numeral
            } else {
                ErrorKind::Homophone
            }
        }
        (true, false) if kana(expected) => ErrorKind::KanaExpected,
        (false, true) if kana(output) => ErrorKind::KanjiExpected,
        (false, false) if kana(output) && kana(expected) => {
            let folded = |s: &str| tsubame_core::kana::to_hiragana(s);
            if folded(output) == folded(expected) {
                ErrorKind::KanaScript
            } else {
                ErrorKind::Okurigana
            }
        }
        _ => ErrorKind::Other,
    }
}

/// The kind of one stretch of the reading where the output and the expected
/// path differ: the most serious of its differences.
fn chunk_kind(output: &[Segment], expected: &[Segment]) -> ErrorKind {
    if output.len() > 1 && expected.len() > 1 {
        // Neither side's boundaries are a refinement of the other's.
        return ErrorKind::Segmentation;
    }
    let (output, expected) = (surface(output), surface(expected));
    // Checked on the whole stretch: character by character, a kana that the
    // two spellings happen to share can be aligned with the wrong one.
    if tsubame_core::kana::to_hiragana(&output) == tsubame_core::kana::to_hiragana(&expected) {
        return ErrorKind::KanaScript;
    }
    differences(&output, &expected)
        .iter()
        .map(|(out, exp)| difference_kind(out, exp))
        .min()
        .unwrap_or(ErrorKind::Other)
}

/// Classifies a failure. The session must hold the item's reading.
pub fn classify(session: &mut Session, item: &Item, best: &Candidate) -> (ErrorKind, String) {
    // The accepted output closest to what was produced, among those the
    // lattice can spell. (The search is for texts that start with the
    // expected one, so the cheapest hit can be a longer text.)
    let reachable = item
        .expected
        .iter()
        .filter_map(|expected| {
            session
                .candidates_with_prefix(expected, 4)
                .into_iter()
                .find(|c| &c.text == expected)
        })
        .min_by_key(|path| edit_distance(&path.text, &best.text));
    let Some(path) = reachable else {
        // Report how far the accepted output that gets furthest can be
        // followed.
        let mut furthest = (0, String::new());
        for expected in &item.expected {
            let ends: Vec<usize> = expected
                .char_indices()
                .map(|(at, c)| at + c.len_utf8())
                .collect();
            // `lo` characters can be produced, `hi` cannot.
            let (mut lo, mut hi) = (0, ends.len());
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if session
                    .candidates_with_prefix(&expected[..ends[mid - 1]], 1)
                    .is_empty()
                {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            if furthest.1.is_empty() || lo > furthest.0 {
                let done: String = expected
                    .chars()
                    .skip(lo.saturating_sub(6))
                    .take(lo.min(6))
                    .collect();
                let rest: String = expected.chars().skip(lo).take(8).collect();
                furthest = (lo, format!("after `{done}` cannot write `{rest}`"));
            }
        }
        return (ErrorKind::Unreachable, furthest.1);
    };

    // A stretch spelled out in kana fallbacks means the word is missing.
    // (Digits and symbols are never in the dictionary and do not count.)
    let fallback = |segment: &Segment| {
        !segment.known
            && segment
                .surface
                .chars()
                .any(|c| is_hiragana(c) || is_katakana(c))
    };
    if let Some(first) = path.segments.iter().position(fallback) {
        let run = path.segments[first..]
            .iter()
            .take_while(|s| fallback(s))
            .count();
        let before = first
            .checked_sub(1)
            .map_or("", |n| path.segments[n].surface.as_str());
        let after = path
            .segments
            .get(first + run)
            .map_or("", |s| s.surface.as_str());
        let spelled = surface(&path.segments[first..first + run]);
        return (
            ErrorKind::MissingWord,
            format!("{before}[{spelled}]{after}"),
        );
    }

    let mut found: Option<(ErrorKind, String)> = None;
    for (output, expected) in chunks(&best.segments, &path.segments) {
        let (out, exp) = (surface(output), surface(expected));
        if out == exp {
            continue;
        }
        let kind = chunk_kind(output, expected);
        if found.as_ref().is_none_or(|(k, _)| kind < *k) {
            let join = |segments: &[Segment]| {
                segments
                    .iter()
                    .map(|s| s.surface.as_str())
                    .collect::<Vec<_>>()
                    .join("|")
            };
            found = Some((kind, format!("{} -> {}", join(output), join(expected))));
        }
    }
    // Same text by a different route cannot be a failure, but be safe.
    found.unwrap_or((ErrorKind::Other, String::new()))
}

/// Runs every item through a fresh conversion, with the user's data `user`
/// if there is one (a user dictionary; nothing is committed, so nothing is
/// learned).
pub fn evaluate(
    dict: &Arc<Dictionary>,
    user: Option<&Arc<UserData>>,
    items: &[Item],
    options: Options,
) -> Report {
    let mut session = match user {
        Some(user) => Session::with_user_data(Arc::clone(user)),
        None => Session::new(Arc::clone(dict)),
    };
    let n_best = options.n_best.max(1);
    let mut outcomes = Vec::with_capacity(items.len());
    for item in items {
        session.clear();
        let context = if options.use_context {
            item.context.as_str()
        } else {
            ""
        };
        let request = Request::new(&item.reading)
            .left_context(context)
            .n_best(n_best);
        let candidates = session.convert(&request);
        let output = candidates.first().map_or("", |c| c.text.as_str());
        let rank = candidates
            .iter()
            .position(|c| item.expected.contains(&c.text))
            .map(|at| at + 1);
        let (kind, detail) = match candidates.first() {
            Some(best) if options.classify && rank != Some(1) => {
                let (kind, detail) = classify(&mut session, item, best);
                (Some(kind), detail)
            }
            None if options.classify => (Some(ErrorKind::Other), "no candidate".to_string()),
            _ => (None, String::new()),
        };
        outcomes.push(Outcome {
            rank,
            output: output.to_string(),
            ranked: candidates.iter().map(|c| c.text.clone()).collect(),
            cer: min_cer(&item.expected, output),
            kind,
            detail,
            spelling: None,
        });
    }
    Report { n_best, outcomes }
}

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}

/// `31.2%  (680/2176)  95% CI 29.3-33.2`
fn proportion(part: usize, whole: usize) -> String {
    if whole == 0 {
        return "   -    (0/0)".to_string();
    }
    let (lo, hi) = wilson(part, whole);
    format!(
        "{:>5.1}%  {:<12} 95% CI {:.1}-{:.1}",
        percent(part, whole),
        format!("({part}/{whole})"),
        100.0 * lo,
        100.0 * hi
    )
}

/// What the expected text of an item contains, for the content breakdown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Content {
    digits: bool,
    latin: bool,
    katakana: bool,
    kanji: bool,
    /// Anything that is not kana, kanji, a digit, a Latin letter or `、。`.
    symbols: bool,
}

fn content_of(text: &str) -> Content {
    let mut content = Content::default();
    for c in text.chars() {
        match c {
            '0'..='9' | '０'..='９' => content.digits = true,
            'a'..='z' | 'A'..='Z' | 'ａ'..='ｚ' | 'Ａ'..='Ｚ' => content.latin = true,
            '、' | '。' | 'ー' => {}
            c if is_katakana(c) => content.katakana = true,
            c if is_kanji(c) => content.kanji = true,
            c if is_hiragana(c) => {}
            _ => content.symbols = true,
        }
    }
    content
}

impl Report {
    pub fn items(&self) -> usize {
        self.outcomes.len()
    }

    pub fn top1(&self) -> usize {
        self.outcomes.iter().filter(|o| o.correct()).count()
    }

    pub fn top1_percent(&self) -> f64 {
        percent(self.top1(), self.items())
    }

    /// Decides for every item whether its best candidate is right up to
    /// spelling. `session` is used for the lattice of each reading (and
    /// left holding the last one): a plain one on the dictionary the
    /// results were made with, or with the same user dictionary.
    pub fn judge_spelling(&mut self, session: &mut Session, items: &[Item]) {
        for (item, outcome) in items.iter().zip(&mut self.outcomes) {
            outcome.spelling = Some(
                outcome.correct()
                    || super::spelling::right_up_to_spelling(session, item, &outcome.output),
            );
        }
    }

    /// Items right up to spelling, if they were judged.
    pub fn spelling(&self) -> Option<usize> {
        let judged = self.outcomes.iter().all(|o| o.spelling.is_some());
        (judged && !self.outcomes.is_empty()).then(|| {
            self.outcomes
                .iter()
                .filter(|o| o.spelling == Some(true))
                .count()
        })
    }

    pub fn mean_cer_percent(&self) -> f64 {
        if self.outcomes.is_empty() {
            0.0
        } else {
            100.0 * self.outcomes.iter().map(|o| o.cer).sum::<f64>() / self.items() as f64
        }
    }

    /// Correct and total over the items selected by `keep`.
    fn count(&self, items: &[Item], keep: impl Fn(&Item) -> bool) -> (usize, usize) {
        let mut counts = (0, 0);
        for (item, outcome) in items.iter().zip(&self.outcomes) {
            if keep(item) {
                counts.0 += usize::from(outcome.correct());
                counts.1 += 1;
            }
        }
        counts
    }

    /// Per-cluster sums of `value` and item counts, if the items name at
    /// least two clusters.
    fn by_cluster(
        &self,
        items: &[Item],
        value: impl Fn(&Outcome) -> f64,
    ) -> Option<Vec<(f64, f64)>> {
        let mut clusters: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
        for (item, outcome) in items.iter().zip(&self.outcomes) {
            if item.cluster.is_empty() {
                return None;
            }
            let entry = clusters.entry(&item.cluster).or_default();
            entry.0 += value(outcome);
            entry.1 += 1.0;
        }
        (clusters.len() >= 2).then(|| clusters.into_values().collect())
    }

    /// The whole report as text. `items` must be the items the report was
    /// made from, in the same order.
    pub fn render(&self, items: &[Item], breakdown: bool) -> String {
        let mut out = String::new();
        let n = self.items();
        let top1 = self.top1();
        let _ = writeln!(out, "items                 {n}");
        let _ = writeln!(out, "top-1 accuracy        {}", proportion(top1, n));
        let by_cluster = self.by_cluster(items, |o| f64::from(u8::from(o.correct())));
        if let Some((lo, hi)) = by_cluster.as_deref().and_then(cluster_bootstrap) {
            let clusters = by_cluster.as_ref().map_or(0, Vec::len);
            let _ = writeln!(
                out,
                "                      {:21}95% CI {:.1}-{:.1}  (resampling the {clusters} authors/documents)",
                "",
                100.0 * lo,
                100.0 * hi
            );
        }
        if let Some(right) = self.spelling() {
            let _ = writeln!(out, "right up to spelling  {}", proportion(right, n));
            let by_cluster =
                self.by_cluster(items, |o| f64::from(u8::from(o.spelling == Some(true))));
            if let Some((lo, hi)) = by_cluster.as_deref().and_then(cluster_bootstrap) {
                let clusters = by_cluster.as_ref().map_or(0, Vec::len);
                let _ = writeln!(
                    out,
                    "                      {:21}95% CI {:.1}-{:.1}  (resampling the {clusters} authors/documents)",
                    "",
                    100.0 * lo,
                    100.0 * hi
                );
            }
        }
        if self.n_best > 1 {
            let top_n = self.outcomes.iter().filter(|o| o.rank.is_some()).count();
            let _ = writeln!(
                out,
                "{:<22}{}",
                format!("top-{} accuracy", self.n_best),
                proportion(top_n, n)
            );
        }
        // The character error rate is a mean, not a proportion: bootstrap it,
        // over clusters when the data names them and over items otherwise.
        let cer_samples = self
            .by_cluster(items, |o| o.cer)
            .unwrap_or_else(|| self.outcomes.iter().map(|o| (o.cer, 1.0)).collect());
        let cer_interval = match cluster_bootstrap(&cer_samples) {
            Some((lo, hi)) => format!("95% CI {:.2}-{:.2}", 100.0 * lo, 100.0 * hi),
            None => String::new(),
        };
        let _ = writeln!(
            out,
            "mean CER (top-1)      {:>5.2}%  {:<12} {cer_interval}",
            self.mean_cer_percent(),
            ""
        );
        if !breakdown {
            return out;
        }

        let row = |out: &mut String, label: &str, (part, whole): (usize, usize)| {
            if whole > 0 {
                let _ = writeln!(out, "  {label:<20}{}", proportion(part, whole));
            }
        };
        let _ = writeln!(out, "\nby left context");
        row(
            &mut out,
            "with",
            self.count(items, |i| !i.context.is_empty()),
        );
        row(
            &mut out,
            "without",
            self.count(items, |i| i.context.is_empty()),
        );

        let _ = writeln!(out, "by reading length (characters)");
        for (bucket, &(_, label)) in BUCKETS.iter().enumerate() {
            let counts = self.count(items, |i| bucket_of(i.reading.chars().count()) == bucket);
            row(&mut out, label, counts);
        }

        let mut categories: Vec<&str> = items.iter().map(|i| i.category.as_str()).collect();
        categories.sort_unstable();
        categories.dedup();
        if categories.iter().any(|c| !c.is_empty()) {
            let _ = writeln!(out, "by category");
            for category in categories {
                let label = if category.is_empty() {
                    "(none)"
                } else {
                    category
                };
                row(
                    &mut out,
                    label,
                    self.count(items, |i| i.category == category),
                );
            }
        }

        let _ = writeln!(out, "by what the expected text contains");
        let content = |i: &Item| content_of(&i.expected[0]);
        let plain = |c: Content| !(c.digits || c.latin || c.symbols);
        row(
            &mut out,
            "kana and kanji only",
            self.count(items, |i| plain(content(i))),
        );
        row(&mut out, "digits", self.count(items, |i| content(i).digits));
        row(
            &mut out,
            "Latin letters",
            self.count(items, |i| content(i).latin),
        );
        row(
            &mut out,
            "other symbols",
            self.count(items, |i| content(i).symbols),
        );
        row(
            &mut out,
            "katakana",
            self.count(items, |i| content(i).katakana),
        );
        row(
            &mut out,
            "no kanji",
            self.count(items, |i| !content(i).kanji),
        );

        let failures = n - top1;
        if failures > 0 && self.outcomes.iter().any(|o| o.kind.is_some()) {
            let _ = writeln!(
                out,
                "\nfailures by kind (mechanical, first that applies; see docs/evaluation.md)"
            );
            let _ = writeln!(
                out,
                "  {:<36}{:>6} {:>7}   {}",
                "",
                "items",
                "share",
                if self.n_best > 1 {
                    format!("of which in top-{}", self.n_best)
                } else {
                    String::new()
                }
            );
            for kind in ErrorKind::ALL {
                let of_kind: Vec<&Outcome> = self
                    .outcomes
                    .iter()
                    .filter(|o| o.kind == Some(kind))
                    .collect();
                if of_kind.is_empty() {
                    continue;
                }
                let ranked = of_kind.iter().filter(|o| o.rank.is_some()).count();
                let _ = writeln!(
                    out,
                    "  {:<36}{:>6} {:>6.1}%   {}",
                    kind.describe(),
                    of_kind.len(),
                    percent(of_kind.len(), failures),
                    if self.n_best > 1 {
                        ranked.to_string()
                    } else {
                        String::new()
                    }
                );
            }
        }
        out
    }

    /// The failures, one block each, for reading.
    pub fn render_failures(&self, items: &[Item]) -> String {
        let mut out = String::new();
        for (item, outcome) in items.iter().zip(&self.outcomes) {
            if outcome.correct() {
                continue;
            }
            let _ = writeln!(out, "[{}] {}", item.index, item.reading);
            let _ = writeln!(out, "  got      {}", outcome.output);
            let _ = writeln!(out, "  expected {}", item.expected[0]);
            if let Some(kind) = outcome.kind {
                let _ = writeln!(out, "  kind     {}: {}", kind.name(), outcome.detail);
            }
        }
        out
    }

    /// One tab-separated line per item, for inspection with ordinary tools
    /// and as the baseline of a later [`compare`].
    pub fn render_dump(&self, items: &[Item]) -> String {
        let clean = dump_field;
        let mut out = String::from(
            "#index\tcorrect\trank\tcer\tkind\tdetail\treading\toutput\texpected\tcategory\tcluster\tcandidates\tspelling\n",
        );
        for (item, outcome) in items.iter().zip(&self.outcomes) {
            let _ = writeln!(
                out,
                "{}\t{}\t{}\t{:.4}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                clean(&item.index),
                u8::from(outcome.correct()),
                outcome.rank.unwrap_or(0),
                outcome.cer,
                outcome.kind.map_or("", ErrorKind::name),
                clean(&outcome.detail),
                clean(&item.reading),
                clean(&outcome.output),
                clean(&item.expected[0]),
                clean(&item.category),
                clean(&item.cluster),
                clean(&outcome.ranked.join(CANDIDATE_SEPARATOR)),
                outcome
                    .spelling
                    .map_or("", |right| if right { "1" } else { "0" }),
            );
        }
        out
    }
}

/// Between the candidates in the last field of a dump line. The field is
/// there to be compared between two runs, not to be taken apart.
const CANDIDATE_SEPARATOR: &str = " | ";

/// A value as it is written in a dump: one field of one line.
fn dump_field(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

/// Compares this run with an earlier one saved by [`Report::render_dump`],
/// item by item.
pub fn compare(report: &Report, items: &[Item], baseline: &str) -> Result<String, String> {
    // Per item of the baseline: right, and right up to spelling if the dump
    // has that column (older dumps do not).
    let mut before: BTreeMap<&str, (bool, Option<bool>)> = BTreeMap::new();
    let mut spelling_column = None;
    for (n, line) in baseline.lines().enumerate() {
        // The header is the first line; an index may itself start with `#`.
        if n == 0 && line.starts_with("#index\t") {
            spelling_column = line.split('\t').position(|name| name == "spelling");
            continue;
        }
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let correct = match fields.get(1) {
            Some(&"1") => true,
            Some(&"0") => false,
            _ => return Err(format!("not a line of an accuracy dump: `{line}`")),
        };
        let spelling =
            spelling_column
                .and_then(|at| fields.get(at))
                .and_then(|field| match *field {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                });
        before.insert(fields[0], (correct, spelling));
    }
    let (mut fixed, mut broken, mut common) = (0usize, 0usize, 0usize);
    // The same up to spelling, over the items both runs judged.
    let (mut spelling_fixed, mut spelling_broken, mut spelling_common) = (0usize, 0usize, 0usize);
    for (item, outcome) in items.iter().zip(&report.outcomes) {
        let Some(&(was_correct, was_spelling)) = before.get(dump_field(&item.index).as_str())
        else {
            continue;
        };
        common += 1;
        match (was_correct, outcome.correct()) {
            (false, true) => fixed += 1,
            (true, false) => broken += 1,
            _ => {}
        }
        if let (Some(was), Some(is)) = (was_spelling, outcome.spelling) {
            spelling_common += 1;
            match (was, is) {
                (false, true) => spelling_fixed += 1,
                (true, false) => spelling_broken += 1,
                _ => {}
            }
        }
    }
    if common == 0 {
        return Err("the baseline has no item in common with this data".to_string());
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "\ncompared with the baseline ({common} items in common{})",
        if common < items.len() || common < before.len() {
            "; the two runs do not cover the same items"
        } else {
            ""
        }
    );
    let _ = writeln!(
        out,
        "  fixed {fixed}, broken {broken}: {:+.2} points; exact sign test p = {:.4}",
        100.0 * (fixed as f64 - broken as f64) / common as f64,
        sign_test(fixed, broken)
    );
    if spelling_common == common {
        let _ = writeln!(
            out,
            "  up to spelling: fixed {spelling_fixed}, broken {spelling_broken}: {:+.2} points; \
             exact sign test p = {:.4}",
            100.0 * (spelling_fixed as f64 - spelling_broken as f64) / common as f64,
            sign_test(spelling_fixed, spelling_broken)
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distances() {
        assert_eq!(edit_distance("", ""), 0);
        assert_eq!(edit_distance("abc", "abc"), 0);
        assert_eq!(edit_distance("abc", ""), 3);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("家計を助ける", "火刑を助ける"), 2);
        assert_eq!(edit_distance("今日は", "今日わ"), 1);
    }

    #[test]
    fn cer_takes_the_closest_reference() {
        let refs = vec!["家計を助ける".to_string(), "家計をたすける".to_string()];
        assert_eq!(min_cer(&refs, "家計を助ける"), 0.0);
        assert!((min_cer(&refs, "家計を助けろ") - 1.0 / 6.0).abs() < 1e-9);
    }

    fn segments(words: &[(&str, &str)]) -> Vec<Segment> {
        words
            .iter()
            .map(|(reading, surface)| Segment {
                reading: reading.to_string(),
                surface: surface.to_string(),
                known: true,
            })
            .collect()
    }

    #[test]
    fn chunks_split_at_shared_boundaries() {
        let a = segments(&[("くるま", "車"), ("で", "で"), ("まつ", "待つ")]);
        let b = segments(&[("くる", "来る"), ("まで", "まで"), ("まつ", "松")]);
        let pairs: Vec<(String, String)> = chunks(&a, &b)
            .into_iter()
            .map(|(x, y)| (surface(x), surface(y)))
            .collect();
        assert_eq!(
            pairs,
            [
                ("車で".to_string(), "来るまで".to_string()),
                ("待つ".to_string(), "松".to_string())
            ]
        );
        // One side is a single word over the other's two.
        let a = segments(&[("いっ", "行っ"), ("た", "た")]);
        let b = segments(&[("いった", "言った")]);
        let found = chunks(&a, &b);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0.len(), found[0].1.len()), (2, 1));
        assert!(chunks(&[], &[]).is_empty());
    }

    #[test]
    fn chunk_kinds() {
        let kind = |output: &[(&str, &str)], expected: &[(&str, &str)]| {
            chunk_kind(&segments(output), &segments(expected))
        };
        assert_eq!(
            kind(
                &[("くるま", "車"), ("で", "で")],
                &[("くる", "来る"), ("まで", "まで")]
            ),
            ErrorKind::Segmentation
        );
        assert_eq!(
            kind(&[("いっ", "行っ"), ("た", "た")], &[("いった", "言った")]),
            ErrorKind::Homophone
        );
        assert_eq!(
            kind(&[("こと", "事")], &[("こと", "こと")]),
            ErrorKind::KanaExpected
        );
        // The `ス` the two spellings share must not hide that they are the
        // same word.
        assert_eq!(
            kind(
                &[("おすすめすぽっと", "おすすめスポット")],
                &[("おすすめすぽっと", "オススメスポット")]
            ),
            ErrorKind::KanaScript
        );
        assert_eq!(
            kind(&[("でき", "でき")], &[("でき", "出来")]),
            ErrorKind::KanjiExpected
        );
        assert_eq!(
            kind(&[("らーめん", "らーめん")], &[("らーめん", "ラーメン")]),
            ErrorKind::KanaScript
        );
        assert_eq!(
            kind(&[("おこなう", "行なう")], &[("おこなう", "行う")]),
            ErrorKind::Okurigana
        );
        assert_eq!(kind(&[("ー", "ー")], &[("ー", "〜")]), ErrorKind::Other);
        // Only the part that differs decides: the shared kanji do not make
        // these homophones.
        assert_eq!(
            kind(
                &[("すばらしいけしき", "素晴らしい景色")],
                &[("すばらしい", "すばらしい"), ("けしき", "景色")]
            ),
            ErrorKind::KanaExpected
        );
        assert_eq!(
            kind(&[("こども", "子ども")], &[("こども", "子供")]),
            ErrorKind::KanjiExpected
        );
        assert_eq!(
            kind(&[("かんかく", "感覚")], &[("かんかく", "間隔")]),
            ErrorKind::Homophone
        );
        // Numbers.
        assert_eq!(
            kind(&[("に", "2"), ("ねん", "年")], &[("にねん", "二年")]),
            ErrorKind::Numeral
        );
        assert_eq!(
            kind(&[("にせん", "二千")], &[("にせん", "2000")]),
            ErrorKind::Numeral
        );
        assert_eq!(
            kind(&[("いち", "1")], &[("いち", "市")]),
            ErrorKind::Homophone
        );
        assert_eq!(
            kind(&[("いち", "一")], &[("いち", "市")]),
            ErrorKind::Homophone
        );
    }

    #[test]
    fn finds_differences() {
        let pairs = |a: &str, b: &str| -> Vec<(String, String)> { differences(a, b) };
        let owned = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert!(pairs("同じ", "同じ").is_empty());
        assert_eq!(pairs("引き付け", "引きつけ"), [owned("付", "つ")]);
        assert_eq!(pairs("売り切れ", "売切れ"), [owned("り", "")]);
        assert_eq!(pairs("行こう", "以降"), [owned("行こう", "以降")]);
        assert_eq!(
            pairs("日本語を学ぶ", "二本後を学ぶ"),
            [owned("日", "二"), owned("語", "後")]
        );
        assert_eq!(pairs("", "あ"), [owned("", "あ")]);
    }

    #[test]
    fn content_classes() {
        let plain = content_of("今日は、ラーメンを食べた。");
        assert!(plain.kanji && plain.katakana);
        assert!(!(plain.digits || plain.latin || plain.symbols));
        let mixed = content_of("ａｕで1500円！");
        assert!(mixed.latin && mixed.digits && mixed.symbols && mixed.kanji);
        assert!(!content_of("ありがとう").kanji);
    }

    fn item(index: &str, cluster: &str) -> Item {
        Item {
            index: index.to_string(),
            reading: "かな".to_string(),
            context: String::new(),
            expected: vec!["仮名".to_string()],
            category: String::new(),
            cluster: cluster.to_string(),
        }
    }

    fn outcome(rank: Option<usize>) -> Outcome {
        Outcome {
            rank,
            output: "かな".to_string(),
            ranked: vec!["かな".to_string(), "カナ".to_string()],
            cer: if rank == Some(1) { 0.0 } else { 1.0 },
            kind: (rank != Some(1)).then_some(ErrorKind::KanjiExpected),
            detail: "かな -> 仮名".to_string(),
            spelling: None,
        }
    }

    #[test]
    fn renders_dumps_and_compares() {
        let items: Vec<Item> = (0..6)
            .map(|n| item(&n.to_string(), if n < 3 { "a" } else { "b" }))
            .collect();
        let before = Report {
            n_best: 10,
            outcomes: vec![
                outcome(Some(1)),
                outcome(Some(1)),
                outcome(None),
                outcome(None),
                outcome(Some(3)),
                outcome(None),
            ],
        };
        let text = before.render(&items, true);
        assert!(
            text.contains("top-1 accuracy         33.3%  (2/6)"),
            "{text}"
        );
        assert!(
            text.contains("top-10 accuracy        50.0%  (3/6)"),
            "{text}"
        );
        assert!(
            text.contains("resampling the 2 authors/documents"),
            "{text}"
        );
        assert!(text.contains("kana where kanji was expected"), "{text}");
        assert!(!before.render(&items, false).contains("by left context"));

        let dump = before.render_dump(&items);
        assert_eq!(dump.lines().count(), 7);
        assert!(dump.contains(
            "\n4\t0\t3\t1.0000\tkanji-expected\tかな -> 仮名\tかな\tかな\t仮名\t\tb\tかな | カナ\t\n"
        ));
        // Not judged up to spelling: no such line, and no such comparison.
        assert!(!text.contains("right up to spelling"), "{text}");

        let after = Report {
            n_best: 10,
            outcomes: vec![
                outcome(Some(1)),
                outcome(None),
                outcome(Some(1)),
                outcome(Some(1)),
                outcome(Some(1)),
                outcome(None),
            ],
        };
        let comparison = compare(&after, &items, &dump).unwrap();
        assert!(
            comparison.contains("fixed 3, broken 1: +33.33 points; exact sign test p = 0.6250"),
            "{comparison}"
        );
        assert!(!comparison.contains("up to spelling"), "{comparison}");

        // Judged up to spelling, both runs: a second score and a second
        // comparison.
        let judged = |report: &Report, spelling: [bool; 6]| {
            let mut report = report.clone();
            for (outcome, right) in report.outcomes.iter_mut().zip(spelling) {
                outcome.spelling = Some(right);
            }
            report
        };
        let before_judged = judged(&before, [true, true, true, false, false, true]);
        let text = before_judged.render(&items, false);
        assert!(
            text.contains("right up to spelling   66.7%  (4/6)"),
            "{text}"
        );
        let dump = before_judged.render_dump(&items);
        assert!(dump.starts_with("#index\tcorrect\t"));
        assert!(dump.contains("\tかな | カナ\t0\n"), "{dump}");
        let after_judged = judged(&after, [true, true, true, true, true, false]);
        let comparison = compare(&after_judged, &items, &dump).unwrap();
        assert!(
            comparison.contains(
                "up to spelling: fixed 2, broken 1: +16.67 points; exact sign test p = 1.0000"
            ),
            "{comparison}"
        );
        assert!(compare(&after, &items, "nonsense").is_err());

        // Indexes are matched as the dump writes them.
        let odd: Vec<Item> = ["#1", "a\tb", "c"].iter().map(|i| item(i, "a")).collect();
        let run = Report {
            n_best: 10,
            outcomes: vec![outcome(Some(1)), outcome(None), outcome(None)],
        };
        let same = compare(&run, &odd, &run.render_dump(&odd)).unwrap();
        assert!(same.contains("(3 items in common)"), "{same}");
        assert!(compare(&after, &items, "#index\tcorrect\n").is_err());
        // A baseline over other items is reported as such.
        let partial = compare(&after, &items[..2], &dump).unwrap();
        assert!(partial.contains("do not cover the same items"), "{partial}");
    }
}
