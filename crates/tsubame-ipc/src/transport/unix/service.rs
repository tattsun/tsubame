//! macOS: connections handed out through a Mach service that launchd keeps
//! for the host.
//!
//! App Sandbox lets a program connect only to Unix sockets inside its own
//! container or an app group's container, and no entitlement lifts that.
//! The host's socket is in the user's temporary directory, which a
//! sandboxed program of tsubame (the input method, the settings app)
//! cannot reach. So the host, started by launchd as a per-user agent, also
//! serves a Mach service that its job's property list declares
//! (`MachServices`). A sandboxed program looks the service up, which an
//! exception entitlement naming it allows, and asks it for a connection.
//! The host checks who asks, makes a fresh socket pair, keeps one end as a
//! connection like any other and sends the other end back in the reply.
//! From there the ordinary protocol runs over the socket. Looking the
//! service up also has launchd start the host if it is not running.
//!
//! The rule is the socket's, the same user in the same login session, and
//! one more: each end checks the other's code signature
//! (`xpc_connection_set_peer_code_signing_requirement`, with the
//! requirements of [`signing`](crate::transport::signing)). Any program of
//! the user could otherwise serve the name in the input method's place
//! and be handed every key typed, which macOS guards with the Input
//! Monitoring permission (security review of 2026-12-16, M1). The host
//! reads the sender of each request (its effective user id and audit
//! session, as XPC reports them for the message) and XPC checks its
//! signature; the client has XPC check the service's signature, reads the
//! same of the service from the reply, and then reads the kernel's record
//! of the socket's other end as for any connection, which must be the
//! very process whose signature was checked.
//!
//! The exchange is one XPC message each way: the request carries
//! [`KEY_VERSION`], the reply either a socket ([`KEY_SOCKET`]) or why it was
//! refused ([`KEY_REFUSED`]).
//!
//! XPC takes its event handlers as blocks. Without a dependency for them,
//! the handlers here are written out as *global* blocks, which the block
//! runtime never copies or frees: a fixed header (clang's "Block
//! Implementation Specification") followed by data of this module's own,
//! which only the handler reads. One is made for each served name and lives
//! as long as the process.
//!
//! The `unsafe` here is the calls into XPC and the block layout; each call
//! says why it is sound.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_int, c_void};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use super::{Identity, TransportError, check_peer, own_identity};
use crate::transport::{LATE_ANSWER_KEPT_FOR, signing};

/// The version of the exchange. A host refuses a request of another.
const VERSION: u64 = 1;

/// The request's version.
const KEY_VERSION: &CStr = c"tsubame";
/// The reply's socket.
const KEY_SOCKET: &CStr = c"socket";
/// Why the request was refused (one of the `REFUSED_` values).
const KEY_REFUSED: &CStr = c"refused";

/// The request was of another version.
const REFUSED_VERSION: u64 = 1;
/// The host is not taking connections (its listener is closed).
const REFUSED_CLOSED: u64 = 2;
/// The sender is not the host's user, or not in its login session.
const REFUSED_PEER: u64 = 3;
/// The host could not make the socket pair.
const REFUSED_FAILED: u64 = 4;

/// Longest a name may be. launchd's own limit is 128 bytes.
const MAX_NAME_LEN: usize = 127;

/// Whether `name` can name a Mach service here: reverse-DNS style, ASCII
/// letters, digits, `.`, `-` and `_`, starting with a letter.
pub(in crate::transport) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// The parts of `<xpc/xpc.h>` and `<Block.h>` that are used.
#[allow(non_upper_case_globals, non_camel_case_types)]
mod xpc {
    use std::ffi::{c_char, c_int, c_void};

    pub type xpc_object_t = *mut c_void;
    pub type xpc_type_t = *const c_void;

    /// Something only ever used by its address.
    #[repr(C)]
    pub struct Opaque {
        _private: [u8; 0],
    }

    /// `XPC_CONNECTION_MACH_SERVICE_LISTENER`.
    pub const MACH_SERVICE_LISTENER: u64 = 1;

    // Part of libSystem, which every program links.
    unsafe extern "C" {
        /// `XPC_TYPE_CONNECTION` is its address.
        pub static _xpc_type_connection: Opaque;
        /// `XPC_TYPE_DICTIONARY` is its address.
        pub static _xpc_type_dictionary: Opaque;
        /// `XPC_ERROR_CONNECTION_INVALID` is its address.
        pub static _xpc_error_connection_invalid: Opaque;
        /// `XPC_ERROR_PEER_CODE_SIGNING_REQUIREMENT` is its address: a peer
        /// does not meet the connection's code signing requirement.
        pub static _xpc_error_peer_code_signing_requirement: Opaque;
        /// The class of blocks that are never copied or freed.
        pub static _NSConcreteGlobalBlock: Opaque;

        pub fn xpc_connection_create_mach_service(
            name: *const c_char,
            targetq: *mut c_void,
            flags: u64,
        ) -> xpc_object_t;
        pub fn xpc_connection_set_event_handler(connection: xpc_object_t, handler: *const c_void);
        /// Has XPC check every message of the connection's peer against a
        /// code requirement (Apple's requirement language). 0 if it is
        /// set; an error at once if the requirement does not parse. At
        /// most once per connection, before it is resumed.
        pub fn xpc_connection_set_peer_code_signing_requirement(
            connection: xpc_object_t,
            requirement: *const c_char,
        ) -> c_int;
        pub fn xpc_connection_resume(connection: xpc_object_t);
        pub fn xpc_connection_cancel(connection: xpc_object_t);
        pub fn xpc_connection_send_message(connection: xpc_object_t, message: xpc_object_t);
        pub fn xpc_connection_send_message_with_reply_sync(
            connection: xpc_object_t,
            message: xpc_object_t,
        ) -> xpc_object_t;
        pub fn xpc_connection_get_euid(connection: xpc_object_t) -> u32;
        pub fn xpc_connection_get_asid(connection: xpc_object_t) -> i32;
        pub fn xpc_connection_get_pid(connection: xpc_object_t) -> i32;
        pub fn xpc_get_type(object: xpc_object_t) -> xpc_type_t;
        pub fn xpc_dictionary_create(
            keys: *const *const c_char,
            values: *const xpc_object_t,
            count: usize,
        ) -> xpc_object_t;
        pub fn xpc_dictionary_create_reply(original: xpc_object_t) -> xpc_object_t;
        pub fn xpc_dictionary_get_remote_connection(dictionary: xpc_object_t) -> xpc_object_t;
        pub fn xpc_dictionary_set_uint64(dictionary: xpc_object_t, key: *const c_char, value: u64);
        pub fn xpc_dictionary_get_uint64(dictionary: xpc_object_t, key: *const c_char) -> u64;
        pub fn xpc_dictionary_set_fd(dictionary: xpc_object_t, key: *const c_char, fd: c_int);
        pub fn xpc_dictionary_dup_fd(dictionary: xpc_object_t, key: *const c_char) -> c_int;
        pub fn xpc_release(object: xpc_object_t);
    }

    unsafe extern "C" {
        pub fn xpc_connection_create(name: *const c_char, targetq: *mut c_void) -> xpc_object_t;
    }

    #[cfg(test)]
    unsafe extern "C" {
        pub fn xpc_endpoint_create(connection: xpc_object_t) -> xpc_object_t;
        pub fn xpc_connection_create_from_endpoint(endpoint: xpc_object_t) -> xpc_object_t;
    }
}

use xpc::xpc_object_t;

/// `BLOCK_IS_GLOBAL`: the runtime neither copies nor frees the block.
const BLOCK_IS_GLOBAL: c_int = 1 << 28;

/// The descriptor of a block: its size. Global blocks have no helpers.
#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

/// A block of the type `void (^)(xpc_object_t)`, with `T` after the
/// header, where the handler finds it.
#[repr(C)]
struct Block<T> {
    isa: *const c_void,
    flags: c_int,
    reserved: c_int,
    invoke: unsafe extern "C" fn(*const Block<T>, xpc_object_t),
    descriptor: *const BlockDescriptor,
    context: T,
}

/// Makes a global block that calls `invoke` with `context`, for the rest
/// of the process's life. The pointer is what XPC takes as a handler.
fn leak_block<T: 'static>(
    invoke: unsafe extern "C" fn(*const Block<T>, xpc_object_t),
    context: T,
) -> *const c_void {
    let descriptor = Box::leak(Box::new(BlockDescriptor {
        reserved: 0,
        size: size_of::<Block<T>>(),
    }));
    let block = Box::leak(Box::new(Block {
        isa: (&raw const xpc::_NSConcreteGlobalBlock).cast(),
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke,
        descriptor,
        context,
    }));
    (block as *const Block<T>).cast()
}

/// An XPC object handed between threads. XPC objects may be used from any
/// thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Xpc(xpc_object_t);

// SAFETY: XPC objects are reference-counted and thread-safe; this is a
// pointer to one, used under the rules of the code that holds it.
unsafe impl Send for Xpc {}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether `object` is of the XPC type at `kind`.
fn is_type(object: xpc_object_t, kind: *const xpc::Opaque) -> bool {
    // SAFETY: `object` is a live XPC object handed to this module by XPC.
    let actual = unsafe { xpc::xpc_get_type(object) };
    std::ptr::eq(actual, kind.cast())
}

/// Whether `object` is `XPC_ERROR_CONNECTION_INVALID`.
fn is_invalid(object: xpc_object_t) -> bool {
    std::ptr::eq(
        object.cast_const(),
        (&raw const xpc::_xpc_error_connection_invalid).cast(),
    )
}

/// Whether `object` is `XPC_ERROR_PEER_CODE_SIGNING_REQUIREMENT`.
fn is_unsigned_peer(object: xpc_object_t) -> bool {
    std::ptr::eq(
        object.cast_const(),
        (&raw const xpc::_xpc_error_peer_code_signing_requirement).cast(),
    )
}

/// Why a sender is refused when it does not meet the requirement.
const NOT_SIGNED: &str = "the peer is not signed as a program of tsubame";

/// `requirement` as XPC takes it, if XPC can parse it: tried on a
/// connection of its own, which is then cancelled.
fn checked_requirement(requirement: &str) -> Result<CString, TransportError> {
    const INVALID: TransportError =
        TransportError::InvalidEndpoint("the code signing requirement does not parse");
    let requirement = CString::new(requirement).map_err(|_| INVALID)?;
    // SAFETY: null name and queue: a new anonymous listener of this
    // function's, on XPC's default queue.
    let connection = unsafe { xpc::xpc_connection_create(std::ptr::null(), std::ptr::null_mut()) };
    if connection.is_null() {
        return Err(TransportError::ServiceUnavailable(
            "XPC could not make a connection",
        ));
    }
    // SAFETY: `connection` is live and not resumed, and the requirement is
    // set on it once; it is resumed (a suspended connection may not be
    // released), cancelled and released, and not used after that.
    let set = unsafe {
        let set =
            xpc::xpc_connection_set_peer_code_signing_requirement(connection, requirement.as_ptr());
        xpc::xpc_connection_set_event_handler(connection, ignore_handler());
        xpc::xpc_connection_resume(connection);
        xpc::xpc_connection_cancel(connection);
        xpc::xpc_release(connection);
        set
    };
    if set == 0 {
        Ok(requirement)
    } else {
        Err(INVALID)
    }
}

// ---------------------------------------------------------------------------
// The host's side
// ---------------------------------------------------------------------------

/// What the service has for the listener's `accept`.
#[derive(Debug)]
pub(super) enum Handed {
    /// A connection, with who asked for it.
    Connection(UnixStream, Identity),
    /// Somebody asked who may not have one.
    Rejected(&'static str),
    /// The service cannot be served: launchd gave this process no such
    /// name.
    Unavailable(&'static str),
}

/// What the service hands to one listener.
#[derive(Debug)]
pub(super) struct Inbox {
    queue: Mutex<VecDeque<Handed>>,
    /// Readable while something waits in `queue`.
    signal: UnixStream,
    notify: UnixStream,
    /// The host's own identity, which each sender must match.
    own: Identity,
}

/// Most connections handed out and not yet accepted. More requests than
/// that are refused until the listener catches up.
const MAX_WAITING: usize = 64;

impl Inbox {
    fn new(own: Identity) -> io::Result<Inbox> {
        let (signal, notify) = UnixStream::pair()?;
        signal.set_nonblocking(true)?;
        notify.set_nonblocking(true)?;
        Ok(Inbox {
            queue: Mutex::new(VecDeque::new()),
            signal,
            notify,
            own,
        })
    }

    /// The descriptor that becomes readable when something waits.
    pub(super) fn signal_fd(&self) -> c_int {
        self.signal.as_raw_fd()
    }

    fn push(&self, handed: Handed) -> bool {
        let mut queue = lock(&self.queue);
        if queue.len() >= MAX_WAITING {
            return false;
        }
        queue.push_back(handed);
        // If the write does not fit, the listener has been told many times.
        let _ = (&self.notify).write(&[1]);
        true
    }

    /// Tells the listener a sender was refused, once for a run of the same
    /// refusal: a sender that keeps asking is not to fill the queue.
    fn reject(&self, why: &'static str) {
        let repeated = matches!(
            lock(&self.queue).back(),
            Some(Handed::Rejected(last)) if *last == why
        );
        if !repeated {
            self.push(Handed::Rejected(why));
        }
    }

    /// The next thing waiting, if any. Never blocks.
    pub(super) fn take(&self) -> Option<Handed> {
        let mut queue = lock(&self.queue);
        let handed = queue.pop_front();
        if queue.is_empty() {
            // Every notice so far is accounted for.
            let mut sink = [0u8; 64];
            while matches!((&self.signal).read(&mut sink), Ok(n) if n > 0) {}
        }
        handed
    }

    /// Makes a connection for a sender that passed the checks, or says why
    /// not. Who asks is checked first: a stranger learns nothing, not even
    /// that its version is not this one.
    fn hand_out(&self, version: u64, sender: Identity) -> Result<UnixStream, u64> {
        if let Err(why) = check_peer(&self.own, &sender) {
            self.reject(why);
            return Err(REFUSED_PEER);
        }
        if version != VERSION {
            return Err(REFUSED_VERSION);
        }
        let (ours, theirs) = UnixStream::pair().map_err(|_| REFUSED_FAILED)?;
        if self.push(Handed::Connection(ours, sender)) {
            Ok(theirs)
        } else {
            Err(REFUSED_FAILED)
        }
    }
}

/// What the handlers of one served name share: the listener it hands to,
/// the handler for each sender's connection, and what each sender's code
/// signature must meet.
struct Service {
    inbox: Mutex<Weak<Inbox>>,
    /// The block for the connections of senders; its context is this
    /// service.
    peer_handler: Mutex<*const c_void>,
    /// The code requirement each sender must meet
    /// ([`signing::client_requirement`]).
    requirement: CString,
}

// SAFETY: the pointer is to a leaked global block, never freed or changed.
unsafe impl Send for Service {}
// SAFETY: as above; the pointer is only read.
unsafe impl Sync for Service {}

/// The names this process serves, each with what its handlers share. A
/// name is served for the rest of the process's life; a listener that is
/// bound again takes over its predecessor's.
static SERVED: Mutex<Vec<(String, &'static Service)>> = Mutex::new(Vec::new());

/// Starts serving the Mach service `name` for the listener that will take
/// connections from the inbox returned. The name must be one that launchd
/// keeps for this process (its job's `MachServices`); if it is not, the
/// inbox reports [`Handed::Unavailable`] once XPC says so.
pub(super) fn serve(name: &str, own: Identity) -> Result<Arc<Inbox>, TransportError> {
    if !valid_name(name) {
        return Err(TransportError::InvalidEndpoint(
            "a Mach service name is 1 to 127 ASCII letters, digits, '.', '-' or '_'",
        ));
    }
    let requirement = checked_requirement(&signing::client_requirement())?;
    let inbox = Arc::new(Inbox::new(own)?);
    let mut served = lock(&SERVED);
    if let Some((_, service)) = served.iter().find(|(served, _)| served == name) {
        let mut current = lock(&service.inbox);
        if current.upgrade().is_some() {
            return Err(TransportError::AlreadyRunning);
        }
        *current = Arc::downgrade(&inbox);
        return Ok(inbox);
    }
    let service: &'static Service = Box::leak(Box::new(Service {
        inbox: Mutex::new(Arc::downgrade(&inbox)),
        peer_handler: Mutex::new(std::ptr::null()),
        requirement,
    }));
    *lock(&service.peer_handler) = leak_block(on_peer_event, service);
    let cname =
        CString::new(name).map_err(|_| TransportError::InvalidEndpoint("a NUL in the name"))?;
    // SAFETY: `cname` is a NUL-terminated string that outlives the call; a
    // null queue means XPC's default one.
    let listener = unsafe {
        xpc::xpc_connection_create_mach_service(
            cname.as_ptr(),
            std::ptr::null_mut(),
            xpc::MACH_SERVICE_LISTENER,
        )
    };
    if listener.is_null() {
        return Err(TransportError::ServiceUnavailable(
            "XPC could not make a listener for the Mach service",
        ));
    }
    listen(listener, service);
    served.push((name.to_string(), service));
    Ok(inbox)
}

/// Sets the handlers of `listener`, a listening XPC connection, and starts
/// it. The connection is kept for the rest of the process's life.
fn listen(listener: xpc_object_t, service: &'static Service) {
    let handler = leak_block(on_listener_event, service);
    // SAFETY: `listener` is a live connection that has not been resumed;
    // `handler` is a global block of the type XPC expects, valid for ever.
    unsafe {
        xpc::xpc_connection_set_event_handler(listener, handler);
        xpc::xpc_connection_resume(listener);
    }
}

/// The listener's events: a new sender's connection, or an error.
unsafe extern "C" fn on_listener_event(block: *const Block<&'static Service>, event: xpc_object_t) {
    // SAFETY: XPC calls a handler with the block it was given, which is a
    // leaked global block of this type.
    let service = unsafe { (*block).context };
    if is_type(event, &raw const xpc::_xpc_type_connection) {
        let handler = *lock(&service.peer_handler);
        // SAFETY: `event` is the new connection, live for this call and kept
        // by XPC once resumed, and not resumed yet: its requirement is set
        // once, before it is; `handler` is a global block valid for ever.
        // The requirement parsed when the service started, so it is set;
        // if it were not, the connection is ended rather than served
        // without it.
        unsafe {
            let set = xpc::xpc_connection_set_peer_code_signing_requirement(
                event,
                service.requirement.as_ptr(),
            );
            xpc::xpc_connection_set_event_handler(event, handler);
            xpc::xpc_connection_resume(event);
            if set != 0 {
                xpc::xpc_connection_cancel(event);
            }
        }
    } else if is_invalid(event)
        && let Some(inbox) = lock(&service.inbox).upgrade()
    {
        // launchd has no such service for this process: it was not
        // started by its job, or the job does not declare the name.
        inbox.push(Handed::Unavailable(
            "launchd keeps no such Mach service for this process",
        ));
    }
}

/// A sender's events: a request, or the end of its connection.
unsafe extern "C" fn on_peer_event(block: *const Block<&'static Service>, event: xpc_object_t) {
    // SAFETY: as in `on_listener_event`.
    let service = unsafe { (*block).context };
    if !is_type(event, &raw const xpc::_xpc_type_dictionary) {
        // A sender whose code signature does not meet the requirement: XPC
        // drops its messages and says so here. Otherwise the end of a
        // sender's connection, of which nothing is kept.
        if is_unsigned_peer(event)
            && let Some(inbox) = lock(&service.inbox).upgrade()
        {
            inbox.reject(NOT_SIGNED);
        }
        return;
    }
    // SAFETY: `event` is a live dictionary received on a connection.
    let peer = unsafe { xpc::xpc_dictionary_get_remote_connection(event) };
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
    // SAFETY: `event` is a live dictionary; a missing key reads as 0.
    let version = unsafe { xpc::xpc_dictionary_get_uint64(event, KEY_VERSION.as_ptr()) };
    let answer = match lock(&service.inbox).upgrade() {
        Some(inbox) => inbox.hand_out(version, sender),
        None => Err(REFUSED_CLOSED),
    };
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
    // SAFETY: `peer` is live, `reply` is a reply to a message from it and is
    // not used after it is released.
    unsafe {
        xpc::xpc_connection_send_message(peer, reply);
        xpc::xpc_release(reply);
    }
    if matches!(answer, Err(REFUSED_PEER)) {
        // Nothing more for a stranger.
        // SAFETY: `peer` is live; cancelling ends its connection.
        unsafe { xpc::xpc_connection_cancel(peer) };
    }
}

// ---------------------------------------------------------------------------
// The client's side
// ---------------------------------------------------------------------------

/// Why a request got no connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// No such service could be reached: launchd has none of that name
    /// for this process, the sandbox does not let it be looked up, or the
    /// host ended before it answered.
    Absent,
    /// The request was given up for want of an answer.
    NoAnswer,
    /// The host refused it (one of the `REFUSED_` values).
    Refused(u64),
    /// The service runs as another user or in another login session.
    Stranger,
    /// The service's code signature does not meet the requirement: it is
    /// not tsubame's engine host.
    Impostor,
    /// The reply had no socket in it.
    NoSocket,
    /// The system failed: no thread, no connection object, no descriptor.
    Failed,
}

impl Refusal {
    fn error(self) -> TransportError {
        match self {
            Refusal::Absent | Refusal::Refused(REFUSED_CLOSED) => TransportError::NotRunning,
            Refusal::NoAnswer => TransportError::TimedOut,
            Refusal::Refused(REFUSED_PEER) => {
                TransportError::Forbidden("the host's Mach service refused this process")
            }
            Refusal::Refused(REFUSED_VERSION) => TransportError::Untrusted(
                "the host's Mach service speaks another version of the exchange",
            ),
            Refusal::Refused(_) | Refusal::Failed => {
                TransportError::Io(io::Error::other("the host could not hand out a connection"))
            }
            Refusal::Stranger => TransportError::Untrusted(
                "the Mach service runs as another user or in another login session",
            ),
            Refusal::Impostor => {
                TransportError::Untrusted("the Mach service is not signed as tsubame's engine host")
            }
            Refusal::NoSocket => {
                TransportError::Untrusted("the Mach service answered without a connection")
            }
        }
    }
}

/// A request on its way.
#[derive(Debug)]
struct Asking {
    started: Instant,
    connection: Xpc,
    /// Set when the request was given up and its connection cancelled.
    given_up: bool,
}

/// The requests of this process. One at a time: a frontend asks again only
/// when the answer to the last one has been taken, or was kept too long.
#[derive(Debug, Default)]
struct Client {
    asking: Option<Asking>,
    /// The answer to the last request, until taken.
    answer: Option<Answer>,
}

/// An answer, kept until a call takes it.
#[derive(Debug)]
struct Answer {
    /// The service and requirement the request was made with ([`asked`]).
    asked: String,
    /// When it came.
    came: Instant,
    result: Result<Given, Refusal>,
}

impl Answer {
    /// Whether a call made now may take it: one that is older than
    /// [`LATE_ANSWER_KEPT_FOR`] is dropped and the service asked again, as
    /// the host has most likely closed its end of the socket by then.
    fn usable(&self, key: &str) -> bool {
        self.asked == key && self.came.elapsed() < LATE_ANSWER_KEPT_FOR
    }
}

/// What the service gave a client: one end of the socket pair, and the
/// process id of the host whose code signature XPC checked.
type Given = (UnixStream, u32);

/// What an answer is kept under: the service asked, and what its host had
/// to meet.
fn asked(name: &str, requirement: &CStr) -> String {
    format!("{name}\n{}", requirement.to_string_lossy())
}

static CLIENT: Mutex<Client> = Mutex::new(Client {
    asking: None,
    answer: None,
});
static ANSWERED: Condvar = Condvar::new();

/// How long a request may go unanswered before it is given up. A host that
/// launchd starts for it answers within a fraction of this; one that is
/// running and does not answer is stuck.
const GIVE_UP_AFTER: Duration = Duration::from_secs(2);

/// Asks the Mach service `name` for a connection, waiting at most
/// `timeout`. Its host must be signed as tsubame's engine host, and with
/// `host_code` be that build of it ([`signing::host_requirement`]).
/// Returns the socket and the host's process id. A request that is not
/// answered by then stays on its way, and its answer is what the next call
/// returns if it comes within [`LATE_ANSWER_KEPT_FOR`] of it (an older one
/// is dropped and the service asked again); meanwhile this reports
/// [`TransportError::NotRunning`] (the host is being started).
pub(super) fn connect(
    name: &str,
    host_code: Option<&str>,
    timeout: Duration,
) -> Result<Given, TransportError> {
    if !valid_name(name) {
        return Err(TransportError::InvalidEndpoint(
            "a Mach service name is 1 to 127 ASCII letters, digits, '.', '-' or '_'",
        ));
    }
    let requirement = CString::new(signing::host_requirement(host_code))
        .map_err(|_| TransportError::InvalidEndpoint("a NUL in the code requirement"))?;
    let key = asked(name, &requirement);
    let deadline = Instant::now() + timeout;
    let mut client = lock(&CLIENT);
    loop {
        // An answer for another request, or one kept too long, is dropped
        // here (and its socket closed).
        if let Some(answer) = client.answer.take()
            && answer.usable(&key)
        {
            return answer.result.map_err(Refusal::error);
        }
        match &mut client.asking {
            None => ask(&mut client, name, &requirement)?,
            Some(asking) if !asking.given_up && asking.started.elapsed() >= GIVE_UP_AFTER => {
                asking.given_up = true;
                // SAFETY: the connection stays live until the thread that
                // asks has taken it out of `asking`, under this lock.
                unsafe { xpc::xpc_connection_cancel(asking.connection.0) };
            }
            Some(_) => {}
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(TransportError::NotRunning);
        }
        client = ANSWERED
            .wait_timeout(client, deadline - now)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0;
    }
}

/// Sends a request to `name`, whose host must meet `requirement`, from a
/// thread of its own; its answer lands in `client.answer`.
fn ask(client: &mut Client, name: &str, requirement: &CStr) -> Result<(), TransportError> {
    let cname =
        CString::new(name).map_err(|_| TransportError::InvalidEndpoint("a NUL in the name"))?;
    // SAFETY: `cname` is NUL-terminated and outlives the call; a null queue
    // is XPC's default one.
    let connection =
        unsafe { xpc::xpc_connection_create_mach_service(cname.as_ptr(), std::ptr::null_mut(), 0) };
    if connection.is_null() {
        return Err(Refusal::Failed.error());
    }
    // SAFETY: `connection` is live and not resumed: the requirement is set
    // once, before it is; the handler is a global block valid for ever. A
    // connection must have one to be resumed; the replies come back to the
    // call that waits for them. A connection whose requirement is not set
    // is ended (resumed first: a suspended one may not be released).
    let set = unsafe {
        let set =
            xpc::xpc_connection_set_peer_code_signing_requirement(connection, requirement.as_ptr());
        xpc::xpc_connection_set_event_handler(connection, ignore_handler());
        xpc::xpc_connection_resume(connection);
        if set != 0 {
            xpc::xpc_connection_cancel(connection);
            xpc::xpc_release(connection);
        }
        set
    };
    if set != 0 {
        return Err(TransportError::InvalidEndpoint(
            "the code signing requirement does not parse",
        ));
    }
    let connection = Xpc(connection);
    let asked = asked(name, requirement);
    let spawned = std::thread::Builder::new()
        .name("tsubame-service".to_string())
        .stack_size(128 * 1024)
        .spawn(move || {
            let connection = connection;
            let answer = request(connection.0);
            let mut client = lock(&CLIENT);
            let given_up = client.asking.take().is_some_and(|asking| asking.given_up);
            // SAFETY: the connection was taken out of `asking` under the
            // lock, so nothing else uses it any more.
            unsafe {
                xpc::xpc_connection_cancel(connection.0);
                xpc::xpc_release(connection.0);
            }
            let answer = match answer {
                Err(Refusal::Absent) if given_up => Err(Refusal::NoAnswer),
                answer => answer,
            };
            client.answer = Some(Answer {
                asked,
                came: Instant::now(),
                result: answer,
            });
            ANSWERED.notify_all();
        });
    match spawned {
        Ok(_) => {
            client.asking = Some(Asking {
                started: Instant::now(),
                connection,
                given_up: false,
            });
            Ok(())
        }
        Err(e) => {
            // SAFETY: the connection was made above and nothing else has it.
            unsafe {
                xpc::xpc_connection_cancel(connection.0);
                xpc::xpc_release(connection.0);
            }
            Err(TransportError::Io(e))
        }
    }
}

/// The handler of a client's connection: the replies are waited for where
/// the request is sent, so its events need nothing.
fn ignore_handler() -> *const c_void {
    unsafe extern "C" fn ignore(_block: *const Block<()>, _event: xpc_object_t) {}
    static HANDLER: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *HANDLER.get_or_init(|| leak_block(ignore, ()) as usize) as *const c_void
}

/// Sends the request on `connection` and waits for the reply.
fn request(connection: xpc_object_t) -> Result<Given, Refusal> {
    // SAFETY: a new empty dictionary; null arrays with a count of 0.
    let message = unsafe { xpc::xpc_dictionary_create(std::ptr::null(), std::ptr::null(), 0) };
    if message.is_null() {
        return Err(Refusal::Failed);
    }
    // SAFETY: `message` is a live dictionary, `connection` a live resumed
    // connection; the reply (or an error object) is ours to release.
    let reply = unsafe {
        xpc::xpc_dictionary_set_uint64(message, KEY_VERSION.as_ptr(), VERSION);
        let reply = xpc::xpc_connection_send_message_with_reply_sync(connection, message);
        xpc::xpc_release(message);
        reply
    };
    if reply.is_null() {
        return Err(Refusal::Failed);
    }
    let answer = read_reply(connection, reply);
    // SAFETY: the reply is not used after this.
    unsafe { xpc::xpc_release(reply) };
    answer
}

/// What a reply on `connection` says.
fn read_reply(connection: xpc_object_t, reply: xpc_object_t) -> Result<Given, Refusal> {
    if is_unsigned_peer(reply) {
        // XPC checked the service's signature, and it does not meet the
        // requirement: whatever it sent is not read.
        return Err(Refusal::Impostor);
    }
    if !is_type(reply, &raw const xpc::_xpc_type_dictionary) {
        // An error: no such service, or the host went away (or refused
        // this process's signature, which it cannot tell this one).
        return Err(Refusal::Absent);
    }
    // SAFETY: `reply` is a live dictionary; a missing key reads as 0.
    let refused = unsafe { xpc::xpc_dictionary_get_uint64(reply, KEY_REFUSED.as_ptr()) };
    if refused != 0 {
        return Err(Refusal::Refused(refused));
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
    let own = own_identity().map_err(|_| Refusal::Failed)?;
    if check_peer(&own, &service).is_err() {
        return Err(Refusal::Stranger);
    }
    let Some(host) = service.pid.filter(|&pid| pid != 0) else {
        return Err(Refusal::Failed);
    };
    // SAFETY: `reply` is a live dictionary; the descriptor returned, if
    // any, is a new one that this function owns.
    let fd = unsafe { xpc::xpc_dictionary_dup_fd(reply, KEY_SOCKET.as_ptr()) };
    if fd < 0 {
        return Err(Refusal::NoSocket);
    }
    // SAFETY: `fd` is a descriptor this function owns and nothing else
    // does; the stream takes it over.
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    // Not handed on to programs this one starts.
    // SAFETY: `fd` is open (owned by `stream`).
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(Refusal::Failed);
    }
    Ok((stream, host))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert!(valid_name("io.github.example.tsubame.host"));
        assert!(valid_name("a"));
        for bad in [
            "",
            "1abc",
            ".abc",
            "a b",
            "a/b",
            "ä",
            "a\0b",
            &"a".repeat(MAX_NAME_LEN + 1),
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    /// This test program's code signing identifier and code directory
    /// hash, as `codesign` shows them: the linker signs it ad hoc.
    fn own_signature() -> (String, String) {
        let exe = std::env::current_exe().unwrap();
        let output = std::process::Command::new("/usr/bin/codesign")
            .args(["--display", "--verbose=3"])
            .arg(&exe)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        let field = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(name))
                .unwrap_or_else(|| panic!("codesign shows no {name} for {exe:?}: {text}"))
                .to_string()
        };
        (field("Identifier="), field("CDHash="))
    }

    /// A requirement this test program meets.
    fn met() -> String {
        format!("identifier \"{}\"", own_signature().0)
    }

    /// A requirement no program of this test meets.
    const UNMET: &str = "identifier \"io.github.tattsun.tsubame.test.nobody\"";

    /// An anonymous XPC listener with this module's handlers, whose senders
    /// must meet `senders`, and a client connection to it whose service
    /// must meet `service`, in this process: the exchange without launchd.
    fn anonymous(own: Identity, senders: &str, service: &str) -> (Arc<Inbox>, Xpc) {
        let inbox = Arc::new(Inbox::new(own).unwrap());
        let served: &'static Service = Box::leak(Box::new(Service {
            inbox: Mutex::new(Arc::downgrade(&inbox)),
            peer_handler: Mutex::new(std::ptr::null()),
            requirement: checked_requirement(senders).unwrap(),
        }));
        *lock(&served.peer_handler) = leak_block(on_peer_event, served);
        let service = CString::new(service).unwrap();
        // SAFETY: null name and queue: an anonymous listener on XPC's
        // default queue; the endpoint and the client connection are new
        // objects of this test's, and the client's requirement is set
        // once, before it is resumed.
        unsafe {
            let listener = xpc::xpc_connection_create(std::ptr::null(), std::ptr::null_mut());
            assert!(!listener.is_null());
            listen(listener, served);
            let endpoint = xpc::xpc_endpoint_create(listener);
            let client = xpc::xpc_connection_create_from_endpoint(endpoint);
            xpc::xpc_release(endpoint);
            assert_eq!(
                xpc::xpc_connection_set_peer_code_signing_requirement(client, service.as_ptr()),
                0
            );
            xpc::xpc_connection_set_event_handler(client, ignore_handler());
            xpc::xpc_connection_resume(client);
            (inbox, Xpc(client))
        }
    }

    #[test]
    fn requirements_that_do_not_parse_are_refused() {
        let (_, cdhash) = own_signature();
        for good in [
            signing::client_requirement(),
            signing::host_requirement(None),
            signing::host_requirement(Some(&cdhash)),
            met(),
        ] {
            assert!(checked_requirement(&good).is_ok(), "{good}");
        }
        for bad in ["", "identifier", "identifier \"a\" and", "cdhash H\"12\""] {
            assert!(
                matches!(
                    checked_requirement(bad),
                    Err(TransportError::InvalidEndpoint(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_request_gets_one_end_of_a_socket_pair_and_the_host_the_other() {
        let own = own_identity().unwrap();
        let (inbox, client) = anonymous(own, &met(), &met());
        let (theirs, host) = request(client.0).expect("a connection");
        // The host's process id, as XPC recorded it for the reply: this one.
        assert_eq!(Some(host), own.pid);
        let Some(Handed::Connection(ours, sender)) = inbox.take() else {
            panic!("nothing handed to the listener");
        };
        assert_eq!(sender.uid, own.uid);
        assert_eq!(sender.session, own.session);
        assert_eq!(sender.pid, own.pid);
        assert!(inbox.take().is_none());
        (&theirs).write_all(b"ping").unwrap();
        let mut got = [0u8; 4];
        (&ours).read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
        // The kernel's record of the other end: the host made both ends.
        let peer = super::super::peer_identity(&theirs).unwrap();
        assert!(check_peer(&own, &peer).is_ok(), "{peer:?} {own:?}");
        // The descriptor is not handed on to programs this one starts.
        // SAFETY: the descriptor is open, owned by `theirs`.
        let flags = unsafe { libc::fcntl(theirs.as_raw_fd(), libc::F_GETFD) };
        assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
        // SAFETY: the connection is this test's and not used again.
        unsafe { xpc::xpc_release(client.0) };
    }

    #[test]
    fn a_sender_of_another_session_or_version_gets_nothing() {
        let own = own_identity().unwrap();
        let stranger = Identity {
            session: own.session.map(|s| s.wrapping_add(1)),
            ..own
        };
        // The listener's own identity is what each sender must match.
        let (inbox, client) = anonymous(stranger, &met(), &met());
        assert_eq!(
            request(client.0).unwrap_err(),
            Refusal::Refused(REFUSED_PEER)
        );
        assert!(matches!(
            inbox.take(),
            Some(Handed::Rejected(
                "the peer belongs to a different login session"
            ))
        ));
        assert!(inbox.take().is_none());

        let (inbox, client) = anonymous(own, &met(), &met());
        assert_eq!(
            inbox.hand_out(VERSION + 1, own).unwrap_err(),
            REFUSED_VERSION
        );
        assert!(inbox.take().is_none());
        // Who asks is checked before the version: a stranger does not learn
        // that its version is another one.
        assert_eq!(
            inbox.hand_out(VERSION + 1, stranger).unwrap_err(),
            REFUSED_PEER
        );
        assert!(matches!(inbox.take(), Some(Handed::Rejected(_))));
        drop(inbox);
        // A listener that is gone hands out nothing.
        assert_eq!(
            request(client.0).unwrap_err(),
            Refusal::Refused(REFUSED_CLOSED)
        );
    }

    #[test]
    fn a_sender_whose_signature_does_not_meet_the_requirement_gets_nothing() {
        let own = own_identity().unwrap();
        let (inbox, client) = anonymous(own, UNMET, &met());
        let asked = std::thread::spawn(move || {
            // The whole connection, which is Send, not its pointer.
            let client = client;
            let started = Instant::now();
            (request(client.0), started.elapsed())
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let rejected = loop {
            match inbox.take() {
                Some(Handed::Rejected(why)) => break Some(why),
                Some(other) => panic!("handed {other:?}"),
                None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                None => break None,
            }
        };
        if !asked.is_finished() {
            // XPC dropped the request; a frontend gives up on it after
            // GIVE_UP_AFTER, as here.
            eprintln!("the refused request was still waiting: cancelled");
            // SAFETY: the client connection is live until it is released
            // below; cancelling ends the request that waits on it.
            unsafe { xpc::xpc_connection_cancel(client.0) };
        }
        let (answer, took) = asked.join().unwrap();
        eprintln!("the refused request ended after {took:?}");
        assert_eq!(rejected, Some(NOT_SIGNED));
        assert_eq!(answer.unwrap_err(), Refusal::Absent);
        assert!(inbox.take().is_none());
        // SAFETY: the connection is this test's and not used again.
        unsafe { xpc::xpc_release(client.0) };
    }

    #[test]
    fn a_service_whose_signature_does_not_meet_the_requirement_is_not_used() {
        let own = own_identity().unwrap();
        let (identifier, cdhash) = own_signature();
        let mut other = cdhash.clone().into_bytes();
        other[0] = if other[0] == b'0' { b'1' } else { b'0' };
        let other = String::from_utf8(other).unwrap();
        for (service, expected) in [
            (UNMET.to_string(), false),
            (
                format!("identifier \"{identifier}\" and cdhash H\"{cdhash}\""),
                true,
            ),
            (
                format!("identifier \"{identifier}\" and cdhash H\"{other}\""),
                false,
            ),
        ] {
            let (inbox, client) = anonymous(own, &met(), &service);
            let answer = request(client.0);
            if expected {
                assert!(answer.is_ok(), "{service}: {answer:?}");
            } else {
                assert_eq!(answer.unwrap_err(), Refusal::Impostor, "{service}");
            }
            // The host handed out its end before the client looked at who
            // answered; unused, it is closed.
            assert!(matches!(inbox.take(), Some(Handed::Connection(..))));
            // SAFETY: the connection is this test's and not used again.
            unsafe { xpc::xpc_release(client.0) };
        }
        assert!(matches!(
            Refusal::Impostor.error(),
            TransportError::Untrusted(why) if why.contains("not signed as tsubame's engine host")
        ));
    }

    #[test]
    fn a_kept_answer_is_taken_only_for_its_request_and_not_when_it_is_old() {
        let answer = |asked: &str, age: Duration| Answer {
            asked: asked.to_string(),
            came: Instant::now().checked_sub(age).unwrap(),
            result: Err(Refusal::Absent),
        };
        assert!(answer("a", Duration::ZERO).usable("a"));
        assert!(!answer("a", Duration::ZERO).usable("b"));
        assert!(answer("a", LATE_ANSWER_KEPT_FOR / 2).usable("a"));
        assert!(!answer("a", LATE_ANSWER_KEPT_FOR).usable("a"));
        assert!(!answer("a", Duration::from_secs(5)).usable("a"));
    }

    #[test]
    fn refusals_in_a_row_are_reported_once() {
        let inbox = Inbox::new(own_identity().unwrap()).unwrap();
        for _ in 0..3 * MAX_WAITING {
            inbox.reject(NOT_SIGNED);
        }
        inbox.reject("another reason");
        inbox.reject(NOT_SIGNED);
        assert!(matches!(inbox.take(), Some(Handed::Rejected(NOT_SIGNED))));
        assert!(matches!(
            inbox.take(),
            Some(Handed::Rejected("another reason"))
        ));
        assert!(matches!(inbox.take(), Some(Handed::Rejected(NOT_SIGNED))));
        assert!(inbox.take().is_none());
    }

    #[test]
    fn an_unknown_service_is_not_running() {
        let error = connect(
            "io.github.tattsun.tsubame.test.none",
            None,
            Duration::from_secs(5),
        )
        .unwrap_err();
        assert!(matches!(error, TransportError::NotRunning), "{error:?}");
    }
}
