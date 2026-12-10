//! Simulation of live conversion: what a typist would see, key by key, under
//! a display policy ([`tsubame_core::live`]).
//!
//! Every benchmark sentence is typed in romaji at a given pace, on a
//! virtual clock. The dictionary lane answers each key at once; the model's
//! answers are real but its speed is a parameter ([`super::simmodel`]); the
//! policy decides what is displayed. From the sequence of displays the
//! simulation measures what the experience is made of:
//!
//! * **Rewrites**: how often text that was already shown *converted* is
//!   replaced by other text, how far back from the cursor, and whether it
//!   happens on a key or between keys. Kana turning into its conversion for
//!   the first time is counted separately: it is the conversion the user
//!   asked for, not a correction.
//! * **Waiting**: for the characters that need converting, how long after
//!   being typed they first appear converted, and how long until they show
//!   the form they end up in.
//! * **Wrong text on screen**: the share of the time a character is shown
//!   wrong, and how much of that is later corrected (the rest is what the
//!   engine gets wrong anyway).
//! * **The result**: whether the text is right when Enter follows the last
//!   key at once (as displayed at that moment, and as the policy would
//!   convert it if Enter means "convert what is left and commit"), and once
//!   everything has settled; how often Enter would commit text the typist
//!   had not seen yet; and whether the settled text is what the engine
//!   produces when given the whole sentence at once.
//!
//! "Right" is judged against the benchmark's reference, word by word along
//! the reference's path through the lattice, so a sentence whose reference
//! the lattice cannot write is left out of the time-based measures.
//!
//! `docs/live-conversion.md` defines the measures precisely and says what
//! this simulation cannot show.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use super::Item;
use super::accuracy::edit_distance;
use super::simmodel::{Cost, SimScorer, VirtualTime};
use super::stats::Rng;
use tsubame_core::live::{Config, Live, Order, Piece, State};
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::{Composer, Dictionary, RomajiTable, Session};
use tsubame_neural::{Scorer, Status, Verified, Verifier, VerifyRequest};

/// A rewrite that starts this many displayed characters or more behind the
/// cursor counts as far.
pub const FAR: u64 = 10;

/// What one forward pass costs at model speed 1, in milliseconds: a fixed
/// part and a part per token that the key-value cache does not already hold.
/// Fitted to the 3,913 calls of the typing benchmark on a GitHub-hosted
/// runner (AMD EPYC 7763, 4 logical cores, no GPU; other runners have been
/// up to 1.6 times faster). `bench typing --neural` prints the same fit for
/// the machine it runs on.
pub const REFERENCE_PASS_MS: f64 = 11.8;
/// See [`REFERENCE_PASS_MS`].
pub const REFERENCE_TOKEN_MS: f64 = 0.98;

/// How the simulated typist spaces their keys.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    /// One key every so often.
    Even(Duration),
    /// Runs of quick keys (70 to 130 ms apart) with a pause of 0.4 to 0.9 s
    /// after punctuation and, three times in ten, 0.3 to 0.7 s after a kana
    /// that can be a particle. Drawn from a fixed seed per sentence.
    Bursty,
}

impl Pace {
    pub fn parse(text: &str) -> Result<Pace, String> {
        if text == "bursty" {
            return Ok(Pace::Bursty);
        }
        text.parse::<u64>()
            .ok()
            .filter(|ms| *ms > 0)
            .map(|ms| Pace::Even(Duration::from_millis(ms)))
            .ok_or_else(|| format!("`{text}` is not a pace: milliseconds per key, or `bursty`"))
    }

    pub fn label(&self) -> String {
        match self {
            Pace::Even(interval) => format!("{} ms per key", interval.as_millis()),
            Pace::Bursty => "bursts and pauses".to_string(),
        }
    }

    /// The time after the last key at which a typist who does not wait
    /// would press Enter.
    fn nominal(&self) -> Duration {
        match self {
            Pace::Even(interval) => *interval,
            Pace::Bursty => Duration::from_millis(100),
        }
    }
}

/// How fast the simulated model is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speed {
    /// There is no model: the dictionary lane alone.
    NoModel,
    /// The reference cost times this factor; 0 is a model that answers
    /// instantly.
    Times(f64),
}

impl Speed {
    pub fn parse(text: &str) -> Result<Speed, String> {
        match text {
            "none" => Ok(Speed::NoModel),
            "instant" => Ok(Speed::Times(0.0)),
            other => other
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && *x >= 0.0)
                .map(Speed::Times)
                .ok_or_else(|| {
                    format!(
                        "`{text}` is not a model speed: a factor on the reference cost \
                         (1, 2.5, …), `instant` or `none`"
                    )
                }),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Speed::NoModel => "no model".to_string(),
            Speed::Times(x) if *x == 0.0 => "instant model".to_string(),
            Speed::Times(x) => format!("model cost x{x}"),
        }
    }
}

/// One simulated condition.
#[derive(Debug, Clone)]
pub struct Scenario {
    pub label: String,
    pub config: Config,
    pub pace: Pace,
    pub speed: Speed,
}

/// The model of a simulation: a verifier over a remembered, virtually timed
/// scorer.
pub struct Model<S> {
    pub verifier: Verifier<SimScorer<S>>,
    pub time: VirtualTime,
    /// What a forward pass costs at speed 1.
    pub reference: Cost,
    /// The whole-sentence result per item, once computed.
    offline: HashMap<usize, String>,
}

impl<S> std::fmt::Debug for Model<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Model")
            .field("reference", &self.reference)
            .finish_non_exhaustive()
    }
}

impl<S: Scorer> Model<S> {
    pub fn new(verifier: Verifier<SimScorer<S>>, time: VirtualTime, reference: Cost) -> Self {
        Model {
            verifier,
            time,
            reference,
            offline: HashMap::new(),
        }
    }

    /// What the engine makes of the whole sentence, given all at once and
    /// all the time it wants.
    fn offline(&mut self, index: usize, item: &Item) -> String {
        if let Some(text) = self.offline.get(&index) {
            return text.clone();
        }
        self.verifier.reset();
        let scorer = self.verifier.scorer_mut();
        scorer.forget_prompt();
        scorer.set_cost(Some(Cost::FREE));
        scorer.interrupt_at(Duration::MAX);
        let verified = self.verifier.verify(&VerifyRequest {
            revision: 0,
            left_context: item.context.clone(),
            reading: item.reading.clone(),
            ..VerifyRequest::default()
        });
        self.verifier.reset();
        let text = verified.text().to_string();
        self.offline.insert(index, text.clone());
        text
    }
}

/// The keys of one sentence and what the composer holds after each.
#[derive(Debug, Clone)]
struct Script {
    keys: Vec<char>,
    /// Whether the key changed the kana (as opposed to only the pending
    /// romaji).
    changes: Vec<bool>,
    /// The last kana after the key, if the key completed one.
    completed: Vec<Option<char>>,
}

impl Script {
    fn new(table: &Arc<RomajiTable>, reading: &str) -> Script {
        let keys: Vec<char> = kana_to_romaji(table, reading).chars().collect();
        let mut composer = Composer::with_table(Arc::clone(table));
        let mut changes = Vec::with_capacity(keys.len());
        let mut completed = Vec::with_capacity(keys.len());
        let mut previous = String::new();
        for &key in &keys {
            composer.push(key);
            let kana = composer.kana();
            let changed = kana != previous;
            changes.push(changed);
            completed.push(if changed && composer.pending().is_empty() {
                kana.chars().last()
            } else {
                None
            });
            previous = kana.to_string();
        }
        Script {
            keys,
            changes,
            completed,
        }
    }

    /// When each key is pressed.
    fn times(&self, pace: Pace, seed: u64) -> Vec<Duration> {
        let mut rng = Rng::new(seed);
        let mut at = Duration::ZERO;
        let mut times = Vec::with_capacity(self.keys.len());
        for index in 0..self.keys.len() {
            let gap = match pace {
                Pace::Even(interval) => interval,
                Pace::Bursty => {
                    let mut gap = 70 + rng.below(61) as u64;
                    match index.checked_sub(1).and_then(|i| self.completed[i]) {
                        Some('、' | '。' | '!' | '?') => gap += 400 + rng.below(501) as u64,
                        Some('は' | 'が' | 'を' | 'に' | 'で' | 'と' | 'も')
                            if rng.below(10) < 3 =>
                        {
                            gap += 300 + rng.below(401) as u64;
                        }
                        _ => {}
                    }
                    Duration::from_millis(gap)
                }
            };
            at += gap;
            times.push(at);
        }
        times
    }
}

/// One display, and when it appeared.
#[derive(Debug, Clone)]
struct Frame {
    at: Duration,
    /// Kana typed so far.
    n: usize,
    pieces: Vec<Piece>,
    /// Caused by a key, as opposed to a result or a timer.
    key: bool,
}

fn shown_text(pieces: &[Piece]) -> String {
    pieces.iter().map(|piece| piece.text.as_str()).collect()
}

fn is_kana(piece: &Piece) -> bool {
    piece.text == piece.reading
}

/// What the lane did during a run.
#[derive(Debug, Default, Clone)]
struct LaneStats {
    requests: usize,
    completed: usize,
    cancelled: usize,
    /// Results that arrived for a reading that had changed since.
    stale: usize,
    busy: Duration,
    passes: u64,
    /// Key to the result for that key's reading, where one arrived in time.
    latency: Vec<u64>,
    /// Kana-changing keys.
    changes: usize,
}

/// The lane of one sentence, on the virtual clock.
struct Lane<'a, S> {
    model: &'a mut Model<S>,
    cost: Cost,
    interrupt: bool,
    /// When the kana changes, ascending.
    change_times: Vec<Duration>,
    running: Option<(Duration, Verified)>,
    queued: Option<VerifyRequest>,
    stats: LaneStats,
}

impl<S: Scorer> Lane<'_, S> {
    fn submit(&mut self, now: Duration, order: Order, context: &str, reading: &str) {
        let request = VerifyRequest {
            revision: order.revision,
            left_context: context.to_string(),
            reading: reading.to_string(),
            locked: order.locked,
            time_budget: order.budget,
        };
        self.stats.requests += 1;
        if self.running.is_some() {
            // Without interruption the newest request waits its turn. With
            // it, a running request was already cut short at this moment
            // when it started (the key times are known in advance).
            self.queued = Some(request);
        } else {
            self.start(now, request);
        }
    }

    fn start(&mut self, now: Duration, request: VerifyRequest) {
        self.model.time.set(now);
        let cancel = if self.interrupt {
            self.change_times
                .iter()
                .copied()
                .find(|at| *at > now)
                .unwrap_or(Duration::MAX)
        } else {
            Duration::MAX
        };
        let scorer = self.model.verifier.scorer_mut();
        scorer.set_cost(Some(self.cost));
        scorer.interrupt_at(cancel);
        let verified = self.model.verifier.verify(&request);
        let finish = self.model.time.now();
        self.stats.busy += finish.saturating_sub(now);
        self.stats.passes += u64::from(verified.passes);
        if verified.status == Status::Cancelled {
            self.stats.cancelled += 1;
        } else {
            self.running = Some((finish, verified));
        }
    }
}

/// The composition at the moment a typist who does not wait presses Enter.
#[derive(Debug, Clone, Default)]
struct AtEnter {
    /// What is displayed.
    displayed: String,
    /// What [`Live::flush`] would display: the words still in kana
    /// converted as planned.
    planned: String,
}

/// Types one sentence under `scenario` and returns every display, and the
/// composition at `enter_at`.
#[allow(clippy::too_many_arguments)]
fn type_sentence<S: Scorer>(
    dict: &Arc<Dictionary>,
    table: &Arc<RomajiTable>,
    item: &Item,
    script: &Script,
    times: &[Duration],
    enter_at: Duration,
    scenario: &Scenario,
    model: Option<&mut Model<S>>,
) -> (Vec<Frame>, AtEnter, LaneStats) {
    let mut session = Session::new(Arc::clone(dict));
    let mut live = Live::new(scenario.config.clone(), model.is_some());
    let mut composer = Composer::with_table(Arc::clone(table));
    let mut lane = model.map(|model| {
        model.verifier.reset();
        model.verifier.scorer_mut().forget_prompt();
        let cost = match scenario.speed {
            Speed::Times(factor) => model.reference.scaled(factor),
            Speed::NoModel => Cost::FREE,
        };
        Lane {
            model,
            cost,
            interrupt: scenario.config.interrupt,
            change_times: times
                .iter()
                .zip(&script.changes)
                .filter(|(_, changed)| **changed)
                .map(|(at, _)| *at)
                .collect(),
            running: None,
            queued: None,
            stats: LaneStats::default(),
        }
    });

    let mut frames: Vec<Frame> = Vec::new();
    let mut kana = String::new();
    let mut revision = 0u64;
    let mut changed_at = Duration::ZERO;
    let mut wake: Option<Duration> = None;
    let mut next_key = 0;
    let last_key = times.last().copied().unwrap_or_default();
    // Long enough for any model speed that is still worth simulating.
    let give_up = last_key + Duration::from_secs(120);
    let mut at_enter: Option<AtEnter> = None;
    let look = |live: &Live| AtEnter {
        displayed: live.text(),
        planned: live.planned_text(),
    };

    loop {
        let key_at = times.get(next_key).copied();
        let result_at = lane
            .as_ref()
            .and_then(|lane| lane.running.as_ref().map(|(at, _)| *at));
        let earliest = [result_at, wake, key_at].into_iter().flatten().min();
        if at_enter.is_none() && earliest.is_none_or(|now| now > enter_at) {
            at_enter = Some(look(&live));
        }
        let Some(now) = earliest else { break };
        if now > give_up {
            break;
        }

        if result_at == Some(now) {
            let lane = lane.as_mut().expect("a result needs a lane");
            let (_, verified) = lane.running.take().expect("checked above");
            lane.stats.completed += 1;
            if verified.revision == revision {
                lane.stats
                    .latency
                    .push(now.saturating_sub(changed_at).as_nanos() as u64);
            } else {
                lane.stats.stale += 1;
            }
            verified.admit_into(&mut session);
            if let Some(verification) = verified.verification() {
                let step = live.verified(now, &mut session, &verification);
                wake = step.wake;
                frames.push(Frame {
                    at: now,
                    n: kana.chars().count(),
                    pieces: live.pieces(),
                    key: false,
                });
                if let Some(order) = step.verify {
                    lane.submit(now, order, &item.context, &kana);
                }
            }
            if lane.running.is_none()
                && let Some(request) = lane.queued.take()
            {
                lane.start(now, request);
            }
        } else if wake == Some(now) {
            let step = live.tick(now, &mut session);
            wake = step.wake.filter(|at| *at > now);
            frames.push(Frame {
                at: now,
                n: kana.chars().count(),
                pieces: live.pieces(),
                key: false,
            });
        } else {
            composer.push(script.keys[next_key]);
            next_key += 1;
            if composer.kana() != kana {
                kana = composer.kana().to_string();
                revision += 1;
                changed_at = now;
                session.set_reading(&kana);
                if let Some(lane) = lane.as_mut() {
                    lane.stats.changes += 1;
                }
            }
            let step = live.typed(now, &mut session, revision, composer.pending());
            wake = step.wake;
            frames.push(Frame {
                at: now,
                n: kana.chars().count(),
                pieces: live.pieces(),
                key: true,
            });
            if let (Some(order), Some(lane)) = (step.verify, lane.as_mut()) {
                lane.submit(now, order, &item.context, &kana);
            }
        }
    }
    (
        frames,
        at_enter.unwrap_or_else(|| look(&live)),
        lane.map(|lane| lane.stats).unwrap_or_default(),
    )
}

/// The reference text laid along the reading: where its words begin, in
/// characters of the reading and bytes of the text.
#[derive(Debug, Clone)]
struct Reference {
    text: String,
    bounds: Vec<(usize, usize)>,
    /// Per character of the reading: the reference writes it as something
    /// other than the kana typed.
    needs_converting: Vec<bool>,
}

impl Reference {
    /// The first of `expected` (after `prefer`, if it is one of them) that
    /// the lattice can write.
    fn find(
        session: &mut Session,
        reading: &str,
        expected: &[String],
        prefer: &str,
    ) -> Option<Reference> {
        session.set_reading(reading);
        let order = expected
            .iter()
            .filter(|text| *text == prefer)
            .chain(expected.iter().filter(|text| *text != prefer));
        for text in order {
            let Some(path) = session.candidates_with_prefix(text, 1).pop() else {
                continue;
            };
            if path.text != *text {
                continue;
            }
            let mut bounds = vec![(0, 0)];
            let mut needs_converting = Vec::new();
            let (mut at, mut bytes) = (0, 0);
            for segment in &path.segments {
                let chars = segment.reading.chars().count();
                at += chars;
                bytes += segment.surface.len();
                bounds.push((at, bytes));
                needs_converting.extend(std::iter::repeat_n(
                    segment.surface != segment.reading,
                    chars,
                ));
            }
            return Some(Reference {
                text: text.clone(),
                bounds,
                needs_converting,
            });
        }
        None
    }

    fn text_at(&self, reading: usize) -> Option<usize> {
        self.bounds
            .binary_search_by_key(&reading, |(at, _)| *at)
            .ok()
            .map(|index| self.bounds[index].1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Displayed as the reference writes it.
    Right,
    /// Still kana, where the reference writes something else.
    Waiting,
    /// Displayed as something the reference does not write.
    Wrong,
}

/// Judges every typed character of a display against the reference.
fn classify(pieces: &[Piece], reference: &Reference) -> Vec<Class> {
    let mut classes = Vec::new();
    let mut index = 0;
    while index < pieces.len() {
        // Group the displayed words up to the next point where the
        // reference has a word boundary too.
        let start = pieces[index].start;
        let mut end = index;
        let mut shown = String::new();
        loop {
            shown.push_str(&pieces[end].text);
            end += 1;
            if end == pieces.len() || reference.text_at(pieces[end - 1].end).is_some() {
                break;
            }
        }
        let right = match (
            reference.text_at(start),
            reference.text_at(pieces[end - 1].end),
        ) {
            (Some(from), Some(to)) => reference.text.get(from..to) == Some(shown.as_str()),
            // The last word is not typed to its end yet: right so far if
            // the reference goes on like this.
            (Some(from), None) => reference
                .text
                .get(from..)
                .is_some_and(|rest| rest.starts_with(&shown)),
            _ => false,
        };
        for piece in &pieces[index..end] {
            let class = if right {
                Class::Right
            } else if is_kana(piece) {
                Class::Waiting
            } else {
                Class::Wrong
            };
            classes.extend(std::iter::repeat_n(class, piece.end - piece.start));
        }
        index = end;
    }
    classes
}

/// Everything measured over the sentences of one scenario.
#[derive(Debug, Default, Clone)]
pub struct Totals {
    pub sentences: usize,
    pub keys: usize,
    pub kana: usize,
    /// Converted text replaced by other text: on a key, and between keys.
    pub rewrites_on_key: usize,
    pub rewrites_between: usize,
    /// Displayed characters from the first replaced one to the cursor.
    pub rewrite_reach: Vec<u64>,
    pub rewrite_edits: u64,
    pub far_rewrites: usize,
    /// Kana replaced by its conversion.
    pub conversions: usize,
    pub conversion_reach: Vec<u64>,
    /// Converted text that went back to kana. The policy promises none.
    pub reverted: usize,
    /// Sentences whose reference could be laid along the reading.
    pub aligned: usize,
    /// Character-seconds on screen while typing, and of those wrong, wrong
    /// but right in the end, and waiting in kana.
    pub char_time: f64,
    pub wrong_time: f64,
    pub corrected_time: f64,
    pub waiting_time: f64,
    /// Per character that needs converting: nanoseconds from typing it to
    /// its first converted display, and to the display it ends in when that
    /// is right.
    pub first_shown: Vec<u64>,
    pub never_shown: usize,
    pub final_form: Vec<u64>,
    pub never_right: usize,
    /// Sentences right when Enter follows the last key: as displayed at
    /// that moment, and with what is still kana converted as planned.
    pub correct_displayed: usize,
    pub correct_at_enter: usize,
    /// Sentences in which that Enter converts something the typist has not
    /// seen converted.
    pub unseen_at_enter: usize,
    /// Sentences right once everything has settled.
    pub correct_settled: usize,
    /// Sentences whose settled text is the whole-sentence result.
    pub same_as_offline: usize,
    pub offline_correct: usize,
    pub has_offline: bool,
    lane: LaneStats,
    pub typing_time: Duration,
}

impl Totals {
    fn add_lane(&mut self, stats: &LaneStats) {
        self.lane.requests += stats.requests;
        self.lane.completed += stats.completed;
        self.lane.cancelled += stats.cancelled;
        self.lane.stale += stats.stale;
        self.lane.busy += stats.busy;
        self.lane.passes += stats.passes;
        self.lane.latency.extend(&stats.latency);
        self.lane.changes += stats.changes;
    }

    pub fn rewrites(&self) -> usize {
        self.rewrites_on_key + self.rewrites_between
    }
}

/// Measures the displays of one sentence.
fn measure(
    frames: &[Frame],
    reference: Option<&Reference>,
    item: &Item,
    enter_at: Duration,
    at_enter: &AtEnter,
    offline: Option<&str>,
    totals: &mut Totals,
) {
    totals.sentences += 1;
    let Some(last) = frames.last() else { return };
    totals.kana += last.n;

    // Rewrites and conversions, from one display to the next.
    for pair in frames.windows(2) {
        let (old, new) = (&pair[0], &pair[1]);
        let surviving = old.n.min(new.n);
        let old_pieces: Vec<&Piece> = old.pieces.iter().filter(|p| p.end <= surviving).collect();
        let old_text: String = old_pieces.iter().map(|p| p.text.as_str()).collect();
        let new_text = shown_text(&new.pieces);
        let kept = old_text
            .chars()
            .zip(new_text.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let reach = old_text.chars().count() - kept;
        if reach == 0 {
            continue;
        }
        // The displayed words from the first changed character on.
        let mut seen = 0;
        let touched: Vec<&&Piece> = old_pieces
            .iter()
            .filter(|piece| {
                seen += piece.text.chars().count();
                seen > kept
            })
            .collect();
        if touched.iter().all(|piece| is_kana(piece)) {
            totals.conversions += 1;
            totals.conversion_reach.push(reach as u64);
            continue;
        }
        if new.key {
            totals.rewrites_on_key += 1;
        } else {
            totals.rewrites_between += 1;
        }
        totals.rewrite_reach.push(reach as u64);
        totals.far_rewrites += usize::from(reach as u64 >= FAR);
        let replaced: String = old_text.chars().skip(kept).collect();
        let replacement: String = new_text.chars().skip(kept).take(reach).collect();
        totals.rewrite_edits += edit_distance(&replaced, &replacement) as u64;
        // Did any of it go back to being unconverted? (A word the
        // dictionary writes in kana is a conversion like any other.)
        let now_kana: Vec<bool> = new
            .pieces
            .iter()
            .flat_map(|p| std::iter::repeat_n(p.state == State::Kana, p.end - p.start))
            .collect();
        totals.reverted += touched
            .iter()
            .filter(|piece| !is_kana(piece) && now_kana[piece.start..piece.end].iter().all(|k| *k))
            .count();
    }

    // The result.
    let settled = shown_text(&last.pieces);
    totals.correct_displayed += usize::from(item.expected.contains(&at_enter.displayed));
    totals.correct_at_enter += usize::from(item.expected.contains(&at_enter.planned));
    totals.unseen_at_enter += usize::from(at_enter.displayed != at_enter.planned);
    totals.correct_settled += usize::from(item.expected.contains(&settled));
    if let Some(offline) = offline {
        totals.has_offline = true;
        totals.same_as_offline += usize::from(settled == offline);
        totals.offline_correct += usize::from(item.expected.iter().any(|e| e == offline));
    }

    // What was on screen, judged against the reference.
    let Some(reference) = reference else { return };
    totals.aligned += 1;
    let first = frames[0].at;
    totals.typing_time += enter_at.saturating_sub(first);
    let final_classes = classify(&last.pieces, reference);
    // Per character: when it was typed, when it was first displayed
    // converted, and since when it has been right without interruption.
    let mut typed: Vec<Duration> = Vec::new();
    let mut shown_since: Vec<Option<Duration>> = Vec::new();
    let mut right_since: Vec<Option<Duration>> = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        let classes = classify(&frame.pieces, reference);
        typed.truncate(frame.n);
        shown_since.truncate(frame.n);
        right_since.truncate(frame.n);
        typed.resize(frame.n, frame.at);
        shown_since.resize(frame.n, None);
        right_since.resize(frame.n, None);
        for (at, class) in classes.iter().enumerate() {
            if *class != Class::Waiting && shown_since[at].is_none() {
                shown_since[at] = Some(frame.at);
            }
            match class {
                Class::Right => {
                    right_since[at].get_or_insert(frame.at);
                }
                _ => right_since[at] = None,
            }
        }
        // Time on screen counts while the typist is typing.
        let until = frames
            .get(index + 1)
            .map_or(enter_at, |next| next.at)
            .min(enter_at);
        let shown_for = until.saturating_sub(frame.at).as_secs_f64();
        if shown_for > 0.0 {
            for (at, class) in classes.iter().enumerate() {
                totals.char_time += shown_for;
                match class {
                    Class::Right => {}
                    Class::Waiting => totals.waiting_time += shown_for,
                    Class::Wrong => {
                        totals.wrong_time += shown_for;
                        if final_classes.get(at) == Some(&Class::Right) {
                            totals.corrected_time += shown_for;
                        }
                    }
                }
            }
        }
    }
    for at in 0..last.n.min(reference.needs_converting.len()) {
        if !reference.needs_converting[at] {
            continue;
        }
        match shown_since[at] {
            Some(since) => totals
                .first_shown
                .push(since.saturating_sub(typed[at]).as_nanos() as u64),
            None => totals.never_shown += 1,
        }
        match right_since[at] {
            Some(since) => totals
                .final_form
                .push(since.saturating_sub(typed[at]).as_nanos() as u64),
            None => totals.never_right += 1,
        }
    }
}

/// Runs one scenario over `items`.
pub fn run_scenario<S: Scorer>(
    dict: &Arc<Dictionary>,
    table: &Arc<RomajiTable>,
    items: &[Item],
    scenario: &Scenario,
    mut model: Option<&mut Model<S>>,
) -> Totals {
    let mut totals = Totals::default();
    let mut scratch = Session::new(Arc::clone(dict));
    let with_model = scenario.speed != Speed::NoModel;
    for (index, item) in items.iter().enumerate() {
        let script = Script::new(table, &item.reading);
        if script.keys.is_empty() {
            continue;
        }
        let times = script.times(scenario.pace, 0x7473_7562 ^ index as u64);
        let model = model.as_deref_mut().filter(|_| with_model);
        let offline = match model {
            Some(ref model_ref) if model_ref.offline.contains_key(&index) => {
                model_ref.offline.get(&index).cloned()
            }
            _ => None,
        };
        let (offline, model) = match (offline, model) {
            (Some(text), model) => (Some(text), model),
            (None, Some(model)) => (Some(model.offline(index, item)), Some(model)),
            (None, None) => (None, None),
        };
        let enter_at = times.last().copied().unwrap_or_default() + scenario.pace.nominal();
        let (frames, at_enter, lane) = type_sentence(
            dict, table, item, &script, &times, enter_at, scenario, model,
        );
        totals.keys += script.keys.len();
        totals.add_lane(&lane);
        let settled = frames
            .last()
            .map(|frame| shown_text(&frame.pieces))
            .unwrap_or_default();
        let reference = Reference::find(&mut scratch, &item.reading, &item.expected, &settled);
        measure(
            &frames,
            reference.as_ref(),
            item,
            enter_at,
            &at_enter,
            offline.as_deref(),
            &mut totals,
        );
    }
    totals
}

fn percentile(values: &mut [u64], p: f64) -> u64 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let rank = (p / 100.0 * values.len() as f64).ceil() as usize;
    values[rank.clamp(1, values.len()) - 1]
}

fn mean(values: &[u64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<u64>() as f64 / values.len() as f64
    }
}

fn millis(ns: u64) -> String {
    let ms = ns as f64 / 1e6;
    if ms >= 9999.5 {
        format!("{:.0}s", ms / 1e3)
    } else {
        format!("{ms:.0}")
    }
}

fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        100.0 * part / whole
    } else {
        0.0
    }
}

/// The column headings of [`print_row`], for labels up to `width` wide.
pub fn print_header(width: usize) {
    println!(
        "  {:<width$} {:>24}  {:>11}  {:>13}  {:>13}  {:>19}  {:>33}  {:>18}",
        "",
        "rewrites per 100 kana",
        "reach",
        "first shown",
        "final form",
        "share of time",
        "correct",
        "model"
    );
    println!(
        "  {:<width$} {:>5} {:>6} {:>5} {:>5}  {:>5} {:>5}  {:>6} {:>6}  {:>6} {:>6}  {:>5} {:>6} {:>6}  {:>5} {:>5} {:>6} {:>4} {:>5} {:>4}  {:>5} {:>5} {:>6}",
        "policy",
        "all",
        "on key",
        "late",
        "far",
        "mean",
        "p95",
        "p50",
        "p90",
        "p50",
        "p90",
        "wrong",
        "(fixed",
        "kana",
        "shown",
        "enter",
        "unseen",
        "end",
        "whole",
        "same",
        "busy",
        "p50",
        "passes"
    );
}

/// One line of results. Times are in milliseconds.
pub fn print_row(label: &str, width: usize, totals: &Totals) {
    let per = |count: usize| share(count as f64, totals.kana as f64);
    let mut reach = totals.rewrite_reach.clone();
    let mut first = totals.first_shown.clone();
    let mut final_form = totals.final_form.clone();
    let mut latency = totals.lane.latency.clone();
    let (whole, same) = if totals.has_offline {
        (
            totals.offline_correct.to_string(),
            totals.same_as_offline.to_string(),
        )
    } else {
        ("-".to_string(), "-".to_string())
    };
    let (busy, answered, passes) = if totals.lane.requests > 0 {
        (
            format!(
                "{:.0}%",
                share(
                    totals.lane.busy.as_secs_f64(),
                    totals.typing_time.as_secs_f64()
                )
            ),
            millis(percentile(&mut latency, 50.0)),
            format!(
                "{:.2}",
                totals.lane.passes as f64 / totals.lane.changes.max(1) as f64
            ),
        )
    } else {
        ("-".to_string(), "-".to_string(), "-".to_string())
    };
    println!(
        "  {:<width$} {:>5.1} {:>6.1} {:>5.1} {:>5.2}  {:>5.1} {:>5}  {:>6} {:>6}  {:>6} {:>6}  {:>4.1}% {:>5.1}% {:>5.1}%  {:>5} {:>5} {:>6} {:>4} {:>5} {:>4}  {:>5} {:>5} {:>6}",
        label,
        per(totals.rewrites()),
        per(totals.rewrites_on_key),
        per(totals.rewrites_between),
        per(totals.far_rewrites),
        mean(&reach),
        percentile(&mut reach, 95.0),
        millis(percentile(&mut first, 50.0)),
        millis(percentile(&mut first, 90.0)),
        millis(percentile(&mut final_form, 50.0)),
        millis(percentile(&mut final_form, 90.0)),
        share(totals.wrong_time, totals.char_time),
        share(totals.corrected_time, totals.char_time),
        share(totals.waiting_time, totals.char_time),
        totals.correct_displayed,
        totals.correct_at_enter,
        totals.unseen_at_enter,
        totals.correct_settled,
        whole,
        same,
        busy,
        answered,
        passes,
    );
}

/// What the columns mean, printed once under the tables.
pub fn print_legend(totals: &Totals) {
    println!(
        "  rewrites: displays in which text already shown converted was replaced, per 100 kana \
         typed; late = between keys;"
    );
    println!(
        "    far = starting {FAR} or more displayed characters behind the cursor. reach: \
         characters from the first replaced one to the cursor."
    );
    println!(
        "  first shown / final form: for characters the reference converts, ms from typing one \
         until it is first shown converted,"
    );
    println!(
        "    and until it shows the right form for good. share of time: of all character-time \
         on screen while typing, how much was"
    );
    println!(
        "    wrong (and how much of all was wrong but corrected later), and how much was kana \
         still waiting to be converted."
    );
    println!(
        "  correct, of {} sentences: shown = right as displayed when Enter follows the last \
         key at once; enter = right if that Enter",
        totals.sentences
    );
    println!(
        "    first converts what is still kana; unseen = sentences in which it then commits \
         text the typist has not seen; end = right"
    );
    println!(
        "    once everything has settled; whole = right when the engine is given the whole \
         sentence at once; same = settled text"
    );
    println!("    is that whole-sentence result.");
    println!(
        "  model: share of typing time the model was computing; median ms from a key to its \
         result; forward passes per kana typed."
    );
}

/// Prints the displays of one sentence under one scenario, for reading.
pub fn trace<S: Scorer>(
    dict: &Arc<Dictionary>,
    table: &Arc<RomajiTable>,
    item: &Item,
    index: usize,
    scenario: &Scenario,
    model: Option<&mut Model<S>>,
) {
    let script = Script::new(table, &item.reading);
    let times = script.times(scenario.pace, 0x7473_7562 ^ index as u64);
    let model = model.filter(|_| scenario.speed != Speed::NoModel);
    let enter_at = times.last().copied().unwrap_or_default() + scenario.pace.nominal();
    let (frames, _, _) = type_sentence(
        dict, table, item, &script, &times, enter_at, scenario, model,
    );
    println!(
        "  {} | {} | {}",
        scenario.label,
        scenario.pace.label(),
        scenario.speed.label()
    );
    let mut previous = String::new();
    for frame in &frames {
        let line: String = frame
            .pieces
            .iter()
            .map(|piece| {
                let mark = match piece.state {
                    State::Kana => "",
                    State::Draft => "?",
                    State::Verified => "",
                    State::Manual => "!",
                };
                let open = if piece.state == State::Kana { "(" } else { "" };
                let close = if piece.state == State::Kana { ")" } else { "" };
                format!("{open}{}{mark}{close}", piece.text)
            })
            .collect::<Vec<_>>()
            .join(" ");
        if line == previous {
            continue;
        }
        println!(
            "  {:>7} ms {} {line}",
            frame.at.as_millis(),
            if frame.key { "key " } else { "    " }
        );
        previous = line;
    }
}

/// What to simulate: every policy at every pace and model speed.
#[derive(Debug, Clone)]
pub struct Plan {
    /// Label and configuration.
    pub policies: Vec<(String, Config)>,
    pub paces: Vec<Pace>,
    pub speeds: Vec<Speed>,
    /// Sentences (by position) whose displays are printed one by one.
    pub trace: Vec<usize>,
}

/// Runs `plan` and prints one table per pace and model speed. Returns how
/// often converted text went back to kana, which the policy promises never
/// happens.
pub fn study<S: Scorer>(
    dict: &Arc<Dictionary>,
    items: &[Item],
    mut model: Option<&mut Model<S>>,
    plan: &Plan,
) -> usize {
    let table = Arc::new(RomajiTable::default_table());
    let mut reverted = 0;
    let mut last = None;
    let width = plan
        .policies
        .iter()
        .map(|(label, _)| label.chars().count())
        .max()
        .unwrap_or(0)
        .max(6);
    for pace in &plan.paces {
        for speed in &plan.speeds {
            if model.is_none() && *speed != Speed::NoModel {
                continue;
            }
            println!("\n{}, {}", pace.label(), speed.label());
            print_header(width);
            for (label, config) in &plan.policies {
                let scenario = Scenario {
                    label: label.clone(),
                    config: config.clone(),
                    pace: *pace,
                    speed: *speed,
                };
                let totals = run_scenario(dict, &table, items, &scenario, model.as_deref_mut());
                print_row(label, width, &totals);
                reverted += totals.reverted;
                last = Some(totals);
            }
        }
    }
    if let Some(totals) = &last {
        println!();
        print_legend(totals);
        println!("  converted text went back to kana {reverted} times (the policy promises 0)");
    }
    for &index in &plan.trace {
        let Some(item) = items.get(index) else {
            continue;
        };
        println!("\nsentence {index}, display by display (kana in brackets, ? unverified):");
        for pace in &plan.paces {
            for speed in &plan.speeds {
                if model.is_none() && *speed != Speed::NoModel {
                    continue;
                }
                for (label, config) in &plan.policies {
                    let scenario = Scenario {
                        label: label.clone(),
                        config: config.clone(),
                        pace: *pace,
                        speed: *speed,
                    };
                    trace(dict, &table, item, index, &scenario, model.as_deref_mut());
                }
            }
        }
    }
    reverted
}

/// A stand-in model that knows the reference of every sentence *as it is
/// being typed*: for each prefix of a reading it prefers the reference up to
/// the last word that is complete by then, and has no opinion about the
/// word still being typed. What a policy does with a model that is always
/// right; needs no model file.
pub fn incremental_oracle(dict: &Arc<Dictionary>, items: &[Item]) -> tsubame_neural::OracleScorer {
    let mut oracle = tsubame_neural::OracleScorer::new();
    let mut scratch = Session::new(Arc::clone(dict));
    for item in items {
        oracle.prefer(&item.reading, item.expected.iter().cloned());
        let Some(reference) = Reference::find(&mut scratch, &item.reading, &item.expected, "")
        else {
            continue;
        };
        let reading: Vec<char> = item.reading.chars().collect();
        for typed in 1..reading.len() {
            let Some(&(_, bytes)) = reference.bounds.iter().rev().find(|(at, _)| *at <= typed)
            else {
                continue;
            };
            if bytes > 0 {
                let prefix: String = reading[..typed].iter().collect();
                oracle.prefer(&prefix, [&reference.text[..bytes]]);
            }
        }
    }
    oracle
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsubame_core::live::State;

    fn piece(start: usize, reading: &str, text: &str, state: State) -> Piece {
        Piece {
            start,
            end: start + reading.chars().count(),
            reading: reading.to_string(),
            text: text.to_string(),
            state,
            settled: false,
        }
    }

    fn reference() -> Reference {
        // 今日|は|いい|天気 over きょう|は|いい|てんき.
        let words = [
            ("きょう", "今日"),
            ("は", "は"),
            ("いい", "いい"),
            ("てんき", "天気"),
        ];
        let mut bounds = vec![(0, 0)];
        let mut needs_converting = Vec::new();
        let (mut at, mut bytes) = (0, 0);
        let mut text = String::new();
        for (reading, surface) in words {
            at += reading.chars().count();
            bytes += surface.len();
            bounds.push((at, bytes));
            text.push_str(surface);
            needs_converting.extend(std::iter::repeat_n(
                reading != surface,
                reading.chars().count(),
            ));
        }
        Reference {
            text,
            bounds,
            needs_converting,
        }
    }

    #[test]
    fn characters_are_judged_word_by_word_against_the_reference() {
        use Class::{Right, Waiting, Wrong};
        let reference = reference();
        // Kana where the reference has kanji waits; a particle is right.
        let pieces = [
            piece(0, "きょう", "きょう", State::Kana),
            piece(3, "は", "は", State::Kana),
        ];
        assert_eq!(
            classify(&pieces, &reference),
            [Waiting, Waiting, Waiting, Right]
        );
        // A wrong word across two reference words is wrong as a whole.
        let pieces = [piece(0, "きょうは", "教派", State::Draft)];
        assert_eq!(classify(&pieces, &reference), [Wrong; 4]);
        // A half-typed word in kana waits; converted to something, it is wrong.
        let pieces = [
            piece(0, "きょう", "今日", State::Verified),
            piece(3, "は", "は", State::Verified),
            piece(4, "いい", "いい", State::Draft),
            piece(6, "てん", "てん", State::Kana),
        ];
        assert_eq!(
            classify(&pieces, &reference),
            [Right, Right, Right, Right, Right, Right, Waiting, Waiting]
        );
        let pieces = [
            piece(0, "きょう", "今日", State::Verified),
            piece(3, "は", "は", State::Verified),
            piece(4, "いい", "良い", State::Draft),
            piece(6, "てん", "点", State::Draft),
        ];
        assert_eq!(
            classify(&pieces, &reference),
            [Right, Right, Right, Right, Wrong, Wrong, Wrong, Wrong]
        );
        // A half-typed word that the reference writes in kana is right so far.
        let pieces = [
            piece(0, "きょう", "今日", State::Draft),
            piece(3, "は", "は", State::Draft),
            piece(4, "い", "い", State::Kana),
        ];
        assert_eq!(classify(&pieces, &reference), [Right; 5]);
    }

    fn frame(at: u64, key: bool, pieces: Vec<Piece>) -> Frame {
        Frame {
            at: Duration::from_millis(at),
            n: pieces.last().map_or(0, |p| p.end),
            pieces,
            key,
        }
    }

    fn item() -> Item {
        Item {
            index: "1".to_string(),
            reading: "きょうはいいてんき".to_string(),
            context: String::new(),
            expected: vec!["今日はいい天気".to_string()],
            category: String::new(),
            cluster: String::new(),
        }
    }

    #[test]
    fn a_conversion_is_not_a_rewrite_and_a_correction_is() {
        let frames = vec![
            frame(
                100,
                true,
                vec![piece(0, "きょうは", "きょうは", State::Kana)],
            ),
            // Kana becomes text: a conversion.
            frame(130, false, vec![piece(0, "きょうは", "教派", State::Draft)]),
            // Converted text becomes other text, between keys: a rewrite.
            frame(
                160,
                false,
                vec![
                    piece(0, "きょう", "今日", State::Verified),
                    piece(3, "は", "は", State::Verified),
                ],
            ),
            // Typing on only appends.
            frame(
                200,
                true,
                vec![
                    piece(0, "きょう", "今日", State::Verified),
                    piece(3, "は", "は", State::Verified),
                    piece(4, "い", "い", State::Kana),
                ],
            ),
        ];
        let mut totals = Totals::default();
        measure(
            &frames,
            Some(&reference()),
            &item(),
            Duration::from_millis(300),
            &AtEnter::default(),
            None,
            &mut totals,
        );
        assert_eq!(totals.conversions, 1);
        assert_eq!(totals.conversion_reach, [4]);
        assert_eq!((totals.rewrites_on_key, totals.rewrites_between), (0, 1));
        assert_eq!(totals.rewrite_reach, [2]);
        assert_eq!(totals.rewrite_edits, 2);
        assert_eq!(totals.reverted, 0);
        // きょう needs converting: first shown (wrongly) after 30 ms, right
        // for good after 60 ms.
        assert_eq!(totals.first_shown, [30_000_000; 3]);
        assert_eq!(totals.final_form, [60_000_000; 3]);
        // Four characters for 100 ms, then five for 100 ms: 0.9 s in all;
        // 4 x 30 ms waiting, 4 x 30 ms wrong, all of it corrected later.
        assert!((totals.char_time - 0.9).abs() < 1e-9);
        assert!((totals.waiting_time - 0.12).abs() < 1e-9);
        assert!((totals.wrong_time - 0.12).abs() < 1e-9);
        assert!((totals.corrected_time - 0.12).abs() < 1e-9);
    }

    #[test]
    fn text_going_back_to_kana_is_noticed() {
        let frames = vec![
            frame(100, true, vec![piece(0, "きょう", "今日", State::Draft)]),
            frame(
                200,
                true,
                vec![piece(0, "きょうは", "きょうは", State::Kana)],
            ),
        ];
        let mut totals = Totals::default();
        measure(
            &frames,
            None,
            &item(),
            Duration::from_millis(300),
            &AtEnter::default(),
            None,
            &mut totals,
        );
        assert_eq!(totals.rewrites_on_key, 1);
        assert_eq!(totals.reverted, 1);
    }

    #[test]
    fn a_deleted_character_is_not_a_rewrite() {
        let frames = vec![
            frame(
                100,
                true,
                vec![
                    piece(0, "きょう", "今日", State::Draft),
                    piece(3, "は", "は", State::Draft),
                ],
            ),
            frame(200, true, vec![piece(0, "きょう", "今日", State::Draft)]),
        ];
        let mut totals = Totals::default();
        measure(
            &frames,
            None,
            &item(),
            Duration::from_millis(300),
            &AtEnter::default(),
            None,
            &mut totals,
        );
        assert_eq!(totals.rewrites(), 0);
    }

    #[test]
    fn paces_and_speeds_are_parsed() {
        assert_eq!(
            Pace::parse("120"),
            Ok(Pace::Even(Duration::from_millis(120)))
        );
        assert_eq!(Pace::parse("bursty"), Ok(Pace::Bursty));
        assert!(Pace::parse("0").is_err() && Pace::parse("fast").is_err());
        assert_eq!(Speed::parse("none"), Ok(Speed::NoModel));
        assert_eq!(Speed::parse("instant"), Ok(Speed::Times(0.0)));
        assert_eq!(Speed::parse("2.5"), Ok(Speed::Times(2.5)));
        assert!(Speed::parse("-1").is_err());
    }
}
