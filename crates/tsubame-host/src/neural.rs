//! The neural lane of the host: a language model that reads the
//! dictionary's draft after the keystroke was answered, and whose
//! corrections are pushed to the frontend as updates.
//!
//! # Who does what
//!
//! The model does not run in the host. It runs in the inference process
//! (`tsubame-infer`), which the host starts with as few rights as the
//! operating system lets it take away (`tsubame_ipc::worker`) and talks to
//! over a private pipe. In a macOS application bundle launchd starts it
//! instead, as the bundle's XPC service, and hands it to the host
//! (`Worker::start_service`): the host checks its code signature, and it
//! takes its rights away itself, as everywhere. That process answers two
//! questions, "where do you disagree with this draft" and "how would you
//! continue this". It sees what those are about: the reading that was
//! typed, the text before it and the draft, in which words of the user's
//! may stand. It is given neither the dictionary nor the files of what was
//! learned, and is not told which application is being typed into.
//!
//! The loop that turns those answers into a result (`tsubame_neural`'s
//! verifier) runs here, on one thread of the host, against a lattice of
//! the reading of the connection that asked: the lane's own, built from
//! what the connection's is built from (the dictionary, the user's
//! dictionary and what they taught, the text before the cursor). So the
//! result is always a path through a lattice the dictionary lane would
//! build, and the inference process, whatever it says, can only choose
//! between conversions the host could have offered anyway (plus the few
//! words the loop admits after deriving their reading itself).
//!
//! What is verified is the kana of the composition. Keys that are not a
//! kana yet (the `k` of a `か` to come) are left out: they neither start a
//! verification nor end the one that is running, and the verified
//! conversion of the kana before them is shown with them appended.
//!
//! # What a frontend sees
//!
//! Nothing, unless it switches late updates on. Then, for every reading
//! (outside secure input), the host pushes an `UPDATE` once the model has
//! read the draft: the verified conversion first, the dictionary's other
//! candidates after it, tagged with the revision. A `CANDIDATES` request
//! for that revision also puts the verified conversion first from then on.
//! Whether and when a frontend shows any of it is the frontend's business.
//!
//! What a reading comes out as is not to depend on how busy the machine was,
//! nor on how fast it was typed. So there is *overtime*
//! ([`NeuralOptions::overtime`]), as long as nobody else needs the lane and
//! the user has not begun to work on the conversion. A verification whose
//! time is up before it is done has an update pushed with what it found by
//! then, and goes on. One that started from what was found for the readings
//! before (which makes it fast, but which of those were verified is a matter
//! of the user's speed) has its result pushed, and is done again from
//! nothing. If either finds something else in the end, that is a second
//! `UPDATE`. After Space the first is left out, so that a conversion on
//! screen changes once at the most. A live composition has no overtime.
//!
//! # What can go wrong, and what happens then
//!
//! | | |
//! |---|---|
//! | no model file, wrong file, no inference program | the lane is off; `NEURAL_STATUS` says why; the model file is looked at again when it changes |
//! | the inference process cannot take its rights away, or the system will not confine it (Windows: no AppContainer) | it refuses to load the model, or is not started at all; the lane is off (`NEURAL_STATUS`: no sandbox) |
//! | the process crashes or is killed | noticed at the next request to it (or the next status request); restarted |
//! | the process hangs | the request times out, the process is killed and restarted |
//! | it keeps failing | restarts wait longer each time (and from the second on, until someone types); after a few failed starts in a row the lane is off |
//! | the machine is busy right now, or too slow for the model | the inference process runs each pass on as many threads as are fast right now; a verification starts no pass that the last one says will not end in its time, and gives up one that runs out of it; after a few in a row that did not finish one pass the lane rests for a few seconds, and the first verification after the rest decides whether it rests again (for twice as long, up to a limit) or goes on. At start-up, one pass over a long sentence that does not fit the time a verification gets counts as such a failure: the process is kept, and the lane rests (signing in is the busiest moment) |
//!
//! In every case the dictionary lane is untouched: it never waits for this
//! thread, and this thread takes a connection's lock only to hand over a
//! finished result.
//!
//! Nothing here sleeps on a timer while the user is not typing: a model
//! that is missing is looked for again when a key is pressed, not every
//! few seconds.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tsubame_core::{Dictionary, Entry, Position, Session};
use tsubame_ipc::proto::{NeuralState, NeuralStatus};
use tsubame_ipc::transport::Connection;
use tsubame_ipc::worker::{self, Worker};
use tsubame_neural::wire::StartFailure;
use tsubame_neural::{
    DEFAULT_MODEL, Fault, Interrupter, Lattice, ModelSpec, MoreTime, RemoteOptions, RemoteScorer,
    Scorer, StartError, Status, Verifier, VerifyOptions, VerifyRequest,
};

use crate::conn::{Conn, Delivery, Found};
use crate::event::Event;
use crate::{Shared, lock};

/// What the inference process is told when it may run unconfined
/// (`tsubame-infer`'s `ALLOW_UNCONFINED`; the host does not link that
/// crate).
const ALLOW_UNCONFINED: &str = "--allow-unconfined";

/// Name of the inference program, as installed next to the host.
pub const INFER_PROGRAM: &str = if cfg!(windows) {
    "tsubame-infer.exe"
} else {
    "tsubame-infer"
};

/// macOS: the key of the bundle's `Info.plist` under which
/// `packaging/macos/sign-programs.sh` pins the hash of the inference
/// program's code.
#[cfg(target_os = "macos")]
pub const INFER_CODE_KEY: &str = "TsubameInferCodeHash";

/// macOS: the inference program as the XPC service of the host's
/// application bundle, which launchd starts (`Worker::start_service`).
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferService {
    /// The hash of its code that the bundle pins ([`INFER_CODE_KEY`]), if
    /// it pins a valid one. The service must be that build of tsubame's
    /// inference program (and in a release, signed by the team). Without
    /// a pin the lane stays off: a development build would otherwise take
    /// any program signed ad hoc with the inference program's identifier.
    pub code: Option<String>,
}

#[cfg(target_os = "macos")]
impl InferService {
    /// The service of the bundle whose `Contents` folder is `contents`.
    pub fn of_bundle(contents: &Path) -> InferService {
        let code = tsubame_ipc::store::info_string(&contents.join("Info.plist"), INFER_CODE_KEY)
            .filter(|hash| tsubame_ipc::transport::signing::valid_cdhash(hash));
        InferService { code }
    }
}

/// Settings of the neural lane.
#[derive(Debug, Clone)]
pub struct NeuralOptions {
    /// The inference program, by its full path. With `service` (macOS),
    /// the program of the service; it is not started from here.
    pub program: PathBuf,
    /// macOS: the inference program is the XPC service of this program's
    /// bundle, and launchd starts it. `None`: this host starts
    /// [`Self::program`] itself.
    #[cfg(target_os = "macos")]
    pub service: Option<InferService>,
    /// Arguments placed before the ones the host adds (`--model`,
    /// `--threads`). None in production; tests name a stand-in's behaviour.
    pub program_args: Vec<OsString>,
    /// Development only, asked for by name (`--allow-unconfined-inference`):
    /// an inference process that this system cannot confine as far as
    /// [`worker::restriction::REQUIRED`] goes (Linux without seccomp, for
    /// one) runs all the same, told so by `--allow-unconfined` after
    /// `program_args`. Without it such a process refuses to run, and the
    /// host turns the lane off if one claims less.
    pub allow_unconfined: bool,
    /// The model file. The host opens it and hands the open file to the
    /// inference process, which checks its hash; the process itself cannot
    /// open files.
    pub model: PathBuf,
    /// Which pinned model the file must be (a name from `models.lock`).
    pub model_name: String,
    /// Threads the model computes with.
    pub threads: usize,
    /// The time one verification may take before its result is wanted.
    /// Three fifths of it are the verifier's time budget
    /// (`VerifyOptions::time_budget`: no new pass is started after it, nor
    /// one that the last pass says would end after it); an answer of the
    /// inference process that is still outstanding when all of it is used
    /// up is abandoned. What has been found by then is pushed, and the
    /// verification may go on in `overtime`. `None`: no limit (benchmarks,
    /// which must not depend on the machine's speed).
    pub budget: Option<Duration>,
    /// Until when the lane may look further into a reading that it has a
    /// first result for, while nobody else needs it; counted from the key
    /// that asked for the verification. It goes on with a verification that
    /// has used up `budget`, or does one again that started from what
    /// earlier readings had led to. What it finds then replaces the first
    /// result.
    ///
    /// The end is that of the frontends' patience: they look for updates
    /// for 1.5 s after Space, which comes after that key. Whatever is found
    /// later would never be on screen, and the host would take it for what
    /// the user saw. Zero: a verification ends with its budget, and is done
    /// once. Not for live compositions, whose display policy has budgets of
    /// its own and asks again.
    pub overtime: Duration,
    /// How the verification loop spends its effort. Its time budget is
    /// replaced by the one derived from `budget`, if that is set.
    pub verify: VerifyOptions,
    /// How long the inference process may take to load the model.
    pub start_timeout: Duration,
    /// How long to wait before replacing an inference process that failed;
    /// doubled for each failure in a row.
    pub restart_delay: Duration,
    /// The longest such wait.
    pub max_restart_delay: Duration,
    /// After this many inference processes in a row that never did any
    /// work, the lane stays off.
    pub max_failed_starts: u32,
    /// After this many verifications in a row that ran out of time before
    /// one pass finished, the lane rests.
    pub slow_after: u32,
    /// How long it rests. The first verification after a rest is a trial:
    /// if it runs out of time too, the lane rests again at once, for twice
    /// as long; once one finishes, the rests start from this again. A rest
    /// costs nothing but the verifications not done, and a trial at most
    /// one verification's time at lowered priority, so rests are short:
    /// the lane is back soon after the machine has calmed down.
    pub pause: Duration,
    /// The longest rest.
    pub max_pause: Duration,
    /// While there is no usable model file: how often, at most, the file is
    /// looked at again (and only when a key was pressed).
    pub recheck: Duration,
    /// A verified conversion counts as *seen by the user* once the frontend
    /// has had it for this long. A commit of something else is then a
    /// correction of it, which the dictionary lane learns from; before
    /// that, the user most likely committed what the dictionary showed.
    pub shown_after: Duration,
    /// Patience with the inference process on the pipe.
    pub remote: RemoteOptions,
}

impl NeuralOptions {
    /// Options for `program` and `model`, with the defaults.
    pub fn new(program: impl Into<PathBuf>, model: impl Into<PathBuf>) -> Self {
        NeuralOptions {
            program: program.into(),
            #[cfg(target_os = "macos")]
            service: None,
            program_args: Vec::new(),
            allow_unconfined: false,
            model: model.into(),
            model_name: DEFAULT_MODEL.to_string(),
            threads: Self::default_threads(),
            budget: Some(Duration::from_millis(500)),
            overtime: Duration::from_millis(1500),
            verify: VerifyOptions::default(),
            start_timeout: Duration::from_secs(60),
            restart_delay: Duration::from_millis(500),
            max_restart_delay: Duration::from_secs(60),
            max_failed_starts: 5,
            slow_after: 3,
            pause: Duration::from_secs(2),
            max_pause: Duration::from_secs(16),
            recheck: Duration::from_secs(30),
            shown_after: Duration::from_millis(250),
            remote: RemoteOptions::default(),
        }
    }

    /// Half of the processors, at most four and at least one. The model is
    /// small enough that more threads gain little, and the other half is
    /// what keeps the application the user is typing into responsive.
    pub fn default_threads() -> usize {
        let processors = std::thread::available_parallelism().map_or(1, usize::from);
        (processors / 2).clamp(1, 4)
    }

    /// Whether the host starts the inference program itself, as its child
    /// (not on macOS when launchd starts it: `service`).
    pub fn starts_a_child(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.service.is_none()
        }
        #[cfg(not(target_os = "macos"))]
        {
            true
        }
    }

    /// Where an installed host finds the inference program and the default
    /// model: next to its own program, the model in `models/` there; in a
    /// macOS application bundle, where programs and data are kept apart,
    /// the program in its XPC service in `Contents/XPCServices/`, which
    /// launchd starts (`NeuralOptions::service`), and the model in
    /// `Contents/Resources/models/`. `None` if the host cannot tell where
    /// it is.
    pub fn installed() -> Option<NeuralOptions> {
        let program = std::env::current_exe().ok()?;
        let dir = program.parent()?;
        let model = Self::default_model_file();
        #[cfg(target_os = "macos")]
        if let Some(resources) = crate::bundle_resources(&program) {
            let contents = resources.parent()?;
            let service = contents
                .join("XPCServices")
                .join(format!("{}.xpc", tsubame_ipc::transport::signing::INFER_ID));
            let mut options = NeuralOptions::new(
                service.join("Contents").join("MacOS").join(INFER_PROGRAM),
                resources.join("models").join(model),
            );
            options.service = Some(InferService::of_bundle(contents));
            return Some(options);
        }
        let data = crate::bundle_resources(&program).unwrap_or_else(|| dir.to_path_buf());
        Some(NeuralOptions::new(
            dir.join(INFER_PROGRAM),
            data.join("models").join(model),
        ))
    }

    /// File name of the default model.
    pub fn default_model_file() -> String {
        ModelSpec::named(DEFAULT_MODEL)
            .map_or_else(|| format!("{DEFAULT_MODEL}.gguf"), |spec| spec.file_name())
    }
}

/// A reading to verify, as handed over by a connection.
pub(crate) struct NeuralRequest {
    /// The kana of the composition; see `conn::lane_part`.
    pub reading: String,
    /// What is before the cursor, as the connection's session knows it.
    pub position: Position,
    /// Set when the display policy of a live composition asked for this
    /// (its `Order`): the result goes to the policy, as far as it still
    /// applies, instead of being dropped when the reading has moved on.
    pub live: Option<LiveOrder>,
}

/// What the display policy of a live composition asks of the lane.
pub(crate) struct LiveOrder {
    /// The policy's revision of the reading; echoed in the result.
    pub revision: u64,
    /// Text the result must start with: what is decided or frozen.
    pub locked: String,
    /// Whether to stop a verification of this connection that is running.
    /// Without, the running one finishes and is used as far as it applies,
    /// and this one waits (replacing any other that waits).
    pub interrupt: bool,
    /// How long this one may take.
    pub budget: Option<Duration>,
    /// Whether the composition marks what the model was unsure of: the
    /// result then says where (`Verified::doubts`).
    pub doubts: bool,
}

/// The lane's own lattice of a connection's reading, as the verification
/// loop sees it.
///
/// The loop runs on another thread than the one that answers the frontend,
/// and the frontend types on while it runs. The loop therefore searches a
/// lattice of its own, built from what the connection's is built from (the
/// dictionary, the user's data, the text before the cursor and the class of
/// the word there), and never holds the connection's lock: a keystroke is
/// answered as fast with a verification running as without. The lattice is
/// stale as soon as the connection has moved on, and the loop gives up.
struct LaneLattice<'a> {
    session: &'a mut Session,
    conn: &'a Conn,
    generation: u64,
    /// In overtime ([`NeuralOptions::overtime`]) the loop also gives up
    /// when this says that its result is not wanted any more.
    unwanted: &'a dyn Fn() -> bool,
    overtime: bool,
}

impl Lattice for LaneLattice<'_> {
    fn dictionary(&self) -> Arc<Dictionary> {
        Lattice::dictionary(&*self.session)
    }

    fn best(&mut self) -> Option<tsubame_core::Candidate> {
        Lattice::best(self.session)
    }

    fn constrained(&mut self, prefix: &str) -> Option<tsubame_core::Candidate> {
        Lattice::constrained(self.session, prefix)
    }

    fn add_word(&mut self, start: usize, end: usize, surface: &str, class: Entry) -> bool {
        Lattice::add_word(self.session, start, end, surface, class)
    }

    fn taught(&mut self, reading: &str, surface: &str) -> i32 {
        Lattice::taught(self.session, reading, surface)
    }

    fn is_stale(&mut self) -> bool {
        self.conn.is_outdated(self.generation) || (self.overtime && (self.unwanted)())
    }
}

/// What the connection of a job is told of its verification: one result,
/// or two, if the lane goes on with what it has found.
struct Answer<'a> {
    shared: &'a Shared,
    conn: &'a Conn,
    generation: u64,
    reading: &'a str,
    /// The first of two, and whether the connection has it.
    first: Option<(Found, bool)>,
}

impl Answer<'_> {
    fn deliver(&self, found: &Found, last: bool) -> Delivery {
        self.conn
            .deliver_verified(self.shared, self.generation, self.reading, found, last)
    }

    /// A result that the lane goes on with.
    fn so_far(&mut self, found: Found) {
        match self.deliver(&found, false) {
            Delivery::Done => self.first = Some((found, true)),
            Delivery::Later => self.first = Some((found, false)),
            Delivery::Refused => {}
        }
    }

    /// The last result. Returns whether the connection has got any.
    fn last(self, found: &Found) -> bool {
        match &self.first {
            // Nothing new: nothing is sent.
            Some((first, true))
                if first.candidate.text == found.candidate.text
                    && first.candidate.segments == found.candidate.segments =>
            {
                true
            }
            Some((_, told)) => self.deliver(found, true) == Delivery::Done || *told,
            None => self.deliver(found, true) == Delivery::Done,
        }
    }

    /// The lane has found no more: the first result stands, if there is
    /// one. Returns it if the connection has got it.
    fn settle(self) -> Option<Found> {
        let (first, told) = self.first.as_ref()?;
        let has_it = *told || self.deliver(first, true) == Delivery::Done;
        self.first.filter(|_| has_it).map(|(first, _)| first)
    }
}

struct Job {
    /// When it was asked for.
    since: Instant,
    conn: Arc<Conn>,
    /// The state of the connection this is about; see `Conn::generation`.
    generation: u64,
    request: NeuralRequest,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Starting,
    Ready,
    /// Resting until the given time, and then until someone types.
    Paused(Instant),
    Restarting,
    Off(NeuralState),
}

impl Phase {
    fn state(self) -> NeuralState {
        match self {
            Phase::Starting => NeuralState::Starting,
            Phase::Ready => NeuralState::Ready,
            Phase::Paused(_) => NeuralState::Paused,
            Phase::Restarting => NeuralState::Restarting,
            Phase::Off(state) => state,
        }
    }
}

struct Inner {
    phase: Phase,
    /// At most one job per connection.
    queue: VecDeque<Job>,
    /// The connection and generation of the job being verified.
    running: Option<(u64, u64)>,
    /// The verification that is running has had its time, and goes on only
    /// while nobody else needs the lane ([`NeuralOptions::overtime`]).
    overtime: bool,
    interrupter: Option<Interrupter<Connection>>,
    worker: Option<Worker>,
    /// Someone typed while the lane could not verify.
    interest: bool,
    /// Someone asked for the status while no usable model was installed:
    /// the file is looked at again now, not after the usual interval.
    look: bool,
    /// The inference process was found dead while the lane was idle.
    lost: bool,
    /// When the verification that is running was told to stop.
    interrupted: Option<Instant>,
    /// Counters and timings; `state` and `worker_pid` are filled in when
    /// asked.
    status: NeuralStatus,
}

impl Inner {
    /// Counts a verification: whether its result reached the connection,
    /// and whether the model changed the draft.
    fn count(&mut self, delivered: bool, changed: bool) {
        let status = &mut self.status;
        if delivered {
            status.verified = status.verified.saturating_add(1);
            if changed {
                status.changed = status.changed.saturating_add(1);
            }
        } else {
            status.abandoned = status.abandoned.saturating_add(1);
        }
    }

    /// Tells the verification that is running to stop.
    fn interrupt(&mut self) {
        if let Some(interrupter) = &self.interrupter {
            interrupter.interrupt();
            self.interrupted.get_or_insert_with(Instant::now);
        }
    }
}

/// The queue and state of the neural lane.
pub(crate) struct NeuralLane {
    options: NeuralOptions,
    inner: Mutex<Inner>,
    wake: Condvar,
    stop: AtomicBool,
}

/// When the lane rests ([`NeuralOptions::slow_after`]).
struct Patience {
    /// Verifications in a row whose first pass ran out of time.
    slow: u32,
    slow_after: u32,
    /// After a rest: the next verification decides whether the lane rests
    /// again at once.
    on_trial: bool,
    /// The next rest.
    pause: Duration,
    max_pause: Duration,
}

impl Patience {
    /// As after a verification that had its time.
    fn new(options: &NeuralOptions) -> Patience {
        Patience {
            slow: 0,
            slow_after: options.slow_after,
            on_trial: false,
            pause: options.pause,
            max_pause: options.max_pause,
        }
    }

    /// Starts a rest if it is time for one, and returns how long it is.
    fn rest(&mut self, inner: &mut Inner) -> Option<Duration> {
        if !(self.on_trial || self.slow >= self.slow_after) || inner.phase != Phase::Ready {
            return None;
        }
        self.slow = 0;
        self.on_trial = true;
        let pause = self.pause;
        self.pause = (pause * 2).min(self.max_pause);
        inner.phase = Phase::Paused(Instant::now() + pause);
        inner.queue.clear();
        Some(pause)
    }
}

/// How one inference process's time ended.
enum End {
    /// The host is stopping.
    Stop,
    /// The lane cannot work, for a reason that waiting does not cure.
    Off(NeuralState),
    /// The process failed. `served`: after doing some work.
    Fault { reason: &'static str, served: bool },
}

enum Next {
    Job(Job),
    Stop,
    Lost,
}

fn millis(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

fn micros(duration: Duration) -> u32 {
    u32::try_from(duration.as_micros()).unwrap_or(u32::MAX)
}

/// What tells one model file from another without reading it.
fn signature(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()))
}

impl NeuralLane {
    pub(crate) fn new(options: NeuralOptions) -> Self {
        let status = NeuralStatus {
            threads: u16::try_from(options.threads).unwrap_or(u16::MAX),
            budget_millis: options.budget.map_or(0, millis),
            ..NeuralStatus::default()
        };
        NeuralLane {
            options,
            inner: Mutex::new(Inner {
                phase: Phase::Starting,
                queue: VecDeque::new(),
                running: None,
                overtime: false,
                interrupter: None,
                worker: None,
                interest: false,
                look: false,
                lost: false,
                interrupted: None,
                status,
            }),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
        }
    }

    /// See [`NeuralOptions::shown_after`].
    pub(crate) fn shown_after(&self) -> Duration {
        self.options.shown_after
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Whether updates can be expected from this lane, now or once it has
    /// recovered.
    pub(crate) fn is_available(&self) -> bool {
        !lock(&self.inner).phase.state().is_off()
    }

    /// The lane's state, for a status request. Also the moment an inference
    /// process that died while idle is noticed, and the moment a model that
    /// was installed since is: whoever installs one asks for the status
    /// next.
    pub(crate) fn status(&self) -> NeuralStatus {
        let mut inner = lock(&self.inner);
        if matches!(inner.phase, Phase::Ready | Phase::Paused(_))
            && inner.running.is_none()
            && inner.worker.as_mut().is_some_and(Worker::has_exited)
        {
            inner.lost = true;
            inner.phase = Phase::Restarting;
            self.wake.notify_all();
        }
        if matches!(
            inner.phase,
            Phase::Off(NeuralState::NoModel | NeuralState::WrongModel)
        ) && !inner.look
        {
            inner.look = true;
            self.wake.notify_all();
        }
        let mut status = inner.status.clone();
        status.state = inner.phase.state();
        status.worker_pid = inner.worker.as_ref().map_or(0, Worker::pid);
        if !matches!(inner.phase, Phase::Ready | Phase::Paused(_)) {
            status.restrictions = 0;
        }
        status
    }

    /// Whether the lane can verify right now, so that a live composition
    /// should wait for it.
    pub(crate) fn is_ready(&self) -> bool {
        match lock(&self.inner).phase {
            Phase::Ready => true,
            Phase::Paused(until) => Instant::now() >= until,
            _ => false,
        }
    }

    /// Called by a connection whose state changed: whatever is being done
    /// for its previous state is abandoned, and `request`, if there is one,
    /// takes its place in the queue.
    ///
    /// A request of a live composition ([`NeuralRequest::live`]) for the
    /// same `generation` only replaces what waits: the verification that
    /// runs is finished and its result used as far as it still applies,
    /// unless the request says to interrupt it.
    pub(crate) fn submit(
        &self,
        shared: &Shared,
        conn: &Arc<Conn>,
        generation: u64,
        request: Option<NeuralRequest>,
    ) {
        let mut resumed = false;
        {
            let mut inner = lock(&self.inner);
            let interrupt = request
                .as_ref()
                .and_then(|request| request.live.as_ref())
                .is_some_and(|order| order.interrupt);
            if let Some((id, running)) = inner.running
                && id == conn.id
                && (running != generation || interrupt)
            {
                inner.interrupt();
            }
            inner.queue.retain(|job| job.conn.id != conn.id);
            let Some(request) = request else {
                return;
            };
            match inner.phase {
                Phase::Ready => {}
                Phase::Paused(until) if Instant::now() >= until => {
                    inner.phase = Phase::Ready;
                    resumed = true;
                }
                Phase::Restarting | Phase::Off(NeuralState::NoModel | NeuralState::WrongModel) => {
                    if !inner.interest {
                        inner.interest = true;
                        self.wake.notify_all();
                    }
                    return;
                }
                Phase::Starting | Phase::Paused(_) | Phase::Off(_) => return,
            }
            // Whoever waits for the lane does not wait for overtime.
            if inner.overtime {
                inner.interrupt();
            }
            inner.queue.push_back(Job {
                since: Instant::now(),
                conn: Arc::clone(conn),
                generation,
                request,
            });
            self.wake.notify_all();
        }
        if resumed {
            shared.emit(&Event::NeuralResumed);
        }
    }

    /// Called when a connection ends.
    pub(crate) fn forget(&self, conn: u64) {
        let mut inner = lock(&self.inner);
        if inner.running.is_some_and(|(id, _)| id == conn) {
            inner.interrupt();
        }
        inner.queue.retain(|job| job.conn.id != conn);
    }

    /// Called when the user has taken the conversion of connection `conn`
    /// in hand: a frontend changes nothing by itself any more, so a
    /// verification in overtime works for nobody.
    pub(crate) fn no_more(&self, conn: u64) {
        let mut inner = lock(&self.inner);
        if inner.overtime && inner.running.is_some_and(|(id, _)| id == conn) {
            inner.interrupt();
        }
    }

    /// The running verification has used up its time: whether it may go on.
    /// Not if someone waits for the lane, or has told it to stop.
    fn enter_overtime(&self) -> bool {
        let mut inner = lock(&self.inner);
        inner.overtime = inner.queue.is_empty()
            && inner.interrupted.is_none()
            && inner.phase == Phase::Ready
            && !self.stopped();
        inner.overtime
    }

    /// Ends the lane: the thread returns, the inference process is killed.
    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let mut inner = lock(&self.inner);
        inner.queue.clear();
        if let Some(interrupter) = &inner.interrupter {
            interrupter.interrupt();
        }
        if let Some(worker) = inner.worker.as_mut() {
            // Whatever the thread is waiting for from it ends now.
            worker.kill();
        }
        self.wake.notify_all();
    }

    /// The first pass of a verification did not end in the time a
    /// verification has. Returns how long the lane rests now, if it does.
    fn ran_out(&self, patience: &mut Patience) -> Option<Duration> {
        let mut inner = lock(&self.inner);
        inner.status.timeouts = inner.status.timeouts.saturating_add(1);
        patience.slow += 1;
        patience.rest(&mut inner)
    }

    fn enter(&self, phase: Phase) {
        lock(&self.inner).phase = phase;
    }

    /// Lets go of the inference process and of everything that was queued
    /// for it.
    fn retire(&self) {
        let worker = {
            let mut inner = lock(&self.inner);
            // A reading that was waiting for this process is as good as a
            // key pressed after it failed: someone is typing.
            inner.interest |= !inner.queue.is_empty();
            inner.queue.clear();
            inner.running = None;
            inner.overtime = false;
            inner.interrupter = None;
            inner.interrupted = None;
            inner.lost = false;
            inner.look = false;
            inner.worker.take()
        };
        // Killed and waited for outside the lock.
        drop(worker);
    }

    /// Waits for the next job. The interrupter is reset under the lock that
    /// decides which job an interrupt is meant for.
    fn next_job(&self) -> Next {
        let mut inner = lock(&self.inner);
        loop {
            if self.stopped() {
                return Next::Stop;
            }
            if inner.lost {
                return Next::Lost;
            }
            if let Some(job) = inner.queue.pop_front() {
                inner.running = Some((job.conn.id, job.generation));
                inner.overtime = false;
                inner.interrupted = None;
                if let Some(interrupter) = &inner.interrupter {
                    interrupter.reset();
                }
                return Next::Job(job);
            }
            inner = self
                .wake
                .wait(inner)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Waits `delay`, and then, if `lazily`, until someone types. False if
    /// the host stopped meanwhile.
    fn wait_before_restart(&self, delay: Duration, lazily: bool) -> bool {
        let deadline = Instant::now() + delay;
        let mut inner = lock(&self.inner);
        loop {
            if self.stopped() {
                return false;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            inner = self
                .wake
                .wait_timeout(inner, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        if lazily {
            while !inner.interest {
                if self.stopped() {
                    return false;
                }
                inner = self
                    .wake
                    .wait(inner)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
        !self.stopped()
    }

    /// Waits until trying again may help. False if the host stopped
    /// meanwhile, or if nothing but a restart of the host will help.
    fn wait_while_off(&self, state: NeuralState) -> bool {
        let interval = match state {
            NeuralState::NoModel | NeuralState::WrongModel => self.options.recheck,
            _ => {
                let mut inner = lock(&self.inner);
                while !self.stopped() {
                    inner = self
                        .wake
                        .wait(inner)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
                return false;
            }
        };
        let seen = signature(&self.options.model);
        let mut checked = Instant::now();
        let mut inner = lock(&self.inner);
        loop {
            while !inner.interest && !inner.look {
                if self.stopped() {
                    return false;
                }
                inner = self
                    .wake
                    .wait(inner)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            if self.stopped() {
                return false;
            }
            // Keys are many: for them the file is looked at once in a
            // while. A status request is one, and gets its answer.
            let asked = std::mem::take(&mut inner.look);
            inner.interest = false;
            if !asked && checked.elapsed() < interval {
                continue;
            }
            checked = Instant::now();
            if signature(&self.options.model) != seen {
                return true;
            }
        }
    }

    /// Starts an inference process with `args` and the model `file`: this
    /// host's child, or (macOS) the bundle's service, which launchd starts.
    fn start(
        &self,
        shared: &Shared,
        args: &[OsString],
        file: File,
    ) -> Result<(Worker, Connection), End> {
        let failed = End::Fault {
            reason: "the inference process could not be started",
            served: false,
        };
        #[cfg(target_os = "macos")]
        if let Some(service) = &self.options.service {
            // A bundle that pins no build of the program, or a service that
            // is not that build: a broken installation, which trying again
            // does not mend.
            let Some(code) = &service.code else {
                shared.emit(&Event::NeuralServiceUnused {
                    reason: format!(
                        "the bundle's Info.plist names no hash of its code ({INFER_CODE_KEY})"
                    ),
                });
                return Err(End::Off(NeuralState::NoRuntime));
            };
            let service = worker::Service {
                name: tsubame_ipc::transport::signing::INFER_ID.to_string(),
                requirement: tsubame_ipc::transport::signing::infer_requirement(Some(code)),
            };
            return match Worker::start_service(&service, args, file, self.options.start_timeout) {
                Ok(started) => Ok(started),
                Err(error) => {
                    shared.emit(&Event::NeuralServiceUnused {
                        reason: error.to_string(),
                    });
                    if error.kind() == std::io::ErrorKind::PermissionDenied {
                        Err(End::Off(NeuralState::NoRuntime))
                    } else {
                        Err(failed)
                    }
                }
            };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = shared;
        match Worker::spawn(&self.options.program, args, Some(file)) {
            Ok(started) => Ok(started),
            // This system will not confine the process (Windows: no
            // AppContainer). Trying again does not help, and nothing is
            // started without it.
            Err(error) if worker::unconfinable(&error).is_some() => {
                Err(End::Off(NeuralState::NoSandbox))
            }
            Err(_) => Err(failed),
        }
    }

    /// Starts an inference process and verifies with it for as long as it
    /// lasts.
    fn session(&self, shared: &Shared) -> End {
        {
            let mut inner = lock(&self.inner);
            inner.phase = Phase::Starting;
            // Whoever was waiting for a process is being served.
            inner.interest = false;
        }
        shared.emit(&Event::NeuralStarting);
        let started = Instant::now();
        if !self.options.program.is_file() {
            return End::Off(NeuralState::NoRuntime);
        }
        let Ok(file) = File::open(&self.options.model) else {
            return End::Off(NeuralState::NoModel);
        };
        let mut args = self.options.program_args.clone();
        if self.options.allow_unconfined {
            args.push(OsString::from(ALLOW_UNCONFINED));
        }
        args.extend([
            OsString::from("--model"),
            OsString::from(&self.options.model_name),
            OsString::from("--threads"),
            OsString::from(self.options.threads.to_string()),
        ]);
        let channel = match self.start(shared, &args, file) {
            Ok((worker, channel)) => {
                let mut inner = lock(&self.inner);
                inner.status.starts = inner.status.starts.saturating_add(1);
                inner.worker = Some(worker);
                channel
            }
            Err(end) => return end,
        };
        if self.stopped() {
            return End::Stop;
        }

        let mut scorer = RemoteScorer::new(channel, self.options.remote);
        let ready = match scorer.handshake(self.options.start_timeout) {
            Ok(ready) => ready,
            Err(_) if self.stopped() => return End::Stop,
            Err(StartError::Failed(reason)) => {
                return End::Off(match reason {
                    StartFailure::WrongHash => NeuralState::WrongModel,
                    StartFailure::ModelUnreadable => NeuralState::NoModel,
                    StartFailure::NoRuntime => NeuralState::NoRuntime,
                    StartFailure::Sandbox => NeuralState::NoSandbox,
                    StartFailure::Processor => NeuralState::OldProcessor,
                    StartFailure::Usage | StartFailure::Backend => NeuralState::Failed,
                });
            }
            // Another build's inference program.
            Err(StartError::Version(_)) => return End::Off(NeuralState::NoRuntime),
            Err(StartError::TimedOut) => {
                return End::Fault {
                    reason: "the inference process did not start in time",
                    served: false,
                };
            }
            Err(StartError::Fault(fault)) => {
                return End::Fault {
                    reason: fault.as_str(),
                    served: false,
                };
            }
        };
        // The process refuses to go on without these unless this host told
        // it that it may; one that claims less all the same was not built
        // from this source, and is not used. The claim is the process's own
        // word: it is not checked here.
        let required = worker::restriction::REQUIRED;
        if ready.restrictions & required != required && !self.options.allow_unconfined {
            return End::Off(NeuralState::NoSandbox);
        }
        let start = started.elapsed();
        {
            let mut inner = lock(&self.inner);
            let status = &mut inner.status;
            status.restrictions = ready.restrictions;
            status.threads = ready.threads;
            status.start_millis = millis(start);
            status.hash_millis = ready.hash_millis;
            status.load_millis = ready.load_millis;
            status.warm_micros = ready.warm_micros;
            status.model.clone_from(&ready.model);
            status.runtime.clone_from(&ready.runtime);
        }
        // One pass over a long sentence that does not fit the time a
        // verification gets: this machine is busy (signing in is the
        // busiest moment) or too slow for the model. Which, only trying
        // tells; the process is kept, and the lane starts with a rest.
        let warm = Duration::from_micros(u64::from(ready.warm_micros));
        let slow_start = self.options.budget.is_some_and(|budget| warm > budget);
        // The model is usually ready before the dictionary is: the
        // dictionary lane does not wait for this thread, this thread waits
        // for it.
        let Some(dictionary) = shared.dictionary_when_warm() else {
            return if self.stopped() || shared.is_stopping() {
                End::Stop
            } else {
                End::Off(NeuralState::Off)
            };
        };

        // A verification is given its time by the verifier's own time
        // budget: no pass is started after it. That cannot end a pass
        // that is running, and on a machine busy with something else one
        // pass can take many times its usual time; so the answer that is
        // in flight is abandoned when the whole allowance is used up (the
        // scorer's deadline, set around each request below). The budget
        // is the smaller part of the allowance so that a pass started
        // just inside it has a chance to finish.
        let mut options = self.options.verify.clone();
        if let Some(budget) = self.options.budget {
            options.time_budget = Some(budget * 3 / 5);
        }
        let interrupter = scorer.interrupter();
        let mut verifier = Verifier::new(Arc::clone(&dictionary), scorer, options);
        // The lane's lattice: the same dictionary and the same user data as
        // every connection's. It never commits, so it never learns.
        let user = shared.store().map(|store| Arc::clone(&store.user));
        let new_session = || match &user {
            Some(user) => Session::with_user_data(Arc::clone(user)),
            None => Session::new(Arc::clone(&dictionary)),
        };
        let mut session = new_session();
        // For a reading that is verified a second time, from nothing.
        let mut afresh = new_session();
        // The user data the verifier's carried result was made with.
        let user_generation = || user.as_ref().map_or(0, |user| user.generation());
        // A search for a text with digits in it is offered the numbers the
        // reading spells, by the session (`tsubame_core::rewrite`); not if
        // the options ask for results made of dictionary words only. This
        // is what `Verifier::verify` does with its own session.
        if !verifier.options().admission.numbers {
            session.set_rewriter(tsubame_core::Rewriter::off());
            afresh.set_rewriter(tsubame_core::Rewriter::off());
        }
        let mut patience = Patience::new(&self.options);
        let mut paused = None;
        {
            let mut inner = lock(&self.inner);
            inner.interrupter = Some(interrupter);
            inner.phase = Phase::Ready;
            if slow_start {
                patience.on_trial = true;
                paused = patience.rest(&mut inner);
            }
        }
        shared.emit(&Event::NeuralReady {
            threads: ready.threads,
            restrictions: ready.restrictions,
            start_millis: millis(start),
            hash_millis: ready.hash_millis,
            load_millis: ready.load_millis,
            warm_micros: ready.warm_micros,
        });
        if let Some(pause) = paused {
            shared.emit(&Event::NeuralPaused {
                millis: u64::from(millis(pause)),
            });
        }

        let mut served = false;
        let mut last_conn = None;
        let mut last_generation = user_generation();
        loop {
            let job = match self.next_job() {
                Next::Job(job) => job,
                Next::Stop => return End::Stop,
                Next::Lost => {
                    return End::Fault {
                        reason: Fault::Closed.as_str(),
                        served,
                    };
                }
            };
            let generation = user_generation();
            let live = job.request.live;
            if last_conn != Some(job.conn.id)
                || session.position() != job.request.position
                || generation != last_generation
            {
                // What was confirmed for one composition says nothing
                // about another's, and the words added to one are not
                // words of another. Nor does what was confirmed with other
                // user data hold with this: a lesson the user forgot in
                // the settings, or a word they added, while the
                // composition was open.
                verifier.reset();
                session.set_reading("");
                last_conn = Some(job.conn.id);
                last_generation = generation;
            }
            let request = match &live {
                // The policy's revision, what it has locked and its budget.
                Some(order) => VerifyRequest {
                    revision: order.revision,
                    left_context: job.request.position.left_context().to_string(),
                    reading: job.request.reading,
                    locked: order.locked.clone(),
                    time_budget: order.budget,
                    doubts: order.doubts,
                },
                // Nothing is locked and the request brings no budget of its
                // own; the verifier's budget applies.
                None => VerifyRequest {
                    revision: job.generation,
                    left_context: job.request.position.left_context().to_string(),
                    reading: job.request.reading,
                    ..VerifyRequest::default()
                },
            };
            let began = Instant::now();
            verifier
                .scorer_mut()
                .set_deadline(self.options.budget.map(|budget| began + budget));
            let mut answer = Answer {
                shared,
                conn: &job.conn,
                generation: job.generation,
                reading: &request.reading,
                first: None,
            };
            // How the time that a verification has was used, once it is over
            // or the verification is: nothing that follows in overtime
            // counts for the lane's rests.
            let mut judged = None;
            let mut judge = |status: &Status| {
                *judged.get_or_insert_with(|| match status {
                    Status::Agreed | Status::Unresolved | Status::LimitReached => {
                        served = true;
                        patience = Patience::new(&self.options);
                        None
                    }
                    Status::TimedOut => self.ran_out(&mut patience),
                    Status::Cancelled | Status::Skipped | Status::Failed(_) => None,
                })
            };
            let until = job.since + self.options.overtime;
            // Private mode, and other user data than the result is made
            // with, end overtime. (What else ends it, a changed reading or
            // place, a closed connection, is the connection's to know.)
            let unwanted = || shared.private_mode() || user_generation() != generation;
            // Whether there is overtime for this verification, now that its
            // time is over. A live composition has none: its display policy
            // asks again.
            let overtime = |paused: Option<Duration>| {
                live.is_none()
                    && paused.is_none()
                    && Instant::now() < until
                    && !unwanted()
                    && job.conn.takes_updates(job.generation)
                    && self.enter_overtime()
            };
            // Words that an earlier verification added are part of the
            // lattice it is done on.
            let mut extended = false;
            let first = catch_unwind(AssertUnwindSafe(|| {
                session.set_position(&job.request.position);
                session.set_reading(&request.reading);
                extended = !session.added_words().is_empty();
                let mut lattice = LaneLattice {
                    session: &mut session,
                    conn: &job.conn,
                    generation: job.generation,
                    unwanted: &unwanted,
                    overtime: false,
                };
                verifier.verify_on_or_ask(&mut lattice, &request, |lattice, so_far| {
                    let paused = judge(&so_far.status);
                    // It is done again from the start below.
                    if so_far.carried || extended || !overtime(paused) {
                        return None;
                    }
                    lattice.overtime = true;
                    if so_far.status == Status::LimitReached
                        && let Some(candidate) = so_far.candidate.clone()
                    {
                        let added = lattice.session.added_words();
                        answer.so_far(Found { candidate, added });
                    }
                    Some(MoreTime {
                        budget: until.saturating_duration_since(began),
                        deadline: Some(until),
                    })
                })
            }));
            let mut verified = first.map(|verified| {
                let found = verified.candidate.clone().map(|candidate| Found {
                    candidate,
                    added: session.added_words(),
                });
                (verified, found)
            });
            // Earlier readings had a say in this result, and which of them
            // were verified depends on how fast the user typed. So the
            // reading is verified once more, from nothing.
            if let Ok((first, found)) = &mut verified
                && (first.carried || extended)
                && matches!(
                    first.status,
                    Status::Agreed | Status::Unresolved | Status::LimitReached | Status::TimedOut
                )
                && overtime(judge(&first.status))
            {
                if first.status != Status::TimedOut
                    && let Some(found) = found.take()
                {
                    answer.so_far(found);
                }
                verifier.scorer_mut().set_deadline(Some(until));
                let request = VerifyRequest {
                    time_budget: Some(until.saturating_duration_since(Instant::now())),
                    ..request.clone()
                };
                let second = catch_unwind(AssertUnwindSafe(|| {
                    afresh.set_position(&job.request.position);
                    afresh.set_reading("");
                    afresh.set_reading(&request.reading);
                    let mut lattice = LaneLattice {
                        session: &mut afresh,
                        conn: &job.conn,
                        generation: job.generation,
                        unwanted: &unwanted,
                        overtime: true,
                    };
                    verifier.verify_afresh_on(&mut lattice, &request)
                }));
                verified = second.map(|second| {
                    let found = second.candidate.clone().map(|candidate| Found {
                        candidate,
                        added: afresh.added_words(),
                    });
                    (second, found)
                });
                // The next key goes on from there.
                if let Ok((second, _)) = &verified
                    && verifier.is_done(second)
                {
                    std::mem::swap(&mut session, &mut afresh);
                }
            }
            verifier.scorer_mut().set_deadline(None);
            let took = micros(began.elapsed());
            {
                let mut inner = lock(&self.inner);
                inner.running = None;
                inner.overtime = false;
                let stopping = inner.interrupted.take().map(|at| micros(at.elapsed()));
                let status = &mut inner.status;
                status.longest_micros = status.longest_micros.max(took);
                if let Some(stopping) = stopping {
                    status.cancel_micros = status.cancel_micros.max(stopping);
                }
            }
            let Ok((verified, found)) = verified else {
                return End::Fault {
                    reason: "the verification loop failed",
                    served,
                };
            };

            let paused = judge(&verified.status);
            match verified.status {
                // A result the connection has is replaced by the last one only,
                // not by another half of the way.
                Status::Agreed | Status::Unresolved | Status::LimitReached
                    if answer.first.is_none() || verifier.is_done(&verified) =>
                {
                    served = true;
                    let delivered = if live.is_some() {
                        job.conn.deliver_live(shared, job.generation, &verified)
                    } else {
                        found.is_some_and(|found| answer.last(&found))
                    };
                    let mut inner = lock(&self.inner);
                    inner.status.last_micros = took;
                    inner.count(delivered, verified.changed());
                }
                status => {
                    if let Some(first) = answer.settle() {
                        let changed = first.candidate.text != verified.draft;
                        lock(&self.inner).count(true, changed);
                    } else if status == Status::Cancelled {
                        lock(&self.inner).count(false, false);
                    }
                }
            }
            if let Some(pause) = paused {
                shared.emit(&Event::NeuralPaused {
                    millis: u64::from(millis(pause)),
                });
            }
            if let Some(fault) = verifier.scorer().fault() {
                return End::Fault {
                    reason: fault.as_str(),
                    served,
                };
            }
        }
    }
}

/// Body of the neural lane's thread.
pub(crate) fn run(shared: &Shared) {
    let Some(lane) = &shared.neural else {
        return;
    };
    let mut delay = lane.options.restart_delay;
    let mut failures = 0u32;
    while !lane.stopped() {
        let end = lane.session(shared);
        lane.retire();
        if lane.stopped() {
            // Whatever the process did at the end, it did because the host
            // is stopping.
            break;
        }
        match end {
            End::Stop => break,
            End::Off(state) => {
                lane.enter(Phase::Off(state));
                shared.emit(&Event::NeuralOff { state });
                failures = 0;
                delay = lane.options.restart_delay;
                if !lane.wait_while_off(state) {
                    break;
                }
            }
            End::Fault { reason, served } => {
                if served {
                    failures = 0;
                    delay = lane.options.restart_delay;
                }
                failures += 1;
                let faults = {
                    let mut inner = lock(&lane.inner);
                    inner.status.faults = inner.status.faults.saturating_add(1);
                    inner.status.faults
                };
                if failures > lane.options.max_failed_starts {
                    lane.enter(Phase::Off(NeuralState::Failed));
                    shared.emit(&Event::NeuralOff {
                        state: NeuralState::Failed,
                    });
                    lane.wait_while_off(NeuralState::Failed);
                    break;
                }
                lane.enter(Phase::Restarting);
                shared.emit(&Event::NeuralStopped {
                    reason,
                    faults,
                    retry_millis: u64::from(millis(delay)),
                });
                // The first replacement is made at once, so that it is
                // ready when the user types on. Later ones wait for a key:
                // a process that keeps failing is not restarted for nobody.
                if !lane.wait_before_restart(delay, failures > 1) {
                    break;
                }
                delay = (delay * 2).min(lane.options.max_restart_delay);
            }
        }
    }
    lane.retire();
}
