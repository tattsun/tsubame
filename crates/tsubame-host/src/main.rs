//! `tsubame-host`: the engine host process.
//!
//! Started once per user and login session, by a login item or by the first
//! frontend that finds none running. It serves until it is killed. What it
//! keeps for the user (their dictionary, what it learned) is written to
//! disk within a couple of seconds of changing, so being killed loses at
//! most that.

#![forbid(unsafe_code)]
// On Windows the host is a program without a console window: it is started
// in the background when the user signs in and by the text service, and a
// console program would flash a window each time. The price is that its
// output only shows when it is redirected (`tsubame-host status | more`);
// the exit status works as everywhere.
#![cfg_attr(windows, windows_subsystem = "windows")]

// Everything in the Windows package must run on a freshly installed Windows,
// which has no Visual C++ runtime DLLs: see `.cargo/config.toml`. (rustdoc
// is not given the compiler's flags, so it is left out.)
#[cfg(all(
    windows,
    target_env = "msvc",
    not(target_feature = "crt-static"),
    not(doc),
    not(doctest)
))]
compile_error!(
    "tsubame's Windows binaries are linked with the static C runtime. It is switched on in \
     .cargo/config.toml; RUSTFLAGS in the environment replaces that setting, so add \
     `-C target-feature=+crt-static` to it."
);

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use tsubame_host::event::Event;
use tsubame_host::late::StubLateSource;
use tsubame_host::neural::NeuralOptions;
use tsubame_host::{Host, HostError, HostOptions};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::confine::protection;
use tsubame_ipc::proto::{EngineState, NeuralState, NeuralStatus, Protections};
use tsubame_ipc::store::PrivateDir;
use tsubame_ipc::transport::{Endpoint, TransportError};
use tsubame_ipc::worker::restriction;

const USAGE: &str = "\
tsubame-host: the tsubame engine host

USAGE:
    tsubame-host [serve] [OPTIONS]
    tsubame-host status [ENDPOINT OPTIONS]
    tsubame-host signing

serve: listen for frontends of the current user and convert for them
    -d, --dict <FILE>           Compiled dictionary [default: $TSUBAME_DICT;
                                in a macOS application bundle tsubame.dic in
                                its Contents/Resources; else data/tsubame.dic]
        --max-connections <N>   Frontends served at once [default: 256]
        --stub-late-updates <MS>
                                Development aid: push the second-best candidate
                                MS milliseconds after each keystroke, standing
                                in for the neural lane
        --no-neural             Convert with the dictionary alone: start no
                                inference process
        --infer <FILE>          The inference program
                                [default: tsubame-infer next to this program]
        --model <FILE>          The model file; the host never downloads one
                                [default: models/<model>.gguf next to this
                                program, or in the Contents/Resources of its
                                macOS application bundle]
        --neural-threads <N>    Threads the model computes with at most; fewer
                                while they do not all get to run
                                [default: half the processors, at most 4]
        --neural-budget-ms <MS> Time one verification may take; 0: no limit
                                [default: 500]
        --neural-shown-after-ms <MS>
                                A verified conversion counts as seen by the
                                user once the frontend has had it this long
                                [default: 250]
        --neural-ignore-taught  Experiments only: let the model overrule what
                                the user taught
        --allow-unconfined-inference
                                Development only: run the inference process
                                even where this system cannot take files,
                                sockets and other processes away from it
                                (Linux without seccomp); it then reads what
                                is typed with all of the user's rights
        --user-data-dir <DIR>   Where the user dictionary and the learning
                                data are kept [default: see docs/user-data.md]
        --no-user-data          Keep neither: convert with the system
                                dictionary alone, read and write no other file
        --sandboxed-endpoint    Also serve sandboxed applications, through a
                                second endpoint where a client may only type
                                [default: on Windows]
        --no-sandboxed-endpoint Serve no sandboxed applications
        --hold-warm-up          Tests: listen at once, but load the dictionary
                                only once a line or the end of standard input
                                has been read; until then the host is loading
        --now <WHEN>            Tests and measurements: the date and time for
                                きょう, いま and the like, YYYY-MM-DD or
                                YYYY-MM-DDTHH:MM[:SS] [default: the system's
                                local time, read at each conversion]
    -q, --quiet                 Do not log to standard error

status: ask the running host for its state
    Exit status 0 if a host is running and ready, 1 otherwise.

signing: say what this build requires of the code signatures at the other
    end of the Mach service (macOS): the Team ID it was built with, or that
    it is a development build, which is not for release

ENDPOINT OPTIONS (serve and status):
        --instance <NAME>       Use a separate endpoint (tests, development)
        --runtime-dir <DIR>     Unix: directory for the socket directory
        --mach-service <NAME>   macOS: serve: also serve this Mach service of
                                the launchd job that starts the host, through
                                which tsubame's sandboxed programs connect;
                                status: ask through it instead of the socket

EXIT STATUS of serve:
    1  the host could not start
    2  wrong usage
    3  another host is already running for this user and session
    4  the endpoint exists but is not this user's (see the message)
";

const EXIT_FAILURE: u8 = 1;
const EXIT_USAGE: u8 = 2;
const EXIT_ALREADY_RUNNING: u8 = 3;
const EXIT_UNTRUSTED: u8 = 4;

#[derive(Debug, Default)]
struct Args {
    command: Option<String>,
    dict: Option<String>,
    instance: Option<String>,
    runtime_dir: Option<String>,
    mach_service: Option<String>,
    max_connections: Option<usize>,
    stub_late_updates: Option<u64>,
    no_neural: bool,
    infer: Option<String>,
    model: Option<String>,
    neural_threads: Option<usize>,
    neural_budget_ms: Option<u64>,
    neural_shown_after_ms: Option<u64>,
    neural_ignore_taught: bool,
    allow_unconfined_inference: bool,
    user_data_dir: Option<String>,
    no_user_data: bool,
    sandboxed_endpoint: Option<bool>,
    hold_warm_up: bool,
    now: Option<String>,
    quiet: bool,
    help: bool,
    version: bool,
}

fn parse(raw: &[String]) -> Result<Args, String> {
    let mut args = Args::default();
    let mut iter = raw.iter();
    while let Some(arg) = iter.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            match &inline {
                Some(value) => Ok(value.clone()),
                None => iter
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("option `{name}` needs a value")),
            }
        };
        let number = |name: &str, text: String| -> Result<u64, String> {
            text.parse()
                .map_err(|_| format!("`{name}` expects a number, got `{text}`"))
        };
        match name {
            "-d" | "--dict" => args.dict = Some(value(name)?),
            "--instance" => args.instance = Some(value(name)?),
            "--runtime-dir" => args.runtime_dir = Some(value(name)?),
            "--mach-service" => args.mach_service = Some(value(name)?),
            "--max-connections" => {
                args.max_connections = Some(number(name, value(name)?)? as usize);
            }
            "--stub-late-updates" => {
                args.stub_late_updates = Some(number(name, value(name)?)?);
            }
            "--no-neural" => args.no_neural = true,
            "--infer" => args.infer = Some(value(name)?),
            "--model" => args.model = Some(value(name)?),
            "--neural-threads" => {
                args.neural_threads = Some(number(name, value(name)?)? as usize);
            }
            "--neural-budget-ms" => {
                args.neural_budget_ms = Some(number(name, value(name)?)?);
            }
            "--neural-shown-after-ms" => {
                args.neural_shown_after_ms = Some(number(name, value(name)?)?);
            }
            "--neural-ignore-taught" => args.neural_ignore_taught = true,
            "--allow-unconfined-inference" => args.allow_unconfined_inference = true,
            "--user-data-dir" => args.user_data_dir = Some(value(name)?),
            "--no-user-data" => args.no_user_data = true,
            "--sandboxed-endpoint" => args.sandboxed_endpoint = Some(true),
            "--no-sandboxed-endpoint" => args.sandboxed_endpoint = Some(false),
            "--hold-warm-up" => args.hold_warm_up = true,
            "--now" => args.now = Some(value(name)?),
            "-q" | "--quiet" => args.quiet = true,
            "-h" | "--help" | "help" => args.help = true,
            "-V" | "--version" => args.version = true,
            command if !command.starts_with('-') && args.command.is_none() => {
                args.command = Some(command.to_string());
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    Ok(args)
}

fn endpoint(args: &Args) -> Result<Endpoint, String> {
    let mut endpoint = Endpoint::new();
    if let Some(instance) = &args.instance {
        endpoint = endpoint
            .with_instance(instance)
            .map_err(|e| e.to_string())?;
    }
    if let Some(dir) = &args.runtime_dir {
        endpoint = endpoint.with_base_dir(dir);
    }
    if let Some(name) = &args.mach_service {
        #[cfg(target_os = "macos")]
        {
            endpoint = endpoint.with_service(name).map_err(|e| e.to_string())?;
        }
        #[cfg(not(target_os = "macos"))]
        return Err(format!(
            "`--mach-service {name}`: Mach services exist on macOS only"
        ));
    }
    Ok(endpoint)
}

fn main() -> ExitCode {
    // A panic message can quote the data that caused it. Report where, never
    // what.
    std::panic::set_hook(Box::new(|info| {
        // Written without `eprintln!`, which panics if standard error is
        // gone (a closed pipe): a panic in here would abort the process.
        let mut stderr = std::io::stderr();
        let _ = match info.location() {
            Some(location) => writeln!(
                stderr,
                "tsubame-host: internal error at {}:{}",
                location.file(),
                location.line()
            ),
            None => writeln!(stderr, "tsubame-host: internal error"),
        };
    }));

    let raw: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse(&raw) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("error: {message}; run `tsubame-host --help` for usage");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    if args.help {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.version {
        println!("tsubame-host {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let endpoint = match endpoint(&args) {
        Ok(endpoint) => endpoint,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    match args.command.as_deref() {
        None | Some("serve") => serve(&args, endpoint),
        Some("status") => status(&endpoint),
        Some("signing") => signing(),
        Some(other) => {
            eprintln!("error: unknown command `{other}`; run `tsubame-host --help` for usage");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

/// What this build requires of the programs at the other end of the Mach
/// service. `packaging/macos/check-release.sh` reads the first line.
///
/// Written in one go. A reader that leaves after the line it wanted
/// (`| head -n 1`) is no error: with `println!` the next line would panic on
/// the closed pipe, and the exit status 101 fails a script under `pipefail`.
fn signing() -> ExitCode {
    use tsubame_ipc::transport::signing;
    let team = signing::TEAM_ID.unwrap_or("none (a development build, not for release)");
    let text = format!(
        "team      {team}\n\
         clients   {}\n\
         host      {} (the input method adds the hash of the host's code, from its Info.plist)\n\
         This is {}.\n",
        signing::client_requirement(),
        signing::host_requirement(None),
        signing::describe(),
    );
    let mut stdout = std::io::stdout().lock();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "tsubame-host: {e}");
            ExitCode::FAILURE
        }
    }
}

fn serve(args: &Args, endpoint: Endpoint) -> ExitCode {
    // Before anything is opened or served: what the host does not need, it
    // gives up (Windows: every privilege but one, and mitigation policies;
    // see `tsubame_ipc::confine`). What took is told in the log and in
    // STATUS; a step that did not take does not stop the host.
    let protections = tsubame_ipc::confine::confine();
    // The converter is told the time by the program that runs it; this is
    // the one that serves a person (`きょう` to today's date). A run that
    // must give the same answers on any day names its own moment.
    match args.now.as_deref().map(tsubame_core::DateTime::parse) {
        None => {
            tsubame_core::rewrite::set_default_clock(Arc::new(tsubame_host::clock::LocalClock));
        }
        Some(Some(moment)) => {
            tsubame_core::rewrite::set_default_clock(Arc::new(tsubame_core::FixedClock(moment)));
        }
        Some(None) => {
            eprintln!("tsubame-host: `--now` takes YYYY-MM-DD or YYYY-MM-DDTHH:MM[:SS]");
            return ExitCode::from(EXIT_USAGE);
        }
    }
    let dictionary = args
        .dict
        .clone()
        .or_else(|| std::env::var("TSUBAME_DICT").ok())
        .or_else(|| {
            let program = std::env::current_exe().ok()?;
            let resources = tsubame_host::bundle_resources(&program)?;
            Some(resources.join("tsubame.dic").to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "data/tsubame.dic".to_string());
    let mut options = HostOptions::new(endpoint, dictionary);
    options.protections = protections;
    if let Some(max) = args.max_connections {
        options.max_connections = max;
    }
    if let Some(millis) = args.stub_late_updates {
        options.late_source = Some(Arc::new(StubLateSource::new(Duration::from_millis(millis))));
    }
    options.neural = neural_options(args);
    options.user_data.dir = user_data_dir(args);
    // Sandboxed applications exist on Windows; elsewhere the endpoint is
    // for tests. An elevated host does not open it (it says so in its log).
    options.sandboxed_endpoint = args.sandboxed_endpoint.unwrap_or(cfg!(windows));
    if args.hold_warm_up {
        // Whoever started the host decides when it may load: a line, or
        // closing the pipe. An error reading counts as the end.
        options.warm_up_gate = Some(Arc::new(|| {
            let _ = std::io::stdin().read_line(&mut String::new());
        }));
    }
    if !args.quiet {
        // A log nobody reads any more (a closed pipe) must not stop the
        // host: the write may fail, and `eprintln!` would panic.
        options.events = Some(Arc::new(|event: &Event| {
            let _ = writeln!(std::io::stderr(), "tsubame-host: {event}");
        }));
    }
    match Host::start(options) {
        Ok(host) => {
            host.run();
            ExitCode::SUCCESS
        }
        Err(HostError::Endpoint(TransportError::AlreadyRunning)) => {
            eprintln!("tsubame-host: already running for this user and session");
            ExitCode::from(EXIT_ALREADY_RUNNING)
        }
        Err(HostError::Endpoint(
            e @ (TransportError::Untrusted(_) | TransportError::Forbidden(_)),
        )) => {
            eprintln!("tsubame-host: refusing to start: {e}");
            ExitCode::from(EXIT_UNTRUSTED)
        }
        Err(e) => {
            eprintln!("tsubame-host: {e}");
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

/// The neural lane this host is to have, if any. A lane whose model or
/// inference program is missing is still a lane: it says so in its status
/// and the host converts with the dictionary alone.
fn neural_options(args: &Args) -> Option<NeuralOptions> {
    // The stub stands in for the lane; two sources of updates would only
    // confuse whoever is developing a frontend against it.
    if args.no_neural || args.stub_late_updates.is_some() {
        return None;
    }
    let absolute = |path: &String| {
        let path = std::path::PathBuf::from(path);
        std::path::absolute(&path).unwrap_or(path)
    };
    let mut options = match (&args.infer, &args.model) {
        (Some(infer), Some(model)) => NeuralOptions::new(absolute(infer), absolute(model)),
        _ => NeuralOptions::installed()?,
    };
    if let Some(infer) = &args.infer {
        options.program = absolute(infer);
    }
    if let Some(model) = &args.model {
        options.model = absolute(model);
    }
    if let Some(threads) = args.neural_threads {
        options.threads = threads.clamp(1, 64);
    }
    if let Some(budget) = args.neural_budget_ms {
        options.budget = (budget > 0).then(|| Duration::from_millis(budget));
    }
    if let Some(millis) = args.neural_shown_after_ms {
        options.shown_after = Duration::from_millis(millis);
    }
    if args.neural_ignore_taught {
        options.verify.taught_margin = options.verify.min_margin;
        options.verify.refuse_corrected = false;
    }
    if args.allow_unconfined_inference {
        // Said even with --quiet: it is not something to have on unawares.
        eprintln!(
            "tsubame-host: --allow-unconfined-inference: the inference process may run \
             without its sandbox on this system; for development only"
        );
        options.allow_unconfined = true;
    }
    Some(options)
}

/// Where this host keeps the user's data, if anywhere.
fn user_data_dir(args: &Args) -> Option<std::path::PathBuf> {
    if args.no_user_data {
        return None;
    }
    if let Some(dir) = &args.user_data_dir {
        // The store wants an absolute path; a relative one is the caller's,
        // from where they stand.
        let dir = std::path::PathBuf::from(dir);
        return Some(std::path::absolute(&dir).unwrap_or(dir));
    }
    // An instance other than the default one is a test or development host:
    // it does not touch the user's real data unless told where.
    if args.instance.is_some() {
        return None;
    }
    // An elevated host (Windows) serves the applications that run as
    // administrator. What is typed into those is not mixed into the user's
    // everyday data, and that data is not handed to them.
    #[cfg(windows)]
    {
        use tsubame_ipc::transport::{IntegrityClass, integrity_class};
        if !matches!(integrity_class(), Ok(IntegrityClass::Normal)) {
            return None;
        }
    }
    PrivateDir::default_path()
}

/// Names of the bits of [`restriction`], for people.
fn restrictions(bits: u16) -> String {
    let names = [
        (restriction::FILES, "no files"),
        (restriction::SOCKETS, "no sockets"),
        (restriction::PROCESSES, "no child processes"),
        (restriction::PRIORITY, "low priority"),
        (restriction::NO_DUMP, "no core dump"),
    ];
    let held: Vec<&str> = names
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, name)| *name)
        .collect();
    if held.is_empty() {
        "none".to_string()
    } else {
        held.join(", ")
    }
}

/// What the host took away from itself (protocol 13). Nothing where it
/// takes nothing away (macOS and Linux, for now).
fn print_protections(protections: &Protections) {
    if protections.wanted == 0 && protections.held == 0 {
        return;
    }
    println!(
        "  protections         {}",
        protection::describe(protections.held)
    );
    let missing = protections.wanted & !protections.held;
    if missing != 0 {
        println!("    did not take      {}", protection::describe(missing));
    }
    println!("    privileges left   {}", protections.privileges);
}

fn print_neural(neural: &NeuralStatus) {
    println!("  neural lane         {}", neural.state.describe());
    if neural.state == NeuralState::Off {
        return;
    }
    let budget = match neural.budget_millis {
        0 => "no time limit".to_string(),
        millis => format!("{millis} ms per verification"),
    };
    println!("    settings          {} threads, {budget}", neural.threads);
    if !neural.model.is_empty() {
        println!("    model             {}", neural.model);
        println!("    runtime           {}", neural.runtime);
        println!(
            "    last start        {} ms (hashing the model {} ms, loading it {} ms); \
             one pass {} ms",
            neural.start_millis,
            neural.hash_millis,
            neural.load_millis,
            neural.warm_micros / 1000
        );
    }
    if neural.worker_pid != 0 {
        println!(
            "    inference process {}; taken away: {}",
            neural.worker_pid,
            restrictions(neural.restrictions)
        );
    }
    println!(
        "    verified          {} ({} changed the first candidate), {} abandoned, \
         {} out of time",
        neural.verified, neural.changed, neural.abandoned, neural.timeouts
    );
    println!(
        "    times             latest {} ms, longest {} ms; stopping for a new reading \
         took at most {} ms",
        neural.last_micros / 1000,
        neural.longest_micros / 1000,
        neural.cancel_micros / 1000
    );
    println!(
        "    processes         {} started, {} failed",
        neural.starts, neural.faults
    );
}

fn status(endpoint: &Endpoint) -> ExitCode {
    let status = Client::connect(endpoint, ClientOptions::default()).and_then(|c| {
        let status = c.status()?;
        // Counts only; a host that is still warming up has none to give.
        // An older host does not know the last question.
        Ok((status, c.user_data().ok(), c.neural_status().ok()))
    });
    match status {
        Ok((status, user_data, neural)) => {
            let state = match status.state {
                EngineState::Warming => "warming up",
                EngineState::Ready => "ready",
                EngineState::Failed => "no usable dictionary",
            };
            println!("tsubame-host {}: {state}", status.host_version);
            println!("  protocol version    {}", status.protocol_version);
            println!("  dictionary entries  {}", status.dictionary_entries);
            println!("  connections         {}", status.connections);
            println!(
                "  late updates        {}",
                if status.late_updates_available {
                    "available"
                } else {
                    "none"
                }
            );
            if let Some(protections) = status.protections {
                print_protections(&protections);
            }
            match user_data {
                Some(user) if user.available => println!(
                    "  user data           {} dictionary entries, {} learned, learning {}",
                    user.entries,
                    user.lessons,
                    if user.learning { "on" } else { "off" }
                ),
                Some(_) => println!("  user data           none"),
                None => {}
            }
            if let Some(neural) = neural {
                print_neural(&neural);
            }
            if status.state == EngineState::Ready {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(EXIT_FAILURE)
            }
        }
        Err(ClientError::Connect(TransportError::NotRunning)) => {
            println!("tsubame-host is not running");
            ExitCode::from(EXIT_FAILURE)
        }
        Err(e) => {
            eprintln!("tsubame-host: {e}");
            ExitCode::from(EXIT_FAILURE)
        }
    }
}
