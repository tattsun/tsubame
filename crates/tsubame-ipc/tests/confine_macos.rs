//! macOS: the engine host's own sandbox (`tsubame_ipc::confine`), tried
//! from inside.
//!
//! The kernel's answers to questions without an address (`sandbox_check`,
//! in `packaging/macos/check-inference.sh`) cannot show all of it: the
//! profile refuses IP networking, and Unix sockets stay allowed. The host
//! itself has no code to try any of it with. So a copy of this test takes
//! the sandbox as the host does as it starts, and tries.
//!
//! These must be refused: TCP and UDP on the loopback interface, the
//! system's resolver of names, starting a program and looking up Launch
//! Services; and, asked of the kernel, Apple events, opening through Launch
//! Services and jobs for launchd. These must still work: a Unix socket,
//! reading a file, and looking up the system's notification service. A
//! second copy tries the same without the sandbox and must succeed, so that
//! a refusal is the sandbox's and not a broken probe.
#![cfg(target_os = "macos")]

use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_int};
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::Command;
use std::time::Duration;

use tsubame_ipc::confine::{self, protection};

unsafe extern "C" {
    /// `<servers/bootstrap.h>`: this process's bootstrap port.
    static bootstrap_port: libc::mach_port_t;
    fn bootstrap_look_up(
        port: libc::mach_port_t,
        name: *const c_char,
        found: *mut libc::mach_port_t,
    ) -> c_int;
    /// In libSystem: 1 if `operation` is denied to process `pid`.
    fn sandbox_check(pid: libc::pid_t, operation: *const c_char, filter: c_int, ...) -> c_int;
}

/// Looks up a Mach service by name: `ok`, or the bootstrap server's code.
fn look_up(name: &CStr) -> String {
    let mut port: libc::mach_port_t = 0;
    // SAFETY: `bootstrap_port` is set up by libSystem before `main`; the
    // name is NUL-terminated and `port` a valid place for the answer.
    let rc = unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &raw mut port) };
    if rc == 0 {
        "ok".to_string()
    } else {
        format!("refused:{rc}")
    }
}

/// What the kernel says of `operation` for this process, with no argument:
/// `denied` or `allowed`.
fn kernel(operation: &CStr) -> &'static str {
    // SAFETY: the operation is a NUL-terminated name; with no filter
    // (`SANDBOX_FILTER_NONE`, 0) no further argument is read.
    match unsafe { sandbox_check(libc::getpid(), operation.as_ptr(), 0) } {
        1 => "denied",
        _ => "allowed",
    }
}

/// Set in a copy of this test: `confined` or `open`, the port of the
/// test's listeners, and a folder for a Unix socket.
const PROBE: &str = "TSUBAME_TEST_CONFINE_PROBE";
const TEST: &str = "the_hosts_sandbox_refuses_ip_networking_and_leaves_the_rest";

fn outcome<T>(result: &std::io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) => format!(
            "refused:{}",
            error
                .raw_os_error()
                .map_or_else(|| format!("{:?}", error.kind()), |code| code.to_string())
        ),
    }
}

/// The copy's side: one `name=outcome` line each.
fn probe(spec: &str) {
    let mut parts = spec.splitn(3, ' ');
    let (mode, port, dir) = (
        parts.next().unwrap(),
        parts.next().unwrap().parse::<u16>().unwrap(),
        parts.next().unwrap(),
    );
    if mode == "confined" {
        let protections = confine::confine(false);
        println!("probe:held={:#x}", protections.held);
        println!("probe:wanted={:#x}", protections.wanted);
    }
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(2));
    println!("probe:tcp-connect={}", outcome(&tcp));
    let listen = TcpListener::bind("127.0.0.1:0");
    println!("probe:tcp-listen={}", outcome(&listen));
    let udp = UdpSocket::bind("127.0.0.1:0").and_then(|socket| socket.send_to(b"x", address));
    println!("probe:udp-send={}", outcome(&udp));
    let path = format!("{dir}/{mode}.sock");
    let unix = UnixListener::bind(&path).and_then(|listener| {
        let stream = UnixStream::connect(&path)?;
        drop(listener);
        Ok(stream)
    });
    println!("probe:unix-socket={}", outcome(&unix));
    let file = std::fs::read("/etc/hosts");
    println!("probe:read-file={}", outcome(&file));
    let resolver = UnixStream::connect("/var/run/mDNSResponder");
    println!("probe:resolver-socket={}", outcome(&resolver));
    let program = Command::new("/usr/bin/true").status();
    println!("probe:start-program={}", outcome(&program));
    for (name, service) in [
        (
            "look-up-launch-services",
            c"com.apple.coreservices.launchservicesd",
        ),
        ("look-up-resolver", c"com.apple.dnssd.service"),
        (
            "look-up-notifications",
            c"com.apple.system.notification_center",
        ),
    ] {
        println!("probe:{name}={}", look_up(service));
    }
    for (name, operation) in [
        ("apple-events", c"appleevent-send"),
        ("launch-services-open", c"lsopen"),
        ("launchd-job", c"job-creation"),
    ] {
        println!("probe:{name}={}", kernel(operation));
    }
}

/// Runs a copy of this test in `mode`; what it reported.
fn run(mode: &str, port: u16, dir: &std::path::Path) -> BTreeMap<String, String> {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env(PROBE, format!("{mode} {port} {}", dir.display()))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "the {mode} copy failed:\n{text}");
    let report: BTreeMap<String, String> = text
        .lines()
        // Anywhere in a line: the test harness writes `test <name> ... `
        // in front of the copy's first one.
        .filter_map(|line| line.find("probe:").map(|at| &line[at + "probe:".len()..]))
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    println!("{mode}: {report:?}");
    report
}

#[test]
fn the_hosts_sandbox_refuses_ip_networking_and_leaves_the_rest() {
    if let Ok(spec) = std::env::var(PROBE) {
        probe(&spec);
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let udp = UdpSocket::bind(("127.0.0.1", port)).unwrap();
    udp.set_nonblocking(true).unwrap();
    // Short: a Unix socket's path has a limit of about 100 bytes.
    let dir = std::path::PathBuf::from(format!("/tmp/tsubame-confine-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let confined = run("confined", port, &dir);
    let reached = listener.accept().is_ok();
    let mut datagram = [0u8; 8];
    let received = udp.recv(&mut datagram).is_ok();

    let open = run("open", port, &dir);
    let reached_open = (0..50).any(|_| {
        let accepted = listener.accept().is_ok();
        if !accepted {
            std::thread::sleep(Duration::from_millis(20));
        }
        accepted
    });
    let mut received_open = false;
    for _ in 0..50 {
        match udp.recv(&mut datagram) {
            Ok(_) => {
                received_open = true;
                break;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break,
        }
    }
    let _ = std::fs::remove_dir_all(&dir);

    let get = |report: &BTreeMap<String, String>, name: &str| {
        report
            .get(name)
            .cloned()
            .unwrap_or_else(|| "not reported".to_string())
    };
    let bit = format!("{:#x}", protection::NO_IP_NETWORK);
    assert_eq!(get(&confined, "wanted"), bit, "{confined:?}");
    assert_eq!(get(&confined, "held"), bit, "{confined:?}");
    // Refused inside the sandbox; nothing arrived.
    for name in [
        "tcp-connect",
        "tcp-listen",
        "udp-send",
        "resolver-socket",
        "start-program",
        "look-up-launch-services",
        "look-up-resolver",
    ] {
        assert!(
            get(&confined, name).starts_with("refused"),
            "{name} inside the sandbox: {confined:?}"
        );
    }
    assert!(!reached, "the listener was reached from inside the sandbox");
    assert!(!received, "a datagram arrived from inside the sandbox");
    for name in ["apple-events", "launch-services-open", "launchd-job"] {
        assert_eq!(
            get(&confined, name),
            "denied",
            "{name} inside the sandbox: {confined:?}"
        );
        assert_eq!(
            get(&open, name),
            "allowed",
            "{name} without the sandbox: {open:?}"
        );
    }
    // What the host needs still works.
    for name in ["unix-socket", "read-file", "look-up-notifications"] {
        assert_eq!(
            get(&confined, name),
            "ok",
            "{name} inside the sandbox: {confined:?}"
        );
    }
    // The control: without the sandbox, all of it works.
    for name in [
        "tcp-connect",
        "tcp-listen",
        "udp-send",
        "unix-socket",
        "read-file",
        "resolver-socket",
        "start-program",
        "look-up-launch-services",
        "look-up-resolver",
        "look-up-notifications",
    ] {
        assert_eq!(
            get(&open, name),
            "ok",
            "{name} without the sandbox: {open:?}"
        );
    }
    assert!(
        reached_open,
        "the listener was not reached without the sandbox"
    );
    assert!(received_open, "no datagram arrived without the sandbox");
}
