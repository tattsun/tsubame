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
//! * an objection to a word of the draft that the user has chosen before is
//!   acted on only above [`VerifyOptions::taught_margin`] (by default,
//!   never);
//! * a constraint whose word the user has corrected away from is not
//!   applied ([`VerifyOptions::refuse_corrected`]).
//!
//! A third rule carries the user's way of writing over to the words they
//! never corrected. The dictionary lane derives *writing habits* from the
//! lessons (`tsubame_core::user::habits`: this user writes formal nouns in
//! kana, say). An objection whose only effect is to write a word of the
//! draft the other way, kana for kanji or the reverse, against such a habit
//! (`とき` → `時` for a user who writes `とき`, `こと`, `ため` in kana) is acted on
//! only above [`VerifyOptions::habit_margin`]. It is asked of the lattice
//! through [`Lattice::habit`].

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tsubame_core::live::Verification;
use tsubame_core::{Candidate, Dictionary, Entry, Rewriter, Session};

use crate::admit::{self, Admission};
use crate::scorer::{Disagreement, ScoreError, ScoreRequest, Scorer, Usage};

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
    /// 0 acts on every disagreement, as Zenzai does. Most near-ties are two
    /// spellings of the same word (`時`/`とき`), where changing the draft
    /// gains nothing on average and disturbs the display. On the KNB dev set
    /// values from 0 to 2 gave the same accuracy within noise, while the
    /// number of drafts that were right and became wrong fell with each
    /// step; 1 is the default for that reason. See docs/architecture.md
    /// ("Near-ties are left alone") and docs/benchmarks.md.
    pub min_margin: f32,
    /// Start from the confirmed part of the previous result when the new
    /// reading continues the previous one.
    pub carry: bool,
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
    /// The margin an objection needs when all it changes is the spelling of
    /// one word of the draft, kana for kanji or the reverse, against the
    /// user's writing habit for words of its kind (see the module
    /// documentation), instead of `min_margin`. Infinite: never. Equal to
    /// `min_margin`: no special treatment.
    pub habit_margin: f32,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        VerifyOptions {
            inference_limit: 8,
            time_budget: None,
            min_margin: 1.0,
            carry: true,
            rollback: true,
            settled_kana: 12,
            admission: Admission::default(),
            taught_margin: f32::INFINITY,
            refuse_corrected: true,
            habit_margin: f32::INFINITY,
        }
    }
}

/// A request to verify the conversion of a reading.
///
/// Plain data. `revision` is chosen by the caller and only echoed: the
/// intended use is a counter that the frontend bumps whenever the reading or
/// the context changes, so that a result can be matched to what is on screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VerifyRequest {
    pub revision: u64,
    /// Raw text before the cursor. Only the model uses it.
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
}

/// How a verification ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The model agrees with the whole result.
    Agreed,
    /// The model agrees with the result except where it wanted something the
    /// lattice cannot produce (and that was not admitted), or something the
    /// user has taught otherwise.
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
    /// taught otherwise, or writes words of that kind otherwise.
    pub kept: u32,
    pub usage: Usage,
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

    /// How much the user's writing habits prefer writing `reading` as
    /// `from` over writing it as `to`, in cost units: positive if the change
    /// goes against a habit, negative if it follows one, zero if no habit
    /// has a say (always for a reading the user taught something about).
    fn habit(&mut self, _reading: &str, _from: &str, _to: &str) -> i32 {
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

    fn habit(&mut self, reading: &str, from: &str, to: &str) -> i32 {
        self.user_data()
            .map_or(0, |user| user.habit(reading, from, to))
    }
}

/// The word of `candidate` that byte `at` of its text lies in.
fn word_at(candidate: &Candidate, at: usize) -> Option<&tsubame_core::Segment> {
    word_and_reading_at(candidate, at).map(|(word, _)| word)
}

/// The word of `candidate` that byte `at` of its text lies in, and the
/// characters of reading before it.
fn word_and_reading_at(
    candidate: &Candidate,
    at: usize,
) -> Option<(&tsubame_core::Segment, usize)> {
    let (mut end, mut reading) = (0, 0);
    for segment in &candidate.segments {
        end += segment.surface.len();
        if end > at {
            return Some((segment, reading));
        }
        reading += segment.reading.chars().count();
    }
    None
}

/// The word that `found` writes another way than `draft` at byte `at`: the
/// draft's word there and `found`'s, if they cover the same stretch of the
/// reading and differ only in how they are written.
fn respelled<'a>(
    draft: &'a Candidate,
    found: &'a Candidate,
    at: usize,
) -> Option<(&'a tsubame_core::Segment, &'a tsubame_core::Segment)> {
    let (before, start) = word_and_reading_at(draft, at)?;
    let (after, found_start) = word_and_reading_at(found, at)?;
    (start == found_start && before.reading == after.reading && before.surface != after.surface)
        .then_some((before, after))
}

/// What the previous request established, to start the next one from.
#[derive(Debug, Clone)]
struct Carry {
    left_context: String,
    reading: Vec<char>,
    candidate: Candidate,
    confirmed: usize,
    /// Constraints that led nowhere and will keep doing so; see
    /// [`Verifier::verify`].
    rejected: HashSet<String>,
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
    confirmed_before: usize,
    /// Where in `before` the model disagreed.
    at: usize,
    constraint: String,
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
    clock: Clock,
}

impl<S: Scorer> Verifier<S> {
    pub fn new(dict: Arc<Dictionary>, scorer: S, options: VerifyOptions) -> Self {
        Verifier {
            session: Session::new(dict),
            scorer,
            options,
            carry: None,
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
        run(
            &mut self.session,
            &mut self.scorer,
            &self.options,
            &self.clock,
            &mut self.carry,
            request,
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
        run(
            lattice,
            &mut self.scorer,
            &self.options,
            &self.clock,
            &mut self.carry,
            request,
        )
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
    let common = carry
        .reading
        .iter()
        .zip(reading.chars())
        .take_while(|(a, b)| **a == *b)
        .count();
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

/// One request: the loop described at the top of this module.
fn run<L: Lattice + ?Sized, S: Scorer>(
    lattice: &mut L,
    scorer: &mut S,
    options: &VerifyOptions,
    clock: &Clock,
    carry_slot: &mut Option<Carry>,
    request: &VerifyRequest,
) -> Verified {
    let started = clock.now();
    let time_budget = request.time_budget.or(options.time_budget);
    let sync_draft = lattice.best();
    let mut result = Verified {
        revision: request.revision,
        reading: request.reading.clone(),
        draft: sync_draft
            .as_ref()
            .map_or(String::new(), |c| c.text.clone()),
        candidate: None,
        status: Status::Skipped,
        confirmed: 0,
        admitted: Vec::new(),
        passes: 0,
        kept: 0,
        usage: Usage::default(),
    };
    let Some(sync_draft) = sync_draft else {
        *carry_slot = None;
        return result;
    };

    // Start from what the previous request established, unless that
    // contradicts what is locked: then from the locked text alone.
    let carried = carried_prefix(carry_slot, options, &request.left_context, &request.reading);
    let start = if carried.starts_with(&request.locked) {
        carried
    } else {
        request.locked.clone()
    };
    let mut locked = request.locked.len();
    let mut draft = None;
    if !start.is_empty() {
        draft = lattice.constrained(&start);
    }
    if draft.is_none() && locked > 0 && start != request.locked {
        draft = lattice.constrained(&request.locked);
    }
    let mut draft = draft.unwrap_or_else(|| {
        // Nothing starts with what was carried or locked.
        locked = 0;
        sync_draft
    });
    if !draft.text.starts_with(&request.locked) {
        locked = 0;
    }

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
    let mut unresolved = false;

    'passes: loop {
        let disagreements = match pending.take() {
            Some(remaining) => remaining,
            None => {
                // A pass expected to end after the budget would only be
                // abandoned unfinished: it is not started.
                let out_of_time = time_budget.is_some_and(|budget| {
                    result.passes > 0
                        && clock
                            .now()
                            .saturating_sub(started)
                            .saturating_add(scorer.expected_pass().unwrap_or_default())
                            >= budget
                });
                if result.passes as usize >= limit || out_of_time {
                    break;
                }
                match scorer.score(&ScoreRequest {
                    left_context: request.left_context.clone(),
                    reading: request.reading.clone(),
                    draft: draft.text.clone(),
                }) {
                    Ok(score) => {
                        result.passes += 1;
                        result.usage.add(score.usage);
                        score.disagreements
                    }
                    Err(error) => {
                        status = failure(error, result.passes);
                        break;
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
            // The user chose this word before: leave it, unless the model
            // is surer than `taught_margin` asks.
            if disagreement.margin < options.taught_margin
                && word_at(&draft, disagreement.at)
                    .is_some_and(|word| lattice.taught(&word.reading, &word.surface) < 0)
            {
                result.kept += 1;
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
            // All it changes is how one word is written, and the user's
            // habit for words of its kind is the draft's way: leave it,
            // unless the model is surer than `habit_margin` asks.
            if disagreement.margin < options.habit_margin
                && let Some((before, after)) = found
                    .as_ref()
                    .and_then(|candidate| respelled(&draft, candidate, disagreement.at))
                && lattice.habit(&before.reading, &before.surface, &after.surface) > 0
            {
                result.kept += 1;
                unresolved = true;
                rejected.insert(constraint);
                continue;
            }
            if let Some(candidate) = found {
                steps.push(Step {
                    before: std::mem::replace(&mut draft, candidate),
                    remaining: disagreements[index + 1..].to_vec(),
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
                match admit::try_admit(
                    &options.admission,
                    &mut *lattice,
                    &mut *scorer,
                    request,
                    admit::Objection {
                        draft: &target.0,
                        at: target.1,
                        proposal: &proposal,
                    },
                    &mut result.usage,
                ) {
                    Ok(Some(admission)) => {
                        steps.clear();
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

    // Admitted words stay only if they are still in the final text.
    admitted.retain(|word| draft.text.contains(&word.surface));
    if lattice.is_stale() {
        status = Status::Cancelled;
    }
    *carry_slot = match status {
        Status::Agreed | Status::Unresolved | Status::LimitReached => Some(Carry {
            left_context: request.left_context.clone(),
            reading: request.reading.chars().collect(),
            candidate: draft.clone(),
            confirmed,
            rejected: settled,
        }),
        // Keep what an interrupted request had to start from.
        Status::Cancelled | Status::TimedOut => carry_slot.take(),
        Status::Skipped | Status::Failed(_) => None,
    };
    result.candidate = Some(draft);
    result.status = status;
    result.confirmed = confirmed;
    result.admitted = admitted;
    result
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
