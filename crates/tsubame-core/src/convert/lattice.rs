//! The word lattice over a reading, built one character at a time.
//!
//! The lattice does not depend on context or constraints: it only records which
//! dictionary readings match which stretch of the input. It is the part of the
//! work that is cheapest to reuse between keystrokes, because appending a
//! character can only add words that *end* at the new character.

use crate::dict::{Dictionary, TRIE_ROOT};
use crate::kana::char_to_katakana;

/// Word ids below this value are dictionary entry ids.
pub(crate) const EXTRA_BASE: u32 = 0x4000_0000;
/// Word ids from [`EXTRA_BASE`] up to this value are indices into
/// [`Lattice::extra`]; ids from this value on are the fallback words below.
pub(crate) const UNKNOWN_BASE: u32 = 0x8000_0000;
/// The input character itself, as a word the dictionary does not know.
pub(crate) const UNKNOWN_IDENTITY: u32 = UNKNOWN_BASE;
/// The input character in katakana.
pub(crate) const UNKNOWN_KATAKANA: u32 = UNKNOWN_BASE + 1;
/// The beginning-of-sentence pseudo word.
pub(crate) const BOS_WORD: u32 = u32::MAX;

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
    /// First word id; dictionary entries `first..first + count`, or one of the
    /// `UNKNOWN_*` ids with `count == 1`.
    pub first: u32,
    pub count: u32,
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
}

impl Lattice {
    pub fn new() -> Self {
        Lattice {
            chars: Vec::new(),
            extra: Vec::new(),
            cursors: Vec::new(),
            ends: vec![Vec::new()],
        }
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    /// Appends one character and records every word that ends at it.
    pub fn push(&mut self, dict: &Dictionary, ch: char) {
        let old_len = self.chars.len();
        self.chars.push(ch);
        self.cursors.push(Vec::new());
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
                });
            }
        }

        // Fallback words for the new character, so that every reading has at
        // least one path and so that constraints can ask for plain kana.
        spans.push(Span {
            start: old_len as u32,
            first: UNKNOWN_IDENTITY,
            count: 1,
        });
        if char_to_katakana(ch) != ch {
            spans.push(Span {
                start: old_len as u32,
                first: UNKNOWN_KATAKANA,
                count: 1,
            });
        }
        self.ends.push(spans);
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
            });
            self.extra.push(word);
        }
        true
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
