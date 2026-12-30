//! A rig for the tests of this crate: a real engine host inside the test
//! process, the thread-free client, a state machine, and a stand-in for the
//! application's document.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use tsubame_core::{DictionarySource, MozcSource, build_to_file, build_to_file_with};
use tsubame_frontend::{
    CandidatePage, Engine, EngineError, HostEngine, Key, KeyEvent, Machine, Outcome, Phase, Policy,
    Preset, Reach, SpanStyle, Surrounding,
};
use tsubame_host::event::Event;
use tsubame_host::late::StubLateSource;
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::inline::{InlineOptions, LinkOptions};
use tsubame_ipc::logon::Logon;
use tsubame_ipc::proto::{
    Candidate, CandidateList, Chosen, Composition, Display, Edit, EngineState, EnterMode,
    FixedPhrase, PhraseList, PieceState, Reconversion, Segment, SettingValue, TextPage, Update,
    UpdateSource, UserDataStatus, UserEntry, Want,
};
use tsubame_ipc::transport::{Endpoint, TransportError};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// How long the tests wait for the host's answers: they check behaviour,
/// not speed, and a busy machine can stall.
const PATIENCE: Duration = Duration::from_secs(20);

fn client_options() -> ClientOptions {
    ClientOptions {
        call_timeout: PATIENCE,
        connect_timeout: PATIENCE,
        ..ClientOptions::default()
    }
}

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
    /// The phrases pinned: their lengths and, where given, their texts.
    Phrases(Vec<Pin>),
    PhraseCandidates(Vec<Pin>),
    /// `PHRASE_PAGE` (protocol 8): the phrases pinned, and where the page
    /// starts.
    PhrasePage(Vec<Pin>, u16),
    UndoCommit,
    SetSecure(bool),
    /// `EDIT` (protocol 7), written out.
    Edit(Change),
    Converting(bool),
    /// The text, and the range in it.
    Reconvert(String, u16, u16),
    ForgetSuggestion(String, String),
}

/// An `EDIT` as the tests write it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Insert(String),
    Backspace,
    Delete,
    Caret(u16),
    SetReading(String, u16),
    Flush,
}

impl From<&Edit> for Change {
    fn from(edit: &Edit) -> Change {
        match edit {
            Edit::Insert(keys) => Change::Insert(keys.clone()),
            Edit::Backspace => Change::Backspace,
            Edit::Delete => Change::Delete,
            Edit::Caret(to) => Change::Caret(*to),
            Edit::SetReading { reading, caret } => Change::SetReading(reading.clone(), *caret),
            Edit::Flush => Change::Flush,
        }
    }
}

/// An `EDIT` inserting `keys`.
pub fn insert(keys: &str) -> Call {
    Call::Edit(Change::Insert(keys.to_string()))
}

/// A pinned phrase as the tests write them.
pub type Pin = (u16, Option<String>);

fn pins(fixed: &[FixedPhrase]) -> Vec<Pin> {
    fixed
        .iter()
        .map(|phrase| (phrase.chars, phrase.text.clone()))
        .collect()
}

/// A pinned phrase with its text.
pub fn pin(chars: u16, text: &str) -> Pin {
    (chars, Some(text.to_string()))
}

/// Wraps the real engine: records what was asked, and can be told to
/// misbehave.
pub struct Spy {
    pub inner: HostEngine,
    pub calls: Vec<Call>,
    /// The commits that said the user chose their text, and how; each is
    /// also a [`Call::Commit`] in `calls`.
    pub chosen: Vec<(String, Chosen)>,
    /// Pretend there is no host at all.
    pub down: bool,
    /// Fail the next request this way, once.
    pub fail_next: Option<EngineError>,
    /// Extra candidates appended to every list of a phrase's candidates,
    /// so that lists longer than the fixture dictionary can produce exist.
    pub padding: usize,
    /// Pretend the host speaks version 1 of the protocol: it refuses what
    /// version 2 added.
    pub version_1: bool,
    /// Pretend the host speaks version 7: it has no pages, and the engine
    /// does not ask it for them.
    pub version_7: bool,
    /// An update to hand out as if the host had pushed it on the current
    /// connection.
    pub pushed: Option<Update>,
    /// How often the machine looked for an update.
    pub polls: usize,
    /// The revision of the composition in the host's last reply.
    pub revision: u32,
    /// Number of questions asked (`connection`, `ready`), for tests that
    /// check that nothing at all reaches the engine.
    pub questions: usize,
    /// How often the live conversion setting (`live`) was asked for. Not a
    /// [`Call`]: the tests of compositions that are not live leave it out.
    pub live_asked: usize,
    /// How often it was asked for while a key press was handled.
    pub live_asked_on_key: usize,
    /// A display to hand out as if the host had pushed it.
    pub pushed_display: Option<Display>,
    /// Converted pieces with this text are marked unsure in every display
    /// the host sends, as a host with a model that was unsure of them
    /// would.
    pub unsure: Option<String>,
    /// Converted pieces with this text are marked as the model's change in
    /// every display the host sends (and as verified), as a host whose
    /// model wrote them otherwise than the dictionary would.
    pub model_changed: Option<String>,
    /// Texts the host says it took nothing off for, as one of an earlier
    /// version does for a dictionary's word.
    pub stays: Vec<String>,
}

impl Spy {
    fn mark(&self, mut display: Display) -> Display {
        if let Some(unsure) = &self.unsure {
            for piece in &mut display.pieces {
                piece.unsure = piece.text == *unsure && piece.state != PieceState::Kana;
            }
        }
        if let Some(changed) = &self.model_changed {
            for piece in &mut display.pieces {
                if piece.text == *changed && piece.state != PieceState::Kana {
                    piece.model_changed = true;
                    piece.state = PieceState::Verified;
                }
            }
        }
        display
    }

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

    /// A request that version 1 does not have.
    fn intercept_2<R>(
        &mut self,
        call: Call,
        run: impl FnOnce(&mut HostEngine) -> Result<R, EngineError>,
    ) -> Result<R, EngineError> {
        let old = self.version_1;
        self.intercept(call, |engine| {
            if old {
                Err(EngineError::Unsupported)
            } else {
                run(engine)
            }
        })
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

    fn coming(&mut self) -> bool {
        !self.down && self.inner.coming()
    }

    fn input(&mut self, keys: &str, want: Want) -> Result<Composition, EngineError> {
        let reply = self.intercept(Call::Input(keys.to_string()), |e| e.input(keys, want))?;
        self.revision = reply.revision;
        Ok(reply)
    }

    fn backspace(&mut self, want: Want) -> Result<Composition, EngineError> {
        let reply = self.intercept(Call::Backspace, |e| e.backspace(want))?;
        self.revision = reply.revision;
        Ok(reply)
    }

    fn set_reading(&mut self, reading: &str, want: Want) -> Result<Composition, EngineError> {
        let reply = self.intercept(Call::SetReading(reading.to_string()), |e| {
            e.set_reading(reading, want)
        })?;
        self.revision = reply.revision;
        Ok(reply)
    }

    fn candidates(&mut self, want: Want, prefix: &str) -> Result<CandidateList, EngineError> {
        self.intercept(Call::Candidates, |e| e.candidates(want, prefix))
    }

    fn commit(&mut self, text: &str) -> Result<(), EngineError> {
        self.intercept(Call::Commit(text.to_string()), |e| e.commit(text))
    }

    fn commit_chosen(&mut self, text: &str, how: Chosen) -> Result<(), EngineError> {
        self.chosen.push((text.to_string(), how));
        self.intercept(Call::Commit(text.to_string()), |e| {
            e.commit_chosen(text, how)
        })
    }

    fn cancel(&mut self) -> Result<(), EngineError> {
        self.intercept(Call::Cancel, |e| e.cancel())
    }

    fn set_left_context(&mut self, text: &str) -> Result<(), EngineError> {
        self.intercept(Call::SetLeftContext(text.to_string()), |e| {
            e.set_left_context(text)
        })
    }

    fn phrases(&mut self, fixed: &[FixedPhrase]) -> Result<PhraseList, EngineError> {
        self.intercept_2(Call::Phrases(pins(fixed)), |e| e.phrases(fixed))
    }

    fn phrase_candidates(
        &mut self,
        fixed: &[FixedPhrase],
        count: u8,
    ) -> Result<Vec<String>, EngineError> {
        let mut texts = self.intercept_2(Call::PhraseCandidates(pins(fixed)), |e| {
            e.phrase_candidates(fixed, count)
        })?;
        for n in 0..self.padding {
            texts.push(format!("候補{n}"));
        }
        Ok(texts)
    }

    fn phrase_page(
        &mut self,
        fixed: &[FixedPhrase],
        start: u16,
        count: u8,
    ) -> Result<TextPage, EngineError> {
        if self.version_1 || self.version_7 {
            // As the real engine: an older host is not asked.
            return Err(EngineError::Unsupported);
        }
        let mut page = self.intercept(Call::PhrasePage(pins(fixed), start), |e| {
            e.phrase_page(fixed, start, count)
        })?;
        if page.start == 0 {
            for n in 0..self.padding {
                page.texts.push(format!("候補{n}"));
            }
        }
        Ok(page)
    }

    fn undo_commit(&mut self) -> Result<(), EngineError> {
        self.intercept_2(Call::UndoCommit, |e| e.undo_commit())
    }

    fn set_secure(&mut self, on: bool) -> Result<(), EngineError> {
        self.intercept_2(Call::SetSecure(on), |e| e.set_secure(on))
    }

    fn reconvert(&mut self, text: &str, start: u16, end: u16) -> Result<Reconversion, EngineError> {
        let old = self.version_1;
        let reply = self.intercept(Call::Reconvert(text.to_string(), start, end), |e| {
            if old {
                Err(EngineError::Unsupported)
            } else {
                e.reconvert(text, start, end)
            }
        })?;
        self.revision = reply.revision;
        Ok(reply)
    }

    fn forget_suggestion(&mut self, reading: &str, text: &str) -> Result<u32, EngineError> {
        let call = Call::ForgetSuggestion(reading.to_string(), text.to_string());
        if self.stays.iter().any(|stays| stays == text) {
            self.calls.push(call);
            return Ok(0);
        }
        self.intercept_2(call, |e| e.forget_suggestion(reading, text))
    }

    fn poll_update(&mut self) -> Option<(u64, Update)> {
        self.polls += 1;
        if self.down {
            return None;
        }
        if let Some(update) = self.pushed.take() {
            return Some((self.inner.link().generation(), update));
        }
        self.inner.poll_update()
    }

    fn sandboxed(&self) -> bool {
        self.inner.sandboxed()
    }

    fn setting(&mut self, name: &str) -> Result<SettingValue, EngineError> {
        if name == tsubame_ipc::settings::LIVE {
            self.live_asked += 1;
        }
        if self.down {
            return Err(EngineError::Unavailable);
        }
        if self.version_1 {
            return Err(EngineError::Unsupported);
        }
        self.inner.setting(name)
    }

    fn edit(&mut self, edit: Edit) -> Result<Display, EngineError> {
        let reply = self.intercept(Call::Edit(Change::from(&edit)), |e| e.edit(edit))?;
        self.revision = reply.revision;
        Ok(self.mark(reply))
    }

    fn converting(&mut self, on: bool) -> Result<Display, EngineError> {
        let reply = self.intercept(Call::Converting(on), |e| e.converting(on))?;
        self.revision = reply.revision;
        Ok(self.mark(reply))
    }

    fn poll_display(&mut self) -> Option<(u64, Display)> {
        self.polls += 1;
        if self.down {
            return None;
        }
        if let Some(display) = self.pushed_display.take() {
            return Some((self.inner.link().generation(), display));
        }
        let (generation, display) = self.inner.poll_display()?;
        Some((generation, self.mark(display)))
    }
}

/// What holds a host in its loading state until a test lets it go.
#[derive(Default)]
pub struct Gate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl Gate {
    fn wait(&self) {
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.changed.wait(open).unwrap();
        }
    }

    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.changed.notify_all();
    }
}

pub struct Rig {
    dir: PathBuf,
    dictionary: PathBuf,
    endpoint: Endpoint,
    host: Option<Host>,
    /// The host is held in its loading state by this.
    gate: Option<Arc<Gate>>,
    /// Requests the link made to start a host, if it may make them (see
    /// [`Rig::restarting`]); the test starts one when it wants.
    pub starts: Arc<AtomicUsize>,
    /// Whether the link asks for a host to be started.
    starter: bool,
    /// Whether it may ask only once a key was typed (see
    /// [`Rig::starting_on_first_key`]).
    first_key: bool,
    /// Set by the first key the machine eats, as the text service marks
    /// that the user typed.
    pub typed: Arc<AtomicBool>,
    /// How long the host's stand-in for the neural lane takes; `None`: the
    /// host pushes nothing.
    late: Option<Duration>,
    /// The sign-in the hosts run in ([`HostOptions::logon`]).
    pub logon: Option<Logon>,
    /// The frontend reaches the host through its endpoint for sandboxed
    /// processes.
    sandboxed: bool,
    pub engine: Spy,
    pub machine: Machine,
    /// What the application's document holds in front of the cursor (or
    /// of the composition): everything committed, and every character
    /// that was not eaten.
    pub document: String,
    /// What it holds behind the cursor (or the composition).
    pub after: String,
    /// What is selected, as characters of `document` followed by `after`;
    /// `None`: nothing, the caret is between the two. Gone with the next
    /// key, as a selection is when the application types.
    pub selection: Option<(usize, usize)>,
    /// What the platform layer could read of the document for a
    /// reconversion: `false` for an application that does not say.
    pub readable: bool,
}

impl Rig {
    /// A running host, a connected machine in Japanese input.
    pub fn new() -> Rig {
        Rig::started(Rig::without_host())
    }

    /// The same with a host that pushes a second answer for every reading,
    /// `delay` after the key that produced it, and a frontend that asked
    /// for them.
    pub fn with_updates(delay: Duration) -> Rig {
        let mut rig = Rig::without_host();
        rig.late = Some(delay);
        let mut options = rig.link_options();
        options.settings = vec![HostEngine::update_setting()];
        rig.engine.inner = HostEngine::new(options);
        Rig::started(rig)
    }

    /// The same with the frontend in a sandbox: it reaches the host through
    /// the endpoint for sandboxed processes, as the text service does in a
    /// Store application.
    pub fn sandboxed() -> Rig {
        Rig::started(Rig::without_host().in_sandbox())
    }

    /// [`Rig::new`] for a user who never chose whether to have live
    /// conversion: they have it, as the default. The other rigs, but for
    /// [`Rig::sandboxed_fresh_user`], are for a user who switched it off
    /// (in the settings written before a host starts): most tests of this
    /// crate check typing without it, and the tests of live conversion
    /// switch it on themselves.
    pub fn fresh_user() -> Rig {
        let rig = Rig::without_host();
        rig.forget_settings();
        Rig::started(rig)
    }

    /// [`Rig::sandboxed`] for a user who never chose.
    pub fn sandboxed_fresh_user() -> Rig {
        let rig = Rig::without_host();
        rig.forget_settings();
        Rig::started(rig.in_sandbox())
    }

    fn in_sandbox(mut self) -> Rig {
        self.sandboxed = true;
        let mut options = self.link_options();
        options.endpoint = self.endpoint.clone().sandboxed();
        self.engine.inner = HostEngine::new(options);
        self
    }

    /// The user's directory, as the host keeps it.
    fn user_dir(dir: &Path) -> tsubame_ipc::store::PrivateDir {
        tsubame_ipc::store::PrivateDir::open(dir.join("user")).expect("the user's directory")
    }

    /// Takes away a file of the user's while no host runs.
    pub fn remove_file(&self, name: &str) {
        assert!(self.host.is_none());
        let there = Rig::user_dir(&self.dir).remove(name);
        assert!(there.expect("the file goes"), "{name} is not there");
    }

    /// Takes away the user's settings: the user never chose anything.
    fn forget_settings(&self) {
        assert!(self.host.is_none());
        Rig::user_dir(&self.dir)
            .remove("settings.tsv")
            .expect("the settings file goes");
    }

    /// [`Rig::new`] with a dictionary that has [`KANJI`] single kanji read
    /// `ねこ` after its words: a list of more pages than one.
    pub fn with_kanji() -> Rig {
        Rig::started(Rig::without_host().with_kanji_table())
    }

    /// [`Rig::new`] with a dictionary that has [`COUNTED`] in it.
    pub fn with_counters() -> Rig {
        let rig = Rig::without_host();
        build_dictionary_with_counters(&rig.dictionary, &rig.dir.join("mozc"));
        Rig::started(rig)
    }

    /// [`Rig::sandboxed`] with that dictionary.
    pub fn sandboxed_with_kanji() -> Rig {
        Rig::started(Rig::without_host().with_kanji_table().in_sandbox())
    }

    fn with_kanji_table(self) -> Rig {
        build_dictionary_with_kanji(&self.dictionary, &self.dir.join("mozc"));
        self
    }

    /// The same with a frontend that asked for suggestions.
    pub fn with_suggestions() -> Rig {
        let mut rig = Rig::without_host();
        let mut options = rig.link_options();
        options.settings = vec![HostEngine::suggestion_setting()];
        rig.engine.inner = HostEngine::new(options);
        Rig::started(rig)
    }

    fn started(mut rig: Rig) -> Rig {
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
        let dir = socket_base().join(format!("tsf{pid}x{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        // The user switched live conversion off ([`Rig::fresh_user`]).
        Rig::user_dir(&dir)
            .write("settings.tsv", b"live\toff\n")
            .expect("the user's settings are written");
        let endpoint = Endpoint::new()
            .with_instance(&format!("f{pid}x{n}"))
            .unwrap()
            .with_base_dir(&dir);
        let dictionary = dir.join("mini.dic");
        build_dictionary(&dictionary);

        let mut rig = Rig {
            dir,
            dictionary,
            endpoint: endpoint.clone(),
            host: None,
            gate: None,
            starts: Arc::new(AtomicUsize::new(0)),
            starter: false,
            first_key: false,
            typed: Arc::new(AtomicBool::new(false)),
            late: None,
            logon: None,
            sandboxed: false,
            engine: Spy {
                inner: HostEngine::new(LinkOptions::new(endpoint)),
                calls: Vec::new(),
                chosen: Vec::new(),
                down: false,
                fail_next: None,
                padding: 0,
                version_1: false,
                version_7: false,
                pushed: None,
                polls: 0,
                revision: 0,
                questions: 0,
                live_asked: 0,
                live_asked_on_key: 0,
                pushed_display: None,
                unsure: None,
                model_changed: None,
                stays: Vec::new(),
            },
            machine: Machine::new(true),
            document: String::new(),
            after: String::new(),
            selection: None,
            readable: true,
        };
        // Microsoft IME's keys, the ones these tests are written for: the
        // default on Windows and Linux, not on macOS (Kotoeri's there).
        // tests/presets.rs tries the others and the default.
        rig.machine.set_keymap(Preset::MsIme.keymap());
        rig.engine.inner = HostEngine::new(rig.link_options());
        rig
    }

    fn link_options(&self) -> LinkOptions {
        let mut options = LinkOptions::new(self.endpoint.clone());
        // Generous deadlines, and short pauses between attempts to connect,
        // so that a restarted host is found without long sleeps.
        options.client = InlineOptions {
            call_timeout: PATIENCE,
            connect_timeout: PATIENCE,
        };
        options.probation_timeout = PATIENCE;
        options.retry_min = Duration::from_millis(1);
        options.retry_max = Duration::from_millis(4);
        if self.starter {
            // As the text service does: the start is asked for and happens
            // elsewhere, later (here: when the test starts the host).
            let starts = Arc::clone(&self.starts);
            let (first_key, typed) = (self.first_key, Arc::clone(&self.typed));
            options.start_host = Some(Box::new(move || {
                if first_key && !typed.load(Ordering::SeqCst) {
                    return false;
                }
                starts.fetch_add(1, Ordering::SeqCst);
                true
            }));
        }
        options
    }

    /// A running host, and a machine whose link asks for a host to be
    /// started when it finds none, as the text service's does. The request
    /// is only counted ([`Rig::starts`]): the test starts the host itself,
    /// when it wants, held or not.
    pub fn restarting() -> Rig {
        let mut rig = Rig::without_host();
        rig.starter = true;
        rig.engine.inner = HostEngine::new(rig.link_options());
        Rig::started(rig)
    }

    /// No host, and a machine in Japanese input whose link may ask for one
    /// only once a key has been typed, as the text service's does in a
    /// process whose job keeps the programs it starts
    /// (`tsubame_ipc::transport::children_stay_in_job`). The request is
    /// only counted, as in [`Rig::restarting`].
    pub fn starting_on_first_key() -> Rig {
        let mut rig = Rig::without_host();
        rig.starter = true;
        rig.first_key = true;
        rig.engine.inner = HostEngine::new(rig.link_options());
        rig.machine.enter(Policy::Normal, &mut rig.engine);
        rig.engine.calls.clear();
        rig
    }

    /// [`Rig::restarting`] with a frontend that asked for suggestions.
    pub fn restarting_with_suggestions() -> Rig {
        let mut rig = Rig::without_host();
        rig.starter = true;
        let mut options = rig.link_options();
        options.settings = vec![HostEngine::suggestion_setting()];
        rig.engine.inner = HostEngine::new(options);
        Rig::started(rig)
    }

    /// Starts a host that listens and answers at once but stays loading
    /// its dictionary until [`Rig::release_host`].
    pub fn start_host_held(&mut self) {
        assert!(self.host.is_none());
        let gate = Arc::new(Gate::default());
        let mut options = HostOptions::new(self.endpoint.clone(), &self.dictionary);
        options.user_data.dir = Some(self.dir.join("user"));
        options.logon = self.logon;
        let held = Arc::clone(&gate);
        options.warm_up_gate = Some(Arc::new(move || held.wait()));
        let host = Host::start(options).expect("the host starts");
        assert_eq!(host.state(), EngineState::Warming);
        self.gate = Some(gate);
        self.host = Some(host);
    }

    /// Lets a held host load, and waits until it has.
    pub fn release_host(&mut self) {
        self.gate.take().expect("the host is held").open();
        let host = self.host.as_ref().expect("a host is running");
        assert_eq!(
            host.wait_until_warm(Duration::from_secs(30)),
            EngineState::Ready
        );
    }

    /// Calls [`Machine::poll`] once, as the text service's timer does, and
    /// applies what it did to the document.
    pub fn tick(&mut self) -> Outcome {
        let before = (self.machine.preedit(), self.machine.candidates());
        let out = self.machine.poll(&mut self.engine);
        assert!(!out.eaten && !out.mode_changed && out.retract.is_none());
        if !out.changed {
            assert_eq!(before, (self.machine.preedit(), self.machine.candidates()));
        }
        self.apply(&out);
        self.check_display();
        out
    }

    /// Ticks while the machine wants it, or until `patience` is over.
    /// Returns whether it stopped wanting to.
    pub fn tick_until_done(&mut self, patience: Duration) -> bool {
        let deadline = Instant::now() + patience;
        while self.machine.wants_poll() {
            if Instant::now() > deadline {
                return false;
            }
            self.tick();
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }

    pub fn start_host(&mut self) {
        assert!(self.host.is_none());
        let mut options = HostOptions::new(self.endpoint.clone(), &self.dictionary);
        // Why the sandboxed endpoint could not be opened, if it could not.
        let unavailable = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&unavailable);
        options.events = Some(Arc::new(move |event: &Event| {
            if let Event::SandboxedUnavailable { reason } = event {
                heard.lock().unwrap().push(*reason);
            }
        }));
        // A user dictionary and learning of its own, so that the tests can
        // see what a commit teaches.
        options.user_data.dir = Some(self.dir.join("user"));
        options.logon = self.logon;
        if let Some(delay) = self.late {
            options.late_source = Some(Arc::new(StubLateSource::new(delay)));
        }
        options.sandboxed_endpoint = self.sandboxed;
        let host = Host::start(options).expect("the host starts");
        assert_eq!(
            host.wait_until_warm(Duration::from_secs(30)),
            EngineState::Ready
        );
        if self.sandboxed {
            // That endpoint opens after the ordinary one.
            let sandboxed = self.endpoint.clone().sandboxed();
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let error = match Client::connect(&sandboxed, client_options()) {
                    Ok(_) => break,
                    Err(error) => error,
                };
                // A path the system cannot take will not become one.
                let lasting = matches!(
                    error,
                    ClientError::Connect(TransportError::InvalidEndpoint(_))
                );
                assert!(
                    !lasting && Instant::now() < deadline,
                    "the sandboxed endpoint opens ({error}; the host said {:?}; it is {})",
                    unavailable.lock().unwrap(),
                    describe(&sandboxed),
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        self.host = Some(host);
    }

    /// Starts a host that keeps no user data.
    pub fn start_host_without_data(&mut self) {
        assert!(self.host.is_none());
        let options = HostOptions::new(self.endpoint.clone(), &self.dictionary);
        let host = Host::start(options).expect("the host starts");
        assert_eq!(
            host.wait_until_warm(Duration::from_secs(30)),
            EngineState::Ready
        );
        self.host = Some(host);
    }

    /// Stops the host; its connections end, and what it knew is gone.
    pub fn kill_host(&mut self) {
        if let Some(gate) = self.gate.take() {
            // Its loading thread must be able to end.
            gate.open();
        }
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

    /// What the host says about its user data (through the machine's own
    /// connection; the composition is not touched).
    pub fn user_data(&mut self) -> UserDataStatus {
        self.engine
            .inner
            .link_mut()
            .with(Instant::now(), |client| client.user_data())
            .expect("the host answers")
    }

    /// Switches live conversion on, as `tsubame live` does: for every
    /// connection of the host. The machine learns of it as when the user
    /// comes back from the terminal they typed the command in: the focus
    /// comes back.
    pub fn live_on(&mut self, policy: &str, enter: EnterMode) {
        self.set_live(policy, enter);
        let out = self.machine.enter(Policy::Normal, &mut self.engine);
        assert!(!out.changed, "switched with a composition on screen");
    }

    /// Switches live conversion on without telling the machine.
    pub fn set_live(&mut self, policy: &str, enter: EnterMode) {
        use tsubame_ipc::settings::{LIVE, LIVE_ENTER, LIVE_POLICY};
        self.set_setting(LIVE, "on");
        self.set_setting(LIVE_POLICY, policy);
        self.set_setting(LIVE_ENTER, enter.name());
    }

    /// Calls `Machine::poll` while it wants to, until the composition
    /// shows `text` or `patience` is over. Returns whether it did.
    pub fn poll_until_shown(&mut self, text: &str, patience: Duration) -> bool {
        let deadline = Instant::now() + patience;
        loop {
            if self
                .machine
                .preedit()
                .is_some_and(|preedit| preedit.text() == text)
            {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            let before = (self.machine.preedit(), self.machine.candidates());
            let out = self.machine.poll(&mut self.engine);
            assert!(!out.eaten && out.commit.is_none() && !out.mode_changed);
            if !out.changed {
                assert_eq!(before, (self.machine.preedit(), self.machine.candidates()));
            }
            self.check_display();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Changes a setting of the user's in the host, as `tsubame settings
    /// set` does: over a connection of its own.
    #[allow(dead_code)]
    pub fn set_setting(&self, name: &str, value: &str) {
        let client = Client::connect(&self.endpoint, client_options()).expect("the host is there");
        client.set_setting(name, value).expect("the host takes it");
    }

    /// Adds a noun to the user dictionary in the host, as the settings do:
    /// over a connection of its own.
    #[allow(dead_code)]
    pub fn add_word(&self, reading: &str, word: &str) {
        let client = Client::connect(&self.endpoint, client_options()).expect("the host is there");
        let entry = UserEntry {
            reading: reading.to_string(),
            word: word.to_string(),
            pos: "名詞".to_string(),
            comment: String::new(),
        };
        assert!(client.add_entry(&entry).expect("the host takes it"));
    }

    /// Number of (reading, spelling) pairs the host has learned.
    pub fn lessons(&mut self) -> u32 {
        let status = self.user_data();
        assert!(status.available && status.learning);
        status.lessons
    }

    /// Makes the engine hand out an update for the composition as it is,
    /// as if the host had pushed it: one candidate, made of `words`
    /// (reading, spelling).
    pub fn push_update(&mut self, words: &[(&str, &str)]) {
        self.engine.pushed = Some(Update {
            revision: self.engine.revision,
            source: UpdateSource::Stub,
            candidates: vec![Candidate {
                text: words.iter().map(|(_, surface)| *surface).collect(),
                cost: 0,
                segments: words
                    .iter()
                    .map(|(reading, surface)| Segment {
                        reading: reading.to_string(),
                        surface: surface.to_string(),
                        known: true,
                    })
                    .collect(),
            }],
            truncated: false,
            last: true,
        });
    }

    /// Calls `Machine::poll` until it changes something or `patience` is
    /// over. Returns whether it changed something.
    pub fn poll_until_changed(&mut self, patience: Duration) -> bool {
        let deadline = Instant::now() + patience;
        loop {
            let before = (self.machine.preedit(), self.machine.candidates());
            let out = self.machine.poll(&mut self.engine);
            assert!(!out.eaten && out.commit.is_none() && !out.mode_changed);
            self.check_display();
            if out.changed {
                return true;
            }
            assert_eq!(before, (self.machine.preedit(), self.machine.candidates()));
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Presses a key the way Windows does: asks first, then delivers, and
    /// checks that the two answers agree. A character that is not eaten
    /// lands in the document, as it would in an application, and the
    /// machine hears that the key went there.
    pub fn press(&mut self, event: KeyEvent) -> Outcome {
        let asked = self.machine.would_eat(&event);
        let again = self.machine.would_eat(&event);
        assert_eq!(asked, again, "asking twice gave two answers");
        if asked {
            self.typed.store(true, Ordering::SeqCst);
        }
        let before = (
            self.machine.preedit(),
            self.machine.candidates(),
            self.machine.suggestions(),
        );
        let live_asked = self.engine.live_asked;
        let out = self.machine.key_down(&event, &mut self.engine);
        self.engine.live_asked_on_key += self.engine.live_asked - live_asked;
        assert_eq!(out.eaten, asked, "{event:?}: the test and the key disagree");
        if !out.eaten {
            assert_eq!(out.commit, None, "a key that was not eaten committed text");
            assert!(!out.changed && !out.mode_changed);
            assert_eq!(
                before,
                (
                    self.machine.preedit(),
                    self.machine.candidates(),
                    self.machine.suggestions()
                )
            );
            // What an application does with the keys the tests use.
            match event.key {
                Key::Char(c) if !event.ctrl && !event.alt => self.document.push(c),
                Key::Space if !event.ctrl && !event.alt => self.document.push(' '),
                Key::Backspace => {
                    self.document.pop();
                }
                _ => {}
            }
            self.machine.key_passed(&event, &mut self.engine);
        }
        if !out.changed {
            assert_eq!(
                before,
                (
                    self.machine.preedit(),
                    self.machine.candidates(),
                    self.machine.suggestions()
                ),
                "{event:?}: the display changed without saying so"
            );
        }
        self.apply(&out);
        self.check_display();
        self.machine.key_up(&mut self.engine);
        out
    }

    pub fn apply(&mut self, out: &Outcome) {
        assert!(
            out.reconverted.is_none(),
            "only Machine::reconvert takes text"
        );
        if let Some(reach) = out.reconvert {
            assert!(out.commit.is_none() && out.retract.is_none());
            let selection = self.selection.take();
            let caret = self.document.chars().count();
            let (start, end) = selection.unwrap_or((caret, caret));
            if self.readable && (reach == Reach::SelectionOrCaret || start < end) {
                let surrounding = Surrounding {
                    text: format!("{}{}", self.document, self.after),
                    start,
                    end,
                };
                let done = self.reconvert(&surrounding);
                assert!(done.commit.is_none() && done.reconvert.is_none());
            }
        }
        if let Some(text) = &out.retract {
            assert!(out.changed && out.commit.is_none());
            if self.document.ends_with(text.as_str()) {
                // The text becomes the composition again.
                let kept = self.document.len() - text.len();
                self.document.truncate(kept);
            } else {
                // What an application does that has changed since: the
                // text stays, and the machine is told so.
                let _ = self.machine.composition_terminated(&mut self.engine);
            }
        }
        if let Some(text) = &out.commit {
            assert!(!text.is_empty());
            assert!(out.changed, "a commit always changes the display");
            self.document.push_str(text);
        }
    }

    /// What the platform layer does with text it read for a reconversion:
    /// passes it to the machine, and makes the part the machine says the
    /// composition.
    pub fn reconvert(&mut self, surrounding: &Surrounding) -> Outcome {
        let out = self.machine.reconvert(surrounding, &mut self.engine);
        assert!(!out.eaten && out.commit.is_none() && out.retract.is_none());
        // Taken, or why not: one of the two.
        assert_ne!(out.reconverted.is_some(), out.missed.is_some(), "{out:?}");
        if let Some(range) = &out.reconverted {
            assert!(out.changed);
            let chars: Vec<char> = surrounding.text.chars().collect();
            let taken: String = chars[range.clone()].iter().collect();
            // The composition shows the text as it was.
            assert_eq!(self.machine.preedit().unwrap().text(), taken);
            self.document = chars[..range.start].iter().collect();
            self.after = chars[range.end..].iter().collect();
        } else {
            assert!(self.machine.preedit().is_none());
        }
        self.check_display();
        out
    }

    /// The whole document, with `^` where the composition or the cursor
    /// is.
    pub fn whole(&self) -> String {
        format!("{}^{}", self.document, self.after)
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
            let chars = preedit.text().chars().count();
            assert!(preedit.caret.is_none_or(|caret| caret <= chars));
            assert!(preedit.caret_utf16() <= preedit.text().encode_utf16().count());
        } else {
            assert_eq!(self.machine.phase(), Phase::Idle);
        }
        if let Some(list) = self.machine.suggestions() {
            // Under a composition being typed, never with candidates.
            assert_eq!(self.machine.phase(), Phase::Composing);
            assert!(self.machine.candidates().is_none());
            assert!(!list.items.is_empty() && list.items.len() <= 9);
            assert_eq!(list.items.len(), list.removable.len());
            let preedit = self.machine.preedit().unwrap();
            match list.selected {
                // The selected suggestion is what the composition shows.
                Some(selected) => {
                    assert!(selected < list.items.len());
                    assert_eq!(preedit.text(), list.items[selected]);
                    assert_eq!(preedit.caret, None);
                }
                // What was typed; a live composition shows it converted
                // as the host says.
                None => assert!(
                    self.machine.is_live()
                        || preedit
                            .spans
                            .iter()
                            .all(|span| span.style == SpanStyle::Input)
                ),
            }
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

    /// The text being typed with `^` where the cursor is.
    pub fn typing(&self) -> String {
        let Some(preedit) = self.machine.preedit() else {
            return String::new();
        };
        let text = preedit.text();
        let caret = preedit.caret.unwrap_or(text.chars().count());
        let mut out: String = text.chars().take(caret).collect();
        out.push('^');
        out.extend(text.chars().skip(caret));
        out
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

    /// Points at entry `index` of the list on screen, as a click on it
    /// does, and lets the document take what that commits.
    pub fn choose(&mut self, index: usize) -> Outcome {
        let out = self.machine.choose(index, &mut self.engine);
        assert!(!out.eaten && out.reconvert.is_none() && out.retract.is_none());
        self.apply(&out);
        self.check_display();
        out
    }

    /// Turns the candidate window's page, as its page controls and the
    /// mouse wheel do.
    pub fn turn(&mut self, by: isize) -> Outcome {
        let out = self.machine.turn_candidate_page(by, &mut self.engine);
        assert!(!out.eaten && out.commit.is_none());
        self.apply(&out);
        self.check_display();
        out
    }

    /// Selects entry `index` of the list on screen without choosing it,
    /// as an application that draws the list itself may.
    pub fn select(&mut self, index: usize) -> Outcome {
        let out = self.machine.select_listed(index);
        assert!(!out.eaten && out.commit.is_none());
        self.apply(&out);
        self.check_display();
        out
    }

    /// Leaves the list on screen as such an application may.
    pub fn close_list(&mut self) -> Outcome {
        let out = self.machine.leave_list();
        assert!(!out.eaten && out.commit.is_none());
        self.apply(&out);
        self.check_display();
        out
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

    /// The whole list of the whole of `reading` as the host gives it, page
    /// by page, to a client of its own (not the machine's connection).
    pub fn host_list(&self, reading: &str) -> Vec<String> {
        let client = Client::connect(&self.endpoint, client_options()).expect("the host answers");
        client
            .set_reading(reading, Want::NONE)
            .expect("the host answers");
        let fixed = [FixedPhrase {
            chars: reading.chars().count() as u16,
            text: None,
        }];
        let mut texts = Vec::new();
        loop {
            let page = client
                .phrase_page(&fixed, texts.len() as u16, 64)
                .expect("the host answers");
            assert_eq!(usize::from(page.start), texts.len());
            texts.extend(page.texts);
            if !page.more {
                return texts;
            }
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(gate) = self.gate.take() {
            gate.open();
        }
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Where the rigs put their directories, which hold the host's sockets. A
/// Unix socket's path must be shorter than 104 bytes on macOS (108 on
/// Linux), and the transport adds a directory and a file name of its own
/// below it. macOS's per-user temporary directory takes about half of that
/// by itself, so the rigs use `/tmp` there.
fn socket_base() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

/// Where `endpoint` is, for a failure message: on Unix the socket's path
/// and its length.
fn describe(endpoint: &Endpoint) -> String {
    #[cfg(unix)]
    {
        match tsubame_ipc::transport::socket_path(endpoint) {
            Ok(path) => format!("{} ({} bytes)", path.display(), path.as_os_str().len()),
            Err(error) => error.to_string(),
        }
    }
    #[cfg(not(unix))]
    {
        format!("{endpoint:?}")
    }
}

pub fn build_dictionary(path: &Path) {
    let data = MozcSource::new(mini()).load().expect("the fixture loads");
    build_to_file(data, path).expect("the fixture compiles");
}

fn mini() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini")
}

/// Counters and what they count, in the dictionary of
/// [`Rig::with_counters`]. The counters have the class of a particle, which
/// is what makes one phrase of a number and its counter here. `12がつ` is a
/// word, as the months are in Mozc's dictionary.
const COUNTED: &str = "きん\t2\t1\t2000\t斤
きん\t2\t1\t2500\t金
えん\t2\t1\t2000\t円
にち\t2\t1\t2000\t日
かい\t2\t1\t2000\t回
かい\t2\t1\t2500\t階
12がつ\t1\t1\t2000\t12月
ひゃくえん\t1\t1\t3000\t百円
";

/// The fixture's source with [`COUNTED`] added, in `source`, built to `path`.
fn build_dictionary_with_counters(path: &Path, source: &Path) {
    copy_mini(source);
    let words = source.join("dictionary01.txt");
    let mut text = std::fs::read_to_string(&words).unwrap();
    text.push_str(COUNTED);
    std::fs::write(&words, text).unwrap();
    let data = MozcSource::new(source).load().expect("the fixture loads");
    build_to_file(data, path).expect("the fixture compiles");
}

fn copy_mini(source: &Path) {
    std::fs::create_dir_all(source).unwrap();
    for entry in std::fs::read_dir(mini()).unwrap() {
        let file = entry.unwrap().path();
        std::fs::copy(&file, source.join(file.file_name().unwrap())).unwrap();
    }
}

/// Single kanji read `ねこ` in the dictionary of [`Rig::with_kanji`]: more
/// than two pages of 64.
pub const KANJI: usize = 150;

/// The block of character forms at the bottom of the list of a phrase
/// typed `neko` in romaji, each with its label, in order.
pub const NEKO_FORMS: [(&str, &str); 6] = [
    ("ねこ", "すべてひらがな"),
    ("ネコ", "すべてカタカナ"),
    ("ｎｅｋｏ", "全角英字"),
    ("neko", "半角英字"),
    ("Neko", "先頭だけ大文字"),
    ("neko", "すべて小文字"),
];

/// How many entries that block has: every list typed in romaji has them
/// all at its bottom.
pub const BLOCK: usize = NEKO_FORMS.len();

/// The texts of [`NEKO_FORMS`].
pub fn neko_forms() -> Vec<String> {
    NEKO_FORMS
        .iter()
        .map(|(text, _)| text.to_string())
        .collect()
}

/// Those kanji, in the order of their table.
pub fn kanji() -> Vec<String> {
    (0..KANJI as u32)
        .map(|n| char::from_u32(0x4e00 + n).expect("a kanji").to_string())
        .collect()
}

/// The mini dictionary with a table of single kanji, built from a copy of
/// its sources in `source`.
fn build_dictionary_with_kanji(path: &Path, source: &Path) {
    copy_mini(source);
    std::fs::write(
        source.join("single_kanji.tsv"),
        format!("ねこ\t{}\n", kanji().concat()),
    )
    .unwrap();
    let mozc = MozcSource::new(source);
    let data = mozc.load().expect("the fixture loads");
    let extras = mozc.extras().expect("the kanji load");
    build_to_file_with(data, &extras, path).expect("the fixture compiles");
}
