//! Latency of a keystroke that goes through the engine host.
//!
//! Starts a real `tsubame-host` process on an endpoint of its own, connects
//! to it the way a frontend does, and measures on the machine it runs on:
//!
//! * how long the host takes to accept connections and to become ready
//!   (dictionary opened and fully verified);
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
//! * asking for 10 candidates for a reading that is already typed.
//!
//! The host keeps its user data in a directory of the benchmark's own,
//! removed at the end: the commits never reach the user's, and neither does
//! live conversion, which is a setting kept there and switched on here.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::hosted::Scratch;
use super::latency::{
    Samples, TARGET, TARGET_MAX_KANA, bucket_of, format_ns, new_buckets, print_header, print_row,
    print_table,
};
use super::machine;
use tsubame_core::live::{Config as LiveConfig, Live};
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::{Composer, Dictionary, Request, RomajiTable, Session};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::{Edit, EngineState, Want};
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

/// Runs the benchmark against a host started from `host` and prints a
/// report.
pub fn run(dict_path: &str, readings: &[String], rounds: usize, host: &Path) -> Result<(), String> {
    if readings.is_empty() {
        return Err("no readings to benchmark".to_string());
    }
    let rounds = rounds.max(1);
    let endpoint = Endpoint::new()
        .with_instance(&format!("bench{}", std::process::id()))
        .map_err(|e| e.to_string())?;

    let scratch =
        Scratch(std::env::temp_dir().join(format!("tsubame-bench{}", std::process::id())));

    let started = Instant::now();
    let child = Command::new(host)
        .arg("serve")
        .arg("--dict")
        .arg(dict_path)
        .args(endpoint.host_args())
        // The dictionary lane alone; `bench typing --through-host` measures
        // the host with its neural lane.
        .arg("--no-neural")
        .arg("--user-data-dir")
        .arg(&scratch.0)
        .arg("-q")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("starting {}: {e}", host.display()))?;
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

    let mut connects = Samples::default();
    for _ in 0..50 {
        let started = Instant::now();
        let extra = Client::connect(&endpoint, client_options());
        let elapsed = started.elapsed();
        call("connecting a second time", extra)?;
        connects.add(elapsed);
    }
    connects.sort();

    let transport = if cfg!(windows) {
        "named pipe"
    } else {
        "Unix domain socket"
    };
    println!("\nengine host in its own process, reached over a {transport}");
    println!(
        "  launch until it accepts connections       {:>11}",
        format_ns(listening.as_nanos() as u64)
    );
    println!(
        "  launch until ready (dictionary verified)  {:>11}",
        format_ns(ready.as_nanos() as u64)
    );
    println!(
        "  connect + handshake, p50/max              {:>11} / {}  ({} runs)",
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
    Ok(())
}

/// The keystrokes of [`run`] again with live conversion on: through the
/// host as edits, and in-process the display policy alone with the
/// conversions it makes. Returns the p95 through the host and
/// the in-process samples. Live conversion is switched off again after.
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
        "switching live conversion off",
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
                    composer.pending(),
                );
                let pieces = live.pieces();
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
