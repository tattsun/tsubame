//! Adapting the policy's two time constants to the machine and the user.
//!
//! [`Config::patience`] is how long a word waits in kana for the model. It
//! should cover the time the model usually takes on this machine: much less
//! and the dictionary's draft flashes up before nearly every verified word,
//! much more and a word that the model will not answer for (it was busy with
//! a newer reading) waits for nothing. [`Config::pause`] is how long without
//! a key counts as a pause; for somebody who types slowly 350 ms is hardly
//! more than the time between two keys.
//!
//! A [`Tuner`] collects what the caller measures (how long verifications
//! took, how far apart keys came) and works out both from the recent past.
//! It is plain arithmetic on what it is told: deterministic, no clock, no
//! thread. The caller applies [`Tuner::tuned`] when a composition starts,
//! so that the behaviour does not shift under the user mid-sentence.

use std::collections::VecDeque;
use std::time::Duration;

use super::Config;

/// How many recent measurements of each kind are kept.
pub const TUNE_WINDOW: usize = 64;
/// Fewer answers than this and [`Config::patience`] stays as configured.
pub const MIN_ANSWERS: usize = 5;
/// Fewer key gaps than this and [`Config::pause`] stays as configured.
pub const MIN_GAPS: usize = 8;
/// Gaps shorter than this are bursts, not typing (see [`Config::burst`]).
pub const SHORTEST_GAP: Duration = Duration::from_millis(15);
/// Gaps longer than this are the user stopping, not typing.
pub const LONGEST_GAP: Duration = Duration::from_millis(1500);
/// [`Config::pause`] is never adapted beyond this.
pub const LONGEST_PAUSE: Duration = Duration::from_millis(1200);

/// Recent measurements of the model and the typist. See [`Live`](super::Live)
/// for how they adapt the time constants.
#[derive(Debug, Clone, Default)]
pub struct Tuner {
    answers: VecDeque<Duration>,
    gaps: VecDeque<Duration>,
}

fn remember(window: &mut VecDeque<Duration>, value: Duration) {
    if window.len() == TUNE_WINDOW {
        window.pop_front();
    }
    window.push_back(value);
}

/// The `percent` percentile (nearest rank) of `values`, which must not be
/// empty.
fn percentile(values: &VecDeque<Duration>, percent: usize) -> Duration {
    let mut sorted: Vec<Duration> = values.iter().copied().collect();
    sorted.sort_unstable();
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted[rank - 1]
}

/// What a [`Tuner`] has worked out, for reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    /// Answers measured (up to [`TUNE_WINDOW`]).
    pub answers: usize,
    /// 90th percentile of the answer times, if there are enough.
    pub answer_p90: Option<Duration>,
    /// Key gaps measured (up to [`TUNE_WINDOW`]).
    pub gaps: usize,
    /// Median gap between two keys, if there are enough.
    pub gap_median: Option<Duration>,
}

impl Tuner {
    /// A tuner that knows nothing yet: [`Tuner::tuned`] returns the
    /// configuration unchanged.
    pub fn new() -> Tuner {
        Tuner::default()
    }

    /// A verification answered `took` after it was ordered. Count only
    /// answers that were used, for the reading they were ordered for.
    pub fn answered(&mut self, took: Duration) {
        remember(&mut self.answers, took);
    }

    /// Two keys of one composition came `gap` apart. Gaps that are bursts or
    /// stops are ignored.
    pub fn key_gap(&mut self, gap: Duration) {
        if (SHORTEST_GAP..=LONGEST_GAP).contains(&gap) {
            remember(&mut self.gaps, gap);
        }
    }

    /// What has been measured so far.
    pub fn tuning(&self) -> Tuning {
        Tuning {
            answers: self.answers.len(),
            answer_p90: (self.answers.len() >= MIN_ANSWERS).then(|| percentile(&self.answers, 90)),
            gaps: self.gaps.len(),
            gap_median: (self.gaps.len() >= MIN_GAPS).then(|| percentile(&self.gaps, 50)),
        }
    }

    /// `base` adapted to what has been measured, if `base.adapt` is on:
    ///
    /// * patience covers nine answers in ten, with a quarter to spare:
    ///   1.25 × the 90th percentile of the recent answer times, kept
    ///   between half and four times the configured value;
    /// * a pause is two and a half times the median gap between keys, never
    ///   shorter than the configured value nor longer than
    ///   [`LONGEST_PAUSE`].
    ///
    /// Each stays as configured until there are enough measurements
    /// ([`MIN_ANSWERS`], [`MIN_GAPS`]).
    pub fn tuned(&self, base: &Config) -> Config {
        let mut config = base.clone();
        if !base.adapt {
            return config;
        }
        let tuning = self.tuning();
        if let (Some(patience), Some(p90)) = (base.patience, tuning.answer_p90) {
            let wanted = p90 * 5 / 4;
            config.patience = Some(wanted.clamp(patience / 2, patience * 4));
        }
        if let Some(median) = tuning.gap_median {
            let wanted = median * 5 / 2;
            config.pause = wanted.clamp(base.pause, LONGEST_PAUSE.max(base.pause));
        }
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn nothing_changes_until_enough_is_known() {
        let mut tuner = Tuner::new();
        let base = Config::steady();
        for _ in 0..MIN_ANSWERS - 1 {
            tuner.answered(ms(400));
        }
        for _ in 0..MIN_GAPS - 1 {
            tuner.key_gap(ms(400));
        }
        assert_eq!(tuner.tuned(&base), base);
        tuner.answered(ms(400));
        tuner.key_gap(ms(400));
        let tuned = tuner.tuned(&base);
        assert_eq!(tuned.patience, Some(ms(500)));
        assert_eq!(tuned.pause, ms(1000));
    }

    #[test]
    fn patience_follows_the_model_within_bounds() {
        let base = Config::steady();
        let mut fast = Tuner::new();
        for _ in 0..20 {
            fast.answered(ms(20));
        }
        // Half of 150 ms at least.
        assert_eq!(fast.tuned(&base).patience, Some(ms(75)));

        let mut slow = Tuner::new();
        for _ in 0..20 {
            slow.answered(ms(2000));
        }
        // Four times 150 ms at most.
        assert_eq!(slow.tuned(&base).patience, Some(ms(600)));

        // Nine in ten: one slow answer in ten does not count.
        let mut mixed = Tuner::new();
        for n in 0..20 {
            mixed.answered(if n % 10 == 0 { ms(900) } else { ms(160) });
        }
        assert_eq!(mixed.tuned(&base).patience, Some(ms(200)));
    }

    #[test]
    fn a_pause_is_measured_against_the_typist() {
        let base = Config::steady();
        let mut quick = Tuner::new();
        for _ in 0..20 {
            quick.key_gap(ms(90));
        }
        // Never shorter than configured.
        assert_eq!(quick.tuned(&base).pause, base.pause);

        let mut slow = Tuner::new();
        for _ in 0..20 {
            slow.key_gap(ms(300));
        }
        assert_eq!(slow.tuned(&base).pause, ms(750));

        // Bursts and stops are not typing.
        let mut odd = Tuner::new();
        for _ in 0..20 {
            odd.key_gap(ms(2));
            odd.key_gap(ms(5000));
        }
        assert_eq!(odd.tuning().gaps, 0);
    }

    #[test]
    fn only_a_configuration_that_asks_is_adapted() {
        let mut tuner = Tuner::new();
        for _ in 0..TUNE_WINDOW * 2 {
            tuner.answered(ms(400));
            tuner.key_gap(ms(400));
        }
        assert_eq!(tuner.tuning().answers, TUNE_WINDOW);
        let held = Config::held();
        assert_eq!(tuner.tuned(&held), held);
        let fixed = Config::parse("steady,adapt=off").unwrap();
        assert_eq!(tuner.tuned(&fixed), fixed);
        // Without patience there is nothing to adapt it from.
        let endless = Config::parse("steady,patience=off").unwrap();
        assert_eq!(tuner.tuned(&endless).patience, None);
    }
}
