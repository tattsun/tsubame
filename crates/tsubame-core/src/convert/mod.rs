//! Kana-kanji conversion: lattice construction, Viterbi, N-best and
//! prefix-constrained search over a compiled [`Dictionary`].
//!
//! The entry point is [`Session`], which holds the state of one composition
//! (the text currently being typed) and is meant to be called on every
//! keystroke:
//!
//! ```no_run
//! use std::sync::Arc;
//! use tsubame_core::{Dictionary, Request, Session};
//!
//! let dict = Arc::new(Dictionary::open("data/tsubame.dic")?);
//! let mut session = Session::new(dict);
//! for reading in ["き", "きょ", "きょう", "きょうは"] {
//!     let best = session.convert(&Request::new(reading));
//!     println!("{:?}", best.first().map(|c| &c.text));
//! }
//! # Ok::<(), tsubame_core::DictError>(())
//! ```
//!
//! When the new reading extends the previous one, only the words ending in the
//! added characters are looked up and scored; when it diverges (backspace, a
//! pending consonant resolving), work is reused up to the common prefix.

mod lattice;
mod nbest;
mod tableau;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::Arc;

use crate::dict::{Dictionary, Entry};
use lattice::{EXTRA_BASE, ExtraWord, Lattice, UNKNOWN_BASE};
use nbest::NBest;
use tableau::{Scratch, Tableau};

/// One word of a conversion result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The part of the reading this word covers.
    pub reading: String,
    /// How the word is written.
    pub surface: String,
    /// False if the word is not in the dictionary (kept as typed, or in
    /// katakana).
    pub known: bool,
}

/// One way to write the whole reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The converted text.
    pub text: String,
    /// Total cost of the path; lower is better. Comparable only between
    /// candidates for the same reading and context.
    pub cost: i32,
    /// The words the text is made of, in order.
    pub segments: Vec<Segment>,
}

/// A conversion request. Plain data, so that it can cross a process boundary
/// unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request<'a> {
    /// The reading to convert, in hiragana. Other characters are passed
    /// through unchanged.
    pub reading: &'a str,
    /// Text before the cursor, if known.
    pub left_context: &'a str,
    /// If non-empty, only candidates whose text starts with this string are
    /// returned.
    pub prefix: &'a str,
    /// Maximum number of candidates to return.
    pub n_best: usize,
}

impl<'a> Request<'a> {
    /// A request for the single best candidate, with no context or constraint.
    pub fn new(reading: &'a str) -> Self {
        Request {
            reading,
            left_context: "",
            prefix: "",
            n_best: 1,
        }
    }

    /// Sets the number of candidates.
    pub fn n_best(mut self, n: usize) -> Self {
        self.n_best = n;
        self
    }

    /// Sets the text before the cursor.
    pub fn left_context(mut self, text: &'a str) -> Self {
        self.left_context = text;
        self
    }

    /// Requires candidates to start with `prefix`.
    pub fn prefix(mut self, prefix: &'a str) -> Self {
        self.prefix = prefix;
        self
    }
}

/// The conversion state of one composition.
///
/// A session owns the lattice and Viterbi state for the reading it was last
/// given, and updates them incrementally. Create one per input context and
/// keep it for the lifetime of that context; [`Session::clear`] starts a new
/// composition.
///
/// Memory grows with the reading (on the order of a kilobyte per kana with
/// the Mozc dictionary), so only the first [`MAX_READING_CHARS`] characters
/// are converted; anything beyond is appended to every candidate unchanged.
/// Longest reading, in characters, that a [`Session`] converts.
///
/// Compositions are a sentence or two; this bound only keeps time and memory
/// finite if a caller passes something much larger.
pub const MAX_READING_CHARS: usize = 1000;

#[derive(Debug)]
pub struct Session {
    dict: Arc<Dictionary>,
    lattice: Lattice,
    tableau: Tableau,
    scratch: Scratch,
    left_context: String,
    /// The part of the reading beyond `MAX_READING_CHARS`.
    overflow: String,
}

impl Session {
    /// A session with an empty reading.
    pub fn new(dict: Arc<Dictionary>) -> Self {
        let tableau = Tableau::new(dict.bos_right_id(), &[]);
        let scratch = Scratch::new(dict.num_classes());
        Session {
            dict,
            lattice: Lattice::new(),
            tableau,
            scratch,
            left_context: String::new(),
            overflow: String::new(),
        }
    }

    /// The dictionary this session converts with.
    pub fn dictionary(&self) -> &Arc<Dictionary> {
        &self.dict
    }

    /// Forgets the current reading and context.
    pub fn clear(&mut self) {
        self.lattice.truncate(0);
        self.tableau.truncate(0);
        self.left_context.clear();
        self.overflow.clear();
    }

    /// Sets the text before the cursor.
    ///
    /// The context is carried in the request and kept by the session so that
    /// the neural lane can condition on it. The dictionary lane does not score
    /// with it yet: every conversion starts from the beginning-of-sentence
    /// class. Guessing the class of the word before the cursor from raw text
    /// (three variants were tried) lowered accuracy on AJIMEE-Bench's
    /// context items, so that was left out rather than shipped unproven.
    pub fn set_left_context(&mut self, text: &str) {
        if self.left_context != text {
            self.left_context.clear();
            self.left_context.push_str(text);
        }
    }

    /// The text before the cursor, as last set.
    pub fn left_context(&self) -> &str {
        &self.left_context
    }

    /// The current reading.
    pub fn reading(&self) -> String {
        let mut reading: String = self.lattice.chars.iter().collect();
        reading.push_str(&self.overflow);
        reading
    }

    /// Number of characters at the start of the current reading that
    /// `reading` shares with it, i.e. how much work a call to
    /// [`Session::set_reading`] would reuse.
    pub fn common_prefix_len(&self, reading: &str) -> usize {
        self.lattice
            .chars
            .iter()
            .zip(reading.chars())
            .take_while(|(a, b)| *a == b)
            .count()
    }

    /// Replaces the reading, reusing everything up to the first character
    /// that differs from the previous reading.
    pub fn set_reading(&mut self, reading: &str) {
        let (reading, overflow) = match reading.char_indices().nth(MAX_READING_CHARS) {
            Some((at, _)) => reading.split_at(at),
            None => (reading, ""),
        };
        self.overflow.clear();
        self.overflow.push_str(overflow);
        let keep = self.common_prefix_len(reading);
        self.lattice.truncate(keep);
        self.tableau.truncate(keep);
        let dict = &*self.dict;
        for ch in reading.chars().skip(keep) {
            self.lattice.push(dict, ch);
            self.tableau.extend(dict, &self.lattice, &mut self.scratch);
        }
    }

    /// Adds a word to the lattice of the current reading: characters
    /// `start..end` of the reading may also be written `surface`.
    ///
    /// This is how a word the dictionary lacks gets into a result: the
    /// neural lane uses it for a word the model proposes, after checking
    /// that the word can be read that way. `class` gives the word's context
    /// ids and cost, normally copied from a dictionary entry of the same
    /// kind. The word competes with dictionary words on cost like any other;
    /// in results its [`Segment::known`] is false.
    ///
    /// The word belongs to this reading only. It is dropped when the reading
    /// changes at or before `end` and when the session is cleared. Returns
    /// false, and adds nothing, if the span is not inside the reading (or
    /// reaches past [`MAX_READING_CHARS`]), the surface is empty or a
    /// context id is not one of the dictionary's.
    pub fn add_word(&mut self, start: usize, end: usize, surface: &str, class: Entry) -> bool {
        let classes = self.dict.num_classes();
        if usize::from(class.left_id) >= classes || usize::from(class.right_id) >= classes {
            return false;
        }
        let (Ok(start32), Ok(end32)) = (u32::try_from(start), u32::try_from(end)) else {
            return false;
        };
        let added = self.lattice.add_extra(ExtraWord {
            start: start32,
            end: end32,
            surface: surface.to_string(),
            left_id: class.left_id,
            right_id: class.right_id,
            cost: i32::from(class.cost),
        });
        if added {
            // Paths through positions from `end` on may now be cheaper.
            self.tableau.truncate(end - 1);
            let dict = &*self.dict;
            while self.tableau.len() < self.lattice.len() {
                self.tableau.extend(dict, &self.lattice, &mut self.scratch);
            }
        }
        added
    }

    /// The best candidate for the current reading, or `None` if it is empty.
    pub fn best(&self) -> Option<Candidate> {
        if self.lattice.len() == 0 {
            return None;
        }
        let (cost, words) = self.tableau.best_path(&self.dict)?;
        Some(self.candidate(&self.tableau, cost, &words))
    }

    /// Up to `n` candidates with distinct text, best first.
    pub fn candidates(&self, n: usize) -> Vec<Candidate> {
        if self.lattice.len() == 0 {
            return Vec::new();
        }
        match n {
            0 => Vec::new(),
            1 => self.best().into_iter().collect(),
            _ => self.n_best(&self.tableau, n),
        }
    }

    /// Up to `n` candidates whose text starts with `prefix`, best first.
    ///
    /// This is the re-search step of the neural lane: the model reads the
    /// draft, and where it disagrees it answers with the text it wants the
    /// result to start with. Words may straddle the end of the prefix. The
    /// result is empty if the dictionary cannot produce the prefix at all.
    ///
    /// The lattice is reused; the search itself is redone from the start of
    /// the reading, because a constraint changes which paths are best.
    pub fn candidates_with_prefix(&mut self, prefix: &str, n: usize) -> Vec<Candidate> {
        if prefix.is_empty() {
            return self.candidates(n);
        }
        if n == 0 || self.lattice.len() == 0 {
            return Vec::new();
        }
        let dict = &*self.dict;
        let mut tableau = Tableau::new(dict.bos_right_id(), prefix.as_bytes());
        for _ in 0..self.lattice.len() {
            tableau.extend(dict, &self.lattice, &mut self.scratch);
        }
        if n == 1 {
            return match tableau.best_path(dict) {
                Some((cost, words)) => vec![self.candidate(&tableau, cost, &words)],
                None => Vec::new(),
            };
        }
        self.n_best(&tableau, n)
    }

    /// Updates the session from `request` and returns its candidates.
    ///
    /// This is the per-keystroke entry point; it is equivalent to
    /// [`Session::set_left_context`], [`Session::set_reading`] and then
    /// [`Session::candidates`] or [`Session::candidates_with_prefix`].
    pub fn convert(&mut self, request: &Request<'_>) -> Vec<Candidate> {
        self.set_left_context(request.left_context);
        self.set_reading(request.reading);
        self.candidates_with_prefix(request.prefix, request.n_best)
    }

    fn n_best(&self, tableau: &Tableau, n: usize) -> Vec<Candidate> {
        let mut search = NBest::new(&self.dict, tableau);
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        // Many paths spell the same text (different segmentations or word
        // classes). Bound the work spent skipping them.
        let mut budget = n.saturating_mul(64).saturating_add(256);
        while out.len() < n && budget > 0 {
            budget -= 1;
            let Some((cost, words)) = search.next_path() else {
                break;
            };
            let candidate = self.candidate(tableau, cost, &words);
            if seen.insert(candidate.text.clone()) {
                out.push(candidate);
            }
        }
        out
    }

    fn candidate(&self, tableau: &Tableau, cost: i32, words: &[(u32, u32)]) -> Candidate {
        let mut text = String::new();
        let mut segments = Vec::with_capacity(words.len());
        for &(state_index, incoming_index) in words {
            let state = &tableau.states[state_index as usize];
            let incoming = state.incoming[incoming_index as usize];
            let start = tableau.states[incoming.from as usize].pos as usize;
            let end = state.pos as usize;
            let known = incoming.word < EXTRA_BASE;
            let surface = if known {
                self.dict.surface(incoming.word).to_string()
            } else if incoming.word < UNKNOWN_BASE {
                self.lattice.extra[(incoming.word - EXTRA_BASE) as usize]
                    .surface
                    .clone()
            } else {
                self.lattice.unknown_surface(incoming.word, end).to_string()
            };
            text.push_str(&surface);
            segments.push(Segment {
                reading: self.lattice.chars[start..end].iter().collect(),
                surface,
                known,
            });
        }
        if !self.overflow.is_empty() {
            text.push_str(&self.overflow);
            segments.push(Segment {
                reading: self.overflow.clone(),
                surface: self.overflow.clone(),
                known: false,
            });
        }
        Candidate {
            text,
            cost,
            segments,
        }
    }
}

/// Converts `reading` once, without keeping a session.
pub fn convert(dict: &Arc<Dictionary>, request: &Request<'_>) -> Vec<Candidate> {
    Session::new(Arc::clone(dict)).convert(request)
}
