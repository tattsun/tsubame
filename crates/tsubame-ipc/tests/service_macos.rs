//! macOS: an endpoint that names a Mach service, without launchd.
//!
//! A test process is not started by a launchd job, so launchd keeps no Mach
//! service for it: the listener must say so once and go on serving its
//! socket, and a frontend that asks for a service nobody serves must be
//! told that no host is running. The exchange itself (a request, the
//! socket pair, the checks of both sides) is tested in the module, through
//! an anonymous XPC listener; the whole way through launchd in
//! `crates/tsubame-host/tests/launchd.rs`.
#![cfg(target_os = "macos")]

mod common;

use std::sync::mpsc;
use std::time::Duration;

use common::TestEndpoint;
use tsubame_ipc::transport::{Connection, Endpoint, Listener, TransportError};

const TIMEOUT: Duration = Duration::from_secs(10);

fn unowned(n: u32) -> String {
    format!(
        "io.github.tattsun.tsubame.test.unowned{}x{n}",
        std::process::id()
    )
}

#[test]
fn a_service_launchd_does_not_keep_is_reported_once_and_the_socket_is_served() {
    let test = TestEndpoint::new();
    let endpoint = test.endpoint.clone().with_service(&unowned(1)).unwrap();
    let listener = Listener::bind(&endpoint).expect("the listener binds");
    let (results, received) = mpsc::channel();
    let accepting = std::thread::spawn(move || {
        for _ in 0..2 {
            let result = listener.accept();
            let done = result.is_ok();
            results.send(result).unwrap();
            if done {
                break;
            }
        }
    });
    match received.recv_timeout(TIMEOUT).expect("accept returns") {
        Err(TransportError::ServiceUnavailable(why)) => {
            assert!(why.contains("launchd"), "{why}");
        }
        other => panic!("expected the service to be reported, got {other:?}"),
    }
    // The socket is served all the same.
    let client = Connection::connect(&test.endpoint, TIMEOUT).expect("the socket is served");
    let accepted = received
        .recv_timeout(TIMEOUT)
        .expect("accept returns")
        .expect("a connection");
    assert_eq!(accepted.peer().pid, Some(std::process::id()));
    drop(client);
    accepting.join().unwrap();
}

#[test]
fn a_frontend_asking_a_service_nobody_serves_finds_no_host() {
    let endpoint = Endpoint::new().with_service(&unowned(2)).unwrap();
    match Connection::connect(&endpoint, TIMEOUT) {
        Err(TransportError::NotRunning) => {}
        other => panic!("expected no host, got {other:?}"),
    }
}

#[test]
fn service_names_are_checked_and_belong_to_the_ordinary_endpoint() {
    for bad in ["", "1x", "a b", "a/b", "ä"] {
        assert!(
            matches!(
                Endpoint::new().with_service(bad),
                Err(TransportError::InvalidEndpoint(_))
            ),
            "{bad:?}"
        );
    }
    let endpoint = Endpoint::new()
        .with_service("io.github.tattsun.tsubame.host")
        .unwrap();
    assert_eq!(endpoint.service(), Some("io.github.tattsun.tsubame.host"));
    let args: Vec<String> = endpoint
        .host_args()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args, ["--mach-service", "io.github.tattsun.tsubame.host"]);
    // The sandboxed counterpart is reached through its own socket only.
    assert_eq!(endpoint.sandboxed().service(), None);
}
