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
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use tsubame_host::event::Event;
use tsubame_host::late::StubLateSource;
use tsubame_host::neural::NeuralOptions;
use tsubame_host::{Host, HostError, HostOptions};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::confine::protection;
use tsubame_ipc::logon::Logon;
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
    -d, --dict <FILE>           Compiled dictionary (not in a macOS release,
                                nor with --mach-service: those read tsubame.dic
                                in the Contents/Resources of their own
                                application bundle alone)
                                [default: $TSUBAME_DICT; in a macOS application
                                bundle tsubame.dic in its Contents/Resources;
                                else data/tsubame.dic]
        --max-connections <N>   Frontends served at once [default: 256]
        --stub-late-updates <MS>
                                Development aid: push the second-best candidate
                                MS milliseconds after each keystroke, standing
                                in for the neural lane
        --no-neural             Convert with the dictionary alone: start no
                                inference process
        --infer <FILE>          The inference program, which this host starts
                                (not in a macOS release, nor with
                                --mach-service) [default: tsubame-infer next
                                to this program; in a macOS application
                                bundle, its XPC service, which launchd starts]
        --model <FILE>          The model file; the host never downloads one
                                (not in a macOS release, nor with
                                --mach-service)
                                [default: models/<model>.gguf next to this
                                program, or in the Contents/Resources of its
                                macOS application bundle]
        --neural-threads <N>    Threads the model computes with at most; fewer
                                while they do not all get to run
                                [default: half the processors, at most 4]
        --neural-budget-ms <MS> Time one verification may take before what it
                                has found is pushed; 0: no limit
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
                                (not in a macOS release, nor with
                                --mach-service)
        --user-data-dir <DIR>   Where the user dictionary and the learning
                                data are kept (not in a macOS release, nor
                                with --mach-service)
                                [default: see docs/user-data.md]
        --no-user-data          Keep neither: convert with the system
                                dictionary alone, keep and read no user data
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

/// Whether this is a macOS release: built for a team
/// (`tsubame_ipc::transport::signing::TEAM_ID`).
fn macos_release() -> bool {
    cfg!(target_os = "macos") && !tsubame_ipc::transport::signing::is_development()
}

/// Whether this host keeps to its own bundle, whatever starts it: a macOS
/// release, and a host of any build that serves a Mach service, the way
/// the input method and the settings app reach it. Such a host takes its
/// inference program, model and dictionary from its bundle and keeps the
/// user's data where the system puts it; it takes nothing that would
/// choose them, from its options ([`refused`]) or its environment
/// ([`pin_environment`]); it starts no program itself, and serves only in
/// its own sandbox. A release also serves only from a bundle that only an
/// administrator can change (`tsubame_host::installed_bundle`).
fn anchored(args: &Args, release: bool) -> bool {
    release || args.mach_service.is_some()
}

/// The first option of `args` that this host does not take, if any: a host
/// that keeps to its bundle ([`anchored`]) takes none of those that would
/// choose the program it gives what is typed to, the file that program
/// reads, the dictionary or where the user's data is kept, or let the
/// program run without its sandbox. Other hosts (tests, benchmarks,
/// development on any system) take them all.
fn refused(args: &Args, release: bool) -> Option<&'static str> {
    if !anchored(args, release) {
        return None;
    }
    [
        (args.infer.is_some(), "--infer"),
        (args.model.is_some(), "--model"),
        (
            args.allow_unconfined_inference,
            "--allow-unconfined-inference",
        ),
        (args.dict.is_some(), "--dict"),
        (args.user_data_dir.is_some(), "--user-data-dir"),
    ]
    .into_iter()
    .find_map(|(given, option)| given.then_some(option))
}

/// Why this host does not take `option` (one that [`refused`] names).
fn refusal(option: &str) -> &'static str {
    match option {
        "--dict" | "--user-data-dir" => {
            "a macOS release's host, and any host that serves a Mach service, reads the \
             dictionary of its own bundle and keeps the user's data where the system puts it"
        }
        _ => {
            "a macOS release's host, and any host that serves a Mach service, takes its \
             inference program and its model from its own bundle, and runs the program in \
             its sandbox"
        }
    }
}

/// The variables of the environment that would move what a host reads or
/// keeps: its own dictionary, and the home folder the system's frameworks
/// take instead of the account's.
#[cfg(unix)]
const MOVING_VARIABLES: [&str; 2] = ["TSUBAME_DICT", "CFFIXED_USER_HOME"];

/// For a host that keeps to its bundle: an environment that chooses none of
/// its files. Its home is the account's, from the user database, as the
/// system's frameworks take it; the variables that would move what it
/// reads or keeps ([`MOVING_VARIABLES`]) are dropped. Called at the start
/// of `main`, before the process has a second thread.
fn pin_environment() -> Result<(), String> {
    #[cfg(unix)]
    tsubame_ipc::store::pin_home(&MOVING_VARIABLES).map_err(|e| e.to_string())?;
    Ok(())
}

/// The dictionary a host reads: `--dict`, else `$TSUBAME_DICT` (`from_env`),
/// else `tsubame.dic` in the `Contents/Resources` of the application bundle
/// the program is in (`resources`), else `data/tsubame.dic`.
///
/// A host that keeps to its bundle (`anchored`) reads its bundle's alone: it
/// takes no `--dict` ([`refused`]), and pays no heed to the environment or
/// to the folder it is started in. Outside a bundle it has no dictionary,
/// and says so.
fn dictionary(
    given: Option<&str>,
    from_env: Option<String>,
    resources: Option<PathBuf>,
    anchored: bool,
) -> Result<String, &'static str> {
    let bundled = resources.map(|dir| dir.join("tsubame.dic").to_string_lossy().into_owned());
    if anchored {
        return bundled.ok_or(
            "a macOS release's host, and any host that serves a Mach service, reads the \
             dictionary in its own application bundle (Contents/Resources/tsubame.dic), and \
             this program is not in one",
        );
    }
    Ok(given
        .map(str::to_string)
        .or(from_env)
        .or(bundled)
        .unwrap_or_else(|| "data/tsubame.dic".to_string()))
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
    if let Some(option) = refused(&args, macos_release()) {
        eprintln!("error: `{option}`: {}", refusal(option));
        return ExitCode::from(EXIT_USAGE);
    }
    if anchored(&args, macos_release())
        && let Err(message) = pin_environment()
    {
        eprintln!("error: {message}");
        return ExitCode::from(EXIT_FAILURE);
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
    let release = macos_release();
    let anchored = anchored(args, release);
    let program = std::env::current_exe().ok();
    // A release serves only from a bundle that only an administrator could
    // have put where it is: what that bundle says is the installer's.
    #[cfg(unix)]
    if release {
        let checked = program
            .as_deref()
            .ok_or_else(|| "this program cannot tell where it is".to_string())
            .and_then(tsubame_host::installed_bundle);
        if let Err(why) = checked {
            eprintln!(
                "error: a macOS release's host serves only from its installed bundle, which \
                 only an administrator can change: {why}"
            );
            return ExitCode::from(EXIT_FAILURE);
        }
    }
    let dictionary = match dictionary(
        args.dict.as_deref(),
        std::env::var("TSUBAME_DICT").ok(),
        program.as_deref().and_then(tsubame_host::bundle_resources),
        anchored,
    ) {
        Ok(dictionary) => dictionary,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    // Where the user's data is: asked of the system before the sandbox,
    // which then need not let the host reach whatever the system asks.
    let (data_dir, moved_from) = user_data_dir(args);
    // Whether this host starts the inference program itself decides what
    // it can give up (macOS: in a bundle launchd starts it). One that keeps
    // to its bundle never does (`neural_options`).
    let neural = neural_options(args, anchored);
    let children = !anchored && neural.as_ref().is_some_and(NeuralOptions::starts_a_child);
    // Before the user's data is opened or anyone is served: what the host
    // does not need, it gives up (Windows: every privilege but one, and
    // mitigation policies; macOS: IP networking; see
    // `tsubame_ipc::confine`). What took is told in the log and in STATUS;
    // a step that did not take does not stop the host, but for the one case
    // below.
    let protections = tsubame_ipc::confine::confine(children);
    // A host that keeps to its bundle serves only in its own sandbox: one
    // that did not take (another sandbox around it, say) stops it.
    let missing = tsubame_ipc::confine::protection::WANTED & !protections.held;
    if anchored && missing != 0 {
        eprintln!(
            "error: a macOS release's host, and any host that serves a Mach service, serves \
             only in its own sandbox, and this did not take: {}",
            tsubame_ipc::confine::protection::describe(missing)
        );
        return ExitCode::from(EXIT_FAILURE);
    }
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
    let mut options = HostOptions::new(endpoint, dictionary);
    options.protections = protections;
    if let Some(max) = args.max_connections {
        options.max_connections = max;
    }
    if let Some(millis) = args.stub_late_updates {
        options.late_source = Some(Arc::new(StubLateSource::new(Duration::from_millis(millis))));
    }
    options.neural = neural;
    options.user_data.dir = data_dir;
    options.user_data.moved_from = moved_from;
    // Windows: private mode lasts until the user signs out.
    options.logon = Logon::current();
    // Sandboxed applications exist on Windows; elsewhere the endpoint is
    // for tests. An elevated host does not open it (it says so in its log).
    options.sandboxed_endpoint = args.sandboxed_endpoint.unwrap_or(cfg!(windows));
    // macOS: the socket answers with the status alone; tsubame's own
    // programs get the rest through the Mach service.
    options.socket_status_only = tsubame_host::socket_status_only(
        cfg!(target_os = "macos"),
        !tsubame_ipc::transport::signing::is_development(),
        args.instance.is_some(),
        args.mach_service.is_some(),
    );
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
/// and the host converts with the dictionary alone. A host that keeps to
/// its bundle (`anchored`) has it only through its bundle's inference
/// service, which launchd starts: never a program it would start itself.
fn neural_options(args: &Args, anchored: bool) -> Option<NeuralOptions> {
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
        // A program named here is started by this host itself, not by
        // launchd from the bundle.
        options.program = absolute(infer);
        #[cfg(target_os = "macos")]
        {
            options.service = None;
        }
    }
    if let Some(model) = &args.model {
        options.model = absolute(model);
    }
    if anchored && options.starts_a_child() {
        eprintln!(
            "tsubame-host: neural lane off: this host starts no inference program itself, and \
             it is in no application bundle with an inference service"
        );
        return None;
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

/// Where this host keeps the user's data, if anywhere, and where an
/// earlier version kept it, to be moved from there first.
fn user_data_dir(args: &Args) -> (Option<PathBuf>, Option<PathBuf>) {
    if args.no_user_data {
        return (None, None);
    }
    if let Some(dir) = &args.user_data_dir {
        // The store wants an absolute path; a relative one is the caller's,
        // from where they stand.
        let dir = PathBuf::from(dir);
        return (Some(std::path::absolute(&dir).unwrap_or(dir)), None);
    }
    // An instance other than the default one is a test or development host:
    // it does not touch the user's real data unless told where.
    if args.instance.is_some() {
        return (None, None);
    }
    // An elevated host (Windows) serves the applications that run as
    // administrator. What is typed into those is not mixed into the user's
    // everyday data, and that data is not handed to them.
    #[cfg(windows)]
    {
        use tsubame_ipc::transport::{IntegrityClass, integrity_class};
        if !matches!(integrity_class(), Ok(IntegrityClass::Normal)) {
            return (None, None);
        }
    }
    default_data_dir()
}

/// The user's data folder of a host of this build, and the folder of
/// earlier versions if that is another one (docs/user-data.md).
///
/// A macOS release keeps the data in its app group's container, which the
/// system names (`tsubame_ipc::store::group_container`) and which a program
/// its team did not sign opens only if the user lets it or gave it Full
/// Disk Access; earlier versions kept it in
/// `~/Library/Application Support/tsubame`, and the host moves it from
/// there. A development build has no team, so no group: it keeps the data
/// in the usual folder ([`PrivateDir::default_path`]), as on every other
/// system.
fn default_data_dir() -> (Option<PathBuf>, Option<PathBuf>) {
    let usual = PrivateDir::default_path();
    #[cfg(target_os = "macos")]
    if let Some(group) = tsubame_ipc::transport::signing::group_id() {
        match tsubame_ipc::store::group_container(&group) {
            Some(container) => return (Some(container), usual),
            // Foundation always names a folder on the macOS versions there
            // are. Should it not, the data stays in the earlier folder.
            None => {
                let _ = writeln!(
                    std::io::stderr(),
                    "tsubame-host: the system names no container for the app group {group}: \
                     the user's data stays in the folder earlier versions used"
                );
            }
        }
    }
    (usual, None)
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
/// takes nothing away (Linux, and a macOS host that starts the inference
/// program itself).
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
    // Windows: a token's privileges, which nothing else has.
    if protections.wanted & protection::PRIVILEGES != 0 {
        println!("    privileges left   {}", protections.privileges);
    }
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

/// The data folder a host of this build started by the system keeps the
/// user's data in, for people (`status`): `~` for the home folder. And
/// while the folder earlier versions used still holds files of the
/// host's, how many: files a move left there (`docs/user-data.md`,
/// "Moving from the earlier folder"), or a development build's. Only
/// their names are looked at, in that folder alone.
fn data_folder_lines() -> Vec<String> {
    let (dir, earlier) = default_data_dir();
    let Some(dir) = dir else {
        return Vec::new();
    };
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    let shown = |dir: PathBuf| match &home {
        Some(home) => match dir.strip_prefix(home) {
            Ok(rest) => PathBuf::from("~").join(rest),
            Err(_) => dir,
        },
        None => dir,
    };
    let mut lines = vec![format!("  data folder         {}", shown(dir).display())];
    if let Some(earlier) = earlier {
        let left = tsubame_host::userdata::files()
            .iter()
            .filter(|name| std::fs::symlink_metadata(earlier.join(name)).is_ok())
            .count();
        if left > 0 {
            lines.push(format!(
                "    earlier folder    {} still holds {left} of the host's files \
                 (docs/user-data.md, \"Moving from the earlier folder\")",
                shown(earlier).display()
            ));
        }
    }
    lines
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
            // Where a host of this build keeps the user's data: the one
            // asked, unless it was started with a folder of its own.
            if endpoint.instance().is_none() {
                for line in data_folder_lines() {
                    println!("{line}");
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Args {
        parse(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
    }

    /// A macOS release's host, and a host of any build that serves a Mach
    /// service, refuses the options that choose its inference program or
    /// model, or let that program run unconfined; other hosts take them,
    /// and every host takes the rest.
    #[test]
    fn a_release_takes_no_inference_program_or_model_from_its_caller() {
        for (given, option) in [
            (&["serve", "--infer", "/tmp/x"][..], "--infer"),
            (&["serve", "--infer=/tmp/x"], "--infer"),
            (&["--model", "/tmp/m.gguf"], "--model"),
            (
                &["serve", "--allow-unconfined-inference"],
                "--allow-unconfined-inference",
            ),
        ] {
            assert_eq!(refused(&args(given), true), Some(option), "{given:?}");
            assert_eq!(refused(&args(given), false), None, "{given:?}");
        }
        for (given, option) in [
            (
                &["--mach-service", "x", "--model=/tmp/m", "--infer", "/tmp/x"][..],
                "--infer",
            ),
            (
                &["serve", "--model", "/tmp/m", "--mach-service=x"],
                "--model",
            ),
            (
                &["--allow-unconfined-inference", "--mach-service", "x"],
                "--allow-unconfined-inference",
            ),
        ] {
            assert_eq!(refused(&args(given), true), Some(option), "{given:?}");
            assert_eq!(refused(&args(given), false), Some(option), "{given:?}");
        }
        for given in [
            &[
                "serve",
                "--quiet",
                "--mach-service",
                "io.github.tattsun.tsubame.host",
            ][..],
            &["serve", "--no-neural", "--neural-threads", "2"],
            &["serve", "--no-user-data", "--instance", "try"],
            &["status"],
        ] {
            assert_eq!(refused(&args(given), true), None, "{given:?}");
        }
    }

    /// A macOS release's host, and a host of any build that serves a Mach
    /// service, takes neither another dictionary nor another folder for
    /// the user's data; other hosts take both.
    #[test]
    fn a_host_that_keeps_to_its_bundle_takes_no_dictionary_or_data_folder() {
        for (given, option) in [
            (&["serve", "--dict", "/tmp/d.dic"][..], "--dict"),
            (&["serve", "-d", "/tmp/d.dic"], "--dict"),
            (
                &["serve", "--user-data-dir", "/tmp/data"],
                "--user-data-dir",
            ),
        ] {
            assert_eq!(refused(&args(given), true), Some(option), "{given:?}");
            assert_eq!(refused(&args(given), false), None, "{given:?}");
            assert!(refusal(option).contains("dictionary"), "{option}");
        }
        for (given, option) in [
            (&["--dict=/tmp/d.dic", "--mach-service", "x"][..], "--dict"),
            (
                &["--mach-service=x", "--user-data-dir=/tmp/data"],
                "--user-data-dir",
            ),
        ] {
            assert_eq!(refused(&args(given), true), Some(option), "{given:?}");
            assert_eq!(refused(&args(given), false), Some(option), "{given:?}");
        }
        assert!(refusal("--infer").contains("inference program"));
        assert!(anchored(&args(&["serve"]), true));
        assert!(anchored(&args(&["serve", "--mach-service", "x"]), false));
        assert!(!anchored(&args(&["serve", "--instance", "x"]), false));
    }

    /// Which dictionary a host reads: one that keeps to its bundle that
    /// bundle's alone, never one named by its caller, its environment or
    /// the folder it is started in; any other host the first of those it is
    /// given.
    #[test]
    fn a_host_that_keeps_to_its_bundle_reads_its_dictionary_alone() {
        let resources = || Some(PathBuf::from("/Applications/t.app/Contents/Resources"));
        // Joined as the host joins it (a backslash on Windows).
        let bundled = resources().unwrap().join("tsubame.dic");
        let bundled = bundled.to_str().unwrap();
        let env = || Some("/tmp/env.dic".to_string());
        assert_eq!(
            dictionary(None, env(), resources(), true).as_deref(),
            Ok(bundled)
        );
        assert_eq!(
            dictionary(None, None, resources(), true).as_deref(),
            Ok(bundled)
        );
        assert_eq!(
            dictionary(Some("/tmp/given.dic"), env(), resources(), true).as_deref(),
            Ok(bundled)
        );
        assert!(dictionary(None, env(), None, true).is_err());
        assert!(dictionary(None, None, None, true).is_err());

        assert_eq!(
            dictionary(Some("/tmp/given.dic"), env(), resources(), false).as_deref(),
            Ok("/tmp/given.dic")
        );
        assert_eq!(
            dictionary(None, env(), resources(), false).as_deref(),
            Ok("/tmp/env.dic")
        );
        assert_eq!(
            dictionary(None, None, resources(), false).as_deref(),
            Ok(bundled)
        );
        assert_eq!(
            dictionary(None, None, None, false).as_deref(),
            Ok("data/tsubame.dic")
        );
    }
}
