//! Latency of a keystroke that goes through the engine host.
//!
//! Starts a real `tsubame-host` process on an endpoint of its own, connects
//! to it the way a frontend does, and measures on the machine it runs on:
//!
//! * how long the host takes to accept connections and to become ready
//!   (dictionary opened and fully verified), against a fixed piece of work
//!   timed in this process ([`reference_pass`]), and what the host itself says
//!   each part of its start took;
//! * connecting and the handshake;
//! * an empty round trip, which is the cost of the IPC alone;
//! * one keystroke: the key goes to the host, which runs its composer and an
//!   incremental conversion and replies with the best candidate. The same
//!   keystrokes are also run in-process, so the difference is what the
//!   process boundary costs;
//! * the same keystroke with live conversion on: the key goes to the host
//!   as an edit, the host also runs the display policy
//!   ([`tsubame_core::live`]) and replies with what to display. In-process,
//!   the policy's own share of that;
//! * the same keystroke on a connection that shows suggestions, once every
//!   reading has been committed, so that the input history has something to
//!   offer at every key; the plain connection is timed in the same rounds;
//! * asking for 10 candidates for a reading that is already typed;
//! * a phrase's list as the candidate window asks for it: its first page of
//!   64 and every page after it, for the readings and for those with the
//!   longest lists; and, beside the first page, 64 candidates in one piece.
//!
//! [`window`] is the accuracy benchmark asked the way the candidate window
//! asks, through the same kind of host.
//!
//! The host keeps its user data in a directory of the benchmark's own,
//! removed at the end: the commits never reach the user's, and neither does
//! live conversion, which is a setting kept there and switched on here.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::accuracy::{Options, Outcome, Report, min_cer};
use super::hosted::{self, Scratch};
use super::latency::{
    Samples, TARGET, TARGET_MAX_KANA, bucket_of, format_ns, new_buckets, print_header, print_row,
    print_table,
};
use super::{Item, machine};
use tsubame_core::live::{Config as LiveConfig, Live, Pending};
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::{Composer, Dictionary, Request, RomajiTable, Session};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::{Edit, EngineState, FixedPhrase, MAX_CANDIDATES, UserEntry, Want};
use tsubame_ipc::settings::LIVE;
use tsubame_ipc::transport::{Endpoint, TransportError};

/// Readings used when no benchmark data is given: everyday sentences of
/// different lengths.
const SAMPLE_READINGS: [&str; 8] = [
    "きょうはいいてんきですね",
    "ねこがさかなをたべる",
    "にほんごをべんきょうする",
    "あしたのかいぎはじゅうじからです",
    "ありがとうございます",
    "しんかんせんでおおさかまでいきます",
    "このしりょうをらいしゅうまでにかくにんしてください",
    "わたしはまいあさろくじにおきてこうえんをさんぽします",
];

/// How long the host may take to start, and a call may take, before the
/// benchmark gives up. Far above anything expected: this is a measurement,
/// not a frontend.
const PATIENCE: Duration = Duration::from_secs(30);

pub fn sample_readings() -> Vec<String> {
    SAMPLE_READINGS.iter().map(|s| s.to_string()).collect()
}

/// The host program: the one named, or `tsubame-host` next to this program.
pub fn find_host(explicit: Option<&str>) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        let path = PathBuf::from(path);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(format!("{}: no such file", path.display()))
        };
    }
    let name = format!("tsubame-host{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(&name);
    if beside.is_file() {
        Ok(beside)
    } else {
        Err(format!(
            "{name} was not found next to this program; build it or pass --host <FILE>"
        ))
    }
}

/// The host process, stopped when the benchmark ends however it ends.
struct HostProcess(Child);

impl Drop for HostProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn client_options() -> ClientOptions {
    ClientOptions {
        call_timeout: PATIENCE,
        connect_timeout: PATIENCE,
        ..ClientOptions::default()
    }
}

fn call<T>(what: &str, result: Result<T, ClientError>) -> Result<T, String> {
    result.map_err(|e| format!("{what}: {e}"))
}

/// Prints the header a stand-alone run starts with.
pub fn print_preamble(dict_path: &str, readings: &[String], rounds: usize) -> Result<(), String> {
    let dict = Dictionary::open(dict_path).map_err(|e| format!("{dict_path}: {e}"))?;
    println!("tsubame IPC latency benchmark");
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
    println!("readings    {} sentences, {rounds} rounds", readings.len());
    Ok(())
}

/// How the host's start is measured and judged.
#[derive(Debug, Clone, Copy)]
pub struct StartUp {
    /// How many times to start the host. Each start is reported; the
    /// fastest is the one judged, so that one slow start on a shared
    /// machine does not count against the host.
    pub starts: usize,
    /// Fail if the fastest start, from launch until the host converts, took
    /// longer than this many times the fastest [`reference_pass`] on
    /// [`REFERENCE_THREADS`] threads.
    pub limit: Option<f64>,
    /// Threads kept busy beside the whole measurement, the references and
    /// the starts alike, as the other programs of a busy machine would:
    /// to see how the ratio holds when processors are taken away. None in
    /// CI's checks.
    pub load: usize,
}

impl Default for StartUp {
    fn default() -> Self {
        StartUp {
            starts: 1,
            limit: None,
            load: 0,
        }
    }
}

/// Size of the buffer [`reference_pass`] reads.
const REFERENCE_BYTES: usize = 64 << 20;

/// How many threads the reference runs on at once: as many as the host
/// verifies the dictionary on (`VERIFY_LANES` in `tsubame-host`). Other
/// programs that take processors away slow work on three threads far more
/// than work on one, so a reference on one thread would call a start slow
/// when only the machine is busy (docs/ci.md, "The host's start-up"). On as
/// many threads as the start, the reference is slowed with it.
pub const REFERENCE_THREADS: usize = 3;

/// The 64 MiB in memory that [`reference_pass`] reads.
fn reference_buffer() -> Vec<u8> {
    (0..REFERENCE_BYTES)
        .map(|i| ((i as u32).wrapping_mul(0x9e37_79b1) >> 24) as u8)
        .collect()
}

/// A fixed piece of work timed in this process, so that the host's start
/// can be judged on the machine's own scale rather than in milliseconds that
/// differ from runner to runner: one pass of FNV-1a 64 over `buffer` (64
/// MiB in memory) on each of `threads` threads at the same time, from the
/// moment the first began until the last was done. FNV-1a is a chain of
/// multiplications, so a pass runs at the speed of one core, as each of the
/// threads does on which the host verifies the dictionary when it starts.
/// The reference's size does not grow with the dictionary, so a dictionary
/// that grows shows.
fn reference_pass(buffer: &[u8], threads: usize) -> Result<Duration, String> {
    std::thread::scope(|scope| {
        let mut passes = Vec::new();
        for _ in 0..threads.max(1) {
            // No barrier: a thread starts its pass as soon as it runs, and
            // the time goes from the first beginning to the last end, so a
            // thread that started late only lengthens it by microseconds.
            let pass = std::thread::Builder::new()
                .name("tsubame-reference".to_string())
                .spawn_scoped(scope, || fnv_pass(buffer))
                .map_err(|e| format!("starting a thread for the reference: {e}"))?;
            passes.push(pass);
        }
        let mut span: Option<(Instant, Instant)> = None;
        for pass in passes {
            let (began, ended) = pass
                .join()
                .map_err(|_| "the reference pass failed".to_string())?;
            span = Some(span.map_or((began, ended), |(first, last)| {
                (first.min(began), last.max(ended))
            }));
        }
        Ok(span.map_or(Duration::ZERO, |(first, last)| last - first))
    })
}

/// One pass of FNV-1a 64 over `buffer` on this thread: when it began and
/// when it ended.
fn fnv_pass(buffer: &[u8]) -> (Instant, Instant) {
    let began = Instant::now();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in std::hint::black_box(buffer) {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    std::hint::black_box(hash);
    (began, Instant::now())
}

/// A host that was started, connected to and found ready.
struct Started {
    // Dropped in this order: the connection, the process, its directory.
    client: Client,
    process: HostProcess,
    _scratch: Scratch,
    endpoint: Endpoint,
    /// From launch until the host accepted a connection.
    listening: Duration,
    /// From launch until the host converted.
    ready: Duration,
    /// What the host said about its start: the `dictionary ready` line of
    /// its log.
    account: Option<String>,
}

static STARTS: AtomicU32 = AtomicU32::new(0);

/// Launches the host on an endpoint of its own and waits until it converts.
fn start(dict_path: &str, host: &Path) -> Result<Started, String> {
    start_at(dict_path, host, None)
}

/// [`start`], with the host's clock set to `now` if given (`serve --now`).
fn start_at(dict_path: &str, host: &Path, now: Option<&str>) -> Result<Started, String> {
    let number = STARTS.fetch_add(1, Ordering::Relaxed);
    let name = format!("bench{}s{number}", std::process::id());
    let endpoint = Endpoint::new()
        .with_instance(&name)
        .map_err(|e| e.to_string())?;
    // User data of its own, empty: never the user's, which the host they
    // type with may have open.
    let scratch = Scratch(std::env::temp_dir().join(format!("tsubame-{name}")));

    let started = Instant::now();
    // Not quiet: the log says how long each part of the start took. It
    // never holds what is typed.
    let mut child = Command::new(host)
        .arg("serve")
        .arg("--dict")
        .arg(dict_path)
        .args(endpoint.host_args())
        // The dictionary lane alone; `bench typing --through-host` measures
        // the host with its neural lane.
        .arg("--no-neural")
        .arg("--user-data-dir")
        .arg(&scratch.0)
        .args(now.map(|now| ["--now", now]).into_iter().flatten())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("starting {}: {e}", host.display()))?;
    // Read to the end, so that the host never waits on a full pipe.
    let (sender, account) = mpsc::channel();
    if let Some(log) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(log).lines() {
                let Ok(line) = line else { break };
                if let Some(rest) = line.strip_prefix("tsubame-host: dictionary ready: ") {
                    let _ = sender.send(rest.to_string());
                }
            }
        });
    }
    let mut process = HostProcess(child);

    let client = loop {
        match Client::connect(&endpoint, client_options()) {
            Ok(client) => break client,
            Err(ClientError::Connect(TransportError::NotRunning)) => {
                if let Ok(Some(status)) = process.0.try_wait() {
                    return Err(format!(
                        "the host exited before it could be reached: {status}"
                    ));
                }
                if started.elapsed() > PATIENCE {
                    return Err("the host did not start listening".to_string());
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            Err(e) => return Err(format!("connecting to the host: {e}")),
        }
    };
    let listening = started.elapsed();
    loop {
        match call("status", client.status())?.state {
            EngineState::Ready => break,
            EngineState::Failed => {
                return Err(format!("the host could not load {dict_path}"));
            }
            EngineState::Warming => {
                if started.elapsed() > PATIENCE {
                    return Err("the host did not become ready".to_string());
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        }
    }
    let ready = started.elapsed();
    // Written just after the host became ready.
    let account = account.recv_timeout(Duration::from_secs(2)).ok();
    Ok(Started {
        client,
        process,
        _scratch: scratch,
        endpoint,
        listening,
        ready,
        account,
    })
}

/// Runs the benchmark against a host started from `host` and prints a
/// report. Fails, after the whole report, if the host's start is over
/// `start_up.limit`.
pub fn run(
    dict_path: &str,
    readings: &[String],
    rounds: usize,
    host: &Path,
    start_up: StartUp,
) -> Result<(), String> {
    if readings.is_empty() {
        return Err("no readings to benchmark".to_string());
    }
    let rounds = rounds.max(1);

    let transport = if cfg!(windows) {
        "named pipe"
    } else {
        "Unix domain socket"
    };
    println!("\nengine host in its own process, reached over a {transport}");
    let busy = (start_up.load > 0).then(|| hosted::Load::start(start_up.load));
    if busy.is_some() {
        println!(
            "  {} busy threads beside the references and the starts",
            start_up.load
        );
    }
    let buffer = reference_buffer();
    // The same pass on one thread alone, the fastest of five, all before
    // the starts. On an idle machine the reference takes about as long;
    // when it takes longer, other programs took processors away. Printed
    // to show that; not judged.
    let mut alone = Duration::MAX;
    for _ in 0..5 {
        alone = alone.min(reference_pass(&buffer, 1)?);
    }
    println!(
        "  reference: one pass of FNV-1a over 64 MiB in this process on each of \
         {REFERENCE_THREADS} threads at once, as many as the host verifies on, just before each start"
    );
    let mut runs = Vec::new();
    let mut running = None;
    for _ in 0..start_up.starts.max(1) {
        // One host at a time, so that the starts do not share the machine.
        drop(running.take());
        // Just before the start, so that a moment when other programs take
        // processors away slows both.
        let reference = reference_pass(&buffer, REFERENCE_THREADS)?;
        let host = start(dict_path, host)?;
        runs.push((reference, host.listening, host.ready, host.account.clone()));
        running = Some(host);
    }
    let reference = runs.iter().map(|run| run.0).min().unwrap_or_default();
    let fastest = runs.iter().map(|run| run.2).min().unwrap_or_default();
    let ratio = |took: Duration, to: Duration| took.as_secs_f64() / to.as_secs_f64().max(1e-9);
    println!("  (ratio: the time until converting divided by the fastest reference)");
    println!(
        "  {:<5} {:>12} {:>16} {:>16} {:>8}",
        "start", "reference", "until accepting", "until converting", "ratio"
    );
    for (number, (own, listening, ready, account)) in runs.iter().enumerate() {
        println!(
            "  {:<5} {:>12} {:>16} {:>16} {:>8.2}",
            number + 1,
            format_ns(own.as_nanos() as u64),
            format_ns(listening.as_nanos() as u64),
            format_ns(ready.as_nanos() as u64),
            ratio(*ready, reference)
        );
        if let Some(account) = account {
            println!("        host: {account}");
        }
    }
    let Started {
        client,
        process,
        _scratch: scratch,
        endpoint,
        ..
    } = running.expect("started at least once");
    let over_limit = start_up
        .limit
        .filter(|&limit| ratio(fastest, reference) > limit);
    if let Some(limit) = start_up.limit {
        println!(
            "  fastest start until converting: {:.2} times the reference, limit {limit:.2}: {}",
            ratio(fastest, reference),
            if over_limit.is_some() {
                "OVER"
            } else {
                "within"
            }
        );
    }
    println!(
        "  one thread alone, fastest of 5 before the starts: {}; the fastest reference took {:.2} \
         times that, the fastest start {:.2} times (for comparison; not judged)",
        format_ns(alone.as_nanos() as u64),
        ratio(reference, alone),
        ratio(fastest, alone)
    );
    // Whether the limit would catch a host that verified the parts one
    // after the other instead of at the same time. What such a host would
    // wait for at least: the same parts and the index of the search by
    // beginning of reading, here on one thread, on a mapping of the file of
    // its own. Without starting a process, so a host would take longer.
    let serial = Dictionary::open(dict_path).map_err(|e| format!("{dict_path}: {e}"))?;
    let started = Instant::now();
    serial.verify().map_err(|e| format!("{dict_path}: {e}"))?;
    serial.prepare_predictions();
    let serial = started.elapsed();
    println!(
        "  the parts one after the other and the prediction index, in this process: {}, {:.2} \
         times the reference{}",
        format_ns(serial.as_nanos() as u64),
        ratio(serial, reference),
        match start_up.limit {
            Some(limit) if ratio(serial, reference) > limit =>
                ": a host that verified them in turn would be over the limit",
            Some(_) => ": NOT over the limit; a host that verified them in turn could pass",
            None => "",
        }
    );
    drop(busy);

    let mut connects = Samples::default();
    for _ in 0..50 {
        let started = Instant::now();
        let extra = Client::connect(&endpoint, client_options());
        let elapsed = started.elapsed();
        call("connecting a second time", extra)?;
        connects.add(elapsed);
    }
    connects.sort();
    println!(
        "  connect + handshake, p50/max  {:>11} / {}  ({} runs)",
        format_ns(connects.percentile(50.0)),
        format_ns(connects.percentile(100.0)),
        connects.len()
    );

    // The cost of the IPC alone: a request the host answers without
    // touching the engine.
    let mut empty = Samples::default();
    for _ in 0..rounds * 100 {
        let started = Instant::now();
        let status = client.status();
        let elapsed = started.elapsed();
        call("status", status)?;
        empty.add(elapsed);
    }
    println!("\nempty round trip (a request the host answers without converting)");
    print_header("");
    print_row("all", &mut empty);

    let table = Arc::new(RomajiTable::default_table());
    let typed: Vec<String> = readings
        .iter()
        .map(|reading| kana_to_romaji(&table, reading))
        .collect();

    // Through the host. One untimed pass first, so that the pages the
    // readings need are in memory on the host's side.
    let mut through_host = new_buckets();
    let mut key = [0u8; 4];
    for round in 0..=rounds.div_ceil(4) {
        for keys in &typed {
            call("cancel", client.cancel())?;
            for ch in keys.chars() {
                let started = Instant::now();
                let reply = client.input(ch.encode_utf8(&mut key), Want::BEST);
                let elapsed = started.elapsed();
                let composition = call("input", reply)?;
                if round > 0 {
                    through_host[bucket_of(composition.reading.chars().count())].add(elapsed);
                }
                std::hint::black_box(composition);
            }
        }
    }
    let mut host_all = Samples::default();
    for bucket in &through_host {
        host_all.extend(bucket);
    }
    host_all.sort();
    let host_p95 = print_table(
        "one keystroke through the host: key -> IPC -> composer -> incremental conversion -> IPC, best candidate",
        "kana so far",
        &mut through_host,
    );

    // The same keystrokes without the process boundary.
    let dict = Arc::new(Dictionary::open(dict_path).map_err(|e| format!("{dict_path}: {e}"))?);
    let mut session = Session::new(dict);
    let mut in_process = Samples::default();
    for round in 0..=rounds.div_ceil(4) {
        for keys in &typed {
            session.clear();
            let mut composer = Composer::with_table(Arc::clone(&table));
            for ch in keys.chars() {
                let started = Instant::now();
                composer.push(ch);
                let reading = composer.reading();
                let result = session.convert(&Request::new(&reading));
                let elapsed = started.elapsed();
                std::hint::black_box(result);
                if round > 0 {
                    in_process.add(elapsed);
                }
            }
        }
    }
    print_row("in-process", &mut in_process);
    println!(
        "  cost of the process boundary per keystroke (difference of the p50s): {}",
        format_ns(
            host_all
                .percentile(50.0)
                .saturating_sub(in_process.percentile(50.0))
        )
    );

    let (live_p95, mut policy) = live_keystrokes(&client, &typed, rounds, dict_path, &table)?;
    print_row("policy", &mut policy);
    println!(
        "  policy: the display policy alone, in-process, with the conversions it makes; the \
         host runs it on the key's own request"
    );
    let suggest_p95 = with_suggestions(&endpoint, &client, readings, &typed, rounds)?;

    let mut n_best = new_buckets();
    for _ in 0..rounds {
        for reading in readings {
            call("set reading", client.set_reading(reading, Want::NONE))?;
            let started = Instant::now();
            let reply = client.candidates(Want::top(10), "");
            let elapsed = started.elapsed();
            std::hint::black_box(call("candidates", reply)?);
            n_best[bucket_of(reading.chars().count())].add(elapsed);
        }
    }
    print_table(
        "10 candidates for a reading that is already typed, through the host",
        "kana",
        &mut n_best,
    );
    phrase_pages(&client, readings, rounds)?;

    let verdict = if u128::from(host_p95) < TARGET.as_nanos() {
        "met"
    } else {
        "NOT met"
    };
    println!(
        "\ngoal: p95 under {} for readings of up to {TARGET_MAX_KANA} kana, through the host",
        format_ns(TARGET.as_nanos() as u64)
    );
    println!(
        "  {:<16} p95 {:>11}   {verdict} on this machine",
        "one keystroke",
        format_ns(host_p95)
    );
    let verdict = if u128::from(live_p95) < TARGET.as_nanos() {
        "met"
    } else {
        "NOT met"
    };
    println!(
        "  {:<16} p95 {:>11}   {verdict} on this machine (live conversion on)",
        "one keystroke",
        format_ns(live_p95)
    );
    let verdict = if u128::from(suggest_p95) < TARGET.as_nanos() {
        "met"
    } else {
        "NOT met"
    };
    println!(
        "  {:<16} p95 {:>11}   {verdict} on this machine",
        "with suggestions",
        format_ns(suggest_p95)
    );

    drop(client);
    drop(process);
    drop(scratch);
    match over_limit {
        Some(limit) => Err(format!(
            "the host's fastest start took {:.2} times the reference, over the limit of {limit:.2}",
            ratio(fastest, reference)
        )),
        None => Ok(()),
    }
}

/// Readings with the longest lists of the whole reading: every kanji read
/// so comes after the words.
const LONG_LISTS: [&str; 4] = ["こう", "しょう", "かん", "き"];

/// Candidates the candidate window asks for at a time.
const PAGE: u8 = 64;

/// A phrase's list (the whole reading as one phrase) as the candidate
/// window asks for it: the first page, which is what opening the window
/// costs, the second, for which the host makes the rest of the list, and
/// each page after it, which the host has; the user waits for one of these
/// when moving past the last candidate there is. The same 64 asked for in
/// one piece (`PHRASE_CANDIDATES`) is timed in the same rounds, for
/// comparison with the first page.
fn phrase_pages(client: &Client, readings: &[String], rounds: usize) -> Result<(), String> {
    let mut whole = Samples::default();
    let mut first = Samples::default();
    let mut second = Samples::default();
    let mut later = Samples::default();
    let mut longest = 0;
    for _ in 0..rounds {
        for reading in readings.iter().map(String::as_str).chain(LONG_LISTS) {
            let fixed = [FixedPhrase {
                chars: reading.chars().count() as u16,
                text: None,
            }];
            call("set reading", client.set_reading(reading, Want::NONE))?;
            let started = Instant::now();
            let reply = client.phrase_candidates(&fixed, PAGE);
            whole.add(started.elapsed());
            std::hint::black_box(call("phrase candidates", reply)?);
            // A new reading, so that the host keeps no list from before.
            call("set reading", client.set_reading(reading, Want::NONE))?;
            let mut start = 0u16;
            let mut page_number = 0;
            loop {
                let started = Instant::now();
                let reply = client.phrase_page(&fixed, start, PAGE);
                let elapsed = started.elapsed();
                let page = call("phrase page", reply)?;
                match page_number {
                    0 => first.add(elapsed),
                    1 => second.add(elapsed),
                    _ => later.add(elapsed),
                }
                page_number += 1;
                start += page.texts.len() as u16;
                if !page.more || page.texts.is_empty() {
                    break;
                }
            }
            longest = longest.max(start);
        }
    }
    println!(
        "
a phrase's list, {PAGE} at a time, through the host: the whole reading as one phrase, \
         for the readings above and {}",
        LONG_LISTS.join(", ")
    );
    print_header("request");
    print_row("in one", &mut whole);
    print_row("1st page", &mut first);
    print_row("2nd page", &mut second);
    print_row("later", &mut later);
    println!(
        "  in one: {PAGE} candidates in one piece (PHRASE_CANDIDATES); 1st page: the same as the \
         first page of the list (PHRASE_PAGE); 2nd page: the host makes the rest of the list; \
         later: each page after it, from what the host keeps. Longest list: {longest} candidates"
    );
    Ok(())
}

/// The keystrokes of [`run`] again with live conversion on: through the
/// host as edits, and in-process the display policy alone with the
/// conversions it makes. Returns the p95 through the host and
/// the in-process samples. Live conversion is put back to its default
/// after. (The keystrokes with it off are `INPUT`s, which do not look at
/// the setting.)
fn live_keystrokes(
    client: &Client,
    typed: &[String],
    rounds: usize,
    dict_path: &str,
    table: &Arc<RomajiTable>,
) -> Result<(u64, Samples), String> {
    call(
        "switching live conversion on",
        client.set_setting(LIVE, "on"),
    )?;
    let mut through_host = new_buckets();
    let mut key = [0u8; 4];
    for round in 0..=rounds.div_ceil(4) {
        for keys in typed {
            call("cancel", client.cancel())?;
            for ch in keys.chars() {
                let started = Instant::now();
                let reply = client.edit(Edit::Insert(ch.encode_utf8(&mut key).to_string()));
                let elapsed = started.elapsed();
                let display = call("edit", reply)?;
                if round > 0 {
                    through_host[bucket_of(display.reading.chars().count())].add(elapsed);
                }
                std::hint::black_box(display);
            }
        }
    }
    call("cancel", client.cancel())?;
    call(
        "putting live conversion back to its default",
        client.set_setting(LIVE, ""),
    )?;
    let p95 = print_table(
        "one keystroke with live conversion on: key -> IPC -> composer -> conversion -> display policy -> IPC, what to display",
        "kana so far",
        &mut through_host,
    );

    // The policy alone, in-process, with the conversions it asks the
    // session for (the composer is not timed).
    let dict = Arc::new(Dictionary::open(dict_path).map_err(|e| format!("{dict_path}: {e}"))?);
    let mut session = Session::new(dict);
    let mut policy = Samples::default();
    let config = LiveConfig::steady();
    for round in 0..=rounds.div_ceil(4) {
        for keys in typed {
            session.clear();
            let mut live = Live::new(config.clone(), true);
            let mut composer = Composer::with_table(Arc::clone(table));
            let start = Instant::now();
            for (revision, ch) in keys.chars().enumerate() {
                composer.push(ch);
                session.set_reading(composer.kana());
                let started = Instant::now();
                let step = live.typed(
                    start.elapsed(),
                    &mut session,
                    revision as u64,
                    Pending {
                        keys: composer.pending(),
                        alone: composer.alone(),
                    },
                );
                let pieces = live.screen();
                let elapsed = started.elapsed();
                std::hint::black_box((step, pieces));
                if round > 0 {
                    policy.add(elapsed);
                }
            }
        }
    }
    policy.sort();
    Ok((p95, policy))
}

/// Times keystrokes on a connection that shows suggestions against `plain`,
/// one that does not, in the same rounds, after committing every reading
/// once on the first. Returns the p95 with suggestions over the readings
/// the latency goal covers.
fn with_suggestions(
    endpoint: &Endpoint,
    plain: &Client,
    readings: &[String],
    typed: &[String],
    rounds: usize,
) -> Result<u64, String> {
    let client = call(
        "connecting a second time",
        Client::connect(endpoint, client_options()),
    )?;
    // As many as the frontend can show; the user's setting (five, by
    // default) decides how many come.
    call("configure", client.set_suggestions(9))?;
    for reading in readings {
        call("set reading", client.set_reading(reading, Want::NONE))?;
        let list = call("candidates", client.candidates(Want::top(1), ""))?;
        if let Some(best) = list.candidates.first() {
            call("commit", client.commit(&best.text))?;
        }
    }
    let history = call("suggestion status", client.suggestion_status())?.history;

    let mut suggesting = new_buckets();
    let mut without = Samples::default();
    let (mut keys, mut offered, mut shown) = (0usize, 0usize, 0usize);
    let mut key = [0u8; 4];
    for round in 0..=rounds.div_ceil(4) {
        for keys_of_reading in typed {
            for (connection, shows) in [(plain, false), (&client, true)] {
                call("cancel", connection.cancel())?;
                for ch in keys_of_reading.chars() {
                    let started = Instant::now();
                    let reply = connection.input(ch.encode_utf8(&mut key), Want::BEST);
                    let elapsed = started.elapsed();
                    let composition = call("input", reply)?;
                    if round == 0 {
                        continue;
                    }
                    if shows {
                        suggesting[bucket_of(composition.reading.chars().count())].add(elapsed);
                        keys += 1;
                        offered += usize::from(!composition.suggestions.is_empty());
                        shown += composition.suggestions.len();
                    } else {
                        without.add(elapsed);
                    }
                    std::hint::black_box(composition);
                }
            }
        }
    }
    call("cancel", client.cancel())?;
    let mut all = Samples::default();
    for bucket in &suggesting {
        all.extend(bucket);
    }
    all.sort();
    println!(
        "\nwith suggestions: every reading committed once first ({history} input history entries)"
    );
    let p95 = print_table(
        "one keystroke through the host on a connection that shows suggestions (up to 5 with each key)",
        "kana so far",
        &mut suggesting,
    );
    print_row("without", &mut without);
    println!(
        "  suggestions came with {offered} of {keys} keystrokes ({:.1} on average)",
        shown as f64 / keys.max(1) as f64
    );
    println!(
        "  what suggestions cost per keystroke (difference of the p50s / p95s): {} / {}",
        format_ns(
            all.percentile(50.0)
                .saturating_sub(without.percentile(50.0))
        ),
        format_ns(
            all.percentile(95.0)
                .saturating_sub(without.percentile(95.0))
        )
    );
    Ok(p95)
}

/// What [`window`] found besides the report.
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowRun {
    /// Entries of the user dictionary given to the host.
    pub entries: usize,
    /// Items whose reading the host converted into more than one phrase.
    pub cut: usize,
    /// Items whose expected text is offered by the list of a phrase after
    /// the first, and not by the first's.
    pub later: usize,
}

/// The accuracy benchmark asked the way the candidate window asks: through
/// a real host (dictionary lane only), with the entries of `user_dict` added
/// as the settings program adds them. For each item: the reading, the
/// phrases the host converts it into (`PHRASES`), then the first page of
/// each phrase's list (`PHRASE_PAGE` from 0, as many as one reply carries),
/// in turn, as the user opens them: a second Space for the first, → for the
/// next. An item's candidates are those of the first list that offers an
/// expected text (the first phrase's if none does), each with the other
/// phrases as shown: what the user commits by picking from it. Nothing is
/// committed, so nothing is learned.
///
/// This is the list the frontends show. `bench accuracy`
/// without this asks the engine's whole-reading list
/// (`Session::candidates`), which differs from it in how deep it searches and
/// in what the rewriting stage is given.
pub fn window(
    dict_path: &str,
    host: &Path,
    user_dict: Option<&str>,
    now: Option<&str>,
    items: &[Item],
    options: Options,
) -> Result<(Report, WindowRun), String> {
    let started = start_at(dict_path, host, now)?;
    let client = &started.client;
    let mut run = WindowRun::default();
    if let Some(path) = user_dict {
        let text = std::fs::read_to_string(path).map_err(|e| format!("reading {path}: {e}"))?;
        let (entries, invalid) = tsubame_core::user::dictionary::parse_entries(&text);
        if let Some(line) = invalid.first() {
            return Err(format!("{path}: line {line} is not an entry"));
        }
        for entry in entries {
            let entry = UserEntry {
                reading: entry.reading,
                word: entry.word,
                pos: entry.pos,
                comment: entry.comment,
            };
            if !entry.is_valid() || !call("adding an entry", client.add_entry(&entry))? {
                return Err(format!("{path}: the host did not add an entry"));
            }
            run.entries += 1;
        }
    }
    let n_best = options.n_best.max(1);
    let mut outcomes = Vec::with_capacity(items.len());
    for item in items {
        let context = if options.use_context {
            item.context.as_str()
        } else {
            ""
        };
        call("left context", client.set_left_context(context))?;
        call("reading", client.set_reading(&item.reading, Want::BEST))?;
        let list = call("phrases", client.phrases(&[]))?;
        let shown: Vec<&str> = list.phrases.iter().map(|p| p.text.as_str()).collect();
        // The list of each phrase in turn, as the window asks for it when
        // the user moves there: the phrases before it as shown, then its
        // length. The first list that offers an expected text is the one
        // the user picks from; without one, the first phrase's.
        let mut ranked: Vec<String> = Vec::new();
        let mut fixed: Vec<FixedPhrase> = Vec::new();
        for (index, phrase) in list.phrases.iter().enumerate() {
            let chars = u16::try_from(phrase.reading.chars().count())
                .map_err(|_| "a phrase longer than a request can say".to_string())?;
            let mut asked = fixed.clone();
            asked.push(FixedPhrase { chars, text: None });
            let page = call(
                "phrase page",
                client.phrase_page(&asked, 0, MAX_CANDIDATES as u8),
            )?;
            let (before, after) = (shown[..index].concat(), shown[index + 1..].concat());
            let texts: Vec<String> = page
                .texts
                .iter()
                .take(n_best)
                .map(|text| format!("{before}{text}{after}"))
                .collect();
            let offers = texts.iter().any(|text| item.expected.contains(text));
            if index == 0 || offers {
                ranked = texts;
            }
            if offers {
                if index > 0 {
                    run.later += 1;
                }
                break;
            }
            fixed.push(FixedPhrase {
                chars,
                text: Some(phrase.text.clone()),
            });
        }
        if list.phrases.len() > 1 {
            run.cut += 1;
        }
        call("cancel", client.cancel())?;
        let output = ranked.first().cloned().unwrap_or_default();
        outcomes.push(Outcome {
            rank: ranked
                .iter()
                .position(|text| item.expected.contains(text))
                .map(|at| at + 1),
            cer: min_cer(&item.expected, &output),
            output,
            ranked,
            kind: None,
            detail: String::new(),
            spelling: None,
        });
    }
    Ok((Report { n_best, outcomes }, run))
}
