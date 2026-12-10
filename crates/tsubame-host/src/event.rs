//! What the host reports about itself.
//!
//! An [`Event`] is the only thing the host ever logs. Its variants hold
//! numbers, fixed strings and error codes; none has a field that could hold
//! text a user typed or text a conversion produced, so no log line can
//! contain either, in any build profile. (The one free-form string, in
//! [`Event::DictionaryFailed`], is the description of a dictionary file
//! error and is produced before any client is served.)

use std::fmt;

use tsubame_ipc::proto::ErrorCode;

/// Why a connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    /// The frontend closed it.
    PeerClosed,
    /// The frontend sent a frame or message that does not decode.
    Malformed,
    /// The frontend did not finish its handshake in time.
    HandshakeTimeout,
    /// The frontend started a frame and did not finish it in time.
    Stalled,
    /// The frontend did not take what the host wrote in time.
    WriteFailed,
    /// The host refused a request with an error that ends the connection.
    Refused(ErrorCode),
    /// The frontend failed the identity check (Windows, where the check runs
    /// on the first bytes received).
    PeerRejected(&'static str),
    /// A request made the host panic; the connection was dropped to contain
    /// it.
    Panicked,
    /// The host is shutting down.
    Shutdown,
    /// Reading from the connection failed.
    ReadFailed,
}

impl fmt::Display for CloseReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CloseReason::PeerClosed => f.write_str("closed by the frontend"),
            CloseReason::Malformed => f.write_str("malformed message"),
            CloseReason::HandshakeTimeout => f.write_str("no handshake in time"),
            CloseReason::Stalled => f.write_str("incomplete frame not finished in time"),
            CloseReason::WriteFailed => f.write_str("frontend did not read in time"),
            CloseReason::Refused(code) => write!(f, "refused: {code}"),
            CloseReason::PeerRejected(why) => write!(f, "frontend rejected: {why}"),
            CloseReason::Panicked => f.write_str("internal error while handling a request"),
            CloseReason::Shutdown => f.write_str("host shutting down"),
            CloseReason::ReadFailed => f.write_str("read error"),
        }
    }
}

/// Something that happened in the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The endpoint is open and the dictionary is being warmed up.
    Listening,
    /// The dictionary was opened and verified; conversion works from now on.
    DictionaryReady {
        /// Number of entries in the dictionary.
        entries: u32,
        /// Time to map the file and check its header, in microseconds.
        open_micros: u64,
        /// Time to verify the whole file, in milliseconds.
        verify_millis: u64,
    },
    /// The dictionary could not be opened or failed verification. The host
    /// keeps running and refuses conversion requests.
    DictionaryFailed {
        /// Description of the file error.
        error: String,
    },
    /// A frontend connected and passed the identity check.
    ConnectionOpened {
        /// Connection number, counted from 1.
        id: u64,
        /// The frontend's process id, where known at this point.
        pid: Option<u32>,
    },
    /// A connection ended.
    ConnectionClosed {
        /// Connection number.
        id: u64,
        /// Why.
        reason: CloseReason,
    },
    /// A client failed the identity check and was disconnected.
    PeerRejected {
        /// Which rule it broke.
        reason: &'static str,
    },
    /// A client was disconnected because the host is at its connection
    /// limit.
    ConnectionLimit,
    /// Accepting a connection failed.
    AcceptFailed {
        /// The kind of I/O error.
        kind: std::io::ErrorKind,
    },
    /// The source of late updates panicked; the update was dropped.
    LateSourcePanicked,
    /// The endpoint no longer leads to this host (its socket was deleted or
    /// replaced). The host stops, so that another can start.
    EndpointLost,
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Listening => f.write_str("listening; warming up the dictionary"),
            Event::DictionaryReady {
                entries,
                open_micros,
                verify_millis,
            } => write!(
                f,
                "dictionary ready: {entries} entries, opened in {open_micros} µs, \
                 verified in {verify_millis} ms"
            ),
            Event::DictionaryFailed { error } => write!(f, "dictionary unusable: {error}"),
            Event::ConnectionOpened { id, pid: Some(pid) } => {
                write!(f, "connection {id} opened by process {pid}")
            }
            Event::ConnectionOpened { id, pid: None } => write!(f, "connection {id} opened"),
            Event::ConnectionClosed { id, reason } => write!(f, "connection {id} closed: {reason}"),
            Event::PeerRejected { reason } => write!(f, "client rejected: {reason}"),
            Event::ConnectionLimit => f.write_str("client disconnected: connection limit reached"),
            Event::AcceptFailed { kind } => write!(f, "accepting a connection failed: {kind}"),
            Event::EndpointLost => {
                f.write_str("the endpoint no longer leads to this host; stopping")
            }
            Event::LateSourcePanicked => {
                f.write_str("the late-update source failed; update dropped")
            }
        }
    }
}

/// Receives the host's events. Called from the host's threads; must not
/// block for long.
pub type EventSink = std::sync::Arc<dyn Fn(&Event) + Send + Sync>;
