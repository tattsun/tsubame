//! Unix domain socket transport (macOS and Linux).
//!
//! Layout on disk:
//!
//! ```text
//! <base>/tsubame-<uid>[-<session>]/      mode 0700, owned by the user
//!     host.sock                          mode 0600
//!     host.lock                          held with flock() while a host runs
//!     sandboxed-host.sock, .lock         the sandboxed endpoint, if served
//! ```
//!
//! An instance name is appended to the stem: `host-<instance>.sock`. The
//! sandboxed endpoint has the same rules as the ordinary one here; the host
//! is what treats its clients differently.
//!
//! On macOS an endpoint may also name a Mach service
//! (`Endpoint::with_service`): the host then serves it beside the socket,
//! and a frontend gets its connection from it, for the sandboxed programs
//! of tsubame that cannot reach the socket (`service`).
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
//! A listener also looks after its files while it waits (see
//! `Listener::upkeep`): it marks them as used, so that cleaners of temporary
//! directories leave them alone, and it reports when the socket's name no
//! longer leads to its socket.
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

#[cfg(target_os = "macos")]
pub(crate) mod inference;
#[cfg(target_os = "macos")]
mod service;
#[cfg(target_os = "macos")]
pub(crate) mod xpc;
#[cfg(target_os = "macos")]
pub(super) use service::valid_name as valid_service_name;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("tsubame-ipc supports Linux, macOS and Windows");

/// Who a process is, as far as the transport cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Identity {
    /// Effective user id.
    pub uid: u32,
    /// Login (audit) session id, if the kernel assigns one.
    pub session: Option<u32>,
    /// Process id: for diagnostics, and to refuse this process's own
    /// workers.
    pub pid: Option<u32>,
}

/// The rule: same user, same login session; and never a worker this
/// process started, which gets its pipe and nothing else
/// ([`crate::worker::is_live_worker`]).
pub(super) fn check_peer(own: &Identity, peer: &Identity) -> Result<(), &'static str> {
    if peer.uid != own.uid {
        return Err("the peer runs as a different user");
    }
    if peer.session != own.session {
        return Err("the peer belongs to a different login session");
    }
    if peer.pid.is_some_and(crate::worker::is_live_worker) {
        return Err("the peer is a worker this process started");
    }
    Ok(())
}

/// The effective user id of this process.
pub(crate) fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

fn own_identity() -> io::Result<Identity> {
    Ok(Identity {
        uid: effective_uid(),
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
    // The user id above is the kernel's own record and authoritative. The
    // session id is looked up by the peer's process id, which is only best
    // effort.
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
    // The sandboxed endpoint's names start differently, so that no instance
    // name can make one endpoint's file the other's.
    let kind = if endpoint.is_sandboxed() {
        "sandboxed-host"
    } else {
        "host"
    };
    let stem = match endpoint.instance() {
        Some(instance) => format!("{kind}-{instance}"),
        None => kind.to_string(),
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

/// The size of `sun_path` in `sockaddr_un`: 104 bytes on macOS, 108 on
/// Linux. Every bind and connect here goes through that structure (std's
/// `UnixListener` and `UnixStream`, and `connect_stream` on Linux), so a
/// socket's path must be shorter, by the terminating NUL. (The macOS kernel
/// takes longer paths, up to `SOCK_MAXADDRLEN`, from a larger buffer;
/// nothing here builds one.)
const SUN_PATH_LEN: usize =
    std::mem::size_of::<libc::sockaddr_un>() - std::mem::offset_of!(libc::sockaddr_un, sun_path);

/// Refuses a socket path that does not fit in a socket address. Checked
/// before anything is created, so that an endpoint that can never work
/// says so at once: otherwise a host finds no way to listen, and a
/// frontend only finds no host. On macOS the per-user temporary directory
/// alone takes about half of the 103 bytes (see `docs/ipc-security.md`).
fn check_socket_length(socket: &Path) -> Result<(), TransportError> {
    use std::os::unix::ffi::OsStrExt;

    if socket.as_os_str().as_bytes().len() >= SUN_PATH_LEN {
        return Err(TransportError::InvalidEndpoint(
            "the socket's path is longer than a socket address holds",
        ));
    }
    Ok(())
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

/// How long the probe of a possibly live host waits to be connected.
const PROBE_TIMEOUT: Duration = Duration::from_millis(200);

/// How often a listener looks after its files, unless told otherwise: often
/// enough for the cleaners of temporary directories, which count in days.
const UPKEEP_EVERY: Duration = Duration::from_secs(600);

/// Connects to the socket at `path`, waiting at most `timeout`.
///
/// Linux makes a connecting process wait while the listener's queue is
/// full, which is what a host that has stopped accepting looks like; a
/// frontend must not wait with it. So the socket connects without blocking
/// and the attempt is repeated until the deadline.
#[cfg(target_os = "linux")]
fn connect_stream(path: &Path, timeout: Duration) -> io::Result<UnixStream> {
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;

    let bytes = path.as_os_str().as_bytes();
    // SAFETY: `sockaddr_un` is plain data for which all zeroes is a valid
    // value (an unnamed address).
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    // One byte is kept for the terminating NUL.
    if bytes.len() >= address.sun_path.len() || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the socket path is too long",
        ));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (to, from) in address.sun_path.iter_mut().zip(bytes) {
        *to = *from as libc::c_char;
    }
    let length = std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1;

    // SAFETY: socket() has no memory-safety preconditions.
    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a socket this function has just created and nothing
    // else owns.
    let stream = unsafe { UnixStream::from_raw_fd(fd) };

    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: `address` is a properly initialised sockaddr_un that
        // outlives the call, and `length` covers its family, the path and
        // the terminating NUL, all of which lie inside it.
        let rc = unsafe {
            libc::connect(
                stream.as_raw_fd(),
                (&raw const address).cast(),
                length as libc::socklen_t,
            )
        };
        if rc == 0 {
            break;
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINTR) => {}
            // The listener's queue is full.
            Some(libc::EAGAIN) => {
                if Instant::now() >= deadline {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            _ => return Err(e),
        }
    }
    stream.set_nonblocking(false)?;
    Ok(stream)
}

/// Connects to the socket at `path`. macOS refuses a connection at once
/// when the listener's queue is full, so there is nothing to wait for.
#[cfg(not(target_os = "linux"))]
fn connect_stream(path: &Path, _timeout: Duration) -> io::Result<UnixStream> {
    UnixStream::connect(path)
}

/// Device and inode: what tells one file from another that has taken its
/// name.
fn file_id(meta: &fs::Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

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
    /// Non-blocking: `accept` waits in poll(), where it can be woken.
    listener: UnixListener,
    dir: PathBuf,
    socket: PathBuf,
    /// Which file the socket is, to notice when the name no longer leads to
    /// it.
    socket_id: (u64, u64),
    own: Identity,
    closed: Arc<AtomicBool>,
    /// Becomes readable when the listener is closed.
    wake: UnixStream,
    waker: Arc<UnixStream>,
    upkeep_every: Duration,
    next_upkeep: Mutex<Instant>,
    /// Held for the lifetime of the listener; the kernel releases the lock
    /// when the file is closed, including when the process dies.
    lock: File,
    /// What the endpoint's Mach service hands out, if it names one.
    #[cfg(target_os = "macos")]
    inbox: Option<Arc<service::Inbox>>,
}

/// What a listener found waiting.
#[derive(Debug, Clone, Copy, Default)]
struct Waiting {
    /// A client at the socket.
    socket: bool,
    /// Something from the Mach service.
    service: bool,
}

impl Listener {
    pub(super) fn bind(endpoint: &Endpoint) -> Result<Self, TransportError> {
        let own = own_identity()?;
        let paths = paths(endpoint, &own);
        check_socket_length(&paths.socket)?;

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
            if busy > LOCK_ATTEMPTS || connect_stream(&paths.socket, PROBE_TIMEOUT).is_ok() {
                return Err(TransportError::AlreadyRunning);
            }
            std::thread::sleep(LOCK_RETRY);
        }

        // With the lock held this is the user's host: the Mach service, if
        // the endpoint names one, is served from here on.
        #[cfg(target_os = "macos")]
        let inbox = match endpoint.service() {
            Some(name) => Some(service::serve(name, own)?),
            None => None,
        };

        // With the lock held no other host of this user is alive, so a socket
        // at the path is left over from one that died. Anything else at the
        // path is not ours to delete.
        if check_socket(&paths.socket, own.uid)? {
            fs::remove_file(&paths.socket)?;
        }
        let listener = UnixListener::bind(&paths.socket)?;
        fs::set_permissions(&paths.socket, Permissions::from_mode(0o600))?;
        let socket_id = file_id(&fs::symlink_metadata(&paths.socket)?);
        listener.set_nonblocking(true)?;
        let (wake, waker) = UnixStream::pair()?;
        waker.set_nonblocking(true)?;

        Ok(Listener {
            listener,
            dir: paths.dir,
            socket: paths.socket,
            socket_id,
            own,
            closed: Arc::new(AtomicBool::new(false)),
            wake,
            waker: Arc::new(waker),
            upkeep_every: UPKEEP_EVERY,
            next_upkeep: Mutex::new(Instant::now() + UPKEEP_EVERY),
            lock,
            #[cfg(target_os = "macos")]
            inbox,
        })
    }

    pub(super) fn set_upkeep_interval(&mut self, every: Duration) {
        let every = every.max(Duration::from_millis(1));
        self.upkeep_every = every;
        *self
            .next_upkeep
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now() + every;
    }

    /// Whether the socket's name still leads to this listener's socket.
    fn owns_socket_path(&self) -> bool {
        fs::symlink_metadata(&self.socket).is_ok_and(|meta| file_id(&meta) == self.socket_id)
    }

    /// Looks after the files a long-running host depends on.
    ///
    /// Cleaners of temporary directories (the per-user one of macOS, `/tmp`
    /// on Linux) delete what has not been used for some days, and nothing
    /// about a listening socket counts as use. So the socket, the lock and
    /// their directory are marked as used. And if the socket has been
    /// deleted or replaced all the same, no frontend can find this host any
    /// more while its lock keeps another from starting: that is reported, so
    /// that the host can make room.
    pub(super) fn upkeep(&self) -> Result<(), TransportError> {
        if !self.owns_socket_path() {
            return Err(TransportError::EndpointLost);
        }
        let now = fs::FileTimes::new()
            .set_accessed(std::time::SystemTime::now())
            .set_modified(std::time::SystemTime::now());
        // Failing to mark a file is not worth stopping for.
        let _ = self.lock.set_times(now);
        if let Ok(dir) = File::open(&self.dir) {
            let _ = dir.set_times(now);
        }
        if let Ok(path) = std::ffi::CString::new(self.socket.as_os_str().as_encoded_bytes()) {
            // SAFETY: `path` is a NUL-terminated string that outlives the
            // call; a null `times` means "now"; a symbolic link is not
            // followed.
            unsafe {
                libc::utimensat(
                    libc::AT_FDCWD,
                    path.as_ptr(),
                    std::ptr::null(),
                    libc::AT_SYMLINK_NOFOLLOW,
                );
            }
        }
        Ok(())
    }

    /// Waits until a client is waiting at the socket, the service has
    /// something, the listener is woken, or `wait` has passed.
    fn wait_for_client(&self, wait: Duration) -> io::Result<Waiting> {
        let mut fds = [
            libc::pollfd {
                fd: self.listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: -1,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        #[cfg(target_os = "macos")]
        if let Some(inbox) = &self.inbox {
            fds[2].fd = inbox.signal_fd();
        }
        let count = if fds[2].fd < 0 { 2 } else { 3 };
        let millis = wait.as_millis().clamp(1, 60_000) as libc::c_int;
        // SAFETY: `fds` is an array of initialised pollfd structures holding
        // descriptors this listener owns, at least `count` long, and it
        // outlives the call.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), count, millis) };
        if rc < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(Waiting::default())
            } else {
                Err(e)
            };
        }
        Ok(Waiting {
            socket: fds[0].revents != 0,
            service: count == 3 && fds[2].revents != 0,
        })
    }

    /// What the Mach service has handed out, as `accept` returns it.
    #[cfg(target_os = "macos")]
    fn take_handed(&self) -> Option<Result<Connection, TransportError>> {
        let handed = self.inbox.as_ref()?.take()?;
        Some(match handed {
            service::Handed::Connection(stream, peer) => match check_peer(&self.own, &peer) {
                Ok(()) => Ok(Connection {
                    through_service: true,
                    ..Connection::new(stream, peer)
                }),
                Err(why) => Err(TransportError::PeerRejected(why)),
            },
            service::Handed::Rejected(why) => Err(TransportError::PeerRejected(why)),
            service::Handed::Unavailable(why) => Err(TransportError::ServiceUnavailable(why)),
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn take_handed(&self) -> Option<Result<Connection, TransportError>> {
        None
    }

    pub(super) fn accept(&self) -> Result<Connection, TransportError> {
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return Err(TransportError::Closed);
            }
            let wait = {
                let mut next = self
                    .next_upkeep
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let now = Instant::now();
                if now >= *next {
                    *next = now + self.upkeep_every;
                    drop(next);
                    self.upkeep()?;
                    continue;
                }
                *next - now
            };
            let waiting = self.wait_for_client(wait)?;
            if waiting.service {
                if self.closed.load(Ordering::SeqCst) {
                    return Err(TransportError::Closed);
                }
                if let Some(handed) = self.take_handed() {
                    return handed;
                }
            }
            if !waiting.socket {
                continue;
            }
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(TransportError::Io(e)),
            };
            if self.closed.load(Ordering::SeqCst) {
                return Err(TransportError::Closed);
            }
            // macOS hands the listener's non-blocking mode on to the
            // connection; connections block, with timeouts.
            match stream.set_nonblocking(false) {
                Ok(()) => {}
                Err(e) if peer_has_left(&e) => continue,
                Err(e) => return Err(TransportError::Io(e)),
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
            waker: Arc::clone(&self.waker),
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Only this listener's own socket: if the name has come to lead
        // elsewhere, it may be the socket of the host that took over.
        if self.owns_socket_path() {
            let _ = fs::remove_file(&self.socket);
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ListenerCloser {
    closed: Arc<AtomicBool>,
    waker: Arc<UnixStream>,
}

impl ListenerCloser {
    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // Wakes an accept() that is waiting, without depending on the
        // socket's name still being there. If the write does not fit, the
        // listener has been woken many times already.
        let _ = (&*self.waker).write(&[1]);
    }
}

#[derive(Debug)]
pub(super) struct Connection {
    stream: UnixStream,
    peer: Identity,
    /// A host's connection handed out by its Mach service, not accepted on
    /// its socket.
    through_service: bool,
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
            through_service: false,
            closed: AtomicBool::new(false),
            read_timeout: Mutex::new(None),
            write_timeout: Mutex::new(None),
        }
    }

    /// One end of a socket pair made for a worker process.
    pub(super) fn private(stream: UnixStream, pid: Option<u32>) -> io::Result<Self> {
        no_sigpipe(&stream)?;
        Ok(Connection::new(
            stream,
            Identity {
                uid: effective_uid(),
                session: None,
                pid,
            },
        ))
    }

    pub(super) fn connect(endpoint: &Endpoint, timeout: Duration) -> Result<Self, TransportError> {
        let own = own_identity()?;
        // A Mach service hands out a socket that is already connected. Its
        // other end must be the host whose code signature XPC checked, not
        // a socket that host was given by another process.
        #[cfg(target_os = "macos")]
        if let Some(name) = endpoint.service() {
            let (stream, host) = service::connect(name, endpoint.host_code(), timeout)?;
            let connection = Connection::checked(stream, &own)?;
            if connection.peer().pid != Some(host) {
                return Err(TransportError::Untrusted(
                    "the socket the Mach service handed out is not its own",
                ));
            }
            return Ok(connection);
        }
        let paths = paths(endpoint, &own);
        check_socket_length(&paths.socket)?;
        if !check_dir(&paths.dir, own.uid)? {
            return Err(TransportError::NotRunning);
        }
        match check_socket(&paths.socket, own.uid) {
            Ok(true) => {}
            Ok(false) => return Err(TransportError::NotRunning),
            Err(TransportError::Io(e)) => return Err(map_dir_error(e)),
            Err(e) => return Err(e),
        }
        let stream = match connect_stream(&paths.socket, timeout) {
            Ok(stream) => stream,
            Err(e) => {
                return Err(match e.kind() {
                    // A socket file nobody listens on: the host died.
                    io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound => {
                        TransportError::NotRunning
                    }
                    // A host that has stopped accepting.
                    io::ErrorKind::TimedOut => TransportError::TimedOut,
                    _ => map_dir_error(e),
                });
            }
        };
        // The path checks above are a first line; this is the authoritative
        // one: the kernel's record of who is on the other end.
        Connection::checked(stream, &own)
    }

    /// Wraps a stream connected to a host, once the kernel's record of who
    /// is on the other end passes the rule.
    fn checked(stream: UnixStream, own: &Identity) -> Result<Self, TransportError> {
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
        check_peer(own, &peer).map_err(TransportError::Untrusted)?;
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

    /// Reads what has already arrived, without waiting. See
    /// `Connection::try_read` in the parent module.
    pub(super) fn try_read(&self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(Some(0));
        }
        if buf.is_empty() {
            // A zero-length recv() returns 0, which would read as "closed".
            return Ok(None);
        }
        loop {
            // SAFETY: the descriptor is a live socket owned by `self.stream`;
            // `buf` is writable for the length passed. MSG_DONTWAIT makes
            // this one call non-blocking without changing the socket, so a
            // blocking `read` on another thread is unaffected.
            let n = unsafe {
                libc::recv(
                    self.stream.as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n >= 0 {
                return Ok(Some(n as usize));
            }
            let e = io::Error::last_os_error();
            return match e.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => Ok(None),
                // The peer went away with data of ours unread: the end of
                // the stream as far as the caller is concerned.
                io::ErrorKind::ConnectionReset => Ok(Some(0)),
                _ if self.closed.load(Ordering::SeqCst) => Ok(Some(0)),
                _ => Err(e),
            };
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
        PeerInfo {
            pid: self.peer.pid,
            package: None,
            through_service: self.through_service,
        }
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
    fn a_worker_of_this_process_is_refused_until_it_is_reaped() {
        let own = identity(501, Some(100_007));
        let (mut worker, _channel) =
            crate::worker::Worker::spawn(Path::new("/bin/sleep"), &["30".into()], None).unwrap();
        let peer = Identity {
            pid: Some(worker.pid()),
            ..own
        };
        assert_eq!(
            check_peer(&own, &peer),
            Err("the peer is a worker this process started")
        );
        // Ended but not reaped: the id is still the worker's.
        worker.kill();
        assert_eq!(
            check_peer(&own, &peer),
            Err("the peer is a worker this process started")
        );
        drop(worker);
        // Reaped: the id may be another process's now.
        assert!(check_peer(&own, &peer).is_ok());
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

        let p = paths(&endpoint.sandboxed(), &identity(501, None));
        assert_eq!(
            p.socket,
            Path::new("/base/tsubame-501/sandboxed-host-dev.sock")
        );
        assert_eq!(
            p.lock,
            Path::new("/base/tsubame-501/sandboxed-host-dev.lock")
        );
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
