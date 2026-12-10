//! Latency of the synchronous lane.
//!
//! Measures, on the machine it runs on:
//!
//! * cold start: opening the dictionary, the first conversion, and a whole
//!   process from launch to first result;
//! * a full conversion of a reading the session has not seen;
//! * one keystroke: a romaji key through the composer and an incremental
//!   conversion, which is what a frontend does while the user types;
//! * producing 10 candidates for a reading that is already typed;
//! * re-searching under a prefix constraint, as the neural lane will ask for.
//!
//! Readings come from AJIMEE-Bench so that lengths and vocabulary are those of
//! real sentences rather than synthetic strings.

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Item, machine};
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::{Composer, Dictionary, Request, RomajiTable, Session};

/// Upper bounds (inclusive, in kana) of the reading-length buckets.
pub const BUCKETS: [(usize, &str); 5] = [
    (10, "1-10"),
    (20, "11-20"),
    (30, "21-30"),
    (60, "31-60"),
    (usize::MAX, "61+"),
];

/// The sync lane's goal: p95 below this for readings of up to 30 kana.
pub const TARGET: Duration = Duration::from_millis(2);
pub const TARGET_MAX_KANA: usize = 30;

pub fn bucket_of(kana: usize) -> usize {
    BUCKETS
        .iter()
        .position(|&(max, _)| kana <= max)
        .unwrap_or(BUCKETS.len() - 1)
}

/// Latency samples in nanoseconds.
#[derive(Debug, Default, Clone)]
pub struct Samples(Vec<u64>);

impl Samples {
    pub fn add(&mut self, elapsed: Duration) {
        self.0
            .push(elapsed.as_nanos().min(u128::from(u64::MAX)) as u64);
    }

    pub fn extend(&mut self, other: &Samples) {
        self.0.extend_from_slice(&other.0);
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Number of samples no longer than `limit`.
    pub fn count_within(&self, limit: Duration) -> usize {
        let limit = limit.as_nanos().min(u128::from(u64::MAX)) as u64;
        self.0.iter().filter(|&&ns| ns <= limit).count()
    }

    /// (p50, p95, max) in nanoseconds.
    pub fn summary(&mut self) -> (u64, u64, u64) {
        self.sort();
        (
            self.percentile(50.0),
            self.percentile(95.0),
            self.percentile(100.0),
        )
    }

    pub fn sort(&mut self) {
        self.0.sort_unstable();
    }

    /// Nearest-rank percentile of sorted samples.
    pub fn percentile(&self, p: f64) -> u64 {
        if self.0.is_empty() {
            return 0;
        }
        let rank = (p / 100.0 * self.0.len() as f64).ceil() as usize;
        self.0[rank.clamp(1, self.0.len()) - 1]
    }
}

/// Formats nanoseconds with a unit that keeps three significant digits.
pub fn format_ns(ns: u64) -> String {
    let ns = ns as f64;
    if ns < 1_000.0 {
        format!("{ns:.0} ns")
    } else if ns < 1_000_000.0 {
        format!("{:.1} µs", ns / 1_000.0)
    } else if ns < 1_000_000_000.0 {
        format!("{:.2} ms", ns / 1_000_000.0)
    } else {
        format!("{:.2} s", ns / 1_000_000_000.0)
    }
}

pub fn print_header(first_column: &str) {
    println!(
        "  {first_column:<10} {:>8} {:>11} {:>11} {:>11} {:>11}",
        "calls", "p50", "p95", "p99", "max"
    );
}

pub fn print_row(label: &str, samples: &mut Samples) {
    if samples.len() == 0 {
        return;
    }
    samples.sort();
    println!(
        "  {label:<10} {:>8} {:>11} {:>11} {:>11} {:>11}",
        samples.len(),
        format_ns(samples.percentile(50.0)),
        format_ns(samples.percentile(95.0)),
        format_ns(samples.percentile(99.0)),
        format_ns(samples.percentile(100.0)),
    );
}

/// Prints one table by reading length and returns the p95 over the buckets
/// that the latency goal covers.
pub fn print_table(title: &str, first_column: &str, buckets: &mut [Samples]) -> u64 {
    println!("\n{title}");
    print_header(first_column);
    let mut all = Samples::default();
    let mut target = Samples::default();
    for (index, samples) in buckets.iter_mut().enumerate() {
        all.extend(samples);
        if BUCKETS[index].0 <= TARGET_MAX_KANA {
            target.extend(samples);
        }
        print_row(BUCKETS[index].1, samples);
    }
    print_row("all", &mut all);
    target.sort();
    target.percentile(95.0)
}

pub fn new_buckets() -> Vec<Samples> {
    vec![Samples::default(); BUCKETS.len()]
}

/// Runs the benchmark and prints a report.
pub fn run(
    dict_path: &str,
    items: &[Item],
    rounds: usize,
    spawn_runs: usize,
) -> Result<(), String> {
    if items.is_empty() {
        return Err("no readings to benchmark".to_string());
    }
    let rounds = rounds.max(1);

    // Cold start, before anything else touches the dictionary in this process.
    let started = Instant::now();
    let dict = Dictionary::open(dict_path).map_err(|e| format!("{dict_path}: {e}"))?;
    let open_time = started.elapsed();
    let dict = Arc::new(dict);
    let started = Instant::now();
    let mut session = Session::new(Arc::clone(&dict));
    let first = session.convert(&Request::new(&items[0].reading));
    let first_time = started.elapsed();
    if first.is_empty() {
        return Err("the first conversion returned nothing".to_string());
    }

    let mut lengths: Vec<usize> = items.iter().map(|i| i.reading.chars().count()).collect();
    lengths.sort_unstable();

    println!("tsubame latency benchmark");
    println!("machine     {}", machine::describe());
    println!(
        "build       tsubame {} {}",
        env!("CARGO_PKG_VERSION"),
        machine::build_profile()
    );
    println!(
        "dictionary  {:.1} MiB, {} entries",
        dict.byte_len() as f64 / (1024.0 * 1024.0),
        dict.num_entries()
    );
    println!(
        "readings    {} sentences from AJIMEE-Bench, {}..{} kana (median {}), {} rounds",
        items.len(),
        lengths[0],
        lengths[lengths.len() - 1],
        lengths[lengths.len() / 2],
        rounds
    );

    println!("\ncold start (dictionary file already in the OS page cache)");
    println!(
        "  open dictionary (mmap + header check)     {:>11}",
        format_ns(open_time.as_nanos() as u64)
    );
    println!(
        "  first conversion in the process           {:>11}",
        format_ns(first_time.as_nanos() as u64)
    );
    if spawn_runs > 0 {
        match spawn_times(dict_path, &items[0].reading, spawn_runs) {
            Ok(mut samples) => {
                samples.sort();
                println!(
                    "  process launch to first result, p50/max   {:>11} / {}  ({} runs)",
                    format_ns(samples.percentile(50.0)),
                    format_ns(samples.percentile(100.0)),
                    samples.len()
                );
            }
            Err(e) => println!("  process launch to first result            skipped: {e}"),
        }
    }

    // Touch every page the readings need before timing steady-state calls.
    for item in items {
        session.clear();
        session.convert(&Request::new(&item.reading).n_best(10));
    }

    let mut full = new_buckets();
    for _ in 0..rounds {
        for item in items {
            session.clear();
            let started = Instant::now();
            let result = session.convert(&Request::new(&item.reading));
            let elapsed = started.elapsed();
            std::hint::black_box(result);
            full[bucket_of(item.reading.chars().count())].add(elapsed);
        }
    }
    let full_p95 = print_table(
        "full conversion, best candidate (nothing reused from earlier calls)",
        "kana",
        &mut full,
    );

    let table = Arc::new(RomajiTable::default_table());
    let typed: Vec<String> = items
        .iter()
        .map(|item| kana_to_romaji(&table, &item.reading))
        .collect();
    let mut keystrokes = new_buckets();
    for _ in 0..rounds.div_ceil(4) {
        for keys in &typed {
            session.clear();
            let mut composer = Composer::with_table(Arc::clone(&table));
            for key in keys.chars() {
                let started = Instant::now();
                composer.push(key);
                let reading = composer.reading();
                let result = session.convert(&Request::new(&reading));
                let elapsed = started.elapsed();
                std::hint::black_box(result);
                keystrokes[bucket_of(reading.chars().count())].add(elapsed);
            }
        }
    }
    let key_p95 = print_table(
        "one keystroke: romaji key -> composer -> incremental conversion, best candidate",
        "kana so far",
        &mut keystrokes,
    );

    let mut n_best = new_buckets();
    let mut constrained = new_buckets();
    for _ in 0..rounds {
        for item in items {
            let kana = item.reading.chars().count();
            session.clear();
            session.set_reading(&item.reading);
            let started = Instant::now();
            let candidates = session.candidates(10);
            n_best[bucket_of(kana)].add(started.elapsed());

            // Constrain to the first half of the second-best candidate, which
            // forces a path other than the unconstrained best.
            let Some(other) = candidates.get(1).or(candidates.first()) else {
                continue;
            };
            let half = other.text.chars().count().div_ceil(2);
            let prefix: String = other.text.chars().take(half).collect();
            let started = Instant::now();
            let result = session.candidates_with_prefix(&prefix, 1);
            constrained[bucket_of(kana)].add(started.elapsed());
            std::hint::black_box(result);
        }
    }
    print_table(
        "10 candidates for a reading that is already typed",
        "kana",
        &mut n_best,
    );
    print_table(
        "re-search under a prefix constraint (lattice reused), best candidate",
        "kana",
        &mut constrained,
    );

    println!(
        "\ngoal: p95 under {} for readings of up to {TARGET_MAX_KANA} kana",
        format_ns(TARGET.as_nanos() as u64)
    );
    for (name, p95) in [("full conversion", full_p95), ("one keystroke", key_p95)] {
        let verdict = if u128::from(p95) < TARGET.as_nanos() {
            "met"
        } else {
            "NOT met"
        };
        println!(
            "  {name:<16} p95 {:>11}   {verdict} on this machine",
            format_ns(p95)
        );
    }
    Ok(())
}

/// Wall time of whole `tsubame convert` processes.
fn spawn_times(dict_path: &str, reading: &str, runs: usize) -> Result<Samples, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut samples = Samples::default();
    for _ in 0..runs {
        let started = Instant::now();
        let status = Command::new(&exe)
            .args(["convert", "--dict", dict_path, "--", reading])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| e.to_string())?;
        let elapsed = started.elapsed();
        if !status.success() {
            return Err(format!("child process failed: {status}"));
        }
        samples.add(elapsed);
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_nearest_rank() {
        let mut s = Samples((1..=100).collect());
        s.sort();
        assert_eq!(s.percentile(50.0), 50);
        assert_eq!(s.percentile(95.0), 95);
        assert_eq!(s.percentile(99.0), 99);
        assert_eq!(s.percentile(100.0), 100);
        let mut one = Samples(vec![7]);
        one.sort();
        assert_eq!(one.percentile(50.0), 7);
        assert_eq!(one.percentile(99.0), 7);
        assert_eq!(Samples::default().percentile(50.0), 0);
    }

    #[test]
    fn buckets_cover_all_lengths() {
        assert_eq!(bucket_of(1), 0);
        assert_eq!(bucket_of(10), 0);
        assert_eq!(bucket_of(11), 1);
        assert_eq!(bucket_of(30), 2);
        assert_eq!(bucket_of(31), 3);
        assert_eq!(bucket_of(500), 4);
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_ns(850), "850 ns");
        assert_eq!(format_ns(12_340), "12.3 µs");
        assert_eq!(format_ns(1_234_000), "1.23 ms");
        assert_eq!(format_ns(2_500_000_000), "2.50 s");
    }
}
