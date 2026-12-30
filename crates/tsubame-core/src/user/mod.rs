//! What belongs to the user rather than to the system dictionary: their own
//! words, and what the converter has learned from their choices.
//!
//! [`UserData`] holds both, in memory, for one system dictionary. It is
//! shared: every [`Session`](crate::Session) created with
//! [`Session::with_user_data`](crate::Session::with_user_data) converts with
//! it and teaches it, and a change made through one session (or through the
//! methods here) is seen by the others at their next keystroke.
//!
//! * [`dictionary`]: the user dictionary and its text format (the one Google
//!   Japanese Input and Mozc export).
//! * [`learning`]: the learning model and its file.
//! * [`history`]: what the user committed, for suggestions while typing.
//! * [`hidden`]: the dictionaries' words the user took off the suggestions.
//! * [`listing`]: what was learned and committed, as lists a person reads
//!   and deletes from, one pair at a time.
//! * [`import`]: reading a file another input method exported (Microsoft
//!   IME's, Google Japanese Input's, macOS's), in the encodings they write.
//!
//! This module does no I/O. It turns text into state and state into text;
//! where the text is stored, and who may read it, is decided by the engine
//! host (`docs/user-data.md`).
//!
//! # Cost on the typing path
//!
//! A keystroke takes one shared lock and walks a second, small trie next to
//! the system dictionary's. Words and cost changes are resolved against the
//! system dictionary when they are *changed*, not when they are looked up.
//! A commit takes the lock exclusively for a short time; loading a file,
//! clearing, and switching learning on or off hold it longer.

pub mod cp932;
pub mod dictionary;
pub mod hidden;
pub mod history;
pub mod import;
pub(crate) mod index;
pub mod learning;
pub mod listing;
pub(crate) mod long_number;
pub(crate) mod plist;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::convert::{SUPPRESS, UserWord};
use crate::dict::{Dictionary, Ending};
use dictionary::{
    EntryError, ImportReport, Line, MAX_ENTRIES, MAX_ENTRIES_PER_READING, MAX_READING_CHARS,
    PosKind, UserEntry,
};
use hidden::Hidden;
use history::{Found, History, HistoryFileError, Recorded};
use index::Overlay;
use learning::{
    Change, LESSON_SLACK, LearningFileError, LearningParams, Lesson, MAX_CHOICES, MAX_LESSON_BYTES,
    MAX_LESSONS,
};

/// Nodes of the index looked after per commit: fading is applied, and spent
/// lessons are dropped, a few readings at a time, so that no commit pays for
/// the whole store.
const SWEEP_PER_COMMIT: usize = 32;
/// A lesson's "last used" is only moved forward once it is this many commits
/// behind, so that ordinary typing does not rewrite the store (and with it
/// the file) on every commit.
const RENEW_AFTER: u32 = 64;

/// A word to learn ([`UserData::add_words`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewWord {
    pub reading: String,
    pub surface: String,
    /// The class it had in the text, as (left id, right id), if it had one
    /// of its own.
    pub class: Option<(u16, u16)>,
}

/// A word of a committed or rejected text, as the learner sees it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Feature {
    pub reading: String,
    pub surface: String,
    /// +1 for each time the committed text has the word and the converter's
    /// choice does not, -1 for the reverse.
    pub sign: i32,
}

/// Choices after which a lesson is the user's own and nothing but a
/// correction of theirs cancels it ([`UserData::cancel_unchosen`]).
pub(crate) const CHOSEN_TWICE: u8 = 2;

#[derive(Debug, Default)]
pub(crate) struct Inner {
    pub overlay: Overlay,
    /// The user dictionary, in the order of the file.
    entries: Vec<UserEntry>,
    /// The readings that have user-dictionary entries, in order, for
    /// prefix search.
    entry_readings: BTreeSet<String>,
    /// Characters of the readings of `entries`, together.
    reading_chars: usize,
    /// At most this many of them: [`dictionary::MAX_READING_CHARS`], or
    /// less in tests.
    reading_budget: usize,
    /// Commits seen with learning on.
    clock: u32,
    lessons: usize,
    /// Where the next commit continues looking after the index.
    sweep: usize,
}

/// The user's dictionary and learning data for one system dictionary.
pub struct UserData {
    dict: Arc<Dictionary>,
    params: LearningParams,
    /// Class ids of the parts of speech the dictionary lists.
    pos_classes: HashMap<&'static str, u16>,
    /// The dictionary's tables of conjugation endings, by type (see
    /// [`UserEntry::conjugation`]).
    conjugations: HashMap<&'static str, Vec<Ending>>,
    inner: RwLock<Inner>,
    /// What the user committed (see [`history`]). Not part of `inner`:
    /// conversions never read it, and a commit that records in it must not
    /// hold up a conversion on another connection.
    history: Mutex<History>,
    /// What the user took off the suggestions (see [`hidden`]). Whoever
    /// suggests takes the `Arc` and holds no lock while searching.
    hidden: RwLock<Arc<Hidden>>,
    learning: AtomicBool,
    /// Changes whenever a conversion could come out differently.
    generation: AtomicU64,
    dictionary_revision: AtomicU64,
    learning_revision: AtomicU64,
    history_revision: AtomicU64,
    hidden_revision: AtomicU64,
}

impl fmt::Debug for UserData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserData")
            .field("entries", &self.entry_count())
            .field("lessons", &self.lesson_count())
            .field("history", &self.history_count())
            .field("hidden", &self.hidden().len())
            .field("learning", &self.learning_enabled())
            .finish_non_exhaustive()
    }
}

impl UserData {
    /// Empty user data for `dict`, with learning switched on.
    pub fn new(dict: Arc<Dictionary>) -> Arc<UserData> {
        Self::with_params(dict, LearningParams::default())
    }

    /// Like [`UserData::new`], with other numbers for the learning model.
    pub fn with_params(dict: Arc<Dictionary>, params: LearningParams) -> Arc<UserData> {
        let pos_classes = crate::dict::source::MOZC_POS_CLASSES
            .iter()
            .filter_map(|(key, _)| Some((*key, dict.pos_class(key)?)))
            .collect();
        // A table is only used if its first form is the dictionary form the
        // entries are cut at (the builder checks this, but the dictionary
        // may not come from the builder).
        let conjugations = crate::dict::source::MOZC_CONJUGATIONS
            .iter()
            .filter_map(|kind| {
                let endings = dict.conjugation(kind.name)?;
                let base = endings.first()?;
                (*base.value == *kind.value_ending && *base.key == *kind.key_ending)
                    .then_some((kind.name, endings))
            })
            .collect();
        Arc::new(UserData {
            dict,
            params,
            pos_classes,
            conjugations,
            inner: RwLock::new(Inner {
                reading_budget: MAX_READING_CHARS,
                ..Inner::default()
            }),
            history: Mutex::new(History::default()),
            hidden: RwLock::default(),
            learning: AtomicBool::new(true),
            generation: AtomicU64::new(0),
            dictionary_revision: AtomicU64::new(0),
            learning_revision: AtomicU64::new(0),
            history_revision: AtomicU64::new(0),
            hidden_revision: AtomicU64::new(0),
        })
    }

    /// The system dictionary this data is resolved against.
    pub fn dictionary(&self) -> &Arc<Dictionary> {
        &self.dict
    }

    /// The numbers of the learning model in use.
    pub fn params(&self) -> &LearningParams {
        &self.params
    }

    /// A number that changes whenever conversions may come out differently.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// A number that changes whenever the user dictionary changes; for
    /// whoever saves it.
    pub fn dictionary_revision(&self) -> u64 {
        self.dictionary_revision.load(Ordering::Acquire)
    }

    /// A number that changes whenever what [`UserData::learning_file`] would
    /// write changes.
    pub fn learning_revision(&self) -> u64 {
        self.learning_revision.load(Ordering::Acquire)
    }

    pub(crate) fn read(&self) -> RwLockReadGuard<'_, Inner> {
        // The data stays consistent if a holder panicked: every change is
        // applied reading by reading.
        self.inner.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> RwLockWriteGuard<'_, Inner> {
        self.inner.write().unwrap_or_else(|p| p.into_inner())
    }

    fn changed(&self, conversions: bool) {
        if conversions {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// The class of a user-dictionary word: the one its part of speech maps
    /// to, else that of a plain noun, else the class of unknown words.
    fn class_of(&self, key: &str) -> u16 {
        self.pos_classes
            .get(key)
            .or_else(|| self.pos_classes.get("noun"))
            .copied()
            .unwrap_or_else(|| self.dict.unknown_id())
    }

    /// The class of a user-dictionary entry: that of its dictionary form if
    /// it conjugates, else the one its part of speech maps to (see
    /// [`UserData::class_of`]).
    fn entry_class(&self, entry: &UserEntry, key: &str) -> u16 {
        entry
            .conjugation()
            .and_then(|kind| self.conjugations.get(kind.name))
            .map_or_else(|| self.class_of(key), |endings| endings[0].class)
    }

    /// The conjugated forms of a verb or adjective entry other than its
    /// dictionary form, as (reading, word, class); none for other entries,
    /// or if the dictionary has no table for its type.
    fn inflections(&self, entry: &UserEntry) -> Vec<(String, Arc<str>, u16)> {
        let Some(kind) = entry.conjugation() else {
            return Vec::new();
        };
        let Some(endings) = self.conjugations.get(kind.name) else {
            return Vec::new();
        };
        // `conjugation` has checked that both end so.
        let word = &entry.word[..entry.word.len() - kind.value_ending.len()];
        let reading = &entry.reading[..entry.reading.len() - kind.key_ending.len()];
        endings[1..]
            .iter()
            .map(|ending| {
                (
                    format!("{reading}{}", ending.key),
                    format!("{word}{}", ending.value).into(),
                    ending.class,
                )
            })
            .collect()
    }

    /// Puts the conjugated forms of an entry into the index, or takes them
    /// out. Returns the nodes whose forms changed.
    fn place_forms(&self, inner: &mut Inner, entry: &UserEntry, add: bool) -> Vec<u32> {
        let mut touched = Vec::new();
        for (reading, word, class) in self.inflections(entry) {
            if add {
                let id = inner.overlay.insert(&reading);
                inner.overlay.nodes[id as usize]
                    .inflected
                    .push((word, class));
                touched.push(id);
            } else if let Some(id) = inner.overlay.find(&reading) {
                let forms = &mut inner.overlay.nodes[id as usize].inflected;
                if let Some(at) = forms.iter().position(|f| f.0 == word && f.1 == class) {
                    forms.swap_remove(at);
                    touched.push(id);
                }
            }
        }
        touched
    }

    /// Recomputes what the converter sees for one reading. Returns whether
    /// it changed.
    fn refresh(&self, inner: &mut Inner, id: u32) -> bool {
        let dict = &*self.dict;
        let learning = self.learning_enabled();
        let clock = inner.clock;
        let node = inner.overlay.node(id);
        let system = dict.lookup(&node.reading);
        let weight_of = |surface: &str| -> i32 {
            if !learning {
                return 0;
            }
            node.lessons
                .iter()
                .find(|lesson| lesson.surface == surface)
                .map_or(0, |lesson| lesson.effective(clock, self.params.half_life))
        };

        let mut words: Vec<UserWord> = Vec::new();
        let mut adjusts: Vec<(u32, i32)> = Vec::new();
        // Where each (surface, classes) is in `words`: a reading can carry
        // `MAX_ENTRIES_PER_READING` entries, and forms besides, and a search
        // per word would make this quadratic, under the write lock every
        // conversion waits for.
        let mut placed: HashMap<(Arc<str>, u16, u16), usize> = HashMap::new();
        let mut add_word = |word: UserWord| {
            let key = (Arc::clone(&word.surface), word.left_id, word.right_id);
            match placed.get(&key) {
                Some(&at) => words[at].cost = words[at].cost.min(word.cost),
                None => {
                    placed.insert(key, words.len());
                    words.push(word);
                }
            }
        };
        for entry in &node.entries {
            let class = match entry.kind() {
                PosKind::Class(key) => self.entry_class(entry, key),
                PosKind::Unknown => self.class_of("noun"),
                PosKind::SuggestionOnly => continue,
                PosKind::Suppress => {
                    for id in system.clone() {
                        if dict.surface(id) == entry.word {
                            adjusts.push((id, SUPPRESS));
                        }
                    }
                    continue;
                }
            };
            let base = if entry.conjugation().is_some() {
                self.params.user_verb_cost
            } else {
                self.params.user_word_cost
            };
            add_word(UserWord {
                left_id: class,
                right_id: class,
                cost: base + weight_of(&entry.word),
                surface: entry.word.as_str().into(),
            });
        }
        for (word, class) in &node.inflected {
            add_word(UserWord {
                left_id: *class,
                right_id: *class,
                cost: self.params.user_verb_cost + weight_of(word),
                surface: word.clone(),
            });
        }
        if learning {
            for lesson in &node.lessons {
                let weight = lesson.effective(clock, self.params.half_life);
                let mut in_system = false;
                for id in system.clone() {
                    if dict.surface(id) == lesson.surface {
                        in_system = true;
                        if weight != 0 {
                            adjusts.push((id, weight));
                        }
                    }
                }
                let in_user = node.entries.iter().any(|e| e.word == lesson.surface);
                if lesson.word && !in_system && !in_user {
                    // A number the user wants written another way (`百` for
                    // `100`) is still a number: what follows it is what
                    // follows digits (`百円`, not `百園`).
                    let class = if is_written_number(&lesson.surface) {
                        self.pos_classes
                            .get("number")
                            .copied()
                            .unwrap_or_else(|| dict.unknown_id())
                    } else {
                        dict.unknown_id()
                    };
                    // The class it had in the text that taught it, if that
                    // is known.
                    let (left_id, right_id) = lesson.class.unwrap_or((class, class));
                    add_word(UserWord {
                        left_id,
                        right_id,
                        cost: self.params.learned_word_cost + weight,
                        surface: lesson.surface.as_str().into(),
                    });
                }
            }
        }
        // One change per entry; a suppression wins over a lesson.
        adjusts.sort_unstable_by_key(|&(id, change)| (id, std::cmp::Reverse(change)));
        adjusts.dedup_by_key(|&mut (id, _)| id);

        let node = inner.overlay.node(id);
        if node.words == words && *node.adjusts == adjusts[..] {
            return false;
        }
        inner.overlay.set_derived(id, words, adjusts);
        true
    }

    fn refresh_all(&self, inner: &mut Inner) {
        for id in 1..inner.overlay.nodes.len() as u32 {
            if !inner.overlay.node(id).reading.is_empty() {
                self.refresh(inner, id);
            }
        }
    }

    // ----- the user dictionary ---------------------------------------------

    /// Adds an entry to the lists, and its conjugated forms to the index.
    /// `Ok(Some(nodes))` if it is new, with the nodes to refresh (the
    /// entry's first), `Ok(None)` if the dictionary already had it (its
    /// comment may have changed).
    ///
    /// `new` says that the caller knows the dictionary does not have the
    /// entry yet (a bulk import keeps a set of what it has), which saves the
    /// search through the entries of its reading.
    fn insert_entry(
        &self,
        inner: &mut Inner,
        entry: UserEntry,
        new: bool,
    ) -> Result<Option<Vec<u32>>, EntryError> {
        // Looked up, not inserted: the index grows only for an entry that
        // is taken.
        let found = inner.overlay.find(&entry.reading);
        // The comment is not part of an entry's identity: a second entry
        // that differs only there replaces the first one's comment.
        let same = match found {
            Some(id) if !new => inner.overlay.nodes[id as usize]
                .entries
                .iter_mut()
                .find(|e| e.word == entry.word && e.pos == entry.pos),
            _ => None,
        };
        if let Some(same) = same {
            if same.comment != entry.comment {
                same.comment.clone_from(&entry.comment);
                if let Some(listed) = inner.entries.iter_mut().find(|e| {
                    e.reading == entry.reading && e.word == entry.word && e.pos == entry.pos
                }) {
                    listed.comment = entry.comment;
                }
                self.dictionary_revision.fetch_add(1, Ordering::AcqRel);
            }
            return Ok(None);
        }
        let of_reading = found.map_or(0, |id| inner.overlay.nodes[id as usize].entries.len());
        let chars = entry.reading.chars().count();
        if inner.entries.len() >= MAX_ENTRIES
            || of_reading >= MAX_ENTRIES_PER_READING
            || inner.reading_chars + chars > inner.reading_budget
        {
            return Err(EntryError::Full);
        }
        let id = inner.overlay.insert(&entry.reading);
        inner.overlay.nodes[id as usize].entries.push(entry.clone());
        inner.reading_chars += chars;
        inner.entry_readings.insert(entry.reading.clone());
        let mut touched = vec![id];
        touched.extend(self.place_forms(inner, &entry, true));
        inner.entries.push(entry);
        Ok(Some(touched))
    }

    /// Lowers [`dictionary::MAX_READING_CHARS`] for this store, so that a
    /// test need not fill a million characters.
    #[cfg(test)]
    pub(crate) fn set_reading_budget(&self, chars: usize) {
        self.write().reading_budget = chars;
    }

    /// Adds an entry. Returns false if the dictionary already had it (the
    /// same reading, word and part of speech); its comment is then replaced
    /// by this one's.
    pub fn add_entry(&self, entry: UserEntry) -> Result<bool, EntryError> {
        let mut inner = self.write();
        match self.insert_entry(&mut inner, entry, false)? {
            Some(touched) => {
                self.dictionary_revision.fetch_add(1, Ordering::AcqRel);
                let mut changed = false;
                for id in touched {
                    changed |= self.refresh(&mut inner, id);
                }
                self.changed(changed);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Removes every entry with this reading and this word, whatever its
    /// part of speech. Returns how many there were.
    pub fn remove_entry(&self, reading: &str, word: &str) -> usize {
        let reading = crate::kana::to_hiragana(reading.trim());
        let word = word.trim();
        let removed = self.remove_entries(&reading, word);
        // The list of what is not suggested holds what a dictionary would
        // suggest, and nothing else.
        if removed > 0
            && self.hidden().has(&reading, word)
            && !self.offered_by_dictionaries(&reading, word)
        {
            self.show_suggestion(&reading, word);
        }
        removed
    }

    fn remove_entries(&self, reading: &str, word: &str) -> usize {
        let mut inner = self.write();
        let Some(id) = inner.overlay.find(reading) else {
            return 0;
        };
        let node = &mut inner.overlay.nodes[id as usize];
        let (gone, kept): (Vec<UserEntry>, Vec<UserEntry>) = std::mem::take(&mut node.entries)
            .into_iter()
            .partition(|e| e.word == word);
        node.entries = kept;
        if node.entries.is_empty() {
            inner.entry_readings.remove(reading);
        }
        if !gone.is_empty() {
            inner
                .entries
                .retain(|e| !(e.reading == reading && e.word == word));
            inner.reading_chars -= gone.len() * reading.chars().count();
            self.dictionary_revision.fetch_add(1, Ordering::AcqRel);
            let mut touched = vec![id];
            for entry in &gone {
                touched.extend(self.place_forms(&mut inner, entry, false));
            }
            touched.sort_unstable();
            touched.dedup();
            let mut changed = false;
            for id in touched {
                changed |= self.refresh(&mut inner, id);
            }
            self.changed(changed);
        }
        gone.len()
    }

    /// The entries, in the order they were added.
    pub fn entries(&self) -> Vec<UserEntry> {
        self.read().entries.clone()
    }

    /// Number of entries.
    pub fn entry_count(&self) -> usize {
        self.read().entries.len()
    }

    /// Adds the entries of a dictionary file to the dictionary (the format
    /// of [`dictionary`]). Entries already present are skipped.
    pub fn import_entries(&self, text: &str) -> ImportReport {
        let mut inner = self.write();
        self.import_into(&mut inner, text)
    }

    /// Replaces the dictionary by the entries of a dictionary file.
    pub fn load_entries(&self, text: &str) -> ImportReport {
        let mut inner = self.write();
        let mut touched = Vec::new();
        for (id, node) in inner.overlay.nodes.iter_mut().enumerate() {
            if !(node.entries.is_empty() && node.inflected.is_empty()) {
                node.entries.clear();
                node.inflected.clear();
                touched.push(id as u32);
            }
        }
        inner.entries.clear();
        inner.entry_readings.clear();
        inner.reading_chars = 0;
        let mut changed = false;
        for id in touched {
            changed |= self.refresh(&mut inner, id);
        }
        self.changed(changed);
        self.dictionary_revision.fetch_add(1, Ordering::AcqRel);
        self.import_into(&mut inner, text)
    }

    fn import_into(&self, inner: &mut Inner, text: &str) -> ImportReport {
        let mut report = ImportReport::default();
        let mut touched: Vec<u32> = Vec::new();
        let mut reader = dictionary::LineReader::default();
        // What the dictionary has, by identity (reading, word, part of
        // speech; fields hold no tab), with its comment: each entry of the
        // file is looked up here, not among all the entries of its reading,
        // which would be quadratic for a file with many entries under one
        // reading.
        let identity = |e: &UserEntry| format!("{}\t{}\t{}", e.reading, e.word, e.pos);
        let mut known: HashMap<String, String> = inner
            .entries
            .iter()
            .map(|e| (identity(e), e.comment.clone()))
            .collect();
        // Duplicates whose comment differs: the comment is replaced, for all
        // of them in one pass at the end.
        let mut comments: HashMap<String, String> = HashMap::new();
        for line in text.lines() {
            let entry = match reader.read(line) {
                Line::Skip => continue,
                Line::Invalid => {
                    report.invalid_lines += 1;
                    continue;
                }
                Line::Entry(entry) => entry,
            };
            let key = identity(&entry);
            if let Some(comment) = known.get_mut(&key) {
                report.duplicates += 1;
                if *comment != entry.comment {
                    comment.clone_from(&entry.comment);
                    comments.insert(key, entry.comment);
                }
                continue;
            }
            let comment = entry.comment.clone();
            match self.insert_entry(inner, entry, true) {
                Ok(Some(nodes)) => {
                    let added = inner.entries.last().expect("an entry was just added");
                    report.count_added(added);
                    touched.extend(nodes);
                    known.insert(key, comment);
                }
                Ok(None) => report.duplicates += 1,
                Err(_) => report.over_limit += 1,
            }
        }
        if !comments.is_empty() {
            for entry in &mut inner.entries {
                if let Some(comment) = comments.get(&identity(entry)) {
                    entry.comment.clone_from(comment);
                }
            }
            let readings: BTreeSet<&str> =
                inner.entry_readings.iter().map(String::as_str).collect();
            for reading in readings {
                let Some(id) = inner.overlay.find(reading) else {
                    continue;
                };
                for entry in &mut inner.overlay.nodes[id as usize].entries {
                    if let Some(comment) = comments.get(&identity(entry)) {
                        entry.comment.clone_from(comment);
                    }
                }
            }
            self.dictionary_revision.fetch_add(1, Ordering::AcqRel);
        }
        touched.sort_unstable();
        touched.dedup();
        let mut changed = false;
        for id in touched {
            changed |= self.refresh(inner, id);
        }
        self.changed(changed);
        if report.added > 0 {
            self.dictionary_revision.fetch_add(1, Ordering::AcqRel);
        }
        report
    }

    /// The dictionary as a file in the format of [`dictionary`], with
    /// tsubame's own names of parts of speech. A file for another input
    /// method is [`dictionary::export_entries`].
    pub fn dictionary_file(&self) -> String {
        dictionary::format_entries(self.read().entries.iter())
    }

    // ----- learning --------------------------------------------------------

    /// Whether commits teach, and what was learned is applied.
    pub fn learning_enabled(&self) -> bool {
        self.learning.load(Ordering::Acquire)
    }

    /// Switches learning on or off. Off means that nothing is learned *and*
    /// that nothing learned is applied: conversions are those of the system
    /// and user dictionaries alone. What was learned is kept until
    /// [`UserData::clear_learning`].
    pub fn set_learning(&self, on: bool) {
        let mut inner = self.write();
        if self.learning.swap(on, Ordering::AcqRel) != on {
            self.refresh_all(&mut inner);
            self.changed(true);
        }
    }

    /// Forgets everything that was learned.
    pub fn clear_learning(&self) {
        let mut inner = self.write();
        let mut touched = Vec::new();
        for (id, node) in inner.overlay.nodes.iter_mut().enumerate() {
            if !node.lessons.is_empty() {
                // Drop the text, not just the list.
                node.lessons = Vec::new();
                touched.push(id as u32);
            }
        }
        inner.lessons = 0;
        inner.clock = 0;
        for id in touched {
            self.refresh(&mut inner, id);
        }
        self.compact(&mut inner);
        self.changed(true);
        self.learning_revision.fetch_add(1, Ordering::AcqRel);
        drop(inner);
        // What was committed is what was learned from: it goes too.
        self.clear_history();
    }

    /// Number of (reading, spelling) pairs remembered.
    pub fn lesson_count(&self) -> usize {
        self.read().lessons
    }

    /// What the user has taught about writing `reading` as `surface`, as
    /// far as it is to hold against a second lane: the learned change to
    /// that spelling's cost, if the user chose it on purpose often enough
    /// ([`LearningParams::protect_after`] commits marked as their choice,
    /// two by default), or chose against it on purpose
    /// ([`LearningParams::refuse_after`], one). Negative means the user
    /// prefers it, positive that the user has corrected away from it, zero
    /// that nothing is known that holds (the lesson only re-ranks the
    /// candidates), or that learning is switched off, in which case nothing
    /// learned is applied either.
    ///
    /// This is for a second lane that proposes changes to a conversion (the
    /// neural lane): it asks before it overrides a spelling the user chose.
    /// The answer is one number about one pair; nothing else of what was
    /// learned can be read through it.
    pub fn taught(&self, reading: &str, surface: &str) -> i32 {
        if !self.learning_enabled() {
            return 0;
        }
        let inner = self.read();
        let Some(id) = inner.overlay.find(reading) else {
            return 0;
        };
        inner
            .overlay
            .node(id)
            .lessons
            .iter()
            .find(|lesson| lesson.surface == surface)
            .filter(|lesson| {
                let after = if lesson.weight > 0 {
                    self.params.refuse_after
                } else {
                    self.params.protect_after
                };
                lesson.choices >= after
            })
            .map_or(0, |lesson| {
                lesson.effective(inner.clock, self.params.half_life)
            })
    }

    /// Whether the user dictionary has `word` for `reading`.
    pub fn has_entry(&self, reading: &str, word: &str) -> bool {
        let inner = self.read();
        inner.overlay.find(reading).is_some_and(|id| {
            inner
                .overlay
                .node(id)
                .entries
                .iter()
                .any(|entry| entry.word == word)
        })
    }

    /// The learning data as a file (see [`learning`]).
    pub fn learning_file(&self) -> String {
        let inner = self.read();
        learning::write_file(
            inner.clock,
            inner.overlay.nodes.iter().flat_map(|node| {
                node.lessons
                    .iter()
                    .map(move |lesson| (node.reading.as_str(), lesson))
            }),
            self.dict.class_table(),
        )
    }

    /// Replaces what was learned by the contents of a learning file. On
    /// error nothing changes.
    pub fn load_learning(&self, text: &str) -> Result<usize, LearningFileError> {
        let classes = self.dict.class_table().map(|table| learning::Classes {
            table,
            count: self.dict.num_classes(),
        });
        let parsed = learning::parse_file(text, &self.params, classes)?;
        let mut inner = self.write();
        for node in &mut inner.overlay.nodes {
            node.lessons = Vec::new();
        }
        inner.lessons = 0;
        inner.clock = parsed.clock;
        for (reading, lesson) in parsed.lessons {
            let id = inner.overlay.insert(&reading);
            let node = &mut inner.overlay.nodes[id as usize];
            // A file with the same pair twice is not one this code wrote;
            // the first line counts.
            if node.lessons.iter().all(|l| l.surface != lesson.surface) {
                node.lessons.push(lesson);
                inner.lessons += 1;
            }
        }
        self.trim(&mut inner, MAX_LESSONS);
        self.compact(&mut inner);
        self.refresh_all(&mut inner);
        self.changed(true);
        self.learning_revision.fetch_add(1, Ordering::AcqRel);
        Ok(inner.lessons)
    }

    /// Drops the weakest lessons until at most `keep` are left.
    fn trim(&self, inner: &mut Inner, keep: usize) {
        if inner.lessons <= keep {
            return;
        }
        let clock = inner.clock;
        let half_life = self.params.half_life;
        let mut strengths: Vec<i32> = inner
            .overlay
            .nodes
            .iter()
            .flat_map(|node| node.lessons.iter())
            .map(|lesson| lesson.effective(clock, half_life).abs())
            .collect();
        let drop = strengths.len() - keep;
        let (_, &mut threshold, _) = strengths.select_nth_unstable(drop - 1);
        // Everything weaker than the threshold goes, and as many of those at
        // the threshold as needed.
        let mut at_threshold = drop
            - strengths
                .iter()
                .filter(|&&strength| strength < threshold)
                .count();
        let mut touched = Vec::new();
        for (id, node) in inner.overlay.nodes.iter_mut().enumerate() {
            let before = node.lessons.len();
            node.lessons.retain(|lesson| {
                let strength = lesson.effective(clock, half_life).abs();
                if strength < threshold {
                    return false;
                }
                if strength == threshold && at_threshold > 0 {
                    at_threshold -= 1;
                    return false;
                }
                true
            });
            if node.lessons.len() != before {
                touched.push(id as u32);
            }
        }
        inner.lessons = keep;
        let mut changed = false;
        for id in touched {
            changed |= self.refresh(inner, id);
        }
        self.changed(changed);
    }

    /// Rebuilds the index without the nodes that no longer hold anything,
    /// if those have become the larger part of it.
    fn compact(&self, inner: &mut Inner) {
        let live = inner.overlay.live_nodes();
        if inner.overlay.nodes.len() <= 1024 + 8 * live {
            return;
        }
        let old = std::mem::take(&mut inner.overlay);
        for node in old.nodes {
            if !node.is_live() {
                continue;
            }
            let id = inner.overlay.insert(&node.reading);
            let new = &mut inner.overlay.nodes[id as usize];
            new.entries = node.entries;
            new.inflected = node.inflected;
            new.lessons = node.lessons;
        }
        inner.sweep = 0;
        self.refresh_all(inner);
        self.changed(true);
    }

    /// Counts one commit: moves the clock, and looks after a few readings
    /// of the index (see [`SWEEP_PER_COMMIT`]).
    fn tick(&self, inner: &mut Inner) {
        inner.clock = inner.clock.saturating_add(1);
        let nodes = inner.overlay.nodes.len();
        let mut changed = false;
        for _ in 0..SWEEP_PER_COMMIT.min(nodes) {
            inner.sweep = (inner.sweep + 1) % nodes;
            let id = inner.sweep;
            if inner.overlay.nodes[id].lessons.is_empty() {
                continue;
            }
            let clock = inner.clock;
            let node = &mut inner.overlay.nodes[id];
            let before = node.lessons.len();
            node.lessons
                .retain(|lesson| !lesson.is_spent(clock, &self.params));
            let dropped = before - node.lessons.len();
            if dropped > 0 {
                inner.lessons -= dropped;
                self.learning_revision.fetch_add(1, Ordering::AcqRel);
            }
            changed |= self.refresh(inner, id as u32);
        }
        self.changed(changed);
    }

    /// Whether the user dictionary says never to offer `surface` for
    /// `reading` (an entry of the part of speech `抑制単語`).
    pub(crate) fn suppresses(&self, reading: &str, surface: &str) -> bool {
        let inner = self.read();
        inner.overlay.find(reading).is_some_and(|id| {
            inner
                .overlay
                .node(id)
                .entries
                .iter()
                .any(|entry| entry.word == surface && entry.kind() == PosKind::Suppress)
        })
    }

    /// Whether `surface` for `reading` is one of the user's registered words
    /// or a form of one (`映え` of `映える`), whatever the search took it from.
    /// Learned words are not registered, nor are entries that are not
    /// offered (`抑制単語`, `サジェストのみ`).
    pub(crate) fn registers(&self, reading: &str, surface: &str) -> bool {
        let inner = self.read();
        inner
            .overlay
            .find(reading)
            .is_some_and(|id| registered_in(inner.overlay.node(id), surface))
    }

    /// The registered words and forms ([`UserData::registers`]) whose
    /// readings start `chars`: (length of the reading, surface), shortest
    /// reading first.
    pub(crate) fn registered_prefixes(&self, chars: &[char]) -> Vec<(usize, String)> {
        let inner = self.read();
        let mut out = Vec::new();
        let mut node = index::OVERLAY_ROOT;
        for (at, &ch) in chars.iter().enumerate() {
            let Some(next) = inner.overlay.child(node, ch) else {
                break;
            };
            node = next;
            let words = inner.overlay.node(node);
            // A set, not a search of `out`: a reading may carry
            // `MAX_ENTRIES_PER_READING` entries, and forms besides.
            let mut seen: HashSet<&str> = HashSet::new();
            let mut add = |surface| {
                if seen.insert(surface) {
                    out.push((at + 1, surface.to_string()));
                }
            };
            for entry in &words.entries {
                if offered(entry) {
                    add(&entry.word);
                }
            }
            for (form, _) in &words.inflected {
                add(form);
            }
        }
        out
    }

    /// The spellings of `reading` that commits have made cheaper, other than
    /// learned words, with their cost changes (all negative). The
    /// candidate-rewriting stage looks its candidates up here: a symbol the
    /// user chose is no word of any dictionary, so the lesson changes no
    /// conversion, only where the symbol stands in the list.
    pub(crate) fn preferred(&self, reading: &str) -> Vec<(String, i32)> {
        if !self.learning_enabled() {
            return Vec::new();
        }
        let inner = self.read();
        let Some(id) = inner.overlay.find(reading) else {
            return Vec::new();
        };
        let clock = inner.clock;
        inner
            .overlay
            .node(id)
            .lessons
            .iter()
            .filter(|lesson| !lesson.word)
            .map(|lesson| {
                let weight = lesson.effective(clock, self.params.half_life);
                (lesson.surface.clone(), weight)
            })
            .filter(|&(_, weight)| weight < 0)
            .collect()
    }

    /// Whether a word can carry a lesson.
    pub(crate) fn can_learn(&self, reading: &str, surface: &str) -> bool {
        !reading.is_empty()
            && !surface.is_empty()
            && reading.len() <= MAX_LESSON_BYTES
            && surface.len() <= MAX_LESSON_BYTES
            && (self.params.identity || reading != surface)
            && !reading.chars().any(char::is_control)
            && !surface.chars().any(char::is_control)
    }

    /// Adds learned words: stretches of a committed text that the
    /// dictionaries could only spell character by character, and words that
    /// were added to its reading. Each comes with the class it had in the
    /// text, if it had one of its own.
    pub(crate) fn add_words(&self, words: &[NewWord]) -> Vec<Change> {
        let mut inner = self.write();
        let mut changes = Vec::new();
        let mut changed = false;
        for NewWord {
            reading,
            surface,
            class,
        } in words
        {
            if reading.len() > MAX_LESSON_BYTES || surface.len() > MAX_LESSON_BYTES {
                continue;
            }
            let id = inner.overlay.insert(reading);
            let clock = inner.clock;
            let node = &mut inner.overlay.nodes[id as usize];
            match node.lessons.iter_mut().find(|l| l.surface == *surface) {
                Some(lesson) if lesson.word => continue,
                Some(lesson) => {
                    lesson.word = true;
                    lesson.class = *class;
                }
                None => {
                    node.lessons.push(Lesson {
                        surface: surface.clone(),
                        weight: 0,
                        used: clock,
                        word: true,
                        class: *class,
                        choices: 0,
                    });
                    inner.lessons += 1;
                }
            }
            changes.push(Change {
                reading: reading.clone(),
                surface: surface.clone(),
                delta: 0,
                word: true,
                choices: None,
            });
            changed |= self.refresh(&mut inner, id);
        }
        if !changes.is_empty() {
            self.learning_revision.fetch_add(1, Ordering::AcqRel);
        }
        self.changed(changed);
        changes
    }

    /// Counts one commit's choice into its lessons. `changes` is everything
    /// the commit did so far; `chosen`, if the frontend marked the commit as
    /// the user's choice, the words in which it differs from what was on
    /// screen.
    ///
    /// * A pair of `chosen` whose lesson points the way the user chose
    ///   counts one more choice, or one if the commit turned it around.
    ///   Pointing the other way, it counts none.
    /// * Any other lesson the commit moved counts none if the commit turned
    ///   it around or moved it back, and keeps its count if the commit moved
    ///   it further the way it points.
    ///
    /// Returns the changes, for [`UserData::revert`].
    pub(crate) fn count_choices(
        &self,
        changes: &[Change],
        chosen: Option<&[Feature]>,
    ) -> Vec<Change> {
        // What the commit did to each pair, in total, and the pairs chosen.
        let mut pairs: Vec<(&str, &str, i32, i32)> = Vec::new();
        for change in changes.iter().filter(|change| change.delta != 0) {
            match pairs
                .iter_mut()
                .find(|(r, s, _, _)| *r == change.reading && *s == change.surface)
            {
                Some(pair) => pair.2 = pair.2.saturating_add(change.delta),
                None => pairs.push((&change.reading, &change.surface, change.delta, 0)),
            }
        }
        for feature in chosen.unwrap_or_default() {
            match pairs
                .iter_mut()
                .find(|(r, s, _, _)| *r == feature.reading && *s == feature.surface)
            {
                Some(pair) => pair.3 = feature.sign.signum(),
                None => pairs.push((&feature.reading, &feature.surface, 0, feature.sign.signum())),
            }
        }
        let mut inner = self.write();
        let mut counted = Vec::new();
        for (reading, surface, delta, sign) in pairs {
            let Some(id) = inner.overlay.find(reading) else {
                continue;
            };
            let node = &mut inner.overlay.nodes[id as usize];
            let Some(lesson) = node.lessons.iter_mut().find(|l| l.surface == surface) else {
                continue;
            };
            let now = lesson.weight.signum();
            let before = lesson.weight.saturating_sub(delta).signum();
            let choices = if sign != 0 {
                // A chosen spelling is made cheaper (a negative weight), a
                // spelling passed over dearer.
                match (now == -sign, before == now) {
                    (true, true) => lesson.choices.saturating_add(1).min(MAX_CHOICES),
                    (true, false) => 1,
                    (false, _) => 0,
                }
            } else if delta.signum() == now && before == now {
                lesson.choices
            } else {
                0
            };
            if choices != lesson.choices {
                counted.push(Change {
                    reading: reading.to_string(),
                    surface: surface.to_string(),
                    delta: 0,
                    word: false,
                    choices: Some(lesson.choices),
                });
                lesson.choices = choices;
            }
        }
        // Nothing the conversion reads changed, only what the neural lane
        // is told; the file has.
        if !counted.is_empty() {
            self.learning_revision.fetch_add(1, Ordering::AcqRel);
        }
        counted
    }

    /// Cancels the lessons that point against `features`: a pair the
    /// committed text has (a positive sign) loses a lesson that makes it
    /// dearer, and a pair of the text it replaced (a negative sign) one that
    /// makes it cheaper. See [`LearningParams::cancel_contrary`]. Returns
    /// what was changed, for [`UserData::revert`].
    pub(crate) fn cancel(&self, features: &[Feature]) -> Vec<Change> {
        self.cancel_lessons(features, false)
    }

    /// Like [`UserData::cancel`], for a commit of what the neural lane wrote
    /// (`Session::commit_verified`): only lessons that are not the user's
    /// choices go. A lesson chosen [`CHOSEN_TWICE`] or more stays, and so
    /// does one that holds against the lane ([`UserData::taught`]) and any
    /// lesson for a word the user registered.
    pub(crate) fn cancel_unchosen(&self, features: &[Feature]) -> Vec<Change> {
        self.cancel_lessons(features, true)
    }

    fn cancel_lessons(&self, features: &[Feature], unchosen_only: bool) -> Vec<Change> {
        let mut inner = self.write();
        let clock = inner.clock;
        let half_life = self.params.half_life;
        let mut changes = Vec::new();
        let mut changed = false;
        for feature in features {
            let Some(id) = inner.overlay.find(&feature.reading) else {
                continue;
            };
            let node = &mut inner.overlay.nodes[id as usize];
            let Some(at) = node
                .lessons
                .iter()
                .position(|lesson| lesson.surface == feature.surface)
            else {
                continue;
            };
            let registered = node
                .entries
                .iter()
                .any(|entry| entry.word == feature.surface);
            let lesson = &mut node.lessons[at];
            let before = lesson.effective(clock, half_life);
            let contrary = (feature.sign > 0 && before > 0) || (feature.sign < 0 && before < 0);
            if !contrary {
                continue;
            }
            if unchosen_only {
                // As `taught` decides what holds.
                let holds_after = if lesson.weight > 0 {
                    self.params.refuse_after
                } else {
                    self.params.protect_after
                };
                if registered || lesson.choices >= CHOSEN_TWICE || lesson.choices >= holds_after {
                    continue;
                }
            }
            let choices = lesson.choices;
            lesson.choices = 0;
            // A learned word stays a word; any other lesson goes, and
            // undoing the commit puts it back.
            lesson.weight = 0;
            lesson.used = clock;
            if !lesson.word {
                node.lessons.remove(at);
                inner.lessons -= 1;
            }
            changes.push(Change {
                reading: feature.reading.clone(),
                surface: feature.surface.clone(),
                delta: -before,
                word: false,
                choices: Some(choices),
            });
            changed |= self.refresh(&mut inner, id);
        }
        if !changes.is_empty() {
            self.learning_revision.fetch_add(1, Ordering::AcqRel);
        }
        self.changed(changed);
        changes
    }

    /// One learning step: the committed text lost to the converter's choice
    /// by `gap`; `features` are the words in which the two differ. Returns
    /// what was changed, for [`UserData::revert`]; nothing if no word can
    /// carry the lesson.
    pub(crate) fn teach(&self, features: &[Feature], gap: i32) -> Vec<Change> {
        let has_chosen = features.iter().any(|f| f.sign > 0);
        let used: Vec<&Feature> = features
            .iter()
            .filter(|f| f.sign != 0 && (f.sign > 0 || self.params.penalize || !has_chosen))
            .collect();
        let occurrences: usize = used.iter().map(|f| f.sign.unsigned_abs() as usize).sum();
        let step = learning::step_size(gap, occurrences, &self.params);
        if step == 0 {
            return Vec::new();
        }
        let mut targets: Vec<(String, String, i32)> = Vec::new();
        for feature in used {
            let delta = step.saturating_mul(feature.sign);
            targets.push((feature.reading.clone(), feature.surface.clone(), delta));
        }
        let mut inner = self.write();
        let clock = inner.clock;
        let mut changes = Vec::new();
        let mut changed = false;
        for (reading, surface, delta) in targets {
            let id = inner.overlay.insert(&reading);
            let node = &mut inner.overlay.nodes[id as usize];
            let at = match node.lessons.iter().position(|l| l.surface == surface) {
                Some(at) => at,
                None => {
                    node.lessons.push(Lesson {
                        surface: surface.clone(),
                        weight: 0,
                        used: clock,
                        word: false,
                        class: None,
                        choices: 0,
                    });
                    inner.lessons += 1;
                    inner.overlay.nodes[id as usize].lessons.len() - 1
                }
            };
            let node = &mut inner.overlay.nodes[id as usize];
            // A lesson about a reading renews everything known about it.
            let half_life = self.params.half_life;
            for lesson in &mut node.lessons {
                lesson.weight = lesson.effective(clock, half_life);
                lesson.used = clock;
            }
            let lesson = &mut node.lessons[at];
            let before = lesson.weight;
            let limit = self.params.max_weight;
            // Chosen words get cheaper, rejected ones dearer.
            lesson.weight = before.saturating_sub(delta).clamp(-limit, limit);
            changes.push(Change {
                reading,
                surface,
                delta: lesson.weight - before,
                word: false,
                choices: None,
            });
            changed |= self.refresh(&mut inner, id);
        }
        if inner.lessons > MAX_LESSONS + LESSON_SLACK {
            self.trim(&mut inner, MAX_LESSONS);
            self.compact(&mut inner);
        }
        self.learning_revision.fetch_add(1, Ordering::AcqRel);
        self.changed(changed);
        changes
    }

    /// Counts a commit, and renews the lessons of the (reading, spelling)
    /// pairs of its words: a lesson in constant use does not fade.
    /// Only those: a lesson about another spelling of the same reading
    /// fades unless it is taught again, so a spelling the user passed over
    /// once is not held against them for as long as they go on writing the
    /// reading.
    pub(crate) fn confirm<'a>(&self, pairs: impl Iterator<Item = (&'a str, &'a str)>) {
        let mut inner = self.write();
        let clock = inner.clock;
        let half_life = self.params.half_life;
        let mut changed = false;
        for (reading, surface) in pairs {
            let Some(id) = inner.overlay.find(reading) else {
                continue;
            };
            let node = &mut inner.overlay.nodes[id as usize];
            let Some(lesson) = node
                .lessons
                .iter_mut()
                .find(|l| l.surface == surface && clock.saturating_sub(l.used) >= RENEW_AFTER)
            else {
                continue;
            };
            // Renewing stops the fading; it does not give back what has
            // faded already, beyond the commits a lesson in use waits for
            // its renewal: if that wait faded too, at every renewal, a
            // lesson in constant use would fade as fast as one never used.
            lesson.weight = lesson.effective(clock.saturating_sub(RENEW_AFTER), half_life);
            lesson.used = clock;
            self.learning_revision.fetch_add(1, Ordering::AcqRel);
            changed |= self.refresh(&mut inner, id);
        }
        self.changed(changed);
        self.tick(&mut inner);
    }

    // ----- the input history -----------------------------------------------

    fn history(&self) -> MutexGuard<'_, History> {
        // Every change leaves the history consistent.
        self.history.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A number that changes whenever what [`UserData::history_file`]
    /// would write changes.
    pub fn history_revision(&self) -> u64 {
        self.history_revision.load(Ordering::Acquire)
    }

    fn history_changed(&self) {
        self.history_revision.fetch_add(1, Ordering::AcqRel);
    }

    /// Number of (reading, text) pairs in the input history.
    pub fn history_count(&self) -> usize {
        self.history().len()
    }

    /// What the user committed whose reading begins with `prefix` (and
    /// continues with one of `next`, if given), of the texts `wanted` takes:
    /// see [`History::predict_if`]. Nothing while learning is off.
    pub fn suggest_history(
        &self,
        prefix: &str,
        next: Option<&[char]>,
        n: usize,
        wanted: impl Fn(&str) -> bool,
    ) -> Vec<Found> {
        if !self.learning_enabled() {
            return Vec::new();
        }
        self.history().predict_if(prefix, next, n, wanted)
    }

    /// Records one commit in the input history: `pairs` are (reading,
    /// text). What the user had taken off the suggestions and commits again
    /// may be suggested again. Returns what to give [`UserData::revert_history`] to take it
    /// back. Nothing is recorded while learning is off.
    pub(crate) fn record_history(&self, pairs: &[(String, String)]) -> Vec<Recorded> {
        if !self.learning_enabled() || pairs.is_empty() {
            return Vec::new();
        }
        let mut history = self.history();
        history.tick();
        let mut recorded: Vec<Recorded> = pairs
            .iter()
            .filter_map(|(reading, text)| history.record(reading, text))
            .collect();
        drop(history);
        self.history_changed();
        for record in &mut recorded {
            record.shown = self.show_committed(record.reading(), record.text());
        }
        recorded
    }

    /// Takes a recording back.
    pub(crate) fn revert_history(&self, recorded: &[Recorded]) {
        if recorded.is_empty() {
            return;
        }
        self.history().revert(recorded);
        self.history_changed();
        for record in recorded.iter().filter(|record| !record.shown.is_empty()) {
            self.change_hidden(|hidden| {
                for reading in &record.shown {
                    hidden.hide(reading, record.text());
                }
            });
        }
    }

    /// Forgets `text` for `reading` in the input history. Returns how many
    /// pairs went (0 or 1).
    pub fn forget_history(&self, reading: &str, text: &str) -> usize {
        let removed = self.history().forget(reading, text);
        if removed > 0 {
            self.history_changed();
        }
        removed
    }

    /// Forgets the whole input history, and what was taken off the
    /// suggestions with it.
    pub fn clear_history(&self) {
        self.history().clear();
        self.history_changed();
        self.change_hidden(Hidden::clear);
    }

    /// The input history as a file (see [`History::file`]).
    pub fn history_file(&self) -> String {
        self.history().file()
    }

    /// Replaces the input history by the contents of a history file, but for
    /// long numbers that an earlier version kept
    /// (`History::drop_long_numbers`). Returns whether there were any, so
    /// that the file is to be written again. On error nothing changes.
    pub fn load_history(&self, text: &str) -> Result<bool, HistoryFileError> {
        let mut parsed = History::parse(text)?;
        let dropped = parsed.drop_long_numbers();
        *self.history() = parsed;
        self.history_changed();
        Ok(dropped > 0)
    }

    /// Whether there is a history file that cannot be read yet. The input
    /// history begins anew, until [`UserData::load_older_history`] brings
    /// the file or this says that it will not come.
    pub fn expect_older_history(&self, expected: bool) {
        self.history().expect_older(expected);
    }

    /// [`UserData::load_history`], for the file that
    /// [`UserData::expect_older_history`] was about: it goes under what was
    /// recorded meanwhile, and is not used if the history was cleared since.
    pub fn load_older_history(&self, text: &str) -> Result<(), HistoryFileError> {
        let mut parsed = History::parse(text)?;
        parsed.drop_long_numbers();
        self.history().put_on(parsed);
        self.history_changed();
        Ok(())
    }

    // ----- what was taken off the suggestions ------------------------------

    /// What the user took off the suggestions, as it is now.
    pub fn hidden(&self) -> Arc<Hidden> {
        // Every change leaves the list consistent.
        Arc::clone(&self.hidden.read().unwrap_or_else(|p| p.into_inner()))
    }

    fn change_hidden<R>(&self, change: impl FnOnce(&mut Hidden) -> R) -> R {
        let mut hidden = self.hidden.write().unwrap_or_else(|p| p.into_inner());
        let result = change(Arc::make_mut(&mut hidden));
        drop(hidden);
        self.hidden_revision.fetch_add(1, Ordering::AcqRel);
        result
    }

    /// A number that changes whenever what [`Hidden::file`] would write
    /// changes.
    pub fn hidden_revision(&self) -> u64 {
        self.hidden_revision.load(Ordering::Acquire)
    }

    /// Takes `text` for `reading` off the suggestions: out of the input
    /// history, and if a dictionary would go on offering it, also on the
    /// list of what is not suggested. Conversions stay as they are, and so
    /// does the user dictionary. Returns whether there was anything to take
    /// off: false for a pair that nothing offers.
    pub fn forget_suggestion(&self, reading: &str, text: &str) -> bool {
        let removed = self.forget_history(reading, text) > 0;
        let hidden = self.offered_by_dictionaries(reading, text)
            && (self.hidden().has(reading, text)
                || self.change_hidden(|hidden| hidden.hide(reading, text)));
        removed || hidden
    }

    /// Whether the system dictionary or the user dictionary offers `text`
    /// for `reading` while the user types.
    fn offered_by_dictionaries(&self, reading: &str, text: &str) -> bool {
        let chars = reading.chars().count();
        let registered = {
            let inner = self.read();
            inner.overlay.find(reading).is_some_and(|id| {
                let entries = &inner.overlay.node(id).entries;
                entries.iter().any(|entry| {
                    entry.word == text
                        && match entry.kind() {
                            PosKind::Suppress => false,
                            PosKind::SuggestionOnly => true,
                            // Offered on the way to its reading only.
                            PosKind::Class(_) | PosKind::Unknown => chars > 1,
                        }
                })
            })
        };
        registered
            || (chars > crate::convert::suggest::DICTIONARY_MIN_CHARS
                && self.dict.predicts(reading, text)
                && !self.suppresses(reading, text))
    }

    /// Puts a pair back among the suggestions. Returns whether it was off.
    pub fn show_suggestion(&self, reading: &str, text: &str) -> bool {
        self.hidden().concerns(text) && self.change_hidden(|hidden| hidden.remove(reading, text))
    }

    /// The user committed `text` for `reading`: see [`Hidden::show`].
    fn show_committed(&self, reading: &str, text: &str) -> Vec<String> {
        // Hardly any commit changes the list: the others copy nothing.
        if !self.hidden().concerns(text) {
            return Vec::new();
        }
        self.change_hidden(|hidden| hidden.show(reading, text))
    }

    /// Puts back among the suggestions what is taken off them and is not in
    /// `list`, which is in the form of [`Hidden::list`]; what `list` has
    /// besides is passed over. False, and nothing changes, if a line of it
    /// is no pair.
    pub fn keep_hidden(&self, list: &str) -> bool {
        let mut kept = HashSet::new();
        for line in list.lines() {
            let Some(pair) = line.split_once('\t') else {
                return false;
            };
            kept.insert(pair);
        }
        self.change_hidden(|hidden| {
            let shown: Vec<(String, String)> = hidden
                .pairs()
                .into_iter()
                .filter(|pair| !kept.contains(pair))
                .map(|(reading, text)| (reading.to_string(), text.to_string()))
                .collect();
            for (reading, text) in &shown {
                hidden.remove(reading, text);
            }
        });
        true
    }

    /// Replaces the list of what is not suggested by the contents of its
    /// file. On error nothing changes.
    pub fn load_hidden(&self, text: &str) -> Result<(), HistoryFileError> {
        let parsed = Hidden::parse(text)?;
        self.change_hidden(|hidden| *hidden = parsed);
        Ok(())
    }

    /// Whether there is such a file that cannot be read yet, as
    /// [`UserData::expect_older_history`].
    pub fn expect_older_hidden(&self, expected: bool) {
        let mut hidden = self.hidden.write().unwrap_or_else(|p| p.into_inner());
        Arc::make_mut(&mut hidden).expect_older(expected);
    }

    /// [`UserData::load_hidden`], for the file that
    /// [`UserData::expect_older_hidden`] was about.
    pub fn load_older_hidden(&self, text: &str) -> Result<(), HistoryFileError> {
        let parsed = Hidden::parse(text)?;
        self.change_hidden(|hidden| hidden.put_on(parsed));
        Ok(())
    }

    /// User-dictionary entries whose reading begins with `prefix`, longer
    /// than it unless the entry is one to suggest only (`サジェストのみ`,
    /// whose reading is what triggers it), and continuing with one of
    /// `next` if given: (reading, word, suggestion only), in reading order,
    /// at most `n`, of the words `wanted` takes. Words that only suppress
    /// (`抑制単語`) are not offered.
    pub fn suggest_entries(
        &self,
        prefix: &str,
        next: Option<&[char]>,
        n: usize,
        wanted: impl Fn(&str) -> bool,
    ) -> Vec<(String, String, bool)> {
        if n == 0 || prefix.is_empty() {
            return Vec::new();
        }
        let inner = self.read();
        let mut found = Vec::new();
        let range = inner.entry_readings.range::<str, _>((
            std::ops::Bound::Included(prefix),
            std::ops::Bound::Unbounded,
        ));
        for reading in range {
            let Some(rest) = reading.strip_prefix(prefix) else {
                break;
            };
            let first = rest.chars().next();
            if let (Some(next), Some(first)) = (next, first)
                && !next.contains(&first)
            {
                continue;
            }
            let Some(id) = inner.overlay.find(reading) else {
                continue;
            };
            for entry in &inner.overlay.node(id).entries {
                let only = entry.kind() == PosKind::SuggestionOnly;
                let offered = match entry.kind() {
                    PosKind::Suppress => false,
                    // Typed in full: a suggestion-only word is offered for
                    // its own reading, and only then if nothing is pending.
                    _ if first.is_none() => only && next.is_none(),
                    _ => true,
                };
                if offered && wanted(&entry.word) {
                    found.push((reading.clone(), entry.word.clone(), only));
                    if found.len() == n {
                        return found;
                    }
                }
            }
        }
        found
    }

    /// Takes a commit's changes back.
    pub(crate) fn revert(&self, changes: &[Change]) {
        let mut inner = self.write();
        let clock = inner.clock;
        let mut changed = false;
        let mut touched = Vec::new();
        for change in changes.iter().rev() {
            let Some(id) = inner.overlay.find(&change.reading) else {
                continue;
            };
            let node = &mut inner.overlay.nodes[id as usize];
            let at = match node
                .lessons
                .iter()
                .position(|l| l.surface == change.surface)
            {
                Some(at) => at,
                // Removed by the commit (`UserData::cancel`), or dropped
                // since: what the change took away is put back.
                None if !change.word && change.delta != 0 => {
                    node.lessons.push(Lesson {
                        surface: change.surface.clone(),
                        weight: 0,
                        used: clock,
                        word: false,
                        class: None,
                        choices: 0,
                    });
                    inner.lessons += 1;
                    inner.overlay.nodes[id as usize].lessons.len() - 1
                }
                None => continue,
            };
            let node = &mut inner.overlay.nodes[id as usize];
            let lesson = &mut node.lessons[at];
            lesson.weight = lesson.weight.saturating_sub(change.delta);
            if let Some(choices) = change.choices {
                lesson.choices = choices;
            }
            if change.word {
                lesson.word = false;
                lesson.class = None;
            }
            if !touched.contains(&id) {
                touched.push(id);
            }
        }
        // A lesson back at nothing goes, once every change is taken back: a
        // pair can be changed more than once by one commit (cancelled, then
        // stepped), and the earlier change needs the lesson to be there.
        for id in touched {
            let node = &mut inner.overlay.nodes[id as usize];
            let before = node.lessons.len();
            node.lessons
                .retain(|lesson| lesson.weight != 0 || lesson.word);
            inner.lessons -= before - inner.overlay.nodes[id as usize].lessons.len();
            changed |= self.refresh(&mut inner, id);
        }
        if !changes.is_empty() {
            self.learning_revision.fetch_add(1, Ordering::AcqRel);
        }
        self.changed(changed);
    }
}

/// Whether the user dictionary offers this entry as a word.
fn offered(entry: &UserEntry) -> bool {
    matches!(entry.kind(), PosKind::Class(_) | PosKind::Unknown)
}

/// Whether `surface` is a registered word or form of `node`'s reading.
fn registered_in(node: &index::Node, surface: &str) -> bool {
    node.entries
        .iter()
        .any(|entry| entry.word == surface && offered(entry))
        || node.inflected.iter().any(|(form, _)| &**form == surface)
}

/// Whether `surface` is a number and nothing else: digits of either width
/// or kanji numerals, with or without commas between the thousands.
fn is_written_number(surface: &str) -> bool {
    let plain: String = surface.chars().filter(|&c| c != ',' && c != '，').collect();
    crate::rewrite::number::written(&plain).is_some()
}

#[cfg(test)]
mod tests;
