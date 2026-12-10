//! Worker processes: what one is given, what it cannot do, and how it ends.
//!
//! This file is both sides. Started by Cargo it runs the tests; started
//! again by them with `--probe` it is the worker, which tries to read a
//! file, write one, connect to a TCP port and start a process, and reports
//! each outcome over its pipe. (That is why the test has no harness: the
//! lockdown must run on the main thread, before any other thread exists,
//! as it does in a real worker.)
//!
//! The assertions are the table in `docs/ipc-security.md`, per operating
//! system, including what is *not* taken away. On macOS and Linux a second
//! run without the lockdown shows that the same probes succeed when nothing
//! stops them, so that a "denied" is a finding and not a broken probe.
//!
//! The TCP listener is on the loopback interface and exists only to have
//! something to be refused.
//!
//! Probe arguments: `<mode> <readable file> <writable directory> <tcp
//! port>`. Modes: `locked` (the normal sequence), `open` (no lockdown),
//! `stall` (locked, then sleeps), `none` (exits at once). The report is
//! lines of `name=value`, ended by `end=`; after it the probe echoes what
//! it is sent until the pipe closes.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tsubame_ipc::transport::Connection;
use tsubame_ipc::worker::{self, Worker, restriction};

const TIMEOUT: Duration = Duration::from_secs(30);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--probe") {
        probe(&args[1..]);
        return;
    }
    let tests: &[(&str, fn())] = &[
        (
            "a_locked_down_worker_has_only_what_it_was_given",
            a_locked_down_worker_has_only_what_it_was_given,
        ),
        #[cfg(unix)]
        (
            "the_probes_succeed_without_the_lockdown",
            the_probes_succeed_without_the_lockdown,
        ),
        (
            "a_killed_worker_is_noticed_at_once",
            a_killed_worker_is_noticed_at_once,
        ),
        (
            "dropping_the_handle_ends_the_worker",
            dropping_the_handle_ends_the_worker,
        ),
        (
            "a_program_must_be_named_by_its_full_path",
            a_program_must_be_named_by_its_full_path,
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

// --- the worker ---------------------------------------------------------------

fn outcome<T>(result: std::io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) => format!("denied:{:?}", error.kind()),
    }
}

fn say(channel: &Connection, name: &str, value: &str) {
    let _ = channel.write_all(format!("{name}={value}\n").as_bytes(), TIMEOUT);
}

/// The worker's `main`. `args` are the arguments after `--probe`.
fn probe(args: &[String]) {
    let Ok(mut inherited) = worker::inherit() else {
        std::process::exit(3);
    };
    let channel = &inherited.channel;
    let mode = args.first().map_or("locked", String::as_str);
    if mode == "none" {
        return;
    }
    if mode != "open" {
        match worker::lockdown() {
            Ok(bits) => say(channel, "restrictions", &format!("{bits:#x}")),
            Err(error) => {
                say(channel, "lockdown", error.0);
                say(channel, "end", "");
                std::process::exit(4);
            }
        }
    }
    if mode == "stall" {
        say(channel, "end", "");
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    if mode != "echo" {
        let readable = args.get(1).map_or("", String::as_str);
        let directory = args.get(2).map_or("", String::as_str);
        let port: u16 = args.get(3).and_then(|p| p.parse().ok()).unwrap_or(0);

        // What it was given still works.
        let mut head = [0u8; 4];
        let given = inherited.file.read(&mut head).map(|n| head[..n].to_vec());
        say(channel, "given-file", &format!("{given:?}"));
        say(
            channel,
            "thread",
            &outcome(
                std::thread::Builder::new()
                    .spawn(|| 6 * 7)
                    .and_then(|thread| thread.join().map_err(|_| std::io::ErrorKind::Other.into())),
            ),
        );
        let memory = vec![1u8; 32 << 20];
        say(
            channel,
            "memory",
            &memory
                .iter()
                .map(|&b| u64::from(b))
                .sum::<u64>()
                .to_string(),
        );

        // What it was not given.
        say(channel, "read-file", &outcome(std::fs::read(readable)));
        say(channel, "stat-file", &outcome(std::fs::metadata(readable)));
        say(
            channel,
            "list-directory",
            &outcome(std::fs::read_dir(directory)),
        );
        say(
            channel,
            "write-file",
            &outcome(std::fs::write(
                Path::new(directory).join("written-by-worker"),
                b"x",
            )),
        );
        say(
            channel,
            "tcp-connect",
            &outcome(std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
                Duration::from_secs(2),
            )),
        );
        say(
            channel,
            "udp-socket",
            &outcome(std::net::UdpSocket::bind(("127.0.0.1", 0))),
        );
        let program = std::env::current_exe().unwrap_or_default();
        // Without `--probe`, the child would run the tests; it never gets
        // that far where it matters.
        say(
            channel,
            "start-process",
            &outcome(
                std::process::Command::new(program)
                    .args(["--probe", "none"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .and_then(|mut child| child.wait()),
            ),
        );
        #[cfg(windows)]
        {
            // A file every user may read, and the user's own profile.
            let root = std::env::var("SystemRoot").unwrap_or_default();
            say(
                channel,
                "read-system-file",
                &outcome(std::fs::read(Path::new(&root).join("win.ini"))),
            );
        }
        say(
            channel,
            "environment",
            &std::env::vars_os().count().to_string(),
        );
    }
    say(channel, "end", "");
    let mut buffer = [0u8; 256];
    loop {
        match channel.read(&mut buffer, None) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if channel.write_all(&buffer[..n], TIMEOUT).is_err() {
                    return;
                }
            }
        }
    }
}

// --- the tests ----------------------------------------------------------------

/// A directory of this test's own, with a file in it.
struct Scratch {
    dir: PathBuf,
    file: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir =
            std::env::temp_dir().join(format!("tsubame-worker-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("secret.txt");
        File::create(&file).unwrap().write_all(b"GGUFdata").unwrap();
        Scratch { dir, file }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Reads the probe's report: lines up to `end`.
fn report(channel: &Connection) -> HashMap<String, String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut text = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        if let Some(end) = text.windows(5).position(|w| w == b"end=\n") {
            text.truncate(end);
            break;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "the probe did not finish its report");
        let n = channel
            .read(&mut buffer, Some(left))
            .expect("reading the report");
        assert!(
            n > 0,
            "the probe ended early; so far: {}",
            String::from_utf8_lossy(&text)
        );
        text.extend_from_slice(&buffer[..n]);
    }
    String::from_utf8(text)
        .unwrap()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

struct Probe {
    worker: Worker,
    channel: Connection,
    listener: TcpListener,
    scratch: Scratch,
}

fn start(mode: &str, name: &str) -> Probe {
    let scratch = Scratch::new(name);
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let args: Vec<OsString> = vec![
        "--probe".into(),
        mode.into(),
        scratch.file.clone().into_os_string(),
        scratch.dir.clone().into_os_string(),
        port.to_string().into(),
    ];
    let given = File::open(&scratch.file).unwrap();
    let (worker, channel) =
        Worker::spawn(&std::env::current_exe().unwrap(), &args, Some(given)).unwrap();
    Probe {
        worker,
        channel,
        listener,
        scratch,
    }
}

fn wait_for_exit(worker: &mut Worker) {
    let deadline = Instant::now() + TIMEOUT;
    while !worker.has_exited() {
        assert!(Instant::now() < deadline, "the worker did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn denied(report: &HashMap<String, String>, what: &str) -> bool {
    let value = report
        .get(what)
        .unwrap_or_else(|| panic!("the probe did not report {what}: {report:?}"));
    value.starts_with("denied")
}

fn a_locked_down_worker_has_only_what_it_was_given() {
    let mut probe = start("locked", "locked");
    let report = report(&probe.channel);
    eprintln!("locked-down worker: {report:?}");
    assert!(!report.contains_key("lockdown"), "{report:?}");
    let bits = u16::from_str_radix(report["restrictions"].trim_start_matches("0x"), 16).unwrap();

    // What it was given works: the file (through the handle, not the
    // name), threads, memory, and the pipe this report came over.
    assert_eq!(report["given-file"], "Ok([71, 71, 85, 70])");
    assert_eq!(report["thread"], "ok");
    assert_eq!(report["memory"], (32u64 << 20).to_string());

    // What it was not given.
    assert!(bits & restriction::PRIORITY != 0, "{bits:#x}");
    assert!(bits & restriction::FILES != 0, "{bits:#x}");
    assert!(bits & restriction::PROCESSES != 0, "{bits:#x}");
    assert!(denied(&report, "read-file"), "{report:?}");
    assert!(denied(&report, "list-directory"), "{report:?}");
    assert!(denied(&report, "write-file"), "{report:?}");
    assert!(!probe.scratch.dir.join("written-by-worker").exists());
    assert!(denied(&report, "start-process"), "{report:?}");

    #[cfg(unix)]
    {
        assert_eq!(bits, restriction::ALL, "{bits:#x}");
        assert!(denied(&report, "tcp-connect"), "{report:?}");
        assert!(denied(&report, "udp-socket"), "{report:?}");
        // Nobody reached the listener.
        assert!(probe.listener.accept().is_err());
        assert_eq!(report["environment"], "0");
    }
    #[cfg(target_os = "macos")]
    assert!(denied(&report, "stat-file"), "{report:?}");
    #[cfg(windows)]
    {
        // The gaps that `docs/ipc-security.md` admits to, asserted so that
        // the document cannot drift from the code: a file that every user
        // may read can be read, and the process itself does not block
        // sockets (the installer's firewall rule does).
        assert_eq!(bits & restriction::SOCKETS, 0);
        assert_eq!(report["read-system-file"], "ok", "{report:?}");
        let _ = &probe.listener;
    }

    // The pipe still works both ways after all that.
    probe.channel.write_all(b"ping", TIMEOUT).unwrap();
    let mut buffer = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        got += probe
            .channel
            .read(&mut buffer[got..], Some(TIMEOUT))
            .unwrap();
    }
    assert_eq!(&buffer, b"ping");

    // Closing the host's end ends the worker.
    probe.channel.shutdown();
    drop(probe.channel);
    wait_for_exit(&mut probe.worker);
}

/// The same probes with nothing taken away: each finds what it looks for.
/// (On Windows the restrictions are applied by the parent, to every worker,
/// so there is no such run.)
#[cfg(unix)]
fn the_probes_succeed_without_the_lockdown() {
    let mut probe = start("open", "open");
    let report = report(&probe.channel);
    assert!(!report.contains_key("restrictions"));
    for what in [
        "read-file",
        "stat-file",
        "list-directory",
        "write-file",
        "tcp-connect",
        "udp-socket",
        "start-process",
    ] {
        assert_eq!(report[what], "ok", "{what}: {report:?}");
    }
    assert!(probe.scratch.dir.join("written-by-worker").exists());
    assert!(probe.listener.accept().is_ok());
    // Even so, it got an empty environment and no descriptors but its own.
    assert_eq!(report["environment"], "0");
    drop(probe.channel);
    wait_for_exit(&mut probe.worker);
}

fn a_killed_worker_is_noticed_at_once() {
    let mut probe = start("stall", "stall");
    let _ = report(&probe.channel);
    assert!(!probe.worker.has_exited());
    assert_ne!(probe.worker.pid(), 0);
    let started = Instant::now();
    probe.worker.kill();
    // The read ends because the pipe closed, long before its timeout.
    let mut buffer = [0u8; 16];
    assert_eq!(probe.channel.read(&mut buffer, Some(TIMEOUT)).unwrap(), 0);
    assert!(started.elapsed() < Duration::from_secs(10));
    wait_for_exit(&mut probe.worker);
    // Killing it again does nothing.
    probe.worker.kill();
}

fn dropping_the_handle_ends_the_worker() {
    let probe = start("stall", "drop");
    let _ = report(&probe.channel);
    let Probe {
        worker, channel, ..
    } = probe;
    drop(worker);
    let mut buffer = [0u8; 16];
    assert_eq!(channel.read(&mut buffer, Some(TIMEOUT)).unwrap(), 0);
}

fn a_program_must_be_named_by_its_full_path() {
    assert!(Worker::spawn(Path::new("worker-probe"), &[], None).is_err());
    let missing = std::env::temp_dir().join("tsubame-no-such-worker");
    assert!(Worker::spawn(&missing, &[], None).is_err());
}
