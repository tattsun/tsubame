//! Helpers shared by the integration tests of this crate.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tsubame_core::{Dictionary, DictionarySource, MozcSource, build_to_file};
use tsubame_host::event::Event;
use tsubame_host::{Host, HostOptions, Timeouts};
use tsubame_ipc::client::{Client, ClientOptions};
use tsubame_ipc::proto::EngineState;
use tsubame_ipc::transport::Endpoint;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A private endpoint and a scratch directory holding the fixture
/// dictionary, removed when the test ends.
pub struct Fixture {
    pub endpoint: Endpoint,
    pub dir: PathBuf,
    pub dictionary: PathBuf,
    pub events: Arc<Mutex<Vec<Event>>>,
}

impl Fixture {
    pub fn new() -> Self {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let dir = socket_base().join(format!("tsh{pid}x{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        let endpoint = Endpoint::new()
            .with_instance(&format!("h{pid}x{n}"))
            .unwrap()
            .with_base_dir(&dir);
        let dictionary = dir.join("mini.dic");
        build_dictionary(&dictionary);
        Fixture {
            endpoint,
            dir,
            dictionary,
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Host options for this fixture, with short timeouts so that tests of
    /// slow peers finish quickly, and events recorded.
    pub fn options(&self) -> HostOptions {
        let mut options = HostOptions::new(self.endpoint.clone(), &self.dictionary);
        options.timeouts = Timeouts {
            handshake: Duration::from_millis(400),
            frame: Duration::from_millis(400),
            reply: Duration::from_millis(400),
            push: Duration::from_millis(250),
        };
        let events = Arc::clone(&self.events);
        options.events = Some(Arc::new(move |event: &Event| {
            events.lock().unwrap().push(event.clone());
        }));
        options
    }

    /// Starts a host and waits until it can convert.
    pub fn host(&self) -> Host {
        self.host_with(self.options())
    }

    pub fn host_with(&self, options: HostOptions) -> Host {
        let host = Host::start(options).expect("the host starts");
        assert_eq!(
            host.wait_until_warm(Duration::from_secs(30)),
            EngineState::Ready
        );
        host
    }

    pub fn client(&self) -> Client {
        Client::connect(&self.endpoint, client_options()).expect("the client connects")
    }

    pub fn events(&self) -> Vec<Event> {
        self.events.lock().unwrap().clone()
    }

    /// The same dictionary, opened directly, to compare against.
    pub fn core_dictionary(&self) -> Arc<Dictionary> {
        Arc::new(Dictionary::open(&self.dictionary).unwrap())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Generous timeouts: these tests check behaviour, not speed, and CI
/// machines can stall for a while.
pub fn client_options() -> ClientOptions {
    ClientOptions {
        call_timeout: Duration::from_secs(20),
        connect_timeout: Duration::from_secs(20),
        ..ClientOptions::default()
    }
}

pub fn build_dictionary(path: &Path) {
    build_dictionary_from(&mini_source(), path);
}

/// Builds the fixture dictionary with `entries` added (lines in its own
/// format, see its README) to `path`, from a copy of its source next to it.
pub fn build_dictionary_with(path: &Path, entries: &str) {
    build_dictionary_from(&source_with(path, entries), path);
}

/// The source of [`build_dictionary_with`]: the fixture's and `entries`.
fn source_with(path: &Path, entries: &str) -> PathBuf {
    let source = path.with_extension("source");
    std::fs::create_dir_all(&source).unwrap();
    for file in std::fs::read_dir(mini_source()).unwrap() {
        let file = file.unwrap().path();
        std::fs::copy(&file, source.join(file.file_name().unwrap())).unwrap();
    }
    let words = source.join("dictionary01.txt");
    let mut text = std::fs::read_to_string(&words).unwrap();
    text.push_str(entries);
    std::fs::write(&words, text).unwrap();
    source
}

/// Class ids that [`build_dictionary_with_people`] adds to the fixture's
/// five: people's full names, and family names.
pub const FULL_NAME: u16 = 5;
pub const FAMILY_NAME: u16 = 6;

/// Like [`build_dictionary_with`], with classes for people's names, which
/// connect to other words as the fixture's nouns do.
pub fn build_dictionary_with_people(path: &Path, entries: &str) {
    const NOUN: usize = 1;
    let source = source_with(path, entries);
    let file = source.join("id.def");
    let classes = std::fs::read_to_string(&file).unwrap()
        + &format!(
            "{FULL_NAME} 名詞,固有名詞,人名,一般,*,*,*\n\
             {FAMILY_NAME} 名詞,固有名詞,人名,姓,*,*,*\n"
        );
    std::fs::write(&file, classes).unwrap();
    let file = source.join("connection_single_column.txt");
    let costs: Vec<String> = std::fs::read_to_string(&file)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let old: usize = costs[0].parse().unwrap();
    let new = usize::from(FAMILY_NAME) + 1;
    let as_old = |class: usize| if class < old { class } else { NOUN };
    let mut table = format!("{new}\n");
    for left in 0..new {
        for right in 0..new {
            table += &costs[1 + as_old(left) * old + as_old(right)];
            table.push('\n');
        }
    }
    std::fs::write(&file, table).unwrap();
    build_dictionary_from(&source, path);
}

fn mini_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini")
}

fn build_dictionary_from(source: &Path, path: &Path) {
    let data = MozcSource::new(source).load().expect("the fixture loads");
    build_to_file(data, path).expect("the fixture compiles");
}

/// Where the fixtures put their directories, which hold the host's
/// sockets. A Unix socket's path must be shorter than 104 bytes on macOS
/// (108 on Linux), and the transport adds a directory and a file name of
/// its own below it. macOS's per-user temporary directory takes about half
/// of that by itself, so they use `/tmp` there.
pub fn socket_base() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

/// Polls `condition` until it holds or `timeout` passes.
pub fn wait_for(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
