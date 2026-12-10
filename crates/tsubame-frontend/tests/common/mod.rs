//! A rig for the tests of this crate: a real engine host inside the test
//! process, the thread-free client, a state machine, and a stand-in for the
//! application's document.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use tsubame_core::{DictionarySource, MozcSource, build_to_file};
use tsubame_frontend::{
    CandidatePage, Engine, EngineError, HostEngine, Key, KeyEvent, Machine, Outcome, Phase, Policy,
    SpanStyle,
};
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::inline::{InlineOptions, LinkOptions};
use tsubame_ipc::proto::{Candidate, CandidateList, Composition, EngineState, Want};
use tsubame_ipc::transport::Endpoint;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A request the machine made, as the tests compare them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Input(String),
    Backspace,
    SetReading(String),
    Candidates,
    Commit(String),
    Cancel,
    SetLeftContext(String),
}

/// Wraps the real engine: records what was asked, and can be told to
/// misbehave.
pub struct Spy {
    pub inner: HostEngine,
    pub calls: Vec<Call>,
    /// Pretend there is no host at all.
    pub down: bool,
    /// Fail the next request this way, once.
    pub fail_next: Option<EngineError>,
    /// Extra candidates appended to every `SET_READING` reply, so that
    /// lists longer than the fixture dictionary can produce exist.
    pub padding: usize,
    /// Number of questions asked (`connection`, `ready`), for tests that
    /// check that nothing at all reaches the engine.
    pub questions: usize,
}

impl Spy {
    fn intercept<R>(
        &mut self,
        call: Call,
        run: impl FnOnce(&mut HostEngine) -> Result<R, EngineError>,
    ) -> Result<R, EngineError> {
        self.calls.push(call);
        if self.down {
            return Err(EngineError::Unavailable);
        }
        if let Some(error) = self.fail_next.take() {
            return Err(error);
        }
        run(&mut self.inner)
    }
}

impl Engine for Spy {
    fn connection(&mut self) -> Option<u64> {
        self.questions += 1;
        if self.down {
            return None;
        }
        self.inner.connection()
    }

    fn ready(&mut self) -> bool {
        self.questions += 1;
        !self.down && self.inner.ready()
    }

    fn input(&mut self, keys: &str, want: Want) -> Result<Composition, EngineError> {
        self.intercept(Call::Input(keys.to_string()), |e| e.input(keys, want))
    }

    fn backspace(&mut self, want: Want) -> Result<Composition, EngineError> {
        self.intercept(Call::Backspace, |e| e.backspace(want))
    }

    fn set_reading(&mut self, reading: &str, want: Want) -> Result<Composition, EngineError> {
        let padding = if want.candidates > 0 { self.padding } else { 0 };
        let mut reply = self.intercept(Call::SetReading(reading.to_string()), |e| {
            e.set_reading(reading, want)
        })?;
        for n in 0..padding {
            reply.candidates.push(Candidate {
                text: format!("候補{n}"),
                cost: 0,
                segments: Vec::new(),
            });
        }
        Ok(reply)
    }

    fn candidates(&mut self, want: Want, prefix: &str) -> Result<CandidateList, EngineError> {
        self.intercept(Call::Candidates, |e| e.candidates(want, prefix))
    }

    fn commit(&mut self, text: &str) -> Result<(), EngineError> {
        self.intercept(Call::Commit(text.to_string()), |e| e.commit(text))
    }

    fn cancel(&mut self) -> Result<(), EngineError> {
        self.intercept(Call::Cancel, |e| e.cancel())
    }

    fn set_left_context(&mut self, text: &str) -> Result<(), EngineError> {
        self.intercept(Call::SetLeftContext(text.to_string()), |e| {
            e.set_left_context(text)
        })
    }
}

pub struct Rig {
    dir: PathBuf,
    dictionary: PathBuf,
    endpoint: Endpoint,
    host: Option<Host>,
    pub engine: Spy,
    pub machine: Machine,
    /// What the application's document holds: everything committed, and
    /// every character that was not eaten.
    pub document: String,
}

impl Rig {
    /// A running host, a connected machine in Japanese input.
    pub fn new() -> Rig {
        let mut rig = Rig::without_host();
        rig.start_host();
        let out = rig.machine.enter(Policy::Normal, &mut rig.engine);
        assert_eq!(out, Outcome::default());
        assert!(rig.machine.engine_available());
        rig.engine.calls.clear();
        rig
    }

    pub fn without_host() -> Rig {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        // Short, because Unix socket paths are limited to about 100 bytes.
        let dir = std::env::temp_dir().join(format!("tsf{pid}x{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        let endpoint = Endpoint::new()
            .with_instance(&format!("f{pid}x{n}"))
            .unwrap()
            .with_base_dir(&dir);
        let dictionary = dir.join("mini.dic");
        build_dictionary(&dictionary);

        let mut options = LinkOptions::new(endpoint.clone());
        // Generous deadlines (these tests check behaviour, not speed, and
        // CI machines stall) and short pauses between attempts to connect,
        // so that a restarted host is found without long sleeps.
        options.client = InlineOptions {
            call_timeout: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(20),
        };
        options.retry_min = Duration::from_millis(1);
        options.retry_max = Duration::from_millis(4);
        Rig {
            dir,
            dictionary,
            endpoint,
            host: None,
            engine: Spy {
                inner: HostEngine::new(options),
                calls: Vec::new(),
                down: false,
                fail_next: None,
                padding: 0,
                questions: 0,
            },
            machine: Machine::new(true),
            document: String::new(),
        }
    }

    pub fn start_host(&mut self) {
        assert!(self.host.is_none());
        let mut options = HostOptions::new(self.endpoint.clone(), &self.dictionary);
        options.events = None;
        let host = Host::start(options).expect("the host starts");
        assert_eq!(
            host.wait_until_warm(Duration::from_secs(30)),
            EngineState::Ready
        );
        self.host = Some(host);
    }

    /// Stops the host; its connections end, and what it knew is gone.
    pub fn kill_host(&mut self) {
        self.host.take().expect("a host is running").shutdown();
    }

    /// Waits until the link's pause between attempts is over, so that the
    /// next question to the engine tries to connect.
    pub fn wait_for_retry(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Some(at) = self.engine.inner.link().next_attempt() {
            if Instant::now() > at || Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    /// Presses a key the way Windows does: asks first, then delivers, and
    /// checks that the two answers agree. A character that is not eaten
    /// lands in the document, as it would in an application.
    pub fn press(&mut self, event: KeyEvent) -> Outcome {
        let asked = self.machine.would_eat(&event);
        let again = self.machine.would_eat(&event);
        assert_eq!(asked, again, "asking twice gave two answers");
        let before = (self.machine.preedit(), self.machine.candidates());
        let out = self.machine.key_down(&event, &mut self.engine);
        assert_eq!(out.eaten, asked, "{event:?}: the test and the key disagree");
        if !out.eaten {
            assert_eq!(out.commit, None, "a key that was not eaten committed text");
            assert!(!out.changed && !out.mode_changed);
            assert_eq!(before, (self.machine.preedit(), self.machine.candidates()));
            if let Key::Char(c) = event.key {
                self.document.push(c);
            } else if event.key == Key::Space {
                self.document.push(' ');
            }
        }
        if !out.changed {
            assert_eq!(
                before,
                (self.machine.preedit(), self.machine.candidates()),
                "{event:?}: the display changed without saying so"
            );
        }
        self.apply(&out);
        self.check_display();
        self.machine.key_up(&mut self.engine);
        out
    }

    pub fn apply(&mut self, out: &Outcome) {
        if let Some(text) = &out.commit {
            assert!(!text.is_empty());
            assert!(out.changed, "a commit always changes the display");
            self.document.push_str(text);
        }
    }

    /// What every display must satisfy.
    pub fn check_display(&self) {
        if let Some(preedit) = self.machine.preedit() {
            assert!(!preedit.spans.is_empty());
            assert!(preedit.spans.iter().all(|span| !span.text.is_empty()));
            let focused = preedit
                .spans
                .iter()
                .filter(|span| span.style == SpanStyle::Focused)
                .count();
            match self.machine.phase() {
                Phase::Converting => assert_eq!(focused, 1),
                _ => assert_eq!(focused, 0),
            }
        } else {
            assert_eq!(self.machine.phase(), Phase::Idle);
        }
        if let Some(page) = self.machine.candidates() {
            assert_eq!(self.machine.phase(), Phase::Converting);
            assert!(!page.items.is_empty() && page.items.len() <= 9);
            assert!(page.selected < page.items.len());
            assert!(page.position >= 1 && page.position <= page.total);
            // The selected candidate is what the focused segment shows.
            let preedit = self.machine.preedit().unwrap();
            let focused = preedit
                .spans
                .iter()
                .find(|span| span.style == SpanStyle::Focused)
                .unwrap();
            assert_eq!(focused.text, page.items[page.selected]);
        }
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        self.press(KeyEvent::plain(key))
    }

    /// Types characters one key at a time.
    pub fn type_keys(&mut self, keys: &str) {
        for c in keys.chars() {
            self.key(Key::Char(c));
        }
    }

    /// The composition as text, with `|` between spans and the focused span
    /// in brackets; empty if there is none.
    pub fn preedit(&self) -> String {
        let Some(preedit) = self.machine.preedit() else {
            return String::new();
        };
        preedit
            .spans
            .iter()
            .map(|span| match span.style {
                SpanStyle::Focused => format!("[{}]", span.text),
                _ => span.text.clone(),
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    pub fn page(&self) -> CandidatePage {
        self.machine
            .candidates()
            .expect("the candidate window is open")
    }

    /// Every candidate of the focused segment, in order, found by walking
    /// the list once around. The window must be open; the selection ends
    /// where it started.
    pub fn all_candidates(&mut self) -> Vec<String> {
        let start = self.page();
        let mut all = vec![String::new(); start.total];
        for _ in 0..start.total {
            let page = self.page();
            all[page.position - 1] = page.items[page.selected].clone();
            self.key(Key::Down);
        }
        assert_eq!(self.page(), start);
        all
    }

    pub fn take_calls(&mut self) -> Vec<Call> {
        std::mem::take(&mut self.engine.calls)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn build_dictionary(path: &Path) {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini");
    let data = MozcSource::new(fixture).load().expect("the fixture loads");
    build_to_file(data, path).expect("the fixture compiles");
}
