//! macOS: an inference process that launchd starts, as the host sees it,
//! and the process's own start.
//!
//! The process is not the host's child, so the host cannot reap it, and its
//! process id may be another process's once it has ended. The host keeps
//! the id together with the time the process started, as the kernel keeps
//! it, and does anything to the process (looks at its memory, ends it)
//! only while a process of that id and that start time is there.
//!
//! The `unsafe` here is the calls that read about another process and end
//! it; each says why it is sound.

use std::fs::File;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::{Inherited, MEMORY_LIMIT, Service};
use crate::transport::{Connection, inference, signing};

/// A process of the inference service, which launchd started for this
/// one.
#[derive(Debug)]
pub(super) struct Served {
    pid: u32,
    /// When the process started, as the kernel keeps it: with the id, what
    /// tells it from a later process that gets the same id.
    started: (u64, u64),
    /// Set when the host lets go of it: its memory is no longer watched.
    done: Arc<AtomicBool>,
    /// The XPC connection, kept as long as the process is the host's.
    _answer: inference::Kept,
}

impl Served {
    pub(super) fn start(
        service: &Service,
        args: &[String],
        file: &File,
        timeout: Duration,
    ) -> io::Result<(Served, Connection)> {
        let answer = inference::ask(&service.name, &service.requirement, file, args, timeout)?;
        let pid = answer.pid;
        let Some(started) = start_time(pid) else {
            return Err(io::Error::other(
                "the inference service ended as soon as it answered",
            ));
        };
        let channel = Connection::from_private_stream(answer.stream, Some(pid))?;
        let served = Served {
            pid,
            started,
            done: Arc::new(AtomicBool::new(false)),
            _answer: answer.kept,
        };
        watch_memory(pid, started, Arc::clone(&served.done));
        Ok((served, channel))
    }

    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    /// Ends the process if it is still there. Idempotent.
    pub(super) fn kill(&mut self) {
        end(self.pid, self.started);
    }

    pub(super) fn has_exited(&self) -> bool {
        !is_there(self.pid, self.started)
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
        end(self.pid, self.started);
    }
}

/// When process `pid` started (seconds and microseconds), if there is one.
fn start_time(pid: u32) -> Option<(u64, u64)> {
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: a plain struct of integers, for the call to fill.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: `info` is the struct the flavour asks for, `size` its size,
    // and it outlives the call.
    let written =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (written == size).then_some((info.pbi_start_tvsec, info.pbi_start_tvusec))
}

/// Whether the process `pid` that started at `started` is still there.
fn is_there(pid: u32, started: (u64, u64)) -> bool {
    start_time(pid) == Some(started)
}

/// Ends process `pid` if it is the one that started at `started`.
fn end(pid: u32, started: (u64, u64)) {
    if is_there(pid, started) {
        // SAFETY: kill takes two integers. The process of that id started
        // when the inference service's did, so it is that process: an id
        // is given to a new process only after the old one has ended, and
        // the new one starts later. (Between the look and the signal the
        // process could end and its id be given to another one started at
        // once; the kernel hands ids out in turn, so that does not happen
        // in the microseconds between the two.)
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
}

/// Ends the service's process `pid` if its footprint goes past
/// [`MEMORY_LIMIT`], as the host does with a child of its own
/// (`super::sys::watch_memory`): a thread looks every
/// [`super::MEMORY_CHECK`] until `done` is set or the process has ended.
fn watch_memory(pid: u32, started: (u64, u64), done: Arc<AtomicBool>) {
    let watch = move || {
        loop {
            std::thread::sleep(super::MEMORY_CHECK);
            if done.load(Ordering::SeqCst) || !is_there(pid, started) {
                return;
            }
            if super::sys::footprint(pid).is_some_and(|bytes| bytes > MEMORY_LIMIT) {
                end(pid, started);
                return;
            }
        }
    };
    // Without the thread there is no limit; the process runs.
    let _ = std::thread::Builder::new()
        .name("tsubame-worker-memory".to_string())
        .spawn(watch);
}

/// The service's side: see [`super::serve_as_service`].
pub(super) fn serve<F>(then: F) -> !
where
    F: FnOnce(Inherited, Vec<String>) -> u8 + Send + 'static,
{
    // What launchd put in the environment is the user's: the model's
    // runtime is not to read any of it, as a worker the host starts gets an
    // empty one.
    for (name, _) in std::env::vars_os() {
        // SAFETY: this runs first thing in `main`, before any thread is
        // started (the caller's word), so nothing reads the environment
        // meanwhile.
        unsafe { std::env::remove_var(name) };
    }
    inference::serve(
        &signing::infer_client_requirement(),
        Box::new(move |given: inference::Given| {
            let Ok(channel) = Connection::from_private_stream(given.stream, None) else {
                return 2;
            };
            then(
                Inherited {
                    channel,
                    file: given.file,
                },
                given.args,
            )
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_known_by_its_id_and_its_start() {
        let own = std::process::id();
        let started = start_time(own).expect("this process's start");
        assert!(is_there(own, started));
        assert!(!is_there(own, (started.0, started.1.wrapping_add(1))));
        assert!(!is_there(own, (started.0.wrapping_sub(1), started.1)));
        // A process that has ended, and been reaped.
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        let child_started = start_time(pid);
        child.wait().unwrap();
        assert!(child_started.is_none_or(|started| !is_there(pid, started)));
        // Ending a process that is not there does nothing.
        if let Some(started) = child_started {
            end(pid, started);
        }
    }

    #[test]
    fn a_process_that_is_there_is_ended() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id();
        let started = start_time(pid).expect("the child's start");
        // Another start time: not this process; nothing is done to it.
        end(pid, (started.0.wrapping_sub(1), started.1));
        assert!(child.try_wait().unwrap().is_none());
        end(pid, started);
        let status = child.wait().unwrap();
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGKILL));
    }
}
