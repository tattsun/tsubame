//! Helpers shared by the integration tests of this crate.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tsubame_ipc::proto::codec::{decode_request, encode_reply};
use tsubame_ipc::proto::frame::FrameBuffer;
use tsubame_ipc::proto::{EngineState, Reply, Request};
use tsubame_ipc::transport::{Connection, Endpoint, Listener, ListenerCloser};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// An endpoint no other test or real host uses, and the directory to remove
/// afterwards (Unix).
pub struct TestEndpoint {
    pub endpoint: Endpoint,
    pub dir: Option<PathBuf>,
}

impl TestEndpoint {
    pub fn new() -> Self {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("t{}x{n}", std::process::id());
        let endpoint = Endpoint::new().with_instance(&name).unwrap();
        if cfg!(unix) {
            let dir = socket_base().join(format!("tsb{}x{n}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            TestEndpoint {
                endpoint: endpoint.with_base_dir(&dir),
                dir: Some(dir),
            }
        } else {
            TestEndpoint {
                endpoint,
                dir: None,
            }
        }
    }
}

impl Drop for TestEndpoint {
    fn drop(&mut self) {
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Where the tests put the directories their sockets go in. A Unix
/// socket's path must be shorter than 104 bytes on macOS (108 on Linux),
/// and the transport adds a directory and a file name of its own below it.
/// macOS's per-user temporary directory takes about half of that by
/// itself, so the tests use `/tmp` there.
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

/// The host's end of one connection, driven by a test script.
pub struct Peer {
    pub connection: Connection,
    frames: FrameBuffer,
}

impl Peer {
    /// The next request, or `None` if the client closed the connection.
    pub fn recv(&mut self) -> Option<(u32, Request)> {
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(body) = self
                .frames
                .next_frame()
                .expect("the client frames correctly")
            {
                return Some(decode_request(body).expect("the client encodes correctly"));
            }
            match self
                .connection
                .read(&mut chunk, Some(Duration::from_secs(10)))
            {
                Ok(0) | Err(_) => return None,
                Ok(n) => self.frames.extend(&chunk[..n]),
            }
        }
    }

    pub fn send(&self, seq: u32, reply: &Reply) {
        let mut frame = Vec::new();
        encode_reply(seq, reply, &mut frame).unwrap();
        self.send_raw(&frame);
    }

    pub fn send_raw(&self, bytes: &[u8]) {
        let _ = self.connection.write_all(bytes, Duration::from_secs(5));
    }

    /// Answers the client's handshake as a host that speaks version 1.
    pub fn greet(&mut self) {
        self.greet_as(1);
    }

    /// Answers the client's handshake, choosing `version`.
    pub fn greet_as(&mut self, version: u16) {
        let (seq, request) = self.recv().expect("the client sends a handshake");
        assert!(matches!(request, Request::Hello { .. }));
        self.send(
            seq,
            &Reply::HelloAck {
                version,
                state: EngineState::Ready,
            },
        );
    }
}

/// A scripted stand-in for the host: accepts one connection and runs
/// `script` on it.
pub struct FakeHost {
    thread: Option<JoinHandle<()>>,
    closer: ListenerCloser,
}

impl FakeHost {
    pub fn start(endpoint: &Endpoint, script: impl FnOnce(Peer) + Send + 'static) -> Self {
        let listener = Listener::bind(endpoint).expect("the test endpoint is free");
        let closer = listener.closer();
        let thread = std::thread::spawn(move || {
            if let Ok(connection) = listener.accept() {
                script(Peer {
                    connection,
                    frames: FrameBuffer::new(),
                });
            }
        });
        FakeHost {
            thread: Some(thread),
            closer,
        }
    }

    /// Like [`FakeHost::start`], but accepts one connection after another
    /// until it is dropped, and runs `script` on each with its number
    /// (from 0). Connections are served one at a time.
    pub fn start_many(endpoint: &Endpoint, script: impl Fn(Peer, usize) + Send + 'static) -> Self {
        let listener = Listener::bind(endpoint).expect("the test endpoint is free");
        let closer = listener.closer();
        let thread = std::thread::spawn(move || {
            let mut number = 0;
            while let Ok(connection) = listener.accept() {
                script(
                    Peer {
                        connection,
                        frames: FrameBuffer::new(),
                    },
                    number,
                );
                number += 1;
            }
        });
        FakeHost {
            thread: Some(thread),
            closer,
        }
    }
}

impl Drop for FakeHost {
    fn drop(&mut self) {
        self.closer.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
