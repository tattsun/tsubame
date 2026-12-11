//! The host against sandboxed clients that misbehave: what `hostile.rs`
//! does to ordinary clients, through the sandboxed endpoint, and a long
//! session of random requests that must change nothing. A sandboxed
//! application is the least trusted client the host has: whatever it sends,
//! it must cost bounded time and memory, be contained to its own
//! connection, and leave the user's data as it was.
//!
//! On Unix, where any process of the user can play a sandboxed client; see
//! `sandboxed.rs` for why not on Windows. The decoder these frames go
//! through is fuzzed (`fuzz/`, target `sandboxed_session` for this
//! endpoint).
#![cfg(unix)]

mod common;

use std::time::{Duration, Instant};

use common::{Fixture, wait_for};
use tsubame_host::Host;
use tsubame_host::event::{CloseReason, Event};
use tsubame_ipc::client::Client;
use tsubame_ipc::proto::codec::{decode_reply, encode_request};
use tsubame_ipc::proto::frame::FrameBuffer;
use tsubame_ipc::proto::{
    ErrorCode, FixedPhrase, MAX_FRAME_LEN, PROTOCOL_VERSION, Reply, Request, Setting, UserEntry,
    Want,
};
use tsubame_ipc::settings::{INPUT_METHOD, KEYS_PRESET, KEYS_TABLE, ROMAJI_TABLE};
use tsubame_ipc::transport::Connection;

const WAIT: Duration = Duration::from_secs(20);

/// A sandboxed client that speaks the wire format by hand.
struct Raw {
    connection: Connection,
    frames: FrameBuffer,
}

impl Raw {
    fn connect(fixture: &Fixture) -> Raw {
        Raw {
            connection: Connection::connect(
                &fixture.endpoint.clone().sandboxed(),
                Duration::from_secs(10),
            )
            .unwrap(),
            frames: FrameBuffer::new(),
        }
    }

    fn greeted(fixture: &Fixture) -> Raw {
        let mut raw = Raw::connect(fixture);
        raw.request(
            1,
            &Request::Hello {
                min_version: 1,
                max_version: PROTOCOL_VERSION,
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
    /// connection.
    fn reply(&mut self) -> Option<(u32, Reply)> {
        let mut chunk = [0u8; 8192];
        loop {
            if let Some(body) = self.frames.next_frame().expect("the host frames correctly") {
                return Some(decode_reply(body).expect("the host encodes correctly"));
            }
            match self.connection.read(&mut chunk, Some(WAIT)) {
                Ok(0) => return None,
                Ok(n) => self.frames.extend(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                    panic!("the host neither answered nor closed the connection")
                }
                Err(_) => return None,
            }
        }
    }

    /// The reply to the request numbered `seq`, skipping updates pushed in
    /// between; `None` once the host has closed the connection.
    fn answer(&mut self, seq: u32) -> Option<Reply> {
        loop {
            match self.reply()? {
                (s, reply) if s == seq => return Some(reply),
                (_, Reply::Update(_)) => continue,
                (s, other) => panic!("a reply to {s} while waiting for {seq}: {other:?}"),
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

/// A host that keeps user data and serves the sandboxed endpoint.
fn host(fixture: &Fixture) -> Host {
    let mut options = fixture.options();
    options.user_data.dir = Some(fixture.dir.join("user"));
    options.user_data.save_interval = Duration::from_millis(20);
    options.sandboxed_endpoint = true;
    let host = fixture.host_with(options);
    assert!(wait_for(WAIT, || fixture
        .events()
        .contains(&Event::SandboxedListening)));
    host
}

/// Waits until the host has let go of every connection: an application
/// gets only a few at once, and the tests open many one after another.
fn settle(host: &Host) {
    assert!(
        wait_for(WAIT, || host.stats().open == 0),
        "connections were left open: {:?}",
        host.stats()
    );
}

fn closed_with(fixture: &Fixture, reason: CloseReason) -> bool {
    wait_for(WAIT, || {
        fixture
            .events()
            .iter()
            .any(|e| matches!(e, Event::ConnectionClosed { reason: r, .. } if *r == reason))
    })
}

/// Both ways in still convert.
fn assert_host_is_healthy(fixture: &Fixture, host: &Host) {
    settle(host);
    let ordinary = fixture.client();
    let composition = ordinary.input("neko", Want::BEST).unwrap();
    assert_eq!(composition.reading, "ねこ");
    assert!(!composition.candidates.is_empty());
    drop(ordinary);
    let mut raw = Raw::greeted(fixture);
    raw.request(
        2,
        &Request::Input {
            keys: "neko".to_string(),
            want: Want::BEST,
        },
    );
    assert!(matches!(raw.answer(2), Some(Reply::Composition(c)) if c.reading == "ねこ"));
    drop(raw);
    settle(host);
}

#[test]
fn a_sandboxed_client_must_greet_first_and_once() {
    let fixture = Fixture::new();
    let host = host(&fixture);

    // A request before the handshake, even one it may make later.
    let mut raw = Raw::connect(&fixture);
    raw.request(
        1,
        &Request::Input {
            keys: "k".to_string(),
            want: Want::BEST,
        },
    );
    raw.expect_close(Some(ErrorCode::HandshakeRequired));
    // And one it may never make: the same answer, nothing more.
    let mut raw = Raw::connect(&fixture);
    raw.request(1, &Request::UserData);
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
            min_version: PROTOCOL_VERSION + 1,
            max_version: PROTOCOL_VERSION + 3,
        },
    );
    raw.expect_close(Some(ErrorCode::VersionUnsupported));

    assert!(closed_with(
        &fixture,
        CloseReason::Refused(ErrorCode::HandshakeRequired)
    ));
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn malformed_input_from_a_sandboxed_client_closes_only_that_connection() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    // Two bystanders that are in the middle of typing: an ordinary
    // application and another connection of the sandboxed one.
    let ordinary = fixture.client();
    ordinary.input("neko", Want::BEST).unwrap();
    let mut neighbour = Raw::greeted(&fixture);
    neighbour.request(
        2,
        &Request::Input {
            keys: "neko".to_string(),
            want: Want::BEST,
        },
    );
    assert!(matches!(neighbour.answer(2), Some(Reply::Composition(_))));

    for length in [MAX_FRAME_LEN as u32 + 1, u32::MAX, 0, 4] {
        let mut raw = Raw::greeted(&fixture);
        raw.write(&length.to_le_bytes());
        raw.expect_close(Some(ErrorCode::InvalidMessage));
    }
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
    let mut raw = Raw::connect(&fixture);
    raw.write(&[0xde, 0xad, 0xbe, 0xef, 0xde, 0xad, 0xbe, 0xef, 0xde, 0xad]);
    raw.expect_close(Some(ErrorCode::InvalidMessage));
    assert!(closed_with(&fixture, CloseReason::Malformed));

    // Both bystanders kept their compositions.
    assert_eq!(ordinary.input("ga", Want::BEST).unwrap().reading, "ねこが");
    neighbour.request(
        3,
        &Request::Input {
            keys: "ga".to_string(),
            want: Want::BEST,
        },
    );
    assert!(matches!(neighbour.answer(3), Some(Reply::Composition(c)) if c.reading == "ねこが"));
    drop(ordinary);
    drop(neighbour);
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn unknown_and_forbidden_requests_are_refused_without_closing() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let mut raw = Raw::greeted(&fixture);

    // A message type from some future version, and a setting.
    raw.write(&[8, 0, 0, 0, 0x60, 7, 0, 0, 0, 1, 2, 3]);
    assert_eq!(raw.reply(), Some((7, Reply::Error(ErrorCode::Unsupported))));
    raw.write(&[7, 0, 0, 0, 0x17, 8, 0, 0, 0, 0xee, 1]);
    assert_eq!(raw.reply(), Some((8, Reply::Error(ErrorCode::Unsupported))));

    // Everything a sandboxed client may not ask, sent as frames of its own
    // (the client library is not involved), pipelined.
    let forbidden = [
        Request::UserData,
        Request::ListEntries { start: 0 },
        Request::ListEntries { start: u32::MAX },
        Request::AddEntry(UserEntry {
            reading: "ねこ".to_string(),
            word: "根子".to_string(),
            pos: "名詞".to_string(),
            comment: String::new(),
        }),
        Request::RemoveEntry {
            reading: "ねこ".to_string(),
            word: "猫".to_string(),
        },
        Request::SetLearning { on: false },
        Request::ClearLearning,
        Request::NeuralStatus,
        Request::Configure(Setting::RomajiTable("a\tい\n".to_string())),
    ];
    for (i, request) in forbidden.iter().enumerate() {
        assert!(raw.request(100 + i as u32, request));
    }
    for (i, request) in forbidden.iter().enumerate() {
        assert_eq!(
            raw.answer(100 + i as u32),
            Some(Reply::Error(ErrorCode::NotPermitted)),
            "{request:?}"
        );
    }
    // The connection still works.
    raw.request(9, &Request::Status);
    assert!(matches!(raw.answer(9), Some(Reply::Status(_))));
    drop(raw);
    assert!(!fixture.events().iter().any(|event| matches!(
        event,
        Event::ConnectionClosed {
            reason: CloseReason::Refused(_),
            ..
        }
    )));
    assert_host_is_healthy(&fixture, &host);
}

#[test]
fn silent_and_stalling_sandboxed_clients_are_dropped_and_give_their_room_back() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    // The fixture's host gives a peer 400 ms for each of these.
    let limit = Duration::from_secs(10);

    // As many as one application may have, connected and silent.
    let mut silent: Vec<Raw> = (0..4).map(|_| Raw::connect(&fixture)).collect();
    for raw in &mut silent {
        assert!(raw.expect_close(None) < limit);
    }
    assert!(closed_with(&fixture, CloseReason::HandshakeTimeout));
    drop(silent);
    settle(&host);

    // Completes the handshake, then starts a frame and stops.
    let mut raw = Raw::greeted(&fixture);
    raw.write(&[200, 0, 0, 0, 0x12, 2, 0, 0, 0]);
    assert!(raw.expect_close(None) < limit);
    assert!(closed_with(&fixture, CloseReason::Stalled));
    drop(raw);
    settle(&host);

    // The room they took is free again: four connections at once work.
    let mut four: Vec<Raw> = (0..4).map(|_| Raw::greeted(&fixture)).collect();
    for raw in &mut four {
        raw.request(2, &Request::Status);
        assert!(matches!(raw.answer(2), Some(Reply::Status(_))));
    }
    drop(four);
    assert_host_is_healthy(&fixture, &host);
}

/// Silent connections take no room from applications that speak: the
/// room is counted per application, and a connection belongs to one only
/// once it has said something. Before the security review of 2026-12-12 a
/// single application could open as many silent connections as the room
/// holds and keep every other sandboxed application out.
#[test]
fn silent_sandboxed_connections_do_not_keep_others_out() {
    let fixture = Fixture::new();
    let mut options = fixture.options();
    options.sandboxed_endpoint = true;
    // Long enough for the silent connections to be open all at once.
    options.timeouts.handshake = Duration::from_secs(10);
    let host = fixture.host_with(options);
    assert!(wait_for(WAIT, || fixture
        .events()
        .contains(&Event::SandboxedListening)));

    let silent: Vec<Raw> = (0..32).map(|_| Raw::connect(&fixture)).collect();
    assert!(
        wait_for(WAIT, || host.stats().open >= 32),
        "the silent connections were not all accepted: {:?}",
        host.stats()
    );
    let mut raw = Raw::greeted(&fixture);
    raw.request(
        2,
        &Request::Input {
            keys: "neko".to_string(),
            want: Want::BEST,
        },
    );
    assert!(matches!(raw.answer(2), Some(Reply::Composition(c)) if c.reading == "ねこ"));
    assert!(
        !fixture
            .events()
            .iter()
            .any(|e| matches!(e, Event::SandboxedLimit { .. })),
        "a limit was reached"
    );
    drop(raw);
    drop(silent);
    settle(&host);
}

#[test]
fn a_sandboxed_client_that_does_not_read_is_dropped() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let raw = Raw::greeted(&fixture);
    // Large replies, never read: within the sandboxed reading limit.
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
    while started.elapsed() < WAIT && host.stats().open > 0 {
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
        wait_for(WAIT, || host.stats().open == 0),
        "the host kept a sandboxed connection whose client never reads"
    );
    assert!(closed_with(&fixture, CloseReason::WriteFailed));
    drop(raw);
    assert_host_is_healthy(&fixture, &host);
}

/// A small deterministic random number generator (xorshift64*), so that a
/// failure can be replayed from its seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len() as u64) as usize]
    }

    fn want(&mut self) -> Want {
        let want = Want::top(1 + self.below(64) as u8);
        if self.below(2) == 0 {
            want.with_segments()
        } else {
            want
        }
    }
}

const KEYS: [&str; 8] = ["neko", "ga", "sakana", "wo", "taberu", "n", "x", "-"];
const READINGS: [&str; 6] = ["ねこ", "さかな", "ねこがさかなをたべる", "つばめ", "", "ん"];
const TEXTS: [&str; 6] = ["猫", "ネコ", "魚", "サカナ", "猫が魚を食べる", "燕"];

/// One request of any kind, allowed or not, with arguments drawn from a
/// small vocabulary so that conversions and commits really happen.
fn random_request(random: &mut Random) -> Request {
    // Phrases of 1 to 6 characters; the leading ones may have a spelling.
    let fixed = |random: &mut Random| {
        let spelled = random.below(3);
        (0..random.below(4))
            .map(|i| FixedPhrase {
                chars: 1 + random.below(6) as u16,
                text: (i < spelled).then(|| random.pick(&TEXTS).to_string()),
            })
            .collect::<Vec<_>>()
    };
    match random.below(27) {
        0 => Request::Status,
        1..=4 => Request::Input {
            keys: random.pick(&KEYS).to_string(),
            want: random.want(),
        },
        5 => Request::Backspace {
            want: random.want(),
        },
        6 => Request::SetReading {
            reading: random.pick(&READINGS).repeat(1 + random.below(3) as usize),
            want: random.want(),
        },
        7 => Request::Candidates {
            want: random.want(),
            prefix: random.pick(&READINGS).to_string(),
        },
        8 | 9 => Request::Commit {
            text: random.pick(&TEXTS).to_string(),
        },
        10 => Request::Cancel,
        11 => Request::SetLeftContext {
            text: random.pick(&TEXTS).to_string(),
        },
        12 => Request::UndoCommit,
        13 => Request::Phrases {
            fixed: fixed(random),
        },
        14 => Request::PhraseCandidates {
            fixed: fixed(random),
            count: random.below(20) as u8,
        },
        15 => Request::Configure(match random.below(3) {
            0 => Setting::LateUpdates(random.want()),
            1 => Setting::SecureInput(random.below(2) == 0),
            _ => Setting::RomajiTable("a\tい\n".to_string()),
        }),
        16 => Request::UserData,
        17 => Request::SetLearning {
            on: random.below(2) == 0,
        },
        18 => Request::ClearLearning,
        19 => Request::AddEntry(UserEntry {
            // A valid entry (the encoder refuses others): the refusal must
            // be the host's.
            reading: random.pick(&READINGS[..4]).to_string(),
            word: random.pick(&TEXTS).to_string(),
            pos: "名詞".to_string(),
            comment: String::new(),
        }),
        20 => Request::RemoveEntry {
            reading: "つばめ".to_string(),
            word: "燕".to_string(),
        },
        22 | 23 => {
            // A stretch of a line, or a caret in it.
            let text: String = (0..1 + random.below(3))
                .map(|_| random.pick(&TEXTS))
                .collect();
            let chars = text.chars().count() as u64;
            let start = random.below(chars + 1);
            let end = start + random.below(chars - start + 1);
            Request::Reconvert {
                text,
                start: start as u16,
                end: end as u16,
            }
        }
        24 => Request::GetSetting {
            name: random.pick(&SETTING_NAMES).to_string(),
        },
        25 | 26 => Request::SetSetting {
            name: random.pick(&SETTING_NAMES).to_string(),
            value: random.pick(&SETTING_VALUES).to_string(),
        },
        _ => {
            if random.below(2) == 0 {
                Request::ListEntries {
                    start: random.below(4) as u32,
                }
            } else {
                Request::NeuralStatus
            }
        }
    }
}

/// Names a sandboxed client asks for: the three it may read, one it may
/// not, and two that are no setting.
const SETTING_NAMES: [&str; 6] = [
    KEYS_PRESET,
    KEYS_TABLE,
    INPUT_METHOD,
    ROMAJI_TABLE,
    "keys",
    "no.such.setting",
];
/// Values it tries to set: valid ones, the default, and an invalid one.
const SETTING_VALUES: [&str; 6] = [
    "atok",
    "",
    "emacs",
    "kana",
    "Composition\tCtrl k\tCancel\n",
    "a\tあ\n",
];

/// Whether a sandboxed client may make the request (the rule the host
/// enforces, written out again independently of its code).
fn allowed(request: &Request) -> bool {
    match request {
        Request::GetSetting { name } => {
            return name == KEYS_PRESET || name == KEYS_TABLE || name == INPUT_METHOD;
        }
        Request::SetSetting { .. } => return false,
        _ => {}
    }
    !matches!(
        request,
        Request::UserData
            | Request::SetLearning { .. }
            | Request::ClearLearning
            | Request::AddEntry(_)
            | Request::RemoveEntry { .. }
            | Request::ListEntries { .. }
            | Request::NeuralStatus
            | Request::Configure(Setting::RomajiTable(_))
    )
}

#[test]
fn a_long_random_sandboxed_session_learns_nothing_and_changes_nothing() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let ordinary = fixture.client();
    assert!(
        ordinary
            .add_entry(&UserEntry {
                reading: "つばめ".to_string(),
                word: "燕".to_string(),
                pos: "名詞".to_string(),
                comment: String::new(),
            })
            .unwrap()
    );
    ordinary.set_reading("ねこ", Want::BEST).unwrap();
    ordinary.commit("ネコ").unwrap();
    let best = |client: &Client| {
        let best = client.set_reading("ねこ", Want::BEST).unwrap().candidates[0]
            .text
            .clone();
        client.cancel().unwrap();
        best
    };
    assert_eq!(best(&ordinary), "ネコ");
    let before = ordinary.user_data().unwrap();
    ordinary.set_setting(KEYS_PRESET, "kotoeri").unwrap();
    let settings = |client: &Client| {
        [KEYS_PRESET, KEYS_TABLE, INPUT_METHOD].map(|name| client.setting(name).unwrap())
    };
    let settings_before = settings(&ordinary);

    for seed in [0x5eed_u64, 0x7517_ba3e, 0xdead_beef] {
        let mut random = Random(seed);
        let mut raw = Raw::greeted(&fixture);
        let mut seq = 2;
        for step in 0..400 {
            let request = random_request(&mut random);
            seq += 1;
            assert!(raw.request(seq, &request), "seed {seed:#x}, step {step}");
            let reply = raw.answer(seq);
            let context = format!("seed {seed:#x}, step {step}: {request:?} -> {reply:?}");
            let Some(reply) = reply else {
                panic!("the host closed the connection; {context}");
            };
            if !allowed(&request) {
                assert_eq!(reply, Reply::Error(ErrorCode::NotPermitted), "{context}");
            }
            match &reply {
                Reply::UserData(_)
                | Reply::Entries(_)
                | Reply::NeuralStatus(_)
                | Reply::Count { .. } => panic!("the user's data was answered; {context}"),
                Reply::Status(status) => {
                    assert_eq!(status.connections, 0, "{context}");
                    assert!(!status.late_updates_available, "{context}");
                }
                Reply::Error(code) => assert!(!code.is_fatal(), "{context}"),
                _ => {}
            }
        }
        drop(raw);
        // Only the ordinary client left.
        assert!(wait_for(WAIT, || host.stats().open == 1));
    }

    // Give the saving thread time to write anything it was given.
    std::thread::sleep(Duration::from_millis(200));
    let after = ordinary.user_data().unwrap();
    assert_eq!(
        (after.learning, after.lessons, after.entries),
        (before.learning, before.lessons, before.entries)
    );
    assert_eq!(settings(&ordinary), settings_before);
    assert_eq!(best(&ordinary), "ネコ");
    drop(ordinary);
    assert_host_is_healthy(&fixture, &host);
}
