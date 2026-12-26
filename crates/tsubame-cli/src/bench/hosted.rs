//! The neural lane measured where a frontend meets it: through the engine
//! host.
//!
//! Everything here starts a real `tsubame-host`, which starts a real
//! `tsubame-infer` with reduced rights and the real model, and talks to the
//! host the way a frontend does: keys in, compositions back, verified
//! conversions pushed as updates. Nothing of the lane runs in this process,
//! so the numbers include what the in-process benchmarks leave out: two
//! process boundaries, the host's queue, and the inference process's
//! lowered priority.
//!
//! * [`accuracy()`]: every item's reading set at once, the verified result
//!   taken from the pushed update. Comparable item by item with
//!   `bench accuracy --neural`.
//! * [`typing()`]: start-up, memory of both processes, the time from a key
//!   to its verified result, the keystroke path while the model is busy,
//!   and, with `--loads`, typing at a steady pace beside busy threads, as
//!   other programs would keep the processors busy.
//! * [`learning()`]: the learning benchmark with verification on, the guard
//!   that keeps the model from undoing what the user taught on and off.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::accuracy::{Options, Outcome, Report, min_cer};
use super::latency::{BUCKETS, Samples, bucket_of, format_ns};
use super::learning;
use super::stats::sign_test;
use super::{Item, machine};
use tsubame_core::romaji::kana_to_romaji;
use tsubame_core::{Dictionary, LearningParams, RomajiTable, Session};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::{
    Chosen, Composition, EngineState, ErrorCode, MAX_CANDIDATES, NeuralState, NeuralStatus,
    Setting, Update, Want,
};
use tsubame_ipc::transport::{Endpoint, TransportError};

/// How long anything may take before the benchmark gives up on it. Far
/// above what is expected: this is a measurement, not a frontend.
const PATIENCE: Duration = Duration::from_secs(120);

/// How often a pushed update is looked for. Also the resolution of the
/// times from a key to its verified result.
pub(crate) const POLL: Duration = Duration::from_micros(200);

/// What to start.
#[derive(Debug, Clone)]
pub struct Launch {
    pub host: PathBuf,
    /// The inference program the host is to start; `None`: the host's own,
    /// which for a host in a macOS application bundle is the bundle's XPC
    /// service, started by launchd.
    pub infer: Option<PathBuf>,
    pub model: PathBuf,
    pub dict: String,
    /// Threads of the inference process; the host's default if `None`.
    pub threads: Option<usize>,
    /// Milliseconds one verification may take, 0 for no limit; the host's
    /// default if `None`.
    pub budget_ms: Option<u64>,
    /// Without it the host converts with the dictionary alone.
    pub lane: bool,
    /// Keep a user dictionary and learning data, in a directory of this
    /// run's own.
    pub user_data: bool,
    /// Let the model overrule what the user taught (the control).
    pub ignore_taught: bool,
    /// A verified conversion counts as seen at once: the simulated user
    /// always looks before committing.
    pub seen_at_once: bool,
    /// The date and time the host is to convert with (its `--now`); the
    /// system's if `None`.
    pub now: Option<String>,
}

/// The inference program next to the host program; `None` (the host's
/// own) for the host of a macOS application bundle, which has launchd
/// start the bundle's inference service and takes no other program while
/// it serves a Mach service.
pub fn find_infer(explicit: Option<&str>, host: &Path) -> Result<Option<PathBuf>, String> {
    let path = match explicit {
        Some(path) => PathBuf::from(path),
        None if in_application_bundle(host) => return Ok(None),
        None => host.with_file_name(format!("tsubame-infer{}", std::env::consts::EXE_SUFFIX)),
    };
    if path.is_file() {
        Ok(Some(path))
    } else {
        Err(format!(
            "{}: no such file; build it (`cargo build --release -p tsubame-infer --features \
             llama`) or pass --infer <FILE>",
            path.display()
        ))
    }
}

/// Whether `program` is the program of a macOS application bundle
/// (`<name>.app/Contents/MacOS/<program>`), on macOS.
fn in_application_bundle(program: &Path) -> bool {
    let mut up = program.ancestors().skip(1).map(Path::file_name);
    cfg!(target_os = "macos")
        && matches!(
            (up.next(), up.next(), up.next()),
            (Some(Some(macos)), Some(Some(contents)), Some(Some(bundle)))
                if macos == "MacOS"
                    && contents == "Contents"
                    && Path::new(bundle).extension().is_some_and(|extension| extension == "app")
        )
}

/// A directory of the benchmark's own, removed when it ends.
pub(super) struct Scratch(pub(super) PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

/// A running host and what starting it took.
pub struct Running {
    // Dropped in this order: the process first, then its directory.
    process: HostProcess,
    _scratch: Option<Scratch>,
    endpoint: Endpoint,
    /// From launch until the host accepted a connection.
    pub listening: Duration,
    /// From launch until the dictionary lane was ready.
    pub ready: Duration,
    /// From launch until the neural lane was ready, and what it said then.
    pub lane: Option<(Duration, NeuralStatus)>,
}

fn client_options() -> ClientOptions {
    ClientOptions {
        call_timeout: PATIENCE,
        connect_timeout: PATIENCE,
        ..ClientOptions::default()
    }
}

pub(crate) fn call<T>(what: &str, result: Result<T, ClientError>) -> Result<T, String> {
    result.map_err(|e| format!("{what}: {e}"))
}

static LAUNCHES: AtomicU32 = AtomicU32::new(0);

impl Running {
    /// Starts a host and waits until it converts, and, with the lane, until
    /// the model is ready. A lane that is off is an error that says why.
    pub fn start(launch: &Launch) -> Result<Running, String> {
        Running::start_lane(launch, false)
    }

    /// Like [`Running::start`], but with the lane in whatever state it is
    /// in once it has started (off included) rather than an error.
    fn start_lane(launch: &Launch, any_state: bool) -> Result<Running, String> {
        let number = LAUNCHES.fetch_add(1, Ordering::Relaxed);
        let name = format!("bench{}x{number}", std::process::id());
        let endpoint = Endpoint::new()
            .with_instance(&name)
            .map_err(|e| e.to_string())?;
        let mut command = Command::new(&launch.host);
        command
            .arg("serve")
            .arg("--dict")
            .arg(&launch.dict)
            .args(endpoint.host_args())
            .args(launch.now.iter().flat_map(|now| ["--now", now.as_str()]))
            .arg("-q")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if launch.lane {
            if let Some(infer) = &launch.infer {
                command.arg("--infer").arg(infer);
            }
            command.arg("--model").arg(&launch.model);
            if let Some(threads) = launch.threads {
                command.arg("--neural-threads").arg(threads.to_string());
            }
            if let Some(budget) = launch.budget_ms {
                command.arg("--neural-budget-ms").arg(budget.to_string());
            }
            if launch.ignore_taught {
                command.arg("--neural-ignore-taught");
            }
            if launch.seen_at_once {
                command.arg("--neural-shown-after-ms").arg("0");
            }
        } else {
            command.arg("--no-neural");
        }
        let scratch = if launch.user_data {
            let dir = std::env::temp_dir().join(format!("tsubame-{name}"));
            command.arg("--user-data-dir").arg(&dir);
            Some(Scratch(dir))
        } else {
            command.arg("--no-user-data");
            None
        };

        let started = Instant::now();
        let child = command
            .spawn()
            .map_err(|e| format!("starting {}: {e}", launch.host.display()))?;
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
                    std::thread::sleep(POLL);
                }
                Err(e) => return Err(format!("connecting to the host: {e}")),
            }
        };
        let listening = started.elapsed();
        loop {
            match call("status", client.status())?.state {
                EngineState::Ready => break,
                EngineState::Failed => {
                    return Err(format!("the host could not load {}", launch.dict));
                }
                EngineState::Warming if started.elapsed() > PATIENCE => {
                    return Err("the host did not become ready".to_string());
                }
                EngineState::Warming => std::thread::sleep(POLL),
            }
        }
        let ready = started.elapsed();
        let lane = if launch.lane {
            loop {
                let status = call("neural status", client.neural_status())?;
                match status.state {
                    // Resting from the start: its pass at start-up did not
                    // fit the time a verification gets. It tries again
                    // when typed at, which is what the benchmark does.
                    NeuralState::Ready | NeuralState::Paused => {
                        break Some((started.elapsed(), status));
                    }
                    NeuralState::Starting | NeuralState::Restarting
                        if started.elapsed() <= PATIENCE =>
                    {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    NeuralState::Starting | NeuralState::Restarting => {
                        return Err("the host's neural lane did not start".to_string());
                    }
                    _ if any_state => break Some((started.elapsed(), status)),
                    state => {
                        return Err(format!(
                            "the host's neural lane is not running: {}",
                            state.describe()
                        ));
                    }
                }
            }
        } else {
            None
        };
        Ok(Running {
            process,
            _scratch: scratch,
            endpoint,
            listening,
            ready,
            lane,
        })
    }

    pub fn connect(&self) -> Result<Client, String> {
        call(
            "connecting",
            Client::connect(&self.endpoint, client_options()),
        )
    }

    /// A connection that is pushed verified conversions.
    pub fn listening_client(&self, candidates: usize) -> Result<Client, String> {
        let client = self.connect()?;
        let want = Want::top(candidates.clamp(1, MAX_CANDIDATES) as u8);
        call(
            "asking for updates",
            client.configure(Setting::LateUpdates(want)),
        )?;
        Ok(client)
    }

    pub fn host_pid(&self) -> u32 {
        self.process.0.id()
    }
}

/// How long after a key a second update for its reading can come, if the
/// first is not the last: until then the host may look further into what it
/// has found (`NeuralOptions::overtime`), and a little longer.
const OVERTIME: Duration = Duration::from_millis(1600);

/// Waits for the update for `revision`, and for the second one if the first
/// is not the last. There may be none: the host sends nothing if it finds
/// the same again.
fn await_update(client: &Client, revision: u32, deadline: Instant) -> Option<Update> {
    let update = next_update(client, revision, deadline)?;
    if update.last {
        return Some(update);
    }
    next_update(client, revision, Instant::now() + OVERTIME).or(Some(update))
}

/// Waits for an update for `revision`.
fn next_update(client: &Client, revision: u32, deadline: Instant) -> Option<Update> {
    loop {
        if let Some(update) = client.take_update()
            && update.revision == revision
        {
            return Some(update);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(POLL);
    }
}

fn first(candidates: &[tsubame_ipc::proto::Candidate]) -> String {
    candidates.first().map_or(String::new(), |c| c.text.clone())
}

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}

/// Resident memory of a process in KiB: now, and at its highest if the
/// system says.
fn memory_kib(pid: u32) -> Option<(u64, Option<u64>)> {
    if cfg!(target_os = "linux") {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let field = |name: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|n| n.parse::<u64>().ok())
        };
        return Some((field("VmRSS:")?, field("VmHWM:")));
    }
    let output = if cfg!(windows) {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .ok()?
    } else {
        Command::new("ps")
            .args(["-o", "rss=", "-p", &pid.to_string()])
            .output()
            .ok()?
    };
    let text = String::from_utf8_lossy(&output.stdout);
    // `ps`: the number alone. `tasklist`: the last field, `"12,345 K"`.
    let field = text.trim().rsplit("\",\"").next()?;
    let digits: String = field.chars().filter(char::is_ascii_digit).collect();
    Some((digits.parse().ok()?, None))
}

fn print_memory(label: &str, pid: u32) {
    match memory_kib(pid) {
        Some((now, Some(peak))) => println!(
            "  {label:<22} {:>7.1} MiB resident (at most {:.1} MiB)",
            now as f64 / 1024.0,
            peak as f64 / 1024.0
        ),
        Some((now, None)) => println!("  {label:<22} {:>7.1} MiB resident", now as f64 / 1024.0),
        None => println!("  {label:<22} not available on this system"),
    }
}

fn restrictions(bits: u16) -> String {
    use tsubame_ipc::worker::restriction;
    let names: Vec<&str> = [
        (restriction::FILES, "files"),
        (restriction::SOCKETS, "sockets"),
        (restriction::PROCESSES, "new processes"),
        (restriction::PRIORITY, "normal priority"),
        (restriction::NO_DUMP, "core dumps"),
    ]
    .into_iter()
    .filter(|(bit, _)| bits & bit != 0)
    .map(|(_, name)| name)
    .collect();
    if names.is_empty() {
        "nothing".to_string()
    } else {
        names.join(", ")
    }
}

fn print_lane(status: &NeuralStatus) {
    let budget = match status.budget_millis {
        0 => "no time limit".to_string(),
        millis => format!("at most {millis} ms per verification"),
    };
    println!(
        "inference   {} | {} threads, {budget}",
        status.runtime, status.threads
    );
    println!(
        "            its own process, without: {}",
        restrictions(status.restrictions)
    );
}

// ----- accuracy ---------------------------------------------------------------

/// The accuracy benchmark through the host.
pub struct HostedAccuracy {
    /// What a frontend that applies the updates shows.
    pub verified: Report,
    /// What the keystroke's own answer said.
    pub draft: Report,
    /// Items for which no verified conversion arrived.
    unverified: usize,
    /// Items the host refused (a reading longer than it accepts).
    refused: usize,
    times: Samples,
    before: NeuralStatus,
    after: NeuralStatus,
}

/// Sets every item's reading on a connection of its own and takes the
/// verified conversion from the pushed update.
pub fn accuracy(
    launch: &Launch,
    items: &[Item],
    options: Options,
) -> Result<HostedAccuracy, String> {
    let running = Running::start(launch)?;
    let n_best = options.n_best.clamp(1, MAX_CANDIDATES);
    let want = Want::top(n_best as u8);
    let (_, before) = running.lane.clone().ok_or("the lane is needed")?;
    print_lane(&before);
    let mut run = HostedAccuracy {
        verified: Report {
            n_best,
            outcomes: Vec::with_capacity(items.len()),
        },
        draft: Report {
            n_best,
            outcomes: Vec::with_capacity(items.len()),
        },
        unverified: 0,
        refused: 0,
        times: Samples::default(),
        before,
        after: NeuralStatus::default(),
    };
    let outcome = |item: &Item, ranked: &[String]| Outcome {
        rank: ranked
            .iter()
            .position(|text| item.expected.contains(text))
            .map(|at| at + 1),
        cer: min_cer(&item.expected, ranked.first().map_or("", String::as_str)),
        output: ranked.first().cloned().unwrap_or_default(),
        ranked: ranked.to_vec(),
        kind: None,
        detail: String::new(),
        spelling: None,
    };
    let control = running.connect()?;
    for item in items {
        // A connection per item: nothing of one item's verification is
        // carried into the next, as in the in-process benchmark.
        let client = running.listening_client(n_best)?;
        if options.use_context && !item.context.is_empty() {
            call("left context", client.set_left_context(&item.context))?;
        }
        let started = Instant::now();
        let composition = match client.set_reading(&item.reading, want) {
            Ok(composition) => composition,
            Err(ClientError::Host(ErrorCode::LimitExceeded)) => {
                run.refused += 1;
                run.draft.outcomes.push(outcome(item, &[]));
                run.verified.outcomes.push(outcome(item, &[]));
                continue;
            }
            Err(e) => return Err(format!("set reading: {e}")),
        };
        let draft: Vec<String> = composition.candidates.into_iter().map(|c| c.text).collect();
        let update = await_update(&client, composition.revision, started + PATIENCE);
        let verified: Vec<String> = match update {
            Some(update) => {
                run.times.add(started.elapsed());
                update.candidates.into_iter().map(|c| c.text).collect()
            }
            None => {
                run.unverified += 1;
                // Was it the lane that went away?
                let status = call("neural status", control.neural_status())?;
                if status.state != NeuralState::Ready {
                    return Err(format!(
                        "the neural lane stopped during the run: {}",
                        status.state.describe()
                    ));
                }
                draft.clone()
            }
        };
        run.draft.outcomes.push(outcome(item, &draft));
        run.verified.outcomes.push(outcome(item, &verified));
    }
    run.after = call("neural status", control.neural_status())?;
    Ok(run)
}

impl HostedAccuracy {
    pub fn render(&mut self) -> String {
        let mut out = String::new();
        let n = self.verified.items();
        let (mut fixed, mut broken) = (0, 0);
        for (draft, verified) in self.draft.outcomes.iter().zip(&self.verified.outcomes) {
            match (draft.correct(), verified.correct()) {
                (false, true) => fixed += 1,
                (true, false) => broken += 1,
                _ => {}
            }
        }
        let _ = writeln!(
            out,
            "\nthrough the host, against the keystroke's own answer:"
        );
        let _ = writeln!(
            out,
            "  dictionary draft top-1   {:.1}% ({}/{n})",
            self.draft.top1_percent(),
            self.draft.top1()
        );
        let _ = writeln!(
            out,
            "  after the update top-1   {:.1}% ({}/{n}); {fixed} fixed, {broken} broken, \
             sign test p = {:.4}",
            self.verified.top1_percent(),
            self.verified.top1(),
            sign_test(fixed, broken)
        );
        let changed = self.after.changed.saturating_sub(self.before.changed);
        let _ = writeln!(
            out,
            "  updates                  {} arrived ({changed} changed the first candidate), \
             {} did not, {} readings refused as too long",
            self.times.len(),
            self.unverified,
            self.refused
        );
        let (p50, p95, max) = self.times.summary();
        let _ = writeln!(
            out,
            "  reading set to update    p50 {}, p95 {}, max {} (whole sentences, nothing \
             cached; this machine)",
            format_ns(p50),
            format_ns(p95),
            format_ns(max)
        );
        let _ = writeln!(
            out,
            "  inference processes      {} started, {} failed",
            self.after.starts, self.after.faults
        );
        out
    }
}

// ----- typing ------------------------------------------------------------------

/// What `typing` runs.
#[derive(Debug, Clone)]
pub struct TypingOptions {
    /// Sentences typed without hurry (each key waits for its result).
    pub items: usize,
    /// Sentences typed against the clock, per pace and load.
    pub paced_items: usize,
    /// Time between keys in the paced runs.
    pub key_interval: Duration,
    /// Busy threads to run beside the paced runs, one run per entry.
    pub loads: Vec<usize>,
    /// How many times to start the host for the start-up times.
    pub starts: usize,
    /// At the end, start the host again beside this many busy threads, stop
    /// them, and type: how soon the lane works once the machine is calm.
    pub start_beside: Option<usize>,
}

/// Threads that do nothing useful as fast as they can: the other programs
/// of a busy machine. They count what they get done, so that what the lane
/// takes from them can be measured: the same keys at the same pace are
/// typed on a connection that is verified for and on one that is not, and
/// the work the threads did per second is compared.
pub(super) struct Load {
    stop: Arc<AtomicBool>,
    /// Blocks of work done, all threads together.
    done: Arc<AtomicU64>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Load {
    pub(super) fn start(threads: usize) -> Load {
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicU64::new(0));
        let threads = (0..threads)
            .map(|_| {
                let stop = Arc::clone(&stop);
                let done = Arc::clone(&done);
                std::thread::spawn(move || {
                    let mut x = 1u64;
                    while !stop.load(Ordering::Relaxed) {
                        for _ in 0..50_000 {
                            x = std::hint::black_box(
                                x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1),
                            );
                        }
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                })
            })
            .collect();
        Load {
            stop,
            done,
            threads,
        }
    }

    fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }
}

/// Work done by the busy threads, and processor time used by the engine
/// host and the inference process, over the parts of a paced run that typed
/// on one connection.
#[derive(Default)]
struct Spent {
    /// Blocks of the busy threads' work.
    work: u64,
    wall: Duration,
    /// Processor time of the host and of the inference process (Linux,
    /// macOS).
    host: Option<Duration>,
    infer: Option<Duration>,
}

impl Spent {
    fn rate(&self) -> f64 {
        self.work as f64 / self.wall.as_secs_f64().max(1e-9)
    }
}

/// Processor time a process has used so far (user and system), where the
/// system says (Linux; macOS, from `ps`, to 10 ms).
fn cpu_time(pid: u32) -> Option<Duration> {
    if pid == 0 {
        return None;
    }
    if cfg!(target_os = "macos") {
        let output = Command::new("ps")
            .args(["-o", "time=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        return parse_ps_time(String::from_utf8_lossy(&output.stdout).trim());
    }
    if !cfg!(target_os = "linux") {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name, in parentheses, may contain spaces.
    let rest = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // After the name: state is field 3 of the line, utime 14, stime 15.
    let ticks: u64 = fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?;
    // The kernel's USER_HZ is 100 on x86-64 and on ARM.
    Some(Duration::from_millis(ticks * 10))
}

/// `ps`'s processor time: `[[hours:]minutes:]seconds[.hundredths]`.
fn parse_ps_time(text: &str) -> Option<Duration> {
    if text.split(':').count() > 3 {
        return None;
    }
    let mut parts = text.rsplit(':');
    let mut total: f64 = parts.next()?.parse().ok()?;
    for (part, unit) in parts.zip([60.0, 3600.0]) {
        total += f64::from(part.parse::<u32>().ok()?) * unit;
    }
    Duration::try_from_secs_f64(total).ok()
}

/// Measures `body` into `spent`.
fn spending<T>(spent: &mut Spent, load: &Load, pids: (u32, u32), body: impl FnOnce() -> T) -> T {
    let (work, began) = (load.done(), Instant::now());
    let (host, infer) = (cpu_time(pids.0), cpu_time(pids.1));
    let result = body();
    spent.wall += began.elapsed();
    spent.work += load.done() - work;
    let add = |total: &mut Option<Duration>, before: Option<Duration>, pid: u32| {
        *total = match (before, cpu_time(pid)) {
            (Some(before), Some(after)) => {
                Some(total.unwrap_or_default() + after.saturating_sub(before))
            }
            _ => None,
        };
    };
    add(&mut spent.host, host, pids.0);
    add(&mut spent.infer, infer, pids.1);
    result
}

impl Drop for Load {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Totals of one typed pass.
#[derive(Default)]
struct Typed {
    sentences: usize,
    keys: usize,
    /// Round trips of the keys: the keystroke path.
    sync: Samples,
    /// Keys that changed the kana, i.e. that the lane was asked about.
    asked: usize,
    /// Key to verified result, for the results that arrived while their
    /// reading was still the current one; by kana so far, and together.
    verified: Vec<Samples>,
    verified_all: Samples,
    /// Sentences whose last reading was verified, and how long after the
    /// last key.
    finals: Samples,
    /// When the first verified result arrived.
    first_verified: Option<Instant>,
    correct_draft: usize,
    correct_shown: usize,
    /// Unhurried pass only: sentences whose result is the one the whole
    /// reading gets when it is set at once.
    same_as_at_once: usize,
    compared: usize,
}

/// The part of the reading the host's lane verifies; see the host's
/// `lane_part`.
fn lane_part(composition: &Composition) -> &str {
    if composition.pending.is_empty() {
        return &composition.reading;
    }
    composition
        .reading
        .strip_suffix(composition.pending.as_str())
        .unwrap_or(&composition.reading)
}

/// Types one sentence. With a `pace`, keys are sent on that clock whatever
/// has arrived; without, each key waits for its verified result (or for
/// `patience` to run out). That is the first one: if the host is not done
/// with the reading, the next key interrupts it. Returns the dictionary's
/// draft for the last kana and the text on screen at the end, when the host
/// is done.
fn type_sentence(
    client: &Client,
    keys: &str,
    pace: Option<Duration>,
    patience: Duration,
    typed: &mut Typed,
) -> Result<(String, String), String> {
    call("cancel", client.cancel())?;
    typed.sentences += 1;
    let began = Instant::now();
    let mut lane_reading = String::new();
    // The revision an update is expected for, when its key was sent, and
    // the kana at that point.
    let mut waiting: Option<(u32, Instant, usize)> = None;
    let mut shown = String::new();
    let mut draft = String::new();
    let mut key_bytes = [0u8; 4];
    let take =
        |waiting: &mut Option<(u32, Instant, usize)>, shown: &mut String, typed: &mut Typed| {
            if let Some((revision, sent, kana)) = *waiting
                && let Some(update) = client.take_update()
                && update.revision == revision
            {
                let elapsed = sent.elapsed();
                typed.first_verified.get_or_insert_with(Instant::now);
                typed.verified[bucket_of(kana)].add(elapsed);
                typed.verified_all.add(elapsed);
                *shown = first(&update.candidates);
                *waiting = None;
                return Some((elapsed, update.last, revision));
            }
            None
        };
    for (index, key) in keys.chars().enumerate() {
        match pace {
            Some(pace) => {
                let due = began + pace * index as u32;
                while Instant::now() < due {
                    take(&mut waiting, &mut shown, typed);
                    std::thread::sleep(POLL);
                }
            }
            None => {
                let deadline = Instant::now() + patience;
                while waiting.is_some() && Instant::now() < deadline {
                    if take(&mut waiting, &mut shown, typed).is_none() {
                        std::thread::sleep(POLL);
                    }
                }
            }
        }
        let sent = Instant::now();
        let composition = client.input(key.encode_utf8(&mut key_bytes), Want::BEST);
        typed.sync.add(sent.elapsed());
        typed.keys += 1;
        let composition = call("input", composition)?;
        shown = first(&composition.candidates);
        let part = lane_part(&composition);
        if part != lane_reading {
            lane_reading.clear();
            lane_reading.push_str(part);
            draft.clone_from(&shown);
            waiting = (!part.is_empty()).then(|| {
                typed.asked += 1;
                (composition.revision, sent, part.chars().count())
            });
        } else if let Some((revision, _, _)) = &mut waiting {
            // A key that is not a kana yet: the result will be pushed for
            // the revision as it is now.
            *revision = composition.revision;
        }
    }
    // The last reading gets the time the others would have had, and more.
    let deadline = Instant::now() + patience;
    while waiting.is_some() && Instant::now() < deadline {
        if let Some((elapsed, last, revision)) = take(&mut waiting, &mut shown, typed) {
            typed.finals.add(elapsed);
            if !last && let Some(update) = next_update(client, revision, Instant::now() + OVERTIME)
            {
                shown = first(&update.candidates);
            }
        } else {
            std::thread::sleep(POLL);
        }
    }
    Ok((draft, shown))
}

fn print_times(title: &str, by_length: &mut [Samples], all: &mut Samples) {
    println!("\n{title}");
    println!(
        "  {:<11} {:>8} {:>11} {:>11} {:>11}",
        "kana so far", "results", "p50", "p95", "max"
    );
    for (index, samples) in by_length.iter_mut().enumerate() {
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
    let (p50, p95, max) = all.summary();
    println!(
        "  {:<11} {:>8} {:>11} {:>11} {:>11}",
        "all",
        all.len(),
        format_ns(p50),
        format_ns(p95),
        format_ns(max)
    );
}

fn print_sync(label: &str, samples: &mut Samples) {
    samples.sort();
    println!(
        "  {label:<34} {:>7} {:>10} {:>10} {:>10} {:>10}",
        samples.len(),
        format_ns(samples.percentile(50.0)),
        format_ns(samples.percentile(95.0)),
        format_ns(samples.percentile(99.0)),
        format_ns(samples.percentile(100.0)),
    );
}

/// What the lane's counters say happened between two looks at them.
fn print_counters(before: &NeuralStatus, after: &NeuralStatus) {
    let d = |a: u32, b: u32| b.saturating_sub(a);
    println!(
        "  the lane: {} verified, {} abandoned for a newer reading, {} out of time; {} \
         inference processes failed; now {}",
        d(before.verified, after.verified),
        d(before.abandoned, after.abandoned),
        d(before.timeouts, after.timeouts),
        d(before.faults, after.faults),
        after.state.describe()
    );
}

/// Runs the typing measurements and prints the report.
pub fn typing(launch: &Launch, items: &[Item], options: &TypingOptions) -> Result<(), String> {
    let dict = Dictionary::open(&launch.dict).map_err(|e| format!("{}: {e}", launch.dict))?;
    println!("tsubame typing benchmark, through the engine host");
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
    drop(dict);

    // Start-up, several times: the first start also pays for whatever of
    // the files is not in the system's cache.
    println!(
        "\nstart-up (launching the host; it starts the inference process, or has launchd start it)"
    );
    println!(
        "  {:<5} {:>12} {:>12} {:>12}   {:>10} {:>10} {:>10}",
        "start", "accepting", "dictionary", "model ready", "(hashing", "loading", "one pass)"
    );
    let mut running = None;
    for start in 1..=options.starts.max(1) {
        drop(running.take());
        let host = Running::start(launch)?;
        let (lane_ready, status) = host.lane.clone().ok_or("the lane is needed")?;
        println!(
            "  {start:<5} {:>12} {:>12} {:>12}   {:>10} {:>10} {:>10}",
            format_ns(host.listening.as_nanos() as u64),
            format_ns(host.ready.as_nanos() as u64),
            format_ns(lane_ready.as_nanos() as u64),
            format!("{} ms", status.hash_millis),
            format!("{} ms", status.load_millis),
            format!("{:.1} ms", f64::from(status.warm_micros) / 1000.0),
        );
        running = Some(host);
    }
    let running = running.expect("started at least once");
    let (_, at_start) = running.lane.clone().expect("checked above");
    println!(
        "  (dictionary: until keys are converted; model ready: until conversions are also \
         verified)"
    );
    print_lane(&at_start);

    let control = running.connect()?;
    let status = || call("neural status", control.neural_status());
    println!("\nmemory when ready, nothing typed yet");
    print_memory("engine host", running.host_pid());
    print_memory("inference process", at_start.worker_pid);

    let table = Arc::new(RomajiTable::default_table());
    let keys_of = |item: &Item| kana_to_romaji(&table, &item.reading);
    let budget = Duration::from_millis(u64::from(at_start.budget_millis));
    // How long a result is waited for: a little longer than the host lets
    // a verification run, or, without a limit, as long as it takes.
    let patience = if budget.is_zero() {
        PATIENCE
    } else {
        budget + Duration::from_millis(250)
    };

    // The keystroke path with the lane idle: a connection that does not
    // ask for updates is not verified for.
    let unhurried = &items[..options.items.min(items.len())];
    let plain = running.connect()?;
    let mut idle = Typed {
        verified: vec![Samples::default(); BUCKETS.len()],
        ..Typed::default()
    };
    for item in unhurried {
        type_sentence(&plain, &keys_of(item), None, Duration::ZERO, &mut idle)?;
    }
    drop(plain);

    // Unhurried: every key waits for its verified result.
    let client = running.listening_client(1)?;
    let at_once = running.listening_client(1)?;
    let before = status()?;
    let mut pass = Typed {
        verified: vec![Samples::default(); BUCKETS.len()],
        ..Typed::default()
    };
    for item in unhurried {
        let (draft, shown) = type_sentence(&client, &keys_of(item), None, patience, &mut pass)?;
        pass.correct_draft += usize::from(item.expected.contains(&draft));
        pass.correct_shown += usize::from(item.expected.contains(&shown));
        // The same reading, set at once on another connection.
        call("cancel", at_once.cancel())?;
        if let Ok(composition) = at_once.set_reading(&item.reading, Want::BEST)
            && let Some(update) =
                await_update(&at_once, composition.revision, Instant::now() + patience)
        {
            pass.compared += 1;
            pass.same_as_at_once += usize::from(first(&update.candidates) == shown);
        }
    }
    let after = status()?;
    println!(
        "\nunhurried: {} sentences, {} keys; each key waits for its verified result (at most \
         {})",
        pass.sentences,
        pass.keys,
        format_ns(patience.as_nanos() as u64)
    );
    println!(
        "  keys that changed the kana: {}; verified results that arrived: {} ({:.1}%)",
        pass.asked,
        pass.verified_all.len(),
        percent(pass.verified_all.len(), pass.asked)
    );
    print_counters(&before, &after);
    print_times(
        "key to verified result, through the host (key -> host -> inference process -> host -> update)",
        &mut pass.verified,
        &mut pass.verified_all,
    );
    println!(
        "\n  sentence right at the end: dictionary draft {:.1}%, as shown after the updates \
         {:.1}% ({} sentences)",
        percent(pass.correct_draft, pass.sentences),
        percent(pass.correct_shown, pass.sentences),
        pass.sentences
    );
    println!(
        "  typed key by key, {} of {} sentences end as they do when the reading is set at once",
        pass.same_as_at_once, pass.compared
    );
    drop(at_once);

    // Against the clock, with and without other programs wanting the
    // processors.
    let paced = &items[..options.paced_items.min(items.len())];
    let plain = running.connect()?;
    let mut rows: Vec<(String, Typed, Typed)> = Vec::new();
    for &load in &options.loads {
        let busy = Load::start(load);
        let before = status()?;
        let pids = (running.host_pid(), before.worker_pid);
        // The same keys at the same pace on a connection that is not
        // verified for: what the load alone does to the keystroke path, and
        // how much the busy threads get done without the lane. The two
        // connections take turns, sentence by sentence, so that a runner
        // that slows down or speeds up meanwhile affects both alike.
        let mut idle = Typed {
            verified: vec![Samples::default(); BUCKETS.len()],
            ..Typed::default()
        };
        let mut pass = Typed {
            verified: vec![Samples::default(); BUCKETS.len()],
            ..Typed::default()
        };
        let (mut spent_idle, mut spent_lane) = (Spent::default(), Spent::default());
        for item in paced {
            spending(&mut spent_idle, &busy, pids, || {
                type_sentence(
                    &plain,
                    &keys_of(item),
                    Some(options.key_interval),
                    Duration::ZERO,
                    &mut idle,
                )
            })?;
            let (draft, shown) = spending(&mut spent_lane, &busy, pids, || {
                type_sentence(
                    &client,
                    &keys_of(item),
                    Some(options.key_interval),
                    patience,
                    &mut pass,
                )
            })?;
            pass.correct_draft += usize::from(item.expected.contains(&draft));
            pass.correct_shown += usize::from(item.expected.contains(&shown));
        }
        drop(busy);
        let after = status()?;
        let label = match load {
            0 => "nothing else running".to_string(),
            n => format!("{n} busy threads beside it"),
        };
        println!(
            "\npaced: {} sentences, one key every {} ms, {label}",
            pass.sentences,
            options.key_interval.as_millis()
        );
        println!(
            "  keys that changed the kana: {}; verified while still current: {} ({:.1}%)",
            pass.asked,
            pass.verified_all.len(),
            percent(pass.verified_all.len(), pass.asked)
        );
        print_counters(&before, &after);
        let (p50, p95, max) = pass.verified_all.summary();
        println!(
            "  key to verified result: p50 {}, p95 {}, max {}",
            format_ns(p50),
            format_ns(p95),
            format_ns(max)
        );
        let (p50, p95, max) = pass.finals.summary();
        println!(
            "  last key of a sentence to its verified result: {} of {} sentences; p50 {}, p95 \
             {}, max {}",
            pass.finals.len(),
            pass.sentences,
            format_ns(p50),
            format_ns(p95),
            format_ns(max)
        );
        println!(
            "  sentence right at the end: dictionary draft {:.1}%, as shown {:.1}%",
            percent(pass.correct_draft, pass.sentences),
            percent(pass.correct_shown, pass.sentences)
        );
        if load > 0 && spent_idle.rate() > 0.0 {
            println!(
                "  busy threads' work while typing on the verified connection: {:.1}% of their \
                 work while typing on the other",
                100.0 * spent_lane.rate() / spent_idle.rate()
            );
        }
        let per_key = |time: Option<Duration>, keys: usize| {
            time.map_or_else(
                || "not available".to_string(),
                |time| format!("{:.1} ms", time.as_secs_f64() * 1000.0 / keys.max(1) as f64),
            )
        };
        if before.worker_pid == after.worker_pid {
            println!(
                "  processor time per key typed, verified connection: inference process {}, \
                 engine host {} (other connection: engine host {})",
                per_key(spent_lane.infer, pass.keys),
                per_key(spent_lane.host, pass.keys),
                per_key(spent_idle.host, idle.keys),
            );
        }
        rows.push((label, idle, pass));
    }

    println!("\nthe keystroke path (one key through the host, best candidate back)");
    println!(
        "  {:<34} {:>7} {:>10} {:>10} {:>10} {:>10}",
        "", "keys", "p50", "p95", "p99", "max"
    );
    drop(plain);
    print_sync("unhurried, lane idle", &mut idle.sync);
    print_sync("unhurried, lane verifying", &mut pass.sync);
    for (label, idle, pass) in &mut rows {
        println!("  paced, {label}");
        print_sync("    lane idle", &mut idle.sync);
        print_sync("    lane verifying", &mut pass.sync);
    }
    println!("  (lane idle: the same keys on a connection that does not ask for updates)");

    let end = status()?;
    println!("\nover the whole run");
    println!(
        "  longest verification             {:.1} ms{}",
        f64::from(end.longest_micros) / 1000.0,
        match end.budget_millis {
            0 => String::new(),
            millis => format!(" (the limit is {millis} ms)"),
        }
    );
    println!(
        "  stopping for a newer reading     at most {:.1} ms",
        f64::from(end.cancel_micros) / 1000.0
    );
    println!(
        "  inference processes              {} started, {} failed",
        end.starts, end.faults
    );
    println!("memory at the end");
    print_memory("engine host", running.host_pid());
    print_memory("inference process", end.worker_pid);
    drop(running);
    if let Some(load) = options.start_beside {
        start_beside(
            launch,
            load,
            paced,
            &keys_of,
            options.key_interval,
            patience,
        )?;
    }
    Ok(())
}

/// Starts the host beside `load` busy threads (a machine that is busy when
/// the user signs in), stops them once the lane has started, and types the
/// `paced` sentences: what the lane made of its start, and how soon after
/// the machine calmed down verified results arrive.
fn start_beside(
    launch: &Launch,
    load: usize,
    paced: &[Item],
    keys_of: &dyn Fn(&Item) -> String,
    key_interval: Duration,
    patience: Duration,
) -> Result<(), String> {
    let busy = Load::start(load);
    let host = Running::start_lane(launch, true)?;
    drop(busy);
    let calm = Instant::now();
    let (took, status) = host.lane.clone().ok_or("the lane is needed")?;
    println!(
        "
started beside {load} busy threads, which stop once the lane has started"
    );
    println!(
        "  the lane after {}: {} (one pass took {:.1} ms)",
        format_ns(took.as_nanos() as u64),
        status.state.describe(),
        f64::from(status.warm_micros) / 1000.0
    );
    let client = host.listening_client(1)?;
    let mut typed = Typed {
        verified: vec![Samples::default(); BUCKETS.len()],
        ..Typed::default()
    };
    for item in paced {
        type_sentence(
            &client,
            &keys_of(item),
            Some(key_interval),
            patience,
            &mut typed,
        )?;
    }
    let typing = calm.elapsed();
    let state = call("neural status", client.neural_status())?.state;
    println!(
        "  then {} sentences, one key every {} ms, in {}: verified while still current: {} of \
         {} ({:.1}%)",
        typed.sentences,
        key_interval.as_millis(),
        format_ns(typing.as_nanos() as u64),
        typed.verified_all.len(),
        typed.asked,
        percent(typed.verified_all.len(), typed.asked)
    );
    match typed.first_verified {
        Some(at) => println!(
            "  first verified result {} after the busy threads stopped; the lane now {}",
            format_ns(at.saturating_duration_since(calm).as_nanos() as u64),
            state.describe()
        ),
        None => println!(
            "  first verified result: none in {}; the lane now {}",
            format_ns(typing.as_nanos() as u64),
            state.describe()
        ),
    }
    Ok(())
}

// ----- learning ------------------------------------------------------------------

/// One way to run the simulated users through the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Arm {
    name: &'static str,
    lane: bool,
    learn: bool,
    ignore_taught: bool,
}

const ARMS: [Arm; 5] = [
    Arm {
        name: "dictionary alone",
        lane: false,
        learn: false,
        ignore_taught: false,
    },
    Arm {
        name: "learning",
        lane: false,
        learn: true,
        ignore_taught: false,
    },
    Arm {
        name: "verification",
        lane: true,
        learn: false,
        ignore_taught: false,
    },
    Arm {
        name: "verification + learning",
        lane: true,
        learn: true,
        ignore_taught: false,
    },
    Arm {
        name: "the same without the guard",
        lane: true,
        learn: true,
        ignore_taught: true,
    },
];

struct ArmRun {
    run: learning::Run,
    /// The dictionary's first candidate for each item, before the lane
    /// verified it (the output itself where the lane is off).
    drafts: Vec<String>,
    /// For each item, whether the output is right up to spelling
    /// (docs/benchmarks.md, "Right up to spelling"); judged after the run.
    spelling: Vec<bool>,
    /// Items whose update changed the first candidate.
    changed: usize,
    /// Items for which no update arrived.
    unverified: usize,
}

/// Plays every user through their sentences on a host of the arm's own:
/// convert, wait for the verified conversion if the lane is on, score what
/// is then on screen, commit the user's own text.
fn simulate(
    launch: &Launch,
    items: &[Item],
    users: &[Vec<usize>],
    arm: Arm,
) -> Result<ArmRun, String> {
    let running = Running::start(&Launch {
        lane: arm.lane,
        user_data: true,
        ignore_taught: arm.ignore_taught,
        seen_at_once: true,
        // Every verification runs to its end: the question is what the
        // model does to what was learned, not how fast this machine is.
        budget_ms: Some(0),
        ..launch.clone()
    })?;
    let mut out = ArmRun {
        run: learning::Run {
            outcomes: vec![
                learning::Outcome {
                    correct: false,
                    output: String::new()
                };
                items.len()
            ],
            recognized: 0,
            taught: 0,
            lessons: 0,
            commit_seconds: 0.0,
        },
        drafts: vec![String::new(); items.len()],
        spelling: Vec::new(),
        changed: 0,
        unverified: 0,
    };
    let control = running.connect()?;
    call("learning switch", control.set_learning(arm.learn))?;
    for user in users {
        // Each user starts with nothing learned, on a connection of their
        // own.
        call("clear learning", control.clear_learning())?;
        let client = if arm.lane {
            running.listening_client(1)?
        } else {
            running.connect()?
        };
        for &index in user {
            let item = &items[index];
            call("left context", client.set_left_context(&item.context))?;
            let composition = match client.set_reading(&item.reading, Want::BEST) {
                Ok(composition) => composition,
                Err(ClientError::Host(ErrorCode::LimitExceeded)) => continue,
                Err(e) => return Err(format!("set reading: {e}")),
            };
            let draft = first(&composition.candidates);
            let output = if arm.lane {
                match await_update(&client, composition.revision, Instant::now() + PATIENCE) {
                    Some(update) => {
                        let verified = first(&update.candidates);
                        out.changed += usize::from(verified != draft);
                        verified
                    }
                    None => {
                        out.unverified += 1;
                        draft.clone()
                    }
                }
            } else {
                draft.clone()
            };
            let correct = item.expected.contains(&output);
            // As in the in-process benchmark: a right conversion is
            // accepted, a wrong one corrected to what the user meant, which
            // the user chooses (from the candidates, as a frontend says).
            let started = Instant::now();
            if correct {
                call("commit", client.commit(&output))?;
            } else {
                let committed = &item.expected[item.expected.len() - 1];
                call("commit", client.commit_chosen(committed, Chosen::List))?;
            }
            out.run.outcomes[index] = learning::Outcome { correct, output };
            out.drafts[index] = draft;
            out.run.commit_seconds += started.elapsed().as_secs_f64();
        }
        out.run.lessons += call("user data", control.user_data())?.lessons as usize;
    }
    if arm.lane {
        let status = call("neural status", control.neural_status())?;
        if status.faults > 0 || status.state != NeuralState::Ready {
            return Err(format!(
                "{}: the inference process failed {} times; the lane is {}",
                arm.name,
                status.faults,
                status.state.describe()
            ));
        }
    }
    Ok(out)
}

/// The learning benchmark through the host, with and without the lane.
pub struct HostedLearning {
    arms: Vec<(Arm, ArmRun)>,
    users: Vec<Vec<usize>>,
    /// Sentences each item's user had committed before it.
    prior: Vec<usize>,
    /// Items on which the host's dictionary-lane arms differ from the same
    /// arms run in this process.
    differs_plain: usize,
    differs_learning: usize,
}

/// Runs every arm, `jobs` hosts at a time.
pub fn learning(
    launch: &Launch,
    dict: &Arc<Dictionary>,
    items: &[Item],
    as_one_user: bool,
    jobs: usize,
) -> Result<HostedLearning, String> {
    let users = learning::users(items, as_one_user);
    let mut results: Vec<Option<Result<ArmRun, String>>> = ARMS.iter().map(|_| None).collect();
    // The arms without the lane take seconds; the others take as long as
    // the model does, and run `jobs` at a time.
    let mut waiting: Vec<(Arm, &mut Option<Result<ArmRun, String>>)> = Vec::new();
    for (arm, slot) in ARMS.into_iter().zip(results.iter_mut()) {
        if arm.lane {
            waiting.push((arm, slot));
        } else {
            *slot = Some(simulate(launch, items, &users, arm));
        }
    }
    for chunk in waiting.chunks_mut(jobs.max(1)) {
        std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|(arm, _)| {
                    let (arm, users) = (*arm, &users);
                    scope.spawn(move || simulate(launch, items, users, arm))
                })
                .collect();
            for ((_, slot), handle) in chunk.iter_mut().zip(handles) {
                **slot = Some(
                    handle
                        .join()
                        .unwrap_or_else(|_| Err("a benchmark thread failed".to_string())),
                );
            }
        });
    }
    let mut arms = Vec::new();
    for (arm, result) in ARMS.into_iter().zip(results) {
        arms.push((arm, result.expect("every arm was run")?));
    }
    // Right up to spelling, judged on the plain dictionary's lattice of
    // each reading, as `bench accuracy` judges it.
    let mut session = Session::new(Arc::clone(dict));
    for (_, result) in &mut arms {
        result.spelling = items
            .iter()
            .zip(&result.run.outcomes)
            .map(|(item, outcome)| {
                outcome.correct
                    || super::spelling::right_up_to_spelling(&mut session, item, &outcome.output)
            })
            .collect();
    }

    // The two arms without the lane are what `bench learning` measures in
    // this process: the host must give the same answers.
    let differs = |learn: bool, hosted: &learning::Run| {
        let arm = learning::Arm { learn, class: true };
        let local = learning::simulate(dict, items, &users, arm, LearningParams::default());
        local
            .outcomes
            .iter()
            .zip(&hosted.outcomes)
            .filter(|(a, b)| a.output != b.output)
            .count()
    };
    Ok(HostedLearning {
        differs_plain: differs(false, &arms[0].1.run),
        differs_learning: differs(true, &arms[1].1.run),
        prior: learning::prior_commits(items, &users),
        arms,
        users,
    })
}

impl HostedLearning {
    fn run(&self, name: &str) -> &learning::Run {
        &self
            .arms
            .iter()
            .find(|(arm, _)| arm.name == name)
            .expect("a name from ARMS")
            .1
            .run
    }

    /// Net items the product arm (verification + learning) gains over
    /// verification alone, in points of top-1 accuracy.
    pub fn learning_gain_points(&self) -> f64 {
        let n = self.run("verification").outcomes.len().max(1);
        let (fixed, broken) = learning::paired(
            self.run("verification"),
            self.run("verification + learning"),
            |_| true,
        );
        100.0 * (fixed as f64 - broken as f64) / n as f64
    }

    /// One tab-separated line per item: whether each arm got it right, in
    /// the order of [`ARMS`], and what the arms with the lane showed, with
    /// the dictionary's draft of the product arm before the lane verified it.
    pub fn render_dump(&self, items: &[Item]) -> String {
        let clean = |text: &str| text.replace(['\t', '\n'], " ");
        let arm = |name: &str| {
            &self
                .arms
                .iter()
                .find(|(arm, _)| arm.name == name)
                .expect("a name from ARMS")
                .1
        };
        let mut out = String::from(
            "#index\tbefore\tdictionary\tlearning\tverification\tproduct\tunguarded\t\
             verification_output\tproduct_draft\tproduct_output\tunguarded_output\texpected\n",
        );
        for (index, item) in items.iter().enumerate() {
            let _ = write!(out, "{}\t{}", clean(&item.index), self.prior[index]);
            for (_, result) in &self.arms {
                let _ = write!(out, "\t{}", u8::from(result.run.outcomes[index].correct));
            }
            let product = arm("verification + learning");
            let _ = writeln!(
                out,
                "\t{}\t{}\t{}\t{}\t{}",
                clean(&arm("verification").run.outcomes[index].output),
                clean(&product.drafts[index]),
                clean(&product.run.outcomes[index].output),
                clean(&arm("the same without the guard").run.outcomes[index].output),
                clean(&item.expected[item.expected.len() - 1]),
            );
        }
        out
    }

    pub fn render(&self, items: &[Item]) -> String {
        let mut out = String::new();
        let n = self.arms[0].1.run.outcomes.len();
        let _ = writeln!(
            out,
            "items {n}, simulated users {} (largest {} sentences)",
            self.users.len(),
            self.users.iter().map(Vec::len).max().unwrap_or(0)
        );
        let _ = writeln!(
            out,
            "\n{:<30}{:>20}  {:>9} {:>11}",
            "", "top-1", "changed", "unverified"
        );
        for (arm, result) in &self.arms {
            let correct = result.run.correct();
            let (changed, unverified) = if arm.lane {
                (result.changed.to_string(), result.unverified.to_string())
            } else {
                ("-".to_string(), "-".to_string())
            };
            let _ = writeln!(
                out,
                "{:<30}{:>20}  {changed:>9} {unverified:>11}",
                arm.name,
                format!("{:.1}% ({correct}/{n})", percent(correct, n)),
            );
        }
        let _ = writeln!(
            out,
            "(changed: sentences whose verified conversion was not the dictionary's first \
             candidate)"
        );

        let _ = writeln!(
            out,
            "\n{:<52} {}",
            "item by item",
            learning::comparison_header()
        );
        let mut compare = |label: &str, from: &str, to: &str| {
            let comparison =
                learning::Comparison::new(&self.users, self.run(from), self.run(to), |_| true);
            let _ = writeln!(out, "{label:<52} {}", comparison.columns());
        };
        compare(
            "learning, without verification",
            "dictionary alone",
            "learning",
        );
        compare(
            "verification, without learning",
            "dictionary alone",
            "verification",
        );
        compare(
            "learning added to verification",
            "verification",
            "verification + learning",
        );
        compare(
            "verification added to learning",
            "learning",
            "verification + learning",
        );
        compare(
            "the guard (with it, against without it)",
            "the same without the guard",
            "verification + learning",
        );

        let _ = writeln!(
            out,
            "\nright up to spelling (docs/benchmarks.md, \"Right up to spelling\"):"
        );
        for (arm, result) in &self.arms {
            let right = result.spelling.iter().filter(|&&right| right).count();
            let _ = writeln!(
                out,
                "{:<30}{:>20}",
                arm.name,
                format!("{:.1}% ({right}/{n})", percent(right, n)),
            );
        }
        let spelling = |name: &str| {
            &self
                .arms
                .iter()
                .find(|(arm, _)| arm.name == name)
                .expect("a name from ARMS")
                .1
                .spelling
        };
        let (fixed, broken) = spelling("verification")
            .iter()
            .zip(spelling("verification + learning"))
            .fold((0, 0), |(fixed, broken), (&before, &after)| {
                (
                    fixed + usize::from(!before && after),
                    broken + usize::from(before && !after),
                )
            });
        let _ = writeln!(
            out,
            "learning added to verification, right up to spelling: {fixed} fixed, {broken} \
             broken, {:+.2} points",
            100.0 * (fixed as f64 - broken as f64) / n.max(1) as f64
        );

        learning::render_buckets(
            &mut out,
            &self.users,
            &self.prior,
            ("verification", self.run("verification")),
            (
                "verification + learning",
                self.run("verification + learning"),
            ),
        );
        learning::render_split(
            &mut out,
            items,
            &[
                ("verification", self.run("verification")),
                (
                    "verification + learning",
                    self.run("verification + learning"),
                ),
            ],
            &[(
                "learning added to verification",
                self.run("verification"),
                self.run("verification + learning"),
            )],
        );

        let _ = writeln!(
            out,
            "\nthe host's answers against this process's, lane off: {} of {n} differ without \
             learning, {} with",
            self.differs_plain, self.differs_learning
        );
        let product = self.run("verification + learning");
        let _ = writeln!(
            out,
            "remembered at the end (verification + learning): {} (reading, spelling) pairs over \
             all users",
            product.lessons
        );
        let _ = writeln!(
            out,
            "mean time per commit through the host: {:.0} µs (this machine)",
            1e6 * product.commit_seconds / n.max(1) as f64
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_of_a_macos_bundle_starts_its_own_inference_program() {
        let bundled = Path::new("/x/tsubame.app/Contents/MacOS/tsubame-host");
        assert_eq!(in_application_bundle(bundled), cfg!(target_os = "macos"));
        if cfg!(target_os = "macos") {
            assert_eq!(find_infer(None, bundled), Ok(None));
        }
        for not_bundled in [
            "/x/target/release/tsubame-host",
            "/x/tsubame/Contents/MacOS/tsubame-host",
            "/x/tsubame.app/MacOS/tsubame-host",
            "tsubame-host",
        ] {
            assert!(
                !in_application_bundle(Path::new(not_bundled)),
                "{not_bundled}"
            );
        }
        // Named, a program is passed on whoever the host is, if it is there.
        let named = std::env::current_exe().unwrap();
        assert_eq!(find_infer(named.to_str(), bundled), Ok(Some(named.clone())));
        assert!(find_infer(Some("/no/such/tsubame-infer"), bundled).is_err());
    }

    #[test]
    fn processor_time_is_read_as_ps_prints_it() {
        let ms = |ms: u64| Some(Duration::from_millis(ms));
        assert_eq!(parse_ps_time("0:06.61"), ms(6_610));
        assert_eq!(parse_ps_time("12:00.05"), ms(720_050));
        assert_eq!(parse_ps_time("1:02:03.40"), ms(3_723_400));
        assert_eq!(parse_ps_time("3.5"), ms(3_500));
        for wrong in ["", "x", "1:2:3:4.0", "-1", "a:00.10"] {
            assert_eq!(parse_ps_time(wrong), None, "{wrong}");
        }
    }

    fn arm_run(outputs: &[(&str, bool)], drafts: &[&str]) -> ArmRun {
        ArmRun {
            run: learning::Run {
                outcomes: outputs
                    .iter()
                    .map(|&(output, correct)| learning::Outcome {
                        correct,
                        output: output.to_string(),
                    })
                    .collect(),
                recognized: 0,
                taught: 0,
                lessons: 0,
                commit_seconds: 0.0,
            },
            drafts: drafts.iter().map(|d| d.to_string()).collect(),
            spelling: vec![false; outputs.len()],
            changed: 0,
            unverified: 0,
        }
    }

    #[test]
    fn the_dump_has_a_line_per_sentence_with_every_arm() {
        let items: Vec<Item> = ["時", "僕"]
            .iter()
            .enumerate()
            .map(|(n, text)| Item {
                index: format!("A-{n}"),
                reading: String::new(),
                context: String::new(),
                expected: vec![format!("x\t{text}")],
                category: String::new(),
                cluster: "A".to_string(),
            })
            .collect();
        let outputs: [&[(&str, bool)]; 5] = [
            &[("とき", false), ("ぼく", false)],
            &[("時", true), ("ぼく", false)],
            &[("とき", false), ("僕", true)],
            &[("時", true), ("僕", true)],
            &[("とき", false), ("僕", true)],
        ];
        let arms = ARMS
            .iter()
            .zip(outputs)
            .map(|(arm, outputs)| (*arm, arm_run(outputs, &["d0", "d1"])))
            .collect();
        let report = HostedLearning {
            arms,
            users: vec![vec![0, 1]],
            prior: vec![0, 1],
            differs_plain: 0,
            differs_learning: 0,
        };
        let dump = report.render_dump(&items);
        let lines: Vec<&str> = dump.lines().collect();
        assert_eq!(lines.len(), 3, "{dump}");
        assert_eq!(lines[0].split('\t').count(), 12);
        // A tab in a text is written as a space.
        assert_eq!(lines[1], "A-0\t0\t0\t1\t0\t1\t0\tとき\td0\t時\tとき\tx 時");
        assert_eq!(lines[2], "A-1\t1\t0\t0\t1\t1\t1\t僕\td1\t僕\t僕\tx 僕");
    }
}
