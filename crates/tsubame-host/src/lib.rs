//! The tsubame engine host.
//!
//! A per-user process that owns the dictionary and converts for every
//! frontend of that user: on Windows, the text-service DLL loaded into each
//! application; on macOS, the input method application. Frontends reach it
//! through `tsubame-ipc`; see that crate for the protocol and the rules about
//! who may connect.
//!
//! What the host guarantees:
//!
//! * **Warm before the first keystroke.** [`Host::start`] opens the endpoint
//!   at once and then, on a background thread, maps the dictionary and runs
//!   the core's full `verify` pass over it. Until that has passed, conversion
//!   requests are refused with `NotReady`; if it fails they are refused with
//!   `EngineUnavailable` for as long as the host runs. The host therefore
//!   never converts with a dictionary that has not been verified, which is
//!   the condition under which the core promises that lookups cannot panic.
//!   Verifying reads the whole file, so it doubles as the warm-up.
//! * **Contained failures.** A request that panics anyway ends its own
//!   connection and nothing else.
//! * **Isolation.** Connections share the read-only dictionary and the
//!   user's own data (their dictionary, and what was learned from their
//!   commits), nothing else. A connection in secure input teaches nothing.
//! * **Silence.** The host logs [`event::Event`]s, which cannot hold typed or
//!   converted text.
//! * **Privacy of what is kept.** User data lives in a directory that only
//!   the user can read ([`userdata`]), is written by a thread of its own,
//!   and is never sent anywhere: the host has no network code.
//!
//! * **A model that cannot take the host down.** The neural lane
//!   ([`neural`]) runs its model in another process with reduced rights.
//!   Whatever happens to that process, the dictionary lane goes on.
//! * **Sandboxed applications type, and only type.** On Windows the
//!   ordinary host also serves sandboxed processes (Store apps, the Start
//!   menu's search, Settings, browser sandboxes) through a second endpoint.
//!   Those connections are untrusted: an allow-list of requests, no
//!   teaching, nothing passed to another process, replies that tell texts
//!   and their order and not where they come from, and limits of their
//!   own, among them one share of the host for all of them together
//!   (`src/sandbox.rs`; the reasons are in `docs/ipc-security.md`).
//!
//! Other asynchronous sources plug in through [`late::LateSource`].

#![forbid(unsafe_code)]

pub mod clock;
mod conn;
pub mod event;
pub mod late;
pub mod live;
pub mod neural;
mod romaji;
mod sandbox;
pub mod settings;
pub mod userdata;

use std::collections::HashMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tsubame_core::{Dictionary, Request, Session, VerifyPart};
use tsubame_ipc::proto::{EngineState, Protections};
use tsubame_ipc::transport::{Endpoint, Listener, ListenerCloser, TransportError};

use conn::Conn;
use event::{Event, EventSink};
use late::{LateLane, LateSource};
use live::LiveHub;
use neural::{NeuralLane, NeuralOptions};
use userdata::{Store, UserDataOptions};

/// Locks a mutex whose data stays consistent even if a holder panicked.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How long the host waits for a peer before giving up on it.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// For a new connection to complete its handshake.
    pub handshake: Duration,
    /// For a frame, once its first byte has arrived, to arrive completely.
    pub frame: Duration,
    /// For the frontend to take a reply.
    pub reply: Duration,
    /// For the frontend to take a pushed update. Short, because updates are
    /// written by a thread that all connections share.
    pub push: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            handshake: Duration::from_secs(2),
            frame: Duration::from_secs(2),
            reply: Duration::from_secs(2),
            push: Duration::from_millis(250),
        }
    }
}

/// Settings of a [`Host`].
#[derive(Clone)]
pub struct HostOptions {
    /// Where to listen.
    pub endpoint: Endpoint,
    /// The compiled dictionary to serve.
    pub dictionary: PathBuf,
    /// Most connections served at once; further clients are disconnected.
    pub max_connections: usize,
    /// The source of late updates, if any.
    pub late_source: Option<Arc<dyn LateSource>>,
    /// The neural lane, if the host is to have one. Without a model file
    /// or an inference program the lane is off, and says so in its status;
    /// that is not an error.
    pub neural: Option<NeuralOptions>,
    /// Limits on slow peers.
    pub timeouts: Timeouts,
    /// How often the host looks after its endpoint: keeps its files from
    /// being cleaned away and checks that they still lead to it.
    pub upkeep: Duration,
    /// Where events go. `None` discards them.
    pub events: Option<EventSink>,
    /// Whether and where the user dictionary and learning data are kept.
    /// Not at all by default.
    pub user_data: UserDataOptions,
    /// Whether to serve sandboxed processes too, through the sandboxed
    /// endpoint that belongs to `endpoint`, with the rules for untrusted
    /// clients (see `docs/ipc-security.md`). Off by default; `tsubame-host`
    /// switches it on on Windows. If that endpoint cannot be opened the host
    /// runs without it, says so in an event, and tries again from time to
    /// time.
    pub sandboxed_endpoint: bool,
    /// Tests: called on the warm-up thread before the dictionary is
    /// opened, which waits until it returns. The host listens and answers
    /// meanwhile, as a host that is still loading does; a test decides
    /// when it becomes ready. `None` (the default): no wait.
    pub warm_up_gate: Option<Arc<dyn Fn() + Send + Sync>>,
    /// What the host's process took away from itself before starting the
    /// host ([`tsubame_ipc::confine::confine`], which `tsubame-host` calls
    /// as it starts), told in `STATUS` (protocol 13) and in an event.
    /// Nothing by default: a host inside another program, such as a test,
    /// takes nothing away from that program.
    pub protections: Protections,
}

impl HostOptions {
    /// Options with the defaults: up to 256 connections, no late updates,
    /// no neural lane, no user data, events discarded.
    pub fn new(endpoint: Endpoint, dictionary: impl Into<PathBuf>) -> Self {
        HostOptions {
            endpoint,
            dictionary: dictionary.into(),
            max_connections: 256,
            late_source: None,
            neural: None,
            timeouts: Timeouts::default(),
            upkeep: Duration::from_secs(600),
            events: None,
            user_data: UserDataOptions::default(),
            sandboxed_endpoint: false,
            warm_up_gate: None,
            protections: Protections::default(),
        }
    }
}

impl fmt::Debug for HostOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostOptions")
            .field("endpoint", &self.endpoint)
            .field("max_connections", &self.max_connections)
            .field("late_source", &self.late_source.is_some())
            .field("neural", &self.neural.is_some())
            .field("timeouts", &self.timeouts)
            .field("sandboxed_endpoint", &self.sandboxed_endpoint)
            .field("warm_up_gate", &self.warm_up_gate.is_some())
            .field("protections", &self.protections)
            .finish_non_exhaustive()
    }
}

/// Why the host could not start.
#[derive(Debug)]
pub enum HostError {
    /// The endpoint could not be opened: another host is running, something
    /// untrusted is in its place, or the system refused.
    Endpoint(TransportError),
    /// A thread could not be started.
    Thread(std::io::Error),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::Endpoint(e) => write!(f, "cannot open the endpoint: {e}"),
            HostError::Thread(e) => write!(f, "cannot start a thread: {e}"),
        }
    }
}

impl std::error::Error for HostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HostError::Endpoint(e) => Some(e),
            HostError::Thread(e) => Some(e),
        }
    }
}

pub(crate) enum Engine {
    Warming,
    Ready {
        dictionary: Arc<Dictionary>,
        /// The user's data, if the host keeps any.
        store: Option<Arc<Store>>,
    },
    Failed,
}

/// Counters for diagnostics and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    /// Connections accepted since start.
    pub accepted: u64,
    /// Clients turned away by the identity check.
    pub rejected: u64,
    /// Connections open now.
    pub open: usize,
}

/// State shared by all threads of a host.
pub(crate) struct Shared {
    pub(crate) engine: Mutex<Engine>,
    engine_changed: Condvar,
    connections: Mutex<HashMap<u64, Arc<Conn>>>,
    /// What closed sandboxed connections left of their time budgets.
    budgets: Mutex<sandbox::Budgets>,
    pub(crate) late: Option<LateLane>,
    pub(crate) neural: Option<NeuralLane>,
    /// Live conversion: settings, timer, tuner.
    pub(crate) live: LiveHub,
    pub(crate) timeouts: Timeouts,
    /// The romaji table connections type with.
    pub(crate) romaji: romaji::Tables,
    max_connections: usize,
    events: Option<EventSink>,
    stopping: AtomicBool,
    /// Whether the user has private mode on (the setting `private`): while
    /// it is, every connection is served as if it were in secure input. The
    /// setting is the truth and writes this, under its own lock; it is
    /// kept in memory only, so this is false whenever the host starts.
    private_mode: Arc<AtomicBool>,
    accepted: AtomicU64,
    rejected: AtomicU64,
    /// The next connection number. Shared by both endpoints' listeners.
    next_id: AtomicU64,
    /// Closes the sandboxed endpoint's listener, while there is one.
    sandboxed_closer: Mutex<Option<ListenerCloser>>,
    /// What the host's process took away from itself.
    pub(crate) protections: Protections,
}

impl Shared {
    pub(crate) fn emit(&self, event: &Event) {
        if let Some(sink) = &self.events {
            sink(event);
        }
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Whether the user has switched private mode on.
    pub(crate) fn private_mode(&self) -> bool {
        self.private_mode.load(Ordering::SeqCst)
    }

    /// What the settings keep up to date with private mode.
    pub(crate) fn private_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.private_mode)
    }

    pub(crate) fn connection_count(&self) -> usize {
        lock(&self.connections).len()
    }

    /// Lets a sandboxed connection of `application` in, unless that
    /// application has [`sandbox::MAX_PER_APPLICATION`] open already, or
    /// the applications together [`sandbox::MAX_CONNECTIONS`]; the error
    /// names the limit. Checked and recorded under one lock, so that
    /// connections arriving together cannot all pass.
    pub(crate) fn admit_sandboxed(
        &self,
        conn: &Conn,
        application: sandbox::Application,
    ) -> Result<(), &'static str> {
        let connections = lock(&self.connections);
        let mut known = 0;
        let mut of_application = 0;
        for other in connections.values().filter(|other| other.id != conn.id) {
            match other.application() {
                Some(theirs) if theirs == application => {
                    known += 1;
                    of_application += 1;
                }
                Some(_) => known += 1,
                None => {}
            }
        }
        if of_application >= sandbox::MAX_PER_APPLICATION {
            return Err("connections of one sandboxed application");
        }
        if known >= sandbox::MAX_CONNECTIONS {
            return Err("sandboxed connections open at once");
        }
        conn.set_application(application);
        Ok(())
    }

    /// The time budget for a sandboxed connection of `application`: what
    /// its closed connections left, if they left less than a full one.
    pub(crate) fn take_budget(&self, application: sandbox::Application) -> sandbox::Budget {
        lock(&self.budgets).take(application, Instant::now())
    }

    /// Keeps what a closing sandboxed connection had left of its budget.
    pub(crate) fn give_back_budget(
        &self,
        application: sandbox::Application,
        budget: sandbox::Budget,
    ) {
        lock(&self.budgets).give_back(application, budget, Instant::now());
    }

    /// How long a sandboxed connection must wait because all of them
    /// together have used their share of the host ([`sandbox::SHARE`]).
    pub(crate) fn sandboxed_wait(&self, now: Instant) -> Duration {
        lock(&self.budgets).wait_all(now)
    }

    /// Charges one sandboxed request to the share of all of them.
    pub(crate) fn charge_sandboxed(&self, now: Instant, cost: Duration) {
        lock(&self.budgets).charge_all(now, cost);
    }

    /// Waits for `duration`, or less if the host stops meanwhile.
    fn pause(&self, duration: Duration) {
        let deadline = Instant::now() + duration;
        while !self.is_stopping() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            thread::sleep(remaining.min(Duration::from_millis(50)));
        }
    }

    /// The user's data, once the engine is ready and if the host keeps any.
    pub(crate) fn store(&self) -> Option<Arc<Store>> {
        match &*lock(&self.engine) {
            Engine::Ready { store, .. } => store.clone(),
            _ => None,
        }
    }

    /// Waits until the engine is no longer warming up or the host stops.
    /// Returns the user's data, if the host then keeps any.
    pub(crate) fn store_when_warm(&self) -> Option<Arc<Store>> {
        let mut engine = lock(&self.engine);
        while matches!(*engine, Engine::Warming) && !self.is_stopping() {
            engine = self
                .engine_changed
                .wait_timeout(engine, Duration::from_millis(100))
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        match &*engine {
            Engine::Ready { store, .. } => store.clone(),
            _ => None,
        }
    }

    /// Waits until the engine is no longer warming up or the host stops.
    /// Returns the dictionary, if there is a usable one.
    pub(crate) fn dictionary_when_warm(&self) -> Option<Arc<Dictionary>> {
        let mut engine = lock(&self.engine);
        while matches!(*engine, Engine::Warming) && !self.is_stopping() {
            engine = self
                .engine_changed
                .wait_timeout(engine, Duration::from_millis(100))
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        match &*engine {
            Engine::Ready { dictionary, .. } if !self.is_stopping() => Some(Arc::clone(dictionary)),
            _ => None,
        }
    }

    pub(crate) fn remove_connection(&self, id: u64) {
        lock(&self.connections).remove(&id);
    }

    pub(crate) fn count_rejected(&self) {
        self.rejected.fetch_add(1, Ordering::Relaxed);
    }

    /// Stops everything except the accepting thread: no more late updates,
    /// every connection closed.
    fn begin_stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(lane) = &self.late {
            lane.stop();
        }
        if let Some(lane) = &self.neural {
            lane.stop();
        }
        self.live.stop();
        if let Some(closer) = &*lock(&self.sandboxed_closer) {
            closer.close();
        }
        let connections: Vec<Arc<Conn>> = lock(&self.connections).values().cloned().collect();
        for conn in connections {
            conn.close();
        }
    }
}

/// A running engine host.
pub struct Host {
    shared: Arc<Shared>,
    closer: ListenerCloser,
    threads: Vec<JoinHandle<()>>,
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Host")
            .field("state", &self.state())
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}

/// The `Contents/Resources` folder of the macOS application bundle that
/// `program` is the program of (`<name>.app/Contents/MacOS/<program>`), if it
/// is in one: where the bundle keeps its data, apart from its programs.
pub fn bundle_resources(program: &Path) -> Option<PathBuf> {
    let macos = program.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app";
    is_bundle.then(|| contents.join("Resources"))
}

/// Stack size of the host's threads. Handling a request does not recurse.
const THREAD_STACK: usize = 512 * 1024;

/// Stack size of the neural lane's thread, which runs the verification
/// loop.
const NEURAL_THREAD_STACK: usize = 2 * 1024 * 1024;

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, HostError> {
    thread::Builder::new()
        .name(name.to_string())
        .stack_size(THREAD_STACK)
        .spawn(body)
        .map_err(HostError::Thread)
}

impl Host {
    /// Opens the endpoint and starts serving. Returns as soon as the
    /// endpoint is open; the dictionary is warmed up in the background (see
    /// [`Host::wait_until_warm`]).
    ///
    /// Fails if another host already serves the endpoint or if something
    /// that fails the ownership checks is in its place.
    pub fn start(options: HostOptions) -> Result<Host, HostError> {
        let mut listener = Listener::bind(&options.endpoint).map_err(HostError::Endpoint)?;
        listener.set_upkeep_interval(options.upkeep);
        let closer = listener.closer();
        let shared = Arc::new(Shared {
            engine: Mutex::new(Engine::Warming),
            engine_changed: Condvar::new(),
            connections: Mutex::new(HashMap::new()),
            budgets: Mutex::new(sandbox::Budgets::new(Instant::now())),
            late: options.late_source.map(LateLane::new),
            neural: options.neural.map(NeuralLane::new),
            live: LiveHub::new(),
            timeouts: options.timeouts,
            romaji: romaji::Tables::new(),
            max_connections: options.max_connections,
            events: options.events,
            stopping: AtomicBool::new(false),
            private_mode: Arc::new(AtomicBool::new(false)),
            accepted: AtomicU64::new(0),
            rejected: AtomicU64::new(0),
            next_id: AtomicU64::new(1),
            sandboxed_closer: Mutex::new(None),
            protections: options.protections,
        });
        let protections = options.protections;
        if protections.wanted != 0 || protections.held != 0 {
            shared.emit(&Event::Confined(protections));
        }
        shared.emit(&Event::Listening);
        if let Some(name) = options.endpoint.service() {
            shared.emit(&Event::ServiceListening {
                name: name.to_string(),
            });
        }

        let mut host = Host {
            shared: Arc::clone(&shared),
            closer,
            threads: Vec::new(),
        };
        let dictionary = options.dictionary;
        let user_data = options.user_data;
        let save_interval = user_data.save_interval;
        let keeps_data = user_data.dir.is_some();
        let gate = options.warm_up_gate;
        let warm = {
            let shared = Arc::clone(&shared);
            spawn("tsubame-warm-up", move || {
                if let Some(gate) = gate {
                    gate();
                }
                warm_up(&shared, &dictionary, user_data.dir);
            })
        };
        let late = {
            let shared = Arc::clone(&shared);
            spawn("tsubame-late", move || late::run(&shared))
        };
        let accept = {
            let shared = Arc::clone(&shared);
            spawn("tsubame-accept", move || {
                accept_loop(&shared, &listener, false)
            })
        };
        let live = {
            let shared = Arc::clone(&shared);
            spawn("tsubame-live", move || live::run(&shared))
        };
        let mut threads = vec![warm, late, accept, live];
        if options.sandboxed_endpoint {
            let shared = Arc::clone(&shared);
            let endpoint = options.endpoint.clone().sandboxed();
            let upkeep = options.upkeep;
            threads.push(spawn("tsubame-sandboxed-accept", move || {
                serve_sandboxed(&shared, &endpoint, upkeep);
            }));
        }
        if shared.neural.is_some() {
            // Started now, not when the dictionary is ready: the model
            // loads in its own process while the dictionary is verified in
            // this one.
            let shared = Arc::clone(&shared);
            threads.push(
                thread::Builder::new()
                    .name("tsubame-neural".to_string())
                    .stack_size(NEURAL_THREAD_STACK)
                    .spawn(move || neural::run(&shared))
                    .map_err(HostError::Thread),
            );
        }
        if keeps_data {
            let shared = Arc::clone(&shared);
            threads.push(spawn("tsubame-save", move || {
                userdata::run(&shared, save_interval);
            }));
        }
        for thread in threads {
            match thread {
                Ok(thread) => host.threads.push(thread),
                Err(e) => {
                    // Dropping `host` stops whatever did start.
                    return Err(e);
                }
            }
        }
        Ok(host)
    }

    /// Whether the host can convert.
    pub fn state(&self) -> EngineState {
        self.shared.engine_state()
    }

    /// Waits until the dictionary has been verified or has failed, at most
    /// `timeout`, and returns the state reached.
    pub fn wait_until_warm(&self, timeout: Duration) -> EngineState {
        let deadline = Instant::now() + timeout;
        let mut engine = lock(&self.shared.engine);
        while matches!(*engine, Engine::Warming) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            engine = self
                .shared
                .engine_changed
                .wait_timeout(engine, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        drop(engine);
        self.state()
    }

    /// Counters for diagnostics and tests.
    pub fn stats(&self) -> Stats {
        Stats {
            accepted: self.shared.accepted.load(Ordering::Relaxed),
            rejected: self.shared.rejected.load(Ordering::Relaxed),
            open: self.shared.connection_count(),
        }
    }

    /// Blocks the calling thread for as long as the host runs: until the
    /// process is ended, or until the host stops by itself because its
    /// endpoint was taken away (see [`Event::EndpointLost`]).
    pub fn run(mut self) {
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }

    /// Stops accepting, closes every connection and waits for the host's
    /// threads.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.closer.close();
        self.shared.begin_stop();
        // The saving thread writes once more on its way out.
        if let Some(store) = self.shared.store() {
            store.save_soon();
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        // Connection threads end on their own once their connection is
        // closed; give them a moment so that the caller sees a quiet host.
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.shared.connection_count() > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Opens and verifies the dictionary, then runs one conversion so that the
/// first real one finds the code and data it needs already in memory, and
/// loads the user data. Conversions wait for all of it.
fn warm_up(shared: &Shared, path: &std::path::Path, user_data: Option<PathBuf>) {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let started = Instant::now();
        let dictionary = Dictionary::open(path)?;
        let open = started.elapsed();
        let started = Instant::now();
        // With the index of the search by beginning of reading, which
        // suggestions use: built while the checksum is still being
        // verified, rather than at the first keystroke.
        let verified = verify(&dictionary)?;
        let verify = started.elapsed();
        let dictionary = Arc::new(dictionary);
        let started = Instant::now();
        let mut session = Session::new(Arc::clone(&dictionary));
        std::hint::black_box(session.convert(&Request::new("にほんご").n_best(2)));
        std::hint::black_box(dictionary.predict("にほ", None, 5));
        let warm = started.elapsed();
        Ok::<_, tsubame_core::DictError>((dictionary, open, verify, verified, warm))
    }));
    let (engine, event) = match result {
        Ok(Ok((dictionary, open, verify, verified, warm))) => {
            let started = Instant::now();
            let store = user_data.and_then(|dir| {
                catch_unwind(AssertUnwindSafe(|| Store::open(shared, &dictionary, dir)))
                    .unwrap_or_else(|_| {
                        shared.emit(&Event::UserDataUnavailable {
                            reason: "the user data could not be loaded",
                        });
                        None
                    })
            });
            let user_data = store.is_some().then(|| started.elapsed());
            let event = Event::DictionaryReady {
                entries: dictionary.num_entries(),
                open_micros: micros(open),
                verify_micros: micros(verify),
                parts: verified
                    .parts
                    .into_iter()
                    .map(|(part, took)| (part, micros(took)))
                    .collect(),
                predictions_micros: micros(verified.predictions),
                warm_micros: micros(warm),
                user_data_micros: user_data.map(micros),
            };
            (Engine::Ready { dictionary, store }, event)
        }
        Ok(Err(e)) => (
            Engine::Failed,
            Event::DictionaryFailed {
                error: e.to_string(),
            },
        ),
        // `open` checks the header and `verify` everything else without
        // panicking, as far as its tests go; a file that proves otherwise
        // is treated like any other invalid dictionary.
        Err(_) => (
            Engine::Failed,
            Event::DictionaryFailed {
                error: "the dictionary could not be checked".to_string(),
            },
        ),
    };
    *lock(&shared.engine) = engine;
    shared.engine_changed.notify_all();
    shared.emit(&event);
}

fn micros(duration: Duration) -> u64 {
    duration.as_micros().min(u128::from(u64::MAX)) as u64
}

/// The parts of the dictionary's verification that run one after the other
/// on one thread; the lanes run at the same time. The checksum reads every
/// byte in a chain that cannot be split, so it has a lane of its own and
/// is what the whole takes; the other parts are arranged to finish before
/// it.
const VERIFY_LANES: [&[VerifyPart]; 3] = [
    &[VerifyPart::Checksum],
    &[VerifyPart::Trie, VerifyPart::Entries, VerifyPart::Tables],
    &[VerifyPart::Reverse],
];

/// The lane that also builds the index of the search by beginning of
/// reading ([`Dictionary::prepare_predictions`]), once its parts have
/// passed. The index walks the reading trie, so it must come after the
/// trie's check, which is in this lane; and this lane, with it, still
/// finishes well before the checksum.
const PREDICTIONS_LANE: usize = 1;

/// What [`verify`] did, and how long each piece took.
struct Verified {
    /// Each part of the verification, in the order of [`VerifyPart::ALL`].
    parts: Vec<(VerifyPart, Duration)>,
    /// Building the index of the search by beginning of reading.
    predictions: Duration,
}

/// [`Dictionary::verify`], its parts at the same time on threads of their
/// own (the first lane on this thread; a lane whose thread cannot be
/// started runs here too), and the index of the search by beginning of
/// reading built beside the checksum. Returns how long each took, or the
/// error `verify` would have returned: that of the first part in the order
/// of [`VerifyPart::ALL`] that failed. A lane stops at its first failure,
/// so a part it did not run comes after one that failed.
///
/// The index is built from bytes whose checksum may not be confirmed yet,
/// but only after the structure it reads has passed its check, so it reads
/// within bounds; if the checksum then fails, the dictionary and its index
/// are thrown away together.
fn verify(dictionary: &Dictionary) -> Result<Verified, tsubame_core::DictError> {
    type Outcome = (VerifyPart, Result<Duration, tsubame_core::DictError>);
    let run = |lane: usize| -> (Vec<Outcome>, Option<Duration>) {
        let mut outcomes = Vec::new();
        for &part in VERIFY_LANES[lane] {
            let started = Instant::now();
            let result = dictionary.verify_part(part);
            let failed = result.is_err();
            outcomes.push((part, result.map(|()| started.elapsed())));
            if failed {
                return (outcomes, None);
            }
        }
        let predictions = (lane == PREDICTIONS_LANE).then(|| {
            let started = Instant::now();
            dictionary.prepare_predictions();
            started.elapsed()
        });
        (outcomes, predictions)
    };
    let (mut outcomes, predictions) = thread::scope(|scope| {
        let others: Vec<_> = (1..VERIFY_LANES.len())
            .map(|lane| {
                let spawned = thread::Builder::new()
                    .name("tsubame-verify".to_string())
                    .stack_size(THREAD_STACK)
                    .spawn_scoped(scope, move || run(lane));
                (lane, spawned)
            })
            .collect();
        let (mut outcomes, mut predictions) = run(0);
        for (lane, spawned) in others {
            let (more, built) = match spawned {
                Ok(handle) => match handle.join() {
                    Ok(done) => done,
                    // Caught by `warm_up`, like a panic on this thread.
                    Err(panic) => std::panic::resume_unwind(panic),
                },
                Err(_) => run(lane),
            };
            outcomes.extend(more);
            predictions = predictions.or(built);
        }
        (outcomes, predictions)
    });
    outcomes.sort_by_key(|(part, _)| VerifyPart::ALL.iter().position(|p| p == part));
    let parts = outcomes
        .into_iter()
        .map(|(part, result)| result.map(|took| (part, took)))
        .collect::<Result<Vec<_>, _>>()?;
    // Every part passed, so the lane that builds the index got to it.
    let predictions = predictions.unwrap_or_else(|| {
        let started = Instant::now();
        dictionary.prepare_predictions();
        started.elapsed()
    });
    Ok(Verified { parts, predictions })
}

/// How long the host waits before it tries again to open the sandboxed
/// endpoint.
const SANDBOXED_RETRY: Duration = Duration::from_secs(30);

/// Body of the thread that serves the sandboxed endpoint: opens it, accepts
/// on it, and opens it again if it is lost or could not be opened, for as
/// long as the host runs.
fn serve_sandboxed(shared: &Arc<Shared>, endpoint: &Endpoint, upkeep: Duration) {
    let mut reported = false;
    while !shared.is_stopping() {
        match Listener::bind(endpoint) {
            Ok(mut listener) => {
                listener.set_upkeep_interval(upkeep);
                *lock(&shared.sandboxed_closer) = Some(listener.closer());
                // `begin_stop` may have looked for the closer just before
                // it was there.
                if shared.is_stopping() {
                    return;
                }
                reported = false;
                shared.emit(&Event::SandboxedListening);
                accept_loop(shared, &listener, true);
                *lock(&shared.sandboxed_closer) = None;
            }
            // This host is not one that may serve sandboxed processes (an
            // elevated one, on Windows). That will not change.
            Err(TransportError::Forbidden(reason) | TransportError::InvalidEndpoint(reason)) => {
                shared.emit(&Event::SandboxedUnavailable { reason });
                return;
            }
            Err(e) => {
                if !reported {
                    reported = true;
                    let reason = match e {
                        TransportError::AlreadyRunning => "another host serves it",
                        TransportError::Untrusted(why) => why,
                        _ => "the system refused",
                    };
                    shared.emit(&Event::SandboxedUnavailable { reason });
                }
            }
        }
        shared.pause(SANDBOXED_RETRY);
    }
}

/// Accepts connections on `listener` until it is closed or lost.
/// `sandboxed`: it is the sandboxed endpoint, whose connections are
/// untrusted.
fn accept_loop(shared: &Arc<Shared>, listener: &Listener, sandboxed: bool) {
    let mut pace = sandbox::AcceptPace::new(Instant::now());
    loop {
        if sandboxed {
            shared.pause(pace.take(Instant::now()));
        }
        let connection = match listener.accept() {
            Ok(connection) => connection,
            Err(TransportError::Closed) => return,
            Err(TransportError::EndpointLost) if sandboxed => {
                // Only sandboxed processes lose the host; it is opened
                // again.
                shared.emit(&Event::SandboxedUnavailable {
                    reason: "the endpoint was taken away",
                });
                return;
            }
            Err(TransportError::EndpointLost) => {
                // No frontend can find this host any more, and while it
                // lives no other can start. Make room.
                shared.emit(&Event::EndpointLost);
                shared.begin_stop();
                return;
            }
            Err(TransportError::PeerRejected(reason)) => {
                shared.count_rejected();
                shared.emit(&Event::PeerRejected { reason });
                continue;
            }
            Err(TransportError::ServiceUnavailable(reason)) => {
                // Said once; the socket is served as before.
                shared.emit(&Event::ServiceUnavailable { reason });
                continue;
            }
            Err(e) => {
                if shared.is_stopping() {
                    return;
                }
                let kind = match e {
                    TransportError::Io(e) => e.kind(),
                    _ => std::io::ErrorKind::Other,
                };
                shared.emit(&Event::AcceptFailed { kind });
                // Typically out of descriptors or handles: do not spin.
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        if shared.is_stopping() {
            connection.shutdown();
            return;
        }

        let conn = {
            let mut connections = lock(&shared.connections);
            // Checked under the lock that shutdown takes to list the
            // connections it closes, so that none slips in behind it.
            if shared.is_stopping() {
                drop(connections);
                connection.shutdown();
                return;
            }
            // Ordinary and sandboxed connections are counted apart, so that
            // neither can use up the other's room. Sandboxed ones are
            // counted against their room once they say which application
            // they are (`Shared::admit_sandboxed`); here only against a
            // backstop.
            let open = connections
                .values()
                .filter(|conn| conn.sandboxed == sandboxed)
                .count();
            let limit = if sandboxed {
                sandbox::MAX_OPEN
            } else {
                shared.max_connections
            };
            if open >= limit {
                drop(connections);
                connection.shutdown();
                shared.emit(&if sandboxed {
                    Event::SandboxedLimit {
                        limit: "sandboxed connections open at once",
                    }
                } else {
                    Event::ConnectionLimit
                });
                continue;
            }
            let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
            let conn = Arc::new(Conn::new(
                id,
                connection,
                shared.romaji.current(),
                sandboxed,
            ));
            connections.insert(id, Arc::clone(&conn));
            conn
        };
        shared.accepted.fetch_add(1, Ordering::Relaxed);

        let spawned = {
            let shared = Arc::clone(shared);
            let conn = Arc::clone(&conn);
            spawn("tsubame-connection", move || conn::serve(&shared, &conn))
        };
        if spawned.is_err() {
            conn.close();
            shared.remove_connection(conn.id);
            shared.emit(&Event::AcceptFailed {
                kind: std::io::ErrorKind::OutOfMemory,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The index of prediction walks the reading trie: the lane that builds
    /// it must have checked the trie first.
    #[test]
    fn the_prediction_index_is_built_after_the_trie_check() {
        let lane = VERIFY_LANES[PREDICTIONS_LANE];
        assert!(lane.contains(&VerifyPart::Trie), "{lane:?}");
    }

    /// A program in a macOS application bundle finds the bundle's data;
    /// one anywhere else, or in a folder only named like one, does not.
    #[test]
    fn a_bundle_keeps_its_data_in_contents_resources() {
        let resources = |program: &str| bundle_resources(Path::new(program));
        assert_eq!(
            resources("/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host"),
            Some(PathBuf::from(
                "/Library/Input Methods/tsubame.app/Contents/Resources"
            ))
        );
        assert_eq!(resources("/opt/tsubame/tsubame-host"), None);
        assert_eq!(resources("/opt/tsubame/Contents/MacOS/tsubame-host"), None);
        assert_eq!(resources("/opt/tsubame.app/MacOS/tsubame-host"), None);
        assert_eq!(resources("tsubame-host"), None);
    }
}
