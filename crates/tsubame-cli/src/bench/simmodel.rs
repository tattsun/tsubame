//! A model whose *answers* are real and whose *speed* is a parameter.
//!
//! The display simulation ([`super::live`]) asks how a policy behaves when
//! the model takes 20 ms, 70 ms or half a second per key. Running the model
//! at those speeds is not possible, and the machine that happens to run the
//! benchmark is not a fair sample anyway (hosted CI runners differ widely
//! between runs of the same code). So the two are separated:
//!
//! * **What the model says** comes from the real scorer (or the oracle), and
//!   is remembered: a scorer's answer depends only on the request, so the
//!   same draft is never scored twice, however many policies are simulated.
//! * **How long it takes** is charged to a virtual clock: a fixed time per
//!   forward pass plus a time per token that has to be evaluated, where the
//!   tokens are counted the way the key-value cache would leave them (the
//!   prompt up to its first difference from the previous one is free).
//!
//! The verifier reads the same virtual clock for its time budget, and under a
//! policy with `interrupt=on` a request is interrupted when the clock reaches
//! the moment the simulated typist next changes the reading. Nothing in a
//! simulated run depends on how fast this machine is.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tsubame_neural::{
    Canceller, Clock, CompleteRequest, Completion, Disagreement, Score, ScoreError, ScoreRequest,
    Scorer, Usage,
};

/// The simulated time, shared by the scorer, the verifier's clock and the
/// simulation.
#[derive(Debug, Clone, Default)]
pub struct VirtualTime(Arc<AtomicU64>);

impl VirtualTime {
    pub fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::Relaxed))
    }

    pub fn set(&self, now: Duration) {
        self.0.store(nanos(now), Ordering::Relaxed);
    }

    /// A clock for [`tsubame_neural::Verifier::with_clock`].
    pub fn clock(&self) -> Clock {
        let time = self.clone();
        Clock::new(move || time.now())
    }
}

fn nanos(time: Duration) -> u64 {
    u64::try_from(time.as_nanos()).unwrap_or(u64::MAX)
}

/// What one forward pass costs on the virtual clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cost {
    /// Per pass, whatever its length.
    pub pass: Duration,
    /// Per token that is not already in the key-value cache.
    pub token: Duration,
}

impl Cost {
    pub const FREE: Cost = Cost {
        pass: Duration::ZERO,
        token: Duration::ZERO,
    };

    pub fn scaled(self, factor: f64) -> Cost {
        Cost {
            pass: self.pass.mul_f64(factor),
            token: self.token.mul_f64(factor),
        }
    }

    fn of(self, tokens: usize) -> Duration {
        self.pass + self.token * u32::try_from(tokens).unwrap_or(u32::MAX)
    }
}

type ScoreKey = (String, String, String);
type CompleteKey = (String, String, String, usize);

/// Wraps a scorer: remembers its answers and, when a [`Cost`] is set, bills
/// them to the virtual clock instead of letting real time decide.
#[derive(Debug)]
pub struct SimScorer<S> {
    inner: S,
    scores: HashMap<ScoreKey, Score>,
    completions: HashMap<CompleteKey, Completion>,
    time: VirtualTime,
    /// `None`: pass every call through to the scorer, at its real speed and
    /// with its real usage numbers (the timing parts of the benchmark).
    cost: Option<Cost>,
    /// The virtual moment at which the running request is interrupted.
    cancel_at: Duration,
    /// The prompt the simulated key-value cache holds.
    cached: Vec<char>,
    /// Real calls made: (tokens the scorer says it evaluated, nanoseconds).
    real: Vec<(u32, u64)>,
    /// Answers not yet written to the cache file.
    unsaved: usize,
}

/// Characters of left context the zenz prompt keeps; only used to count
/// tokens the way the real scorer's cache would.
const CONTEXT_CHARS: usize = 40;

impl<S: Scorer> SimScorer<S> {
    pub fn new(inner: S, time: VirtualTime) -> Self {
        SimScorer {
            inner,
            scores: HashMap::new(),
            completions: HashMap::new(),
            time,
            cost: None,
            cancel_at: Duration::MAX,
            cached: Vec::new(),
            real: Vec::new(),
            unsaved: 0,
        }
    }

    /// Bills calls to the virtual clock at `cost`; `None` goes back to
    /// passing them through.
    pub fn set_cost(&mut self, cost: Option<Cost>) {
        self.cost = cost;
    }

    /// The running request is interrupted once the virtual clock would pass
    /// `at`. `Duration::MAX`: never.
    pub fn interrupt_at(&mut self, at: Duration) {
        self.cancel_at = at;
    }

    /// Empties the simulated key-value cache (a new composition).
    pub fn forget_prompt(&mut self) {
        self.cached.clear();
    }

    /// Least-squares fit of the real calls' time against the tokens they
    /// evaluated: (per pass, per token, calls). `None` with too few calls or
    /// no spread to fit.
    pub fn measured_cost(&self) -> Option<(Cost, usize)> {
        let n = self.real.len() as f64;
        if self.real.len() < 50 {
            return None;
        }
        let (sx, sy) = self.real.iter().fold((0.0, 0.0), |(sx, sy), &(x, y)| {
            (sx + f64::from(x), sy + y as f64)
        });
        let (mx, my) = (sx / n, sy / n);
        let (sxx, sxy) = self.real.iter().fold((0.0, 0.0), |(sxx, sxy), &(x, y)| {
            let dx = f64::from(x) - mx;
            (sxx + dx * dx, sxy + dx * (y as f64 - my))
        });
        if sxx <= 0.0 {
            return None;
        }
        let slope = (sxy / sxx).max(0.0);
        let intercept = (my - slope * mx).max(0.0);
        Some((
            Cost {
                pass: Duration::from_nanos(intercept as u64),
                token: Duration::from_nanos(slope as u64),
            },
            self.real.len(),
        ))
    }

    /// Number of remembered answers.
    pub fn remembered(&self) -> usize {
        self.scores.len() + self.completions.len()
    }

    fn charge(&mut self, cost: Duration) -> Result<(), ScoreError> {
        let now = self.time.now();
        let done = now.saturating_add(cost);
        if done > self.cancel_at {
            self.time.set(now.max(self.cancel_at));
            return Err(ScoreError::Cancelled);
        }
        self.time.set(done);
        Ok(())
    }

    /// Reads answers saved by [`SimScorer::save`]. A missing file is not an
    /// error: it is written at the end of the run.
    pub fn load(&mut self, path: &str) -> Result<usize, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(format!("reading {path}: {error}")),
        };
        let mut count = 0;
        for (number, line) in text.lines().enumerate() {
            let bad = || format!("{path}:{}: not a line of a score cache", number + 1);
            let fields: Vec<String> = line.split('\t').map(unescape).collect();
            match fields.first().map(String::as_str) {
                Some("S") if fields.len() >= 6 => {
                    let count_field: usize = fields[5].parse().map_err(|_| bad())?;
                    if fields.len() != 6 + 3 * count_field {
                        return Err(bad());
                    }
                    let mut disagreements = Vec::with_capacity(count_field);
                    for chunk in fields[6..].chunks(3) {
                        disagreements.push(Disagreement {
                            at: chunk[0].parse().map_err(|_| bad())?,
                            proposal: chunk[1].clone(),
                            margin: chunk[2].parse().map_err(|_| bad())?,
                        });
                    }
                    self.scores.insert(
                        (fields[1].clone(), fields[2].clone(), fields[3].clone()),
                        Score {
                            disagreements,
                            log_prob: fields[4].parse().map_err(|_| bad())?,
                            usage: Usage::default(),
                        },
                    );
                }
                Some("C") if fields.len() == 7 => {
                    self.completions.insert(
                        (
                            fields[1].clone(),
                            fields[2].clone(),
                            fields[3].clone(),
                            fields[4].parse().map_err(|_| bad())?,
                        ),
                        Completion {
                            finished: fields[5] == "1",
                            text: fields[6].clone(),
                            usage: Usage::default(),
                        },
                    );
                }
                _ => return Err(bad()),
            }
            count += 1;
        }
        self.unsaved = 0;
        Ok(count)
    }

    /// Writes every remembered answer to `path` if there are new ones.
    /// Returns how many were new.
    pub fn save(&mut self, path: &str) -> Result<usize, String> {
        if self.unsaved == 0 {
            return Ok(0);
        }
        let mut lines: Vec<String> = Vec::with_capacity(self.remembered());
        for ((context, reading, draft), score) in &self.scores {
            let mut line = format!(
                "S\t{}\t{}\t{}\t{:?}\t{}",
                escape(context),
                escape(reading),
                escape(draft),
                score.log_prob,
                score.disagreements.len()
            );
            for d in &score.disagreements {
                line.push_str(&format!(
                    "\t{}\t{}\t{:?}",
                    d.at,
                    escape(&d.proposal),
                    d.margin
                ));
            }
            lines.push(line);
        }
        for ((context, reading, prefix, max_chars), completion) in &self.completions {
            lines.push(format!(
                "C\t{}\t{}\t{}\t{max_chars}\t{}\t{}",
                escape(context),
                escape(reading),
                escape(prefix),
                u8::from(completion.finished),
                escape(&completion.text)
            ));
        }
        // A stable order, so that two runs over the same sentences write
        // the same file.
        lines.sort_unstable();
        let mut text = lines.join("\n");
        text.push('\n');
        std::fs::write(path, text).map_err(|e| format!("writing {path}: {e}"))?;
        Ok(std::mem::take(&mut self.unsaved))
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

impl<S: Scorer> Scorer for SimScorer<S> {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        let key = (
            request.left_context.clone(),
            request.reading.clone(),
            request.draft.clone(),
        );
        let Some(cost) = self.cost else {
            let started = Instant::now();
            let score = self.inner.score(request)?;
            self.real
                .push((score.usage.evaluated, nanos(started.elapsed())));
            if self.scores.insert(key, score.clone()).is_none() {
                self.unsaved += 1;
            }
            return Ok(score);
        };

        // What the key-value cache would have to evaluate: everything from
        // the first character that differs from the previous prompt.
        let context = request.left_context.chars().count();
        let prompt: Vec<char> = request
            .left_context
            .chars()
            .skip(context.saturating_sub(CONTEXT_CHARS))
            .chain(std::iter::once('\u{ee00}'))
            .chain(request.reading.chars())
            .chain(std::iter::once('\u{ee01}'))
            .chain(request.draft.chars())
            .collect();
        let reused = prompt
            .iter()
            .zip(&self.cached)
            .take_while(|(a, b)| a == b)
            .count();
        let evaluated = (prompt.len() - reused).max(1);
        self.charge(cost.of(evaluated))?;
        self.cached = prompt;

        let mut score = match self.scores.get(&key) {
            Some(score) => score.clone(),
            None => {
                let started = Instant::now();
                let score = self.inner.score(request)?;
                self.real
                    .push((score.usage.evaluated, nanos(started.elapsed())));
                self.scores.insert(key, score.clone());
                self.unsaved += 1;
                score
            }
        };
        score.usage = Usage {
            evaluated: evaluated as u32,
            reused: reused as u32,
            passes: 1,
        };
        Ok(score)
    }

    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
        let key = (
            request.left_context.clone(),
            request.reading.clone(),
            request.prefix.clone(),
            request.max_chars,
        );
        let cached = self.completions.get(&key).cloned();
        let completion = match cached {
            Some(completion) => completion,
            None => {
                let completion = self.inner.complete(request)?;
                self.completions.insert(key, completion.clone());
                self.unsaved += 1;
                completion
            }
        };
        if let Some(cost) = self.cost {
            // One forward pass per character written.
            let passes = completion.text.chars().count().max(1);
            self.charge(cost.of(1) * passes as u32)?;
        }
        Ok(completion)
    }

    fn canceller(&self) -> Canceller {
        self.inner.canceller()
    }

    fn set_cache_reuse(&mut self, reuse: bool) {
        self.inner.set_cache_reuse(reuse);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsubame_neural::OracleScorer;

    fn request(reading: &str, draft: &str) -> ScoreRequest {
        ScoreRequest {
            left_context: String::new(),
            reading: reading.to_string(),
            draft: draft.to_string(),
        }
    }

    const COST: Cost = Cost {
        pass: Duration::from_millis(10),
        token: Duration::from_millis(1),
    };

    #[test]
    fn calls_are_billed_to_the_virtual_clock() {
        let time = VirtualTime::default();
        let mut scorer =
            SimScorer::new(OracleScorer::new().with("きょうは", "今日は"), time.clone());
        scorer.set_cost(Some(COST));
        time.set(Duration::from_millis(100));

        // Two markers, four kana, two characters of draft: eight tokens.
        let score = scorer.score(&request("きょうは", "教派")).unwrap();
        assert_eq!(score.disagreements[0].proposal, "今");
        assert_eq!(score.usage.evaluated, 8);
        assert_eq!(time.now(), Duration::from_millis(118));

        // The next draft shares the prompt up to the draft itself.
        let score = scorer.score(&request("きょうは", "今日は")).unwrap();
        assert!(score.disagreements.is_empty());
        assert_eq!((score.usage.evaluated, score.usage.reused), (3, 6));
        assert_eq!(time.now(), Duration::from_millis(131));

        // A new composition starts with an empty cache.
        scorer.forget_prompt();
        scorer.score(&request("きょうは", "今日は")).unwrap();
        assert_eq!(time.now(), Duration::from_millis(131 + 19));
    }

    #[test]
    fn answers_are_remembered_and_the_model_is_asked_once() {
        let time = VirtualTime::default();
        let mut scorer = SimScorer::new(OracleScorer::new().with("きょうは", "今日は"), time);
        scorer.set_cost(Some(Cost::FREE));
        for _ in 0..3 {
            scorer.score(&request("きょうは", "教派")).unwrap();
        }
        assert_eq!(scorer.inner.seen.len(), 1);
        assert_eq!(scorer.remembered(), 1);
    }

    #[test]
    fn a_request_is_interrupted_at_the_given_moment() {
        let time = VirtualTime::default();
        let mut scorer = SimScorer::new(OracleScorer::new(), time.clone());
        scorer.set_cost(Some(COST));
        scorer.interrupt_at(Duration::from_millis(15));
        assert_eq!(
            scorer.score(&request("きょうは", "今日は")),
            Err(ScoreError::Cancelled)
        );
        // The clock stops at the interruption, and nothing was cached.
        assert_eq!(time.now(), Duration::from_millis(15));
        scorer.interrupt_at(Duration::MAX);
        let score = scorer.score(&request("きょうは", "今日は")).unwrap();
        assert_eq!(score.usage.reused, 0);
    }

    #[test]
    fn the_cache_file_round_trips() {
        let dir = std::env::temp_dir().join(format!("tsubame-simmodel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scores.tsv");
        let path = path.to_str().unwrap();

        let mut oracle = OracleScorer::new();
        oracle.prefer("たぶ\tと", ["タブ\\と\n改行"]);
        let mut first = SimScorer::new(oracle, VirtualTime::default());
        assert_eq!(first.load(path), Ok(0));
        first.set_cost(Some(Cost::FREE));
        let tricky = ScoreRequest {
            left_context: "左\t文脈".to_string(),
            reading: "たぶ\tと".to_string(),
            draft: "たぶと".to_string(),
        };
        let expected = first.score(&tricky).unwrap();
        let completion = CompleteRequest {
            left_context: String::new(),
            reading: "たぶ\tと".to_string(),
            prefix: "タブ".to_string(),
            max_chars: 8,
        };
        let completed = first.complete(&completion).unwrap();
        assert_eq!(first.save(path), Ok(2));
        assert_eq!(first.save(path), Ok(0));

        // A scorer that knows nothing answers from the file.
        let mut second = SimScorer::new(OracleScorer::new(), VirtualTime::default());
        assert_eq!(second.load(path), Ok(2));
        second.set_cost(Some(Cost::FREE));
        let again = second.score(&tricky).unwrap();
        assert_eq!(again.disagreements, expected.disagreements);
        assert_eq!(second.complete(&completion).unwrap().text, completed.text);
        assert!(second.inner.seen.is_empty());

        std::fs::write(path, "X\tnot a cache\n").unwrap();
        assert!(second.load(path).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_measured_cost_is_a_line_through_the_calls() {
        let mut scorer = SimScorer::new(OracleScorer::new(), VirtualTime::default());
        assert!(scorer.measured_cost().is_none());
        // 5 ms per pass and 0.5 ms per token, exactly.
        for tokens in 0..100u32 {
            scorer
                .real
                .push((tokens, 5_000_000 + 500_000 * u64::from(tokens)));
        }
        let (cost, calls) = scorer.measured_cost().unwrap();
        assert_eq!(calls, 100);
        assert!((cost.pass.as_secs_f64() - 0.005).abs() < 1e-6);
        assert!((cost.token.as_secs_f64() - 0.0005).abs() < 1e-7);
    }
}
