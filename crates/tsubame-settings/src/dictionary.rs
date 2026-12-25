//! The dictionary tool: the user dictionary as a list that can be
//! searched, sorted, added to, edited, deleted from, imported into and
//! exported.
//!
//! The list is a copy of what the host has, taken by [`DictionaryTool::load`]
//! and taken again after every change, so that it never shows something the
//! host does not have. Entries are identified by their contents (reading,
//! word, part of speech), never by position: the host's order changes
//! when an entry is edited, and another program (the command-line tool)
//! may change the dictionary while the window is open.

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use tsubame_core::UserEntry;
use tsubame_core::kana::to_hiragana;
use tsubame_core::user::dictionary::export_entries;

use crate::host::{HostError, UserDataHost};

/// A column of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Reading,
    Word,
    Pos,
    Comment,
}

impl Column {
    pub const ALL: [Column; 4] = [Column::Reading, Column::Word, Column::Pos, Column::Comment];

    fn of(self, entry: &UserEntry) -> &str {
        match self {
            Column::Reading => &entry.reading,
            Column::Word => &entry.word,
            Column::Pos => &entry.pos,
            Column::Comment => &entry.comment,
        }
    }
}

/// The dictionary tool's state.
#[derive(Default)]
pub struct DictionaryTool {
    /// What the host has, in its order.
    entries: Vec<UserEntry>,
    /// The search, as typed, and folded for comparison.
    query: String,
    query_reading: String,
    query_text: String,
    sort: Option<(Column, bool)>,
    /// Indexes into `entries` of the rows shown, in the order shown.
    rows: Vec<usize>,
}

/// Counts only.
impl std::fmt::Debug for DictionaryTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DictionaryTool")
            .field("entries", &self.entries.len())
            .field("rows", &self.rows.len())
            .field("sort", &self.sort)
            .finish_non_exhaustive()
    }
}

/// Why an edit did not happen as asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    /// The entry is no longer in the dictionary (another program removed
    /// it); nothing was changed.
    Gone,
    /// The host refused the change; the dictionary is as it was.
    Host(HostError),
    /// The old entry was removed and the new one could not be added, nor
    /// the old one put back. The window must say so: the word is gone.
    Lost(HostError),
}

impl DictionaryTool {
    pub fn new() -> Self {
        DictionaryTool {
            sort: Some((Column::Reading, false)),
            ..DictionaryTool::default()
        }
    }

    /// Takes a fresh copy of the dictionary from the host.
    pub fn load(&mut self, host: &dyn UserDataHost) -> Result<(), HostError> {
        self.entries = host.entries()?;
        self.update_rows();
        Ok(())
    }

    /// Number of entries in the dictionary.
    pub fn total(&self) -> usize {
        self.entries.len()
    }

    /// Number of rows shown (those that match the search).
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The entry shown in row `row`.
    pub fn row(&self, row: usize) -> Option<&UserEntry> {
        self.rows.get(row).map(|&i| &self.entries[i])
    }

    /// The text of one cell.
    pub fn cell(&self, row: usize, column: Column) -> &str {
        self.row(row).map(|e| column.of(e)).unwrap_or("")
    }

    /// The row that shows `entry` (same reading, word and part of speech),
    /// to select it again after a change.
    pub fn find(&self, entry: &UserEntry) -> Option<usize> {
        self.rows
            .iter()
            .position(|&i| same(&self.entries[i], entry))
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Shows only the entries whose reading, word or comment contains
    /// `query`. A query in katakana finds readings in hiragana; letters
    /// match regardless of case.
    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_string();
        let trimmed = query.trim();
        self.query_reading = to_hiragana(trimmed);
        self.query_text = trimmed.to_lowercase();
        self.update_rows();
    }

    /// Sorts by `column`; sorting by the same column again reverses the
    /// order.
    pub fn sort_by(&mut self, column: Column) {
        let descending = matches!(self.sort, Some((c, false)) if c == column);
        self.sort = Some((column, descending));
        self.update_rows();
    }

    /// The column sorted by, and whether the order is descending.
    pub fn sorted_by(&self) -> Option<(Column, bool)> {
        self.sort
    }

    fn matches(&self, entry: &UserEntry) -> bool {
        if self.query_text.is_empty() {
            return true;
        }
        entry.reading.contains(&self.query_reading)
            || entry.word.to_lowercase().contains(&self.query_text)
            || entry.comment.to_lowercase().contains(&self.query_text)
    }

    fn update_rows(&mut self) {
        let mut rows: Vec<usize> = (0..self.entries.len())
            .filter(|&i| self.matches(&self.entries[i]))
            .collect();
        if let Some((column, descending)) = self.sort {
            let entries = &self.entries;
            rows.sort_by(|&a, &b| {
                let (a, b) = (&entries[a], &entries[b]);
                let order = column.of(a).cmp(column.of(b)).then_with(|| tie(a, b));
                if descending { order.reverse() } else { order }
            });
        }
        self.rows = rows;
    }

    /// Adds an entry. `Ok(false)`: it was there already (its comment is now
    /// the new one).
    pub fn add(&mut self, host: &dyn UserDataHost, entry: &UserEntry) -> Result<bool, HostError> {
        let added = host.add(entry)?;
        self.load(host)?;
        Ok(added)
    }

    /// Replaces the entry `old` by `new`.
    ///
    /// The protocol has no "change": a change of the comment alone is an
    /// add (which replaces the comment), anything else is a removal and an
    /// add. A removal takes every entry with the reading and word, whatever
    /// its part of speech, so the others are put back. If the new entry is
    /// refused, the old one is put back too.
    pub fn edit(
        &mut self,
        host: &dyn UserDataHost,
        old: &UserEntry,
        new: &UserEntry,
    ) -> Result<(), EditError> {
        let result = self.edit_inner(host, old, new);
        // Whatever happened, show what the host now has.
        let reloaded = self.load(host);
        result?;
        reloaded.map_err(EditError::Host)
    }

    fn edit_inner(
        &mut self,
        host: &dyn UserDataHost,
        old: &UserEntry,
        new: &UserEntry,
    ) -> Result<(), EditError> {
        let current = host.entries().map_err(EditError::Host)?;
        if !current.iter().any(|e| same(e, old)) {
            return Err(EditError::Gone);
        }
        if same(old, new) {
            host.add(new).map_err(EditError::Host)?;
            return Ok(());
        }
        let siblings: Vec<&UserEntry> = current
            .iter()
            .filter(|e| e.reading == old.reading && e.word == old.word && !same(e, old))
            .collect();
        host.remove(&old.reading, &old.word)
            .map_err(EditError::Host)?;
        let added = host.add(new);
        let mut restore_failed = None;
        for sibling in &siblings {
            if let Err(error) = host.add(sibling) {
                restore_failed.get_or_insert(error);
            }
        }
        match added {
            Ok(_) => match restore_failed {
                None => Ok(()),
                Some(error) => Err(EditError::Lost(error)),
            },
            Err(error) => match host.add(old) {
                Ok(_) if restore_failed.is_none() => Err(EditError::Host(error)),
                Ok(_) => Err(EditError::Lost(restore_failed.unwrap_or(error))),
                Err(_) => Err(EditError::Lost(error)),
            },
        }
    }

    /// Deletes the given entries. Returns how many were deleted.
    ///
    /// Entries with the same reading and word but another part of speech
    /// that were not asked for are put back (see [`DictionaryTool::edit`]).
    pub fn delete(
        &mut self,
        host: &dyn UserDataHost,
        doomed: &[UserEntry],
    ) -> Result<usize, HostError> {
        let result = self.delete_inner(host, doomed);
        let reloaded = self.load(host);
        let deleted = result?;
        reloaded?;
        Ok(deleted)
    }

    fn delete_inner(
        &mut self,
        host: &dyn UserDataHost,
        doomed: &[UserEntry],
    ) -> Result<usize, HostError> {
        let current = host.entries()?;
        let mut keys: Vec<(&str, &str)> = doomed
            .iter()
            .map(|e| (e.reading.as_str(), e.word.as_str()))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        let mut deleted = 0;
        for (reading, word) in keys {
            let keep: Vec<&UserEntry> = current
                .iter()
                .filter(|e| {
                    e.reading == reading && e.word == word && !doomed.iter().any(|d| same(d, e))
                })
                .collect();
            let removed = host.remove(reading, word)? as usize;
            for entry in &keep {
                host.add(entry)?;
            }
            deleted += removed.saturating_sub(keep.len());
        }
        Ok(deleted)
    }

    /// The whole dictionary (not only the rows shown) as text in the format
    /// Google Japanese Input imports and tsubame reads back
    /// ([`export_entries`]).
    pub fn export_text(&self) -> String {
        export_entries(self.entries.iter())
    }

    /// Writes [`DictionaryTool::export_text`] to `path`, which the user
    /// chose. Returns the number of entries written.
    pub fn export(&self, path: &Path) -> io::Result<usize> {
        std::fs::write(path, self.export_text())?;
        Ok(self.entries.len())
    }
}

fn same(a: &UserEntry, b: &UserEntry) -> bool {
    a.reading == b.reading && a.word == b.word && a.pos == b.pos
}

fn tie(a: &UserEntry, b: &UserEntry) -> Ordering {
    a.reading
        .cmp(&b.reading)
        .then_with(|| a.word.cmp(&b.word))
        .then_with(|| a.pos.cmp(&b.pos))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::host::Status;

    /// A host in memory that can be told to refuse.
    #[derive(Default)]
    pub(crate) struct FakeHost {
        pub entries: RefCell<Vec<UserEntry>>,
        /// Refuse adding an entry with this word.
        pub refuse_word: RefCell<Option<String>>,
        /// Refuse every add after this many more.
        pub adds_left: Cell<Option<usize>>,
        pub limit: Cell<Option<usize>>,
        /// At most this many words under one reading, as the host has.
        pub per_reading: Cell<Option<usize>>,
    }

    impl UserDataHost for FakeHost {
        fn status(&self) -> Result<Status, HostError> {
            Ok(Status {
                available: true,
                learning: true,
                entries: self.entries.borrow().len() as u32,
                lessons: 0,
            })
        }
        fn set_learning(&self, _: bool) -> Result<(), HostError> {
            Ok(())
        }
        fn clear_learning(&self) -> Result<(), HostError> {
            Ok(())
        }
        fn add(&self, entry: &UserEntry) -> Result<bool, HostError> {
            if self.refuse_word.borrow().as_deref() == Some(entry.word.as_str()) {
                return Err(HostError::Refused);
            }
            if let Some(left) = self.adds_left.get() {
                if left == 0 {
                    return Err(HostError::Lost);
                }
                self.adds_left.set(Some(left - 1));
            }
            let mut entries = self.entries.borrow_mut();
            if let Some(old) = entries.iter_mut().find(|e| same(e, entry)) {
                old.comment = entry.comment.clone();
                return Ok(false);
            }
            if Some(entries.len()) == self.limit.get() {
                return Err(HostError::Full);
            }
            let of_reading = entries
                .iter()
                .filter(|e| e.reading == entry.reading)
                .count();
            if Some(of_reading) == self.per_reading.get() {
                return Err(HostError::Full);
            }
            entries.push(entry.clone());
            Ok(true)
        }
        fn remove(&self, reading: &str, word: &str) -> Result<u32, HostError> {
            let mut entries = self.entries.borrow_mut();
            let before = entries.len();
            entries.retain(|e| !(e.reading == reading && e.word == word));
            Ok((before - entries.len()) as u32)
        }
        fn entries(&self) -> Result<Vec<UserEntry>, HostError> {
            Ok(self.entries.borrow().clone())
        }
        fn neural(&self) -> Result<crate::host::Neural, HostError> {
            Err(HostError::TooOld)
        }

        fn setting(&self, _name: &str) -> Result<String, HostError> {
            Err(HostError::TooOld)
        }

        fn set_setting(&self, _name: &str, _value: &str) -> Result<(), HostError> {
            Err(HostError::TooOld)
        }
    }

    fn entry(reading: &str, word: &str, pos: &str) -> UserEntry {
        UserEntry::new(reading, word, pos).unwrap()
    }

    #[test]
    fn a_refused_edit_leaves_the_dictionary_as_it_was() {
        let host = FakeHost::default();
        let old = entry("やまだ", "山田", "姓");
        let sibling = entry("やまだ", "山田", "地名");
        host.add(&old).unwrap();
        host.add(&sibling).unwrap();
        let mut tool = DictionaryTool::new();
        tool.load(&host).unwrap();

        *host.refuse_word.borrow_mut() = Some("山田家".to_string());
        let new = entry("やまだ", "山田家", "姓");
        assert_eq!(
            tool.edit(&host, &old, &new),
            Err(EditError::Host(HostError::Refused))
        );
        let mut now = host.entries().unwrap();
        now.sort_by(|a, b| a.pos.cmp(&b.pos));
        assert_eq!(now, [sibling.clone(), old.clone()]);
        assert_eq!(tool.total(), 2);

        // The host stops answering after the removal: what could not be
        // put back is reported as lost.
        *host.refuse_word.borrow_mut() = None;
        host.adds_left.set(Some(0));
        assert_eq!(
            tool.edit(&host, &old, &new),
            Err(EditError::Lost(HostError::Lost))
        );
    }

    /// A word over one of the dictionary's limits is counted and the
    /// import goes on: an emoticon collection with more words under かお
    /// than one reading may hold still brings every other word in.
    #[test]
    fn an_import_goes_on_past_words_over_the_limits() {
        use std::fmt::Write as _;
        use tsubame_core::user::dictionary::MAX_ENTRIES_PER_READING;

        let host = FakeHost::default();
        host.per_reading.set(Some(MAX_ENTRIES_PER_READING));
        let mut text = String::new();
        for i in 0..MAX_ENTRIES_PER_READING + 6 {
            writeln!(text, "かお\t顔{i}\t名詞").unwrap();
        }
        // Words under other readings, and one already there.
        text.push_str("ほし\t星\nうみ\t海\nそら\t空\nかお\t顔0\t名詞\n");
        let mut import = crate::import::Import::from_bytes(text.as_bytes()).unwrap();
        let outcome = *import.run(&host);
        assert_eq!(outcome.added, MAX_ENTRIES_PER_READING + 3);
        assert_eq!(outcome.over_limit, 6);
        assert_eq!(outcome.already_there, 1);
        assert_eq!(
            (outcome.failed, outcome.stopped, import.left()),
            (None, false, 0)
        );
        let lines = crate::text::import_outcome(crate::text::Lang::Ja, &outcome, import.left());
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("6 語は、ユーザー辞書の上限を超える")),
            "{lines:?}"
        );

        // A dictionary that is full: every word left is counted the same.
        let host = FakeHost::default();
        host.limit.set(Some(2));
        let text = "あ\t亜\nい\t伊\nう\t宇\nえ\t江\n";
        let mut import = crate::import::Import::from_bytes(text.as_bytes()).unwrap();
        let outcome = *import.run(&host);
        assert_eq!((outcome.added, outcome.over_limit), (2, 2));
        assert_eq!(import.left(), 0);

        // A host that goes away part of the way through stops it.
        let host = FakeHost::default();
        host.adds_left.set(Some(1));
        let mut import = crate::import::Import::from_bytes(text.as_bytes()).unwrap();
        let outcome = *import.run(&host);
        assert_eq!((outcome.added, outcome.failed), (1, Some(HostError::Lost)));
        assert_eq!(import.left(), 3);
        let lines = crate::text::import_outcome(crate::text::Lang::Ja, &outcome, import.left());
        assert!(lines.iter().any(|l| l.contains("残りの 3 語")), "{lines:?}");
    }

    #[test]
    fn nothing_of_the_words_is_printed_for_debugging() {
        let host = FakeHost::default();
        host.add(&entry("ひみつ", "秘密の言葉", "名詞")).unwrap();
        let mut tool = DictionaryTool::new();
        tool.load(&host).unwrap();
        tool.set_query("ひみ");
        let printed = format!("{tool:?}");
        assert!(
            !printed.contains("ひみ") && !printed.contains("秘密"),
            "{printed}"
        );
        let form = crate::word::WordForm::from_selection("秘密の言葉");
        assert!(!format!("{form:?}").contains("秘密"));
    }
}
