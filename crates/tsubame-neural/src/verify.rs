//! The verify → constrain → re-search loop.
//!
//! The dictionary lane's best candidate is a *draft*. The model reads it in
//! one forward pass ([`Scorer::score`]); at the first character where the
//! model would have written something else, the text up to that character
//! plus the model's character becomes a *prefix constraint*, and the lattice
//! is searched again for the best path that starts with it
//! ([`Session::candidates_with_prefix`]). The new draft is read again, and so
//! on until the model agrees or the request has used its allowance of
//! forward passes. This is the Zenzai scheme of the azooKey project; see
//! docs/architecture.md ("Two lanes") for the reference.
//!
//! Every result is a path through the lattice, so it is consistent with the
//! reading by construction: the model only chooses between ways the
//! dictionary can write what was typed. When the model wants a character
//! that no path offers, [`crate::admit`] decides whether its word may be
//! added to the lattice for this request.
//!
//! The loop runs on a [`Lattice`]. [`Verifier::verify`] uses a [`Session`]
//! of the verifier's own, which suits a caller that only has a reading (the
//! command line, the benchmarks). The engine host uses
//! [`Verifier::verify_on`] with the lattice of the composition itself, so
//! that the result is chosen among exactly the paths the keystroke path
//! has: with the user's dictionary and what the user taught. That data
//! stays where it is; the model is only ever asked about a draft.
//!
//! # What the user taught wins
//!
//! The dictionary lane learns from corrections (`docs/learning.md`). A model
//! that reads the learned draft and prefers the spelling the user corrected
//! away from would undo the lesson on screen, every time. Two rules, both
//! asked of the lattice through [`Lattice::taught`], prevent that:
//!
//! * an objection to a word of the draft that the user has registered, or
//!   chosen often enough (twice, by default), is acted on only above
//!   [`VerifyOptions::taught_margin`] (by default, never);
//! * a constraint whose word the user has corrected away from is not
//!   applied ([`VerifyOptions::refuse_corrected`]).
//!
//! A word kept that way is not carried to the next keystroke
//! ([`VerifyOptions::carry_stop`]): the user's word for a short reading
//! must not stop the dictionary from writing a longer word over it once
//! more is typed.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tsubame_core::dict::class;
use tsubame_core::live::Verification;
use tsubame_core::{Candidate, Dictionary, Entry, Rewriter, Session};

use crate::admit::{self, Admission};
use crate::scorer::{Disagreement, Score, ScoreError, ScoreRequest, Scorer, Usage};

/// How a [`Verifier`] spends its effort.
#[derive(Debug, Clone, PartialEq)]
pub struct VerifyOptions {
    /// Forward passes over a draft allowed per request. When the allowance
    /// runs out the best draft so far is returned, and the next request for a
    /// longer reading starts from what was confirmed.
    pub inference_limit: usize,
    /// No further forward pass is started once the request has run this
    /// long, or when the scorer expects the pass to end after it
    /// ([`Scorer::expected_pass`]); the first one always runs. Forward
    /// passes cost time in proportion to the length of the text, so a long
    /// reading converted at once can take far longer than a keystroke's
    /// worth of work; this bounds it. `None` leaves only `inference_limit`,
    /// which makes results independent of the machine's speed (the
    /// benchmarks rely on that).
    pub time_budget: Option<Duration>,
    /// A disagreement is acted on only if the model prefers its own
    /// character by at least this much (difference of natural-log
    /// probabilities; 1 means "about 2.7 times as likely").
    ///
    /// 0 acts on every disagreement. Most near-ties are two spellings of
    /// the same word (`時`/`とき`), where changing the draft gains nothing on
    /// average and disturbs the display. On the KNB dev set values from 0 to
    /// 2 give the same accuracy within noise, while the number of right
    /// drafts that become wrong falls with each step; 1 is the default for
    /// that reason. See docs/architecture.md ("Near-ties are left alone").
    pub min_margin: f32,
    /// Start from the confirmed part of the previous result when the new
    /// reading continues the previous one, up to where the dictionary now
    /// has a word that ends in what was typed since and that the confirmed
    /// words would keep out.
    pub carry: bool,
    /// What is carried ends before the first word that the model objected
    /// to by at least this much and that stayed as it was: a word the user
    /// taught (see `taught_margin`), or one the lattice could not change
    /// the way the model wanted. Such a word may fit only the reading so
    /// far; once more is typed, the dictionary may write that stretch as
    /// one longer word (`りぽじ` read as `リポ時` before `とり` comes). Carried,
    /// the word would stay however the reading grew. The next keystroke
    /// starts there from the dictionary's conversion instead, and the dead
    /// ends found so far are still not walked into again. Infinite: all
    /// that was confirmed is carried. 1, the default, is `min_margin`'s
    /// default: every objection that was strong enough to act on.
    pub carry_stop: f32,
    /// When no path spells what the model wants directly after constraints
    /// it was just granted, take those constraints back as well (see
    /// "Dead ends" in docs/architecture.md). Off, only the constraint that
    /// failed is refused and the half-followed draft stands.
    pub rollback: bool,
    /// A dead end is remembered for later keystrokes only if the word it is
    /// in ends at least this many kana before the end of the reading. Nearer
    /// the end, the lattice is still growing and the same wish may be
    /// satisfiable after the next key. 0 remembers every dead end;
    /// `usize::MAX` none.
    pub settled_kana: usize,
    /// What to do when the model wants a word the lattice cannot produce.
    pub admission: Admission,
    /// The margin an objection needs when it is against a word that the
    /// user has taught the dictionary lane to prefer (see the module
    /// documentation), instead of `min_margin`. Infinite, the default: such
    /// a word is never changed. Equal to `min_margin`: no special
    /// treatment.
    pub taught_margin: f32,
    /// Do not apply a constraint that brings in a word the user has
    /// corrected away from.
    pub refuse_corrected: bool,
    /// The margin an objection needs when it is against a name of the
    /// system dictionary, instead of `min_margin`: a word that the
    /// dictionary has only as the name of a place, an organisation or a
    /// thing ([`tsubame_core::dict::class::PROPER`]; common words that are
    /// names too do not count, and people's names do not either: their full
    /// names have `full_name_margin`). The model knows few of the names the
    /// dictionary has, and reads one it does not know as common words that
    /// sound alike (`先斗町` as `ポンと朝`). Equal to `min_margin`: no special
    /// treatment; infinite: such a word is never changed. 3, the default,
    /// is chosen on KNB dev and AJIMEE-Bench together: it fixes 6 KNB
    /// sentences and breaks none, where a larger margin breaks one
    /// (docs/evaluation.md, "Names the dictionary has"). What the user
    /// taught or registered follows `taught_margin` and `refuse_corrected`
    /// instead.
    pub proper_margin: f32,
    /// The margin an objection needs when it is against a person's full
    /// name that the system dictionary has, instead of `min_margin`: a word
    /// of five kana or more that it has as a whole personal name, or, as
    /// Mozc files most of them, as a family name of four characters or
    /// more, and not as an ordinary word too. Family names and given names
    /// on their own do not count: those are often homophones that the
    /// lattice picked wrongly, and the model is right to change them. A
    /// full name the model does not know it writes with more usual kanji of
    /// the same sound. Infinite, the default: such a name is never changed,
    /// and what was carried from the keystroke before does not keep the
    /// dictionary from writing it (see `carry`). One exception: the text
    /// before the cursor already has the name as the model would write it,
    /// two characters of it at least. Equal to `min_margin`: no special
    /// treatment. Chosen on dev sets (docs/evaluation.md, "Full names").
    /// What the user taught or registered follows its own rules here as
    /// well.
    pub full_name_margin: f32,
    /// Which of the model's hesitations the result reports
    /// ([`Verified::doubts`]).
    pub doubts: DoubtOptions,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        VerifyOptions {
            inference_limit: 8,
            time_budget: None,
            min_margin: 1.0,
            carry: true,
            carry_stop: 1.0,
            rollback: true,
            settled_kana: 12,
            admission: Admission::default(),
            taught_margin: f32::INFINITY,
            refuse_corrected: true,
            proper_margin: 3.0,
            full_name_margin: f32::INFINITY,
            doubts: DoubtOptions::default(),
        }
    }
}

/// Which places of a result count as doubts: where the model would have
/// written something else and the result was not changed. See
/// docs/live-conversion.md ("Unsure phrases") for the reasons of the
/// defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct DoubtOptions {
    /// A near-tie, an objection weaker than [`VerifyOptions::min_margin`],
    /// is a doubt if its margin is at least this. Infinite: none is.
    pub near_tie: f32,
    /// An objection that was strong enough to act on but could not be
    /// followed (the lattice cannot write what the model wants) is a
    /// doubt.
    pub unresolved: bool,
    /// A doubt between two ways of writing the same words, one of them
    /// the reading itself in kana (`時に`/`ときに`), is reported.
    pub spelling: bool,
}

impl DoubtOptions {
    /// No doubts are reported.
    pub const OFF: DoubtOptions = DoubtOptions {
        near_tie: f32::INFINITY,
        unresolved: false,
        spelling: false,
    };

    /// Every hesitation is reported, for a benchmark to choose from.
    pub const ALL: DoubtOptions = DoubtOptions {
        near_tie: 0.0,
        unresolved: true,
        spelling: true,
    };

    /// Whether no doubt can be reported.
    pub fn is_off(&self) -> bool {
        !self.near_tie.is_finite() && !self.unresolved
    }
}

impl Default for DoubtOptions {
    /// Near-ties of at least 0.6, spellings included, and no unresolved
    /// objections: chosen on KNB dev so that marks stay rare (about 8 in
    /// 100 sentences) and a marked phrase is wrong more than four times in
    /// ten, five times as often as one without a mark.
    fn default() -> Self {
        DoubtOptions {
            near_tie: 0.6,
            unresolved: false,
            spelling: true,
        }
    }
}

/// Why the result was not changed where the model hesitated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubtKind {
    /// The model preferred something else by less than
    /// [`VerifyOptions::min_margin`].
    NearTie,
    /// The model's objection was strong enough, but nothing the lattice
    /// can write (or admit) follows it.
    Unresolved,
}

/// A place in a result where the model hesitated. See
/// [`Verified::doubts`].
#[derive(Debug, Clone, PartialEq)]
pub struct Doubt {
    /// Byte offset into the result's text: the model, given the text up to
    /// here, would have written `proposal` next.
    pub at: usize,
    pub proposal: String,
    /// How much more likely the model found `proposal` than the result's
    /// continuation (natural log).
    pub margin: f32,
    pub kind: DoubtKind,
    /// True if the result and the alternative write the same words, one of
    /// them as the reading in kana.
    pub spelling: bool,
    /// The words of the result it covers, and how the model would write
    /// them.
    pub mark: tsubame_core::live::Doubt,
}

/// A request to verify the conversion of a reading.
///
/// Plain data. `revision` is chosen by the caller and only echoed: the
/// intended use is a counter that the frontend bumps whenever the reading or
/// the context changes, so that a result can be matched to what is on screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VerifyRequest {
    pub revision: u64,
    /// Raw text before the cursor: for the model, and for the exception in
    /// [`VerifyOptions::full_name_margin`].
    pub left_context: String,
    /// The reading, in hiragana.
    pub reading: String,
    /// Text the result must start with: what the display policy will not
    /// change any more (frozen, or decided by the user). The model's
    /// objections inside it are passed over, so no forward pass is spent on
    /// text that cannot move. Empty: nothing is locked. If no conversion of
    /// the reading starts this way the request is verified as if nothing
    /// were locked.
    pub locked: String,
    /// The time this request may take, overriding
    /// [`VerifyOptions::time_budget`] when set.
    pub time_budget: Option<Duration>,
    /// Report where the model hesitated ([`Verified::doubts`]), as
    /// [`VerifyOptions::doubts`] says.
    pub doubts: bool,
}

/// How a verification ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The model agrees with the whole result.
    Agreed,
    /// The model agrees with the result except where it wanted something the
    /// lattice cannot produce (and that was not admitted), something the
    /// user has taught otherwise, or another word for a name of the
    /// dictionary by less than [`VerifyOptions::proper_margin`] or
    /// [`VerifyOptions::full_name_margin`].
    Unresolved,
    /// The allowance of forward passes or of time ran out; the result is
    /// confirmed only up to [`Verified::confirmed`].
    LimitReached,
    /// Nothing was verified: the reading is empty or does not fit the model.
    Skipped,
    /// A newer request arrived first.
    Cancelled,
    /// Not even one forward pass finished before the scorer's deadline
    /// ([`Scorer::set_deadline`]); the result is the unverified draft.
    TimedOut,
    /// The model failed; the result is the unverified draft.
    Failed(String),
}

/// A word admitted to the result although the dictionary does not have it.
///
/// Carries everything [`Session::add_word`] needs, so that the keystroke
/// path can add the same word to its own session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedWord {
    /// The word covers characters `start..end` of the reading.
    pub start: usize,
    pub end: usize,
    pub reading: String,
    pub surface: String,
    pub class: Entry,
}

/// The outcome of one [`VerifyRequest`].
#[derive(Debug, Clone, PartialEq)]
pub struct Verified {
    /// The revision of the request this answers. A result whose revision is
    /// not the current one is stale and must be dropped.
    pub revision: u64,
    /// The reading this result converts (the request's, echoed).
    pub reading: String,
    /// What earlier requests established had a say in it: the loop started
    /// from their words or took their refusals as given. So which readings
    /// were verified before may matter; [`Verifier::verify_afresh_on`] finds
    /// the result for which it does not.
    pub carried: bool,
    /// The dictionary lane's own best candidate for the reading: what was on
    /// screen before this result.
    pub draft: String,
    /// The result. `None` only for an empty reading.
    pub candidate: Option<Candidate>,
    pub status: Status,
    /// Bytes at the start of the result's text that the model has read and
    /// agreed with.
    pub confirmed: usize,
    /// Words in the result that are not from the dictionary.
    pub admitted: Vec<AdmittedWord>,
    /// Forward passes over a draft that this request used.
    pub passes: u32,
    /// Objections of the model that were not followed because the user has
    /// taught otherwise.
    pub kept: u32,
    /// Objections of the model that were not followed because they were
    /// against a name of the dictionary and not sure enough
    /// ([`VerifyOptions::proper_margin`],
    /// [`VerifyOptions::full_name_margin`]).
    pub names_kept: u32,
    pub usage: Usage,
    /// Where the model hesitated in the result, in order and not
    /// overlapping, if the request asked ([`VerifyRequest::doubts`]) and as
    /// [`VerifyOptions::doubts`] says which count: never in the locked
    /// text, never on a word the user has taught or registered, and none
    /// for a result that was not verified. Computed from the model's
    /// answers alone, kept in memory, and never stored.
    pub doubts: Vec<Doubt>,
    /// The doubts as the display policy takes them.
    marks: Vec<tsubame_core::live::Doubt>,
    /// Where the model changed the conversion: the stretches of the result
    /// that the dictionary's own conversion of the reading writes
    /// otherwise, in order, as ranges of indices into the result's words.
    /// That conversion is the lattice's best path that starts with the
    /// locked text, as it was before the model was asked anything; a
    /// stretch begins and ends where both have a word boundary. Only what
    /// the model read (`confirmed`) and nothing that ends inside the
    /// locked text counts; none for a result that was not verified. What
    /// the user taught is in both, so it is never a change. Kept in memory
    /// and never stored, like the doubts.
    pub changes: Vec<std::ops::Range<usize>>,
}

impl Verified {
    /// The result's text, or the empty string.
    pub fn text(&self) -> &str {
        self.candidate.as_ref().map_or("", |c| c.text.as_str())
    }

    /// True if this result answers revision `current`.
    pub fn is_current(&self, current: u64) -> bool {
        self.revision == current
    }

    /// True if the result differs from the draft it replaces.
    pub fn changed(&self) -> bool {
        self.candidate.is_some() && self.text() != self.draft
    }

    /// The result as the display policy takes it
    /// ([`tsubame_core::live::Live::verified`]). `None` if there is nothing
    /// to show for it: it was cancelled, skipped, timed out or failed.
    pub fn verification(&self) -> Option<Verification<'_>> {
        let candidate = self.candidate.as_ref()?;
        let complete = match self.status {
            Status::Agreed | Status::Unresolved => true,
            Status::LimitReached => false,
            Status::Skipped | Status::Cancelled | Status::TimedOut | Status::Failed(_) => {
                return None;
            }
        };
        Some(Verification {
            revision: self.revision,
            reading: &self.reading,
            words: &candidate.segments,
            confirmed: self.confirmed,
            complete,
            doubts: &self.marks,
            changes: &self.changes,
        })
    }

    /// Adds the words this result admitted to `session`, so that the
    /// keystroke path's own session can write the result. Only words that
    /// still lie over the same characters of the session's reading are
    /// added; returns how many were.
    pub fn admit_into(&self, session: &mut Session) -> usize {
        let reading: Vec<char> = session.reading().chars().collect();
        let mut added = 0;
        for word in &self.admitted {
            let same = reading
                .get(word.start..word.end)
                .is_some_and(|chars| chars.iter().copied().eq(word.reading.chars()));
            if same && session.add_word(word.start, word.end, &word.surface, word.class) {
                added += 1;
            }
        }
        added
    }
}

/// Where a [`Verifier`] reads the time from: by default the system's
/// monotonic clock. Simulations and tests put their own in, so that a time
/// budget behaves the same on every machine.
#[derive(Clone)]
pub struct Clock(Arc<dyn Fn() -> Duration + Send + Sync>);

impl Clock {
    /// A clock that reports whatever `now` returns: the time since any
    /// fixed moment.
    pub fn new(now: impl Fn() -> Duration + Send + Sync + 'static) -> Clock {
        Clock(Arc::new(now))
    }

    fn now(&self) -> Duration {
        (self.0)()
    }
}

impl Default for Clock {
    fn default() -> Self {
        let origin = Instant::now();
        Clock::new(move || origin.elapsed())
    }
}

impl fmt::Debug for Clock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Clock")
    }
}

/// The conversion lattice of one reading, as far as the loop needs it.
///
/// [`Session`] is one. The engine host implements it over the session of a
/// connection, which other threads change while a verification runs: there,
/// every method answers for the reading the verification was started for,
/// or reports nothing once that reading is gone.
pub trait Lattice {
    /// The dictionary the lattice was built from.
    fn dictionary(&self) -> Arc<Dictionary>;

    /// The best path: the draft. `None` if there is no reading.
    fn best(&mut self) -> Option<Candidate>;

    /// The best path whose text starts with `prefix`, if there is one.
    fn constrained(&mut self, prefix: &str) -> Option<Candidate>;

    /// Adds a word to the lattice of this reading; see
    /// `Session::add_word`.
    fn add_word(&mut self, start: usize, end: usize, surface: &str, class: Entry) -> bool;

    /// What the user has taught about writing `reading` as `surface`:
    /// negative if they prefer it, positive if they corrected away from it,
    /// zero if nothing is known.
    fn taught(&mut self, _reading: &str, _surface: &str) -> i32 {
        0
    }

    /// True once the lattice no longer belongs to the reading the request
    /// was made for. The loop then stops and keeps nothing.
    fn is_stale(&mut self) -> bool {
        false
    }
}

impl Lattice for Session {
    fn dictionary(&self) -> Arc<Dictionary> {
        Session::dictionary(self).clone()
    }

    fn best(&mut self) -> Option<Candidate> {
        Session::best(self)
    }

    fn constrained(&mut self, prefix: &str) -> Option<Candidate> {
        self.candidates_with_prefix(prefix, 1).pop()
    }

    fn add_word(&mut self, start: usize, end: usize, surface: &str, class: Entry) -> bool {
        Session::add_word(self, start, end, surface, class)
    }

    fn taught(&mut self, reading: &str, surface: &str) -> i32 {
        match self.user_data() {
            // A word the user registered is a word the user wants.
            Some(user) if user.has_entry(reading, surface) => -1,
            Some(user) => user.taught(reading, surface),
            None => 0,
        }
    }
}

/// What a word is the name of, if the system dictionary has it only as a
/// name ([`dictionary_name`]). A family name or a given name on its own is
/// neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Name {
    /// A place, an organisation or a thing:
    /// [`VerifyOptions::proper_margin`].
    Thing,
    /// A person, by their full name: [`VerifyOptions::full_name_margin`].
    Person,
}

/// Kana a full name has at least. Shorter entries of its class are mostly
/// single names, and sound like common words.
const FULL_NAME_KANA: usize = 5;

/// Characters an entry of the family names' class has at least to be taken
/// for a full name.
const FULL_NAME_CHARS: usize = 4;

/// What `word` is the name of, if the system dictionary has it as a name
/// ([`tsubame_core::dict::class::PROPER`]) and not as an ordinary word.
///
/// Mozc lists many common words as names too (`団` and `方` as family
/// names, `ボタン` as a given name, `モカ` and `十六日` as places), and the
/// model's choice between such a word and another is an ordinary one: a
/// spelling that the dictionary has as any other kind of word as well (a
/// common noun, a number, a suffix) does not count. A word that writes a
/// number (`十六`, a place in Mozc as well) is a number, which the model may
/// write in digits. What the user taught about the word, either way,
/// follows its own rules.
///
/// A full name is known by its class and its length ([`is_full_name`]). Of
/// the other names, one whose cheapest entry as a name is a person's does
/// not count: many places share their name with a family (`鴨川`, `四条`),
/// but a word the dictionary knows mostly as a given or family name is
/// often a homophone that the lattice picked wrongly (`麻衣子` for `舞妓`),
/// and the model is right to change it.
pub(crate) fn dictionary_name<L: Lattice + ?Sized>(
    lattice: &mut L,
    word: &tsubame_core::Segment,
) -> Option<Name> {
    if !word.known || tsubame_core::rewrite::number::written(&word.surface).is_some() {
        return None;
    }
    let dictionary = lattice.dictionary();
    // The cheapest of the word's entries as a name, and whether it is a
    // person's.
    let mut cheapest: Option<(i16, bool)> = None;
    let mut full_name = false;
    for id in dictionary.lookup(&word.reading) {
        if dictionary.surface(id) != word.surface {
            continue;
        }
        let entry = dictionary.entry(id);
        let flags = dictionary.class_flags(entry.left_id);
        if flags & class::PROPER == 0 {
            return None;
        }
        let person = flags & class::PERSON != 0;
        if cheapest.is_none_or(|(cost, _)| entry.cost < cost) {
            cheapest = Some((entry.cost, person));
        }
        full_name |= person && is_full_name(&dictionary, word, entry.left_id);
    }
    let name = match cheapest? {
        _ if full_name => Name::Person,
        (_, false) => Name::Thing,
        (_, true) => return None,
    };
    (lattice.taught(&word.reading, &word.surface) == 0).then_some(name)
}

/// Whether `word`, which the dictionary has in the class `class` of people's
/// names, is a full name there: long enough, and in the class of whole
/// personal names or, with enough characters, in that of family names.
///
/// The two classes also have some facilities and works of that length.
/// Asking for a family name and a given name of the dictionary that make up
/// the word would tell those apart, but it would also lose a third of the
/// entries, real names among them, without keeping a mistake out
/// (docs/evaluation.md, "Full names").
fn is_full_name(dictionary: &Dictionary, word: &tsubame_core::Segment, class: u16) -> bool {
    word.reading.chars().count() >= FULL_NAME_KANA
        && (dictionary.pos_class("person") == Some(class)
            || word.surface.chars().count() >= FULL_NAME_CHARS
                && dictionary.pos_class("family-name") == Some(class))
}

/// Whether the text before the cursor has `name`, the beginning of a full
/// name as the model would write it. Then the text is about somebody whose
/// name sounds like the one the dictionary has, and the model, which reads
/// that text, is to be believed. One character is too little to tell.
fn is_mentioned(left_context: &str, name: &str) -> bool {
    name.chars().nth(1).is_some() && left_context.contains(name)
}

/// The word of `candidate` that byte `at` of its text lies in.
fn word_at(candidate: &Candidate, at: usize) -> Option<&tsubame_core::Segment> {
    let mut end = 0;
    candidate.segments.iter().find(|segment| {
        end += segment.surface.len();
        end > at
    })
}

/// What the previous request established, to start the next one from.
#[derive(Debug, Clone)]
struct Carry {
    left_context: String,
    reading: Vec<char>,
    candidate: Candidate,
    confirmed: usize,
    /// Constraints that led nowhere and will keep doing so; see
    /// [`VerifyOptions::settled_kana`].
    rejected: HashSet<String>,
}

impl Carry {
    /// How many characters at the start of `reading` that request had read.
    fn common(&self, reading: &str) -> usize {
        self.reading
            .iter()
            .zip(reading.chars())
            .take_while(|(a, b)| **a == *b)
            .count()
    }
}

/// Characters of reading covered by the draft's words up to and including
/// the one that contains byte `at` of its text.
fn reading_through(draft: &Candidate, at: usize) -> usize {
    let (mut text, mut reading) = (0, 0);
    for segment in &draft.segments {
        text += segment.surface.len();
        reading += segment.reading.chars().count();
        if text > at {
            break;
        }
    }
    reading
}

/// A constraint that was applied, with what is needed to take it back.
#[derive(Debug)]
struct Step {
    /// The draft the constraint was derived from, and the model's remaining
    /// objections to it.
    before: Candidate,
    remaining: Vec<Disagreement>,
    /// What is known of the model's objections to `before` (see `known` in
    /// [`run`]).
    known_before: Vec<Disagreement>,
    confirmed_before: usize,
    /// Where in `before` the model disagreed.
    at: usize,
    constraint: String,
}

/// How much longer a request may take; see [`Verifier::verify_on_or_ask`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoreTime {
    /// The request's time budget from now on, counted from its start as
    /// [`VerifyRequest::time_budget`] is.
    pub budget: Duration,
    /// The scorer's deadline from now on ([`Scorer::set_deadline`]).
    pub deadline: Option<Instant>,
}

/// The time of one request.
struct Allowance<'a, L: ?Sized> {
    budget: Option<Duration>,
    out_of_time: &'a mut dyn FnMut(&mut L, &Verified) -> Option<MoreTime>,
    /// `out_of_time` has been asked.
    asked: bool,
}

impl<L: Lattice + ?Sized> Allowance<'_, L> {
    /// Whether nothing is left of it `elapsed` after the request's start.
    fn is_spent_at(&self, elapsed: Duration) -> bool {
        self.budget.is_some_and(|budget| elapsed >= budget)
    }

    /// The time is used up: whether the caller gives more.
    fn more<S: Scorer>(
        &mut self,
        lattice: &mut L,
        scorer: &mut S,
        so_far: impl FnOnce(&mut L) -> Verified,
    ) -> bool {
        if std::mem::replace(&mut self.asked, true) {
            return false;
        }
        let so_far = so_far(lattice);
        let Some(more) = (self.out_of_time)(lattice, &so_far) else {
            return false;
        };
        self.budget = Some(more.budget);
        scorer.set_deadline(more.deadline);
        true
    }
}

/// Runs verification requests against one model.
#[derive(Debug)]
pub struct Verifier<S> {
    /// The lattice of [`Verifier::verify`]; unused by
    /// [`Verifier::verify_on`].
    session: Session,
    scorer: S,
    options: VerifyOptions,
    carry: Option<Carry>,
    read: Read,
    clock: Clock,
}

/// What the scorer said in the last request, for
/// [`Verifier::verify_afresh_on`]. Its answers do not depend on what it was
/// asked before, so none is worth asking for twice.
#[derive(Debug, Default)]
struct Read {
    left_context: String,
    reading: String,
    /// By the text of the draft.
    scores: Vec<(String, Score)>,
}

impl Read {
    fn is_about(&self, request: &VerifyRequest) -> bool {
        self.left_context == request.left_context && self.reading == request.reading
    }

    /// Starts over, for `request`.
    fn turn_to(&mut self, request: &VerifyRequest) {
        self.left_context.clone_from(&request.left_context);
        self.reading.clone_from(&request.reading);
        self.scores.clear();
    }

    fn score_of(&self, draft: &str) -> Option<&Score> {
        let (_, score) = self.scores.iter().find(|(text, _)| text == draft)?;
        Some(score)
    }
}

impl<S: Scorer> Verifier<S> {
    pub fn new(dict: Arc<Dictionary>, scorer: S, options: VerifyOptions) -> Self {
        Verifier {
            session: Session::new(dict),
            scorer,
            options,
            carry: None,
            read: Read::default(),
            clock: Clock::default(),
        }
    }

    /// Makes time budgets run on `clock` instead of the system's.
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    pub fn options(&self) -> &VerifyOptions {
        &self.options
    }

    pub fn options_mut(&mut self) -> &mut VerifyOptions {
        &mut self.options
    }

    pub fn scorer(&self) -> &S {
        &self.scorer
    }

    pub fn scorer_mut(&mut self) -> &mut S {
        &mut self.scorer
    }

    /// Forgets the previous result (a new composition starts).
    pub fn reset(&mut self) {
        self.carry = None;
        self.session.clear();
    }

    /// The text the next result is expected to start with if the reading
    /// continues the previous one: the confirmed words of the previous
    /// result that lie before the point where `reading` departs from it.
    ///
    /// A frontend may show the dictionary lane's draft constrained to this
    /// prefix right away, instead of the unconstrained draft.
    pub fn carried_prefix(&self, left_context: &str, reading: &str) -> String {
        carried_prefix(&self.carry, &self.options, left_context, reading)
    }

    /// Verifies the conversion of `request.reading` on the verifier's own
    /// session (the system dictionary alone).
    pub fn verify(&mut self, request: &VerifyRequest) -> Verified {
        // A search for a text with digits in it is offered the numbers the
        // reading spells (`45` for `よんじゅうご`), unless the options say
        // that every result is to be made of dictionary words.
        let numbers = self.options.admission.numbers;
        if numbers != self.session.rewriter().is_on() {
            self.session.set_rewriter(if numbers {
                Rewriter::default()
            } else {
                Rewriter::off()
            });
        }
        self.session.set_left_context(&request.left_context);
        self.session.set_reading(&request.reading);
        self.read.turn_to(request);
        run(
            &mut self.session,
            &mut self.scorer,
            &self.options,
            &self.clock,
            &mut self.carry,
            &mut self.read,
            request,
            &mut |_, _| None,
        )
    }

    /// Verifies the conversion of `request.reading` on `lattice`, which the
    /// caller has built for that reading and context.
    ///
    /// What is carried from one request to the next assumes that both were
    /// about the same composition: call [`Verifier::reset`] when the
    /// lattice is another one's.
    pub fn verify_on<L: Lattice + ?Sized>(
        &mut self,
        lattice: &mut L,
        request: &VerifyRequest,
    ) -> Verified {
        self.verify_on_or_ask(lattice, request, |_, _| None)
    }

    /// As [`Verifier::verify_on`], and when the request's time is used up
    /// before the loop is done, `out_of_time` is given the result as it is
    /// then (what [`Verifier::verify_on`] would return) and says whether to
    /// go on. If so the loop does, from where it is: the final result is
    /// the one a request with that much time from the start would have had.
    /// If it is interrupted then, the next request starts from the result
    /// as it was when the time was used up.
    ///
    /// It is asked once per request, when the time budget does not allow
    /// another pass or the scorer's deadline
    /// ([`Scorer::set_deadline`]) ended one. The result's status is
    /// [`Status::LimitReached`] or, if that was the first pass,
    /// [`Status::TimedOut`].
    pub fn verify_on_or_ask<L: Lattice + ?Sized>(
        &mut self,
        lattice: &mut L,
        request: &VerifyRequest,
        mut out_of_time: impl FnMut(&mut L, &Verified) -> Option<MoreTime>,
    ) -> Verified {
        self.read.turn_to(request);
        run(
            lattice,
            &mut self.scorer,
            &self.options,
            &self.clock,
            &mut self.carry,
            &mut self.read,
            request,
            &mut out_of_time,
        )
    }

    /// As [`Verifier::verify_on`] right after [`Verifier::reset`]: a result
    /// in which no earlier request had a say. `lattice` must be one without
    /// words that were added in an earlier request.
    ///
    /// Drafts that the last request had the scorer read, if it was for the
    /// same reading, are not read again. The next request starts from this
    /// result if the loop is done with it, and otherwise from where it
    /// would have started without this one.
    pub fn verify_afresh_on<L: Lattice + ?Sized>(
        &mut self,
        lattice: &mut L,
        request: &VerifyRequest,
    ) -> Verified {
        if !self.read.is_about(request) {
            self.read.turn_to(request);
        }
        let before = self.carry.take();
        let result = run(
            lattice,
            &mut self.scorer,
            &self.options,
            &self.clock,
            &mut self.carry,
            &mut self.read,
            request,
            &mut |_, _| None,
        );
        if !self.is_done(&result) {
            self.carry = before;
        }
        result
    }

    /// Whether the loop came to its end with `result`: with more time it
    /// would have been the same.
    pub fn is_done(&self, result: &Verified) -> bool {
        match result.status {
            Status::Agreed | Status::Unresolved => true,
            Status::LimitReached => result.passes as usize >= self.options.inference_limit.max(1),
            _ => false,
        }
    }
}

fn carried_prefix(
    carry: &Option<Carry>,
    options: &VerifyOptions,
    left_context: &str,
    reading: &str,
) -> String {
    let Some(carry) = carry else {
        return String::new();
    };
    if !options.carry || carry.left_context != left_context {
        return String::new();
    }
    let common = carry.common(reading);
    let mut text = String::new();
    let mut chars = 0;
    for segment in &carry.candidate.segments {
        chars += segment.reading.chars().count();
        // The word that touches the point of change may still re-form.
        if chars >= common {
            break;
        }
        let room = carry.confirmed.saturating_sub(text.len());
        if segment.surface.len() > room {
            // The model has read only the start of this word (the loop
            // ran out of passes there): keep that much.
            let mut cut = room;
            while !segment.surface.is_char_boundary(cut) {
                cut -= 1;
            }
            text.push_str(&segment.surface[..cut]);
            break;
        }
        text.push_str(&segment.surface);
    }
    text
}

/// How many bytes of the text `carried` from the previous request the next
/// one, for `reading`, may start from: all of it, or what comes before the
/// first word that `draft`, the dictionary's own conversion, writes
/// otherwise and that begins in what the previous request read and ends in
/// what was typed since.
///
/// The model had no such word to choose. `にほ` can only be `に` and `ほ`, and
/// starting `にほんご` from that `に` would hide `日本語` from it: it is asked
/// about `にほんご` in kana then, and may well agree. A person's full name is
/// such a word too, once its last kana is typed: until then its beginning is
/// read as other words (`そらの` as `空の`), and the model, which may not
/// rewrite the name ([`VerifyOptions::full_name_margin`]), would keep the
/// dictionary from writing it.
fn before_outgrown(carry: &Carry, carried: &str, draft: &Candidate, reading: &str) -> usize {
    let read = carry.common(reading);
    let mut from = 0;
    let mut word = None;
    for segment in &draft.segments {
        let end = from + segment.reading.chars().count();
        if end > read {
            word = (from < read).then_some(segment);
            break;
        }
        from = end;
    }
    let Some(word) = word else {
        return carried.len();
    };
    // The carried words that end where that word begins, or before.
    let (mut chars, mut bytes) = (0, 0);
    for segment in &carry.candidate.segments {
        let end = chars + segment.reading.chars().count();
        if end > from || bytes + segment.surface.len() > carried.len() {
            break;
        }
        chars = end;
        bytes += segment.surface.len();
    }
    let rest = &carried[bytes..];
    if chars == from && word.surface.starts_with(rest) {
        // Its beginning, as the dictionary writes it, or nothing.
        return carried.len();
    }
    bytes
}

/// Where the loop is with a request: what a result is made of.
struct Reached<'a> {
    /// The dictionary's own conversion under what is locked.
    base: &'a Candidate,
    draft: &'a Candidate,
    /// The model's objections that are known to hold for `draft`.
    known: &'a [Disagreement],
    locked: usize,
    confirmed: usize,
    admitted: &'a [AdmittedWord],
}

impl Reached<'_> {
    /// The result as it is here, with the counters of `so_far`.
    fn result<L: Lattice + ?Sized>(
        &self,
        lattice: &mut L,
        options: &VerifyOptions,
        request: &VerifyRequest,
        so_far: &Verified,
        status: Status,
    ) -> Verified {
        let mut result = Verified {
            candidate: Some(self.draft.clone()),
            confirmed: self.confirmed,
            // Admitted words stay only if they are still in the final text.
            admitted: self
                .admitted
                .iter()
                .filter(|word| self.draft.text.contains(&word.surface))
                .cloned()
                .collect(),
            ..so_far.clone()
        };
        if matches!(
            status,
            Status::Agreed | Status::Unresolved | Status::LimitReached
        ) {
            if request.doubts && !options.doubts.is_off() {
                result.doubts = doubts(
                    lattice,
                    options,
                    self.draft,
                    self.known,
                    self.locked,
                    self.confirmed,
                );
                result.marks = result.doubts.iter().map(|d| d.mark.clone()).collect();
            }
            result.changes = changed_stretches(self.base, self.draft, self.locked, self.confirmed);
        }
        result.status = status;
        result
    }
}

/// One request: the loop described at the top of this module. A draft that
/// is in `read` is not read again; `out_of_time` is
/// [`Verifier::verify_on_or_ask`]'s.
#[allow(clippy::too_many_arguments)]
fn run<L: Lattice + ?Sized, S: Scorer>(
    lattice: &mut L,
    scorer: &mut S,
    options: &VerifyOptions,
    clock: &Clock,
    carry_slot: &mut Option<Carry>,
    read: &mut Read,
    request: &VerifyRequest,
    out_of_time: &mut dyn FnMut(&mut L, &Verified) -> Option<MoreTime>,
) -> Verified {
    let started = clock.now();
    let mut time = Allowance {
        budget: request.time_budget.or(options.time_budget),
        out_of_time,
        asked: false,
    };
    let sync_draft = lattice.best();
    let mut result = Verified {
        revision: request.revision,
        reading: request.reading.clone(),
        draft: sync_draft
            .as_ref()
            .map_or(String::new(), |c| c.text.clone()),
        carried: false,
        candidate: None,
        status: Status::Skipped,
        confirmed: 0,
        admitted: Vec::new(),
        passes: 0,
        kept: 0,
        names_kept: 0,
        usage: Usage::default(),
        doubts: Vec::new(),
        marks: Vec::new(),
        changes: Vec::new(),
    };
    let Some(sync_draft) = sync_draft else {
        *carry_slot = None;
        return result;
    };

    // The dictionary's own conversion under what is locked. It is also what
    // the result is compared with to say where the model changed it: as it
    // is before the model is asked anything, the model's earlier changes
    // (carried) left out.
    let mut locked = request.locked.len();
    let from_lock = if locked > 0 {
        lattice.constrained(&request.locked)
    } else {
        None
    };
    // Nothing starts with what is locked: as if nothing were.
    if from_lock.is_none() {
        locked = 0;
    }
    let base = from_lock.unwrap_or(sync_draft);

    // Start from what the previous request established, unless that
    // contradicts what is locked: then from the locked text alone.
    let mut carried = carried_prefix(carry_slot, options, &request.left_context, &request.reading);
    if let Some(carry) = carry_slot.as_ref()
        && !carried.is_empty()
    {
        let keep = before_outgrown(carry, &carried, &base, &request.reading);
        carried.truncate(keep);
    }
    let mut draft = None;
    if carried.starts_with(&request.locked) && carried.len() > request.locked.len() {
        draft = lattice.constrained(&carried);
    }
    let mut draft = draft.unwrap_or_else(|| base.clone());

    // Constraints that are not to be tried (again): the lattice cannot
    // satisfy them, or following them led to a dead end. They are kept
    // while the reading only grows, so that a dead end is not walked
    // into again on every keystroke.
    let mut rejected: HashSet<String> = match carry_slot.as_ref() {
        Some(carry)
            if options.carry
                && carry.left_context == request.left_context
                && request.reading.chars().count() >= carry.reading.len()
                && carry
                    .reading
                    .iter()
                    .copied()
                    .eq(request.reading.chars().take(carry.reading.len())) =>
        {
            carry.rejected.clone()
        }
        _ => HashSet::new(),
    };
    result.carried = draft != base || !rejected.is_empty();
    // The dead ends of this request that later keystrokes may rely on.
    let mut settled: HashSet<String> = rejected.clone();
    let reading_len = request.reading.chars().count();
    let mut admitted: Vec<AdmittedWord> = Vec::new();
    let mut admissions_left = options.admission.max_attempts;
    let limit = options.inference_limit.max(1);
    let mut status = Status::LimitReached;
    let mut confirmed = 0;
    // Constraints applied so far, oldest first.
    let mut steps: Vec<Step> = Vec::new();
    // Objections to the current draft that have not been looked at; set
    // when a step is taken back, so that no forward pass is repeated.
    let mut pending: Option<Vec<Disagreement>> = None;
    // The model's objections to the current draft that are known to hold
    // for it: all of them once it was read, and those it shares with the
    // draft it came from until then. The doubts are found among them.
    let mut known: Vec<Disagreement> = Vec::new();
    let mut unresolved = false;

    // What the next request may start from, as things are.
    macro_rules! carry {
        () => {
            Carry {
                left_context: request.left_context.clone(),
                reading: request.reading.chars().collect(),
                confirmed: carried_end(&draft, &known, locked, confirmed, options.carry_stop),
                candidate: draft.clone(),
                rejected: settled.clone(),
            }
        };
    }
    // That when the time was used up, if there was more.
    let mut in_time: Option<Carry> = None;
    // The time is used up: whether there is more, for whoever says so given
    // the result as it is now.
    macro_rules! more_time {
        () => {{
            let more = time.more(lattice, scorer, |lattice: &mut L| {
                let reached = Reached {
                    base: &base,
                    draft: &draft,
                    known: &known,
                    locked,
                    confirmed,
                    admitted: &admitted,
                };
                let status = failure(ScoreError::TimedOut, result.passes);
                reached.result(lattice, options, request, &result, status)
            });
            if more && result.passes > 0 {
                in_time = Some(carry!());
            }
            more
        }};
    }

    'passes: loop {
        let disagreements = match pending.take() {
            Some(remaining) => remaining,
            None => {
                if result.passes as usize >= limit {
                    break;
                }
                if result.passes > 0 {
                    // A pass expected to end after the budget would only be
                    // abandoned unfinished: it is not started.
                    let end = |scorer: &S| {
                        clock
                            .now()
                            .saturating_sub(started)
                            .saturating_add(scorer.expected_pass().unwrap_or_default())
                    };
                    if time.is_spent_at(end(scorer))
                        && !(more_time!() && !time.is_spent_at(end(scorer)))
                    {
                        break;
                    }
                }
                if lattice.is_stale() {
                    status = Status::Cancelled;
                    break;
                }
                if let Some(score) = read.score_of(&draft.text) {
                    // Counted like a pass, so that the loop ends where it
                    // would have ended had it been one.
                    result.passes += 1;
                    known.clone_from(&score.disagreements);
                    known.clone()
                } else {
                    match scorer.score(&ScoreRequest {
                        left_context: request.left_context.clone(),
                        reading: request.reading.clone(),
                        draft: draft.text.clone(),
                    }) {
                        Ok(score) => {
                            result.passes += 1;
                            result.usage.add(score.usage);
                            known.clone_from(&score.disagreements);
                            read.scores.push((draft.text.clone(), score));
                            known.clone()
                        }
                        // The same draft again: the deadline ended the pass.
                        Err(ScoreError::TimedOut) if more_time!() => {
                            continue;
                        }
                        Err(error) => {
                            status = failure(error, result.passes);
                            break;
                        }
                    }
                }
            }
        };

        // The model asked for the beginning of a number (`1`) and the
        // search under that constraint wrote a longer one (`12`, which the
        // reading spells): the digits the model has not asked for. Any
        // objection to them counts, however small, because a number is
        // right or wrong and never a matter of taste; an objection that
        // cannot be followed takes the whole number back.
        let unread_digits = match steps.last() {
            Some(step) if step.constraint.len() == confirmed => {
                confirmed..digits_end(&draft.text, confirmed)
            }
            _ => confirmed..confirmed,
        };

        for (index, disagreement) in disagreements.iter().enumerate() {
            let in_number = unread_digits.contains(&disagreement.at);
            // Locked text cannot move, whatever the model thinks of it.
            if (disagreement.margin < options.min_margin && !in_number) || disagreement.at < locked
            {
                continue;
            }
            // A scorer's answer is not trusted to fit the draft.
            if !draft.text.is_char_boundary(disagreement.at) || disagreement.proposal.is_empty() {
                continue;
            }
            // The user taught this word: leave it, unless the model is
            // surer than `taught_margin` asks.
            if disagreement.margin < options.taught_margin
                && word_at(&draft, disagreement.at)
                    .is_some_and(|word| lattice.taught(&word.reading, &word.surface) < 0)
            {
                result.kept += 1;
                unresolved = true;
                continue;
            }
            // A name the dictionary has: the model is to be surer than
            // usual before it rewrites one.
            let margin_for_name = word_at(&draft, disagreement.at)
                .filter(|_| !in_number)
                .and_then(|word| dictionary_name(&mut *lattice, word))
                .and_then(|name| match name {
                    Name::Thing => Some(options.proper_margin),
                    Name::Person => {
                        let start = word_start(&draft, disagreement.at).unwrap_or(0);
                        let mut wanted = draft.text[start..disagreement.at].to_string();
                        wanted.push_str(&disagreement.proposal);
                        (!is_mentioned(&request.left_context, &wanted))
                            .then_some(options.full_name_margin)
                    }
                });
            if margin_for_name.is_some_and(|needed| disagreement.margin < needed) {
                result.names_kept += 1;
                unresolved = true;
                continue;
            }
            let mut constraint = draft.text[..disagreement.at].to_string();
            constraint.push_str(&disagreement.proposal);
            if rejected.contains(&constraint) {
                unresolved = true;
                continue;
            }
            // A digit where the draft has none asks for a number in digits,
            // which the search can write wherever the reading spells one
            // (`tsubame_core::rewrite`). Such a number is accepted only
            // where a word of the draft begins: `じゅうに` inside
            // `あすじゅうに` (明日中に) spells twelve, and no model that wants
            // a `1` there is to be believed. (A digit that was typed is
            // another matter: `税込` for `税込み` before a typed `18` is a
            // choice between two dictionary words.)
            let cuts_a_word = is_digit_at(&disagreement.proposal, 0)
                && !begins_word_or_continues_number(&draft, disagreement.at);
            let found = lattice
                .constrained(&constraint)
                .filter(|candidate| !(cuts_a_word && spells_number_at(candidate, disagreement.at)));
            if lattice.is_stale() {
                status = Status::Cancelled;
                break 'passes;
            }
            // The user corrected away from the word this would bring in.
            if options.refuse_corrected
                && found
                    .as_ref()
                    .and_then(|candidate| word_at(candidate, disagreement.at))
                    .is_some_and(|word| lattice.taught(&word.reading, &word.surface) > 0)
            {
                result.kept += 1;
                unresolved = true;
                rejected.insert(constraint);
                continue;
            }
            if let Some(candidate) = found {
                let known_before = std::mem::take(&mut known);
                known = still_applying(&known_before, &draft.text, &candidate.text);
                steps.push(Step {
                    before: std::mem::replace(&mut draft, candidate),
                    remaining: disagreements[index + 1..].to_vec(),
                    known_before,
                    confirmed_before: confirmed,
                    at: disagreement.at,
                    constraint: constraint.clone(),
                });
                confirmed = constraint.len();
                continue 'passes;
            }

            // A dead end: no path spells what the model wants here. If
            // the model was led here by constraints it asked for just
            // before (each one continuing where the last ended), what it
            // wants is a longer stretch that the lattice only offered the
            // beginning of. Take those constraints back: a draft that
            // follows the model for a character and then cannot continue
            // is worse than the draft it started from.
            let mut origin = if in_number {
                confirmed
            } else {
                disagreement.at
            };
            let mut chain = 0;
            for step in steps.iter().rev() {
                if !options.rollback || step.constraint.len() != origin {
                    break;
                }
                origin = step.at;
                chain += 1;
            }
            let settled_kana = options.settled_kana;
            let is_settled = |draft: &Candidate, at: usize| {
                reading_through(draft, at)
                    .checked_add(settled_kana)
                    .is_some_and(|end| end <= reading_len)
            };
            if is_settled(&draft, disagreement.at) {
                settled.insert(constraint.clone());
            }
            let mut target = (draft.clone(), disagreement.at);
            let mut proposal = disagreement.proposal.clone();
            let mut resume = disagreements[index + 1..].to_vec();
            if chain > 0 {
                let first = steps.len() - chain;
                let step = steps.drain(first..).next().expect("chain is not empty");
                draft = step.before;
                known = step.known_before;
                confirmed = step.confirmed_before;
                if is_settled(&draft, step.at) {
                    settled.insert(step.constraint.clone());
                }
                target = (draft.clone(), step.at);
                proposal = step.constraint[step.at..].to_string();
                rejected.insert(step.constraint);
                resume = step.remaining;
            } else {
                rejected.insert(constraint);
            }

            // Perhaps the dictionary lacks the word; see `admit`.
            if admissions_left > 0 {
                admissions_left -= 1;
                let admission = loop {
                    match admit::try_admit(
                        &options.admission,
                        lattice,
                        scorer,
                        request,
                        admit::Objection {
                            draft: &target.0,
                            at: target.1,
                            proposal: &proposal,
                        },
                        &mut result.usage,
                    ) {
                        // The deadline ended the question before anything
                        // came of it: it is asked again.
                        Err(ScoreError::TimedOut) if more_time!() => {}
                        answer => break answer,
                    }
                };
                match admission {
                    Ok(Some(admission)) => {
                        steps.clear();
                        known = still_applying(&known, &draft.text, &admission.candidate.text);
                        draft = admission.candidate;
                        confirmed = admission.confirmed;
                        if !admitted.contains(&admission.word) {
                            admitted.push(admission.word);
                        }
                        continue 'passes;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        status = failure(error, result.passes);
                        break 'passes;
                    }
                }
            }
            unresolved = true;
            if chain > 0 {
                // Back on the earlier draft: go on with the objections
                // to it that come after the one just given up.
                pending = Some(resume);
                continue 'passes;
            }
        }

        // Nothing left to act on in this draft.
        confirmed = draft.text.len();
        status = if unresolved {
            Status::Unresolved
        } else {
            Status::Agreed
        };
        break;
    }

    if lattice.is_stale() {
        status = Status::Cancelled;
    }
    let reached = Reached {
        base: &base,
        draft: &draft,
        known: &known,
        locked,
        confirmed,
        admitted: &admitted,
    };
    let result = reached.result(lattice, options, request, &result, status);
    *carry_slot = match result.status {
        Status::Agreed | Status::Unresolved | Status::LimitReached => Some(carry!()),
        // What it found in its time, or else what an interrupted request had
        // to start from.
        Status::Cancelled | Status::TimedOut => in_time.or_else(|| carry_slot.take()),
        Status::Skipped | Status::Failed(_) => None,
    };
    result
}

/// How much of the final `draft` the next keystroke may start from: the
/// `confirmed` text, up to the start of the first word in it that one of
/// the objections `known` to hold for the draft is about, if that
/// objection's margin is at least `stop` ([`VerifyOptions::carry_stop`]).
/// An objection that holds for the final draft is one that was not
/// followed. Objections to locked text do not count: it cannot move.
fn carried_end(
    draft: &Candidate,
    known: &[Disagreement],
    locked: usize,
    confirmed: usize,
    stop: f32,
) -> usize {
    known
        .iter()
        .filter(|objection| {
            objection.margin >= stop && objection.at >= locked && objection.at < confirmed
        })
        .filter_map(|objection| word_start(draft, objection.at))
        .fold(confirmed, usize::min)
}

/// The byte at which the word of `candidate` that byte `at` lies in
/// begins.
fn word_start(candidate: &Candidate, at: usize) -> Option<usize> {
    let mut start = 0;
    for segment in &candidate.segments {
        if start + segment.surface.len() > at {
            return Some(start);
        }
        start += segment.surface.len();
    }
    None
}

/// The objections in `known`, made to a draft with text `old`, that still
/// hold for a draft with text `new`: the two agree up to and including the
/// character each one is about.
fn still_applying(known: &[Disagreement], old: &str, new: &str) -> Vec<Disagreement> {
    known
        .iter()
        .filter(|d| {
            old.get(d.at..)
                .and_then(|rest| rest.chars().next())
                .is_some_and(|c| {
                    let end = d.at + c.len_utf8();
                    new.as_bytes().get(..end) == old.as_bytes().get(..end)
                })
        })
        .cloned()
        .collect()
}

/// Where each word of `candidate` ends: characters of the reading and
/// bytes of the text, from (0, 0).
fn boundaries(candidate: &Candidate) -> Vec<(usize, usize)> {
    let mut out = vec![(0, 0)];
    let (mut chars, mut bytes) = (0, 0);
    for segment in &candidate.segments {
        chars += segment.reading.chars().count();
        bytes += segment.surface.len();
        out.push((chars, bytes));
    }
    out
}

/// The stretch of `draft` around byte `at` that `other`, a conversion of
/// the same reading that agrees with it before `at`, writes differently:
/// the words of `draft` it covers, as a range of indices, and `other`'s
/// text for the same part of the reading. The stretch begins and ends
/// where both have a word boundary. `None` if `other` writes it the same.
fn differing_stretch(
    draft: &Candidate,
    other: &Candidate,
    at: usize,
) -> Option<(std::ops::Range<usize>, String)> {
    let ours = boundaries(draft);
    let theirs = boundaries(other);
    // The last boundary both have, at the same place in both texts, at or
    // before the start of the word `at` is in.
    let word = ours.iter().rposition(|&(_, bytes)| bytes <= at)?;
    let first = (0..=word).rev().find(|&i| theirs.contains(&ours[i]))?;
    let start_bytes = ours[first].1;
    let their_start = theirs.iter().position(|&b| b == ours[first])?;
    // The first boundary after `at` that both have in the reading.
    let last = (word + 1..ours.len())
        .find(|&i| ours[i].1 > at && theirs[their_start + 1..].iter().any(|b| b.0 == ours[i].0))?;
    let (end_chars, end_bytes) = ours[last];
    let their_end = theirs.iter().find(|b| b.0 == end_chars)?.1;
    let mine = draft.text.get(start_bytes..end_bytes)?;
    let alternative = other.text.get(theirs[their_start].1..their_end)?;
    (mine != alternative).then(|| (first..last, alternative.to_string()))
}

/// The stretches of `result` that `base`, a conversion of the same
/// reading, writes otherwise: the words of `result` each covers, as ranges
/// of indices, in order. A stretch begins and ends where both have a word
/// boundary, and holds no such boundary inside. Only stretches that end
/// within the first `confirmed` bytes of `result`'s text, and after its
/// first `locked` bytes, are given.
fn changed_stretches(
    base: &Candidate,
    result: &Candidate,
    locked: usize,
    confirmed: usize,
) -> Vec<std::ops::Range<usize>> {
    let ours = boundaries(result);
    let theirs = boundaries(base);
    let mut out = Vec::new();
    // Not conversions of one reading: nothing can be said.
    if ours.last().map(|b| b.0) != theirs.last().map(|b| b.0) {
        return out;
    }
    let (mut i, mut j) = (0, 0);
    while i + 1 < ours.len() && j + 1 < theirs.len() {
        // The next boundary both have in the reading.
        let (mut a, mut b) = (i + 1, j + 1);
        while ours[a].0 != theirs[b].0 {
            if ours[a].0 < theirs[b].0 {
                a += 1;
            } else {
                b += 1;
            }
        }
        let mine = result.text.get(ours[i].1..ours[a].1);
        let other = base.text.get(theirs[j].1..theirs[b].1);
        if mine != other && ours[a].1 <= confirmed && ours[a].1 > locked {
            out.push(i..a);
        }
        (i, j) = (a, b);
    }
    out
}

/// The reading of words `range` of `candidate`.
fn reading_of(candidate: &Candidate, range: std::ops::Range<usize>) -> String {
    candidate.segments[range]
        .iter()
        .map(|segment| segment.reading.as_str())
        .collect()
}

/// The text of words `range` of `candidate`.
fn text_of_words(candidate: &Candidate, range: std::ops::Range<usize>) -> String {
    candidate.segments[range]
        .iter()
        .map(|segment| segment.surface.as_str())
        .collect()
}

/// The doubts of the final draft, from the objections `known` to hold for
/// it: see [`Verified::doubts`]. Only objections before `confirmed` and
/// not before `locked` count.
fn doubts<L: Lattice + ?Sized>(
    lattice: &mut L,
    options: &VerifyOptions,
    draft: &Candidate,
    known: &[Disagreement],
    locked: usize,
    confirmed: usize,
) -> Vec<Doubt> {
    let wanted = &options.doubts;
    let mut out: Vec<Doubt> = Vec::new();
    for objection in known {
        let at = objection.at;
        if at < locked
            || at >= confirmed
            || !draft.text.is_char_boundary(at)
            || objection.proposal.is_empty()
        {
            continue;
        }
        let kind = if objection.margin < options.min_margin {
            if objection.margin < wanted.near_tie {
                continue;
            }
            DoubtKind::NearTie
        } else {
            if !wanted.unresolved {
                continue;
            }
            DoubtKind::Unresolved
        };
        // What the user taught stands; it is not to be doubted either.
        if word_at(draft, at).is_some_and(|word| lattice.taught(&word.reading, &word.surface) < 0) {
            continue;
        }
        let mut constraint = draft.text[..at].to_string();
        constraint.push_str(&objection.proposal);
        let cuts_a_word =
            is_digit_at(&objection.proposal, 0) && !begins_word_or_continues_number(draft, at);
        let other = lattice
            .constrained(&constraint)
            .filter(|candidate| !(cuts_a_word && spells_number_at(candidate, at)));
        let (words, alternative) = match &other {
            Some(other) => {
                if options.refuse_corrected
                    && word_at(other, at)
                        .is_some_and(|word| lattice.taught(&word.reading, &word.surface) > 0)
                {
                    continue;
                }
                match differing_stretch(draft, other, at) {
                    Some((words, text)) => (words, Some(text)),
                    // The best path that follows the model writes this
                    // part as the draft does: nothing to doubt here.
                    None => continue,
                }
            }
            None => {
                let index = boundaries(draft)
                    .iter()
                    .rposition(|&(_, bytes)| bytes <= at)
                    .unwrap_or(0);
                if index >= draft.segments.len() {
                    continue;
                }
                (index..index + 1, None)
            }
        };
        let spelling = alternative.as_ref().is_some_and(|alternative| {
            let reading = reading_of(draft, words.clone());
            let kana = |text: &str| tsubame_core::kana::to_hiragana(text) == reading;
            kana(&text_of_words(draft, words.clone())) != kana(alternative)
        });
        if spelling && !wanted.spelling {
            continue;
        }
        let doubt = Doubt {
            at,
            proposal: objection.proposal.clone(),
            margin: objection.margin,
            kind,
            spelling,
            mark: tsubame_core::live::Doubt { words, alternative },
        };
        // One doubt per stretch: the surer objection of two that overlap.
        match out.last_mut() {
            Some(last) if last.mark.words.end > doubt.mark.words.start => {
                if doubt.margin > last.margin {
                    *last = doubt;
                }
            }
            _ => out.push(doubt),
        }
    }
    out
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('０'..='９').contains(&c)
}

/// Whether the character of `text` at byte `at` is a digit.
fn is_digit_at(text: &str, at: usize) -> bool {
    text.get(at..)
        .and_then(|rest| rest.chars().next())
        .is_some_and(is_digit)
}

/// Where the number that `at` cuts through ends in `text`: `at` itself
/// unless the character before it and the one after it are both digits.
fn digits_end(text: &str, at: usize) -> usize {
    if !text[..at].chars().next_back().is_some_and(is_digit) {
        return at;
    }
    text[at..]
        .char_indices()
        .find(|&(_, c)| !is_digit(c))
        .map_or(text.len(), |(offset, _)| at + offset)
}

/// Whether the word of `candidate` at byte `at` of its text is a number in
/// digits that the reading spells out in kana.
fn spells_number_at(candidate: &Candidate, at: usize) -> bool {
    let mut start = 0;
    for segment in &candidate.segments {
        let end = start + segment.surface.len();
        if at < end {
            return segment.surface.chars().next().is_some_and(is_digit)
                && !segment.reading.chars().next().is_some_and(is_digit);
        }
        start = end;
    }
    false
}

/// Whether a word of `draft` begins at byte `at` of its text, or `at` is
/// inside a word that is digits only (a number the draft already has).
fn begins_word_or_continues_number(draft: &Candidate, at: usize) -> bool {
    let mut start = 0;
    for segment in &draft.segments {
        let end = start + segment.surface.len();
        if at == start {
            return true;
        }
        if at < end {
            return segment.surface.chars().all(is_digit);
        }
        start = end;
    }
    at == start
}

/// How a request ends when the scorer gave no answer, after `passes`
/// forward passes that did.
fn failure(error: ScoreError, passes: u32) -> Status {
    match error {
        ScoreError::Cancelled => Status::Cancelled,
        // What the earlier passes established stands.
        ScoreError::TimedOut if passes > 0 => Status::LimitReached,
        ScoreError::TimedOut => Status::TimedOut,
        ScoreError::TooLong => Status::Skipped,
        ScoreError::Backend(message) => Status::Failed(message),
    }
}

#[cfg(test)]
mod stretch_tests {
    use super::changed_stretches;
    use std::ops::Range;
    use tsubame_core::{Candidate, Segment};

    /// A candidate of "reading/surface" words.
    fn candidate(words: &[&str]) -> Candidate {
        let segments: Vec<Segment> = words
            .iter()
            .map(|word| {
                let (reading, surface) = word.split_once('/').unwrap();
                Segment {
                    reading: reading.to_string(),
                    surface: surface.to_string(),
                    known: true,
                }
            })
            .collect();
        Candidate {
            text: segments.iter().map(|s| s.surface.as_str()).collect(),
            cost: 0,
            segments,
        }
    }

    #[test]
    fn a_stretch_runs_from_one_shared_boundary_to_the_next() {
        let base = candidate(&["きしゃ/記者", "の/の", "きしゃ/記者", "が/が"]);
        // 汽車の and 汽車が: the same boundaries, two stretches.
        let result = candidate(&["きしゃ/汽車", "の/の", "きしゃ/汽車", "が/が"]);
        assert_eq!(
            changed_stretches(&base, &result, 0, usize::MAX),
            [0..1, 2..3]
        );
        // Words split otherwise form one stretch, written the same or not.
        let base = candidate(&["きょうは/今日は", "いい/いい", "てんき/天気"]);
        let same = candidate(&["きょう/今日", "は/は", "いい/いい", "てんき/天気"]);
        assert!(changed_stretches(&base, &same, 0, usize::MAX).is_empty());
        let other = candidate(&["きょう/京", "は/は", "いいてんき/良い天気"]);
        assert_eq!(
            changed_stretches(&base, &other, 0, usize::MAX),
            [0..2, 2..3]
        );
        // Nothing past what was read, nothing that ends in the locked text.
        let result = candidate(&["きしゃ/汽車", "の/の", "きしゃ/汽車", "が/が"]);
        let base = candidate(&["きしゃ/記者", "の/の", "きしゃ/記者", "が/が"]);
        // (One stretch, as words 0 to 1: not a list of the words in it.)
        let one = |start, end| [Range { start, end }];
        assert_eq!(
            changed_stretches(&base, &result, 0, "汽車の汽".len()),
            one(0, 1)
        );
        assert_eq!(
            changed_stretches(&base, &result, "汽車".len(), usize::MAX),
            one(2, 3)
        );
        // Not one reading: nothing.
        let short = candidate(&["きしゃ/汽車"]);
        assert!(changed_stretches(&base, &short, 0, usize::MAX).is_empty());
    }
}
