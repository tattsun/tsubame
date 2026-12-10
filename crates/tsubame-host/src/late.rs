//! Late updates: better candidates for a reading the host has already
//! answered.
//!
//! The dictionary lane answers a keystroke in microseconds. A slower source,
//! which will be the neural verification lane, can look at the same reading
//! afterwards and, tens of milliseconds later, have a better answer. This
//! module is the seam between such a source and the protocol:
//!
//! * the host hands the source a [`LateJob`]: a snapshot of the reading, the
//!   left context and the draft the frontend was sent, tagged with the
//!   revision of the composition;
//! * the source may re-search the connection's lattice under a prefix
//!   constraint ([`LateJob::search`], which is
//!   `Session::candidates_with_prefix` in the core) as often as it needs;
//! * what it publishes ([`LateJob::publish`]) is pushed to the frontend as
//!   an `Update` for that revision.
//!
//! Everything checks staleness: once the user has typed on, the revision no
//! longer matches, `search` and `publish` do nothing and return `None` /
//! `false`, and a job still waiting in the queue is replaced by the newer
//! one for the same connection. The frontend's client drops whatever still
//! slips through. A source should poll [`LateJob::is_stale`] between
//! expensive steps and stop early.
//!
//! Jobs run one at a time on one worker thread (a local model is a single
//! shared resource). There is at most one queued job per connection, so the
//! queue cannot grow beyond the number of connections.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use tsubame_core::Candidate;
use tsubame_ipc::proto::codec::{UPDATE_OVERHEAD, fit_candidates};
use tsubame_ipc::proto::{PUSH_SEQ, Reply, Update, UpdateSource, Want};

use crate::conn::{Conn, to_wire};
use crate::event::Event;
use crate::{Shared, lock};

/// A source of late updates.
pub trait LateSource: Send + Sync + 'static {
    /// How updates from this source are labelled on the wire.
    fn kind(&self) -> UpdateSource;

    /// Looks at one reading and publishes better candidates if it has any.
    ///
    /// Called on the host's late-update thread, never on a thread that
    /// answers keystrokes. May take as long as it needs, but should return
    /// soon after [`LateJob::is_stale`] turns true.
    fn refine(&self, job: &mut LateJob<'_>);
}

/// One reading for a [`LateSource`] to improve.
pub struct LateJob<'a> {
    shared: &'a Shared,
    spec: &'a JobSpec,
    kind: UpdateSource,
}

impl std::fmt::Debug for LateJob<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LateJob")
            .field("revision", &self.spec.revision)
            .finish_non_exhaustive()
    }
}

impl LateJob<'_> {
    /// The reading, in hiragana.
    pub fn reading(&self) -> &str {
        &self.spec.reading
    }

    /// The text before the cursor.
    pub fn left_context(&self) -> &str {
        &self.spec.left_context
    }

    /// What the dictionary lane answered: the candidates sent to the
    /// frontend for this reading, best first. May be empty if the frontend
    /// asked for none.
    pub fn draft(&self) -> &[Candidate] {
        &self.spec.draft
    }

    /// How many candidates the frontend wants in an update.
    pub fn wanted(&self) -> usize {
        usize::from(self.spec.want.candidates)
    }

    /// True once the composition has moved on (or the frontend is gone), so
    /// that nothing this job produces will be used.
    pub fn is_stale(&self) -> bool {
        self.spec.conn.is_stale(self.spec.revision)
    }

    /// Searches the reading again for candidates whose text starts with
    /// `prefix` (all candidates if it is empty). Returns `None` if the job is
    /// stale; an empty list if the dictionary cannot produce the prefix.
    pub fn search(&mut self, prefix: &str, n: usize) -> Option<Vec<Candidate>> {
        self.spec.conn.search(self.spec.revision, prefix, n)
    }

    /// Pushes `candidates` to the frontend as the new candidates for this
    /// reading. `last` tells the frontend that no further update follows.
    /// Returns false, sending nothing, if the job is stale.
    pub fn publish(&mut self, candidates: Vec<Candidate>, last: bool) -> bool {
        if self.is_stale() {
            return false;
        }
        let mut candidates: Vec<_> = candidates
            .into_iter()
            .take(self.wanted())
            .map(|c| to_wire(c, self.spec.want.segments))
            .collect();
        let truncated = fit_candidates(&mut candidates, UPDATE_OVERHEAD);
        let update = Reply::Update(Update {
            revision: self.spec.revision,
            source: self.kind,
            candidates,
            truncated,
            last,
        });
        // Checked again as late as possible; the frontend's client makes the
        // final decision, because the two can still cross on the wire.
        if self.is_stale() {
            return false;
        }
        self.spec
            .conn
            .send(PUSH_SEQ, &update, self.shared.timeouts.push)
    }
}

/// A snapshot of a composition, queued for the late-update thread.
pub(crate) struct JobSpec {
    pub conn: Arc<Conn>,
    pub revision: u32,
    pub reading: String,
    pub left_context: String,
    pub draft: Vec<Candidate>,
    pub want: Want,
}

/// The queue and worker state of the late-update thread.
pub(crate) struct LateLane {
    pub source: Arc<dyn LateSource>,
    queue: Mutex<VecDeque<JobSpec>>,
    wake: Condvar,
    stop: AtomicBool,
}

impl LateLane {
    pub(crate) fn new(source: Arc<dyn LateSource>) -> Self {
        LateLane {
            source,
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
        }
    }

    /// Queues `job`, replacing any job still waiting for the same
    /// connection.
    pub(crate) fn schedule(&self, job: JobSpec) {
        let mut queue = lock(&self.queue);
        queue.retain(|queued| !Arc::ptr_eq(&queued.conn, &job.conn));
        queue.push_back(job);
        drop(queue);
        self.wake.notify_one();
    }

    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        lock(&self.queue).clear();
        self.wake.notify_all();
    }

    fn next(&self) -> Option<JobSpec> {
        let mut queue = lock(&self.queue);
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return None;
            }
            if let Some(job) = queue.pop_front() {
                return Some(job);
            }
            queue = self
                .wake
                .wait(queue)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

/// Body of the late-update thread.
pub(crate) fn run(shared: &Shared) {
    let Some(lane) = &shared.late else {
        return;
    };
    while let Some(spec) = lane.next() {
        if spec.conn.is_stale(spec.revision) {
            continue;
        }
        let mut job = LateJob {
            shared,
            spec: &spec,
            kind: lane.source.kind(),
        };
        // A panic in the source must not take the thread, and with it every
        // later update, down.
        if catch_unwind(AssertUnwindSafe(|| lane.source.refine(&mut job))).is_err() {
            shared.emit(&Event::LateSourcePanicked);
        }
    }
}

/// A stand-in for the neural lane, for tests and for developing frontends
/// before the real one exists.
///
/// After `delay` it searches the reading again under the constraint "start
/// like the dictionary lane's *second*-best candidate" and publishes the
/// result, so that the frontend visibly receives something different from
/// what it was first sent. This exercises the same path the real lane will
/// use: verify, constrain, re-search, push.
#[derive(Debug, Clone)]
pub struct StubLateSource {
    delay: Duration,
}

impl StubLateSource {
    /// A stub that publishes `delay` after the keystroke it reacts to.
    pub fn new(delay: Duration) -> Self {
        StubLateSource { delay }
    }
}

impl LateSource for StubLateSource {
    fn kind(&self) -> UpdateSource {
        UpdateSource::Stub
    }

    fn refine(&self, job: &mut LateJob<'_>) {
        // "Inference": sleep in short steps so that a stale job ends early.
        let deadline = Instant::now() + self.delay;
        loop {
            if job.is_stale() {
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(2)));
        }
        let Some(alternatives) = job.search("", 2) else {
            return;
        };
        let Some(preferred) = alternatives.get(1).or(alternatives.first()) else {
            return;
        };
        let prefix = preferred.text.clone();
        let wanted = job.wanted().max(1);
        if let Some(candidates) = job.search(&prefix, wanted) {
            job.publish(candidates, true);
        }
    }
}
