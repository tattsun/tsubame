//! What the host reports about itself.
//!
//! An [`Event`] is the only thing the host logs once it runs. Its variants
//! hold numbers, fixed strings and error codes; none has a field that could
//! hold text a user typed or text a conversion produced, so no log line can
//! contain either, in any build profile. (The strings that are not fixed
//! come from no client's text: the description of a dictionary file error
//! in [`Event::DictionaryFailed`], the service's name from the command line
//! in [`Event::ServiceListening`], and why the inference service was not
//! used in [`Event::NeuralServiceUnused`].) The events about the user's
//! data say how much of it there is, never what it is.

use std::fmt;

use tsubame_core::VerifyPart;
use tsubame_ipc::confine::protection;
use tsubame_ipc::proto::{ErrorCode, NeuralState, Protections};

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
    /// A sandboxed connection was turned away: its application has as many
    /// connections open as it may.
    TooMany,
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
            CloseReason::TooMany => f.write_str("its application has too many connections"),
        }
    }
}

/// Something that happened in the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The endpoint is open and the dictionary is being warmed up.
    Listening,
    /// The dictionary was opened and verified, and the user data loaded;
    /// conversion works from now on. Times are in microseconds; together
    /// they are what stands between listening and the first conversion.
    DictionaryReady {
        /// Number of entries in the dictionary.
        entries: u32,
        /// Mapping the file and checking its header.
        open_micros: u64,
        /// Verifying the whole file, its parts at the same time.
        verify_micros: u64,
        /// Each part of the verification, in the order of
        /// [`VerifyPart::ALL`].
        parts: Vec<(VerifyPart, u64)>,
        /// Building the index of the search by beginning of reading, at the
        /// same time as the other parts.
        predictions_micros: u64,
        /// The conversion run to bring code and data into memory.
        warm_micros: u64,
        /// Loading the user dictionary and what was learned, if the host
        /// keeps user data.
        user_data_micros: Option<u64>,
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
    /// macOS: the host serves the Mach service of its launchd job, through
    /// which tsubame's sandboxed programs get their connections.
    ServiceListening {
        /// The service's name, from the host's command line (never typed
        /// text).
        name: String,
    },
    /// macOS: the Mach service the host was told to serve is not its to
    /// serve (it was not started by the launchd job that declares it). The
    /// socket is served as before; programs that need the service cannot
    /// reach this host.
    ServiceUnavailable {
        /// Why.
        reason: &'static str,
    },
    /// What the host took away from itself before it began to listen, and
    /// what it found in force afterwards (Windows; see
    /// [`tsubame_ipc::confine`]). Not reported where it takes nothing away.
    Confined(Protections),
    /// The sandboxed endpoint is open: sandboxed processes can use the host
    /// from now on.
    SandboxedListening,
    /// The sandboxed endpoint could not be opened, or was lost. The host
    /// serves everybody else as before and tries again from time to time,
    /// unless it may not serve sandboxed processes at all.
    SandboxedUnavailable {
        /// Why.
        reason: &'static str,
    },
    /// A sandboxed process connected through the sandboxed endpoint and
    /// passed the identity check. Its connection is untrusted.
    SandboxedConnectionOpened {
        /// Connection number, counted from 1 (shared with ordinary ones).
        id: u64,
        /// The process id, where known.
        pid: Option<u32>,
    },
    /// A client of the socket of a host that answers it only with its
    /// status (macOS: any program of the user; tsubame's own come through
    /// the Mach service) has said hello. It is held to the limits of a
    /// sandboxed connection.
    OutsideConnectionOpened {
        /// Connection number, counted from 1 (shared with ordinary ones).
        id: u64,
        /// The process id, where known.
        pid: Option<u32>,
    },
    /// A sandboxed client was disconnected because of one of the limits
    /// on sandboxed connections.
    SandboxedLimit {
        /// Which limit.
        limit: &'static str,
    },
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
    /// The user dictionary and the learning data were loaded.
    UserDataReady {
        /// Entries in the user dictionary.
        entries: usize,
        /// (reading, spelling) pairs learned.
        lessons: usize,
    },
    /// The host runs without user data: its directory, or a file in it,
    /// failed the checks or could not be read. Nothing was changed.
    UserDataUnavailable {
        /// What was wrong.
        reason: &'static str,
    },
    /// The user's data was moved from the folder an earlier version kept it
    /// in into this host's (`crate::moving`): copied, read back and
    /// recorded, then deleted there.
    UserDataMoved {
        /// The host's files copied.
        files: usize,
        /// The host's files left in the old folder: too large, not files of
        /// the user's, not readable to the host, changed there since they
        /// were copied, or deleting them failed (the next start tries
        /// again).
        left: usize,
        /// Whether the old folder itself is gone: it is kept while anything
        /// else is in it.
        folder_removed: bool,
    },
    /// The user's data could not be moved this time; the host keeps it in
    /// the folder an earlier version used, as before, and the next start
    /// tries again. Nothing was deleted.
    UserDataNotMoved {
        /// What was wrong.
        reason: &'static str,
    },
    /// The folder an earlier version kept the user's data in was neither
    /// read nor changed, and the host's own folder is used: the old one
    /// failed the checks (a link, or somebody else's), or the host's own
    /// held the user's data already, with no record of a move.
    FormerUserDataRefused {
        /// What was wrong.
        reason: &'static str,
    },
    /// Files of a move that was cut short before they were deleted from
    /// the old folder were deleted there now.
    FormerUserDataRemoved {
        /// How many.
        files: usize,
        /// How many were left there: changed since they were copied, or
        /// deleting them failed again.
        left: usize,
        /// Whether the old folder itself is gone.
        folder_removed: bool,
    },
    /// A data file could not be used and was moved aside; that data starts
    /// empty.
    UserDataDamaged {
        /// The file.
        file: &'static str,
        /// Whether moving it aside worked.
        set_aside: bool,
    },
    /// The record of private mode (`src/private.rs`) could not be used:
    /// private mode is on until the user switches it off.
    PrivateRecordDamaged,
    /// The user dictionary file had lines that are not entries. They were
    /// skipped.
    UserDictionaryRepaired {
        /// How many lines.
        skipped_lines: usize,
        /// Whether a copy of the file as it was has been kept.
        original_kept: bool,
    },
    /// A file that backups are to leave out (the input history) was saved
    /// without the mark that tells them so: the file system keeps no such
    /// mark. Saved all the same; said once per run.
    BackupMarkFailed {
        /// The file.
        file: &'static str,
    },
    /// Writing a data file failed. The data in memory is unaffected and the
    /// write is tried again; reported once until a write succeeds.
    UserDataSaveFailed {
        /// The file.
        file: &'static str,
        /// What was wrong.
        reason: &'static str,
    },
    /// A settings file, or a line of one, could not be used; the settings
    /// concerned have their defaults.
    SettingIgnored {
        /// The file.
        file: &'static str,
        /// Why, in a fixed phrase.
        reason: &'static str,
    },
    /// An inference process is being started for the neural lane.
    NeuralStarting,
    /// The inference process has loaded its model; conversions are verified
    /// from now on.
    NeuralReady {
        /// Threads the model computes with.
        threads: u16,
        /// What was taken away from the process, as it reports it: the bits
        /// of `tsubame_ipc::worker::restriction`.
        restrictions: u16,
        /// From starting the process to its being ready, in milliseconds.
        start_millis: u32,
        /// Of that, hashing the model file.
        hash_millis: u32,
        /// Of that, loading the model.
        load_millis: u32,
        /// One pass over a sentence with the model warm, in microseconds.
        warm_micros: u32,
    },
    /// The neural lane is off; the host converts with the dictionary alone.
    NeuralOff {
        /// Why.
        state: NeuralState,
    },
    /// macOS: the inference program's XPC service was not used, so no
    /// inference process was started.
    NeuralServiceUnused {
        /// Why, as the host or the exchange with the service found it:
        /// fixed phrases, user, session and process numbers, nothing typed.
        reason: String,
    },
    /// The inference process ended, hung or misbehaved. It is replaced.
    NeuralStopped {
        /// What was wrong.
        reason: &'static str,
        /// How many times this has happened since the host started.
        faults: u32,
        /// How long the host waits before it starts another, in
        /// milliseconds (from the second failure in a row on, it also waits
        /// for a key to be pressed).
        retry_millis: u64,
    },
    /// Verifications kept running out of time; the neural lane rests.
    NeuralPaused {
        /// For how long, in milliseconds.
        millis: u64,
    },
    /// The neural lane verifies again after a rest.
    NeuralResumed,
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Listening => f.write_str("listening; warming up the dictionary"),
            Event::DictionaryReady {
                entries,
                open_micros,
                verify_micros,
                parts,
                predictions_micros,
                warm_micros,
                user_data_micros,
            } => {
                let ms = |micros: u64| format!("{:.1} ms", micros as f64 / 1000.0);
                write!(
                    f,
                    "dictionary ready: {entries} entries; opened in {open_micros} µs, \
                     verified in {} (at the same time:",
                    ms(*verify_micros)
                )?;
                for (i, (part, micros)) in parts.iter().enumerate() {
                    let comma = if i == 0 { "" } else { "," };
                    write!(f, "{comma} {} {}", part.name(), ms(*micros))?;
                }
                write!(
                    f,
                    "; prediction index {}), warm-up conversion {}",
                    ms(*predictions_micros),
                    ms(*warm_micros)
                )?;
                if let Some(micros) = user_data_micros {
                    write!(f, ", user data {}", ms(*micros))?;
                }
                Ok(())
            }
            Event::DictionaryFailed { error } => write!(f, "dictionary unusable: {error}"),
            Event::ConnectionOpened { id, pid: Some(pid) } => {
                write!(f, "connection {id} opened by process {pid}")
            }
            Event::ConnectionOpened { id, pid: None } => write!(f, "connection {id} opened"),
            Event::ConnectionClosed { id, reason } => write!(f, "connection {id} closed: {reason}"),
            Event::PeerRejected { reason } => write!(f, "client rejected: {reason}"),
            Event::ConnectionLimit => f.write_str("client disconnected: connection limit reached"),
            Event::ServiceListening { name } => write!(
                f,
                "serving the Mach service {name} as well; this is {}",
                tsubame_ipc::transport::signing::describe()
            ),
            Event::ServiceUnavailable { reason } => {
                write!(f, "not serving the Mach service: {reason}")
            }
            Event::Confined(protections) => {
                let missing = protections.wanted & !protections.held;
                write!(f, "confined: {}", protection::describe(protections.held))?;
                // Windows: a token's privileges, which nothing else has.
                if protections.wanted & protection::PRIVILEGES != 0 {
                    write!(f, "; privileges left: {}", protections.privileges)?;
                }
                if missing != 0 {
                    write!(f, "; did not take: {}", protection::describe(missing))?;
                }
                Ok(())
            }
            Event::SandboxedListening => {
                f.write_str("serving sandboxed applications through the sandboxed endpoint")
            }
            Event::SandboxedUnavailable { reason } => {
                write!(f, "not serving sandboxed applications for now: {reason}")
            }
            Event::SandboxedConnectionOpened { id, pid: Some(pid) } => {
                write!(f, "connection {id} (sandboxed) opened by process {pid}")
            }
            Event::SandboxedConnectionOpened { id, pid: None } => {
                write!(f, "connection {id} (sandboxed) opened")
            }
            Event::OutsideConnectionOpened { id, pid: Some(pid) } => write!(
                f,
                "connection {id} opened on the socket by process {pid}: it may ask for the \
                 status and nothing else"
            ),
            Event::OutsideConnectionOpened { id, pid: None } => write!(
                f,
                "connection {id} opened on the socket: it may ask for the status and nothing else"
            ),
            Event::SandboxedLimit { limit } => {
                write!(f, "sandboxed client disconnected: limit on {limit}")
            }
            Event::AcceptFailed { kind } => write!(f, "accepting a connection failed: {kind}"),
            Event::EndpointLost => {
                f.write_str("the endpoint no longer leads to this host; stopping")
            }
            Event::LateSourcePanicked => {
                f.write_str("the late-update source failed; update dropped")
            }
            Event::UserDataReady { entries, lessons } => write!(
                f,
                "user data ready: {entries} dictionary entries, {lessons} learned spellings"
            ),
            Event::UserDataUnavailable { reason } => {
                write!(f, "running without user data: {reason}")
            }
            Event::UserDataMoved {
                files,
                left,
                folder_removed,
            } => {
                write!(
                    f,
                    "user data: {files} files moved here from the folder earlier versions used"
                )?;
                if *left > 0 {
                    write!(f, "; {left} of the host's files left there")?;
                }
                if !folder_removed {
                    write!(f, "; that folder is kept: something else is in it")?;
                }
                Ok(())
            }
            Event::UserDataNotMoved { reason } => write!(
                f,
                "user data: not moved ({reason}); kept in the folder earlier versions used, \
                 and tried again at the next start"
            ),
            Event::FormerUserDataRefused { reason } => write!(
                f,
                "user data: the folder earlier versions used is left alone ({reason})"
            ),
            Event::FormerUserDataRemoved {
                files,
                left,
                folder_removed,
            } => {
                write!(
                    f,
                    "user data: {files} files deleted from the folder earlier versions used, \
                     moved here before"
                )?;
                if *left > 0 {
                    write!(f, "; {left} of the host's files left there")?;
                }
                if !folder_removed {
                    write!(f, "; that folder is kept: something else is in it")?;
                }
                Ok(())
            }
            Event::UserDataDamaged { file, set_aside } => write!(
                f,
                "{file} could not be used and starts empty{}",
                if *set_aside {
                    "; the file was moved aside"
                } else {
                    ""
                }
            ),
            Event::PrivateRecordDamaged => write!(
                f,
                "{} could not be used; private mode is on until it is switched off",
                crate::private::RECORD_FILE
            ),
            Event::UserDictionaryRepaired {
                skipped_lines,
                original_kept,
            } => write!(
                f,
                "the user dictionary had {skipped_lines} unreadable lines, which were skipped{}",
                if *original_kept {
                    "; a copy of the file as it was has been kept"
                } else {
                    ""
                }
            ),
            Event::BackupMarkFailed { file } => write!(
                f,
                "{file} was saved without the mark that keeps it out of backups: \
                 this file system keeps no such mark"
            ),
            Event::UserDataSaveFailed { file, reason } => {
                write!(f, "saving {file} failed: {reason}")
            }
            Event::SettingIgnored { file, reason } => {
                write!(f, "a setting in {file} was ignored: {reason}")
            }
            Event::NeuralStarting => f.write_str("neural lane: starting the inference process"),
            Event::NeuralReady {
                threads,
                restrictions,
                start_millis,
                hash_millis,
                load_millis,
                warm_micros,
            } => write!(
                f,
                "neural lane ready in {start_millis} ms (model hashed in {hash_millis} ms, \
                 loaded in {load_millis} ms; one pass takes {warm_micros} µs); {threads} \
                 threads, restrictions {restrictions:#x}"
            ),
            Event::NeuralOff { state } => {
                write!(f, "neural lane off: {}", state.describe())
            }
            Event::NeuralServiceUnused { reason } => {
                write!(
                    f,
                    "neural lane: the inference service was not used: {reason}"
                )
            }
            Event::NeuralStopped {
                reason,
                faults,
                retry_millis,
            } => write!(
                f,
                "neural lane: {reason} (failure {faults}); next start in {retry_millis} ms"
            ),
            Event::NeuralPaused { millis } => write!(
                f,
                "neural lane: verifications keep running out of time; resting for {millis} ms"
            ),
            Event::NeuralResumed => f.write_str("neural lane: verifying again"),
        }
    }
}

/// Receives the host's events. Called from the host's threads; must not
/// block for long.
pub type EventSink = std::sync::Arc<dyn Fn(&Event) + Send + Sync>;
