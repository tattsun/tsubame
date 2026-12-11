//! The client against a scripted host: what a frontend sees when the host
//! behaves, misbehaves, stalls or dies. Runs over the real transport on every
//! platform.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use common::{FakeHost, Peer, TestEndpoint, wait_for};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::codec::EncodeError;
use tsubame_ipc::proto::{
    Candidate, Composition, EngineState, ErrorCode, MAX_FRAME_LEN, MAX_READING_BYTES, Reply,
    Request, Update, UpdateSource, Want,
};
use tsubame_ipc::transport::TransportError;

fn composition(revision: u32, text: &str) -> Reply {
    Reply::Composition(Composition {
        revision,
        kana: "か".to_string(),
        pending: String::new(),
        reading: "か".to_string(),
        candidates: vec![candidate(text)],
        truncated: false,
        suggestions: Vec::new(),
    })
}

fn candidate(text: &str) -> Candidate {
    Candidate {
        text: text.to_string(),
        cost: 0,
        segments: Vec::new(),
    }
}

fn update(revision: u32, text: &str) -> Reply {
    Reply::Update(Update {
        revision,
        source: UpdateSource::Stub,
        candidates: vec![candidate(text)],
        truncated: false,
        last: true,
    })
}

fn options(call_timeout: Duration) -> ClientOptions {
    ClientOptions {
        call_timeout,
        connect_timeout: Duration::from_secs(5),
        ..ClientOptions::default()
    }
}

/// Generous: the point of these tests is "long before the timeout", on CI
/// machines that can be slow.
const LONG: Duration = Duration::from_secs(20);

#[test]
fn calls_return_what_the_host_replies() {
    let test = TestEndpoint::new();
    let _host = FakeHost::start(&test.endpoint, |mut peer: Peer| {
        peer.greet();
        while let Some((seq, request)) = peer.recv() {
            let reply = match request {
                Request::Input { keys, want } => {
                    assert_eq!(keys, "ka");
                    assert_eq!(want, Want::top(3).with_segments());
                    composition(1, "蚊")
                }
                Request::Commit { text } => {
                    assert_eq!(text, "蚊");
                    Reply::Ack { revision: 2 }
                }
                Request::Cancel => Reply::Error(ErrorCode::NotReady),
                other => panic!("unexpected request {other:?}"),
            };
            peer.send(seq, &reply);
        }
    });

    let client = Client::connect(&test.endpoint, options(LONG)).unwrap();
    assert_eq!(client.protocol_version(), 1);
    assert_eq!(client.engine_state(), EngineState::Ready);
    assert!(client.is_connected());

    let composition = client.input("ka", Want::top(3).with_segments()).unwrap();
    assert_eq!(composition.revision, 1);
    assert_eq!(composition.candidates[0].text, "蚊");
    client.commit("蚊").unwrap();

    // An error the host can recover from leaves the connection usable.
    assert!(matches!(
        client.cancel(),
        Err(ClientError::Host(ErrorCode::NotReady))
    ));
    assert!(client.is_connected());

    // A request that breaks a limit is refused locally and nothing is sent.
    let too_long = "あ".repeat(MAX_READING_BYTES);
    let error = client.set_reading(&too_long, Want::BEST).unwrap_err();
    assert!(matches!(
        error,
        ClientError::InvalidRequest(EncodeError::FieldTooLong("reading"))
    ));
    assert!(!error.is_fatal());
    assert!(client.is_connected());
    client.commit("蚊").unwrap();
}

#[test]
fn no_host_is_reported_as_not_running() {
    let test = TestEndpoint::new();
    let started = Instant::now();
    let error = Client::connect(&test.endpoint, ClientOptions::default()).unwrap_err();
    assert!(
        matches!(error, ClientError::Connect(TransportError::NotRunning)),
        "{error:?}"
    );
    assert!(error.is_fatal());
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_host_that_dies_mid_call_is_reported_at_once() {
    let test = TestEndpoint::new();
    let disconnects = Arc::new(AtomicUsize::new(0));
    let _host = FakeHost::start(&test.endpoint, |mut peer: Peer| {
        peer.greet();
        // Take the request, then die without answering.
        let _ = peer.recv();
        peer.connection.shutdown();
    });

    let counter = Arc::clone(&disconnects);
    let client = Client::connect(
        &test.endpoint,
        ClientOptions {
            on_disconnect: Some(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
            ..options(LONG)
        },
    )
    .unwrap();

    let started = Instant::now();
    let error = client.input("k", Want::BEST).unwrap_err();
    assert!(matches!(error, ClientError::Disconnected), "{error:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the call waited for its {LONG:?} timeout instead of noticing the dead host"
    );
    assert!(!client.is_connected());

    // Later calls fail immediately, and the callback ran exactly once.
    let started = Instant::now();
    assert!(matches!(
        client.input("k", Want::BEST),
        Err(ClientError::Disconnected)
    ));
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(wait_for(Duration::from_secs(5), || {
        disconnects.load(Ordering::SeqCst) == 1
    }));
}

#[test]
fn a_host_that_stops_answering_costs_one_timeout() {
    let test = TestEndpoint::new();
    let (release, hold) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet();
        // Read the request and then do nothing until the test is over.
        let _ = peer.recv();
        let _ = hold.recv_timeout(Duration::from_secs(30));
    });

    let timeout = Duration::from_millis(200);
    let client = Client::connect(&test.endpoint, options(timeout)).unwrap();
    let started = Instant::now();
    let error = client.input("k", Want::BEST).unwrap_err();
    let elapsed = started.elapsed();
    assert!(matches!(error, ClientError::TimedOut), "{error:?}");
    assert!(elapsed >= timeout, "returned early after {elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "hung for {elapsed:?}");

    // The connection is given up: the host's state is unknown.
    assert!(!client.is_connected());
    let started = Instant::now();
    assert!(matches!(
        client.backspace(Want::BEST),
        Err(ClientError::Disconnected)
    ));
    assert!(started.elapsed() < Duration::from_millis(500));
    drop(client);
    let _ = release.send(());
}

#[test]
fn a_host_that_never_greets_fails_the_connect_in_time() {
    let test = TestEndpoint::new();
    let (release, hold) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        let _ = peer.recv();
        let _ = hold.recv_timeout(Duration::from_secs(30));
    });

    let started = Instant::now();
    let error = Client::connect(
        &test.endpoint,
        ClientOptions {
            connect_timeout: Duration::from_millis(300),
            ..ClientOptions::default()
        },
    )
    .unwrap_err();
    assert!(matches!(error, ClientError::TimedOut), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
    let _ = release.send(());
}

#[test]
fn version_negotiation_failures_are_reported() {
    // The host refuses every offered version.
    let test = TestEndpoint::new();
    let _host = FakeHost::start(&test.endpoint, |mut peer: Peer| {
        let (seq, _) = peer.recv().unwrap();
        peer.send(seq, &Reply::Error(ErrorCode::VersionUnsupported));
    });
    let error = Client::connect(&test.endpoint, options(LONG)).unwrap_err();
    assert!(
        matches!(error, ClientError::Host(ErrorCode::VersionUnsupported)),
        "{error:?}"
    );

    // The host picks a version the client did not offer.
    let test = TestEndpoint::new();
    let _host = FakeHost::start(&test.endpoint, |mut peer: Peer| {
        let (seq, _) = peer.recv().unwrap();
        peer.send(
            seq,
            &Reply::HelloAck {
                version: 99,
                state: EngineState::Ready,
            },
        );
    });
    let error = Client::connect(&test.endpoint, options(LONG)).unwrap_err();
    assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");
}

/// Connects to a host that greets properly and then answers the first
/// request with `misbehave`, and returns what the client made of it.
fn first_call_against(misbehave: impl FnOnce(&Peer, u32) + Send + 'static) -> ClientError {
    let test = TestEndpoint::new();
    let (release, hold) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet();
        if let Some((seq, _)) = peer.recv() {
            misbehave(&peer, seq);
        }
        let _ = hold.recv_timeout(Duration::from_secs(30));
    });
    let client = Client::connect(&test.endpoint, options(LONG)).unwrap();
    let started = Instant::now();
    let error = client.input("k", Want::BEST).unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "a misbehaving host made the call hang"
    );
    assert!(error.is_fatal(), "{error:?}");
    assert!(!client.is_connected());
    drop(client);
    let _ = release.send(());
    error
}

#[test]
fn a_misbehaving_host_cannot_hang_or_confuse_the_client() {
    // A reply to a request that was never made.
    let error = first_call_against(|peer, seq| peer.send(seq + 100, &composition(1, "x")));
    assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");

    // A reply of the wrong kind.
    let error = first_call_against(|peer, seq| peer.send(seq, &Reply::Ack { revision: 1 }));
    assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");

    // An update where a reply belongs, and a reply where an update belongs.
    let error = first_call_against(|peer, seq| peer.send(seq, &update(1, "x")));
    assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");
    let error = first_call_against(|peer, _| peer.send(0, &composition(1, "x")));
    assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");

    // A frame longer than the protocol allows: refused from its length
    // prefix, without waiting for (or buffering) a body.
    let error = first_call_against(|peer, _| {
        peer.send_raw(&(MAX_FRAME_LEN as u32 + 1).to_le_bytes());
    });
    assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");
    let error = first_call_against(|peer, _| peer.send_raw(&u32::MAX.to_le_bytes()));
    assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");

    // A well-framed body that is not a message.
    let error = first_call_against(|peer, _| {
        peer.send_raw(&[9, 0, 0, 0, 0x90, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    });
    assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");

    // An error that ends the connection.
    let error = first_call_against(|peer, seq| {
        peer.send(seq, &Reply::Error(ErrorCode::InvalidMessage));
    });
    assert!(
        matches!(error, ClientError::Host(ErrorCode::InvalidMessage)),
        "{error:?}"
    );
}

#[test]
fn updates_reach_the_frontend_only_while_they_are_current() {
    let test = TestEndpoint::new();
    let (step, next_step) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet();

        // Revision 1, then a better answer for it.
        let (seq, _) = peer.recv().unwrap();
        peer.send(seq, &composition(1, "draft-1"));
        peer.send(0, &update(1, "better-1"));
        next_step.recv().unwrap();

        // The user types on. An update for revision 1 crosses the request on
        // the wire, the reply starts revision 2, and another update for
        // revision 1 arrives after it. Both are stale.
        let (seq, _) = peer.recv().unwrap();
        peer.send(0, &update(1, "stale-before-reply"));
        peer.send(seq, &composition(2, "draft-2"));
        peer.send(0, &update(1, "stale-after-reply"));
        next_step.recv().unwrap();

        // Two updates for the current revision: the newer one wins.
        peer.send(0, &update(2, "better-2a"));
        peer.send(0, &update(2, "better-2b"));
        next_step.recv().unwrap();

        // The composition ends; an update for it is of no use any more.
        let (seq, _) = peer.recv().unwrap();
        peer.send(seq, &Reply::Ack { revision: 3 });
        peer.send(0, &update(2, "stale-after-cancel"));
        let _ = next_step.recv();
    });

    let notified = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&notified);
    let client = Client::connect(
        &test.endpoint,
        ClientOptions {
            on_update: Some(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
            ..options(LONG)
        },
    )
    .unwrap();
    let wait = Duration::from_secs(10);

    assert_eq!(client.input("k", Want::BEST).unwrap().revision, 1);
    assert!(wait_for(wait, || notified.load(Ordering::SeqCst) == 1));
    let update = client.take_update().expect("the update for revision 1");
    assert_eq!(update.revision, 1);
    assert_eq!(update.candidates[0].text, "better-1");
    assert!(
        client.take_update().is_none(),
        "an update is handed out once"
    );
    step.send(()).unwrap();

    assert_eq!(client.input("a", Want::BEST).unwrap().revision, 2);
    assert!(wait_for(wait, || client.stale_updates() == 2));
    assert!(client.take_update().is_none());
    assert_eq!(
        notified.load(Ordering::SeqCst),
        1,
        "no callback for stale updates"
    );
    step.send(()).unwrap();

    assert!(wait_for(wait, || notified.load(Ordering::SeqCst) == 3));
    let update = client.take_update().expect("the update for revision 2");
    assert_eq!(update.candidates[0].text, "better-2b");
    step.send(()).unwrap();

    client.cancel().unwrap();
    assert!(wait_for(wait, || client.stale_updates() == 3));
    assert!(client.take_update().is_none());
    assert_eq!(notified.load(Ordering::SeqCst), 3);
    assert!(client.is_connected());
    drop(client);
    let _ = step.send(());
}

#[test]
fn an_update_is_dropped_if_the_frontend_types_before_taking_it() {
    let test = TestEndpoint::new();
    let (step, next_step) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet();
        let (seq, _) = peer.recv().unwrap();
        peer.send(seq, &composition(1, "draft-1"));
        peer.send(0, &update(1, "better-1"));
        next_step.recv().unwrap();
        let (seq, _) = peer.recv().unwrap();
        peer.send(seq, &composition(2, "draft-2"));
        let _ = next_step.recv();
    });

    let notified = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&notified);
    let client = Client::connect(
        &test.endpoint,
        ClientOptions {
            on_update: Some(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
            ..options(LONG)
        },
    )
    .unwrap();
    client.input("k", Want::BEST).unwrap();
    assert!(wait_for(Duration::from_secs(10), || {
        notified.load(Ordering::SeqCst) == 1
    }));
    // The update for revision 1 has arrived and is waiting, but the frontend
    // sends the next key before looking at it.
    step.send(()).unwrap();
    client.input("a", Want::BEST).unwrap();
    assert!(client.take_update().is_none());
    drop(client);
    let _ = step.send(());
}
