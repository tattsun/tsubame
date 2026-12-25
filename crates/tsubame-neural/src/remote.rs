//! The host's side of [`crate::wire`]: a [`Scorer`] whose model is in
//! another process.
//!
//! [`RemoteScorer`] sends each question down the pipe and waits for the
//! answer, and it is where the host's distrust of the inference process is
//! enforced:
//!
//! * **Time.** A call gives up at its deadline ([`Scorer::set_deadline`])
//!   or when it is interrupted ([`Interrupter`]). In both cases a `CANCEL`
//!   is sent, and the call returns when the process acknowledges it or a
//!   short grace period is over; a process that does not acknowledge it, or
//!   that never answers at all, is declared hung ([`Fault::Hung`]).
//! * **Content.** An answer must be a well-formed message for the request
//!   that is outstanding, and fit it: offsets inside the draft and on
//!   character boundaries, in order, with finite positive margins. Anything
//!   else is [`Fault::Protocol`].
//!
//! After a fault the scorer answers nothing more; its owner kills the
//! process and starts another. No fault can do more than end verification
//! for a while: the answers only choose among conversions of what was typed,
//! or add a word whose reading the host has derived itself
//! ([`crate::admit`]).

use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::channel::Channel;
use crate::scorer::{
    Canceller, CompleteRequest, Completion, Score, ScoreError, ScoreRequest, Scorer,
};
use crate::wire::{
    self, Frames, MAX_COMPLETION_CHARS, Ready, Reply, Request, StartFailure, WIRE_VERSION,
    encode_request,
};

/// How patient a [`RemoteScorer`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteOptions {
    /// For the process to take a request off the pipe.
    pub send: Duration,
    /// For the process to acknowledge a `CANCEL`. The model notices one
    /// between two steps of a forward pass, normally within milliseconds; a
    /// machine that is busy with something else needs longer.
    pub grace: Duration,
    /// For an answer when no deadline is set (benchmarks).
    pub ceiling: Duration,
}

impl Default for RemoteOptions {
    fn default() -> Self {
        RemoteOptions {
            send: Duration::from_secs(1),
            grace: Duration::from_secs(2),
            ceiling: Duration::from_secs(60),
        }
    }
}

/// Why a [`RemoteScorer`] stopped working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The pipe closed: the process exited, crashed or was killed.
    Closed,
    /// The process sent something that is not an answer to the question.
    Protocol,
    /// The process did not answer, or did not let go of a request it was
    /// told to give up.
    Hung,
}

impl Fault {
    /// A fixed description; nothing from the other process is in it.
    pub fn as_str(self) -> &'static str {
        match self {
            Fault::Closed => "the inference process is gone",
            Fault::Protocol => "the inference process sent an invalid answer",
            Fault::Hung => "the inference process does not answer",
        }
    }
}

/// Why the process did not become ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartError {
    /// It said why it cannot serve.
    Failed(StartFailure),
    /// It speaks another version of the wire protocol.
    Version(u16),
    /// It did not say anything in time.
    TimedOut,
    /// It broke off.
    Fault(Fault),
}

#[derive(Debug, Default)]
struct LinkState {
    /// The request that is waiting for its answer.
    in_flight: Option<u32>,
    /// The highest id a `CANCEL` has been sent for.
    cancelled: u32,
}

#[derive(Debug)]
struct Link<C: ?Sized> {
    flag: Canceller,
    state: Mutex<LinkState>,
    channel: C,
}

impl<C: Channel + ?Sized> Link<C> {
    /// Tells the process to give up request `id`, once.
    fn send_cancel(&self, state: &mut LinkState, id: u32) {
        if state.cancelled >= id {
            return;
        }
        state.cancelled = id;
        let mut frame = Vec::with_capacity(16);
        if encode_request(id, &Request::Cancel, &mut frame).is_ok() {
            // If this fails the pipe is broken, which the waiting call
            // finds out by itself.
            let _ = self.channel.send(&frame, Duration::from_millis(250));
        }
    }
}

/// Interrupts a [`RemoteScorer`] from another thread, promptly: the call
/// in progress is told to stop, and so is the other process.
#[derive(Debug)]
pub struct Interrupter<C: ?Sized>(Arc<Link<C>>);

impl<C: ?Sized> Clone for Interrupter<C> {
    fn clone(&self) -> Self {
        Interrupter(Arc::clone(&self.0))
    }
}

impl<C: Channel + ?Sized> Interrupter<C> {
    /// Makes the running call, and every call until [`Interrupter::reset`],
    /// return [`ScoreError::Cancelled`].
    pub fn interrupt(&self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        self.0.flag.cancel();
        if let Some(id) = state.in_flight {
            self.0.send_cancel(&mut state, id);
        }
    }

    /// Lets calls through again. The owner of the scorer does this before
    /// the next piece of work, under whatever lock decides which piece of
    /// work an interrupt is meant for.
    pub fn reset(&self) {
        let _state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        self.0.flag.reset();
    }
}

/// A [`Scorer`] that asks the inference process.
#[derive(Debug)]
pub struct RemoteScorer<C> {
    link: Arc<Link<C>>,
    options: RemoteOptions,
    frames: Frames,
    buffer: Vec<u8>,
    out: Vec<u8>,
    next_id: u32,
    deadline: Option<Instant>,
    fault: Option<Fault>,
    /// How long the last forward pass took, from sending the question to
    /// its answer, or at least took, if it ran out of time.
    last_pass: Option<Duration>,
}

/// How often a waiting call looks at the plain [`Canceller`] flag, for
/// owners that raise it without going through an [`Interrupter`].
const FLAG_POLL: Duration = Duration::from_millis(50);

impl<C: Channel> RemoteScorer<C> {
    /// A scorer over `channel`, whose other end is the inference process.
    pub fn new(channel: C, options: RemoteOptions) -> Self {
        RemoteScorer {
            link: Arc::new(Link {
                flag: Canceller::new(),
                state: Mutex::new(LinkState::default()),
                channel,
            }),
            options,
            frames: Frames::new(),
            buffer: vec![0u8; 16 * 1024],
            out: Vec::new(),
            next_id: 1,
            deadline: None,
            fault: None,
            last_pass: None,
        }
    }

    /// Waits for the process to say that its model is loaded.
    pub fn handshake(&mut self, timeout: Duration) -> Result<Ready, StartError> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.next_reply() {
                Ok(Some((0, Reply::Ready(ready)))) => {
                    return if ready.version == WIRE_VERSION {
                        Ok(ready)
                    } else {
                        self.fault = Some(Fault::Protocol);
                        Err(StartError::Version(ready.version))
                    };
                }
                Ok(Some((0, Reply::Failed(reason)))) => {
                    self.fault = Some(Fault::Closed);
                    return Err(StartError::Failed(reason));
                }
                Ok(Some(_)) => return Err(StartError::Fault(self.fail(Fault::Protocol))),
                Ok(None) => {}
                Err(fault) => return Err(StartError::Fault(fault)),
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.fault = Some(Fault::Hung);
                return Err(StartError::TimedOut);
            }
            if let Err(fault) = self.fill(left) {
                return Err(StartError::Fault(fault));
            }
        }
    }

    /// Why this scorer no longer works, if it does not.
    pub fn fault(&self) -> Option<Fault> {
        self.fault
    }

    /// A handle that interrupts this scorer from another thread.
    pub fn interrupter(&self) -> Interrupter<C> {
        Interrupter(Arc::clone(&self.link))
    }

    /// The pipe.
    pub fn channel(&self) -> &C {
        &self.link.channel
    }

    fn fail(&mut self, fault: Fault) -> Fault {
        *self.fault.get_or_insert(fault)
    }

    /// The next complete message that has arrived, if any.
    fn next_reply(&mut self) -> Result<Option<(u32, Reply)>, Fault> {
        let decoded = match self.frames.next() {
            Ok(Some(body)) => wire::decode_reply(body),
            Ok(None) => return Ok(None),
            Err(error) => Err(error),
        };
        match decoded {
            Ok(message) => Ok(Some(message)),
            Err(_) => Err(self.fail(Fault::Protocol)),
        }
    }

    /// Reads from the pipe for at most `wait`. Running out of time is not a
    /// fault.
    fn fill(&mut self, wait: Duration) -> Result<(), Fault> {
        match self.link.channel.recv(&mut self.buffer, Some(wait)) {
            Ok(0) => Err(self.fail(Fault::Closed)),
            Ok(n) => {
                self.frames.extend(&self.buffer[..n]);
                Ok(())
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(())
            }
            Err(_) => Err(self.fail(Fault::Closed)),
        }
    }

    fn broken(fault: Fault) -> ScoreError {
        ScoreError::Backend(fault.as_str().to_string())
    }

    /// Sends `request` and returns the answer to it.
    fn exchange(&mut self, request: &Request) -> Result<Reply, ScoreError> {
        if let Some(fault) = self.fault {
            return Err(Self::broken(fault));
        }
        if self.link.flag.is_cancelled() {
            return Err(ScoreError::Cancelled);
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(ScoreError::TimedOut);
        }
        if self.next_id == u32::MAX {
            // Ids only grow; a process that has answered four thousand
            // million questions is replaced by a new one.
            return Err(Self::broken(self.fail(Fault::Closed)));
        }
        let id = self.next_id;
        self.out.clear();
        if encode_request(id, request, &mut self.out).is_err() {
            return Err(ScoreError::TooLong);
        }
        self.next_id += 1;
        self.link
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight = Some(id);
        let outcome = self.await_reply(id);
        self.link
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight = None;
        outcome
    }

    fn await_reply(&mut self, id: u32) -> Result<Reply, ScoreError> {
        if self
            .link
            .channel
            .send(&self.out, self.options.send)
            .is_err()
        {
            return Err(Self::broken(self.fail(Fault::Closed)));
        }
        let started = Instant::now();
        // Why this call no longer wants its answer, and since when.
        let mut gave_up: Option<(ScoreError, Instant)> = None;
        loop {
            match self.next_reply() {
                Ok(Some((got, reply))) if got == id => {
                    return match gave_up {
                        Some((error, _)) => Err(error),
                        None => Ok(reply),
                    };
                }
                // One request at a time: any other id is not an answer.
                Ok(Some(_)) => return Err(Self::broken(self.fail(Fault::Protocol))),
                Ok(None) => {}
                Err(fault) => return Err(Self::broken(fault)),
            }
            let now = Instant::now();
            if gave_up.is_none() {
                let reason = if self.link.flag.is_cancelled() {
                    Some(ScoreError::Cancelled)
                } else if self.deadline.is_some_and(|deadline| now >= deadline) {
                    Some(ScoreError::TimedOut)
                } else {
                    None
                };
                if let Some(reason) = reason {
                    let mut state = self.link.state.lock().unwrap_or_else(|e| e.into_inner());
                    self.link.send_cancel(&mut state, id);
                    drop(state);
                    gave_up = Some((reason, now));
                }
            }
            let limit = match &gave_up {
                Some((_, since)) => *since + self.options.grace,
                None => started + self.options.ceiling,
            };
            if now >= limit {
                return Err(Self::broken(self.fail(Fault::Hung)));
            }
            let mut wait = limit - now;
            if gave_up.is_none() {
                wait = wait.min(FLAG_POLL);
                if let Some(deadline) = self.deadline {
                    wait = wait.min(deadline.saturating_duration_since(now));
                }
            }
            if let Err(fault) = self.fill(wait.max(Duration::from_millis(1))) {
                return Err(Self::broken(fault));
            }
        }
    }
}

/// Whether `score` can be an answer to `request`.
fn score_fits(request: &ScoreRequest, score: &Score) -> bool {
    let mut after = 0;
    for (index, disagreement) in score.disagreements.iter().enumerate() {
        let at = disagreement.at;
        if at > request.draft.len()
            || !request.draft.is_char_boundary(at)
            || (index > 0 && at <= after)
            || disagreement.proposal.is_empty()
            || !(disagreement.margin.is_finite() && disagreement.margin > 0.0)
        {
            return false;
        }
        after = at;
    }
    score.log_prob.is_finite()
}

fn completion_fits(request: &CompleteRequest, completion: &Completion) -> bool {
    completion.text.chars().count() <= request.max_chars.min(MAX_COMPLETION_CHARS)
}

impl<C: Channel> Scorer for RemoteScorer<C> {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        let began = Instant::now();
        let reply = self.exchange(&Request::Score(request.clone()));
        let took = began.elapsed();
        match &reply {
            Ok(Reply::Scored(_)) => self.last_pass = Some(took),
            // It would have taken longer than this.
            Err(ScoreError::TimedOut) => {
                self.last_pass = Some(self.last_pass.map_or(took, |last| last.max(took)));
            }
            _ => {}
        }
        match reply? {
            Reply::Scored(score) if score_fits(request, &score) => Ok(score),
            Reply::Error(code) => Err(code.into()),
            _ => Err(Self::broken(self.fail(Fault::Protocol))),
        }
    }

    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
        match self.exchange(&Request::Complete(request.clone()))? {
            Reply::Completed(completion) if completion_fits(request, &completion) => Ok(completion),
            Reply::Error(code) => Err(code.into()),
            _ => Err(Self::broken(self.fail(Fault::Protocol))),
        }
    }

    fn canceller(&self) -> Canceller {
        self.link.flag.clone()
    }

    fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
    }

    fn expected_pass(&self) -> Option<Duration> {
        self.last_pass
    }
}
