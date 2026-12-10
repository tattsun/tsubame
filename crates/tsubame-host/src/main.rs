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
use tsubame_host::{Host, HostError, HostOptions};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::EngineState;
use tsubame_ipc::store::PrivateDir;
use tsubame_ipc::transport::{Endpoint, TransportError};

const USAGE: &str = "\
tsubame-host: the tsubame engine host

USAGE:
    tsubame-host [serve] [OPTIONS]
    tsubame-host status [ENDPOINT OPTIONS]

serve: listen for frontends of the current user and convert for them
    -d, --dict <FILE>           Compiled dictionary
                                [default: $TSUBAME_DICT or data/tsubame.dic]
        --max-connections <N>   Frontends served at once [default: 256]
        --stub-late-updates <MS>
                                Development aid: push the second-best candidate
                                MS milliseconds after each keystroke, standing
                                in for the neural lane
        --user-data-dir <DIR>   Where the user dictionary and the learning
                                data are kept [default: see docs/user-data.md]
        --no-user-data          Keep neither: convert with the system
                                dictionary alone, read and write no other file
    -q, --quiet                 Do not log to standard error

status: ask the running host for its state
    Exit status 0 if a host is running and ready, 1 otherwise.

ENDPOINT OPTIONS (serve and status):
        --instance <NAME>       Use a separate endpoint (tests, development)
        --runtime-dir <DIR>     Unix: directory for the socket directory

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
    max_connections: Option<usize>,
    stub_late_updates: Option<u64>,
    user_data_dir: Option<String>,
    no_user_data: bool,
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
            "--max-connections" => {
                args.max_connections = Some(number(name, value(name)?)? as usize);
            }
            "--stub-late-updates" => {
                args.stub_late_updates = Some(number(name, value(name)?)?);
            }
            "--user-data-dir" => args.user_data_dir = Some(value(name)?),
            "--no-user-data" => args.no_user_data = true,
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
        Some(other) => {
            eprintln!("error: unknown command `{other}`; run `tsubame-host --help` for usage");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

fn serve(args: &Args, endpoint: Endpoint) -> ExitCode {
    let dictionary = args
        .dict
        .clone()
        .or_else(|| std::env::var("TSUBAME_DICT").ok())
        .unwrap_or_else(|| "data/tsubame.dic".to_string());
    let mut options = HostOptions::new(endpoint, dictionary);
    if let Some(max) = args.max_connections {
        options.max_connections = max;
    }
    if let Some(millis) = args.stub_late_updates {
        options.late_source = Some(Arc::new(StubLateSource::new(Duration::from_millis(millis))));
    }
    options.user_data.dir = user_data_dir(args);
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

fn status(endpoint: &Endpoint) -> ExitCode {
    let status = Client::connect(endpoint, ClientOptions::default()).and_then(|c| {
        let status = c.status()?;
        // Counts only; a host that is still warming up has none to give.
        Ok((status, c.user_data().ok()))
    });
    match status {
        Ok((status, user_data)) => {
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
