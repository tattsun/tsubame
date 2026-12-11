//! The word lattice over a reading, built one character at a time.
//!
//! The lattice does not depend on context or constraints: it only records which
//! dictionary readings match which stretch of the input. It is the part of the
//! work that is cheapest to reuse between keystrokes, because appending a
//! character can only add words that *end* at the new character.

use std::sync::Arc;

use crate::dict::{Dictionary, TRIE_ROOT};
use crate::kana::char_to_katakana;
use crate::user::index::{OVERLAY_ROOT, Overlay};

/// Word ids below this value are dictionary entry ids.
pub(crate) const EXTRA_BASE: u32 = 0x4000_0000;
/// Word ids from [`EXTRA_BASE`] up to this value are indices into
/// [`Lattice::extra`]; the ids from this value on are the fallback words
/// below, the user's words ([`USER_BASE`]) and [`BOS_WORD`].
pub(crate) const UNKNOWN_BASE: u32 = 0x8000_0000;
/// The input character itself, as a word the dictionary does not know.
pub(crate) const UNKNOWN_IDENTITY: u32 = UNKNOWN_BASE;
/// The input character in katakana.
pub(crate) const UNKNOWN_KATAKANA: u32 = UNKNOWN_BASE + 1;
/// Word ids from here up to [`BOS_WORD`] are words of the user's own (the
/// user dictionary, learned words): index `id - USER_BASE` into
/// [`Lattice::user_words`].
pub(crate) const USER_BASE: u32 = UNKNOWN_BASE + 0x100;
/// The beginning-of-sentence pseudo word.
pub(crate) const BOS_WORD: u32 = u32::MAX;

/// A cost change that removes a word from the lattice (a suppressed word).
pub(crate) const SUPPRESS: i32 = i32::MAX;

/// [`Incoming::tag`](super::tableau::Incoming) of a word that no pair lesson
/// starts with.
pub(crate) const NO_TAG: u32 = 0;

/// A lesson about a dictionary entry that holds only directly after one
/// word: the word with tag `after` (see [`PairContext::tags`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pair {
    pub entry: u32,
    pub after: u32,
    pub change: i32,
}

/// What was learned about pairs of words, for the dictionary entries of one
/// reading.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PairContext {
    /// Lessons that hold after one word only, sorted by entry and tag.
    pub pairs: Box<[Pair]>,
    /// (entry, tag) for the entries that some pair lesson holds after,
    /// sorted by entry. A tag stands for a (reading, spelling).
    pub tags: Box<[(u32, u32)]>,
}

impl PairContext {
    /// The lessons of `entry` that hold after one word only.
    #[inline]
    pub fn pairs_of(&self, entry: u32) -> &[Pair] {
        let start = self.pairs.partition_point(|p| p.entry < entry);
        let end = start + self.pairs[start..].partition_point(|p| p.entry == entry);
        &self.pairs[start..end]
    }

    /// The tag of `entry`, or [`NO_TAG`].
    #[inline]
    pub fn tag_of(&self, entry: u32) -> u32 {
        self.tags
            .binary_search_by_key(&entry, |&(e, _)| e)
            .map_or(NO_TAG, |at| self.tags[at].1)
    }
}

/// Whether `word` is an input character passed through because no
/// dictionary has a word there.
#[inline]
pub(crate) fn is_fallback(word: u32) -> bool {
    (UNKNOWN_BASE..USER_BASE).contains(&word)
}

/// A word that is not in the system dictionary: an entry of the user
/// dictionary or a word learned from what the user committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UserWord {
    pub left_id: u16,
    pub right_id: u16,
    /// Word cost, with what was learned about the word already applied.
    pub cost: i32,
    pub surface: Arc<str>,
}

/// Word cost of an unknown single character kept as typed.
///
/// Mozc-style costs are roughly `-500 * ln(probability)`; ordinary words cost
/// about 2000..9000. Unknown characters are priced above any real word so
/// that they are used only where the dictionary has nothing, and to make
/// every reading convertible.
pub(crate) const UNKNOWN_IDENTITY_COST: i32 = 15000;
/// Word cost of an unknown single character rendered in katakana.
pub(crate) const UNKNOWN_KATAKANA_COST: i32 = 16000;

/// A run of words that share a reading: the stretch `start..end` of the input,
/// where `end` is implied by which list the span is stored in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Span {
    pub start: u32,
    /// First word id; dictionary entries `first..first + count`, one of the
    /// `UNKNOWN_*` ids with `count == 1`, or the user's words
    /// `first..first + count` from [`USER_BASE`] up.
    pub first: u32,
    pub count: u32,
    /// For dictionary entries with learned cost changes: one more than the
    /// index of their list in [`Lattice::adjusts`]. Zero for none.
    pub adjust: u32,
    /// For dictionary entries with lessons about pairs of words: one more
    /// than the index of their [`PairContext`] in [`Lattice::contexts`]. Zero for
    /// none.
    pub context: u32,
}

/// A word that is in this lattice only: added for the current reading by
/// [`crate::Session::add_word`], not taken from the dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtraWord {
    pub start: u32,
    pub end: u32,
    pub surface: String,
    pub left_id: u16,
    pub right_id: u16,
    pub cost: i32,
    /// A word of the candidate-rewriting stage ([`crate::rewrite`]): only a
    /// search for a text that it spells may use it, never the search for
    /// the best conversion.
    pub special: bool,
    /// Whether committing a text that contains the word teaches it.
    pub learned: bool,
    /// Whether committing a text that contains the word is remembered as a
    /// preference for it (see `rewrite::Lesson`).
    pub preferred: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Lattice {
    pub chars: Vec<char>,
    /// Words added for this reading. Entries are never moved, so that word
    /// ids stay valid; ones whose span has been cut off are simply no longer
    /// referenced by `ends`.
    pub extra: Vec<ExtraWord>,
    /// `cursors[p]` is the trie path for the input starting at `p`: element
    /// `k` is the trie node reached after `k + 1` characters. It stops growing
    /// once the trie has no continuation.
    cursors: Vec<Vec<u32>>,
    /// `ends[q]` lists the spans ending at position `q` (`ends[0]` is empty).
    pub ends: Vec<Vec<Span>>,
    /// Like `cursors`, for the trie of the user's own readings.
    overlay_cursors: Vec<Vec<u32>>,
    /// The user's words that match somewhere, copied in when they matched:
    /// the lattice stays valid whatever happens to the user's data later.
    pub user_words: Vec<UserWord>,
    /// Learned cost changes of dictionary entries, as (entry id, change)
    /// lists sorted by entry id; see [`Span::adjust`].
    adjusts: Vec<Arc<[(u32, i32)]>>,
    /// Lessons about pairs of words; see [`Span::context`].
    contexts: Vec<Arc<PairContext>>,
    /// `marks[p]`: lengths of `user_words`, `adjusts` and `contexts` after
    /// `p` characters.
    marks: Vec<(u32, u32, u32)>,
}

impl Lattice {
    pub fn new() -> Self {
        Lattice {
            chars: Vec::new(),
            extra: Vec::new(),
            cursors: Vec::new(),
            ends: vec![Vec::new()],
            overlay_cursors: Vec::new(),
            user_words: Vec::new(),
            adjusts: Vec::new(),
            contexts: Vec::new(),
            marks: vec![(0, 0, 0)],
        }
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    /// The learned cost changes of a span's dictionary entries (usually
    /// none).
    #[inline]
    pub fn adjusts_of(&self, span: &Span) -> &[(u32, i32)] {
        match span.adjust {
            0 => &[],
            n => &self.adjusts[n as usize - 1],
        }
    }

    /// The lessons about pairs of words of a span's dictionary entries
    /// (usually none).
    #[inline]
    pub fn context_of(&self, span: &Span) -> Option<&PairContext> {
        match span.context {
            0 => None,
            n => Some(&self.contexts[n as usize - 1]),
        }
    }

    /// The user's word with id `word`.
    #[inline]
    pub fn user_word(&self, word: u32) -> &UserWord {
        &self.user_words[(word - USER_BASE) as usize]
    }

    /// Appends one character and records every word that ends at it:
    /// dictionary words, and the user's own from `overlay` if there is one.
    pub fn push(&mut self, dict: &Dictionary, overlay: Option<&Overlay>, ch: char) {
        let old_len = self.chars.len();
        self.chars.push(ch);
        self.cursors.push(Vec::new());
        self.overlay_cursors.push(Vec::new());
        let mut spans = Vec::new();

        // Only starts within the longest reading's length can still be alive.
        let window_start = old_len.saturating_sub(dict.max_key_units());
        for (start, path) in self.cursors.iter_mut().enumerate().skip(window_start) {
            // Alive means the trie matched every character from `start` up to
            // the previous end of input.
            if path.len() != old_len - start {
                continue;
            }
            let node = path.last().copied().unwrap_or(TRIE_ROOT);
            let Some(next) = dict.child_char(node, ch) else {
                continue;
            };
            path.push(next);
            let entries = dict.node_entries(next);
            if !entries.is_empty() {
                spans.push(Span {
                    start: start as u32,
                    first: entries.start,
                    count: entries.end - entries.start,
                    adjust: 0,
                    context: 0,
                });
            }
        }

        if let Some(overlay) = overlay.filter(|overlay| !overlay.is_empty()) {
            let dictionary_spans = spans.len();
            let window_start = old_len.saturating_sub(overlay.max_key_chars());
            for (start, path) in self
                .overlay_cursors
                .iter_mut()
                .enumerate()
                .skip(window_start)
            {
                if path.len() != old_len - start {
                    continue;
                }
                let node = path.last().copied().unwrap_or(OVERLAY_ROOT);
                let Some(next) = overlay.child(node, ch) else {
                    continue;
                };
                path.push(next);
                let found = overlay.node(next);
                if (!found.adjusts.is_empty() || found.context.is_some())
                    && let Some(span) = spans[..dictionary_spans]
                        .iter_mut()
                        .find(|span| span.start as usize == start)
                {
                    if !found.adjusts.is_empty() {
                        self.adjusts.push(Arc::clone(&found.adjusts));
                        span.adjust = self.adjusts.len() as u32;
                    }
                    if let Some(context) = &found.context {
                        self.contexts.push(Arc::clone(context));
                        span.context = self.contexts.len() as u32;
                    }
                }
                if !found.words.is_empty() {
                    spans.push(Span {
                        start: start as u32,
                        first: USER_BASE + self.user_words.len() as u32,
                        count: found.words.len() as u32,
                        adjust: 0,
                        context: 0,
                    });
                    self.user_words.extend(found.words.iter().cloned());
                }
            }
        }

        // Fallback words for the new character, so that every reading has at
        // least one path and so that constraints can ask for plain kana.
        spans.push(Span {
            start: old_len as u32,
            first: UNKNOWN_IDENTITY,
            count: 1,
            adjust: 0,
            context: 0,
        });
        if char_to_katakana(ch) != ch {
            spans.push(Span {
                start: old_len as u32,
                first: UNKNOWN_KATAKANA,
                count: 1,
                adjust: 0,
                context: 0,
            });
        }
        self.ends.push(spans);
        self.marks.push((
            self.user_words.len() as u32,
            self.adjusts.len() as u32,
            self.contexts.len() as u32,
        ));
    }

    /// Adds a word over `start..end` and returns false if the span is not
    /// inside the reading. Adding the same word twice has no effect.
    pub fn add_extra(&mut self, word: ExtraWord) -> bool {
        let (start, end) = (word.start as usize, word.end as usize);
        if start >= end || end > self.chars.len() || word.surface.is_empty() {
            return false;
        }
        let live = self.ends[end].iter().any(|span| {
            (EXTRA_BASE..UNKNOWN_BASE).contains(&span.first)
                && self.extra[(span.first - EXTRA_BASE) as usize] == word
        });
        if !live {
            let id = EXTRA_BASE + self.extra.len() as u32;
            self.ends[end].push(Span {
                start: word.start,
                first: id,
                count: 1,
                adjust: 0,
                context: 0,
            });
            self.extra.push(word);
        }
        true
    }

    /// The added words that lie within the first `len` characters and are
    /// still part of the lattice, in the order they were added.
    pub fn extras_within(&self, len: usize) -> Vec<ExtraWord> {
        let mut ids: Vec<u32> = self
            .ends
            .iter()
            .take(len + 1)
            .flatten()
            .filter(|span| (EXTRA_BASE..UNKNOWN_BASE).contains(&span.first))
            .map(|span| span.first)
            .collect();
        ids.sort_unstable();
        ids.into_iter()
            .map(|id| self.extra[(id - EXTRA_BASE) as usize].clone())
            .collect()
    }

    /// Drops everything after the first `len` characters.
    pub fn truncate(&mut self, len: usize) {
        if len == 0 {
            self.extra.clear();
        }
        if len >= self.chars.len() {
            return;
        }
        self.chars.truncate(len);
        self.cursors.truncate(len);
        self.ends.truncate(len + 1);
        for (start, path) in self.cursors.iter_mut().enumerate() {
            path.truncate(len - start);
        }
        self.overlay_cursors.truncate(len);
        for (start, path) in self.overlay_cursors.iter_mut().enumerate() {
            path.truncate(len - start);
        }
        self.marks.truncate(len + 1);
        let (user_words, adjusts, contexts) = self.marks[len];
        self.user_words.truncate(user_words as usize);
        self.adjusts.truncate(adjusts as usize);
        self.contexts.truncate(contexts as usize);
    }

    /// Surface of an unknown word ending at position `end`.
    pub fn unknown_surface(&self, word: u32, end: usize) -> char {
        let ch = self.chars[end - 1];
        if word == UNKNOWN_KATAKANA {
            char_to_katakana(ch)
        } else {
            ch
        }
    }
}
