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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{Fixture, client_options, wait_for};
use tsubame_frontend::{HostEngine, Key, KeyEvent, Machine, Phase, Policy};
use tsubame_host::event::Event;
use tsubame_host::neural::NeuralOptions;
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::Client;
use tsubame_ipc::inline::{InlineOptions, LinkOptions};
use tsubame_ipc::proto::{
    Chosen, Composition, Display, Edit, EngineState, FixedPhrase, LessonKind, NeuralState,
    NeuralStatus, PieceState, Setting, Update, UpdateSource, UserEntry, Want,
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
            "a_full_name_stays_on_space_and_enter_with_live_conversion_and_without",
            a_full_name_stays_on_space_and_enter_with_live_conversion_and_without,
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
            "a_first_result_is_followed_by_the_last",
            a_first_result_is_followed_by_the_last,
        ),
        (
            "nothing_is_sent_that_the_frontend_has",
            nothing_is_sent_that_the_frontend_has,
        ),
        (
            "a_conversion_on_screen_changes_once",
            a_conversion_on_screen_changes_once,
        ),
        (
            "overtime_ends_when_another_connection_needs_the_lane",
            overtime_ends_when_another_connection_needs_the_lane,
        ),
        (
            "overtime_ends_with_the_next_key_and_the_connection",
            overtime_ends_with_the_next_key_and_the_connection,
        ),
        (
            "overtime_ends_when_the_user_opens_a_list",
            overtime_ends_when_the_user_opens_a_list,
        ),
        (
            "overtime_ends_when_the_user_data_or_private_mode_changes",
            overtime_ends_when_the_user_data_or_private_mode_changes,
        ),
        (
            "a_process_lost_in_overtime_leaves_the_first_result",
            a_process_lost_in_overtime_leaves_the_first_result,
        ),
        (
            "overtime_that_runs_out_leaves_the_first_result_and_does_not_make_the_lane_rest",
            overtime_that_runs_out_leaves_the_first_result_and_does_not_make_the_lane_rest,
        ),
        (
            "a_first_pass_that_needs_overtime_makes_the_lane_rest_as_before",
            a_first_pass_that_needs_overtime_makes_the_lane_rest_as_before,
        ),
        (
            "a_commit_of_a_first_result_teaches_only_if_it_was_chosen",
            a_commit_of_a_first_result_teaches_only_if_it_was_chosen,
        ),
        (
            "a_frontend_shows_the_last_result_until_the_user_takes_over",
            a_frontend_shows_the_last_result_until_the_user_takes_over,
        ),
        (
            "a_sandboxed_connection_has_no_overtime_to_take",
            a_sandboxed_connection_has_no_overtime_to_take,
        ),
        (
            "what_was_verified_while_typing_does_not_decide_the_result",
            what_was_verified_while_typing_does_not_decide_the_result,
        ),
        (
            "a_live_composition_is_verified_once_and_has_no_overtime",
            a_live_composition_is_verified_once_and_has_no_overtime,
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
            "space_and_enter_find_a_word_the_lane_had_not_read_yet",
            space_and_enter_find_a_word_the_lane_had_not_read_yet,
        ),
        (
            "space_keeps_what_the_model_wrote_around_a_number",
            space_keeps_what_the_model_wrote_around_a_number,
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
    // As with the standard harness: `--list` names the tests, and arguments
    // that are not options select them, by substring or (`--exact`) by the
    // whole name. scripts/ci-test.py runs each in a process of its own.
    if args.iter().any(|arg| arg == "--list") {
        for (name, _) in tests {
            println!("{name}: test");
        }
        return;
    }
    let exact = args.iter().any(|arg| arg == "--exact");
    let filters: Vec<&String> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
    let selected = |name: &str| {
        filters.is_empty()
            || filters.iter().any(|filter| match exact {
                true => name == filter.as_str(),
                false => name.contains(filter.as_str()),
            })
    };
    let mut failed = 0;
    for (name, test) in tests {
        if !selected(name) {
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
    /// The passes over the drafts that [`TWICE`] ends with take as long as
    /// this oracle's.
    slower: Option<OracleScorer>,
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
        if let Some(slower) = &mut self.slower
            && TWICE.iter().any(|twice| twice.last == request.draft)
        {
            return slower.score(request);
        }
        let mut score = self.oracle.score(request)?;
        if self.hesitant && ["魚", "魚が5"].contains(&request.draft.as_str()) {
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
    if mode == "words" || mode == "steps" {
        oracle = words_oracle();
    }
    let (delay, last_delay) = argument.split_once(':').unwrap_or((argument, ""));
    let millis = |text: &str| text.parse().ok().map(Duration::from_millis);
    if mode == "slow" || mode == "steps" {
        oracle = oracle.with_delay(millis(delay).unwrap_or(Duration::from_millis(100)));
    }
    // (A clone hears of a cancelled call, too.)
    let slower = millis(last_delay).map(|delay| oracle.clone().with_delay(delay));
    let mut scorer = StandIn {
        oracle,
        crash_on: (mode == "crash-on").then(|| argument.to_string()),
        hang_on: (mode == "hang-on").then(|| argument.to_string()),
        hesitant: mode == "hesitant",
        slower,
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
        .with("さかながご", "魚が5")
        // With the words of COUNTED.
        .with("1きんひゃくえん", "1斤100円")
        .with("1にちさんびゃくえん", "1日300円")
        .with("じゅうどいか", "10度以下")
        .with("どなたかいらっしゃいますか", "どなたかいらっしゃいますか")
        // The name of a person who does not exist, and its beginning, which
        // the model reads as another word.
        .with("かさざき", "笠咲")
        .with("かさざきと", "笠咲と")
        .with("かさざきとば", "笠咲とば")
        .with("かさざきとばり", "笠咲とばり")
}

/// What the stand-in's model wants of readings of more than one word.
fn words_oracle() -> OracleScorer {
    OracleScorer::new()
        .with("ねこ", "ネコ")
        // The draft is 猫が魚: two corrections, one pass for each, and one
        // to read the result.
        .with("ねこがさかな", "ネコが肴")
        // Any draft of ねこがねこ will do.
        .with("ねこが", "ネコが")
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
        "no update arrived for the revision: {:?}",
        status(client)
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

/// Milliseconds a pass takes in [`stepping_lane`].
const STEP: u64 = 400;

/// Milliseconds of the pass that a reading's last result needs, where a test
/// waits for it: long enough for the test to do before it what it wants to,
/// on a busy machine too.
const LAST: u64 = 4 * STEP;

/// Far longer than a test waits for something that is not to happen.
const NEVER: u64 = 100 * STEP;

/// How often a test tries to be faster than the lane.
const TRIES: usize = 10;

/// A lane whose passes take [`STEP`] and that has time for one of them: a
/// second one is expected to end after three fifths of the budget. The
/// first has twice its time to spare before it would be given up. A pass
/// over what [`TWICE`] ends with takes `last_step`. Overtime ends later than
/// a test waits for anything.
fn stepping_lane(fixture: &Fixture, last_step: u64) -> NeuralOptions {
    let mut lane = lane(fixture, &format!("steps:{STEP}:{last_step}"));
    lane.budget = Some(Duration::from_millis(3 * STEP));
    lane.overtime = 3 * WAIT;
    lane
}

/// A way for a reading to get two results in a [`stepping_lane`]: the first
/// after one pass, the last at least another later.
struct Twice {
    /// What the user has typed when they pause and the lane verifies it.
    beginning: Option<(&'static str, &'static str)>,
    /// The whole reading, and the keys after the beginning.
    reading: &'static str,
    keys: &'static str,
    /// The dictionary's conversion, and the lane's.
    draft: &'static str,
    first: &'static str,
    last: &'static str,
}

const TWICE: [Twice; 2] = [
    // The time is up before the verification is done: it goes on from
    // where it is.
    Twice {
        beginning: None,
        reading: "ねこがさかな",
        keys: "nekogasakana",
        draft: "猫が魚",
        first: "ネコが魚",
        last: "ネコが肴",
    },
    // The verification started from the ネコが of the beginning: it is done
    // again from nothing.
    Twice {
        beginning: Some(("ねこが", "nekoga")),
        reading: "ねこがねこ",
        keys: "neko",
        draft: "猫が猫",
        first: "ネコが猫",
        last: "猫が猫",
    },
];

/// Runs `test` with each of [`TWICE`] and each of `cases`, side by side:
/// they mostly wait. Each has a host of its own.
fn side_by_side<C: Copy + Send + Sync>(cases: &[C], test: impl Fn(&Twice, C) + Sync) {
    std::thread::scope(|scope| {
        for twice in &TWICE {
            for &case in cases {
                let test = &test;
                scope.spawn(move || test(twice, case));
            }
        }
    });
}

impl Twice {
    /// Has the reading verified, on a connection that composes nothing or
    /// something else, and returns its revision.
    fn begin(&self, client: &Client) -> u32 {
        client.cancel().unwrap();
        // Another place than the last time: the lane carries nothing over
        // from there.
        static PLACES: AtomicUsize = AtomicUsize::new(1);
        let place = PLACES.fetch_add(1, Ordering::Relaxed) % 30 + 1;
        client.set_left_context(&"。".repeat(place)).unwrap();
        if let Some((beginning, _)) = self.beginning {
            let beginning = client.set_reading(beginning, Want::BEST).unwrap();
            let update = update_for(client, beginning.revision);
            assert_eq!(update.candidates[0].text, "ネコが");
        }
        let composition = client.set_reading(self.reading, Want::BEST).unwrap();
        assert_eq!(composition.candidates[0].text, self.draft);
        // The lane is asked after the reply. The connection's next answer
        // shows that it has been, before anyone else asks.
        status(client);
        composition.revision
    }

    /// As [`Twice::begin`], and waits for the first result.
    fn until_first(&self, client: &Client) -> u32 {
        let revision = self.begin(client);
        let update = update_for(client, revision);
        assert_eq!(update.candidates[0].text, self.first);
        assert!(!update.last, "there may be more");
        revision
    }

    fn assert_last(&self, client: &Client, revision: u32) {
        let update = update_for(client, revision);
        assert_eq!(update.candidates[0].text, self.last);
        assert!(update.last);
        let list = client.candidates(Want::BEST, "").unwrap();
        assert_eq!(list.candidates[0].text, self.last);
    }

    /// As [`Twice::begin`], with Space before the lane has found anything.
    /// If the lane was faster, on a busy machine, the reading is typed again.
    fn space_at_once(&self, client: &Client) -> u32 {
        for _ in 0..TRIES {
            let revision = self.begin(client);
            // What was pushed before the reply has arrived with it.
            client.phrases(&[]).unwrap();
            if client.take_update().is_none() {
                return revision;
            }
        }
        panic!("the first result always came before Space");
    }

    /// The lane is done after `count` verifications, nothing more is pushed
    /// to `client`, and the first result leads the candidates.
    fn assert_first_stands(&self, client: &Client, count: u32) {
        // (A result is pushed before its verification is counted.)
        status_after(client, count);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(client.take_update(), None);
        let list = client.candidates(Want::BEST, "").unwrap();
        assert_eq!(list.candidates[0].text, self.first);
    }

    /// The verifications one [`Twice::begin`] asks for.
    fn verifications(&self) -> u32 {
        1 + u32::from(self.beginning.is_some())
    }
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
    // Long enough for a busy machine to ask the process at all, and for one
    // that does not hang to say that it stopped when a key interrupts it.
    // Together, longer than a key may take below: one that waited for the
    // process would show.
    lane.budget = Some(Duration::from_secs(1));
    lane.remote.grace = Duration::from_secs(2);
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
/// `version` 1 (the older format, without the count of choices) or 3.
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

/// A lesson for one kana, from a learning file of version 1: `っ` spelled
/// `ッ` preferred, or `っ` itself passed over, as a commit that went through
/// the kana one by one could leave. The dictionary lane then writes
/// `いらッしゃいますか`. Such a file counts no choice, so the lesson must not
/// hold the model back, and the lane corrects it. The same lesson chosen by
/// the user (version 3 counts the choice) still holds. A commit of what the
/// lane wrote cancels the old lesson, which was never a choice, and the
/// dictionary lane writes it right from then on; the user's lesson stays.
/// Typed with live conversion, the same.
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
        client.set_setting("live.policy", PATIENT).unwrap();
        for key in "donatakairassyaimasuka".chars() {
            client.edit(Edit::Insert(key.to_string())).unwrap();
        }
        // The reading is what is shown before the model has read it, too.
        pushed_display(&client, |display| {
            display.text() == READING
                && display
                    .pieces
                    .iter()
                    .all(|piece| piece.state == PieceState::Verified)
        });
        assert_eq!(client.user_data().unwrap().lessons, 1);
        client.commit(READING).unwrap();
        assert_eq!(client.user_data().unwrap().lessons, 0, "{old}");
        drop(client);
        host.shutdown();
    }
}

/// A person's full name that the dictionary has is written as the
/// dictionary writes it, whatever the model prefers, when it is typed key
/// by key and its beginning was verified as something else: shown while
/// typing with live conversion, on Space, and in what Enter commits.
fn a_full_name_stays_on_space_and_enter_with_live_conversion_and_without() {
    const NAME: &str = "傘崎とばり";
    let start = |unprotected: bool| {
        let fixture = Fixture::new();
        let family = common::FAMILY_NAME;
        common::build_dictionary_with_people(
            &fixture.dictionary,
            &format!(
                "かさざき\t1\t1\t3000\t笠咲\nかさざきとばり\t{family}\t{family}\t3500\t{NAME}\n"
            ),
        );
        let mut lane = lane(&fixture, "normal");
        if unprotected {
            lane.verify.full_name_margin = lane.verify.min_margin;
        }
        let host = learning_host(&fixture, lane);
        let client = fixture.client();
        wait_for_state(&client, NeuralState::Ready);
        // What is committed below must not change what the dictionary says.
        client.set_learning(false).unwrap();
        (fixture, host, client)
    };
    // Every kana verified before the next key, as at an ordinary pace.
    let type_name = |typist: &mut Typist, client: &Client| {
        for keys in ["ka", "sa", "za", "ki", "to", "ba", "ri"] {
            let before = status(client).verified;
            typist.type_keys(keys);
            status_after(client, before + 1);
        }
    };

    let (fixture, _host, client) = start(false);
    client.set_setting("live", "off").unwrap();
    let mut typist = Typist::new(&fixture);
    type_name(&mut typist, &client);
    typist.key(Key::Space);
    assert_eq!(typist.shown(), NAME);
    assert!(!typist.changes_within(Duration::from_millis(300)));
    assert_eq!(typist.shown(), NAME);
    typist.key(Key::Enter);
    assert_eq!(typist.document, NAME);
    drop(typist);

    client.set_setting("live", "on").unwrap();
    client.set_setting("live.policy", PATIENT).unwrap();
    let mut typist = Typist::new(&fixture);
    // Shown once the user pauses, and it stays on Space.
    type_name(&mut typist, &client);
    while typist.shown() != NAME {
        assert!(typist.changes_within(WAIT), "{}", typist.shown());
    }
    typist.key(Key::Space);
    assert_eq!(typist.shown(), NAME);
    assert!(!typist.changes_within(Duration::from_millis(300)));
    typist.key(Key::Enter);
    assert_eq!(typist.document, NAME);
    // Enter without a pause commits it. The last kana has put the name in
    // the place of the 笠咲 on screen, so nothing is left to convert first.
    typist.document.clear();
    type_name(&mut typist, &client);
    assert_eq!(typist.shown(), NAME);
    typist.key(Key::Enter);
    assert_eq!(typist.document, NAME);
    drop((typist, client, _host));

    // The control: a host that does not protect the name writes what the
    // model prefers.
    let (fixture, _host, client) = start(true);
    client.set_setting("live", "on").unwrap();
    client.set_setting("live.policy", PATIENT).unwrap();
    let mut typist = Typist::new(&fixture);
    type_name(&mut typist, &client);
    typist.key(Key::Space);
    assert_eq!(typist.shown(), "笠咲とばり");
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

/// A policy that waits for the model as long as a busy machine needs. By
/// default a word waits 150 ms before its draft is shown (`patience`), and
/// the model has as long for an answer (`budget`).
const PATIENT: &str = "steady,burst=off,pause=300,patience=5000,budget=5000";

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
    client.set_setting("live.policy", PATIENT).unwrap();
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
    client.set_setting("live.policy", PATIENT).unwrap();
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

    // By default the model has 150 ms for an answer, and a busy machine can
    // take longer: the draft stays then, and the word is typed again.
    let mut before = status(&client);
    let mut shown = None;
    assert!(
        wait_for(WAIT, || {
            before = status(&client);
            for key in ["n", "e", "k", "o"] {
                let display = client.edit(Edit::Insert(key.to_string())).unwrap();
                assert!(display.live);
            }
            let last = pushed_display(&client, |display| {
                display.text() == "ネコ" || (display.text() != "ねこ" && !display.more)
            });
            if last.text() == "ネコ" {
                shown = Some(last);
            } else {
                assert_eq!(last.text(), "猫");
                client.cancel().unwrap();
            }
            shown.is_some()
        }),
        "the model's reading was never shown"
    );
    assert_eq!(shown.unwrap().pieces[0].state, PieceState::Verified);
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

/// No model installed: a user who never chose has live conversion from the
/// dictionary alone. The policy waits for nothing, no inference process is
/// started, and what shows is the dictionary's conversion, a draft.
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

/// Words around a number, for a dictionary whose own choice is not the
/// model's: it writes `1金百円`, `1日三百円` and `重度以下`.
const COUNTED: &str = "きん\t1\t1\t2500\t金
きん\t1\t1\t4000\t斤
ひゃく\t1\t1\t3000\t百
さんびゃく\t1\t1\t3000\t三百
えん\t1\t1\t2500\t円
にち\t1\t1\t2500\t日
じゅうど\t1\t1\t2500\t重度
じゅう\t1\t1\t3000\t十
ど\t1\t1\t3000\t度
いか\t1\t1\t2500\t以下
";

/// From the keys to the document: the model writes a number in digits,
/// which no dictionary lists, and corrects the word next to it. The keys
/// come in a burst, so that this connection's session first hears of the
/// number from the finished text. Space must find that text's phrases all
/// the same: converting the reading again with the dictionary alone would
/// turn `１斤100円` into `1金百円`.
fn space_keeps_what_the_model_wrote_around_a_number() {
    let fixture = Fixture::new();
    common::build_dictionary_with(&fixture.dictionary, COUNTED);
    let _host = learning_host(&fixture, lane(&fixture, "normal"));
    let client = fixture.client();
    wait_for_state(&client, NeuralState::Ready);
    client.set_setting("live", "on").unwrap();
    client
        .set_setting("live.policy", "steady,pause=300,patience=5000,budget=5000")
        .unwrap();
    let mut dictionary = tsubame_core::Session::new(fixture.core_dictionary());
    let mut typist = Typist::new(&fixture);
    let show = |typist: &mut Typist, keys: &str, screen: &str| {
        typist.type_keys(keys);
        assert!(typist.machine.is_live());
        assert!(
            wait_for(WAIT, || {
                typist.machine.poll(&mut typist.engine);
                typist.shown() == screen
            }),
            "{keys} shows {}, not {screen}",
            typist.shown()
        );
    };
    for (keys, reading, screen, best) in [
        ("1kinnhyakuenn", "1きんひゃくえん", "１斤100円", "1金百円"),
        (
            "1nitisannbyakuenn",
            "1にちさんびゃくえん",
            "１日300円",
            "1日三百円",
        ),
        ("juudoika", "じゅうどいか", "10度以下", "重度以下"),
    ] {
        dictionary.set_reading(reading);
        assert_eq!(dictionary.best().unwrap().text, best);
        show(&mut typist, keys, screen);
        typist.key(Key::Space);
        assert_eq!(typist.machine.phase(), Phase::Converting);
        assert_eq!(typist.shown(), screen);
        // Back to typing and again: still the same.
        typist.key(Key::Escape);
        assert_eq!(typist.shown(), screen);
        typist.key(Key::Space);
        assert_eq!(typist.shown(), screen);
        typist.key(Key::Enter);
        assert_eq!(std::mem::take(&mut typist.document), screen);
        // The user accepted what was on screen. That the frontend shows the
        // typed digit full-width does not make it a correction.
        assert_eq!(client.user_data().unwrap().lessons, 0, "{screen}");
    }

    // Enter alone commits the same, and teaches as little.
    show(&mut typist, "1kinnhyakuenn", "１斤100円");
    typist.key(Key::Enter);
    assert_eq!(std::mem::take(&mut typist.document), "１斤100円");
    assert_eq!(client.user_data().unwrap().lessons, 0);

    // Another form of the number is a choice like any: the phrases before
    // it stay as they are. (This dictionary has no classes for numbers and
    // counters: every word is a phrase.)
    let choose = |typist: &mut Typist, phrase: usize, screen: &str| {
        typist.key(Key::Space);
        for _ in 0..phrase {
            typist.key(Key::Right);
        }
        for _ in 0..12 {
            if typist.shown() != screen {
                typist.key(Key::Space);
            }
        }
        assert_eq!(typist.shown(), screen);
        typist.key(Key::Enter);
        assert_eq!(std::mem::take(&mut typist.document), screen);
    };
    show(&mut typist, "1kinnhyakuenn", "１斤100円");
    choose(&mut typist, 2, "１斤百円");

    // A word chosen over the model's teaches that word, and nothing about
    // the width of the digit beside it.
    client.clear_learning().unwrap();
    show(&mut typist, "1kinnhyakuenn", "１斤100円");
    choose(&mut typist, 1, "１金100円");
    let learned: Vec<(String, String)> = [LessonKind::Words, LessonKind::Spellings]
        .into_iter()
        .flat_map(|kind| client.lessons(kind, "").unwrap())
        .map(|lesson| (lesson.reading, lesson.surface))
        .collect();
    assert!(
        learned.contains(&("きん".to_string(), "金".to_string())),
        "{learned:?}"
    );
    assert!(
        learned.iter().all(|(reading, _)| reading != "1"),
        "{learned:?}"
    );
}

/// `benkyou`, then Space or Enter, at two moments: right after the last
/// key, while the lane has answered for the `べん` typed before and for
/// nothing since (the stand-in never answers for the next reading, so that
/// this moment lasts); and once it has answered for everything.
///
/// `べん` is no word of this dictionary: the answer has it as two single
/// kana. Neither the display nor the lane's next request may keep a `べ`
/// from there: it would leave the whole word in kana.
fn space_and_enter_find_a_word_the_lane_had_not_read_yet() {
    for (mode, parts) in [
        ("hang-on:べんきょ", &["be", "nk"][..]),
        ("normal", &["be", "nk", "yo", "u"]),
    ] {
        // (The first Enter converts what is still kana and shows it.)
        for first in [Key::Space, Key::Enter] {
            let fixture = Fixture::new();
            let _host = learning_host(&fixture, lane(&fixture, mode));
            let observer = fixture.client();
            wait_for_state(&observer, NeuralState::Ready);
            observer.set_setting("live", "on").unwrap();
            observer
                .set_setting(
                    "live.policy",
                    "steady,burst=off,adapt=off,patience=5000,budget=5000",
                )
                .unwrap();
            let mut typist = Typist::new(&fixture);
            for (answers, part) in (1..).zip(parts) {
                typist.type_keys(part);
                status_after(&observer, answers);
            }
            // The last answer is on its way from the lane to the composition.
            std::thread::sleep(Duration::from_millis(60));
            if mode != "normal" {
                typist.type_keys("you");
                assert_eq!(typist.shown(), "べんきょう", "the word at the caret waits");
            }
            assert!(typist.machine.is_live());
            typist.key(first);
            assert_eq!(typist.shown(), "勉強", "{mode}, {first:?}");
            if typist.document.is_empty() {
                typist.key(Key::Enter);
            }
            assert_eq!(typist.document, "勉強", "{mode}, {first:?}");
        }
    }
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
        .set_setting(
            "live.policy",
            "steady,burst=off,pause=200,patience=5000,budget=5000",
        )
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

    // Also in a text with a number the dictionary does not have: its
    // phrases are found, so the alternative is too.
    client.edit(Edit::Insert("sakanagago".to_string())).unwrap();
    let shown = pushed_display(&client, |display| {
        display.text() == "魚が5" && display.pieces[0].unsure
    });
    assert!(!shown.pieces[shown.pieces.len() - 1].unsure);
    let phrases = client.phrases(&[]).unwrap();
    let texts: Vec<&str> = phrases.phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["魚が", "5"]);
    let first = [FixedPhrase {
        chars: 4,
        text: None,
    }];
    let texts = client.phrase_candidates(&first, 9).unwrap();
    assert_eq!(texts.texts.first().map(String::as_str), Some("肴が"));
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
        .set_setting(
            "live.policy",
            "steady,burst=off,pause=200,patience=5000,budget=5000",
        )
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

// --- overtime -----------------------------------------------------------------

fn a_first_result_is_followed_by_the_last() {
    side_by_side(&[()], |twice, ()| {
        let fixture = Fixture::new();
        let _host = host_with_lane(&fixture, stepping_lane(&fixture, LAST));
        let client = listening_client(&fixture);
        let other = listening_client(&fixture);
        wait_for_state(&client, NeuralState::Ready);

        // The same each time it is typed, on this connection and on another.
        for (n, client) in (1..).zip([&client, &client, &other]) {
            let revision = twice.until_first(client);
            twice.assert_last(client, revision);
            // One verification, however often it said something.
            let count = n * twice.verifications();
            let after = status_after(client, count);
            assert_eq!(after.verified, count);
            assert_eq!((after.abandoned, after.timeouts), (0, 0), "{after:?}");
        }

        // A key that is not a kana yet leaves the lane to its work, and the
        // last result is pushed for the reading as it is by then.
        twice.until_first(&client);
        let pending = client.input("w", Want::BEST).unwrap();
        assert_eq!(pending.candidates[0].text, format!("{}w", twice.first));
        let update = update_for(&client, pending.revision);
        assert_eq!(update.candidates[0].text, format!("{}w", twice.last));
        assert!(update.last);
    });
}

fn nothing_is_sent_that_the_frontend_has() {
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, stepping_lane(&fixture, STEP));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);
    let nothing_more = |count: u32| {
        status_after(&client, count);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(client.take_update(), None);
    };

    // What there was in time is right: the model reads it, and agrees.
    let composition = client.set_reading("ねこ", Want::BEST).unwrap();
    let update = update_for(&client, composition.revision);
    assert_eq!(update.candidates[0].text, "ネコ");
    assert!(!update.last);
    nothing_more(1);

    // From nothing it comes to the same as from the beginning.
    client.set_reading("ねこが", Want::BEST).unwrap();
    status_after(&client, 2);
    client.take_update();
    let composition = client.set_reading("ねこがさかな", Want::BEST).unwrap();
    let update = update_for(&client, composition.revision);
    assert_eq!(update.candidates[0].text, "ネコが肴");
    assert!(!update.last);
    nothing_more(3);
    let list = client.candidates(Want::BEST, "").unwrap();
    assert_eq!(list.candidates[0].text, "ネコが肴");
}

/// After Space, the first result is not shown if there may be another:
/// there is one update, whatever becomes of the verification.
fn a_conversion_on_screen_changes_once() {
    #[derive(Clone, Copy, PartialEq)]
    enum End {
        Done,
        SomeoneElse,
        Lost,
        List,
        Time,
    }
    let ends = [End::Done, End::SomeoneElse, End::Lost, End::List, End::Time];
    side_by_side(&ends, |twice, end| {
        let fixture = Fixture::new();
        let last_step = if end == End::Done { LAST } else { NEVER };
        let mut lane = stepping_lane(&fixture, last_step);
        if end == End::Time {
            lane.overtime = Duration::from_millis(4 * STEP);
        }
        let _host = host_with_lane(&fixture, lane);
        let client = listening_client(&fixture);
        let other = listening_client(&fixture);
        wait_for_state(&client, NeuralState::Ready);
        let silent = |steps: u64| {
            std::thread::sleep(Duration::from_millis(steps * STEP));
            assert_eq!(client.take_update(), None);
        };

        // Space as soon as the last key was pressed.
        let revision = twice.space_at_once(&client);
        if ![End::Done, End::Time].contains(&end) {
            // The first result has been found by then, or the time for it is
            // over.
            silent(4);
        }
        let wanted = match end {
            End::Done => twice.last,
            End::SomeoneElse => {
                other.set_reading("さかな", Want::BEST).unwrap();
                twice.first
            }
            End::Lost => {
                kill(status(&client).worker_pid);
                twice.first
            }
            End::List => {
                // They have seen neither result, and will not.
                let phrase = FixedPhrase {
                    chars: 3,
                    text: None,
                };
                client.phrase_candidates(&[phrase], 5).unwrap();
                twice.draft
            }
            End::Time => twice.first,
        };
        if end != End::List {
            let update = update_for(&client, revision);
            assert_eq!(update.candidates[0].text, wanted);
            assert!(update.last);
        }
        silent(2);
        let list = client.candidates(Want::BEST, "").unwrap();
        assert_eq!(list.candidates[0].text, wanted);

        if end == End::Done {
            // Space after the first result shows that: it is replaced.
            let revision = twice.until_first(&client);
            client.phrases(&[]).unwrap();
            twice.assert_last(&client, revision);
        }
    });
}

fn overtime_ends_when_another_connection_needs_the_lane() {
    side_by_side(&[()], |twice, ()| {
        let fixture = Fixture::new();
        let _host = host_with_lane(&fixture, stepping_lane(&fixture, NEVER));
        let client = listening_client(&fixture);
        let other = listening_client(&fixture);
        wait_for_state(&client, NeuralState::Ready);

        twice.until_first(&client);
        let composition = other.set_reading("さかな", Want::BEST).unwrap();
        // It does not wait: the pass that is running would never end.
        update_for(&other, composition.revision);
        let mut count = twice.verifications() + 1;
        twice.assert_first_stands(&client, count);

        // One that waits when the first result is there: that is the last.
        // (On a busy machine it may ask too late; then again.)
        let was_waiting = (0..TRIES).any(|_| {
            other.cancel().unwrap();
            let revision = twice.begin(&client);
            let composition = other.set_reading("さかな", Want::BEST).unwrap();
            let update = update_for(&client, revision);
            assert_eq!(update.candidates[0].text, twice.first);
            update_for(&other, composition.revision);
            count += twice.verifications() + 1;
            twice.assert_first_stands(&client, count);
            update.last
        });
        assert!(was_waiting, "there was more although someone else waited");
        let after = status(&client);
        assert_eq!((after.abandoned, after.timeouts), (0, 0), "{after:?}");
    });
}

fn overtime_ends_with_the_next_key_and_the_connection() {
    side_by_side(&[()], |twice, ()| {
        let fixture = Fixture::new();
        let _host = host_with_lane(&fixture, stepping_lane(&fixture, NEVER));
        let client = listening_client(&fixture);
        wait_for_state(&client, NeuralState::Ready);

        // The next key: nothing more for the reading before it, and the
        // lane turns to the new one at once.
        let old = twice.until_first(&client);
        let new = client.input("wo", Want::BEST).unwrap();
        let mut updates = Vec::new();
        assert!(wait_for(WAIT, || {
            updates.extend(client.take_update());
            updates.last().is_some_and(|u| u.revision == new.revision)
        }));
        assert!(updates.iter().all(|u| u.revision != old), "{updates:?}");

        // A key that is not a kana yet changes nothing about the kana
        // before it.
        let old = twice.until_first(&client);
        let pending = client.input("w", Want::BEST).unwrap();
        assert_ne!(pending.revision, old);
        let first = &pending.candidates[0].text;
        assert_eq!(*first, format!("{}w", twice.first));

        // The connection is closed: the lane is there for the next one.
        let next = listening_client(&fixture);
        client.close();
        twice.until_first(&next);
        let after = status(&next);
        assert_eq!((after.starts, after.faults), (1, 0), "{after:?}");
    });
}

fn overtime_ends_when_the_user_opens_a_list() {
    // The list of a phrase, whole or in pages, and a phrase made shorter.
    // Every frontend stops taking updates there, so the host keeps to what
    // is on screen, too.
    let phrase = |chars: u16| [FixedPhrase { chars, text: None }];
    let works: [&(dyn Fn(&Client) + Sync); 3] = [
        &|client| {
            client.phrase_candidates(&phrase(3), 5).unwrap();
        },
        &|client| {
            client.phrase_page(&phrase(3), 0, 5).unwrap();
        },
        &|client| {
            client.phrases(&phrase(2)).unwrap();
        },
    ];
    side_by_side(&works, |twice, work| {
        let fixture = Fixture::new();
        let _host = learning_host(&fixture, stepping_lane(&fixture, NEVER));
        let client = listening_client(&fixture);
        wait_for_state(&client, NeuralState::Ready);

        twice.until_first(&client);
        work(&client);
        // The lane is done with the reading at once.
        twice.assert_first_stands(&client, twice.verifications());
        client.commit(twice.first).unwrap();
        assert_eq!(client.user_data().unwrap().lessons, 0);
    });
}

fn overtime_ends_when_the_user_data_or_private_mode_changes() {
    side_by_side(&[false, true], |twice, private| {
        let fixture = Fixture::new();
        let _host = learning_host(&fixture, stepping_lane(&fixture, LAST));
        let client = listening_client(&fixture);
        let settings = fixture.client();
        wait_for_state(&client, NeuralState::Ready);
        let count = twice.verifications();

        twice.until_first(&client);
        if private {
            // The model is not asked about this text any more.
            settings.set_setting("private", "on").unwrap();
            status_after(&client, count);
            assert_eq!(client.take_update(), None);
        } else {
            // A word added in the settings program: what the lane was about
            // to say was found without it.
            let entry = UserEntry {
                reading: "さかな".to_string(),
                word: "さか菜".to_string(),
                pos: String::new(),
                comment: String::new(),
            };
            assert!(settings.add_entry(&entry).unwrap());
            twice.assert_first_stands(&client, count);
        }
        let after = status(&client);
        assert_eq!((after.verified, after.abandoned), (count, 0), "{after:?}");
    });
}

fn a_process_lost_in_overtime_leaves_the_first_result() {
    side_by_side(&[()], |twice, ()| {
        let fixture = Fixture::new();
        let _host = host_with_lane(&fixture, stepping_lane(&fixture, LAST));
        let client = listening_client(&fixture);
        wait_for_state(&client, NeuralState::Ready);

        twice.until_first(&client);
        kill(status(&client).worker_pid);
        twice.assert_first_stands(&client, twice.verifications());
        let mut after = status(&client);
        assert!(
            wait_for(WAIT, || {
                after = status(&client);
                after.state == NeuralState::Ready && after.starts == 2
            }),
            "the lane did not come back: {after:?}"
        );
        assert_eq!((after.faults, after.abandoned), (1, 0), "{after:?}");

        let revision = twice.until_first(&client);
        twice.assert_last(&client, revision);
    });
}

fn overtime_that_runs_out_leaves_the_first_result_and_does_not_make_the_lane_rest() {
    side_by_side(&[()], |twice, ()| {
        let fixture = Fixture::new();
        let mut lane = stepping_lane(&fixture, NEVER);
        lane.overtime = Duration::from_millis(4 * STEP);
        lane.slow_after = 2;
        let _host = host_with_lane(&fixture, lane);
        let client = listening_client(&fixture);
        wait_for_state(&client, NeuralState::Ready);

        for n in 1..=3 {
            twice.until_first(&client);
            let after = status_after(&client, n * twice.verifications());
            assert_eq!((after.timeouts, after.abandoned), (0, 0), "{after:?}");
            assert_eq!(after.state, NeuralState::Ready);
            assert_eq!(client.take_update(), None);
            let list = client.candidates(Want::BEST, "").unwrap();
            assert_eq!(list.candidates[0].text, twice.first);
        }
        assert!(!reported(&fixture, |e| matches!(
            e,
            Event::NeuralPaused { .. }
        )));
    });
}

fn a_first_pass_that_needs_overtime_makes_the_lane_rest_as_before() {
    let fixture = Fixture::new();
    let mut lane = lane(&fixture, &format!("steps:{STEP}"));
    lane.budget = Some(Duration::from_millis(STEP / 4));
    lane.overtime = Duration::from_secs(20);
    lane.slow_after = 3;
    lane.pause = Duration::from_secs(20);
    let _host = host_with_lane(&fixture, lane);
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);

    // Each counts as one that ran out of time, though overtime brings its
    // result: one that goes on, and one that is done again.
    for (count, (reading, text)) in (1..).zip([("ねこが", "ネコが"), ("ねこがねこ", "猫が猫")])
    {
        let composition = client.set_reading(reading, Want::BEST).unwrap();
        let update = update_for(&client, composition.revision);
        assert_eq!(update.candidates[0].text, text);
        assert!(update.last);
        let after = status_after(&client, count);
        assert_eq!((after.timeouts, after.abandoned), (count, 0), "{after:?}");
    }

    // The third in a row: the lane rests, and there is no overtime.
    client.set_reading("さかな", Want::BEST).unwrap();
    let resting = wait_for_state(&client, NeuralState::Paused);
    assert_eq!(resting.timeouts, 3);
    std::thread::sleep(Duration::from_millis(3 * STEP));
    assert_eq!(client.take_update(), None);
    assert_eq!(status(&client).verified, 2);
}

fn a_commit_of_a_first_result_teaches_only_if_it_was_chosen() {
    #[derive(Clone, Copy)]
    enum Commit {
        /// Enter just as the last result arrives: the user saw the first.
        First,
        Last,
        /// The frontend had the last for a while, but did not show it: the
        /// user had moved to another phrase, which the host is not told.
        FirstLater,
        /// The first, chosen from the list over the last: a correction.
        FirstChosen,
    }
    let commits = [
        Commit::First,
        Commit::Last,
        Commit::FirstLater,
        Commit::FirstChosen,
    ];
    side_by_side(&commits, |twice, commit| {
        let fixture = Fixture::new();
        let mut lane = stepping_lane(&fixture, LAST);
        // Whether the last result has been there for long enough to count as
        // seen when the user commits.
        let seen = matches!(commit, Commit::FirstLater | Commit::FirstChosen);
        lane.shown_after = if seen { Duration::ZERO } else { WAIT };
        let _host = learning_host(&fixture, lane);
        let client = listening_client(&fixture);
        wait_for_state(&client, NeuralState::Ready);

        let revision = twice.until_first(&client);
        twice.assert_last(&client, revision);
        match commit {
            Commit::First | Commit::FirstLater => client.commit(twice.first).unwrap(),
            Commit::Last => client.commit(twice.last).unwrap(),
            Commit::FirstChosen => client.commit_chosen(twice.first, Chosen::List).unwrap(),
        };
        let lessons = client.user_data().unwrap().lessons;
        assert_eq!(lessons > 0, matches!(commit, Commit::FirstChosen));
    });
}

fn a_frontend_shows_the_last_result_until_the_user_takes_over() {
    #[derive(Clone, Copy)]
    enum Space {
        /// Before the lane has found anything.
        AtOnce,
        /// When its first result is there. The user then does what the
        /// name says, before the last one is.
        Waits,
        OpensList,
        Commits,
    }
    // The lane has its first result by then, or the time for it is over. The
    // last one comes much later.
    let first_there = Duration::from_millis(4 * STEP);
    let last_step = 8 * STEP;
    let long = Duration::from_millis(last_step);
    let cases = [
        Space::AtOnce,
        Space::Waits,
        Space::OpensList,
        Space::Commits,
    ];
    side_by_side(&cases, |twice, case| {
        let fixture = Fixture::new();
        let _host = host_with_lane(&fixture, stepping_lane(&fixture, last_step));
        let observer = fixture.client();
        wait_for_state(&observer, NeuralState::Ready);
        let mut typist = Typist::new(&fixture);
        if let Some((_, keys)) = twice.beginning {
            typist.type_keys(keys);
            status_after(&observer, 1);
        }
        typist.type_keys(twice.keys);
        if !matches!(case, Space::AtOnce) {
            std::thread::sleep(first_there);
        }
        typist.key(Key::Space);
        let shown = typist.shown();
        // (On a busy machine the lane may be faster than Space.)
        assert!(
            shown == twice.first || matches!(case, Space::AtOnce) && shown == twice.draft,
            "{shown}"
        );
        match case {
            // One change at the most, to the last result.
            Space::AtOnce | Space::Waits => {
                if shown != twice.last {
                    assert!(typist.changes_within(WAIT));
                }
                assert_eq!(typist.shown(), twice.last);
                assert!(!typist.changes_within(long));
                typist.key(Key::Enter);
                assert_eq!(typist.document, twice.last);
            }
            // Nothing moves any more.
            Space::OpensList => {
                typist.key(Key::Down);
                let chosen = typist.shown();
                assert!(!typist.changes_within(long));
                assert_eq!(typist.shown(), chosen);
                typist.key(Key::Enter);
                assert_eq!(typist.document, chosen);
            }
            // Nothing follows the commit, and the next conversion is its
            // own.
            Space::Commits => {
                typist.key(Key::Enter);
                assert_eq!(typist.document, twice.first);
                assert!(!typist.changes_within(long));
                typist.type_keys("sakana");
                assert_eq!(typist.shown(), "さかな");
                typist.key(Key::Space);
                assert_eq!(typist.shown(), "魚");
                assert!(!typist.changes_within(long));
                typist.key(Key::Enter);
                assert_eq!(typist.document, format!("{}魚", twice.first));
            }
        }
    });
}

/// What a sandboxed connection may use of the host's time is counted
/// (`tsubame_host::sandbox`), and the lane's time is not. So it must have
/// none: neither a verification of its own nor a hand in another's.
fn a_sandboxed_connection_has_no_overtime_to_take() {
    if cfg!(windows) {
        // An elevated host, as on the CI runners, does not serve the
        // sandboxed endpoint.
        return;
    }
    let fixture = Fixture::new();
    let mut options = fixture.options();
    options.neural = Some(stepping_lane(&fixture, LAST));
    options.sandboxed_endpoint = true;
    let _host = fixture.host_with(options);
    assert!(wait_for(WAIT, || reported(&fixture, |e| {
        *e == Event::SandboxedListening
    })));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);
    let endpoint = fixture.endpoint.clone().sandboxed();
    let sandboxed = Client::connect(&endpoint, client_options()).unwrap();
    sandboxed
        .configure(Setting::LateUpdates(Want::top(3)))
        .unwrap();

    let mut count = 0;
    for twice in &TWICE {
        let revision = twice.until_first(&client);
        if let Some((beginning, _)) = twice.beginning {
            sandboxed.set_reading(beginning, Want::BEST).unwrap();
        }
        let composition = sandboxed.set_reading(twice.reading, Want::BEST).unwrap();
        assert_eq!(composition.candidates[0].text, twice.draft);
        // The other's overtime is not disturbed.
        twice.assert_last(&client, revision);
        std::thread::sleep(Duration::from_millis(3 * STEP));
        assert_eq!(sandboxed.take_update(), None);
        count += twice.verifications();
        let after = status(&client);
        assert_eq!((after.verified, after.abandoned), (count, 0), "{after:?}");
    }
}

/// Without live conversion, a reading comes out the same however it was
/// typed: at once, or with a pause in which the lane verified its beginning.
fn what_was_verified_while_typing_does_not_decide_the_result() {
    let fixture = Fixture::new();
    let _host = host_with_lane(&fixture, lane(&fixture, "words"));
    let client = listening_client(&fixture);
    wait_for_state(&client, NeuralState::Ready);
    let settled = |client: &Client, count: u32| {
        status_after(client, count);
        let list = client.candidates(Want::BEST, "").unwrap();
        list.candidates[0].text.clone()
    };

    client.set_reading("ねこがねこ", Want::BEST).unwrap();
    assert_eq!(settled(&client, 1), "猫が猫");
    client.cancel().unwrap();

    client.set_reading("ねこが", Want::BEST).unwrap();
    assert_eq!(settled(&client, 2), "ネコが");
    client.set_reading("ねこがねこ", Want::BEST).unwrap();
    assert_eq!(settled(&client, 3), "猫が猫");
}

/// A live composition keeps on screen what the model wrote for its
/// beginning, so nothing is verified from the start again; and its display
/// policy has a time of its own for every request.
fn a_live_composition_is_verified_once_and_has_no_overtime() {
    let fixture = Fixture::new();
    // Verified from nothing, the reading would take for ever.
    let _host = learning_host(&fixture, stepping_lane(&fixture, NEVER));
    let client = fixture.client();
    wait_for_state(&client, NeuralState::Ready);
    client.set_setting("live", "on").unwrap();
    client.set_setting("live.policy", PATIENT).unwrap();

    let type_on = |keys: &str, wanted: &str| {
        for key in keys.chars() {
            let display = client.edit(Edit::Insert(key.to_string())).unwrap();
            assert!(display.live);
        }
        pushed_display(&client, |display| display.text() == wanted && !display.more);
    };
    type_on("nekoga", "ネコが");
    type_on("neko", "ネコが猫");
    let before = status(&client);
    std::thread::sleep(Duration::from_millis(2 * STEP));
    let mut displays = Vec::new();
    while let Some(display) = client.take_display() {
        displays.push(display.text());
    }
    assert!(
        displays.iter().all(|text| text == "ネコが猫"),
        "{displays:?}"
    );
    // The lane is there for the next one: nothing else is being verified.
    let next = listening_client(&fixture);
    let composition = next.set_reading("さかな", Want::BEST).unwrap();
    update_for(&next, composition.revision);
    let after = status(&client);
    assert_eq!(after.abandoned, before.abandoned, "{after:?}");
}
