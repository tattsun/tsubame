//! The pipe between the engine host and the inference process, as much of
//! it as the two ends of [`crate::wire`] need.
//!
//! In the programs this is a [`tsubame_ipc::transport::Connection`] that
//! `tsubame_ipc::worker` set up: inherited, private to the two processes,
//! never a network socket. Tests use [`memory_pair`].

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use tsubame_ipc::transport::Connection;

/// A stream of bytes in both directions. One thread may read while others
/// write.
pub trait Channel: Send + Sync {
    /// Writes all of `bytes`, or fails (with [`io::ErrorKind::TimedOut`] if
    /// the other end does not take them in time).
    fn send(&self, bytes: &[u8], timeout: Duration) -> io::Result<()>;

    /// Reads at least one byte. `Ok(0)`: the other end is gone, or
    /// [`Channel::close`] was called. With a timeout, fails with
    /// [`io::ErrorKind::TimedOut`] if nothing arrives in time.
    fn recv(&self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize>;

    /// Ends the conversation and wakes a thread blocked in
    /// [`Channel::recv`].
    fn close(&self);
}

impl Channel for Connection {
    fn send(&self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
        self.write_all(bytes, timeout)
    }

    fn recv(&self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        self.read(buf, timeout)
    }

    fn close(&self) {
        self.shutdown();
    }
}

impl<C: Channel + ?Sized> Channel for Arc<C> {
    fn send(&self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
        (**self).send(bytes, timeout)
    }

    fn recv(&self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        (**self).recv(buf, timeout)
    }

    fn close(&self) {
        (**self).close();
    }
}

#[derive(Debug, Default)]
struct Pipe {
    state: Mutex<(VecDeque<u8>, bool)>,
    wake: Condvar,
}

impl Pipe {
    fn close(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).1 = true;
        self.wake.notify_all();
    }
}

/// One end of a [`memory_pair`].
#[derive(Debug)]
pub struct MemoryChannel {
    incoming: Arc<Pipe>,
    outgoing: Arc<Pipe>,
}

/// Two connected channels inside this process, for tests: what one end
/// sends, the other receives. Dropping or closing either end closes both
/// directions.
pub fn memory_pair() -> (MemoryChannel, MemoryChannel) {
    let (a, b) = (Arc::new(Pipe::default()), Arc::new(Pipe::default()));
    (
        MemoryChannel {
            incoming: Arc::clone(&a),
            outgoing: Arc::clone(&b),
        },
        MemoryChannel {
            incoming: b,
            outgoing: a,
        },
    )
}

impl Channel for MemoryChannel {
    fn send(&self, bytes: &[u8], _timeout: Duration) -> io::Result<()> {
        let mut state = self
            .outgoing
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if state.1 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        state.0.extend(bytes);
        drop(state);
        self.outgoing.wake.notify_all();
        Ok(())
    }

    fn recv(&self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        let mut state = self
            .incoming
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        loop {
            if !state.0.is_empty() {
                let n = buf.len().min(state.0.len());
                for (slot, byte) in buf.iter_mut().zip(state.0.drain(..n)) {
                    *slot = byte;
                }
                return Ok(n);
            }
            if state.1 {
                return Ok(0);
            }
            state = match deadline {
                None => self
                    .incoming
                    .wake
                    .wait(state)
                    .unwrap_or_else(|e| e.into_inner()),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    self.incoming
                        .wake
                        .wait_timeout(state, left)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
            };
        }
    }

    fn close(&self) {
        self.incoming.close();
        self.outgoing.close();
    }
}

impl Drop for MemoryChannel {
    fn drop(&mut self) {
        self.close();
    }
}
