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
    /// The left context is cleared: the text before the reconverted one is
    /// not known here. The last commit can still be taken back.
    ///
    /// `None`, and the session unchanged, if the text cannot be read back
    /// (empty, longer than [`reverse::MAX_TEXT_CHARS`], with a line break)
    /// or its reading is longer than [`MAX_READING_CHARS`].
    pub fn reconvert(&mut self, text: &str) -> Option<Reconversion> {
        let found = reverse::reading_of(&self.dict, self.user.as_deref(), text)?;
        if found.reading.chars().count() > MAX_READING_CHARS {
            return None;
        }
        self.set_left_context("");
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
    pub fn commit_reconversion(&mut self, text: &str, original: &str) -> CommitReport {
        self.refresh();
        let learner = self
            .user
            .clone()
            .filter(|user| user.learning_enabled() && !self.private && text != original);
        let changes = match &learner {
            Some(user) => {
                let changes = self.learn_changes(user, text, original);
                // Converted again with what was learned, for the class of
                // the last word.
                self.refresh();
                changes
            }
            None => Vec::new(),
        };
        // Everything else a commit does, without its learning.
        let user = self.user.take();
        let mut report = self.commit(text);
        self.user = user;
        report.learned = changes.len();
        if let Some(last) = &mut self.last_commit {
            last.changes = changes;
        }
        report
    }

    /// Learns from the stretches in which `text` differs from `original`,
    /// both spellings of the current reading.
    fn learn_changes(&mut self, user: &Arc<UserData>, text: &str, original: &str) -> Vec<Change> {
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
                .filter(|word| word.start as usize >= start && word.end as usize <= end)
            {
                part.insert_extra(ExtraWord {
                    start: word.start - start as u32,
                    end: word.end - start as u32,
                    ..word.clone()
                });
            }
            let (_, step) = part.learn(user, &wanted, None);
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
