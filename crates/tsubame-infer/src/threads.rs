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
//! * At start-up each count scores the same sentence
//!   ([`ThreadPlan::calibrated`]); the count that took the least time in all
//!   is the first choice. At a busy moment (signing in) that may already be
//!   fewer threads.
//! * Two passes in a row on `k` threads that are clearly slower than the
//!   next count down has ever been on a pass of about their length (a pass
//!   that is interrupted after already taking that long counts as one) move
//!   the plan one count down. ("Clearly": by a fifth. Threads that cannot
//!   all run make every pass several times slower; one slow pass among fast
//!   ones is a thread that was held up for a moment, and on a machine with
//!   cores to spare going down for it cost more than it saved: on the
//!   runners with two busy threads beside four cores, it cost 6 to 12 points
//!   of keys verified in time.)
//! * On fewer threads than configured, once some time has gone by, a pass
//!   that took less than twice what that count ever took on such a pass
//!   (its threads get a processor most of the time) is followed by one
//!   that tries the next count up. If that try beats what the lower count
//!   does now (the best of its last few passes of about that length), the
//!   plan moves up; if not, the next try waits twice as long, up to
//!   [`MAX_HOLD`]. While even one thread is starved (every core busy, and a
//!   thread of lowered priority gets about a tenth of one), nothing is
//!   tried: more threads cannot help then.
//!
//! "What the lower count does now", not the best it ever did: on the
//! runners with four logical cores, busy threads beside the lane share
//! physical cores with its threads, and every pass, on any count, is half
//! again as slow as at start-up. Compared with their best, one thread never
//! looked fast enough to try two, and two never looked better than one at
//! its best, so the plan stayed on one thread although two were faster.
//!
//! Passes are only compared with passes of about the same length (the same
//! power of two of tokens): a pass of one token costs nearly what a pass of
//! eight does, because both read every weight once, so the time per token of
//! a whole sentence says nothing about how fast a pass of two tokens should
//! be. (Comparing them did: on an idle machine the plan took ordinary short
//! passes for slow ones, went down to one thread and stayed there.)
//!
//! The times are those of the passes themselves, read from the clock, so
//! the plan needs nothing from the operating system and works the same on
//! every system.

use std::time::{Duration, Instant};

/// Per-pass work that does not depend on the number of tokens (reading the
/// weights once, building the graph), in tokens' worth. Only used to
/// compare passes of a length class with each other.
const OVERHEAD_TOKENS: f64 = 4.0;

/// Length classes: 1, 2–3, 4–7, 8–15, 16–31 and 32 or more tokens.
const CLASSES: usize = 6;

/// The length class of a pass of `tokens` tokens.
fn class(tokens: usize) -> usize {
    let log2 = usize::BITS - 1 - tokens.max(1).leading_zeros();
    (log2 as usize).min(CLASSES - 1)
}

/// First wait before trying more threads again.
pub const FIRST_HOLD: Duration = Duration::from_secs(1);
/// Longest such wait.
pub const MAX_HOLD: Duration = Duration::from_secs(8);

/// A count's threads get a processor most of the time while its passes take
/// less than this factor of its best.
const NOT_STARVED: f64 = 2.0;
/// Passes of the current count remembered per length class.
const RECENT: usize = 4;
/// More threads must beat the best of fewer by this factor to be taken.
const CLEARLY_FASTER: f64 = 0.9;
/// Fewer threads are taken when a pass is slower than their best by this
/// factor.
const CLEARLY_SLOWER: f64 = 1.2;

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
    /// Per rung and length class: the lowest time per token-equivalent
    /// seen, in seconds.
    best: Vec<[Option<f64>; CLASSES]>,
    /// The next pass tries one rung up.
    probe_next: bool,
    /// The pass that is running is such a try.
    probing: bool,
    /// No try before this.
    probe_after: Option<Instant>,
    hold: Duration,
    /// The last pass on the current count was clearly too slow.
    slow_once: bool,
    /// Per length class: the times per token-equivalent of the last few
    /// finished passes on the current count, newest last.
    recent: Vec<Vec<f64>>,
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
        let best = vec![[None; CLASSES]; rungs.len()];
        ThreadPlan {
            rungs,
            current: 0,
            best,
            probe_next: false,
            probing: false,
            probe_after: None,
            hold: FIRST_HOLD,
            slow_once: false,
            recent: vec![Vec::new(); CLASSES],
        }
    }

    /// A plan whose counts each did the same work: `passes` holds every
    /// pass of it as the count it ran on (one of [`ThreadPlan::counts`]), the
    /// tokens it evaluated and the time it took. It starts on the count whose
    /// passes took the least time in all.
    pub fn calibrated(max: usize, passes: &[(usize, usize, Duration)]) -> ThreadPlan {
        let mut plan = ThreadPlan::new(max);
        let mut total = vec![None::<Duration>; plan.rungs.len()];
        for &(threads, tokens, took) in passes {
            if let Some(rung) = plan.rungs.iter().position(|&n| n == threads) {
                plan.note_best(rung, tokens, took);
                total[rung] = Some(total[rung].unwrap_or_default() + took);
            }
        }
        let fastest = (0..plan.rungs.len())
            .filter_map(|rung| total[rung].map(|took| (rung, took)))
            .min_by_key(|&(_, took)| took);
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

    fn note_best(&mut self, rung: usize, tokens: usize, took: Duration) {
        let cost = unit_cost(tokens, took);
        let best = &mut self.best[rung][class(tokens)];
        if best.is_none_or(|b| cost < b) {
            *best = Some(cost);
        }
    }

    /// The best time of `rung` on passes of length class `class`, or, if it
    /// never ran one, a guess that errs towards more threads: perfect
    /// scaling from another count's best in that class.
    fn best_or_guess(&self, rung: usize, class: usize) -> Option<f64> {
        if let Some(best) = self.best[rung][class] {
            return Some(best);
        }
        let threads = self.rungs[rung] as f64;
        (0..self.rungs.len())
            .filter_map(|other| {
                self.best[other][class].map(|b| b * self.rungs[other] as f64 / threads)
            })
            .reduce(f64::min)
    }

    /// The plan moves to `rung`.
    fn move_to(&mut self, rung: usize) {
        self.current = rung;
        self.slow_once = false;
        self.recent.iter_mut().for_each(Vec::clear);
    }

    /// What the current count does now on passes of class `class`: the
    /// best of its last few, or its best ever if none was recorded since
    /// the plan moved to it.
    fn now_or_best(&self, class: usize) -> Option<f64> {
        let recent = self.recent[class].iter().copied().reduce(f64::min);
        recent.or_else(|| self.best_or_guess(self.current, class))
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
        let class = class(tokens);
        if std::mem::take(&mut self.probing) {
            let up = self.current - 1;
            let bar = self.now_or_best(class).map(|b| b * CLEARLY_FASTER);
            match outcome {
                Outcome::Finished => {
                    self.note_best(up, tokens, took);
                    if bar.is_some_and(|bar| cost < bar) {
                        self.move_to(up);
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
            self.note_best(rung, tokens, took);
            let recent = &mut self.recent[class];
            if recent.len() == RECENT {
                recent.remove(0);
            }
            recent.push(cost);
        }
        // Clearly slower than one count down at its best, twice in a row:
        // go down.
        let slow = rung + 1 < self.rungs.len()
            && self
                .best_or_guess(rung + 1, class)
                .is_some_and(|below| cost > below * CLEARLY_SLOWER);
        if slow && std::mem::replace(&mut self.slow_once, true) {
            self.move_to(rung + 1);
            self.probe_after = Some(now + self.hold);
            return;
        }
        // A pass that ended in time, or was stopped before it could tell,
        // clears the first slow one only if it finished.
        if !slow && outcome == Outcome::Finished {
            self.slow_once = false;
        }
        // Below the configured count, and this count is not starved: there
        // may be room for more threads.
        if rung > 0
            && outcome == Outcome::Finished
            && self.probe_after.is_none_or(|after| now >= after)
            && self.best[rung][class].is_some_and(|best| cost <= best * NOT_STARVED)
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
        let plan = ThreadPlan::calibrated(2, &[(2, 40, MS * 40), (1, 40, MS * 75)]);
        assert_eq!(plan.threads(), 2);
        // Signing in: two threads that cannot both run lose.
        let plan = ThreadPlan::calibrated(2, &[(2, 40, MS * 300), (1, 40, MS * 80)]);
        assert_eq!(plan.threads(), 1);
        let plan =
            ThreadPlan::calibrated(4, &[(4, 40, MS * 300), (2, 40, MS * 45), (1, 40, MS * 80)]);
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn stays_on_many_threads_while_they_run_well() {
        let now = Instant::now();
        let mut plan = ThreadPlan::calibrated(2, &[(2, 16, MS * 20), (1, 16, MS * 36)]);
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
    fn slow_passes_move_down_and_a_try_moves_back_up() {
        let start = Instant::now();
        let at = |ms: u32| start + MS * ms;
        let mut plan = ThreadPlan::calibrated(2, &[(2, 16, MS * 20), (1, 16, MS * 36)]);
        // Contention: two threads take 150 ms, twice.
        assert_eq!(pass(&mut plan, 150, Outcome::Finished, at(0)), 2);
        assert_eq!(plan.threads(), 2);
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
        assert_eq!(pass(&mut plan, 150, Outcome::Finished, at(30_000)), 2);
        assert_eq!(pass(&mut plan, 36, Outcome::Finished, at(31_100)), 1);
        assert_eq!(pass(&mut plan, 21, Outcome::Finished, at(31_200)), 2);
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn a_stopped_try_is_tried_again_unless_it_had_already_lost() {
        let start = Instant::now();
        let at = |ms: u32| start + MS * ms;
        let mut plan = ThreadPlan::calibrated(2, &[(2, 16, MS * 20), (1, 16, MS * 36)]);
        pass(&mut plan, 150, Outcome::Finished, at(0));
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
        let mut plan = ThreadPlan::calibrated(2, &[(2, 16, MS * 20), (1, 16, MS * 36)]);
        // Stopped by the next key after 30 ms: could still have been fine.
        assert_eq!(pass(&mut plan, 30, Outcome::Stopped, start), 2);
        assert_eq!(plan.threads(), 2);
        // Stopped after 120 ms: already slower than one thread, which
        // counts as a slow pass; another such moves down.
        assert_eq!(pass(&mut plan, 120, Outcome::Stopped, start + MS * 120), 2);
        assert_eq!(plan.threads(), 2);
        // A pass stopped early in between tells nothing either way.
        assert_eq!(pass(&mut plan, 10, Outcome::Stopped, start + MS * 130), 2);
        assert_eq!(pass(&mut plan, 120, Outcome::Stopped, start + MS * 250), 2);
        assert_eq!(plan.threads(), 1);
    }

    #[test]
    fn one_slow_pass_among_fast_ones_is_not_a_reason_to_go_down() {
        let start = Instant::now();
        let mut plan = ThreadPlan::calibrated(2, &[(2, 16, MS * 20), (1, 16, MS * 36)]);
        // A thread held up for a moment, now and then, on a machine with
        // cores to spare.
        for i in 0..30u32 {
            let took = if i % 4 == 3 { 150 } else { 21 };
            assert_eq!(
                pass(&mut plan, took, Outcome::Finished, start + MS * 120 * i),
                2
            );
        }
    }

    #[test]
    fn no_try_while_even_one_thread_is_slow() {
        let start = Instant::now();
        let mut plan = ThreadPlan::calibrated(2, &[(2, 16, MS * 20), (1, 16, MS * 36)]);
        pass(&mut plan, 300, Outcome::Finished, start);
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
    fn two_threads_come_back_when_everything_is_slower_alike() {
        let start = Instant::now();
        let at = |ms: u32| start + MS * ms;
        let mut plan = ThreadPlan::calibrated(2, &[(2, 16, MS * 20), (1, 16, MS * 36)]);
        // Busy threads beside the lane: every pass half again as slow as at
        // start-up (they share physical cores), two threads still faster.
        for i in 0..10u32 {
            assert_eq!(pass(&mut plan, 30, Outcome::Finished, at(i * 120)), 2);
        }
        // A moment when they could not both run moves the plan down.
        pass(&mut plan, 150, Outcome::Finished, at(1200));
        pass(&mut plan, 150, Outcome::Finished, at(1320));
        assert_eq!(plan.threads(), 1);
        // One thread at half again its best: not starved. After a second a
        // try of two, which beats what one thread does now, if not its best.
        assert_eq!(pass(&mut plan, 54, Outcome::Finished, at(1500)), 1);
        assert_eq!(pass(&mut plan, 54, Outcome::Finished, at(2400)), 1);
        assert_eq!(pass(&mut plan, 30, Outcome::Finished, at(2500)), 2);
        assert_eq!(plan.threads(), 2);
        // And two stay.
        for i in 0..10u32 {
            assert_eq!(
                pass(&mut plan, 30, Outcome::Finished, at(2600 + i * 120)),
                2
            );
        }
    }

    #[test]
    fn a_contended_start_recovers() {
        let start = Instant::now();
        // Calibrated while signing in: everything slow, two threads worst.
        let mut plan = ThreadPlan::calibrated(2, &[(2, 16, MS * 400), (1, 16, MS * 120)]);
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
        let mut plan =
            ThreadPlan::calibrated(4, &[(4, 16, MS * 14), (2, 16, MS * 20), (1, 16, MS * 36)]);
        assert_eq!(plan.threads(), 4);
        pass(&mut plan, 100, Outcome::Finished, start);
        pass(&mut plan, 100, Outcome::Finished, start);
        assert_eq!(plan.threads(), 2);
        pass(&mut plan, 20, Outcome::Finished, start + MS * 100);
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn length_classes() {
        let classes: Vec<usize> = [0, 1, 2, 3, 4, 7, 8, 15, 16, 31, 32, 500]
            .into_iter()
            .map(class)
            .collect();
        assert_eq!(classes, [0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5]);
    }

    /// Calibration on a sentence: one long pass, then short ones, on each
    /// count. Two threads take a little more than half of one's time.
    fn sentence() -> ThreadPlan {
        ThreadPlan::calibrated(
            2,
            &[
                (2, 30, MS * 25),
                (2, 2, MS * 6),
                (2, 3, MS * 6),
                (1, 30, MS * 45),
                (1, 2, MS * 9),
                (1, 3, MS * 10),
            ],
        )
    }

    #[test]
    fn short_passes_are_compared_with_short_passes() {
        let start = Instant::now();
        let at = |ms: u32| start + MS * ms;
        let mut plan = sentence();
        assert_eq!(plan.threads(), 2);
        // Ordinary short passes on an idle machine: far more per token than
        // the long pass, but as fast as short passes on two threads are.
        // Now and then one is half again as slow as their best, as slow as
        // one thread at its best: noise, not a reason to go down.
        for i in 0..40u32 {
            let threads = plan.choose();
            let took = if i % 5 == 4 { 9 } else { 7 };
            plan.record(
                1 + (i as usize % 3),
                MS * took,
                Outcome::Finished,
                at(i * 120),
            );
            assert_eq!(threads, 2);
        }
        // Busy: short passes on two threads take far longer than on one.
        for _ in 0..2 {
            assert_eq!(plan.choose(), 2);
            plan.record(2, MS * 40, Outcome::Finished, at(5000));
        }
        assert_eq!(plan.threads(), 1);
        // Short passes on one thread at its usual speed: after a second, a
        // try of two, which wins once the other work is gone.
        plan.choose();
        plan.record(2, MS * 9, Outcome::Finished, at(6100));
        assert_eq!(plan.choose(), 2);
        plan.record(2, MS * 6, Outcome::Finished, at(6200));
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn calibration_compares_the_whole_sentence() {
        // Two threads lose the long pass but win the short ones by more.
        let plan = ThreadPlan::calibrated(
            2,
            &[
                (2, 30, MS * 50),
                (2, 2, MS * 5),
                (2, 2, MS * 5),
                (2, 2, MS * 5),
                (2, 2, MS * 5),
                (2, 2, MS * 5),
                (1, 30, MS * 45),
                (1, 2, MS * 9),
                (1, 2, MS * 9),
                (1, 2, MS * 9),
                (1, 2, MS * 9),
                (1, 2, MS * 9),
            ],
        );
        assert_eq!(plan.threads(), 2);
    }

    #[test]
    fn an_untimed_count_is_guessed_from_its_neighbours() {
        let start = Instant::now();
        let mut plan = ThreadPlan::new(2);
        // Two threads at 20 ms; one thread never timed, guessed at 40 ms.
        pass(&mut plan, 20, Outcome::Finished, start);
        pass(&mut plan, 45, Outcome::Finished, start);
        assert_eq!(plan.threads(), 2);
        pass(&mut plan, 50, Outcome::Finished, start);
        assert_eq!(plan.threads(), 2);
        pass(&mut plan, 50, Outcome::Finished, start);
        assert_eq!(plan.threads(), 1);
    }
}
