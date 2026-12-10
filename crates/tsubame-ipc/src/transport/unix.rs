//! Unix domain socket transport (macOS and Linux).
//!
//! Layout on disk:
//!
//! ```text
//! <base>/tsubame-<uid>[-<session>]/      mode 0700, owned by the user
//!     host.sock                          mode 0600
//!     host.lock                          held with flock() while a host runs
//! ```
//!
//! `<base>` is the per-user temporary directory on macOS
//! (`_CS_DARWIN_USER_TEMP_DIR`), `$XDG_RUNTIME_DIR` on Linux, and `/tmp` if
//! neither exists. `<session>` is the audit session id: on macOS every login
//! session (the graphical login, each ssh login) has its own; on Linux it is
//! the kernel's audit session id where the kernel provides one.
//!
//! Three independent things keep strangers out:
//!
//! 1. the directory: both ends refuse to use it unless it is a real
//!    directory, owned by the calling user, with no access for anyone else;
//! 2. the peer's credentials, read from the kernel for the connected socket:
//!    both ends require the same user id and the same session id;
//! 3. the lock file: a second host cannot take over the socket of a running
//!    one, and a socket left behind by a crashed host is only removed while
//!    holding the lock.
//!
//! The `unsafe` in this file is limited to calls into libc that std has no
//! equivalent for; each one says why it is sound.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Endpoint, PeerInfo, TransportError, clamp_timeout};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("tsubame-ipc supports Linux, macOS and Windows");

/// Who a process is, as far as the transport cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Identity {
    /// Effective user id.
    pub uid: u32,
    /// Login (audit) session id, if the kernel assigns one.
    pub session: Option<u32>,
    /// Process id, for diagnostics.
    pub pid: Option<u32>,
}

/// The rule: same user, same login session.
pub(super) fn check_peer(own: &Identity, peer: &Identity) -> Result<(), &'static str> {
    if peer.uid != own.uid {
        return Err("the peer runs as a different user");
    }
    if peer.session != own.session {
        return Err("the peer belongs to a different login session");
    }
    Ok(())
}

fn own_identity() -> io::Result<Identity> {
    // SAFETY: geteuid has no preconditions and cannot fail.
    let uid = unsafe { libc::geteuid() };
    Ok(Identity {
        uid,
        session: own_session()?,
        pid: Some(std::process::id()),
    })
}

/// The kernel's "not set" value for an audit session id.
#[cfg(target_os = "linux")]
const AUDIT_SESSION_UNSET: u32 = u32::MAX;

#[cfg(target_os = "linux")]
fn session_from_proc(path: &str) -> Option<u32> {
    let text = fs::read_to_string(path).ok()?;
    match text.trim().parse::<u32>() {
        Ok(AUDIT_SESSION_UNSET) | Err(_) => None,
        Ok(id) => Some(id),
    }
}

/// On Linux the audit session id comes from procfs. A kernel without audit
/// support, or a process started outside any login session, has none; then
/// only the user id separates peers, which is the documented limit of the
/// Linux (development) transport.
#[cfg(target_os = "linux")]
fn own_session() -> io::Result<Option<u32>> {
    Ok(session_from_proc("/proc/self/sessionid"))
}

#[cfg(target_os = "macos")]
mod audit {
    //! The parts of `<bsm/audit.h>` that the libc crate does not declare.

    #[repr(C)]
    pub struct AuMask {
        pub success: u32,
        pub failure: u32,
    }

    #[repr(C)]
    pub struct AuTidAddr {
        pub port: i32,
        pub kind: u32,
        pub addr: [u32; 4],
    }

    /// `struct auditinfo_addr`.
    #[repr(C)]
    pub struct AuditInfoAddr {
        pub auid: u32,
        pub mask: AuMask,
        pub termid: AuTidAddr,
        pub asid: i32,
        pub flags: u64,
    }

    unsafe extern "C" {
        pub fn getaudit_addr(info: *mut AuditInfoAddr, length: libc::c_int) -> libc::c_int;
    }

    /// `audit_token_t`: eight 32-bit values describing a process, filled in
    /// by the kernel. Index 1 is the effective user id, 5 the process id and
    /// 6 the audit session id.
    pub type AuditToken = [u32; 8];
    pub const TOKEN_EUID: usize = 1;
    pub const TOKEN_PID: usize = 5;
    pub const TOKEN_ASID: usize = 6;
}

#[cfg(target_os = "macos")]
fn own_session() -> io::Result<Option<u32>> {
    let mut info = std::mem::MaybeUninit::<audit::AuditInfoAddr>::zeroed();
    // SAFETY: `info` is a writable buffer of exactly the size passed, and the
    // struct layout matches <bsm/audit.h>. The kernel writes at most that
    // many bytes.
    let rc = unsafe {
        audit::getaudit_addr(
            info.as_mut_ptr(),
            std::mem::size_of::<audit::AuditInfoAddr>() as libc::c_int,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the buffer was zero-initialised, which is a valid value for
    // this plain-integer struct, and the call succeeded.
    let info = unsafe { info.assume_init() };
    Ok(Some(info.asid as u32))
}

#[cfg(target_os = "linux")]
fn peer_identity(stream: &UnixStream) -> io::Result<Identity> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the descriptor is a live socket owned by `stream`; `cred` and
    // `len` are valid for writes and `len` holds the size of `cred`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize != std::mem::size_of::<libc::ucred>() || cred.pid <= 0 {
        return Err(io::Error::other("unexpected peer credentials"));
    }
    // The session id is looked up by process id, which the kernel recorded
    // when the peer connected. If that process has exited and the id was
    // reused, the lookup describes another process; the user id above, which
    // is authoritative, is not affected.
    let session = session_from_proc(&format!("/proc/{}/sessionid", cred.pid));
    Ok(Identity {
        uid: cred.uid,
        session,
        pid: Some(cred.pid as u32),
    })
}

#[cfg(target_os = "macos")]
fn peer_identity(stream: &UnixStream) -> io::Result<Identity> {
    let mut token: audit::AuditToken = [0; 8];
    let mut len = std::mem::size_of::<audit::AuditToken>() as libc::socklen_t;
    // SAFETY: the descriptor is a live socket owned by `stream`; `token` and
    // `len` are valid for writes and `len` holds the size of `token`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERTOKEN,
            (&raw mut token).cast(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize != std::mem::size_of::<audit::AuditToken>() {
        return Err(io::Error::other("unexpected peer audit token"));
    }
    Ok(Identity {
        uid: token[audit::TOKEN_EUID],
        session: Some(token[audit::TOKEN_ASID]),
        pid: Some(token[audit::TOKEN_PID]),
    })
}

#[cfg(target_os = "linux")]
fn default_base_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if Path::new(&dir).is_absolute() => PathBuf::from(dir),
        _ => PathBuf::from("/tmp"),
    }
}

#[cfg(target_os = "macos")]
fn default_base_dir() -> PathBuf {
    use std::os::unix::ffi::OsStringExt;

    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: `buf` is writable for `buf.len()` bytes, which is the length
    // passed; confstr writes at most that many bytes including the NUL.
    let len = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if len == 0 || len > buf.len() {
        return PathBuf::from("/tmp");
    }
    buf.truncate(len - 1);
    PathBuf::from(std::ffi::OsString::from_vec(buf))
}

#[derive(Debug)]
struct Paths {
    dir: PathBuf,
    socket: PathBuf,
    lock: PathBuf,
}

fn paths(endpoint: &Endpoint, own: &Identity) -> Paths {
    let base = match endpoint.base_dir() {
        Some(dir) => dir.to_path_buf(),
        None => default_base_dir(),
    };
    let dir = match own.session {
        Some(session) => base.join(format!("tsubame-{}-{}", own.uid, session)),
        None => base.join(format!("tsubame-{}", own.uid)),
    };
    let stem = match endpoint.instance() {
        Some(instance) => format!("host-{instance}"),
        None => "host".to_string(),
    };
    Paths {
        socket: dir.join(format!("{stem}.sock")),
        lock: dir.join(format!("{stem}.lock")),
        dir,
    }
}

pub(super) fn socket_path(endpoint: &Endpoint) -> io::Result<PathBuf> {
    Ok(paths(endpoint, &own_identity()?).socket)
}

/// Checks that `dir` is a directory only `uid` can use. `Ok(false)` means it
/// does not exist.
fn check_dir(dir: &Path, uid: u32) -> Result<bool, TransportError> {
    // symlink_metadata: a symbolic link in the directory's place is itself
    // the finding, so it must not be followed.
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(TransportError::Io(e)),
    };
    if !meta.file_type().is_dir() {
        return Err(TransportError::Untrusted(
            "the socket directory is not a directory",
        ));
    }
    if meta.uid() != uid {
        return Err(TransportError::Untrusted(
            "the socket directory belongs to another user",
        ));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(TransportError::Untrusted(
            "the socket directory is accessible to other users",
        ));
    }
    Ok(true)
}

/// Checks what is at the socket's path. `Ok(false)` means nothing is.
fn check_socket(socket: &Path, uid: u32) -> Result<bool, TransportError> {
    let meta = match fs::symlink_metadata(socket) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(TransportError::Io(e)),
    };
    if !meta.file_type().is_socket() {
        return Err(TransportError::Untrusted(
            "something that is not a socket is in the socket's place",
        ));
    }
    if meta.uid() != uid {
        return Err(TransportError::Untrusted(
            "the socket belongs to another user",
        ));
    }
    Ok(true)
}

fn map_dir_error(e: io::Error) -> TransportError {
    if e.kind() == io::ErrorKind::PermissionDenied {
        // The directory, or something on the way to it, is closed to us:
        // somebody else's.
        TransportError::Untrusted("the socket directory is not accessible to this user")
    } else {
        TransportError::Io(e)
    }
}

/// How often and how long apart a host retries taking the lock before it
/// concludes that another host is alive (200 ms in total).
const LOCK_ATTEMPTS: u32 = 20;
const LOCK_RETRY: Duration = Duration::from_millis(10);

/// Whether an error from setting a socket option means that the peer has
/// closed the connection. macOS reports `EINVAL` for that; Linux sets
/// options on such a socket without complaint.
fn peer_is_gone(e: &io::Error) -> bool {
    cfg!(target_os = "macos") && e.raw_os_error() == Some(libc::EINVAL)
}

/// Whether an error from asking for the peer's credentials means that the
/// peer has already closed the connection.
fn peer_has_left(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::ENOTCONN | libc::ECONNRESET | libc::EPIPE)
    ) || peer_is_gone(e)
}

#[derive(Debug)]
pub(super) struct Listener {
    listener: UnixListener,
    socket: PathBuf,
    own: Identity,
    closed: Arc<AtomicBool>,
    /// Held for the lifetime of the listener; the kernel releases the lock
    /// when the file is closed, including when the process dies.
    _lock: File,
}

impl Listener {
    pub(super) fn bind(endpoint: &Endpoint) -> Result<Self, TransportError> {
        let own = own_identity()?;
        let paths = paths(endpoint, &own);

        if !check_dir(&paths.dir, own.uid)? {
            match DirBuilder::new().mode(0o700).create(&paths.dir) {
                Ok(()) => {}
                // Lost a race with another process creating it: the check
                // below decides whether that was this user.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(map_dir_error(e)),
            }
            if !check_dir(&paths.dir, own.uid)? {
                return Err(TransportError::Untrusted(
                    "the socket directory disappeared while it was being set up",
                ));
            }
        }

        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&paths.lock)
            .map_err(map_dir_error)?;
        let mut busy = 0;
        loop {
            // SAFETY: the descriptor is open and owned by `lock`; flock has
            // no memory-safety preconditions.
            let rc = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                break;
            }
            let e = io::Error::last_os_error();
            match e.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => {}
                _ => return Err(TransportError::Io(e)),
            }
            // Somebody holds the lock. A host that answers on the socket
            // settles it. Without one, the holder may be a host that is just
            // starting or just exiting, or a process that inherited the
            // descriptor from a dying host for the instant between fork and
            // exec: give those a moment before concluding that a host lives.
            busy += 1;
            if busy > LOCK_ATTEMPTS || UnixStream::connect(&paths.socket).is_ok() {
                return Err(TransportError::AlreadyRunning);
            }
            std::thread::sleep(LOCK_RETRY);
        }

        // With the lock held no other host of this user is alive, so a socket
        // at the path is left over from one that died. Anything else at the
        // path is not ours to delete.
        if check_socket(&paths.socket, own.uid)? {
            fs::remove_file(&paths.socket)?;
        }
        let listener = UnixListener::bind(&paths.socket)?;
        fs::set_permissions(&paths.socket, Permissions::from_mode(0o600))?;

        Ok(Listener {
            listener,
            socket: paths.socket,
            own,
            closed: Arc::new(AtomicBool::new(false)),
            _lock: lock,
        })
    }

    pub(super) fn accept(&self) -> Result<Connection, TransportError> {
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return Err(TransportError::Closed);
            }
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(TransportError::Io(e)),
            };
            if self.closed.load(Ordering::SeqCst) {
                return Err(TransportError::Closed);
            }
            let peer = match peer_identity(&stream) {
                Ok(peer) => peer,
                // The client connected and left before it could be
                // identified (macOS cannot say who a departed peer was).
                // Nothing was exchanged; wait for the next one.
                Err(e) if peer_has_left(&e) => continue,
                Err(_) => {
                    return Err(TransportError::PeerRejected(
                        "the peer's credentials could not be read",
                    ));
                }
            };
            return match check_peer(&self.own, &peer) {
                Ok(()) => Ok(Connection::new(stream, peer)),
                Err(why) => Err(TransportError::PeerRejected(why)),
            };
        }
    }

    pub(super) fn closer(&self) -> ListenerCloser {
        ListenerCloser {
            closed: Arc::clone(&self.closed),
            socket: self.socket.clone(),
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // The lock is still held here, so the socket at this path is ours.
        let _ = fs::remove_file(&self.socket);
    }
}

#[derive(Debug, Clone)]
pub(super) struct ListenerCloser {
    closed: Arc<AtomicBool>,
    socket: PathBuf,
}

impl ListenerCloser {
    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // A blocked accept() only returns when a connection arrives.
        let _ = UnixStream::connect(&self.socket);
    }
}

#[derive(Debug)]
pub(super) struct Connection {
    stream: UnixStream,
    peer: Identity,
    closed: AtomicBool,
    /// The socket timeouts currently set, to avoid a system call per read.
    read_timeout: Mutex<Option<Option<Duration>>>,
    write_timeout: Mutex<Option<Duration>>,
}

impl Connection {
    fn new(stream: UnixStream, peer: Identity) -> Self {
        Connection {
            stream,
            peer,
            closed: AtomicBool::new(false),
            read_timeout: Mutex::new(None),
            write_timeout: Mutex::new(None),
        }
    }

    /// `_timeout` is unused: connecting to a Unix socket does not wait unless
    /// the host has stopped accepting and its queue is full.
    pub(super) fn connect(endpoint: &Endpoint, _timeout: Duration) -> Result<Self, TransportError> {
        let own = own_identity()?;
        let paths = paths(endpoint, &own);
        if !check_dir(&paths.dir, own.uid)? {
            return Err(TransportError::NotRunning);
        }
        match check_socket(&paths.socket, own.uid) {
            Ok(true) => {}
            Ok(false) => return Err(TransportError::NotRunning),
            Err(TransportError::Io(e)) => return Err(map_dir_error(e)),
            Err(e) => return Err(e),
        }
        let stream = match UnixStream::connect(&paths.socket) {
            Ok(stream) => stream,
            Err(e) => {
                return Err(match e.kind() {
                    // A socket file nobody listens on: the host died.
                    io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound => {
                        TransportError::NotRunning
                    }
                    _ => map_dir_error(e),
                });
            }
        };
        // The path checks above are a first line; this is the authoritative
        // one: the kernel's record of who is on the other end.
        let peer = match peer_identity(&stream) {
            Ok(peer) => peer,
            // The host closed the connection at once (it is shutting down,
            // or has no room): a failure to connect, not a finding about
            // the endpoint.
            Err(e) if peer_has_left(&e) => return Err(TransportError::Io(e)),
            Err(_) => {
                return Err(TransportError::Untrusted(
                    "the host's credentials could not be read",
                ));
            }
        };
        check_peer(&own, &peer).map_err(TransportError::Untrusted)?;
        no_sigpipe(&stream)?;
        Ok(Connection::new(stream, peer))
    }

    pub(super) fn read(&self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(0);
        }
        let timeout = timeout.map(clamp_timeout);
        {
            let mut current = self
                .read_timeout
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *current != Some(timeout) {
                match self.stream.set_read_timeout(timeout) {
                    Ok(()) => *current = Some(timeout),
                    // The peer has closed, but what it sent before that is
                    // still to be read: its last reply, typically.
                    Err(e) if peer_is_gone(&e) => return self.read_what_is_left(buf),
                    Err(e) => return Err(e),
                }
            }
        }
        loop {
            match (&self.stream).read(buf) {
                Ok(n) => return Ok(n),
                Err(e) => match e.kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    // The peer went away with data of ours unread: the end
                    // of the stream as far as the caller is concerned.
                    io::ErrorKind::ConnectionReset => return Ok(0),
                    _ if self.closed.load(Ordering::SeqCst) => return Ok(0),
                    _ => return Err(e),
                },
            }
        }
    }

    /// Reads without waiting: for a connection whose peer is gone, where no
    /// timeout can be set any more and nothing further will arrive.
    fn read_what_is_left(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            // SAFETY: the descriptor is a live socket owned by `self.stream`;
            // `buf` is writable for the length passed. MSG_DONTWAIT makes
            // this one call non-blocking without changing the socket.
            let n = unsafe {
                libc::recv(
                    self.stream.as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n >= 0 {
                return Ok(n as usize);
            }
            let e = io::Error::last_os_error();
            match e.kind() {
                io::ErrorKind::Interrupted => continue,
                // Nothing left, or the connection was reset: the end.
                _ => return Ok(0),
            }
        }
    }

    pub(super) fn write_all(&self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::NotConnected.into());
        }
        let deadline = Instant::now() + timeout;
        let mut written = 0;
        while written < bytes.len() {
            let remaining = clamp_timeout(deadline.saturating_duration_since(Instant::now()));
            let budget = if written == 0 {
                clamp_timeout(timeout)
            } else {
                remaining
            };
            {
                let mut current = self
                    .write_timeout
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if *current != Some(budget) {
                    match self.stream.set_write_timeout(Some(budget)) {
                        Ok(()) => *current = Some(budget),
                        Err(e) if peer_is_gone(&e) => {
                            return Err(io::ErrorKind::BrokenPipe.into());
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            match (&self.stream).write(&bytes[written..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => written += n,
                Err(e) => match e.kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    _ => return Err(e),
                },
            }
            if written < bytes.len() && Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        Ok(())
    }

    pub(super) fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // Wakes a thread blocked in read() or write() on this socket.
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    pub(super) fn peer(&self) -> PeerInfo {
        PeerInfo { pid: self.peer.pid }
    }
}

/// Makes writes to a dead host fail with an error instead of raising
/// SIGPIPE, which would kill a frontend process that has not changed the
/// signal's default action (a Swift application, for example).
#[cfg(target_os = "macos")]
fn no_sigpipe(stream: &UnixStream) -> io::Result<()> {
    let on: libc::c_int = 1;
    // SAFETY: the descriptor is a live socket owned by `stream`; `on` is a
    // valid c_int and its size is the length passed.
    let rc = unsafe {
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_NOSIGPIPE,
            (&raw const on).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Linux has no per-socket switch; Rust programs ignore SIGPIPE from start-up
/// and Linux is a development platform for tsubame, so nothing is done here.
#[cfg(target_os = "linux")]
fn no_sigpipe(_stream: &UnixStream) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(uid: u32, session: Option<u32>) -> Identity {
        Identity {
            uid,
            session,
            pid: Some(1),
        }
    }

    #[test]
    fn only_the_same_user_and_session_pass() {
        let own = identity(501, Some(100_007));
        assert!(check_peer(&own, &identity(501, Some(100_007))).is_ok());
        assert_eq!(
            check_peer(&own, &identity(502, Some(100_007))),
            Err("the peer runs as a different user")
        );
        assert_eq!(
            check_peer(&own, &identity(0, Some(100_007))),
            Err("the peer runs as a different user"),
            "root is a different user too"
        );
        assert_eq!(
            check_peer(&own, &identity(501, Some(100_008))),
            Err("the peer belongs to a different login session")
        );
        assert_eq!(
            check_peer(&own, &identity(501, None)),
            Err("the peer belongs to a different login session")
        );
        // Without session ids on either side only the user id is compared.
        assert!(check_peer(&identity(501, None), &identity(501, None)).is_ok());
    }

    #[test]
    fn paths_include_user_session_and_instance() {
        let own = identity(501, Some(7));
        let endpoint = Endpoint::new().with_base_dir("/base");
        let p = paths(&endpoint, &own);
        assert_eq!(p.dir, Path::new("/base/tsubame-501-7"));
        assert_eq!(p.socket, Path::new("/base/tsubame-501-7/host.sock"));
        assert_eq!(p.lock, Path::new("/base/tsubame-501-7/host.lock"));

        let endpoint = endpoint.with_instance("dev").unwrap();
        let p = paths(&endpoint, &identity(501, None));
        assert_eq!(p.socket, Path::new("/base/tsubame-501/host-dev.sock"));
        assert_eq!(p.lock, Path::new("/base/tsubame-501/host-dev.lock"));
    }

    #[test]
    fn own_and_peer_identity_agree_for_a_real_connection() {
        // Two independent sources (the process's own credentials and the
        // kernel's record for a connected socket) must describe this process
        // identically, or the same-session check could never pass.
        let dir = std::env::temp_dir().join(format!("tsbu{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let client = UnixStream::connect(&path).unwrap();
        let (server, _) = listener.accept().unwrap();

        let own = own_identity().unwrap();
        for stream in [&client, &server] {
            let peer = peer_identity(stream).unwrap();
            assert_eq!(peer.uid, own.uid);
            assert_eq!(peer.session, own.session);
            assert_eq!(peer.pid, own.pid);
            assert!(check_peer(&own, &peer).is_ok());
        }
        #[cfg(target_os = "macos")]
        assert!(own.session.is_some());
        no_sigpipe(&client).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}
