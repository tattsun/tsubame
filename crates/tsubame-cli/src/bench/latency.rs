//! Latency of the synchronous lane.
//!
//! Measures, on the machine it runs on:
//!
//! * cold start: opening the dictionary, the first conversion, and a whole
//!   process from launch to first result;
//! * a full conversion of a reading the session has not seen;
//! * one keystroke: a romaji key through the composer and an incremental
//!   conversion, which is what a frontend does while the user types;
//! * the same keystroke with suggestions, five, looked up after the
//!   conversion as the engine host does for a frontend that shows them;
//! * producing 10 candidates for a reading that is already typed, with and
//!   without the candidate-rewriting stage, and for readings that the stage
//!   has something to add to (numbers, dates, symbols, emoji);
//! * re-searching under a prefix constraint, as the neural lane asks for;
//! * a full conversion and a keystroke, without and with suggestions, again
//!   with the user's data in the way: a user dictionary, learned preferences
//!   and an input history that touch every reading of the benchmark, and what
//!   a commit costs when the session learns from it;
//! * a page of the lists the settings program shows, as the engine host
//!   makes one for `LIST_LESSONS`, with the store at its limit of lessons,
//!   and forgetting one of them.
//!
//! The readings are meant to be AJIMEE-Bench's, so that lengths and vocabulary
//! are those of real sentences rather than synthetic strings.

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::stats::Rng;
use super::{Item, machine};
use tsubame_core::kana::{is_hiragana, to_katakana};
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::user::learning::MAX_LESSONS;
use tsubame_core::user::listing::LessonKind;
use tsubame_core::{
    Composer, DateTime, Dictionary, FixedClock, Request, Rewriter, RomajiTable, Session,
    SuggestOptions, UserData, UserEntry,
};
use tsubame_ipc::proto::MAX_PAGE_ITEMS;

/// Readings that the candidate-rewriting stage adds candidates to: numbers,
/// dates and times, eras, a calculation, symbols, 顔文字, emoji, and a
/// postal code (which finds an address only in a dictionary built with
/// postal codes).
const SPECIAL_READINGS: &[&str] = &[
    "100えん",
    "12345えん",
    "にせんにじゅうろくねん",
    "2026ねん12がつ10にち",
    "3じ15ふん",
    "1234",
    "きょう",
    "あしたは",
    "いま",
    "げつようび",
    "らいねん",
    "へいせい20ねん",
    "(1+2)*3=",
    "やじるし",
    "まる",
    "きごう",
    "かおもじ",
    "ねこ",
    "はーと",
    "100-0001",
];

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

/// Formats nanoseconds in the unit that fits their size.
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
        "readings    {} sentences, {}..{} kana (median {}), {} rounds",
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

    let mut full = full_conversions(&mut session, items, rounds);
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
    let mut typing = keystrokes(&mut session, &table, &typed, rounds, None);
    let key_p95 = print_table(
        "one keystroke: romaji key -> composer -> incremental conversion, best candidate",
        "kana so far",
        &mut typing,
    );
    // The engine host builds the index of the search by beginning of
    // reading while it starts, before it is ready; so here, outside the
    // timed keystrokes.
    let started = Instant::now();
    dict.prepare_predictions();
    println!(
        "index for suggestions, built once while the host starts: {}",
        format_ns(started.elapsed().as_nanos() as u64)
    );
    let suggest = SuggestOptions::default();
    let mut suggesting = keystrokes(&mut session, &table, &typed, rounds, Some(&suggest));
    let suggest_p95 = print_table(
        "the same keystroke and 5 suggestions (system dictionary; no user data)",
        "kana so far",
        &mut suggesting,
    );

    // The stage with a clock, as the engine host runs it; a fixed one, so
    // that every run does the same work.
    let clock = DateTime::new(2026, 12, 10, 13, 5, 0).expect("a real moment");
    let rewriter = Rewriter::with_clock(Arc::new(FixedClock(clock)));
    session.set_rewriter(rewriter.clone());

    let mut n_best = new_buckets();
    let mut unrewritten = new_buckets();
    let mut constrained = new_buckets();
    for _ in 0..rounds {
        for item in items {
            let kana = item.reading.chars().count();
            // The same list without the stage: what the search alone costs.
            // Measured in the same loop, so that the two tables can be
            // compared whatever else the machine is doing.
            session.clear();
            session.set_rewriter(Rewriter::off());
            session.set_reading(&item.reading);
            let started = Instant::now();
            let plain = session.candidates(10);
            unrewritten[bucket_of(kana)].add(started.elapsed());
            std::hint::black_box(plain);

            session.clear();
            session.set_rewriter(rewriter.clone());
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
        "the same without the candidate-rewriting stage (the search alone)",
        "kana",
        &mut unrewritten,
    );
    special_conversions(&mut session, &rewriter, rounds);
    print_table(
        "re-search under a prefix constraint (lattice reused), best candidate",
        "kana",
        &mut constrained,
    );

    with_user_data(
        &dict,
        items,
        &table,
        &typed,
        rounds,
        [full_p95, key_p95, suggest_p95],
    );
    lists(&dict, rounds);

    println!(
        "\ngoal: p95 under {} for readings of up to {TARGET_MAX_KANA} kana",
        format_ns(TARGET.as_nanos() as u64)
    );
    for (name, p95) in [
        ("full conversion", full_p95),
        ("one keystroke", key_p95),
        ("with suggestions", suggest_p95),
    ] {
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

/// A reading and a spelling for lesson `n` of a made-up store: kana and
/// kanji digits, all different.
fn made_up_lesson(n: usize) -> (String, String) {
    const KANA: [char; 10] = ['あ', 'い', 'う', 'え', 'お', 'か', 'き', 'く', 'け', 'こ'];
    const KANJI: [char; 10] = ['零', '壱', '弐', '参', '四', '五', '六', '七', '八', '九'];
    let digits = format!("{n:05}");
    let of = |set: &[char; 10]| -> String {
        digits
            .bytes()
            .map(|digit| set[usize::from(digit - b'0')])
            .collect()
    };
    (format!("よみ{}", of(&KANA)), format!("読{}", of(&KANJI)))
}

/// A learning file (version 1, without word classes; see
/// `tsubame_core::user::learning`) with `count` lessons, each used at a
/// commit of its own, the last the most recent.
fn made_up_learning_file(count: usize) -> String {
    let mut file = format!("#tsubame-learning\t1\n#clock\t{count}\n");
    for n in 0..count {
        let (reading, surface) = made_up_lesson(n);
        file.push_str(&format!("{reading}\t{surface}\t-900\t{n}\t-\n"));
    }
    // FNV-1a, 64 bits, of everything before the last line.
    let mut checksum: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in file.as_bytes() {
        checksum ^= u64::from(byte);
        checksum = checksum.wrapping_mul(0x0000_0100_0000_01b3);
    }
    file.push_str(&format!("#end\t{count}\t{checksum:016x}\n"));
    file
}

/// The settings program's lists (`tsubame_core::user::listing`) with the
/// store at its limit: a page as the engine host makes one for
/// `LIST_LESSONS` (the protocol's largest), the first and the last, one for
/// a search, the whole list in pages as the settings window reads it, and
/// forgetting one lesson (`FORGET_LESSON`). In one process: what the host
/// spends, without the pipe.
fn lists(dict: &Arc<Dictionary>, rounds: usize) {
    let user = UserData::new(Arc::clone(dict));
    let loaded = user.load_learning(&made_up_learning_file(MAX_LESSONS));
    if loaded != Ok(MAX_LESSONS) {
        println!(
            "
the settings program's lists: skipped (the made-up store: {loaded:?})"
        );
        return;
    }
    let page = MAX_PAGE_ITEMS;
    let (first, last, searched, whole, forget) = (
        &mut Samples::default(),
        &mut Samples::default(),
        &mut Samples::default(),
        &mut Samples::default(),
        &mut Samples::default(),
    );
    const SEARCH: &str = "あい";
    let (mut pages, mut found) = (0, 0);
    for _ in 0..rounds.max(1) {
        let started = Instant::now();
        std::hint::black_box(user.lessons(LessonKind::Spellings, "", 0, page));
        first.add(started.elapsed());
        let started = Instant::now();
        std::hint::black_box(user.lessons(LessonKind::Spellings, "", MAX_LESSONS - page, page));
        last.add(started.elapsed());
        // A search that matches more than a thousand of the readings.
        let started = Instant::now();
        let got = user.lessons(LessonKind::Spellings, SEARCH, 0, page);
        searched.add(started.elapsed());
        found = got.total;
        let started = Instant::now();
        let mut start = 0;
        pages = 0;
        loop {
            let got = user.lessons(LessonKind::Spellings, "", start, page);
            pages += 1;
            start += got.items.len();
            if got.items.len() < page || start >= got.total {
                break;
            }
        }
        whole.add(started.elapsed());
    }
    for n in 0..rounds.max(1) * 5 {
        let (reading, surface) = made_up_lesson(n * 7 % MAX_LESSONS);
        let started = Instant::now();
        let forgotten = user.forget_lesson(&reading, &surface);
        forget.add(started.elapsed());
        std::hint::black_box(forgotten);
    }
    println!(
        "
the settings program's lists, the store at its limit ({MAX_LESSONS} lessons), \
         p50 / max"
    );
    for (name, samples) in [
        (format!("a page of {page}, the last used first"), first),
        (format!("the last page of {page}"), last),
        (
            format!("a page of {page} of a search ({found} found)"),
            searched,
        ),
        (format!("the whole list, {pages} pages"), whole),
        ("forgetting one lesson".to_string(), forget),
    ] {
        let (p50, _, max) = samples.summary();
        println!("  {name:<40} {:>11} / {}", format_ns(p50), format_ns(max));
    }
}

/// Times the candidate list, and a commit of a candidate the stage added,
/// for readings the stage has something to add to.
fn special_conversions(session: &mut Session, rewriter: &Rewriter, rounds: usize) {
    let mut with = Samples::default();
    let mut without = Samples::default();
    let mut commits = Samples::default();
    let mut added = 0;
    for round in 0..rounds * 10 {
        for reading in SPECIAL_READINGS {
            session.clear();
            session.set_rewriter(Rewriter::off());
            session.set_reading(reading);
            let started = Instant::now();
            let plain = session.candidates(10);
            without.add(started.elapsed());

            session.clear();
            session.set_rewriter(rewriter.clone());
            session.set_reading(reading);
            let started = Instant::now();
            let candidates = session.candidates(10);
            with.add(started.elapsed());

            // The first candidate that the search alone did not offer: a
            // commit of it has to find the special words for the reading.
            let Some(special) = candidates
                .iter()
                .find(|candidate| plain.iter().all(|other| other.text != candidate.text))
            else {
                continue;
            };
            added += usize::from(round == 0);
            let started = Instant::now();
            let committed = session.commit(&special.text);
            commits.add(started.elapsed());
            std::hint::black_box(committed);
        }
    }
    println!(
        "\nspecial conversions: {} readings such as `100えん`, `きょう`, `やじるし`, `ねこ`; \
         the stage added to the first ten candidates of {added}",
        SPECIAL_READINGS.len()
    );
    print_header("call");
    print_row("10, search", &mut without);
    print_row("10, stage", &mut with);
    print_row("commit", &mut commits);
}

/// Times a conversion of each reading from scratch, `rounds` times.
fn full_conversions(session: &mut Session, items: &[Item], rounds: usize) -> Vec<Samples> {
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
    full
}

/// Times every keystroke of typing each reading; with `suggest`, the
/// suggestions too, as the engine host looks them up: for the kana typed
/// so far, continuing with what the keys still pending can become.
fn keystrokes(
    session: &mut Session,
    table: &Arc<RomajiTable>,
    typed: &[String],
    rounds: usize,
    suggest: Option<&SuggestOptions>,
) -> Vec<Samples> {
    let mut keystrokes = new_buckets();
    for _ in 0..rounds.div_ceil(4) {
        for keys in typed {
            session.clear();
            let mut composer = Composer::with_table(Arc::clone(table));
            for key in keys.chars() {
                let started = Instant::now();
                composer.push(key);
                let reading = composer.reading();
                let result = session.convert(&Request::new(&reading));
                if let Some(options) = suggest {
                    let pending = composer.pending();
                    let next = (!pending.is_empty()).then(|| table.next_kana(pending));
                    std::hint::black_box(session.suggest(
                        composer.kana(),
                        next.as_deref(),
                        options,
                    ));
                }
                let elapsed = started.elapsed();
                std::hint::black_box(result);
                keystrokes[bucket_of(reading.chars().count())].add(elapsed);
            }
        }
    }
    keystrokes
}

/// The p95 over the buckets the latency goal covers.
fn target_p95(buckets: &[Samples]) -> u64 {
    let mut target = Samples::default();
    for (index, samples) in buckets.iter().enumerate() {
        if BUCKETS[index].0 <= TARGET_MAX_KANA {
            target.extend(samples);
        }
    }
    target.sort();
    target.percentile(95.0)
}

/// Most entries of the synthetic user dictionary.
const USER_ENTRIES: usize = 10_000;

/// A user dictionary made to be in the way: its readings are pieces of the
/// benchmark's own readings, so that conversions meet its words at many
/// positions. (A real one mostly holds readings that rarely come up.) It is
/// filled up to [`USER_ENTRIES`] with made-up readings, for its size.
fn synthetic_entries(items: &[Item]) -> Vec<UserEntry> {
    let mut entries = Vec::new();
    for item in items {
        let chars: Vec<char> = item.reading.chars().collect();
        for start in (0..chars.len()).step_by(4) {
            let Some(piece) = chars.get(start..start + 3) else {
                break;
            };
            if entries.len() >= USER_ENTRIES || !piece.iter().copied().all(is_hiragana) {
                continue;
            }
            let reading: String = piece.iter().collect();
            if let Ok(entry) = UserEntry::new(&reading, &to_katakana(&reading), "名詞") {
                entries.push(entry);
            }
        }
    }
    let mut rng = Rng::new(0x75_73_65_72);
    while entries.len() < USER_ENTRIES {
        let reading: String = (0..5)
            .filter_map(|_| char::from_u32(0x3042 + rng.below(0x3093 - 0x3042) as u32))
            .collect();
        if let Ok(entry) = UserEntry::new(&reading, &to_katakana(&reading), "名詞") {
            entries.push(entry);
        }
    }
    entries
}

/// The same measurements with the user's data loaded, and commits.
fn with_user_data(
    dict: &Arc<Dictionary>,
    items: &[Item],
    table: &Arc<RomajiTable>,
    typed: &[String],
    rounds: usize,
    plain: [u64; 3],
) {
    let suggest = SuggestOptions::default();
    // What the host gives every session, before the user has added or
    // taught anything.
    let empty = UserData::new(Arc::clone(dict));
    let mut session = Session::with_user_data(Arc::clone(&empty));
    let empty = [
        target_p95(&full_conversions(&mut session, items, rounds)),
        target_p95(&keystrokes(&mut session, table, typed, rounds, None)),
        target_p95(&keystrokes(
            &mut session,
            table,
            typed,
            rounds,
            Some(&suggest),
        )),
    ];

    let user = UserData::new(Arc::clone(dict));
    let (mut entries, mut pieces) = (0usize, 0usize);
    for entry in synthetic_entries(items) {
        let known = items
            .iter()
            .any(|item| item.reading.contains(&entry.reading));
        if user.add_entry(entry).unwrap_or(false) {
            entries += 1;
            pieces += usize::from(known);
        }
    }
    // Every reading of the benchmark corrected once: the second candidate
    // is committed, as a user who wanted it would. Each commit also goes
    // into the input history, whole and phrase by phrase.
    let mut session = Session::with_user_data(Arc::clone(&user));
    for item in items {
        session.clear();
        session.set_reading(&item.reading);
        if let Some(other) = session.candidates(2).into_iter().nth(1) {
            session.commit(&other.text);
        }
    }
    println!(
        "\nwith the user's data: {entries} user dictionary entries ({pieces} of them pieces of \
         these readings),\n{} learned reading-spelling pairs (every reading was corrected once), \
         {} input history entries",
        user.lesson_count(),
        user.history_count()
    );

    let mut full = full_conversions(&mut session, items, rounds);
    let full_p95 = print_table("full conversion, best candidate", "kana", &mut full);
    let mut keys = keystrokes(&mut session, table, typed, rounds, None);
    let key_p95 = print_table("one keystroke", "kana so far", &mut keys);
    let mut suggesting = keystrokes(&mut session, table, typed, rounds, Some(&suggest));
    let suggest_p95 = print_table(
        "one keystroke and 5 suggestions (history, user dictionary, system dictionary)",
        "kana so far",
        &mut suggesting,
    );
    let loaded = [full_p95, key_p95, suggest_p95];

    // Commits, which is where learning happens: of the first candidate
    // (nothing to learn, the usual case) and of another one.
    let mut first = Samples::default();
    let mut other = Samples::default();
    for _ in 0..rounds.div_ceil(4) {
        for item in items {
            session.clear();
            session.set_reading(&item.reading);
            let candidates = session.candidates(2);
            let Some(best) = candidates.first() else {
                continue;
            };
            let started = Instant::now();
            session.commit(&best.text);
            first.add(started.elapsed());
            let Some(second) = candidates.get(1) else {
                continue;
            };
            session.clear();
            session.set_reading(&item.reading);
            let started = Instant::now();
            session.commit(&second.text);
            other.add(started.elapsed());
        }
    }
    println!("\ncommit of a whole reading (the session learns from it; no disk access)");
    print_header("committed");
    print_row("first", &mut first);
    print_row("another", &mut other);

    println!("\nwhat the user's data costs, p95 for readings of up to {TARGET_MAX_KANA} kana");
    println!(
        "  {:<18} {:>14} {:>14} {:>14}",
        "", "no user data", "empty", "as above"
    );
    let names = ["full conversion", "one keystroke", "+ 5 suggestions"];
    for (index, name) in names.iter().enumerate() {
        let (plain, empty, loaded) = (plain[index], empty[index], loaded[index]);
        println!(
            "  {name:<18} {:>14} {:>14} {:>14}",
            format_ns(plain),
            format_ns(empty),
            format_ns(loaded)
        );
    }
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
