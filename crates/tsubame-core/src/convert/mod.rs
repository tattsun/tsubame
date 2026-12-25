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
mod reconvert;
pub mod suggest;
mod tableau;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_added;
#[cfg(test)]
mod tests_rewrite;
#[cfg(test)]
mod tests_user;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::dict::{Dictionary, Entry, class};
use crate::kana::{char_to_hiragana, is_hiragana};
use crate::rewrite::{self, Draft, Kind, Lesson, Offer, Piece, Rewriter, Scene};
use crate::user::history::Recorded;
use crate::user::learning::Change;
use crate::user::long_number::long_numbers;
use crate::user::{Feature, NewWord, UserData};
use lattice::{
    EXTRA_BASE, Extra, ExtraWord, Lattice, UNKNOWN_BASE, UNKNOWN_KATAKANA, USER_BASE, is_fallback,
};
pub(crate) use lattice::{SUPPRESS, UserWord};
use nbest::NBest;
pub use reconvert::Reconversion;
use tableau::{Scratch, Tableau};

/// One word of a conversion result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The part of the reading this word covers.
    pub reading: String,
    /// How the word is written.
    pub surface: String,
    /// False if the word is in no dictionary (kept as typed, or in
    /// katakana). Words of the user dictionary, learned words and those of
    /// the candidate-rewriting stage count as known.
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

/// A phrase (文節) of a conversion: a content word with the particles and
/// endings that attach to it. What a user moves between, resizes and picks
/// candidates for when correcting a conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    /// The part of the reading the phrase covers.
    pub reading: String,
    /// How the phrase is written.
    pub text: String,
    /// The words it is made of.
    pub words: Vec<Segment>,
}

/// A phrase whose extent the user has decided, for [`Session::phrases`] and
/// [`Session::phrase_candidates`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedPhrase<'a> {
    /// Length of the phrase, in characters of the reading.
    pub chars: usize,
    /// How the phrase is written, if the user has decided that too.
    pub text: Option<&'a str>,
}

/// How a commit was made, and with that what it teaches; for
/// [`Session::commit_written`]. Each is what the method of the same name
/// does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made<'a> {
    /// [`Session::commit_shown`], with what was shown.
    Shown(Option<&'a str>),
    /// [`Session::commit_chosen`], with what was shown.
    Chosen(Option<&'a str>),
    /// [`Session::commit_verified`], with the stretches the neural lane
    /// wrote.
    Verified(&'a [(usize, usize)]),
    /// [`Session::commit_unlearned`].
    Unlearned,
}

/// What [`Session::commit`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CommitReport {
    /// Whether the committed text is a conversion of the reading (a path
    /// through the dictionaries). Only such a commit can teach anything or
    /// tell the session the class of the word before the cursor.
    pub recognized: bool,
    /// Number of changes to what was learned: a cost changed, a word added,
    /// a choice counted. One (reading, spelling) pair can count more than
    /// once; zero means that nothing was learned.
    pub learned: usize,
}

/// Ordinary candidates that the search behind a whole list of a phrase
/// ([`Session::phrase_list`]) looks for at most. With this many, every
/// single kanji of every reading in Mozc's table is in the list: rule 9 of
/// the rewriting stage puts them before the first ordinary candidate far
/// behind the first, or after the last one there is. The longest such list
/// (`こう`) is 505 long.
pub const LIST_ORDINARY: usize = 256;

/// Characters of ordinary candidates that the search behind a whole list
/// looks for at most: [`LIST_ORDINARY`] of a phrase of up to 32
/// characters, fewer of a longer one, never fewer than its first page has.
/// The search's work grows with the number of candidates times their
/// length; so bounded, the search behind a whole list looks for at most
/// four times the candidates of a first page of 64, and for a phrase of
/// 128 characters or more for as many as that first page.
pub const LIST_WORK_CHARS: usize = 8192;

/// Longest reading, in characters, that a [`Session`] converts.
///
/// Compositions are a sentence or two; this bound only keeps time and memory
/// finite if a caller passes something much larger.
pub const MAX_READING_CHARS: usize = 1000;

/// The session keeps at most this many bytes of text before the cursor.
pub const MAX_LEFT_CONTEXT_BYTES: usize = 4096;

/// Characters of a commit kept to recognise the same place again (see
/// [`Session::set_left_context`]).
const ANCHOR_CHARS: usize = 8;
/// Characters after which a new sentence begins.
const SENTENCE_ENDS: [char; 7] = ['。', '．', '！', '？', '!', '?', '\n'];
/// Longest stretch of kana, in characters, that is learned as a word.
const MAX_LEARNED_WORD_CHARS: usize = 32;
/// Most registered words searched for when a list is made
/// ([`Session::registered_drafts`]): each is one more search of the reading.
const MAX_REGISTERED_SEARCHES: usize = 4;
/// Word cost of a special word (see [`crate::rewrite`]). No search for the
/// best conversion uses such a word, so the cost only decides between the
/// conversions that a constraint allows.
const SPECIAL_WORD_COST: i32 = 4000;
/// Word cost of a special word that is a number. Lower than a word for each
/// of its parts: a search for a text that starts with `2` is better served
/// by `2005年` for `にせんごねん` than by `2千五年`.
const SPECIAL_NUMBER_COST: i32 = 2000;

/// A word on a path through the lattice.
#[derive(Debug, Clone, Copy)]
struct Word {
    start: usize,
    end: usize,
    id: u32,
    left_id: u16,
    right_id: u16,
}

/// A phrase of a commit, as the input history sees it.
struct HistoryPhrase {
    /// Where it is in the reading, in characters.
    span: std::ops::Range<usize>,
    reading: String,
    text: String,
    /// It has a word that is not a particle or an auxiliary, a reading of
    /// two characters or more, and no date, calculated answer, address, or
    /// long number or part of one.
    worth_suggesting: bool,
}

/// The class of the word before the cursor, known because this session
/// committed that word.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Context {
    right_id: u16,
    /// The end of the committed text: the class holds for as long as the
    /// text before the cursor ends like this.
    anchor: String,
}

/// Where a composition stands in the text: what is before the cursor and,
/// if the session knows it, the class of the word there.
///
/// Taken from one session ([`Session::position`]) and given to another
/// ([`Session::set_position`]) it makes the second convert a reading exactly
/// as the first does, without the second having committed anything. The
/// engine host uses it to verify a connection's conversion on a lattice of
/// its own, off the thread that answers keystrokes.
#[derive(Clone, PartialEq, Eq)]
pub struct Position {
    left_context: String,
    context: Option<Context>,
}

/// The context is what the user typed: its size only.
impl std::fmt::Debug for Position {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Position")
            .field("left_context_bytes", &self.left_context.len())
            .field("knows_left_class", &self.context.is_some())
            .finish()
    }
}

impl Position {
    /// The text before the cursor.
    pub fn left_context(&self) -> &str {
        &self.left_context
    }
}

/// A word that was added to a reading with [`Session::add_word`].
#[derive(Clone, PartialEq, Eq)]
pub struct AddedWord {
    /// The word covers characters `start..end` of the reading.
    pub start: usize,
    pub end: usize,
    pub surface: String,
    pub class: Entry,
}

/// The word may be something the user typed: where it is, not what it is.
impl std::fmt::Debug for AddedWord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AddedWord")
            .field("start", &self.start)
            .field("end", &self.end)
            .field("surface_bytes", &self.surface.len())
            .finish()
    }
}

/// What the last commit changed, kept so that it can be taken back.
#[derive(Clone)]
struct LastCommit {
    changes: Vec<Change>,
    /// What the commit added to the input history.
    recorded: Vec<Recorded>,
    /// The left context and the class before the commit.
    left_context: String,
    context: Option<Context>,
    /// The left context the commit left.
    after: String,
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
pub struct Session {
    dict: Arc<Dictionary>,
    user: Option<Arc<UserData>>,
    /// The generation of `user` the lattice was built against.
    user_generation: u64,
    lattice: Lattice,
    tableau: Tableau,
    scratch: Scratch,
    left_context: String,
    /// The part of the reading beyond `MAX_READING_CHARS`.
    overflow: String,
    context: Option<Context>,
    private: bool,
    /// Whether commits may teach the user data; see [`Session::set_teaching`].
    teaching: bool,
    last_commit: Option<LastCommit>,
    rewriter: Rewriter,
    /// The classes special words are given: numbers, symbols, the rest.
    special_classes: [u16; 3],
}

/// The reading and the context are what the user types: sizes only.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("reading_chars", &self.lattice.len())
            .field("left_context_bytes", &self.left_context.len())
            .field("user_data", &self.user.is_some())
            .field("private", &self.private)
            .field("teaching", &self.teaching)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// A session with an empty reading that converts with the system
    /// dictionary alone.
    pub fn new(dict: Arc<Dictionary>) -> Self {
        let tableau = Tableau::new(dict.bos_right_id(), &[]);
        let scratch = Scratch::new(dict.num_classes());
        let class = |name: &str| dict.pos_class(name).unwrap_or(dict.unknown_id());
        let special_classes = [class("number"), class("symbol"), class("noun")];
        Session {
            rewriter: Rewriter::default(),
            special_classes,
            dict,
            user: None,
            user_generation: 0,
            lattice: Lattice::new(),
            tableau,
            scratch,
            left_context: String::new(),
            overflow: String::new(),
            context: None,
            private: false,
            teaching: true,
            last_commit: None,
        }
    }

    /// A session that also converts with, and teaches, the user's dictionary
    /// and learning data.
    pub fn with_user_data(user: Arc<UserData>) -> Self {
        let mut session = Session::new(Arc::clone(user.dictionary()));
        session.user_generation = user.generation();
        session.user = Some(user);
        session
    }

    /// The dictionary this session converts with.
    pub fn dictionary(&self) -> &Arc<Dictionary> {
        &self.dict
    }

    /// The user data this session converts with, if any.
    pub fn user_data(&self) -> Option<&Arc<UserData>> {
        self.user.as_ref()
    }

    /// Replaces the settings of the candidate-rewriting stage: its clock,
    /// or [`Rewriter::off`] for lists that hold only what the search found.
    pub fn set_rewriter(&mut self, rewriter: Rewriter) {
        self.rewriter = rewriter;
    }

    /// The settings of the candidate-rewriting stage.
    pub fn rewriter(&self) -> &Rewriter {
        &self.rewriter
    }

    /// Forgets the current reading and context, and the last commit.
    pub fn clear(&mut self) {
        self.lattice.truncate(0);
        self.left_context.clear();
        self.overflow.clear();
        self.last_commit = None;
        self.set_context(None);
        self.tableau.truncate(0);
    }

    /// Marks the session as being in a place whose text must not be kept
    /// (password fields and, on Windows, private windows). While set,
    /// [`Session::commit`] learns nothing and keeps nothing of the committed
    /// text, and there is no commit to take back. Conversion itself is
    /// unchanged.
    pub fn set_private(&mut self, private: bool) {
        if private && !self.private {
            self.last_commit = None;
        }
        self.private = private;
    }

    /// Whether [`Session::set_private`] is in effect.
    pub fn is_private(&self) -> bool {
        self.private
    }

    /// Whether this session's commits may teach the user's data. On by
    /// default. Off for a client that may convert with the user's data but
    /// must not change it (the host's sandboxed clients). It covers every
    /// way a commit teaches: [`Session::commit`] and
    /// [`Session::commit_reconversion`]. Unlike
    /// [`Session::set_private`] it keeps the left context and the commit to
    /// take back; taking that back then only restores the context.
    pub fn set_teaching(&mut self, on: bool) {
        self.teaching = on;
    }

    /// The class a sentence starts after: that of the word before the cursor
    /// if this session committed it, else the beginning of a sentence.
    fn start_right_id(&self) -> u16 {
        self.context
            .as_ref()
            .map_or(self.dict.bos_right_id(), |context| context.right_id)
    }

    fn set_context(&mut self, context: Option<Context>) {
        let before = self.start_right_id();
        self.context = context;
        let after = self.start_right_id();
        if before != after || self.tableau.start_right_id() != after {
            // Every path starts from the class: search again from the start.
            self.tableau = Tableau::new(after, &[]);
            let dict = &*self.dict;
            for _ in 0..self.lattice.len() {
                self.tableau.extend(dict, &self.lattice, &mut self.scratch);
            }
        }
    }

    /// Sets the text before the cursor.
    ///
    /// The dictionary lane does not read the text. What it uses is the
    /// *class of the last word* before the cursor, and it knows that class
    /// only where it committed the word itself ([`Session::commit`]): the
    /// class is kept for as long as the text set here still ends with what
    /// was committed, and otherwise the next conversion starts as at the
    /// beginning of a sentence. (Guessing the class from raw text lowers
    /// accuracy.) The text itself is kept for the neural lane.
    pub fn set_left_context(&mut self, text: &str) {
        if self.left_context != text {
            self.left_context.clear();
            self.left_context
                .push_str(tail(text, MAX_LEFT_CONTEXT_BYTES));
        }
        let still_there = self
            .context
            .as_ref()
            .is_some_and(|context| self.left_context.ends_with(&context.anchor));
        if !still_there && self.context.is_some() {
            self.set_context(None);
        }
    }

    /// The text before the cursor, as last set.
    pub fn left_context(&self) -> &str {
        &self.left_context
    }

    /// Where this session's composition stands; see [`Position`].
    pub fn position(&self) -> Position {
        Position {
            left_context: self.left_context.clone(),
            context: self.context.clone(),
        }
    }

    /// Puts this session where another one stands: the same text before
    /// the cursor and the same knowledge of the class of the word there.
    /// The reading is kept and converted again from that class if it
    /// differs. Nothing that could be taken back is carried over.
    pub fn set_position(&mut self, position: &Position) {
        if self.left_context != position.left_context {
            self.left_context.clear();
            self.left_context.push_str(&position.left_context);
        }
        if self.context != position.context {
            self.set_context(position.context.clone());
        }
    }

    /// Whether the session knows the class of the word before the cursor.
    pub fn knows_left_class(&self) -> bool {
        self.context.is_some()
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
        let mut keep = self.common_prefix_len(reading);
        let mut added = Vec::new();
        if let Some(user) = &self.user {
            // If the user's data changed, what was built with the old data
            // is not reused. The words added to this reading
            // ([`Session::add_word`]) are not the user's data: they stay.
            let generation = user.generation();
            if generation != self.user_generation {
                self.user_generation = generation;
                added = self.lattice.extras_within(keep);
                keep = 0;
            }
        }
        self.build(reading, keep, added);
    }

    /// Builds the lattice and the tableau for `reading` from character
    /// `keep` on. `added` are the words to put back if that is all of it
    /// (`keep` is 0).
    fn build(&mut self, reading: &str, keep: usize, added: Vec<Extra>) {
        self.lattice.truncate(keep);
        self.tableau.truncate(keep);
        {
            let dict = &*self.dict;
            let guard = self.user.as_ref().map(|user| user.read());
            let overlay = guard.as_ref().map(|inner| &inner.overlay);
            for ch in reading.chars().skip(keep) {
                self.lattice.push(dict, overlay, ch);
            }
        }
        for extra in added {
            self.lattice.restore_extra(extra);
        }
        self.extend_tableau();
    }

    /// Extends the tableau to the end of the reading.
    fn extend_tableau(&mut self) {
        while self.tableau.len() < self.lattice.len() {
            self.tableau
                .extend(&self.dict, &self.lattice, &mut self.scratch);
        }
    }

    /// Adds a word to the lattice and extends the tableau over it.
    fn insert_extra(&mut self, word: ExtraWord) -> bool {
        self.lattice.begin();
        let Some(from) = self.lattice.add_extra(word) else {
            return false;
        };
        // Paths through positions from `from` on may now be cheaper, or have
        // a word that made room for this one.
        self.tableau.truncate(from - 1);
        self.extend_tableau();
        true
    }

    /// Builds the lattice again if the user's data changed under it.
    fn refresh(&mut self) {
        let stale = self
            .user
            .as_ref()
            .is_some_and(|user| user.generation() != self.user_generation);
        if stale {
            let reading: String = self.lattice.chars.iter().collect();
            let overflow = std::mem::take(&mut self.overflow);
            self.set_reading(&reading);
            self.overflow = overflow;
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
    /// changes before `end` and when the session is cleared. If the user
    /// commits a text that contains it, a session with user data learns it
    /// as a word ([`Session::commit`]). A reading holds a bounded number of
    /// such words: past it, those added longest ago go first. Returns false,
    /// and adds nothing, if the span is not inside the reading (or reaches
    /// past [`MAX_READING_CHARS`]), the surface is empty or too long for any
    /// reading, or a context id is not one of the dictionary's.
    pub fn add_word(&mut self, start: usize, end: usize, surface: &str, class: Entry) -> bool {
        let classes = self.dict.num_classes();
        if usize::from(class.left_id) >= classes || usize::from(class.right_id) >= classes {
            return false;
        }
        let (Ok(start32), Ok(end32)) = (u32::try_from(start), u32::try_from(end)) else {
            return false;
        };
        self.insert_extra(ExtraWord {
            start: start32,
            end: end32,
            surface: surface.to_string(),
            left_id: class.left_id,
            right_id: class.right_id,
            cost: i32::from(class.cost),
            special: false,
            learned: true,
            preferred: false,
        })
    }

    /// The words that were added to the current reading and are still part
    /// of it, in the order they were added. Given to
    /// [`Session::add_word`] of another session with the same reading (or a
    /// longer one that starts with it), they make that session able to
    /// produce what this one produces.
    ///
    /// The special words of the candidate-rewriting stage are not among
    /// them: nobody added those, a session makes them for itself when it is
    /// asked for a text that needs them, and in another session's lattice
    /// they would be ordinary words that every search may use.
    pub fn added_words(&self) -> Vec<AddedWord> {
        self.lattice
            .extras_within(self.lattice.len())
            .into_iter()
            .map(|extra| extra.word)
            .filter(|word| !word.special)
            .map(|word| AddedWord {
                start: word.start as usize,
                end: word.end as usize,
                surface: word.surface,
                class: Entry {
                    left_id: word.left_id,
                    right_id: word.right_id,
                    // It was an `i16` when it was added.
                    cost: i16::try_from(word.cost).unwrap_or(i16::MAX),
                },
            })
            .collect()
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
    ///
    /// The first is always the search's best conversion. From the second on,
    /// the list also holds what the candidate-rewriting stage adds (other
    /// forms of a number, a date, a symbol; see [`crate::rewrite`] for what
    /// goes where), unless the stage is off. With the stage on, a reading
    /// that starts with one of the user's registered words is also searched
    /// for a conversion that starts with that word, when the best few do not
    /// have one, so that the stage's rule 10 can put it second.
    pub fn candidates(&self, n: usize) -> Vec<Candidate> {
        if self.lattice.len() == 0 {
            return Vec::new();
        }
        match n {
            0 => Vec::new(),
            1 => self.best().into_iter().collect(),
            _ if !self.rewriter.is_on() || !self.overflow.is_empty() => {
                self.n_best(&self.tableau, n)
            }
            _ => {
                // At least as many as the rules look at, so that the list
                // does not depend on how many were asked for.
                let found = self.n_best_words(&self.tableau, n.max(rewrite::LOOKAHEAD));
                let mut drafts: Vec<Draft> = found
                    .iter()
                    .map(|(cost, words)| self.draft(*cost, words))
                    .collect();
                drafts.extend(self.registered_drafts(&drafts));
                let scene = self.scene();
                self.rewriter
                    .list(&scene, &drafts, (0, self.lattice.len()), n)
                    .into_iter()
                    .map(|offer| self.offered(offer))
                    .collect()
            }
        }
    }

    /// Candidates for rule 10 of the rewriting stage that the search's best
    /// few do not include: for each of the user's registered words whose
    /// reading starts the reading (longest first, [`MAX_REGISTERED_SEARCHES`]
    /// of them), the best path that starts with it, if that path is the word
    /// followed by particles and auxiliaries only. `乞うた` for `こうた` comes
    /// after a dozen names. Nothing without registered words.
    fn registered_drafts(&self, drafts: &[Draft]) -> Vec<Draft> {
        let Some(user) = &self.user else {
            return Vec::new();
        };
        let end = self.lattice.len();
        let mut out: Vec<Draft> = Vec::new();
        let mut scratch = None;
        for (len, surface) in user
            .registered_prefixes(&self.lattice.chars)
            .into_iter()
            .rev()
            .take(MAX_REGISTERED_SEARCHES)
        {
            let there = |draft: &Draft| {
                draft
                    .pieces
                    .first()
                    .is_some_and(|piece| piece.end == len && piece.surface == surface)
            };
            if drafts.iter().chain(&out).any(there) {
                continue;
            }
            let scratch = scratch.get_or_insert_with(|| Scratch::new(self.dict.num_classes()));
            let mut tableau =
                Tableau::limited(self.start_right_id(), surface.as_bytes(), false, Vec::new());
            for _ in 0..end {
                tableau.extend(&self.dict, &self.lattice, scratch);
            }
            let Some((cost, path)) = tableau.best_path(&self.dict) else {
                continue;
            };
            let draft = self.draft(cost, &self.words(&tableau, &path));
            let text = draft.text();
            if there(&draft)
                && rewrite::is_registered_word(&self.lattice.chars, &draft, 0, end)
                && !drafts.iter().chain(&out).any(|d| d.text() == text)
            {
                out.push(draft);
            }
        }
        out
    }

    /// What the candidate-rewriting stage is told about the reading.
    fn scene(&self) -> Scene<'_> {
        Scene {
            dict: &self.dict,
            chars: &self.lattice.chars,
            user: self.user.as_deref(),
        }
    }

    /// A path as the candidate-rewriting stage sees it.
    fn draft(&self, cost: i32, words: &[Word]) -> Draft {
        let pieces = words
            .iter()
            .enumerate()
            .map(|(index, word)| {
                let flags = self.dict.class_flags(word.left_id);
                let fallback = is_fallback(word.id);
                let surface = self.surface_of(word);
                let registered = !fallback
                    && self
                        .user
                        .as_ref()
                        .is_some_and(|user| user.registers(&self.reading_of(word), &surface));
                Piece {
                    start: word.start,
                    end: word.end,
                    surface,
                    number: !fallback && flags & class::NUMBER != 0,
                    function: !fallback && flags & class::FUNCTION != 0,
                    listed: word.id < EXTRA_BASE || word.id >= USER_BASE,
                    registered,
                    starts_phrase: index > 0 && self.starts_phrase(&words[index - 1], word),
                }
            })
            .collect();
        Draft { cost, pieces }
    }

    /// A candidate of the finished list.
    fn offered(&self, offer: Offer) -> Candidate {
        let segments = offer
            .words
            .into_iter()
            .map(|(start, end, surface, known)| Segment {
                reading: self.lattice.chars[start..end].iter().collect(),
                surface,
                known,
            })
            .collect();
        Candidate {
            text: offer.text,
            cost: offer.cost,
            segments,
        }
    }

    /// Whether `word` is a special word of the candidate-rewriting stage.
    fn is_special(&self, word: &Word) -> bool {
        (EXTRA_BASE..UNKNOWN_BASE).contains(&word.id) && self.lattice.extra(word.id).special
    }

    /// Whether `word` is a special word that teaches nothing: a date, the
    /// answer to a calculation, an address ([`Lesson::Nothing`]), or a word
    /// taken from the text on screen. Such a word is not kept for
    /// suggestions either: a date would be wrong tomorrow, an answer is
    /// worked out again whenever it is asked for, and an address would be
    /// put on disk.
    fn is_fleeting(&self, word: &Word) -> bool {
        self.is_special(word) && {
            let extra = self.lattice.extra(word.id);
            !extra.learned && !extra.preferred
        }
    }

    /// Adds to the lattice the special words that `wanted` could be spelled
    /// with (see [`Rewriter::words`]), so that a search for that text can
    /// find a path. Returns whether there were any.
    ///
    /// Special words that this operation has not used may be dropped from
    /// the lattice for them ([`Lattice::begin`]).
    fn add_special_words(&mut self, wanted: &str, prefix: bool) -> bool {
        if !self.rewriter.is_on() || self.lattice.len() == 0 {
            return false;
        }
        let words = self.rewriter.words(&self.scene(), wanted, prefix);
        let [number, symbol, other] = self.special_classes;
        let mut added = false;
        self.lattice.use_spelled(wanted);
        for word in words {
            let class = match word.kind {
                Kind::Number => number,
                Kind::Symbol | Kind::Emoticon | Kind::Emoji => symbol,
                Kind::Calculation | Kind::Postal | Kind::Date | Kind::Era | Kind::Kanji => other,
            };
            // The search for the best conversion skips these words, so its
            // tableau stays as it is.
            let there = self.lattice.add_extra(ExtraWord {
                start: word.start as u32,
                end: word.end as u32,
                surface: word.surface,
                left_id: class,
                right_id: class,
                cost: match word.kind {
                    Kind::Number => SPECIAL_NUMBER_COST,
                    _ => SPECIAL_WORD_COST,
                },
                special: true,
                learned: word.lesson == Lesson::Word,
                preferred: word.lesson == Lesson::Preference,
            });
            if there.is_none() {
                // No room for this one, nor for those after it.
                break;
            }
            added = true;
        }
        added
    }

    /// Marks the added words among `words`, a path the session found, as
    /// used: they stay in the lattice for this operation, and longer than
    /// words nobody used since.
    fn use_words(&mut self, words: &[Word]) {
        self.lattice.use_extras(words.iter().map(|word| word.id));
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
        self.lattice.begin();
        // A prefix that has digits may be asking for a number the reading
        // spells out: `2` for `にせんにじゅうろく`.
        if prefix
            .chars()
            .any(|c| rewrite::number::ascii_digit(c).is_some())
        {
            self.add_special_words(prefix, true);
        }
        let tableau = self.search(prefix.as_bytes(), false, Vec::new());
        let Some((cost, path)) = tableau.best_path(&self.dict) else {
            return Vec::new();
        };
        let words = self.words(&tableau, &path);
        self.use_words(&words);
        if n == 1 {
            return vec![self.candidate(&tableau, cost, &path)];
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

    /// A search over the current lattice under limits (see
    /// [`Tableau::limited`]).
    fn search(&mut self, constraint: &[u8], exact: bool, barriers: Vec<u32>) -> Tableau {
        let dict = &*self.dict;
        let mut tableau = Tableau::limited(self.start_right_id(), constraint, exact, barriers);
        for _ in 0..self.lattice.len() {
            tableau.extend(dict, &self.lattice, &mut self.scratch);
        }
        tableau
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

    /// Like [`Session::n_best`], as the words of each path.
    fn n_best_words(&self, tableau: &Tableau, n: usize) -> Vec<(i32, Vec<Word>)> {
        let mut search = NBest::new(&self.dict, tableau);
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        let mut budget = n.saturating_mul(64).saturating_add(256);
        while out.len() < n && budget > 0 {
            budget -= 1;
            let Some((cost, path)) = search.next_path() else {
                break;
            };
            let words = self.words(tableau, &path);
            if seen.insert(self.text_of(&words)) {
                out.push((cost, words));
            }
        }
        out
    }

    /// The words of a path, in reading order.
    fn words(&self, tableau: &Tableau, path: &[(u32, u32)]) -> Vec<Word> {
        path.iter()
            .map(|&(state_index, incoming_index)| {
                let state = &tableau.states[state_index as usize];
                let incoming = state.incoming[incoming_index as usize];
                Word {
                    start: tableau.states[incoming.from as usize].pos as usize,
                    end: state.pos as usize,
                    id: incoming.word,
                    left_id: incoming.left_id,
                    right_id: incoming.right_id,
                }
            })
            .collect()
    }

    fn surface_of(&self, word: &Word) -> String {
        if word.id < EXTRA_BASE {
            self.dict.surface(word.id).to_string()
        } else if word.id < UNKNOWN_BASE {
            self.lattice.extra(word.id).surface.clone()
        } else if word.id >= USER_BASE {
            self.lattice.user_word(word.id).surface.to_string()
        } else {
            self.lattice.unknown_surface(word.id, word.end).to_string()
        }
    }

    fn reading_of(&self, word: &Word) -> String {
        self.lattice.chars[word.start..word.end].iter().collect()
    }

    fn segment(&self, word: &Word) -> Segment {
        Segment {
            reading: self.reading_of(word),
            surface: self.surface_of(word),
            // A word of the system dictionary, of the user's own or of the
            // candidate-rewriting stage; not one added to this reading by
            // somebody else, and not a character passed through.
            known: word.id < EXTRA_BASE || word.id >= USER_BASE || self.is_special(word),
        }
    }

    fn candidate(&self, tableau: &Tableau, cost: i32, path: &[(u32, u32)]) -> Candidate {
        let mut text = String::new();
        let mut segments = Vec::with_capacity(path.len());
        for word in self.words(tableau, path) {
            let segment = self.segment(&word);
            text.push_str(&segment.surface);
            segments.push(segment);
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

    // ----- commits and learning ---------------------------------------------

    /// The cheapest path that spells exactly `text`, with its cost.
    ///
    /// If no path does, the text may be a candidate of the rewriting stage
    /// (`１００円`, `→`, today's date): the special words that could spell
    /// it are added to the lattice and the search is made again.
    ///
    /// The words of the path stay in the lattice for the rest of the
    /// operation: whoever asks for the paths of two texts has begun one
    /// ([`Lattice::begin`]) before the first.
    fn path_of(&mut self, text: &str) -> Option<(i32, Vec<Word>)> {
        if self.lattice.len() == 0 || !self.overflow.is_empty() {
            return None;
        }
        let mut tableau = self.search(text.as_bytes(), true, Vec::new());
        if tableau.final_state().is_none() && self.add_special_words(text, false) {
            tableau = self.search(text.as_bytes(), true, Vec::new());
        }
        let (cost, path) = tableau.best_path(&self.dict)?;
        let words = self.words(&tableau, &path);
        self.use_words(&words);
        Some((cost, words))
    }

    /// The converter's first choice, with its cost.
    fn best_words(&self) -> Option<(i32, Vec<Word>)> {
        let (cost, path) = self.tableau.best_path(&self.dict)?;
        Some((cost, self.words(&self.tableau, &path)))
    }

    /// The cost of the converter's first choice and the class of each of
    /// its words, `None` for one that no dictionary has: what building a
    /// dictionary asks about the names it adds.
    pub(crate) fn best_classes(&self) -> Option<(i32, Vec<Option<u16>>)> {
        let (cost, words) = self.best_words()?;
        let class = |word: &Word| self.segment(word).known.then_some(word.left_id);
        let known = self.overflow.is_empty();
        known.then(|| (cost, words.iter().map(class).collect()))
    }

    /// Words to learn from a path: stretches that no dictionary knows and
    /// that are spelled out in kana, character by character, and words that
    /// were added to this reading only ([`Session::add_word`]), these with
    /// the class they were added with.
    fn unknown_words(&self, user: &UserData, words: &[Word]) -> Vec<NewWord> {
        let mut found = Vec::new();
        let mut at = 0;
        while at < words.len() {
            if (EXTRA_BASE..UNKNOWN_BASE).contains(&words[at].id) {
                let word = &words[at];
                let (reading, surface) = (self.reading_of(word), self.surface_of(word));
                // A date or an address is recognised, not remembered; and a
                // number exactly as it was typed is nobody's choice.
                let learned = self.lattice.extra(word.id).learned
                    && !(self.is_special(word) && reading == surface);
                if learned
                    && word.end - word.start <= MAX_LEARNED_WORD_CHARS
                    && user.can_learn(&reading, &surface)
                {
                    found.push(NewWord {
                        reading,
                        surface,
                        class: Some((word.left_id, word.right_id)),
                    });
                }
                at += 1;
                continue;
            }
            if !is_fallback(words[at].id) {
                at += 1;
                continue;
            }
            let run = words[at..]
                .iter()
                .take_while(|word| is_fallback(word.id))
                .count();
            let (reading, surface): (String, String) = words[at..at + run]
                .iter()
                .map(|word| (self.reading_of(word), self.surface_of(word)))
                .unzip();
            let is_kana = surface
                .chars()
                .all(|c| c == 'ー' || is_hiragana(char_to_hiragana(c)));
            if (2..=MAX_LEARNED_WORD_CHARS).contains(&run) && is_kana {
                // No class of its own: it gets the one of an unknown word.
                found.push(NewWord {
                    reading,
                    surface,
                    class: None,
                });
            }
            at += run;
        }
        found
    }

    /// The words in which the committed path and the converter's choice
    /// differ, as far as they can carry a lesson.
    ///
    /// `special` are the stretches of the reading for which the committed
    /// text has a candidate of the rewriting stage. Nothing is learned
    /// against the words the converter had there: somebody who picks today's
    /// date for `きょう` once has not said that `今日` is wrong.
    fn differing_words(
        &self,
        user: &UserData,
        chosen: &[Word],
        best: &[Word],
        special: &[(usize, usize)],
    ) -> Vec<Feature> {
        let mut counts: HashMap<(String, String), i32> = HashMap::new();
        let replaced = |word: &Word| {
            special
                .iter()
                .any(|&(start, end)| word.start < end && start < word.end)
        };
        for (words, sign) in [(chosen, 1), (best, -1)] {
            for word in words {
                if is_fallback(word.id) || self.is_special(word) || (sign < 0 && replaced(word)) {
                    continue;
                }
                let (reading, surface) = (self.reading_of(word), self.surface_of(word));
                let function = self.dict.class_flags(word.left_id) & class::FUNCTION != 0;
                if function && reading == surface && !user.params().function_words {
                    continue;
                }
                *counts.entry((reading, surface)).or_default() += sign;
            }
        }
        let mut features: Vec<Feature> = counts
            .into_iter()
            .filter(|((reading, surface), sign)| *sign != 0 && user.can_learn(reading, surface))
            .map(|((reading, surface), sign)| Feature {
                reading,
                surface,
                sign,
            })
            .collect();
        // The order in which pairs are changed must not depend on the hash.
        features.sort_unstable_by(|a, b| (&a.reading, &a.surface).cmp(&(&b.reading, &b.surface)));
        features
    }

    /// Learns from `text` having been committed for the current reading.
    /// Returns the path of `text` after learning, what was changed, and the
    /// words in which the commit differs from what was on screen (what a
    /// choice of the user's is about: [`UserData::count_choices`]).
    ///
    /// `shown` is what the user was looking at when they committed, if that
    /// was not this session's own first choice (see
    /// [`Session::commit_shown`]). `chosen`: the frontend said the user
    /// chose `text` ([`Session::commit_chosen`]). Only such a commit
    /// teaches about a reading of one character: a lone `じ` left in kana
    /// says little about `時`, and a piece of one kana is in nearly every
    /// reading. `model`: `text` is what was shown, and the neural lane
    /// wrote these stretches of it ([`Session::commit_verified`]).
    fn learn(
        &mut self,
        user: &Arc<UserData>,
        text: &str,
        shown: Option<&str>,
        chosen: bool,
        model: Option<&[(usize, usize)]>,
    ) -> (Option<Vec<Word>>, Vec<Change>, Vec<Feature>) {
        let mut changes = Vec::new();
        let may_teach = |mut features: Vec<Feature>| {
            if !chosen {
                features.retain(|feature| feature.reading.chars().nth(1).is_some());
            }
            features
        };
        let Some((_, words)) = self.path_of(text) else {
            return (None, changes, Vec::new());
        };
        // What was shown, committed as it was: the user accepted it, which
        // says nothing about the spellings it passed over (they may not
        // have looked). Nothing is learned: no spelling made dearer or
        // cheaper, and no word the dictionaries lack (a kana stretch the
        // model left in kana would become one). The lessons of its
        // readings are renewed, as by any commit. Where the model wrote it,
        // the lessons it contradicts go, if they are not the user's choices.
        if shown == Some(text) {
            if let Some(stretches) = model {
                let cancelled = self.cancel_contradicted(user, text, &words, stretches);
                if !cancelled.is_empty() {
                    changes.extend(cancelled);
                    self.refresh();
                }
            }
            self.confirm_words(user, &words);
            return (Some(words), changes, Vec::new());
        }
        let special: Vec<(usize, usize)> = words
            .iter()
            .filter(|word| self.is_special(word))
            .map(|word| (word.start, word.end))
            .collect();
        // Symbols and the like are remembered for their reading, not learned
        // as words.
        let preferred: Vec<Feature> = words
            .iter()
            .filter(|word| self.is_special(word) && self.lattice.extra(word.id).preferred)
            .map(|word| Feature {
                reading: self.reading_of(word),
                surface: self.surface_of(word),
                sign: 1,
            })
            .filter(|feature| user.can_learn(&feature.reading, &feature.surface))
            .collect();
        let unknown = self.unknown_words(user, &words);
        if !unknown.is_empty() {
            changes.extend(user.add_words(&unknown));
            // Built again with the learned words, and without the words
            // added to this reading: the lesson must hold when they are
            // gone, as they will be the next time. The special words that
            // are not learned stay, or the text could not be found again.
            let reading: String = self.lattice.chars.iter().collect();
            let kept: Vec<Extra> = self
                .lattice
                .extras_within(self.lattice.len())
                .into_iter()
                .filter(|extra| extra.word.special && !extra.word.learned)
                .collect();
            self.user_generation = user.generation();
            self.build(&reading, 0, kept);
        }
        // A correction: what was on screen (`shown`, or else this session's
        // first choice) lost, in the words where it differs from the commit
        // (what the commit is about). The lessons that favoured it over the
        // commit go first, then the steps below make the commit win by the
        // margin (`LearningParams::cancel_contrary`).
        let screen = self.path_of(text).and_then(|(_, words)| {
            let screen = match shown {
                Some(shown) => self.path_of(shown).map(|(_, words)| words),
                None => self.best_words().map(|(_, words)| words),
            }?;
            (self.text_of(&screen) != text).then_some((words, screen))
        });
        let about = match &screen {
            Some((words, screen)) => may_teach(self.differing_words(user, words, screen, &special)),
            None => Vec::new(),
        };
        if user.params().cancel_contrary && !about.is_empty() {
            let cancelled = user.cancel(&about);
            if !cancelled.is_empty() {
                changes.extend(cancelled);
                self.refresh();
            }
        }
        let mut chosen_path = None;
        for _ in 0..=user.params().max_steps {
            let Some((cost, words)) = self.path_of(text) else {
                break;
            };
            let Some((best_cost, best)) = self.best_words() else {
                chosen_path = Some(words);
                break;
            };
            let same = best.len() == words.len()
                && best
                    .iter()
                    .zip(&words)
                    .all(|(a, b)| a.id == b.id && a.start == b.start);
            let features = if same || changes.len() > 4 * MAX_READING_CHARS {
                Vec::new()
            } else if self.text_of(&best) == text {
                // Another way to the same text: nothing to learn.
                Vec::new()
            } else {
                may_teach(self.differing_words(user, &words, &best, &special))
            };
            chosen_path = Some(words);
            if features.is_empty() {
                break;
            }
            let step = user.teach(&features, cost - best_cost);
            if step.is_empty() {
                break;
            }
            changes.extend(step);
            self.refresh();
        }
        // The user was shown `shown` and committed something else: the words
        // they replaced were wrong for them and the words they put there
        // right, whatever this session would have put first by itself. One
        // step, so that the pairs are on record (`UserData::taught`) for
        // whoever proposed `shown` and will propose it again, and so that
        // the committed text wins over `shown` too.
        if let (Some(shown), Some(words)) = (shown.filter(|shown| *shown != text), &chosen_path) {
            let words = words.clone();
            if let Some((rejected_cost, rejected)) = self.path_of(shown) {
                let features = may_teach(self.differing_words(user, &words, &rejected, &special));
                if !features.is_empty() && changes.len() <= 4 * MAX_READING_CHARS {
                    let gap = self
                        .path_of(text)
                        .map_or(0, |(cost, _)| cost.saturating_sub(rejected_cost));
                    let step = user.teach(&features, gap);
                    if !step.is_empty() {
                        changes.extend(step);
                        self.refresh();
                    }
                }
            }
        }
        if chosen_path.is_some() && !preferred.is_empty() {
            changes.extend(user.teach(&preferred, 0));
        }
        if let Some(words) = &chosen_path {
            self.confirm_words(user, words);
        }
        (chosen_path, changes, about)
    }

    /// For a commit of what the neural lane wrote over this session's first
    /// choice (`words`, the path of `text`; the lane wrote `stretches` of
    /// the reading, in characters): the lessons that made this session put
    /// something else first there, as far as they are not the user's
    /// choices ([`UserData::cancel_unchosen`]). Nothing is taught. Lessons
    /// are compared as for a correction, on the words of either path that
    /// lie in a stretch.
    fn cancel_contradicted(
        &self,
        user: &UserData,
        text: &str,
        words: &[Word],
        stretches: &[(usize, usize)],
    ) -> Vec<Change> {
        if !user.params().cancel_contrary {
            return Vec::new();
        }
        let Some((_, best)) = self.best_words() else {
            return Vec::new();
        };
        if self.text_of(&best) == text {
            return Vec::new();
        }
        let within = |word: &&Word| {
            stretches
                .iter()
                .any(|&(start, end)| word.start < end && start < word.end)
        };
        let special: Vec<(usize, usize)> = words
            .iter()
            .filter(|word| self.is_special(word))
            .map(|word| (word.start, word.end))
            .collect();
        let committed: Vec<Word> = words.iter().filter(within).cloned().collect();
        let first: Vec<Word> = best.iter().filter(within).cloned().collect();
        let contradicted = self.differing_words(user, &committed, &first, &special);
        if contradicted.is_empty() {
            return Vec::new();
        }
        user.cancel_unchosen(&contradicted)
    }

    /// Renews what was learned about `words`: the lessons of their
    /// spellings, not of the other spellings of their readings.
    fn confirm_words(&self, user: &UserData, words: &[Word]) {
        let pairs: Vec<(String, String)> = words
            .iter()
            .filter(|word| !is_fallback(word.id))
            .map(|word| (self.reading_of(word), self.surface_of(word)))
            .collect();
        user.confirm(pairs.iter().map(|(r, s)| (r.as_str(), s.as_str())));
    }

    fn text_of(&self, words: &[Word]) -> String {
        words.iter().map(|word| self.surface_of(word)).collect()
    }

    /// The user committed `text` for the current reading.
    ///
    /// * If the session has user data, learning is on, the session is not
    ///   private and may teach ([`Session::set_teaching`]), the commit is
    ///   compared with the converter's first choice and what differs is
    ///   learned (see [`crate::user::learning`]).
    /// * The class of the last committed word is remembered, so that the
    ///   next conversion continues the sentence instead of starting one.
    /// * `text` is appended to the left context and the reading is cleared.
    ///
    /// `text` need not be a candidate this session offered. If it is not a
    /// conversion of the reading at all (the frontend committed raw keys,
    /// say), nothing is learned and the next conversion starts as at the
    /// beginning of a sentence.
    pub fn commit(&mut self, text: &str) -> CommitReport {
        self.commit_shown(text, None)
    }

    /// [`Session::commit`], for a commit made while the user was looking at
    /// `shown`: a conversion of the same reading that somebody other than
    /// this session put first (the neural lane's verified result, or what
    /// live conversion displayed).
    ///
    /// If the user committed something else, they corrected `shown`, and
    /// that is learned too: the words only `shown` has become dearer and the
    /// words only `text` has cheaper, by one step. Without this a user whose
    /// spelling the dictionary lane already agrees with could correct the
    /// same change of the other lane for ever: comparing with this session's
    /// own first choice, there would be nothing to learn.
    ///
    /// `shown` equal to `text` is a commit of what was shown: nothing is
    /// learned, not even against this session's own first choice. The user
    /// accepted what they were shown; that says nothing about the spellings
    /// it passed over. The commit is recorded in the input history, and
    /// the lessons of its readings are renewed, as by any commit. `shown`
    /// that is not a conversion of the reading teaches nothing more than
    /// [`Session::commit`] does.
    pub fn commit_shown(&mut self, text: &str, shown: Option<&str>) -> CommitReport {
        self.commit_written(text, text, Made::Shown(shown))
    }

    /// A commit of what the neural lane wrote, as the user was shown it:
    /// [`Session::commit_shown`] with `text` as what was shown, so nothing
    /// is taught. `model` are the stretches of the reading (in characters,
    /// `start..end`) that the lane wrote; the whole reading for a verified
    /// conversion of all of it.
    ///
    /// One thing more is learned there: where `text` differs from this
    /// session's first choice, the lessons that made it so are cancelled,
    /// as long as they are not the user's own. A lesson the user chose
    /// twice or more, one that holds against the lane
    /// ([`UserData::taught`]), and a word the user registered stay. So a
    /// lesson from a commit the user did not choose stops putting a spelling
    /// first that the model keeps correcting. Undoing the commit puts it
    /// back.
    pub fn commit_verified(&mut self, text: &str, model: &[(usize, usize)]) -> CommitReport {
        self.commit_written(text, text, Made::Verified(model))
    }

    /// [`Session::commit_shown`], for a text the frontend says the user
    /// chose (from the candidates, or with a conversion key): what it
    /// teaches counts as one choice of the user's. The spelling the user
    /// replaced holds against the neural lane from the first such commit
    /// ([`crate::LearningParams::refuse_after`]), the one they chose after
    /// two ([`crate::LearningParams::protect_after`]); before that, and for a
    /// commit that is not marked so, a lesson only re-ranks the candidates.
    /// A text equal to `shown` still teaches nothing.
    pub fn commit_chosen(&mut self, text: &str, shown: Option<&str>) -> CommitReport {
        self.commit_written(text, text, Made::Chosen(shown))
    }

    /// Like [`Session::commit`], but nothing is learned: for a text the
    /// user did not choose word by word. A live conversion that still shows
    /// a word as typed when Enter is pressed commits that word in kana
    /// because the policy held it back, not because the user wants it in
    /// kana.
    pub fn commit_unlearned(&mut self, text: &str) -> CommitReport {
        self.commit_written(text, text, Made::Unlearned)
    }

    /// A commit of `text` that this session knows as `written`: the same
    /// words, with some characters in another width. While text is typed, a
    /// frontend shows the digits of the reading full-width, and `１００円` on
    /// screen is this session's `100円`; nobody chose the difference, so it
    /// must not be learned as if somebody had.
    ///
    /// What the commit teaches is worked out from `written` (and from what
    /// `made` says was shown, in this session's writing too). What is kept
    /// of it, the left context and the input history, is `text`.
    /// It has as many characters as `written`; otherwise the history gets
    /// `written`.
    pub fn commit_written(&mut self, text: &str, written: &str, made: Made<'_>) -> CommitReport {
        let (shown, learn, chosen, model) = match made {
            Made::Shown(shown) => (shown, true, false, None),
            Made::Chosen(shown) => (shown, true, true, None),
            Made::Verified(model) => (Some(written), true, false, Some(model)),
            Made::Unlearned => (None, false, false, None),
        };
        let before = LastCommit {
            changes: Vec::new(),
            recorded: Vec::new(),
            left_context: self.left_context.clone(),
            context: self.context.clone(),
            after: String::new(),
        };
        self.refresh();
        self.lattice.begin();
        let learner = self
            .user
            .clone()
            .filter(|user| learn && user.learning_enabled() && !self.private && self.teaching);
        let (words, changes) = match &learner {
            Some(user) => {
                let (words, mut changes, about) = self.learn(user, written, shown, chosen, model);
                let counted = user.count_choices(&changes, chosen.then_some(&about[..]));
                changes.extend(counted);
                (words, changes)
            }
            None => (self.path_of(written).map(|(_, words)| words), Vec::new()),
        };
        let report = CommitReport {
            recognized: words.is_some(),
            learned: changes.len(),
        };
        // What was committed, for suggestions: by the same rules as
        // learning (on, with user data, not private).
        let recorded = match (&learner, &words) {
            (Some(user), Some(words)) => {
                let same_length = text.chars().count() == written.chars().count();
                let kept = if same_length { text } else { written };
                user.record_history(&self.history_pairs(kept, words))
            }
            _ => Vec::new(),
        };

        // After the end of a sentence the next word begins one, whatever
        // class the full stop has.
        let ends_sentence = text.ends_with(SENTENCE_ENDS);
        let last = words.as_ref().and_then(|words| words.last());
        let context = last.filter(|_| !ends_sentence).map(|last| {
            let skip = text.chars().count().saturating_sub(ANCHOR_CHARS);
            Context {
                right_id: last.right_id,
                anchor: text.chars().skip(skip).collect(),
            }
        });
        self.lattice.truncate(0);
        self.overflow.clear();
        if self.private {
            // Nothing of the text is kept, and with it no place to continue
            // from.
            self.left_context.clear();
            self.last_commit = None;
            self.set_context(None);
        } else {
            self.left_context.push_str(text);
            if self.left_context.len() > MAX_LEFT_CONTEXT_BYTES {
                self.left_context = tail(&self.left_context, MAX_LEFT_CONTEXT_BYTES).to_string();
            }
            self.last_commit = Some(LastCommit {
                changes,
                recorded,
                after: self.left_context.clone(),
                ..before
            });
            self.set_context(context);
        }
        self.tableau.truncate(0);
        report
    }

    /// Takes the last commit back: what it taught is unlearned, and the left
    /// context and the remembered word class are what they were before it.
    /// For when the user deletes what they have just committed. Returns
    /// false if there is no commit to take back (none yet, already taken
    /// back, or made in a private session). The reading is not restored.
    ///
    /// What the commit taught is unlearned whatever happened since. The left
    /// context is put back only if it is still the one the commit left: if
    /// it was set to something else in between, the cursor is elsewhere and
    /// that text stands.
    pub fn undo_commit(&mut self) -> bool {
        let Some(last) = self.last_commit.take() else {
            return false;
        };
        if let Some(user) = &self.user {
            user.revert(&last.changes);
            user.revert_history(&last.recorded);
        }
        if self.left_context == last.after {
            self.left_context = last.left_context;
            self.set_context(last.context);
        }
        true
    }

    /// What a commit of `text`, spelled by `words` (character for character,
    /// if not in the same width), puts into the input history: the whole
    /// commit, and each of its phrases (文節) if it has more than one.
    /// Phrases whose reading is one character, and phrases of nothing but
    /// particles and auxiliaries (`は`, `ですね`), are not worth suggesting;
    /// nor is anything with a date, a calculated answer, an address or a
    /// long number ([`long_numbers`]) in it, or with a part of one.
    fn history_pairs(&self, text: &str, words: &[Word]) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = Vec::new();
        let reading: String = self.lattice.chars.iter().collect();
        if reading.chars().count() >= 2
            && !words.iter().any(|word| self.is_fleeting(word))
            && long_numbers(&reading).is_empty()
            && long_numbers(text).is_empty()
        {
            pairs.push((reading, text.to_string()));
        }
        let phrases = self.history_phrases(text, words);
        if phrases.len() > 1 {
            for phrase in phrases {
                if phrase.worth_suggesting
                    && !pairs
                        .iter()
                        .any(|(r, t)| *r == phrase.reading && *t == phrase.text)
                {
                    pairs.push((phrase.reading, phrase.text));
                }
            }
        }
        pairs
    }

    /// The phrases (文節) of a path through the reading, for the input
    /// history, as `text` writes them.
    fn history_phrases(&self, text: &str, words: &[Word]) -> Vec<HistoryPhrase> {
        let mut phrases = Vec::new();
        let mut start = 0;
        let mut rest = text.chars();
        // Looked for in the whole: a number in groups (`090-1234-5678`) is
        // several phrases.
        let whole: String = self.lattice.chars.iter().collect();
        let numbers = [long_numbers(&whole), long_numbers(text)];
        // Where the phrase begins in the two, in bytes.
        let mut from = [0, 0];
        for index in 1..=words.len() {
            if index == words.len() || self.starts_phrase(&words[index - 1], &words[index]) {
                let group = &words[start..index];
                let content = group.iter().any(|word| {
                    is_fallback(word.id)
                        || self.dict.class_flags(word.left_id) & class::FUNCTION == 0
                });
                let reading: String = group.iter().map(|word| self.reading_of(word)).collect();
                let chars: usize = group
                    .iter()
                    .map(|word| self.surface_of(word).chars().count())
                    .sum();
                let text: String = rest.by_ref().take(chars).collect();
                let mut fleeting = group.iter().any(|word| self.is_fleeting(word));
                for (side, bytes) in [reading.len(), text.len()].into_iter().enumerate() {
                    let to = from[side] + bytes;
                    fleeting |= numbers[side]
                        .iter()
                        .any(|number| number.start < to && from[side] < number.end);
                    from[side] = to;
                }
                phrases.push(HistoryPhrase {
                    span: group[0].start..group[group.len() - 1].end,
                    worth_suggesting: content && !fleeting && reading.chars().count() >= 2,
                    reading,
                    text,
                });
                start = index;
            }
        }
        phrases
    }

    // ----- phrases -----------------------------------------------------------

    /// Whether `word` starts a new phrase after `previous`.
    fn starts_phrase(&self, previous: &Word, word: &Word) -> bool {
        // A digit that was passed through is a number like one from the
        // dictionary (the search uses either for the digits of `100`).
        let flags_of = |word: &Word, class: u16| {
            if !is_fallback(word.id) {
                Some(self.dict.class_flags(class))
            } else {
                let passed = self.lattice.unknown_surface(word.id, word.end);
                rewrite::number::ascii_digit(passed).map(|_| class::NUMBER)
            }
        };
        let (Some(before), Some(flags)) = (
            flags_of(previous, previous.right_id),
            flags_of(word, word.left_id),
        ) else {
            // Characters no dictionary knows form one phrase with their
            // like.
            return !(is_fallback(word.id) && is_fallback(previous.id));
        };
        if flags & class::DEPENDENT != 0 || before & class::PREFIX != 0 {
            return false;
        }
        !(flags & class::NUMBER != 0 && before & class::NUMBER != 0)
    }

    fn phrase(&self, words: &[Word]) -> Phrase {
        let words: Vec<Segment> = words.iter().map(|word| self.segment(word)).collect();
        Phrase {
            reading: words.iter().map(|w| w.reading.as_str()).collect(),
            text: words.iter().map(|w| w.surface.as_str()).collect(),
            words,
        }
    }

    /// The search for a conversion whose first phrases are `fixed`: the
    /// tableau, and the positions where the fixed phrases end.
    ///
    /// A phrase may be fixed as a candidate of the rewriting stage (a date,
    /// another form of a number). If the search finds no conversion, the
    /// special words that could spell the fixed texts are added to the
    /// lattice and the search is made again.
    fn fixed_search(&mut self, fixed: &[FixedPhrase<'_>]) -> Option<(Tableau, Vec<u32>)> {
        self.lattice.begin();
        let found = self.fixed_search_once(fixed)?;
        if found.0.final_state().is_some() {
            return Some(found);
        }
        let texts = || fixed.iter().filter_map(|phrase| phrase.text);
        for text in texts() {
            self.lattice.use_spelled(text);
        }
        let mut added = false;
        for text in texts() {
            added |= self.add_special_words(text, false);
        }
        if added {
            self.fixed_search_once(fixed)
        } else {
            Some(found)
        }
    }

    fn fixed_search_once(&mut self, fixed: &[FixedPhrase<'_>]) -> Option<(Tableau, Vec<u32>)> {
        self.refresh();
        if !self.overflow.is_empty() {
            return None;
        }
        let mut ends = Vec::with_capacity(fixed.len());
        let mut end = 0usize;
        let mut texts = Vec::new();
        let mut open = false;
        for phrase in fixed {
            if phrase.chars == 0 {
                return None;
            }
            end = end.checked_add(phrase.chars)?;
            if end > self.lattice.len() {
                return None;
            }
            ends.push(end as u32);
            match phrase.text {
                // A spelling can only be required from the start on.
                Some(_) if open => return None,
                Some(text) => texts.push(text),
                None => open = true,
            }
        }
        let dict = &*self.dict;
        let mut tableau = Tableau::phrased(self.start_right_id(), ends.clone(), &texts);
        for _ in 0..self.lattice.len() {
            tableau.extend(dict, &self.lattice, &mut self.scratch);
        }
        Some((tableau, ends))
    }

    /// Converts the reading into phrases (文節), with the first ones as the
    /// user fixed them.
    ///
    /// With `fixed` empty this is the best candidate, split into phrases.
    /// Otherwise phrase *i* of the result covers exactly `fixed[i].chars`
    /// characters of the reading and is written `fixed[i].text` where that
    /// is given, and the rest of the reading is converted again under those
    /// boundaries. This is what resizing a phrase (文節の伸縮) needs: pass
    /// the phrases before the one being resized as they are shown, then the
    /// resized one with its new length and no text.
    ///
    /// Texts can be given for the leading phrases only, not after one
    /// without. `None` if `fixed` is longer than the reading, breaks that
    /// rule, or asks for a spelling the dictionaries cannot produce there,
    /// or if the reading is longer than [`MAX_READING_CHARS`].
    ///
    /// Where a phrase ends is decided from the word classes the dictionary
    /// records (`Dictionary::class_flags`); with a dictionary that records
    /// none, every word is a phrase.
    pub fn phrases(&mut self, fixed: &[FixedPhrase<'_>]) -> Option<Vec<Phrase>> {
        if self.lattice.len() == 0 {
            return fixed.is_empty().then(Vec::new);
        }
        let (tableau, ends) = self.fixed_search(fixed)?;
        let (_, path) = tableau.best_path(&self.dict)?;
        let words = self.words(&tableau, &path);
        self.use_words(&words);

        let mut phrases = Vec::new();
        let mut at = 0;
        for (phrase, &end) in fixed.iter().zip(&ends) {
            let count = words[at..]
                .iter()
                .take_while(|word| word.end <= end as usize)
                .count();
            let found = self.phrase(&words[at..at + count]);
            debug_assert!(phrase.text.is_none_or(|text| text == found.text));
            phrases.push(found);
            at += count;
        }
        let mut start = at;
        for index in at + 1..=words.len() {
            if index == words.len() || self.starts_phrase(&words[index - 1], &words[index]) {
                phrases.push(self.phrase(&words[start..index]));
                start = index;
            }
        }
        if !self.overflow.is_empty() {
            phrases.push(Phrase {
                reading: self.overflow.clone(),
                text: self.overflow.clone(),
                words: Vec::new(),
            });
        }
        Some(phrases)
    }

    /// Converts the reading into phrases that spell exactly `text`, the
    /// first ones as `fixed` (each with its text) says.
    ///
    /// This is what a live conversion needs when the user asks to correct
    /// it: the text on screen, cut into phrases where the dictionary's word
    /// classes say, without changing a character of it. As for a commit
    /// ([`Session::commit`]), a text with a candidate of the rewriting stage
    /// in it is one the reading can be written as: the neural lane writes
    /// `300円` for `さんびゃくえん`, which no dictionary lists. `None` if
    /// `text` cannot be spelled for this reading under those boundaries, or
    /// a fixed phrase has no text; [`Session::phrases_shown`] has an answer
    /// then too.
    pub fn phrases_spelled(
        &mut self,
        fixed: &[FixedPhrase<'_>],
        text: &str,
    ) -> Option<Vec<Phrase>> {
        if self.lattice.len() == 0 {
            return (fixed.is_empty() && text.is_empty()).then(Vec::new);
        }
        self.refresh();
        if !self.overflow.is_empty() {
            return None;
        }
        let mut ends = Vec::with_capacity(fixed.len());
        let mut end = 0usize;
        for phrase in fixed {
            phrase.text?;
            end = end.checked_add(phrase.chars).filter(|_| phrase.chars > 0)?;
            if end > self.lattice.len() {
                return None;
            }
            ends.push(end as u32);
        }
        self.lattice.begin();
        let mut tableau = self.search(text.as_bytes(), true, ends.clone());
        if tableau.final_state().is_none() && self.add_special_words(text, false) {
            tableau = self.search(text.as_bytes(), true, ends.clone());
        }
        let (_, path) = tableau.best_path(&self.dict)?;
        let words = self.words(&tableau, &path);
        self.use_words(&words);

        let mut phrases = Vec::new();
        let mut at = 0;
        for (phrase, &end) in fixed.iter().zip(&ends) {
            let count = words[at..]
                .iter()
                .take_while(|word| word.end <= end as usize)
                .count();
            let found = self.phrase(&words[at..at + count]);
            // The text as a whole is right; the cut between two phrases
            // may still fall elsewhere in the spelling.
            if phrase.text != Some(found.text.as_str()) {
                return None;
            }
            phrases.push(found);
            at += count;
        }
        let mut start = at;
        for index in at + 1..=words.len() {
            if index == words.len() || self.starts_phrase(&words[index - 1], &words[index]) {
                phrases.push(self.phrase(&words[start..index]));
                start = index;
            }
        }
        Some(phrases)
    }

    /// The phrases of a text that is on screen, whatever it is made of:
    /// [`Session::phrases_spelled`] for the text of `words`, the words the
    /// screen shows (each with its text; together they cover the reading).
    ///
    /// The text is never changed. Where no dictionary has one of the words
    /// (it was typed by hand, or came from a lattice that had a word this
    /// one lacks), that word is taken as it is, as a noun, and the rest is
    /// cut around it. Such a word is only found by a search for a text that
    /// has it, and a commit of it teaches nothing. A text that cannot be cut
    /// at all is one phrase. `fixed` is given up before the text is.
    ///
    /// `None` only if `words` do not cover the reading, or one has no text.
    pub fn phrases_shown(
        &mut self,
        fixed: &[FixedPhrase<'_>],
        words: &[FixedPhrase<'_>],
    ) -> Option<Vec<Phrase>> {
        let text: String = words.iter().map(|word| word.text).collect::<Option<_>>()?;
        let reading = self.reading();
        if words.iter().map(|word| word.chars).sum::<usize>() != reading.chars().count() {
            return None;
        }
        if let Some(phrases) = self.phrases_spelled(fixed, &text) {
            return Some(phrases);
        }
        self.add_shown_words(words);
        let phrases = self
            .phrases_spelled(fixed, &text)
            .or_else(|| self.phrases_spelled(&[], &text))
            .unwrap_or_else(|| {
                vec![Phrase {
                    reading,
                    text,
                    words: Vec::new(),
                }]
            });
        Some(phrases)
    }

    /// Adds those of `words` (as for [`Session::phrases_shown`]) that the
    /// lattice does not have, as special words that teach nothing. They are
    /// what is on screen: special words that are not make room for them, if
    /// there is too little ([`Lattice::add_extra`]).
    fn add_shown_words(&mut self, words: &[FixedPhrase<'_>]) {
        let [_, _, class] = self.special_classes;
        self.lattice.begin();
        let mut missing = Vec::new();
        let mut end = 0;
        for word in words {
            let start = end;
            end += word.chars;
            let Some(surface) = word.text else { continue };
            if end > self.lattice.len() {
                break;
            }
            if start == end {
                continue;
            }
            match self.word_written(start, end, surface) {
                Some(id) => self.lattice.use_extras([id]),
                None => missing.push(ExtraWord {
                    start: start as u32,
                    end: end as u32,
                    surface: surface.to_string(),
                    left_id: class,
                    right_id: class,
                    cost: SPECIAL_WORD_COST,
                    special: true,
                    learned: false,
                    preferred: false,
                }),
            }
        }
        for word in missing {
            self.lattice.add_extra(word);
        }
    }

    /// The word of the lattice over characters `start..end` of the reading
    /// that is written `surface`, if it has one.
    fn word_written(&self, start: usize, end: usize, surface: &str) -> Option<u32> {
        self.lattice.ends[end]
            .iter()
            .filter(|span| span.start as usize == start)
            .flat_map(|span| span.first..span.first + span.count)
            .find(|&id| {
                self.surface_of(&Word {
                    start,
                    end,
                    id,
                    left_id: 0,
                    right_id: 0,
                }) == surface
            })
    }

    /// Up to `n` ways to write the last phrase of `fixed`, best first, given
    /// the phrases before it. The phrase's own `text` is ignored. The
    /// reading itself, in hiragana and in katakana, is among them if `n`
    /// leaves room for the two; spellings that put only some of the
    /// characters in katakana are not.
    ///
    /// Empty under the conditions for which [`Session::phrases`] returns
    /// `None`.
    pub fn phrase_candidates(&mut self, fixed: &[FixedPhrase<'_>], n: usize) -> Vec<String> {
        self.phrase_texts(fixed, n, n, n)
    }

    /// The whole list of ways to write the last phrase of `fixed`, of which
    /// [`Session::phrase_candidates`] with `first` (or fewer) gives the
    /// start: at most `max` long, from a search for at least `first`
    /// ordinary candidates, and for up to [`LIST_ORDINARY`] of a short
    /// phrase ([`LIST_WORK_CHARS`]). This is what a list paged through goes
    /// on with after its first page.
    ///
    /// Without the reading in hiragana and in katakana, the first page is
    /// the start of this list: the rules of the rewriting stage place the
    /// candidates by the ordinary candidates in front of them, which a
    /// longer search does not change. Rule 10, which puts a registered word
    /// second, takes only those the first page's search finds: one that
    /// only the longer search reaches keeps its place by cost, after the
    /// first page, instead of moving in front of it. The two forms of the
    /// reading come last here, unless the search found them earlier.
    pub fn phrase_list(
        &mut self,
        fixed: &[FixedPhrase<'_>],
        first: usize,
        max: usize,
    ) -> Vec<String> {
        let chars = fixed.last().map_or(1, |phrase| phrase.chars.max(1));
        let ordinary = (LIST_WORK_CHARS / chars)
            .min(LIST_ORDINARY)
            .max(first)
            .min(max);
        self.phrase_texts(fixed, max, first, ordinary)
    }

    /// Up to `n` ways to write the last phrase of `fixed`, from a search for
    /// up to `ordinary` ordinary candidates, of which those that a search
    /// for `first` finds may be moved up as registered words (rule 10).
    fn phrase_texts(
        &mut self,
        fixed: &[FixedPhrase<'_>],
        n: usize,
        first: usize,
        ordinary: usize,
    ) -> Vec<String> {
        let Some((last, earlier)) = fixed.split_last() else {
            return Vec::new();
        };
        let mut limits: Vec<FixedPhrase<'_>> = earlier.to_vec();
        limits.push(FixedPhrase {
            chars: last.chars,
            text: None,
        });
        let Some((tableau, ends)) = self.fixed_search(&limits) else {
            return Vec::new();
        };
        let end = ends[ends.len() - 1] as usize;
        let start = end - last.chars;
        // Rank by what follows in the best conversion under these
        // boundaries, so that the candidates fit the rest of the sentence.
        let best = tableau
            .best_path(&self.dict)
            .map_or_else(Vec::new, |(_, path)| self.words(&tableau, &path));
        self.use_words(&best);
        let next_left_id = best
            .iter()
            .find(|word| word.start >= end)
            .map_or(self.dict.eos_left_id(), |word| word.left_id);

        let reading: String = self.lattice.chars[start..end].iter().collect();
        let katakana = crate::kana::to_katakana(&reading);
        let mut seen: Vec<String> = Vec::new();
        let mut found: Vec<Draft> = Vec::new();
        let mut search = NBest::ending_at(
            &self.dict,
            &tableau,
            tableau.free_state_at(end),
            next_left_id,
        );
        // As many as the rules of the rewriting stage look at, so that the
        // list does not depend on how many were asked for.
        let wanted_of = |count: usize| {
            if self.rewriter.is_on() {
                count.max(rewrite::LOOKAHEAD)
            } else {
                count
            }
        };
        let budget_of = |wanted: usize| wanted.saturating_mul(64).saturating_add(256);
        let wanted = wanted_of(ordinary);
        let mut budget = budget_of(wanted);
        // Where a search for the first page would have stopped: the paths
        // come in the same order however many are wanted.
        let first_wanted = wanted_of(first.min(ordinary));
        let first_budget = budget_of(first_wanted);
        let mut first_found = None;
        let mut paths = 0;
        while found.len() < wanted && budget > 0 {
            if first_found.is_none() && (found.len() >= first_wanted || paths >= first_budget) {
                first_found = Some(found.len());
            }
            paths += 1;
            budget -= 1;
            let Some((cost, path)) = search.next_path() else {
                break;
            };
            let words = self.words(&tableau, &path);
            let words: Vec<Word> = words
                .into_iter()
                .filter(|word| word.start >= start)
                .collect();
            let text = self.text_of(&words);
            // Katakana for single characters no dictionary has a word for
            // is how the whole reading gets written in katakana, which is
            // offered below; a mixture of the two is nobody's spelling.
            let patchwork =
                words.iter().any(|word| word.id == UNKNOWN_KATAKANA) && text != katakana;
            if !patchwork && !seen.contains(&text) {
                seen.push(text);
                found.push(self.draft(cost, &words));
            }
        }
        // Rule 10 puts a registered word second wherever the search found
        // it. A whole list moves only those the first page's search found,
        // so that it goes on from that page: one found later is listed by
        // its cost, once.
        let first_found = first_found.unwrap_or(found.len());
        for draft in found.iter_mut().skip(first_found) {
            for piece in &mut draft.pieces {
                piece.registered = false;
            }
        }
        // The first is the search's; other forms of a number, a date or a
        // symbol for this phrase follow by the rules of the rewriting stage.
        let mut out: Vec<String> = self
            .rewriter
            .list(&self.scene(), &found, (start, end), n)
            .into_iter()
            .map(|offer| offer.text)
            .collect();
        let missing: Vec<&String> = [&reading, &katakana]
            .into_iter()
            .filter(|plain| !out.contains(plain))
            .collect();
        // Room for them is made by dropping the weakest of the others.
        let room = n.saturating_sub(missing.len()).max(1);
        while out.len() > room {
            match out
                .iter()
                .rposition(|text| *text != reading && *text != katakana)
            {
                Some(weakest) => out.remove(weakest),
                None => break,
            };
        }
        out.extend(missing.into_iter().cloned());
        out.dedup();
        out.truncate(n);
        out
    }
}

/// Keeps the end of `text`, at most `max` bytes, cut at a character
/// boundary.
fn tail(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// Converts `reading` once, without keeping a session.
pub fn convert(dict: &Arc<Dictionary>, request: &Request<'_>) -> Vec<Candidate> {
    Session::new(Arc::clone(dict)).convert(request)
}
