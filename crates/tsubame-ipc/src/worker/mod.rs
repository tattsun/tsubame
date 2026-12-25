//! A helper process with fewer rights than the host, and the private pipe
//! to it.
//!
//! The engine host sees every keystroke and owns the user's dictionary. The
//! language model is a large body of C++ that is fed whatever text is in
//! front of the cursor. The two do not belong in one process: the host
//! starts the model in a *worker* ([`Worker::spawn`]) and talks to it over
//! a pipe that nobody else can reach, and the worker gives up what it does
//! not need before it reads anything ([`lockdown`]).
//!
//! # What a worker is given
//!
//! * **The pipe**, as its standard input: one end of a socket pair (macOS,
//!   Linux) or of a named pipe created for this one worker with the same
//!   security descriptor as the host's public pipe and opened by the host
//!   itself (Windows). Never a network socket. The worker does not open
//!   it, it inherits it, so it needs no right to open anything.
//! * **One file**, opened read-only by the host, as its standard output:
//!   the model. The worker cannot be made to read another file by telling
//!   it another path, because it is not told a path.
//! * Nothing else: no other handles (Windows: an explicit handle list;
//!   Unix: every other descriptor is closed), an almost empty environment
//!   (Unix: empty; Windows: where the system and the user's profile are,
//!   which Windows needs to make an AppContainer process), a working
//!   directory that is not the user's, and standard error
//!   discarded, so that whatever the model's runtime prints goes nowhere.
//!
//! # What is taken away, and by whom
//!
//! | | by the host, before the worker runs | by the worker, in [`lockdown`] |
//! |---|---|---|
//! | Windows | an AppContainer of its own with no capabilities, less privileged than most (low integrity; only what is shared with every *restricted* AppContainer can be opened, nothing that is the user's own or merely readable by every user, nor what is shared with ordinary AppContainers only; no socket at all, since Windows will not start its sockets library for it; its profile deleted before it runs, so no place of its own to write to), mitigation policies (no win32k calls, no dynamic code, no child processes, no legacy extension points, only images Microsoft signed and none remote or low-labelled, strict handle checks), job object (no child processes, at most [`MEMORY_LIMIT`] of memory, no clipboard or other desktop access, killed when the host exits), an access list that lets only SYSTEM open it or its threads, below-normal priority | checks that it is in a less privileged AppContainer without capabilities, at low integrity, under those policies and in a job, and refuses to run otherwise |
//! | macOS | ends it if its footprint goes past [`MEMORY_LIMIT`] (looked at every [`MEMORY_CHECK`]) | `sandbox_init` with the system's pure-computation profile: no file can be opened, no socket created, no process started, no Mach service looked up; then checks that the kernel says it is sandboxed and that the root folder cannot be examined, and refuses to run otherwise; lower priority; no core dump |
//! | Linux | — | no new privileges, not dumpable; at most [`MEMORY_LIMIT`] of data; Landlock: no file can be opened, no TCP, no signals or abstract sockets outside the process; seccomp: no sockets, no `open`, no `exec`, no `fork`, no `ptrace`, no changing a file's mode, times or attributes, no mounts, nothing done to another process's limits or priority; lower priority; no core dump |
//!
//! What this does *not* do is listed in `docs/ipc-security.md`: on Windows
//! the worker can still read what Windows shares with every restricted
//! AppContainer (the system's own files, among them).
//!
//! If the worker dies, hangs or lies, the host loses the model and nothing
//! else; [`Worker::kill`] and dropping the [`Worker`] end the process.

#[cfg(unix)]
#[allow(unsafe_code)]
mod unix;
#[cfg(unix)]
use unix as sys;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod service;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
#[cfg(windows)]
use windows as sys;

/// The start of the name of the AppContainer profile that the host
/// registers for each worker and deletes before the worker runs (the
/// host's process id and a count follow). For the uninstaller's and the
/// tests' sake: a profile of this name that is left over was left by a
/// host that was killed in between.
#[cfg(windows)]
pub const APP_CONTAINER_PROFILE_PREFIX: &str = sys::PROFILE_PREFIX;

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::transport::Connection;

/// The workers this process has started and not yet reaped, by process
/// id. None of these ids can be another process's: an id is not given to
/// a new process until its parent has reaped the one that had it, and a
/// worker leaves this list before it is reaped.
static LIVE: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn live() -> MutexGuard<'static, Vec<u32>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `pid` is a worker this process started and has not reaped. The
/// transport refuses such a peer: a worker gets its pipe and nothing else,
/// whatever it asks for. (On macOS its sandbox already refuses it the
/// host's Mach service; this holds if that ever changes.)
pub fn is_live_worker(pid: u32) -> bool {
    live().contains(&pid)
}

/// What [`lockdown`] reports as being in force, as bits. The exact meaning
/// per operating system is in the module documentation.
pub mod restriction {
    /// Files cannot be opened (Windows: only what is shared with every less
    /// privileged AppContainer can be, and nothing can be written).
    pub const FILES: u16 = 1 << 0;
    /// No socket can be created (Windows: a less privileged AppContainer
    /// without capabilities, for which Windows does not start its sockets
    /// library).
    pub const SOCKETS: u16 = 1 << 1;
    /// Other processes cannot be started or inspected.
    pub const PROCESSES: u16 = 1 << 2;
    /// The process runs at lowered scheduling priority.
    pub const PRIORITY: u16 = 1 << 3;
    /// The process leaves no core dump. Never set on Windows.
    pub const NO_DUMP: u16 = 1 << 4;
    /// Every bit that has a meaning.
    pub const ALL: u16 = FILES | SOCKETS | PROCESSES | PRIORITY | NO_DUMP;
    /// What a worker must have taken away before it may go on: the
    /// lockdown fails without it, and the engine host turns its lane off.
    pub const REQUIRED: u16 = FILES | SOCKETS | PROCESSES;
}

/// The most memory a worker may have of its own (Windows: committed
/// private memory, a limit of its job; Linux: its data, `RLIMIT_DATA`,
/// which counts the heap and private writable mappings and not the model
/// file, mapped read-only; macOS: its footprint, the memory it has written
/// to, compressed or not, and not the model file). Past it, allocations
/// fail and the worker ends (Windows, Linux), or the host ends it within
/// [`MEMORY_CHECK`] (macOS, which enforces no such limit itself:
/// `RLIMIT_DATA` does not hold for mapped memory there). The host notices
/// and starts another. The model needs about a tenth of it, so a gigabyte
/// leaves room for growth and still keeps a worker that runs away from
/// taking the machine's memory with it. A larger model asks for a new
/// measurement.
pub const MEMORY_LIMIT: u64 = 1 << 30;

/// How often the host looks at a worker's footprint, on macOS (in the
/// documentation on every system, which links to it).
#[cfg(any(target_os = "macos", doc))]
pub const MEMORY_CHECK: std::time::Duration = std::time::Duration::from_millis(100);

/// A worker process, as the host sees it: its child, or (macOS) the
/// inference service that launchd started for it (`Worker::start_service`).
pub struct Worker {
    inner: Inner,
}

enum Inner {
    Child(sys::Worker),
    #[cfg(target_os = "macos")]
    Service(service::Served),
}

/// An inference service that launchd starts for this program, from its
/// application bundle (macOS): see [`Worker::start_service`].
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// The service's name: its bundle identifier, in `Contents/XPCServices`
    /// of this program's bundle.
    pub name: String,
    /// What its code signature must meet
    /// ([`crate::transport::signing::infer_requirement`]).
    pub requirement: String,
}

impl fmt::Debug for Worker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Worker").field("pid", &self.pid()).finish()
    }
}

impl Worker {
    /// Starts `program` (an absolute path; nothing is searched for) with
    /// `args`, as described in the module documentation, and returns it
    /// together with the host's end of the pipe.
    ///
    /// `file` becomes the worker's standard output; without one that is
    /// the null device.
    ///
    /// If this system will not confine the worker as the module
    /// documentation says, nothing is started, and the error carries an
    /// [`Unconfinable`] ([`unconfinable`] finds it). There is no weaker
    /// fallback.
    pub fn spawn(
        program: &Path,
        args: &[OsString],
        file: Option<File>,
    ) -> io::Result<(Worker, Connection)> {
        if !program.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the worker program must be given as an absolute path",
            ));
        }
        let (inner, channel) = sys::Worker::spawn(program, args, file)?;
        let pid = inner.pid();
        live().push(pid);
        #[cfg(target_os = "macos")]
        sys::watch_memory(pid);
        Ok((
            Worker {
                inner: Inner::Child(inner),
            },
            channel,
        ))
    }

    /// macOS: has launchd start the inference service `service` from this
    /// program's bundle, hands it `file` (the model) and `args`, the
    /// arguments [`Worker::spawn`] would put on its command line, and
    /// returns it with the host's end of the pipe it sends back. Waits at
    /// most `timeout` for its answer.
    ///
    /// The service is not this process's child: launchd starts it, and it
    /// takes its rights away itself, as a worker does ([`lockdown`]). Both
    /// ends check the other's code signature, and the pipe's other end
    /// must be the very process whose signature was checked
    /// (`crate::transport::inference`). Like a child, it is ended past
    /// [`MEMORY_LIMIT`], by [`Worker::kill`] and when the [`Worker`] is
    /// dropped.
    ///
    /// The error is [`io::ErrorKind::NotFound`] if the bundle has no such
    /// service, [`io::ErrorKind::PermissionDenied`] if what answered is
    /// not signed as it must be, and [`io::ErrorKind::ResourceBusy`] if an
    /// earlier process of the service still serves (it takes one request
    /// in its life).
    #[cfg(target_os = "macos")]
    pub fn start_service(
        service: &Service,
        args: &[OsString],
        file: File,
        timeout: std::time::Duration,
    ) -> io::Result<(Worker, Connection)> {
        let args = args
            .iter()
            .map(|arg| {
                arg.to_str().map(str::to_string).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "an argument for the inference service that is not UTF-8",
                    )
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        let (served, channel) = service::Served::start(service, &args, &file, timeout)?;
        Ok((
            Worker {
                inner: Inner::Service(served),
            },
            channel,
        ))
    }

    /// The worker's process id. For diagnostics only.
    pub fn pid(&self) -> u32 {
        match &self.inner {
            Inner::Child(child) => child.pid(),
            #[cfg(target_os = "macos")]
            Inner::Service(served) => served.pid(),
        }
    }

    /// Ends the process, now. Idempotent.
    pub fn kill(&mut self) {
        match &mut self.inner {
            Inner::Child(child) => child.kill(),
            #[cfg(target_os = "macos")]
            Inner::Service(served) => served.kill(),
        }
    }

    /// Whether the process has ended (and, a child on Unix, has been
    /// reaped).
    pub fn has_exited(&mut self) -> bool {
        match &mut self.inner {
            Inner::Child(child) => {
                // Held while it is reaped, so that no other thread takes the
                // id for the worker's after that.
                let mut live = live();
                let exited = child.has_exited();
                if exited {
                    let pid = child.pid();
                    live.retain(|&other| other != pid);
                }
                exited
            }
            #[cfg(target_os = "macos")]
            Inner::Service(served) => served.has_exited(),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        match &mut self.inner {
            Inner::Child(child) => {
                let pid = child.pid();
                live().retain(|&other| other != pid);
                child.kill();
                child.reap();
            }
            #[cfg(target_os = "macos")]
            Inner::Service(served) => served.kill(),
        }
    }
}

/// Why [`Worker::spawn`] could not start a worker: this system would not
/// confine it as this module requires (Windows: no AppContainer could be
/// had). Nothing was started, and starting again will not help. It is
/// carried inside the [`io::Error`] that `spawn` returns; see
/// [`unconfinable`].
#[derive(Debug)]
pub struct Unconfinable {
    /// What could not be done.
    pub reason: &'static str,
    /// What the system said.
    pub cause: Option<io::Error>,
}

impl fmt::Display for Unconfinable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason)?;
        if let Some(cause) = &self.cause {
            write!(f, ": {cause}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Unconfinable {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause
            .as_ref()
            .map(|cause| cause as &(dyn std::error::Error + 'static))
    }
}

/// Whether `error`, from [`Worker::spawn`], says that this system cannot
/// confine a worker (as opposed to a start that failed for another
/// reason, such as a missing program).
pub fn unconfinable(error: &io::Error) -> Option<&Unconfinable> {
    error.get_ref()?.downcast_ref::<Unconfinable>()
}

/// What a worker was started with.
#[derive(Debug)]
pub struct Inherited {
    /// The pipe to the host.
    pub channel: Connection,
    /// The file the host opened for this worker (the null device if it
    /// gave none).
    pub file: File,
}

/// Takes what the host passed to this process. Call it once, first thing,
/// in a worker's `main`: on Unix it also closes every descriptor the worker
/// was not meant to have.
pub fn inherit() -> io::Result<Inherited> {
    sys::inherit()
}

/// macOS: whether launchd started this process as the inference service
/// ([`Worker::start_service`]): launchd names the service in its
/// environment.
#[cfg(target_os = "macos")]
pub fn started_as_service() -> bool {
    std::env::var_os("XPC_SERVICE_NAME")
        .is_some_and(|name| name == crate::transport::signing::INFER_ID)
}

/// macOS: runs this process as the inference service, which launchd
/// started for a host ([`started_as_service`]). Call it first thing in
/// `main`, before any thread is started. Empties the environment, which
/// launchd filled with the user's, as [`Worker::spawn`] gives a child an
/// empty one; then waits for the host's request, which must come from
/// tsubame's engine host
/// ([`crate::transport::signing::infer_client_requirement`]). `then` is
/// called on a thread of its own with what the host handed over and the
/// arguments it sent, as a worker's `main` goes on after [`inherit`] (it
/// is to call [`lockdown`] next); the process exits with what it returns.
/// A request that comes after that one is refused. Never returns.
#[cfg(target_os = "macos")]
pub fn serve_as_service<F>(then: F) -> !
where
    F: FnOnce(Inherited, Vec<String>) -> u8 + Send + 'static,
{
    service::serve(then)
}

/// Why [`lockdown`] failed. The worker must not go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockdownError(pub &'static str);

impl fmt::Display for LockdownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for LockdownError {}

/// Gives up, for good, what a worker does not need (see the module
/// documentation), and returns what is now in force as bits of
/// [`restriction`].
///
/// Call it after [`inherit`] and before starting any thread or reading
/// anything from the pipe or the file. It is an error unless at least
/// [`restriction::REQUIRED`] is in force: no file can be opened, no socket
/// made and no process started or inspected. (On Windows and macOS the
/// restrictions are all or nothing anyway. On Linux, which has kernels and
/// containers without Landlock or seccomp, each mechanism is used if it is
/// there; without seccomp, or without the right to give up privileges that
/// both need, the process would keep the user's files and the network.)
pub fn lockdown() -> Result<u16, LockdownError> {
    lockdown_allowing_unconfined(false)
}

/// [`lockdown`], except that with `allow` a process that could not be
/// confined as far as [`restriction::REQUIRED`] goes on all the same, with
/// what could be taken away (the bits say what). For development on a
/// system without the means, when asked for by name: the engine host
/// passes it on only when it was given `--allow-unconfined-inference`.
pub fn lockdown_allowing_unconfined(allow: bool) -> Result<u16, LockdownError> {
    enough(sys::lockdown()?, allow)
}

/// `bits`, if they are enough to go on with.
fn enough(bits: u16, allow_unconfined: bool) -> Result<u16, LockdownError> {
    if !allow_unconfined && bits & restriction::REQUIRED != restriction::REQUIRED {
        return Err(LockdownError(
            "this system could not take files, sockets and other processes away from the worker",
        ));
    }
    Ok(bits)
}

#[cfg(test)]
mod tests {
    use super::{enough, restriction};

    #[test]
    fn a_worker_goes_on_only_with_what_is_required_unless_allowed() {
        use restriction::{FILES, NO_DUMP, PRIORITY, PROCESSES, SOCKETS};
        // What a Linux without all of the means gives: without the right to
        // give up privileges, then with Landlock alone.
        for partial in [
            PRIORITY | NO_DUMP,
            PRIORITY | NO_DUMP | FILES,
            FILES | SOCKETS,
        ] {
            assert!(enough(partial, false).is_err(), "{partial:#x}");
            assert_eq!(enough(partial, true), Ok(partial));
        }
        assert_eq!(
            enough(restriction::REQUIRED, false),
            Ok(restriction::REQUIRED)
        );
        assert_eq!(enough(restriction::ALL, false), Ok(restriction::ALL));
        assert_eq!(FILES | SOCKETS | PROCESSES, restriction::REQUIRED);
    }
}
