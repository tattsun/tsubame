//! The asynchronous lane: a worker thread that verifies in the background.
//!
//! The keystroke path calls [`Lane::submit`] and returns at once; it never
//! waits for the model. Only the newest request matters, so a request that
//! has not started is replaced by a newer one and a request that is running
//! is interrupted. Results come back on a channel, each tagged with the
//! revision it answers ([`Verified::revision`]); the receiver drops any
//! result whose revision is no longer the current one.
//!
//! Nothing here depends on the worker being a thread. The same three
//! messages (a request, "start over", a result) are what a worker *process*
//! would exchange with the engine host.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::scorer::{Canceller, Scorer};
use crate::verify::{Status, Verified, Verifier, VerifyRequest};

#[derive(Debug, Default)]
struct State {
    /// The newest request not yet started.
    pending: Option<VerifyRequest>,
    /// Forget the previous composition before the next request.
    reset: bool,
    /// The worker is inside `Verifier::verify`.
    busy: bool,
    shutdown: bool,
}

#[derive(Debug, Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic in the worker must not take the keystroke path with it.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A [`Verifier`] running on its own thread.
#[derive(Debug)]
pub struct Lane {
    shared: Arc<Shared>,
    canceller: Canceller,
    results: Receiver<Verified>,
    worker: Option<JoinHandle<()>>,
}

impl Lane {
    /// Moves `verifier` to a new thread.
    pub fn spawn<S: Scorer + Send + 'static>(verifier: Verifier<S>) -> std::io::Result<Lane> {
        let shared = Arc::new(Shared::default());
        let canceller = verifier.scorer().canceller();
        let (sender, results) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("tsubame-neural".to_string())
            .spawn({
                let shared = Arc::clone(&shared);
                let canceller = canceller.clone();
                move || work(verifier, &shared, &canceller, &sender)
            })?;
        Ok(Lane {
            shared,
            canceller,
            results,
            worker: Some(worker),
        })
    }

    /// Asks for `request` to be verified and returns immediately. Replaces a
    /// request that has not started and interrupts one that is running.
    pub fn submit(&self, request: VerifyRequest) {
        let mut state = self.shared.lock();
        state.pending = Some(request);
        if state.busy {
            self.canceller.cancel();
        }
        drop(state);
        self.shared.wake.notify_one();
    }

    /// Asks for `request` to be verified once the request that is running,
    /// if any, has finished. Replaces a request that has not started, like
    /// [`Lane::submit`], but interrupts nothing: the running request's
    /// result still arrives, for a reading that is no longer the newest.
    ///
    /// This is for a typist who is faster than the model. With `submit`
    /// every key throws away the work in progress and no result arrives
    /// until they pause; with `queue` a result arrives every so often and
    /// the display policy uses the part of it that still applies.
    pub fn queue(&self, request: VerifyRequest) {
        let mut state = self.shared.lock();
        state.pending = Some(request);
        drop(state);
        self.shared.wake.notify_one();
    }

    /// Starts a new composition: drops whatever is queued or running and
    /// forgets what earlier results established.
    pub fn reset(&self) {
        let mut state = self.shared.lock();
        state.pending = None;
        state.reset = true;
        if state.busy {
            self.canceller.cancel();
        }
        drop(state);
        self.shared.wake.notify_one();
    }

    /// A finished result, if one is waiting. The caller compares its
    /// revision with the current one.
    pub fn try_recv(&self) -> Option<Verified> {
        self.results.try_recv().ok()
    }

    /// Waits up to `timeout` for a result.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Verified> {
        self.results.recv_timeout(timeout).ok()
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        {
            let mut state = self.shared.lock();
            state.shutdown = true;
            state.pending = None;
            self.canceller.cancel();
        }
        self.shared.wake.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn work<S: Scorer>(
    mut verifier: Verifier<S>,
    shared: &Shared,
    canceller: &Canceller,
    results: &Sender<Verified>,
) {
    loop {
        let request = {
            let mut state = shared.lock();
            state.busy = false;
            loop {
                if state.shutdown {
                    return;
                }
                if state.reset {
                    state.reset = false;
                    verifier.reset();
                }
                if let Some(request) = state.pending.take() {
                    // Lowered under the same lock that `submit` raises it
                    // under, so a cancellation can only ever hit a request
                    // older than the one queued behind it.
                    canceller.reset();
                    state.busy = true;
                    break request;
                }
                state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        };
        let result = verifier.verify(&request);
        if result.status != Status::Cancelled && results.send(result).is_err() {
            return;
        }
    }
}
