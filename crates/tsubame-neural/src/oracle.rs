//! A scorer that is told the answers.
//!
//! [`OracleScorer`] plays a model that always prefers a given text for a
//! given reading. It is used in two ways:
//!
//! * as the model in tests, so that the verification loop, the lane and the
//!   command-line tool are tested on every platform without llama.cpp or
//!   model weights;
//! * as an analysis tool: run with the accepted outputs of a benchmark, it
//!   shows what the loop could reach with a perfect model, that is, what the
//!   lattice allows.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::scorer::{
    Canceller, CompleteRequest, Completion, Disagreement, Score, ScoreError, ScoreRequest, Scorer,
    Usage,
};

/// A stand-in model with known preferences.
#[derive(Debug, Clone, Default)]
pub struct OracleScorer {
    /// reading → acceptable texts, most preferred first.
    preferred: HashMap<String, Vec<String>>,
    canceller: Canceller,
    /// Pretend each call takes this long (checked against the canceller).
    delay: Duration,
    /// Every request scored, for tests to inspect.
    pub seen: Vec<ScoreRequest>,
}

impl OracleScorer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes the oracle prefer `texts` (best first) for `reading`. For a
    /// reading it was told nothing about, it agrees with any draft.
    pub fn prefer<T: Into<String>>(&mut self, reading: &str, texts: impl IntoIterator<Item = T>) {
        self.preferred.insert(
            reading.to_string(),
            texts.into_iter().map(Into::into).collect(),
        );
    }

    /// Builder form of [`OracleScorer::prefer`].
    pub fn with(mut self, reading: &str, text: &str) -> Self {
        self.prefer(reading, [text]);
        self
    }

    /// Makes every call take `delay`, in small sleeps that notice
    /// cancellation.
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    fn wait(&self) -> Result<(), ScoreError> {
        // By the clock: a sleep of a millisecond can take several.
        let deadline = Instant::now() + self.delay;
        loop {
            if self.canceller.is_cancelled() {
                return Err(ScoreError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The acceptable text that shares the longest start with `draft`.
    fn target(&self, reading: &str, draft: &str) -> Option<&str> {
        self.preferred
            .get(reading)?
            .iter()
            .map(|text| (common_prefix(text, draft), text))
            // Ties go to the earlier, more preferred text.
            .reduce(|best, next| if next.0 > best.0 { next } else { best })
            .map(|(_, text)| text.as_str())
    }
}

/// Length in bytes of the longest common prefix, on a character boundary.
fn common_prefix(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((at, _), _)| at)
}

impl Scorer for OracleScorer {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        self.wait()?;
        self.seen.push(request.clone());
        let chars = request.draft.chars().count() as u32;
        let mut score = Score {
            usage: Usage {
                evaluated: chars,
                reused: 0,
                passes: 1,
            },
            ..Score::default()
        };
        if let Some(target) = self.target(&request.reading, &request.draft) {
            let at = common_prefix(target, &request.draft);
            // The oracle has no opinion past the end of its text.
            if let Some(next) = target[at..].chars().next()
                && at < request.draft.len()
            {
                score.disagreements.push(Disagreement {
                    at,
                    proposal: next.to_string(),
                    margin: 10.0,
                });
                score.log_prob = -10.0;
            }
        }
        Ok(score)
    }

    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
        self.wait()?;
        let rest = self
            .preferred
            .get(&request.reading)
            .and_then(|texts| texts.iter().find_map(|t| t.strip_prefix(&request.prefix)))
            .unwrap_or("");
        let text: String = rest.chars().take(request.max_chars).collect();
        Ok(Completion {
            finished: text.len() == rest.len(),
            usage: Usage {
                evaluated: text.chars().count() as u32,
                reused: 0,
                passes: text.chars().count() as u32,
            },
            text,
        })
    }

    fn canceller(&self) -> Canceller {
        self.canceller.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(reading: &str, draft: &str) -> ScoreRequest {
        ScoreRequest {
            left_context: String::new(),
            reading: reading.to_string(),
            draft: draft.to_string(),
        }
    }

    #[test]
    fn disagrees_at_the_first_difference() {
        let mut oracle = OracleScorer::new().with("きょうは", "今日は");
        let score = oracle.score(&request("きょうは", "教派")).unwrap();
        assert_eq!(score.disagreements.len(), 1);
        assert_eq!(score.disagreements[0].at, 0);
        assert_eq!(score.disagreements[0].proposal, "今");

        let score = oracle.score(&request("きょうは", "今日歯")).unwrap();
        assert_eq!(score.disagreements[0].at, "今日".len());
        assert_eq!(score.disagreements[0].proposal, "は");

        assert!(
            oracle
                .score(&request("きょうは", "今日は"))
                .unwrap()
                .disagreements
                .is_empty()
        );
        // Unknown readings are accepted as they are.
        assert!(
            oracle
                .score(&request("てんき", "転機"))
                .unwrap()
                .disagreements
                .is_empty()
        );
    }

    #[test]
    fn follows_the_closest_acceptable_text() {
        let mut oracle = OracleScorer::new();
        oracle.prefer("いい", ["良い", "いい"]);
        assert!(
            oracle
                .score(&request("いい", "いい"))
                .unwrap()
                .disagreements
                .is_empty()
        );
        let score = oracle.score(&request("いい", "胃い")).unwrap();
        assert_eq!(score.disagreements[0].proposal, "良");
    }

    #[test]
    fn completes_its_text() {
        let mut oracle = OracleScorer::new().with("きょうは", "今日は");
        let request = |max_chars| CompleteRequest {
            left_context: String::new(),
            reading: "きょうは".to_string(),
            prefix: "今".to_string(),
            max_chars,
        };
        let all = oracle.complete(&request(10)).unwrap();
        assert_eq!((all.text.as_str(), all.finished), ("日は", true));
        let cut = oracle.complete(&request(1)).unwrap();
        assert_eq!((cut.text.as_str(), cut.finished), ("日", false));
    }

    #[test]
    fn cancellation_interrupts_a_slow_call() {
        let mut oracle = OracleScorer::new().with_delay(Duration::from_secs(30));
        oracle.canceller().cancel();
        assert_eq!(
            oracle.score(&request("あ", "あ")),
            Err(ScoreError::Cancelled)
        );
    }
}
