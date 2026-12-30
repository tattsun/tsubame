//! The input history: what the user committed, kept so that it can be
//! suggested while they type it again.
//!
//! # What is kept
//!
//! Pairs of *(reading, text)*: a whole commit, and each phrase (文節) of a
//! commit that has more than one, as the converter split it. With each pair
//! a **weight** and the commit at which it was last used. Nothing else: no
//! times of day, no application, no neighbouring text.
//!
//! Unlike the learning data ([`super::learning`]) this *is* what the user
//! wrote: a commit of `お世話になっております` is kept as that text. That is
//! why it is a store of its own, with its own file, its own switch on the
//! command line and its own way to delete one entry, and why it obeys every
//! rule of the learning data on top: nothing is recorded or shown while
//! learning is off or in a place the caller has marked as private (password
//! fields and, on Windows, private windows), and clearing what was learned
//! clears it too.
//!
//! # Ranking: recency and frequency
//!
//! A use adds one to the weight; the weight halves every
//! [`HALF_LIFE`] commits after the pair was last used. A phrase typed every
//! day therefore stays at the top; one typed ten times a year ago falls
//! behind one typed twice this morning. Ties go to the more recent.
//!
//! # Size
//!
//! At most [`MAX_ENTRIES`] pairs. Beyond that the lightest, after fading, are
//! dropped (among equally light ones the least recently used), a few hundred
//! at a time so that dropping is rare. Nothing is dropped for its age alone:
//! a phrase typed once a season stays until the store is full.
//!
//! # Cost
//!
//! The pairs are ordered by reading, so the pairs that begin with what was
//! typed are one range of that order: a lookup costs a logarithmic search
//! and a walk over the matches, no more. A recording costs the same.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::ops::{Bound, Range};

use super::long_number::long_numbers;

/// Most (reading, text) pairs kept.
pub const MAX_ENTRIES: usize = 10_000;
/// Longest reading or text of a pair, in bytes. Longer commits are not
/// kept (their phrases are).
pub const MAX_FIELD_BYTES: usize = 192;
/// Largest history file that is read, in bytes.
pub const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
/// Commits after which an unused pair counts half.
pub const HALF_LIFE: u32 = 1000;

/// Slack above [`MAX_ENTRIES`] before the lightest are dropped.
const SLACK: usize = MAX_ENTRIES / 32;
/// A use, in the fixed-point unit weights are kept in.
const USE: u32 = 1000;

/// First line of a history file.
const HEADER: &str = "#tsubame-history\t1";

/// One remembered pair.
#[derive(Clone, PartialEq, Eq)]
struct Item {
    text: String,
    /// Uses, in thousandths, as of `used`.
    weight: u32,
    /// The commit clock at the last use.
    used: u32,
}

impl Item {
    /// The weight after fading for the commits since the last use.
    fn effective(&self, clock: u32) -> u32 {
        let age = clock.saturating_sub(self.used);
        if age == 0 {
            return self.weight;
        }
        let factor = 0.5f64.powf(f64::from(age) / f64::from(HALF_LIFE));
        (f64::from(self.weight) * factor) as u32
    }
}

/// A pair that begins with what was typed, as [`History::predict`] finds
/// it.
#[derive(Clone, PartialEq, Eq)]
pub struct Found {
    /// The whole reading of the pair.
    pub reading: String,
    /// What was committed for it.
    pub text: String,
    /// Its weight after fading, in thousandths of a use.
    pub weight: u32,
    /// The commit at which it was last used.
    pub used: u32,
}

/// The text is what the user wrote: its size only.
impl fmt::Debug for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Found")
            .field("reading_bytes", &self.reading.len())
            .field("text_bytes", &self.text.len())
            .field("weight", &self.weight)
            .field("used", &self.used)
            .finish()
    }
}

/// What one recording changed, so that it can be taken back.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Recorded {
    reading: String,
    text: String,
    /// The pair as it was before, `None` if it was new.
    before: Option<(u32, u32)>,
    /// The readings of the text that the recording put back among the
    /// suggestions ([`super::hidden::Hidden::show`]).
    pub(super) shown: Vec<String>,
}

impl Recorded {
    /// The reading recorded.
    pub(super) fn reading(&self) -> &str {
        &self.reading
    }

    /// The text recorded.
    pub(super) fn text(&self) -> &str {
        &self.text
    }
}

/// The input history. See the module documentation.
#[derive(Default)]
pub struct History {
    items: BTreeMap<String, Vec<Item>>,
    len: usize,
    /// Commits recorded.
    clock: u32,
    /// Set while an older history, on disk, is still to be read
    /// ([`History::expect_older`]): the pairs forgotten meanwhile.
    forgotten: Option<Vec<(String, String)>>,
}

impl fmt::Debug for History {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("History")
            .field("entries", &self.len)
            .field("clock", &self.clock)
            .finish()
    }
}

/// Whether a pair can be kept.
pub(crate) fn can_keep(reading: &str, text: &str) -> bool {
    !reading.is_empty()
        && !text.is_empty()
        && reading.len() <= MAX_FIELD_BYTES
        && text.len() <= MAX_FIELD_BYTES
        && !reading.chars().any(char::is_control)
        && !text.chars().any(char::is_control)
}

impl History {
    /// Number of pairs kept.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether nothing is kept.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Commits recorded so far.
    pub fn clock(&self) -> u32 {
        self.clock
    }

    /// Counts one commit. Pairs recorded after this are used "now".
    pub(crate) fn tick(&mut self) {
        self.clock = self.clock.saturating_add(1);
    }

    /// Records one use of `text` for `reading`. `None` if the pair cannot
    /// be kept (empty, too long, control characters).
    pub(crate) fn record(&mut self, reading: &str, text: &str) -> Option<Recorded> {
        if !can_keep(reading, text) {
            return None;
        }
        let clock = self.clock;
        let items = self.items.entry(reading.to_string()).or_default();
        let before = match items.iter_mut().find(|item| item.text == text) {
            Some(item) => {
                let before = (item.weight, item.used);
                item.weight = item.effective(clock).saturating_add(USE);
                item.used = clock;
                Some(before)
            }
            None => {
                items.push(Item {
                    text: text.to_string(),
                    weight: USE,
                    used: clock,
                });
                self.len += 1;
                None
            }
        };
        if self.len > MAX_ENTRIES + SLACK {
            self.trim(MAX_ENTRIES);
        }
        Some(Recorded {
            reading: reading.to_string(),
            text: text.to_string(),
            before,
            shown: Vec::new(),
        })
    }

    /// Takes recordings back, the last first. A pair dropped in the
    /// meantime stays dropped.
    pub(crate) fn revert(&mut self, recorded: &[Recorded]) {
        for change in recorded.iter().rev() {
            let Some(items) = self.items.get_mut(&change.reading) else {
                continue;
            };
            let Some(at) = items.iter().position(|item| item.text == change.text) else {
                continue;
            };
            match change.before {
                Some((weight, used)) => {
                    items[at].weight = weight;
                    items[at].used = used;
                }
                // New then, and since then used by others or found in an
                // older history: only this use goes.
                None if items[at].weight > USE => items[at].weight -= USE,
                None => {
                    items.remove(at);
                    self.len -= 1;
                    if items.is_empty() {
                        self.items.remove(&change.reading);
                    }
                }
            }
        }
    }

    /// Forgets `text` for `reading`. Returns how many pairs went (0 or 1).
    pub fn forget(&mut self, reading: &str, text: &str) -> usize {
        if let Some(forgotten) = &mut self.forgotten {
            forgotten.push((reading.to_string(), text.to_string()));
        }
        let Some(items) = self.items.get_mut(reading) else {
            return 0;
        };
        let before = items.len();
        items.retain(|item| item.text != text);
        let removed = before - items.len();
        if items.is_empty() {
            self.items.remove(reading);
        }
        self.len -= removed;
        removed
    }

    /// Every pair, as (reading, text, the commit at its last use), in
    /// reading order: for the list a user reads and deletes from
    /// ([`super::UserData::history_entries`]).
    pub(crate) fn pairs(&self) -> impl Iterator<Item = (&str, &str, u32)> {
        self.items.iter().flat_map(|(reading, items)| {
            items
                .iter()
                .map(move |item| (reading.as_str(), item.text.as_str(), item.used))
        })
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        // Drop the text, not just the map.
        self.items = BTreeMap::new();
        self.len = 0;
        self.clock = 0;
        self.forgotten = None;
    }

    /// Whether there is an older history that cannot be read yet: until it
    /// is given to [`History::put_on`], what is forgotten here is
    /// remembered, to be forgotten there too.
    pub(crate) fn expect_older(&mut self, expected: bool) {
        self.forgotten = expected.then(Vec::new);
    }

    /// Continues `older` with this history, which was begun while `older`
    /// could not be read, as if everything had been recorded in one.
    /// Without [`History::expect_older`], or cleared since, there is nothing
    /// to continue: `older` is not used.
    pub(crate) fn put_on(&mut self, mut older: History) {
        let Some(forgotten) = self.forgotten.take() else {
            return;
        };
        for (reading, text) in forgotten {
            older.forget(&reading, &text);
        }
        let newer = std::mem::replace(self, older);
        let before = self.clock;
        self.clock = before.saturating_add(newer.clock);
        for (reading, items) in newer.items {
            let known = self.items.entry(reading).or_default();
            for mut item in items {
                item.used = before.saturating_add(item.used);
                match known.iter_mut().find(|old| old.text == item.text) {
                    Some(old) => {
                        item.weight = item.weight.saturating_add(old.effective(item.used));
                        *old = item;
                    }
                    None => {
                        known.push(item);
                        self.len += 1;
                    }
                }
            }
        }
        if self.len > MAX_ENTRIES + SLACK {
            self.trim(MAX_ENTRIES);
        }
    }

    /// The pairs whose reading begins with `prefix`, heaviest first, at most
    /// `n`. With `next`, only those whose reading goes on after `prefix` with
    /// one of these characters, so not one whose reading is `prefix` itself.
    pub fn predict(&self, prefix: &str, next: Option<&[char]>, n: usize) -> Vec<Found> {
        self.predict_if(prefix, next, n, |_| true)
    }

    /// [`History::predict`], of the pairs whose text `wanted` takes.
    pub fn predict_if(
        &self,
        prefix: &str,
        next: Option<&[char]>,
        n: usize,
        wanted: impl Fn(&str) -> bool,
    ) -> Vec<Found> {
        if n == 0 || prefix.is_empty() {
            return Vec::new();
        }
        let clock = self.clock;
        let mut found: Vec<Found> = Vec::new();
        let range = self
            .items
            .range::<str, _>((Bound::Included(prefix), Bound::Unbounded));
        for (reading, items) in range {
            let Some(rest) = reading.strip_prefix(prefix) else {
                break;
            };
            if let Some(next) = next
                && !rest.chars().next().is_some_and(|c| next.contains(&c))
            {
                continue;
            }
            for item in items.iter().filter(|item| wanted(&item.text)) {
                found.push(Found {
                    reading: reading.clone(),
                    text: item.text.clone(),
                    weight: item.effective(clock),
                    used: item.used,
                });
            }
        }
        found.sort_by(|a, b| {
            b.weight
                .cmp(&a.weight)
                .then(b.used.cmp(&a.used))
                .then_with(|| a.reading.len().cmp(&b.reading.len()))
                .then_with(|| a.text.cmp(&b.text))
        });
        found.truncate(n);
        found
    }

    /// Drops what no commit records any more: pairs with a number of more
    /// than eight digits ([`super::long_number`]). Versions up to 0.5.2 kept
    /// one that is written in groups (`090-1234-5678`), and its groups as
    /// phrases of their own: they go too, as long as nothing else has used
    /// them since. Returns how many pairs went.
    pub(crate) fn drop_long_numbers(&mut self) -> usize {
        // The readings, and the texts, that have such a number, by the
        // commit that used them last.
        type Written = HashMap<u32, Vec<(String, Vec<Range<usize>>)>>;
        let mut with_number: [Written; 2] = Default::default();
        for (reading, text, used) in self.pairs() {
            for (written, seen) in [reading, text].into_iter().zip(&mut with_number) {
                let numbers = long_numbers(written);
                if !numbers.is_empty() {
                    let commit = seen.entry(used).or_default();
                    commit.push((written.to_string(), numbers));
                }
            }
        }
        // Whether `part` is one of those, or was a phrase of one that has a
        // piece of the number in it.
        let of_number = |seen: &Written, used: u32, part: &str| {
            seen.get(&used)
                .into_iter()
                .flatten()
                .any(|(whole, numbers)| {
                    whole.match_indices(part).any(|(at, _)| {
                        let end = at + part.len();
                        numbers
                            .iter()
                            .any(|number| number.start < end && at < number.end)
                    })
                })
        };
        let before = self.len;
        let mut len = 0;
        self.items.retain(|reading, items| {
            items.retain(|item| {
                !of_number(&with_number[0], item.used, reading)
                    && !of_number(&with_number[1], item.used, &item.text)
            });
            len += items.len();
            !items.is_empty()
        });
        self.len = len;
        before - len
    }

    /// Drops the lightest pairs until at most `keep` are left: among equally
    /// light ones the least recently used, and among those (the phrases of
    /// one commit) the last in reading order.
    fn trim(&mut self, keep: usize) {
        if self.len <= keep {
            return;
        }
        let clock = self.clock;
        let rank = |item: &Item| (item.effective(clock), item.used);
        let mut ranks: Vec<(u32, u32)> = self.items.values().flatten().map(rank).collect();
        // The first `keep` stay; the next is the best that goes. Of the
        // pairs that rank just as it does, as many stay as there is room
        // for.
        let (stay, &mut best_out, _) = ranks.select_nth_unstable_by(keep, |a, b| b.cmp(a));
        let mut room = stay.iter().filter(|&&rank| rank == best_out).count();
        self.items.retain(|_, items| {
            items.retain(|item| match rank(item).cmp(&best_out) {
                Ordering::Greater => true,
                Ordering::Equal if room > 0 => {
                    room -= 1;
                    true
                }
                _ => false,
            });
            !items.is_empty()
        });
        self.len = keep;
    }

    /// The history as a file.
    ///
    /// Text, one pair per line, so that a user can read what the input
    /// method keeps about them:
    ///
    /// ```text
    /// #tsubame-history <TAB> 1
    /// #clock <TAB> <commits recorded>
    /// <reading> <TAB> <text> <TAB> <weight in thousandths> <TAB> <clock at last use>
    /// …
    /// #end <TAB> <number of pairs> <TAB> <FNV-1a 64 of everything before this line, hex>
    /// ```
    ///
    /// As with the learning file, a file that was cut short or altered is
    /// not used at all.
    pub fn file(&self) -> String {
        use fmt::Write as _;
        let mut out = String::with_capacity(64 * self.len + 64);
        let _ = writeln!(out, "{HEADER}");
        let _ = writeln!(out, "#clock\t{}", self.clock);
        let mut count = 0usize;
        for (reading, items) in &self.items {
            for item in items {
                let _ = writeln!(
                    out,
                    "{reading}\t{}\t{}\t{}",
                    item.text, item.weight, item.used
                );
                count += 1;
            }
        }
        checksum_line(&mut out, count);
        out
    }

    /// Reads a history file. Strict: a file is used whole or not at all.
    pub fn parse(text: &str) -> Result<History, HistoryFileError> {
        if text.len() > MAX_FILE_BYTES {
            return Err(HistoryFileError::TooLarge);
        }
        let (body, count) = checked_lines(text, HEADER)?;
        let mut lines = body.lines();
        let clock = match lines.next().and_then(|line| line.strip_prefix("#clock\t")) {
            Some(clock) => clock
                .parse::<u32>()
                .map_err(|_| HistoryFileError::InvalidLine)?,
            None => return Err(HistoryFileError::InvalidLine),
        };
        let mut history = History {
            clock,
            ..History::default()
        };
        let mut lines_read = 0usize;
        for line in lines {
            let mut fields = line.split('\t');
            let (Some(reading), Some(text), Some(weight), Some(used), None) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                return Err(HistoryFileError::InvalidLine);
            };
            let (Ok(weight), Ok(used)) = (weight.parse::<u32>(), used.parse::<u32>()) else {
                return Err(HistoryFileError::InvalidLine);
            };
            if !can_keep(reading, text) || used > clock {
                return Err(HistoryFileError::InvalidLine);
            }
            lines_read += 1;
            let items = history.items.entry(reading.to_string()).or_default();
            // A file with the same pair twice is not one this code wrote;
            // the first line counts.
            if items.iter().all(|item| item.text != text) {
                items.push(Item {
                    text: text.to_string(),
                    weight,
                    used,
                });
                history.len += 1;
            }
        }
        if lines_read != count {
            return Err(HistoryFileError::Damaged);
        }
        if history.len > MAX_ENTRIES {
            history.trim(MAX_ENTRIES);
        }
        Ok(history)
    }
}

/// Ends a file whose text so far is `out` and holds `count` pairs: with the
/// line [`checked_lines`] looks for.
pub(super) fn checksum_line(out: &mut String, count: usize) {
    use fmt::Write as _;
    let checksum = crate::dict::fnv1a64(out.as_bytes());
    let _ = writeln!(out, "#end\t{count}\t{checksum:016x}");
}

/// The lines of a file between its first, `header`, and its last, and the
/// number of pairs the last says there are. The last line also has the
/// checksum of all before it: a file that was cut short or altered is
/// [`HistoryFileError::Damaged`].
pub(super) fn checked_lines<'a>(
    text: &'a str,
    header: &str,
) -> Result<(&'a str, usize), HistoryFileError> {
    if !text
        .strip_prefix(header)
        .is_some_and(|rest| rest.starts_with('\n'))
    {
        return Err(HistoryFileError::NotAHistoryFile);
    }
    let body_end = match text.strip_suffix('\n').and_then(|t| t.rfind('\n')) {
        Some(at) => at + 1,
        None => return Err(HistoryFileError::Damaged),
    };
    let (body, end_line) = text.split_at(body_end);
    let mut end = end_line.trim_end_matches('\n').split('\t');
    let (Some("#end"), Some(count), Some(checksum), None) =
        (end.next(), end.next(), end.next(), end.next())
    else {
        return Err(HistoryFileError::Damaged);
    };
    let (Ok(count), Ok(checksum)) = (count.parse::<usize>(), u64::from_str_radix(checksum, 16))
    else {
        return Err(HistoryFileError::Damaged);
    };
    if checksum != crate::dict::fnv1a64(body.as_bytes()) {
        return Err(HistoryFileError::Damaged);
    }
    Ok((&body[header.len() + 1..], count))
}

/// Why a history file, or the file of what the user took off the
/// suggestions ([`super::hidden`]), was not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryFileError {
    /// Not a file of the kind, of a version this build reads.
    NotAHistoryFile,
    /// The end marker is missing or does not match the contents: the file
    /// was cut short or altered.
    Damaged,
    /// A line does not have the form the format requires.
    InvalidLine,
    /// The file is larger than [`MAX_FILE_BYTES`].
    TooLarge,
}

impl fmt::Display for HistoryFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HistoryFileError::NotAHistoryFile => "not a file of the kind",
            HistoryFileError::Damaged => "the history file is incomplete or was altered",
            HistoryFileError::InvalidLine => "the history file has a malformed line",
            HistoryFileError::TooLarge => "the history file is too large",
        })
    }
}

impl std::error::Error for HistoryFileError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(found: &[Found]) -> Vec<&str> {
        found.iter().map(|f| f.text.as_str()).collect()
    }

    #[test]
    fn prefixes_find_what_was_committed() {
        let mut h = History::default();
        h.tick();
        h.record("おせわになっております", "お世話になっております");
        h.tick();
        h.record("おせわ", "お世話");
        h.record("おせち", "おせち");
        h.record("あした", "明日");
        assert_eq!(h.len(), 4);
        assert_eq!(
            texts(&h.predict("おせ", None, 10)),
            ["おせち", "お世話", "お世話になっております"],
            "the newer first at equal weight, then the shorter, then by text"
        );
        assert_eq!(
            texts(&h.predict("おせわに", None, 10)),
            ["お世話になっております"]
        );
        assert!(h.predict("か", None, 10).is_empty());
        assert!(h.predict("", None, 10).is_empty(), "nothing typed, nothing");
        assert_eq!(h.predict("おせ", None, 1).len(), 1);
        // Only what continues with a kana the pending keys can still make.
        assert_eq!(texts(&h.predict("おせ", Some(&['ち']), 10)), ["おせち"]);
        assert!(h.predict("おせわ", Some(&['か']), 10).is_empty());
    }

    #[test]
    fn frequency_and_recency_rank() {
        let mut h = History::default();
        for _ in 0..3 {
            h.tick();
            h.record("かいぎ", "会議");
        }
        h.tick();
        h.record("かいぎ", "怪奇");
        assert_eq!(texts(&h.predict("かい", None, 2)), ["会議", "怪奇"]);
        // Much later, the old favourite has faded below a fresh use.
        for _ in 0..3 * HALF_LIFE {
            h.tick();
        }
        h.record("かいぎ", "怪奇");
        assert_eq!(texts(&h.predict("かい", None, 2)), ["怪奇", "会議"]);
    }

    #[test]
    fn recordings_are_taken_back_exactly() {
        let mut h = History::default();
        h.tick();
        h.record("あした", "明日");
        let before = h.file();
        h.tick();
        let changes: Vec<Recorded> = [("あした", "明日"), ("あしたは", "明日は")]
            .iter()
            .filter_map(|(r, t)| h.record(r, t))
            .collect();
        assert_eq!(h.len(), 2);
        h.revert(&changes);
        assert_eq!(h.len(), 1);
        // The clock moved; the pairs are as they were.
        assert_eq!(before.lines().nth(2), h.file().lines().nth(2));
    }

    #[test]
    fn forgetting_and_clearing() {
        let mut h = History::default();
        h.record("あした", "明日");
        h.record("あした", "あした");
        assert_eq!(h.forget("あした", "明日"), 1);
        assert_eq!(h.forget("あした", "明日"), 0);
        assert_eq!(texts(&h.predict("あ", None, 5)), ["あした"]);
        h.clear();
        assert!(h.is_empty());
        assert!(h.predict("あ", None, 5).is_empty());
    }

    #[test]
    fn the_store_is_bounded() {
        let mut h = History::default();
        for i in 0..(MAX_ENTRIES + SLACK + 1) as u32 {
            h.tick();
            h.record(&format!("よみ{i}"), &format!("読み{i}"));
            if i == 7 {
                // Used often: it survives.
                for _ in 0..5 {
                    h.record("よみ7", "読み7");
                }
            }
        }
        assert!(h.len() <= MAX_ENTRIES + SLACK);
        assert_eq!(h.len(), MAX_ENTRIES);
        assert!(texts(&h.predict("よみ7", None, 2000)).contains(&"読み7"));
        // The oldest single uses went.
        assert!(h.predict("よみ0", None, 1).is_empty());
        let last = MAX_ENTRIES + SLACK;
        assert_eq!(h.predict(&format!("よみ{last}"), None, 1).len(), 1);
        assert!(!can_keep(&"あ".repeat(MAX_FIELD_BYTES), "x"));
        assert!(h.record("", "x").is_none());
        assert!(h.record("あ", "a\nb").is_none());
    }

    /// The phrases of one commit weigh the same and were used at the same
    /// time. Where the limit falls among them, only they go.
    #[test]
    fn a_pair_used_often_outlives_the_ties_at_the_limit() {
        let mut h = History::default();
        h.tick();
        for _ in 0..5 {
            h.record("ああ", "often");
            h.record("ん", "often too");
        }
        h.record("い", "once");
        for i in 0..MAX_ENTRIES + SLACK - 2 {
            h.record(&format!("よみ{i:05}"), &format!("読み{i}"));
        }
        assert_eq!(h.len(), MAX_ENTRIES);
        assert_eq!(texts(&h.predict("ああ", None, 1)), ["often"]);
        assert_eq!(texts(&h.predict("ん", None, 1)), ["often too"]);
        assert_eq!(h.predict("よみ", None, usize::MAX).len(), MAX_ENTRIES - 3);
        assert_eq!(h.pairs().count(), h.len());

        // Where there are no ties, the lightest and oldest go.
        let mut h = History::default();
        for reading in ["あ", "い", "う", "え", "お"] {
            h.tick();
            h.record(reading, "x");
        }
        h.record("あ", "x");
        h.trim(3);
        let kept: Vec<&str> = h.pairs().map(|(reading, ..)| reading).collect();
        assert_eq!(kept, ["あ", "え", "お"]);
        h.trim(0);
        assert!(h.is_empty() && h.pairs().next().is_none());
    }

    #[test]
    fn files_round_trip_and_damage_is_refused() {
        let mut h = History::default();
        h.tick();
        h.record("あした", "明日");
        h.tick();
        h.record("あしたは", "明日は");
        h.record("あした", "明日");
        let text = h.file();
        assert!(text.starts_with("#tsubame-history\t1\n#clock\t2\n"));
        let back = History::parse(&text).unwrap();
        assert_eq!(back.file(), text);
        assert_eq!(back.len(), 2);
        for cut in 0..text.len() {
            if text.is_char_boundary(cut) {
                assert!(History::parse(&text[..cut]).is_err(), "cut at {cut}");
            }
        }
        for at in 0..text.len() {
            let mut bytes = text.clone().into_bytes();
            bytes[at] ^= 0x01;
            if let Ok(changed) = String::from_utf8(bytes) {
                assert!(History::parse(&changed).is_err(), "byte {at}");
            }
        }
        let with_body = |body: &str| {
            let mut text = format!("{HEADER}\n#clock\t5\n{body}");
            let checksum = crate::dict::fnv1a64(text.as_bytes());
            let count = body.lines().count();
            text.push_str(&format!("#end\t{count}\t{checksum:016x}\n"));
            text
        };
        assert!(History::parse(&with_body("あ\t亜\t1000\t5\n")).is_ok());
        for body in [
            "あ\t亜\t1000\n",
            "あ\t亜\t1000\t5\tx\n",
            "あ\t亜\tmany\t5\n",
            "あ\t亜\t1000\t6\n",
            "\t亜\t1000\t5\n",
            "あ\t\t1000\t5\n",
            "あ\t亜\t-1\t5\n",
        ] {
            assert_eq!(
                History::parse(&with_body(body)).err(),
                Some(HistoryFileError::InvalidLine),
                "{body:?}"
            );
        }
        assert_eq!(
            History::parse("").err(),
            Some(HistoryFileError::NotAHistoryFile)
        );
    }

    #[test]
    fn long_numbers_of_earlier_versions_are_dropped_with_their_groups() {
        let mut h = History::default();
        let mut commit = |pairs: &[(&str, &str)]| {
            h.tick();
            for (reading, text) in pairs {
                h.record(reading, text);
            }
        };
        commit(&[("1234", "1234"), ("5678", "５６７８")]);
        // As 0.5.2 recorded these: the whole, and each phrase.
        commit(&[
            ("でんわは090ー0000ー1111です", "電話は090ー0000ー1111です"),
            ("でんわは", "電話は"),
            ("090ー", "090ー"),
            ("0000ー", "0000ー"),
            ("1111です", "1111です"),
        ]);
        // Spelled in kana: only the text has the digits.
        commit(&[
            ("ぜろさんのいちにいちにのさんよんさんよん", "03-1212-3434"),
            ("さんよんさんよん", "3434"),
        ]);
        commit(&[
            ("2026ー12ー25に1234えん", "2026-12-25に1234円"),
            ("1234えん", "1234円"),
        ]);
        // A group that is used again on its own is a number like any other.
        commit(&[("0000ー", "0000ー")]);
        assert_eq!(h.drop_long_numbers(), 5);
        assert_eq!(h.len(), 6);
        let kept: Vec<&str> = h.pairs().map(|(_, text, _)| text).collect();
        assert_eq!(
            kept,
            [
                "0000ー",
                "1234",
                "1234円",
                "2026-12-25に1234円",
                "５６７８",
                "電話は"
            ]
        );
        assert_eq!(h.drop_long_numbers(), 0);
    }

    /// What is recorded while the file cannot be read yet, put on what the
    /// file has: the same as if it had been there from the start.
    #[test]
    fn a_history_read_late_is_continued() {
        let mut whole = History::default();
        let commit = |h: &mut History, pairs: &[(&str, &str)]| {
            h.tick();
            for (reading, text) in pairs {
                h.record(reading, text);
            }
        };
        let earlier: [&[(&str, &str)]; 3] = [
            &[("あした", "明日"), ("てんき", "天気")],
            &[("あした", "明日")],
            &[("あした", "あした")],
        ];
        let later: [&[(&str, &str)]; 2] = [
            &[("ねこ", "猫")],
            &[("あした", "明日"), ("ねこ", "猫"), ("ねこ", "ネコ")],
        ];
        for pairs in earlier {
            commit(&mut whole, pairs);
        }
        let on_disk = whole.file();
        let mut late = History::default();
        late.expect_older(true);
        for pairs in later {
            commit(&mut whole, pairs);
            commit(&mut late, pairs);
        }
        late.put_on(History::parse(&on_disk).unwrap());
        assert_eq!(late.file(), whole.file());
        assert_eq!(late.len(), whole.len());

        // Taken back afterwards, a commit takes back its own use only.
        let mut late = History::default();
        late.expect_older(true);
        late.tick();
        let taken_back: Vec<Recorded> = [("あした", "明日"), ("いぬ", "犬")]
            .iter()
            .filter_map(|(reading, text)| late.record(reading, text))
            .collect();
        late.put_on(History::parse(&on_disk).unwrap());
        assert_eq!(late.len(), 4);
        late.revert(&taken_back);
        assert_eq!(texts(&late.predict("あ", None, 9)), ["明日", "あした"]);
        assert!(late.predict("い", None, 9).is_empty());

        // Forgotten meanwhile, a pair stays forgotten; cleared meanwhile,
        // all of it does; and nobody else has the history replaced.
        let mut late = History::default();
        late.expect_older(true);
        late.forget("あした", "明日");
        late.put_on(History::parse(&on_disk).unwrap());
        assert_eq!(texts(&late.predict("あ", None, 9)), ["あした"]);
        late.put_on(History::parse(&on_disk).unwrap());
        assert_eq!(late.len(), 2);
        let mut late = History::default();
        late.expect_older(true);
        late.clear();
        commit(&mut late, &[("ねこ", "猫")]);
        late.put_on(History::parse(&on_disk).unwrap());
        assert_eq!((late.len(), late.clock()), (1, 1));
    }

    #[test]
    fn debug_output_has_no_text() {
        let mut h = History::default();
        h.record("ひみつ", "秘密");
        let found = h.predict("ひ", None, 1);
        let printed = format!("{h:?}{found:?}");
        assert!(!printed.contains("秘密") && !printed.contains("ひみつ"));
    }
}
