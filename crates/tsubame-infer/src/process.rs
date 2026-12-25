//! The inference process, from start to exit.
//!
//! ```text
//! tsubame-infer [--allow-unconfined] --model <name> [--threads <n>]
//! ```
//!
//! It is started by the engine host (`tsubame_ipc::worker::Worker::spawn`)
//! with the pipe as its standard input and the model file, already open, as
//! its standard output. On macOS launchd starts it instead, without
//! arguments, as the XPC service in the host's bundle
//! (`tsubame_ipc::worker::Worker::start_service`), and the host sends the
//! file and the arguments over XPC and gets the pipe back. Started any
//! other way it exits at once: there is nothing it could do.
//!
//! The order of the steps is the point:
//!
//! 1. take the pipe and the file ([`tsubame_ipc::worker::inherit`], or on
//!    macOS from the host's request,
//!    `tsubame_ipc::worker::serve_as_service`);
//! 2. give up everything else ([`tsubame_ipc::worker::lockdown`]): from
//!    here on the process cannot open the user's files, reach the network
//!    or start a program, or it refuses to go on (unless the host passed
//!    `--allow-unconfined` first, which it does only when told to by name,
//!    for development; the host is told what is in force either way);
//! 3. only then read the model: hash it, and load it if it is the file the
//!    lock file names (and before that, check that this processor has the
//!    instructions the runtime was compiled to use: a program that is
//!    distributed is built for AVX2, and without the check it would simply
//!    crash on a processor without it);
//! 4. run one forward pass, to have touched the weights and to tell the
//!    host how fast this machine is;
//! 5. answer questions until the pipe closes.
//!
//! Nothing is read from the pipe before step 5, and nothing typed is ever
//! written anywhere but back into the pipe, as numbers and proposed
//! characters.

use std::process::ExitCode;
use std::time::Duration;

use tsubame_ipc::transport::Connection;
use tsubame_ipc::worker::{self, Inherited};
use tsubame_neural::serve;
use tsubame_neural::wire::StartFailure;

/// Most inference threads a host may ask for.
pub const MAX_THREADS: usize = 64;

/// The first argument, if the host lets the process go on without the
/// restrictions the operating system could not give it
/// ([`worker::lockdown_allowing_unconfined`]).
pub const ALLOW_UNCONFINED: &str = "--allow-unconfined";

/// How long the process may go on after its pipe has closed. The model
/// stops within milliseconds; this is for one that does not.
const LINGER: Duration = Duration::from_secs(2);

/// What the host asked for on the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Arguments {
    model: String,
    threads: usize,
}

fn parse(args: &[String]) -> Option<Arguments> {
    let mut model = None;
    let mut threads = 1;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let value = args.next()?;
        match arg.as_str() {
            "--model" => model = Some(value.clone()),
            "--threads" => {
                threads = value
                    .parse()
                    .ok()
                    .filter(|n| (1..=MAX_THREADS).contains(n))?;
            }
            _ => return None,
        }
    }
    Some(Arguments {
        model: model?,
        threads,
    })
}

fn refuse(channel: &Connection, reason: StartFailure, code: u8) -> u8 {
    let _ = serve::refuse(channel, reason);
    code
}

/// The program. `args` are the arguments after the program's name.
pub fn run(args: Vec<String>) -> ExitCode {
    #[cfg(target_os = "macos")]
    if args.is_empty() && worker::started_as_service() {
        // The service always locks itself down: macOS always can, and
        // `--allow-unconfined` is for systems that cannot.
        worker::serve_as_service(|inherited, args| start(inherited, args, false));
    }
    let Ok(inherited) = worker::inherit() else {
        // Not started by a host; there is nobody to tell.
        return ExitCode::from(2);
    };
    ExitCode::from(start(inherited, args, true))
}

/// The rest, with what the host handed over and the arguments it gave;
/// what the process exits with. Without `may_allow`, [`ALLOW_UNCONFINED`]
/// is not taken, and the arguments it heads do not parse.
fn start(inherited: Inherited, args: Vec<String>, may_allow: bool) -> u8 {
    let channel = inherited.channel;
    // Looked at before anything else is: the lockdown comes first.
    let (allow, args) = match args.split_first() {
        Some((first, rest)) if may_allow && first == ALLOW_UNCONFINED => (true, rest),
        _ => (false, &args[..]),
    };
    let restrictions = match worker::lockdown_allowing_unconfined(allow) {
        Ok(bits) => bits,
        Err(_) => return refuse(&channel, StartFailure::Sandbox, 3),
    };
    let Some(arguments) = parse(args) else {
        return refuse(&channel, StartFailure::Usage, 4);
    };
    serve_model(&channel, inherited.file, restrictions, &arguments)
}

#[cfg(not(feature = "llama"))]
fn serve_model(
    channel: &Connection,
    _file: std::fs::File,
    _restrictions: u16,
    _arguments: &Arguments,
) -> u8 {
    refuse(channel, StartFailure::NoRuntime, 5)
}

#[cfg(feature = "llama")]
fn serve_model(
    channel: &Connection,
    file: std::fs::File,
    restrictions: u16,
    arguments: &Arguments,
) -> u8 {
    use std::sync::Arc;

    use tsubame_neural::wire::{MAX_RUNTIME_BYTES, Ready, WIRE_VERSION};
    use tsubame_neural::{ModelError, ModelSpec, ScoreRequest};

    use crate::llama::{self, Model};
    use crate::{LlamaOptions, LlamaScorer};

    let Some(spec) = ModelSpec::named(&arguments.model) else {
        return refuse(channel, StartFailure::Usage, 4);
    };
    if !processor_is_enough() {
        return refuse(channel, StartFailure::Processor, 10);
    }
    let options = LlamaOptions {
        threads: arguments.threads,
        gpu_layers: 0,
        adapt_threads: true,
        ..LlamaOptions::default()
    };
    let model = match Model::load_file(file, &spec, options.gpu_layers) {
        Ok(model) => Arc::new(model),
        Err(ModelError::HashMismatch { .. }) => {
            return refuse(channel, StartFailure::WrongHash, 6);
        }
        Err(ModelError::Open(_)) => return refuse(channel, StartFailure::ModelUnreadable, 7),
        Err(_) => return refuse(channel, StartFailure::Backend, 8),
    };
    let times = model.load_times();
    let mut scorer = match LlamaScorer::with_model(model, spec.format, options) {
        Ok(scorer) => scorer,
        Err(_) => return refuse(channel, StartFailure::Backend, 8),
    };

    // A fixed sentence of the size of a long composition. The first pass
    // pages the weights in; then a pass on each thread count the scorer
    // may use tells what a pass costs here, on the fastest of them.
    let warm = ScoreRequest {
        left_context: "きのうは雨が降っていたので、家で本を読んでいました。".to_string(),
        reading: "きょうはてんきがいいのでこうえんまでさんぽにいきます".to_string(),
        draft: "今日は天気がいいので公園まで散歩に行きます".to_string(),
    };
    let warm_micros = match scorer.calibrate(&warm) {
        Ok(took) => u32::try_from(took.as_micros()).unwrap_or(u32::MAX),
        Err(_) => return refuse(channel, StartFailure::Backend, 8),
    };

    let commit = llama::llama_commit();
    let mut runtime: String = format!(
        "llama.cpp {} | {}",
        &commit[..commit.len().min(12)],
        llama::system_info()
    )
    .chars()
    .filter(|c| (' '..='~').contains(c))
    .collect();
    runtime.truncate(MAX_RUNTIME_BYTES);
    let millis = |d: Duration| u32::try_from(d.as_millis()).unwrap_or(u32::MAX);
    let ready = Ready {
        version: WIRE_VERSION,
        threads: arguments.threads as u16,
        restrictions,
        hash_millis: millis(times.hash),
        load_millis: millis(times.load),
        warm_micros,
        model: spec.name.clone(),
        runtime,
    };
    if serve::announce(channel, &ready).is_err() {
        return 9;
    }
    end(serve::serve(channel, &mut scorer, linger))
}

/// Whether this processor has the instructions the runtime was compiled to
/// use (`TSUBAME_LLAMA_CPU` when it was built; see `build.rs`). A build for
/// the machine it was built on (`native`) is taken at its word.
#[cfg(feature = "llama")]
fn processor_is_enough() -> bool {
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    {
        match env!("TSUBAME_LLAMA_CPU_BUILT") {
            "x86-64-v3" => {
                std::arch::is_x86_feature_detected!("avx2")
                    && std::arch::is_x86_feature_detected!("fma")
                    && std::arch::is_x86_feature_detected!("f16c")
                    && std::arch::is_x86_feature_detected!("bmi2")
            }
            "baseline" => std::arch::is_x86_feature_detected!("sse4.2"),
            _ => true,
        }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    {
        true
    }
}

/// Called when the pipe has closed: the process has nothing left to do,
/// whatever the model is in the middle of.
#[cfg_attr(not(feature = "llama"), allow(dead_code))]
fn linger() {
    let _ = std::thread::Builder::new().spawn(|| {
        std::thread::sleep(LINGER);
        std::process::exit(0);
    });
}

#[cfg_attr(not(feature = "llama"), allow(dead_code))]
fn end(end: serve::ServeEnd) -> u8 {
    match end {
        serve::ServeEnd::Closed => 0,
        serve::ServeEnd::Violation(_) => 10,
        serve::ServeEnd::Io(_) => 11,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn arguments_are_parsed_strictly() {
        assert_eq!(
            parse(&args(&["--model", "zenz-v3.2-small", "--threads", "2"])),
            Some(Arguments {
                model: "zenz-v3.2-small".to_string(),
                threads: 2
            })
        );
        assert_eq!(parse(&args(&["--model", "m"])).unwrap().threads, 1);
        for bad in [
            &[][..],
            &["--model"],
            &["--threads", "2"],
            &["--model", "m", "--threads", "0"],
            &["--model", "m", "--threads", "65"],
            &["--model", "m", "--threads", "two"],
            &["--model", "m", "--path", "/etc/passwd"],
            &["m"],
        ] {
            assert_eq!(parse(&args(bad)), None, "{bad:?}");
        }
    }
}
