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
//! * **The result**: whether the text is right when Enter follows one key
//!   interval after the last key (as displayed at that moment, and as the
//!   policy would convert it if Enter means "convert what is left and
//!   commit"), and once everything has settled; how often Enter would commit
//!   text the typist had not seen yet; and whether the settled text is what
//!   the engine produces when given the whole sentence at once.
//!
//! "Right" is judged against the benchmark's reference, word by word along
//! the reference's path through the lattice, so a sentence whose reference
//! the lattice cannot write is left out of the time-based measures.
//!
//! Two typists ([`Typist`]): one types every reading right, the other
//! mistypes now and then and fixes it, with Backspace at once or later by
//! moving the caret back, and picks the right candidate for words it sees
//! shown wrong. Displays the typist caused by moving the caret or choosing
//! are not counted as rewrites; the time-based measures look only at the
//! part of the reading that agrees with the reference.
//!
//! As in the engine host, the policy's time constants adapt to what was
//! measured in the sentences typed before ([`Tuner`], when the policy has
//! `adapt=on`).
//!
//! `docs/live-conversion.md` defines the measures precisely and says what
//! this simulation cannot show.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use super::Item;
use super::accuracy::edit_distance;
use super::simmodel::{Cost, SimScorer, VirtualTime};
use super::stats::Rng;
use tsubame_core::live::{ALONE_PAUSE, Config, Decided, Live, Order, Pending, Piece, State, Tuner};
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::{Composer, Dictionary, RomajiTable, Session};
use tsubame_neural::{Scorer, Status, Verified, Verifier, VerifyRequest};

/// A rewrite that starts this many displayed characters or more behind the
/// cursor counts as far.
pub const FAR: u64 = 10;

/// What one forward pass costs at model speed 1, in milliseconds: a fixed
/// part and a part per token that the key-value cache does not already hold.
/// Fitted to the calls of the typing benchmark on a GitHub-hosted runner
/// (AMD EPYC 7763, 4 logical cores, no GPU); other machines differ.
/// `bench typing --neural` prints the same fit for the machine it runs on.
pub const REFERENCE_PASS_MS: f64 = 11.8;
/// See [`REFERENCE_PASS_MS`].
pub const REFERENCE_TOKEN_MS: f64 = 0.98;

/// How the simulated typist spaces their keys.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    /// One key every so often.
    Even(Duration),
    /// Runs of quick keys (70 to 130 ms apart) with a pause of 0.4 to 0.9 s
    /// after `、` and `。` and, three times in ten, 0.3 to 0.7 s after a kana
    /// that can be a particle. Drawn from a fixed seed per sentence.
    Bursty,
    /// Gaps spread around this median (log-normal, sigma 0.6): one in 16 is
    /// over two and a half times as long, one in 70 over 3.75 times. A
    /// guess at a typist whose pace is uneven, fitted to nobody.
    Uneven(Duration),
}

impl Pace {
    pub fn parse(text: &str) -> Result<Pace, String> {
        if text == "bursty" {
            return Ok(Pace::Bursty);
        }
        let (millis, uneven) = match text.strip_prefix("uneven") {
            Some(millis) => (millis, true),
            None => (text, false),
        };
        millis
            .parse::<u64>()
            .ok()
            .filter(|ms| *ms > 0)
            .map(Duration::from_millis)
            .map(if uneven { Pace::Uneven } else { Pace::Even })
            .ok_or_else(|| {
                format!(
                    "`{text}` is not a pace: milliseconds per key (`120`), `uneven` and the \
                     median (`uneven400`), or `bursty`"
                )
            })
    }

    pub fn label(&self) -> String {
        match self {
            Pace::Even(interval) => format!("{} ms per key", interval.as_millis()),
            Pace::Bursty => "bursts and pauses".to_string(),
            Pace::Uneven(median) => format!("uneven, {} ms at the median", median.as_millis()),
        }
    }

    /// The time after the last key at which a typist who does not wait
    /// would press Enter.
    pub fn nominal(&self) -> Duration {
        match self {
            Pace::Even(interval) | Pace::Uneven(interval) => *interval,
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

/// Who types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typist {
    /// Types every reading right, key by key, and nothing else.
    Exact,
    /// Mistypes a vowel now and then: [`QUICK_TYPOS`] in 1,000 kana are
    /// fixed at once with Backspace, [`LATE_TYPOS`] in 1,000 are noticed 3
    /// to 8 kana later and fixed by moving the caret back to them. Looks at
    /// the display after punctuation and before Enter and, where a word
    /// before the caret is shown wrong, opens the candidates and picks the
    /// reference's words up to it ([`CHOOSE`]).
    Editing,
}

impl Typist {
    pub fn parse(text: &str) -> Result<Typist, String> {
        match text {
            "exact" => Ok(Typist::Exact),
            "editing" => Ok(Typist::Editing),
            _ => Err(format!("`{text}` is not a typist: `exact` or `editing`")),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Typist::Exact => "exact typist",
            Typist::Editing => "editing typist",
        }
    }
}

/// See [`Typist::Editing`].
pub const QUICK_TYPOS: u64 = 40;
/// See [`Typist::Editing`].
pub const LATE_TYPOS: u64 = 15;
/// Milliseconds from a typo to the Backspace that fixes it at once.
const NOTICE: (u64, u64) = (250, 450);
/// Milliseconds from the last key to the caret moving back to a typo.
const NOTICE_LATE: (u64, u64) = (300, 600);
/// Milliseconds between the keys that type a kana again.
const RETYPE: (u64, u64) = (90, 130);
/// How long the editing typist looks at the display after punctuation.
const LOOK: Duration = Duration::from_millis(250);
/// And after the last key, before Enter.
const LOOK_AT_END: Duration = Duration::from_millis(400);
/// How long choosing from the candidates takes the editing typist.
pub const CHOOSE: Duration = Duration::from_millis(500);

/// One thing the typist does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Act {
    Key(char),
    Back,
    /// The caret to this character of the reading; past the end: the end.
    Caret(usize),
    /// The typist looks at the display and, if a word before the caret is
    /// shown wrong, opens the candidates.
    Look,
    /// The typist picks these words from the start of the reading
    /// (characters of the reading, text), and the candidates close.
    Choose(Vec<(usize, String)>),
}

#[derive(Debug, Clone)]
pub(crate) struct Action {
    pub at: Duration,
    pub act: Act,
}

/// The reading being edited, as the engine host keeps it: kana before the
/// caret, the keys being composed there, kana after the caret.
#[derive(Debug, Clone)]
pub(crate) struct Editor {
    base: String,
    composer: Composer,
    after: String,
}

impl Editor {
    pub fn new(table: &Arc<RomajiTable>) -> Editor {
        Editor {
            base: String::new(),
            composer: Composer::with_table(Arc::clone(table)),
            after: String::new(),
        }
    }

    pub fn reading(&self) -> String {
        format!("{}{}{}", self.base, self.composer.kana(), self.after)
    }

    pub fn pending(&self) -> &str {
        self.composer.pending()
    }

    /// The keys being composed, as the policy is told of them.
    fn keys(&self) -> Pending<'_> {
        Pending {
            keys: self.composer.pending(),
            alone: self.composer.alone(),
        }
    }

    /// The caret in characters of the reading; `None` at the end.
    pub fn caret(&self) -> Option<usize> {
        (!self.after.is_empty())
            .then(|| self.base.chars().count() + self.composer.kana().chars().count())
    }

    /// Makes kana of the keys being composed, as they stand.
    fn settle(&mut self) {
        self.base.push_str(&self.composer.reading());
        self.composer.clear();
    }

    pub fn apply(&mut self, act: &Act) {
        match act {
            Act::Key(key) => self.composer.push(*key),
            Act::Back => {
                if !self.composer.backspace() {
                    self.base.pop();
                }
            }
            Act::Caret(to) => {
                self.settle();
                let all = format!("{}{}", self.base, self.after);
                let at = all.char_indices().nth(*to).map_or(all.len(), |(at, _)| at);
                self.after = all[at..].to_string();
                self.base = all[..at].to_string();
            }
            Act::Look | Act::Choose(_) => {}
        }
    }
}

/// A typo left in, to be fixed later.
struct LateTypo {
    /// The caret right after the wrong kana.
    caret: usize,
    /// The keys of the right kana.
    keys: String,
    /// Fixed once this many kana have been typed.
    due: usize,
}

/// What the typist does to type `reading`, whose keys are `script` at
/// `times`. Returns the actions and how many typos were fixed at once and
/// later. Falls back to the keys alone if the edits would not end in the
/// reading.
pub(crate) fn actions(
    table: &Arc<RomajiTable>,
    script: &Script,
    times: &[Duration],
    typist: Typist,
    seed: u64,
    reading: &str,
) -> (Vec<Action>, usize, usize) {
    let exact: Vec<Action> = script
        .keys
        .iter()
        .zip(times)
        .map(|(key, at)| Action {
            at: *at,
            act: Act::Key(*key),
        })
        .collect();
    if typist == Typist::Exact {
        return (exact, 0, 0);
    }
    let mut rng = Rng::new(seed ^ 0x6564_6974);
    let ms = |rng: &mut Rng, (low, high): (u64, u64)| {
        Duration::from_millis(low + rng.below((high - low + 1) as usize) as u64)
    };
    // Each action with the time since the previous one.
    let mut steps: Vec<(Duration, Act)> = Vec::new();
    let fix_late = |steps: &mut Vec<(Duration, Act)>, rng: &mut Rng, typo: &LateTypo| {
        steps.push((ms(rng, NOTICE_LATE), Act::Caret(typo.caret)));
        steps.push((Duration::from_millis(150), Act::Back));
        for key in typo.keys.chars() {
            steps.push((ms(rng, RETYPE), Act::Key(key)));
        }
        steps.push((Duration::from_millis(200), Act::Caret(usize::MAX)));
    };
    let mut composer = Composer::with_table(Arc::clone(table));
    let mut late: Option<LateTypo> = None;
    let (mut quick_typos, mut late_typos, mut completed) = (0, 0, 0);
    let mut previous = Duration::ZERO;
    let mut owed = Duration::ZERO;
    for (index, &key) in script.keys.iter().enumerate() {
        let mut gap = times[index].saturating_sub(previous);
        previous = times[index];
        if !owed.is_zero() {
            gap = gap.saturating_sub(owed).max(Duration::from_millis(100));
            owed = Duration::ZERO;
        }
        if late
            .as_ref()
            .is_some_and(|typo| completed >= typo.due && composer.pending().is_empty())
        {
            let typo = late.take().expect("checked above");
            fix_late(&mut steps, &mut rng, &typo);
            gap = Duration::from_millis(150);
        }
        let kana_before = composer.kana().to_string();
        let pending_before = composer.pending().to_string();
        let mut wrong = None;
        if script.completed[index].is_some() && "aiueo".contains(key) {
            let roll = rng.below(1000) as u64;
            let vowels = ['a', 'i', 'u', 'e', 'o'];
            let other =
                vowels[(vowels.iter().position(|v| *v == key).unwrap_or(0) + 1 + rng.below(4)) % 5];
            if roll < QUICK_TYPOS + LATE_TYPOS {
                let mut typo = composer.clone();
                typo.push(other);
                let mut right = composer.clone();
                right.push(key);
                let one_kana = typo.pending().is_empty()
                    && typo
                        .kana()
                        .strip_prefix(kana_before.as_str())
                        .is_some_and(|added| added.chars().count() == 1);
                if one_kana && typo.kana() != right.kana() {
                    wrong = Some((other, roll < QUICK_TYPOS));
                }
            }
        }
        composer.push(key);
        if script.completed[index].is_some() {
            completed += 1;
        }
        match wrong {
            Some((other, true)) => {
                quick_typos += 1;
                steps.push((gap, Act::Key(other)));
                steps.push((ms(&mut rng, NOTICE), Act::Back));
                for key in pending_before.chars().chain([key]) {
                    steps.push((ms(&mut rng, RETYPE), Act::Key(key)));
                }
            }
            Some((other, false)) if late.is_none() => {
                late_typos += 1;
                steps.push((gap, Act::Key(other)));
                late = Some(LateTypo {
                    caret: kana_before.chars().count() + 1,
                    keys: format!("{pending_before}{key}"),
                    due: completed + 3 + rng.below(6),
                });
            }
            _ => steps.push((gap, Act::Key(key))),
        }
        if let Some('、' | '。' | '！' | '？' | '!' | '?') = script.completed[index] {
            steps.push((LOOK, Act::Look));
            owed = LOOK;
        }
    }
    if let Some(typo) = late {
        fix_late(&mut steps, &mut rng, &typo);
    }
    steps.push((LOOK_AT_END, Act::Look));
    let mut at = Duration::ZERO;
    let edited: Vec<Action> = steps
        .into_iter()
        .map(|(gap, act)| {
            at += gap;
            Action { at, act }
        })
        .collect();
    let mut editor = Editor::new(table);
    for action in &edited {
        editor.apply(&action.act);
    }
    if editor.reading() != reading || !editor.pending().is_empty() {
        return (exact, 0, 0);
    }
    (edited, quick_typos, late_typos)
}

/// One simulated condition.
#[derive(Debug, Clone)]
pub struct Scenario {
    pub label: String,
    pub config: Config,
    pub pace: Pace,
    pub speed: Speed,
    pub typist: Typist,
    /// An `ん` at the end of a sentence is typed with one `n`.
    pub one_n: bool,
}

impl Scenario {
    fn script(&self, table: &Arc<RomajiTable>, reading: &str) -> Script {
        let script = Script::new(table, reading);
        if self.one_n {
            script.ending_in_one_n()
        } else {
            script
        }
    }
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
pub(crate) struct Script {
    pub keys: Vec<char>,
    /// The last kana after the key, if the key completed one.
    completed: Vec<Option<char>>,
}

impl Script {
    pub fn new(table: &Arc<RomajiTable>, reading: &str) -> Script {
        let keys: Vec<char> = kana_to_romaji(table, reading).chars().collect();
        let mut composer = Composer::with_table(Arc::clone(table));
        let mut completed = Vec::with_capacity(keys.len());
        let mut previous = String::new();
        for &key in &keys {
            composer.push(key);
            let kana = composer.kana();
            let changed = kana != previous;
            completed.push(if changed && composer.pending().is_empty() {
                kana.chars().last()
            } else {
                None
            });
            previous = kana.to_string();
        }
        Script { keys, completed }
    }

    /// The same without the second `n` of an `ん` the reading ends with: how
    /// most people type a word before Enter, or before they stop.
    pub fn ending_in_one_n(mut self) -> Script {
        if self.keys.ends_with(&['n', 'n']) {
            self.keys.pop();
            self.completed.pop();
        }
        self
    }

    /// The keys with their `times`.
    pub fn keys_and_times<'a>(
        &'a self,
        times: &'a [Duration],
    ) -> impl Iterator<Item = (char, Duration)> + 'a {
        self.keys.iter().copied().zip(times.iter().copied())
    }

    /// When each key is pressed.
    pub fn times(&self, pace: Pace, seed: u64) -> Vec<Duration> {
        let mut rng = Rng::new(seed);
        let mut at = Duration::ZERO;
        let mut times = Vec::with_capacity(self.keys.len());
        for index in 0..self.keys.len() {
            let gap = match pace {
                Pace::Even(interval) => interval,
                Pace::Uneven(median) => {
                    // Twelve draws are as good as normal here.
                    let sum: f64 = (0..12).map(|_| rng.below(10_001) as f64 / 1e4).sum();
                    median.mul_f64((0.6 * (sum - 6.0)).exp())
                }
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

/// What caused a display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    /// A key that changed the reading or the keys being composed
    /// (Backspace included).
    Key,
    /// A result or a timer.
    Between,
    /// The typist moved the caret or chose from the candidates: not counted
    /// as a rewrite.
    User,
}

/// One display, and when it appeared.
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub at: Duration,
    /// The reading (kana) at that moment.
    pub reading: String,
    /// Its length in characters.
    pub n: usize,
    pub pieces: Vec<Piece>,
    /// The keys shown as typed, at the caret.
    pub pending: String,
    /// The caret, in characters of the reading; `None` at the end.
    pub caret: Option<usize>,
    pub cause: Cause,
    /// The key was a vowel that made another kana of an `n` (`na`).
    pub vowel_after_n: bool,
}

impl Frame {
    pub fn new(
        at: Duration,
        reading: String,
        pieces: Vec<Piece>,
        caret: Option<usize>,
        cause: Cause,
    ) -> Frame {
        Frame {
            at,
            n: reading.chars().count(),
            reading,
            pieces,
            pending: String::new(),
            caret,
            cause,
            vowel_after_n: false,
        }
    }

    /// The text as a frontend commits it when Enter takes what is shown.
    pub fn committed(&self) -> String {
        committed(&shown_text(&self.pieces), &self.pending)
    }
}

/// `text` with the keys that are still pending after it: an `n` is `ん`,
/// others are as typed. (The simulated typists end at the end of the text.)
pub(crate) fn committed(text: &str, pending: &str) -> String {
    let pending = match pending {
        "n" => "ん",
        pending => pending,
    };
    format!("{text}{pending}")
}

/// Whether some of the text shown converted in `old` is not there in `new`.
fn replaced(old: &Frame, new: &Frame) -> bool {
    let converted = old.pieces.iter().rposition(|piece| !is_kana(piece));
    converted
        .is_some_and(|last| !shown_text(&new.pieces).starts_with(&shown_text(&old.pieces[..=last])))
}

fn shown_text(pieces: &[Piece]) -> String {
    pieces.iter().map(|piece| piece.text.as_str()).collect()
}

fn is_kana(piece: &Piece) -> bool {
    piece.text == piece.reading
}

/// A run of marked pieces: characters of the reading, and the text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    start: usize,
    end: usize,
    text: String,
}

fn marks_of(pieces: &[Piece]) -> Vec<Mark> {
    runs_of(pieces, |piece| piece.unsure)
}

/// The runs of pieces that are `marked`, as [`marks_of`] gives those under
/// unsure phrases.
fn runs_of(pieces: &[Piece], marked: impl Fn(&Piece) -> bool) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::new();
    let mut previous_end = None;
    for piece in pieces.iter().filter(|piece| marked(piece)) {
        match marks.last_mut() {
            Some(mark) if previous_end == Some(piece.start) => {
                mark.end = piece.end;
                mark.text.push_str(&piece.text);
            }
            _ => marks.push(Mark {
                start: piece.start,
                end: piece.end,
                text: piece.text.clone(),
            }),
        }
        previous_end = Some(piece.end);
    }
    marks
}

/// The text shown over characters `start..end` of the reading, if pieces
/// begin and end there.
fn text_over(pieces: &[Piece], start: usize, end: usize) -> Option<String> {
    let first = pieces.iter().position(|piece| piece.start == start)?;
    let mut text = String::new();
    for piece in &pieces[first..] {
        text.push_str(&piece.text);
        if piece.end == end {
            return Some(text);
        }
        if piece.end > end {
            return None;
        }
    }
    None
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
            doubts: true,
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
pub(crate) struct AtEnter {
    /// What is displayed.
    pub displayed: String,
    /// What [`Live::flush`] would display: the words still in kana
    /// converted as planned. Space opens the candidates on the same text.
    pub planned: String,
}

/// What typing one sentence produced.
struct Typed {
    frames: Vec<Frame>,
    /// [`AtEnter::planned`] right after the last action, before the model
    /// can have answered it.
    planned_at_once: String,
    at_enter: AtEnter,
    /// When Enter follows: a moment after the typist's last action.
    enter_at: Duration,
    lane: LaneStats,
    /// Times the typist chose from the candidates, and words chosen.
    choices: usize,
    words_chosen: usize,
    /// Displays in which what the typist chose was not shown as chosen.
    overwritten: usize,
}

/// What the editing typist chooses on looking at `pieces`: the reference's
/// words from the start of the reading through the last word before the
/// caret that is shown wrong. `None` if no complete word before the caret is
/// wrong, or the reading does not agree with the reference there.
pub(crate) fn choice(
    pieces: &[Piece],
    reading: &str,
    caret: Option<usize>,
    reference: &Reference,
    item_reading: &str,
) -> Option<Vec<(usize, String)>> {
    let agree = agreeing(reading, item_reading);
    let limit = caret.unwrap_or(usize::MAX).min(agree);
    let shown: Vec<Piece> = pieces
        .iter()
        .filter(|piece| piece.end <= limit)
        .cloned()
        .collect();
    let classes = classify(&shown, reference);
    // The end of the last wrong word that is typed to its end.
    let end = classes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, class)| **class == Class::Wrong)
        .filter_map(|(at, _)| {
            reference
                .bounds
                .iter()
                .map(|(end, _)| *end)
                .find(|end| *end > at)
        })
        .find(|end| *end <= limit)?;
    Some(
        reference
            .bounds
            .windows(2)
            .take_while(|pair| pair[1].0 <= end)
            .map(|pair| {
                (
                    pair[1].0 - pair[0].0,
                    reference.text[pair[0].1..pair[1].1].to_string(),
                )
            })
            .collect(),
    )
}

/// Characters at the start of `reading` that agree with `item_reading`.
pub(crate) fn agreeing(reading: &str, item_reading: &str) -> usize {
    reading
        .chars()
        .zip(item_reading.chars())
        .take_while(|(a, b)| a == b)
        .count()
}

/// Whether `pieces` show what the typist chose (`decided`: the reading it
/// covers, and the text chosen). A display of a reading that no longer
/// starts with it, or with the caret inside it, is not judged.
pub(crate) fn shows_choice(
    pieces: &[Piece],
    reading: &str,
    caret: Option<usize>,
    decided: &(String, String),
) -> bool {
    let chars = decided.0.chars().count();
    if !reading.starts_with(&decided.0) || caret.is_some_and(|caret| caret < chars) {
        return true;
    }
    let text: String = pieces
        .iter()
        .filter(|piece| piece.end <= chars)
        .map(|piece| piece.text.as_str())
        .collect();
    pieces.iter().any(|piece| piece.end == chars) && text == decided.1
}

/// Orders that went to the lane and have not been answered, as the engine
/// host keeps them for the [`Tuner`]: an answer's time is measured from its
/// order.
#[derive(Debug, Default)]
struct Ordered(VecDeque<(u64, Duration)>);

impl Ordered {
    fn answered(&mut self, revision: u64, now: Duration) -> Option<Duration> {
        let took = self
            .0
            .iter()
            .find(|(ordered, _)| *ordered == revision)
            .map(|(_, at)| now.saturating_sub(*at));
        self.0.retain(|(ordered, _)| *ordered > revision);
        took
    }
}

/// What Enter at `at` finds and gives.
fn at_enter_of(live: &Live, session: &mut Session, at: Duration) -> AtEnter {
    let planned = if live.pending().is_empty() {
        live.planned_text()
    } else {
        // An `n` that is pending is converted with the rest: tried on a
        // copy, for the typist goes on.
        let reading = session.reading();
        let mut copy = live.clone();
        copy.flush(at, session);
        session.set_reading(&reading);
        committed(&copy.planned_text(), copy.pending())
    };
    let screen = live.screen();
    AtEnter {
        displayed: committed(&shown_text(&screen.pieces), &screen.pending),
        planned,
    }
}

/// Types one sentence with `actions` under `config` and returns every
/// display. `nominal` is how long after the last action Enter follows;
/// `reference` is what the editing typist means to write.
#[allow(clippy::too_many_arguments)]
fn type_sentence<S: Scorer>(
    dict: &Arc<Dictionary>,
    table: &Arc<RomajiTable>,
    item: &Item,
    mut actions: Vec<Action>,
    nominal: Duration,
    config: Config,
    speed: Speed,
    reference: Option<&Reference>,
    model: Option<&mut Model<S>>,
    tuner: &mut Tuner,
) -> Typed {
    let mut session = Session::new(Arc::clone(dict));
    let interrupt = config.interrupt;
    let config_pause = config.pause;
    let mut live = Live::new(config, model.is_some());
    let mut editor = Editor::new(table);
    let mut lane = model.map(|model| {
        model.verifier.reset();
        model.verifier.scorer_mut().forget_prompt();
        let cost = match speed {
            Speed::Times(factor) => model.reference.scaled(factor),
            Speed::NoModel => Cost::FREE,
        };
        // When the reading changes: what interrupts a request.
        let mut dry = Editor::new(table);
        let mut change_times = Vec::new();
        let pause = config_pause.mul_f64(ALONE_PAUSE);
        let mut before = String::new();
        for (index, action) in actions.iter().enumerate() {
            dry.apply(&action.act);
            let reading = dry.reading();
            if reading != before {
                change_times.push(action.at);
            }
            before = reading;
            // An `n` that waits becomes `ん` if the typist rests.
            let rests = actions
                .get(index + 1)
                .is_none_or(|next| next.at > action.at + pause);
            if rests && !dry.composer.alone().is_empty() {
                change_times.push(action.at + pause);
                before = format!("{}{}{}", dry.base, dry.composer.reading(), dry.after);
            }
        }
        Lane {
            model,
            cost,
            interrupt,
            change_times,
            running: None,
            queued: None,
            stats: LaneStats::default(),
        }
    });

    let mut typed = Typed {
        frames: Vec::new(),
        planned_at_once: String::new(),
        at_enter: AtEnter::default(),
        enter_at: actions.last().map_or(Duration::ZERO, |action| action.at) + nominal,
        lane: LaneStats::default(),
        choices: 0,
        words_chosen: 0,
        overwritten: 0,
    };
    let mut changed_at = Duration::ZERO;
    let mut wake: Option<Duration> = None;
    let mut next = 0;
    let mut at_enter: Option<AtEnter> = None;
    let mut ordered = Ordered::default();
    let mut last_key: Option<Duration> = None;
    let mut decided: Option<(String, String)> = None;
    let mut planned_at_once: Option<String> = None;

    loop {
        let mut vowel_after_n = false;
        let action_at = actions.get(next).map(|action| action.at);
        let result_at = lane
            .as_ref()
            .and_then(|lane| lane.running.as_ref().map(|(at, _)| *at));
        let earliest = [result_at, wake, action_at].into_iter().flatten().min();
        if at_enter.is_none() && earliest.is_none_or(|now| now > typed.enter_at) {
            at_enter = Some(at_enter_of(&live, &mut session, typed.enter_at));
        }
        if planned_at_once.is_none() && next == actions.len() {
            let at = actions.last().map_or(Duration::ZERO, |action| action.at);
            planned_at_once = Some(at_enter_of(&live, &mut session, at).planned);
        }
        let Some(now) = earliest else { break };
        // Long enough for any model speed that is still worth simulating.
        if now > typed.enter_at + Duration::from_secs(120) {
            break;
        }

        let mut orders: Vec<Order> = Vec::new();
        let cause = if result_at == Some(now) {
            let lane = lane.as_mut().expect("a result needs a lane");
            let (_, verified) = lane.running.take().expect("checked above");
            lane.stats.completed += 1;
            if verified.revision == live.revision() {
                lane.stats
                    .latency
                    .push(now.saturating_sub(changed_at).as_nanos() as u64);
            } else {
                lane.stats.stale += 1;
            }
            if let Some(took) = ordered.answered(verified.revision, now) {
                tuner.answered(took);
            }
            verified.admit_into(&mut session);
            let shown = verified.verification().map(|verification| {
                let step = live.verified(now, &mut session, &verification);
                wake = step.wake;
                orders.extend(step.verify);
            });
            if lane.running.is_none()
                && let Some(request) = lane.queued.take()
            {
                lane.start(now, request);
            }
            if shown.is_none() {
                continue;
            }
            Cause::Between
        } else if wake == Some(now) {
            let before = live.revision();
            let step = live.tick(now, &mut session);
            if live.revision() != before {
                // A rest made the `n` part of the reading.
                changed_at = now;
                if let Some(lane) = lane.as_mut() {
                    lane.stats.changes += 1;
                }
            }
            wake = step.wake.filter(|at| *at > now);
            orders.extend(step.verify);
            Cause::Between
        } else {
            let act = actions[next].act.clone();
            next += 1;
            let pending_before = editor.pending().to_string();
            let alone = !editor.composer.alone().is_empty();
            vowel_after_n = alone && matches!(act, Act::Key('a' | 'i' | 'u' | 'e' | 'o'));
            editor.apply(&act);
            let reading = editor.reading();
            let looks = matches!(act, Act::Look | Act::Choose(_));
            let changed = !looks && reading != session.reading();
            let revision = live.revision() + u64::from(changed);
            if changed {
                changed_at = now;
                session.set_reading(&reading);
                if let Some(lane) = lane.as_mut() {
                    lane.stats.changes += 1;
                }
            }
            let step = match &act {
                Act::Key(_) | Act::Back => {
                    if let Some(last) = last_key {
                        tuner.key_gap(now.saturating_sub(last));
                    }
                    last_key = Some(now);
                    live.set_caret(editor.caret());
                    live.typed(now, &mut session, revision, editor.keys())
                }
                Act::Caret(_) if changed || editor.pending() != pending_before => {
                    live.set_caret(editor.caret());
                    live.typed(now, &mut session, revision, editor.keys())
                }
                Act::Caret(_) => live.moved(now, &mut session, editor.caret()),
                Act::Look => {
                    let screen = live.screen();
                    let Some(words) = reference.and_then(|reference| {
                        choice(
                            &screen.pieces,
                            &screen.reading,
                            editor.caret(),
                            reference,
                            &item.reading,
                        )
                    }) else {
                        continue;
                    };
                    // Choosing takes time: what follows comes later.
                    for later in &mut actions[next..] {
                        later.at += CHOOSE;
                    }
                    typed.enter_at += CHOOSE;
                    if let Some(lane) = lane.as_mut() {
                        for at in lane.change_times.iter_mut().filter(|at| **at > now) {
                            *at += CHOOSE;
                        }
                    }
                    actions.insert(
                        next,
                        Action {
                            at: now + CHOOSE,
                            act: Act::Choose(words),
                        },
                    );
                    if live.has_taken_up() {
                        editor.settle();
                    }
                    live.set_selecting(now, &mut session, true)
                }
                Act::Choose(words) => {
                    let phrases: Vec<Decided<'_>> = words
                        .iter()
                        .map(|(chars, text)| Decided {
                            chars: *chars,
                            text,
                        })
                        .collect();
                    let step = live.decide(now, &mut session, &phrases);
                    orders.extend(step.verify);
                    typed.choices += 1;
                    typed.words_chosen += words.len();
                    let chars: usize = words.iter().map(|(chars, _)| chars).sum();
                    decided = Some((
                        reading.chars().take(chars).collect(),
                        words.iter().map(|(_, text)| text.as_str()).collect(),
                    ));
                    live.set_selecting(now, &mut session, false)
                }
            };
            wake = step.wake;
            orders.extend(step.verify);
            match act {
                Act::Key(_) | Act::Back => Cause::Key,
                _ => Cause::User,
            }
        };
        let screen = live.screen();
        let caret = editor.caret().map(|_| screen.caret);
        if let Some(decided) = &decided
            && !shows_choice(&screen.pieces, &screen.reading, caret, decided)
        {
            typed.overwritten += 1;
        }
        let mut frame = Frame::new(now, screen.reading, screen.pieces, caret, cause);
        frame.pending = screen.pending;
        frame.vowel_after_n = vowel_after_n;
        typed.frames.push(frame);
        if let Some(lane) = lane.as_mut() {
            // The lane takes the newest order; one event rarely makes two.
            if let Some(order) = orders.pop() {
                ordered.0.push_back((order.revision, now));
                lane.submit(now, order, &item.context, &live.reading());
            }
        }
    }
    typed.at_enter = at_enter.unwrap_or_else(|| at_enter_of(&live, &mut session, typed.enter_at));
    typed.planned_at_once = planned_at_once.unwrap_or_default();
    typed.lane = lane.map(|lane| lane.stats).unwrap_or_default();
    typed
}

/// The reference text laid along the reading: where its words begin, in
/// characters of the reading and bytes of the text.
#[derive(Debug, Clone)]
pub(crate) struct Reference {
    text: String,
    bounds: Vec<(usize, usize)>,
    /// Per character of the reading: the reference writes it as something
    /// other than the kana typed.
    needs_converting: Vec<bool>,
}

impl Reference {
    /// The first of `expected` (after `prefer`, if it is one of them) that
    /// the lattice can write.
    pub fn find(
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
pub(crate) enum Class {
    /// Displayed as the reference writes it.
    Right,
    /// Still kana, where the reference writes something else.
    Waiting,
    /// Displayed as something the reference does not write.
    Wrong,
}

/// Judges every typed character of a display against the reference.
pub(crate) fn classify(pieces: &[Piece], reference: &Reference) -> Vec<Class> {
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
    /// Vowels typed after an `n` (`na`), and how many of them replaced
    /// converted text on screen: the word they are in included, which is the
    /// one the `n` may have been shown as `ん` in.
    pub vowels_after_n: (usize, usize),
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
    /// What Space or Enter gives when it does not wait for the model: right
    /// after the last key, and one key interval later, as for
    /// `correct_at_enter`.
    pub at_once: Haste,
    pub at_enter: Haste,
    /// Sentences whose settled text is the whole-sentence result.
    pub same_as_offline: usize,
    pub offline_correct: usize,
    pub has_offline: bool,
    lane: LaneStats,
    pub typing_time: Duration,
    /// The editing typist: typos fixed at once and later, times it chose
    /// from the candidates and words chosen, sentences typed without edits
    /// because they would not have ended in the reading.
    pub quick_typos: usize,
    pub late_typos: usize,
    pub choices: usize,
    pub words_chosen: usize,
    pub unedited: usize,
    /// Displays that did not show what the typist chose. The policy
    /// promises none.
    pub overwritten: usize,
    /// What the policy's time constants were adapted to by the end, and
    /// from how many answers and key gaps.
    pub adapted: Option<(Config, usize, usize)>,
    /// Marks under unsure phrases: shown where the display before had
    /// none; taken away while the text under them stayed (flicker); gone
    /// with their text; and shown when the sentence ended.
    pub marks_shown: usize,
    pub marks_withdrawn: usize,
    pub marks_rewritten: usize,
    pub marks_at_end: usize,
    /// Lines under what the model changed, when the sentence ended; the
    /// sentences that had one, and of those the ones that settled right.
    pub changes_at_end: usize,
    pub sentences_changed: usize,
    pub sentences_changed_right: usize,
}

/// What a Space or an Enter that does not wait makes of the sentences,
/// against what they settle as.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Haste {
    /// Sentences looked at.
    pub sentences: usize,
    /// It gives another text than waiting does.
    pub differs: usize,
    /// Of those: only the settled text is right, only the hasty one is, and
    /// neither, with the hasty one further from the reference or nearer.
    pub worse: usize,
    pub better: usize,
    pub further: usize,
    pub nearer: usize,
    /// Of `differs`: the hasty text is wrong where the dictionary alone is
    /// right. With no model at all the user would have had the right text.
    pub below_dictionary: usize,
}

impl Haste {
    fn add(&mut self, hasty: &str, settled: &str, dictionary: &str, expected: &[String]) {
        self.sentences += 1;
        if hasty == settled {
            return;
        }
        self.differs += 1;
        let right = |text: &str| expected.iter().any(|reference| reference == text);
        self.below_dictionary += usize::from(!right(hasty) && right(dictionary));
        let distance = |text: &str| {
            expected
                .iter()
                .map(|reference| edit_distance(text, reference))
                .min()
                .unwrap_or(0)
        };
        let (hasty, settled) = (distance(hasty), distance(settled));
        match (hasty, settled) {
            (0, 0) => {}
            (_, 0) => self.worse += 1,
            (0, _) => self.better += 1,
            _ if hasty > settled => self.further += 1,
            _ if hasty < settled => self.nearer += 1,
            _ => {}
        }
    }

    fn describe(&self) -> String {
        format!(
            "{} of {} ({} worse, {} better; neither right: {} further off, {} nearer; {} wrong \
             where the dictionary alone is right)",
            self.differs,
            self.sentences,
            self.worse,
            self.better,
            self.further,
            self.nearer,
            self.below_dictionary
        )
    }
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
pub(crate) fn measure(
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

    // Rewrites and conversions, from one display to the next: before the
    // part of the reading that changed, and after it.
    for pair in frames.windows(2) {
        let (old, new) = (&pair[0], &pair[1]);
        if new.vowel_after_n {
            totals.vowels_after_n.0 += 1;
            totals.vowels_after_n.1 += usize::from(replaced(old, new));
        }
        if new.cause == Cause::User {
            continue;
        }
        let (same_start, same_end) = unchanged(&old.reading, &new.reading);
        // Editing inside the reading, the words of the new display that
        // hold the change or the caret are the word being edited: words
        // that became part of it are the edit's doing (and a word holding
        // the caret is shown in kana).
        let inside = same_end > 0 || new.caret.is_some();
        let edit_end = new.n - same_end;
        let edited: Vec<(usize, usize)> = new
            .pieces
            .iter()
            .filter(|piece| {
                let holds_change = if same_start < edit_end {
                    piece.start < edit_end && same_start < piece.end
                } else {
                    piece.start < same_start && same_start < piece.end
                };
                let holds_caret = new
                    .caret
                    .is_some_and(|caret| piece.start < caret && caret < piece.end);
                inside && (holds_change || holds_caret)
            })
            .map(|piece| (piece.start, piece.end))
            .collect();
        let shift = new.n as isize - old.n as isize;
        let absorbed = |piece: &Piece, shift: isize| {
            let start = piece.start as isize + shift;
            let end = piece.end as isize + shift;
            edited
                .iter()
                .any(|(from, to)| start < *to as isize && (*from as isize) < end)
        };
        let new_text = shown_text(&new.pieces);
        let new_chars: Vec<char> = new_text.chars().collect();
        let mut rewrite: Option<(usize, String, String, Vec<&Piece>, isize)> = None;
        for front in [true, false] {
            let pieces: Vec<&Piece> = if front {
                old.pieces
                    .iter()
                    .filter(|p| p.end <= same_start && !absorbed(p, 0))
                    .collect()
            } else {
                old.pieces
                    .iter()
                    .filter(|p| p.start >= old.n - same_end && !absorbed(p, shift))
                    .collect()
            };
            let old_text: String = pieces.iter().map(|p| p.text.as_str()).collect();
            let old_chars: Vec<char> = old_text.chars().collect();
            let kept = if front {
                old_chars
                    .iter()
                    .zip(&new_chars)
                    .take_while(|(a, b)| a == b)
                    .count()
            } else {
                old_chars
                    .iter()
                    .rev()
                    .zip(new_chars.iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count()
            };
            let reach = old_chars.len() - kept;
            if reach == 0 {
                continue;
            }
            // The displayed words with a changed character.
            let mut seen = 0;
            let touched: Vec<&Piece> = if front {
                pieces
                    .iter()
                    .filter(|piece| {
                        seen += piece.text.chars().count();
                        seen > kept
                    })
                    .copied()
                    .collect()
            } else {
                pieces
                    .iter()
                    .rev()
                    .filter(|piece| {
                        seen += piece.text.chars().count();
                        seen > kept
                    })
                    .copied()
                    .collect()
            };
            if touched.iter().all(|piece| is_kana(piece)) {
                totals.conversions += 1;
                totals.conversion_reach.push(reach as u64);
                continue;
            }
            let (replaced, replacement): (String, String) = if front {
                (
                    old_chars[kept..].iter().collect(),
                    new_chars.iter().skip(kept).take(reach).collect(),
                )
            } else {
                (
                    old_chars[..reach].iter().collect(),
                    new_chars[..new_chars.len().saturating_sub(kept)]
                        .iter()
                        .rev()
                        .take(reach)
                        .rev()
                        .collect(),
                )
            };
            if rewrite.is_none() {
                // Where the old words are in the new reading.
                let shift = if front { 0 } else { shift };
                rewrite = Some((reach, replaced, replacement, touched, shift));
            }
        }
        let Some((reach, replaced, replacement, touched, shift)) = rewrite else {
            continue;
        };
        if new.cause == Cause::Key {
            totals.rewrites_on_key += 1;
        } else {
            totals.rewrites_between += 1;
        }
        totals.rewrite_reach.push(reach as u64);
        totals.far_rewrites += usize::from(reach as u64 >= FAR);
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
            .filter(|piece| {
                let start = piece.start as isize + shift;
                let end = piece.end as isize + shift;
                !is_kana(piece)
                    && start >= 0
                    && now_kana
                        .get(start as usize..end as usize)
                        .is_some_and(|chars| chars.iter().all(|k| *k))
            })
            .count();
    }

    // Marks under unsure phrases, from one display to the next. One that
    // goes away on the typist's own action (typing over it, a choice) is
    // not counted as taken away; one that appears on it (Enter) is shown.
    for pair in frames.windows(2) {
        let (old, new) = (&pair[0], &pair[1]);
        let by_user = new.cause == Cause::User;
        let (same_start, same_end) = unchanged(&old.reading, &new.reading);
        let shift = new.n as isize - old.n as isize;
        // Where each old mark is in the new reading, if its reading is
        // untouched.
        let moved: Vec<(Mark, bool)> = marks_of(&old.pieces)
            .into_iter()
            .filter_map(|mark| {
                if mark.end <= same_start {
                    Some(mark)
                } else if mark.start >= old.n - same_end {
                    Some(Mark {
                        start: (mark.start as isize + shift) as usize,
                        end: (mark.end as isize + shift) as usize,
                        text: mark.text,
                    })
                } else {
                    None
                }
            })
            .map(|mark| {
                let text_stands = text_over(&new.pieces, mark.start, mark.end)
                    .is_some_and(|text| text == mark.text);
                (mark, text_stands)
            })
            .collect();
        let marks = marks_of(&new.pieces);
        for mark in &marks {
            if !moved.iter().any(|(old, _)| old == mark) {
                totals.marks_shown += 1;
            }
        }
        for (mark, text_stands) in moved.iter().filter(|_| !by_user) {
            if !marks.contains(mark) {
                if *text_stands {
                    totals.marks_withdrawn += 1;
                } else {
                    totals.marks_rewritten += 1;
                }
            }
        }
    }
    totals.marks_at_end += marks_of(&last.pieces).len();

    // The result.
    let settled = last.committed();
    totals.correct_displayed += usize::from(item.expected.contains(&at_enter.displayed));
    totals.correct_at_enter += usize::from(item.expected.contains(&at_enter.planned));
    totals.unseen_at_enter += usize::from(at_enter.displayed != at_enter.planned);
    totals.correct_settled += usize::from(item.expected.contains(&settled));
    let changes = runs_of(&last.pieces, |piece| piece.model_changed).len();
    totals.changes_at_end += changes;
    if changes > 0 {
        totals.sentences_changed += 1;
        totals.sentences_changed_right += usize::from(item.expected.contains(&settled));
    }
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
    // Characters typed again (after a deletion) start over.
    let mut typed: Vec<Duration> = Vec::new();
    let mut shown_since: Vec<Option<Duration>> = Vec::new();
    let mut right_since: Vec<Option<Duration>> = Vec::new();
    let mut previous = "";
    for (index, frame) in frames.iter().enumerate() {
        // Only the part of the reading that agrees with the reference is
        // judged.
        let agree = agreeing(&frame.reading, &item.reading);
        let judged: Vec<Piece> = frame
            .pieces
            .iter()
            .filter(|piece| piece.end <= agree)
            .cloned()
            .collect();
        let classes = classify(&judged, reference);
        let (same_start, same_end) = unchanged(previous, &frame.reading);
        let old_n = previous.chars().count();
        let fresh = frame.n - same_start - same_end;
        splice(&mut typed, same_start, old_n - same_end, fresh, frame.at);
        splice(&mut shown_since, same_start, old_n - same_end, fresh, None);
        splice(&mut right_since, same_start, old_n - same_end, fresh, None);
        previous = &frame.reading;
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
    if agreeing(&last.reading, &item.reading) < last.n {
        return;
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

/// How many characters at the start and at the end of `old` are still
/// there in `new`, not overlapping.
fn unchanged(old: &str, new: &str) -> (usize, usize) {
    let old: Vec<char> = old.chars().collect();
    let new: Vec<char> = new.chars().collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - start;
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    (start, end)
}

/// Replaces `values[from..to]` with `fresh` copies of `value`.
fn splice<T: Clone>(values: &mut Vec<T>, from: usize, to: usize, fresh: usize, value: T) {
    values.splice(from..to, std::iter::repeat_n(value, fresh));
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
    // The dictionary's own conversion, with the text before it.
    let mut alone = Session::new(Arc::clone(dict));
    let with_model = scenario.speed != Speed::NoModel;
    // As in the engine host: what was measured in the sentences before
    // adapts the policy for the next one.
    let mut tuner = Tuner::new();
    for (index, item) in items.iter().enumerate() {
        let script = scenario.script(table, &item.reading);
        if script.keys.is_empty() {
            continue;
        }
        let seed = 0x7473_7562 ^ index as u64;
        let times = script.times(scenario.pace, seed);
        let (actions, quick, late) =
            actions(table, &script, &times, scenario.typist, seed, &item.reading);
        totals.quick_typos += quick;
        totals.late_typos += late;
        let edited = actions.len() > script.keys.len();
        totals.unedited += usize::from(scenario.typist == Typist::Editing && !edited);
        totals.keys += actions
            .iter()
            .filter(|action| matches!(action.act, Act::Key(_) | Act::Back))
            .count();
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
        let intended = match scenario.typist {
            Typist::Exact => None,
            Typist::Editing => Reference::find(&mut scratch, &item.reading, &item.expected, ""),
        };
        let typed = type_sentence(
            dict,
            table,
            item,
            actions,
            scenario.pace.nominal(),
            tuner.tuned(&scenario.config),
            scenario.speed,
            intended.as_ref(),
            model,
            &mut tuner,
        );
        totals.add_lane(&typed.lane);
        totals.choices += typed.choices;
        totals.words_chosen += typed.words_chosen;
        totals.overwritten += typed.overwritten;
        let settled = typed
            .frames
            .last()
            .map(Frame::committed)
            .unwrap_or_default();
        let reference = Reference::find(&mut scratch, &item.reading, &item.expected, &settled);
        alone.set_left_context(&item.context);
        alone.set_reading(&item.reading);
        let dictionary = alone.best().map_or(String::new(), |best| best.text);
        measure(
            &typed.frames,
            reference.as_ref(),
            item,
            typed.enter_at,
            &typed.at_enter,
            offline.as_deref(),
            &mut totals,
        );
        for (haste, hasty) in [
            (&mut totals.at_once, &typed.planned_at_once),
            (&mut totals.at_enter, &typed.at_enter.planned),
        ] {
            haste.add(hasty, &settled, &dictionary, &item.expected);
        }
    }
    if scenario.config.adapt {
        let tuning = tuner.tuning();
        totals.adapted = Some((tuner.tuned(&scenario.config), tuning.answers, tuning.gaps));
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
    let script = scenario.script(table, &item.reading);
    let seed = 0x7473_7562 ^ index as u64;
    let times = script.times(scenario.pace, seed);
    let (actions, _, _) = actions(table, &script, &times, scenario.typist, seed, &item.reading);
    let model = model.filter(|_| scenario.speed != Speed::NoModel);
    let intended = match scenario.typist {
        Typist::Exact => None,
        Typist::Editing => Reference::find(
            &mut Session::new(Arc::clone(dict)),
            &item.reading,
            &item.expected,
            "",
        ),
    };
    // A sentence on its own: the policy as configured, nothing adapted.
    let typed = type_sentence(
        dict,
        table,
        item,
        actions,
        scenario.pace.nominal(),
        scenario.config.clone(),
        scenario.speed,
        intended.as_ref(),
        model,
        &mut Tuner::new(),
    );
    let frames = typed.frames;
    println!(
        "  {} | {} | {} | {}",
        scenario.label,
        scenario.pace.label(),
        scenario.speed.label(),
        scenario.typist.label()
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
                let unsure = if piece.unsure { "~" } else { "" };
                let changed = if piece.model_changed { "^" } else { "" };
                format!("{open}{}{mark}{unsure}{changed}{close}", piece.text)
            })
            .collect::<Vec<_>>()
            .join(" ");
        if line == previous {
            continue;
        }
        let cause = match frame.cause {
            Cause::Key => "key ",
            Cause::User => "edit",
            Cause::Between => "    ",
        };
        println!("  {:>7} ms {cause} {line}", frame.at.as_millis());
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
    pub typists: Vec<Typist>,
    /// See [`Scenario::one_n`].
    pub one_n: bool,
    /// Sentences (by position) whose displays are printed one by one.
    pub trace: Vec<usize>,
}

/// `items` phrase by phrase (文節): each phrase of a sentence as an item of
/// its own, with the text before it as its context. That is how a user
/// types who converts and commits every phrase. The phrases are cut from
/// the first accepted text the dictionary can spell; a sentence with none
/// is left out, and so are phrases of a single character.
pub fn by_phrase(dict: &Arc<Dictionary>, items: &[Item]) -> Vec<Item> {
    let mut session = Session::new(Arc::clone(dict));
    let mut out = Vec::new();
    for item in items {
        session.set_left_context(&item.context);
        session.set_reading(&item.reading);
        let Some(phrases) = item
            .expected
            .iter()
            .find_map(|text| session.phrases_spelled(&[], text))
        else {
            continue;
        };
        let mut context = item.context.clone();
        for (number, phrase) in phrases.into_iter().enumerate() {
            if phrase.reading.chars().count() > 1 {
                out.push(Item {
                    index: format!("{}#{number}", item.index),
                    reading: phrase.reading,
                    context: context.clone(),
                    expected: vec![phrase.text.clone()],
                    category: item.category.clone(),
                    cluster: item.cluster.clone(),
                });
            }
            context.push_str(&phrase.text);
        }
    }
    out
}

/// Runs `plan` and prints one table per pace, model speed and typist.
/// Returns how often converted text went back to kana, and how often what
/// the typist chose was shown otherwise: the policy promises neither
/// happens.
pub fn study<S: Scorer>(
    dict: &Arc<Dictionary>,
    items: &[Item],
    mut model: Option<&mut Model<S>>,
    plan: &Plan,
) -> (usize, usize) {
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
    let mut overwritten = 0;
    for pace in &plan.paces {
        for speed in &plan.speeds {
            if model.is_none() && *speed != Speed::NoModel {
                continue;
            }
            for typist in &plan.typists {
                match typist {
                    Typist::Exact => println!("\n{}, {}", pace.label(), speed.label()),
                    Typist::Editing => {
                        println!("\n{}, {}, {}", pace.label(), speed.label(), typist.label())
                    }
                }
                print_header(width);
                let mut notes = Vec::new();
                for (label, config) in &plan.policies {
                    let scenario = Scenario {
                        label: label.clone(),
                        config: config.clone(),
                        pace: *pace,
                        speed: *speed,
                        typist: *typist,
                        one_n: plan.one_n,
                    };
                    let totals = run_scenario(dict, &table, items, &scenario, model.as_deref_mut());
                    print_row(label, width, &totals);
                    reverted += totals.reverted;
                    overwritten += totals.overwritten;
                    notes.extend(notes_on(label, &totals, *typist));
                    last = Some(totals);
                }
                for note in notes {
                    println!("  {note}");
                }
            }
        }
    }
    if let Some(totals) = &last {
        println!();
        print_legend(totals);
        println!("  converted text went back to kana {reverted} times (the policy promises 0)");
        if plan.typists.contains(&Typist::Editing) {
            println!(
                "  what the editing typist chose was shown otherwise {overwritten} times (the \
                 policy promises 0)"
            );
        }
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
                for typist in &plan.typists {
                    for (label, config) in &plan.policies {
                        let scenario = Scenario {
                            label: label.clone(),
                            config: config.clone(),
                            pace: *pace,
                            speed: *speed,
                            typist: *typist,
                            one_n: plan.one_n,
                        };
                        trace(dict, &table, item, index, &scenario, model.as_deref_mut());
                    }
                }
            }
        }
    }
    (reverted, overwritten)
}

/// Lines printed under a table: what a policy adapted to, and what the
/// editing typist did.
fn notes_on(label: &str, totals: &Totals, typist: Typist) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some((config, answers, gaps)) = &totals.adapted {
        let patience = config
            .patience
            .map_or("off".to_string(), |at| format!("{} ms", at.as_millis()));
        notes.push(format!(
            "{label}: adapted to patience {patience}, pause {} ms (from {answers} answers, \
             {gaps} key gaps)",
            config.pause.as_millis()
        ));
    }
    if totals.at_once.sentences > 0 {
        notes.push(format!(
            "{label}: Space or Enter without waiting gives another text than waiting: right \
             after the last key in {}; one key interval later in {}",
            totals.at_once.describe(),
            totals.at_enter.describe()
        ));
    }
    let (vowels, rewrote) = totals.vowels_after_n;
    if vowels > 0 {
        notes.push(format!(
            "{label}: a vowel after an `n` (`na`) replaced converted text {rewrote} times in \
             {vowels}"
        ));
    }
    if let Some(note) = marks_note(label, totals) {
        notes.push(note);
    }
    if typist == Typist::Editing {
        notes.push(format!(
            "{label}: {} typos fixed at once, {} with the caret; chose from the candidates {} \
             times ({} words); chosen text shown otherwise {} times{}",
            totals.quick_typos,
            totals.late_typos,
            totals.choices,
            totals.words_chosen,
            totals.overwritten,
            if totals.unedited > 0 {
                format!("; {} sentences typed without edits", totals.unedited)
            } else {
                String::new()
            }
        ));
    }
    notes
}

/// The marks under unsure phrases, if any were shown: per 100 keys, how
/// many appeared, how many were taken away while their text stayed, and
/// how many went with their text; and per 100 sentences, how many were
/// left at the end.
pub(crate) fn marks_note(label: &str, totals: &Totals) -> Option<String> {
    if totals.marks_shown == 0 && totals.marks_at_end == 0 && totals.changes_at_end == 0 {
        return None;
    }
    let keys = totals.keys.max(1) as f64;
    let per_key = |count: usize| 100.0 * count as f64 / keys;
    let sentences = totals.sentences.max(1) as f64;
    Some(format!(
        "{label}: unsure marks per 100 keys: {:.2} shown, {:.2} taken away while their text \
         stayed, {:.2} gone with their text; {:.1} per 100 sentences at the end; lines under \
         what the model changed: {:.1} per 100 sentences at the end, in {} sentences, {} of \
         them right",
        per_key(totals.marks_shown),
        per_key(totals.marks_withdrawn),
        per_key(totals.marks_rewritten),
        100.0 * totals.marks_at_end as f64 / sentences,
        100.0 * totals.changes_at_end as f64 / sentences,
        totals.sentences_changed,
        totals.sentences_changed_right,
    ))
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
            unsure: false,
            model_changed: false,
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
        let reading = pieces.iter().map(|p| p.reading.as_str()).collect();
        let cause = if key { Cause::Key } else { Cause::Between };
        Frame::new(Duration::from_millis(at), reading, pieces, None, cause)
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
    fn haste_is_counted_against_what_waiting_gives() {
        let expected = ["日本語".to_string()];
        let mut haste = Haste::default();
        let mut add = |hasty: &str, settled: &str, dictionary: &str| {
            haste.add(hasty, settled, dictionary, &expected);
            (
                haste.differs,
                [haste.worse, haste.better, haste.further, haste.nearer],
                haste.below_dictionary,
            )
        };
        // Nothing lost, also where both are wrong.
        assert_eq!(add("日本語", "日本語", "日本語"), (0, [0; 4], 0));
        assert_eq!(add("にほん五", "にほん五", "日本語"), (0, [0; 4], 0));
        assert_eq!(add("にほん五", "日本語", "日本語"), (1, [1, 0, 0, 0], 1));
        assert_eq!(add("日本後", "日本語", "日本後"), (2, [2, 0, 0, 0], 1));
        assert_eq!(add("日本語", "にほんご", "日本語"), (3, [2, 1, 0, 0], 1));
        assert_eq!(add("にほん五", "日本後", "日本後"), (4, [2, 1, 1, 0], 1));
        assert_eq!(add("日本後", "二本五", "日本語"), (5, [2, 1, 1, 1], 2));
        assert_eq!(haste.sentences, 7);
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
    fn an_edit_in_the_middle_is_not_a_rewrite_of_what_follows() {
        // 今日|は|いい: a typo き in the middle is deleted with the caret.
        let frames = vec![
            frame(
                100,
                true,
                vec![
                    piece(0, "きょう", "今日", State::Verified),
                    piece(3, "き", "木", State::Verified),
                    piece(4, "は", "は", State::Verified),
                    piece(5, "いい", "井伊", State::Draft),
                ],
            ),
            frame(
                300,
                true,
                vec![
                    piece(0, "きょう", "今日", State::Verified),
                    piece(3, "は", "は", State::Verified),
                    piece(4, "いい", "井伊", State::Draft),
                ],
            ),
            // The words after the edit change between keys: a rewrite.
            frame(
                400,
                false,
                vec![
                    piece(0, "きょう", "今日", State::Verified),
                    piece(3, "は", "は", State::Verified),
                    piece(4, "いい", "いい", State::Verified),
                ],
            ),
        ];
        let mut totals = Totals::default();
        measure(
            &frames,
            Some(&reference()),
            &item(),
            Duration::from_millis(500),
            &AtEnter::default(),
            None,
            &mut totals,
        );
        assert_eq!((totals.rewrites_on_key, totals.rewrites_between), (0, 1));
        assert_eq!(totals.reverted, 0);
        assert_eq!(unchanged("きょうきはいい", "きょうはいい"), (3, 3));
        assert_eq!(unchanged("きょう", "きょうは"), (3, 0));
        assert_eq!(unchanged("ああ", "あああ"), (2, 0));
    }

    #[test]
    fn the_editing_typist_ends_with_the_reading_it_meant() {
        let table = Arc::new(RomajiTable::default_table());
        let reading = "きょうはいいてんきですね。あしたもはれるといいですね。";
        let script = Script::new(&table, reading);
        let (mut quick, mut late) = (0, 0);
        for seed in 0..200 {
            let times = script.times(Pace::Bursty, seed);
            let (actions, q, l) = actions(&table, &script, &times, Typist::Editing, seed, reading);
            quick += q;
            late += l;
            assert!(actions.windows(2).all(|pair| pair[0].at <= pair[1].at));
            let mut editor = Editor::new(&table);
            for action in &actions {
                editor.apply(&action.act);
            }
            assert_eq!(editor.reading(), reading);
            assert_eq!(editor.caret(), None);
            // It looks after each 。 and once more before Enter.
            let looks = actions.iter().filter(|a| a.act == Act::Look).count();
            assert_eq!(looks, 3);
        }
        assert!(quick > 100 && late > 30, "{quick} {late}");
        let (exact, q, l) = actions(
            &table,
            &script,
            &script.times(Pace::Bursty, 1),
            Typist::Exact,
            1,
            reading,
        );
        assert_eq!((exact.len(), q, l), (script.keys.len(), 0, 0));
    }

    #[test]
    fn the_typist_chooses_up_to_the_last_wrong_word_before_the_caret() {
        let reference = reference();
        let pieces = [
            piece(0, "きょう", "教", State::Draft),
            piece(3, "は", "は", State::Draft),
            piece(4, "いい", "良い", State::Draft),
            piece(6, "てん", "点", State::Draft),
        ];
        let reading = "きょうはいいてん";
        let words = |list: &[(usize, &str)]| -> Option<Vec<(usize, String)>> {
            Some(list.iter().map(|(n, t)| (*n, t.to_string())).collect())
        };
        // てん is not typed to its end: up to いい.
        assert_eq!(
            choice(&pieces, reading, None, &reference, "きょうはいいてんき"),
            words(&[(3, "今日"), (1, "は"), (2, "いい")])
        );
        // The caret after は: only 今日.
        assert_eq!(
            choice(&pieces, reading, Some(4), &reference, "きょうはいいてんき"),
            words(&[(3, "今日")])
        );
        // Nothing wrong before the caret.
        assert_eq!(
            choice(&pieces[1..2], "は", None, &reference, "はいいてんき"),
            None
        );

        let decided = ("きょうは".to_string(), "今日は".to_string());
        let shown = [
            piece(0, "きょう", "今日", State::Manual),
            piece(3, "は", "は", State::Manual),
            piece(4, "いい", "良い", State::Draft),
        ];
        assert!(shows_choice(&shown, "きょうはいい", None, &decided));
        let otherwise = [
            piece(0, "きょう", "今日", State::Manual),
            piece(3, "はい", "肺", State::Draft),
        ];
        assert!(!shows_choice(&otherwise, "きょうはい", None, &decided));
        // Deleted into, or the caret inside: not judged.
        assert!(shows_choice(&otherwise, "きょう", None, &decided));
        assert!(shows_choice(&otherwise, "きょうはい", Some(2), &decided));
    }

    #[test]
    fn paces_and_speeds_are_parsed() {
        assert_eq!(
            Pace::parse("120"),
            Ok(Pace::Even(Duration::from_millis(120)))
        );
        assert_eq!(Pace::parse("bursty"), Ok(Pace::Bursty));
        assert_eq!(
            Pace::parse("uneven400"),
            Ok(Pace::Uneven(Duration::from_millis(400)))
        );
        assert!(Pace::parse("uneven").is_err() && Pace::parse("uneven0").is_err());
        assert!(Pace::parse("0").is_err() && Pace::parse("fast").is_err());
        assert_eq!(Speed::parse("none"), Ok(Speed::NoModel));
        assert_eq!(Speed::parse("instant"), Ok(Speed::Times(0.0)));
        assert_eq!(Speed::parse("2.5"), Ok(Speed::Times(2.5)));
        assert!(Speed::parse("-1").is_err());
        assert_eq!(Typist::parse("editing"), Ok(Typist::Editing));
        assert!(Typist::parse("sloppy").is_err());
    }
}
