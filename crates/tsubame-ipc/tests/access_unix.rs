//! Who can reach a host on Unix, and what a frontend refuses to connect to.
//!
//! The first group of tests needs no privileges and runs everywhere: wrong
//! modes, symbolic links, things in the socket's place, a second host, a
//! socket left behind by a crash.
//!
//! The second group needs a *second user* to play the attacker. It runs
//! only when `TSUBAME_TEST_SUDO=1` and `sudo` works without a password, as
//! on the CI runners: the test binary re-executes itself as `nobody` to act
//! as the other user (see `attacker`). Without that the tests say that they
//! were skipped.
#![cfg(unix)]

mod common;

use std::io::{Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt, symlink};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use common::{TestEndpoint, wait_for};
use tsubame_ipc::proto::Request;
use tsubame_ipc::proto::codec::encode_request;
use tsubame_ipc::transport::{Connection, Endpoint, Listener, TransportError, socket_path};

const TIMEOUT: Duration = Duration::from_secs(5);

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
}

fn socket_dir(endpoint: &Endpoint) -> PathBuf {
    socket_path(endpoint)
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn assert_untrusted<T: std::fmt::Debug>(result: Result<T, TransportError>, expected: &str) {
    match result {
        Err(TransportError::Untrusted(why)) => {
            assert!(
                why.contains(expected),
                "refused, but for another reason: {why}"
            );
        }
        other => panic!("expected the endpoint to be refused as untrusted, got {other:?}"),
    }
}

/// Accepts one connection on a thread, which gives it back when joined: the
/// host's end stays open until the test lets go of it. A host's end that is
/// closed while `Connection::connect` still runs is a case of its own
/// (`a_host_that_closes_at_once_is_a_failure_to_connect`): macOS no longer
/// says who such a peer was (`ENOTCONN` or `EINVAL`), nor sets an option on
/// the socket (`EINVAL`).
fn accept_one(listener: Listener) -> JoinHandle<Result<Connection, TransportError>> {
    std::thread::spawn(move || listener.accept())
}

#[test]
fn the_host_creates_a_private_directory_and_socket() {
    let test = TestEndpoint::new();
    let socket = socket_path(&test.endpoint).unwrap();
    let dir = socket.parent().unwrap();
    assert!(dir.starts_with(test.dir.as_ref().unwrap()));
    assert!(!dir.exists());

    let listener = Listener::bind(&test.endpoint).unwrap();
    assert_eq!(mode(dir), 0o700, "only the user may enter the directory");
    assert_eq!(mode(&socket), 0o600);
    assert!(
        std::fs::symlink_metadata(&socket)
            .unwrap()
            .file_type()
            .is_socket()
    );
    let lock = socket.with_extension("lock");
    assert_eq!(mode(&lock), 0o600);

    // A frontend of the same user connects, and each side has checked the
    // other.
    let accepting = accept_one(listener);
    let connection = Connection::connect(&test.endpoint, TIMEOUT).unwrap();
    assert_eq!(connection.peer().pid, Some(std::process::id()));
    let server_side = accepting.join().unwrap().unwrap();
    assert_eq!(server_side.peer().pid, Some(std::process::id()));
}

/// The longest path a socket may have: what `sun_path` holds (104 bytes on
/// macOS, 108 on Linux) less the terminating NUL.
const LONGEST_SOCKET_PATH: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

#[test]
fn a_socket_path_longer_than_a_socket_address_holds_is_refused_at_once() {
    let test = TestEndpoint::new();
    let root = test.dir.clone().unwrap();
    let probe = Endpoint::new().with_instance("x").unwrap();
    let below = socket_path(&probe.clone().with_base_dir(&root))
        .unwrap()
        .as_os_str()
        .len();
    // A base directory under `root` whose name makes the socket's path
    // exactly `len` bytes long.
    let endpoint = |len: usize| {
        let padding = len
            .checked_sub(below + 1)
            .filter(|&n| n > 0)
            .expect("the test's directory leaves room");
        let base = root.join("p".repeat(padding));
        std::fs::create_dir_all(&base).unwrap();
        let endpoint = probe.clone().with_base_dir(&base);
        assert_eq!(socket_path(&endpoint).unwrap().as_os_str().len(), len);
        endpoint
    };

    // As long as it may be: served and reached.
    let longest = endpoint(LONGEST_SOCKET_PATH);
    let listener = Listener::bind(&longest).unwrap();
    let accepting = accept_one(listener);
    // Open until the host has taken it: macOS cannot say who a client that
    // has left was, so the host would skip it and wait for the next one.
    let _client = Connection::connect(&longest, TIMEOUT).unwrap();
    accepting.join().unwrap().unwrap();

    // One byte longer: both ends say so before anything is created, where
    // a host would otherwise find no way to listen and a frontend no host.
    let too_long = endpoint(LONGEST_SOCKET_PATH + 1);
    let dir = socket_dir(&too_long);
    for result in [
        Listener::bind(&too_long).map(drop),
        Connection::connect(&too_long, TIMEOUT).map(drop),
    ] {
        match result {
            Err(TransportError::InvalidEndpoint(why)) => assert!(why.contains("longer"), "{why}"),
            other => panic!("expected the path to be refused, got {other:?}"),
        }
    }
    assert!(!dir.exists(), "nothing was created");
}

/// The endpoint a real host serves, and its sandboxed counterpart, fit in
/// the per-user directory this system gives them (on macOS: the temporary
/// directory from `confstr`, which takes about half of the limit).
#[test]
fn the_endpoints_of_a_real_host_fit_where_they_are_served() {
    for endpoint in [Endpoint::new(), Endpoint::new().sandboxed()] {
        let socket = socket_path(&endpoint).unwrap();
        let len = socket.as_os_str().len();
        assert!(
            len <= LONGEST_SOCKET_PATH,
            "{len} bytes: {}",
            socket.display()
        );
    }
}

#[test]
fn a_directory_open_to_others_is_never_used() {
    for bits in [0o755, 0o750, 0o701, 0o777] {
        let test = TestEndpoint::new();
        let dir = socket_dir(&test.endpoint);
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(bits)).unwrap();

        // Neither end uses it, and neither "repairs" it: whoever made it
        // that way may already have put something inside.
        assert_untrusted(Listener::bind(&test.endpoint), "accessible to other users");
        assert_untrusted(
            Connection::connect(&test.endpoint, TIMEOUT),
            "accessible to other users",
        );
        assert_eq!(mode(&dir), bits);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
}

#[test]
fn a_symbolic_link_in_place_of_the_directory_is_never_followed() {
    let test = TestEndpoint::new();
    let dir = socket_dir(&test.endpoint);
    // A perfectly private directory, but reached through a link that
    // somebody else could have planted.
    let elsewhere = test.dir.as_ref().unwrap().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&elsewhere, &dir).unwrap();

    assert_untrusted(Listener::bind(&test.endpoint), "not a directory");
    assert_untrusted(
        Connection::connect(&test.endpoint, TIMEOUT),
        "not a directory",
    );
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

    // A plain file in its place is refused the same way.
    std::fs::remove_file(&dir).unwrap();
    std::fs::write(&dir, b"").unwrap();
    assert_untrusted(Listener::bind(&test.endpoint), "not a directory");
    assert_untrusted(
        Connection::connect(&test.endpoint, TIMEOUT),
        "not a directory",
    );
}

#[test]
fn something_else_in_place_of_the_socket_is_refused_and_left_alone() {
    let test = TestEndpoint::new();
    let socket = socket_path(&test.endpoint).unwrap();
    let dir = socket.parent().unwrap();
    std::fs::create_dir(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    // A regular file.
    std::fs::write(&socket, b"not a socket").unwrap();
    assert_untrusted(Listener::bind(&test.endpoint), "not a socket");
    assert_untrusted(Connection::connect(&test.endpoint, TIMEOUT), "not a socket");
    assert_eq!(std::fs::read(&socket).unwrap(), b"not a socket");
    std::fs::remove_file(&socket).unwrap();

    // A link to a live socket somewhere else.
    let other = test.dir.as_ref().unwrap().join("other.sock");
    let _other_listener = UnixListener::bind(&other).unwrap();
    symlink(&other, &socket).unwrap();
    assert_untrusted(Listener::bind(&test.endpoint), "not a socket");
    assert_untrusted(Connection::connect(&test.endpoint, TIMEOUT), "not a socket");
    assert!(other.exists(), "the link's target was not touched");
}

#[test]
fn a_second_host_is_detected_and_a_dead_one_is_replaced() {
    let test = TestEndpoint::new();
    let socket = socket_path(&test.endpoint).unwrap();

    // Nothing there yet.
    assert!(matches!(
        Connection::connect(&test.endpoint, TIMEOUT),
        Err(TransportError::NotRunning)
    ));

    let first = Listener::bind(&test.endpoint).unwrap();
    assert!(matches!(
        Listener::bind(&test.endpoint),
        Err(TransportError::AlreadyRunning)
    ));

    // Even if the socket file disappears under a running host, a second one
    // does not take its place: the lock, not the file, says who is alive.
    std::fs::remove_file(&socket).unwrap();
    assert!(matches!(
        Listener::bind(&test.endpoint),
        Err(TransportError::AlreadyRunning)
    ));
    drop(first);

    // A host that died without cleaning up leaves a socket nobody listens
    // on. A frontend sees "not running", not an error ...
    drop(UnixListener::bind(&socket).unwrap());
    assert!(socket.exists());
    assert!(matches!(
        Connection::connect(&test.endpoint, TIMEOUT),
        Err(TransportError::NotRunning)
    ));
    // ... and the next host takes over.
    let second = Listener::bind(&test.endpoint).unwrap();
    let accepting = accept_one(second);
    // Kept open until the host has seen it: a client that is gone before
    // the host looks is skipped, not accepted.
    let client = Connection::connect(&test.endpoint, TIMEOUT).unwrap();
    accepting.join().unwrap().unwrap();
    drop(client);
    // A clean exit removes the socket.
    assert!(wait_for(TIMEOUT, || !socket.exists()));
}

#[test]
fn closing_a_listener_unblocks_accept() {
    let test = TestEndpoint::new();
    let listener = Listener::bind(&test.endpoint).unwrap();
    let closer = listener.closer();
    let accepting = std::thread::spawn(move || listener.accept().map(|_| ()));
    std::thread::sleep(Duration::from_millis(50));
    let started = Instant::now();
    closer.close();
    assert!(matches!(
        accepting.join().unwrap(),
        Err(TransportError::Closed)
    ));
    assert!(started.elapsed() < TIMEOUT);
}

#[test]
fn a_listener_whose_socket_was_deleted_says_so_and_can_still_be_closed() {
    let test = TestEndpoint::new();
    let mut listener = Listener::bind(&test.endpoint).unwrap();
    listener.set_upkeep_interval(Duration::from_millis(20));
    let socket = socket_path(&test.endpoint).unwrap();
    listener.upkeep().unwrap();

    // Somebody deletes the socket: a cleaner of temporary files, or the
    // user. No frontend can find the host any more.
    std::fs::remove_file(&socket).unwrap();
    assert!(matches!(
        listener.upkeep(),
        Err(TransportError::EndpointLost)
    ));
    // A waiting accept() finds out by itself ...
    let started = Instant::now();
    assert!(matches!(
        listener.accept(),
        Err(TransportError::EndpointLost)
    ));
    assert!(started.elapsed() < TIMEOUT);

    // ... and closing still wakes it, although there is no socket left to
    // connect to.
    listener.set_upkeep_interval(Duration::from_secs(3600));
    let closer = listener.closer();
    let accepting = std::thread::spawn(move || {
        let result = listener.accept();
        (listener, result)
    });
    std::thread::sleep(Duration::from_millis(50));
    closer.close();
    let (listener, result) = accepting.join().unwrap();
    assert!(matches!(result, Err(TransportError::Closed)));

    // Something else takes the name. The old listener leaves it alone when
    // it goes.
    let replacement = UnixListener::bind(&socket).unwrap();
    drop(listener);
    assert!(
        std::fs::symlink_metadata(&socket)
            .unwrap()
            .file_type()
            .is_socket()
    );
    drop(replacement);
}

#[test]
fn upkeep_marks_the_endpoint_as_in_use() {
    let test = TestEndpoint::new();
    let listener = Listener::bind(&test.endpoint).unwrap();
    let socket = socket_path(&test.endpoint).unwrap();
    let lock = socket.with_extension("lock");
    let modified = |path: &Path| std::fs::symlink_metadata(path).unwrap().modified().unwrap();

    // Make the files look long unused, as far as a test can: the lock's
    // times can be set, the socket's only compared.
    let long_ago = SystemTime::now() - Duration::from_secs(30 * 24 * 3600);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_accessed(long_ago)
                .set_modified(long_ago),
        )
        .unwrap();
    let socket_before = modified(&socket);
    std::thread::sleep(Duration::from_millis(1100));

    let before = SystemTime::now() - Duration::from_secs(60);
    listener.upkeep().unwrap();
    assert!(modified(&lock) > before);
    assert!(modified(&socket) > socket_before);
    assert!(modified(socket.parent().unwrap()) > before);
    // The socket still works, with the modes it had.
    assert_eq!(mode(&socket), 0o600);
    assert_eq!(mode(socket.parent().unwrap()), 0o700);
    let accepting = accept_one(listener);
    // Kept until it has been accepted: a client that has already left is
    // skipped (macOS cannot say who it was), and accept would wait on.
    let client = Connection::connect(&test.endpoint, TIMEOUT).unwrap();
    accepting.join().unwrap().unwrap();
    drop(client);
}

/// Linux makes a connecting process wait while the listener's queue is
/// full. A frontend does not wait with it.
#[cfg(target_os = "linux")]
#[test]
fn connecting_to_a_host_that_has_stopped_accepting_times_out() {
    let test = TestEndpoint::new();
    // A host that never accepts.
    let _listener = Listener::bind(&test.endpoint).unwrap();

    let patience = Duration::from_millis(150);
    let mut refused = None;
    // Connections that are closed again still fill the queue until they are
    // accepted. The queue holds a few thousand at most.
    for _ in 0..100_000 {
        let started = Instant::now();
        match Connection::connect(&test.endpoint, patience) {
            Ok(connection) => drop(connection),
            Err(e) => {
                refused = Some((e, started.elapsed()));
                break;
            }
        }
    }
    let (error, waited) = refused.expect("the queue never filled up");
    assert!(matches!(error, TransportError::TimedOut), "{error:?}");
    assert!(waited >= patience, "{waited:?}");
    assert!(waited < patience + Duration::from_secs(2), "{waited:?}");
}

#[test]
fn what_a_peer_sent_before_leaving_is_still_delivered() {
    // A host that refuses a frontend says why and closes at once. The
    // frontend's first read comes after that, and must still see the
    // reply, not a bare disconnect (macOS refuses to set a timeout on a
    // socket whose peer has closed).
    let test = TestEndpoint::new();
    let listener = Listener::bind(&test.endpoint).unwrap();
    let accepting = accept_one(listener);
    let client = Connection::connect(&test.endpoint, TIMEOUT).unwrap();
    let host = accepting.join().unwrap().unwrap();
    host.write_all(b"goodbye", TIMEOUT).unwrap();
    drop(host);
    std::thread::sleep(Duration::from_millis(50));

    let mut received = Vec::new();
    let mut buf = [0u8; 4];
    loop {
        match client.read(&mut buf, Some(TIMEOUT)).unwrap() {
            0 => break,
            n => received.extend_from_slice(&buf[..n]),
        }
    }
    assert_eq!(received, b"goodbye");
    // Writing to the departed peer is an error, not a signal or a hang.
    assert!(client.write_all(b"anyone?", TIMEOUT).is_err());
}

#[test]
fn a_host_that_closes_at_once_is_a_failure_to_connect() {
    // A host with no room, or one that is stopping, closes a connection as
    // soon as it has accepted it, whatever the client is doing at that
    // moment. The client then gets a connection that has ended, or an I/O
    // error: a frontend tries again soon. It must not get a finding about
    // the endpoint, after which a frontend stays away from it for long
    // (inline.rs, `Link::failed`).
    const ROUNDS: usize = 300;
    let test = TestEndpoint::new();
    let listener = Listener::bind(&test.endpoint).unwrap();
    let closer = listener.closer();
    let host = std::thread::spawn(move || while listener.accept().is_ok() {});
    let mut refused = 0;
    for round in 0..ROUNDS {
        match Connection::connect(&test.endpoint, TIMEOUT) {
            Ok(client) => {
                let ended = client.read(&mut [0u8; 4], Some(TIMEOUT));
                assert!(matches!(ended, Ok(0)), "round {round}: {ended:?}");
            }
            Err(TransportError::Io(_)) => refused += 1,
            Err(other) => panic!("round {round}: {other:?}"),
        }
    }
    println!("{refused} of {ROUNDS} connections ended before the client had checked them");
    closer.close();
    host.join().unwrap();
}

// ---------------------------------------------------------------------------
// Tests with a second user
// ---------------------------------------------------------------------------

const ATTACK_ENV: &str = "TSUBAME_TEST_ATTACK";
const ATTACK_PATH_ENV: &str = "TSUBAME_TEST_ATTACK_PATH";

/// Not a test of its own: the part of the tests below that runs as another
/// user. The test binary is re-executed under `sudo -u nobody` with this
/// function selected, and reports through its standard output.
#[test]
#[ignore = "helper: runs as another user on behalf of the tests below"]
fn attacker() {
    let Ok(role) = std::env::var(ATTACK_ENV) else {
        return;
    };
    let path = PathBuf::from(std::env::var(ATTACK_PATH_ENV).unwrap());
    match role.as_str() {
        // Connect straight to the victim's socket, the way a program that
        // ignores every client-side check would, and say hello.
        "connect" => {
            let mut stream = match UnixStream::connect(&path) {
                Ok(stream) => stream,
                Err(e) => {
                    println!("ATTACK-RESULT:connect-failed:{:?}", e.kind());
                    return;
                }
            };
            let mut hello = Vec::new();
            encode_request(
                1,
                &Request::Hello {
                    min_version: 1,
                    max_version: 1,
                },
                &mut hello,
            )
            .unwrap();
            let _ = stream.write_all(&hello);
            match read_some(&mut stream, Duration::from_secs(5)) {
                Some(0) => println!("ATTACK-RESULT:closed-without-data"),
                Some(n) => println!("ATTACK-RESULT:got-{n}-bytes"),
                None => println!("ATTACK-RESULT:left-waiting"),
            }
        }
        // Pretend to be the victim's host: listen where the victim's
        // frontend will look, and record whether it ever sends anything.
        "serve" => {
            let listener = match UnixListener::bind(&path) {
                Ok(listener) => listener,
                Err(e) => {
                    println!("ATTACK-RESULT:bind-failed:{:?}", e.kind());
                    return;
                }
            };
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut received = 0usize;
            while Instant::now() < deadline {
                if let Ok((mut stream, _)) = listener.accept() {
                    received += read_some(&mut stream, Duration::from_secs(2)).unwrap_or(0);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            println!("ATTACK-RESULT:received-{received}-bytes");
        }
        other => panic!("unknown attacker role {other}"),
    }
}

/// Reads once from `stream`, waiting up to `patience`: the number of bytes,
/// 0 if the peer closed the connection, `None` if nothing happened.
///
/// Polls a non-blocking socket rather than setting a receive timeout:
/// macOS refuses to set socket options once the peer has closed, which is
/// exactly the case these tests are about.
fn read_some(stream: &mut UnixStream, patience: Duration) -> Option<usize> {
    stream.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + patience;
    let mut buf = [0u8; 64];
    loop {
        match stream.read(&mut buf) {
            Ok(n) => return Some(n),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // Reset by a peer that closed with our bytes unread.
            Err(_) => return Some(0),
        }
    }
}

/// Everything the tests with a second user need: a world-reachable base
/// directory (the attacker must be able to get as far as the socket
/// directory for the test to mean anything) and a copy of this test binary
/// that the other user can execute.
struct Arena {
    base: PathBuf,
    binary: PathBuf,
    endpoint: Endpoint,
}

fn sudo(args: &[&str]) -> bool {
    Command::new("sudo")
        .arg("-n")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

impl Arena {
    /// `None`, after saying so, where the tests cannot run.
    fn new(test: &str) -> Option<Arena> {
        if std::env::var("TSUBAME_TEST_SUDO").as_deref() != Ok("1") {
            eprintln!(
                "{test}: SKIPPED (needs a second user; set TSUBAME_TEST_SUDO=1 where passwordless sudo exists)"
            );
            return None;
        }
        assert!(
            sudo(&["-u", "nobody", "true"]),
            "TSUBAME_TEST_SUDO=1 but `sudo -n -u nobody true` does not work"
        );
        // /tmp rather than the per-user temporary directory, which other
        // users cannot even enter on macOS.
        let base = PathBuf::from(format!("/tmp/tsbs{}{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir(&base).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        let binary = base.join("attacker");
        std::fs::copy(std::env::current_exe().unwrap(), &binary).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        let endpoint = Endpoint::new().with_base_dir(&base);
        Some(Arena {
            base,
            binary,
            endpoint,
        })
    }

    fn attack_command(&self, role: &str, path: &Path) -> Command {
        let mut command = Command::new("sudo");
        command
            .args(["-n", "-u", "nobody", "env"])
            .arg(format!("{ATTACK_ENV}={role}"))
            .arg(format!("{ATTACK_PATH_ENV}={}", path.display()))
            .arg(&self.binary)
            .args(["--ignored", "--exact", "attacker", "--nocapture"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Runs the attacker to completion and returns what it reported.
    fn attack(&self, role: &str, path: &Path) -> String {
        result_line(&self.attack_command(role, path).output().unwrap())
    }
}

fn result_line(output: &std::process::Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .find_map(|line| line.split("ATTACK-RESULT:").nth(1))
        .unwrap_or_else(|| {
            panic!(
                "the attacker reported nothing:\n{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        })
        .to_string()
}

impl Drop for Arena {
    fn drop(&mut self) {
        // Some of what is in here belongs to the other user.
        let base = self.base.to_string_lossy().into_owned();
        if !sudo(&["rm", "-rf", &base]) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }
}

#[test]
fn another_user_cannot_reach_the_socket() {
    let Some(arena) = Arena::new("reach") else {
        return;
    };
    let listener = Listener::bind(&arena.endpoint).unwrap();
    let socket = socket_path(&arena.endpoint).unwrap();

    // The directory stops the other user before the socket is even looked
    // at.
    assert_eq!(
        arena.attack("connect", &socket),
        "connect-failed:PermissionDenied"
    );
    drop(listener);
}

#[test]
fn another_user_who_gets_to_the_socket_is_rejected_by_credentials() {
    let Some(arena) = Arena::new("creds") else {
        return;
    };
    let listener = Listener::bind(&arena.endpoint).unwrap();
    let socket = socket_path(&arena.endpoint).unwrap();

    // Take the file permissions out of the picture, as if they had been
    // set up wrongly: what remains is the check of the peer's credentials.
    std::fs::set_permissions(
        socket.parent().unwrap(),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o666)).unwrap();

    let accepting = std::thread::spawn(move || listener.accept().map(|_| ()));
    let report = arena.attack("connect", &socket);
    // The kernel let the other user connect; the host refused to talk.
    assert_eq!(report, "closed-without-data");
    match accepting.join().unwrap() {
        Err(TransportError::PeerRejected(why)) => assert!(why.contains("different user"), "{why}"),
        other => panic!("the host accepted another user: {other:?}"),
    }
}

#[test]
fn a_directory_created_by_another_user_is_never_used() {
    let Some(arena) = Arena::new("squat") else {
        return;
    };
    // The other user gets there first and creates the directory the host
    // would use, open to everyone so that the host could even work in it.
    std::fs::set_permissions(&arena.base, std::fs::Permissions::from_mode(0o777)).unwrap();
    let dir = socket_dir(&arena.endpoint);
    let dir_text = dir.to_string_lossy().into_owned();
    assert!(sudo(&["-u", "nobody", "mkdir", "-m", "0777", &dir_text]));

    assert_untrusted(Listener::bind(&arena.endpoint), "another user");
    assert_untrusted(
        Connection::connect(&arena.endpoint, TIMEOUT),
        "another user",
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

    // The same directory with modes that look right is still not ours.
    assert!(sudo(&["chmod", "0700", &dir_text]));
    assert!(matches!(
        Listener::bind(&arena.endpoint),
        Err(TransportError::Untrusted(_))
    ));
    assert!(matches!(
        Connection::connect(&arena.endpoint, TIMEOUT),
        Err(TransportError::Untrusted(_))
    ));
}

#[test]
fn a_frontend_never_talks_to_a_host_run_by_another_user() {
    let Some(arena) = Arena::new("fake") else {
        return;
    };
    // Our own directory, but open for a moment so that the other user can
    // plant a listening socket where our host's would be.
    let socket = socket_path(&arena.endpoint).unwrap();
    let dir = socket.parent().unwrap();
    std::fs::create_dir(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    let fake_host = arena.attack_command("serve", &socket).spawn().unwrap();
    assert!(wait_for(Duration::from_secs(5), || socket.exists()));
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    // First line: the socket file is not ours.
    assert_untrusted(
        Connection::connect(&arena.endpoint, TIMEOUT),
        "socket belongs to another user",
    );

    // Make the file ours, as if the attacker had found a way around that
    // too. The connection now succeeds at the socket level, and the check
    // of the peer's credentials is all that is left.
    let me = Command::new("id").arg("-u").output().unwrap();
    let me = String::from_utf8_lossy(&me.stdout).trim().to_string();
    assert!(sudo(&["chown", &me, &socket.to_string_lossy()]));
    assert_untrusted(
        Connection::connect(&arena.endpoint, TIMEOUT),
        "different user",
    );

    // The fake host saw connections but never a single byte.
    let output = fake_host.wait_with_output().unwrap();
    assert_eq!(result_line(&output), "received-0-bytes");
}
