//! Encoding and decoding of protocol messages.
//!
//! A frame is a 4-byte little-endian body length followed by the body. The
//! body is a 1-byte message type, a 4-byte little-endian sequence number, and
//! a payload that depends on the type. Integers are little-endian; strings
//! are a 2-byte length followed by that many bytes of UTF-8.
//!
//! The decoder is strict: every length is checked against the bytes that are
//! actually there and against the per-field limits in [`super`], unknown flag
//! bits and trailing bytes are errors, and nothing is allocated before the
//! bytes backing it have been seen. It never panics on any input; the unit
//! tests and the fuzz target in `fuzz/` hold it to that.

use std::fmt;

use super::{
    Candidate, CandidateList, Composition, EngineState, ErrorCode, FRAME_HEADER_LEN, HELLO_MAGIC,
    MAX_CANDIDATES, MAX_COMMIT_BYTES, MAX_CONTEXT_BYTES, MAX_FRAME_LEN, MAX_KEYS_BYTES,
    MAX_PREFIX_BYTES, MAX_READING_BYTES, MAX_ROMAJI_TABLE_BYTES, MAX_SEGMENTS, MAX_TEXT_BYTES,
    MAX_VERSION_BYTES, Reply, Request, Segment, Setting, Status, Update, UpdateSource, Want,
};

// Message types, client to host.
const T_HELLO: u8 = 0x01;
const T_STATUS: u8 = 0x02;
const T_INPUT: u8 = 0x10;
const T_BACKSPACE: u8 = 0x11;
const T_SET_READING: u8 = 0x12;
const T_CANDIDATES: u8 = 0x13;
const T_COMMIT: u8 = 0x14;
const T_CANCEL: u8 = 0x15;
const T_SET_LEFT_CONTEXT: u8 = 0x16;
const T_CONFIGURE: u8 = 0x17;

// Message types, host to client.
const T_HELLO_ACK: u8 = 0x81;
const T_STATUS_REPLY: u8 = 0x82;
const T_COMPOSITION: u8 = 0x90;
const T_CANDIDATE_LIST: u8 = 0x91;
const T_ACK: u8 = 0x92;
const T_UPDATE: u8 = 0xa0;
const T_ERROR: u8 = 0xff;

// Setting ids.
const S_LATE_UPDATES: u8 = 1;
const S_ROMAJI_TABLE: u8 = 2;

const FLAG_SEGMENTS: u8 = 0x01;
const FLAG_TRUNCATED: u8 = 0x01;
const FLAG_LAST: u8 = 0x02;

/// Bytes a candidate list occupies before its first candidate.
const CANDIDATE_LIST_HEADER: usize = 1;

/// Why a message could not be decoded. Carries no message content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    /// The body ends before the message does.
    Truncated,
    /// The body continues after the message ends.
    TrailingBytes,
    /// The message type is not one this build knows. The sequence number is
    /// included so that a host can answer [`ErrorCode::Unsupported`].
    UnknownType {
        /// The unknown type byte.
        message_type: u8,
        /// The sequence number of the message.
        seq: u32,
    },
    /// A setting id is not one this build knows.
    UnknownSetting {
        /// The sequence number of the message.
        seq: u32,
    },
    /// A string is not valid UTF-8.
    InvalidUtf8,
    /// A string or list is longer than the protocol allows.
    TooLong,
    /// A field holds a value the protocol does not define.
    InvalidValue,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::Truncated => f.write_str("message is truncated"),
            DecodeError::TrailingBytes => f.write_str("message has trailing bytes"),
            DecodeError::UnknownType { message_type, .. } => {
                write!(f, "unknown message type {message_type:#04x}")
            }
            DecodeError::UnknownSetting { .. } => f.write_str("unknown setting"),
            DecodeError::InvalidUtf8 => f.write_str("string is not valid UTF-8"),
            DecodeError::TooLong => f.write_str("field is longer than the protocol allows"),
            DecodeError::InvalidValue => f.write_str("field has an undefined value"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Why a message could not be encoded. Carries no message content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeError {
    /// A string or list is longer than the protocol allows.
    FieldTooLong(&'static str),
    /// A field holds a value the protocol does not allow (the decoder would
    /// refuse it).
    InvalidValue(&'static str),
    /// The whole message does not fit in a frame.
    FrameTooLarge,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncodeError::FieldTooLong(field) => {
                write!(f, "`{field}` is longer than the protocol allows")
            }
            EncodeError::InvalidValue(field) => {
                write!(f, "`{field}` has a value the protocol does not allow")
            }
            EncodeError::FrameTooLarge => f.write_str("message does not fit in a frame"),
        }
    }
}

impl std::error::Error for EncodeError {}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

struct Writer<'a> {
    out: &'a mut Vec<u8>,
    start: usize,
}

impl<'a> Writer<'a> {
    fn begin(out: &'a mut Vec<u8>, message_type: u8, seq: u32) -> Self {
        let start = out.len();
        out.extend_from_slice(&[0; FRAME_HEADER_LEN]);
        out.push(message_type);
        out.extend_from_slice(&seq.to_le_bytes());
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

    fn string(&mut self, field: &'static str, text: &str, max: usize) -> Result<(), EncodeError> {
        if text.len() > max || text.len() > usize::from(u16::MAX) {
            return Err(EncodeError::FieldTooLong(field));
        }
        self.u16(text.len() as u16);
        self.out.extend_from_slice(text.as_bytes());
        Ok(())
    }

    fn want(&mut self, want: Want) -> Result<(), EncodeError> {
        if usize::from(want.candidates) > MAX_CANDIDATES {
            return Err(EncodeError::FieldTooLong("want.candidates"));
        }
        self.u8(want.candidates);
        self.u8(if want.segments { FLAG_SEGMENTS } else { 0 });
        Ok(())
    }

    fn candidates(&mut self, candidates: &[Candidate]) -> Result<(), EncodeError> {
        if candidates.len() > MAX_CANDIDATES {
            return Err(EncodeError::FieldTooLong("candidates"));
        }
        self.u8(candidates.len() as u8);
        for candidate in candidates {
            self.string("candidate.text", &candidate.text, MAX_TEXT_BYTES)?;
            self.u32(candidate.cost as u32);
            if candidate.segments.len() > MAX_SEGMENTS {
                return Err(EncodeError::FieldTooLong("candidate.segments"));
            }
            self.u16(candidate.segments.len() as u16);
            for segment in &candidate.segments {
                self.string("segment.reading", &segment.reading, MAX_TEXT_BYTES)?;
                self.string("segment.surface", &segment.surface, MAX_TEXT_BYTES)?;
                self.u8(u8::from(segment.known));
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<(), EncodeError> {
        let body = self.out.len() - self.start - FRAME_HEADER_LEN;
        if body > MAX_FRAME_LEN {
            return Err(EncodeError::FrameTooLarge);
        }
        self.out[self.start..self.start + FRAME_HEADER_LEN]
            .copy_from_slice(&(body as u32).to_le_bytes());
        Ok(())
    }
}

/// Runs `fill`, and on failure removes whatever it appended to `out`.
fn framed(
    out: &mut Vec<u8>,
    message_type: u8,
    seq: u32,
    fill: impl FnOnce(&mut Writer<'_>) -> Result<(), EncodeError>,
) -> Result<(), EncodeError> {
    let start = out.len();
    let mut writer = Writer::begin(out, message_type, seq);
    let result = fill(&mut writer).and_then(|()| writer.finish());
    if result.is_err() {
        out.truncate(start);
    }
    result
}

/// Appends `request` to `out` as one frame.
///
/// On error nothing is appended.
pub fn encode_request(seq: u32, request: &Request, out: &mut Vec<u8>) -> Result<(), EncodeError> {
    match request {
        Request::Hello {
            min_version,
            max_version,
        } => framed(out, T_HELLO, seq, |w| {
            if min_version > max_version {
                return Err(EncodeError::InvalidValue("version range"));
            }
            w.out.extend_from_slice(&HELLO_MAGIC);
            w.u16(*min_version);
            w.u16(*max_version);
            Ok(())
        }),
        Request::Status => framed(out, T_STATUS, seq, |_| Ok(())),
        Request::Input { keys, want } => framed(out, T_INPUT, seq, |w| {
            if keys.is_empty() || keys.chars().any(char::is_control) {
                return Err(EncodeError::InvalidValue("keys"));
            }
            w.want(*want)?;
            w.string("keys", keys, MAX_KEYS_BYTES)
        }),
        Request::Backspace { want } => framed(out, T_BACKSPACE, seq, |w| w.want(*want)),
        Request::SetReading { reading, want } => framed(out, T_SET_READING, seq, |w| {
            w.want(*want)?;
            w.string("reading", reading, MAX_READING_BYTES)
        }),
        Request::Candidates { want, prefix } => framed(out, T_CANDIDATES, seq, |w| {
            w.want(*want)?;
            w.string("prefix", prefix, MAX_PREFIX_BYTES)
        }),
        Request::Commit { text } => framed(out, T_COMMIT, seq, |w| {
            w.string("text", text, MAX_COMMIT_BYTES)
        }),
        Request::Cancel => framed(out, T_CANCEL, seq, |_| Ok(())),
        Request::SetLeftContext { text } => framed(out, T_SET_LEFT_CONTEXT, seq, |w| {
            w.string("text", text, MAX_CONTEXT_BYTES)
        }),
        Request::Configure(setting) => framed(out, T_CONFIGURE, seq, |w| match setting {
            Setting::LateUpdates(want) => {
                w.u8(S_LATE_UPDATES);
                w.want(*want)
            }
            Setting::RomajiTable(table) => {
                w.u8(S_ROMAJI_TABLE);
                w.string("romaji table", table, MAX_ROMAJI_TABLE_BYTES)
            }
        }),
    }
}

/// Appends `reply` to `out` as one frame.
///
/// On error nothing is appended. A reply whose candidates do not fit in a
/// frame is an error here; use [`fit_candidates`] first.
pub fn encode_reply(seq: u32, reply: &Reply, out: &mut Vec<u8>) -> Result<(), EncodeError> {
    match reply {
        Reply::HelloAck { version, state } => framed(out, T_HELLO_ACK, seq, |w| {
            w.u16(*version);
            w.u8(state_to_wire(*state));
            Ok(())
        }),
        Reply::Status(status) => framed(out, T_STATUS_REPLY, seq, |w| {
            w.u8(state_to_wire(status.state));
            w.u16(status.protocol_version);
            w.u32(status.dictionary_entries);
            w.u16(status.connections);
            w.u8(u8::from(status.late_updates_available));
            w.string("host version", &status.host_version, MAX_VERSION_BYTES)
        }),
        Reply::Composition(composition) => framed(out, T_COMPOSITION, seq, |w| {
            w.u32(composition.revision);
            w.u8(if composition.truncated {
                FLAG_TRUNCATED
            } else {
                0
            });
            w.string("kana", &composition.kana, MAX_TEXT_BYTES)?;
            w.string("pending", &composition.pending, MAX_TEXT_BYTES)?;
            w.string("reading", &composition.reading, MAX_TEXT_BYTES)?;
            w.candidates(&composition.candidates)
        }),
        Reply::Candidates(list) => framed(out, T_CANDIDATE_LIST, seq, |w| {
            w.u32(list.revision);
            w.u8(if list.truncated { FLAG_TRUNCATED } else { 0 });
            w.candidates(&list.candidates)
        }),
        Reply::Ack { revision } => framed(out, T_ACK, seq, |w| {
            w.u32(*revision);
            Ok(())
        }),
        Reply::Update(update) => framed(out, T_UPDATE, seq, |w| {
            w.u32(update.revision);
            w.u8(update.source.to_wire());
            let mut flags = 0;
            if update.truncated {
                flags |= FLAG_TRUNCATED;
            }
            if update.last {
                flags |= FLAG_LAST;
            }
            w.u8(flags);
            w.candidates(&update.candidates)
        }),
        Reply::Error(code) => framed(out, T_ERROR, seq, |w| {
            w.u16(code.to_wire());
            Ok(())
        }),
    }
}

fn state_to_wire(state: EngineState) -> u8 {
    match state {
        EngineState::Warming => 0,
        EngineState::Ready => 1,
        EngineState::Failed => 2,
    }
}

/// Encoded size of one candidate.
fn candidate_len(candidate: &Candidate) -> usize {
    let segments: usize = candidate
        .segments
        .iter()
        .map(|s| 2 + s.reading.len() + 2 + s.surface.len() + 1)
        .sum();
    2 + candidate.text.len() + 4 + 2 + segments
}

/// Whether one candidate respects the per-field limits.
fn candidate_is_encodable(candidate: &Candidate) -> bool {
    candidate.text.len() <= MAX_TEXT_BYTES
        && candidate.segments.len() <= MAX_SEGMENTS
        && candidate
            .segments
            .iter()
            .all(|s| s.reading.len() <= MAX_TEXT_BYTES && s.surface.len() <= MAX_TEXT_BYTES)
}

/// Shortens `candidates` so that a message holding them fits in a frame, and
/// returns whether anything was dropped.
///
/// `other_bytes` is the encoded size of everything else in the message body
/// (see [`composition_overhead`], [`LIST_OVERHEAD`] and [`UPDATE_OVERHEAD`]).
/// Candidates are kept in order up to the first one that does not fit, so the
/// best candidates survive.
pub fn fit_candidates(candidates: &mut Vec<Candidate>, other_bytes: usize) -> bool {
    let mut used = other_bytes.saturating_add(CANDIDATE_LIST_HEADER);
    let mut keep = 0;
    for candidate in candidates.iter().take(MAX_CANDIDATES) {
        let len = candidate_len(candidate);
        if !candidate_is_encodable(candidate) || used.saturating_add(len) > MAX_FRAME_LEN {
            break;
        }
        used += len;
        keep += 1;
    }
    let dropped = keep < candidates.len();
    candidates.truncate(keep);
    dropped
}

/// Body bytes of a [`Reply::Candidates`] besides its candidates.
pub const LIST_OVERHEAD: usize = 5 + 4 + 1;
/// Body bytes of a [`Reply::Update`] besides its candidates.
pub const UPDATE_OVERHEAD: usize = 5 + 4 + 1 + 1;

/// Body bytes of a [`Reply::Composition`] besides its candidates.
pub fn composition_overhead(composition: &Composition) -> usize {
    5 + 4
        + 1
        + 2
        + composition.kana.len()
        + 2
        + composition.pending.len()
        + 2
        + composition.reading.len()
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], DecodeError> {
        if self.bytes.len() < len {
            return Err(DecodeError::Truncated);
        }
        let (head, tail) = self.bytes.split_at(len);
        self.bytes = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, DecodeError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn boolean(&mut self) -> Result<bool, DecodeError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(DecodeError::InvalidValue),
        }
    }

    fn string(&mut self, max: usize) -> Result<String, DecodeError> {
        let len = usize::from(self.u16()?);
        if len > max {
            return Err(DecodeError::TooLong);
        }
        let bytes = self.take(len)?;
        match std::str::from_utf8(bytes) {
            Ok(text) => Ok(text.to_string()),
            Err(_) => Err(DecodeError::InvalidUtf8),
        }
    }

    fn want(&mut self) -> Result<Want, DecodeError> {
        let candidates = self.u8()?;
        if usize::from(candidates) > MAX_CANDIDATES {
            return Err(DecodeError::TooLong);
        }
        let flags = self.u8()?;
        if flags & !FLAG_SEGMENTS != 0 {
            return Err(DecodeError::InvalidValue);
        }
        Ok(Want {
            candidates,
            segments: flags & FLAG_SEGMENTS != 0,
        })
    }

    fn flags(&mut self, allowed: u8) -> Result<u8, DecodeError> {
        let flags = self.u8()?;
        if flags & !allowed != 0 {
            return Err(DecodeError::InvalidValue);
        }
        Ok(flags)
    }

    fn candidates(&mut self) -> Result<Vec<Candidate>, DecodeError> {
        let count = usize::from(self.u8()?);
        if count > MAX_CANDIDATES {
            return Err(DecodeError::TooLong);
        }
        // Capacity is bounded by MAX_CANDIDATES, not by untrusted input alone.
        let mut candidates = Vec::with_capacity(count);
        for _ in 0..count {
            let text = self.string(MAX_TEXT_BYTES)?;
            let cost = self.u32()? as i32;
            let segment_count = usize::from(self.u16()?);
            if segment_count > MAX_SEGMENTS {
                return Err(DecodeError::TooLong);
            }
            // A segment is at least 5 bytes, so a count larger than the
            // remaining bytes can hold is rejected before allocating for it.
            if segment_count > self.bytes.len() / 5 {
                return Err(DecodeError::Truncated);
            }
            let mut segments = Vec::with_capacity(segment_count);
            for _ in 0..segment_count {
                segments.push(Segment {
                    reading: self.string(MAX_TEXT_BYTES)?,
                    surface: self.string(MAX_TEXT_BYTES)?,
                    known: self.boolean()?,
                });
            }
            candidates.push(Candidate {
                text,
                cost,
                segments,
            });
        }
        Ok(candidates)
    }

    fn finish(self) -> Result<(), DecodeError> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(DecodeError::TrailingBytes)
        }
    }
}

fn header(body: &[u8]) -> Result<(u8, u32, Reader<'_>), DecodeError> {
    if body.len() > MAX_FRAME_LEN {
        return Err(DecodeError::TooLong);
    }
    let mut reader = Reader { bytes: body };
    let message_type = reader.u8()?;
    let seq = reader.u32()?;
    Ok((message_type, seq, reader))
}

/// Decodes the body of one frame as a request. Returns the sequence number
/// and the request.
pub fn decode_request(body: &[u8]) -> Result<(u32, Request), DecodeError> {
    let (message_type, seq, mut r) = header(body)?;
    let request = match message_type {
        T_HELLO => {
            if r.take(HELLO_MAGIC.len())? != HELLO_MAGIC {
                return Err(DecodeError::InvalidValue);
            }
            let min_version = r.u16()?;
            let max_version = r.u16()?;
            if min_version > max_version {
                return Err(DecodeError::InvalidValue);
            }
            Request::Hello {
                min_version,
                max_version,
            }
        }
        T_STATUS => Request::Status,
        T_INPUT => {
            let want = r.want()?;
            let keys = r.string(MAX_KEYS_BYTES)?;
            if keys.is_empty() || keys.chars().any(char::is_control) {
                return Err(DecodeError::InvalidValue);
            }
            Request::Input { keys, want }
        }
        T_BACKSPACE => Request::Backspace { want: r.want()? },
        T_SET_READING => {
            let want = r.want()?;
            Request::SetReading {
                reading: r.string(MAX_READING_BYTES)?,
                want,
            }
        }
        T_CANDIDATES => {
            let want = r.want()?;
            Request::Candidates {
                want,
                prefix: r.string(MAX_PREFIX_BYTES)?,
            }
        }
        T_COMMIT => Request::Commit {
            text: r.string(MAX_COMMIT_BYTES)?,
        },
        T_CANCEL => Request::Cancel,
        T_SET_LEFT_CONTEXT => Request::SetLeftContext {
            text: r.string(MAX_CONTEXT_BYTES)?,
        },
        T_CONFIGURE => match r.u8()? {
            S_LATE_UPDATES => Request::Configure(Setting::LateUpdates(r.want()?)),
            S_ROMAJI_TABLE => {
                Request::Configure(Setting::RomajiTable(r.string(MAX_ROMAJI_TABLE_BYTES)?))
            }
            _ => return Err(DecodeError::UnknownSetting { seq }),
        },
        _ => return Err(DecodeError::UnknownType { message_type, seq }),
    };
    r.finish()?;
    Ok((seq, request))
}

/// Decodes the body of one frame as a message from the host. Returns the
/// sequence number and the message.
pub fn decode_reply(body: &[u8]) -> Result<(u32, Reply), DecodeError> {
    let (message_type, seq, mut r) = header(body)?;
    let reply = match message_type {
        T_HELLO_ACK => Reply::HelloAck {
            version: r.u16()?,
            state: state_from_wire(r.u8()?)?,
        },
        T_STATUS_REPLY => Reply::Status(Status {
            state: state_from_wire(r.u8()?)?,
            protocol_version: r.u16()?,
            dictionary_entries: r.u32()?,
            connections: r.u16()?,
            late_updates_available: r.boolean()?,
            host_version: r.string(MAX_VERSION_BYTES)?,
        }),
        T_COMPOSITION => {
            let revision = r.u32()?;
            let flags = r.flags(FLAG_TRUNCATED)?;
            Reply::Composition(Composition {
                revision,
                truncated: flags & FLAG_TRUNCATED != 0,
                kana: r.string(MAX_TEXT_BYTES)?,
                pending: r.string(MAX_TEXT_BYTES)?,
                reading: r.string(MAX_TEXT_BYTES)?,
                candidates: r.candidates()?,
            })
        }
        T_CANDIDATE_LIST => {
            let revision = r.u32()?;
            let flags = r.flags(FLAG_TRUNCATED)?;
            Reply::Candidates(CandidateList {
                revision,
                truncated: flags & FLAG_TRUNCATED != 0,
                candidates: r.candidates()?,
            })
        }
        T_ACK => Reply::Ack { revision: r.u32()? },
        T_UPDATE => {
            let revision = r.u32()?;
            let source = UpdateSource::from_wire(r.u8()?);
            let flags = r.flags(FLAG_TRUNCATED | FLAG_LAST)?;
            Reply::Update(Update {
                revision,
                source,
                truncated: flags & FLAG_TRUNCATED != 0,
                last: flags & FLAG_LAST != 0,
                candidates: r.candidates()?,
            })
        }
        T_ERROR => Reply::Error(ErrorCode::from_wire(r.u16()?)),
        _ => return Err(DecodeError::UnknownType { message_type, seq }),
    };
    r.finish()?;
    Ok((seq, reply))
}

fn state_from_wire(value: u8) -> Result<EngineState, DecodeError> {
    match value {
        0 => Ok(EngineState::Warming),
        1 => Ok(EngineState::Ready),
        2 => Ok(EngineState::Failed),
        _ => Err(DecodeError::InvalidValue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::frame::FrameBuffer;

    fn candidate(text: &str, segments: usize) -> Candidate {
        Candidate {
            text: text.to_string(),
            cost: -42,
            segments: (0..segments)
                .map(|i| Segment {
                    reading: format!("よみ{i}"),
                    surface: format!("読{i}"),
                    known: i % 2 == 0,
                })
                .collect(),
        }
    }

    pub(crate) fn sample_requests() -> Vec<Request> {
        vec![
            Request::Hello {
                min_version: 1,
                max_version: 3,
            },
            Request::Status,
            Request::Input {
                keys: "k".to_string(),
                want: Want::BEST,
            },
            Request::Input {
                keys: "きょう".to_string(),
                want: Want::top(10).with_segments(),
            },
            Request::Backspace { want: Want::NONE },
            Request::SetReading {
                reading: "きょうはいいてんきですね".to_string(),
                want: Want::top(64),
            },
            Request::SetReading {
                reading: String::new(),
                want: Want::NONE,
            },
            Request::Candidates {
                want: Want::top(9).with_segments(),
                prefix: "今日は良".to_string(),
            },
            Request::Commit {
                text: "今日はいい天気ですね".to_string(),
            },
            Request::Cancel,
            Request::SetLeftContext {
                text: "昨日、".to_string(),
            },
            Request::Configure(Setting::LateUpdates(Want::top(5))),
            Request::Configure(Setting::RomajiTable("ka\tか\nkk\tっ\tk\n".to_string())),
        ]
    }

    pub(crate) fn sample_replies() -> Vec<Reply> {
        vec![
            Reply::HelloAck {
                version: 1,
                state: EngineState::Warming,
            },
            Reply::Status(Status {
                state: EngineState::Ready,
                protocol_version: 1,
                host_version: "0.1.0".to_string(),
                dictionary_entries: 1_220_000,
                connections: 3,
                late_updates_available: true,
            }),
            Reply::Composition(Composition {
                revision: 17,
                kana: "きょ".to_string(),
                pending: "k".to_string(),
                reading: "きょk".to_string(),
                candidates: vec![candidate("今日", 2), candidate("京", 0)],
                truncated: false,
            }),
            Reply::Composition(Composition::default()),
            Reply::Candidates(CandidateList {
                revision: u32::MAX,
                candidates: vec![candidate("", 0), candidate("🦀", 3)],
                truncated: true,
            }),
            Reply::Ack { revision: 5 },
            Reply::Update(Update {
                revision: 17,
                source: UpdateSource::Neural,
                candidates: vec![candidate("教派", 1)],
                truncated: false,
                last: true,
            }),
            Reply::Update(Update {
                revision: 1,
                source: UpdateSource::Other(9),
                candidates: Vec::new(),
                truncated: true,
                last: false,
            }),
            Reply::Error(ErrorCode::NotReady),
            Reply::Error(ErrorCode::Other(4242)),
        ]
    }

    fn body(frame: &[u8]) -> &[u8] {
        let len = u32::from_le_bytes(frame[..4].try_into().unwrap()) as usize;
        assert_eq!(len, frame.len() - FRAME_HEADER_LEN);
        &frame[FRAME_HEADER_LEN..]
    }

    #[test]
    fn requests_round_trip() {
        for (n, request) in sample_requests().iter().enumerate() {
            let mut frame = Vec::new();
            encode_request(n as u32 + 1, request, &mut frame).unwrap();
            let (seq, decoded) = decode_request(body(&frame)).unwrap();
            assert_eq!(seq, n as u32 + 1);
            assert_eq!(&decoded, request);
        }
    }

    #[test]
    fn replies_round_trip() {
        for (n, reply) in sample_replies().iter().enumerate() {
            let mut frame = Vec::new();
            encode_reply(n as u32, reply, &mut frame).unwrap();
            let (seq, decoded) = decode_reply(body(&frame)).unwrap();
            assert_eq!(seq, n as u32);
            assert_eq!(&decoded, reply);
        }
    }

    #[test]
    fn every_truncation_is_rejected_without_panicking() {
        let mut frames = Vec::new();
        for request in sample_requests() {
            let mut frame = Vec::new();
            encode_request(9, &request, &mut frame).unwrap();
            frames.push((true, frame));
        }
        for reply in sample_replies() {
            let mut frame = Vec::new();
            encode_reply(9, &reply, &mut frame).unwrap();
            frames.push((false, frame));
        }
        for (is_request, frame) in frames {
            let body = body(&frame);
            for cut in 0..body.len() {
                let result = if is_request {
                    decode_request(&body[..cut]).map(|_| ())
                } else {
                    decode_reply(&body[..cut]).map(|_| ())
                };
                assert!(result.is_err(), "prefix of {cut} bytes was accepted");
            }
            let mut longer = body.to_vec();
            longer.push(0);
            let result = if is_request {
                decode_request(&longer).map(|_| ())
            } else {
                decode_reply(&longer).map(|_| ())
            };
            assert_eq!(result, Err(DecodeError::TrailingBytes));
        }
    }

    #[test]
    fn limits_are_enforced_in_both_directions() {
        let mut out = vec![0xaa];
        let long = "あ".repeat(MAX_READING_BYTES / 3 + 1);
        let request = Request::SetReading {
            reading: long.clone(),
            want: Want::BEST,
        };
        assert_eq!(
            encode_request(1, &request, &mut out),
            Err(EncodeError::FieldTooLong("reading"))
        );
        assert_eq!(out, [0xaa], "a failed encode must not leave bytes behind");
        let input = |keys: &str, want| Request::Input {
            keys: keys.to_string(),
            want,
        };
        assert!(encode_request(1, &input("k", Want::top(65)), &mut out).is_err());
        assert_eq!(
            encode_request(1, &input("", Want::BEST), &mut out),
            Err(EncodeError::InvalidValue("keys"))
        );
        assert_eq!(
            encode_request(1, &input("a\u{8}", Want::BEST), &mut out),
            Err(EncodeError::InvalidValue("keys"))
        );
        assert_eq!(out, [0xaa]);

        // The same over-long reading, hand-encoded, is refused by the decoder.
        let mut body = vec![T_SET_READING, 1, 0, 0, 0, 1, 0];
        body.extend_from_slice(&(long.len() as u16).to_le_bytes());
        body.extend_from_slice(long.as_bytes());
        assert_eq!(decode_request(&body), Err(DecodeError::TooLong));

        // 65 candidates wanted.
        assert_eq!(
            decode_request(&[T_BACKSPACE, 1, 0, 0, 0, 65, 0]),
            Err(DecodeError::TooLong)
        );
        // Unknown flag bit.
        assert_eq!(
            decode_request(&[T_BACKSPACE, 1, 0, 0, 0, 1, 2]),
            Err(DecodeError::InvalidValue)
        );
    }

    #[test]
    fn invalid_content_is_rejected() {
        // Invalid UTF-8 in keys.
        assert_eq!(
            decode_request(&[T_INPUT, 1, 0, 0, 0, 1, 0, 2, 0, 0xff, 0xfe]),
            Err(DecodeError::InvalidUtf8)
        );
        // Control characters and empty keys.
        assert_eq!(
            decode_request(&[T_INPUT, 1, 0, 0, 0, 1, 0, 1, 0, 0x08]),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_request(&[T_INPUT, 1, 0, 0, 0, 1, 0, 0, 0]),
            Err(DecodeError::InvalidValue)
        );
        // Wrong magic, and an inverted version range.
        assert_eq!(
            decode_request(&[T_HELLO, 1, 0, 0, 0, b'X', b'S', b'B', b'M', 1, 0, 1, 0]),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_request(&[T_HELLO, 1, 0, 0, 0, b'T', b'S', b'B', b'M', 2, 0, 1, 0]),
            Err(DecodeError::InvalidValue)
        );
        // Unknown type and unknown setting keep the sequence number.
        assert_eq!(
            decode_request(&[0x7e, 5, 0, 0, 0, 1, 2, 3]),
            Err(DecodeError::UnknownType {
                message_type: 0x7e,
                seq: 5
            })
        );
        assert_eq!(
            decode_request(&[T_CONFIGURE, 6, 0, 0, 0, 99]),
            Err(DecodeError::UnknownSetting { seq: 6 })
        );
        // A reply type is not a request and the other way round.
        assert!(matches!(
            decode_request(&[T_ACK, 1, 0, 0, 0, 0, 0, 0, 0]),
            Err(DecodeError::UnknownType { .. })
        ));
        assert!(matches!(
            decode_reply(&[T_CANCEL, 1, 0, 0, 0]),
            Err(DecodeError::UnknownType { .. })
        ));
        // Undefined engine state, undefined boolean.
        assert_eq!(
            decode_reply(&[T_HELLO_ACK, 1, 0, 0, 0, 1, 0, 3]),
            Err(DecodeError::InvalidValue)
        );
        // A segment count the body cannot hold.
        let mut body = vec![T_CANDIDATE_LIST, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0];
        body.extend_from_slice(&[0, 0, 0, 0, 0xff, 0x03]);
        assert_eq!(decode_reply(&body), Err(DecodeError::Truncated));
    }

    #[test]
    fn candidates_are_fitted_to_the_frame() {
        let big = "漢".repeat(5000); // 15 kB each
        let mut candidates: Vec<Candidate> = (0..10).map(|_| candidate(&big, 0)).collect();
        assert!(fit_candidates(&mut candidates, LIST_OVERHEAD));
        assert_eq!(candidates.len(), 4);
        let mut frame = Vec::new();
        let list = Reply::Candidates(CandidateList {
            revision: 1,
            candidates,
            truncated: true,
        });
        encode_reply(1, &list, &mut frame).unwrap();
        assert!(frame.len() <= MAX_FRAME_LEN + FRAME_HEADER_LEN);
        assert_eq!(decode_reply(body(&frame)).unwrap().1, list);

        // Small lists are untouched; more than MAX_CANDIDATES are cut.
        let mut small = vec![candidate("今日", 2); 3];
        assert!(!fit_candidates(&mut small, LIST_OVERHEAD));
        assert_eq!(small.len(), 3);
        let mut many = vec![candidate("今日", 0); MAX_CANDIDATES + 5];
        assert!(fit_candidates(&mut many, UPDATE_OVERHEAD));
        assert_eq!(many.len(), MAX_CANDIDATES);

        // A candidate that breaks a field limit is dropped rather than
        // failing the encode later.
        let mut oversized = vec![candidate(&"a".repeat(MAX_TEXT_BYTES + 1), 0)];
        assert!(fit_candidates(&mut oversized, LIST_OVERHEAD));
        assert!(oversized.is_empty());

        // The overhead constants match the encoder exactly: a list filled to
        // the last byte still encodes.
        let composition = Composition {
            revision: 1,
            kana: "かな".to_string(),
            pending: "k".to_string(),
            reading: "かなk".to_string(),
            candidates: Vec::new(),
            truncated: false,
        };
        let overhead = composition_overhead(&composition);
        let room = MAX_FRAME_LEN - overhead - CANDIDATE_LIST_HEADER - 8;
        let mut exact = vec![candidate(&"a".repeat(MAX_TEXT_BYTES), 0)];
        exact.push(candidate(&"a".repeat(room - MAX_TEXT_BYTES - 8), 0));
        assert!(!fit_candidates(&mut exact, overhead));
        let mut frame = Vec::new();
        let reply = Reply::Composition(Composition {
            candidates: exact,
            ..composition
        });
        encode_reply(1, &reply, &mut frame).unwrap();
        assert_eq!(frame.len(), MAX_FRAME_LEN + FRAME_HEADER_LEN);
    }

    /// xorshift64*: a small deterministic generator, so the test needs no
    /// dependency and fails reproducibly.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    /// A cheap stand-in for the fuzz target that runs in every test run:
    /// mutates valid frames and feeds random bytes, and checks that decoding
    /// never panics and that whatever decodes re-encodes to the same bytes.
    #[test]
    fn mutated_and_random_input_never_panics() {
        let mut seeds: Vec<(bool, Vec<u8>)> = Vec::new();
        for request in sample_requests() {
            let mut frame = Vec::new();
            encode_request(3, &request, &mut frame).unwrap();
            seeds.push((true, frame[FRAME_HEADER_LEN..].to_vec()));
        }
        for reply in sample_replies() {
            let mut frame = Vec::new();
            encode_reply(3, &reply, &mut frame).unwrap();
            seeds.push((false, frame[FRAME_HEADER_LEN..].to_vec()));
        }

        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let rounds = if cfg!(debug_assertions) {
            60_000
        } else {
            400_000
        };
        let mut accepted = 0u32;
        for round in 0..rounds {
            let mut bytes = if round % 8 == 0 {
                let len = rng.below(48);
                (0..len).map(|_| rng.next() as u8).collect()
            } else {
                seeds[rng.below(seeds.len())].1.clone()
            };
            for _ in 0..=rng.below(3) {
                if bytes.is_empty() {
                    break;
                }
                let at = rng.below(bytes.len());
                match rng.below(5) {
                    0 => bytes[at] ^= 1 << rng.below(8),
                    1 => bytes[at] = rng.next() as u8,
                    2 => bytes.truncate(at),
                    3 => bytes.insert(at, rng.next() as u8),
                    _ => bytes[at] = [0, 1, 0x7f, 0x80, 0xff][rng.below(5)],
                }
            }
            if let Ok((seq, request)) = decode_request(&bytes) {
                let mut frame = Vec::new();
                encode_request(seq, &request, &mut frame).unwrap();
                assert_eq!(&frame[FRAME_HEADER_LEN..], &bytes[..]);
                accepted += 1;
            }
            if let Ok((seq, reply)) = decode_reply(&bytes) {
                let mut frame = Vec::new();
                encode_reply(seq, &reply, &mut frame).unwrap();
                assert_eq!(&frame[FRAME_HEADER_LEN..], &bytes[..]);
                accepted += 1;
            }
            // The same bytes as a stream: the framer must not panic either.
            let mut framer = FrameBuffer::new();
            framer.extend(&bytes);
            while let Ok(Some(_)) = framer.next_frame() {}
        }
        assert!(accepted > 1000, "the mutations should leave some valid");
    }
}
