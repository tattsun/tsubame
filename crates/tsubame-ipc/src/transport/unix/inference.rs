//! macOS: how the engine host hands its model to the inference service
//! that launchd starts for it, and gets the pipe to it back.
//!
//! On macOS the host does not start the inference program itself: launchd
//! does, as an XPC service in the host's application bundle
//! (`Contents/XPCServices`), so that it is not the host's child. A process
//! in App Sandbox cannot put a child into the stricter sandbox the
//! inference program takes (`crate::worker`), and a service that launchd
//! starts is nobody's child.
//!
//! The exchange is one XPC message each way. The host's carries the
//! version of the exchange ([`KEY_VERSION`]), the model file, which the
//! host opened read-only ([`KEY_MODEL`]), and the arguments the program
//! would otherwise be given on its command line ([`KEY_ARGUMENTS`]). The
//! service makes a socket pair, keeps one end and sends the other back
//! ([`KEY_SOCKET`]), or says why not ([`KEY_REFUSED`]). From there the
//! inference protocol runs over the socket, as with a worker the host
//! started itself.
//!
//! Then the host sends one more message, which asks for no reply
//! ([`KEY_HOLD`]), and the service keeps it for as long as it serves.
//! launchd starts an XPC service as an adaptive job: macOS keeps it in the
//! background band (its threads at the lowest priorities) except while it
//! holds a message from a process that lends it priority, which the host,
//! an interactive job, is (`xpc_main(3)`: "The lifetime of these boosts is
//! tied to the lifetime of the message or reply object"). The request's
//! boost goes with the reply, and what the inference protocol sends over
//! the socket lends none: without the kept message each verification would
//! wait for the processor whenever anything else wanted it. The message
//! carries nothing and grants nothing: it is kept only from the connection
//! whose request the service serves.
//!
//! Each end checks the other's code signature
//! (`xpc_connection_set_peer_code_signing_requirement`). The host requires
//! tsubame's inference program, and in a development build that very build
//! of it (`signing::infer_requirement`): what is typed goes to it. The
//! service requires tsubame's engine host
//! (`signing::infer_client_requirement`). The host then reads who
//! answered, whose user, as XPC recorded it for the reply, must be its
//! own, and the kernel's record of the socket's other end, which must be
//! the very process whose signature XPC checked.
//!
//! Unlike the ends of the Mach service, the two are not required to be in
//! the same login session: launchd starts an XPC service in an audit
//! session of its own. What tells the two ends apart from other programs of
//! the user here is what XPC checks: the bundled service is looked up in
//! the host's own bundle, and each end's code signature must meet the
//! other's requirement.
//!
//! A service takes one request in its life, the one launchd started it
//! for: it is given the model, gives up its rights
//! (`crate::worker::lockdown`) and serves that host until the pipe closes.
//! A request that comes while it serves is refused as busy.
//!
//! The `unsafe` here is the calls into XPC; each says why it is sound.

use std::ffi::{CStr, CString, c_void};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixStream;
use std::sync::{Mutex, MutexGuard, OnceLock, mpsc};
use std::time::Duration;

use super::xpc::ffi as xpc;
use super::xpc::{
    Block, RequirementError, Xpc, checked_requirement, ignore_handler, is_type, is_unsigned_peer,
    leak_block, xpc_object_t,
};
use super::{Identity, own_identity, peer_identity};

/// The version of the exchange. A service refuses a request of another.
const VERSION: u64 = 1;

/// The request's version.
const KEY_VERSION: &CStr = c"tsubame-infer";
/// The request's model file.
const KEY_MODEL: &CStr = c"model";
/// The request's arguments: an array of strings.
const KEY_ARGUMENTS: &CStr = c"arguments";
/// The reply's socket.
const KEY_SOCKET: &CStr = c"socket";
/// Why the request was refused (one of the `REFUSED_` values).
const KEY_REFUSED: &CStr = c"refused";
/// With [`REFUSED_PEER`]: the sender and the service as the service saw
/// them (users, login sessions, process ids), for the host's log.
const KEY_DETAIL: &CStr = c"detail";
/// The message the service keeps while it serves, so that it runs with
/// the host's priority (the module's documentation): 1.
const KEY_HOLD: &CStr = c"hold";

/// The request was of another version.
const REFUSED_VERSION: u64 = 1;
/// The service already serves a host.
const REFUSED_BUSY: u64 = 2;
/// The request had no model file, or arguments that are not a short list
/// of short strings.
const REFUSED_REQUEST: u64 = 3;
/// The sender is not the service's user.
const REFUSED_PEER: u64 = 4;
/// The service could not make the socket pair, or start serving.
const REFUSED_FAILED: u64 = 5;

/// Most arguments a request may carry.
pub(crate) const MAX_ARGUMENTS: usize = 16;
/// The longest argument, in bytes.
pub(crate) const MAX_ARGUMENT_LEN: usize = 256;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn requirement_error(error: RequirementError) -> io::Error {
    match error {
        RequirementError::DoesNotParse => io::Error::new(
            io::ErrorKind::InvalidInput,
            "the code signing requirement does not parse",
        ),
        RequirementError::NoConnection => io::Error::other("XPC could not make a connection"),
    }
}

/// An XPC object of this module's: released when dropped, and a connection
/// cancelled first.
#[derive(Debug)]
struct Owned {
    object: Xpc,
    connection: bool,
}

impl Owned {
    fn connection(object: xpc_object_t) -> Owned {
        Owned {
            object: Xpc(object),
            connection: true,
        }
    }

    fn object(object: xpc_object_t) -> Owned {
        Owned {
            object: Xpc(object),
            connection: false,
        }
    }

    fn get(&self) -> xpc_object_t {
        self.object.0
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the object is live and this is the reference this module
        // holds; a connection may be cancelled more than once, and it has
        // been resumed (a suspended connection may not be released).
        unsafe {
            if self.connection {
                xpc::xpc_connection_cancel(self.object.0);
            }
            xpc::xpc_release(self.object.0);
        }
    }
}

// ---------------------------------------------------------------------------
// The host's side
// ---------------------------------------------------------------------------

/// What the service gave the host.
#[derive(Debug)]
pub(crate) struct Answer {
    /// The host's end of the pipe.
    pub(crate) stream: UnixStream,
    /// The service's process id: the process whose code signature XPC
    /// checked, and that holds the other end of the pipe.
    pub(crate) pid: u32,
    /// The connection the answer came on.
    pub(crate) kept: Kept,
}

/// The connection an answer came on, kept for as long as the service's
/// process is the host's, and cancelled when dropped.
#[derive(Debug)]
pub(crate) struct Kept {
    _connection: Owned,
}

/// Asks the inference service `name`, which is in this program's bundle,
/// for a pipe to it, handing it `file` (the model) and `args`, and waits
/// at most `timeout` for the answer. The service's code signature must
/// meet `requirement`.
pub(crate) fn ask(
    name: &str,
    requirement: &str,
    file: &File,
    args: &[String],
    timeout: Duration,
) -> io::Result<Answer> {
    let requirement = checked_requirement(requirement).map_err(requirement_error)?;
    let name = CString::new(name)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a NUL in the service's name"))?;
    let message = request(file, args)?;
    // SAFETY: `name` is NUL-terminated and outlives the call; a null queue
    // is XPC's default one. The connection is not resumed yet.
    let connection = unsafe { xpc::xpc_connection_create(name.as_ptr(), std::ptr::null_mut()) };
    if connection.is_null() {
        return Err(io::Error::other("XPC could not make a connection"));
    }
    ask_on(connection, &requirement, message, timeout)
}

/// [`ask`] on `connection`, which is new and not resumed yet, and of
/// which this takes the reference.
fn ask_on(
    connection: xpc_object_t,
    requirement: &CStr,
    message: Owned,
    timeout: Duration,
) -> io::Result<Answer> {
    // SAFETY: `connection` is live and not resumed: its requirement is set
    // once, before it is; the handler is a global block valid for ever,
    // which a connection must have to be resumed (the reply comes back to
    // the call that waits for it). It is resumed either way, and owned
    // (cancelled and released when dropped) from here on.
    let set = unsafe {
        let set =
            xpc::xpc_connection_set_peer_code_signing_requirement(connection, requirement.as_ptr());
        xpc::xpc_connection_set_event_handler(connection, ignore_handler());
        xpc::xpc_connection_resume(connection);
        set
    };
    let connection = Owned::connection(connection);
    if set != 0 {
        return Err(requirement_error(RequirementError::DoesNotParse));
    }
    // XPC's call that waits for a reply waits for as long as it takes. It
    // waits on a thread of its own, with a reference of its own to the
    // connection; given up, the connection is cancelled, which ends the
    // wait.
    // SAFETY: `connection` is live; the thread releases this reference.
    let theirs = Xpc(unsafe { xpc::xpc_retain(connection.get()) });
    let (sender, receiver) = mpsc::channel::<Xpc>();
    std::thread::Builder::new()
        .name("tsubame-infer-ask".to_string())
        .stack_size(128 * 1024)
        .spawn(move || {
            let (theirs, message) = (theirs, message);
            // SAFETY: the connection (resumed) and the message are live;
            // the reply, or an error object, is a new reference, which
            // whoever ends up with it releases.
            let reply = unsafe {
                let reply =
                    xpc::xpc_connection_send_message_with_reply_sync(theirs.0, message.get());
                xpc::xpc_release(theirs.0);
                reply
            };
            drop(message);
            if let Err(mpsc::SendError(reply)) = sender.send(Xpc(reply)) {
                // Given up on: nobody reads it.
                // SAFETY: the reply is this thread's and not used again.
                unsafe { xpc::xpc_release(reply.0) };
            }
        })?;
    let reply = match receiver.recv_timeout(timeout) {
        Ok(reply) if !reply.0.is_null() => Owned::object(reply.0),
        Ok(_) => return Err(io::Error::other("XPC gave no reply")),
        Err(_) => {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the inference service did not answer in time",
            ));
        }
    };
    let (stream, pid) = read_reply(connection.get(), reply.get())?;
    hold(connection.get());
    Ok(Answer {
        stream,
        pid,
        kept: Kept {
            _connection: connection,
        },
    })
}

/// Sends the service on `connection` the message it keeps while it serves
/// ([`KEY_HOLD`]). Without it the service still serves, at the background
/// band's priority.
fn hold(connection: xpc_object_t) {
    // SAFETY: an empty dictionary, new, owned (released when dropped).
    let message =
        Owned::object(unsafe { xpc::xpc_dictionary_create(std::ptr::null(), std::ptr::null(), 0) });
    if message.get().is_null() {
        return;
    }
    // SAFETY: `message` is a live dictionary and the key NUL-terminated;
    // `connection` is live and resumed, and XPC keeps what it sends.
    unsafe {
        xpc::xpc_dictionary_set_uint64(message.get(), KEY_HOLD.as_ptr(), 1);
        xpc::xpc_connection_send_message(connection, message.get());
    }
}

/// The request: the version, `file` and `args`.
fn request(file: &File, args: &[String]) -> io::Result<Owned> {
    let invalid = |why| io::Error::new(io::ErrorKind::InvalidInput, why);
    if args.len() > MAX_ARGUMENTS || args.iter().any(|arg| arg.len() > MAX_ARGUMENT_LEN) {
        return Err(invalid(
            "too many arguments for the inference service, or too long",
        ));
    }
    let args = args
        .iter()
        .map(|arg| CString::new(arg.as_str()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| invalid("a NUL in an argument for the inference service"))?;
    // SAFETY: a new empty dictionary and a new empty array; null arrays
    // with a count of 0.
    let (message, array) = unsafe {
        (
            Owned::object(xpc::xpc_dictionary_create(
                std::ptr::null(),
                std::ptr::null(),
                0,
            )),
            Owned::object(xpc::xpc_array_create(std::ptr::null(), 0)),
        )
    };
    if message.get().is_null() || array.get().is_null() {
        return Err(io::Error::other("XPC could not make the request"));
    }
    for arg in &args {
        // SAFETY: `arg` is NUL-terminated; the string is new, and the array
        // takes a reference of its own to it.
        unsafe {
            let string = xpc::xpc_string_create(arg.as_ptr());
            if string.is_null() {
                return Err(io::Error::other("XPC could not make the request"));
            }
            xpc::xpc_array_append_value(array.get(), string);
            xpc::xpc_release(string);
        }
    }
    // SAFETY: `message` and `array` are live; the dictionary takes a
    // reference of its own to the array, and a duplicate of the file's
    // descriptor, which stays the caller's.
    unsafe {
        xpc::xpc_dictionary_set_uint64(message.get(), KEY_VERSION.as_ptr(), VERSION);
        xpc::xpc_dictionary_set_fd(message.get(), KEY_MODEL.as_ptr(), file.as_raw_fd());
        xpc::xpc_dictionary_set_value(message.get(), KEY_ARGUMENTS.as_ptr(), array.get());
    }
    Ok(message)
}

/// What a reply on `connection` says: the host's end of the pipe and the
/// service's process id.
fn read_reply(connection: xpc_object_t, reply: xpc_object_t) -> io::Result<(UnixStream, u32)> {
    let refuse = |why| io::Error::new(io::ErrorKind::PermissionDenied, why);
    if is_unsigned_peer(reply) {
        // XPC checked the service's signature, and it does not meet the
        // requirement: whatever it sent is not read.
        return Err(refuse(
            "the inference service is not signed as tsubame's inference program",
        ));
    }
    if !is_type(reply, &raw const xpc::_xpc_type_dictionary) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "there is no inference service in this program's bundle, or it ended before it \
             answered",
        ));
    }
    // SAFETY: `reply` is a live dictionary; a missing key reads as 0.
    match unsafe { xpc::xpc_dictionary_get_uint64(reply, KEY_REFUSED.as_ptr()) } {
        0 => {}
        REFUSED_BUSY => {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "the inference service serves another request",
            ));
        }
        REFUSED_VERSION => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the inference service speaks another version of the exchange",
            ));
        }
        REFUSED_PEER => {
            // SAFETY: `reply` is a live dictionary; the string, if any, is
            // borrowed from it and NUL-terminated.
            let detail = unsafe { xpc::xpc_dictionary_get_string(reply, KEY_DETAIL.as_ptr()) };
            let detail = if detail.is_null() {
                String::new()
            } else {
                // SAFETY: as above; it lives as long as `reply`.
                let text = unsafe { CStr::from_ptr(detail) }.to_string_lossy();
                format!(" ({})", text.chars().take(200).collect::<String>())
            };
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("the inference service refused this process{detail}"),
            ));
        }
        _ => {
            return Err(io::Error::other(
                "the inference service refused the request",
            ));
        }
    }
    // Who answered, as XPC recorded it for the reply.
    // SAFETY: `connection` is live and has received the reply.
    let service = unsafe {
        Identity {
            uid: xpc::xpc_connection_get_euid(connection),
            session: Some(xpc::xpc_connection_get_asid(connection) as u32),
            pid: u32::try_from(xpc::xpc_connection_get_pid(connection)).ok(),
        }
    };
    let own = own_identity()?;
    if service.uid != own.uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "the inference service runs as another user (its {}; this host's {})",
                described(&service),
                described(&own)
            ),
        ));
    }
    let pid = service
        .pid
        .filter(|&pid| pid != 0)
        .ok_or_else(|| io::Error::other("XPC recorded no process for the inference service"))?;
    // SAFETY: `reply` is a live dictionary; the descriptor returned, if
    // any, is a new one that this function owns.
    let fd = unsafe { xpc::xpc_dictionary_dup_fd(reply, KEY_SOCKET.as_ptr()) };
    if fd < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the inference service answered without a pipe",
        ));
    }
    // SAFETY: `fd` is a descriptor this function owns and nothing else
    // does; the stream takes it over.
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    // Not handed on to programs this one starts.
    // SAFETY: `fd` is open (owned by `stream`).
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // The kernel's record of the other end: the process that made the
    // pair, which must be the one XPC checked.
    let end = peer_identity(&stream)?;
    if end.pid != Some(pid) || end.uid != own.uid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "the pipe's other end is not the process whose signature was checked (the \
                 end's {}; the service's process {pid}; this host's {})",
                described(&end),
                described(&own)
            ),
        ));
    }
    Ok((stream, pid))
}

/// A process's user, login session and id, for a message.
fn described(identity: &Identity) -> String {
    let session = identity
        .session
        .map_or("none".to_string(), |session| session.to_string());
    let pid = identity
        .pid
        .map_or("none".to_string(), |pid| pid.to_string());
    format!("user {}, session {session}, process {pid}", identity.uid)
}

// ---------------------------------------------------------------------------
// The service's side
// ---------------------------------------------------------------------------

/// What the host gave the service.
#[derive(Debug)]
pub(crate) struct Given {
    /// The service's end of the pipe.
    pub(crate) stream: UnixStream,
    /// The model file, as the host opened it.
    pub(crate) file: File,
    /// The arguments.
    pub(crate) args: Vec<String>,
}

/// What a service does with its request, on a thread of its own.
type Then = Box<dyn FnOnce(Given) + Send>;

/// What the handlers of the service share.
struct Serving {
    /// The code requirement each sender must meet.
    requirement: CString,
    /// What to do with the request, until it has come.
    then: Mutex<Option<Then>>,
    /// The handler of each sender's connection, a global block whose
    /// context is this.
    handler: OnceLock<usize>,
    /// The connection whose request is served, retained for the rest of
    /// the process's life (so no other connection gets its address).
    served: OnceLock<usize>,
    /// The message the host sent to be kept ([`KEY_HOLD`]), retained for
    /// the rest of the process's life.
    held: OnceLock<usize>,
}

/// The service of this process, for `xpc_main`'s handler, which is a plain
/// function.
static SERVING: OnceLock<&'static Serving> = OnceLock::new();

/// Runs this process as the inference service bundled with the host, which
/// launchd started for a request. `then` is called, on a thread of its
/// own, with what the first request of a program that meets `requirement`
/// gave, and the process exits with what it returns. Never returns.
pub(crate) fn serve(requirement: &str, then: Box<dyn FnOnce(Given) -> u8 + Send>) -> ! {
    let Ok(requirement) = checked_requirement(requirement) else {
        std::process::exit(2);
    };
    let serving = leak_serving(
        requirement,
        Box::new(move |given| std::process::exit(i32::from(then(given)))),
    );
    if SERVING.set(serving).is_err() {
        std::process::exit(2);
    }
    // SAFETY: `on_connection` is a function of the type `xpc_main` takes;
    // `xpc_main` checks in with launchd and never returns.
    unsafe { xpc::xpc_main(on_connection) }
}

/// A service whose senders must meet `requirement`, for the rest of the
/// process's life.
fn leak_serving(requirement: CString, then: Then) -> &'static Serving {
    let serving: &'static Serving = Box::leak(Box::new(Serving {
        requirement,
        then: Mutex::new(Some(then)),
        handler: OnceLock::new(),
        served: OnceLock::new(),
        held: OnceLock::new(),
    }));
    let block = leak_block(on_message, serving);
    let _ = serving.handler.set(block as usize);
    serving
}

/// `xpc_main`'s handler: a new sender's connection.
unsafe extern "C" fn on_connection(connection: xpc_object_t) {
    if let Some(serving) = SERVING.get() {
        // SAFETY: XPC hands the handler a new connection that is not
        // resumed yet.
        unsafe { accept(serving, connection) };
    }
}

/// Sets up a new sender's `connection` for `serving` and resumes it.
///
/// # Safety
///
/// `connection` is a live connection that has not been resumed.
unsafe fn accept(serving: &'static Serving, connection: xpc_object_t) {
    let handler = serving
        .handler
        .get()
        .map_or(std::ptr::null(), |&block| block as *const c_void);
    // SAFETY: by the caller's word the connection is live and not resumed:
    // its requirement is set once, before it is; the handler is a global
    // block valid for ever. A connection whose requirement could not be
    // set, or that has no handler, is ended rather than served.
    unsafe {
        let set = xpc::xpc_connection_set_peer_code_signing_requirement(
            connection,
            serving.requirement.as_ptr(),
        );
        xpc::xpc_connection_set_event_handler(
            connection,
            if handler.is_null() {
                ignore_handler()
            } else {
                handler
            },
        );
        xpc::xpc_connection_resume(connection);
        if set != 0 || handler.is_null() {
            xpc::xpc_connection_cancel(connection);
        }
    }
}

/// A sender's events: a request, or the end of its connection (or a
/// sender whose signature XPC refused), of which nothing is kept.
unsafe extern "C" fn on_message(block: *const Block<&'static Serving>, event: xpc_object_t) {
    // SAFETY: XPC calls a handler with the block it was given, which is a
    // leaked global block of this type.
    let serving = unsafe { (*block).context };
    if !is_type(event, &raw const xpc::_xpc_type_dictionary) {
        return;
    }
    // SAFETY: `event` is a live dictionary received on a connection.
    let peer = unsafe { xpc::xpc_dictionary_get_remote_connection(event) };
    // SAFETY: as above; a missing key reads as 0.
    if unsafe { xpc::xpc_dictionary_get_uint64(event, KEY_HOLD.as_ptr()) } == 1 {
        // SAFETY: as above.
        unsafe { keep(serving, peer, event) };
        return;
    }
    // SAFETY: as above; a reply is made only for a message that wants one.
    let reply = unsafe { xpc::xpc_dictionary_create_reply(event) };
    if peer.is_null() || reply.is_null() {
        if !reply.is_null() {
            // SAFETY: the reply was made above and is not used again.
            unsafe { xpc::xpc_release(reply) };
        }
        return;
    }
    // Who sent this message, as XPC recorded it for the message.
    // SAFETY: `peer` is the live connection the message came on.
    let sender = unsafe {
        Identity {
            uid: xpc::xpc_connection_get_euid(peer),
            session: Some(xpc::xpc_connection_get_asid(peer) as u32),
            pid: u32::try_from(xpc::xpc_connection_get_pid(peer)).ok(),
        }
    };
    // SAFETY: `event` is a live dictionary received on a connection.
    let answer = unsafe { take(serving, event, sender) };
    if answer.is_ok() {
        // SAFETY: `peer` is live; the reference taken is never released.
        let _ = serving
            .served
            .set(unsafe { xpc::xpc_retain(peer) } as usize);
    }
    match &answer {
        // SAFETY: `reply` is a live dictionary; XPC duplicates the
        // descriptor, so `theirs` may be closed afterwards (it is dropped
        // at the end of this function).
        Ok(theirs) => unsafe {
            xpc::xpc_dictionary_set_fd(reply, KEY_SOCKET.as_ptr(), theirs.as_raw_fd());
        },
        // SAFETY: `reply` is a live dictionary.
        Err(why) => unsafe {
            xpc::xpc_dictionary_set_uint64(reply, KEY_REFUSED.as_ptr(), *why);
        },
    }
    if matches!(answer, Err(REFUSED_PEER)) {
        let own = own_identity().map_or("unknown".to_string(), |own| described(&own));
        let detail = format!(
            "it saw the sender as {}; itself as {own}",
            described(&sender)
        );
        if let Ok(detail) = CString::new(detail) {
            // SAFETY: `reply` is a live dictionary; XPC copies the string.
            unsafe { xpc::xpc_dictionary_set_string(reply, KEY_DETAIL.as_ptr(), detail.as_ptr()) };
        }
    }
    // SAFETY: `peer` is live, `reply` is a reply to a message from it and is
    // not used after it is released.
    unsafe {
        xpc::xpc_connection_send_message(peer, reply);
        xpc::xpc_release(reply);
    }
    if matches!(answer, Err(REFUSED_PEER)) {
        // SAFETY: `peer` is live; cancelling ends its connection.
        unsafe { xpc::xpc_connection_cancel(peer) };
    }
}

/// Keeps `event`, a message that asks to be kept ([`KEY_HOLD`]), for the
/// rest of the process's life, if it came on `peer` and `peer` is the
/// connection whose request is served, and nothing is kept yet. Anything
/// else is let go, as XPC lets go of a message its handler did not keep.
///
/// # Safety
///
/// `event` is a live dictionary received on a connection, and `peer` the
/// connection it came on, or null.
unsafe fn keep(serving: &Serving, peer: xpc_object_t, event: xpc_object_t) {
    if peer.is_null() || serving.served.get() != Some(&(peer as usize)) {
        return;
    }
    // SAFETY: by the caller's word `event` is live; the reference taken is
    // never released.
    let _ = serving
        .held
        .get_or_init(|| unsafe { xpc::xpc_retain(event) } as usize);
}

/// Takes the request `event` of `sender`, if it is the first good one:
/// starts serving it, and returns the end of the pipe to send back.
///
/// # Safety
///
/// `event` is a live dictionary received on a connection.
unsafe fn take(
    serving: &Serving,
    event: xpc_object_t,
    sender: Identity,
) -> Result<UnixStream, u64> {
    // The user only: launchd gives this process a login session of its
    // own (the module's documentation).
    if sender.uid != own_identity().map_err(|_| REFUSED_FAILED)?.uid {
        return Err(REFUSED_PEER);
    }
    // SAFETY: by the caller's word `event` is a live dictionary; a missing
    // key reads as 0.
    if unsafe { xpc::xpc_dictionary_get_uint64(event, KEY_VERSION.as_ptr()) } != VERSION {
        return Err(REFUSED_VERSION);
    }
    let mut then = lock(&serving.then);
    if then.is_none() {
        return Err(REFUSED_BUSY);
    }
    // SAFETY: as above; the descriptor returned, if any, is a new one that
    // this function owns, and the file takes it over.
    let file = match unsafe { xpc::xpc_dictionary_dup_fd(event, KEY_MODEL.as_ptr()) } {
        fd if fd >= 0 => unsafe { File::from_raw_fd(fd) },
        _ => return Err(REFUSED_REQUEST),
    };
    // SAFETY: as above.
    let args = unsafe { arguments(event) }.ok_or(REFUSED_REQUEST)?;
    let (ours, theirs) = UnixStream::pair().map_err(|_| REFUSED_FAILED)?;
    let Some(then) = then.take() else {
        return Err(REFUSED_BUSY);
    };
    // Busy from now on: launchd does not end the process for being idle.
    // SAFETY: no preconditions.
    unsafe { xpc::xpc_transaction_begin() };
    let given = Given {
        stream: ours,
        file,
        args,
    };
    let started = std::thread::Builder::new()
        .name("tsubame-infer-serve".to_string())
        .spawn(move || then(given));
    if started.is_err() {
        // Nothing can be served, and there is no second request.
        std::process::exit(1);
    }
    Ok(theirs)
}

/// The arguments of the request `event`, if they are an array of at most
/// [`MAX_ARGUMENTS`] strings of at most [`MAX_ARGUMENT_LEN`] bytes of
/// UTF-8.
///
/// # Safety
///
/// `event` is a live dictionary.
unsafe fn arguments(event: xpc_object_t) -> Option<Vec<String>> {
    // SAFETY: by the caller's word `event` is a live dictionary; the value,
    // if any, is borrowed from it, and lives as long as it.
    let array = unsafe { xpc::xpc_dictionary_get_value(event, KEY_ARGUMENTS.as_ptr()) };
    if array.is_null() || !is_type(array, &raw const xpc::_xpc_type_array) {
        return None;
    }
    // SAFETY: `array` is a live array.
    let count = unsafe { xpc::xpc_array_get_count(array) };
    if count > MAX_ARGUMENTS {
        return None;
    }
    (0..count)
        .map(|index| {
            // SAFETY: `array` is a live array and `index` within it; the
            // string, if it is one, is borrowed from it and NUL-terminated.
            let string = unsafe { xpc::xpc_array_get_string(array, index) };
            if string.is_null() {
                return None;
            }
            // SAFETY: as above.
            let bytes = unsafe { CStr::from_ptr(string) }.to_bytes();
            if bytes.len() > MAX_ARGUMENT_LEN {
                return None;
            }
            String::from_utf8(bytes.to_vec()).ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::time::Instant;

    use super::*;

    /// This test program's code signing identifier, as `codesign` shows
    /// it: the linker signs it ad hoc.
    fn own_identifier() -> String {
        let exe = std::env::current_exe().unwrap();
        let output = std::process::Command::new("/usr/bin/codesign")
            .args(["--display", "--verbose=3"])
            .arg(&exe)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        text.lines()
            .find_map(|line| line.strip_prefix("Identifier="))
            .unwrap_or_else(|| panic!("codesign shows no identifier for {exe:?}: {text}"))
            .to_string()
    }

    /// A requirement this test program meets.
    fn met() -> CString {
        CString::new(format!("identifier \"{}\"", own_identifier())).unwrap()
    }

    /// A requirement no program of this test meets.
    const UNMET: &CStr = c"identifier \"io.github.tattsun.tsubame.test.nobody\"";

    /// An anonymous XPC listener served as the inference service is, whose
    /// senders must meet `senders`, and that hands what it is given to the
    /// channel returned: the exchange without launchd.
    fn anonymous(senders: &CStr) -> (mpsc::Receiver<Given>, Listener) {
        let (given, listener, _) = anonymous_serving(senders);
        (given, listener)
    }

    /// [`anonymous`], with the service's state.
    fn anonymous_serving(senders: &CStr) -> (mpsc::Receiver<Given>, Listener, &'static Serving) {
        let (handed, given) = mpsc::channel();
        let handed = Mutex::new(handed);
        let serving = leak_serving(
            senders.to_owned(),
            Box::new(move |given| {
                let _ = lock(&handed).send(given);
            }),
        );
        unsafe extern "C" fn on_listener(
            block: *const Block<&'static Serving>,
            event: xpc_object_t,
        ) {
            // SAFETY: the block this test made, whose context is a leaked
            // service; a connection event is a new connection, not resumed.
            unsafe {
                if is_type(event, &raw const xpc::_xpc_type_connection) {
                    accept((*block).context, event);
                }
            }
        }
        let handler = leak_block(on_listener, serving);
        // SAFETY: null name and queue: an anonymous listener on XPC's
        // default queue, resumed with a global block valid for ever, and
        // kept for the rest of the test program's life; the endpoint is a
        // new object of this test's.
        let endpoint = unsafe {
            let listener = xpc::xpc_connection_create(std::ptr::null(), std::ptr::null_mut());
            assert!(!listener.is_null());
            xpc::xpc_connection_set_event_handler(listener, handler);
            xpc::xpc_connection_resume(listener);
            xpc::xpc_endpoint_create(listener)
        };
        (given, Listener(Owned::object(endpoint)), serving)
    }

    /// Waits up to [`WAIT`] for the service to keep a message.
    fn kept(serving: &Serving) -> bool {
        let started = Instant::now();
        while started.elapsed() < WAIT {
            if serving.held.get().is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// The endpoint of a listener of [`anonymous`].
    struct Listener(Owned);

    impl Listener {
        /// A new client connection to the listener, not resumed.
        fn client(&self) -> xpc_object_t {
            // SAFETY: the endpoint is live; the connection is new.
            unsafe { xpc::xpc_connection_create_from_endpoint(self.0.get()) }
        }
    }

    fn model() -> File {
        let path = std::env::temp_dir().join(format!(
            "tsubame-infer-model-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, b"weights").unwrap();
        let file = File::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        file
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    fn a_request() -> Owned {
        request(&model(), &args(&["--model", "m"])).unwrap()
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn the_service_gets_the_model_and_the_arguments_and_the_host_a_pipe_to_it() {
        let (given, listener) = anonymous(&met());
        let sent = args(&["--model", "zenz-v3.2-small", "--threads", "2"]);
        let request = request(&model(), &sent).unwrap();
        let answer = ask_on(listener.client(), &met(), request, WAIT).expect("an answer");
        // The service is this process here: XPC checked its signature, and
        // it made the pipe.
        assert_eq!(answer.pid, std::process::id());
        let mut given = given.recv_timeout(WAIT).expect("the request, handed on");
        assert_eq!(given.args, sent);
        let mut weights = String::new();
        given.file.read_to_string(&mut weights).unwrap();
        assert_eq!(weights, "weights");
        (&answer.stream).write_all(b"ping").unwrap();
        let mut got = [0u8; 4];
        given.stream.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
        // The host's end is not handed on to programs it starts.
        // SAFETY: the descriptor is open, owned by the stream.
        let flags = unsafe { libc::fcntl(answer.stream.as_raw_fd(), libc::F_GETFD) };
        assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
        // The pipe closes when the host lets go of it.
        drop(answer);
        let mut rest = Vec::new();
        assert_eq!(given.stream.read_to_end(&mut rest).unwrap(), 0);
    }

    /// Whether a descriptor that XPC hands out (`xpc_dictionary_dup_fd`) is
    /// already closed on exec, before `read_reply` makes sure of it:
    /// measured and reported, not required. A host that asks the service
    /// starts no program meanwhile: it starts none at all, and the sandbox
    /// of a host that keeps to its bundle refuses it one.
    #[test]
    fn what_xpc_hands_out_is_reported_as_closed_on_exec_or_not() {
        let (end, _other) = UnixStream::pair().unwrap();
        // SAFETY: a new dictionary, released below; the key is
        // NUL-terminated; `end` stays open while XPC duplicates it, and the
        // descriptor XPC returns is this test's to close.
        unsafe {
            let dictionary = xpc::xpc_dictionary_create(std::ptr::null(), std::ptr::null(), 0);
            xpc::xpc_dictionary_set_fd(dictionary, c"end".as_ptr(), end.as_raw_fd());
            let fd = xpc::xpc_dictionary_dup_fd(dictionary, c"end".as_ptr());
            assert!(fd >= 0);
            let flags = libc::fcntl(fd, libc::F_GETFD);
            println!(
                "xpc_dictionary_dup_fd: closed on exec already: {}",
                flags & libc::FD_CLOEXEC == libc::FD_CLOEXEC
            );
            libc::close(fd);
            xpc::xpc_release(dictionary);
        }
    }

    #[test]
    fn the_service_keeps_the_hosts_message_while_it_serves() {
        let (given, listener, serving) = anonymous_serving(&met());
        let answer = ask_on(listener.client(), &met(), a_request(), WAIT).expect("an answer");
        assert!(given.recv_timeout(WAIT).is_ok());
        assert!(
            kept(serving),
            "the message sent after the answer was not kept"
        );
        let held = serving.held.get().copied();
        // A second one changes nothing.
        hold(answer.kept._connection.get());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(serving.held.get().copied(), held);
        drop(answer);
    }

    #[test]
    fn a_message_to_keep_from_a_connection_not_served_is_let_go() {
        let (given, listener, serving) = anonymous_serving(&met());
        let connection = listener.client();
        // SAFETY: a new connection, not resumed: its requirement is set and
        // it is resumed, owned (cancelled and released when dropped).
        let connection = unsafe {
            xpc::xpc_connection_set_peer_code_signing_requirement(connection, met().as_ptr());
            xpc::xpc_connection_set_event_handler(connection, ignore_handler());
            xpc::xpc_connection_resume(connection);
            Owned::connection(connection)
        };
        hold(connection.get());
        // A request of another version, refused: the service has handled
        // the message before it (one connection's messages come in turn).
        let request = a_request();
        // SAFETY: `request` is a live dictionary; the key is NUL-terminated.
        unsafe { xpc::xpc_dictionary_set_uint64(request.get(), KEY_VERSION.as_ptr(), VERSION + 1) };
        // SAFETY: the connection is live and resumed; the reply is a new
        // reference, owned.
        let reply = Owned::object(unsafe {
            xpc::xpc_connection_send_message_with_reply_sync(connection.get(), request.get())
        });
        // SAFETY: `reply` is live; a missing key reads as 0.
        let refused = unsafe { xpc::xpc_dictionary_get_uint64(reply.get(), KEY_REFUSED.as_ptr()) };
        assert_eq!(refused, REFUSED_VERSION);
        assert!(given.try_recv().is_err());
        assert!(
            serving.held.get().is_none(),
            "kept from a connection not served"
        );
    }

    #[test]
    fn a_service_takes_one_request_in_its_life() {
        let (given, listener) = anonymous(&met());
        let first = ask_on(listener.client(), &met(), a_request(), WAIT).expect("an answer");
        assert!(given.recv_timeout(WAIT).is_ok());
        // Another connection, as after a restart of the host's lane while
        // this process still runs.
        let error = ask_on(listener.client(), &met(), a_request(), WAIT).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ResourceBusy, "{error}");
        assert!(given.try_recv().is_err());
        drop(first);
    }

    #[test]
    fn a_service_whose_signature_does_not_meet_the_requirement_is_not_used() {
        // Whether the service gets the request before XPC looks at who
        // answers is XPC's affair: the host uses nothing it sends.
        let (_given, listener) = anonymous(&met());
        let error = ask_on(listener.client(), UNMET, a_request(), WAIT).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        assert!(
            error
                .to_string()
                .contains("not signed as tsubame's inference program"),
            "{error}"
        );
    }

    #[test]
    fn a_host_whose_signature_does_not_meet_the_requirement_gets_nothing() {
        let (given, listener) = anonymous(UNMET);
        let started = Instant::now();
        // XPC drops the request; the host gives up on it.
        let error = ask_on(
            listener.client(),
            &met(),
            a_request(),
            Duration::from_secs(2),
        )
        .unwrap_err();
        eprintln!(
            "the refused request ended after {:?}: {error}",
            started.elapsed()
        );
        assert!(given.try_recv().is_err());
    }

    #[test]
    fn requirements_that_do_not_parse_are_refused() {
        let (_, listener) = anonymous(&met());
        let error = ask_on(listener.client(), c"identifier", a_request(), WAIT).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
        for good in [
            crate::transport::signing::infer_requirement(None),
            crate::transport::signing::infer_client_requirement(),
        ] {
            assert!(checked_requirement(&good).is_ok(), "{good}");
        }
    }

    #[test]
    fn requests_are_checked() {
        let file = model();
        assert!(request(&file, &args(&["--model", "m"])).is_ok());
        let long = "x".repeat(MAX_ARGUMENT_LEN + 1);
        let many = vec!["x".to_string(); MAX_ARGUMENTS + 1];
        for bad in [args(&[&long]), many, args(&["a\0b"])] {
            assert_eq!(
                request(&file, &bad).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
}
