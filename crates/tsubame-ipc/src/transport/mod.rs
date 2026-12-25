//! The local channel between a frontend and the engine host, and the rules
//! about who may be on the other end of it.
//!
//! * **Unix (macOS, Linux):** a Unix domain socket inside a directory that
//!   only the user can enter, plus a check of the peer's credentials on both
//!   ends.
//! * **Windows:** a named pipe with an explicit security descriptor, plus a
//!   check of the peer's token on the host side and of the pipe's owner,
//!   integrity label and session on the frontend side.
//!
//! There is no TCP and no other network code: the Windows pipe is created
//! with `PIPE_REJECT_REMOTE_CLIENTS` and a Unix socket is not reachable from
//! another machine.
//!
//! The rule on every platform is: **the two ends must be the same user in the
//! same login session** (and, on Windows, of the same integrity class). Both
//! ends enforce it, because either end can be the impostor: a frontend must
//! not hand keystrokes to a fake host any more than the host may answer a
//! stranger. An endpoint that already exists but fails the checks is
//! reported as [`TransportError::Untrusted`]; it is never used and never
//! silently replaced. `docs/ipc-security.md` has the reasoning and the
//! limits.
//!
//! The one exception is the *sandboxed endpoint* ([`Endpoint::sandboxed`]):
//! a second way into the user's ordinary host, for processes of the same
//! user and session that Windows has sandboxed (AppContainers, low
//! integrity). Every connection it accepts is untrusted, and the host only
//! lets it do what typing needs; see "Sandboxed processes" in
//! `docs/ipc-security.md`.
//!
//! On macOS an endpoint can also name a *Mach service* that launchd keeps
//! for the host (`Endpoint::with_service`, macOS only). The host serves it
//! beside its socket, and hands each process of the same user and session
//! that asks one end of a fresh socket pair; the protocol is the same. That
//! is how tsubame's own programs that run in App Sandbox, which may not
//! connect to the socket, reach the host (`docs/macos-frontend.md`). Both
//! ends of the service check the other's code signature ([`signing`]).
//!
//! The API is the same on every platform: [`Listener::bind`] and
//! [`Listener::accept`] for the host, [`Connection::connect`] for a
//! frontend, and blocking reads and writes with timeouts on a
//! [`Connection`].

#[cfg(unix)]
#[allow(unsafe_code)]
mod unix;
#[cfg(unix)]
use unix as sys;

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) mod windows;
#[cfg(windows)]
use windows as sys;

#[cfg(windows)]
pub use windows::{IntegrityClass, integrity_class};

pub mod signing;

#[cfg(unix)]
pub(crate) use unix::effective_uid;
#[cfg(target_os = "macos")]
pub(crate) use unix::inference;

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Longest instance name accepted by [`Endpoint::with_instance`].
pub const MAX_INSTANCE_NAME_LEN: usize = 24;

/// macOS: how long the Mach service's answer that came after
/// [`Connection::connect`] stopped waiting for it is kept for the next
/// call. The host closes a connection that has not completed its handshake
/// within its handshake deadline (two seconds; `tsubame_host::Timeouts`,
/// whose launchd test checks that this is shorter), so the socket of an
/// older answer is likely closed already: the next call asks the service
/// again instead. A release's first answer in a process comes late (both
/// ends check the other's Developer ID signature, which is slow the first
/// time), and the input method's next attempt can come long after that.
#[cfg(target_os = "macos")]
pub const LATE_ANSWER_KEPT_FOR: Duration = Duration::from_secs(1);

/// Names the place where a host listens.
///
/// The default endpoint is derived from who is asking: the user, the login
/// session and, on Windows, the integrity class of the calling process. Two
/// processes that are allowed to talk to each other therefore compute the
/// same endpoint without sharing any configuration, and a frontend never
/// computes the endpoint of a host it must not talk to.
///
/// An *instance name* selects a second, independent endpoint under the same
/// rules. It exists so that tests, benchmarks and development builds do not
/// collide with the host a user is actually typing into.
///
/// Every endpoint has a *sandboxed* counterpart ([`Endpoint::sandboxed`]),
/// served by the same host for processes that may only type. A sandboxed
/// process on Windows always uses it, whether it asked for it or not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Endpoint {
    instance: Option<String>,
    base_dir: Option<PathBuf>,
    sandboxed: bool,
    /// macOS: the Mach service the host serves beside its socket, and that
    /// a frontend gets its connection from.
    service: Option<String>,
    /// macOS: the hash of the code the service's host must have, besides
    /// tsubame's signing requirement.
    host_code: Option<String>,
}

impl Endpoint {
    /// The endpoint of the calling user's host.
    pub fn new() -> Self {
        Self::default()
    }

    /// A separate endpoint for tests and development. `name` must be 1 to
    /// [`MAX_INSTANCE_NAME_LEN`] ASCII letters, digits, `-` or `_`.
    pub fn with_instance(mut self, name: &str) -> Result<Self, TransportError> {
        let valid = !name.is_empty()
            && name.len() <= MAX_INSTANCE_NAME_LEN
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !valid {
            return Err(TransportError::InvalidEndpoint(
                "instance names are 1 to 24 ASCII letters, digits, '-' or '_'",
            ));
        }
        self.instance = Some(name.to_string());
        Ok(self)
    }

    /// Puts the socket directory under `dir` instead of the per-user runtime
    /// directory. The ownership and permission checks are unchanged. Only
    /// meaningful on Unix; ignored on Windows, where pipe names are not
    /// paths.
    pub fn with_base_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.base_dir = Some(dir.into());
        self
    }

    /// The instance name, if one was set.
    pub fn instance(&self) -> Option<&str> {
        self.instance.as_deref()
    }

    /// The base directory override, if one was set.
    pub fn base_dir(&self) -> Option<&std::path::Path> {
        self.base_dir.as_deref()
    }

    /// macOS: the Mach service `name` that launchd keeps for the host (the
    /// `MachServices` of its job). A host that binds this endpoint serves
    /// it beside its socket, which stays where it is for everything else;
    /// a frontend that connects to it asks the service for a connection
    /// instead of opening the socket, which a program in App Sandbox may
    /// not. Looking the service up also has launchd start the host.
    ///
    /// `name` is reverse-DNS style: 1 to 127 ASCII letters, digits, `.`,
    /// `-` or `_`, starting with a letter. A sandboxed program needs an
    /// exception entitlement that names it
    /// (`com.apple.security.temporary-exception.mach-lookup.global-name`).
    #[cfg(target_os = "macos")]
    pub fn with_service(mut self, name: &str) -> Result<Self, TransportError> {
        if !unix::valid_service_name(name) {
            return Err(TransportError::InvalidEndpoint(
                "a Mach service name is 1 to 127 ASCII letters, digits, '.', '-' or '_', \
                 starting with a letter",
            ));
        }
        self.service = Some(name.to_string());
        Ok(self)
    }

    /// The Mach service this endpoint names, if any (macOS).
    pub fn service(&self) -> Option<&str> {
        self.service.as_deref()
    }

    /// macOS: accept the Mach service's host only if its code directory
    /// hash is `cdhash` (40 lower-case hexadecimal digits, as `codesign`
    /// shows it), besides the signing requirement every frontend has of it
    /// ([`signing::host_requirement`]). The input method gives the hash
    /// that `packaging/macos/sign-bundle.sh` wrote into its `Info.plist`.
    /// This only narrows who is accepted; it never widens it.
    #[cfg(target_os = "macos")]
    pub fn with_host_code(mut self, cdhash: &str) -> Result<Self, TransportError> {
        if !signing::valid_cdhash(cdhash) {
            return Err(TransportError::InvalidEndpoint(
                "a code directory hash is 40 lower-case hexadecimal digits",
            ));
        }
        self.host_code = Some(cdhash.to_string());
        Ok(self)
    }

    /// The hash of the code the Mach service's host must have, if one was
    /// given (macOS).
    pub fn host_code(&self) -> Option<&str> {
        self.host_code.as_deref()
    }

    /// The endpoint for sandboxed processes that belongs to this one: a
    /// second way into the same host, through which a client may only type.
    ///
    /// On Windows the host serves it only while it runs at medium integrity,
    /// and only sandboxed and ordinary processes may use it (an elevated
    /// process gets [`TransportError::Forbidden`]). A sandboxed process
    /// reaches it from [`Endpoint::new`] by itself. On macOS and Linux,
    /// where nothing is sandboxed in this sense, it exists so that the
    /// host's rules for sandboxed clients can be tested.
    pub fn sandboxed(mut self) -> Self {
        self.sandboxed = true;
        // A Mach service belongs to the ordinary endpoint: it is how the
        // host's own programs reach it.
        self.service = None;
        self
    }

    /// Whether this is the endpoint for sandboxed processes.
    pub fn is_sandboxed(&self) -> bool {
        self.sandboxed
    }

    /// Command-line arguments that make `tsubame-host` serve this endpoint.
    /// A host serves an endpoint and its sandboxed counterpart together, so
    /// the arguments are the same for both.
    pub fn host_args(&self) -> Vec<OsString> {
        let mut args = Vec::new();
        if let Some(instance) = &self.instance {
            args.push(OsString::from("--instance"));
            args.push(OsString::from(instance));
        }
        if let Some(dir) = &self.base_dir {
            args.push(OsString::from("--runtime-dir"));
            args.push(dir.clone().into_os_string());
        }
        if let Some(service) = &self.service {
            args.push(OsString::from("--mach-service"));
            args.push(OsString::from(service));
        }
        args
    }
}

/// Why a transport operation failed.
#[derive(Debug)]
pub enum TransportError {
    /// The endpoint description is not usable: an instance name that is
    /// not allowed, or (Unix) a socket path longer than a socket address
    /// holds. Trying again does not help.
    InvalidEndpoint(&'static str),
    /// Nothing is listening at the endpoint.
    NotRunning,
    /// Another host already serves the endpoint ([`Listener::bind`] only).
    AlreadyRunning,
    /// The endpoint exists but fails the ownership or permission checks:
    /// somebody else created it, or it was tampered with. It was not used.
    Untrusted(&'static str),
    /// The process on the other end is not allowed to be there. For a
    /// listener this is one rejected client; accepting can continue.
    PeerRejected(&'static str),
    /// This process must not use the engine host, or not this endpoint of
    /// it (for example a system process on Windows, a process with a
    /// restricted token, or an elevated process asking for the sandboxed
    /// endpoint).
    Forbidden(&'static str),
    /// The operation did not finish in time.
    TimedOut,
    /// The listener was closed.
    Closed,
    /// The endpoint no longer leads to this listener: its socket was deleted
    /// or replaced. No frontend can reach the host any more, and the host
    /// should exit so that another can start.
    EndpointLost,
    /// The endpoint's Mach service cannot be served (macOS): launchd keeps
    /// no such service for this process, which happens when the host was
    /// not started by the job that declares it. The socket is served all
    /// the same; [`Listener::accept`] reports this once and goes on.
    ServiceUnavailable(&'static str),
    /// The operating system reported an error.
    Io(io::Error),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportError::InvalidEndpoint(why) => write!(f, "invalid endpoint: {why}"),
            TransportError::NotRunning => f.write_str("no engine host is running"),
            TransportError::AlreadyRunning => f.write_str("an engine host is already running"),
            TransportError::Untrusted(why) => {
                write!(f, "the endpoint exists but cannot be trusted: {why}")
            }
            TransportError::PeerRejected(why) => write!(f, "peer rejected: {why}"),
            TransportError::Forbidden(why) => {
                write!(f, "this process may not use the engine host: {why}")
            }
            TransportError::TimedOut => f.write_str("timed out"),
            TransportError::Closed => f.write_str("the listener is closed"),
            TransportError::EndpointLost => {
                f.write_str("the endpoint no longer leads to this listener")
            }
            TransportError::ServiceUnavailable(why) => {
                write!(f, "the Mach service cannot be served: {why}")
            }
            TransportError::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

impl std::error::Error for TransportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TransportError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for TransportError {
    fn from(e: io::Error) -> Self {
        TransportError::Io(e)
    }
}

/// What is known about the process on the other end of a connection, after
/// it passed the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerInfo {
    /// Process id of the peer, where the platform reports one. Nothing
    /// about trust is decided from it; a host may use it to share limits
    /// among the connections of one process.
    pub pid: Option<u32>,
    /// For a client in a Windows AppContainer: a number that is the same
    /// for every process of the same package and differs between packages
    /// (derived from the AppContainer's SID). A host uses it to share limits
    /// among the connections of one sandboxed application, which may run as
    /// several processes. `None` everywhere else.
    pub package: Option<u64>,
    /// macOS, on the host's side: the connection was handed out by the
    /// endpoint's Mach service, whose clients' code signatures XPC checked
    /// ([`signing::client_requirement`]), and not accepted on the socket,
    /// where any program of the user may connect. `false` everywhere else.
    pub through_service: bool,
}

/// The host's end of an endpoint: accepts connections from frontends.
#[derive(Debug)]
pub struct Listener {
    inner: sys::Listener,
}

impl Listener {
    /// Starts listening at `endpoint`.
    ///
    /// Fails with [`TransportError::AlreadyRunning`] if another host of this
    /// user serves the endpoint, and with [`TransportError::Untrusted`] if
    /// something that fails the ownership checks is in its place.
    pub fn bind(endpoint: &Endpoint) -> Result<Listener, TransportError> {
        Ok(Listener {
            inner: sys::Listener::bind(endpoint)?,
        })
    }

    /// Waits for the next frontend and checks who it is.
    ///
    /// Returns [`TransportError::PeerRejected`] for a client that failed the
    /// check (it has been disconnected; call `accept` again),
    /// [`TransportError::Closed`] after [`ListenerCloser::close`],
    /// [`TransportError::EndpointLost`] if the endpoint was taken away from
    /// under the listener, and (macOS) [`TransportError::ServiceUnavailable`]
    /// once if the endpoint's Mach service turned out not to be this
    /// process's to serve; accepting can continue after that.
    ///
    /// On Windows the client's identity can only be read reliably once it
    /// has sent something, so there the check runs inside the first
    /// [`Connection::read`] instead, before any byte is handed to the
    /// caller, and no write is possible before it has passed.
    pub fn accept(&self) -> Result<Connection, TransportError> {
        Ok(Connection {
            inner: self.inner.accept()?,
        })
    }

    /// How often [`Listener::accept`] looks after the endpoint while it
    /// waits (see [`Listener::upkeep`]). The default is ten minutes.
    pub fn set_upkeep_interval(&mut self, every: Duration) {
        #[cfg(unix)]
        self.inner.set_upkeep_interval(every);
        #[cfg(windows)]
        let _ = every;
    }

    /// Looks after the endpoint of a long-running host. [`Listener::accept`]
    /// does this by itself from time to time.
    ///
    /// On macOS and Linux it marks the socket, its lock and their directory
    /// as recently used, so that the cleaners of temporary directories leave
    /// them alone, and it returns [`TransportError::EndpointLost`] if the
    /// socket has been deleted or replaced all the same. A named pipe on
    /// Windows has nothing to lose.
    pub fn upkeep(&self) -> Result<(), TransportError> {
        #[cfg(unix)]
        self.inner.upkeep()?;
        Ok(())
    }

    /// A handle that can unblock [`Listener::accept`] from another thread.
    pub fn closer(&self) -> ListenerCloser {
        ListenerCloser {
            inner: self.inner.closer(),
        }
    }
}

/// Unblocks a [`Listener`] from another thread.
#[derive(Debug, Clone)]
pub struct ListenerCloser {
    inner: sys::ListenerCloser,
}

impl ListenerCloser {
    /// Makes the current and all future calls to [`Listener::accept`] return
    /// [`TransportError::Closed`].
    pub fn close(&self) {
        self.inner.close();
    }
}

/// One end of an established, checked connection.
///
/// Reads and writes take `&self`, so one thread can read while another
/// writes. Use at most one reading thread and serialise writers.
#[derive(Debug)]
pub struct Connection {
    inner: sys::Connection,
}

impl Connection {
    /// Connects to the host at `endpoint` and checks that it is this user's
    /// host. Never sends anything.
    ///
    /// Fails with [`TransportError::NotRunning`] if nothing listens there and
    /// with [`TransportError::Untrusted`] if what listens there fails the
    /// checks. `timeout` bounds how long a busy host is waited for.
    pub fn connect(endpoint: &Endpoint, timeout: Duration) -> Result<Connection, TransportError> {
        Ok(Connection {
            inner: sys::Connection::connect(endpoint, timeout)?,
        })
    }

    /// Reads at least one byte into `buf`. Returns `Ok(0)` when the peer has
    /// closed the connection or [`Connection::shutdown`] was called.
    ///
    /// With a timeout, fails with [`io::ErrorKind::TimedOut`] if nothing
    /// arrives in time; without one, waits until data, end of stream or
    /// shutdown.
    pub fn read(&self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        self.inner.read(buf, timeout)
    }

    /// Reads what has already arrived, and never waits.
    ///
    /// `Ok(None)` means nothing has arrived, `Ok(Some(0))` that the peer has
    /// closed the connection or [`Connection::shutdown`] was called, and
    /// `Ok(Some(n))` that `n` bytes were read. An empty `buf` yields
    /// `Ok(None)`.
    ///
    /// This is for a frontend that has no thread to leave blocked in
    /// [`Connection::read`] and looks for pushed messages when it suits it
    /// (see [`crate::inline`]). It counts as the reading thread: do not mix
    /// it with a concurrent [`Connection::read`].
    pub fn try_read(&self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        self.inner.try_read(buf)
    }

    /// Writes all of `bytes`, or fails with [`io::ErrorKind::TimedOut`] if
    /// the peer does not take them in time. After a failed write the stream
    /// is in an undefined state and must be shut down.
    pub fn write_all(&self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
        self.inner.write_all(bytes, timeout)
    }

    /// Ends the connection and wakes any thread blocked in
    /// [`Connection::read`] or [`Connection::write_all`]. Idempotent.
    pub fn shutdown(&self) {
        self.inner.shutdown();
    }

    /// What is known about the peer. On a Windows host-side connection the
    /// process id is filled in by the first successful read.
    pub fn peer(&self) -> PeerInfo {
        self.inner.peer()
    }

    /// Wraps one end of a socket pair that this process created for a
    /// worker (see [`crate::worker`]). There is nobody to check: the other
    /// end was handed to exactly one process, by inheritance.
    #[cfg(unix)]
    pub(crate) fn from_private_stream(
        stream: std::os::unix::net::UnixStream,
        pid: Option<u32>,
    ) -> io::Result<Connection> {
        Ok(Connection {
            inner: sys::Connection::private(stream, pid)?,
        })
    }

    /// Wraps one end of a pipe that this process created for a worker (see
    /// [`crate::worker`]) or inherited as one. The handle must have been
    /// opened for overlapped I/O.
    #[cfg(windows)]
    pub(crate) fn from_private_pipe(
        handle: std::os::windows::io::OwnedHandle,
    ) -> io::Result<Connection> {
        Ok(Connection {
            inner: sys::Connection::private(handle)?,
        })
    }
}

/// The socket path `endpoint` resolves to for the calling process. For
/// diagnostics and tests; the checks in [`Listener::bind`] and
/// [`Connection::connect`] do not depend on anyone knowing it.
#[cfg(unix)]
pub fn socket_path(endpoint: &Endpoint) -> Result<PathBuf, TransportError> {
    Ok(unix::socket_path(endpoint)?)
}

/// The pipe name `endpoint` resolves to for the calling process. For
/// diagnostics and tests; the checks in [`Listener::bind`] and
/// [`Connection::connect`] do not depend on anyone knowing it.
#[cfg(windows)]
pub fn pipe_name(endpoint: &Endpoint) -> Result<String, TransportError> {
    windows::pipe_name_for_current_process(endpoint)
}

/// A host process started by [`spawn_host`].
#[derive(Debug)]
pub struct SpawnedHost {
    /// Kept so that the process can be reaped when it exits.
    #[cfg(unix)]
    child: std::process::Child,
    /// The process's id; nothing else is kept of it.
    #[cfg(windows)]
    id: u32,
}

impl SpawnedHost {
    /// The id of the process, as the system gave it when it was started.
    pub fn id(&self) -> u32 {
        #[cfg(unix)]
        {
            self.child.id()
        }
        #[cfg(windows)]
        {
            self.id
        }
    }

    /// Whether the process has exited (and, on Unix, has been reaped). On
    /// Windows nothing is kept of the process, so this is always true.
    pub fn has_exited(&mut self) -> bool {
        #[cfg(unix)]
        {
            !matches!(self.child.try_wait(), Ok(None))
        }
        #[cfg(windows)]
        {
            true
        }
    }
}

/// Starts the engine host `program` as a process that shares as little as
/// possible with the calling one: a frontend lives inside somebody else's
/// application, and the host outlives it.
///
/// * No handles are inherited. On Windows the process is created with
///   handle inheritance switched off altogether; on Unix the standard
///   streams are the null device and descriptors marked close-on-exec are
///   closed (those the application opened without that mark are not, see
///   `docs/ipc-security.md`).
/// * The working directory is the program's own directory, so that the
///   host does not pin the directory the application happened to be in.
/// * It gets its own process group (Unix) or no console window (Windows),
///   so that a Ctrl-C aimed at the application does not reach it and no
///   window flashes.
/// * On Windows it leaves the application's job object where the job lets
///   it (see [`children_stay_in_job`]), so that it is not ended with the
///   job.
///
/// `program` must be an absolute path: nothing is searched for.
pub fn spawn_host(program: &Path, args: &[OsString]) -> io::Result<SpawnedHost> {
    if !program.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the host program must be given as an absolute path",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        if let Some(dir) = program.parent() {
            command.current_dir(dir);
        }
        Ok(SpawnedHost {
            child: command.spawn()?,
        })
    }
    #[cfg(windows)]
    {
        Ok(SpawnedHost {
            id: windows::spawn_detached(program, args)?,
        })
    }
}

/// Whether a program this process starts stays in a job object that this
/// process is in, and so is ended whenever that job is: on Windows, the
/// process's immediate job does not let child processes break away. (Where
/// it does, [`spawn_host`] takes the host out of the job.) Always false
/// elsewhere.
///
/// Such a job may belong to whoever started the program and be ended
/// while the host still serves other programs: the accessibility helpers
/// Windows starts (`sethc.exe`, in a job of `winlogon.exe`'s that is ended
/// about five minutes later) load a text service without being typed in.
/// A frontend in such a process starts the host only once it is needed
/// for typing.
pub fn children_stay_in_job() -> bool {
    #[cfg(windows)]
    {
        windows::breakaway() == windows::Breakaway::Refused
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Clamps a timeout to what the platform calls can express, never zero.
pub(crate) fn clamp_timeout(timeout: Duration) -> Duration {
    timeout.clamp(Duration::from_millis(1), Duration::from_secs(3600))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_names_are_validated() {
        assert!(Endpoint::new().with_instance("bench-123_a").is_ok());
        for bad in ["", "a/b", "..", "a b", "a\\b", "ä", &"x".repeat(25)] {
            assert!(
                matches!(
                    Endpoint::new().with_instance(bad),
                    Err(TransportError::InvalidEndpoint(_))
                ),
                "{bad:?} was accepted"
            );
        }
    }

    #[test]
    fn the_sandboxed_endpoint_is_a_counterpart_of_the_same_host() {
        let endpoint = Endpoint::new().with_instance("t1").unwrap();
        assert!(!endpoint.is_sandboxed());
        let sandboxed = endpoint.clone().sandboxed();
        assert!(sandboxed.is_sandboxed());
        assert_ne!(sandboxed, endpoint);
        assert_eq!(sandboxed.instance(), Some("t1"));
        assert_eq!(sandboxed.host_args(), endpoint.host_args());
    }

    #[test]
    fn host_args_describe_the_endpoint() {
        assert!(Endpoint::new().host_args().is_empty());
        let endpoint = Endpoint::new()
            .with_instance("t1")
            .unwrap()
            .with_base_dir("/tmp/x");
        let args: Vec<String> = endpoint
            .host_args()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, ["--instance", "t1", "--runtime-dir", "/tmp/x"]);
    }
}
