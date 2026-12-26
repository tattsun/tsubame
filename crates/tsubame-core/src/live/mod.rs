//! Live conversion: what to show while the user types.
//!
//! tsubame converts as the user types, without a conversion key, from two
//! sources of different speed: the dictionary lane answers a key in
//! microseconds with a *draft* that is often wrong somewhere in a sentence,
//! and the neural lane answers tens of milliseconds later with a *verified*
//! text that is much better. Whatever is shown first therefore tends to
//! change under the user's eyes. [`Live`] owns the decision of what to show
//! when: one state machine in the shared core, so that every frontend
//! behaves the same.
//!
//! # What it is given, what it yields
//!
//! [`Live`] is fed events and nothing else. It never reads a clock, starts a
//! thread or talks to a model:
//!
//! | Event | Call |
//! | --- | --- |
//! | A key changed the reading (or only the pending keys) | [`Live::typed`] |
//! | A verification arrived, for this reading or an older one | [`Live::verified`] |
//! | Time passed (the caller woke up when [`Step::wake`] said) | [`Live::tick`] |
//! | The user asked for the conversion now (Enter) | [`Live::flush`] |
//! | The user chose a conversion by hand | [`Live::decide`] |
//! | The user opened or closed the candidate list | [`Live::set_selecting`] |
//! | The caret moved inside the composition | [`Live::moved`] |
//! | The composition ended | [`Live::reset`] |
//!
//! Each call returns a [`Step`]: whether the display changed, whether a
//! verification should be requested (an [`Order`]), and when to call
//! [`Live::tick`] if nothing else happens first. The display itself is
//! [`Live::screen`]: the composition as a list of words, each shown either
//! converted or still in kana, and the keys that are no kana yet.
//!
//! Drafts come from the [`Session`] the caller passes in, which must hold
//! the reading being composed. The policy asks it for the best conversion
//! *that starts with the text it has decided to keep*
//! ([`Session::candidates_with_prefix`]); that is all it needs from the
//! dictionary lane, and it costs tens of microseconds.
//!
//! # The rules
//!
//! The display is a prefix that is kept, followed by a tail that is free:
//!
//! 1. **Decided by hand** ([`Live::decide`]). Never changed by anything
//!    automatic, and neither is anything before it.
//! 2. **Frozen**: converted text that is far enough behind the cursor
//!    ([`Config::freeze_window`]) or has stood long enough
//!    ([`Config::freeze_after`]). Nothing automatic changes it again.
//! 3. **Verified**: the words a verification agreed with. Drafts keep to
//!    them; a later verification may still change them while they are not
//!    frozen. The last word of a verification may grow into another word
//!    with the next key: it is kept only if the draft then still ends a word
//!    where it ended ([`Config::keep_last_word`]). And where the
//!    dictionary's own conversion has a word that begins in what the model
//!    read and ends in what was typed since, the verified words from there
//!    on are given up ([`OUTGROWN`] says when, if they are on screen): the
//!    model chose them before that word was there to choose (`に`, which is
//!    all that `にほ` can begin with, before `にほんご` could be `日本語`).
//! 4. **The tail**: the best conversion of the rest under all of the above.
//!    Each of its words is shown converted or kept in kana according to
//!    [`Config::tail`], [`Config::hold`], [`Config::settle`],
//!    [`Config::patience`] and [`Config::min_chars`].
//!
//! Two things hold whatever the configuration:
//!
//! * **Text never goes back to kana.** A word that was shown converted stays
//!   converted (possibly as another word) for as long as its reading stands.
//! * **A key never waits.** Every call does a bounded amount of dictionary
//!   work and returns; the model is only ever *asked* through an [`Order`].
//!
//! With no model at all ([`Live::set_verification`]) nothing waits for a
//! verification, and the same rules give a dictionary-only live conversion.
//!
//! # The caret
//!
//! The user may move the caret back into the composition and type there
//! ([`Live::set_caret`], [`Live::moved`]). The words held back are then the
//! ones at the caret, not the ones at the end; text after the point where
//! the reading changed keeps looking converted (it is drafted again, but it
//! does not fall back to kana); and a word the caret is inside is displayed
//! in kana, so that the caret has a place between two of its characters.
//! Anything kept (decided, frozen, verified) after the point where the
//! reading changed is given up: the layers are prefixes of the reading.
//!
//! # Keys that are a kana alone
//!
//! A romaji `n` is `ん` if nothing follows it, and the beginning of another
//! kana if a vowel does. While the user types, it is one of the keys still
//! pending: shown as typed, and the reading ends before it. When the user
//! rests, or asks for the conversion ([`Live::flush`]), it counts as what it
//! is alone ([`Pending::alone`]): the policy takes it up into the reading,
//! and the word it ends is converted whole (`しゃしん` → 写真, not `しゃし` and
//! an `ん` after it). The next key may still make another kana of it; the
//! caller then gives [`Live::typed`] the reading without it, as after a
//! Backspace.
//!
//! A pause is longer while such a key waits ([`ALONE_PAUSE`]), so that a
//! typist who hesitates between the `n` and the `a` of `な` seldom sees the
//! `ん`; until then the words held back stay kana. Where the word with the key
//! in it is still shown in kana, the key is shown as typed ([`Live::screen`]).
//!
//! # Bursts
//!
//! Keys that come faster than anybody types ([`Config::burst`]) are not
//! converted one by one: what the burst typed stays kana, no verification is
//! ordered per key, and when it is over one verification is ordered for the
//! whole reading (from [`Live::tick`]).
//!
//! # Adapting to the machine
//!
//! [`Tuner`] works out [`Config::patience`] and [`Config::pause`] from how
//! fast the model answered and the user typed recently; the caller applies
//! it ([`Live::set_config`]) when a composition starts.
//!
//! `docs/live-conversion.md` has the reasoning behind the rules, the
//! defaults and the presets.

mod config;
#[cfg(test)]
mod tests;
mod tune;

pub use config::{Config, PRESETS, Stale, Tail};
pub use tune::{
    LONGEST_GAP, LONGEST_PAUSE, MIN_ANSWERS, MIN_GAPS, SHORTEST_GAP, TUNE_WINDOW, Tuner, Tuning,
};

use std::time::Duration;

use crate::convert::{Candidate, Request, Segment, Session, convert};

/// How many of the dictionary lane's best conversions [`Tail::Confident`]
/// compares. A word counts as sure if none of these that costs less than the
/// margin more than the best writes it differently; conversions beyond the
/// first eight are not looked at.
pub const CONFIDENCE_CANDIDATES: usize = 8;

/// How much more a conversion that starts with the verified words has to
/// cost than the dictionary's best, before words that are shown converted
/// are given up for a longer word the model has not seen. In the
/// dictionary's units, 500 to a factor of e: 2,000 is a conversion the
/// dictionary holds to be about fifty times less likely.
///
/// Anything from 1,000 to 4,000 gives nearly the same; see
/// `docs/live-conversion.md` ("An answer from before the word was there").
pub const OUTGROWN: i32 = 2000;

/// How many times as long as [`Config::pause`] a pause is while a pending key
/// waits that is a kana alone (the `n` of `ん` or `な`).
///
/// Without it a typist whose pace is uneven saw the text rewritten more than
/// twice as often on the vowel after an `n`; see `docs/live-conversion.md`
/// ("An `n` at the end").
pub const ALONE_PAUSE: f64 = 1.5;

/// The keys typed that are no kana yet, for [`Live::typed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pending<'a> {
    /// The keys as typed ([`Composer::pending`](crate::Composer::pending)).
    pub keys: &'a str,
    /// The kana they are if nothing follows
    /// ([`Composer::alone`](crate::Composer::alone)); empty if none.
    pub alone: &'a str,
}

/// What is on screen, for a frontend that is given it ([`Live::screen`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Screen {
    /// The reading the pieces cover.
    pub reading: String,
    /// The composition, word by word.
    pub pieces: Vec<Piece>,
    /// Where the caret is, in characters of the reading.
    pub caret: usize,
    /// The keys that are shown as typed, at the caret.
    pub pending: String,
}

/// How a stretch of the composition is displayed, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Not converted (yet): the kana as typed.
    Kana,
    /// The dictionary lane's conversion; no verification has covered it.
    Draft,
    /// A verification agreed with it.
    Verified,
    /// The user decided it.
    Manual,
}

/// One word of the display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// The word covers characters `start..end` of the reading.
    pub start: usize,
    /// See `start`.
    pub end: usize,
    /// Those characters.
    pub reading: String,
    /// What is displayed for them: the reading itself for [`State::Kana`].
    pub text: String,
    /// See [`State`].
    pub state: State,
    /// True if nothing automatic will change this word any more: it was
    /// decided by hand or is frozen.
    pub settled: bool,
    /// True if the model was unsure of it: it is shown as a verification
    /// wrote it, and that verification had a [`Doubt`] about it. Never
    /// for a word in kana or decided by hand.
    pub unsure: bool,
    /// True if the model changed it: it is shown as a verification wrote
    /// it, and the dictionary's own conversion wrote that part of the
    /// reading otherwise ([`Verification::changes`]). Never for a word in
    /// kana or decided by hand.
    pub model_changed: bool,
}

/// A stretch of the display that the model was unsure of, as
/// [`Live::unsure`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsure {
    /// It covers characters `start..end` of the reading.
    pub start: usize,
    /// See `start`.
    pub end: usize,
    /// Where it is in [`Live::planned_text`], in bytes.
    pub bytes: std::ops::Range<usize>,
    /// How the model would write it, if the dictionary can.
    pub alternative: Option<String>,
}

/// A result of the neural lane, as the policy needs it. Plain borrowed data:
/// the core does not depend on the crate that produces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verification<'a> {
    /// The revision of the [`Order`] this answers.
    pub revision: u64,
    /// The reading that was verified.
    pub reading: &'a str,
    /// The verified conversion of that reading, word by word.
    pub words: &'a [Segment],
    /// Bytes at the start of the conversion's text that the model read and
    /// agreed with. Words beyond are not treated as verified.
    pub confirmed: usize,
    /// False if the request ran out of time or passes before the model had
    /// agreed with everything.
    pub complete: bool,
    /// Where the model hesitated, in order: stretches of `words` it would
    /// have written otherwise, by too little to change them. The display
    /// marks them ([`Piece::unsure`]) while they are shown as verified:
    /// those of a complete verification of the reading as it is, once the
    /// user pauses.
    pub doubts: &'a [Doubt],
    /// Where the model changed the conversion, in order: stretches of
    /// `words`, as ranges of indices, that the dictionary's own conversion
    /// of the reading writes otherwise. The display marks them
    /// ([`Piece::model_changed`]) for as long as it shows them as the
    /// verification wrote them. Unlike the doubts they are put in place
    /// with the words: the text changes at the same moment.
    pub changes: &'a [std::ops::Range<usize>],
}

/// A stretch of a verified conversion that the model was unsure of.
///
/// Plain data, made by the neural lane from the model's own figures; the
/// policy only keeps it with the words it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doubt {
    /// The words it covers: indices into [`Verification::words`].
    pub words: std::ops::Range<usize>,
    /// How the model would write those words, if the dictionary can: a
    /// text for the same part of the reading. `None` if it cannot.
    pub alternative: Option<String>,
}

/// A request for a verification of the current reading.
///
/// The caller adds the reading and the left context, which it has, and hands
/// the request to the neural lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// Echo this in the [`Verification`].
    pub revision: u64,
    /// Text the result must start with: what is decided by hand or frozen.
    /// The model should not spend time objecting to it.
    pub locked: String,
    /// Whether to interrupt a verification that is still running
    /// ([`Config::interrupt`]). If not, this request waits for it and
    /// replaces any other request that is waiting.
    pub interrupt: bool,
    /// How long the request may run ([`Config::budget`]).
    pub budget: Option<Duration>,
}

/// What an event led to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Step {
    /// The display ([`Live::pieces`], [`Live::pending`]) is not what it was
    /// before the call.
    pub changed: bool,
    /// Ask the neural lane for this.
    pub verify: Option<Order>,
    /// Call [`Live::tick`] at this time if no other event comes first.
    /// Times are on the clock of the `now` arguments.
    pub wake: Option<Duration>,
}

/// A phrase the user decided, for [`Live::decide`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decided<'a> {
    /// Its length in characters of the reading.
    pub chars: usize,
    /// How it is written.
    pub text: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Draft,
    Verified,
    Manual,
}

/// A word of the plan: a stretch of the reading and its conversion.
#[derive(Clone, PartialEq, Eq)]
struct Word {
    start: usize,
    end: usize,
    /// The conversion, whether or not it is displayed yet.
    text: String,
    source: Source,
    /// Displayed converted (as `text`) rather than as kana.
    shown: bool,
    /// When it began to be displayed the way it is.
    since: Duration,
    /// How long the reading was when a word first had these boundaries.
    born: usize,
    /// Since when the word could have been shown as a draft: nothing but
    /// the wait for a verification keeps it in kana.
    ready: Option<Duration>,
}

/// A doubt or a change of a verification, laid over the reading.
#[derive(Clone, PartialEq, Eq)]
struct Mark {
    /// It covers characters `start..end` of the reading.
    start: usize,
    end: usize,
    /// As the verification wrote them.
    text: String,
    /// How the model would write them, for a doubt; `None` for a change.
    alternative: Option<String>,
}

/// The marks of a verification, waiting for the user to pause.
#[derive(Clone)]
struct Waiting {
    /// Where the locked text ended when the verification came: the marks
    /// lie after it.
    lock_end: usize,
    marks: Vec<Mark>,
    /// The reading has not changed since.
    current: bool,
}

fn end_of(words: &[Word]) -> usize {
    words.last().map_or(0, |word| word.end)
}

fn text_of(words: &[Word]) -> String {
    words.iter().map(|word| word.text.as_str()).collect()
}

/// The display policy of one composition. See the [module](self).
///
/// A copy goes its own way from there; whoever makes one minds the session,
/// which has the reading and is not part of it.
#[derive(Clone)]
pub struct Live {
    config: Config,
    /// Whether there is a neural lane to wait for.
    verification: bool,
    reading: Vec<char>,
    /// Which characters of the reading are displayed as something other
    /// than the kana typed.
    converted: Vec<bool>,
    pending: String,
    /// The kana the pending keys are if nothing follows; empty if none.
    alone: String,
    /// Which characters of the reading, before the caret, are the pending
    /// keys as that kana ([`Live::take_up`]); empty while they are not in it.
    taken: std::ops::Range<usize>,
    revision: u64,
    last_key: Duration,
    /// Decided by hand: covers the reading from its start.
    manual: Vec<Word>,
    /// Frozen: continues `manual`.
    frozen: Vec<Word>,
    /// Verified and not frozen: continues `frozen`. May stop short of the
    /// end of the reading.
    verified: Vec<Word>,
    /// How much of the reading as it is now the verification behind
    /// `verified` was about.
    read_to: usize,
    /// The word a verification ended with, set aside when the reading grew
    /// past it ([`Config::keep_last_word`]).
    tentative: Option<Word>,
    /// The doubts of the verifications behind `verified` and `frozen`, in
    /// order. One counts only while the display has its words as the
    /// verification wrote them ([`Live::unsure`]).
    marks: Vec<Mark>,
    /// The doubts of the newest complete verification. The model's margins
    /// move with every key (the whole reading is in its prompt), so marks
    /// change only while nobody types: these replace the marks after the
    /// locked text when the user pauses or asks to see everything, if the
    /// reading is still the one the verification read.
    waiting: Option<Waiting>,
    /// Where text has frozen since the marks were last put in place, and
    /// the marks of [`Live::waiting`] over it when it froze. The model does
    /// not read locked text again: that was its last word on it, and it
    /// is shown at the next pause.
    settled: Option<(usize, Vec<Mark>)>,
    /// What the model changed, from the verifications behind `verified`
    /// and `frozen`, in order. One counts only while the display has its
    /// words as the verification wrote them, as for `marks`.
    changes: Vec<Mark>,
    /// The display: covers the whole reading.
    shown: Vec<Word>,
    selecting: bool,
    /// The user asked to see everything converted ([`Live::flush`]); lasts
    /// until the next key.
    flushed: bool,
    /// The newest revision a verification was applied for.
    applied: u64,
    /// The last incomplete verification of the current reading: its
    /// revision and how far it got.
    partial: Option<(u64, usize)>,
    /// Where the caret is in the reading; `None` at the end.
    caret: Option<usize>,
    /// Whether a key has been typed in this composition (`last_key` means
    /// something).
    keyed: bool,
    /// How many keys in a row came faster than [`Config::burst`].
    quick: u32,
    /// Where in the reading the current run of quick keys began.
    run_start: usize,
    /// While a burst lasts: where in the reading it began.
    burst_from: Option<usize>,
    /// A burst changed the reading and no verification was ordered for it.
    owed: bool,
}

/// The reading and the text are what the user types: sizes only.
impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Live")
            .field("reading_chars", &self.reading.len())
            .field("revision", &self.revision)
            .field("manual_chars", &end_of(&self.manual))
            .field("frozen_chars", &end_of(&self.frozen))
            .field("verified_chars", &end_of(&self.verified))
            .field("selecting", &self.selecting)
            .finish_non_exhaustive()
    }
}

impl Live {
    /// A policy for an empty composition. `verification` says whether a
    /// neural lane will answer [`Order`]s; see [`Live::set_verification`].
    pub fn new(config: Config, verification: bool) -> Live {
        Live {
            config,
            verification,
            reading: Vec::new(),
            converted: Vec::new(),
            pending: String::new(),
            alone: String::new(),
            taken: 0..0,
            revision: 0,
            last_key: Duration::ZERO,
            manual: Vec::new(),
            frozen: Vec::new(),
            verified: Vec::new(),
            tentative: None,
            shown: Vec::new(),
            selecting: false,
            flushed: false,
            applied: 0,
            read_to: 0,
            partial: None,
            caret: None,
            keyed: false,
            quick: 0,
            run_start: 0,
            burst_from: None,
            owed: false,
            marks: Vec::new(),
            waiting: None,
            settled: None,
            changes: Vec::new(),
        }
    }

    /// The configuration in use.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Replaces the configuration. Takes effect with the next event; what
    /// is already frozen stays frozen.
    pub fn set_config(&mut self, config: Config) {
        self.config = config;
    }

    /// Says whether a neural lane is there to answer. Without one, no
    /// [`Order`] is issued and nothing waits in kana for a verification:
    /// [`Tail::Kana`] and [`Tail::Confident`] show the draft as soon as the
    /// other rules allow. Switch it off when the model is missing or failed.
    pub fn set_verification(&mut self, available: bool) {
        self.verification = available;
    }

    /// Whether [`Live::set_verification`] is on.
    pub fn verification(&self) -> bool {
        self.verification
    }

    /// Starts a new composition: forgets the reading and everything decided
    /// about it.
    pub fn reset(&mut self) {
        let config = self.config.clone();
        *self = Live::new(config, self.verification);
    }

    /// Whether `word` is displayed converted: it is, and the caret is not
    /// inside it.
    fn displays(&self, word: &Word) -> bool {
        word.shown
            && !self
                .caret
                .is_some_and(|caret| word.start < caret && caret < word.end)
    }

    /// The display, word by word. Empty for an empty reading.
    pub fn pieces(&self) -> Vec<Piece> {
        let settled = self.manual.len() + self.frozen.len();
        let mut unsure = vec![false; self.shown.len()];
        for (words, _) in self.marked() {
            for flag in &mut unsure[words] {
                *flag = true;
            }
        }
        let mut changed = vec![false; self.shown.len()];
        for (words, _) in self.covered(&self.changes) {
            for flag in &mut changed[words] {
                *flag = true;
            }
        }
        self.shown
            .iter()
            .enumerate()
            .map(|(index, word)| {
                let reading: String = self.reading[word.start..word.end].iter().collect();
                let shown = self.displays(word);
                Piece {
                    unsure: unsure[index],
                    model_changed: changed[index],
                    start: word.start,
                    end: word.end,
                    text: if shown {
                        word.text.clone()
                    } else {
                        reading.clone()
                    },
                    reading,
                    state: match (shown, word.source) {
                        (false, _) => State::Kana,
                        (true, Source::Draft) => State::Draft,
                        (true, Source::Verified) => State::Verified,
                        (true, Source::Manual) => State::Manual,
                    },
                    settled: index < settled,
                }
            })
            .collect()
    }

    /// The marks that count now, each with the words of the display it
    /// covers: those whose words are displayed, converted, exactly as the
    /// verification wrote them, and not decided by hand.
    fn marked(&self) -> Vec<(std::ops::Range<usize>, &Mark)> {
        self.covered(&self.marks)
    }

    /// Those of `marks` whose words are displayed, converted, exactly as
    /// the verification wrote them, and not decided by hand, each with the
    /// words of the display it covers.
    fn covered<'m>(&self, marks: &'m [Mark]) -> Vec<(std::ops::Range<usize>, &'m Mark)> {
        let mut out = Vec::new();
        for mark in marks {
            let Some(first) = self.shown.iter().position(|word| word.start == mark.start) else {
                continue;
            };
            let mut text = String::new();
            let mut last = first;
            while let Some(word) = self.shown.get(last) {
                if word.source != Source::Verified || !self.displays(word) || word.end > mark.end {
                    break;
                }
                text.push_str(&word.text);
                last += 1;
                if word.end == mark.end {
                    break;
                }
            }
            if last > first && self.shown[last - 1].end == mark.end && text == mark.text {
                out.push((first..last, mark));
            }
        }
        out
    }

    /// The stretches of the display that the model was unsure of and that
    /// are still shown as it read them, in order. The frontend marks them;
    /// the candidates of a phrase that contains one put its alternative
    /// first.
    pub fn unsure(&self) -> Vec<Unsure> {
        let mut out = Vec::new();
        for (words, mark) in self.marked() {
            let before: usize = self.shown[..words.start]
                .iter()
                .map(|word| word.text.len())
                .sum();
            out.push(Unsure {
                start: mark.start,
                end: mark.end,
                bytes: before..before + mark.text.len(),
                alternative: mark.alternative.clone(),
            });
        }
        out
    }

    /// What a frontend is given to show. That is [`Live::pieces`] and the
    /// pending keys, but for one thing: pending keys that count as the kana
    /// they are alone are shown as typed (`しゃしn`) for as long as the word they
    /// are in is shown in kana, because the user is still typing it as far as
    /// they can see. Where that word is shown converted, they are part of it
    /// and nothing is pending.
    pub fn screen(&self) -> Screen {
        let mut screen = Screen {
            reading: self.reading(),
            pieces: self.pieces(),
            caret: self.caret_at(),
            pending: self.pending().to_string(),
        };
        let taken = &self.taken;
        let as_typed = self.has_taken_up()
            && screen
                .pieces
                .iter()
                .filter(|piece| piece.start < taken.end && taken.start < piece.end)
                .all(|piece| piece.state == State::Kana);
        if !as_typed {
            return screen;
        }
        let without = |text: &str, start: usize| -> String {
            text.chars()
                .zip(start..)
                .filter(|(_, at)| !taken.contains(at))
                .map(|(c, _)| c)
                .collect()
        };
        let before = |at: usize| at - (at.clamp(taken.start, taken.end) - taken.start);
        for piece in &mut screen.pieces {
            if piece.start < taken.end && taken.start < piece.end {
                piece.reading = without(&piece.reading, piece.start);
                piece.text.clone_from(&piece.reading);
            }
            for at in [&mut piece.start, &mut piece.end] {
                *at = before(*at);
            }
        }
        screen.pieces.retain(|piece| piece.start < piece.end);
        screen.reading = without(&screen.reading, 0);
        screen.caret = before(screen.caret);
        screen.pending.clone_from(&self.pending);
        screen
    }

    /// The displayed text of the reading, without the pending keys, unless
    /// they count as a kana ([`Live::has_taken_up`]).
    pub fn text(&self) -> String {
        let mut text = String::new();
        for word in &self.shown {
            if self.displays(word) {
                text.push_str(&word.text);
            } else {
                text.extend(&self.reading[word.start..word.end]);
            }
        }
        text
    }

    /// Typed keys that are not kana yet; displayed after [`Live::text`].
    /// Empty while they count as a kana of the reading.
    pub fn pending(&self) -> &str {
        if self.has_taken_up() {
            ""
        } else {
            &self.pending
        }
    }

    /// Whether the pending keys count as the kana they are alone: the reading
    /// has it, and the next key may still take it back.
    pub fn has_taken_up(&self) -> bool {
        !self.taken.is_empty()
    }

    /// The revision of the latest change of the reading: the one given with
    /// it, or the next one after that where the policy itself changed the
    /// reading, taking a pending key up.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The text nothing automatic may change: decided by hand or frozen.
    pub fn locked_text(&self) -> String {
        let mut text = text_of(&self.manual);
        text.push_str(&text_of(&self.frozen));
        text
    }

    /// Whether the candidate list is open ([`Live::set_selecting`]).
    pub fn is_selecting(&self) -> bool {
        self.selecting
    }

    /// The reading as the policy last saw it, with the pending keys once it
    /// has taken them up.
    pub fn reading(&self) -> String {
        self.reading.iter().collect()
    }

    /// The text decided by hand ([`Live::decide`]), phrase by phrase, from
    /// the start of the reading.
    pub fn decided(&self) -> Vec<Decided<'_>> {
        self.manual
            .iter()
            .map(|word| Decided {
                chars: word.end - word.start,
                text: &word.text,
            })
            .collect()
    }

    /// Whether keys are coming in a burst ([`Config::burst`]).
    pub fn is_bursting(&self) -> bool {
        self.burst_from.is_some()
    }

    /// Where the caret is, in characters of the reading; `None` at the end.
    pub fn caret(&self) -> Option<usize> {
        self.caret
    }

    /// Tells the policy where the caret is (characters of the reading;
    /// `None` or the length of the reading: at the end). It takes effect
    /// with the next event: call it before [`Live::typed`] when the key
    /// that changed the reading also moved the caret, which typing in the
    /// middle does. [`Live::moved`] is for the caret moving on its own.
    pub fn set_caret(&mut self, caret: Option<usize>) {
        self.caret = caret;
    }

    /// The caret moved without the reading changing (arrow keys, Home,
    /// End). The words held back move with it, and a converted word the
    /// caret is now inside is displayed in kana. Pending keys that were taken
    /// up are settled ([`Live::has_taken_up`]).
    pub fn moved(&mut self, now: Duration, session: &mut Session, caret: Option<usize>) -> Step {
        let before = self.snapshot();
        self.settle();
        self.caret = caret;
        if !self.selecting {
            self.compose(now, session);
        }
        self.step(now, before, None)
    }

    /// The caret as a position in the reading.
    fn caret_at(&self) -> usize {
        self.caret
            .map_or(self.reading.len(), |caret| caret.min(self.reading.len()))
    }

    fn quiet(&self) -> Duration {
        self.config.burst.unwrap_or_default() * 3
    }

    /// A key was typed. `session` holds the reading as it is now (kana
    /// only), `pending` the keys that are not kana yet, and `revision` is
    /// the caller's number for this state of the reading: it comes back in
    /// the [`Order`] and identifies the [`Verification`] that answers it.
    /// For a reading that changed it must be higher than
    /// [`Live::revision`].
    ///
    /// Call it for every key, also when only `pending` changed: the policy
    /// needs to know that the user is still typing.
    pub fn typed(
        &mut self,
        now: Duration,
        session: &mut Session,
        revision: u64,
        pending: Pending<'_>,
    ) -> Step {
        let before = self.snapshot();
        let reading: Vec<char> = session.reading().chars().collect();
        let changed_reading = reading != self.reading;
        let quick = self.keyed
            && self
                .config
                .burst
                .is_some_and(|burst| now.saturating_sub(self.last_key) < burst);
        self.keyed = true;
        self.last_key = now;
        self.flushed = false;
        self.pending.clear();
        self.pending.push_str(pending.keys);
        self.alone.clear();
        self.alone.push_str(pending.alone);
        self.taken = 0..0;
        let common = if changed_reading {
            self.change_reading(reading, revision)
        } else {
            self.reading.len()
        };
        // Keys faster than anybody types: a burst from the third on.
        if quick {
            self.quick += 1;
            self.run_start = self.run_start.min(common);
        } else {
            self.quick = 0;
            self.run_start = common;
            self.burst_from = None;
        }
        if self.quick >= 2 {
            self.burst_from = Some(self.run_start);
        }
        self.compose(now, session);
        let verify = if self.burst_from.is_some() {
            self.owed |= changed_reading;
            None
        } else {
            let owed = std::mem::take(&mut self.owed);
            ((changed_reading || owed) && self.wants_verification()).then(|| self.order())
        };
        self.step(now, before, verify)
    }

    /// The reading is another now. Returns up to where it is the one it was.
    fn change_reading(&mut self, reading: Vec<char>, revision: u64) -> usize {
        let common = self
            .reading
            .iter()
            .zip(&reading)
            .take_while(|(a, b)| a == b)
            .count();
        // Text after the change (typing in the middle) keeps looking
        // converted, except a word the change cut into.
        let room = self.reading.len().min(reading.len()) - common;
        let same_end = self.reading[common..]
            .iter()
            .rev()
            .zip(reading[common..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count()
            .min(room);
        let change_end = self.reading.len() - same_end;
        for word in &self.shown {
            if word.start < change_end && word.end > common {
                for flag in &mut self.converted[word.start..word.end] {
                    *flag = false;
                }
            }
        }
        let kept_after = self.converted[change_end..].to_vec();
        self.cut(common);
        self.converted.resize(reading.len() - same_end, false);
        self.converted.extend(kept_after);
        self.reading = reading;
        self.revision = revision;
        self.partial = None;
        common
    }

    /// Makes the pending keys part of the reading as the kana they are
    /// alone, if they are one: the user rests, or wants the conversion.
    /// Returns whether that changed the reading.
    fn take_up(&mut self, session: &mut Session) -> bool {
        if self.alone.is_empty() || self.has_taken_up() {
            return false;
        }
        let at = self.caret_at();
        let mut reading = self.reading.clone();
        reading.splice(at..at, self.alone.chars());
        session.set_reading(&reading.iter().collect::<String>());
        self.taken = at..at + reading.len() - self.reading.len();
        self.caret = self.caret.map(|_| self.taken.end);
        self.change_reading(reading, self.revision + 1);
        true
    }

    /// The pending keys that were taken up are that kana for good: the user
    /// took the text in hand, and the next key starts a kana of its own.
    fn settle(&mut self) {
        if self.has_taken_up() {
            self.taken = 0..0;
            self.pending.clear();
            self.alone.clear();
        }
    }

    /// The verification due when the user rests or asks for the conversion:
    /// one for the pending keys just `taken` up, or the one a burst that is
    /// over still owes.
    fn due(&mut self, now: Duration, taken: bool, force: bool) -> Option<Order> {
        self.owed |= taken && self.burst_from.is_some();
        let owed = self.end_burst(now, force);
        let asks = taken && self.burst_from.is_none() && self.wants_verification();
        owed.or_else(|| asks.then(|| self.order()))
    }

    /// Ends a burst that has had its quiet time; the verification it owes,
    /// if any.
    fn end_burst(&mut self, now: Duration, force: bool) -> Option<Order> {
        self.burst_from?;
        if !force && now.saturating_sub(self.last_key) < self.quiet() {
            return None;
        }
        self.burst_from = None;
        self.quick = 0;
        (std::mem::take(&mut self.owed) && self.wants_verification()).then(|| self.order())
    }

    /// A verification arrived. It may answer an older reading than the
    /// current one ([`Config::stale`] says what happens then). `session`
    /// holds the current reading; if the result admitted words the
    /// dictionary lacks, add them to the session first.
    pub fn verified(
        &mut self,
        now: Duration,
        session: &mut Session,
        result: &Verification<'_>,
    ) -> Step {
        let before = self.snapshot();
        // While the user is choosing, nothing moves; and a result older than
        // one already applied knows less than what is shown.
        if self.selecting || !self.verification || result.revision < self.applied {
            return self.step(now, before, None);
        }
        let current = result.revision == self.revision;
        if !current && self.config.stale == Stale::Drop {
            return self.step(now, before, None);
        }
        // Time has passed since the display was composed: text that has
        // stood long enough is frozen before the result can touch it.
        self.freeze(now);

        let reading: Vec<char> = result.reading.chars().collect();
        let common = reading
            .iter()
            .zip(&self.reading)
            .take_while(|(a, b)| a == b)
            .count();
        let unchanged = common == reading.len() && common == self.reading.len();
        let mut words = Vec::new();
        let mut last = None;
        let (mut at, mut bytes) = (0, 0);
        for segment in result.words {
            let end = at + segment.reading.chars().count();
            bytes += segment.surface.len();
            // The model has not read past `confirmed`, and the reading has
            // changed from `common` on.
            if bytes > result.confirmed || end > common {
                break;
            }
            let word = Word {
                start: at,
                end,
                text: segment.surface.clone(),
                source: Source::Verified,
                shown: true,
                since: now,
                born: 0,
                ready: None,
            };
            // The word that touches the point of change may be another
            // word by now.
            if !unchanged && end == common {
                last = Some(word);
                break;
            }
            words.push(word);
            at = end;
        }
        let lock_end = self.lock_end();
        if let Some(words) = after(words, lock_end, &self.locked_text()) {
            let old = text_of(&self.verified);
            let new = text_of(&words);
            // An older reading's result covers less; if it says the same as
            // far as it goes, what is there already knows more.
            if !(end_of(&words) < end_of(&self.verified) && old.starts_with(&new)) {
                self.tentative = last.filter(|word| {
                    self.config.keep_last_word && word.start == end_of(&words).max(lock_end)
                });
                self.verified = words;
                // What the model changed is shown with the words it wrote,
                // at once: the text changes now, and so does its mark.
                self.changes.retain(|mark| mark.end <= lock_end);
                self.changes
                    .extend(changes_of(result, common).filter(|mark| mark.start >= lock_end));
                // The doubts go with the words: those of a complete result
                // for the reading as it is, for what it decides, and the
                // earlier ones for what is locked. They wait for a pause.
                if current && unchanged && result.complete {
                    let marks = marks_of(result, common)
                        .filter(|mark| mark.start >= lock_end)
                        .collect();
                    self.waiting = Some(Waiting {
                        lock_end,
                        marks,
                        current: true,
                    });
                }
            }
            self.applied = result.revision;
            self.read_to = common;
            self.compose(now, session);
            self.show_marks(now);
        }

        let mut verify = None;
        if current && !result.complete {
            // Out of time: ask again, as long as each request gets further.
            let progress = (result.revision, result.confirmed);
            if self
                .partial
                .is_none_or(|last| last.0 != progress.0 || last.1 < progress.1)
                && self.wants_verification()
            {
                verify = Some(self.order());
            }
            self.partial = Some(progress);
        }
        self.step(now, before, verify)
    }

    /// Time passed. Call it when [`Step::wake`] comes due; calling it more
    /// often is harmless.
    ///
    /// The end of a burst is noticed here: the [`Step`] may then order the
    /// verification the burst did not.
    pub fn tick(&mut self, now: Duration, session: &mut Session) -> Step {
        let before = self.snapshot();
        let mut verify = None;
        if !self.selecting {
            let taken = !self.typing(now) && self.take_up(session);
            verify = self.due(now, taken, false);
            self.compose(now, session);
            self.show_marks(now);
        }
        self.step(now, before, verify)
    }

    /// Puts the marks that wait in place, unless the user is typing.
    fn show_marks(&mut self, now: Duration) {
        if self.typing(now) {
            return;
        }
        if let Some(waiting) = self.waiting.take_if(|waiting| waiting.current) {
            self.marks.retain(|mark| mark.end <= waiting.lock_end);
            self.marks.extend(waiting.marks);
        }
        if let Some((from, marks)) = self.settled.take() {
            let to = self.lock_end();
            self.marks
                .retain(|mark| mark.end <= from || mark.start >= to);
            self.marks.extend(marks);
        }
        self.marks.sort_by_key(|mark| mark.start);
    }

    /// Where the text decided by hand or frozen ends.
    fn lock_end(&self) -> usize {
        end_of(&self.frozen).max(end_of(&self.manual))
    }

    /// The user decided how the start of the composition is written:
    /// `phrases` cover the reading from its first character, in order, as
    /// the user left them (typically the phrases up to and including the
    /// last one they changed). From here on nothing automatic changes that
    /// text: not a draft, not a verification that was already on its way,
    /// not a timer. Only another call, or the user deleting into it, does.
    ///
    /// Phrases that would run past the end of the reading are ignored.
    /// Pending keys that were taken up are settled ([`Live::has_taken_up`]).
    pub fn decide(
        &mut self,
        now: Duration,
        session: &mut Session,
        phrases: &[Decided<'_>],
    ) -> Step {
        let before = self.snapshot();
        self.settle();
        let mut manual: Vec<Word> = Vec::new();
        let mut at = 0;
        for phrase in phrases {
            if phrase.chars == 0 || at + phrase.chars > self.reading.len() {
                break;
            }
            manual.push(Word {
                start: at,
                end: at + phrase.chars,
                text: phrase.text.to_string(),
                source: Source::Manual,
                shown: true,
                since: now,
                born: 0,
                ready: None,
            });
            at += phrase.chars;
        }
        // What was kept before stays kept where it continues the new
        // decision exactly; an earlier decision is never dropped for being
        // left out of this call.
        let continues = |words: &[Word], at: usize| -> Vec<Word> {
            let rest: Vec<Word> = words.iter().filter(|w| w.start >= at).cloned().collect();
            match rest.first() {
                Some(first) if first.start == at => rest,
                _ => Vec::new(),
            }
        };
        manual.extend(continues(&self.manual, at));
        let frozen = continues(&self.frozen, end_of(&manual));
        let lock_end = end_of(&manual).max(end_of(&frozen));
        let verified = continues(&self.verified, lock_end);
        self.manual = manual;
        self.frozen = frozen;
        self.verified = verified;
        self.tentative = None;
        let decided = end_of(&self.manual);
        self.marks.retain(|mark| mark.start >= decided);
        self.changes.retain(|mark| mark.start >= decided);
        if let Some(waiting) = &mut self.waiting {
            waiting.marks.retain(|mark| mark.start >= decided);
        }
        if let Some((_, marks)) = &mut self.settled {
            marks.retain(|mark| mark.start >= decided);
        }
        for flag in &mut self.converted[..end_of(&self.manual)] {
            *flag = true;
        }
        self.shown.clear();
        self.partial = None;
        self.compose(now, session);
        let verify = self.wants_verification().then(|| self.order());
        self.step(now, before, verify)
    }

    /// The user wants the conversion now (Enter, or whatever key the
    /// frontend gives this meaning): everything that was being held back or
    /// was waiting for the model is shown converted at once, as it would be
    /// after a pause with no model to wait for, pending keys that are a kana
    /// alone included. It stays that way until the next key. A reading
    /// shorter than [`Config::min_chars`] still stays kana.
    ///
    /// [`Step::changed`] tells the frontend whether the user has now been
    /// shown something new. Whether Enter then commits at once, or only on
    /// a second press when something changed, is the frontend's decision
    /// (`docs/live-conversion.md` discusses it); [`Live::planned_text`]
    /// gives the same text without changing the display.
    pub fn flush(&mut self, now: Duration, session: &mut Session) -> Step {
        let before = self.snapshot();
        let mut verify = None;
        if !self.selecting {
            let taken = self.take_up(session);
            verify = self.due(now, taken, true);
            self.flushed = true;
            self.compose(now, session);
            self.show_marks(now);
        }
        self.step(now, before, verify)
    }

    /// The text [`Live::flush`] would display: every word converted as the
    /// policy currently plans it, including the words still shown in kana.
    /// (Pending keys that are a kana alone are not in it before the policy
    /// has taken them up, which [`Live::flush`] does.)
    pub fn planned_text(&self) -> String {
        self.planned_words()
            .into_iter()
            .map(|(_, text)| text)
            .collect()
    }

    /// The words of [`Live::planned_text`], in order: how many characters
    /// of the reading each covers, and its text.
    pub fn planned_words(&self) -> Vec<(usize, String)> {
        let too_short = self.reading.len() < self.config.min_chars;
        self.shown
            .iter()
            .map(|word| {
                let text = if too_short && !self.displays(word) {
                    self.reading[word.start..word.end].iter().collect()
                } else {
                    word.text.clone()
                };
                (word.end - word.start, text)
            })
            .collect()
    }

    /// The user opened (`true`) or closed (`false`) the candidate list.
    /// While it is open the display belongs to the user: verifications that
    /// arrive are discarded, timers do nothing and no verification is
    /// ordered. On closing, the tail is composed again and, if part of it is
    /// unverified, a verification is ordered. Pending keys that were taken up
    /// ([`Live::has_taken_up`]) are settled on opening: the user is choosing
    /// how that kana is written, too.
    pub fn set_selecting(&mut self, now: Duration, session: &mut Session, on: bool) -> Step {
        let before = self.snapshot();
        if on {
            self.settle();
        }
        let was = std::mem::replace(&mut self.selecting, on);
        let mut verify = None;
        if was && !on {
            self.compose(now, session);
            if self.wants_verification() && end_of(&self.verified) < self.reading.len() {
                verify = Some(self.order());
            }
        }
        self.step(now, before, verify)
    }

    /// What the user sees.
    fn snapshot(&self) -> (Vec<Piece>, String) {
        let screen = self.screen();
        (screen.pieces, screen.pending)
    }

    fn step(&self, now: Duration, before: (Vec<Piece>, String), verify: Option<Order>) -> Step {
        Step {
            changed: before != self.snapshot(),
            verify,
            wake: self.wake(now),
        }
    }

    fn wants_verification(&self) -> bool {
        self.verification
            && !self.selecting
            && end_of(&self.manual).max(end_of(&self.frozen)) < self.reading.len()
    }

    fn order(&self) -> Order {
        Order {
            revision: self.revision,
            locked: self.locked_text(),
            interrupt: self.config.interrupt,
            budget: self.config.budget,
        }
    }

    fn typing(&self, now: Duration) -> bool {
        !self.flushed && now.saturating_sub(self.last_key) < self.pause()
    }

    /// How long without a key is a pause: longer while a pending key waits
    /// that the next one may make another kana ([`ALONE_PAUSE`]).
    fn pause(&self) -> Duration {
        if self.alone.is_empty() || self.has_taken_up() {
            self.config.pause
        } else {
            self.config.pause.mul_f64(ALONE_PAUSE)
        }
    }

    /// The next time the display would change with no event.
    fn wake(&self, now: Duration) -> Option<Duration> {
        if self.selecting {
            return None;
        }
        let mut next: Option<Duration> = None;
        let mut consider = |at: Duration| {
            if at > now {
                next = Some(next.map_or(at, |n| n.min(at)));
            }
        };
        if self.burst_from.is_some() {
            consider(self.last_key + self.quiet());
        }
        if !self.alone.is_empty() && !self.has_taken_up() {
            // To take the pending keys up.
            consider(self.last_key + self.pause());
        }
        if self.waiting.as_ref().is_some_and(|waiting| waiting.current) || self.settled.is_some() {
            consider(self.last_key + self.pause());
        }
        if self.reading.len() < self.config.min_chars {
            return next;
        }
        for word in self.shown.iter().filter(|word| !word.shown) {
            if self.config.settle > 0 || self.config.hold > 0 {
                consider(self.last_key + self.pause());
            }
            if self.verification
                && let (Some(patience), Some(ready)) = (self.config.patience, word.ready)
            {
                consider(ready + patience);
            }
        }
        next
    }

    /// The reading is about to change from character `common` on: drops
    /// what was decided about the part that goes away.
    fn cut(&mut self, common: usize) {
        self.read_to = self.read_to.min(common);
        let manual = self.manual.len();
        self.manual.retain(|word| word.end <= common);
        let frozen = self.frozen.len();
        if self.manual.len() < manual {
            self.frozen.clear();
        } else {
            self.frozen.retain(|word| word.end <= common);
        }
        if self
            .tentative
            .as_ref()
            .is_some_and(|word| word.end > common)
        {
            self.tentative = None;
        }
        if self.manual.len() < manual || self.frozen.len() < frozen || !self.config.keep_verified {
            self.verified.clear();
            self.tentative = None;
        } else {
            // The word touching the point of change may still re-form. It
            // is set aside: if the draft goes on to end a word where it
            // ended, it is that word.
            let grew = common == self.reading.len();
            self.verified.retain(|word| word.end <= common);
            if self.verified.last().is_some_and(|word| word.end == common) {
                let last = self.verified.pop();
                self.tentative = last.filter(|_| grew && self.config.keep_last_word);
            }
        }
        // A word that is cut in two is no longer displayed as anything.
        if let Some(word) = self
            .shown
            .iter()
            .find(|word| word.start < common && word.end > common)
        {
            for flag in &mut self.converted[word.start..common] {
                *flag = false;
            }
        }
        self.shown.retain(|word| word.end <= common);
        self.converted.truncate(common);
        self.marks.retain(|mark| mark.end <= common);
        self.changes.retain(|mark| mark.end <= common);
        // What the model said was about the reading before the change: only
        // its marks over text that freezes before the next pause still
        // count.
        if let Some(waiting) = &mut self.waiting {
            waiting.marks.retain(|mark| mark.end <= common);
            waiting.current = false;
        }
        if let Some((from, marks)) = &mut self.settled {
            marks.retain(|mark| mark.end <= common);
            if *from >= common {
                self.settled = None;
            }
        }
    }

    /// Gives up the verified words that stand in the way of a longer word.
    ///
    /// The model chose them for the reading it was given. If the
    /// dictionary's own conversion of the reading as it is now has a word
    /// that begins in that part and ends in what was typed since, the model
    /// did not have that word to choose, and its answer says nothing against
    /// it: `にほ` can only be `に` and `ほ`, and a `に` kept from there would
    /// make `日本語` impossible. Everything before that word stays, and so
    /// does whatever the model preferred over the dictionary's words within
    /// what it read.
    ///
    /// Kana on screen has nothing to lose by it. Text that is shown
    /// converted would change under the user's eyes, and the dictionary's
    /// word is often the wrong one of two that sound alike: it gives way
    /// only if the reading cannot well go on after it ([`OUTGROWN`]), as
    /// `そうちゃく` cannot after `装置`.
    fn give_up_outgrown(&mut self, session: &mut Session) {
        if self.verified.is_empty() || self.read_to >= self.reading.len() {
            return;
        }
        let mut text = self.locked_text();
        let free = session.candidates_with_prefix(&text, 1);
        let Some(free) = free.first() else {
            return;
        };
        let Some(from) = word_across(free, self.read_to) else {
            return;
        };
        let on_screen = self
            .verified
            .iter()
            .any(|word| word.end > from && self.converted[word.start..word.end].contains(&true));
        if on_screen {
            text.push_str(&text_of(&self.verified));
            let kept = session.candidates_with_prefix(&text, 1);
            if kept
                .first()
                .is_none_or(|kept| kept.cost.saturating_sub(free.cost) < OUTGROWN)
            {
                return;
            }
        }
        self.verified.retain(|word| word.end <= from);
    }

    /// Freezes the words after the frozen prefix that the rules say are
    /// done. Relies on `shown` being composed from the current layers.
    fn freeze(&mut self, now: Duration) {
        let before = self.lock_end();
        self.freeze_words(now);
        let after = self.lock_end();
        if after > before
            && let Some(waiting) = &mut self.waiting
        {
            let (froze, rest) = std::mem::take(&mut waiting.marks)
                .into_iter()
                .partition(|mark: &Mark| mark.start >= before && mark.end <= after);
            waiting.marks = rest;
            let (from, marks) = self.settled.get_or_insert((before, Vec::new()));
            *from = (*from).min(before);
            marks.extend(froze);
        }
    }

    fn freeze_words(&mut self, now: Duration) {
        let n = self.reading.len();
        let mut index = self.manual.len() + self.frozen.len();
        while let Some(word) = self.shown.get(index) {
            let verified = word.source == Source::Verified;
            if !word.shown || !(verified || self.config.freeze_unverified) {
                break;
            }
            let far = self.config.freeze_window.is_some_and(|m| word.end + m <= n);
            let old = self
                .config
                .freeze_after
                .is_some_and(|t| now.saturating_sub(word.since) >= t);
            let read = self.config.freeze_verified && verified && word.end < n;
            if !(far || old || read) {
                break;
            }
            if self
                .verified
                .first()
                .is_some_and(|first| first.start == word.start)
            {
                self.verified.remove(0);
            } else {
                // A frozen draft cuts the verified words loose from the
                // prefix they continued; they are found again by the next
                // verification, which is told what is locked.
                self.verified.clear();
            }
            self.frozen.push(word.clone());
            index += 1;
        }
    }

    /// Works out the display for the current reading and layers.
    fn compose(&mut self, now: Duration, session: &mut Session) {
        let n = self.reading.len();
        if n == 0 {
            self.shown.clear();
            return;
        }
        let typing = self.typing(now);
        let too_short = n < self.config.min_chars;

        self.give_up_outgrown(session);

        // What is kept, strongest first.
        let mut plan: Vec<Word> = Vec::new();
        plan.extend(self.manual.iter().cloned());
        plan.extend(self.frozen.iter().cloned());
        if end_of(&self.verified) > end_of(&plan)
            && self
                .verified
                .first()
                .is_some_and(|w| w.start == end_of(&plan))
        {
            plan.extend(self.verified.iter().cloned());
        }
        let mut kept = plan.len();

        // The rest: the dictionary lane's best under what is kept.
        let prefix_end = end_of(&plan);
        let mut sure: Vec<bool> = Vec::new();
        if prefix_end < n {
            let prefix = text_of(&plan);
            let wanted = match self.config.tail {
                Tail::Confident { .. } => CONFIDENCE_CANDIDATES,
                _ => 1,
            };
            let mut candidates = session.candidates_with_prefix(&prefix, wanted);
            let mut tail = candidates
                .first()
                .and_then(|best| tail_of(best, prefix_end, prefix.len()))
                .filter(|tail| tail.last().is_some_and(|last| last.1 == n));
            // The word the last verification ended with: if the draft still
            // ends a word there and starts another, it is written as the
            // model read it, and the rest follows from that.
            let agreed = self.tentative.as_ref().filter(|word| {
                word.start == prefix_end
                    && word.end < n
                    && tail.as_ref().is_some_and(|tail| {
                        tail.first()
                            .is_some_and(|first| (first.0, first.1) == (word.start, word.end))
                    })
            });
            if let Some(word) = agreed.cloned() {
                let mut longer = prefix.clone();
                longer.push_str(&word.text);
                let again = session.candidates_with_prefix(&longer, wanted);
                let rest = again
                    .first()
                    .and_then(|best| tail_of(best, word.end, longer.len()))
                    .filter(|rest| {
                        rest.first().is_some_and(|first| first.0 == word.end)
                            && rest.last().is_some_and(|last| last.1 == n)
                    });
                if let Some(rest) = rest {
                    if kept == self.manual.len() + self.frozen.len() {
                        // Nothing verified led up to it.
                        self.verified.clear();
                    }
                    self.verified.push(word.clone());
                    self.tentative = None;
                    plan.push(word);
                    kept += 1;
                    candidates = again;
                    tail = Some(rest);
                }
            }
            match tail {
                Some(tail) => {
                    if let Tail::Confident { margin } = self.config.tail {
                        sure = tail
                            .iter()
                            .map(|word| is_sure(&candidates, word, margin))
                            .collect();
                    }
                    for (start, end, text) in tail {
                        plan.push(Word {
                            start,
                            end,
                            text,
                            source: Source::Draft,
                            shown: false,
                            since: now,
                            born: n,
                            ready: None,
                        });
                    }
                }
                None => {
                    // The kept text is not something the lattice can write
                    // (a word typed by hand, an admitted word that is gone):
                    // convert the rest on its own.
                    let rest: String = self.reading[prefix_end..].iter().collect();
                    let dict = session.dictionary().clone();
                    let mut at = prefix_end;
                    let segments = convert(&dict, &Request::new(&rest))
                        .into_iter()
                        .next()
                        .map_or_else(Vec::new, |best| best.segments);
                    for segment in segments {
                        let end = at + segment.reading.chars().count();
                        plan.push(Word {
                            start: at,
                            end,
                            text: segment.surface,
                            source: Source::Draft,
                            shown: false,
                            since: now,
                            born: n,
                            ready: None,
                        });
                        at = end;
                    }
                    if at != n {
                        // Not even that: show the rest as typed.
                        plan.truncate(kept);
                        plan.push(Word {
                            start: prefix_end,
                            end: n,
                            text: rest,
                            source: Source::Draft,
                            shown: false,
                            since: now,
                            born: n,
                            ready: None,
                        });
                    }
                }
            }
        }

        // A word whose boundaries were there before has been a word since
        // then, whatever it is written as and whoever says so.
        for word in &mut plan {
            word.born = self
                .shown
                .iter()
                .find(|old| old.start == word.start && old.end == word.end)
                .map_or(n, |old| old.born);
        }

        // Which words are displayed converted. The word at the caret is the
        // one being typed: it ends there or the caret is inside it.
        let caret = self.caret_at();
        let at_caret = plan
            .iter()
            .position(|word| word.start < caret && caret <= word.end);
        let burst_from = self.burst_from;
        for (index, word) in plan.iter_mut().enumerate() {
            let inherited = self.converted[word.start..word.end].iter().any(|c| *c);
            // Among the words at the cursor that are held back, or typed in
            // a burst, or too new to be trusted to stay a word.
            let last = at_caret.is_some_and(|at| index <= at && at - index < self.config.hold)
                || burst_from.is_some_and(|from| word.end > from);
            let young = n.saturating_sub(word.born) < self.config.settle;
            word.shown = if index < self.manual.len() + self.frozen.len() {
                true
            } else if index < kept {
                inherited || !(too_short || (typing && (last || young)))
            } else {
                let held_back = typing && (last || young);
                let offered = match self.config.tail {
                    Tail::Draft => true,
                    Tail::Kana => false,
                    Tail::Confident { .. } => sure.get(index - kept).copied().unwrap_or(false),
                };
                // From here on only the wait for the model keeps it kana.
                word.ready = (!too_short && !held_back).then(|| {
                    self.shown
                        .iter()
                        .find(|old| old.start == word.start && old.end == word.end)
                        .and_then(|old| old.ready)
                        .unwrap_or(now)
                });
                let waited = !self.verification
                    || self.flushed
                    || self.config.patience.is_some_and(|patience| {
                        word.ready
                            .is_some_and(|ready| now.saturating_sub(ready) >= patience)
                    });
                inherited || (word.ready.is_some() && (offered || waited))
            };
        }

        // A word displayed as before has been there since before.
        for word in &mut plan {
            if let Some(old) = self.shown.iter().find(|old| {
                old.start == word.start
                    && old.end == word.end
                    && old.shown == word.shown
                    && old.text == word.text
            }) {
                word.since = old.since;
            } else {
                word.since = now;
            }
        }
        // Only what looks converted counts: a word written as its own kana
        // (a particle, a fragment of a word still being typed) leaves
        // whatever comes next free to stay kana. Once a character has looked
        // converted it counts for as long as its reading stands, also when
        // the draft now writes it in kana.
        for word in &plan {
            let differs = word.shown
                && !word
                    .text
                    .chars()
                    .eq(self.reading[word.start..word.end].iter().copied());
            for flag in &mut self.converted[word.start..word.end] {
                *flag |= differs;
            }
        }
        self.shown = plan;
        self.freeze(now);
    }
}

/// Where the word of `path` begins that starts before reading position `at`
/// and ends after it. `None` if a word ends there.
fn word_across(path: &Candidate, at: usize) -> Option<usize> {
    let mut start = 0;
    for segment in &path.segments {
        let end = start + segment.reading.chars().count();
        if end > at {
            return (start < at).then_some(start);
        }
        start = end;
    }
    None
}

/// The doubts of a verification as marks over the reading: those the model
/// read (`confirmed`) and that lie before the point where the reading has
/// changed since (`common`).
fn marks_of<'a>(result: &'a Verification<'_>, common: usize) -> impl Iterator<Item = Mark> + 'a {
    result.doubts.iter().filter_map(move |doubt| {
        let mut mark = mark_of(result, doubt.words.clone(), common)?;
        mark.alternative.clone_from(&doubt.alternative);
        Some(mark)
    })
}

/// The changes of a verification as marks over the reading, as
/// [`marks_of`] gives its doubts.
fn changes_of<'a>(result: &'a Verification<'_>, common: usize) -> impl Iterator<Item = Mark> + 'a {
    result
        .changes
        .iter()
        .filter_map(move |words| mark_of(result, words.clone(), common))
}

/// Words `range` of a verification as a mark over the reading, if the
/// model read them (`confirmed`) and they lie before `common`.
fn mark_of(
    result: &Verification<'_>,
    range: std::ops::Range<usize>,
    common: usize,
) -> Option<Mark> {
    let words = result.words.get(range.clone())?;
    if words.is_empty() {
        return None;
    }
    let chars = |words: &[Segment]| -> usize {
        words.iter().map(|word| word.reading.chars().count()).sum()
    };
    let start = chars(&result.words[..range.start]);
    let end = start + chars(words);
    let bytes: usize = result.words[..range.end]
        .iter()
        .map(|word| word.surface.len())
        .sum();
    if bytes > result.confirmed || end > common {
        return None;
    }
    Some(Mark {
        start,
        end,
        text: words.iter().map(|word| word.surface.as_str()).collect(),
        alternative: None,
    })
}

/// The words of a verification after reading position `lock_end`, given the
/// text that is locked up to there. `None` if the result cannot be laid
/// over the locked text.
fn after(words: Vec<Word>, lock_end: usize, locked: &str) -> Option<Vec<Word>> {
    if lock_end == 0 {
        return Some(words);
    }
    let mut text = String::new();
    for (index, word) in words.iter().enumerate() {
        if word.start == lock_end {
            return Some(words[index..].to_vec());
        }
        text.push_str(&word.text);
        if word.end > lock_end {
            // A word across the end of the locked text: usable if it only
            // continues that text.
            let rest = text.strip_prefix(locked).filter(|rest| !rest.is_empty())?;
            let mut out = vec![Word {
                start: lock_end,
                text: rest.to_string(),
                ..word.clone()
            }];
            out.extend(words[index + 1..].iter().cloned());
            return Some(out);
        }
    }
    // Nothing beyond what is locked.
    Some(Vec::new())
}

/// The words of `path` after reading position `from`, as (start, end, text),
/// given that the path's text up to there is its first `text_before` bytes.
/// A word that straddles `from` contributes its remainder. `None` if the
/// path does not line up with that.
fn tail_of(
    path: &Candidate,
    from: usize,
    text_before: usize,
) -> Option<Vec<(usize, usize, String)>> {
    let mut out = Vec::new();
    let (mut at, mut bytes) = (0, 0);
    for segment in &path.segments {
        let end = at + segment.reading.chars().count();
        let next = bytes + segment.surface.len();
        if end > from {
            if at >= from {
                if at == from && bytes != text_before {
                    return None;
                }
                out.push((at, end, segment.surface.clone()));
            } else {
                let cut = text_before.checked_sub(bytes)?;
                let rest = segment.surface.get(cut..).filter(|rest| !rest.is_empty())?;
                out.push((from, end, rest.to_string()));
            }
        }
        at = end;
        bytes = next;
    }
    Some(out)
}

/// Whether the dictionary lane is sure of `word` (start, end, text of the
/// best candidate): no other candidate within `margin` of the best writes
/// that stretch of the reading differently.
fn is_sure(candidates: &[Candidate], word: &(usize, usize, String), margin: i32) -> bool {
    let Some(best) = candidates.first() else {
        return false;
    };
    for other in &candidates[1..] {
        if other.cost.saturating_sub(best.cost) >= margin {
            break;
        }
        let (mut at, mut bytes) = (0, 0);
        let (mut from, mut to) = (None, None);
        for segment in &other.segments {
            if at == word.0 {
                from = Some(bytes);
            }
            at += segment.reading.chars().count();
            bytes += segment.surface.len();
            if at == word.1 {
                to = Some(bytes);
            }
        }
        let same = match (from, to) {
            (Some(from), Some(to)) if from <= to => other.text.get(from..to) == Some(&word.2),
            _ => false,
        };
        if !same {
            return false;
        }
    }
    true
}
