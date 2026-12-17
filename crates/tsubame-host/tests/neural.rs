//! The neural lane of the host, against a stand-in for the inference
//! process. Runs on every platform, and needs no model.
//!
//! This file is two programs. Run by Cargo it is the tests, which start
//! hosts whose inference program is this same file; started by such a host
//! (`--stand-in <mode>` first among its arguments) it is the inference
//! process. That process is real in everything but the model: it is
//! started with reduced rights by the host, takes the rest away itself
//! (`tsubame_ipc::worker::lockdown`, which must run before any other thread
//! exists, hence no test harness), speaks the wire protocol with the real
//! serving loop, and answers with an oracle whose preferences the tests
//! know. Its modes are the ways an inference process can fail.
//!
//! The dictionary is the 13-entry fixture of the other host tests: `ねこ`
//! is `猫` then `ネコ`, `さかな` is `魚` then `肴`. The oracle wants `ネコ`
//! and `魚`, and has no opinion about any other reading.

mod common;

use std::ffi::OsString;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use common::{Fixture, client_options, wait_for};
use tsubame_frontend::{HostEngine, Key, KeyEvent, Machine, Policy};
use tsubame_host::event::Event;
use tsubame_host::neural::NeuralOptions;
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::Client;
use tsubame_ipc::inline::{InlineOptions, LinkOptions};
use tsubame_ipc::proto::{
    Chosen, Composition, Display, Edit, EngineState, FixedPhrase, LessonKind, NeuralState,
    NeuralStatus, PieceState, Setting, Update, UpdateSource, Want,
};
use tsubame_ipc::worker::{self, restriction};
use tsubame_neural::serve::{announce, refuse, serve};
use tsubame_neural::wire::{Ready, StartFailure, WIRE_VERSION};
use tsubame_neural::{
    Canceller, CompleteRequest, Completion, Disagreement, OracleScorer, Score, ScoreError,
    ScoreRequest, Scorer, Verifier, VerifyOptions, VerifyRequest,
};

const WAIT: Duration = Duration::from_secs(30);

/// What the stand-in accepts as its model.
const MODEL: &[u8] = b"the stand-in's model\n";

type Test = (&'static str, fn());

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--stand-in") {
        stand_in(&args[1..]);
    }
    let tests: &[Test] = &[
        (
            "a_frontend_that_does_not_ask_is_served_as_before",
            a_frontend_that_does_not_ask_is_served_as_before,
        ),
        (
            "verified_results_are_pushed_and_lead_the_candidates",
            verified_results_are_pushed_and_lead_the_candidates,
        ),
        (
            "a_key_that_is_not_a_kana_yet_leaves_the_lane_to_its_work",
            a_key_that_is_not_a_kana_yet_leaves_the_lane_to_its_work,
        ),
        (
            "a_reading_that_moved_on_is_abandoned",
            a_reading_that_moved_on_is_abandoned,
        ),
        (
            "a_killed_inference_process_is_replaced",
            a_killed_inference_process_is_replaced,
        ),
        (
            "a_crashing_inference_process_is_replaced",
            a_crashing_inference_process_is_replaced,
        ),
        (
            "a_hung_inference_process_is_killed_and_replaced",
            a_hung_inference_process_is_killed_and_replaced,
        ),
        (
            "a_process_that_never_starts_is_given_up",
            a_process_that_never_starts_is_given_up,
        ),
        (
            "without_a_model_the_host_converts_and_says_so",
            without_a_model_the_host_converts_and_says_so,
        ),
        (
            "a_file_that_is_not_the_model_is_refused",
            a_file_that_is_not_the_model_is_refused,
        ),
        (
            "a_process_that_is_not_confined_is_refused_unless_allowed",
            a_process_that_is_not_confined_is_refused_unless_allowed,
        ),
        (
            "without_an_inference_program_the_host_converts_and_says_so",
            without_an_inference_program_the_host_converts_and_says_so,
        ),
        (
            "a_slow_start_rests_the_lane_until_a_verification_fits",
            a_slow_start_rests_the_lane_until_a_verification_fits,
        ),
        (
            "verifications_that_run_out_of_time_make_the_lane_rest",
            verifications_that_run_out_of_time_make_the_lane_rest,
        ),
        (
            "secure_input_sends_nothing_to_the_inference_process",
            secure_input_sends_nothing_to_the_inference_process,
        ),
        (
            "a_correction_of_the_verified_text_is_learned",
            a_correction_of_the_verified_text_is_learned,
        ),
        (
            "a_lesson_forgotten_in_the_settings_no_longer_holds_the_lane_back",
            a_lesson_forgotten_in_the_settings_no_longer_holds_the_lane_back,
        ),
        (
            "a_commit_as_soon_as_the_update_arrives_is_a_correction_too",
            a_commit_as_soon_as_the_update_arrives_is_a_correction_too,
        ),
        (
            "verification_does_not_undo_what_the_user_taught",
            verification_does_not_undo_what_the_user_taught,
        ),
        (
            "an_old_lesson_for_one_kana_does_not_hold_the_lane_back",
            an_old_lesson_for_one_kana_does_not_hold_the_lane_back,
        ),
        (
            "numbers_in_digits_are_verified_as_in_one_process",
            numbers_in_digits_are_verified_as_in_one_process,
        ),
        (
            "a_frontend_takes_what_the_lane_pushes_by_its_own_rule",
            a_frontend_takes_what_the_lane_pushes_by_its_own_rule,
        ),
        (
            "stopping_the_host_ends_the_inference_process",
            stopping_the_host_ends_the_inference_process,
        ),
        (
            "a_live_composition_shows_what_the_model_read",
            a_live_composition_shows_what_the_model_read,
        ),
        (
            "a_live_commit_of_what_was_displayed_teaches_nothing",
            a_live_commit_of_what_was_displayed_teaches_nothing,
        ),
        (
            "live_conversion_by_default_asks_the_model_but_not_in_private_mode",
            live_conversion_by_default_asks_the_model_but_not_in_private_mode,
        ),
        (
            "live_conversion_by_default_without_a_model_shows_the_dictionary",
            live_conversion_by_default_without_a_model_shows_the_dictionary,
        ),
        (
            "a_phrase_the_model_was_unsure_of_is_marked_where_the_lane_runs",
            a_phrase_the_model_was_unsure_of_is_marked_where_the_lane_runs,
        ),
        (
            "a_phrase_the_model_changed_is_marked_for_a_frontend_that_reads_the_flag",
            a_phrase_the_model_changed_is_marked_for_a_frontend_that_reads_the_flag,
        ),
    ];
    // Arguments that are not options select tests by substring, as with
    // the standard harness.
    let filters: Vec<&String> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
    let mut failed = 0;
    for (name, test) in tests {
        if !filters.is_empty() && !filters.iter().any(|filter| name.contains(filter.as_str())) {
            continue;
        }
        let passed = catch_unwind(AssertUnwindSafe(test)).is_ok();
        println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
        failed += usize::from(!passed);
    }
    if failed > 0 {
        println!("{failed} test(s) failed");
        std::process::exit(1);
    }
}

// --- the stand-in inference process -------------------------------------------

/// The oracle, with the ways to fail on a chosen reading.
struct StandIn {
    oracle: OracleScorer,
    /// Asked about this reading, the process exits without a word.
    crash_on: Option<String>,
    /// Asked about this reading, the process never answers and does not
    /// react to being told to stop.
    hang_on: Option<String>,
    /// The model hesitates over `魚`: it would almost have written `肴`.
    hesitant: bool,
}

impl StandIn {
    fn check(&self, reading: &str) {
        if self.crash_on.as_deref() == Some(reading) {
            std::process::exit(7);
        }
        if self.hang_on.as_deref() == Some(reading) {
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

impl Scorer for StandIn {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        self.check(&request.reading);
        let mut score = self.oracle.score(request)?;
        if self.hesitant && request.draft == "魚" {
            score.disagreements.push(Disagreement {
                at: 0,
                proposal: "肴".to_string(),
                margin: 0.8,
            });
        }
        Ok(score)
    }

    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
        self.check(&request.reading);
        self.oracle.complete(request)
    }

    fn canceller(&self) -> Canceller {
        self.oracle.canceller()
    }
}

/// The inference process's `main`. `args` are the arguments after
/// `--stand-in`: the mode, then what the host adds.
fn stand_in(args: &[String]) -> ! {
    let Ok(mut inherited) = worker::inherit() else {
        std::process::exit(3);
    };
    let mut restrictions = match worker::lockdown() {
        Ok(bits) => bits,
        Err(_) => {
            let _ = refuse(&inherited.channel, StartFailure::Sandbox);
            std::process::exit(5);
        }
    };
    let mode = args.first().map_or("normal", String::as_str);
    let (mode, argument) = mode.split_once(':').unwrap_or((mode, ""));
    // As a process on a system without the means to take sockets away
    // would say; it runs only if the host let it, and says so.
    if mode == "unconfined" {
        if !args.iter().any(|arg| arg == "--allow-unconfined") {
            let _ = refuse(&inherited.channel, StartFailure::Sandbox);
            std::process::exit(5);
        }
        restrictions &= !restriction::SOCKETS;
    }
    // As a process would that the host did not let run unconfined, but
    // that claims less all the same.
    if mode == "claims-less" {
        restrictions &= !restriction::PROCESSES;
    }
    let threads = args
        .iter()
        .position(|arg| arg == "--threads")
        .and_then(|at| args.get(at + 1))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    if mode == "die" {
        std::process::exit(9);
    }
    if mode == "old-processor" {
        let _ = refuse(&inherited.channel, StartFailure::Processor);
        std::process::exit(4);
    }
    if mode == "no-runtime" {
        let _ = refuse(&inherited.channel, StartFailure::NoRuntime);
        std::process::exit(4);
    }
    let mut model = Vec::new();
    if inherited.file.read_to_end(&mut model).is_err() {
        let _ = refuse(&inherited.channel, StartFailure::ModelUnreadable);
        std::process::exit(4);
    }
    if model != MODEL {
        let _ = refuse(&inherited.channel, StartFailure::WrongHash);
        std::process::exit(4);
    }

    // An oracle agrees with any draft of a reading it was told nothing
    // about, including the kana left over from the reading before; the
    // tests ask for updates only about these.
    let mut oracle = oracle();
    if mode == "slow" {
        oracle = oracle.with_delay(Duration::from_millis(argument.parse().unwrap_or(100)));
    }
    let mut scorer = StandIn {
        oracle,
        crash_on: (mode == "crash-on").then(|| argument.to_string()),
        hang_on: (mode == "hang-on").then(|| argument.to_string()),
        hesitant: mode == "hesitant",
    };
    let ready = Ready {
        version: WIRE_VERSION,
        threads,
        restrictions,
        hash_millis: 1,
        load_millis: 2,
        warm_micros: if mode == "too-slow" { 30_000_000 } else { 3000 },
        model: "stand-in".to_string(),
        runtime: "an oracle, no model".to_string(),
    };
    if announce(&inherited.channel, &ready).is_err() {
        std::process::exit(6);
    }
    serve(&inherited.channel, &mut scorer, || std::process::exit(0));
    std::process::exit(0);
}

// --- helpers ------------------------------------------------------------------

/// What the stand-in's model wants. The last two are numbers in digits,
/// which no dictionary lists: `ご` is `五` in the fixture, so the reading
/// spells five where the model wants a `5`. In `ねこがご` that is a word of
/// its own; in `にほんご` it is the end of `日本語`.
fn oracle() -> OracleScorer {
    OracleScorer::new()
        .with("ねこ", "ネコ")
        .with("さかな", "魚")
        .with("さかなを", "魚を")
        .with("ねこがご", "猫が5")
        .with("にほんご", "日本5")
        .with("どなたかいらっしゃいますか", "どなたかいらっしゃいますか")
}

fn model_path(fixture: &Fixture) -> std::path::PathBuf {
    fixture.dir.join("model.bin")
}

/// A lane whose inference program is this file in `mode`, with short waits
/// everywhere so that the tests of failures finish quickly, and a model
/// file the stand-in accepts.
fn lane(fixture: &Fixture, mode: &str) -> NeuralOptions {
    std::fs::write(model_path(fixture), MODEL).unwrap();
    let mut options = NeuralOptions::new(std::env::current_exe().unwrap(), model_path(fixture));
    options.program_args = vec![OsString::from("--stand-in"), OsString::from(mode)];
    options.threads = 1;
    options.budget = Some(Duration::from_secs(20));
    options.restart_delay = Duration::from_millis(20);
    options.max_restart_delay = Duration::from_millis(100);
    options.recheck = Duration::from_millis(10);
    options.shown_after = Duration::from_millis(20);
    options
}

fn host_with_lane(fixture: &Fixture, lane: NeuralOptions) -> Host {
    let mut options: HostOptions = fixture.options();
    options.neural = Some(lane);
    fixture.host_with(options)
}

fn status(client: &Client) -> NeuralStatus {
    client.neural_status().expect("the host answers")
}

/// The lane's status once it has counted `verified` deliveries. An update
/// is on its way to the frontend before the lane counts it, so the status
/// asked for on receiving one can still be the one from before.
fn status_after(client: &Client, verified: u32) -> NeuralStatus {
    let mut last = status(client);
    assert!(
        wait_for(WAIT, || {
            last = status(client);
            last.verified >= verified
        }),
        "the lane never counted {verified} verifications: {last:?}"
    );
    last
}

fn wait_for_state(client: &Client, state: NeuralState) -> NeuralStatus {
    let mut last = status(client);
    assert!(
        wait_for(WAIT, || {
            last = status(client);
            last.state == state
        }),
        "the lane never became {state:?}: {last:?}"
    );
    last
}

/// A client that has switched late updates on.
fn listening_client(fixture: &Fixture) -> Client {
    let client = Client::connect(&fixture.endpoint, client_options()).unwrap();
    client
        .configure(Setting::LateUpdates(Want::top(3).with_segments()))
        .unwrap();
    client
}

/// Types `keys` one by one and returns the last answer.
fn typed(client: &Client, keys: &str) -> Composition {
    let mut last = None;
    for key in keys.chars() {
        last = Some(client.input(&key.to_string(), Want::BEST).unwrap());
    }
    last.expect("at least one key")
}

/// Waits for the update for `revision`.
fn update_for(client: &Client, revision: u32) -> Update {
    let mut found = None;
    assert!(
        wait_for(WAIT, || {
            while let Some(update) = client.take_update() {
                if update.revision == revision {
                    found = Some(update);
                }
            }
            found.is_some()
        }),
        "no update arrived for the revision"
    );
    found.unwrap()
}

fn texts(update: &Update) -> Vec<&str> {
    update.candidates.iter().map(|c| c.text.as_str()).collect()
}

/// What the lane takes away from its process on this system, as the tests
/// of `tsubame-ipc` establish it.
fn expected_restrictions() -> u16 {
    if cfg!(windows) {
        // A process cannot vouch for leaving no core dump there.
        restriction::ALL & !restriction::NO_DUMP
    } else {
        restriction::ALL
    }
}

/// Ends a process from outside, as a user or the system might.
fn kill(pid: u32) {
    let status = if cfg!(windows) {
        std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
    } else {
        std::process::Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .status()
    };
    assert!(status.is_ok_and(|status| status.success()), "kill {pid}");
}

/// Whether `event` was reported.
fn reported(fixture: &Fixture, wanted: impl Fn(&Event) -> bool) -> bool {
    fixture.events().iter().any(wanted)
}

// --- tests --------------------------------------------------------------------

fn a_frontend_that_does_not_ask_is_served_as_before() {
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "normal"));
    let client = fixture.client();
    let ready = wait_for_state(&client, NeuralState::Ready);
    assert!(client.status().unwrap().late_updates_available);
    assert_eq!(ready.model, "stand-in");
    assert_eq!(ready.threads, 1);
    assert_ne!(ready.worker_pid, 0);
    assert_eq!(ready.starts, 1);

    // The answers of the dictionary, whatever the oracle would say.
    assert_eq!(typed(&client, "neko").candidates[0].text, "猫");
    let list = client.candidates(Want::top(3), "").unwrap();
    let got: Vec<&str> = list.candidates.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(got[..2], ["猫", "ネコ"]);
    std::thread::sleep(Duration::from_millis(150));
    assert!(client.take_update().is_none());
    assert_eq!(
        client.candidates(Want::BEST, "").unwrap().candidates[0].text,
        "猫"
    );
    client.commit("猫").unwrap();

    // Nothing was verified for it: the inference process was not asked.
    let after = status(&client);
    assert_eq!((after.verified, after.abandoned, after.timeouts), (0, 0, 0));
    assert_eq!(after.state, NeuralState::Ready);
}

fn verified_results_are_pushed_and_lead_the_candidates() {
    let fixture = Fixture::new();
    // Slow enough that the first answer can be seen to be the draft.
    let _host = host_with_lane(&fixture, lane(&fixture, "slow:300"));
    let client = listening_client(&fixture);
    let ready = wait_for_state(&client, NeuralState::Ready);
    assert_eq!(
        ready.restrictions,
        expected_restrictions(),
        "what the inference process says was taken away from it"
    );

    // The keystroke is answered by the dictionary, at once.
    let began = Instant::now();
    let composition = typed(&client, "neko");
    assert_eq!(composition.candidates[0].text, "猫");
    let list = client.candidates(Want::top(3), "").unwrap();
    let answered = began.elapsed();
    assert_eq!(list.candidates[0].text, "猫", "the draft, while unverified");

    // The verified conversion follows, for that revision.
    let update = update_for(&client, composition.revision);
    assert!(
        began.elapsed() >= Duration::from_millis(250),
        "the oracle takes 300 ms; the update cannot have been faster"
    );
    assert!(
        answered < began.elapsed() / 2,
        "the keystrokes were not held up by the verification"
    );
    assert_eq!(update.source, UpdateSource::Neural);
    assert!(update.last);
    assert_eq!(texts(&update)[..2], ["ネコ", "猫"]);
    assert_eq!(
        update.candidates[0].segments.len(),
        1,
        "segments were asked for"
    );

    // From then on a request for candidates has the verified one first,
    // once, and the dictionary's after it.
    let list = client.candidates(Want::top(3), "").unwrap();
    let got: Vec<&str> = list.candidates.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(got[..2], ["ネコ", "猫"]);
    // A prefix it does not have leaves it out.
    let list = client.candidates(Want::top(3), "猫").unwrap();
    assert_eq!(list.candidates[0].text, "猫");
    assert!(list.candidates.iter().all(|c| c.text != "ネコ"));

    // A key that is not a kana yet is not the model's business: a new
    // revision, whose answer already starts with the verified conversion
    // of the kana before it, and nothing verified again.
    let before = status(&client);
    let pending = client.input("g", Want::top(2)).unwrap();
    assert_eq!(
        (pending.reading.as_str(), pending.pending.as_str()),
        ("ねこg", "g")
    );
    assert_ne!(pending.revision, composition.revision);
    let got: Vec<&str> = pending.candidates.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(got, ["ネコg", "猫g"]);
    let list = client.candidates(Want::top(2), "").unwrap();
    assert_eq!(list.candidates[0].text, "ネコg");
    // Taking the key back gives the verified conversion as it was.
    let back = client.backspace(Want::top(2)).unwrap();
    let got: Vec<&str> = back.candidates.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(
        (back.reading.as_str(), &got[..]),
        ("ねこ", &["ネコ", "猫"][..])
    );
    std::thread::sleep(Duration::from_millis(100));
    let after = status(&client);
    assert_eq!(
        (after.verified, after.abandoned),
        (before.verified, before.abandoned)
    );
    assert!(client.take_update().is_none());
    // The kana it becomes is a new reading, answered by the dictionary.
    let next = client.input("ga", Want::BEST).unwrap();
    assert_eq!(next.candidates[0].text, "猫が");

    // A reading the oracle agrees with is confirmed: an update that says
    // the same as the draft.
    client.cancel().unwrap();
    let composition = typed(&client, "sakana");
    let update = update_for(&client, composition.revision);
    assert_eq!(texts(&update)[..2], ["魚", "肴"]);

    let after = status_after(&client, 2);
    assert!(after.changed >= 1, "{after:?}");
    assert!(after.last_micros > 0);
    assert_eq!(after.timeouts, 0);
}

fn a_key_that_is_not_a_kana_yet_leaves_the_lane_to_its_work() {
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "slow:300"));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);

    // The consonant arrives while the kana before it are being verified.
    let composition = client.input("neko", Want::BEST).unwrap();
    assert_eq!(composition.candidates[0].text, "猫");
    let pending = client.input("g", Want::BEST).unwrap();
    assert_eq!(pending.candidates[0].text, "猫g");
    assert_eq!(pending.revision, composition.revision.wrapping_add(1));

    // The verification is neither abandoned nor started again, and its
    // result is pushed for the reading as it is by then.
    let update = update_for(&client, pending.revision);
    assert_eq!(texts(&update)[..2], ["ネコg", "猫g"]);
    let after = status_after(&client, 1);
    assert_eq!((after.verified, after.abandoned), (1, 0), "{after:?}");

    // The same when the key completes a kana while the model is busy:
    // that is a new reading, and the old one's verification is dropped.
    let next = client.input("a", Want::BEST).unwrap();
    assert_eq!(next.reading, "ねこが");
    let update = update_for(&client, next.revision);
    // (The oracle has no opinion on this reading: the draft is confirmed.)
    assert_eq!(update.candidates[0].text, "猫が");
    let after = status_after(&client, 2);
    assert_eq!((after.verified, after.abandoned), (2, 0), "{after:?}");
}

fn a_reading_that_moved_on_is_abandoned() {
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "slow:400"));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);

    // Each key arrives while the previous reading is being verified.
    let began = Instant::now();
    let mut composition = None;
    for key in "neko".chars() {
        composition = Some(client.input(&key.to_string(), Want::BEST).unwrap());
        std::thread::sleep(Duration::from_millis(60));
    }
    let composition = composition.unwrap();
    let update = update_for(&client, composition.revision);
    let took = began.elapsed();
    assert_eq!(update.candidates[0].text, "ネコ");
    // Four readings at 400 ms a pass, were they all verified to the end;
    // the last one alone needs two passes.
    assert!(took < Duration::from_millis(4 * 400 + 800), "{took:?}");
    let after = status(&client);
    assert!(after.abandoned >= 1, "{after:?}");

    // No update for a composition that ended.
    client.input("sakana", Want::BEST).unwrap();
    client.cancel().unwrap();
    std::thread::sleep(Duration::from_millis(600));
    assert!(client.take_update().is_none());
}

/// After the inference process was lost by whatever `lose` does: typing
/// was never interrupted, and a new process verifies.
fn replaced_after(mode: &str, lose: impl FnOnce(&Client, &NeuralStatus)) {
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, mode));
    let client = listening_client(&fixture);
    let first = wait_for_state(&client, NeuralState::Ready);

    lose(&client, &first);
    client.cancel().unwrap();
    // The dictionary answers whatever state the lane is in.
    for _ in 0..20 {
        assert_eq!(typed(&client, "nekoga").candidates[0].text, "猫が");
        client.cancel().unwrap();
    }

    let mut second = status(&client);
    assert!(
        wait_for(WAIT, || {
            second = status(&client);
            second.state == NeuralState::Ready && second.starts >= 2
        }),
        "the lane did not come back: {second:?}"
    );
    assert_ne!(second.worker_pid, first.worker_pid);
    assert!(second.faults >= 1);
    assert!(reported(&fixture, |e| matches!(
        e,
        Event::NeuralStopped { .. }
    )));

    let composition = typed(&client, "neko");
    let update = update_for(&client, composition.revision);
    assert_eq!(update.candidates[0].text, "ネコ");
}

fn a_killed_inference_process_is_replaced() {
    replaced_after("normal", |_, status| kill(status.worker_pid));
}

fn a_crashing_inference_process_is_replaced() {
    replaced_after("crash-on:さかな", |client, _| {
        client.set_reading("さかな", Want::BEST).unwrap();
        // Until the process has been asked, and has died of it.
        assert!(wait_for(WAIT, || status(client).faults >= 1));
    });
}

fn a_hung_inference_process_is_killed_and_replaced() {
    let fixture = Fixture::new();
    let mut lane = lane(&fixture, "hang-on:さかな");
    lane.budget = Some(Duration::from_millis(100));
    lane.remote.grace = Duration::from_millis(200);
    let _host = host_with_lane(&fixture, lane);
    let client = listening_client(&fixture);
    let first = wait_for_state(&client, NeuralState::Ready);

    client.set_reading("さかな", Want::BEST).unwrap();
    // While the process hangs, and while it is replaced, the keys of
    // another frontend are answered as fast as ever.
    let other = fixture.client();
    let mut slowest = Duration::ZERO;
    let mut second = status(&client);
    assert!(
        wait_for(WAIT, || {
            let began = Instant::now();
            let composition = other.set_reading("ねこが", Want::BEST).unwrap();
            slowest = slowest.max(began.elapsed());
            assert_eq!(composition.candidates[0].text, "猫が");
            second = status(&client);
            second.state == NeuralState::Ready && second.starts >= 2
        }),
        "the lane did not come back: {second:?}"
    );
    assert!(slowest < Duration::from_secs(2), "{slowest:?}");
    assert_ne!(second.worker_pid, first.worker_pid);
    assert!(reported(&fixture, |e| matches!(
        e,
        Event::NeuralStopped {
            reason: "the inference process does not answer",
            ..
        }
    )));

    client.cancel().unwrap();
    let composition = typed(&client, "neko");
    let update = update_for(&client, composition.revision);
    assert_eq!(update.candidates[0].text, "ネコ");
}

fn a_process_that_never_starts_is_given_up() {
    let fixture = Fixture::new();
    let mut lane = lane(&fixture, "die");
    lane.max_failed_starts = 3;
    let _host = host_with_lane(&fixture, lane);
    let client = listening_client(&fixture);

    // The second and later attempts are made only when a key is pressed.
    let mut last = status(&client);
    assert!(
        wait_for(WAIT, || {
            assert_eq!(typed(&client, "neko").candidates[0].text, "猫");
            client.cancel().unwrap();
            last = status(&client);
            last.state == NeuralState::Failed
        }),
        "the lane was not given up: {last:?}"
    );
    assert_eq!(last.starts, 4, "one start and three more tries");
    assert_eq!(last.worker_pid, 0);
    assert!(!client.status().unwrap().late_updates_available);
    assert!(reported(&fixture, |e| matches!(
        e,
        Event::NeuralOff {
            state: NeuralState::Failed
        }
    )));
    // And that is the end of it.
    for _ in 0..5 {
        typed(&client, "neko");
        client.cancel().unwrap();
    }
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(status(&client).starts, 4);
}

/// Types with updates on until the lane is ready: a lane that is off for
/// want of a usable model looks again when a key is pressed.
fn type_until_ready(client: &Client) -> NeuralStatus {
    let mut last = status(client);
    assert!(
        wait_for(WAIT, || {
            typed(client, "ne");
            client.cancel().unwrap();
            last = status(client);
            last.state == NeuralState::Ready
        }),
        "the lane did not start: {last:?}"
    );
    last
}

fn without_a_model_the_host_converts_and_says_so() {
    let fixture = Fixture::new();
    let lane = lane(&fixture, "normal");
    std::fs::remove_file(model_path(&fixture)).unwrap();
    let _host = host_with_lane(&fixture, lane);
    let client = listening_client(&fixture);

    let off = wait_for_state(&client, NeuralState::NoModel);
    assert_eq!(
        off.starts, 0,
        "no process is started for a file that is not there"
    );
    let host_status = client.status().unwrap();
    assert_eq!(host_status.state, EngineState::Ready);
    assert!(!host_status.late_updates_available);
    assert!(reported(&fixture, |e| matches!(
        e,
        Event::NeuralOff {
            state: NeuralState::NoModel
        }
    )));

    // Typing works, and nothing but the dictionary's answer arrives.
    let composition = typed(&client, "neko");
    assert_eq!(composition.candidates[0].text, "猫");
    std::thread::sleep(Duration::from_millis(100));
    assert!(client.take_update().is_none());
    client.commit("猫").unwrap();
    assert_eq!(status(&client).starts, 0);

    // The model is installed while the host runs.
    std::fs::write(model_path(&fixture), MODEL).unwrap();
    type_until_ready(&client);
    assert!(client.status().unwrap().late_updates_available);
    let composition = typed(&client, "neko");
    assert_eq!(
        update_for(&client, composition.revision).candidates[0].text,
        "ネコ"
    );
    drop(client);

    // Whoever installs a model asks for the status next, and does not have
    // to type first or wait for the next look at the file.
    let fixture = Fixture::new();
    let mut patient = self::lane(&fixture, "normal");
    patient.recheck = Duration::from_secs(3600);
    std::fs::remove_file(model_path(&fixture)).unwrap();
    let _host = host_with_lane(&fixture, patient);
    let client = Client::connect(&fixture.endpoint, client_options()).unwrap();
    wait_for_state(&client, NeuralState::NoModel);
    std::fs::write(model_path(&fixture), MODEL).unwrap();
    wait_for_state(&client, NeuralState::Ready);
}

fn a_process_that_is_not_confined_is_refused_unless_allowed() {
    // One that says it could not be confined, and goes on: the host does
    // not use it.
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "claims-less"));
    let client = listening_client(&fixture);
    let off = wait_for_state(&client, NeuralState::NoSandbox);
    assert_eq!(off.starts, 1);
    assert_eq!(off.worker_pid, 0, "the process was ended");
    assert_eq!(typed(&client, "neko").candidates[0].text, "猫");
    drop(client);

    // One that could not be confined refuses to run, unless the host was
    // told by name that it may; then it runs, and the status says what it
    // lacks.
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "unconfined"));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::NoSandbox);
    drop(client);

    let fixture = Fixture::new();
    let mut allowed = lane(&fixture, "unconfined");
    allowed.allow_unconfined = true;
    let _host = host_with_lane(&fixture, allowed);
    let client = listening_client(&fixture);
    let ready = wait_for_state(&client, NeuralState::Ready);
    assert_eq!(
        ready.restrictions,
        expected_restrictions() & !restriction::SOCKETS
    );
}

fn a_file_that_is_not_the_model_is_refused() {
    let fixture = Fixture::new();
    let lane = lane(&fixture, "normal");
    std::fs::write(model_path(&fixture), b"something else entirely").unwrap();
    let _host = host_with_lane(&fixture, lane);
    let client = listening_client(&fixture);

    let off = wait_for_state(&client, NeuralState::WrongModel);
    assert_eq!(
        off.starts, 1,
        "the inference process is what checks the file"
    );
    assert_eq!(off.worker_pid, 0);
    assert!(!client.status().unwrap().late_updates_available);

    // The same wrong file is not tried again, however much is typed.
    for _ in 0..10 {
        assert_eq!(typed(&client, "neko").candidates[0].text, "猫");
        client.cancel().unwrap();
        std::thread::sleep(Duration::from_millis(15));
    }
    let still = status(&client);
    assert_eq!((still.state, still.starts), (NeuralState::WrongModel, 1));

    // The right file is.
    std::fs::write(model_path(&fixture), MODEL).unwrap();
    assert_eq!(type_until_ready(&client).starts, 2);
}

fn without_an_inference_program_the_host_converts_and_says_so() {
    // No such program.
    let fixture = Fixture::new();
    let mut missing = lane(&fixture, "normal");
    missing.program = fixture.dir.join("no-such-program");
    let host = host_with_lane(&fixture, missing);
    let client = listening_client(&fixture);
    let off = wait_for_state(&client, NeuralState::NoRuntime);
    assert_eq!(off.starts, 0);
    assert!(!client.status().unwrap().late_updates_available);
    assert_eq!(typed(&client, "neko").candidates[0].text, "猫");
    drop(client);
    host.shutdown();

    // A program that was built without a model runtime.
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "no-runtime"));
    let client = listening_client(&fixture);
    let off = wait_for_state(&client, NeuralState::NoRuntime);
    assert_eq!(off.starts, 1);
    assert_eq!(typed(&client, "neko").candidates[0].text, "猫");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(status(&client).starts, 1, "it is not asked again");
    drop(client);

    // A program built for a newer processor than this one says so
    // instead of crashing.
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "old-processor"));
    let client = listening_client(&fixture);
    let off = wait_for_state(&client, NeuralState::OldProcessor);
    assert_eq!((off.starts, off.faults), (1, 0));
    assert!(!client.status().unwrap().late_updates_available);
    assert_eq!(typed(&client, "neko").candidates[0].text, "猫");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(status(&client).starts, 1, "it is not asked again");
}

fn a_slow_start_rests_the_lane_until_a_verification_fits() {
    // The stand-in says that its pass at start-up took 30 s, far over the
    // time a verification gets; it answers in time after that. A machine
    // that is busy while the user signs in looks the same.
    let fixture = Fixture::new();
    let mut lane = lane(&fixture, "too-slow");
    lane.pause = Duration::from_millis(300);
    lane.max_pause = Duration::from_secs(10);
    let _host = host_with_lane(&fixture, lane);
    let client = listening_client(&fixture);
    let resting = wait_for_state(&client, NeuralState::Paused);
    assert_eq!(
        resting.warm_micros, 30_000_000,
        "what was measured is reported"
    );
    assert_ne!(resting.worker_pid, 0, "the process stays");
    assert!(reported(&fixture, |e| matches!(
        e,
        Event::NeuralPaused { millis: 300 }
    )));
    // Not off: frontends keep asking for updates.
    assert!(client.status().unwrap().late_updates_available);

    // While it rests the dictionary answers alone.
    assert_eq!(typed(&client, "neko").candidates[0].text, "猫");
    std::thread::sleep(Duration::from_millis(100));
    assert!(client.take_update().is_none());

    // After the rest the next key is verified, by the same process, and
    // the lane is ready again: nothing has to be measured again.
    std::thread::sleep(Duration::from_millis(300));
    client.cancel().unwrap();
    let composition = typed(&client, "neko");
    let update = update_for(&client, composition.revision);
    assert_eq!(texts(&update)[0], "ネコ");
    let after = wait_for_state(&client, NeuralState::Ready);
    assert_eq!(after.worker_pid, resting.worker_pid);
    assert_eq!((after.starts, after.faults), (1, 0));
}

fn verifications_that_run_out_of_time_make_the_lane_rest() {
    let fixture = Fixture::new();
    let mut lane = lane(&fixture, "slow:2000");
    lane.budget = Some(Duration::from_millis(40));
    lane.slow_after = 2;
    lane.pause = Duration::from_millis(300);
    lane.max_pause = Duration::from_millis(600);
    let _host = host_with_lane(&fixture, lane);
    let client = listening_client(&fixture);
    let ready = wait_for_state(&client, NeuralState::Ready);

    // Two readings in a row that the model does not finish in time.
    for (n, reading) in ["ね", "ねこ"].into_iter().enumerate() {
        let began = Instant::now();
        client.set_reading(reading, Want::BEST).unwrap();
        let mut last = status(&client);
        assert!(
            wait_for(WAIT, || {
                last = status(&client);
                last.timeouts as usize > n
            }),
            "{last:?}"
        );
        // Bounded in time: given up well before the model would be done.
        assert!(
            began.elapsed() < Duration::from_millis(1500),
            "{:?}",
            began.elapsed()
        );
    }
    let resting = wait_for_state(&client, NeuralState::Paused);
    assert_eq!(resting.worker_pid, ready.worker_pid, "the process is kept");
    assert!(reported(&fixture, |e| matches!(
        e,
        Event::NeuralPaused { millis: 300 }
    )));
    assert!(client.take_update().is_none());
    assert!(client.status().unwrap().late_updates_available);

    // While it rests nothing is verified; the dictionary answers.
    let before = status(&client).timeouts;
    assert_eq!(
        client.set_reading("ねこが", Want::BEST).unwrap().candidates[0].text,
        "猫が"
    );
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(status(&client).timeouts, before);

    // After the rest, the next key starts it again. It is a trial: one
    // more verification out of time, and the lane rests again at once,
    // twice as long (up to the longest rest).
    std::thread::sleep(Duration::from_millis(300));
    client.set_reading("ねこ", Want::BEST).unwrap();
    assert!(wait_for(WAIT, || reported(&fixture, |e| matches!(
        e,
        Event::NeuralResumed
    ))));
    assert!(wait_for(WAIT, || status(&client).timeouts > before));
    wait_for_state(&client, NeuralState::Paused);
    assert!(wait_for(WAIT, || reported(&fixture, |e| matches!(
        e,
        Event::NeuralPaused { millis: 600 }
    ))));
}

fn secure_input_sends_nothing_to_the_inference_process() {
    let fixture = Fixture::new();
    // An inference process that dies the moment it is asked about `さかな`:
    // if it lives, it was not asked.
    let _host = host_with_lane(&fixture, lane(&fixture, "crash-on:さかな"));
    let client = listening_client(&fixture);
    let ready = wait_for_state(&client, NeuralState::Ready);

    client.set_secure_input(true).unwrap();
    let composition = typed(&client, "sakana");
    assert_eq!(composition.candidates[0].text, "魚");
    assert_eq!(
        client.candidates(Want::BEST, "").unwrap().candidates[0].text,
        "魚"
    );
    std::thread::sleep(Duration::from_millis(300));
    let after = status(&client);
    assert_eq!(after.state, NeuralState::Ready);
    assert_eq!(after.worker_pid, ready.worker_pid);
    assert_eq!((after.starts, after.faults), (1, 0));
    assert_eq!(
        (after.verified, after.abandoned),
        (0, 0),
        "nothing was even started"
    );
    assert!(client.take_update().is_none());

    // Switching secure input on in the middle of a composition stops what
    // was being verified for it.
    client.cancel().unwrap();
    client.set_secure_input(false).unwrap();
    let composition = typed(&client, "neko");
    update_for(&client, composition.revision);
    client.set_secure_input(true).unwrap();
    client.input("ga", Want::BEST).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(client.take_update().is_none());
    assert_eq!(
        client.candidates(Want::BEST, "").unwrap().candidates[0].text,
        "猫が",
        "nor is an earlier verified text offered"
    );
    client.cancel().unwrap();

    // The probe works: outside secure input the same reading reaches the
    // process, which dies of it.
    client.set_secure_input(false).unwrap();
    typed(&client, "sakana");
    let mut last = status(&client);
    assert!(
        wait_for(WAIT, || {
            last = status(&client);
            last.faults >= 1
        }),
        "{last:?}"
    );
}

/// Options of a host that keeps user data in the fixture's directory.
fn learning_host(fixture: &Fixture, lane: NeuralOptions) -> Host {
    let mut options = fixture.options();
    options.user_data.dir = Some(fixture.dir.join("user"));
    options.user_data.save_interval = Duration::from_millis(20);
    options.neural = Some(lane);
    fixture.host_with(options)
}

/// Types ねこ, waits for the lane's ネコ and chooses `text` over it from the
/// list.
fn choose_over_the_lane(client: &Client, text: &str) {
    let composition = typed(client, "neko");
    assert_eq!(
        update_for(client, composition.revision).candidates[0].text,
        "ネコ"
    );
    std::thread::sleep(Duration::from_millis(60));
    client.commit_chosen(text, Chosen::List).unwrap();
}

fn a_correction_of_the_verified_text_is_learned() {
    let fixture = Fixture::new();
    let _host = learning_host(&fixture, lane(&fixture, "normal"));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);

    // The lane changes 猫 to ネコ, and the frontend has had that for a
    // while when the user chooses 猫 after all. Once is learned, and the
    // lane does not bring ネコ back: the model still wants it, but the
    // user chose away from it.
    choose_over_the_lane(&client, "猫");
    assert!(client.user_data().unwrap().lessons > 0);
    let composition = typed(&client, "neko");
    assert_eq!(composition.candidates[0].text, "猫");
    let update = update_for(&client, composition.revision);
    assert_eq!(texts(&update)[..2], ["猫", "ネコ"]);
    client.cancel().unwrap();

    // A commit of the verified text itself is a commit of what was shown:
    // it teaches nothing, and the dictionary lane keeps its own first
    // choice, which the lane changes again.
    client.clear_learning().unwrap();
    let composition = typed(&client, "neko");
    assert_eq!(composition.candidates[0].text, "猫");
    assert_eq!(
        update_for(&client, composition.revision).candidates[0].text,
        "ネコ"
    );
    std::thread::sleep(Duration::from_millis(60));
    client.commit("ネコ").unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    let composition = typed(&client, "neko");
    assert_eq!(composition.candidates[0].text, "猫");
    assert_eq!(
        update_for(&client, composition.revision).candidates[0].text,
        "ネコ"
    );
    client.cancel().unwrap();
}

/// The settings program forgets what the user taught (protocol 9), on a
/// connection of its own: the typing connection's lane, which was held
/// back by the lesson and has verified this reading before, goes by the
/// model again from its next key.
fn a_lesson_forgotten_in_the_settings_no_longer_holds_the_lane_back() {
    let fixture = Fixture::new();
    let _host = learning_host(&fixture, lane(&fixture, "normal"));
    let client = listening_client(&fixture);
    let settings = fixture.client();
    wait_for_state(&client, NeuralState::Ready);

    choose_over_the_lane(&client, "猫");
    let composition = typed(&client, "neko");
    let update = update_for(&client, composition.revision);
    assert_eq!(texts(&update)[..2], ["猫", "ネコ"], "held back");
    client.cancel().unwrap();

    let taught = settings.lessons(LessonKind::Spellings, "ねこ").unwrap();
    assert!(!taught.is_empty());
    for lesson in &taught {
        assert_eq!(
            settings
                .forget_lesson(&lesson.reading, &lesson.surface)
                .unwrap(),
            1
        );
    }
    assert!(
        settings
            .lessons(LessonKind::Spellings, "")
            .unwrap()
            .is_empty()
    );

    let composition = typed(&client, "neko");
    let update = update_for(&client, composition.revision);
    assert_eq!(update.candidates[0].text, "ネコ", "{:?}", texts(&update));
    client.cancel().unwrap();
}

fn a_commit_as_soon_as_the_update_arrives_is_a_correction_too() {
    // A frontend that shows an update the moment it has it, and a user (or
    // a benchmark) that commits at once: the host has to have the verified
    // conversion down as told by the time the update can be answered, not
    // some time after it was written.
    let fixture = Fixture::new();
    let mut lane = lane(&fixture, "normal");
    lane.shown_after = Duration::ZERO;
    let _host = learning_host(&fixture, lane);
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);

    // One choice holds the lane back, and only if it was taken as a
    // correction of ネコ.
    for round in 0..40 {
        client.clear_learning().unwrap();
        let composition = typed(&client, "neko");
        assert_eq!(
            update_for(&client, composition.revision).candidates[0].text,
            "ネコ"
        );
        client.commit_chosen("猫", Chosen::List).unwrap();

        let composition = typed(&client, "neko");
        let update = update_for(&client, composition.revision);
        assert_eq!(
            texts(&update)[..2],
            ["猫", "ネコ"],
            "round {round}: the commit was not taken as a correction of ネコ"
        );
        client.cancel().unwrap();
    }
}

fn verification_does_not_undo_what_the_user_taught() {
    // The user prefers 肴 and has chosen it twice, the second time over
    // the model's 魚. Returns what the lane shows after each choice.
    let teach = |client: &Client| {
        client.set_reading("さかな", Want::BEST).unwrap();
        client.commit_chosen("肴", Chosen::List).unwrap();
        // In one request: the oracle agrees with every draft it has no
        // opinion about, and what it agreed with for `さ` and `さか` would
        // be carried into this reading. That is the loop's business
        // (tested in `tsubame-neural`), not what this test is about.
        let typed = || {
            let composition = client.input("sakana", Want::BEST).unwrap();
            assert_eq!(
                composition.candidates[0].text, "肴",
                "the dictionary lane learned"
            );
            update_for(client, composition.revision)
        };
        let once = typed();
        std::thread::sleep(Duration::from_millis(60));
        client.commit_chosen("肴", Chosen::List).unwrap();
        (once, typed())
    };

    let fixture = Fixture::new();
    let host = learning_host(&fixture, lane(&fixture, "normal"));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);
    // Chosen once, the model may not bring 魚 back (the user replaced it);
    // twice, it does not change 肴 either.
    let (once, twice) = teach(&client);
    assert_eq!(texts(&once)[..2], ["肴", "魚"], "chosen once");
    assert_eq!(texts(&twice)[..2], ["肴", "魚"], "the lane leaves it alone");
    drop(client);
    host.shutdown();

    // The control: without the guard the same model does undo it, so the
    // above is the guard's doing.
    let fixture = Fixture::new();
    let mut unguarded = lane(&fixture, "normal");
    unguarded.verify.taught_margin = unguarded.verify.min_margin;
    unguarded.verify.refuse_corrected = false;
    let _host = learning_host(&fixture, unguarded);
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);
    let (once, twice) = teach(&client);
    assert_eq!(texts(&once)[..2], ["魚", "肴"]);
    assert_eq!(texts(&twice)[..2], ["魚", "肴"]);
}

/// The state machine of the frontends ("Space to convert"), typing through
/// a host with the lane. Its rule: a pushed update replaces a conversion
/// the user has not worked on, an update that arrived while they were
/// still typing is used from the start, and nothing the user chose is
/// replaced. The frontend's own tests pin that against the host's stub;
/// this pins it against what the lane sends.
struct Typist {
    machine: Machine,
    engine: HostEngine,
    document: String,
}

impl Typist {
    fn new(fixture: &Fixture) -> Typist {
        let mut options = LinkOptions::new(fixture.endpoint.clone());
        options.client = InlineOptions {
            call_timeout: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(20),
        };
        options.probation_timeout = Duration::from_secs(20);
        options.settings = vec![HostEngine::update_setting()];
        let mut typist = Typist {
            machine: Machine::new(true),
            engine: HostEngine::new(options),
            document: String::new(),
        };
        typist.machine.enter(Policy::Normal, &mut typist.engine);
        assert!(typist.machine.engine_available());
        typist
    }

    fn key(&mut self, key: Key) {
        let out = self
            .machine
            .key_down(&KeyEvent::plain(key), &mut self.engine);
        assert!(out.eaten, "{key:?} was not the frontend's");
        if let Some(text) = &out.commit {
            self.document.push_str(text);
        }
        self.machine.key_up(&mut self.engine);
    }

    fn type_keys(&mut self, keys: &str) {
        for c in keys.chars() {
            self.key(Key::Char(c));
        }
    }

    /// Escape, until nothing is being composed.
    fn discard(&mut self) {
        for _ in 0..4 {
            if self.machine.preedit().is_some() {
                self.key(Key::Escape);
            }
        }
        assert_eq!(self.shown(), "");
    }

    fn shown(&self) -> String {
        self.machine
            .preedit()
            .map(|preedit| preedit.text())
            .unwrap_or_default()
    }

    /// Polls as a frontend's timer does, until the display changes.
    fn changes_within(&mut self, patience: Duration) -> bool {
        let deadline = Instant::now() + patience;
        loop {
            if self.machine.poll(&mut self.engine).changed {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// A learning file holding `lessons` (lines without their newline), in
/// `version` 1 (as builds from before TSU-94 wrote it, without the count of
/// choices) or 3.
fn learning_file(version: u8, lessons: &[&str]) -> String {
    let mut text = format!("#tsubame-learning\t{version}\n#clock\t1\n");
    for lesson in lessons {
        text.push_str(lesson);
        text.push('\n');
    }
    // The end marker's checksum: FNV-1a over everything before it.
    let mut checksum: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in text.as_bytes() {
        checksum ^= u64::from(b);
        checksum = checksum.wrapping_mul(0x0000_0100_0000_01b3);
    }
    text.push_str(&format!("#end\t{}\t{checksum:016x}\n", lessons.len()));
    text
}

/// A lesson for one kana, from a learning file written before TSU-94: `っ`
/// spelled `ッ` preferred, or `っ` itself passed over, as a commit that
/// went through the kana one by one could leave. The dictionary lane then
/// writes `いらッしゃいますか`. Before TSU-94 every lesson held against the
/// model, so the lane left it so; such a file counts no choice, and the
/// lane corrects it. The same lesson chosen by the user still holds. A
/// commit of what the lane wrote cancels the old lesson, which was never a
/// choice, and the dictionary lane writes it right from then on; the
/// user's lesson stays. Typed with live conversion, the same.
fn an_old_lesson_for_one_kana_does_not_hold_the_lane_back() {
    const READING: &str = "どなたかいらっしゃいますか";
    const WRONG: &str = "どなたかいらッしゃいますか";
    for (old, chosen) in [
        ("っ\tッ\t-6000\t1\t-", "っ\tッ\t-6000\t1\t-\t-\t2"),
        ("っ\tっ\t6000\t1\t-", "っ\tっ\t6000\t1\t-\t-\t1"),
    ] {
        for (file, lane_shows) in [
            (learning_file(1, &[old]), READING),
            (learning_file(3, &[chosen]), WRONG),
        ] {
            let fixture = Fixture::new();
            // っ as a word of its own, in hiragana and in katakana.
            common::build_dictionary_with(
                &fixture.dictionary,
                "っ\t1\t1\t400\tっ\nっ\t1\t1\t2400\tッ\n",
            );
            let dir = fixture.dir.join("user");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("learning.tsv"), &file).unwrap();
            let host = learning_host(&fixture, lane(&fixture, "normal"));
            let client = listening_client(&fixture);
            wait_for_state(&client, NeuralState::Ready);
            assert_eq!(client.user_data().unwrap().lessons, 1, "{file}");

            let composition = typed(&client, "donatakairassyaimasuka");
            assert_eq!(composition.candidates[0].text, WRONG, "{file}");
            let update = update_for(&client, composition.revision);
            assert_eq!(update.candidates[0].text, lane_shows, "{file}");

            // Committed as the lane showed it: nothing is taught, and the
            // lesson goes if it was not the user's choice.
            std::thread::sleep(Duration::from_millis(60));
            client.commit(lane_shows).unwrap();
            let left = if lane_shows == READING { 0 } else { 1 };
            assert_eq!(client.user_data().unwrap().lessons, left, "{file}");
            let composition = typed(&client, "donatakairassyaimasuka");
            assert_eq!(composition.candidates[0].text, lane_shows, "{file}");
            client.cancel().unwrap();
            drop(client);
            host.shutdown();
        }

        // Live conversion: the display the model wrote, committed as it is.
        let fixture = Fixture::new();
        common::build_dictionary_with(
            &fixture.dictionary,
            "っ\t1\t1\t400\tっ\nっ\t1\t1\t2400\tッ\n",
        );
        let dir = fixture.dir.join("user");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("learning.tsv"), learning_file(1, &[old])).unwrap();
        let host = learning_host(&fixture, lane(&fixture, "normal"));
        let client = fixture.client();
        wait_for_state(&client, NeuralState::Ready);
        client.set_setting("live", "on").unwrap();
        client
            .set_setting("live.policy", "steady,burst=off,pause=300,patience=5000")
            .unwrap();
        for key in "donatakairassyaimasuka".chars() {
            client.edit(Edit::Insert(key.to_string())).unwrap();
        }
        pushed_display(&client, |display| display.text() == READING);
        assert_eq!(client.user_data().unwrap().lessons, 1);
        client.commit(READING).unwrap();
        assert_eq!(client.user_data().unwrap().lessons, 0, "{old}");
        drop(client);
        host.shutdown();
    }
}

/// The digits for a number that the reading spells come from the session's
/// search (`tsubame_core::rewrite`), not from an admission by the lane, so
/// they are there on the host's lattice as on the verifier's own; and the
/// loop's two guards hold on both. The same model in one process is the
/// reference.
fn numbers_in_digits_are_verified_as_in_one_process() {
    let fixture = Fixture::new();
    let _host = learning_host(&fixture, lane(&fixture, "normal"));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);
    let mut verifier = Verifier::new(
        fixture.core_dictionary(),
        oracle(),
        VerifyOptions::default(),
    );
    let mut in_one_process = |reading: &str| {
        verifier.reset();
        let verified = verifier.verify(&VerifyRequest {
            reading: reading.to_string(),
            ..VerifyRequest::default()
        });
        (verified.text().to_string(), verified.admitted.len())
    };

    // A number where a word begins: the model gets its digit.
    let composition = typed(&client, "nekogago");
    assert_eq!(composition.candidates[0].text, "猫が五");
    let update = update_for(&client, composition.revision);
    assert_eq!(texts(&update)[..2], ["猫が5", "猫が五"]);
    assert_eq!(in_one_process("ねこがご"), ("猫が5".to_string(), 0));
    let words: Vec<(&str, &str)> = update.candidates[0]
        .segments
        .iter()
        .map(|s| (s.reading.as_str(), s.surface.as_str()))
        .collect();
    assert_eq!(words, [("ねこ", "猫"), ("が", "が"), ("ご", "5")]);
    // The list a frontend asks for has it first too, and it can be
    // committed like any candidate.
    let list = client.candidates(Want::top(3), "").unwrap();
    assert_eq!(list.candidates[0].text, "猫が5");
    // The digit is the lane's, not the dictionary lane's: the number is no
    // word of the connection's lattice, where every search could use it. A
    // key that is not a kana yet shows what that lattice gives by itself
    // after the verified conversion.
    let pending = client.input("g", Want::top(3)).unwrap();
    let got: Vec<&str> = pending.candidates.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(got[..2], ["猫が5g", "猫が五g"]);
    client.backspace(Want::BEST).unwrap();

    // Committed as it was shown, it teaches what it teaches in one process:
    // nothing. The dictionary lane still says 五, and the lane writes the
    // digit again.
    let user = tsubame_core::UserData::new(fixture.core_dictionary());
    let mut session = tsubame_core::Session::with_user_data(std::sync::Arc::clone(&user));
    let mut commit_in_one_process = |text: &str, shown: &str| {
        session.set_reading("ねこがご");
        session.commit_shown(text, Some(shown));
        session.set_reading("ねこがご");
        session.best().unwrap().text
    };
    client.commit("猫が5").unwrap();
    assert_eq!(commit_in_one_process("猫が5", "猫が5"), "猫が五");
    assert_eq!(user.lesson_count(), 0);
    assert_eq!(client.user_data().unwrap().lessons, 0);
    let composition = typed(&client, "nekogago");
    assert_eq!(composition.candidates[0].text, "猫が五");
    let update = update_for(&client, composition.revision);
    assert_eq!(update.candidates[0].text, "猫が5");

    // Shown the digit and choosing the kanji is a correction like any
    // other: the dictionary lane follows. Chosen once, the lane may write
    // the digit again: the digit is the search's, not a word with a
    // lesson to refuse it, so only the kanji's lesson can hold, and it
    // does once it is chosen twice.
    for (round, lane) in [(1, "猫が5"), (2, "猫が五")] {
        std::thread::sleep(Duration::from_millis(60));
        client.commit_chosen("猫が五", Chosen::List).unwrap();
        assert_eq!(commit_in_one_process("猫が五", "猫が5"), "猫が五");
        let composition = typed(&client, "nekogago");
        assert_eq!(composition.candidates[0].text, "猫が五");
        let update = update_for(&client, composition.revision);
        assert_eq!(update.candidates[0].text, lane, "after {round}");
    }
    client.cancel().unwrap();

    // A number cut out of the middle of a word of the draft: refused, with
    // the model in the host as with the model here.
    let composition = typed(&client, "nihongo");
    assert_eq!(composition.candidates[0].text, "日本語");
    let update = update_for(&client, composition.revision);
    assert_eq!(update.candidates[0].text, "日本語");
    assert_eq!(in_one_process("にほんご"), ("日本語".to_string(), 0));
    client.cancel().unwrap();

    // A host told to verify with dictionary words only offers no such
    // number to the model, as a verifier with that option does not.
    drop(client);
    drop(_host);
    let fixture = Fixture::new();
    let mut lane = lane(&fixture, "normal");
    lane.verify.admission.numbers = false;
    let _host = host_with_lane(&fixture, lane.clone());
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);
    let composition = typed(&client, "nekogago");
    let update = update_for(&client, composition.revision);
    assert_eq!(update.candidates[0].text, "猫が五");
    let mut verifier = Verifier::new(fixture.core_dictionary(), oracle(), lane.verify);
    let verified = verifier.verify(&VerifyRequest {
        reading: "ねこがご".to_string(),
        ..VerifyRequest::default()
    });
    assert_eq!(verified.text(), "猫が五");
}

fn a_frontend_takes_what_the_lane_pushes_by_its_own_rule() {
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "slow:300"));
    let observer = fixture.client();
    wait_for_state(&observer, NeuralState::Ready);
    let mut typist = Typist::new(&fixture);

    // Space at once: the dictionary's conversion is shown, and the
    // verified one replaces it when it arrives, without a request.
    typist.type_keys("neko");
    typist.key(Key::Space);
    if typist.shown() == "猫" {
        assert!(typist.machine.wants_poll());
        assert!(typist.changes_within(WAIT), "no update was taken");
    }
    assert_eq!(typist.shown(), "ネコ");
    assert_eq!(typist.machine.stats().updates_applied, 1);
    assert!(
        !typist.machine.wants_poll(),
        "the lane's update is the last for its reading"
    );
    // What was shown before is the next candidate, as with any update.
    typist.key(Key::Space);
    assert_eq!(typist.shown(), "猫");
    typist.discard();

    // Verified while the user was still typing: there from the start.
    let before = status(&observer).verified;
    typist.type_keys("neko");
    assert!(
        wait_for(WAIT, || status(&observer).verified > before),
        "the reading was not verified"
    );
    // The update is on its way to the frontend, which is not looking yet.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(typist.shown(), "ねこ", "nothing is replaced while typing");
    typist.key(Key::Space);
    assert_eq!(typist.shown(), "ネコ");
    assert_eq!(typist.machine.stats().updates_applied, 2);
    typist.discard();

    // The user chose before the model was done: their choice stays.
    typist.type_keys("neko");
    typist.key(Key::Space);
    if typist.shown() == "猫" {
        typist.key(Key::Down);
        typist.key(Key::Down);
        let chosen = typist.shown();
        assert!(!typist.changes_within(Duration::from_millis(900)));
        assert_eq!(typist.shown(), chosen);
        assert_eq!(typist.machine.stats().updates_applied, 2);
        typist.key(Key::Enter);
        assert_eq!(typist.document, chosen);
    }

    // A reading the model agrees with: the update says so, and the
    // frontend has nothing to change.
    typist.type_keys("taberu");
    typist.key(Key::Space);
    let shown = typist.shown();
    assert!(!typist.changes_within(Duration::from_millis(900)));
    assert_eq!(typist.shown(), shown);
}

fn stopping_the_host_ends_the_inference_process() {
    let fixture = Fixture::new();
    let host = host_with_lane(&fixture, lane(&fixture, "hang-on:さかな"));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);
    // In the middle of a request that will never be answered.
    client.set_reading("さかな", Want::BEST).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let began = Instant::now();
    drop(client);
    host.shutdown();
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    assert!(!reported(&fixture, |e| matches!(
        e,
        Event::NeuralStopped { .. }
    )));
}

/// Waits for a pushed display that satisfies `wanted`.
fn pushed_display(client: &Client, wanted: impl Fn(&Display) -> bool) -> Display {
    let mut found = None;
    assert!(
        wait_for(WAIT, || {
            while let Some(display) = client.take_display() {
                if wanted(&display) {
                    found = Some(display);
                }
            }
            found.is_some()
        }),
        "no such display was pushed"
    );
    found.unwrap()
}

fn a_live_composition_shows_what_the_model_read() {
    let fixture = Fixture::new();
    // Live conversion is a setting of the user's: a host with user data.
    let _host = learning_host(&fixture, lane(&fixture, "normal"));
    // A live frontend does not ask for late updates: the policy orders
    // verifications.
    let client = fixture.client();
    wait_for_state(&client, NeuralState::Ready);
    client.set_setting("live", "on").unwrap();
    client
        .set_setting("live.policy", "steady,burst=off,pause=300,patience=5000")
        .unwrap();
    // What is committed below must not change what the dictionary says.
    client.set_learning(false).unwrap();

    // ねこ is the word at the caret: kana while typing. When the user
    // pauses it converts, and it waits for the model, which reads ネコ.
    let mut display = None;
    for key in ["n", "e", "k", "o"] {
        display = Some(client.edit(Edit::Insert(key.to_string())).unwrap());
    }
    let display = display.unwrap();
    assert!(display.live);
    assert_eq!(display.text(), "ねこ");
    assert!(display.more);
    let shown = pushed_display(&client, |display| display.text() == "ネコ");
    assert_eq!(shown.pieces[0].state, PieceState::Verified);
    // One verification per kana typed (ね, ねこ), or fewer if one waited
    // while the other ran and was replaced.
    // (The lane counts a delivery after making it.)
    status_after(&client, 1);
    std::thread::sleep(Duration::from_millis(200));
    let verified = status(&client).verified;
    // The answer was measured for the timing of the next composition.
    assert!(client.live_status().unwrap().answers >= 1);
    // A commit of what was shown: the model's reading, nothing to correct.
    client.commit("ネコ").unwrap();

    // In secure input the policy does not wait for the model and asks it
    // nothing: the dictionary's draft shows after the pause.
    client.configure(Setting::SecureInput(true)).unwrap();
    for key in ["n", "e", "k", "o"] {
        client.edit(Edit::Insert(key.to_string())).unwrap();
    }
    let shown = pushed_display(&client, |display| display.text() != "ねこ");
    assert_eq!(shown.text(), "猫");
    assert_eq!(shown.pieces[0].state, PieceState::Draft);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(status(&client).verified, verified);

    // Private mode is secure input for every connection: switched on from
    // another one (the settings window), it holds for this one as well.
    client.cancel().unwrap();
    client.configure(Setting::SecureInput(false)).unwrap();
    let settings = fixture.client();
    settings.set_setting("private", "on").unwrap();
    let before = status(&client);
    for key in ["n", "e", "k", "o"] {
        client.edit(Edit::Insert(key.to_string())).unwrap();
    }
    let shown = pushed_display(&client, |display| display.text() != "ねこ");
    assert_eq!(shown.text(), "猫");
    assert_eq!(shown.pieces[0].state, PieceState::Draft);
    std::thread::sleep(Duration::from_millis(200));
    let after = status(&client);
    assert_eq!(
        (after.verified, after.abandoned, after.timeouts),
        (before.verified, before.abandoned, before.timeouts),
        "the model was asked nothing"
    );
    settings.set_setting("private", "off").unwrap();
}

/// In a live composition, a commit of what was displayed teaches nothing,
/// whoever made it: here the model's ネコ, which the dictionary does not
/// put first. So does a commit of the display a push has just replaced,
/// which the frontend may not have drawn yet. A commit of anything else is
/// learned.
fn a_live_commit_of_what_was_displayed_teaches_nothing() {
    let fixture = Fixture::new();
    let _host = learning_host(&fixture, lane(&fixture, "normal"));
    let client = fixture.client();
    wait_for_state(&client, NeuralState::Ready);
    client.set_setting("live", "on").unwrap();
    client
        .set_setting("live.policy", "steady,burst=off,pause=300,patience=5000")
        .unwrap();
    let neko = |client: &Client| {
        let mut display = None;
        for key in ["n", "e", "k", "o"] {
            display = Some(client.edit(Edit::Insert(key.to_string())).unwrap());
        }
        let display = display.unwrap();
        assert_eq!(display.text(), "ねこ");
        pushed_display(client, |display| display.text() == "ネコ");
    };
    let lessons = || client.user_data().unwrap().lessons;

    // The model's reading, displayed and committed as it was.
    neko(&client);
    client.commit("ネコ").unwrap();
    assert_eq!(lessons(), 0);

    // The kana the push replaced, committed at once: the frontend may
    // still have shown it.
    neko(&client);
    client.commit("ねこ").unwrap();
    assert_eq!(lessons(), 0);

    // The same kana a while after the push is a choice over ネコ.
    neko(&client);
    std::thread::sleep(Duration::from_millis(700));
    client.commit("ねこ").unwrap();
    assert!(lessons() > 0);

    // So is the kana chosen at once, from the candidates or with F6: the
    // frontend says the user chose it, which is never accepting what was
    // shown.
    for how in [Chosen::List, Chosen::Key] {
        client.clear_learning().unwrap();
        neko(&client);
        client.commit_chosen("ねこ", how).unwrap();
        assert!(lessons() > 0, "{how:?}");
    }

    // And so is a correction of the model's reading.
    client.clear_learning().unwrap();
    neko(&client);
    client.commit("猫").unwrap();
    assert!(lessons() > 0);
}

/// A user who never chose has live conversion (the default, `steady`): the
/// word typed waits for the model once the user pauses. Private mode keeps
/// its rule: the policy runs, and the model is asked nothing.
fn live_conversion_by_default_asks_the_model_but_not_in_private_mode() {
    let fixture = Fixture::new();
    let _host = learning_host(&fixture, lane(&fixture, "normal"));
    let client = fixture.client();
    wait_for_state(&client, NeuralState::Ready);
    client.set_learning(false).unwrap();
    let live = client.setting("live").unwrap();
    assert_eq!((live.value.as_str(), live.user_set), ("on", false));

    let before = status(&client);
    for key in ["n", "e", "k", "o"] {
        let display = client.edit(Edit::Insert(key.to_string())).unwrap();
        assert!(display.live);
    }
    let shown = pushed_display(&client, |display| display.text() == "ネコ");
    assert_eq!(shown.pieces[0].state, PieceState::Verified);
    status_after(&client, before.verified + 1);
    client.commit("ネコ").unwrap();

    let settings = fixture.client();
    settings.set_setting("private", "on").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let before = status(&client);
    for key in ["n", "e", "k", "o"] {
        let display = client.edit(Edit::Insert(key.to_string())).unwrap();
        assert!(display.live);
    }
    let shown = pushed_display(&client, |display| display.text() != "ねこ");
    assert_eq!(shown.text(), "猫");
    assert_eq!(shown.pieces[0].state, PieceState::Draft);
    std::thread::sleep(Duration::from_millis(200));
    let after = status(&client);
    assert_eq!(
        (after.verified, after.abandoned, after.timeouts),
        (before.verified, before.abandoned, before.timeouts),
        "the model was asked nothing"
    );
    settings.set_setting("private", "off").unwrap();
}

/// No model installed (every build until the installer bundles one): a
/// user who never chose has live conversion from the dictionary alone. The
/// policy waits for nothing, no inference process is started, and what
/// shows is the dictionary's conversion, a draft.
fn live_conversion_by_default_without_a_model_shows_the_dictionary() {
    let fixture = Fixture::new();
    let lane = lane(&fixture, "normal");
    std::fs::remove_file(model_path(&fixture)).unwrap();
    let _host = learning_host(&fixture, lane);
    let client = fixture.client();
    wait_for_state(&client, NeuralState::NoModel);
    let live = client.live_status().unwrap();
    assert!(live.enabled);
    assert_eq!(live.policy, "steady");
    assert_eq!(live.patience_millis, 0);

    for key in ["n", "e", "k", "o"] {
        let display = client.edit(Edit::Insert(key.to_string())).unwrap();
        assert!(display.live);
    }
    let shown = pushed_display(&client, |display| display.text() != "ねこ");
    assert_eq!(shown.text(), "猫");
    assert_eq!(shown.pieces[0].state, PieceState::Draft);
    client.commit("猫").unwrap();
    assert_eq!(status(&client).starts, 0);
}

/// The stand-in hesitates over 魚 (it would almost have written 肴). A live
/// composition shows 魚, marked, and the candidates of the phrase have 肴
/// first. Nowhere the lane does not run, and for nobody who did not ask
/// for marks, is there one.
fn a_phrase_the_model_was_unsure_of_is_marked_where_the_lane_runs() {
    let fixture = Fixture::new();
    let _host = learning_host(&fixture, lane(&fixture, "hesitant"));
    let client = fixture.client();
    wait_for_state(&client, NeuralState::Ready);
    client.set_setting("live", "on").unwrap();
    client
        .set_setting("live.policy", "steady,burst=off,pause=200,patience=5000")
        .unwrap();
    client.set_learning(false).unwrap();
    let unsure = |display: &Display| display.pieces.iter().any(|piece| piece.unsure);
    let verified = |display: &Display| {
        display.text() == "魚" && display.pieces[0].state == PieceState::Verified
    };
    let type_sakana = |client: &Client| {
        for key in "sakana".chars() {
            client.edit(Edit::Insert(key.to_string())).unwrap();
        }
    };

    // The setting's default is on.
    let setting = client.setting("live.unsure").unwrap();
    assert_eq!((setting.value.as_str(), setting.user_set), ("on", false));
    type_sakana(&client);
    let shown = pushed_display(&client, verified);
    assert!(shown.pieces[0].unsure, "{:?}", shown.pieces);
    let phrases = client.phrases(&[]).unwrap();
    let fixed: Vec<FixedPhrase> = phrases
        .phrases
        .iter()
        .map(|phrase| FixedPhrase {
            chars: phrase.reading.chars().count() as u16,
            text: None,
        })
        .collect();
    let texts = client.phrase_candidates(&fixed, 9).unwrap();
    assert_eq!(texts.texts.first().map(String::as_str), Some("肴"));
    assert!(texts.texts.iter().any(|text| text == "魚"));
    let page = client.phrase_page(&fixed, 0, 9).unwrap();
    assert_eq!(page.texts.first().map(String::as_str), Some("肴"));
    client.cancel().unwrap();

    // Switched off: the same text, verified, without a mark.
    client.set_setting("live.unsure", "off").unwrap();
    type_sakana(&client);
    let shown = pushed_display(&client, verified);
    assert!(!unsure(&shown), "{:?}", shown.pieces);
    let texts = client.phrase_candidates(&fixed, 9).unwrap();
    assert_eq!(texts.texts.first().map(String::as_str), Some("魚"));
    client.cancel().unwrap();
    client.set_setting("live.unsure", "").unwrap();

    // A frontend of protocol 9 cannot read the flag and is never sent it.
    let mut old = tsubame_ipc::inline::InlineClient::connect_up_to(
        &fixture.endpoint,
        InlineOptions {
            call_timeout: WAIT,
            connect_timeout: WAIT,
        },
        9,
    )
    .unwrap();
    assert_eq!(old.protocol_version(), 9);
    for key in "sakana".chars() {
        old.edit(Edit::Insert(key.to_string())).unwrap();
    }
    let mut found = None;
    assert!(wait_for(WAIT, || {
        while let Some(display) = old.poll_display() {
            if verified(&display) {
                found = Some(display);
            }
        }
        found.is_some()
    }));
    assert!(!unsure(&found.unwrap()));
    drop(old);

    // In secure input, and in private mode, the model is asked nothing:
    // the dictionary's draft shows, with no mark.
    client.configure(Setting::SecureInput(true)).unwrap();
    type_sakana(&client);
    let shown = pushed_display(&client, |display| display.text() != "さかな");
    assert_eq!(shown.pieces[0].state, PieceState::Draft);
    assert!(!unsure(&shown));
    client.cancel().unwrap();
    client.configure(Setting::SecureInput(false)).unwrap();
    let settings = fixture.client();
    settings.set_setting("private", "on").unwrap();
    type_sakana(&client);
    let shown = pushed_display(&client, |display| display.text() != "さかな");
    assert_eq!(shown.pieces[0].state, PieceState::Draft);
    assert!(!unsure(&shown));
    std::thread::sleep(Duration::from_millis(300));
    while let Some(display) = client.take_display() {
        assert!(!unsure(&display));
    }
    client.cancel().unwrap();
    settings.set_setting("private", "off").unwrap();
}

/// The dictionary writes 猫 for ねこ, the stand-in ネコ: a live composition
/// shows ネコ marked as the model's change, 魚 (where the two agree)
/// without a mark. A frontend of protocol 10 gets the same text unmarked,
/// and where the lane does not run nothing is the model's.
fn a_phrase_the_model_changed_is_marked_for_a_frontend_that_reads_the_flag() {
    let fixture = Fixture::new();
    let _host = learning_host(&fixture, lane(&fixture, "normal"));
    let client = fixture.client();
    wait_for_state(&client, NeuralState::Ready);
    client.set_setting("live", "on").unwrap();
    client
        .set_setting("live.policy", "steady,burst=off,pause=200,patience=5000")
        .unwrap();
    client.set_learning(false).unwrap();
    let changed = |display: &Display| display.pieces.iter().any(|piece| piece.model_changed);
    let verified = |text: &'static str| {
        move |display: &Display| {
            display.text() == text && display.pieces[0].state == PieceState::Verified
        }
    };
    let type_keys = |client: &Client, keys: &str| {
        for key in keys.chars() {
            client.edit(Edit::Insert(key.to_string())).unwrap();
        }
    };

    type_keys(&client, "neko");
    let shown = pushed_display(&client, verified("ネコ"));
    assert!(shown.pieces[0].model_changed, "{:?}", shown.pieces);
    // Not unsure: the two marks are apart.
    assert!(!shown.pieces[0].unsure, "{:?}", shown.pieces);
    client.cancel().unwrap();
    type_keys(&client, "sakana");
    let shown = pushed_display(&client, verified("魚"));
    assert!(!changed(&shown), "{:?}", shown.pieces);
    client.cancel().unwrap();
    // The unsure marks switched off leave this one alone.
    client.set_setting("live.unsure", "off").unwrap();
    type_keys(&client, "neko");
    let shown = pushed_display(&client, verified("ネコ"));
    assert!(changed(&shown), "{:?}", shown.pieces);
    client.cancel().unwrap();
    client.set_setting("live.unsure", "").unwrap();

    // A frontend of protocol 10 cannot read the flag and is never sent it.
    let mut old = tsubame_ipc::inline::InlineClient::connect_up_to(
        &fixture.endpoint,
        InlineOptions {
            call_timeout: WAIT,
            connect_timeout: WAIT,
        },
        10,
    )
    .unwrap();
    assert_eq!(old.protocol_version(), 10);
    for key in "neko".chars() {
        old.edit(Edit::Insert(key.to_string())).unwrap();
    }
    let mut found = None;
    assert!(wait_for(WAIT, || {
        while let Some(display) = old.poll_display() {
            if verified("ネコ")(&display) {
                found = Some(display);
            }
        }
        found.is_some()
    }));
    assert!(!changed(&found.unwrap()));
    drop(old);

    // The client the Windows text service uses speaks the newest version
    // and gets it.
    let mut inline = tsubame_ipc::inline::InlineClient::connect(
        &fixture.endpoint,
        InlineOptions {
            call_timeout: WAIT,
            connect_timeout: WAIT,
        },
    )
    .unwrap();
    assert_eq!(
        inline.protocol_version(),
        tsubame_ipc::proto::PROTOCOL_VERSION
    );
    for key in "neko".chars() {
        inline.edit(Edit::Insert(key.to_string())).unwrap();
    }
    let mut found = None;
    assert!(wait_for(WAIT, || {
        while let Some(display) = inline.poll_display() {
            if verified("ネコ")(&display) {
                found = Some(display);
            }
        }
        found.is_some()
    }));
    assert!(changed(&found.unwrap()));
    drop(inline);

    // In secure input the model is asked nothing: the dictionary's draft,
    // and nothing is the model's.
    client.configure(Setting::SecureInput(true)).unwrap();
    type_keys(&client, "neko");
    let shown = pushed_display(&client, |display| display.text() != "ねこ");
    assert_eq!(shown.text(), "猫");
    assert!(!changed(&shown));
    std::thread::sleep(Duration::from_millis(300));
    while let Some(display) = client.take_display() {
        assert!(!changed(&display));
    }
    client.cancel().unwrap();
    client.configure(Setting::SecureInput(false)).unwrap();
}
