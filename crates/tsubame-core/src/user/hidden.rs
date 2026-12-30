//! What the user took off the suggestions: words the dictionaries would go
//! on offering, kept so that they are not offered again.
//!
//! # What is kept
//!
//! Pairs of *(reading, text)*, in the order they were taken off, and nothing
//! else. Only pairs that the system dictionary or the user dictionary offers
//! ([`super::UserData::forget_suggestion`] makes sure of it): a sentence the
//! user wrote comes from the input history alone, is gone once it is removed
//! there, and is never put on this list.
//!
//! The list is about suggestions. Conversions never read it: what takes a
//! word out of those too is an entry of the user dictionary (`抑制単語`).
//!
//! # What it hides
//!
//! The list on screen shows texts, not readings, and `日本` may stand in it
//! for `にほん` and for `にっぽん`. So while the user types the beginning of
//! the reading of a pair, its text is not offered, whichever reading or
//! source it would come with ([`Hidden::hides`]). Otherwise the text just
//! taken off would be back with the next key.
//!
//! Committing a text again brings it back ([`Hidden::show`]).
//!
//! # Size and cost
//!
//! At most [`MAX_ENTRIES`] pairs of at most [`MAX_BYTES`] together; beyond
//! that the ones taken off first are offered again. The pairs are found by
//! their text, so a key asks one question per word it is about to offer,
//! each answered by a hash, however long the list is.

use std::collections::HashMap;
use std::fmt;

use super::dictionary::MAX_FIELD_BYTES;
use super::history::{HistoryFileError, checked_lines, checksum_line};

/// Most (reading, text) pairs kept.
pub const MAX_ENTRIES: usize = 1000;
/// Most bytes of all pairs together, as [`Hidden::list`] writes them: what
/// the engine host can say in one message.
pub const MAX_BYTES: usize = 48 * 1024;
/// Largest file that is read, in bytes.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

/// First line of the file.
const HEADER: &str = "#tsubame-hidden\t1";

/// A reading of a hidden text, and its place in the order of hiding.
#[derive(Clone, PartialEq, Eq)]
struct Reading {
    reading: String,
    order: u64,
}

/// What the user took off the suggestions. See the module documentation.
#[derive(Clone, Default)]
pub struct Hidden {
    texts: HashMap<String, Vec<Reading>>,
    len: usize,
    /// Bytes of the pairs, as [`Hidden::list`] writes them.
    bytes: usize,
    /// The order of the next pair.
    next: u64,
    /// Set while an older list, on disk, is still to be read
    /// ([`Hidden::expect_older`]): the pairs offered again meanwhile.
    shown: Option<Vec<(String, String)>>,
}

/// What the user took off: sizes only.
impl fmt::Debug for Hidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hidden")
            .field("entries", &self.len)
            .field("bytes", &self.bytes)
            .finish()
    }
}

/// The bytes of a pair in [`Hidden::list`]: the two, a tab and a line end.
fn size(reading: &str, text: &str) -> usize {
    reading.len() + text.len() + 2
}

/// Whether a pair can be kept.
fn can_keep(reading: &str, text: &str) -> bool {
    [reading, text].into_iter().all(|field| {
        !field.is_empty() && field.len() <= MAX_FIELD_BYTES && !field.chars().any(char::is_control)
    })
}

impl Hidden {
    /// Number of pairs kept.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing is kept.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether `text` is not to be offered after `typed`, the beginning of
    /// a reading.
    pub fn hides(&self, typed: &str, text: &str) -> bool {
        self.len > 0
            && self
                .texts
                .get(text)
                .is_some_and(|readings| readings.iter().any(|r| r.reading.starts_with(typed)))
    }

    /// Whether a commit of `text` may change the list ([`Hidden::show`]).
    pub(crate) fn concerns(&self, text: &str) -> bool {
        self.shown.is_some() || self.texts.contains_key(text)
    }

    /// Whether this very pair is kept.
    pub fn has(&self, reading: &str, text: &str) -> bool {
        self.texts
            .get(text)
            .is_some_and(|readings| readings.iter().any(|r| r.reading == reading))
    }

    /// Takes `text` for `reading` off the suggestions. Returns whether it is
    /// off now: not if the pair cannot be kept (empty, too long, control
    /// characters).
    pub(crate) fn hide(&mut self, reading: &str, text: &str) -> bool {
        if !can_keep(reading, text) {
            return false;
        }
        if self.has(reading, text) {
            return true;
        }
        self.texts
            .entry(text.to_string())
            .or_default()
            .push(Reading {
                reading: reading.to_string(),
                order: self.next,
            });
        self.next += 1;
        self.len += 1;
        self.bytes += size(reading, text);
        self.trim();
        true
    }

    /// Takes one pair off the list. Returns whether it was there.
    pub(crate) fn remove(&mut self, reading: &str, text: &str) -> bool {
        if let Some(shown) = &mut self.shown {
            shown.push((reading.to_string(), text.to_string()));
        }
        let Some(readings) = self.texts.get_mut(text) else {
            return false;
        };
        let Some(at) = readings.iter().position(|r| r.reading == reading) else {
            return false;
        };
        readings.remove(at);
        if readings.is_empty() {
            self.texts.remove(text);
        }
        self.len -= 1;
        self.bytes -= size(reading, text);
        true
    }

    /// The user committed `text` for `reading`: it may be offered again.
    /// Takes the pairs off the list that would keep it from being offered
    /// somewhere on the way to `reading` ([`Hidden::hides`]): those of the
    /// text whose reading begins with the same kana. Returns their readings.
    pub(crate) fn show(&mut self, reading: &str, text: &str) -> Vec<String> {
        let first = reading.chars().next();
        let shown: Vec<String> = self
            .texts
            .get(text)
            .into_iter()
            .flatten()
            .filter(|r| r.reading.chars().next() == first)
            .map(|r| r.reading.clone())
            .collect();
        if shown.is_empty() {
            // One that is not read yet may have it.
            self.remove(reading, text);
        }
        for reading in &shown {
            self.remove(reading, text);
        }
        shown
    }

    /// Forgets everything: all of it may be offered again.
    pub fn clear(&mut self) {
        *self = Hidden::default();
    }

    /// Every pair, as (reading, text), the last taken off first: for the
    /// list a user reads and puts back from.
    pub fn pairs(&self) -> Vec<(&str, &str)> {
        let mut pairs: Vec<(u64, &str, &str)> = self
            .texts
            .iter()
            .flat_map(|(text, readings)| {
                readings
                    .iter()
                    .map(move |r| (r.order, r.reading.as_str(), text.as_str()))
            })
            .collect();
        pairs.sort_unstable_by_key(|&(order, ..)| std::cmp::Reverse(order));
        pairs
            .into_iter()
            .map(|(_, reading, text)| (reading, text))
            .collect()
    }

    /// The pairs as text, `reading <TAB> text` a line, the last taken off
    /// first. At most [`MAX_BYTES`] long.
    pub fn list(&self) -> String {
        let mut out = String::with_capacity(self.bytes);
        for (reading, text) in self.pairs() {
            out.push_str(reading);
            out.push('\t');
            out.push_str(text);
            out.push('\n');
        }
        out
    }

    /// Whether there is an older list that cannot be read yet: until it is
    /// given to [`Hidden::put_on`], what is offered again is remembered, to
    /// be taken off that one too.
    pub(crate) fn expect_older(&mut self, expected: bool) {
        self.shown = expected.then(Vec::new);
    }

    /// Continues `older` with this list, which was begun while `older` could
    /// not be read. Without [`Hidden::expect_older`], or cleared since,
    /// `older` is not used.
    pub(crate) fn put_on(&mut self, mut older: Hidden) {
        let Some(shown) = self.shown.take() else {
            return;
        };
        for (reading, text) in shown {
            older.show(&reading, &text);
        }
        for (reading, text) in self.pairs().into_iter().rev() {
            older.hide(reading, text);
        }
        *self = older;
    }

    /// Drops the pairs taken off first until the rest is within the limits.
    fn trim(&mut self) {
        if self.len <= MAX_ENTRIES && self.bytes <= MAX_BYTES {
            return;
        }
        let pairs: Vec<(String, String)> = self
            .pairs()
            .into_iter()
            .map(|(reading, text)| (reading.to_string(), text.to_string()))
            .collect();
        for (reading, text) in pairs.iter().rev() {
            if self.len <= MAX_ENTRIES && self.bytes <= MAX_BYTES {
                break;
            }
            self.remove(reading, text);
        }
    }

    /// The list as a file, in the manner of the history's
    /// ([`super::history::History::file`]): text, the first taken off first,
    /// with a count and a checksum at the end.
    ///
    /// ```text
    /// #tsubame-hidden <TAB> 1
    /// <reading> <TAB> <text>
    /// …
    /// #end <TAB> <number of pairs> <TAB> <FNV-1a 64 of everything before this line, hex>
    /// ```
    pub fn file(&self) -> String {
        let mut out = String::with_capacity(self.bytes + 64);
        out.push_str(HEADER);
        out.push('\n');
        for (reading, text) in self.pairs().into_iter().rev() {
            out.push_str(reading);
            out.push('\t');
            out.push_str(text);
            out.push('\n');
        }
        checksum_line(&mut out, self.len);
        out
    }

    /// Reads such a file. Strict: a file is used whole or not at all.
    pub fn parse(text: &str) -> Result<Hidden, HistoryFileError> {
        if text.len() > MAX_FILE_BYTES {
            return Err(HistoryFileError::TooLarge);
        }
        let (lines, count) = checked_lines(text, HEADER)?;
        let mut hidden = Hidden::default();
        let mut lines_read = 0usize;
        for line in lines.lines() {
            let Some((reading, text)) = line.split_once('\t') else {
                return Err(HistoryFileError::InvalidLine);
            };
            if !hidden.hide(reading, text) {
                return Err(HistoryFileError::InvalidLine);
            }
            lines_read += 1;
        }
        if lines_read != count {
            return Err(HistoryFileError::Damaged);
        }
        Ok(hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(pairs: &[(&str, &str)]) -> Hidden {
        let mut hidden = Hidden::default();
        for (reading, text) in pairs {
            assert!(hidden.hide(reading, text));
        }
        hidden
    }

    #[test]
    fn a_text_is_hidden_on_the_way_to_its_reading() {
        let hidden = of(&[("にほん", "日本")]);
        for typed in ["に", "にほ", "にほん"] {
            assert!(hidden.hides(typed, "日本"), "{typed}");
        }
        // Past the reading, on the way to another one, and for another text.
        for typed in ["にほんご", "にっ", "ひ"] {
            assert!(!hidden.hides(typed, "日本"), "{typed}");
        }
        assert!(!hidden.hides("にほ", "日本語"));
        assert!(!Hidden::default().hides("に", "日本"));
    }

    #[test]
    fn a_text_committed_again_is_shown_again() {
        let mut hidden = of(&[
            ("にほん", "日本"),
            ("にっぽん", "日本"),
            ("やまと", "日本"),
            ("にほんご", "日本語"),
        ]);
        // Each of the first two would keep `日本` from being offered at `に`.
        let mut shown = hidden.show("にほん", "日本");
        shown.sort();
        assert_eq!(shown, ["にっぽん", "にほん"]);
        assert!(!hidden.hides("に", "日本"));
        // The other reading, and the other text, are other words.
        assert!(hidden.hides("や", "日本") && hidden.hides("に", "日本語"));
        assert_eq!(hidden.len(), 2);
        assert!(hidden.show("にほん", "日本").is_empty());
    }

    #[test]
    fn the_list_is_the_last_first_and_the_file_the_first_first() {
        let mut hidden = of(&[("とうきょう", "東京"), ("きょうと", "京都")]);
        // Taken off already: it keeps its place.
        assert!(hidden.hide("とうきょう", "東京"));
        assert_eq!(hidden.list(), "きょうと\t京都\nとうきょう\t東京\n");
        assert_eq!(hidden.list().len(), hidden.bytes);
        let file = hidden.file();
        assert!(
            file.starts_with("#tsubame-hidden\t1\nとうきょう\t東京\nきょうと\t京都\n#end\t2\t")
        );
        let again = Hidden::parse(&file).unwrap();
        assert_eq!(again.list(), hidden.list());
        assert_eq!(again.file(), file);
        assert!(hidden.remove("とうきょう", "東京"));
        assert!(!hidden.remove("とうきょう", "東京"));
        assert_eq!(hidden.list().len(), hidden.bytes);
        assert_eq!(Hidden::parse(&Hidden::default().file()).unwrap().len(), 0);
    }

    #[test]
    fn a_file_that_was_cut_or_changed_is_not_used() {
        let file = of(&[("とうきょう", "東京"), ("きょうと", "京都")]).file();
        for end in 0..file.len() {
            if file.is_char_boundary(end) {
                assert!(Hidden::parse(&file[..end]).is_err(), "cut at {end}");
            }
        }
        assert!(Hidden::parse(&file.replace("京都", "京部")).is_err());
        assert_eq!(
            Hidden::parse("#tsubame-history\t1\n#clock\t0\n").err(),
            Some(HistoryFileError::NotAHistoryFile)
        );
        let sealed = |body: &str, count| {
            let mut file = format!("{HEADER}\n{body}");
            checksum_line(&mut file, count);
            Hidden::parse(&file).err()
        };
        assert_eq!(sealed("きょうと\t京都\n", 1), None);
        assert_eq!(
            sealed("きょうと\t京都\n", 2),
            Some(HistoryFileError::Damaged)
        );
        for line in ["きょうと\n", "\t京都\n", "きょうと\t京\t都\n", "\n"] {
            assert_eq!(
                sealed(line, 1),
                Some(HistoryFileError::InvalidLine),
                "{line:?}"
            );
        }
        let long = "あ".repeat(MAX_FIELD_BYTES / 3 + 1);
        assert_eq!(
            sealed(&format!("{long}\t長\n"), 1),
            Some(HistoryFileError::InvalidLine)
        );
        assert_eq!(
            Hidden::parse(&"x".repeat(MAX_FILE_BYTES + 1)).err(),
            Some(HistoryFileError::TooLarge)
        );
    }

    #[test]
    fn the_oldest_make_room() {
        let mut hidden = Hidden::default();
        for n in 0..MAX_ENTRIES + 5 {
            assert!(hidden.hide(&format!("よみ{n}"), "語"));
        }
        assert_eq!(hidden.len(), MAX_ENTRIES);
        assert!(!hidden.has("よみ4", "語") && hidden.has("よみ5", "語"));
        // By size too: the whole list always fits its limit.
        let long = "あ".repeat(MAX_FIELD_BYTES / 3 - 2);
        for n in 0..200 {
            assert!(hidden.hide(&format!("{long}{n}"), &long));
        }
        assert!(hidden.list().len() <= MAX_BYTES);
        assert_eq!(hidden.list().len(), hidden.bytes);
        assert!(hidden.has(&format!("{long}199"), &long));
        assert_eq!(Hidden::parse(&hidden.file()).unwrap().len(), hidden.len());
    }

    #[test]
    fn an_older_list_goes_under_what_was_taken_off_meanwhile() {
        let older = || of(&[("とうきょう", "東京"), ("きょうと", "京都")]);
        let mut hidden = Hidden::default();
        hidden.expect_older(true);
        assert!(hidden.hide("にほん", "日本"));
        // Committed again before the older list, which has it, was read.
        assert!(hidden.show("きょうと", "京都").is_empty());
        hidden.put_on(older());
        assert_eq!(hidden.list(), "にほん\t日本\nとうきょう\t東京\n");
        // Cleared meanwhile, or not expected: it is not used.
        hidden.expect_older(true);
        hidden.clear();
        hidden.put_on(older());
        assert!(hidden.is_empty());
    }

    #[test]
    fn debug_output_has_no_text() {
        let printed = format!("{:?}", of(&[("ひみつ", "秘密")]));
        assert!(!printed.contains("ひみつ") && !printed.contains("秘密"));
    }
}
