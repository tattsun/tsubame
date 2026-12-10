//! Which part of a text has to be written to make it another.
//!
//! A composition that was started over text of the document (a
//! reconversion) must leave that text alone wherever it does not change it:
//! an application gives text that is written a format of its own choosing,
//! so the formatting of anything written over itself can be lost (in a rich
//! edit control it becomes that of the first character replaced). The
//! Windows layer therefore writes only the part [`changed`] finds.
//!
//! This is plain computation, kept apart from the Windows code so that it is
//! tested on every platform.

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

    #[test]
    fn every_pair_of_short_texts_comes_out_right() {
        // Every pair of texts of up to three characters from a small
        // alphabet with a surrogate pair in it.
        let alphabet = ["a", "b", "𠮷", "𡀋"];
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
            }
        }
    }
}
