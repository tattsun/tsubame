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
//! * asking for 10 candidates for a reading that is already typed.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::latency::{
    Samples, TARGET, TARGET_MAX_KANA, bucket_of, format_ns, new_buckets, print_header, print_row,
    print_table,
};
use super::machine;
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::{Composer, Dictionary, Request, RomajiTable, Session};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::{EngineState, Want};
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

/// A directory that is removed with the run.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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
    /// longer than this many times [`reference_pass`].
    pub limit: Option<f64>,
}

impl Default for StartUp {
    fn default() -> Self {
        StartUp {
            starts: 1,
            limit: None,
        }
    }
}

/// Size of the buffer [`reference_pass`] reads.
const REFERENCE_BYTES: usize = 64 << 20;

/// A fixed piece of work timed in this process, so that the host's start
/// can be judged on the machine's own scale rather than in milliseconds that
/// differ from runner to runner: one pass of FNV-1a 64 over 64 MiB in
/// memory. That is the kind of work the host's start waits for (the
/// dictionary's checksum is FNV-1a 64 over the whole file, a chain of
/// multiplications that runs at the speed of one core), but of a size that
/// does not grow with the dictionary, so a dictionary that grows shows. The
/// fastest of five passes.
pub fn reference_pass() -> Duration {
    let buffer: Vec<u8> = (0..REFERENCE_BYTES)
        .map(|i| ((i as u32).wrapping_mul(0x9e37_79b1) >> 24) as u8)
        .collect();
    (0..5)
        .map(|_| {
            let started = Instant::now();
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for &b in std::hint::black_box(&buffer) {
                hash ^= u64::from(b);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            std::hint::black_box(hash);
            started.elapsed()
        })
        .min()
        .unwrap_or_default()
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
    let reference = reference_pass();
    println!(
        "  reference: one pass of FNV-1a over 64 MiB in this process, fastest of 5  {}",
        format_ns(reference.as_nanos() as u64)
    );
    println!("  (ratio: the time until converting divided by the reference)");
    println!(
        "  {:<5} {:>16} {:>16} {:>12}",
        "start", "until accepting", "until converting", "ratio"
    );
    let ratio = |took: Duration| took.as_secs_f64() / reference.as_secs_f64().max(1e-9);
    let mut fastest: Option<Duration> = None;
    let mut running = None;
    for number in 1..=start_up.starts.max(1) {
        // One host at a time, so that the starts do not share the machine.
        drop(running.take());
        let host = start(dict_path, host)?;
        println!(
            "  {number:<5} {:>16} {:>16} {:>12.2}",
            format_ns(host.listening.as_nanos() as u64),
            format_ns(host.ready.as_nanos() as u64),
            ratio(host.ready)
        );
        if let Some(account) = &host.account {
            println!("        host: {account}");
        }
        fastest = Some(fastest.map_or(host.ready, |best| best.min(host.ready)));
        running = Some(host);
    }
    let Started {
        client,
        process,
        _scratch: scratch,
        endpoint,
        ..
    } = running.expect("started at least once");
    let fastest = fastest.expect("started at least once");
    let over_limit = start_up.limit.filter(|&limit| ratio(fastest) > limit);
    if let Some(limit) = start_up.limit {
        println!(
            "  fastest start until converting: {:.2} times the reference, limit {limit:.2}: {}",
            ratio(fastest),
            if over_limit.is_some() {
                "OVER"
            } else {
                "within"
            }
        );
    }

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

    drop(client);
    drop(process);
    drop(scratch);
    match over_limit {
        Some(limit) => Err(format!(
            "the host's fastest start took {:.2} times the reference, over the limit of {limit:.2}",
            ratio(fastest)
        )),
        None => Ok(()),
    }
}
