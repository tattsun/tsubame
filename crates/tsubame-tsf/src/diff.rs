//! Which parts of a text have to be written to make it another.
//!
//! A composition that was started over text of the document (a
//! reconversion) must leave that text alone wherever it does not change it:
//! an application gives text that is written a format of its own choosing,
//! so the formatting of anything written over itself can be lost. A rich
//! edit control gives replacement text the format of the first character
//! it replaces (Microsoft documents this for `EM_REPLACESEL`, and the CI
//! probe sees the same for what a text service writes). The Windows layer
//! therefore writes only the part [`changed`] finds, and within it, where
//! it can, each character over the characters it stands for ([`pieces`]),
//! so that each takes the format of what it replaces.
//!
//! This is plain computation, kept apart from the Windows code so that it is
//! tested on every platform.

use core::ops::Range;

/// The part of a text that differs from another: units `start..old_end`
/// of the old text are to be replaced by units `start..new_end` of the new
/// one. Everything before `start` is the same in both, and so is everything
/// after the two ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// Where the change starts, in UTF-16 units, in both texts.
    pub start: usize,
    /// Where it ends in the old text.
    pub old_end: usize,
    /// Where it ends in the new text.
    pub new_end: usize,
}

fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

/// What has to be written to make `old` into `new` (both UTF-16): what lies
/// between the longest stretch the two have in common at the start and the
/// longest at the end. `None` if they are the same: nothing is to be
/// written.
///
/// Two rules on top of that:
///
/// * a change never starts or ends between the two halves of a surrogate
///   pair, so that nothing ever writes half a character;
/// * a change that only adds text at the very start or end of a non-empty
///   `old` takes in the character of `old` next to it. What is written then
///   always replaces something inside the composition, and never only
///   touches one of its edges, where the application decides whether new
///   text belongs to the composition or to what is outside it.
pub fn changed(old: &[u16], new: &[u16]) -> Option<Change> {
    if old == new {
        return None;
    }
    let mut start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if start > 0 && is_high(old[start - 1]) {
        start -= 1;
    }
    // The common end may not reach into what is common at the start.
    let room = old.len().min(new.len()) - start;
    let mut common_end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    if common_end > 0 && is_low(old[old.len() - common_end]) {
        common_end -= 1;
    }
    let mut change = Change {
        start,
        old_end: old.len() - common_end,
        new_end: new.len() - common_end,
    };
    if change.start == change.old_end && !old.is_empty() {
        if change.start == old.len() {
            // Added at the end: take in the last character.
            let width = if old.len() >= 2 && is_low(old[old.len() - 1]) {
                2
            } else {
                1
            };
            change.start -= width;
        } else if change.start == 0 {
            // Added at the start: take in the first character.
            let width = if old.len() >= 2 && is_high(old[0]) {
                2
            } else {
                1
            };
            change.old_end += width;
            change.new_end += width;
        }
    }
    Some(change)
}

/// One write: units `old` of the old text are replaced by units `new` of
/// the new text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// What is replaced, in UTF-16 units of the old text.
    pub old: Range<usize>,
    /// What replaces it, in UTF-16 units of the new text.
    pub new: Range<usize>,
}

/// The most cells the alignment of [`pieces`] may look at: beyond this
/// the change is written as one piece. A reconversion takes at most 256
/// characters, and their reading is rarely three times as long.
const ALIGNED_MOST: usize = 1 << 18;

/// The writes that make `old` into `new` (both UTF-16), in the order in
/// which they are to be made: from the end of the text to its start, so
/// that the positions of those still to be written do not move. Empty if
/// the two are the same.
///
/// The part [`changed`] finds is split, where possible, into one write per
/// character of the side that has fewer characters, each over (or with) the
/// stretch of the other side that stands for it; stretches that are the
/// same on both sides are not written. A text and its reading are split
/// the same way whichever of the two is being written (when both have
/// something in the part that changes), so a text written as its reading
/// and then back gets each character's format back from the format it gave
/// to its stretch of the reading. The split:
/// with as many characters on both sides, one for one; otherwise every
/// character of the shorter side stands for at least one of the longer,
/// and a hiragana or a long vowel mark (`ー`) of the shorter side for
/// exactly itself, which is how a text's kana appear in its reading. Where
/// no such split exists, the part is one write.
pub fn pieces(old: &[u16], new: &[u16]) -> Vec<Piece> {
    let Some(change) = changed(old, new) else {
        return Vec::new();
    };
    let whole = Piece {
        old: change.start..change.old_end,
        new: change.start..change.new_end,
    };
    let (Some(from), Some(to)) = (
        characters(&old[whole.old.clone()]),
        characters(&new[whole.new.clone()]),
    ) else {
        return vec![whole];
    };
    let old_is_shorter = from.len() <= to.len();
    let (short, long) = if old_is_shorter {
        (&from, &to)
    } else {
        (&to, &from)
    };
    let Some(bounds) = align(short, long) else {
        return vec![whole];
    };
    let (short_units, long_units) = if old_is_shorter {
        (whole.old.len(), whole.new.len())
    } else {
        (whole.new.len(), whole.old.len())
    };
    // Where character `index` of `chars` starts, in units of its side.
    let unit = |chars: &[(char, usize)], index: usize, units: usize| {
        chars.get(index).map_or(units, |&(_, at)| at)
    };
    let mut pieces = Vec::new();
    for index in (0..short.len()).rev() {
        let short_run = unit(short, index, short_units)..unit(short, index + 1, short_units);
        let long_run =
            unit(long, bounds[index], long_units)..unit(long, bounds[index + 1], long_units);
        let (old_run, new_run) = if old_is_shorter {
            (short_run, long_run)
        } else {
            (long_run, short_run)
        };
        let piece = Piece {
            old: whole.old.start + old_run.start..whole.old.start + old_run.end,
            new: whole.new.start + new_run.start..whole.new.start + new_run.end,
        };
        if old[piece.old.clone()] != new[piece.new.clone()] {
            pieces.push(piece);
        }
    }
    pieces
}

/// The characters of UTF-16 text, each with the unit it starts at; `None`
/// for text with half a surrogate pair.
fn characters(units: &[u16]) -> Option<Vec<(char, usize)>> {
    let mut at = 0;
    char::decode_utf16(units.iter().copied())
        .map(|c| {
            let c = c.ok()?;
            let start = at;
            at += c.len_utf16();
            Some((c, start))
        })
        .collect()
}

/// Whether `c` stands for itself in a reading: a hiragana, or the long
/// vowel mark.
fn is_kana_of_reading(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | 'ー')
}

/// Splits `long` into as many non-empty stretches as `short` has
/// characters, so that each character of `short` that [`is_kana_of_reading`]
/// gets a stretch that is exactly itself. Returns the boundaries in `long`
/// (character indices, `short.len() + 1` of them, from 0 to `long.len()`),
/// or `None` if there is no such split. Where there are several, the later
/// characters get the shortest stretches.
fn align(short: &[(char, usize)], long: &[(char, usize)]) -> Option<Vec<usize>> {
    let (n, m) = (short.len(), long.len());
    if n == 0 || m < n || (n + 1) * (m + 1) > ALIGNED_MOST {
        return None;
    }
    if n == m {
        return Some((0..=n).collect());
    }
    // reach[i * (m + 1) + j]: the first i characters of `short` can stand
    // for the first j of `long`.
    let width = m + 1;
    let mut reach = vec![false; (n + 1) * width];
    reach[0] = true;
    for (i, &(c, _)) in short.iter().enumerate() {
        let mut seen = false;
        for j in 0..m {
            let here = reach[i * width + j];
            if is_kana_of_reading(c) {
                if here && long[j].0 == c {
                    reach[(i + 1) * width + j + 1] = true;
                }
            } else {
                seen |= here;
                if seen {
                    reach[(i + 1) * width + j + 1] = true;
                }
            }
        }
    }
    if !reach[n * width + m] {
        return None;
    }
    let mut bounds = vec![0; n + 1];
    bounds[n] = m;
    let mut j = m;
    for i in (0..n).rev() {
        let c = short[i].0;
        j = if is_kana_of_reading(c) {
            j - 1
        } else {
            // The latest start from which the rest still works.
            (0..j).rev().find(|&start| reach[i * width + start])?
        };
        bounds[i] = j;
    }
    Some(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// Applies `change` to `old` with the units of `new`, as the Windows
    /// layer does, and checks that this gives `new`.
    fn apply(old: &str, new: &str) -> Option<(String, String)> {
        let (old_units, new_units) = (units(old), units(new));
        let change = changed(&old_units, &new_units)?;
        let mut result = old_units[..change.start].to_vec();
        result.extend_from_slice(&new_units[change.start..change.new_end]);
        result.extend_from_slice(&old_units[change.old_end..]);
        assert_eq!(result, new_units, "{old} -> {new}: {change:?}");
        // Text is only ever added at an edge by replacing something there.
        if !old_units.is_empty() && change.start == change.old_end {
            assert!(
                change.start > 0 && change.start < old_units.len(),
                "{old} -> {new}: {change:?}"
            );
        }
        // Nothing written is half a character.
        let removed = String::from_utf16(&old_units[change.start..change.old_end])
            .expect("the removed part is whole characters");
        let written = String::from_utf16(&new_units[change.start..change.new_end])
            .expect("the written part is whole characters");
        Some((removed, written))
    }

    #[test]
    fn the_same_text_is_not_written() {
        assert_eq!(
            changed(&units("日本語を話す"), &units("日本語を話す")),
            None
        );
        assert_eq!(changed(&[], &[]), None);
    }

    #[test]
    fn only_the_part_that_differs_is_written() {
        // Another candidate for the second phrase: the first stays, and so
        // does the kana both end with.
        assert_eq!(
            apply("日本語を話す", "日本語を離す"),
            Some(("話".into(), "離".into()))
        );
        // The reading of the first phrase, and back.
        assert_eq!(
            apply("日本語を", "にほんごを"),
            Some(("日本語".into(), "にほんご".into()))
        );
        assert_eq!(
            apply("にほんごを", "日本語を"),
            Some(("にほんご".into(), "日本語".into()))
        );
        // Nothing in common: all of it.
        assert_eq!(
            apply("日本語", "にほんご"),
            Some(("日本語".into(), "にほんご".into()))
        );
        // Something taken out of the middle.
        assert_eq!(apply("abcde", "abde"), Some(("c".into(), "".into())));
        // Something put into the middle.
        assert_eq!(apply("abde", "abcde"), Some(("".into(), "c".into())));
    }

    #[test]
    fn what_is_common_at_both_ends_does_not_overlap() {
        // `aa` -> `aaa`: the common start and end overlap; the change must
        // still give the right text.
        assert!(apply("aa", "aaa").is_some());
        assert!(apply("aaa", "aa").is_some());
        assert!(apply("abab", "ab").is_some());
        assert!(apply("ab", "abab").is_some());
    }

    #[test]
    fn additions_at_an_edge_take_in_the_neighbouring_character() {
        // A letter typed at the end of a reading.
        assert_eq!(
            apply("にほんご", "にほんごw"),
            Some(("ご".into(), "ごw".into()))
        );
        // And at its start.
        assert_eq!(
            apply("にほんご", "wにほんご"),
            Some(("に".into(), "wに".into()))
        );
        // Taken away at an edge: nothing else is needed.
        assert_eq!(
            apply("にほんごw", "にほんご"),
            Some(("w".into(), "".into()))
        );
        // An empty composition gets everything.
        assert_eq!(apply("", "にほんご"), Some(("".into(), "にほんご".into())));
        assert_eq!(apply("にほんご", ""), Some(("にほんご".into(), "".into())));
    }

    #[test]
    fn surrogate_pairs_are_never_split() {
        // 𠮷 (D842 DFB7) and 𠮹 (D842 DFB9) share their first unit.
        assert_eq!(apply("𠮷野家", "𠮹野家"), Some(("𠮷".into(), "𠮹".into())));
        // 𠀋 (D840 DC0B) and 𠮋 (D842 DF8B): their last units differ, and so
        // do the first; and 𠀋 vs 𡀋 (D844 DC0B) share the last unit.
        assert_eq!(apply("a𠀋", "a𡀋"), Some(("𠀋".into(), "𡀋".into())));
        assert_eq!(apply("𠀋a", "𡀋a"), Some(("𠀋".into(), "𡀋".into())));
        // Added next to a pair at an edge: the whole pair is taken in.
        assert_eq!(apply("家𠮷", "家𠮷w"), Some(("𠮷".into(), "𠮷w".into())));
        assert_eq!(apply("𠮷家", "w𠮷家"), Some(("𠮷".into(), "w𠮷".into())));
    }

    /// A control as a rich edit control behaves: what is written takes
    /// the format of the first unit it replaces (of the unit before it if
    /// it replaces nothing). `formats` has one letter per unit of `text`.
    fn write(text: &mut Vec<u16>, formats: &mut Vec<char>, at: Range<usize>, new: &[u16]) {
        let format = if at.is_empty() {
            at.start
                .checked_sub(1)
                .map_or('.', |before| formats[before])
        } else {
            formats[at.start]
        };
        text.splice(at.clone(), new.iter().copied());
        formats.splice(at, core::iter::repeat_n(format, new.len()));
    }

    /// Writes `new` over `text` as the Windows layer does, into a control
    /// that behaves like [`write`]; returns how many writes it took.
    fn rewrite(text: &mut Vec<u16>, formats: &mut Vec<char>, new: &str) -> usize {
        let new = units(new);
        let list = pieces(text, &new);
        // Last first, and none overlapping.
        for pair in list.windows(2) {
            assert!(pair[1].old.end <= pair[0].old.start, "{list:?}");
        }
        for piece in &list {
            write(text, formats, piece.old.clone(), &new[piece.new.clone()]);
        }
        assert_eq!(*text, new);
        list.len()
    }

    #[test]
    fn a_text_written_as_its_reading_and_back_keeps_its_formatting() {
        // As in the CI probe: 日本語を話す with 本 bold and 語 italic, or 日
        // bold and 本 italic, shown as its reading and put back.
        for formatting in [".bi...", "bi...."] {
            let mut text = units("日本語を話す");
            let mut formats: Vec<char> = formatting.chars().collect();
            rewrite(&mut text, &mut formats, "にほんごをはなす");
            rewrite(&mut text, &mut formats, "日本語を話す");
            assert_eq!(formats.iter().collect::<String>(), formatting);
        }
        // Kana inside the text stand for themselves, and are not written.
        let mut text = units("話し合う");
        let mut formats: Vec<char> = "bi.b".chars().collect();
        assert_eq!(rewrite(&mut text, &mut formats, "はなしあう"), 2);
        assert_eq!(formats.iter().collect::<String>(), "bbi.b");
        rewrite(&mut text, &mut formats, "話し合う");
        assert_eq!(formats.iter().collect::<String>(), "bi.b");
        // Characters outside the basic plane.
        let mut text = units("𠮷野家");
        let mut formats: Vec<char> = "bb.i".chars().collect();
        rewrite(&mut text, &mut formats, "よしのや");
        rewrite(&mut text, &mut formats, "𠮷野家");
        assert_eq!(formats.iter().collect::<String>(), "bb.i");
    }

    #[test]
    fn as_many_characters_on_both_sides_are_written_one_for_one() {
        // F7 on a reading: each character over its own.
        let mut text = units("ぶどう");
        let mut formats: Vec<char> = "b.i".chars().collect();
        assert_eq!(rewrite(&mut text, &mut formats, "ブドウ"), 3);
        assert_eq!(formats.iter().collect::<String>(), "b.i");
        // A character that stays is not written.
        assert_eq!(
            pieces(&units("日本語"), &units("二本後")),
            vec![
                Piece {
                    old: 2..3,
                    new: 2..3
                },
                Piece {
                    old: 0..1,
                    new: 0..1
                }
            ]
        );
    }

    #[test]
    fn without_a_split_the_change_is_one_write() {
        // A letter typed at the end of a reading: the kana it is next to
        // cannot stand for two characters.
        assert_eq!(
            pieces(&units("にほんご"), &units("にほんごw")),
            vec![Piece {
                old: 3..4,
                new: 3..5
            }]
        );
        // Kana of the shorter side that the longer does not have.
        assert_eq!(
            pieces(&units("かな"), &units("漢字です")),
            vec![Piece {
                old: 0..2,
                new: 0..4
            }]
        );
        assert!(pieces(&units("同じ"), &units("同じ")).is_empty());
    }

    #[test]
    fn every_pair_of_short_texts_comes_out_right() {
        // Every pair of texts of up to three characters from a small
        // alphabet with surrogate pairs, kana and kanji in it.
        let alphabet = ["a", "𠮷", "𡀋", "か", "な", "漢"];
        let mut texts = vec![String::new()];
        for _ in 0..3 {
            let longer: Vec<String> = texts
                .iter()
                .flat_map(|text| alphabet.iter().map(move |c| format!("{text}{c}")))
                .collect();
            texts.extend(longer);
        }
        texts.sort();
        texts.dedup();
        for old in &texts {
            for new in &texts {
                let result = apply(old, new);
                assert_eq!(result.is_none(), old == new, "{old} -> {new}");
                let mut text = units(old);
                let mut formats = vec!['.'; text.len()];
                let writes = rewrite(&mut text, &mut formats, new);
                assert_eq!(writes == 0, old == new, "{old} -> {new}");
            }
        }
    }
}
