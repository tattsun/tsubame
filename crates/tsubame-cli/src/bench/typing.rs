//! Typing simulation for the neural lane.
//!
//! Every benchmark sentence is typed key by key, as romaji, the way a
//! frontend would see it. On each key the dictionary lane converts at once
//! (that is what is displayed), and whenever the key produced new kana the
//! neural lane is asked to verify. Two things are measured here:
//!
//! * **Time to the corrected result**: from the key to the verified result
//!   for that key, with the key-value cache reused between keys and, on a
//!   subset, without.
//! * **The keystroke path under load**: the dictionary lane's latency while
//!   the neural lane is working on another thread, against the same keys
//!   with the lane idle, typed at a fixed pace.
//!
//! The first runs the verifier on the calling thread, one key after the
//! other, as if every result arrived before the next key: that makes it
//! independent of typing speed and repeatable. The second runs the real
//! [`Lane`] against the clock.
//!
//! What the typist *sees* (how often shown text changes, how long it waits)
//! depends on the display policy and is measured by [`super::live`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::latency::{BUCKETS, Samples, bucket_of, format_ns};
use super::{Item, machine};
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::{Composer, Dictionary, Request, RomajiTable, Session};
use tsubame_neural::{Lane, Scorer, Status, Verified, Verifier, VerifyRequest};

/// What to run.
#[derive(Debug, Clone)]
pub struct Options {
    /// Sentences to type (from the start of the benchmark file).
    pub items: usize,
    /// Sentences to type again without cache reuse, 0 to skip.
    pub cache_items: usize,
    /// Sentences to type against the clock, 0 to skip.
    pub paced_items: usize,
    /// Time between keys in the paced run.
    pub key_interval: Duration,
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

/// Totals of one typed pass over the sentences.
#[derive(Debug, Default)]
struct Pass {
    sentences: usize,
    keys: usize,
    /// Keys that produced new kana, i.e. verifications.
    verifications: usize,
    time: Vec<Samples>,
    all_time: Samples,
    passes: u64,
    evaluated: u64,
    reused: u64,
    agreed: usize,
    limit_reached: usize,
    unresolved: usize,
    other: usize,
    result_differs: usize,
    correct_dictionary: usize,
    correct_verified: usize,
}

struct Typist {
    table: Arc<RomajiTable>,
}

impl Typist {
    fn keys(&self, item: &Item) -> String {
        kana_to_romaji(&self.table, &item.reading)
    }
}

/// Types `items` with the verifier called on every new kana.
fn type_unhurried<S: Scorer>(verifier: &mut Verifier<S>, typist: &Typist, items: &[Item]) -> Pass {
    let mut pass = Pass {
        time: vec![Samples::default(); BUCKETS.len()],
        ..Pass::default()
    };
    let mut revision = 0;
    for item in items {
        pass.sentences += 1;
        verifier.reset();
        let mut composer = Composer::with_table(Arc::clone(&typist.table));
        let mut previous_kana = String::new();
        let mut last: Option<Verified> = None;
        for key in typist.keys(item).chars() {
            pass.keys += 1;
            composer.push(key);
            let kana = composer.kana().to_string();
            if kana == previous_kana || kana.is_empty() {
                continue;
            }
            revision += 1;
            pass.verifications += 1;

            let started = Instant::now();
            let verified = verifier.verify(&VerifyRequest {
                revision,
                left_context: item.context.clone(),
                reading: kana.clone(),
                ..VerifyRequest::default()
            });
            let elapsed = started.elapsed();
            pass.time[bucket_of(chars(&kana))].add(elapsed);
            pass.all_time.add(elapsed);
            pass.passes += u64::from(verified.passes);
            pass.evaluated += u64::from(verified.usage.evaluated);
            pass.reused += u64::from(verified.usage.reused);
            match verified.status {
                Status::Agreed => pass.agreed += 1,
                Status::LimitReached => pass.limit_reached += 1,
                Status::Unresolved => pass.unresolved += 1,
                _ => pass.other += 1,
            }
            pass.result_differs += usize::from(verified.changed());

            previous_kana = kana;
            last = Some(verified);
        }
        if let Some(result) = &last {
            pass.correct_dictionary += usize::from(item.expected.contains(&result.draft));
            pass.correct_verified += usize::from(item.expected.iter().any(|e| e == result.text()));
        }
    }
    pass
}

fn print_time_table(title: &str, pass: &mut Pass) {
    println!("\n{title}");
    println!(
        "  {:<11} {:>8} {:>11} {:>11} {:>11}",
        "kana so far", "keys", "p50", "p95", "max"
    );
    for (index, samples) in pass.time.iter_mut().enumerate() {
        if samples.len() == 0 {
            continue;
        }
        let (p50, p95, max) = samples.summary();
        println!(
            "  {:<11} {:>8} {:>11} {:>11} {:>11}",
            BUCKETS[index].1,
            samples.len(),
            format_ns(p50),
            format_ns(p95),
            format_ns(max)
        );
    }
    let (p50, p95, max) = pass.all_time.summary();
    println!(
        "  {:<11} {:>8} {:>11} {:>11} {:>11}",
        "all",
        pass.all_time.len(),
        format_ns(p50),
        format_ns(p95),
        format_ns(max)
    );
}

fn per(total: u64, count: usize) -> f64 {
    if count == 0 {
        0.0
    } else {
        total as f64 / count as f64
    }
}

/// Share of the samples at or below `limit`.
fn share_within(samples: &Samples, limit: Duration) -> f64 {
    if samples.len() == 0 {
        return 0.0;
    }
    100.0 * samples.count_within(limit) as f64 / samples.len() as f64
}

/// Sync-lane and arrival measurements of one paced run.
#[derive(Debug, Default)]
struct Paced {
    keystroke: Samples,
    /// Key to verified result, for results that arrived while current.
    arrival: Samples,
    submitted: usize,
    arrived_current: usize,
    arrived_stale: usize,
}

/// Types against the clock. With a lane, every new kana is submitted and
/// results are collected between keys.
fn type_paced(
    dict: &Arc<Dictionary>,
    lane: Option<&Lane>,
    typist: &Typist,
    items: &[Item],
    interval: Duration,
) -> Paced {
    let mut out = Paced::default();
    let mut session = Session::new(Arc::clone(dict));
    let mut revision: u64 = 0;
    for item in items {
        session.clear();
        if let Some(lane) = lane {
            lane.reset();
        }
        let mut composer = Composer::with_table(Arc::clone(&typist.table));
        let mut previous_kana = String::new();
        let mut submitted_at = Instant::now();
        let mut awaiting = false;
        let collect = |lane: &Lane,
                       wait: Duration,
                       revision: u64,
                       submitted_at: Instant,
                       awaiting: &mut bool,
                       out: &mut Paced| {
            let deadline = Instant::now() + wait;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let Some(result) = lane.recv_timeout(left) else {
                    break;
                };
                if result.is_current(revision) && *awaiting {
                    out.arrival.add(submitted_at.elapsed());
                    out.arrived_current += 1;
                    *awaiting = false;
                } else {
                    out.arrived_stale += 1;
                }
                if left.is_zero() {
                    break;
                }
            }
        };
        for key in typist.keys(item).chars() {
            let started = Instant::now();
            composer.push(key);
            let reading = composer.reading();
            let result = session.convert(&Request::new(&reading));
            if let Some(lane) = lane {
                let kana = composer.kana();
                if kana != previous_kana && !kana.is_empty() {
                    revision += 1;
                    lane.submit(VerifyRequest {
                        revision,
                        left_context: item.context.clone(),
                        reading: kana.to_string(),
                        ..VerifyRequest::default()
                    });
                    out.submitted += 1;
                    submitted_at = started;
                    awaiting = true;
                    previous_kana = kana.to_string();
                }
            }
            out.keystroke.add(started.elapsed());
            std::hint::black_box(result);
            let rest = interval.saturating_sub(started.elapsed());
            match lane {
                Some(lane) => collect(lane, rest, revision, submitted_at, &mut awaiting, &mut out),
                None => std::thread::sleep(rest),
            }
        }
        // The sentence is typed; give the last result time to arrive.
        if let Some(lane) = lane
            && awaiting
        {
            collect(
                lane,
                Duration::from_secs(10),
                revision,
                submitted_at,
                &mut awaiting,
                &mut out,
            );
        }
    }
    out
}

/// Types the sentences with every result arriving before the next key, and
/// prints the time to the verified result and what the key-value cache
/// saves.
pub fn timings<S: Scorer>(
    verifier: &mut Verifier<S>,
    items: &[Item],
    options: &Options,
    model: &str,
    backend: &str,
) -> Result<(), String> {
    if items.is_empty() {
        return Err("no sentences to type".to_string());
    }
    let typist = Typist {
        table: Arc::new(RomajiTable::default_table()),
    };
    let items = &items[..options.items.min(items.len())];

    println!("tsubame typing benchmark: dictionary lane + neural verification, key by key");
    println!("machine     {}", machine::describe());
    println!(
        "build       tsubame {} {}",
        env!("CARGO_PKG_VERSION"),
        machine::build_profile()
    );
    println!("model       {model}");
    println!("backend     {backend}");

    let mut pass = type_unhurried(verifier, &typist, items);
    println!(
        "typed       {} sentences, {} keys, {} of them produced new kana and were verified",
        pass.sentences, pass.keys, pass.verifications
    );

    print_time_table(
        "time from a key to its verified result (every result arrives before the next key)",
        &mut pass,
    );
    for limit in [50, 100, 200] {
        println!(
            "  within {limit:>3} ms: {:>5.1}%",
            share_within(&pass.all_time, Duration::from_millis(limit))
        );
    }
    let n = pass.verifications;
    println!(
        "  per key: {:.2} forward passes, {:.1} tokens evaluated, {:.1} reused from the cache",
        per(pass.passes, n),
        per(pass.evaluated, n),
        per(pass.reused, n)
    );
    println!(
        "  loop ended: {} model agrees, {} lattice lacks a word or a name kept, \
         {} out of passes, {} other",
        pass.agreed, pass.unresolved, pass.limit_reached, pass.other
    );

    if options.cache_items > 0 {
        let subset = &items[..options.cache_items.min(items.len())];
        verifier.scorer_mut().set_cache_reuse(true);
        let mut with = type_unhurried(verifier, &typist, subset);
        verifier.scorer_mut().set_cache_reuse(false);
        let mut without = type_unhurried(verifier, &typist, subset);
        verifier.scorer_mut().set_cache_reuse(true);
        println!(
            "\nkey-value cache reuse, on the first {} sentences ({} verified keys)",
            subset.len(),
            with.verifications
        );
        println!(
            "  {:<16} {:>11} {:>11} {:>18} {:>12}",
            "", "p50", "p95", "tokens evaluated", "reused"
        );
        for (label, pass) in [("reuse", &mut with), ("no reuse", &mut without)] {
            let (p50, p95, _) = pass.all_time.summary();
            println!(
                "  {label:<16} {:>11} {:>11} {:>18.1} {:>12.1}",
                format_ns(p50),
                format_ns(p95),
                per(pass.evaluated, pass.verifications),
                per(pass.reused, pass.verifications)
            );
        }
        let (with_p50, _, _) = with.all_time.summary();
        let (without_p50, _, _) = without.all_time.summary();
        if with_p50 > 0 {
            println!(
                "  reuse cuts the tokens evaluated per key by {:.0}% and the median time by {:.0}%",
                100.0
                    * (1.0
                        - per(with.evaluated, with.verifications)
                            / per(without.evaluated, without.verifications).max(1e-9)),
                100.0 * (1.0 - with_p50 as f64 / without_p50.max(1) as f64)
            );
        }
    }

    println!(
        "\nthe verified result differed from the dictionary draft at {:.1}% of verified keys",
        100.0 * pass.result_differs as f64 / pass.verifications.max(1) as f64
    );
    println!(
        "\nafter the last key: {}/{} sentences correct (dictionary draft: {}/{})",
        pass.correct_verified, pass.sentences, pass.correct_dictionary, pass.sentences
    );
    Ok(())
}

/// Types against the real clock with the verifier on its own thread, and
/// prints what that does to the keystroke path.
pub fn paced<S: Scorer + Send + 'static>(
    dict: &Arc<Dictionary>,
    verifier: Verifier<S>,
    items: &[Item],
    options: &Options,
) -> Result<(), String> {
    let typist = Typist {
        table: Arc::new(RomajiTable::default_table()),
    };
    let items = &items[..options.items.min(items.len())];
    if options.paced_items > 0 && !items.is_empty() {
        let subset = &items[..options.paced_items.min(items.len())];
        let interval = options.key_interval;
        let mut idle = type_paced(dict, None, &typist, subset, interval);
        let lane = Lane::spawn(verifier).map_err(|e| format!("starting the lane: {e}"))?;
        let mut busy = type_paced(dict, Some(&lane), &typist, subset, interval);
        drop(lane);
        println!(
            "\ntyping against the clock: {} sentences, one key every {} ms, verification on its own thread",
            subset.len(),
            interval.as_millis()
        );
        println!(
            "  the keystroke path (composer + dictionary conversion + handing the request over)"
        );
        println!(
            "  {:<22} {:>8} {:>11} {:>11} {:>11} {:>11}",
            "", "keys", "p50", "p95", "p99", "max"
        );
        for (label, run) in [("lane idle", &mut idle), ("lane verifying", &mut busy)] {
            let (p50, p95, max) = run.keystroke.summary();
            println!(
                "  {label:<22} {:>8} {:>11} {:>11} {:>11} {:>11}",
                run.keystroke.len(),
                format_ns(p50),
                format_ns(p95),
                format_ns(run.keystroke.percentile(99.0)),
                format_ns(max)
            );
        }
        let (p50, p95, max) = busy.arrival.summary();
        println!(
            "  verified results: {} requested, {} arrived while still current ({:.1}%), {} arrived late and were dropped",
            busy.submitted,
            busy.arrived_current,
            100.0 * busy.arrived_current as f64 / busy.submitted.max(1) as f64,
            busy.arrived_stale
        );
        println!(
            "  key to current result: p50 {}   p95 {}   max {}",
            format_ns(p50),
            format_ns(p95),
            format_ns(max)
        );
    }
    Ok(())
}
