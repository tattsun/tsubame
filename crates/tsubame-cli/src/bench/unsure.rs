//! How well the marks under unsure phrases point at what is wrong
//! (docs/live-conversion.md, "Unsure phrases").
//!
//! The accuracy benchmark with the neural lane collects every hesitation of
//! the model ([`tsubame_neural::DoubtOptions::ALL`]) with its margin, so that
//! one run gives the whole curve: for each threshold, which phrases would be
//! marked, how many of those are wrong, how many wrong phrases are marked,
//! how many sentences get a mark at all, and in how many sentences taking
//! the model's alternative at a mark gives the reference.
//!
//! A phrase is wrong if it is not written as the reference writes the same
//! part of the reading. Where the lattice can spell the reference, the two
//! paths are compared stretch by stretch between the word boundaries they
//! share; where it cannot, characters are aligned instead.

use std::fmt::Write as _;
use std::ops::Range;

use super::Item;
use super::accuracy::{chunks, edit_distance};
use tsubame_core::{Candidate, FixedPhrase, Session};
use tsubame_neural::{DoubtKind, Verified};

/// The thresholds of the curve: a near-tie is a doubt from this margin on
/// (natural log; the verifier acts on objections from 1).
pub const THRESHOLDS: [f32; 10] = [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9];

/// One doubt the model had about a result.
#[derive(Debug, Clone)]
pub struct Found {
    margin: f32,
    kind: DoubtKind,
    spelling: bool,
    /// Words of the result it covers.
    words: Range<usize>,
    /// The model's alternative for it, put in place of those words, gives
    /// an accepted output.
    fixes: bool,
}

/// What one sentence's result was, phrase by phrase, and where the model
/// hesitated.
#[derive(Debug, Clone, Default)]
pub struct Sentence {
    correct: bool,
    /// The phrases of the result as ranges of its words, and whether each
    /// is wrong.
    phrases: Vec<(Range<usize>, bool)>,
    doubts: Vec<Found>,
}

/// Records `verified`, the result for `item`. `session` holds the item's
/// reading.
pub fn record(session: &mut Session, item: &Item, verified: &Verified) -> Sentence {
    let Some(result) = verified.candidate.as_ref() else {
        return Sentence::default();
    };
    let correct = item.expected.contains(&result.text);
    let wrong = if correct {
        vec![false; result.segments.len()]
    } else {
        wrong_words(session, item, result)
    };
    let phrases = phrases_of(session, result)
        .into_iter()
        .map(|range| {
            let bad = wrong[range.clone()].iter().any(|w| *w);
            (range, bad)
        })
        .collect();
    let doubts = verified
        .doubts
        .iter()
        .map(|doubt| {
            let words = doubt.mark.words.clone();
            let fixes = doubt.mark.alternative.as_ref().is_some_and(|alternative| {
                let mut text: String = result.segments[..words.start]
                    .iter()
                    .map(|s| s.surface.as_str())
                    .collect();
                text.push_str(alternative);
                text.extend(
                    result.segments[words.end..]
                        .iter()
                        .map(|s| s.surface.as_str()),
                );
                item.expected.contains(&text)
            });
            Found {
                margin: doubt.margin,
                kind: doubt.kind,
                spelling: doubt.spelling,
                words,
                fixes,
            }
        })
        .collect();
    Sentence {
        correct,
        phrases,
        doubts,
    }
}

/// Which words of `result` are wrong.
fn wrong_words(session: &mut Session, item: &Item, result: &Candidate) -> Vec<bool> {
    let mut wrong = vec![false; result.segments.len()];
    // The accepted output closest to the result that the lattice spells.
    let reachable = item
        .expected
        .iter()
        .filter_map(|expected| {
            session
                .candidates_with_prefix(expected, 4)
                .into_iter()
                .find(|c| &c.text == expected)
        })
        .min_by_key(|path| edit_distance(&path.text, &result.text));
    if let Some(path) = reachable {
        let mut index = 0;
        for (ours, theirs) in chunks(&result.segments, &path.segments) {
            let text = |words: &[tsubame_core::Segment]| -> String {
                words.iter().map(|w| w.surface.as_str()).collect()
            };
            if text(ours) != text(theirs) {
                for flag in &mut wrong[index..index + ours.len()] {
                    *flag = true;
                }
            }
            index += ours.len();
        }
        return wrong;
    }
    // Characters instead: a word is wrong if one of its characters is not
    // in the reference, or the reference has more inside it or next to it.
    let Some(reference) = item
        .expected
        .iter()
        .min_by_key(|expected| edit_distance(expected, &result.text))
    else {
        return wrong;
    };
    let (kept, inserted) = align(&result.text, reference);
    let lengths: Vec<usize> = result
        .segments
        .iter()
        .map(|segment| segment.surface.chars().count())
        .collect();
    wrong_by_characters(&lengths, &kept, &inserted)
}

/// Which of words of `lengths` characters are wrong, from [`align`]: one of
/// its characters is not in the reference, or the reference has more
/// inside it or at its edge. What the reference has next to a character it
/// replaces belongs to that replacement, not to the word on the other side.
fn wrong_by_characters(lengths: &[usize], kept: &[bool], inserted: &[bool]) -> Vec<bool> {
    let replaced = |k: usize| (k > 0 && !kept[k - 1]) || kept.get(k).is_some_and(|kept| !kept);
    let mut at = 0;
    lengths
        .iter()
        .map(|&len| {
            let wrong = kept[at..at + len].iter().any(|k| !k)
                || (at..=at + len).any(|k| inserted[k] && !replaced(k));
            at += len;
            wrong
        })
        .collect()
}

/// A longest-common-subsequence alignment of the characters of `a` with
/// `b`: whether each character of `a` is matched, and whether `b` has
/// characters that are not in `a` before each character of `a` (and, last,
/// at its end).
fn align(a: &str, b: &str) -> (Vec<bool>, Vec<bool>) {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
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
    let mut kept = vec![false; a.len()];
    let mut inserted = vec![false; a.len() + 1];
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            kept[i] = true;
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && lcs[i + 1][j] >= lcs[i][j + 1]) {
            i += 1;
        } else {
            inserted[i] = true;
            j += 1;
        }
    }
    (kept, inserted)
}

/// The phrases of `result` as ranges of its words: where the session cuts
/// the same text into phrases, at the boundaries the two share. Word by
/// word if it cannot.
fn phrases_of(session: &mut Session, result: &Candidate) -> Vec<Range<usize>> {
    let words = result.segments.len();
    let fixed: [FixedPhrase<'_>; 0] = [];
    let Some(phrases) = session.phrases_spelled(&fixed, &result.text) else {
        return (0..words).map(|w| w..w + 1).collect();
    };
    let mut ends = Vec::new();
    let mut chars = 0;
    for phrase in &phrases {
        chars += phrase.reading.chars().count();
        ends.push(chars);
    }
    let mut out = Vec::new();
    let (mut start, mut chars) = (0, 0);
    for (index, segment) in result.segments.iter().enumerate() {
        chars += segment.reading.chars().count();
        if ends.contains(&chars) || index + 1 == words {
            out.push(start..index + 1);
            start = index + 1;
        }
    }
    out
}

/// Which doubts a configuration marks.
#[derive(Debug, Clone, Copy)]
struct Choice {
    /// Near-ties from this margin on; infinite: none.
    near_tie: f32,
    unresolved: bool,
    spelling: bool,
}

impl Choice {
    fn takes(&self, found: &Found) -> bool {
        (self.spelling || !found.spelling)
            && match found.kind {
                DoubtKind::NearTie => found.margin >= self.near_tie,
                DoubtKind::Unresolved => self.unresolved,
            }
    }
}

/// The figures of one configuration over every sentence.
#[derive(Debug, Clone, Copy, Default)]
struct Figures {
    sentences: usize,
    right: usize,
    marks: usize,
    marked_sentences: usize,
    /// Marked sentences whose result is right.
    marked_right: usize,
    phrases: usize,
    wrong: usize,
    marked: usize,
    marked_wrong: usize,
    /// Wrong sentences in which one mark's alternative gives the reference.
    one_key: usize,
}

fn figures(sentences: &[Sentence], choice: Choice) -> Figures {
    let mut f = Figures {
        sentences: sentences.len(),
        ..Figures::default()
    };
    for sentence in sentences {
        let taken: Vec<&Found> = sentence.doubts.iter().filter(|d| choice.takes(d)).collect();
        f.marks += taken.len();
        f.right += usize::from(sentence.correct);
        if !taken.is_empty() {
            f.marked_sentences += 1;
            f.marked_right += usize::from(sentence.correct);
        }
        if !sentence.correct && taken.iter().any(|d| d.fixes) {
            f.one_key += 1;
        }
        for (range, wrong) in &sentence.phrases {
            let marked = taken
                .iter()
                .any(|d| d.words.start < range.end && range.start < d.words.end);
            f.phrases += 1;
            f.wrong += usize::from(*wrong);
            f.marked += usize::from(marked);
            f.marked_wrong += usize::from(marked && *wrong);
        }
    }
    f
}

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}

fn row(out: &mut String, label: &str, f: Figures) {
    let unmarked = f.phrases - f.marked;
    let _ = writeln!(
        out,
        "  {label:<12} {:>6.1} {:>8.1}% {:>7} {:>8.1}% {:>7.1}% {:>9.1}% {:>8.1}% {:>7}",
        100.0 * f.marks as f64 / f.sentences.max(1) as f64,
        percent(f.marked_sentences, f.sentences),
        f.marked,
        percent(f.marked_wrong, f.marked),
        percent(f.marked_wrong, f.wrong),
        percent(f.wrong - f.marked_wrong, unmarked),
        percent(f.marked_right, f.right),
        f.one_key,
    );
}

/// The report: the curve over the threshold, with and without spelling
/// doubts, and the unresolved objections on their own.
pub fn render(sentences: &[Sentence]) -> String {
    let mut out = String::new();
    let n = sentences.len();
    let right = sentences.iter().filter(|s| s.correct).count();
    let phrases: usize = sentences.iter().map(|s| s.phrases.len()).sum();
    let wrong: usize = sentences
        .iter()
        .map(|s| s.phrases.iter().filter(|p| p.1).count())
        .sum();
    let _ = writeln!(
        out,
        "\nunsure phrases (marks from the model's hesitations)\n  {n} sentences, {right} right; \
         {phrases} phrases, {wrong} wrong ({:.1}%)",
        percent(wrong, phrases)
    );
    let header = |out: &mut String, first: &str| {
        let _ = writeln!(
            out,
            "  {first:<12} {:>6} {:>9} {:>7} {:>9} {:>8} {:>10} {:>9} {:>7}",
            "marks",
            "sentences",
            "marked",
            "precision",
            "recall",
            "unmarked",
            "on right",
            "one key"
        );
        let _ = writeln!(
            out,
            "  {:<12} {:>6} {:>9} {:>7} {:>9} {:>8} {:>10} {:>9} {:>7}",
            "", "/100", "marked", "phrases", "(wrong)", "", "wrong", "sentences", "fixes"
        );
    };
    for spelling in [true, false] {
        let _ = writeln!(
            out,
            "  near-ties, {} spelling near-ties, by threshold:",
            if spelling { "with" } else { "without" }
        );
        header(&mut out, "threshold");
        for threshold in THRESHOLDS {
            let f = figures(
                sentences,
                Choice {
                    near_tie: threshold,
                    unresolved: false,
                    spelling,
                },
            );
            row(&mut out, &format!(">= {threshold:.1}"), f);
        }
    }
    let _ = writeln!(out, "  objections the loop could not follow:");
    header(&mut out, "");
    for (label, spelling) in [("all", true), ("no spelling", false)] {
        let f = figures(
            sentences,
            Choice {
                near_tie: f32::INFINITY,
                unresolved: true,
                spelling,
            },
        );
        row(&mut out, label, f);
    }
    let shipped = tsubame_neural::DoubtOptions::default();
    let _ = writeln!(
        out,
        "  as shipped (near-ties of {:.1} or more, spellings {}, objections the loop could not \
         follow {}):",
        shipped.near_tie,
        if shipped.spelling { "in" } else { "out" },
        if shipped.unresolved { "in" } else { "out" },
    );
    header(&mut out, "");
    let f = figures(
        sentences,
        Choice {
            near_tie: shipped.near_tie,
            unresolved: shipped.unresolved,
            spelling: shipped.spelling,
        },
    );
    row(&mut out, "default", f);
    let _ = writeln!(
        out,
        "  (marks: per 100 sentences; sentences marked: with at least one mark; precision: \
         marked phrases that are wrong; recall: wrong phrases that are marked; unmarked wrong: \
         error rate of the phrases without a mark; on right: right sentences that have a mark; \
         one key fixes: wrong sentences in which the alternative at a mark gives the reference)"
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_characters() {
        let (kept, inserted) = align("今日わ", "今日は");
        assert_eq!(kept, [true, true, false]);
        assert_eq!(inserted, [false, false, false, true]);
        // わ is replaced: only its word is wrong.
        assert_eq!(
            wrong_by_characters(&[2, 1], &kept, &inserted),
            [false, true]
        );
        let (kept, inserted) = align("ab", "axb");
        assert_eq!(kept, [true, true]);
        assert_eq!(inserted, [false, true, false]);
        // Something missing between two words: either could be wrong.
        assert_eq!(wrong_by_characters(&[1, 1], &kept, &inserted), [true, true]);
        let (kept, inserted) = align("abc", "axc");
        assert_eq!(kept, [true, false, true]);
        assert_eq!(
            wrong_by_characters(&[1, 1, 1], &kept, &inserted),
            [false, true, false]
        );
    }

    #[test]
    fn counts_marks_by_configuration() {
        let sentence = |correct, wrong: &[bool], doubts: Vec<Found>| Sentence {
            correct,
            phrases: wrong
                .iter()
                .enumerate()
                .map(|(i, w)| (i..i + 1, *w))
                .collect(),
            doubts,
        };
        let found = |margin, spelling, word: usize, fixes| Found {
            margin,
            kind: DoubtKind::NearTie,
            spelling,
            words: word..word + 1,
            fixes,
        };
        let sentences = [
            sentence(false, &[false, true], vec![found(0.5, false, 1, true)]),
            sentence(true, &[false, false], vec![found(0.2, true, 0, false)]),
            sentence(true, &[false], Vec::new()),
        ];
        let all = Choice {
            near_tie: 0.0,
            unresolved: false,
            spelling: true,
        };
        let f = figures(&sentences, all);
        assert_eq!((f.marks, f.marked_sentences, f.marked_right), (2, 2, 1));
        assert_eq!((f.phrases, f.wrong, f.marked, f.marked_wrong), (5, 1, 2, 1));
        assert_eq!(f.one_key, 1);
        let strict = figures(
            &sentences,
            Choice {
                near_tie: 0.3,
                ..all
            },
        );
        assert_eq!(
            (strict.marks, strict.marked_wrong, strict.one_key),
            (1, 1, 1)
        );
        let no_spelling = figures(
            &sentences,
            Choice {
                spelling: false,
                ..all
            },
        );
        assert_eq!(no_spelling.marks, 1);
    }
}
