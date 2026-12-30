//! What was learned and what was committed, as lists a person reads and
//! deletes from: the settings program's page of what tsubame has learned.
//!
//! Three lists, each a page at a time:
//!
//! * the spellings that commits made cheaper or dearer
//!   ([`LessonKind::Spellings`]);
//! * the words learned from commits that no dictionary has
//!   ([`LessonKind::Words`]);
//! * the input history ([`UserData::history_entries`]).
//!
//! Each is in the order of last use, the most recent first, and can be
//! narrowed to the pairs whose reading or text contains a search. Lessons
//! that have faded away ([`super::learning`]: spent) are not listed: they
//! hardly change a conversion any more, and are dropped when the sweep
//! reaches them.
//!
//! **No dates.** "Last use" is the commit clock of the learning file and of
//! the history, which counts commits, not time; nothing here knows when the
//! user typed anything, and nothing is added that would.
//!
//! Forgetting one pair ([`UserData::forget_lesson`], and
//! [`UserData::forget_history`] for the history) removes it from memory at
//! once and from its file at the next save. It touches nothing else: not
//! the other spellings of the same reading, and not a damaged file set
//! aside (which [`UserData::clear_learning`]'s caller deletes).

use std::cmp::Ordering;
use std::fmt;
use std::sync::atomic::Ordering as AtomicOrdering;

use super::UserData;

/// Which lessons [`UserData::lessons`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LessonKind {
    /// What commits taught about spellings the dictionaries have: one
    /// made cheaper because the user chose it, or dearer because the user
    /// chose another.
    Spellings,
    /// Words learned from commits that no dictionary has, each offered as
    /// a word of its own.
    Words,
}

/// One lesson, as [`UserData::lessons`] lists it.
#[derive(Clone, PartialEq, Eq)]
pub struct ListedLesson {
    /// The reading.
    pub reading: String,
    /// The spelling, or the learned word.
    pub surface: String,
    /// The change to the spelling's cost after fading: negative if the
    /// user chose it, positive if the user chose another spelling instead.
    /// A learned word that no correction has touched since it was learned
    /// has 0.
    pub weight: i32,
    /// The commit clock when it was last taught or used. Not a time.
    pub used: u32,
    /// Whether it is a learned word.
    pub word: bool,
}

/// What the user wrote: sizes only.
impl fmt::Debug for ListedLesson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListedLesson")
            .field("reading_bytes", &self.reading.len())
            .field("surface_bytes", &self.surface.len())
            .field("weight", &self.weight)
            .field("used", &self.used)
            .field("word", &self.word)
            .finish()
    }
}

/// One pair of the input history, as [`UserData::history_entries`] lists
/// it.
#[derive(Clone, PartialEq, Eq)]
pub struct ListedEntry {
    /// The reading.
    pub reading: String,
    /// What was committed for it.
    pub text: String,
    /// The history's commit clock at its last use. Not a time.
    pub used: u32,
}

/// What the user wrote: sizes only.
impl fmt::Debug for ListedEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListedEntry")
            .field("reading_bytes", &self.reading.len())
            .field("text_bytes", &self.text.len())
            .field("used", &self.used)
            .finish()
    }
}

/// A page of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    /// How many items match the search, on all pages together.
    pub total: usize,
    /// The ones asked for, in the list's order.
    pub items: Vec<T>,
}

/// A search, folded as the comparison needs it: a reading in katakana
/// finds readings in hiragana, and letters match whatever their case. Empty
/// (or only spaces) finds everything.
pub struct Search {
    reading: String,
    text: String,
}

/// What the user looks for: sizes only.
impl fmt::Debug for Search {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Search")
            .field("text_bytes", &self.text.len())
            .finish()
    }
}

impl Search {
    pub fn new(search: &str) -> Search {
        let trimmed = search.trim();
        Search {
            reading: crate::kana::to_hiragana(trimmed),
            text: trimmed.to_lowercase(),
        }
    }

    /// Whether a pair is one of those searched for.
    pub fn matches(&self, reading: &str, text: &str) -> bool {
        self.text.is_empty()
            || reading.contains(&self.reading)
            || text.contains(&self.text)
            || (text.chars().any(char::is_uppercase) && text.to_lowercase().contains(&self.text))
    }
}

/// The items `start..start + count` of `found` in the order `order`, the
/// rest left unsorted: a page costs a partition and a sort of the page.
fn page_of<T>(
    mut found: Vec<T>,
    start: usize,
    count: usize,
    order: impl Fn(&T, &T) -> Ordering,
) -> Vec<T> {
    let end = start.saturating_add(count).min(found.len());
    if start >= end {
        return Vec::new();
    }
    if end < found.len() {
        found.select_nth_unstable_by(end, &order);
        found.truncate(end);
    }
    found.sort_unstable_by(&order);
    found.drain(..start);
    found
}

impl UserData {
    /// One page of what was learned, of one kind: the lessons whose
    /// reading or spelling contains `search` (all if it is empty), most
    /// recently used first, from the `start`th, at most `count`. Spent
    /// lessons are left out. With `count` 0 only the total is counted.
    ///
    /// The lessons are listed whether learning is on or off: off keeps
    /// them, and the user may want to see what is kept.
    pub fn lessons(
        &self,
        kind: LessonKind,
        search: &str,
        start: usize,
        count: usize,
    ) -> Page<ListedLesson> {
        let search = Search::new(search);
        let inner = self.read();
        let clock = inner.clock;
        let words = kind == LessonKind::Words;
        let found: Vec<(&str, &super::learning::Lesson)> = inner
            .overlay
            .nodes
            .iter()
            .filter(|node| !node.lessons.is_empty())
            .flat_map(|node| {
                node.lessons
                    .iter()
                    .map(move |lesson| (node.reading.as_str(), lesson))
            })
            .filter(|(reading, lesson)| {
                lesson.word == words
                    && !lesson.is_spent(clock, &self.params)
                    && search.matches(reading, &lesson.surface)
            })
            .collect();
        let total = found.len();
        let items = page_of(found, start, count, |a, b| {
            b.1.used
                .cmp(&a.1.used)
                .then_with(|| a.0.cmp(b.0))
                .then_with(|| a.1.surface.cmp(&b.1.surface))
        })
        .into_iter()
        .map(|(reading, lesson)| ListedLesson {
            reading: reading.to_string(),
            surface: lesson.surface.clone(),
            weight: lesson.effective(clock, self.params.half_life),
            used: lesson.used,
            word: lesson.word,
        })
        .collect();
        Page { total, items }
    }

    /// Forgets what was learned about writing `reading` as `surface`, a
    /// learned word included: the pair is removed as if no commit had ever
    /// taught it, and conversions no longer apply it. The other spellings
    /// of the reading keep what they were taught. Returns whether there
    /// was such a pair.
    ///
    /// Gone from memory at once; from the learning file at the next save
    /// (the learning revision moves). [`UserData::generation`] moves too,
    /// which tells whoever kept a result made with the pair (the neural
    /// lane) that it is out of date.
    pub fn forget_lesson(&self, reading: &str, surface: &str) -> bool {
        let mut inner = self.write();
        let Some(id) = inner.overlay.find(reading) else {
            return false;
        };
        let node = &mut inner.overlay.nodes[id as usize];
        let Some(at) = node.lessons.iter().position(|l| l.surface == surface) else {
            return false;
        };
        node.lessons.remove(at);
        if node.lessons.is_empty() {
            // Drop the list's memory too, as clearing does.
            node.lessons = Vec::new();
        }
        inner.lessons -= 1;
        self.refresh(&mut inner, id);
        self.compact(&mut inner);
        self.changed(true);
        self.learning_revision.fetch_add(1, AtomicOrdering::AcqRel);
        true
    }

    /// One page of the input history: the pairs whose reading or text
    /// contains `search` (all if it is empty), most recently used first,
    /// from the `start`th, at most `count`. With `count` 0 only the total
    /// is counted. One pair is forgotten with [`UserData::forget_history`].
    pub fn history_entries(&self, search: &str, start: usize, count: usize) -> Page<ListedEntry> {
        let search = Search::new(search);
        let history = self.history();
        let found: Vec<(&str, &str, u32)> = history
            .pairs()
            .filter(|(reading, text, _)| search.matches(reading, text))
            .collect();
        let total = found.len();
        let items = page_of(found, start, count, |a, b| {
            b.2.cmp(&a.2)
                .then_with(|| a.0.cmp(b.0))
                .then_with(|| a.1.cmp(b.1))
        })
        .into_iter()
        .map(|(reading, text, used)| ListedEntry {
            reading: reading.to_string(),
            text: text.to_string(),
            used,
        })
        .collect();
        Page { total, items }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::Session;
    use crate::testutil::mini_dict;
    use crate::user::learning::{LearningParams, MAX_LESSONS};

    /// A learning file with `lessons`: (reading, surface, weight, used,
    /// word), at clock `clock`.
    fn learning_file(clock: u32, lessons: &[(&str, &str, i32, u32, bool)]) -> String {
        let mut body = format!("#tsubame-learning\t1\n#clock\t{clock}\n");
        for (reading, surface, weight, used, word) in lessons {
            let flag = if *word { 'w' } else { '-' };
            body.push_str(&format!("{reading}\t{surface}\t{weight}\t{used}\t{flag}\n"));
        }
        let checksum = crate::dict::fnv1a64(body.as_bytes());
        body.push_str(&format!("#end\t{}\t{checksum:016x}\n", lessons.len()));
        body
    }

    fn pairs(page: &Page<ListedLesson>) -> Vec<(&str, &str)> {
        page.items
            .iter()
            .map(|l| (l.reading.as_str(), l.surface.as_str()))
            .collect()
    }

    fn best(session: &mut Session, reading: &str) -> String {
        session.set_reading(reading);
        let text = session.best().unwrap().text;
        session.clear();
        text
    }

    #[test]
    fn lessons_are_listed_by_last_use_and_searched() {
        let user = UserData::new(mini_dict());
        let file = learning_file(
            100,
            &[
                ("とき", "時", 900, 90, false),
                ("とき", "とき", -900, 90, false),
                ("はし", "箸", -500, 99, false),
                ("あめ", "飴", -700, 10, false),
                ("つばめ", "ツバメ", 0, 95, true),
                ("てすと", "Test", -600, 50, false),
            ],
        );
        user.load_learning(&file).unwrap();

        let all = user.lessons(LessonKind::Spellings, "", 0, 100);
        assert_eq!(all.total, 5);
        assert_eq!(
            pairs(&all),
            [
                ("はし", "箸"),
                ("とき", "とき"),
                ("とき", "時"),
                ("てすと", "Test"),
                ("あめ", "飴"),
            ],
            "most recently used first; then by reading and spelling"
        );
        assert_eq!(all.items[0].weight, -500);
        assert_eq!(all.items[0].used, 99);
        assert!(all.items.iter().all(|l| !l.word));

        let words = user.lessons(LessonKind::Words, "", 0, 100);
        assert_eq!(pairs(&words), [("つばめ", "ツバメ")]);
        assert!(words.items[0].word);

        // Searched by reading (katakana finds hiragana) or by spelling
        // (whatever the case of its letters).
        let found = user.lessons(LessonKind::Spellings, "トキ", 0, 100);
        assert_eq!(pairs(&found), [("とき", "とき"), ("とき", "時")]);
        let found = user.lessons(LessonKind::Spellings, " 時 ", 0, 100);
        assert_eq!(pairs(&found), [("とき", "時")]);
        let found = user.lessons(LessonKind::Spellings, "tes", 0, 100);
        assert_eq!(pairs(&found), [("てすと", "Test")]);
        let found = user.lessons(LessonKind::Words, "ばめ", 0, 100);
        assert_eq!(found.total, 1);
        let found = user.lessons(LessonKind::Words, "とき", 0, 100);
        assert_eq!((found.total, found.items.len()), (0, 0));

        // Pages.
        let page = user.lessons(LessonKind::Spellings, "", 1, 2);
        assert_eq!(page.total, 5);
        assert_eq!(pairs(&page), [("とき", "とき"), ("とき", "時")]);
        let page = user.lessons(LessonKind::Spellings, "", 4, 10);
        assert_eq!(pairs(&page), [("あめ", "飴")]);
        let page = user.lessons(LessonKind::Spellings, "", 5, 10);
        assert_eq!((page.total, page.items.len()), (5, 0));
        let page = user.lessons(LessonKind::Spellings, "", usize::MAX, usize::MAX);
        assert_eq!((page.total, page.items.len()), (5, 0));
        let counted = user.lessons(LessonKind::Spellings, "", 0, 0);
        assert_eq!((counted.total, counted.items.len()), (5, 0));
        // Every page together is the whole list, each lesson once.
        let mut paged = Vec::new();
        for start in (0..5).step_by(2) {
            paged.extend(user.lessons(LessonKind::Spellings, "", start, 2).items);
        }
        assert_eq!(paged, all.items);

        // Listed whether learning is on or not.
        user.set_learning(false);
        assert_eq!(user.lessons(LessonKind::Spellings, "", 0, 100), all);
    }

    #[test]
    fn spent_lessons_are_not_listed() {
        let params = LearningParams::default();
        let user = UserData::new(mini_dict());
        let h = params.half_life;
        let clock = 10 * h;
        let file = learning_file(
            clock,
            &[
                // Faded below the smallest weight kept: spent.
                ("はし", "箸", -800, clock - 5 * h, false),
                ("はし", "橋", 800, clock - h, false),
                // A learned word is kept for four half-lives of disuse.
                ("つばめ", "ツバメ", 0, clock - 5 * h, true),
                ("すずめ", "スズメ", 0, clock - 3 * h, true),
            ],
        );
        user.load_learning(&file).unwrap();
        let spellings = user.lessons(LessonKind::Spellings, "", 0, 10);
        assert_eq!(pairs(&spellings), [("はし", "橋")]);
        assert_eq!(spellings.items[0].weight, 400, "the weight after fading");
        let words = user.lessons(LessonKind::Words, "", 0, 10);
        assert_eq!(pairs(&words), [("すずめ", "スズメ")]);
    }

    /// Every lesson holds against the neural lane, however it was taught, so
    /// that [`UserData::taught`] reads them all.
    fn holds() -> crate::user::learning::LearningParams {
        crate::user::learning::LearningParams {
            protect_after: 0,
            refuse_after: 0,
            ..Default::default()
        }
    }

    #[test]
    fn a_forgotten_lesson_is_gone_from_conversions_and_from_the_file() {
        let dict = mini_dict();
        let user = UserData::with_params(Arc::clone(&dict), holds());
        let mut session = Session::with_user_data(Arc::clone(&user));
        assert_eq!(best(&mut session, "はし"), "橋");
        session.set_reading("はし");
        session.commit("箸");
        session.clear();
        assert_eq!(best(&mut session, "はし"), "箸");
        // One lesson for the spelling chosen, one for the one it beat.
        assert!(user.taught("はし", "箸") < 0);
        assert!(user.taught("はし", "橋") > 0);
        let lessons = user.lesson_count();

        let revision = user.learning_revision();
        let generation = user.generation();
        assert!(user.forget_lesson("はし", "箸"));
        assert_eq!(user.taught("はし", "箸"), 0);
        assert!(
            user.taught("はし", "橋") > 0,
            "the other spelling keeps its lesson"
        );
        assert_eq!(user.lesson_count(), lessons - 1);
        assert_ne!(
            user.learning_revision(),
            revision,
            "the file is written again"
        );
        assert_ne!(user.generation(), generation, "conversions are made again");
        assert!(!user.forget_lesson("はし", "箸"), "only once");
        assert!(!user.forget_lesson("はし", "端"), "never taught");
        assert!(
            !user.forget_lesson("いぬ", "犬"),
            "a reading nothing was learned about"
        );

        assert!(user.forget_lesson("はし", "橋"));
        assert_eq!(user.taught("はし", "橋"), 0);
        assert_eq!(best(&mut session, "はし"), "橋", "the dictionary's again");
        assert_eq!(user.lessons(LessonKind::Spellings, "はし", 0, 10).total, 0);

        // The file is what is left: a reload brings back nothing forgotten.
        let file = user.learning_file();
        let again = UserData::with_params(Arc::clone(&dict), holds());
        again.load_learning(&file).unwrap();
        assert_eq!(again.lesson_count(), user.lesson_count());
        assert_eq!(again.taught("はし", "箸"), 0);
        assert_eq!(again.taught("はし", "橋"), 0);
        let mut other = Session::with_user_data(Arc::clone(&again));
        assert_eq!(best(&mut other, "はし"), "橋");
    }

    #[test]
    fn a_forgotten_word_is_no_longer_offered() {
        let dict = mini_dict();
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        session.set_reading("つばめ");
        session.commit("ツバメ");
        session.clear();
        let words = user.lessons(LessonKind::Words, "", 0, 10);
        assert_eq!(pairs(&words), [("つばめ", "ツバメ")]);
        assert_eq!(best(&mut session, "つばめ"), "ツバメ");

        assert!(user.forget_lesson("つばめ", "ツバメ"));
        assert_eq!(user.lessons(LessonKind::Words, "", 0, 10).total, 0);
        assert_ne!(best(&mut session, "つばめ"), "ツバメ");
        let reloaded = UserData::new(Arc::clone(&dict));
        reloaded.load_learning(&user.learning_file()).unwrap();
        assert_eq!(reloaded.lessons(LessonKind::Words, "", 0, 10).total, 0);
    }

    #[test]
    fn clearing_still_forgets_everything() {
        let user = UserData::new(mini_dict());
        let mut session = Session::with_user_data(Arc::clone(&user));
        session.set_reading("はし");
        session.commit("箸");
        session.set_reading("つばめ");
        session.commit("ツバメ");
        assert!(user.lessons(LessonKind::Spellings, "", 0, 10).total > 0);
        assert!(user.history_entries("", 0, 10).total > 0);
        user.clear_learning();
        assert_eq!(user.lessons(LessonKind::Spellings, "", 0, 10).total, 0);
        assert_eq!(user.lessons(LessonKind::Words, "", 0, 10).total, 0);
        assert_eq!(user.history_entries("", 0, 10).total, 0);
    }

    #[test]
    fn the_history_is_listed_by_last_use_and_searched() {
        let user = UserData::new(mini_dict());
        let mut session = Session::with_user_data(Arc::clone(&user));
        for (reading, text) in [
            ("はし", "箸"),
            ("てんき", "天気"),
            ("はし", "橋"),
            ("はしる", "走る"),
        ] {
            session.set_reading(reading);
            session.commit(text);
        }
        // Used again: first now.
        session.set_reading("てんき");
        session.commit("天気");
        let texts = |page: &Page<ListedEntry>| -> Vec<String> {
            page.items.iter().map(|e| e.text.clone()).collect()
        };
        let all = user.history_entries("", 0, 10);
        assert_eq!(all.total, 4);
        assert_eq!(texts(&all), ["天気", "走る", "橋", "箸"]);
        assert_eq!(all.items[0].reading, "てんき");
        // A part of the reading anywhere in it, in katakana too.
        assert_eq!(
            texts(&user.history_entries("ハシ", 0, 10)),
            ["走る", "橋", "箸"]
        );
        assert_eq!(texts(&user.history_entries("しる", 0, 10)), ["走る"]);
        assert_eq!(texts(&user.history_entries("走る", 0, 10)), ["走る"]);
        let page = user.history_entries("", 1, 2);
        assert_eq!(page.total, 4);
        assert_eq!(texts(&page), ["走る", "橋"]);
        assert_eq!(user.history_entries("", 0, 0).items.len(), 0);

        assert_eq!(user.forget_history("はし", "橋"), 1);
        assert_eq!(
            texts(&user.history_entries("", 0, 10)),
            ["天気", "走る", "箸"]
        );
        let reloaded = UserData::new(mini_dict());
        reloaded.load_history(&user.history_file()).unwrap();
        assert_eq!(
            texts(&reloaded.history_entries("", 0, 10)),
            ["天気", "走る", "箸"]
        );
    }

    #[test]
    fn a_page_of_a_full_store_is_made_without_sorting_all_of_it() {
        // The store at its limit, every lesson used at another commit.
        let user = UserData::new(mini_dict());
        let mut file = format!("#tsubame-learning\t1\n#clock\t{MAX_LESSONS}\n");
        for n in 0..MAX_LESSONS {
            file.push_str(&format!("よみ{n}\t読{n}\t-900\t{n}\t-\n"));
        }
        let checksum = crate::dict::fnv1a64(file.as_bytes());
        file.push_str(&format!("#end\t{MAX_LESSONS}\t{checksum:016x}\n"));
        assert_eq!(user.load_learning(&file), Ok(MAX_LESSONS));
        let first = user.lessons(LessonKind::Spellings, "", 0, 3);
        assert_eq!(first.total, MAX_LESSONS);
        let owned = |page: &Page<ListedLesson>| -> Vec<(String, String)> {
            page.items
                .iter()
                .map(|l| (l.reading.clone(), l.surface.clone()))
                .collect()
        };
        let expected: Vec<(String, String)> = (MAX_LESSONS - 3..MAX_LESSONS)
            .rev()
            .map(|n| (format!("よみ{n}"), format!("読{n}")))
            .collect();
        assert_eq!(owned(&first), expected);
        let tail = user.lessons(LessonKind::Spellings, "", MAX_LESSONS - 2, 10);
        assert_eq!(pairs(&tail), [("よみ1", "読1"), ("よみ0", "読0")]);
    }
}
