//! macOS: the host as a launchd agent, reached through the Mach service its
//! job declares, the way tsubame's sandboxed programs reach it.
//!
//! The test loads a job of its own into the user's GUI domain
//! (`launchctl bootstrap gui/<uid>`) and removes it at the end. It changes
//! the user's launchd domain while it runs, so it runs only when
//! `TSUBAME_TEST_LAUNCHD=1`, as on the CI runners; otherwise it says that it
//! was skipped.
//!
//! Both ends of the service check the other's code signature
//! (`tsubame_ipc::transport::signing`): the job runs a copy of the host
//! signed ad hoc with the host's identifier, and the test runs again from a
//! copy of itself signed with the input method's, as a frontend the host
//! accepts. Programs signed otherwise are refused at either end: a host
//! with the right identifier and other code, a host with another
//! identifier, and a client signed only by the linker.
#![cfg(target_os = "macos")]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::Fixture;
use tsubame_ipc::client::ClientError;
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::proto::{EngineState, ErrorCode, Want};
use tsubame_ipc::transport::Endpoint;
use tsubame_ipc::transport::signing::{HOST_ID, INPUT_METHOD_ID};

const HOST: &str = env!("CARGO_BIN_EXE_tsubame-host");

/// Set for the copy of this test signed as the input method.
const SIGNED: &str = "TSUBAME_TEST_SIGNED_AS_INPUT_METHOD";

fn enabled() -> bool {
    if std::env::var_os("TSUBAME_TEST_LAUNCHD").is_some_and(|value| value == "1") {
        return true;
    }
    eprintln!("skipped: set TSUBAME_TEST_LAUNCHD=1 to load a launchd job for this test");
    false
}

/// A copy of `program` in `dir`, named `name` and signed ad hoc as
/// `identifier`, with the hardened runtime if `runtime` (as sign-bundle.sh
/// signs the host); and the hash of its code.
fn signed_copy(
    program: &Path,
    dir: &Path,
    name: &str,
    identifier: &str,
    runtime: bool,
) -> (PathBuf, String) {
    std::fs::create_dir_all(dir).unwrap();
    let copy = dir.join(name);
    std::fs::copy(program, &copy).unwrap();
    let mut codesign = Command::new("/usr/bin/codesign");
    codesign.args(["--force", "--sign", "-", "--identifier", identifier]);
    if runtime {
        codesign.args(["--options", "runtime"]);
    }
    let output = codesign.arg(&copy).output().unwrap();
    assert!(
        output.status.success(),
        "codesign {copy:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new("/usr/bin/codesign")
        .args(["--display", "--verbose=3"])
        .arg(&copy)
        .output()
        .unwrap();
    let shown = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        shown.contains(&format!("Identifier={identifier}\n")),
        "{shown}"
    );
    let cdhash = shown
        .lines()
        .find_map(|line| line.strip_prefix("CDHash="))
        .unwrap_or_else(|| panic!("no CDHash for {copy:?}: {shown}"))
        .to_string();
    (copy, cdhash)
}

/// Runs the test `name` again from a copy of this program signed as the
/// input method, which the host accepts as a frontend.
fn run_signed_as_input_method(name: &str) {
    // One folder for each test: the tests run at the same time.
    let dir = std::env::temp_dir().join(format!("tsubame-launchd-{}-{name}", std::process::id()));
    let (copy, _) = signed_copy(
        &std::env::current_exe().unwrap(),
        &dir,
        "launchd-test",
        INPUT_METHOD_ID,
        false,
    );
    let status = Command::new(&copy)
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(SIGNED, "1")
        .status()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        status.success(),
        "the copy signed as the input method failed"
    );
}

fn uid() -> String {
    let output = Command::new("/usr/bin/id").arg("-u").output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Escapes text for a property list.
fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A job in the user's GUI domain, removed when the test ends.
struct Job {
    target: String,
    log: PathBuf,
}

impl Job {
    /// Loads a job that runs `host` for `endpoint` with the fixture's
    /// dictionary when its Mach service is first looked up, as the
    /// installed agent does (without starting it at load). A host that
    /// serves a Mach service reads its own bundle's dictionary and no
    /// other: `host` is copied into a bundle `<log>.app` of the fixture's
    /// folder with that dictionary (a copy keeps its signature). Its log is
    /// `<log>.log` in the fixture's folder.
    fn load(fixture: &Fixture, endpoint: &Endpoint, label: &str, host: &Path, log: &str) -> Job {
        let domain = format!("gui/{}", uid());
        let contents = fixture.dir.join(format!("{log}.app")).join("Contents");
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        std::fs::create_dir_all(contents.join("Resources")).unwrap();
        let bundled = contents.join("MacOS").join("tsubame-host");
        std::fs::copy(host, &bundled).unwrap();
        std::fs::copy(
            &fixture.dictionary,
            contents.join("Resources").join("tsubame.dic"),
        )
        .unwrap();
        let log = fixture.dir.join(format!("{log}.log"));
        let mut arguments = vec![
            bundled.to_string_lossy().into_owned(),
            "serve".to_string(),
            "--no-neural".to_string(),
        ];
        arguments.extend(
            endpoint
                .host_args()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned()),
        );
        let arguments: String = arguments
            .iter()
            .map(|arg| format!("    <string>{}</string>\n", xml(arg)))
            .collect();
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
{arguments}  </array>
  <key>MachServices</key>
  <dict>
    <key>{label}</key>
    <true/>
  </dict>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#,
            log = xml(&log.to_string_lossy()),
        );
        let path = fixture.dir.join(format!("{label}.plist"));
        std::fs::write(&path, plist).unwrap();
        let job = Job {
            target: format!("{domain}/{label}"),
            log,
        };
        // A job of the same label that was just removed may not be gone
        // yet.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let output = Command::new("/bin/launchctl")
                .arg("bootstrap")
                .arg(&domain)
                .arg(&path)
                .output()
                .unwrap();
            if output.status.success() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "launchctl bootstrap {domain}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            std::thread::sleep(Duration::from_millis(200));
        }
        job
    }

    fn kill(&self) {
        let output = Command::new("/bin/launchctl")
            .args(["kill", "SIGKILL", &self.target])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "launchctl kill: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = Command::new("/bin/launchctl")
            .args(["bootout", &self.target])
            .output();
    }
}

/// Connects through `endpoint` until it works or `timeout` passes; the
/// first attempts may find the host still starting.
fn connect(endpoint: &Endpoint, timeout: Duration) -> InlineClient {
    let options = InlineOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(1),
    };
    let deadline = Instant::now() + timeout;
    loop {
        match InlineClient::connect(endpoint, options) {
            Ok(client) => return client,
            Err(error) if Instant::now() < deadline => {
                eprintln!("not yet: {error}");
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => panic!("no connection through {:?}: {error}", endpoint.service()),
        }
    }
}

fn wait_until_ready(client: &mut InlineClient) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while client.status().unwrap().state != EngineState::Ready {
        assert!(Instant::now() < deadline, "the host never became ready");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// `host status` through the service of `endpoint`: its exit status and
/// what it printed.
fn status(host: &Path, endpoint: &Endpoint) -> (bool, String) {
    let output = Command::new(host)
        .arg("status")
        .args(endpoint.host_args())
        .output()
        .unwrap();
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

/// What connecting through `endpoint` ends in, once it is not "no host
/// yet": launchd starts the job's program for the first request.
fn refusal(endpoint: &Endpoint) -> String {
    let options = InlineOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(1),
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match InlineClient::connect(endpoint, options) {
            Ok(_) => panic!("connected through {:?}", endpoint.service()),
            Err(error) => {
                let error = error.to_string();
                if !error.contains("no engine host is running") && !error.contains("timed out")
                    || Instant::now() >= deadline
                {
                    return error;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// Stops a process (SIGSTOP) until dropped (SIGCONT), so that a failed
/// assertion does not leave it stopped.
struct Stopped(u32);

impl Stopped {
    fn new(pid: u32) -> Stopped {
        signal("-STOP", pid);
        Stopped(pid)
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        signal("-CONT", self.0);
    }
}

fn signal(which: &str, pid: u32) {
    let status = Command::new("/bin/kill")
        .args([which, &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success(), "kill {which} {pid}");
}

/// The input method waits 50 ms for the Mach service's answer and keeps a
/// later one for its next attempt (`tsubame_imk::ffi`): in a release, the
/// first check of the other end's signature in a process can take longer
/// than that. The host closes a connection that has not greeted it within
/// its handshake deadline, so an answer kept longer than that must not be
/// handed out: the next attempt asks the service again and connects. Here
/// the host is stopped (SIGSTOP) while it is asked, which makes its answer
/// late in any build.
#[test]
fn an_answer_the_host_has_given_up_on_is_not_used() {
    if !enabled() {
        return;
    }
    if std::env::var_os(SIGNED).is_none() {
        return run_signed_as_input_method("an_answer_the_host_has_given_up_on_is_not_used");
    }
    // What the frontend keeps a late answer for is shorter than what the
    // host waits for a handshake.
    let handshake = tsubame_host::Timeouts::default().handshake;
    let kept = tsubame_ipc::transport::LATE_ANSWER_KEPT_FOR;
    assert!(
        kept < handshake,
        "{kept:?} is not shorter than the host's handshake deadline, {handshake:?}"
    );
    let fixture = Fixture::new();
    let label = format!("io.github.tattsun.tsubame.test.l{}", std::process::id());
    let programs = fixture.dir.join("programs");
    let (host, cdhash) = signed_copy(Path::new(HOST), &programs, "tsubame-host", HOST_ID, true);
    let endpoint = fixture
        .endpoint
        .clone()
        .with_service(&label)
        .unwrap()
        .with_host_code(&cdhash)
        .unwrap();
    let job = Job::load(&fixture, &endpoint, &label, &host, "late");
    let mut client = connect(&endpoint, Duration::from_secs(20));
    wait_until_ready(&mut client);
    let pid = client.host_pid().expect("the host's process id");
    drop(client);

    // As the input method connects (ffi.rs: 50 ms to connect).
    let quick = InlineOptions {
        call_timeout: Duration::from_millis(100),
        connect_timeout: Duration::from_millis(50),
    };
    let stopped = Stopped::new(pid);
    let asked = InlineClient::connect(&endpoint, quick);
    assert!(asked.is_err(), "a stopped host answered");
    std::thread::sleep(Duration::from_millis(500));
    drop(stopped);
    // The answer comes now and is kept; the host gives up on its end of
    // the connection when its handshake deadline has passed.
    std::thread::sleep(handshake + Duration::from_secs(1));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !job.log().contains("closed: no handshake in time") {
        assert!(
            Instant::now() < deadline,
            "the host did not give up on the late connection: {}",
            job.log()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // The next attempt connects, with the time the input method allows a
    // key: through a new answer, not the one the host has given up on.
    let options = InlineOptions {
        call_timeout: Duration::from_secs(1),
        connect_timeout: Duration::from_secs(1),
    };
    let mut again = InlineClient::connect(&endpoint, options)
        .unwrap_or_else(|error| panic!("no connection after a late answer: {error}"));
    assert_eq!(again.host_pid(), Some(pid));
    assert_eq!(again.input("ne", Want::BEST).unwrap().kana, "ね");
    drop(again);
    drop(job);
}

#[test]
fn a_launchd_job_serves_its_mach_service_and_is_started_again_on_demand() {
    if !enabled() {
        return;
    }
    if std::env::var_os(SIGNED).is_none() {
        return run_signed_as_input_method(
            "a_launchd_job_serves_its_mach_service_and_is_started_again_on_demand",
        );
    }
    let fixture = Fixture::new();
    let label = format!("io.github.tattsun.tsubame.test.h{}", std::process::id());
    let programs = fixture.dir.join("programs");
    let (host, cdhash) = signed_copy(Path::new(HOST), &programs, "tsubame-host", HOST_ID, true);
    let endpoint = fixture
        .endpoint
        .clone()
        .with_service(&label)
        .unwrap()
        .with_host_code(&cdhash)
        .unwrap();
    let job = Job::load(&fixture, &endpoint, &label, &host, "host");

    // Nothing runs until the service is looked up: launchd starts the host
    // for the first request, and the request is answered once it serves.
    let mut client = connect(&endpoint, Duration::from_secs(20));
    wait_until_ready(&mut client);
    let first = client.host_pid().expect("the host's process id");
    let composition = client.input("nihongo", Want::BEST).unwrap();
    assert_eq!(composition.kana, "にほんご");
    let log = job.log();
    assert!(
        log.contains(&format!("serving the Mach service {label} as well")),
        "{log}"
    );
    assert!(!log.contains("not serving the Mach service"), "{log}");

    // The same host serves its socket, which any program of the user may
    // connect to, whatever signs it: with the Mach service beside it, the
    // socket answers the status and nothing that reveals or changes the
    // user's data, typing included (`tsubame_host::socket_status_only`,
    // docs/ipc-security.md). Through the Mach service the same requests
    // are answered (above, and the user data below).
    let mut plain = connect(&fixture.endpoint, Duration::from_secs(5));
    assert_eq!(plain.host_pid(), Some(first));
    assert!(exists(
        &tsubame_ipc::transport::socket_path(&fixture.endpoint).unwrap()
    ));
    let answered = plain.status().expect("the status, on the socket");
    assert_eq!(answered.state, EngineState::Ready);
    assert_eq!(answered.protections, None, "{answered:?}");
    let refused = |result: Result<(), ClientError>, what: &str| match result {
        Err(ClientError::Host(ErrorCode::NotPermitted)) => {}
        other => panic!("{what} on the socket: {other:?}"),
    };
    refused(plain.input("nihongo", Want::BEST).map(drop), "typing");
    refused(plain.user_data().map(drop), "the user data");
    assert!(plain.status().is_ok(), "the connection stays usable");
    drop(plain);
    assert!(
        client.user_data().is_ok(),
        "the user data, through the Mach service"
    );

    // Killed, it is started again for the next request: by launchd, which
    // starts a job at most once in ten seconds (its ThrottleInterval), so
    // here, a moment after the first start, about ten seconds later.
    job.kill();
    let deadline = Instant::now() + Duration::from_secs(10);
    while client.is_connected() && client.status().is_ok() {
        assert!(Instant::now() < deadline, "the killed host still answers");
        std::thread::sleep(Duration::from_millis(20));
    }
    let killed = Instant::now();
    let mut again = connect(&endpoint, Duration::from_secs(20));
    wait_until_ready(&mut again);
    eprintln!(
        "started again and ready {:?} after the kill",
        killed.elapsed()
    );
    let second = again.host_pid().expect("the host's process id");
    assert_ne!(second, first, "a new host was started");
    assert_eq!(again.input("ne", Want::BEST).unwrap().kana, "ね");
    drop(again);
    drop(client);

    // The host's own status command is a client the host accepts; the same
    // program signed only by the linker is not.
    let (ready, said) = status(&host, &endpoint);
    assert!(ready, "{said}");
    let (ready, said) = status(Path::new(HOST), &endpoint);
    assert!(!ready, "{said}");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !job
        .log()
        .contains("client rejected: the peer is not signed as a program of tsubame")
    {
        assert!(
            Instant::now() < deadline,
            "no refusal in the host's log: {}",
            job.log()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(job);

    // A job of the same name whose program has the host's identifier and
    // other code (no hardened runtime, so another hash): refused by a
    // frontend that knows the host's hash, as the input method does.
    let (same_name, other) = signed_copy(
        Path::new(HOST),
        &programs.join("same-name"),
        "tsubame-host",
        HOST_ID,
        false,
    );
    assert_ne!(other, cdhash);
    let job = Job::load(&fixture, &endpoint, &label, &same_name, "same-name");
    let error = refusal(&endpoint);
    assert!(
        error.contains("not signed as tsubame's engine host"),
        "{error}"
    );
    drop(job);

    // A program signed with another identifier: refused by its identifier
    // alone, which is what a release build checks with its team.
    let (other_name, _) = signed_copy(
        Path::new(HOST),
        &programs.join("other-name"),
        "tsubame-host",
        "io.github.tattsun.tsubame.test.impostor",
        true,
    );
    let job = Job::load(&fixture, &endpoint, &label, &other_name, "other-name");
    let unpinned = fixture.endpoint.clone().with_service(&label).unwrap();
    let error = refusal(&unpinned);
    assert!(
        error.contains("not signed as tsubame's engine host"),
        "{error}"
    );
    drop(job);
}
