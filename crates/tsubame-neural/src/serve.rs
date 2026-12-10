//! The inference process's side of [`crate::wire`]: takes questions from
//! the pipe, asks a [`Scorer`], writes the answers back.
//!
//! One thread reads the pipe and one runs the model, so that a `CANCEL` is
//! seen while the model is busy: the reading thread raises the scorer's
//! [`Canceller`](crate::Canceller), which stops the forward pass at its
//! next step. The host does not have to wait for a pass it no longer wants,
//! and the processor is not kept busy for an answer nobody will read.
//!
//! The process trusts the host (it was started by it and can do nothing the
//! host cannot), but decodes as strictly as the host does: anything that is
//! not a well-formed message ends the conversation.

use std::collections::VecDeque;
use std::io;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use crate::channel::Channel;
use crate::scorer::{ScoreError, Scorer};
use crate::wire::{
    self, ErrorCode, Frames, Ready, Reply, Request, StartFailure, WireError, encode_reply,
};

/// How long a reply may take to be accepted by the host before the process
/// gives up on it.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// Requests the host may have outstanding. It sends one at a time; this is
/// only a bound on memory.
const MAX_QUEUED: usize = 4;

/// Why [`serve`] returned.
#[derive(Debug)]
pub enum ServeEnd {
    /// The host closed the pipe (or is gone).
    Closed,
    /// The host sent something that is not a message.
    Violation(WireError),
    /// A reply could not be written.
    Io(io::Error),
}

fn send<C: Channel + ?Sized>(channel: &C, id: u32, reply: &Reply) -> io::Result<()> {
    let mut frame = Vec::new();
    encode_reply(id, reply, &mut frame)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    channel.send(&frame, SEND_TIMEOUT)
}

/// Tells the host that the model is loaded and what is in force.
pub fn announce<C: Channel + ?Sized>(channel: &C, ready: &Ready) -> io::Result<()> {
    send(channel, 0, &Reply::Ready(ready.clone()))
}

/// Tells the host why this process cannot serve. The process should exit
/// afterwards.
pub fn refuse<C: Channel + ?Sized>(channel: &C, reason: StartFailure) -> io::Result<()> {
    send(channel, 0, &Reply::Failed(reason))
}

#[derive(Default)]
struct State {
    queue: VecDeque<(u32, Request)>,
    /// Every request up to this id has been given up by the host.
    cancelled: u32,
    /// The request the scorer is working on.
    running: Option<u32>,
    end: Option<ServeEnd>,
}

/// Answers the host's requests with `scorer` until the pipe closes.
///
/// `closed` is called, on the reading thread, as soon as the pipe is seen
/// to have closed, which may be while the scorer is still busy; the program
/// uses it to make sure the process does not outlive its host.
pub fn serve<C: Channel + ?Sized, S: Scorer>(
    channel: &C,
    scorer: &mut S,
    closed: impl FnOnce() + Send,
) -> ServeEnd {
    let state = Mutex::new(State::default());
    let wake = Condvar::new();
    let canceller = scorer.canceller();
    let lock = || state.lock().unwrap_or_else(|e| e.into_inner());

    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut frames = Frames::new();
            let mut buffer = vec![0u8; 16 * 1024];
            let end = 'read: loop {
                match channel.recv(&mut buffer, None) {
                    Ok(0) => break ServeEnd::Closed,
                    Ok(n) => frames.extend(&buffer[..n]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break ServeEnd::Closed,
                }
                loop {
                    let message = match frames.next() {
                        Ok(Some(body)) => wire::decode_request(body),
                        Ok(None) => break,
                        Err(error) => break 'read ServeEnd::Violation(error),
                    };
                    let (id, request) = match message {
                        Ok(message) => message,
                        Err(error) => break 'read ServeEnd::Violation(error),
                    };
                    let mut state = lock();
                    match request {
                        Request::Cancel => {
                            state.cancelled = state.cancelled.max(id);
                            if state.running.is_some_and(|running| running <= id) {
                                canceller.cancel();
                            }
                        }
                        request => {
                            if state.queue.len() >= MAX_QUEUED {
                                break 'read ServeEnd::Violation(WireError::Invalid);
                            }
                            state.queue.push_back((id, request));
                            wake.notify_all();
                        }
                    }
                }
            };
            let mut state = lock();
            state.end.get_or_insert(end);
            // Whatever the model is doing is of no use to anyone now.
            canceller.cancel();
            drop(state);
            wake.notify_all();
            closed();
        });

        loop {
            let (id, request) = {
                let mut state = lock();
                loop {
                    if let Some(end) = state.end.take() {
                        // Leave a marker for the reading thread's
                        // `get_or_insert`, should it still be running.
                        state.end = Some(ServeEnd::Closed);
                        drop(state);
                        channel.close();
                        return end;
                    }
                    if let Some((id, request)) = state.queue.pop_front() {
                        if id <= state.cancelled {
                            break (id, None);
                        }
                        // Lowered under the lock, so that a CANCEL meant
                        // for an earlier request cannot hit this one.
                        canceller.reset();
                        state.running = Some(id);
                        break (id, Some(request));
                    }
                    state = wake.wait(state).unwrap_or_else(|e| e.into_inner());
                }
            };
            let reply = match request {
                None => Reply::Error(ErrorCode::Cancelled),
                Some(Request::Score(request)) => match scorer.score(&request) {
                    Ok(score) => Reply::Scored(score),
                    Err(error) => Reply::Error(ErrorCode::from(&error)),
                },
                Some(Request::Complete(request)) => match scorer.complete(&request) {
                    Ok(completion) => Reply::Completed(completion),
                    Err(error) => Reply::Error(ErrorCode::from(&error)),
                },
                Some(Request::Cancel) => unreachable!("never queued"),
            };
            lock().running = None;
            // An answer that does not fit the wire (it cannot, from a
            // scorer that keeps to the request) is reported as a failure.
            let sent = send(channel, id, &reply).or_else(|error| match error.kind() {
                io::ErrorKind::InvalidData => send(channel, id, &Reply::Error(ErrorCode::Backend)),
                _ => Err(error),
            });
            if let Err(error) = sent {
                lock().end.get_or_insert(ServeEnd::Io(error));
                channel.close();
            }
        }
    })
}

impl From<ErrorCode> for ScoreError {
    fn from(code: ErrorCode) -> Self {
        match code {
            ErrorCode::Cancelled => ScoreError::Cancelled,
            ErrorCode::TooLong => ScoreError::TooLong,
            ErrorCode::Backend => {
                ScoreError::Backend("the inference process reported a failure".to_string())
            }
        }
    }
}
