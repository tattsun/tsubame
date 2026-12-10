//! The inference process as the engine host uses it: started with reduced
//! rights, given the model as an open file, asked over the pipe.
//!
//! The tests with a model look for it at `$TSUBAME_MODEL` or `data/models/`
//! in the workspace and are skipped when it is not there, unless
//! `TSUBAME_REQUIRE_MODEL` is set, as it is in CI.

use std::ffi::OsString;
use std::fs::File;
use std::path::Path;
use std::time::Duration;

use tsubame_ipc::transport::Connection;
use tsubame_ipc::worker::Worker;
use tsubame_neural::wire::StartFailure;
use tsubame_neural::{DEFAULT_MODEL, RemoteOptions, RemoteScorer, StartError};

const PROGRAM: &str = env!("CARGO_BIN_EXE_tsubame-infer");
const START: Duration = Duration::from_secs(120);

fn start(args: &[&str], file: Option<File>) -> (Worker, RemoteScorer<Connection>) {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (worker, channel) = Worker::spawn(Path::new(PROGRAM), &args, file).unwrap();
    (worker, RemoteScorer::new(channel, RemoteOptions::default()))
}

/// A file that is certainly not the model.
fn other_file() -> File {
    File::open(PROGRAM).unwrap()
}

#[cfg(not(feature = "llama"))]
#[test]
fn a_build_without_the_runtime_says_so() {
    let args = ["--model", DEFAULT_MODEL];
    let (mut worker, mut remote) = start(&args, Some(other_file()));
    assert_eq!(
        remote.handshake(START),
        Err(StartError::Failed(StartFailure::NoRuntime))
    );
    wait_for_exit(&mut worker);
}

fn wait_for_exit(worker: &mut Worker) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !worker.has_exited() {
        assert!(std::time::Instant::now() < deadline, "the process stays");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn bad_arguments_are_refused() {
    for args in [
        &[][..],
        &["--model"],
        &["--threads", "2"],
        &["--model", DEFAULT_MODEL, "--threads", "0"],
        &["--model", DEFAULT_MODEL, "--file", "/etc/passwd"],
    ] {
        let (mut worker, mut remote) = start(args, Some(other_file()));
        assert_eq!(
            remote.handshake(START),
            Err(StartError::Failed(StartFailure::Usage)),
            "{args:?}"
        );
        wait_for_exit(&mut worker);
    }
}

#[test]
fn started_by_hand_it_exits_at_once() {
    // No pipe on standard input: there is nobody to serve, and nothing is
    // read or printed.
    let output = std::process::Command::new(PROGRAM)
        .args(["--model", DEFAULT_MODEL])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[cfg(feature = "llama")]
mod with_runtime {
    use super::*;

    use std::path::PathBuf;

    use tsubame_infer::{LlamaOptions, LlamaScorer};
    use tsubame_ipc::worker::restriction;
    use tsubame_neural::testutil::dictionary;
    use tsubame_neural::{
        CompleteRequest, ModelSpec, ScoreError, ScoreRequest, Scorer, Verifier, VerifyOptions,
        VerifyRequest,
    };

    fn spec() -> ModelSpec {
        ModelSpec::named(DEFAULT_MODEL).unwrap()
    }

    pub(super) fn model_path() -> Option<PathBuf> {
        let path = match std::env::var_os("TSUBAME_MODEL") {
            Some(path) => PathBuf::from(path),
            None => Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../data/models")
                .join(spec().file_name()),
        };
        if path.is_file() {
            return Some(path);
        }
        assert!(
            std::env::var_os("TSUBAME_REQUIRE_MODEL").is_none(),
            "TSUBAME_REQUIRE_MODEL is set but there is no model at {}",
            path.display()
        );
        eprintln!("skipped: no model at {}", path.display());
        None
    }

    #[test]
    fn a_file_that_is_not_the_model_is_not_loaded() {
        let args = ["--model", DEFAULT_MODEL, "--threads", "1"];
        let (mut worker, mut remote) = start(&args, Some(other_file()));
        assert_eq!(
            remote.handshake(START),
            Err(StartError::Failed(StartFailure::WrongHash))
        );
        wait_for_exit(&mut worker);

        // No file at all: the null device, which hashes to something else.
        let (mut worker, mut remote) = start(&args, None);
        assert!(matches!(
            remote.handshake(START),
            Err(StartError::Failed(
                StartFailure::WrongHash | StartFailure::ModelUnreadable
            ))
        ));
        wait_for_exit(&mut worker);

        // A model name the lock file does not have.
        let (mut worker, mut remote) = start(&["--model", "no-such-model"], Some(other_file()));
        assert_eq!(
            remote.handshake(START),
            Err(StartError::Failed(StartFailure::Usage))
        );
        wait_for_exit(&mut worker);
    }

    #[test]
    fn the_process_answers_as_the_scorer_does_in_process() {
        let Some(path) = model_path() else { return };
        let args = ["--model", DEFAULT_MODEL, "--threads", "2"];
        let (mut worker, mut remote) = start(&args, Some(File::open(&path).unwrap()));
        let ready = remote.handshake(START).expect("the process becomes ready");
        eprintln!(
            "ready: restrictions {:#x}, hash {} ms, load {} ms, one pass {} us; {}",
            ready.restrictions,
            ready.hash_millis,
            ready.load_millis,
            ready.warm_micros,
            ready.runtime
        );
        assert_eq!(ready.model, DEFAULT_MODEL);
        assert_eq!(ready.threads, 2);
        // What the lockdown reports on each system; `tsubame-ipc` tests
        // what the bits mean.
        #[cfg(unix)]
        assert_eq!(ready.restrictions, restriction::ALL);
        #[cfg(windows)]
        assert_eq!(
            ready.restrictions,
            restriction::FILES | restriction::PROCESSES | restriction::PRIORITY
        );
        assert!(ready.warm_micros > 0);

        let options = LlamaOptions {
            threads: 2,
            ..LlamaOptions::default()
        };
        let mut local = LlamaScorer::load(&path, &spec(), options).unwrap();

        // The same questions, the same answers.
        for (context, reading, draft) in [
            ("", "きょうはいいてんき", "今日はいい天気"),
            ("", "きょうはいいてんき", "教派良い転機"),
            ("明日は雨らしい。", "きょうは", "今日は"),
            ("", "よんじゅうごねん", "四十五年"),
        ] {
            let request = ScoreRequest {
                left_context: context.to_string(),
                reading: reading.to_string(),
                draft: draft.to_string(),
            };
            let expected = local.score(&request).unwrap();
            let got = remote.score(&request).unwrap();
            assert_eq!(
                got.disagreements.len(),
                expected.disagreements.len(),
                "{draft}"
            );
            for (a, b) in got.disagreements.iter().zip(&expected.disagreements) {
                assert_eq!((a.at, &a.proposal), (b.at, &b.proposal), "{draft}");
                assert!((a.margin - b.margin).abs() < 1e-3, "{draft}");
            }
            assert!((got.log_prob - expected.log_prob).abs() < 1e-2, "{draft}");
        }
        let complete = CompleteRequest {
            left_context: String::new(),
            reading: "よんじゅうごねん".to_string(),
            prefix: String::new(),
            max_chars: 4,
        };
        assert_eq!(
            remote.complete(&complete).unwrap().text,
            local.complete(&complete).unwrap().text
        );
        // A request that does not fit the model is an answer, not a fault.
        let long = ScoreRequest {
            left_context: String::new(),
            reading: "あ".repeat(1300),
            draft: "あ".repeat(1300),
        };
        assert_eq!(remote.score(&long), Err(ScoreError::TooLong));
        assert_eq!(remote.fault(), None);

        // And the whole loop over the pipe gives the result of the loop in
        // one process.
        let mut through = Verifier::new(dictionary(), remote, VerifyOptions::default());
        let mut direct = Verifier::new(dictionary(), local, VerifyOptions::default());
        for reading in ["きょうはいいてんき", "よんじゅうごねん", "おだのぶなり"]
        {
            let request = VerifyRequest {
                revision: 1,
                left_context: String::new(),
                reading: reading.to_string(),
                ..VerifyRequest::default()
            };
            let (a, b) = (through.verify(&request), direct.verify(&request));
            assert_eq!(
                (a.text(), &a.status, a.passes),
                (b.text(), &b.status, b.passes),
                "{reading}"
            );
        }
        assert_eq!(through.scorer().fault(), None);

        // Closing the pipe ends the process.
        drop(through);
        wait_for_exit(&mut worker);
    }

    #[test]
    fn a_deadline_stops_a_forward_pass() {
        let Some(path) = model_path() else { return };
        let args = ["--model", DEFAULT_MODEL, "--threads", "1"];
        let (_worker, mut remote) = start(&args, Some(File::open(&path).unwrap()));
        remote.handshake(START).unwrap();
        // About four hundred tokens on one thread: far more than a
        // millisecond of work on any machine.
        let request = ScoreRequest {
            left_context: String::new(),
            reading: "きょうはいいてんきです".repeat(12),
            draft: "今日はいい天気です".repeat(12),
        };
        let started = std::time::Instant::now();
        remote.set_deadline(Some(started + Duration::from_millis(1)));
        assert_eq!(remote.score(&request), Err(ScoreError::TimedOut));
        let stopped = started.elapsed();
        // The process let go of the pass: it is not hung, and the next
        // question is answered.
        assert_eq!(remote.fault(), None);
        remote.set_deadline(None);
        let whole = std::time::Instant::now();
        assert!(remote.score(&request).is_ok());
        let whole = whole.elapsed();
        eprintln!("stopped after {stopped:?}; the whole pass takes {whole:?}");
        assert!(stopped < Duration::from_secs(2));
    }
}
