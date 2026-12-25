//! The word lattice over a reading, built one character at a time.
//!
//! The lattice does not depend on context or constraints: it only records which
//! dictionary readings match which stretch of the input. It is the part of the
//! work that is cheapest to reuse between keystrokes, because appending a
//! character can only add words that *end* at the new character.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::MAX_READING_CHARS;
use crate::dict::{Dictionary, TRIE_ROOT};
use crate::kana::char_to_katakana;
use crate::user::index::{OVERLAY_ROOT, Overlay};

/// Word ids below this value are dictionary entry ids.
pub(crate) const EXTRA_BASE: u32 = 0x4000_0000;
/// Word ids from [`EXTRA_BASE`] up to this value are the words added to this
/// lattice ([`Lattice::extra`]); the ids from this value on are the fallback
/// words below, the user's words ([`USER_BASE`]) and [`BOS_WORD`].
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
/// about 2000..9000. Unknown characters are priced above nearly every word,
/// so that they are used where the dictionary has nothing better, and to
/// make every reading convertible.
pub(crate) const UNKNOWN_IDENTITY_COST: i32 = 15000;
/// Word cost of an unknown single character rendered in katakana.
pub(crate) const UNKNOWN_KATAKANA_COST: i32 = 16000;

/// A run of words that share a reading: the stretch `start..end` of the input,
/// where `end` is implied by which list the span is stored in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Span {
    pub start: u32,
    /// First word id; dictionary entries `first..first + count`, one of the
    /// `UNKNOWN_*` ids or an added word (from [`EXTRA_BASE`] up) with
    /// `count == 1`, or the user's words `first..first + count` from
    /// [`USER_BASE`] up.
    pub first: u32,
    pub count: u32,
    /// For dictionary entries with learned cost changes: one more than the
    /// index of their list in [`Lattice::adjusts`]. Zero for none.
    pub adjust: u32,
}

/// A word that is in this lattice only: added for the current reading (by
/// [`crate::Session::add_word`], or by a search for a given text), not taken
/// from the dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtraWord {
    pub start: u32,
    pub end: u32,
    pub surface: String,
    pub left_id: u16,
    pub right_id: u16,
    pub cost: i32,
    /// A word of the candidate-rewriting stage ([`crate::rewrite`]), or one
    /// taken from the text on screen: only a search for a text that it
    /// spells may use it, never the search for the best conversion.
    pub special: bool,
    /// Whether committing a text that contains the word teaches it.
    pub learned: bool,
    /// Whether committing a text that contains the word is remembered as a
    /// preference for it (see `rewrite::Lesson`).
    pub preferred: bool,
}

/// How many added words a lattice holds at most, whatever adds them: half of
/// them special ones ([`ExtraWord::special`]), half others, so that neither
/// kind takes the other's room. A text on screen has no more words than the
/// reading has characters, so the words of two of them fit.
pub(crate) const MAX_EXTRA_WORDS: usize = 4 * MAX_READING_CHARS;
/// How many bytes the added words' surfaces have together at most, shared
/// like [`MAX_EXTRA_WORDS`].
pub(crate) const MAX_EXTRA_BYTES: usize = 256 * 1024;

/// An added word in the lattice.
#[derive(Debug, Clone)]
pub(crate) struct Extra {
    /// Its word id. A word keeps it for as long as it is in the lattice,
    /// also when the lattice is built again ([`Lattice::restore_extra`]).
    pub id: u32,
    pub word: ExtraWord,
    /// The last operation that added it or found it ([`Lattice::operation`]).
    used: u64,
}

/// The id of an added word after `id`: they start again after the last one.
fn id_after(id: u32) -> u32 {
    if id + 1 < UNKNOWN_BASE {
        id + 1
    } else {
        EXTRA_BASE
    }
}

/// How much of the room for one kind of added words is taken.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    words: usize,
    bytes: usize,
}

impl Held {
    /// Whether a word of `bytes` still fits when `share` quarters of the
    /// room may be used.
    fn fits(&self, bytes: usize, share: usize) -> bool {
        self.words < MAX_EXTRA_WORDS / 2 / 4 * share
            && self.bytes + bytes <= MAX_EXTRA_BYTES / 2 / 4 * share
    }
}

#[derive(Debug)]
pub(crate) struct Lattice {
    pub chars: Vec<char>,
    /// The words added for this reading, by id: those in `ends`, no others.
    extra: BTreeMap<u32, Extra>,
    /// The id the next added word gets, if no word has it.
    next_extra: u32,
    /// What `extra` holds: the ordinary words and the special ones.
    held: [Held; 2],
    /// The number of the session's current operation; see
    /// [`Lattice::begin`].
    operation: u64,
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
    /// `marks[p]`: lengths of `user_words` and `adjusts` after `p` characters.
    marks: Vec<(u32, u32)>,
}

impl Lattice {
    pub fn new() -> Self {
        Lattice {
            chars: Vec::new(),
            extra: BTreeMap::new(),
            next_extra: EXTRA_BASE,
            held: [Held::default(); 2],
            operation: 0,
            cursors: Vec::new(),
            ends: vec![Vec::new()],
            overlay_cursors: Vec::new(),
            user_words: Vec::new(),
            adjusts: Vec::new(),
            marks: vec![(0, 0)],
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
                if !found.adjusts.is_empty()
                    && let Some(span) = spans[..dictionary_spans]
                        .iter_mut()
                        .find(|span| span.start as usize == start)
                {
                    self.adjusts.push(Arc::clone(&found.adjusts));
                    span.adjust = self.adjusts.len() as u32;
                }
                if !found.words.is_empty() {
                    spans.push(Span {
                        start: start as u32,
                        first: USER_BASE + self.user_words.len() as u32,
                        count: found.words.len() as u32,
                        adjust: 0,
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
        });
        if char_to_katakana(ch) != ch {
            spans.push(Span {
                start: old_len as u32,
                first: UNKNOWN_KATAKANA,
                count: 1,
                adjust: 0,
            });
        }
        self.ends.push(spans);
        self.marks
            .push((self.user_words.len() as u32, self.adjusts.len() as u32));
    }

    /// The added word with id `id`, which is in the lattice.
    #[inline]
    pub fn extra(&self, id: u32) -> &ExtraWord {
        &self.extra[&id].word
    }

    /// Checks that the added words, their spans and what is counted of them
    /// agree and are within the limits. Returns how many words there are and
    /// the bytes of their surfaces.
    #[cfg(test)]
    pub fn check_extras(&self) -> (usize, usize) {
        let mut linked = Vec::new();
        for (end, spans) in self.ends.iter().enumerate() {
            for span in spans {
                if (EXTRA_BASE..UNKNOWN_BASE).contains(&span.first) {
                    let word = self.extra(span.first);
                    assert_eq!((word.start, word.end as usize), (span.start, end));
                    linked.push(span.first);
                }
            }
        }
        linked.sort_unstable();
        assert!(linked.iter().eq(self.extra.keys()));
        let mut held = [Held::default(); 2];
        for extra in self.extra.values() {
            let of_kind = &mut held[usize::from(extra.word.special)];
            of_kind.words += 1;
            of_kind.bytes += extra.word.surface.len();
        }
        for (counted, held) in self.held.iter().zip(&held) {
            assert_eq!((counted.words, counted.bytes), (held.words, held.bytes));
            assert!(held.words <= MAX_EXTRA_WORDS / 2 && held.bytes <= MAX_EXTRA_BYTES / 2);
        }
        (held[0].words + held[1].words, held[0].bytes + held[1].bytes)
    }

    /// An operation of the session begins that may add words. What it adds
    /// or finds ([`Lattice::use_extras`]) from here on stays in the lattice
    /// until the next one begins: only words that were last used earlier make
    /// room for others. The session must hold no id of a special word from
    /// before.
    pub fn begin(&mut self) {
        self.operation += 1;
    }

    /// Marks those of `ids` that are added words as used by this operation.
    pub fn use_extras(&mut self, ids: impl IntoIterator<Item = u32>) {
        if self.extra.is_empty() {
            return;
        }
        for id in ids {
            if let Some(extra) = self.extra.get_mut(&id) {
                extra.used = self.operation;
            }
        }
    }

    /// Marks the special words that `text` may be spelled with as used by
    /// this operation, so that words added for `text` do not take the room of
    /// those it has already.
    pub fn use_spelled(&mut self, text: &str) {
        for extra in self.extra.values_mut() {
            if extra.word.special && text.contains(&extra.word.surface) {
                extra.used = self.operation;
            }
        }
    }

    /// Adds a word over `start..end`. Adding the same word twice has no
    /// effect.
    ///
    /// At the limit ([`MAX_EXTRA_WORDS`], [`MAX_EXTRA_BYTES`]) the words of
    /// its kind that have not been used for longest make room for it.
    /// Returns the first position at which a word now ends or no longer
    /// ends: the end of this word or of one that made room for it. `None`,
    /// with the word not added, if the span is not inside the reading or if
    /// this operation has used all the room.
    pub fn add_extra(&mut self, word: ExtraWord) -> Option<usize> {
        let (start, end) = (word.start as usize, word.end as usize);
        if start >= end || end > self.chars.len() || word.surface.is_empty() {
            return None;
        }
        let there = self.ends[end]
            .iter()
            .map(|span| span.first)
            .find(|id| self.extra.get(id).is_some_and(|extra| extra.word == word));
        if let Some(id) = there {
            self.use_extras([id]);
            return Some(end);
        }
        let dropped = self.make_room(word.special, word.surface.len())?;
        let mut id = self.next_extra;
        while self.extra.contains_key(&id) {
            id = id_after(id);
        }
        self.insert_extra(Extra {
            id,
            word,
            used: self.operation,
        });
        Some(end.min(dropped))
    }

    /// Makes room for a word of `bytes`, special or not, if there is none:
    /// drops words of that kind, those not used for longest first and none
    /// that this operation uses. A quarter of the room is made at once, so
    /// that a lattice at its limit is not searched for every word. Returns
    /// the first position at which a dropped word ended (`usize::MAX` if none
    /// was dropped), or `None` if there is no room.
    fn make_room(&mut self, special: bool, bytes: usize) -> Option<usize> {
        let mut first = usize::MAX;
        if self.held[usize::from(special)].fits(bytes, 4) {
            return Some(first);
        }
        if !Held::default().fits(bytes, 4) {
            // Not even in an empty room: nothing goes for it.
            return None;
        }
        let mut unused: Vec<(u64, u32)> = self
            .extra
            .values()
            .filter(|extra| extra.word.special == special && extra.used < self.operation)
            .map(|extra| (extra.used, extra.id))
            .collect();
        unused.sort_unstable();
        for (_, id) in unused {
            if self.held[usize::from(special)].fits(bytes, 3) {
                break;
            }
            let Some(extra) = self.extra.remove(&id) else {
                continue;
            };
            self.release(&extra.word);
            let end = extra.word.end as usize;
            self.ends[end].retain(|span| span.first != id);
            first = first.min(end);
        }
        self.held[usize::from(special)]
            .fits(bytes, 4)
            .then_some(first)
    }

    fn insert_extra(&mut self, extra: Extra) {
        self.next_extra = id_after(extra.id);
        let held = &mut self.held[usize::from(extra.word.special)];
        held.words += 1;
        held.bytes += extra.word.surface.len();
        self.ends[extra.word.end as usize].push(Span {
            start: extra.word.start,
            first: extra.id,
            count: 1,
            adjust: 0,
        });
        self.extra.insert(extra.id, extra);
    }

    /// `word` is no longer in the lattice.
    fn release(&mut self, word: &ExtraWord) {
        let held = &mut self.held[usize::from(word.special)];
        held.words -= 1;
        held.bytes -= word.surface.len();
    }

    /// Puts a word back that [`Lattice::extras_within`] gave, after the
    /// lattice was built from the start for a reading that has its span.
    pub fn restore_extra(&mut self, extra: Extra) {
        debug_assert!(extra.word.end as usize <= self.chars.len());
        self.insert_extra(extra);
    }

    /// The added words that lie within the first `len` characters, in the
    /// order they were added.
    pub fn extras_within(&self, len: usize) -> Vec<Extra> {
        self.extra
            .values()
            .filter(|extra| extra.word.end as usize <= len)
            .cloned()
            .collect()
    }

    /// Drops everything after the first `len` characters.
    pub fn truncate(&mut self, len: usize) {
        if len >= self.chars.len() {
            return;
        }
        if len == 0 {
            self.extra.clear();
            self.next_extra = EXTRA_BASE;
            self.held = [Held::default(); 2];
        } else if !self.extra.is_empty() {
            let cut: Vec<u32> = self
                .extra
                .values()
                .filter(|extra| extra.word.end as usize > len)
                .map(|extra| extra.id)
                .collect();
            for id in cut {
                if let Some(extra) = self.extra.remove(&id) {
                    self.release(&extra.word);
                }
            }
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
        let (user_words, adjusts) = self.marks[len];
        self.user_words.truncate(user_words as usize);
        self.adjusts.truncate(adjusts as usize);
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
