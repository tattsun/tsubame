//! The host against clients that pass the identity check and then misbehave:
//! malformed frames, protocol violations, stalling, not reading. Each must be
//! contained to its own connection, cost bounded time and memory, and leave
//! the host serving everyone else. Runs on every platform.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Fixture, wait_for};
use tsubame_host::Host;
use tsubame_host::event::{CloseReason, Event};
use tsubame_host::late::StubLateSource;
use tsubame_ipc::proto::codec::{decode_reply, encode_request};
use tsubame_ipc::proto::frame::FrameBuffer;
use tsubame_ipc::proto::{
    ErrorCode, MAX_FRAME_LEN, MAX_READING_BYTES, PROTOCOL_VERSION, Reply, Request, Setting, Want,
};
use tsubame_ipc::transport::Connection;

/// A client that speaks the wire format by hand.
struct Raw {
    connection: Connection,
    frames: FrameBuffer,
}

impl Raw {
    fn connect(fixture: &Fixture) -> Raw {
        Raw {
            connection: Connection::connect(&fixture.endpoint, Duration::from_secs(10)).unwrap(),
            frames: FrameBuffer::new(),
        }
    }

    /// Connects and completes the handshake.
    fn greeted(fixture: &Fixture) -> Raw {
        let mut raw = Raw::connect(fixture);
        raw.request(
            1,
            &Request::Hello {
                min_version: 1,
                max_version: 1,
            },
        );
        assert!(matches!(raw.reply(), Some((1, Reply::HelloAck { .. }))));
        raw
    }

    fn write(&self, bytes: &[u8]) -> bool {
        self.connection
            .write_all(bytes, Duration::from_secs(5))
            .is_ok()
    }

    fn request(&self, seq: u32, request: &Request) -> bool {
        let mut frame = Vec::new();
        encode_request(seq, request, &mut frame).unwrap();
        self.write(&frame)
    }

    /// The next message from the host; `None` once it has closed the
    /// connection. Panics if the host neither answers nor closes in time.
    fn reply(&mut self) -> Option<(u32, Reply)> {
        let mut chunk = [0u8; 8192];
        loop {
            if let Some(body) = self.frames.next_frame().expect("the host frames correctly") {
                return Some(decode_reply(body).expect("the host encodes correctly"));
            }
            match self
                .connection
                .read(&mut chunk, Some(Duration::from_secs(20)))
            {
                Ok(0) => return None,
                Ok(n) => self.frames.extend(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                    panic!("the host neither answered nor closed the connection")
                }
                Err(_) => return None,
            }
        }
    }

    /// Asserts that the host closes the connection, optionally after one
    /// error reply, and returns how long that took.
    fn expect_close(&mut self, error: Option<ErrorCode>) -> Duration {
        let started = Instant::now();
        match (self.reply(), error) {
            (None, _) => {}
            (Some((_, Reply::Error(code))), Some(expected)) => {
                assert_eq!(code, expected);
                assert!(self.reply().is_none(), "the host kept the connection open");
            }
            (Some(other), _) => panic!("unexpected message {other:?}"),
        }
        started.elapsed()
    }
}

/// The host still converts for a well-behaved client.
fn assert_host_is_healthy(fixture: &Fixture, host: &Host) {
    let client = fixture.client();
    assert_eq!(
        client.input("neko", Want::BEST).unwrap().candidates[0].text,
        "猫"
    );
    drop(client);
    assert!(
        wait_for(Duration::from_secs(10), || host.stats().open == 0),
        "connections were left open: {:?}",
        host.stats()
    );
}

fn closed_with(fixture: &Fixture, reason: CloseReason) -> bool {
    wait_for(Duration::from_secs(10), || {
        fixture
            .events()
            .iter()
            .any(|e| matches!(e, Event::ConnectionClosed { reason: r, .. } if *r == reason))
    })
}

#[test]
fn the_handshake_is_mandatory_and_happens_once() {
    let fixture = Fixture::new();
    let host = fixture.host();

    // A request before the handshake.
    let mut raw = Raw::connect(&fixture);
    raw.request(
        1,
        &Request::Input {
            keys: "k".to_string(),
            want: Want::BEST,
        },
    );
    raw.expect_close(Some(ErrorCode::HandshakeRequired));

    // A second handshake.
    let mut raw = Raw::greeted(&fixture);
    raw.request(
        2,
        &Request::Hello {
            min_version: 1,
            max_version: 1,
        },
    );
    raw.expect_close(Some(ErrorCode::HandshakeRequired));

    // No version in common.
    let mut raw = Raw::connect(&fixture);
    raw.request(
        1,
        &Request::Hello {
            min_version: 7,
            max_version: 9,
        },
    );
    raw.expect_close(Some(ErrorCode::VersionUnsupported));

    // A newer client that also speaks this version is accepted at this
    // version.
    let mut raw = Raw::connect(&fixture);
    raw.request(
        1,
        &Request::Hello {
            min_version: 1,
            max_version: 9,
        },
    );
    assert!(matches!(
        raw.reply(),
        Some((
            1,
            Reply::HelloAck {
                version: PROTOCOL_VERSION,
                ..
            }
        ))
    ));
    drop(raw);

    assert!(closed_with(
        &fixture,
        CloseReason::Refused(ErrorCode::HandshakeRequired)
    ));
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn malformed_input_closes_only_that_connection() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let bystander = fixture.client();
    bystander.input("neko", Want::BEST).unwrap();

    // A length prefix beyond the limit: refused before any body is read.
    for length in [MAX_FRAME_LEN as u32 + 1, u32::MAX, 0, 4] {
        let mut raw = Raw::greeted(&fixture);
        raw.write(&length.to_le_bytes());
        raw.expect_close(Some(ErrorCode::InvalidMessage));
    }

    // Well-framed bodies that are not valid messages.
    let bodies: [&[u8]; 5] = [
        // Input with invalid UTF-8.
        &[0x10, 2, 0, 0, 0, 1, 0, 2, 0, 0xff, 0xfe],
        // Input with a control character.
        &[0x10, 2, 0, 0, 0, 1, 0, 1, 0, 0x1b],
        // Input asking for more candidates than the protocol allows.
        &[0x10, 2, 0, 0, 0, 200, 0, 1, 0, b'k'],
        // A string length that runs past the end of the frame.
        &[0x12, 2, 0, 0, 0, 1, 0, 0xff, 0x0f, b'a'],
        // Trailing bytes after a complete message.
        &[0x15, 2, 0, 0, 0, 0],
    ];
    for body in bodies {
        let mut raw = Raw::greeted(&fixture);
        let mut frame = (body.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(body);
        raw.write(&frame);
        raw.expect_close(Some(ErrorCode::InvalidMessage));
    }

    // Garbage before any handshake.
    let mut raw = Raw::connect(&fixture);
    raw.write(&[0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad]);
    raw.expect_close(Some(ErrorCode::InvalidMessage));

    assert!(closed_with(&fixture, CloseReason::Malformed));
    // The connection that behaved kept its composition throughout.
    assert_eq!(bystander.input("ga", Want::BEST).unwrap().reading, "ねこが");
    drop(bystander);
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn unknown_requests_are_refused_without_closing() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let mut raw = Raw::greeted(&fixture);

    // A message type from some future version.
    raw.write(&[8, 0, 0, 0, 0x60, 7, 0, 0, 0, 1, 2, 3]);
    assert_eq!(raw.reply(), Some((7, Reply::Error(ErrorCode::Unsupported))));
    // A setting from some future version.
    raw.write(&[7, 0, 0, 0, 0x17, 8, 0, 0, 0, 0xee, 1]);
    assert_eq!(raw.reply(), Some((8, Reply::Error(ErrorCode::Unsupported))));
    // The connection still works.
    raw.request(9, &Request::Status);
    assert!(matches!(raw.reply(), Some((9, Reply::Status(_)))));
    drop(raw);
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn requests_of_version_2_are_refused_on_a_version_1_connection() {
    let fixture = Fixture::new();
    let host = fixture.host();
    // `greeted` offers version 1 only, as a frontend built before version
    // 2 does.
    let mut raw = Raw::greeted(&fixture);

    let later = [
        Request::UndoCommit,
        Request::Phrases { fixed: Vec::new() },
        Request::PhraseCandidates {
            fixed: Vec::new(),
            count: 3,
        },
        Request::UserData,
        Request::SetLearning { on: false },
        Request::ClearLearning,
        Request::RemoveEntry {
            reading: "ねこ".to_string(),
            word: "猫".to_string(),
        },
        Request::ListEntries { start: 0 },
        Request::Configure(Setting::SecureInput(true)),
        Request::PrivateMode { set: Some(true) },
    ];
    for (i, request) in later.iter().enumerate() {
        let seq = 10 + i as u32;
        assert!(request.min_version() > 1);
        raw.request(seq, request);
        assert_eq!(
            raw.reply(),
            Some((seq, Reply::Error(ErrorCode::Unsupported)))
        );
    }

    // Everything version 1 has still works, commits included.
    raw.request(
        40,
        &Request::SetReading {
            reading: "ねこ".to_string(),
            want: Want::BEST,
        },
    );
    assert!(matches!(raw.reply(), Some((40, Reply::Composition(_)))));
    raw.request(
        41,
        &Request::Commit {
            text: "猫".to_string(),
        },
    );
    assert!(matches!(raw.reply(), Some((41, Reply::Ack { .. }))));
    drop(raw);
    assert_host_is_healthy(&fixture, &host);
}

/// What a frontend built before version 2 sends, in the order it sends it.
fn a_version_1_session() -> Vec<Request> {
    vec![
        Request::SetLeftContext {
            text: "昨日、".to_string(),
        },
        Request::Input {
            keys: "nekoga".to_string(),
            want: Want::BEST,
        },
        Request::Candidates {
            want: Want::top(5).with_segments(),
            prefix: String::new(),
        },
        Request::Backspace { want: Want::top(3) },
        Request::Commit {
            text: "猫".to_string(),
        },
        Request::SetReading {
            reading: "ねこがさかなをたべる".to_string(),
            want: Want::top(5).with_segments(),
        },
        Request::Candidates {
            want: Want::top(3),
            prefix: "ネコ".to_string(),
        },
        Request::Cancel,
        Request::Configure(Setting::LateUpdates(Want::NONE)),
        Request::SetReading {
            reading: "さかな".to_string(),
            want: Want::BEST,
        },
        Request::Commit {
            text: "魚".to_string(),
        },
        Request::Input {
            keys: "taberu".to_string(),
            want: Want::top(2),
        },
        Request::Cancel,
        Request::Status,
    ]
}

/// Runs the session and returns every reply, with what is expected to
/// differ between two connections taken out of the status.
fn answers(raw: &mut Raw, version: u16) -> Vec<Reply> {
    let mut replies = Vec::new();
    for (i, request) in a_version_1_session().iter().enumerate() {
        let seq = 100 + i as u32;
        assert!(request.min_version() == 1);
        raw.request(seq, request);
        let (got, mut reply) = raw.reply().expect("the host answers");
        assert_eq!(got, seq);
        assert!(!matches!(reply, Reply::Error(_)), "{request:?}: {reply:?}");
        if let Reply::Status(status) = &mut reply {
            assert_eq!(status.protocol_version, version);
            status.protocol_version = 0;
            status.connections = 0;
        }
        replies.push(reply);
    }
    replies
}

#[test]
fn a_version_1_connection_gets_the_answers_the_newest_version_gets() {
    let fixture = Fixture::new();
    let host = fixture.host();

    // A frontend built before version 2 existed offers version 1 only, and
    // is told version 1.
    let mut old = Raw::connect(&fixture);
    old.request(
        1,
        &Request::Hello {
            min_version: 1,
            max_version: 1,
        },
    );
    assert!(matches!(
        old.reply(),
        Some((1, Reply::HelloAck { version: 1, .. }))
    ));
    let old_answers = answers(&mut old, 1);
    drop(old);

    let mut new = Raw::connect(&fixture);
    new.request(
        1,
        &Request::Hello {
            min_version: 1,
            max_version: PROTOCOL_VERSION,
        },
    );
    assert!(matches!(
        new.reply(),
        Some((
            1,
            Reply::HelloAck {
                version: PROTOCOL_VERSION,
                ..
            }
        ))
    ));
    let new_answers = answers(&mut new, PROTOCOL_VERSION);
    drop(new);

    // The version decides which requests exist, and nothing else.
    assert_eq!(old_answers, new_answers);
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn a_version_2_connection_is_served_as_before_version_3() {
    let fixture = Fixture::new();
    let host = fixture.host();

    let hello = |raw: &mut Raw, max_version: u16| {
        raw.request(
            1,
            &Request::Hello {
                min_version: 1,
                max_version,
            },
        );
        match raw.reply() {
            Some((1, Reply::HelloAck { version, .. })) => version,
            other => panic!("{other:?}"),
        }
    };

    // A frontend built for version 2 is told version 2 and gets, request
    // for request, what the newest version gets.
    let mut old = Raw::connect(&fixture);
    assert_eq!(hello(&mut old, 2), 2);
    let old_answers = answers(&mut old, 2);
    let mut new = Raw::connect(&fixture);
    assert_eq!(hello(&mut new, PROTOCOL_VERSION), PROTOCOL_VERSION);
    let new_answers = answers(&mut new, PROTOCOL_VERSION);
    assert_eq!(old_answers, new_answers);

    // What version 3 added does not exist for it; asking is not fatal.
    assert_eq!(Request::NeuralStatus.min_version(), 3);
    old.request(200, &Request::NeuralStatus);
    assert_eq!(
        old.reply(),
        Some((200, Reply::Error(ErrorCode::Unsupported)))
    );
    old.request(201, &Request::UserData);
    assert!(matches!(old.reply(), Some((201, Reply::UserData(_)))));

    // On version 3 it is answered: this host has no neural lane.
    new.request(200, &Request::NeuralStatus);
    match new.reply() {
        Some((200, Reply::NeuralStatus(status))) => {
            assert_eq!(status, tsubame_ipc::proto::NeuralStatus::default());
        }
        other => panic!("{other:?}"),
    }

    // Version 5 added private mode: refused on an older connection (one of
    // version 2, one of version 4), which it nevertheless covers once a
    // newer one has switched it on.
    assert_eq!(Request::PrivateMode { set: None }.min_version(), 5);
    let mut four = Raw::connect(&fixture);
    assert_eq!(hello(&mut four, 4), 4);
    for raw in [&mut old, &mut four] {
        raw.request(202, &Request::PrivateMode { set: Some(true) });
        assert_eq!(
            raw.reply(),
            Some((202, Reply::Error(ErrorCode::Unsupported)))
        );
    }
    new.request(202, &Request::PrivateMode { set: None });
    assert_eq!(new.reply(), Some((202, Reply::PrivateMode { on: false })));
    drop((old, four, new));
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn silent_and_stalling_clients_are_dropped_in_bounded_time() {
    let fixture = Fixture::new();
    let host = fixture.host();
    // The fixture's host gives a peer 400 ms for each of these.
    let limit = Duration::from_secs(10);

    // Connects and never says anything.
    let mut raw = Raw::connect(&fixture);
    assert!(raw.expect_close(None) < limit);
    assert!(closed_with(&fixture, CloseReason::HandshakeTimeout));

    // Says half a handshake.
    let mut raw = Raw::connect(&fixture);
    raw.write(&[13, 0, 0, 0, 0x01, 1, 0]);
    assert!(raw.expect_close(None) < limit);

    // Completes the handshake, then starts a frame and stops.
    let mut raw = Raw::greeted(&fixture);
    raw.write(&[200, 0, 0, 0, 0x12, 2, 0, 0, 0]);
    assert!(raw.expect_close(None) < limit);
    assert!(closed_with(&fixture, CloseReason::Stalled));

    // Trickles a frame one byte at a time, each byte well inside the limit
    // but the frame as a whole not.
    let raw_trickle = Raw::greeted(&fixture);
    let mut frame = Vec::new();
    encode_request(
        2,
        &Request::SetReading {
            reading: "ねこがさかなをたべる".to_string(),
            want: Want::BEST,
        },
        &mut frame,
    )
    .unwrap();
    let started = Instant::now();
    let mut dropped = false;
    for byte in &frame {
        if !raw_trickle.write(std::slice::from_ref(byte)) {
            dropped = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut raw_trickle = raw_trickle;
    if !dropped {
        // The whole frame was written; the host must have dropped the
        // connection anyway instead of answering.
        assert!(raw_trickle.reply().is_none());
    }
    assert!(started.elapsed() < limit);

    // An idle connection that has completed its handshake is not dropped:
    // a frontend may sit unused for hours.
    let mut idle = Raw::greeted(&fixture);
    std::thread::sleep(Duration::from_millis(1200));
    idle.request(2, &Request::Status);
    assert!(matches!(idle.reply(), Some((2, Reply::Status(_)))));
    drop(idle);

    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn a_client_that_does_not_read_is_dropped() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let raw = Raw::greeted(&fixture);

    // Ask for large replies and never read them. Once the transport's
    // buffers are full the host's write blocks, and after its timeout it
    // gives the connection up. Our own writes then fail or block, which
    // ends the loop.
    let mut frame = Vec::new();
    encode_request(
        2,
        &Request::SetReading {
            reading: "ねこがさかなをたべる".repeat(40),
            want: Want::top(64).with_segments(),
        },
        &mut frame,
    )
    .unwrap();
    let started = Instant::now();
    let mut sent = 0;
    while started.elapsed() < Duration::from_secs(20) && host.stats().open > 0 {
        if raw
            .connection
            .write_all(&frame, Duration::from_millis(200))
            .is_err()
        {
            break;
        }
        sent += 1;
    }
    assert!(sent > 0);
    assert!(
        wait_for(Duration::from_secs(20), || host.stats().open == 0),
        "the host kept a connection whose client never reads"
    );
    assert!(closed_with(&fixture, CloseReason::WriteFailed));
    drop(raw);
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn readings_are_bounded() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let mut raw = Raw::greeted(&fixture);

    // The longest reading the protocol allows is accepted ...
    let longest = "あ".repeat(MAX_READING_BYTES / 3);
    raw.request(
        2,
        &Request::SetReading {
            reading: longest.clone(),
            want: Want::BEST,
        },
    );
    let Some((2, Reply::Composition(composition))) = raw.reply() else {
        panic!("expected a composition");
    };
    assert_eq!(composition.reading.len(), longest.len());
    assert_eq!(composition.candidates.len(), 1);

    // ... and typing beyond it is refused without changing anything.
    raw.request(
        3,
        &Request::Input {
            keys: "ka".to_string(),
            want: Want::BEST,
        },
    );
    assert_eq!(
        raw.reply(),
        Some((3, Reply::Error(ErrorCode::LimitExceeded)))
    );
    raw.request(
        4,
        &Request::Candidates {
            want: Want::BEST,
            prefix: String::new(),
        },
    );
    let Some((4, Reply::Candidates(list))) = raw.reply() else {
        panic!("expected candidates");
    };
    assert_eq!(
        list.revision, composition.revision,
        "the refused key started no revision"
    );
    assert_eq!(
        list.candidates[0].text.len(),
        composition.candidates[0].text.len()
    );

    // Many candidates for a long reading are cut to what fits in a frame,
    // and the reply says so.
    raw.request(
        5,
        &Request::Candidates {
            want: Want::top(64).with_segments(),
            prefix: String::new(),
        },
    );
    let Some((5, Reply::Candidates(list))) = raw.reply() else {
        panic!("expected candidates");
    };
    assert!(list.truncated);
    assert!(!list.candidates.is_empty() && list.candidates.len() < 64);

    // Typing key by key stops at the same limit.
    raw.request(6, &Request::Cancel);
    assert!(matches!(raw.reply(), Some((6, Reply::Ack { .. }))));
    let keys = "a".repeat(64);
    let mut accepted = 0usize;
    let mut seq = 7;
    loop {
        raw.request(
            seq,
            &Request::Input {
                keys: keys.clone(),
                want: Want::NONE,
            },
        );
        match raw.reply() {
            Some((_, Reply::Composition(composition))) => {
                accepted += 1;
                assert!(composition.reading.len() <= MAX_READING_BYTES);
            }
            Some((_, Reply::Error(ErrorCode::LimitExceeded))) => break,
            other => panic!("unexpected {other:?}"),
        }
        seq += 1;
        assert!(accepted < 1000, "the reading grew without bound");
    }
    assert_eq!(accepted, MAX_READING_BYTES / (64 * 3));
    drop(raw);
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn an_unknown_message_does_not_stand_in_for_the_handshake() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let mut raw = Raw::connect(&fixture);

    // Well-formed, of a type the host does not know, and sent first: it is
    // refused like any other request before the handshake, and does not
    // buy the connection a stay beyond the handshake deadline.
    raw.write(&[8, 0, 0, 0, 0x60, 7, 0, 0, 0, 1, 2, 3]);
    let took = raw.expect_close(Some(ErrorCode::HandshakeRequired));
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(closed_with(
        &fixture,
        CloseReason::Refused(ErrorCode::HandshakeRequired)
    ));
    drop(raw);
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn a_client_that_does_not_read_does_not_delay_updates_for_others() {
    let fixture = Fixture::new();
    let mut options = fixture.options();
    // A long reply timeout, so that the host keeps trying to write to the
    // client that does not read for the whole test.
    options.timeouts.reply = Duration::from_secs(8);
    options.timeouts.push = Duration::from_millis(150);
    options.late_source = Some(Arc::new(StubLateSource::new(Duration::from_millis(5))));
    let host = fixture.host_with(options);

    // One frontend asks for updates, then requests large replies and never
    // reads them, until the host is stuck writing to it.
    let mut stuck = Raw::greeted(&fixture);
    stuck.request(2, &Request::Configure(Setting::LateUpdates(Want::top(8))));
    assert!(matches!(stuck.reply(), Some((2, Reply::Ack { .. }))));
    let mut frame = Vec::new();
    encode_request(
        3,
        &Request::SetReading {
            reading: "ねこがさかなをたべる".repeat(40),
            want: Want::top(64).with_segments(),
        },
        &mut frame,
    )
    .unwrap();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20)
        && stuck
            .connection
            .write_all(&frame, Duration::from_millis(200))
            .is_ok()
    {}

    // Another frontend still gets its update promptly: the late-update
    // thread does not queue behind the reply the first one is not reading.
    let client = fixture.client();
    client
        .configure(Setting::LateUpdates(Want::top(3)))
        .unwrap();
    let asked = Instant::now();
    let composition = client.input("neko", Want::BEST).unwrap();
    assert!(
        wait_for(Duration::from_secs(20), || client
            .take_update()
            .is_some_and(|update| update.revision == composition.revision)),
        "no update arrived"
    );
    let waited = asked.elapsed();
    assert!(
        waited < Duration::from_secs(4),
        "the update waited {waited:?} behind another client"
    );
    assert!(host.stats().open >= 1);
    drop(stuck);
}
