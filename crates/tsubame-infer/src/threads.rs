//! How many threads the next forward pass runs on.
//!
//! llama.cpp splits every step of a forward pass between its threads, and
//! after each step every thread waits, spinning, until all of them have
//! finished it (`ggml_barrier`; several hundred steps per pass). That is
//! fast when each thread has a processor to itself. When one of them does
//! not, because other programs keep the processors busy and this process
//! runs at lowered priority, the others spin in their time slices waiting
//! for it, and a pass takes as long as the slowest thread's share of a
//! processor allows: on a runner with four cores and three busy threads, a
//! pass on two threads took several times what it took on one. Fewer
//! threads are then both faster and kinder to the other programs, which
//! get back the time the spinning took.
//!
//! [`ThreadPlan`] chooses, before each pass, among the thread counts from
//! the configured one down by halves to one (`4, 2, 1`), by how fast each
//! actually ran:
//!
//! * At start-up each count is timed on the same sentence
//!   ([`ThreadPlan::calibrated`]); the fastest is the first choice. At a
//!   busy moment (signing in) that may already be fewer threads.
//! * A pass on `k` threads that is slower than the next count down has ever
//!   been (per token of the pass), or a pass that is interrupted after
//!   already taking longer than that, moves the plan one count down.
//! * On fewer threads than configured, once a pass has run about as fast as
//!   that count ever did (so there is processor time to spare) and some
//!   time has gone by, one pass tries the next count up. If it beats the
//!   best the lower count ever did, the plan moves up; if not, the next try
//!   waits twice as long, up to [`MAX_HOLD`]. While even one thread runs
//!   slowly, nothing is tried: more threads cannot help then.
//!
//! The times are those of the passes themselves, read from the clock, so
//! the plan needs nothing from the operating system and works the same on
//! every system.

use std::time::{Duration, Instant};

/// Per-pass work that does not depend on the number of tokens (reading the
/// weights once, building the graph), in tokens' worth. Only used to
/// compare passes of different lengths.
const OVERHEAD_TOKENS: f64 = 4.0;

/// First wait before trying more threads again.
pub const FIRST_HOLD: Duration = Duration::from_secs(1);
/// Longest such wait.
pub const MAX_HOLD: Duration = Duration::from_secs(8);

/// A pass counts as running "as fast as ever" within this factor of the
/// best time of its thread count.
const AT_FULL_SPEED: f64 = 1.25;
/// More threads must beat the best of fewer by this factor to be taken.
const CLEARLY_FASTER: f64 = 0.9;

/// How one pass ended, as the plan needs to know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// It ran to the end.
    Finished,
    /// It was stopped before the end; its time is only a lower bound.
    Stopped,
}

/// The choice of thread count; see the module documentation.
#[derive(Debug, Clone)]
pub struct ThreadPlan {
    /// The counts, from the configured one down to one.
    rungs: Vec<usize>,
    /// Index into `rungs` of the count passes run on.
    current: usize,
    /// Per rung: the lowest time per token-equivalent seen, in seconds.
    best: Vec<Option<f64>>,
    /// The next pass tries one rung up.
    probe_next: bool,
    /// The pass that is running is such a try.
    probing: bool,
    /// No try before this.
    probe_after: Option<Instant>,
    hold: Duration,
}

/// One pass's time per token-equivalent, in seconds.
fn unit_cost(tokens: usize, took: Duration) -> f64 {
    took.as_secs_f64() / (tokens as f64 + OVERHEAD_TOKENS)
}

impl ThreadPlan {
    /// A plan for at most `max` threads that has not timed anything yet: it
    /// starts on `max`.
    pub fn new(max: usize) -> ThreadPlan {
        let mut rungs = vec![max.max(1)];
        while let Some(&last) = rungs.last()
            && last > 1
        {
            rungs.push(last / 2);
        }
        let best = vec![None; rungs.len()];
        ThreadPlan {
            rungs,
            current: 0,
            best,
            probe_next: false,
            probing: false,
            probe_after: None,
            hold: FIRST_HOLD,
        }
    }

    /// A plan whose counts were each timed on one pass of `tokens` tokens:
    /// `timings` pairs a count (one of [`ThreadPlan::counts`]) with the time
    /// its pass took. It starts on the fastest.
    pub fn calibrated(max: usize, tokens: usize, timings: &[(usize, Duration)]) -> ThreadPlan {
        let mut plan = ThreadPlan::new(max);
        for &(threads, took) in timings {
            if let Some(rung) = plan.rungs.iter().position(|&n| n == threads) {
                plan.note_best(rung, unit_cost(tokens, took));
            }
        }
        let fastest = (0..plan.rungs.len())
            .filter_map(|rung| plan.best[rung].map(|cost| (rung, cost)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((rung, _)) = fastest {
            plan.current = rung;
        }
        plan
    }

    /// The counts the plan chooses from, the configured one first.
    pub fn counts(&self) -> &[usize] {
        &self.rungs
    }

    /// The count the passes run on now (not counting a try).
    pub fn threads(&self) -> usize {
        self.rungs[self.current]
    }

    /// The count the next pass is to run on. Call once per pass, and
    /// [`ThreadPlan::record`] when it has ended.
    pub fn choose(&mut self) -> usize {
        self.probing = self.probe_next && self.current > 0;
        self.probe_next = false;
        if self.probing {
            self.rungs[self.current - 1]
        } else {
            self.rungs[self.current]
        }
    }

    fn note_best(&mut self, rung: usize, cost: f64) {
        let best = &mut self.best[rung];
        if best.is_none_or(|b| cost < b) {
            *best = Some(cost);
        }
    }

    /// The best time of `rung`, or, if it was never timed, a guess that
    /// errs towards more threads: perfect scaling from a timed neighbour.
    fn best_or_guess(&self, rung: usize) -> Option<f64> {
        if let Some(best) = self.best[rung] {
            return Some(best);
        }
        let threads = self.rungs[rung] as f64;
        (0..self.rungs.len())
            .filter_map(|other| self.best[other].map(|b| b * self.rungs[other] as f64 / threads))
            .reduce(f64::min)
    }

    /// A try failed: the next waits twice as long as the last.
    fn hold_longer(&mut self, now: Instant) {
        self.hold = (self.hold * 2).min(MAX_HOLD);
        self.probe_after = Some(now + self.hold);
    }

    /// Takes in how the pass that [`ThreadPlan::choose`] chose ended: it
    /// evaluated `tokens` tokens and took `took`, ending at `now`.
    pub fn record(&mut self, tokens: usize, took: Duration, outcome: Outcome, now: Instant) {
        let cost = unit_cost(tokens, took);
        if std::mem::take(&mut self.probing) {
            let up = self.current - 1;
            let bar = self.best[self.current].map(|b| b * CLEARLY_FASTER);
            match outcome {
                Outcome::Finished => {
                    self.note_best(up, cost);
                    if bar.is_some_and(|bar| cost < bar) {
                        self.current = up;
                        self.hold = FIRST_HOLD;
                        self.probe_after = None;
                        return;
                    }
                    self.hold_longer(now);
                }
                // Stopped after already losing: as good as a loss. Stopped
                // earlier: nothing learned, try again later.
                Outcome::Stopped if bar.is_some_and(|bar| cost >= bar) => self.hold_longer(now),
                Outcome::Stopped => self.probe_after = Some(now + self.hold),
            }
            return;
        }

        let rung = self.current;
        if outcome == Outcome::Finished {
            self.note_best(rung, cost);
        }
        // Slower than one count down at its best: go down.
        if rung + 1 < self.rungs.len()
            && self
                .best_or_guess(rung + 1)
                .is_some_and(|below| cost > below)
        {
            self.current = rung + 1;
            self.probe_after = Some(now + self.hold);
            return;
        }
        // Below the configured count, and this count ran at full speed:
        // there may be room for more threads.
        if rung > 0
            && outcome == Outcome::Finished
            && self.probe_after.is_none_or(|after| now >= after)
            && self.best[rung].is_some_and(|best| cost <= best * AT_FULL_SPEED)
        {
            self.probe_next = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// A pass of 16 tokens, so that a unit cost is `took / 20`.
    fn pass(plan: &mut ThreadPlan, took_ms: u64, outcome: Outcome, now: Instant) -> usize {
        let threads = plan.choose();
        plan.record(16, MS * took_ms as u32, outcome, now);
        threads
    }

    #[test]
    fn rungs_halve_down_to_one() {
        assert_eq!(ThreadPlan::new(4).counts(), &[4, 2, 1]);
        assert_eq!(ThreadPlan::new(3).counts(), &[3, 1]);
        assert_eq!(ThreadPlan::new(2).counts(), &[2, 1]);
        assert_eq!(ThreadPlan::new(1).counts(), &[1]);
        assert_eq!(ThreadPlan::new(0).counts(), &[1]);
    }

    #[test]
    fn calibration_starts_on_the_fastest() {
        // Idle machine: two threads nearly twice as fast.
        let plan = ThreadPlan::calibrated(2, 40, &[(2, MS * 40), (1, MS * 75)]);
        assert_eq!(plan.threads(), 2);
        // Signing in: two threads that cannot both run lose.
        let plan = ThreadPlan::calibrated(2, 40, &[(2, MS * 300), (1, MS * 80)]);
        assert_eq!(plan.threads(), 1);
        let plan = ThreadPlan::calibrated(4, 40, &[(4, MS * 300), (2, MS * 45), (1, MS * 80)]);
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn stays_on_many_threads_while_they_run_well() {
        let now = Instant::now();
        let mut plan = ThreadPlan::calibrated(2, 16, &[(2, MS * 20), (1, MS * 36)]);
        for i in 0..50 {
            // Noise up to half again the best: still faster than one thread.
            let took = 20 + (i % 3) * 5;
            assert_eq!(
                pass(
                    &mut plan,
                    took,
                    Outcome::Finished,
                    now + MS * 100 * i as u32
                ),
                2
            );
        }
    }

    #[test]
    fn a_slow_pass_moves_down_and_a_try_moves_back_up() {
        let start = Instant::now();
        let at = |ms: u32| start + MS * ms;
        let mut plan = ThreadPlan::calibrated(2, 16, &[(2, MS * 20), (1, MS * 36)]);
        // Contention: two threads take 150 ms.
        assert_eq!(pass(&mut plan, 150, Outcome::Finished, at(0)), 2);
        assert_eq!(plan.threads(), 1);
        // One thread at full speed, but within a second: no try yet.
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(500)), 1);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(1100)), 1);
        // A second has gone by: the next pass tries two threads, which are
        // still too slow.
        assert_eq!(pass(&mut plan, 140, Outcome::Finished, at(1300)), 2);
        assert_eq!(plan.threads(), 1);
        // The next try waits two seconds.
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(3000)), 1);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(3400)), 1);
        assert_eq!(pass(&mut plan, 130, Outcome::Finished, at(3600)), 2);
        assert_eq!(plan.threads(), 1);
        // Then four, then eight at most.
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(7500)), 1);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(7700)), 1);
        assert_eq!(pass(&mut plan, 130, Outcome::Finished, at(7800)), 2);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(15_700)), 1);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(15_900)), 1);
        assert_eq!(pass(&mut plan, 130, Outcome::Finished, at(16_000)), 2);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(23_900)), 1);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(24_100)), 1);
        // The other programs are gone: two threads win and stay.
        assert_eq!(pass(&mut plan, 21, Outcome::Finished, at(24_200)), 2);
        assert_eq!(plan.threads(), 2);
        assert_eq!(pass(&mut plan, 20, Outcome::Finished, at(24_300)), 2);
        assert_eq!(plan.threads(), 2);
        // And the wait before a try is back to one second.
        assert_eq!(pass(&mut plan, 150, Outcome::Finished, at(30_000)), 2);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(31_100)), 1);
        assert_eq!(pass(&mut plan, 21, Outcome::Finished, at(31_200)), 2);
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn a_stopped_try_is_tried_again_unless_it_had_already_lost() {
        let start = Instant::now();
        let at = |ms: u32| start + MS * ms;
        let mut plan = ThreadPlan::calibrated(2, 16, &[(2, MS * 20), (1, MS * 36)]);
        pass(&mut plan, 150, Outcome::Finished, at(0));
        pass(&mut plan, 36, Outcome::Finished, at(1100));
        // The try is stopped early by a newer request: nothing learned.
        assert_eq!(pass(&mut plan, 10, Outcome::Stopped, at(1120)), 2);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(2200)), 1);
        // Stopped after it had already taken longer than one thread does.
        assert_eq!(pass(&mut plan, 100, Outcome::Stopped, at(2400)), 2);
        assert_eq!(plan.threads(), 1);
        // That counts as lost: the next try waits two seconds.
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(3500)), 1);
        assert_eq!(plan.choose(), 1);
    }

    #[test]
    fn interrupted_passes_count_once_they_are_already_too_slow() {
        let start = Instant::now();
        let mut plan = ThreadPlan::calibrated(2, 16, &[(2, MS * 20), (1, MS * 36)]);
        // Stopped by the next key after 30 ms: could still have been fine.
        assert_eq!(pass(&mut plan, 30, Outcome::Stopped, start), 2);
        assert_eq!(plan.threads(), 2);
        // Stopped after 120 ms: already slower than one thread.
        assert_eq!(pass(&mut plan, 120, Outcome::Stopped, start + MS * 120), 2);
        assert_eq!(plan.threads(), 1);
    }

    #[test]
    fn no_try_while_even_one_thread_is_slow() {
        let start = Instant::now();
        let mut plan = ThreadPlan::calibrated(2, 16, &[(2, MS * 20), (1, MS * 36)]);
        pass(&mut plan, 300, Outcome::Finished, start);
        assert_eq!(plan.threads(), 1);
        // Every processor busy: one thread gets a tenth of one.
        for i in 1..30u32 {
            assert_eq!(
                pass(&mut plan, 360, Outcome::Finished, start + MS * 500 * i),
                1
            );
        }
    }

    #[test]
    fn a_contended_start_recovers() {
        let start = Instant::now();
        // Calibrated while signing in: everything slow, two threads worst.
        let mut plan = ThreadPlan::calibrated(2, 16, &[(2, MS * 400), (1, MS * 120)]);
        assert_eq!(plan.threads(), 1);
        // The machine calms down: one thread gets faster than it ever was,
        // which is full speed for it.
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, start + MS * 5000), 1);
        assert_eq!(pass(&mut plan, 21, Outcome::Finished, start + MS * 5100), 2);
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn four_threads_step_down_one_count_at_a_time() {
        let start = Instant::now();
        let mut plan = ThreadPlan::calibrated(4, 16, &[(4, MS * 14), (2, MS * 20), (1, MS * 36)]);
        assert_eq!(plan.threads(), 4);
        pass(&mut plan, 100, Outcome::Finished, start);
        assert_eq!(plan.threads(), 2);
        pass(&mut plan, 20, Outcome::Finished, start + MS * 100);
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn an_untimed_count_is_guessed_from_its_neighbours() {
        let start = Instant::now();
        let mut plan = ThreadPlan::new(2);
        // Two threads at 20 ms; one thread never timed, guessed at 40 ms.
        pass(&mut plan, 20, Outcome::Finished, start);
        pass(&mut plan, 35, Outcome::Finished, start);
        assert_eq!(plan.threads(), 2);
        pass(&mut plan, 45, Outcome::Finished, start);
        assert_eq!(plan.threads(), 1);
    }
}
