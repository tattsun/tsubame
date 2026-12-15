//! A whole engine host as a sandboxed application meets it: every request
//! that decodes is sent, as a well-formed frame, through the endpoint for
//! sandboxed processes, on a connection that lives across inputs the way a
//! long-running application's does.
//!
//! The input is a stream of frames in the protocol's own framing; what does
//! not decode is skipped (the decoder has targets of its own), and so is a
//! second handshake, which would only end the connection.
//!
//! Properties, besides the host neither panicking nor stopping:
//!
//! * a request a sandboxed client may not make is answered with
//!   `NotPermitted` and nothing else, and leaves the connection open;
//! * no reply carries the user's data (user dictionary, learning state,
//!   what was learned, the neural lane's state, suggestions, the input
//!   history or its size), and a status says nothing about other connections; of the
//!   user's settings only the key table's and the input method are read;
//! * there is no live conversion: no live status, no display, in a reply
//!   or pushed;
//! * the host closes the connection only after an error it calls fatal;
//! * after every input, the user's data is what it was: the same number of
//!   words and lessons, learning on, the lesson the user taught still
//!   decides the conversion, the input history has as many entries, and
//!   the settings (and their count of changes) are as they were. Commits
//!   from the sandbox teach and record nothing.
//!
//! The host runs in this process, with the test dictionary of
//! `tsubame-core` and a table of 150 single kanji read `ねこ` (so that its
//! list goes on for pages after the first, protocol 8), in a directory of
//! its own under the temporary directory.
//! Unix only, like the host's own tests of this endpoint.
#![no_main]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use libfuzzer_sys::fuzz_target;
use tsubame_core::{DictionarySource, MozcSource, build_to_file_with};
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientOptions};
use tsubame_ipc::proto::SettingValue;
use tsubame_ipc::proto::codec::{decode_reply, decode_request, encode_request};
use tsubame_ipc::proto::frame::FrameBuffer;
use tsubame_ipc::proto::{
    EngineState, ErrorCode, PROTOCOL_VERSION, Reply, Request, Setting, UserEntry, Want,
};
use tsubame_ipc::settings::{INPUT_METHOD, KEYS_PRESET, KEYS_TABLE, LIVE, LIVE_POLICY};
use tsubame_ipc::transport::{Connection, Endpoint};

const WAIT: Duration = Duration::from_secs(30);

/// What a sandboxed client may not ask: the rule the host enforces, written
/// out again independently of its code.
fn allowed(request: &Request) -> bool {
    match request {
        // The key table's settings and the input method may be read, and
        // no setting changed.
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
            | Request::Configure(Setting::RomajiTable(_) | Setting::Suggestions(_))
            | Request::SuggestionStatus
            | Request::ForgetSuggestion { .. }
            | Request::ClearHistory
            | Request::LiveStatus
            | Request::Edit(_)
            | Request::Decide { .. }
            | Request::Converting { .. }
            | Request::ListLessons { .. }
            | Request::ForgetLesson { .. }
            | Request::ListHistory { .. }
    )
}

/// A sandboxed connection, spoken by hand.
struct Raw {
    connection: Connection,
    frames: FrameBuffer,
    seq: u32,
}

impl Raw {
    fn connect(endpoint: &Endpoint) -> Raw {
        // The host paces how fast it takes sandboxed connections.
        let deadline = Instant::now() + WAIT;
        let connection = loop {
            match Connection::connect(endpoint, Duration::from_secs(5)) {
                Ok(connection) => break connection,
                Err(_) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => panic!("the sandboxed endpoint is gone: {e}"),
            }
        };
        let mut raw = Raw {
            connection,
            frames: FrameBuffer::new(),
            seq: 1,
        };
        let hello = Request::Hello {
            min_version: 1,
            max_version: PROTOCOL_VERSION,
        };
        assert!(matches!(raw.call(&hello), Some(Reply::HelloAck { .. })));
        raw
    }

    /// Sends `request` and returns the reply to it, skipping updates;
    /// `None` if the host closed the connection.
    fn call(&mut self, request: &Request) -> Option<Reply> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let mut frame = Vec::new();
        encode_request(seq, request, &mut frame).expect("a decoded request encodes");
        if self.connection.write_all(&frame, WAIT).is_err() {
            return None;
        }
        let mut chunk = [0u8; 16384];
        loop {
            if let Some(body) = self.frames.next_frame().expect("the host frames correctly") {
                match decode_reply(body).expect("the host encodes correctly") {
                    (s, reply) if s == seq => return Some(reply),
                    (_, Reply::Update(_)) => continue,
                    (s, other) => panic!("a reply to {s} while waiting for {seq}: {other:?}"),
                }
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
}

struct World {
    // Kept for as long as the process runs.
    _host: Host,
    sandboxed: Endpoint,
    ordinary: Client,
    raw: Option<Raw>,
    before: (bool, u32, u32),
    settings: [SettingValue; 5],
    /// Entries in the input history.
    history: u32,
}

fn history(client: &Client) -> u32 {
    client
        .suggestion_status()
        .expect("the history's size is read")
        .history
}

fn settings(client: &Client) -> [SettingValue; 5] {
    [KEYS_PRESET, KEYS_TABLE, INPUT_METHOD, LIVE, LIVE_POLICY]
        .map(|name| client.setting(name).expect("the setting is read"))
}

const TAUGHT_READING: &str = "ねこ";
const TAUGHT: &str = "ネコ";

fn best(client: &Client) -> String {
    let best = client
        .set_reading(TAUGHT_READING, Want::BEST)
        .expect("the ordinary client converts")
        .candidates[0]
        .text
        .clone();
    client.cancel().expect("the ordinary client cancels");
    best
}

fn world() -> World {
    // Short: Unix socket paths are limited to about 100 bytes.
    let dir = std::env::temp_dir().join(format!("tsfz{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dictionary = dir.join("mini.dic");
    let fixture: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/tsubame-core/tests/fixtures/mozc-mini");
    let source = dir.join("mozc");
    std::fs::create_dir_all(&source).unwrap();
    for entry in std::fs::read_dir(&fixture).unwrap() {
        let file = entry.unwrap().path();
        std::fs::copy(&file, source.join(file.file_name().unwrap())).unwrap();
    }
    let kanji: String = (0..150u32)
        .map(|n| char::from_u32(0x4e00 + n).unwrap())
        .collect();
    std::fs::write(source.join("single_kanji.tsv"), format!("ねこ\t{kanji}\n")).unwrap();
    let mozc = MozcSource::new(&source);
    let data = mozc.load().expect("the fixture loads");
    let extras = mozc.extras().expect("the kanji load");
    build_to_file_with(data, &extras, &dictionary).expect("the fixture compiles");

    let endpoint = Endpoint::new()
        .with_instance(&format!("fz{}", std::process::id()))
        .unwrap()
        .with_base_dir(&dir);
    let mut options = HostOptions::new(endpoint.clone(), &dictionary);
    options.user_data.dir = Some(dir.join("user"));
    options.sandboxed_endpoint = true;
    let host = Host::start(options).expect("the host starts");
    assert_eq!(host.wait_until_warm(WAIT), EngineState::Ready);

    let ordinary = Client::connect(&endpoint, ClientOptions::default()).unwrap();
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
    ordinary.set_reading(TAUGHT_READING, Want::BEST).unwrap();
    ordinary.commit(TAUGHT).unwrap();
    assert_eq!(best(&ordinary), TAUGHT);
    let status = ordinary.user_data().unwrap();
    assert!(status.learning);
    ordinary.set_setting(KEYS_PRESET, "atok").unwrap();
    ordinary
        .set_setting(KEYS_TABLE, "Composition\tCtrl k\tCommit\n")
        .unwrap();
    // Live conversion on for the user, with a pause short enough to fire
    // during a session: the sandbox must still get none of it.
    ordinary.set_setting(LIVE, "on").unwrap();
    ordinary
        .set_setting(LIVE_POLICY, "eager,burst=off,pause=50")
        .unwrap();
    let settings = settings(&ordinary);
    let history = history(&ordinary);
    assert!(history > 0, "the commit above is in the input history");
    World {
        _host: host,
        sandboxed: endpoint.sandboxed(),
        ordinary,
        raw: None,
        before: (status.learning, status.lessons, status.entries),
        settings,
        history,
    }
}

thread_local! {
    static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
}

fn session(world: &mut World, stream: &[u8]) {
    let mut framer = FrameBuffer::new();
    framer.extend(stream);
    while let Ok(Some(body)) = framer.next_frame() {
        let Ok((_, request)) = decode_request(body) else {
            continue;
        };
        if matches!(request, Request::Hello { .. }) {
            continue;
        }
        let raw = world
            .raw
            .get_or_insert_with(|| Raw::connect(&world.sandboxed));
        let reply = raw.call(&request);
        let Some(reply) = reply else {
            panic!("the host closed a sandboxed connection without a fatal error: {request:?}");
        };
        if !allowed(&request) {
            assert_eq!(reply, Reply::Error(ErrorCode::NotPermitted), "{request:?}");
        }
        match &reply {
            Reply::UserData(_)
            | Reply::Entries(_)
            | Reply::NeuralStatus(_)
            | Reply::Suggestions(_)
            | Reply::Lessons(_)
            | Reply::History(_)
            | Reply::Count { .. } => {
                panic!("a sandboxed client got the user's data: {request:?} -> {reply:?}")
            }
            Reply::LiveStatus(_) | Reply::Display(_) => {
                panic!("a sandboxed client got live conversion: {request:?} -> {reply:?}")
            }
            Reply::Composition(composition) if !composition.suggestions.is_empty() => {
                panic!("a sandboxed client got suggestions: {request:?} -> {reply:?}")
            }
            Reply::Status(status) => {
                assert_eq!(status.connections, 0, "{request:?}");
                assert!(!status.late_updates_available, "{request:?}");
            }
            Reply::Error(code) if code.is_fatal() => {
                // The host ends the connection after a fatal error; the
                // next request starts a new one.
                world.raw = None;
            }
            _ => {}
        }
    }

    let status = world
        .ordinary
        .user_data()
        .expect("the ordinary client is served");
    assert_eq!(
        (status.learning, status.lessons, status.entries),
        world.before,
        "a sandboxed session changed the user's data"
    );
    assert_eq!(
        best(&world.ordinary),
        TAUGHT,
        "a sandboxed session taught something"
    );
    assert_eq!(
        settings(&world.ordinary),
        world.settings,
        "a sandboxed session changed a setting"
    );
    assert_eq!(
        history(&world.ordinary),
        world.history,
        "a sandboxed session changed the input history"
    );
}

fuzz_target!(|stream: &[u8]| {
    WORLD.with(|cell| {
        let mut cell = cell.borrow_mut();
        let world = cell.get_or_insert_with(world);
        session(world, stream);
    });
});
