//! The thread-free client against a scripted host: the same situations as
//! `client.rs`, seen by a frontend that does everything on its own thread,
//! and the link that reconnects when it is given the time of day. Runs over
//! the real transport on every platform.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use common::{FakeHost, Peer, TestEndpoint, wait_for};
use tsubame_ipc::client::{ClientError, LinkState};
use tsubame_ipc::inline::{InlineClient, InlineOptions, Link, LinkOptions};
use tsubame_ipc::proto::codec::EncodeError;
use tsubame_ipc::proto::{
    Candidate, CandidateList, Composition, EngineState, ErrorCode, FixedPhrase, MAX_FRAME_LEN,
    MAX_READING_BYTES, Phrase, PhraseList, Reply, Request, Setting, Suggestion, SuggestionSource,
    TextList, Update, UpdateSource, UserDataStatus, Want,
};
use tsubame_ipc::transport::{Connection, Listener, TransportError};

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

fn options(call_timeout: Duration) -> InlineOptions {
    InlineOptions {
        call_timeout,
        connect_timeout: Duration::from_secs(5),
    }
}

/// Generous: the point of these tests is "long before the timeout", on CI
/// machines that can be slow.
const LONG: Duration = Duration::from_secs(20);
/// How long a test waits for something the other thread is about to do.
const SOON: Duration = Duration::from_secs(10);

#[test]
fn the_defaults_suit_an_applications_own_thread() {
    let defaults = InlineOptions::default();
    assert_eq!(defaults.call_timeout, Duration::from_millis(150));
    assert_eq!(defaults.connect_timeout, Duration::from_millis(100));
}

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
                Request::Backspace { .. } => composition(2, "か"),
                Request::SetReading { reading, .. } => {
                    assert_eq!(reading, "か");
                    composition(3, "課")
                }
                Request::Candidates { want, prefix } => {
                    assert_eq!(want, Want::top(9));
                    assert_eq!(prefix, "課");
                    Reply::Candidates(CandidateList {
                        revision: 3,
                        candidates: vec![candidate("課"), candidate("課長")],
                        truncated: false,
                    })
                }
                Request::Commit { text } => {
                    assert_eq!(text, "蚊");
                    Reply::Ack { revision: 4 }
                }
                Request::SetLeftContext { text } => {
                    assert_eq!(text, "左");
                    Reply::Ack { revision: 4 }
                }
                Request::Configure(setting) => {
                    assert_eq!(setting, Setting::LateUpdates(Want::top(2)));
                    Reply::Ack { revision: 4 }
                }
                Request::Status => Reply::Status(tsubame_ipc::proto::Status {
                    state: EngineState::Ready,
                    protocol_version: 1,
                    host_version: "test".to_string(),
                    dictionary_entries: 13,
                    connections: 1,
                    late_updates_available: false,
                    protections: None,
                }),
                Request::Cancel => Reply::Error(ErrorCode::NotReady),
                other => panic!("unexpected request {other:?}"),
            };
            peer.send(seq, &reply);
        }
    });

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    assert_eq!(client.protocol_version(), 1);
    assert_eq!(client.engine_state(), EngineState::Ready);
    assert!(client.is_connected());
    if cfg!(any(target_os = "linux", windows)) {
        assert_eq!(client.host_pid(), Some(std::process::id()));
    }

    let composition = client.input("ka", Want::top(3).with_segments()).unwrap();
    assert_eq!(composition.revision, 1);
    assert_eq!(composition.candidates[0].text, "蚊");
    assert_eq!(client.backspace(Want::BEST).unwrap().revision, 2);
    assert_eq!(client.set_reading("か", Want::BEST).unwrap().revision, 3);
    let list = client.candidates(Want::top(9), "課").unwrap();
    assert_eq!(list.candidates.len(), 2);
    client.commit("蚊").unwrap();
    client.set_left_context("左").unwrap();
    client
        .configure(Setting::LateUpdates(Want::top(2)))
        .unwrap();
    assert_eq!(client.status().unwrap().dictionary_entries, 13);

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

    // Closing is final.
    client.close();
    assert!(!client.is_connected());
    assert!(matches!(client.cancel(), Err(ClientError::Disconnected)));
}

#[test]
fn the_engine_state_follows_what_the_host_says() {
    let test = TestEndpoint::new();
    let _host = FakeHost::start(&test.endpoint, |mut peer: Peer| {
        let (seq, _) = peer.recv().unwrap();
        peer.send(
            seq,
            &Reply::HelloAck {
                version: 1,
                state: EngineState::Warming,
            },
        );
        while let Some((seq, request)) = peer.recv() {
            let reply = match request {
                Request::Input { keys, .. } if keys == "w" => Reply::Error(ErrorCode::NotReady),
                Request::Input { keys, .. } if keys == "f" => {
                    Reply::Error(ErrorCode::EngineUnavailable)
                }
                Request::Input { .. } => composition(1, "蚊"),
                Request::Candidates { .. } => Reply::Candidates(CandidateList::default()),
                other => panic!("unexpected request {other:?}"),
            };
            peer.send(seq, &reply);
        }
    });

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    assert_eq!(client.engine_state(), EngineState::Warming);
    client.input("k", Want::BEST).unwrap();
    assert_eq!(client.engine_state(), EngineState::Ready);
    assert!(matches!(
        client.input("f", Want::BEST),
        Err(ClientError::Host(ErrorCode::EngineUnavailable))
    ));
    assert_eq!(client.engine_state(), EngineState::Failed);
    assert!(matches!(
        client.input("w", Want::BEST),
        Err(ClientError::Host(ErrorCode::NotReady))
    ));
    assert_eq!(client.engine_state(), EngineState::Warming);
    client.candidates(Want::BEST, "").unwrap();
    assert_eq!(client.engine_state(), EngineState::Ready);
    assert!(client.is_connected());
}

#[test]
fn no_host_is_reported_as_not_running() {
    let test = TestEndpoint::new();
    let started = Instant::now();
    let error = InlineClient::connect(&test.endpoint, InlineOptions::default()).unwrap_err();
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
    let _host = FakeHost::start(&test.endpoint, |mut peer: Peer| {
        peer.greet();
        // Take the request, then die without answering.
        let _ = peer.recv();
        peer.connection.shutdown();
    });

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    let started = Instant::now();
    let error = client.input("k", Want::BEST).unwrap_err();
    assert!(matches!(error, ClientError::Disconnected), "{error:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the call waited for its {LONG:?} timeout instead of noticing the dead host"
    );
    assert!(!client.is_connected());

    // Later calls fail immediately.
    let started = Instant::now();
    assert!(matches!(
        client.input("k", Want::BEST),
        Err(ClientError::Disconnected)
    ));
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(client.poll_update().is_none());
}

#[test]
fn a_host_that_died_while_idle_fails_the_next_call_at_once() {
    let test = TestEndpoint::new();
    let (greeted, is_greeted) = mpsc::channel::<()>();
    let (gone, is_gone) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet();
        // Not before the client has read the greeting: a Windows pipe
        // discards what the other end has not read when it is disconnected.
        is_greeted.recv().unwrap();
        peer.connection.shutdown();
        drop(peer);
        let _ = gone.send(());
    });

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    greeted.send(()).unwrap();
    is_gone.recv_timeout(SOON).unwrap();
    // Nothing has told the client yet: it has no thread watching.
    let started = Instant::now();
    let error = client.input("k", Want::BEST).unwrap_err();
    assert!(matches!(error, ClientError::Disconnected), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!client.is_connected());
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
    let mut client = InlineClient::connect(&test.endpoint, options(timeout)).unwrap();
    let started = Instant::now();
    let error = client.input("k", Want::BEST).unwrap_err();
    let elapsed = started.elapsed();
    assert!(matches!(error, ClientError::TimedOut), "{error:?}");
    // A Windows wait counts in timer ticks and may return a fraction of a
    // tick before the time asked for.
    let tick = Duration::from_millis(20);
    assert!(
        elapsed + tick >= timeout,
        "returned early after {elapsed:?}"
    );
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
    let error = InlineClient::connect(
        &test.endpoint,
        InlineOptions {
            connect_timeout: Duration::from_millis(300),
            ..InlineOptions::default()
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
    let error = InlineClient::connect(&test.endpoint, options(LONG)).unwrap_err();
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
    let error = InlineClient::connect(&test.endpoint, options(LONG)).unwrap_err();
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
    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    let started = Instant::now();
    let error = client.input("k", Want::BEST).unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "a misbehaving host made the call hang"
    );
    assert!(error.is_fatal(), "{error:?}");
    assert!(!client.is_connected());
    // What the connection died of is what later calls report.
    match (&error, client.cancel().unwrap_err()) {
        (ClientError::Protocol(first), ClientError::Protocol(later)) => assert_eq!(*first, later),
        (ClientError::Host(_), ClientError::Disconnected) => {}
        (first, later) => panic!("{first:?} followed by {later:?}"),
    }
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

/// Polls until an update arrives.
fn next_update(client: &mut InlineClient) -> Update {
    let mut found = None;
    assert!(
        wait_for(SOON, || {
            found = client.poll_update();
            found.is_some()
        }),
        "no update arrived"
    );
    found.unwrap()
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

        // A request that leaves the reading alone does not make the update
        // that crosses it stale.
        let (seq, request) = peer.recv().unwrap();
        assert!(matches!(request, Request::Candidates { .. }));
        peer.send(0, &update(2, "better-2c"));
        peer.send(
            seq,
            &Reply::Candidates(CandidateList {
                revision: 2,
                candidates: Vec::new(),
                truncated: false,
            }),
        );

        // The composition ends; an update for it is of no use any more.
        let (seq, _) = peer.recv().unwrap();
        peer.send(seq, &Reply::Ack { revision: 3 });
        peer.send(0, &update(2, "stale-after-cancel"));
        let _ = next_step.recv();
    });

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();

    assert_eq!(client.input("k", Want::BEST).unwrap().revision, 1);
    let update = next_update(&mut client);
    assert_eq!(update.revision, 1);
    assert_eq!(update.candidates[0].text, "better-1");
    assert!(
        client.poll_update().is_none(),
        "an update is handed out once"
    );
    step.send(()).unwrap();

    assert_eq!(client.input("a", Want::BEST).unwrap().revision, 2);
    assert!(wait_for(SOON, || {
        assert!(client.poll_update().is_none());
        client.stale_updates() == 2
    }));
    step.send(()).unwrap();

    // Whichever of the two a poll catches first, the last word is the newer.
    let mut latest = next_update(&mut client);
    if latest.candidates[0].text == "better-2a" {
        latest = next_update(&mut client);
    }
    assert_eq!(latest.candidates[0].text, "better-2b");
    assert!(client.poll_update().is_none());
    step.send(()).unwrap();

    client.candidates(Want::BEST, "").unwrap();
    // It was read while the call waited for its reply: no waiting needed.
    let update = client.poll_update().expect("the update that crossed");
    assert_eq!(update.candidates[0].text, "better-2c");
    assert_eq!(client.stale_updates(), 2);

    client.cancel().unwrap();
    assert!(wait_for(SOON, || {
        assert!(client.poll_update().is_none());
        client.stale_updates() == 3
    }));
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

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    client.input("k", Want::BEST).unwrap();
    // The update for revision 1 is on its way or has arrived, but the
    // frontend sends the next key before looking.
    step.send(()).unwrap();
    client.input("a", Want::BEST).unwrap();
    assert!(client.poll_update().is_none());
    assert!(client.is_connected());
    drop(client);
    let _ = step.send(());
}

#[test]
fn polling_never_waits() {
    let test = TestEndpoint::new();
    let (release, hold) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet();
        // Half a frame, and then silence.
        peer.send_raw(&[40, 0, 0, 0, 0xA0, 0, 0]);
        let _ = hold.recv_timeout(Duration::from_secs(30));
    });

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    let started = Instant::now();
    for _ in 0..200 {
        assert!(client.poll_update().is_none());
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "200 polls of an idle connection took {:?}",
        started.elapsed()
    );
    assert!(client.is_connected());
    drop(client);
    let _ = release.send(());
}

#[test]
fn polling_notices_a_host_that_has_gone() {
    let test = TestEndpoint::new();
    let (greeted, is_greeted) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet();
        // Not before the client has read the greeting (see above).
        is_greeted.recv().unwrap();
        peer.connection.shutdown();
    });

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    assert!(client.poll_update().is_none());
    assert!(client.is_connected());
    greeted.send(()).unwrap();
    assert!(wait_for(SOON, || {
        assert!(client.poll_update().is_none());
        !client.is_connected()
    }));
    let started = Instant::now();
    assert!(matches!(
        client.input("k", Want::BEST),
        Err(ClientError::Disconnected)
    ));
    assert!(started.elapsed() < Duration::from_millis(500));
}

#[test]
fn only_updates_may_arrive_unasked() {
    let unasked: [fn(&Peer); 3] = [
        // A reply to nothing.
        |peer| peer.send(7, &Reply::Ack { revision: 1 }),
        // Something that is not an update, sent as a push.
        |peer| peer.send(0, &composition(1, "x")),
        // Not a frame at all.
        |peer| peer.send_raw(&u32::MAX.to_le_bytes()),
    ];
    for misbehave in unasked {
        let test = TestEndpoint::new();
        let (release, hold) = mpsc::channel::<()>();
        let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
            peer.greet();
            misbehave(&peer);
            let _ = hold.recv_timeout(Duration::from_secs(30));
        });
        let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
        assert!(wait_for(SOON, || {
            assert!(client.poll_update().is_none());
            !client.is_connected()
        }));
        let error = client.input("k", Want::BEST).unwrap_err();
        assert!(matches!(error, ClientError::Protocol(_)), "{error:?}");
        drop(client);
        let _ = release.send(());
    }
}

#[test]
fn try_read_takes_what_has_arrived_and_never_waits() {
    let test = TestEndpoint::new();
    let listener = Listener::bind(&test.endpoint).unwrap();
    let (step, next_step) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let connection = listener.accept().unwrap();
        // The client's first bytes, taken with `try_read`: on Windows this
        // is also where the host identifies the client.
        let mut buf = [0u8; 16];
        let mut got = Vec::new();
        assert!(wait_for(SOON, || {
            if let Some(n) = connection.try_read(&mut buf).unwrap() {
                assert!(n > 0, "the client has not closed");
                got.extend_from_slice(&buf[..n]);
            }
            got.len() >= 5
        }));
        assert_eq!(got, b"hello");
        connection.write_all(b"abc", SOON).unwrap();
        next_step.recv().unwrap();
        connection.shutdown();
        let _ = next_step.recv();
    });

    let client = Connection::connect(&test.endpoint, Duration::from_secs(5)).unwrap();
    let mut buf = [0u8; 16];
    let started = Instant::now();
    for _ in 0..100 {
        assert_eq!(client.try_read(&mut buf).unwrap(), None);
    }
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(client.try_read(&mut []).unwrap(), None);

    client.write_all(b"hello", SOON).unwrap();
    let mut got = Vec::new();
    assert!(wait_for(SOON, || {
        if let Some(n) = client.try_read(&mut buf).unwrap() {
            got.extend_from_slice(&buf[..n]);
        }
        got.len() >= 3
    }));
    assert_eq!(got, b"abc");
    assert_eq!(client.try_read(&mut buf).unwrap(), None);

    // The peer closes: the end of the stream, every time it is asked.
    step.send(()).unwrap();
    assert!(wait_for(SOON, || {
        client.try_read(&mut buf).unwrap() == Some(0)
    }));
    assert_eq!(client.try_read(&mut buf).unwrap(), Some(0));
    drop(step);
    server.join().unwrap();

    // So does closing one's own end.
    let test = TestEndpoint::new();
    let (release, hold) = mpsc::channel::<()>();
    let _host = FakeHost::start(&test.endpoint, move |_peer: Peer| {
        let _ = hold.recv_timeout(Duration::from_secs(30));
    });
    let client = Connection::connect(&test.endpoint, Duration::from_secs(5)).unwrap();
    assert_eq!(client.try_read(&mut buf).unwrap(), None);
    client.shutdown();
    assert_eq!(client.try_read(&mut buf).unwrap(), Some(0));
    let _ = release.send(());
}

// ---------------------------------------------------------------------------
// Link
// ---------------------------------------------------------------------------

const MS: Duration = Duration::from_millis(1);

fn link_options(test: &TestEndpoint) -> LinkOptions {
    let mut link = LinkOptions::new(test.endpoint.clone());
    link.client = options(LONG);
    link
}

#[test]
fn a_link_without_a_host_fails_at_once_and_asks_for_one_sparingly() {
    let test = TestEndpoint::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&starts);
    let mut options = link_options(&test);
    options.start_host = Some(Box::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        true
    }));
    let mut link = Link::new(options);
    assert_eq!(link.state(), LinkState::Connecting);
    assert_eq!(link.generation(), 0);
    assert_eq!(
        starts.load(Ordering::SeqCst),
        0,
        "nothing happens before the first poll"
    );

    let t = Instant::now();
    let started = Instant::now();
    let result = link.with(t, |client| client.cancel());
    assert!(
        matches!(result, Err(ClientError::Disconnected)),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(link.state(), LinkState::Connecting);
    assert_eq!(link.last_error(), Some("no engine host is running"));
    assert!(link.engine_state().is_none());
    assert!(link.client().is_none());
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(link.next_attempt(), Some(t + 50 * MS));

    // Before the pause is over nothing is tried, so nothing changes.
    assert_eq!(link.poll(t + 10 * MS), LinkState::Connecting);
    assert_eq!(link.next_attempt(), Some(t + 50 * MS));
    // While the host that was asked for may still be starting, the endpoint
    // is looked at often and no second host is asked for.
    assert_eq!(link.poll(t + 60 * MS), LinkState::Connecting);
    assert_eq!(link.next_attempt(), Some(t + 110 * MS));
    assert_eq!(link.poll(t + 2000 * MS), LinkState::Connecting);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    // It never came up: ask again.
    assert_eq!(link.poll(t + 3100 * MS), LinkState::Connecting);
    assert_eq!(starts.load(Ordering::SeqCst), 2);
    assert_eq!(link.generation(), 0);

    // Without a way to start one, the link only looks, less and less often.
    let mut link = Link::new(link_options(&test));
    assert_eq!(link.poll(t), LinkState::Connecting);
    assert_eq!(link.next_attempt(), Some(t + 50 * MS));
    assert_eq!(link.poll(t + 50 * MS), LinkState::Connecting);
    assert_eq!(link.next_attempt(), Some(t + 150 * MS));
}

#[test]
fn a_link_connects_when_a_host_appears_and_replaces_connections_that_die() {
    let test = TestEndpoint::new();
    let mut options = link_options(&test);
    options.settings = vec![
        Setting::LateUpdates(Want::top(3)),
        Setting::RomajiTable(String::new()),
    ];
    let mut link = Link::new(options);
    let t = Instant::now();
    assert_eq!(link.poll(t), LinkState::Connecting);

    // Each connection is told the settings; the first is refused a request
    // in a way that ends it, the second is dropped by the host, the third
    // is served.
    let (configured, settings_seen) = mpsc::channel::<(usize, Setting)>();
    let _host = FakeHost::start_many(&test.endpoint, move |mut peer: Peer, number| {
        peer.greet();
        while let Some((seq, request)) = peer.recv() {
            match request {
                Request::Configure(setting) => {
                    let _ = configured.send((number, setting));
                    peer.send(seq, &Reply::Ack { revision: 0 });
                }
                Request::Input { .. } if number == 0 => {
                    peer.send(seq, &Reply::Error(ErrorCode::Internal));
                }
                Request::Input { .. } if number == 1 => {
                    peer.connection.shutdown();
                    return;
                }
                Request::Input { .. } => peer.send(seq, &composition(1, "蚊")),
                other => panic!("unexpected request {other:?}"),
            }
        }
    });

    // Still inside the pause after the failed attempt: not even looked at.
    assert_eq!(link.poll(t + 10 * MS), LinkState::Connecting);
    assert_eq!(link.generation(), 0);

    let t = t + 60 * MS;
    assert_eq!(link.poll(t), LinkState::Connected);
    assert_eq!(link.state(), LinkState::Connected);
    assert_eq!(link.generation(), 1);
    assert!(link.last_error().is_none());
    assert!(link.next_attempt().is_none());
    assert_eq!(link.engine_state(), Some(EngineState::Ready));
    assert!(link.client().is_some());
    for expected in [
        Setting::LateUpdates(Want::top(3)),
        Setting::RomajiTable(String::new()),
    ] {
        assert_eq!(settings_seen.recv_timeout(SOON).unwrap(), (0, expected));
    }
    // A poll with a live connection changes nothing.
    assert_eq!(link.poll(t + MS), LinkState::Connected);
    assert_eq!(link.generation(), 1);

    // A fatal error drops the connection...
    let result = link.with(t, |client| client.input("k", Want::BEST));
    assert!(
        matches!(result, Err(ClientError::Host(ErrorCode::Internal))),
        "{result:?}"
    );
    assert_eq!(link.state(), LinkState::Connecting);
    assert_eq!(link.generation(), 1);
    assert!(link.client().is_none());
    // ...and the next poll, at the very same instant, has a new one, with
    // the settings applied again.
    assert_eq!(link.poll(t), LinkState::Connected);
    assert_eq!(link.generation(), 2);
    assert_eq!(settings_seen.recv_timeout(SOON).unwrap().0, 1);
    assert_eq!(settings_seen.recv_timeout(SOON).unwrap().0, 1);

    // That one dies young as well: now the link waits before it tries again.
    let result = link.with(t, |client| client.input("k", Want::BEST));
    assert!(
        matches!(result, Err(ClientError::Disconnected)),
        "{result:?}"
    );
    // (The pause is the second of the series: the first was spent on the
    // attempt that found no host.)
    assert_eq!(link.next_attempt(), Some(t + 100 * MS));
    let started = Instant::now();
    let result = link.with(t + 10 * MS, |client| client.input("k", Want::BEST));
    assert!(
        matches!(result, Err(ClientError::Disconnected)),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_millis(500));
    assert_eq!(link.generation(), 2);

    let t = t + 100 * MS;
    let composition = link
        .with(t, |client| client.input("k", Want::BEST))
        .unwrap();
    assert_eq!(composition.candidates[0].text, "蚊");
    assert_eq!(link.generation(), 3);
    assert_eq!(link.state(), LinkState::Connected);

    // An error that leaves the connection usable leaves the link alone.
    let too_long = "あ".repeat(MAX_READING_BYTES);
    let result = link.with(t, |client| client.set_reading(&too_long, Want::BEST));
    assert!(matches!(result, Err(ClientError::InvalidRequest(_))));
    assert_eq!(link.state(), LinkState::Connected);
    assert_eq!(link.generation(), 3);
    drop(link);
}

#[test]
fn a_link_gives_up_a_connection_whose_settings_are_refused() {
    let test = TestEndpoint::new();
    let mut options = link_options(&test);
    options.settings = vec![Setting::RomajiTable("not a table".to_string())];
    let mut link = Link::new(options);
    let _host = FakeHost::start_many(&test.endpoint, |mut peer: Peer, _| {
        peer.greet();
        while let Some((seq, _)) = peer.recv() {
            peer.send(seq, &Reply::Error(ErrorCode::InvalidSetting));
        }
    });
    let t = Instant::now();
    assert_eq!(link.poll(t), LinkState::Connecting);
    assert_eq!(link.generation(), 0);
    assert_eq!(
        link.last_error(),
        Some("the engine host refused the connection")
    );
    // Like any other failure, it is retried after a pause, not at once.
    assert_eq!(link.next_attempt(), Some(t + 50 * MS));
    drop(link);
}

// ---------------------------------------------------------------------------
// Version 2
// ---------------------------------------------------------------------------

#[test]
fn the_requests_of_version_2_are_made_and_their_revisions_followed() {
    let test = TestEndpoint::new();
    let _host = FakeHost::start(&test.endpoint, |mut peer: Peer| {
        peer.greet_as(2);
        while let Some((seq, request)) = peer.recv() {
            let reply = match request {
                Request::SetReading { .. } => composition(7, "蚊"),
                Request::Phrases { fixed } => Reply::Phrases(PhraseList {
                    revision: 7,
                    found: true,
                    phrases: vec![Phrase {
                        reading: "か".to_string(),
                        text: format!("{}", fixed.len()),
                    }],
                }),
                Request::PhraseCandidates { count, .. } => Reply::Texts(TextList {
                    revision: 7,
                    texts: vec![format!("{count}")],
                    truncated: false,
                }),
                Request::Configure(Setting::SecureInput(_)) | Request::UndoCommit => {
                    Reply::Ack { revision: 7 }
                }
                Request::UserData => Reply::UserData(UserDataStatus {
                    available: true,
                    learning: true,
                    secure_input: true,
                    entries: 3,
                    lessons: 4,
                }),
                other => panic!("unexpected {other:?}"),
            };
            peer.send(seq, &reply);
            if matches!(reply, Reply::Texts(_)) {
                // Pushed for the revision the phrase requests were about:
                // asking about phrases does not change the reading, so the
                // update is still current.
                peer.send(0, &update(7, "火"));
            }
        }
    });

    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    assert_eq!(client.protocol_version(), 2);
    client.set_reading("か", Want::BEST).unwrap();
    let fixed = [FixedPhrase {
        chars: 1,
        text: None,
    }];
    let phrases = client.phrases(&fixed).unwrap();
    assert!(phrases.found);
    assert_eq!(phrases.phrases[0].text, "1");
    let texts = client.phrase_candidates(&fixed, 5).unwrap();
    assert_eq!(texts.texts, ["5"]);
    assert_eq!(next_update(&mut client).candidates[0].text, "火");
    client.set_secure_input(true).unwrap();
    client.undo_commit().unwrap();
    let status = client.user_data().unwrap();
    assert!(status.secure_input);
    assert_eq!((status.entries, status.lessons), (3, 4));
}

#[test]
fn a_version_1_host_refuses_the_requests_of_version_2_and_stays_connected() {
    let test = TestEndpoint::new();
    let _host = FakeHost::start(&test.endpoint, |mut peer: Peer| {
        peer.greet();
        while let Some((seq, request)) = peer.recv() {
            let reply = match request {
                Request::Cancel => Reply::Ack { revision: 1 },
                _ => Reply::Error(ErrorCode::Unsupported),
            };
            peer.send(seq, &reply);
        }
    });
    let mut client = InlineClient::connect(&test.endpoint, options(LONG)).unwrap();
    assert_eq!(client.protocol_version(), 1);
    for error in [
        client.phrases(&[]).unwrap_err(),
        client.phrase_candidates(&[], 1).unwrap_err(),
        client.undo_commit().unwrap_err(),
        client.set_secure_input(true).unwrap_err(),
    ] {
        assert!(
            matches!(error, ClientError::Host(ErrorCode::Unsupported)),
            "{error:?}"
        );
        assert!(!error.is_fatal());
    }
    assert!(client.is_connected());
    client.cancel().unwrap();
}

// ---------------------------------------------------------------------------
// A host that is there and does not answer
// ---------------------------------------------------------------------------

#[test]
fn a_link_keeps_away_from_a_host_that_hangs_and_tries_it_with_a_short_deadline() {
    let test = TestEndpoint::new();
    let served = Arc::new(AtomicUsize::new(0));
    let done = Arc::clone(&served);
    let _host = FakeHost::start_many(&test.endpoint, move |mut peer: Peer, number| {
        peer.greet_as(2);
        match number {
            // The first two connections: the request is read and never
            // answered, until the frontend gives up and closes.
            0 | 1 => while peer.recv().is_some() {},
            // Then a host that answers, the second request late.
            _ => {
                let mut requests = 0;
                while let Some((seq, _)) = peer.recv() {
                    requests += 1;
                    if requests == 2 {
                        std::thread::sleep(Duration::from_millis(600));
                    }
                    peer.send(seq, &Reply::Ack { revision: 1 });
                }
            }
        }
        done.fetch_add(1, Ordering::SeqCst);
    });

    let call = Duration::from_millis(1500);
    let probation = Duration::from_millis(300);
    let tick = Duration::from_millis(20);
    let mut options = link_options(&test);
    options.client = InlineOptions {
        call_timeout: call,
        connect_timeout: Duration::from_secs(5),
    };
    options.probation_timeout = probation;
    let mut link = Link::new(options);
    let t = Instant::now();
    let sec = Duration::from_secs(1);

    // The first request runs into the full deadline, once.
    let started = Instant::now();
    let result = link.with(t, |client| client.cancel());
    assert!(matches!(result, Err(ClientError::TimedOut)), "{result:?}");
    assert!(started.elapsed() + tick >= call);
    assert_eq!(link.stalls(), 1);
    assert_eq!(link.state(), LinkState::Connecting);
    // Nothing is tried for a second, whatever is asked.
    assert_eq!(link.next_attempt(), Some(t + sec));
    let started = Instant::now();
    for ms in [0, 10, 500, 999] {
        let result = link.with(t + ms * MS, |client| client.cancel());
        assert!(
            matches!(result, Err(ClientError::Disconnected)),
            "{result:?}"
        );
    }
    assert!(started.elapsed() < Duration::from_millis(500));
    assert_eq!(link.generation(), 1);

    // After the pause the host is tried again, with the short deadline:
    // it still hangs, and that costs a fraction of the first time.
    assert!(wait_for(SOON, || served.load(Ordering::SeqCst) == 1));
    let started = Instant::now();
    let result = link.with(t + sec, |client| client.cancel());
    let elapsed = started.elapsed();
    assert!(matches!(result, Err(ClientError::TimedOut)), "{result:?}");
    assert!(elapsed + tick >= probation, "{elapsed:?}");
    assert!(elapsed < call, "{elapsed:?}");
    assert_eq!(link.stalls(), 2);
    // And the next pause is twice as long.
    assert_eq!(link.next_attempt(), Some(t + 3 * sec));
    assert_eq!(link.poll(t + 2 * sec), LinkState::Connecting);
    assert_eq!(link.generation(), 2);

    // The host has recovered: the first answer ends the probation, and a
    // reply that takes longer than the short deadline is waited for again.
    assert!(wait_for(SOON, || served.load(Ordering::SeqCst) == 2));
    link.with(t + 3 * sec, |client| client.cancel()).unwrap();
    assert_eq!(link.generation(), 3);
    link.with(t + 3 * sec, |client| client.cancel()).unwrap();
    assert_eq!(link.stalls(), 2);
    assert_eq!(link.state(), LinkState::Connected);
}

// ---------------------------------------------------------------------------
// Version 6
// ---------------------------------------------------------------------------

#[test]
fn suggestions_arrive_with_compositions_and_older_hosts_are_not_asked() {
    // A host of version 6 is asked for suggestions, sends them with the
    // composition, and is told to forget one.
    let test = TestEndpoint::new();
    let mut options = link_options(&test);
    options.settings = vec![Setting::Suggestions(5)];
    let (seen, requests) = mpsc::channel::<Request>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet_as(6);
        while let Some((seq, request)) = peer.recv() {
            let reply = match &request {
                Request::Configure(Setting::Suggestions(5)) => Reply::Ack { revision: 0 },
                Request::Input { .. } => {
                    let Reply::Composition(mut composition) = composition(3, "蚊") else {
                        unreachable!()
                    };
                    composition.suggestions = vec![Suggestion {
                        text: "蚊取り線香".to_string(),
                        reading: "かとりせんこう".to_string(),
                        source: SuggestionSource::History,
                    }];
                    Reply::Composition(composition)
                }
                Request::ForgetSuggestion { .. } => Reply::Count { count: 1 },
                other => panic!("unexpected {other:?}"),
            };
            let _ = seen.send(request);
            peer.send(seq, &reply);
        }
    });
    let mut link = Link::new(options);
    let t = Instant::now();
    assert_eq!(link.poll(t), LinkState::Connected);
    assert_eq!(link.client().unwrap().protocol_version(), 6);
    let typed = link
        .with(t, |client| client.input("k", Want::BEST))
        .unwrap();
    assert_eq!(typed.suggestions.len(), 1);
    assert_eq!(typed.suggestions[0].text, "蚊取り線香");
    let forgotten = link.with(t, |client| {
        client.forget_suggestion("かとりせんこう", "蚊取り線香")
    });
    assert_eq!(forgotten.unwrap(), 1);
    assert!(matches!(
        requests.recv_timeout(SOON).unwrap(),
        Request::Configure(Setting::Suggestions(5))
    ));
    drop(link);

    // A host of version 5, which has settings but no suggestions, never
    // hears of the setting, and the connection is made all the same.
    let test = TestEndpoint::new();
    let mut options = link_options(&test);
    options.settings = vec![Setting::LateUpdates(Want::BEST), Setting::Suggestions(5)];
    let (seen, requests) = mpsc::channel::<Request>();
    let _host = FakeHost::start(&test.endpoint, move |mut peer: Peer| {
        peer.greet_as(5);
        while let Some((seq, request)) = peer.recv() {
            let reply = match &request {
                Request::Configure(Setting::LateUpdates(_)) => Reply::Ack { revision: 0 },
                Request::Input { .. } => composition(1, "蚊"),
                other => panic!("unexpected {other:?}"),
            };
            let _ = seen.send(request);
            peer.send(seq, &reply);
        }
    });
    let mut link = Link::new(options);
    assert_eq!(link.poll(t), LinkState::Connected);
    let typed = link
        .with(t, |client| client.input("k", Want::BEST))
        .unwrap();
    assert!(typed.suggestions.is_empty());
    assert!(matches!(
        requests.recv_timeout(SOON).unwrap(),
        Request::Configure(Setting::LateUpdates(_))
    ));
    assert!(matches!(
        requests.recv_timeout(SOON).unwrap(),
        Request::Input { .. }
    ));
    drop(link);
}
