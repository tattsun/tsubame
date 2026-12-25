//! The messages between the engine host and the inference process.
//!
//! The model runs in a process of its own (`tsubame-infer`), with as many of
//! its rights taken away as the operating system allows, because llama.cpp
//! is a large C++ code base that parses a model file and whatever text is in
//! front of the cursor. The host keeps the verification loop and the
//! lattice; all the inference process ever gets is the two questions of the
//! [`Scorer`](crate::Scorer) trait (left context, reading, and a draft or the
//! start of one), and all it can answer is where it disagrees and how it
//! would go on. This module is that conversation as bytes.
//!
//! ```text
//! frame = length:u32 body                 little-endian; 5 ..= 65536
//! body  = type:u8 id:u32 payload
//!
//! host to inference process
//!   SCORE     0x01  left_context:str reading:str draft:str
//!   COMPLETE  0x02  left_context:str reading:str prefix:str max_chars:u16
//!   CANCEL    0x03                        gives up request `id` and all before it
//!
//! inference process to host
//!   READY     0x80  version:u16 threads:u16 restrictions:u16 hash_millis:u32
//!                   load_millis:u32 warm_micros:u32 model:str runtime:str
//!   FAILED    0x81  reason:u8             it could not start; it exits
//!   SCORED    0x90  log_prob:f32 usage count:u16 (at:u32 margin:f32 proposal:str)*
//!   COMPLETED 0x91  finished:u8 usage text:str
//!   ERROR     0x9f  code:u8               1 cancelled, 2 too long, 3 backend
//!
//! str   = len:u16 bytes (UTF-8)
//! usage = evaluated:u32 reused:u32 passes:u32
//! ```
//!
//! `id` is chosen by the host and echoed in the answer; `READY` and
//! `FAILED` carry 0. One request is answered at a time, in order; `CANCEL`
//! gets no answer of its own (the request it names is answered with `ERROR
//! cancelled`, unless its answer was already on the way).
//!
//! Both ends decode strictly, as the frontend protocol does: every length is
//! checked against a limit before anything is allocated, a body must be
//! consumed exactly, and anything unexpected ends the conversation. The
//! host treats what it reads as hostile in particular, since the other end
//! is the process it trusts least: [`decode_reply`] only yields values that
//! are well-formed, and [`crate::remote`] checks them against the request
//! before the loop sees them.
//!
//! Nothing here can carry an error *text*: failures are codes, so no error
//! message can take what was typed into the host's log.

use std::fmt;

use crate::scorer::{
    CompleteRequest, Completion, Disagreement, Score, ScoreError, ScoreRequest, Usage,
};

/// The version of this conversation, sent in `READY`. The two programs are
/// built and installed together; a mismatch means a broken installation and
/// the host does not use the process.
pub const WIRE_VERSION: u16 = 1;

/// Largest frame body.
pub const MAX_FRAME_LEN: usize = 65_536;
/// Smallest frame body: type and id.
pub const MIN_FRAME_LEN: usize = 5;
/// Bytes of the length prefix.
pub const FRAME_HEADER_LEN: usize = 4;

/// Limits of the text fields, in bytes.
pub const MAX_CONTEXT_BYTES: usize = 4096;
pub const MAX_READING_BYTES: usize = 4096;
pub const MAX_DRAFT_BYTES: usize = 32_768;
pub const MAX_PROPOSAL_BYTES: usize = 64;
pub const MAX_COMPLETION_BYTES: usize = 1024;
pub const MAX_NAME_BYTES: usize = 64;
pub const MAX_RUNTIME_BYTES: usize = 255;
/// Most disagreements in one answer.
pub const MAX_DISAGREEMENTS: usize = 2048;
/// Most characters a completion may be asked for.
pub const MAX_COMPLETION_CHARS: usize = 64;

/// What the inference process has had taken away before it read anything, as
/// bits of `READY.restrictions`. The host does not use a process that
/// reports too little, and its status shows what is in force on this
/// machine.
pub mod restriction {
    /// It cannot open files: Landlock or seccomp (Linux), the sandbox
    /// profile (macOS), a less privileged AppContainer (Windows, where what
    /// Windows shares with every such AppContainer, its own system files
    /// among it, stays readable).
    pub const FILES: u16 = 1 << 0;
    /// It cannot create a socket: seccomp (Linux), the sandbox profile
    /// (macOS), a less privileged AppContainer without capabilities, for
    /// which Windows does not start its sockets library (Windows).
    pub const SOCKETS: u16 = 1 << 1;
    /// It cannot start or inspect other processes.
    pub const PROCESSES: u16 = 1 << 2;
    /// It runs at lowered scheduling priority.
    pub const PRIORITY: u16 = 1 << 3;
    /// It leaves no core dump.
    pub const NO_DUMP: u16 = 1 << 4;
    /// Every bit that has a meaning.
    pub const ALL: u16 = FILES | SOCKETS | PROCESSES | PRIORITY | NO_DUMP;
}

/// Why the inference process could not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartFailure {
    /// It was started wrongly (arguments, handles).
    Usage = 1,
    /// The model file could not be read.
    ModelUnreadable = 2,
    /// The file is not the model that was named: its SHA-256 differs.
    WrongHash = 3,
    /// llama.cpp could not load the model or create a context.
    Backend = 4,
    /// It could not take its own rights away, and so did not go on.
    Sandbox = 5,
    /// The program was built without the runtime.
    NoRuntime = 6,
    /// The processor lacks instructions the runtime was built to use.
    Processor = 7,
}

impl StartFailure {
    fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            1 => StartFailure::Usage,
            2 => StartFailure::ModelUnreadable,
            3 => StartFailure::WrongHash,
            4 => StartFailure::Backend,
            5 => StartFailure::Sandbox,
            6 => StartFailure::NoRuntime,
            7 => StartFailure::Processor,
            _ => return None,
        })
    }
}

/// What the inference process says once the model is loaded.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Ready {
    pub version: u16,
    /// Inference threads in use.
    pub threads: u16,
    /// Bits of [`restriction`].
    pub restrictions: u16,
    /// Time spent hashing the model file.
    pub hash_millis: u32,
    /// Time spent loading it.
    pub load_millis: u32,
    /// Time of one forward pass over a fixed text of about 75 tokens, right
    /// after loading, on the fastest thread count tried: how fast this
    /// machine runs the model.
    pub warm_micros: u32,
    /// Name of the model.
    pub model: String,
    /// The runtime and the instruction sets it was built for. Printable
    /// ASCII only.
    pub runtime: String,
}

impl fmt::Debug for Ready {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ready")
            .field("version", &self.version)
            .field("threads", &self.threads)
            .field("restrictions", &self.restrictions)
            .finish_non_exhaustive()
    }
}

/// A message from the host.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    Score(ScoreRequest),
    Complete(CompleteRequest),
    Cancel,
}

impl fmt::Debug for Request {
    /// Never the text: these travel through code that may log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Request::Score(r) => write!(f, "Score(<{} bytes>)", r.reading.len() + r.draft.len()),
            Request::Complete(r) => write!(f, "Complete(<{} bytes>)", r.reading.len()),
            Request::Cancel => f.write_str("Cancel"),
        }
    }
}

/// A message from the inference process.
#[derive(Clone, PartialEq)]
pub enum Reply {
    Ready(Ready),
    Failed(StartFailure),
    Scored(Score),
    Completed(Completion),
    Error(ErrorCode),
}

impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reply::Ready(ready) => ready.fmt(f),
            Reply::Failed(reason) => write!(f, "Failed({reason:?})"),
            Reply::Scored(score) => write!(f, "Scored(<{} places>)", score.disagreements.len()),
            Reply::Completed(c) => write!(f, "Completed(<{} bytes>)", c.text.len()),
            Reply::Error(code) => write!(f, "Error({code:?})"),
        }
    }
}

/// Why a request got no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    Cancelled = 1,
    TooLong = 2,
    Backend = 3,
}

impl From<&ScoreError> for ErrorCode {
    fn from(error: &ScoreError) -> Self {
        match error {
            ScoreError::Cancelled | ScoreError::TimedOut => ErrorCode::Cancelled,
            ScoreError::TooLong => ErrorCode::TooLong,
            ScoreError::Backend(_) => ErrorCode::Backend,
        }
    }
}

/// Why bytes are not a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    /// A frame length outside the bounds.
    FrameLength,
    /// The body ended early.
    Truncated,
    /// Bytes left over after the message.
    Trailing,
    /// An unknown message type.
    UnknownType,
    /// A field is over its limit or has a value that is not allowed.
    Invalid,
    /// A string is not UTF-8.
    Utf8,
    /// A message that is too large to send was to be encoded.
    TooLarge,
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            WireError::FrameLength => "frame length out of bounds",
            WireError::Truncated => "message ends early",
            WireError::Trailing => "bytes after the message",
            WireError::UnknownType => "unknown message type",
            WireError::Invalid => "field out of bounds",
            WireError::Utf8 => "text is not UTF-8",
            WireError::TooLarge => "message too large",
        })
    }
}

impl std::error::Error for WireError {}

const SCORE: u8 = 0x01;
const COMPLETE: u8 = 0x02;
const CANCEL: u8 = 0x03;
const READY: u8 = 0x80;
const FAILED: u8 = 0x81;
const SCORED: u8 = 0x90;
const COMPLETED: u8 = 0x91;
const ERROR: u8 = 0x9f;

// --- encoding ----------------------------------------------------------------

struct Writer<'a> {
    out: &'a mut Vec<u8>,
    start: usize,
}

impl<'a> Writer<'a> {
    fn new(out: &'a mut Vec<u8>, kind: u8, id: u32) -> Self {
        let start = out.len();
        out.extend_from_slice(&[0; FRAME_HEADER_LEN]);
        out.push(kind);
        out.extend_from_slice(&id.to_le_bytes());
        Writer { out, start }
    }

    fn u8(&mut self, value: u8) {
        self.out.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    fn str(&mut self, text: &str, max: usize) -> Result<(), WireError> {
        if text.len() > max || text.len() > usize::from(u16::MAX) {
            return Err(WireError::TooLarge);
        }
        self.u16(text.len() as u16);
        self.out.extend_from_slice(text.as_bytes());
        Ok(())
    }

    fn usage(&mut self, usage: &Usage) {
        self.u32(usage.evaluated);
        self.u32(usage.reused);
        self.u32(usage.passes);
    }

    /// Fills in the length. On error the frame is removed again.
    fn finish(self, result: Result<(), WireError>) -> Result<(), WireError> {
        let body = self.out.len() - self.start - FRAME_HEADER_LEN;
        match result {
            Ok(()) if body > MAX_FRAME_LEN => {
                self.out.truncate(self.start);
                Err(WireError::TooLarge)
            }
            Ok(()) => {
                self.out[self.start..self.start + FRAME_HEADER_LEN]
                    .copy_from_slice(&(body as u32).to_le_bytes());
                Ok(())
            }
            Err(error) => {
                self.out.truncate(self.start);
                Err(error)
            }
        }
    }
}

/// Appends `request` to `out` as one frame.
pub fn encode_request(id: u32, request: &Request, out: &mut Vec<u8>) -> Result<(), WireError> {
    let kind = match request {
        Request::Score(_) => SCORE,
        Request::Complete(_) => COMPLETE,
        Request::Cancel => CANCEL,
    };
    let mut w = Writer::new(out, kind, id);
    let result = (|| {
        match request {
            Request::Score(r) => {
                w.str(&r.left_context, MAX_CONTEXT_BYTES)?;
                w.str(&r.reading, MAX_READING_BYTES)?;
                w.str(&r.draft, MAX_DRAFT_BYTES)?;
            }
            Request::Complete(r) => {
                w.str(&r.left_context, MAX_CONTEXT_BYTES)?;
                w.str(&r.reading, MAX_READING_BYTES)?;
                w.str(&r.prefix, MAX_DRAFT_BYTES)?;
                if r.max_chars > MAX_COMPLETION_CHARS {
                    return Err(WireError::TooLarge);
                }
                w.u16(r.max_chars as u16);
            }
            Request::Cancel => {}
        }
        Ok(())
    })();
    w.finish(result)
}

/// Appends `reply` to `out` as one frame.
pub fn encode_reply(id: u32, reply: &Reply, out: &mut Vec<u8>) -> Result<(), WireError> {
    let kind = match reply {
        Reply::Ready(_) => READY,
        Reply::Failed(_) => FAILED,
        Reply::Scored(_) => SCORED,
        Reply::Completed(_) => COMPLETED,
        Reply::Error(_) => ERROR,
    };
    let mut w = Writer::new(out, kind, id);
    let result = (|| {
        match reply {
            Reply::Ready(ready) => {
                w.u16(ready.version);
                w.u16(ready.threads);
                w.u16(ready.restrictions);
                w.u32(ready.hash_millis);
                w.u32(ready.load_millis);
                w.u32(ready.warm_micros);
                w.str(&ready.model, MAX_NAME_BYTES)?;
                w.str(&ready.runtime, MAX_RUNTIME_BYTES)?;
            }
            Reply::Failed(reason) => w.u8(*reason as u8),
            Reply::Scored(score) => {
                if score.disagreements.len() > MAX_DISAGREEMENTS {
                    return Err(WireError::TooLarge);
                }
                w.f32(score.log_prob);
                w.usage(&score.usage);
                w.u16(score.disagreements.len() as u16);
                for d in &score.disagreements {
                    w.u32(u32::try_from(d.at).map_err(|_| WireError::TooLarge)?);
                    w.f32(d.margin);
                    w.str(&d.proposal, MAX_PROPOSAL_BYTES)?;
                }
            }
            Reply::Completed(completion) => {
                w.u8(u8::from(completion.finished));
                w.usage(&completion.usage);
                w.str(&completion.text, MAX_COMPLETION_BYTES)?;
            }
            Reply::Error(code) => w.u8(*code as u8),
        }
        Ok(())
    })();
    w.finish(result)
}

// --- decoding ----------------------------------------------------------------

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.bytes.len() < n {
            return Err(WireError::Truncated);
        }
        let (head, tail) = self.bytes.split_at(n);
        self.bytes = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, WireError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, WireError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// A finite number.
    fn f32(&mut self) -> Result<f32, WireError> {
        let value = f32::from_bits(self.u32()?);
        if value.is_finite() {
            Ok(value)
        } else {
            Err(WireError::Invalid)
        }
    }

    fn str(&mut self, max: usize) -> Result<String, WireError> {
        let len = usize::from(self.u16()?);
        if len > max {
            return Err(WireError::Invalid);
        }
        let bytes = self.take(len)?;
        let text = std::str::from_utf8(bytes).map_err(|_| WireError::Utf8)?;
        Ok(text.to_string())
    }

    fn usage(&mut self) -> Result<Usage, WireError> {
        Ok(Usage {
            evaluated: self.u32()?,
            reused: self.u32()?,
            passes: self.u32()?,
        })
    }

    fn end(&self) -> Result<(), WireError> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(WireError::Trailing)
        }
    }
}

fn header(body: &[u8]) -> Result<(u8, u32, Reader<'_>), WireError> {
    if body.len() < MIN_FRAME_LEN || body.len() > MAX_FRAME_LEN {
        return Err(WireError::FrameLength);
    }
    let id = u32::from_le_bytes([body[1], body[2], body[3], body[4]]);
    Ok((body[0], id, Reader { bytes: &body[5..] }))
}

/// Decodes the body of a frame from the host.
pub fn decode_request(body: &[u8]) -> Result<(u32, Request), WireError> {
    let (kind, id, mut r) = header(body)?;
    let request = match kind {
        SCORE => Request::Score(ScoreRequest {
            left_context: r.str(MAX_CONTEXT_BYTES)?,
            reading: r.str(MAX_READING_BYTES)?,
            draft: r.str(MAX_DRAFT_BYTES)?,
        }),
        COMPLETE => {
            let left_context = r.str(MAX_CONTEXT_BYTES)?;
            let reading = r.str(MAX_READING_BYTES)?;
            let prefix = r.str(MAX_DRAFT_BYTES)?;
            let max_chars = usize::from(r.u16()?);
            if max_chars > MAX_COMPLETION_CHARS {
                return Err(WireError::Invalid);
            }
            Request::Complete(CompleteRequest {
                left_context,
                reading,
                prefix,
                max_chars,
            })
        }
        CANCEL => Request::Cancel,
        _ => return Err(WireError::UnknownType),
    };
    r.end()?;
    Ok((id, request))
}

/// Decodes the body of a frame from the inference process.
///
/// The values are well-formed (finite numbers, text within its limits,
/// printable names) but not yet checked against any request: offsets may
/// point anywhere. [`crate::remote`] does that.
pub fn decode_reply(body: &[u8]) -> Result<(u32, Reply), WireError> {
    let (kind, id, mut r) = header(body)?;
    let reply = match kind {
        READY => {
            let ready = Ready {
                version: r.u16()?,
                threads: r.u16()?,
                restrictions: r.u16()?,
                hash_millis: r.u32()?,
                load_millis: r.u32()?,
                warm_micros: r.u32()?,
                model: r.str(MAX_NAME_BYTES)?,
                runtime: r.str(MAX_RUNTIME_BYTES)?,
            };
            let printable = |text: &str| text.bytes().all(|b| (0x20..0x7f).contains(&b));
            if ready.restrictions & !restriction::ALL != 0
                || !printable(&ready.model)
                || !printable(&ready.runtime)
            {
                return Err(WireError::Invalid);
            }
            Reply::Ready(ready)
        }
        FAILED => Reply::Failed(StartFailure::from_u8(r.u8()?).ok_or(WireError::Invalid)?),
        SCORED => {
            let log_prob = r.f32()?;
            let usage = r.usage()?;
            let count = usize::from(r.u16()?);
            if count > MAX_DISAGREEMENTS {
                return Err(WireError::Invalid);
            }
            let mut disagreements = Vec::with_capacity(count);
            for _ in 0..count {
                let at = r.u32()? as usize;
                let margin = r.f32()?;
                let proposal = r.str(MAX_PROPOSAL_BYTES)?;
                if proposal.is_empty() || at > MAX_DRAFT_BYTES {
                    return Err(WireError::Invalid);
                }
                disagreements.push(Disagreement {
                    at,
                    proposal,
                    margin,
                });
            }
            Reply::Scored(Score {
                disagreements,
                log_prob,
                usage,
            })
        }
        COMPLETED => {
            let finished = match r.u8()? {
                0 => false,
                1 => true,
                _ => return Err(WireError::Invalid),
            };
            Reply::Completed(Completion {
                finished,
                usage: r.usage()?,
                text: r.str(MAX_COMPLETION_BYTES)?,
            })
        }
        ERROR => Reply::Error(match r.u8()? {
            1 => ErrorCode::Cancelled,
            2 => ErrorCode::TooLong,
            3 => ErrorCode::Backend,
            _ => return Err(WireError::Invalid),
        }),
        _ => return Err(WireError::UnknownType),
    };
    r.end()?;
    Ok((id, reply))
}

/// Splits a byte stream into frame bodies.
///
/// A length prefix outside the bounds is an error as soon as it is seen, so
/// the buffer never holds more than one largest frame and one read.
#[derive(Debug, Default)]
pub struct Frames {
    bytes: Vec<u8>,
    start: usize,
}

impl Frames {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends bytes read from the stream. Take every complete frame out
    /// with [`Frames::next`] before appending more.
    pub fn extend(&mut self, bytes: &[u8]) {
        if self.start > 0 {
            self.bytes.drain(..self.start);
            self.start = 0;
        }
        self.bytes.extend_from_slice(bytes);
    }

    /// The body of the next complete frame, if one has arrived.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Option<&[u8]>, WireError> {
        let rest = &self.bytes[self.start..];
        if rest.len() < FRAME_HEADER_LEN {
            return Ok(None);
        }
        let len = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        if !(MIN_FRAME_LEN..=MAX_FRAME_LEN).contains(&len) {
            return Err(WireError::FrameLength);
        }
        if rest.len() < FRAME_HEADER_LEN + len {
            return Ok(None);
        }
        let body_start = self.start + FRAME_HEADER_LEN;
        self.start = body_start + len;
        Ok(Some(&self.bytes[body_start..body_start + len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(frame: &[u8]) -> &[u8] {
        let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
        assert_eq!(frame.len(), FRAME_HEADER_LEN + len);
        &frame[FRAME_HEADER_LEN..]
    }

    fn requests() -> Vec<Request> {
        vec![
            Request::Score(ScoreRequest {
                left_context: "昨日、".to_string(),
                reading: "きょうは".to_string(),
                draft: "今日は".to_string(),
            }),
            Request::Complete(CompleteRequest {
                left_context: String::new(),
                reading: "よんじゅうご".to_string(),
                prefix: "4".to_string(),
                max_chars: 8,
            }),
            Request::Cancel,
        ]
    }

    fn replies() -> Vec<Reply> {
        vec![
            Reply::Ready(Ready {
                version: WIRE_VERSION,
                threads: 2,
                restrictions: restriction::ALL,
                hash_millis: 310,
                load_millis: 95,
                warm_micros: 21_000,
                model: "zenz-v3.2-small".to_string(),
                runtime: "llama.cpp 756aea708a09 | AVX2 = 1".to_string(),
            }),
            Reply::Failed(StartFailure::WrongHash),
            Reply::Scored(Score {
                disagreements: vec![Disagreement {
                    at: 3,
                    proposal: "日".to_string(),
                    margin: 2.5,
                }],
                log_prob: -7.25,
                usage: Usage {
                    evaluated: 12,
                    reused: 30,
                    passes: 1,
                },
            }),
            Reply::Completed(Completion {
                text: "45".to_string(),
                finished: true,
                usage: Usage::default(),
            }),
            Reply::Error(ErrorCode::Cancelled),
        ]
    }

    #[test]
    fn every_message_survives_a_round_trip() {
        for (id, request) in requests().into_iter().enumerate() {
            let mut frame = Vec::new();
            encode_request(id as u32 + 1, &request, &mut frame).unwrap();
            assert_eq!(decode_request(body(&frame)), Ok((id as u32 + 1, request)));
        }
        for (id, reply) in replies().into_iter().enumerate() {
            let mut frame = Vec::new();
            encode_reply(id as u32, &reply, &mut frame).unwrap();
            let (got_id, got) = decode_reply(body(&frame)).unwrap();
            assert_eq!(got_id, id as u32);
            assert!(got == reply);
        }
    }

    #[test]
    fn every_truncation_and_every_extension_is_refused() {
        let mut frames = Vec::new();
        for request in requests() {
            let mut frame = Vec::new();
            encode_request(7, &request, &mut frame).unwrap();
            frames.push((true, frame));
        }
        for reply in replies() {
            let mut frame = Vec::new();
            encode_reply(7, &reply, &mut frame).unwrap();
            frames.push((false, frame));
        }
        for (is_request, frame) in frames {
            let body = body(&frame);
            let decode = |bytes: &[u8]| {
                if is_request {
                    decode_request(bytes).is_ok()
                } else {
                    decode_reply(bytes).is_ok()
                }
            };
            for cut in 0..body.len() {
                assert!(!decode(&body[..cut]), "accepted {cut} of {}", body.len());
            }
            let mut longer = body.to_vec();
            longer.push(0);
            assert!(!decode(&longer));
        }
    }

    /// Flips bits and bytes of valid messages: the decoders must return,
    /// with a value or an error, and never panic. The fuzz targets do the
    /// same at length; this runs with the ordinary tests.
    #[test]
    fn mutated_messages_never_panic() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut bodies = Vec::new();
        for request in requests() {
            let mut frame = Vec::new();
            encode_request(1, &request, &mut frame).unwrap();
            bodies.push(body(&frame).to_vec());
        }
        for reply in replies() {
            let mut frame = Vec::new();
            encode_reply(1, &reply, &mut frame).unwrap();
            bodies.push(body(&frame).to_vec());
        }
        for original in &bodies {
            for _ in 0..4000 {
                let mut bytes = original.clone();
                for _ in 0..=(next() % 3) {
                    let at = (next() % bytes.len() as u64) as usize;
                    bytes[at] = next() as u8;
                }
                let _ = decode_request(&bytes);
                let _ = decode_reply(&bytes);
            }
        }
    }

    #[test]
    fn values_outside_their_bounds_are_refused() {
        // A margin that is not a number.
        let mut frame = Vec::new();
        let scored = Reply::Scored(Score {
            disagreements: vec![Disagreement {
                at: 0,
                proposal: "x".to_string(),
                margin: f32::NAN,
            }],
            ..Score::default()
        });
        encode_reply(1, &scored, &mut frame).unwrap();
        assert_eq!(decode_reply(body(&frame)), Err(WireError::Invalid));

        // A runtime description with a control character.
        let mut frame = Vec::new();
        let ready = Reply::Ready(Ready {
            runtime: "a\nb".to_string(),
            ..Ready::default()
        });
        encode_reply(0, &ready, &mut frame).unwrap();
        assert_eq!(decode_reply(body(&frame)), Err(WireError::Invalid));

        // Text over its limit cannot even be encoded.
        let mut frame = Vec::new();
        let long = Request::Score(ScoreRequest {
            left_context: String::new(),
            reading: "あ".repeat(MAX_READING_BYTES),
            draft: String::new(),
        });
        assert_eq!(
            encode_request(1, &long, &mut frame),
            Err(WireError::TooLarge)
        );
        assert!(frame.is_empty());
    }

    #[test]
    fn frames_are_split_whatever_the_chunking() {
        let mut stream = Vec::new();
        for (id, request) in requests().into_iter().enumerate() {
            encode_request(id as u32, &request, &mut stream).unwrap();
        }
        for chunk in [1, 2, 7, stream.len()] {
            let mut frames = Frames::new();
            let mut seen = Vec::new();
            for piece in stream.chunks(chunk) {
                frames.extend(piece);
                while let Some(body) = frames.next().unwrap() {
                    seen.push(decode_request(body).unwrap().1);
                }
            }
            assert_eq!(seen, requests());
        }
        let mut frames = Frames::new();
        frames.extend(&(MAX_FRAME_LEN as u32 + 1).to_le_bytes());
        assert_eq!(frames.next(), Err(WireError::FrameLength));
        let mut frames = Frames::new();
        frames.extend(&4u32.to_le_bytes());
        assert_eq!(frames.next(), Err(WireError::FrameLength));
    }
}
