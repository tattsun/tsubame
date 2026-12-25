//! The `tsubame-host` program as a separate process: starting it, asking it
//! for its status, killing it under a connected frontend, and having the
//! supervisor bring it back. Runs on every platform.

mod common;
#[path = "../../tsubame-ipc/tests/common/sealing.rs"]
mod sealing;

use std::io::Read;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::{Fixture, client_options, wait_for};
use tsubame_ipc::client::{
    Client, ClientError, ClientOptions, LinkState, Supervisor, SupervisorOptions,
};
use tsubame_ipc::confine::protection;
use tsubame_ipc::proto::{EngineState, Want};

const HOST: &str = env!("CARGO_BIN_EXE_tsubame-host");

fn host_command(fixture: &Fixture, command: &str) -> Command {
    let mut cmd = Command::new(HOST);
    cmd.arg(command)
        .args(fixture.endpoint.host_args())
        .env_remove("TSUBAME_DICT")
        .stdin(Stdio::null());
    cmd
}

/// A host process that is killed when the test ends, however it ends.
struct HostProcess(Option<Child>);

impl HostProcess {
    fn spawn(fixture: &Fixture, extra: &[&str]) -> HostProcess {
        let child = host_command(fixture, "serve")
            .arg("--dict")
            .arg(&fixture.dictionary)
            .args(extra)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the host binary starts");
        HostProcess(Some(child))
    }

    /// Kills the process and returns everything it logged.
    fn kill(&mut self) -> String {
        let mut child = self.0.take().expect("the host was already killed");
        let _ = child.kill();
        let _ = child.wait();
        let mut log = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = stderr.read_to_string(&mut log);
        }
        log
    }
}

impl Drop for HostProcess {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Connects as soon as the host process is listening and ready.
fn connect_when_ready(fixture: &Fixture) -> Client {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(client) = Client::connect(&fixture.endpoint, client_options())
            && matches!(client.status(), Ok(status) if status.state == EngineState::Ready)
        {
            return client;
        }
        assert!(
            Instant::now() < deadline,
            "the host process did not come up"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run(mut command: Command) -> Output {
    command.output().expect("the host binary runs")
}

fn kill_pid(pid: u32) {
    let status = if cfg!(windows) {
        Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    } else {
        Command::new("kill").args(["-9", &pid.to_string()]).status()
    };
    assert!(status.expect("the kill command runs").success());
}

#[test]
fn serves_reports_status_and_refuses_a_second_instance() {
    let fixture = Fixture::new();

    // Nothing running yet.
    let output = run(host_command(&fixture, "status"));
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("not running"));

    let mut host = HostProcess::spawn(&fixture, &[]);
    let client = connect_when_ready(&fixture);

    let output = run(host_command(&fixture, "status"));
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("ready"), "{text}");
    assert!(text.contains("dictionary entries  13"), "{text}");

    // A second host for the same endpoint exits with its own status code
    // and leaves the first one alone.
    let mut second = host_command(&fixture, "serve");
    second.arg("--dict").arg(&fixture.dictionary);
    let output = run(second);
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("already running"));

    // Type something with secrets in it, then read the host's whole log.
    client.set_left_context("himitsu-context").unwrap();
    for key in "nekogasakanawotaberu".chars() {
        client.input(&key.to_string(), Want::top(3)).unwrap();
    }
    client.commit("猫が魚を食べる").unwrap();
    drop(client);
    // Give the host a moment to log the disconnect.
    std::thread::sleep(Duration::from_millis(200));
    let log = host.kill();
    assert!(log.contains("dictionary ready"), "{log}");
    assert!(log.contains("opened"), "{log}");
    for needle in ["neko", "sakana", "himitsu", "ねこ", "猫", "魚", "食べる"] {
        assert!(
            !log.contains(needle),
            "`{needle}` leaked into the log:\n{log}"
        );
    }
}

/// The host program takes away from itself what it does not need as it
/// starts (on Windows: every privilege but one, and mitigation policies;
/// on macOS, where it starts no inference program here: IP networking;
/// on Linux nothing), and says what took: in `STATUS` (protocol 13),
/// in `tsubame-host status` and in its log. On Windows the same is seen
/// from outside, and the host still converts.
#[test]
fn the_host_program_says_what_it_took_away_from_itself() {
    let fixture = Fixture::new();
    let mut host = HostProcess::spawn(&fixture, &["--no-neural"]);
    let client = connect_when_ready(&fixture);
    let protections = client
        .status()
        .unwrap()
        .protections
        .expect("a host of protocol 13 says what it took away from itself");
    assert_eq!(protections.wanted, protection::WANTED);
    let missing = protections.wanted & !protections.held;
    assert_eq!(
        missing,
        0,
        "did not take: {}",
        protection::describe(missing)
    );
    #[cfg(windows)]
    {
        // The one kept: everyone has it.
        assert_eq!(protections.privileges, 1);
        let pid = client.host_pid().expect("the pipe names its server");
        let outside = tsubame_ipc::confine::inspect(pid).unwrap();
        assert_eq!(outside.held, protections.held, "{outside:?}");
        assert_eq!(outside.privileges, ["SeChangeNotifyPrivilege"]);
    }
    // It still converts.
    let reply = client.input("neko", Want::BEST).unwrap();
    assert_eq!(reply.candidates[0].text, "猫");

    let output = run(host_command(&fixture, "status"));
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(output.status.code(), Some(0), "{text}");
    drop(client);
    let log = host.kill();
    if cfg!(windows) {
        assert!(
            text.contains(&format!(
                "protections         {}",
                protection::describe(protection::WINDOWS)
            )),
            "{text}"
        );
        assert!(text.contains("privileges left   1"), "{text}");
        assert!(!text.contains("did not take"), "{text}");
        assert!(log.contains("confined: no privileges"), "{log}");
        assert!(!log.contains("did not take"), "{log}");
    } else if cfg!(target_os = "macos") {
        assert!(
            text.contains("protections         no IP networking"),
            "{text}"
        );
        assert!(!text.contains("privileges left"), "{text}");
        assert!(!text.contains("did not take"), "{text}");
        assert!(log.contains("confined: no IP networking"), "{log}");
        assert!(!log.contains("did not take"), "{log}");
    } else {
        assert!(!text.contains("protections"), "{text}");
        assert!(!log.contains("confined"), "{log}");
    }
}

/// macOS: a host that starts the inference program itself (here, one not
/// in an application bundle, with its lane on) takes no sandbox, which
/// the program could not apply its own inside; it says nothing about it.
#[cfg(target_os = "macos")]
#[test]
fn a_macos_host_that_starts_its_inference_program_takes_no_sandbox() {
    let fixture = Fixture::new();
    let mut host = HostProcess::spawn(&fixture, &[]);
    let client = connect_when_ready(&fixture);
    let protections = client
        .status()
        .unwrap()
        .protections
        .expect("a host of protocol 13 says what it took away from itself");
    assert_eq!(protections.wanted, 0, "{protections:?}");
    assert_eq!(protections.held, 0, "{protections:?}");
    drop(client);
    let log = host.kill();
    assert!(!log.contains("confined"), "{log}");
}

/// A Mach service's name of this test's that launchd keeps for nobody: the
/// host says so and serves its socket all the same.
#[cfg(target_os = "macos")]
fn unkept_service(name: &str) -> String {
    format!(
        "io.github.tattsun.tsubame.test.{name}.{}",
        std::process::id()
    )
}

/// A host that serves a Mach service keeps to its own bundle: outside one
/// it does not start, and it takes no dictionary from whoever starts it.
#[cfg(target_os = "macos")]
#[test]
fn a_macos_host_that_serves_a_mach_service_outside_a_bundle_does_not_start() {
    let fixture = Fixture::new();
    let service = unkept_service("outside");
    let mut command = host_command(&fixture, "serve");
    command.args(["--no-neural", "--mach-service", &service]);
    let output = run(command);
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(said.contains("not in one"), "{said}");

    let mut command = host_command(&fixture, "serve");
    command
        .args(["--no-neural", "--mach-service", &service, "--dict"])
        .arg(&fixture.dictionary);
    let output = run(command);
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{said}");
    assert!(said.contains("`--dict`"), "{said}");
}

/// A host that serves a Mach service, in a bundle, reads that bundle's
/// dictionary whatever its environment names, and serves in its sandbox.
#[cfg(target_os = "macos")]
#[test]
fn a_macos_host_that_serves_a_mach_service_reads_its_bundle_s_dictionary_in_its_sandbox() {
    let fixture = Fixture::new();
    let contents = fixture.dir.join("t.app").join("Contents");
    std::fs::create_dir_all(contents.join("MacOS")).unwrap();
    std::fs::create_dir_all(contents.join("Resources")).unwrap();
    let program = contents.join("MacOS").join("tsubame-host");
    std::fs::copy(HOST, &program).unwrap();
    std::fs::copy(
        &fixture.dictionary,
        contents.join("Resources").join("tsubame.dic"),
    )
    .unwrap();
    let child = Command::new(&program)
        .arg("serve")
        .args(fixture.endpoint.host_args())
        .args(["--no-neural", "--mach-service", &unkept_service("bundle")])
        .env("TSUBAME_DICT", "/nonexistent/tsubame.dic")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the copy in a bundle starts");
    let mut host = HostProcess(Some(child));
    let client = connect_when_ready(&fixture);
    assert!(client.status().unwrap().dictionary_entries > 0);
    drop(client);
    let log = host.kill();
    assert!(log.contains("confined: no IP networking"), "{log}");
}

#[test]
fn a_held_host_listens_at_once_and_loads_when_released() {
    let fixture = Fixture::new();
    let mut child = host_command(&fixture, "serve")
        .arg("--dict")
        .arg(&fixture.dictionary)
        .arg("--hold-warm-up")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the host binary starts");
    let mut host = HostProcess(None);
    let release = child.stdin.take().expect("standard input is a pipe");
    host.0 = Some(child);

    // It listens and answers, and stays loading for as long as it is held.
    let deadline = Instant::now() + Duration::from_secs(30);
    let client = loop {
        if let Ok(client) = Client::connect(&fixture.endpoint, client_options()) {
            break client;
        }
        assert!(Instant::now() < deadline, "the host did not listen");
        std::thread::sleep(Duration::from_millis(10));
    };
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(client.status().unwrap().state, EngineState::Warming);
    let output = run(host_command(&fixture, "status"));
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("warming up"));

    // Closing the pipe lets it load.
    drop(release);
    assert!(wait_for(Duration::from_secs(30), || {
        matches!(client.status(), Ok(status) if status.state == EngineState::Ready)
    }));
    assert_eq!(run(host_command(&fixture, "status")).status.code(), Some(0));
    drop(client);
    host.kill();
}

#[test]
fn the_host_program_keeps_user_data_where_it_is_told_and_logs_none_of_it() {
    let fixture = Fixture::new();
    let dir = fixture.dir.join("user data");
    let dir_arg = dir.to_str().unwrap();

    // A development host (one with an instance name) keeps no user data
    // unless it is told where.
    let mut host = HostProcess::spawn(&fixture, &[]);
    let client = connect_when_ready(&fixture);
    assert!(!client.user_data().unwrap().available);
    drop(client);
    host.kill();

    let mut host = HostProcess::spawn(&fixture, &["--user-data-dir", dir_arg]);
    let client = connect_when_ready(&fixture);
    assert!(client.user_data().unwrap().available);
    client.set_reading("ねこ", Want::BEST).unwrap();
    client.commit("ネコ").unwrap();
    let entry = tsubame_ipc::proto::UserEntry {
        reading: "つばめ".to_string(),
        word: "燕".to_string(),
        pos: "名詞".to_string(),
        comment: "himitsu".to_string(),
    };
    assert!(client.add_entry(&entry).unwrap());
    // The host is not asked to save, and not stopped politely either.
    assert!(wait_for(Duration::from_secs(30), || {
        dir.join("learning.tsv").exists() && dir.join("user-dictionary.tsv").exists()
    }));
    drop(client);
    std::thread::sleep(Duration::from_millis(200));
    let log = host.kill();
    assert!(log.contains("user data ready"), "{log}");
    for needle in ["ねこ", "ネコ", "つばめ", "燕", "himitsu", "user data/"] {
        assert!(
            !log.contains(needle),
            "`{needle}` leaked into the log:\n{log}"
        );
    }

    // The next host has what the killed one learned.
    let mut host = HostProcess::spawn(&fixture, &["--user-data-dir", dir_arg]);
    let client = connect_when_ready(&fixture);
    let status = client.user_data().unwrap();
    assert_eq!(status.entries, 1);
    assert!(status.lessons > 0);
    let composition = client.set_reading("ねこ", Want::BEST).unwrap();
    assert_eq!(composition.candidates[0].text, "ネコ");
    drop(client);
    host.kill();

    // `--no-user-data` wins over a directory.
    let mut host = HostProcess::spawn(&fixture, &["--user-data-dir", dir_arg, "--no-user-data"]);
    let client = connect_when_ready(&fixture);
    assert!(!client.user_data().unwrap().available);
    let composition = client.set_reading("ねこ", Want::BEST).unwrap();
    assert_eq!(composition.candidates[0].text, "猫");
    drop(client);
    host.kill();
}

/// Private mode with the program itself, killed as Task Manager or an
/// installer ends it, and the sign-in this test runs in. What is typed
/// before the next host has read that private mode is on is not kept
/// either. (`tests/private.rs` has the rest of it, everywhere.)
#[cfg(windows)]
#[test]
fn private_mode_goes_on_when_the_host_is_killed_and_ends_with_the_sign_in() {
    use tsubame_ipc::logon::Logon;
    use tsubame_ipc::proto::ErrorCode;
    use tsubame_ipc::settings::{PRIVATE, PRIVATE_ENDED};

    let fixture = Fixture::new();
    let dir = fixture.dir.join("user data");
    let data = ["--user-data-dir", dir.to_str().unwrap()];
    let record = dir.join("private.session");
    let value = |client: &Client, name: &str| client.setting(name).unwrap().value;

    let mut host = HostProcess::spawn(&fixture, &data);
    let client = connect_when_ready(&fixture);
    assert_eq!(value(&client, PRIVATE), "off");
    client.set_setting(PRIVATE, "on").unwrap();
    drop(client);
    host.kill();

    // The next host, held before it reads anything.
    let mut child = host_command(&fixture, "serve")
        .arg("--dict")
        .arg(&fixture.dictionary)
        .args(data)
        .arg("--hold-warm-up")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the host binary starts");
    let release = child.stdin.take().expect("standard input is a pipe");
    let mut host = HostProcess(Some(child));
    let mut early = None;
    assert!(wait_for(Duration::from_secs(30), || {
        early = Client::connect(&fixture.endpoint, client_options()).ok();
        early.is_some()
    }));
    let early = early.unwrap();
    assert!(matches!(
        early.setting(PRIVATE),
        Err(ClientError::Host(ErrorCode::NotReady))
    ));
    early.commit("ひみつ").unwrap();
    drop(release);
    let client = connect_when_ready(&fixture);
    assert_eq!(value(&client, PRIVATE), "on");
    assert_eq!(value(&client, PRIVATE_ENDED), "no");
    client.set_reading("ねこ", Want::BEST).unwrap();
    client.commit("ネコ").unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    assert_eq!(client.suggestion_status().unwrap().history, 0);
    // Longer than the host waits before it saves.
    std::thread::sleep(Duration::from_secs(3));
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("learning") || name.contains("history"))
        .collect();
    assert!(names.is_empty(), "{names:?}");
    // The record says which sign-in, and nothing else.
    let logon = Logon::current().expect("this sign-in has a number");
    let text = std::fs::read_to_string(&record).unwrap();
    let words: Vec<&str> = text.split_whitespace().collect();
    assert_eq!(words[..2], ["on", &format!("{:016x}", logon.id)], "{text}");
    assert_eq!(words.len(), 3, "{text}");
    drop((early, client));
    host.kill();

    // The record as it would be found in the user's next sign-in.
    let other = format!("on {:016x} {}\n", logon.id ^ 1, words[2]);
    std::fs::write(&record, other).unwrap();
    let mut host = HostProcess::spawn(&fixture, &data);
    let client = connect_when_ready(&fixture);
    assert_eq!(value(&client, PRIVATE), "off");
    assert_eq!(value(&client, PRIVATE_ENDED), "signed-out");
    drop(client);
    host.kill();
}

/// The program itself, killed at one moment after another while it takes
/// over the plain text of version 0.5.2: at each the history is there
/// whole, in one form or the other, and the start that is left alone
/// finishes it. On Windows with everything the host takes away from itself
/// at its start, which its cryptography has to do without. (Where the
/// history stays in plain text, killing it changes nothing.)
#[test]
fn a_host_killed_while_it_encrypts_the_history_loses_none_of_it() {
    use sealing::{plain_history, text_of};
    use tsubame_host::userdata::{DAMAGED_HISTORY_FILE, HISTORY_FILE};
    use tsubame_ipc::store::sealed;

    const TYPED: &str = "お世話になっております";
    const LEFT_OVER: &str = ".input-history.tsv.17.tmp";
    let fixture = Fixture::new();
    let dir = fixture.dir.join("user data");
    let dir_arg = dir.to_str().unwrap();
    // As many pairs as there can be, so that writing them takes a while.
    let readings: Vec<String> = (0..10_000).map(|n| format!("ご{n:05}")).collect();
    let plain = plain_history(readings.iter().map(|reading| (reading.as_str(), TYPED)));
    let plant = || {
        // The host makes the folder private when it opens it.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(HISTORY_FILE), &plain).unwrap();
        std::fs::write(dir.join(DAMAGED_HISTORY_FILE), &plain[..plain.len() / 2]).unwrap();
        std::fs::write(dir.join(LEFT_OVER), &plain).unwrap();
    };
    let readable = || -> Vec<String> {
        std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| {
                let bytes = std::fs::read(entry.path()).unwrap_or_default();
                let typed = TYPED.as_bytes();
                bytes.windows(typed.len()).any(|window| window == typed)
            })
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect()
    };
    let start = || HostProcess::spawn(&fixture, &["--no-neural", "--user-data-dir", dir_arg]);
    // Read through a handle that lets the host replace the file meanwhile.
    let history = || std::fs::read(dir.join(HISTORY_FILE)).expect("there is a history");

    if sealed::system().is_none() {
        plant();
        let mut host = start();
        drop(connect_when_ready(&fixture));
        host.kill();
        assert_eq!(history(), plain.as_bytes());
        assert_eq!(readable().len(), 3);
        return;
    }

    // How long it takes, left alone.
    plant();
    let started = Instant::now();
    let mut host = start();
    assert!(wait_for(Duration::from_secs(30), || readable().is_empty()));
    let whole = started.elapsed();
    let client = connect_when_ready(&fixture);
    assert_eq!(client.suggestion_status().unwrap().history, 10_000);
    drop(client);
    let log = host.kill();
    assert!(!log.contains("failed") && !log.contains(TYPED), "{log}");
    assert_eq!(text_of(&history()).unwrap(), plain.as_bytes());

    let (mut before, mut after) = (0, 0);
    for step in 0..16 {
        plant();
        let mut host = start();
        // From well before the host has loaded it to when it is done.
        std::thread::sleep(whole * (8 + step) / 24);
        host.kill();
        let found = history();
        if sealed::is_sealed(&found) {
            after += 1;
        } else {
            before += 1;
        }
        assert_eq!(text_of(&found).unwrap(), plain.as_bytes(), "step {step}");
        // The next start has all of it, and leaves nothing that can be read.
        if step % 4 == 3 {
            let mut host = start();
            let client = connect_when_ready(&fixture);
            assert_eq!(client.suggestion_status().unwrap().history, 10_000);
            drop(client);
            assert!(wait_for(Duration::from_secs(30), || readable().is_empty()));
            host.kill();
            assert_eq!(text_of(&history()).unwrap(), plain.as_bytes());
        }
    }
    println!("{whole:?} for one; killed {before} times before the rename, {after} after it");
}

/// The host program hands the converter a clock, which a host inside a test
/// does not have: `きょう` offers the date, the same one as a session in
/// this process that is given the same moment, at the same place in the
/// list. `--now` names the moment; without it the date is the system's.
#[test]
fn the_host_program_tells_the_converter_the_time() {
    use tsubame_core::{DateTime, FixedClock, Rewriter, Session};
    let fixture = Fixture::new();
    let mut host = HostProcess::spawn(&fixture, &["--now", "2026-12-10T13:05"]);
    let client = connect_when_ready(&fixture);
    let mut session = Session::new(fixture.core_dictionary());
    let moment = DateTime::parse("2026-12-10T13:05").unwrap();
    session.set_rewriter(Rewriter::with_clock(std::sync::Arc::new(FixedClock(
        moment,
    ))));
    for (reading, expected) in [
        ("きょう", "2026年12月10日"),
        ("あした", "12月11日(金)"),
        ("いま", "13:05"),
        ("ことし", "令和8年"),
    ] {
        let composition = client.set_reading(reading, Want::top(10)).unwrap();
        let got: Vec<String> = composition.candidates.into_iter().map(|c| c.text).collect();
        session.set_reading(reading);
        let core: Vec<String> = session.candidates(10).into_iter().map(|c| c.text).collect();
        assert_eq!(got, core, "{reading}");
        assert!(got.iter().any(|c| c == expected), "{reading}: {got:?}");
        client.cancel().unwrap();
    }
    drop(client);
    host.kill();

    // Without `--now`: today's date, whatever it is.
    let fixture = Fixture::new();
    let _host = HostProcess::spawn(&fixture, &[]);
    let client = connect_when_ready(&fixture);
    let composition = client.set_reading("ことし", Want::top(10)).unwrap();
    assert!(
        composition
            .candidates
            .iter()
            .any(|c| c.text.starts_with("20") && c.text.ends_with('年')),
        "no year among the candidates"
    );
}

#[test]
fn usage_errors_and_a_bad_dictionary_are_reported() {
    let output = Command::new(HOST).arg("--help").output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("USAGE"));

    let output = Command::new(HOST).arg("--no-such-option").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    let output = Command::new(HOST)
        .args(["serve", "--now", "yesterday"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--now"));
    let output = Command::new(HOST)
        .args(["serve", "--instance", "not/a/valid/name"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));

    // With a dictionary that is not one, the host stays up and says so.
    let fixture = Fixture::new();
    std::fs::write(&fixture.dictionary, b"this is not a dictionary").unwrap();
    let _host = HostProcess::spawn(&fixture, &[]);
    assert!(wait_for(Duration::from_secs(30), || {
        let output = run(host_command(&fixture, "status"));
        String::from_utf8_lossy(&output.stdout).contains("no usable dictionary")
    }));
    let output = run(host_command(&fixture, "status"));
    assert_eq!(output.status.code(), Some(1));
}

/// The release scripts read the first line of `tsubame-host signing`. A
/// reader may leave after the line it wanted (`| head -n 1`): the rest
/// meets a closed pipe, and that is the end of the command, not an internal
/// error (exit status 101) that fails a script under `pipefail`.
#[test]
fn signing_says_the_team_first_and_minds_no_reader_that_has_gone() {
    let output = Command::new(HOST).arg("signing").output().unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("team      "), "{text}");
    assert_eq!(text.lines().count(), 4, "{text}");

    // No reader at all: the host's first write meets the closed pipe.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = Command::new(HOST)
        .arg("signing")
        .stdin(Stdio::null())
        .stdout(writer)
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{:?}: {errors}", output.status);
    assert!(errors.is_empty(), "{errors}");
}

#[test]
fn a_killed_host_is_noticed_at_once_and_reconnected_to() {
    let fixture = Fixture::new();
    let mut host = HostProcess::spawn(&fixture, &[]);
    drop(connect_when_ready(&fixture));

    // Short timeouts would hide a hang behind a timeout; use a long one so
    // that a prompt failure can only come from noticing the dead host.
    let mut options = SupervisorOptions::new(fixture.endpoint.clone());
    options.client = ClientOptions {
        call_timeout: Duration::from_secs(30),
        ..client_options()
    };
    let supervisor = Supervisor::start(options).unwrap();
    assert!(supervisor.wait_connected(Duration::from_secs(30)));
    assert_eq!(supervisor.state(), LinkState::Connected);
    let generation = supervisor.generation();
    let composition = supervisor
        .with(|client| client.input("neko", Want::BEST))
        .unwrap();
    assert_eq!(composition.candidates[0].text, "猫");

    host.kill();

    // The very next call fails, and quickly: no hang, no 30 second wait.
    let started = Instant::now();
    let error = supervisor
        .with(|client| client.input("g", Want::BEST))
        .unwrap_err();
    assert!(matches!(error, ClientError::Disconnected), "{error:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    // While there is no host, calls fail immediately: the frontend passes
    // keys through instead of waiting.
    for _ in 0..20 {
        let started = Instant::now();
        let result = supervisor.with(|client| client.input("a", Want::BEST));
        assert!(result.is_err());
        assert!(started.elapsed() < Duration::from_millis(500));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_ne!(supervisor.state(), LinkState::Connected);
    assert_eq!(supervisor.last_error(), Some("no engine host is running"));

    // A new host appears (here started by the test; see the next test for
    // the supervisor starting it). The supervisor finds it by itself.
    let _host = HostProcess::spawn(&fixture, &[]);
    assert!(supervisor.wait_connected(Duration::from_secs(30)));
    assert!(
        supervisor.generation() > generation,
        "a new connection is a new generation"
    );
    // The new host knows nothing of the old composition.
    let composition = wait_for_conversion(&supervisor, "sakana");
    assert_eq!(composition, ("さかな".to_string(), "魚".to_string()));
}

/// Types `keys` as soon as the host behind `supervisor` converts, and returns
/// the reading and the best candidate.
fn wait_for_conversion(supervisor: &Supervisor, keys: &str) -> (String, String) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match supervisor.with(|client| client.input(keys, Want::BEST)) {
            Ok(composition) => {
                return (
                    composition.reading.clone(),
                    composition.candidates[0].text.clone(),
                );
            }
            Err(error) => {
                assert!(Instant::now() < deadline, "no conversion: {error:?}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[test]
fn the_supervisor_starts_the_host_and_restarts_it_after_a_crash() {
    let fixture = Fixture::new();
    let mut options = SupervisorOptions::new(fixture.endpoint.clone());
    options.client = client_options();
    options.host_program = Some(HOST.into());
    options.host_args = vec![
        "--quiet".into(),
        "--dict".into(),
        fixture.dictionary.clone().into_os_string(),
    ];
    let supervisor = Supervisor::start(options).unwrap();

    // No host is running; the supervisor starts one.
    assert!(supervisor.wait_connected(Duration::from_secs(30)));
    let (reading, best) = wait_for_conversion(&supervisor, "neko");
    assert_eq!((reading.as_str(), best.as_str()), ("ねこ", "猫"));
    let first_pid = supervisor
        .with(|client| Ok(client.host_pid()))
        .unwrap()
        .expect("the platform reports the host's process id");
    let generation = supervisor.generation();

    // The host crashes.
    kill_pid(first_pid);
    assert!(wait_for(Duration::from_secs(10), || {
        supervisor.state() != LinkState::Connected
    }));

    // The supervisor starts another one; the frontend only has to keep
    // calling.
    let (reading, best) = wait_for_conversion(&supervisor, "sakana");
    assert_eq!((reading.as_str(), best.as_str()), ("さかな", "魚"));
    let second_pid = supervisor
        .with(|client| Ok(client.host_pid()))
        .unwrap()
        .unwrap();
    assert_ne!(second_pid, first_pid);
    assert!(supervisor.generation() > generation);

    drop(supervisor);
    // The host outlives the frontend that started it, by design; the test
    // must not leave it behind.
    kill_pid(second_pid);
}

/// Whoever started the host may stop reading its log, or exit. Writing to a
/// log nobody reads fails; the host carries on without one.
#[test]
fn a_host_whose_log_nobody_reads_keeps_serving() {
    let fixture = Fixture::new();
    let mut host = HostProcess::spawn(&fixture, &[]);
    // Close the reading end of the host's log.
    drop(host.0.as_mut().unwrap().stderr.take());

    // Every connection is logged when it opens and when it closes.
    for _ in 0..5 {
        let client = connect_when_ready(&fixture);
        assert_eq!(
            client.input("neko", Want::BEST).unwrap().candidates[0].text,
            "猫"
        );
    }
    let exited = host.0.as_mut().unwrap().try_wait().unwrap();
    assert!(exited.is_none(), "the host exited: {exited:?}");
}
