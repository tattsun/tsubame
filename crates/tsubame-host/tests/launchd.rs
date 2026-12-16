//! macOS: the host as a launchd agent, reached through the Mach service its
//! job declares, the way tsubame's sandboxed programs reach it.
//!
//! The test loads a job of its own into the user's GUI domain
//! (`launchctl bootstrap gui/<uid>`) and removes it at the end. It changes
//! the user's launchd domain while it runs, so it runs only when
//! `TSUBAME_TEST_LAUNCHD=1`, as on the CI runners; otherwise it says that it
//! was skipped.
#![cfg(target_os = "macos")]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::Fixture;
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::proto::{EngineState, Want};
use tsubame_ipc::transport::Endpoint;

const HOST: &str = env!("CARGO_BIN_EXE_tsubame-host");

fn enabled() -> bool {
    if std::env::var_os("TSUBAME_TEST_LAUNCHD").is_some_and(|value| value == "1") {
        return true;
    }
    eprintln!("skipped: set TSUBAME_TEST_LAUNCHD=1 to load a launchd job for this test");
    false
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
    /// Loads a job that runs the host for `endpoint` with the fixture's
    /// dictionary when its Mach service is first looked up, as the
    /// installed agent does (without starting it at load).
    fn load(fixture: &Fixture, endpoint: &Endpoint, label: &str) -> Job {
        let domain = format!("gui/{}", uid());
        let log = fixture.dir.join("host.log");
        let mut arguments = vec![
            HOST.to_string(),
            "serve".to_string(),
            "--dict".to_string(),
            fixture.dictionary.to_string_lossy().into_owned(),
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
        let output = Command::new("/bin/launchctl")
            .arg("bootstrap")
            .arg(&domain)
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "launchctl bootstrap {domain}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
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

#[test]
fn a_launchd_job_serves_its_mach_service_and_is_started_again_on_demand() {
    if !enabled() {
        return;
    }
    let fixture = Fixture::new();
    let label = format!("io.github.tattsun.tsubame.test.h{}", std::process::id());
    let endpoint = fixture.endpoint.clone().with_service(&label).unwrap();
    let job = Job::load(&fixture, &endpoint, &label);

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

    // The same host serves its socket, for everything that is not
    // sandboxed (the command-line tools).
    let plain = connect(&fixture.endpoint, Duration::from_secs(5));
    assert_eq!(plain.host_pid(), Some(first));
    assert!(exists(
        &tsubame_ipc::transport::socket_path(&fixture.endpoint).unwrap()
    ));
    drop(plain);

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
}
