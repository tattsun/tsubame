//! Spellings with the iteration mark `々` for words that a dictionary source
//! writes with one kanji twice.
//!
//! A kanji repeated within one word is written with `々`: `赤々`, `黒々`,
//! `凜々しい`. Mozc's dictionary has most such words both ways (`色々` and
//! `色色`), but about two hundred only with the kanji written twice: `赤赤`
//! for `あかあか`, `黒黒` for `くろぐろ`, `忌忌しい` for `ゆゆしい`. Those are
//! given the spelling with `々` as well, in the same class and one point
//! cheaper, so that it comes just before the other wherever that one would
//! have been offered, and nowhere else.
//!
//! Only where the reading says the same thing twice (`あか` `あか`, or
//! `くろ` `ぐろ` with the second voiced) and the rest of the word is written
//! in kana as it is read, and never for proper nouns: `明明` for `あきまさ` is
//! a given name, not a repetition.

use std::collections::HashSet;

use super::class;
use super::source::RawEntry;
use crate::kana::is_kanji;

/// The entries to add to `entries`: for each entry of a word written with a
/// kanji twice and read as one stretch said twice, the same entry with `々`,
/// unless the source has that spelling for the reading already.
/// `class_flags` are the source's kinds of class (empty if it does not say).
pub fn iteration_mark_spellings(entries: &[RawEntry], class_flags: &[u8]) -> Vec<RawEntry> {
    let existing: HashSet<(&str, &str)> = entries
        .iter()
        .map(|entry| (entry.reading.as_str(), entry.surface.as_str()))
        .collect();
    let mut out = Vec::new();
    for entry in entries {
        let proper = class_flags
            .get(usize::from(entry.left_id))
            .is_some_and(|flags| flags & class::PROPER != 0);
        if proper {
            continue;
        }
        let Some(surface) = with_iteration_mark(&entry.reading, &entry.surface) else {
            continue;
        };
        if existing.contains(&(entry.reading.as_str(), surface.as_str())) {
            continue;
        }
        out.push(RawEntry {
            reading: entry.reading.clone(),
            surface,
            left_id: entry.left_id,
            right_id: entry.right_id,
            cost: entry.cost.saturating_sub(1),
        });
    }
    out
}

/// `surface` with its second kanji written `々`, if it starts with one kanji
/// twice, goes on in hiragana only, and `reading` is one stretch said twice
/// (the second time perhaps voiced) followed by that hiragana.
fn with_iteration_mark(reading: &str, surface: &str) -> Option<String> {
    let mut chars = surface.chars();
    let (first, second) = (chars.next()?, chars.next()?);
    let rest = chars.as_str();
    if first != second || !is_kanji(first) || !rest.chars().all(crate::kana::is_hiragana) {
        return None;
    }
    let repeated: Vec<char> = reading.strip_suffix(rest)?.chars().collect();
    let half = repeated.len() / 2;
    if half == 0 || !repeated.len().is_multiple_of(2) {
        return None;
    }
    let (once, again) = repeated.split_at(half);
    let voiced_again = voiced(once[0]).is_some_and(|c| c == again[0]) && once[1..] == again[1..];
    if once != again && !voiced_again {
        return None;
    }
    Some(format!("{first}々{rest}"))
}

/// The voiced form of an unvoiced kana: `か` → `が`, `は` → `ば`.
fn voiced(c: char) -> Option<char> {
    // In Unicode the voiced form follows its unvoiced one: か (U+304B), が
    // (U+304C). In the は row the half-voiced form (ぱ) comes third.
    match c {
        'か' | 'き' | 'く' | 'け' | 'こ' | 'さ' | 'し' | 'す' | 'せ' | 'そ' | 'た' | 'ち'
        | 'つ' | 'て' | 'と' | 'は' | 'ひ' | 'ふ' | 'へ' | 'ほ' => {
            char::from_u32(c as u32 + 1)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(reading: &str, surface: &str, class: u16, cost: i16) -> RawEntry {
        RawEntry {
            reading: reading.to_string(),
            surface: surface.to_string(),
            left_id: class,
            right_id: class,
            cost,
        }
    }

    #[test]
    fn a_repeated_kanji_is_also_written_with_the_mark() {
        assert_eq!(
            with_iteration_mark("あかあか", "赤赤").as_deref(),
            Some("赤々")
        );
        assert_eq!(
            with_iteration_mark("あかあかと", "赤赤と").as_deref(),
            Some("赤々と")
        );
        // The second time voiced.
        assert_eq!(
            with_iteration_mark("くろぐろ", "黒黒").as_deref(),
            Some("黒々")
        );
        assert_eq!(
            with_iteration_mark("ほねぼねしい", "骨骨しい").as_deref(),
            Some("骨々しい")
        );
        assert_eq!(
            with_iteration_mark("ゆゆしい", "忌忌しい").as_deref(),
            Some("忌々しい")
        );
        assert_eq!(
            with_iteration_mark("ばんばん", "万万").as_deref(),
            Some("万々")
        );
        assert_eq!(with_iteration_mark("ここ", "個個").as_deref(), Some("個々"));
    }

    #[test]
    fn nothing_else_is() {
        // The reading is not said twice: a name, a word of two parts.
        assert_eq!(with_iteration_mark("あきまさ", "明明"), None);
        assert_eq!(with_iteration_mark("ひにち", "日日"), None);
        // Voiced the wrong way round, or half-voiced.
        assert_eq!(with_iteration_mark("ぐろくろ", "黒黒"), None);
        assert_eq!(with_iteration_mark("ほねぽね", "骨骨"), None);
        // Not one kanji twice; not kana after it as read.
        assert_eq!(with_iteration_mark("あかあか", "赤紅"), None);
        assert_eq!(with_iteration_mark("ここ", "ここ"), None);
        assert_eq!(with_iteration_mark("こめこめくらぶ", "米米CLUB"), None);
        assert_eq!(with_iteration_mark("あかあかと", "赤赤"), None);
        assert_eq!(with_iteration_mark("か", "赤"), None);
    }

    #[test]
    fn only_spellings_the_source_lacks_are_added() {
        const ADVERB: u16 = 1;
        const NAME: u16 = 2;
        let entries = [
            entry("あかあか", "赤赤", ADVERB, 6429),
            entry("いろいろ", "色色", ADVERB, 7181),
            entry("いろいろ", "色々", ADVERB, 2170),
            entry("りんりん", "鈴鈴", NAME, 6485),
            // In two classes.
            entry("くろぐろ", "黒黒", ADVERB, 6235),
            entry("くろぐろ", "黒黒", 0, 7000),
        ];
        let flags = [0, 0, class::PROPER];
        let added = iteration_mark_spellings(&entries, &flags);
        let found: Vec<(&str, &str, u16, i16)> = added
            .iter()
            .map(|e| (e.reading.as_str(), e.surface.as_str(), e.left_id, e.cost))
            .collect();
        assert_eq!(
            found,
            [
                ("あかあか", "赤々", ADVERB, 6428),
                ("くろぐろ", "黒々", ADVERB, 6234),
                ("くろぐろ", "黒々", 0, 6999),
            ]
        );
        // A source that says nothing about its classes: names are not known.
        assert_eq!(iteration_mark_spellings(&entries, &[]).len(), 4);
    }

    #[test]
    fn voicing_table() {
        assert_eq!(voiced('か'), Some('が'));
        assert_eq!(voiced('と'), Some('ど'));
        assert_eq!(voiced('は'), Some('ば'));
        assert_eq!(voiced('ほ'), Some('ぼ'));
        assert_eq!(voiced('が'), None);
        assert_eq!(voiced('あ'), None);
    }
}
