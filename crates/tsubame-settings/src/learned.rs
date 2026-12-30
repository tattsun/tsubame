//! The lists of what tsubame learned and kept, as the settings program
//! shows them (protocol version 9): the spellings learned from
//! conversions, the words learned from commits, and the input history. The
//! user reads them and forgets what they choose, one pair at a time. A
//! fourth list has what the user took off the suggestions, to put back.
//!
//! A list is read from the host only when the user asks to see it, and is
//! not kept after its window closes. What it holds is the user's typing: no
//! type here prints it under `Debug`, and nothing is logged.
//!
//! Forgetting is final. The host removes the pair from what it converts
//! with at once, and from its file at the next save, which it makes at once
//! for this (docs/user-data.md). Putting back is not: the word is suggested
//! again, and can be taken off again.

use std::fmt;

use crate::host::{HostError, UserDataHost};

/// One of the lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    /// Readings and the spellings learned for them, chosen or corrected
    /// away from (lessons without a word of their own).
    Spellings,
    /// Words learned from commits that are in no dictionary, with their
    /// readings.
    Words,
    /// The input history: what was committed, which suggestions come from.
    History,
    /// What the user took off the suggestions although a dictionary has it
    /// (the setting `suggest.hidden`). A host older than the setting has no
    /// such list.
    Hidden,
}

impl List {
    pub const ALL: [List; 4] = [List::Spellings, List::Words, List::History, List::Hidden];

    /// Whether taking a row off this list loses it for good, so that the
    /// window asks first. A row of [`List::Hidden`] goes back to the
    /// suggestions, from where it can be taken off again.
    pub fn is_final(self) -> bool {
        self != List::Hidden
    }
}

/// What a learned spelling does in conversions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The user chose it: it comes first (a negative weight).
    Preferred,
    /// The user corrected away from it: it comes later (a positive weight).
    Avoided,
}

impl Mark {
    /// The mark of a lesson of this weight, as the core weighs lessons
    /// (`tsubame_core::user::learning`): below zero raises the spelling.
    pub fn of(weight: i32) -> Mark {
        if weight < 0 {
            Mark::Preferred
        } else {
            Mark::Avoided
        }
    }
}

/// A column of a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Reading,
    /// The spelling, the word, or the committed text.
    Text,
    /// What a spelling does ([`Mark`]); spellings only.
    Mark,
}

impl Column {
    /// The columns of a list, in the order they are shown.
    pub fn of(list: List) -> &'static [Column] {
        match list {
            List::Spellings => &[Column::Reading, Column::Text, Column::Mark],
            List::Words | List::History | List::Hidden => &[Column::Reading, Column::Text],
        }
    }
}

/// One row: a pair the host keeps.
#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    pub reading: String,
    pub text: String,
    /// For a spelling, what it does; `None` in the other lists.
    pub mark: Option<Mark>,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("reading_bytes", &self.reading.len())
            .field("text_bytes", &self.text.len())
            .field("mark", &self.mark)
            .finish()
    }
}

/// A list as its window shows it: the rows that match the search, the last
/// used first, as the host orders them.
pub struct LearnedList {
    list: List,
    search: String,
    rows: Vec<Row>,
    /// Pairs in the whole list, whatever the search.
    total: usize,
}

impl fmt::Debug for LearnedList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LearnedList")
            .field("list", &self.list)
            .field("search_bytes", &self.search.len())
            .field("rows", &self.rows.len())
            .field("total", &self.total)
            .finish()
    }
}

impl LearnedList {
    /// An empty list; nothing is read until [`LearnedList::load`].
    pub fn new(list: List) -> LearnedList {
        LearnedList {
            list,
            search: String::new(),
            rows: Vec::new(),
            total: 0,
        }
    }

    pub fn list(&self) -> List {
        self.list
    }

    /// Reads the list from the host again, with the current search. On an
    /// error the list is empty: nothing is shown that the host may no
    /// longer have.
    pub fn load(&mut self, host: &dyn UserDataHost) -> Result<(), HostError> {
        let result = host.learned(self.list, &self.search).and_then(|rows| {
            let total = if self.search.trim().is_empty() {
                rows.len()
            } else {
                host.learned_total(self.list)? as usize
            };
            Ok((rows, total))
        });
        match result {
            Ok((rows, total)) => {
                self.rows = rows;
                self.total = total.max(self.rows.len());
                Ok(())
            }
            Err(error) => {
                self.rows.clear();
                self.total = 0;
                Err(error)
            }
        }
    }

    /// Searches: the rows whose reading has `search` in it (in hiragana or
    /// katakana), or whose text has. The host searches, by the core's rule.
    pub fn set_search(&mut self, host: &dyn UserDataHost, search: &str) -> Result<(), HostError> {
        self.search = search.to_string();
        self.load(host)
    }

    /// The rows shown.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Pairs in the whole list.
    pub fn total(&self) -> usize {
        self.total
    }

    pub fn row(&self, index: usize) -> Option<&Row> {
        self.rows.get(index)
    }

    /// The text of a cell; empty past the end. The mark's text is the
    /// window's to choose (`text::mark`).
    pub fn cell(&self, index: usize, column: Column) -> &str {
        match (self.rows.get(index), column) {
            (Some(row), Column::Reading) => &row.reading,
            (Some(row), Column::Text) => &row.text,
            _ => "",
        }
    }

    /// Forgets the rows at `indices` (rows shown), or puts them back among
    /// the suggestions ([`List::Hidden`]), then reads the list again.
    /// Returns how many pairs went: fewer than asked if some were already
    /// gone. A failure part of the way leaves forgotten what was forgotten
    /// until then; the list is read again either way.
    pub fn forget(
        &mut self,
        host: &dyn UserDataHost,
        indices: &[usize],
    ) -> Result<usize, HostError> {
        let doomed: Vec<Row> = indices
            .iter()
            .filter_map(|&index| self.rows.get(index).cloned())
            .collect();
        let mut forgotten = 0;
        let mut result = Ok(());
        if self.list == List::Hidden {
            // The whole list is one value: all rows at once.
            result = host.offer_again(&doomed).map(|n| forgotten = n as usize);
        } else {
            for row in &doomed {
                match host.forget(self.list, &row.reading, &row.text) {
                    Ok(n) => forgotten += n as usize,
                    Err(error) => {
                        result = Err(error);
                        break;
                    }
                }
            }
        }
        let reloaded = self.load(host);
        result?;
        reloaded?;
        Ok(forgotten)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::host::{Neural, Status};
    use tsubame_core::UserEntry;
    use tsubame_ipc::settings::SUGGEST_HIDDEN;

    /// A host in memory with the lists, the last used first, that searches
    /// as the core does for these tests' pairs (by substring).
    #[derive(Default)]
    pub(crate) struct ListHost {
        pub lists: RefCell<[Vec<Row>; 4]>,
        /// Fail every forgetting after this many more.
        pub forgets_left: Cell<Option<usize>>,
        /// Answer as a host before protocol version 9.
        pub old: Cell<bool>,
        /// Answer as a host of version 13 that hides nothing yet.
        pub without_hidden: Cell<bool>,
    }

    fn at(list: List) -> usize {
        List::ALL.iter().position(|l| *l == list).unwrap()
    }

    impl ListHost {
        pub(crate) fn with(list: List, pairs: &[(&str, &str, i32)]) -> ListHost {
            let host = ListHost::default();
            host.lists.borrow_mut()[at(list)] = pairs
                .iter()
                .map(|&(reading, text, weight)| Row {
                    reading: reading.to_string(),
                    text: text.to_string(),
                    mark: (list == List::Spellings).then(|| Mark::of(weight)),
                })
                .collect();
            host
        }
    }

    impl UserDataHost for ListHost {
        fn status(&self) -> Result<Status, HostError> {
            Ok(Status {
                available: true,
                learning: true,
                entries: 0,
                lessons: self.lists.borrow()[..2].iter().map(Vec::len).sum::<usize>() as u32,
            })
        }
        fn set_learning(&self, _: bool) -> Result<(), HostError> {
            Ok(())
        }
        fn clear_learning(&self) -> Result<(), HostError> {
            *self.lists.borrow_mut() = Default::default();
            Ok(())
        }
        fn add(&self, _: &UserEntry) -> Result<bool, HostError> {
            Err(HostError::Other)
        }
        fn remove(&self, _: &str, _: &str) -> Result<u32, HostError> {
            Err(HostError::Other)
        }
        fn entries(&self) -> Result<Vec<UserEntry>, HostError> {
            Ok(Vec::new())
        }
        fn neural(&self) -> Result<Neural, HostError> {
            Err(HostError::TooOld)
        }
        fn setting(&self, name: &str) -> Result<String, HostError> {
            if name != SUGGEST_HIDDEN || self.old.get() || self.without_hidden.get() {
                return Err(HostError::TooOld);
            }
            Ok(self.lists.borrow()[at(List::Hidden)]
                .iter()
                .map(|row| format!("{}\t{}\n", row.reading, row.text))
                .collect())
        }
        fn set_setting(&self, name: &str, value: &str) -> Result<(), HostError> {
            self.setting(name)?;
            // As the host does: a list can only get shorter.
            self.lists.borrow_mut()[at(List::Hidden)]
                .retain(|row| value.contains(&format!("{}\t{}\n", row.reading, row.text)));
            Ok(())
        }
        fn learned(&self, list: List, search: &str) -> Result<Vec<Row>, HostError> {
            if self.old.get() || (list == List::Hidden && self.without_hidden.get()) {
                return Err(HostError::TooOld);
            }
            let search = search.trim();
            Ok(self.lists.borrow()[at(list)]
                .iter()
                .filter(|row| row.reading.contains(search) || row.text.contains(search))
                .cloned()
                .collect())
        }
        fn learned_total(&self, list: List) -> Result<u32, HostError> {
            if self.old.get() || (list == List::Hidden && self.without_hidden.get()) {
                return Err(HostError::TooOld);
            }
            Ok(self.lists.borrow()[at(list)].len() as u32)
        }
        fn forget(&self, list: List, reading: &str, text: &str) -> Result<u32, HostError> {
            if let Some(left) = self.forgets_left.get() {
                if left == 0 {
                    return Err(HostError::Lost);
                }
                self.forgets_left.set(Some(left - 1));
            }
            let mut lists = self.lists.borrow_mut();
            let rows = &mut lists[at(list)];
            let before = rows.len();
            rows.retain(|row| !(row.reading == reading && row.text == text));
            Ok((before - rows.len()) as u32)
        }
    }

    fn texts(list: &LearnedList) -> Vec<&str> {
        (0..list.len())
            .map(|i| list.cell(i, Column::Text))
            .collect()
    }

    #[test]
    fn a_list_is_read_searched_and_forgotten_from() {
        let host = ListHost::with(
            List::Spellings,
            &[
                ("はし", "箸", -2),
                ("はし", "橋", 1),
                ("てんき", "天気", -1),
            ],
        );
        let mut list = LearnedList::new(List::Spellings);
        assert_eq!((list.len(), list.total()), (0, 0), "nothing before asked");
        list.load(&host).unwrap();
        assert_eq!(texts(&list), ["箸", "橋", "天気"]);
        assert_eq!(list.row(0).unwrap().mark, Some(Mark::Preferred));
        assert_eq!(list.row(1).unwrap().mark, Some(Mark::Avoided));
        assert_eq!(list.cell(0, Column::Reading), "はし");
        assert_eq!(list.cell(0, Column::Mark), "", "the window names marks");
        assert_eq!(list.cell(9, Column::Text), "");

        list.set_search(&host, "はし").unwrap();
        assert_eq!(texts(&list), ["箸", "橋"]);
        assert_eq!(list.total(), 3, "the whole list's size");

        // Both rows of はし: the conversion is the dictionary's again.
        assert_eq!(list.forget(&host, &[0, 1, 7]).unwrap(), 2);
        assert!(list.is_empty());
        assert_eq!(list.total(), 1);
        list.set_search(&host, "").unwrap();
        assert_eq!(texts(&list), ["天気"]);
    }

    #[test]
    fn a_failure_part_of_the_way_is_said_and_the_list_read_again() {
        let host = ListHost::with(
            List::History,
            &[("ねこ", "猫", 0), ("いぬ", "犬", 0), ("とり", "鳥", 0)],
        );
        let mut list = LearnedList::new(List::History);
        list.load(&host).unwrap();
        assert_eq!(list.row(0).unwrap().mark, None);
        host.forgets_left.set(Some(1));
        assert_eq!(list.forget(&host, &[0, 1, 2]), Err(HostError::Lost));
        // The first was forgotten; the list shows what the host has.
        assert_eq!(texts(&list), ["犬", "鳥"]);
    }

    #[test]
    fn what_was_taken_off_the_suggestions_is_put_back() {
        let host = ListHost::with(
            List::Hidden,
            &[
                ("にほん", "二本", 0),
                ("さかな", "魚", 0),
                ("にほん", "日本", 0),
            ],
        );
        let mut list = LearnedList::new(List::Hidden);
        list.set_search(&host, "にほん").unwrap();
        assert_eq!((texts(&list), list.total()), (vec!["二本", "日本"], 3));
        assert_eq!(list.row(0).unwrap().mark, None);
        // Taken off since the window read the list: it stays off.
        host.lists.borrow_mut()[at(List::Hidden)].push(Row {
            reading: "つばめ".into(),
            text: "燕".into(),
            mark: None,
        });
        assert_eq!(list.forget(&host, &[1]).unwrap(), 1);
        assert_eq!((texts(&list), list.total()), (vec!["二本"], 3));
        list.set_search(&host, "").unwrap();
        assert_eq!(texts(&list), ["二本", "魚", "燕"]);
        assert_eq!(list.forget(&host, &[0, 1, 2]).unwrap(), 3);
        assert_eq!((list.len(), list.total()), (0, 0));
        // Nothing is lost by it, so nothing is asked.
        assert_eq!(List::ALL.map(List::is_final), [true, true, true, false]);

        host.without_hidden.set(true);
        assert_eq!(list.load(&host), Err(HostError::TooOld));
    }

    #[test]
    fn an_old_host_shows_nothing_and_says_why() {
        let host = ListHost::with(List::Words, &[("つばめ", "ツバメ", -1)]);
        let mut list = LearnedList::new(List::Words);
        list.load(&host).unwrap();
        assert_eq!(list.len(), 1);
        host.old.set(true);
        assert_eq!(list.load(&host), Err(HostError::TooOld));
        assert_eq!((list.len(), list.total()), (0, 0));
    }

    #[test]
    fn debug_output_never_contains_text() {
        let host = ListHost::with(List::Spellings, &[("ひみつ", "秘密", -1)]);
        let mut list = LearnedList::new(List::Spellings);
        list.set_search(&host, "ひみ").unwrap();
        let shown = format!("{list:?} {:?}", list.row(0).unwrap());
        assert!(
            !shown.contains("ひみ") && !shown.contains("秘密"),
            "{shown}"
        );
    }

    #[test]
    fn marks_follow_the_weight() {
        assert_eq!(Mark::of(-1), Mark::Preferred);
        assert_eq!(Mark::of(1), Mark::Avoided);
        assert_eq!(Column::of(List::Spellings).len(), 3);
        assert_eq!(Column::of(List::History), [Column::Reading, Column::Text]);
        assert_eq!(Column::of(List::Hidden), [Column::Reading, Column::Text]);
    }
}
