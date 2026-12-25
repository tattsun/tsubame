//! Reconversion (再変換): converting again text that is already written.
//!
//! [`Session::reconvert`] reads the text back ([`crate::reverse`]), makes
//! that reading the session's, and returns the text split into phrases as
//! the converter would split it, each phrase written as it is in the text.
//! From there it is an ordinary conversion: [`Session::phrases`] and
//! [`Session::phrase_candidates`] work on it, with the original spellings
//! pinned as the frontend shows them.
//!
//! What a reconversion teaches is narrower than what a commit teaches
//! ([`Session::commit_reconversion`]): the text was not written by this
//! session, perhaps not by the user, so only what the user changed in it is
//! learned.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use super::lattice::ExtraWord;
use super::{CommitReport, MAX_READING_CHARS, Phrase, Session, Word};
use crate::dict::Entry;
use crate::reverse::{self, Source};
use crate::user::UserData;
use crate::user::learning::Change;

/// Word cost given to a stretch of the text that the converter cannot write
/// from its reading (half-width katakana), so that the text can still be
/// spelled. It only has to be finite: the text is asked for exactly.
const UNWRITABLE_COST: i16 = 10000;

/// Characters on each side of a caret that [`Session::reconvert_in`] reads
/// to find the phrase there. A phrase is rarely longer than a dozen; the
/// rest only gives the phrases near the caret their context.
const CARET_WINDOW_CHARS: usize = 32;

/// A text made a conversion again: see [`Session::reconvert`].
#[derive(Clone, PartialEq, Eq)]
pub struct Reconversion {
    /// The reading the session now has.
    pub reading: String,
    /// The text in phrases, each written as in the text. Their readings in
    /// order are `reading`.
    pub phrases: Vec<Phrase>,
}

/// Sizes only: the text was selected in somebody's document.
impl std::fmt::Debug for Reconversion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reconversion")
            .field("reading_bytes", &self.reading.len())
            .field("phrases", &self.phrases.len())
            .finish()
    }
}

impl Session {
    /// Makes `text`, which is already written, the conversion of this
    /// session: the reading becomes the reading of `text`
    /// ([`reverse::reading_of`]), and the text is returned in phrases, each
    /// written as in `text`.
    ///
    /// The left context is left as it was set: the text before `text`, if
    /// the caller knows it ([`Session::reconvert_in`] sets it). The last
    /// commit can still be taken back.
    ///
    /// `None`, and the session unchanged, if the text cannot be read back
    /// (empty, longer than [`reverse::MAX_TEXT_CHARS`], with a line break or
    /// another control character) or its reading is longer than
    /// [`MAX_READING_CHARS`].
    pub fn reconvert(&mut self, text: &str) -> Option<Reconversion> {
        let found = reverse::reading_of(&self.dict, self.user.as_deref(), text)?;
        if found.reading.chars().count() > MAX_READING_CHARS {
            return None;
        }
        // From nothing, so that no word added to an earlier reading stays.
        self.set_reading("");
        self.set_reading(&found.reading);
        let unknown = self.dict.unknown_id();
        let mut at = 0;
        for word in &found.words {
            let len = word.reading.chars().count();
            if word.source == Source::HalfWidth {
                let class = Entry {
                    left_id: unknown,
                    right_id: unknown,
                    cost: UNWRITABLE_COST,
                };
                self.add_word(at, at + len, &word.surface, class);
            }
            at += len;
        }
        let phrases = self.phrases_of(text).unwrap_or_else(|| {
            // Not expected: every word reverse lookup uses is one the
            // converter has. The text is then one phrase.
            vec![Phrase {
                reading: found.reading.clone(),
                text: text.to_string(),
                words: Vec::new(),
            }]
        });
        Some(Reconversion {
            reading: found.reading,
            phrases,
        })
    }

    /// Reconverts part of a line of text: the characters `start..end` of
    /// `text`, or, if that is empty, the phrase at the caret `start`. The
    /// text before the part becomes the left context. Returns the part, as
    /// a range of characters of `text`, and what [`Session::reconvert`]
    /// returns for it.
    ///
    /// At a caret, the text around it is read and split into phrases. The
    /// phrase the caret is in is taken; between two phrases, the one before
    /// it (a caret is most often just after what was written), unless that
    /// one has no letter in it (punctuation, spaces) and the one after
    /// has. `None`, with the session's reading and left context as they
    /// were (the class of the word before the cursor may be forgotten), if
    /// nothing there can be reconverted, or if the range is not within
    /// `text`.
    pub fn reconvert_in(
        &mut self,
        text: &str,
        start: usize,
        end: usize,
    ) -> Option<(Range<usize>, Reconversion)> {
        let chars: Vec<char> = text.chars().collect();
        if start > end || end > chars.len() {
            return None;
        }
        let range = if start < end {
            start..end
        } else {
            self.phrase_at(&chars, start)?
        };
        let before: String = chars[..range.start].iter().collect();
        let part: String = chars[range.clone()].iter().collect();
        let context = self.left_context.clone();
        self.set_left_context(&before);
        match self.reconvert(&part) {
            Some(found) => Some((range, found)),
            None => {
                self.set_left_context(&context);
                None
            }
        }
    }

    /// The phrase at character `caret` of `chars`; see
    /// [`Session::reconvert_in`]. Afterwards the session's reading and left
    /// context are what they were; words added to the reading are gone.
    fn phrase_at(&mut self, chars: &[char], caret: usize) -> Option<Range<usize>> {
        let low = caret.saturating_sub(CARET_WINDOW_CHARS);
        let high = (caret + CARET_WINDOW_CHARS).min(chars.len());
        let window: String = chars[low..high].iter().collect();
        let reading = self.reading();
        let context = self.left_context.clone();
        self.set_left_context(&chars[..low].iter().collect::<String>());
        let found = self.reconvert(&window);
        self.set_left_context(&context);
        self.set_reading(&reading);
        let mut ranges = Vec::new();
        let mut at = low;
        for phrase in found?.phrases {
            let len = phrase.text.chars().count();
            ranges.push(at..at + len);
            at += len;
        }
        if let Some(inside) = ranges.iter().find(|r| r.start < caret && caret < r.end) {
            return Some(inside.clone());
        }
        let has_letter =
            |range: &Range<usize>| chars[range.clone()].iter().any(|c| c.is_alphanumeric());
        let before = ranges.iter().find(|r| r.end == caret);
        let after = ranges.iter().find(|r| r.start == caret);
        match (before, after) {
            (Some(before), Some(after)) if !has_letter(before) && has_letter(after) => {
                Some(after.clone())
            }
            (Some(before), _) => Some(before.clone()),
            (None, after) => after.cloned(),
        }
    }

    /// `text`, a spelling of the current reading, in phrases.
    fn phrases_of(&mut self, text: &str) -> Option<Vec<Phrase>> {
        let (_, words) = self.path_of(text)?;
        let mut phrases = Vec::new();
        let mut start = 0;
        for index in 1..=words.len() {
            if index == words.len() || self.starts_phrase(&words[index - 1], &words[index]) {
                phrases.push(self.phrase(&words[start..index]));
                start = index;
            }
        }
        Some(phrases)
    }

    /// The user committed `text` for a reading that [`Session::reconvert`]
    /// made from `original`.
    ///
    /// Like [`Session::commit`], except for what is learned. The original
    /// text was not converted by this session and may not be the user's
    /// own, so it teaches nothing: committing it unchanged learns nothing,
    /// and where the user changed some of it, only the changed stretches
    /// teach, each as if it had been typed and corrected on its own (against
    /// the converter's own first choice for it). What it taught is taken
    /// back by [`Session::undo_commit`] like any commit's.
    ///
    /// The input history that suggestions come from follows the same rule:
    /// an unchanged reconversion records nothing, and a changed one only
    /// the phrases (文節) the user changed.
    pub fn commit_reconversion(&mut self, text: &str, original: &str) -> CommitReport {
        self.commit_reconversion_as(text, original, false)
    }

    /// [`Session::commit_reconversion`], for a text the frontend says the
    /// user chose, as [`Session::commit_chosen`] is to
    /// [`Session::commit`].
    pub fn commit_reconversion_chosen(&mut self, text: &str, original: &str) -> CommitReport {
        self.commit_reconversion_as(text, original, true)
    }

    fn commit_reconversion_as(&mut self, text: &str, original: &str, chosen: bool) -> CommitReport {
        self.refresh();
        self.lattice.begin();
        let learner = self.user.clone().filter(|user| {
            user.learning_enabled() && !self.private && self.teaching && text != original
        });
        let (changes, recorded) = match &learner {
            Some(user) => {
                let pairs = self.changed_history_pairs(text, original);
                let about = match (chosen, self.path_of(text), self.path_of(original)) {
                    (true, Some((_, words)), Some((_, before))) => {
                        self.differing_words(user, &words, &before, &[])
                    }
                    _ => Vec::new(),
                };
                let mut changes = self.learn_changes(user, text, original, chosen);
                let counted = user.count_choices(&changes, chosen.then_some(&about[..]));
                changes.extend(counted);
                // Converted again with what was learned, for the class of
                // the last word.
                self.refresh();
                (changes, user.record_history(&pairs))
            }
            None => (Vec::new(), Vec::new()),
        };
        // Everything else a commit does, without its learning and without
        // recording it.
        let user = self.user.take();
        let mut report = self.commit(text);
        self.user = user;
        report.learned = changes.len();
        match &mut self.last_commit {
            Some(last) => {
                last.changes = changes;
                last.recorded = recorded;
            }
            // Not reachable (a private session learns nothing), but a
            // recording that cannot be taken back must not stay.
            None => {
                if let Some(user) = &self.user {
                    user.revert_history(&recorded);
                }
            }
        }
        report
    }

    /// What a reconversion committed as `text` puts into the input history:
    /// the phrases of `text` in which the user changed `original`, by the
    /// rules of a commit's phrases (a reading of two characters or more, not
    /// only particles). The rest of the text was in the document and is not
    /// the user's typing.
    fn changed_history_pairs(&mut self, text: &str, original: &str) -> Vec<(String, String)> {
        let (Some((_, chosen)), Some((_, before))) = (self.path_of(text), self.path_of(original))
        else {
            return Vec::new();
        };
        let regions = self.changed_regions(&chosen, &before);
        let mut pairs: Vec<(String, String)> = Vec::new();
        for phrase in self.history_phrases(text, &chosen) {
            let changed = regions
                .iter()
                .any(|&(start, end)| phrase.span.start < end && start < phrase.span.end);
            if changed
                && phrase.worth_suggesting
                && !pairs
                    .iter()
                    .any(|(r, t)| *r == phrase.reading && *t == phrase.text)
            {
                pairs.push((phrase.reading, phrase.text));
            }
        }
        pairs
    }

    /// Learns from the stretches in which `text` differs from `original`,
    /// both spellings of the current reading. `choice`: the user chose
    /// `text`, as for [`Session::commit_chosen`].
    fn learn_changes(
        &mut self,
        user: &Arc<UserData>,
        text: &str,
        original: &str,
        choice: bool,
    ) -> Vec<Change> {
        let (Some((_, chosen)), Some((_, before))) = (self.path_of(text), self.path_of(original))
        else {
            return Vec::new();
        };
        let extras = self.lattice.extras_within(self.lattice.len());
        let mut changes = Vec::new();
        for (start, end) in self.changed_regions(&chosen, &before) {
            let reading: String = self.lattice.chars[start..end].iter().collect();
            let wanted: String = chosen
                .iter()
                .filter(|word| word.start >= start && word.end <= end)
                .map(|word| self.surface_of(word))
                .collect();
            // The stretch on its own, with the words added to this reading
            // that lie in it (it may need them to be spelled).
            let mut part = Session::with_user_data(Arc::clone(user));
            part.set_reading(&reading);
            for word in extras
                .iter()
                .map(|extra| &extra.word)
                .filter(|word| word.start as usize >= start && word.end as usize <= end)
            {
                part.insert_extra(ExtraWord {
                    start: word.start - start as u32,
                    end: word.end - start as u32,
                    ..word.clone()
                });
            }
            let (_, step, _) = part.learn(user, &wanted, None, choice, None);
            changes.extend(step);
        }
        changes
    }

    /// The stretches of the reading, as character ranges, in which two
    /// paths through it write different text. Each starts and ends where
    /// both paths have a word boundary.
    fn changed_regions(&self, a: &[Word], b: &[Word]) -> Vec<(usize, usize)> {
        let ends: HashSet<usize> = a.iter().map(|word| word.end).collect();
        let text = |words: &[Word], start: usize, end: usize| -> String {
            words
                .iter()
                .filter(|word| word.start >= start && word.end <= end)
                .map(|word| self.surface_of(word))
                .collect()
        };
        let mut regions: Vec<(usize, usize)> = Vec::new();
        let mut start = 0;
        for end in b
            .iter()
            .map(|word| word.end)
            .filter(|end| ends.contains(end))
        {
            if text(a, start, end) != text(b, start, end) {
                match regions.last_mut() {
                    Some((_, last)) if *last == start => *last = end,
                    _ => regions.push((start, end)),
                }
            }
            start = end;
        }
        regions
    }
}
