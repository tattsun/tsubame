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
    Candidate, CandidateList, Chosen, Composition, Display, DisplayPiece, Edit, EngineState,
    EntryList, ErrorCode, FRAME_HEADER_LEN, FixedPhrase, HELLO_MAGIC, HistoryEntry, HistoryPage,
    LessonKind, LessonPage, ListedLesson, LiveStatus, MAX_CANDIDATES, MAX_COMMIT_BYTES,
    MAX_CONTEXT_BYTES, MAX_ENTRIES_PER_MESSAGE, MAX_ENTRY_FIELD_BYTES, MAX_ENTRY_POS_BYTES,
    MAX_FRAME_LEN, MAX_KEYS_BYTES, MAX_LISTED, MAX_LISTED_BYTES, MAX_MODEL_NAME_BYTES,
    MAX_PAGE_ITEMS, MAX_PHRASES, MAX_PIECES, MAX_POLICY_BYTES, MAX_PREFIX_BYTES, MAX_READING_BYTES,
    MAX_RECONVERT_BYTES, MAX_RECONVERT_CHARS, MAX_ROMAJI_TABLE_BYTES, MAX_RUNTIME_BYTES,
    MAX_SEARCH_BYTES, MAX_SEGMENTS, MAX_SETTING_NAME_BYTES, MAX_SETTING_VALUE_BYTES,
    MAX_SUGGESTION_BYTES, MAX_SUGGESTIONS, MAX_TEXT_BYTES, MAX_VERSION_BYTES, NeuralState,
    NeuralStatus, Phrase, PhraseList, PieceState, Protections, Reconversion, Reply, Request,
    Segment, Setting, SettingValue, Status, Suggestion, SuggestionSource, SuggestionStatus,
    TextList, TextPage, Update, UpdateSource, UserDataStatus, UserEntry, Want,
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
// Protocol 2.
const T_UNDO_COMMIT: u8 = 0x18;
const T_PHRASES: u8 = 0x19;
const T_PHRASE_CANDIDATES: u8 = 0x1a;
// Protocol 8, next to the request it pages; its reply is its type with the
// high bit set.
const T_PHRASE_PAGE: u8 = 0x1b;
const T_COMMIT_CHOSEN: u8 = 0x1c;
const T_USER_DATA: u8 = 0x20;
const T_SET_LEARNING: u8 = 0x21;
const T_CLEAR_LEARNING: u8 = 0x22;
const T_ADD_ENTRY: u8 = 0x23;
const T_REMOVE_ENTRY: u8 = 0x24;
const T_LIST_ENTRIES: u8 = 0x25;
// Protocol 3.
const T_NEURAL_STATUS: u8 = 0x26;
// Protocol 7. (0x28 was a request of this protocol before it was
// released, and is free.)
const T_LIVE_STATUS: u8 = 0x27;
const T_EDIT: u8 = 0x29;
const T_DECIDE: u8 = 0x2a;
const T_CONVERTING: u8 = 0x2b;
// Protocol 4. Away from the next free numbers after 0x26 and 0x98, which
// other additions take; the reply is the request's type with the high bit
// set, as for HELLO and STATUS.
const T_RECONVERT: u8 = 0x30;
// Protocol 5: the user's settings, in a block of their own.
const T_GET_SETTING: u8 = 0x40;
const T_SET_SETTING: u8 = 0x41;
// Protocol 6, in a block of its own for the same reason (0x40 and 0x50,
// with 0xc0 and 0xd0, are taken by other additions; tests use 0x60 and
// 0x7e as types nobody has). The reply SUGGESTION_STATUS answers the
// request of that name (0x71 | 0x80); SUGGESTED stands for COMPOSITION when
// the composition has suggestions.
const T_FORGET_SUGGESTION: u8 = 0x70;
const T_SUGGESTION_STATUS_REQUEST: u8 = 0x71;
const T_CLEAR_HISTORY: u8 = 0x72;
// Protocol 9: what was learned and committed, as lists the user reads and
// forgets one pair of at a time. One pair of the history is forgotten with
// FORGET_SUGGESTION.
const T_LIST_LESSONS: u8 = 0x2c;
const T_FORGET_LESSON: u8 = 0x2d;
const T_LIST_HISTORY: u8 = 0x2e;

// Message types, host to client.
const T_HELLO_ACK: u8 = 0x81;
const T_STATUS_REPLY: u8 = 0x82;
// Protocol 13: STATUS with what the host took away from itself after it.
// A type of its own, so that STATUS keeps its shape for older frontends,
// whose decoders refuse bytes after its last field.
const T_STATUS_PROTECTIONS: u8 = 0x83;
const T_COMPOSITION: u8 = 0x90;
const T_CANDIDATE_LIST: u8 = 0x91;
const T_ACK: u8 = 0x92;
// Protocol 2.
const T_PHRASE_LIST: u8 = 0x93;
const T_TEXT_LIST: u8 = 0x94;
const T_COUNT: u8 = 0x95;
const T_ENTRY_LIST: u8 = 0x96;
const T_USER_DATA_STATUS: u8 = 0x97;
// Protocol 3.
const T_NEURAL_STATUS_REPLY: u8 = 0x98;
// Protocol 7.
const T_LIVE_STATUS_REPLY: u8 = 0x99;
const T_DISPLAY: u8 = 0x9a;
// Protocol 8.
const T_TEXT_PAGE: u8 = 0x9b;
// Protocol 9.
const T_LESSON_PAGE: u8 = 0x9c;
const T_HISTORY_PAGE: u8 = 0x9d;
const T_UPDATE: u8 = 0xa0;
// Protocol 4.
const T_RECONVERSION: u8 = 0xb0;
// Protocol 5.
const T_SETTING: u8 = 0xc0;
// Protocol 6.
const T_SUGGESTED: u8 = 0xf0;
const T_SUGGESTION_STATUS: u8 = 0xf1;
const T_ERROR: u8 = 0xff;

// Setting ids.
const S_LATE_UPDATES: u8 = 1;
const S_ROMAJI_TABLE: u8 = 2;
const S_SECURE_INPUT: u8 = 3;
// Protocol 6. Ids 4 to 7 are left to work in flight elsewhere.
const S_SUGGESTIONS: u8 = 8;

const FLAG_SEGMENTS: u8 = 0x01;
const FLAG_TRUNCATED: u8 = 0x01;
const FLAG_LAST: u8 = 0x02;
const FLAG_HAS_TEXT: u8 = 0x01;
const FLAG_FOUND: u8 = 0x01;
const FLAG_AVAILABLE: u8 = 0x01;
const FLAG_LEARNING: u8 = 0x02;
const FLAG_SECURE: u8 = 0x04;
const FLAG_ENABLED: u8 = 0x01;
const FLAG_CHANGED: u8 = 0x01;
const FLAG_MORE: u8 = 0x02;
const FLAG_LIVE: u8 = 0x04;
const FLAG_SETTLED: u8 = 0x01;
const FLAG_UNSURE: u8 = 0x02;
const FLAG_MODEL_CHANGED: u8 = 0x04;
const FLAG_PAGE_MORE: u8 = 0x01;

// Kinds of lessons (protocol 9).
const K_SPELLINGS: u8 = 1;
const K_WORDS: u8 = 2;

// Edit operations.
const E_INSERT: u8 = 1;
const E_BACKSPACE: u8 = 2;
const E_DELETE: u8 = 3;
const E_CARET: u8 = 4;
const E_SET_READING: u8 = 5;
const E_FLUSH: u8 = 6;
const FLAG_USER_SET: u8 = 0x01;
const FLAG_HISTORY_STORED: u8 = 0x01;
const FLAG_HISTORY_SECURE: u8 = 0x02;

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

    /// What a request for a page of a list (protocol 9) carries after its
    /// kind: where it starts, how many, and the search.
    fn page_request(&mut self, search: &str, start: u32, count: u16) -> Result<(), EncodeError> {
        if usize::from(count) > MAX_PAGE_ITEMS {
            return Err(EncodeError::FieldTooLong("count"));
        }
        if search.chars().any(char::is_control) {
            return Err(EncodeError::InvalidValue("search"));
        }
        self.u32(start);
        self.u16(count);
        self.string("search", search, MAX_SEARCH_BYTES)
    }

    /// The start of a page of a list (protocol 9), before its pairs.
    fn page_header(
        &mut self,
        generation: u32,
        total: u32,
        start: u32,
        count: usize,
    ) -> Result<(), EncodeError> {
        if count > MAX_PAGE_ITEMS {
            return Err(EncodeError::FieldTooLong("page"));
        }
        if !is_list_shape(total, start, count) {
            return Err(EncodeError::InvalidValue("page"));
        }
        self.u32(generation);
        self.u32(total);
        self.u32(start);
        self.u16(count as u16);
        Ok(())
    }

    /// A reading and a spelling or text of a listed pair (protocol 9).
    fn pair(&mut self, reading: &str, text: &str) -> Result<(), EncodeError> {
        if !is_listed_text(reading) || !is_listed_text(text) {
            return Err(EncodeError::InvalidValue("pair"));
        }
        self.string("reading", reading, MAX_LISTED_BYTES)?;
        self.string("text", text, MAX_LISTED_BYTES)
    }

    /// A string of printable ASCII: a name, not text.
    fn label(&mut self, field: &'static str, text: &str, max: usize) -> Result<(), EncodeError> {
        if !is_label(text.as_bytes()) {
            return Err(EncodeError::InvalidValue(field));
        }
        self.string(field, text, max)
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

    fn fixed(&mut self, fixed: &[FixedPhrase]) -> Result<(), EncodeError> {
        if fixed.len() > MAX_PHRASES {
            return Err(EncodeError::FieldTooLong("fixed"));
        }
        self.u16(fixed.len() as u16);
        for phrase in fixed {
            if phrase.chars == 0 {
                return Err(EncodeError::InvalidValue("fixed.chars"));
            }
            self.u16(phrase.chars);
            match &phrase.text {
                Some(text) => {
                    self.u8(FLAG_HAS_TEXT);
                    self.string("fixed.text", text, MAX_TEXT_BYTES)?;
                }
                None => self.u8(0),
            }
        }
        Ok(())
    }

    fn composition(&mut self, composition: &Composition) -> Result<(), EncodeError> {
        self.u32(composition.revision);
        self.u8(if composition.truncated {
            FLAG_TRUNCATED
        } else {
            0
        });
        self.string("kana", &composition.kana, MAX_TEXT_BYTES)?;
        self.string("pending", &composition.pending, MAX_TEXT_BYTES)?;
        self.string("reading", &composition.reading, MAX_TEXT_BYTES)?;
        self.candidates(&composition.candidates)?;
        if !composition.suggestions.is_empty() {
            self.suggestions(&composition.suggestions)?;
        }
        Ok(())
    }

    /// The count, then the suggestions. A composition has the list only
    /// when it is not empty; a display always has it, 0 for none.
    fn suggestions(&mut self, suggestions: &[Suggestion]) -> Result<(), EncodeError> {
        if suggestions.len() > MAX_SUGGESTIONS {
            return Err(EncodeError::FieldTooLong("suggestions"));
        }
        self.u8(suggestions.len() as u8);
        for suggestion in suggestions {
            if suggestion.text.is_empty() || suggestion.reading.is_empty() {
                return Err(EncodeError::InvalidValue("suggestion"));
            }
            self.string("suggestion.text", &suggestion.text, MAX_SUGGESTION_BYTES)?;
            self.string(
                "suggestion.reading",
                &suggestion.reading,
                MAX_SUGGESTION_BYTES,
            )?;
            self.u8(suggestion.source.to_wire());
        }
        Ok(())
    }

    fn entry(&mut self, entry: &UserEntry) -> Result<(), EncodeError> {
        if !entry.is_valid() {
            return Err(EncodeError::InvalidValue("entry"));
        }
        self.string("entry.reading", &entry.reading, MAX_ENTRY_FIELD_BYTES)?;
        self.string("entry.word", &entry.word, MAX_ENTRY_FIELD_BYTES)?;
        self.string("entry.pos", &entry.pos, MAX_ENTRY_POS_BYTES)?;
        self.string("entry.comment", &entry.comment, MAX_ENTRY_FIELD_BYTES)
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
        Request::CommitChosen { text, how } => framed(out, T_COMMIT_CHOSEN, seq, |w| {
            w.u8(how.code());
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
            Setting::SecureInput(on) => {
                w.u8(S_SECURE_INPUT);
                w.u8(u8::from(*on));
                Ok(())
            }
            Setting::Suggestions(count) => {
                if usize::from(*count) > MAX_SUGGESTIONS {
                    return Err(EncodeError::FieldTooLong("suggestions"));
                }
                w.u8(S_SUGGESTIONS);
                w.u8(*count);
                Ok(())
            }
        }),
        Request::UndoCommit => framed(out, T_UNDO_COMMIT, seq, |_| Ok(())),
        Request::Phrases { fixed } => framed(out, T_PHRASES, seq, |w| w.fixed(fixed)),
        Request::PhraseCandidates { fixed, count } => framed(out, T_PHRASE_CANDIDATES, seq, |w| {
            if usize::from(*count) > MAX_CANDIDATES {
                return Err(EncodeError::FieldTooLong("count"));
            }
            w.u8(*count);
            w.fixed(fixed)
        }),
        Request::UserData => framed(out, T_USER_DATA, seq, |_| Ok(())),
        Request::NeuralStatus => framed(out, T_NEURAL_STATUS, seq, |_| Ok(())),
        Request::SetLearning { on } => framed(out, T_SET_LEARNING, seq, |w| {
            w.u8(u8::from(*on));
            Ok(())
        }),
        Request::ClearLearning => framed(out, T_CLEAR_LEARNING, seq, |_| Ok(())),
        Request::AddEntry(entry) => framed(out, T_ADD_ENTRY, seq, |w| w.entry(entry)),
        Request::RemoveEntry { reading, word } => framed(out, T_REMOVE_ENTRY, seq, |w| {
            w.string("reading", reading, MAX_ENTRY_FIELD_BYTES)?;
            w.string("word", word, MAX_ENTRY_FIELD_BYTES)
        }),
        Request::Reconvert { text, start, end } => framed(out, T_RECONVERT, seq, |w| {
            if !is_reconvert_range(text, *start, *end) {
                return Err(EncodeError::InvalidValue("reconvert range"));
            }
            w.u16(*start);
            w.u16(*end);
            w.string("text", text, MAX_RECONVERT_BYTES)
        }),
        Request::ListEntries { start } => framed(out, T_LIST_ENTRIES, seq, |w| {
            w.u32(*start);
            Ok(())
        }),
        Request::LiveStatus => framed(out, T_LIVE_STATUS, seq, |_| Ok(())),
        Request::Edit(edit) => framed(out, T_EDIT, seq, |w| match edit {
            Edit::Insert(keys) => {
                if keys.is_empty() || keys.chars().any(char::is_control) {
                    return Err(EncodeError::InvalidValue("keys"));
                }
                w.u8(E_INSERT);
                w.string("keys", keys, MAX_KEYS_BYTES)
            }
            Edit::Backspace => {
                w.u8(E_BACKSPACE);
                Ok(())
            }
            Edit::Delete => {
                w.u8(E_DELETE);
                Ok(())
            }
            Edit::Caret(to) => {
                w.u8(E_CARET);
                w.u16(*to);
                Ok(())
            }
            Edit::SetReading { reading, caret } => {
                w.u8(E_SET_READING);
                w.u16(*caret);
                w.string("reading", reading, MAX_READING_BYTES)
            }
            Edit::Flush => {
                w.u8(E_FLUSH);
                Ok(())
            }
        }),
        Request::Decide { fixed } => framed(out, T_DECIDE, seq, |w| {
            if fixed.iter().any(|phrase| phrase.text.is_none()) {
                return Err(EncodeError::InvalidValue("fixed.text"));
            }
            w.fixed(fixed)
        }),
        Request::Converting { on } => framed(out, T_CONVERTING, seq, |w| {
            w.u8(u8::from(*on));
            Ok(())
        }),
        Request::GetSetting { name } => framed(out, T_GET_SETTING, seq, |w| {
            w.label("name", name, MAX_SETTING_NAME_BYTES)
        }),
        Request::SetSetting { name, value } => framed(out, T_SET_SETTING, seq, |w| {
            w.label("name", name, MAX_SETTING_NAME_BYTES)?;
            w.string("value", value, MAX_SETTING_VALUE_BYTES)
        }),
        Request::ForgetSuggestion { reading, text } => framed(out, T_FORGET_SUGGESTION, seq, |w| {
            if reading.is_empty() || text.is_empty() {
                return Err(EncodeError::InvalidValue("suggestion"));
            }
            w.string("reading", reading, MAX_SUGGESTION_BYTES)?;
            w.string("text", text, MAX_SUGGESTION_BYTES)
        }),
        Request::SuggestionStatus => framed(out, T_SUGGESTION_STATUS_REQUEST, seq, |_| Ok(())),
        Request::ClearHistory => framed(out, T_CLEAR_HISTORY, seq, |_| Ok(())),
        Request::PhrasePage {
            fixed,
            start,
            count,
        } => framed(out, T_PHRASE_PAGE, seq, |w| {
            if usize::from(*count) > MAX_CANDIDATES {
                return Err(EncodeError::FieldTooLong("count"));
            }
            if *count == 0 {
                return Err(EncodeError::InvalidValue("count"));
            }
            if usize::from(*start) >= MAX_LISTED {
                return Err(EncodeError::InvalidValue("start"));
            }
            w.u16(*start);
            w.u8(*count);
            w.fixed(fixed)
        }),
        Request::ListLessons {
            kind,
            search,
            start,
            count,
        } => framed(out, T_LIST_LESSONS, seq, |w| {
            w.u8(match kind {
                LessonKind::Spellings => K_SPELLINGS,
                LessonKind::Words => K_WORDS,
            });
            w.page_request(search, *start, *count)
        }),
        Request::ForgetLesson { reading, surface } => framed(out, T_FORGET_LESSON, seq, |w| {
            if !is_listed_text(reading) || !is_listed_text(surface) {
                return Err(EncodeError::InvalidValue("lesson"));
            }
            w.string("reading", reading, MAX_LISTED_BYTES)?;
            w.string("surface", surface, MAX_LISTED_BYTES)
        }),
        Request::ListHistory {
            search,
            start,
            count,
        } => framed(out, T_LIST_HISTORY, seq, |w| {
            w.page_request(search, *start, *count)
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
        Reply::Status(status) => {
            let message_type = match status.protections {
                None => T_STATUS_REPLY,
                Some(_) => T_STATUS_PROTECTIONS,
            };
            framed(out, message_type, seq, |w| {
                w.u8(state_to_wire(status.state));
                w.u16(status.protocol_version);
                w.u32(status.dictionary_entries);
                w.u16(status.connections);
                w.u8(u8::from(status.late_updates_available));
                w.string("host version", &status.host_version, MAX_VERSION_BYTES)?;
                if let Some(protections) = status.protections {
                    w.u16(protections.wanted);
                    w.u16(protections.held);
                    w.u8(protections.privileges);
                }
                Ok(())
            })
        }
        Reply::Composition(composition) => {
            // Without suggestions a composition is exactly what protocols 1
            // to 3 send; with them it is a message type of its own, so that
            // the older type never changes shape.
            let message_type = if composition.suggestions.is_empty() {
                T_COMPOSITION
            } else {
                T_SUGGESTED
            };
            framed(out, message_type, seq, |w| w.composition(composition))
        }
        Reply::Suggestions(status) => framed(out, T_SUGGESTION_STATUS, seq, |w| {
            let mut flags = 0;
            if status.stored {
                flags |= FLAG_HISTORY_STORED;
            }
            if status.secure_input {
                flags |= FLAG_HISTORY_SECURE;
            }
            w.u8(flags);
            w.u32(status.history);
            Ok(())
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
        Reply::Phrases(list) => framed(out, T_PHRASE_LIST, seq, |w| {
            if list.phrases.len() > MAX_PHRASES {
                return Err(EncodeError::FieldTooLong("phrases"));
            }
            if !list.found && !list.phrases.is_empty() {
                return Err(EncodeError::InvalidValue("phrases"));
            }
            w.u32(list.revision);
            w.u8(if list.found { FLAG_FOUND } else { 0 });
            w.u16(list.phrases.len() as u16);
            for phrase in &list.phrases {
                w.string("phrase.reading", &phrase.reading, MAX_TEXT_BYTES)?;
                w.string("phrase.text", &phrase.text, MAX_TEXT_BYTES)?;
            }
            Ok(())
        }),
        Reply::Texts(list) => framed(out, T_TEXT_LIST, seq, |w| {
            if list.texts.len() > MAX_CANDIDATES {
                return Err(EncodeError::FieldTooLong("texts"));
            }
            w.u32(list.revision);
            w.u8(if list.truncated { FLAG_TRUNCATED } else { 0 });
            w.u8(list.texts.len() as u8);
            for text in &list.texts {
                w.string("text", text, MAX_TEXT_BYTES)?;
            }
            Ok(())
        }),
        Reply::Count { count } => framed(out, T_COUNT, seq, |w| {
            w.u32(*count);
            Ok(())
        }),
        Reply::Entries(list) => framed(out, T_ENTRY_LIST, seq, |w| {
            if list.entries.len() > MAX_ENTRIES_PER_MESSAGE {
                return Err(EncodeError::FieldTooLong("entries"));
            }
            w.u32(list.total);
            w.u32(list.start);
            w.u16(list.entries.len() as u16);
            for entry in &list.entries {
                w.entry(entry)?;
            }
            Ok(())
        }),
        Reply::UserData(status) => framed(out, T_USER_DATA_STATUS, seq, |w| {
            let mut flags = 0;
            if status.available {
                flags |= FLAG_AVAILABLE;
            }
            if status.learning {
                flags |= FLAG_LEARNING;
            }
            if status.secure_input {
                flags |= FLAG_SECURE;
            }
            w.u8(flags);
            w.u32(status.entries);
            w.u32(status.lessons);
            Ok(())
        }),
        Reply::NeuralStatus(status) => framed(out, T_NEURAL_STATUS_REPLY, seq, |w| {
            w.u8(neural_state_to_wire(status.state));
            w.u16(status.restrictions);
            w.u16(status.threads);
            for value in [
                status.worker_pid,
                status.starts,
                status.faults,
                status.timeouts,
                status.verified,
                status.changed,
                status.abandoned,
                status.budget_millis,
                status.start_millis,
                status.hash_millis,
                status.load_millis,
                status.warm_micros,
                status.last_micros,
                status.longest_micros,
                status.cancel_micros,
            ] {
                w.u32(value);
            }
            w.label("model", &status.model, MAX_MODEL_NAME_BYTES)?;
            w.label("runtime", &status.runtime, MAX_RUNTIME_BYTES)
        }),
        Reply::LiveStatus(status) => framed(out, T_LIVE_STATUS_REPLY, seq, |w| {
            w.u8(if status.enabled { FLAG_ENABLED } else { 0 });
            w.label("policy", &status.policy, MAX_POLICY_BYTES)?;
            w.u32(status.patience_millis);
            w.u32(status.pause_millis);
            w.u16(status.answers);
            w.u16(status.gaps);
            Ok(())
        }),
        Reply::Display(display) => framed(out, T_DISPLAY, seq, |w| {
            if display.pieces.len() > MAX_PIECES {
                return Err(EncodeError::FieldTooLong("pieces"));
            }
            if !display_is_consistent(display) {
                return Err(EncodeError::InvalidValue("pieces"));
            }
            w.u32(display.revision);
            let mut flags = 0;
            if display.changed {
                flags |= FLAG_CHANGED;
            }
            if display.more {
                flags |= FLAG_MORE;
            }
            if display.live {
                flags |= FLAG_LIVE;
            }
            w.u8(flags);
            w.u16(display.caret);
            w.string("reading", &display.reading, MAX_READING_BYTES)?;
            w.string("pending", &display.pending, MAX_TEXT_BYTES)?;
            w.u16(display.pieces.len() as u16);
            for piece in &display.pieces {
                w.u16(piece.chars);
                w.u8(piece_state_to_wire(piece.state));
                let mut flags = 0;
                if piece.settled {
                    flags |= FLAG_SETTLED;
                }
                if piece.unsure {
                    flags |= FLAG_UNSURE;
                }
                if piece.model_changed {
                    flags |= FLAG_MODEL_CHANGED;
                }
                w.u8(flags);
                w.string("piece.text", &piece.text, MAX_TEXT_BYTES)?;
            }
            w.suggestions(&display.suggestions)
        }),
        Reply::Reconversion(reconversion) => framed(out, T_RECONVERSION, seq, |w| {
            if reconversion.phrases.len() > MAX_PHRASES {
                return Err(EncodeError::FieldTooLong("phrases"));
            }
            if !is_reconversion_shape(reconversion) {
                return Err(EncodeError::InvalidValue("reconversion"));
            }
            w.u32(reconversion.revision);
            w.u8(if reconversion.found { FLAG_FOUND } else { 0 });
            w.u16(reconversion.start);
            w.u16(reconversion.end);
            w.u16(reconversion.phrases.len() as u16);
            for phrase in &reconversion.phrases {
                w.string("phrase.reading", &phrase.reading, MAX_TEXT_BYTES)?;
                w.string("phrase.text", &phrase.text, MAX_TEXT_BYTES)?;
            }
            Ok(())
        }),
        Reply::Setting(setting) => framed(out, T_SETTING, seq, |w| {
            w.u32(setting.generation);
            w.u8(if setting.user_set { FLAG_USER_SET } else { 0 });
            w.string("value", &setting.value, MAX_SETTING_VALUE_BYTES)
        }),
        Reply::TextPage(page) => framed(out, T_TEXT_PAGE, seq, |w| {
            if page.texts.len() > MAX_CANDIDATES {
                return Err(EncodeError::FieldTooLong("texts"));
            }
            if !is_page_shape(page.start, page.texts.len(), page.more) {
                return Err(EncodeError::InvalidValue("page"));
            }
            w.u32(page.revision);
            w.u8(if page.more { FLAG_PAGE_MORE } else { 0 });
            w.u16(page.start);
            w.u8(page.texts.len() as u8);
            for text in &page.texts {
                if text.is_empty() {
                    return Err(EncodeError::InvalidValue("text"));
                }
                w.string("text", text, MAX_TEXT_BYTES)?;
            }
            Ok(())
        }),
        Reply::Lessons(page) => framed(out, T_LESSON_PAGE, seq, |w| {
            w.page_header(page.generation, page.total, page.start, page.lessons.len())?;
            for lesson in &page.lessons {
                w.pair(&lesson.reading, &lesson.surface)?;
                w.u32(lesson.weight as u32);
            }
            Ok(())
        }),
        Reply::History(page) => framed(out, T_HISTORY_PAGE, seq, |w| {
            w.page_header(page.generation, page.total, page.start, page.entries.len())?;
            for entry in &page.entries {
                w.pair(&entry.reading, &entry.text)?;
            }
            Ok(())
        }),
        Reply::Error(code) => framed(out, T_ERROR, seq, |w| {
            w.u16(code.to_wire());
            Ok(())
        }),
    }
}

/// Whether a reading, spelling or text of a listed pair (protocol 9) is one
/// the host can have kept: not empty, no control characters. Its length is
/// checked with the string.
fn is_listed_text(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

/// Whether a page of `count` pairs from `start` lies within `total`.
fn is_list_shape(total: u32, start: u32, count: usize) -> bool {
    count == 0 || u64::from(start) + count as u64 <= u64::from(total)
}

/// Whether the pieces of `display` cover its reading exactly, each at least
/// one character, and the caret lies within it; no piece in kana is marked
/// as unsure (protocol 10), and only a piece the model verified as changed
/// by it (protocol 11).
fn display_is_consistent(display: &Display) -> bool {
    let chars = display.reading.chars().count();
    let mut covered = 0usize;
    for piece in &display.pieces {
        if piece.chars == 0
            || (piece.unsure && piece.state == PieceState::Kana)
            || (piece.model_changed && piece.state != PieceState::Verified)
        {
            return false;
        }
        covered += usize::from(piece.chars);
    }
    covered == chars && usize::from(display.caret) <= chars
}

fn piece_state_to_wire(state: PieceState) -> u8 {
    match state {
        PieceState::Kana => 0,
        PieceState::Draft => 1,
        PieceState::Verified => 2,
        PieceState::Manual => 3,
    }
}

fn piece_state_from_wire(value: u8) -> Result<PieceState, DecodeError> {
    match value {
        0 => Ok(PieceState::Kana),
        1 => Ok(PieceState::Draft),
        2 => Ok(PieceState::Verified),
        3 => Ok(PieceState::Manual),
        _ => Err(DecodeError::InvalidValue),
    }
}

/// Whether `start..end` is a range of the characters of `text` that a
/// [`Request::Reconvert`] may carry: `text` is not empty, has no control
/// characters and at most [`MAX_RECONVERT_CHARS`] characters, and
/// `start <= end <= ` its length.
pub fn is_reconvert_range(text: &str, start: u16, end: u16) -> bool {
    let mut chars = 0usize;
    for c in text.chars() {
        if c.is_control() {
            return false;
        }
        chars += 1;
    }
    chars > 0 && chars <= MAX_RECONVERT_CHARS && start <= end && usize::from(end) <= chars
}

/// Whether a [`Reply::TextPage`] from `start` with `count` texts lies within
/// [`MAX_LISTED`], and says `more` only with texts and room after them: a
/// page that promises more always moves the reader on.
fn is_page_shape(start: u16, count: usize, more: bool) -> bool {
    let end = usize::from(start) + count;
    end <= MAX_LISTED && (!more || (count > 0 && end < MAX_LISTED))
}

/// A [`Reply::Reconversion`] either found something (a non-empty range
/// and at least one phrase) or is all zero.
fn is_reconversion_shape(reconversion: &Reconversion) -> bool {
    if reconversion.found {
        reconversion.start < reconversion.end && !reconversion.phrases.is_empty()
    } else {
        reconversion.start == 0 && reconversion.end == 0 && reconversion.phrases.is_empty()
    }
}

/// Body bytes of a [`Reply::Reconversion`] besides its phrases.
pub const RECONVERSION_OVERHEAD: usize = 5 + 4 + 1 + 2 + 2 + 2;

/// Encoded size of one user-dictionary entry.
pub fn entry_len(entry: &UserEntry) -> usize {
    8 + entry.reading.len() + entry.word.len() + entry.pos.len() + entry.comment.len()
}

/// Body bytes of a [`Reply::Entries`] besides its entries.
pub const ENTRY_LIST_OVERHEAD: usize = 5 + 4 + 4 + 2;
/// Body bytes of a [`Reply::Lessons`] or a [`Reply::History`] besides its
/// pairs (protocol 9).
pub const PAGE_OVERHEAD: usize = 5 + 4 + 4 + 4 + 2;

/// Encoded size of one pair of a [`Reply::Lessons`].
pub fn listed_lesson_len(lesson: &ListedLesson) -> usize {
    2 + lesson.reading.len() + 2 + lesson.surface.len() + 4
}

/// Encoded size of one pair of a [`Reply::History`].
pub fn history_entry_len(entry: &HistoryEntry) -> usize {
    2 + entry.reading.len() + 2 + entry.text.len()
}
/// Body bytes of a [`Reply::Phrases`] besides its phrases.
pub const PHRASE_LIST_OVERHEAD: usize = 5 + 4 + 1 + 2;
/// Body bytes of a [`Reply::Texts`] besides its texts.
pub const TEXT_LIST_OVERHEAD: usize = 5 + 4 + 1 + 1;

/// Encoded size of one phrase of a [`Reply::Phrases`].
pub fn phrase_len(phrase: &Phrase) -> usize {
    4 + phrase.reading.len() + phrase.text.len()
}

/// Body bytes of a [`Reply::TextPage`] besides its texts.
pub const TEXT_PAGE_OVERHEAD: usize = 5 + 4 + 1 + 2 + 1;

/// How many of the leading `texts` one [`Reply::TextPage`] can carry: at
/// most [`MAX_CANDIDATES`], as many as fit in a frame, up to the first that
/// no page can carry (empty, or longer than [`MAX_TEXT_BYTES`]).
pub fn fit_page(texts: &[String]) -> usize {
    let mut used = TEXT_PAGE_OVERHEAD;
    let mut keep = 0;
    for text in texts.iter().take(MAX_CANDIDATES) {
        let len = 2 + text.len();
        if text.is_empty() || text.len() > MAX_TEXT_BYTES || used + len > MAX_FRAME_LEN {
            break;
        }
        used += len;
        keep += 1;
    }
    keep
}

/// Shortens `texts` so that a [`Reply::Texts`] holding them fits in a frame,
/// and returns whether anything was dropped.
pub fn fit_texts(texts: &mut Vec<String>) -> bool {
    let mut used = TEXT_LIST_OVERHEAD;
    let mut keep = 0;
    for text in texts.iter().take(MAX_CANDIDATES) {
        let len = 2 + text.len();
        if text.len() > MAX_TEXT_BYTES || used + len > MAX_FRAME_LEN {
            break;
        }
        used += len;
        keep += 1;
    }
    let dropped = keep < texts.len();
    texts.truncate(keep);
    dropped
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

/// Body bytes of a [`Reply::Composition`] besides its candidates: its
/// suggestions included.
pub fn composition_overhead(composition: &Composition) -> usize {
    5 + 4
        + 1
        + 2
        + composition.kana.len()
        + 2
        + composition.pending.len()
        + 2
        + composition.reading.len()
        + suggestions_len(&composition.suggestions)
}

/// Encoded size of the suggestions of a [`Reply::Composition`]: nothing when
/// there are none.
fn suggestions_len(suggestions: &[Suggestion]) -> usize {
    if suggestions.is_empty() {
        return 0;
    }
    suggestion_list_len(suggestions)
}

fn suggestion_list_len(suggestions: &[Suggestion]) -> usize {
    1 + suggestions
        .iter()
        .map(|s| 2 + s.text.len() + 2 + s.reading.len() + 1)
        .sum::<usize>()
}

/// Encoded size of a [`Reply::Display`], frame header included, so that a
/// host can leave the suggestions out of one that would not fit
/// [`MAX_FRAME_LEN`] with them.
pub fn display_len(display: &Display) -> usize {
    FRAME_HEADER_LEN
        + 5
        + 4
        + 1
        + 2
        + 2
        + display.reading.len()
        + 2
        + display.pending.len()
        + 2
        + display
            .pieces
            .iter()
            .map(|piece| 2 + 1 + 1 + 2 + piece.text.len())
            .sum::<usize>()
        + suggestion_list_len(&display.suggestions)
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

    fn label(&mut self, max: usize) -> Result<String, DecodeError> {
        let text = self.string(max)?;
        if !is_label(text.as_bytes()) {
            return Err(DecodeError::InvalidValue);
        }
        Ok(text)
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

    fn fixed(&mut self) -> Result<Vec<FixedPhrase>, DecodeError> {
        let count = usize::from(self.u16()?);
        if count > MAX_PHRASES {
            return Err(DecodeError::TooLong);
        }
        // A fixed phrase is at least 3 bytes: a count the remaining bytes
        // cannot hold is rejected before allocating for it.
        if count > self.bytes.len() / 3 {
            return Err(DecodeError::Truncated);
        }
        let mut fixed = Vec::with_capacity(count);
        for _ in 0..count {
            let chars = self.u16()?;
            if chars == 0 {
                return Err(DecodeError::InvalidValue);
            }
            let text = if self.flags(FLAG_HAS_TEXT)? & FLAG_HAS_TEXT != 0 {
                Some(self.string(MAX_TEXT_BYTES)?)
            } else {
                None
            };
            fixed.push(FixedPhrase { chars, text });
        }
        Ok(fixed)
    }

    /// `count:u16 (reading:string text:string)*`, at most [`MAX_PHRASES`].
    fn phrases(&mut self) -> Result<Vec<Phrase>, DecodeError> {
        let count = usize::from(self.u16()?);
        if count > MAX_PHRASES {
            return Err(DecodeError::TooLong);
        }
        // A phrase is at least 4 bytes.
        if count > self.bytes.len() / 4 {
            return Err(DecodeError::Truncated);
        }
        let mut phrases = Vec::with_capacity(count);
        for _ in 0..count {
            phrases.push(Phrase {
                reading: self.string(MAX_TEXT_BYTES)?,
                text: self.string(MAX_TEXT_BYTES)?,
            });
        }
        Ok(phrases)
    }

    /// The list of a `SUGGESTED`, which has at least one, or of a
    /// `DISPLAY` (`may_be_empty`).
    fn suggestions(&mut self, may_be_empty: bool) -> Result<Vec<Suggestion>, DecodeError> {
        let count = usize::from(self.u8()?);
        // An empty list is sent as a plain composition, so there it is an
        // error: every message has one encoding.
        if count == 0 && !may_be_empty {
            return Err(DecodeError::InvalidValue);
        }
        if count > MAX_SUGGESTIONS {
            return Err(DecodeError::TooLong);
        }
        let mut suggestions = Vec::with_capacity(count);
        for _ in 0..count {
            let text = self.string(MAX_SUGGESTION_BYTES)?;
            let reading = self.string(MAX_SUGGESTION_BYTES)?;
            if text.is_empty() || reading.is_empty() {
                return Err(DecodeError::InvalidValue);
            }
            suggestions.push(Suggestion {
                text,
                reading,
                source: SuggestionSource::from_wire(self.u8()?),
            });
        }
        Ok(suggestions)
    }

    fn entry(&mut self) -> Result<UserEntry, DecodeError> {
        let entry = UserEntry {
            reading: self.string(MAX_ENTRY_FIELD_BYTES)?,
            word: self.string(MAX_ENTRY_FIELD_BYTES)?,
            pos: self.string(MAX_ENTRY_POS_BYTES)?,
            comment: self.string(MAX_ENTRY_FIELD_BYTES)?,
        };
        if !entry.is_valid() {
            return Err(DecodeError::InvalidValue);
        }
        Ok(entry)
    }

    /// What a request for a page of a list carries after its kind
    /// (protocol 9): (search, start, count).
    fn page_request(&mut self) -> Result<(String, u32, u16), DecodeError> {
        let start = self.u32()?;
        let count = self.u16()?;
        if usize::from(count) > MAX_PAGE_ITEMS {
            return Err(DecodeError::TooLong);
        }
        let search = self.string(MAX_SEARCH_BYTES)?;
        if search.chars().any(char::is_control) {
            return Err(DecodeError::InvalidValue);
        }
        Ok((search, start, count))
    }

    /// The start of a page of a list (protocol 9): (generation, total,
    /// start, number of pairs). `least` is the fewest bytes a pair takes,
    /// so that no list is allocated for pairs that are not there.
    fn page_header(&mut self, least: usize) -> Result<(u32, u32, u32, usize), DecodeError> {
        let generation = self.u32()?;
        let total = self.u32()?;
        let start = self.u32()?;
        let count = usize::from(self.u16()?);
        if count > MAX_PAGE_ITEMS {
            return Err(DecodeError::TooLong);
        }
        if count > self.bytes.len() / least {
            return Err(DecodeError::Truncated);
        }
        if !is_list_shape(total, start, count) {
            return Err(DecodeError::InvalidValue);
        }
        Ok((generation, total, start, count))
    }

    /// A reading and a spelling or text of a listed pair (protocol 9).
    fn pair(&mut self) -> Result<(String, String), DecodeError> {
        let reading = self.string(MAX_LISTED_BYTES)?;
        let text = self.string(MAX_LISTED_BYTES)?;
        if !is_listed_text(&reading) || !is_listed_text(&text) {
            return Err(DecodeError::InvalidValue);
        }
        Ok((reading, text))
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
        T_COMMIT_CHOSEN => {
            let how = Chosen::from_code(r.u8()?).ok_or(DecodeError::InvalidValue)?;
            Request::CommitChosen {
                how,
                text: r.string(MAX_COMMIT_BYTES)?,
            }
        }
        T_CANCEL => Request::Cancel,
        T_SET_LEFT_CONTEXT => Request::SetLeftContext {
            text: r.string(MAX_CONTEXT_BYTES)?,
        },
        T_CONFIGURE => match r.u8()? {
            S_LATE_UPDATES => Request::Configure(Setting::LateUpdates(r.want()?)),
            S_ROMAJI_TABLE => {
                Request::Configure(Setting::RomajiTable(r.string(MAX_ROMAJI_TABLE_BYTES)?))
            }
            S_SECURE_INPUT => Request::Configure(Setting::SecureInput(r.boolean()?)),
            S_SUGGESTIONS => {
                let count = r.u8()?;
                if usize::from(count) > MAX_SUGGESTIONS {
                    return Err(DecodeError::TooLong);
                }
                Request::Configure(Setting::Suggestions(count))
            }
            _ => return Err(DecodeError::UnknownSetting { seq }),
        },
        T_UNDO_COMMIT => Request::UndoCommit,
        T_PHRASES => Request::Phrases { fixed: r.fixed()? },
        T_PHRASE_CANDIDATES => {
            let count = r.u8()?;
            if usize::from(count) > MAX_CANDIDATES {
                return Err(DecodeError::TooLong);
            }
            Request::PhraseCandidates {
                fixed: r.fixed()?,
                count,
            }
        }
        T_USER_DATA => Request::UserData,
        T_NEURAL_STATUS => Request::NeuralStatus,
        T_SET_LEARNING => Request::SetLearning { on: r.boolean()? },
        T_CLEAR_LEARNING => Request::ClearLearning,
        T_ADD_ENTRY => Request::AddEntry(r.entry()?),
        T_REMOVE_ENTRY => Request::RemoveEntry {
            reading: r.string(MAX_ENTRY_FIELD_BYTES)?,
            word: r.string(MAX_ENTRY_FIELD_BYTES)?,
        },
        T_LIST_ENTRIES => Request::ListEntries { start: r.u32()? },
        T_LIVE_STATUS => Request::LiveStatus,
        T_EDIT => Request::Edit(match r.u8()? {
            E_INSERT => {
                let keys = r.string(MAX_KEYS_BYTES)?;
                if keys.is_empty() || keys.chars().any(char::is_control) {
                    return Err(DecodeError::InvalidValue);
                }
                Edit::Insert(keys)
            }
            E_BACKSPACE => Edit::Backspace,
            E_DELETE => Edit::Delete,
            E_CARET => Edit::Caret(r.u16()?),
            E_SET_READING => {
                let caret = r.u16()?;
                Edit::SetReading {
                    reading: r.string(MAX_READING_BYTES)?,
                    caret,
                }
            }
            E_FLUSH => Edit::Flush,
            _ => return Err(DecodeError::InvalidValue),
        }),
        T_DECIDE => {
            let fixed = r.fixed()?;
            if fixed.iter().any(|phrase| phrase.text.is_none()) {
                return Err(DecodeError::InvalidValue);
            }
            Request::Decide { fixed }
        }
        T_CONVERTING => Request::Converting { on: r.boolean()? },
        T_RECONVERT => {
            let start = r.u16()?;
            let end = r.u16()?;
            let text = r.string(MAX_RECONVERT_BYTES)?;
            if !is_reconvert_range(&text, start, end) {
                return Err(DecodeError::InvalidValue);
            }
            Request::Reconvert { text, start, end }
        }
        T_GET_SETTING => Request::GetSetting {
            name: r.label(MAX_SETTING_NAME_BYTES)?,
        },
        T_SET_SETTING => Request::SetSetting {
            name: r.label(MAX_SETTING_NAME_BYTES)?,
            value: r.string(MAX_SETTING_VALUE_BYTES)?,
        },
        T_FORGET_SUGGESTION => {
            let reading = r.string(MAX_SUGGESTION_BYTES)?;
            let text = r.string(MAX_SUGGESTION_BYTES)?;
            if reading.is_empty() || text.is_empty() {
                return Err(DecodeError::InvalidValue);
            }
            Request::ForgetSuggestion { reading, text }
        }
        T_SUGGESTION_STATUS_REQUEST => Request::SuggestionStatus,
        T_CLEAR_HISTORY => Request::ClearHistory,
        T_PHRASE_PAGE => {
            let start = r.u16()?;
            let count = r.u8()?;
            if usize::from(count) > MAX_CANDIDATES {
                return Err(DecodeError::TooLong);
            }
            if count == 0 || usize::from(start) >= MAX_LISTED {
                return Err(DecodeError::InvalidValue);
            }
            Request::PhrasePage {
                fixed: r.fixed()?,
                start,
                count,
            }
        }
        T_LIST_LESSONS => {
            let kind = match r.u8()? {
                K_SPELLINGS => LessonKind::Spellings,
                K_WORDS => LessonKind::Words,
                _ => return Err(DecodeError::InvalidValue),
            };
            let (search, start, count) = r.page_request()?;
            Request::ListLessons {
                kind,
                search,
                start,
                count,
            }
        }
        T_FORGET_LESSON => {
            let (reading, surface) = r.pair()?;
            Request::ForgetLesson { reading, surface }
        }
        T_LIST_HISTORY => {
            let (search, start, count) = r.page_request()?;
            Request::ListHistory {
                search,
                start,
                count,
            }
        }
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
        T_STATUS_REPLY | T_STATUS_PROTECTIONS => {
            let mut status = Status {
                state: state_from_wire(r.u8()?)?,
                protocol_version: r.u16()?,
                dictionary_entries: r.u32()?,
                connections: r.u16()?,
                late_updates_available: r.boolean()?,
                host_version: r.string(MAX_VERSION_BYTES)?,
                protections: None,
            };
            if message_type == T_STATUS_PROTECTIONS {
                // Bits this build does not know are kept: they name what a
                // newer host takes away, which is no reason to refuse it.
                status.protections = Some(Protections {
                    wanted: r.u16()?,
                    held: r.u16()?,
                    privileges: r.u8()?,
                });
            }
            Reply::Status(status)
        }
        T_COMPOSITION | T_SUGGESTED => {
            let revision = r.u32()?;
            let flags = r.flags(FLAG_TRUNCATED)?;
            let mut composition = Composition {
                revision,
                truncated: flags & FLAG_TRUNCATED != 0,
                kana: r.string(MAX_TEXT_BYTES)?,
                pending: r.string(MAX_TEXT_BYTES)?,
                reading: r.string(MAX_TEXT_BYTES)?,
                candidates: r.candidates()?,
                suggestions: Vec::new(),
            };
            if message_type == T_SUGGESTED {
                composition.suggestions = r.suggestions(false)?;
            }
            Reply::Composition(composition)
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
        T_PHRASE_LIST => {
            let revision = r.u32()?;
            let found = r.flags(FLAG_FOUND)? & FLAG_FOUND != 0;
            let phrases = r.phrases()?;
            if !found && !phrases.is_empty() {
                return Err(DecodeError::InvalidValue);
            }
            Reply::Phrases(PhraseList {
                revision,
                found,
                phrases,
            })
        }
        T_TEXT_LIST => {
            let revision = r.u32()?;
            let truncated = r.flags(FLAG_TRUNCATED)? & FLAG_TRUNCATED != 0;
            let count = usize::from(r.u8()?);
            if count > MAX_CANDIDATES {
                return Err(DecodeError::TooLong);
            }
            let mut texts = Vec::with_capacity(count);
            for _ in 0..count {
                texts.push(r.string(MAX_TEXT_BYTES)?);
            }
            Reply::Texts(TextList {
                revision,
                texts,
                truncated,
            })
        }
        T_TEXT_PAGE => {
            let revision = r.u32()?;
            let more = r.flags(FLAG_PAGE_MORE)? & FLAG_PAGE_MORE != 0;
            let start = r.u16()?;
            let count = usize::from(r.u8()?);
            if count > MAX_CANDIDATES {
                return Err(DecodeError::TooLong);
            }
            if usize::from(start) + count > MAX_LISTED {
                return Err(DecodeError::TooLong);
            }
            if !is_page_shape(start, count, more) {
                return Err(DecodeError::InvalidValue);
            }
            let mut texts = Vec::with_capacity(count);
            for _ in 0..count {
                let text = r.string(MAX_TEXT_BYTES)?;
                if text.is_empty() {
                    return Err(DecodeError::InvalidValue);
                }
                texts.push(text);
            }
            Reply::TextPage(TextPage {
                revision,
                start,
                texts,
                more,
            })
        }
        T_COUNT => Reply::Count { count: r.u32()? },
        T_ENTRY_LIST => {
            let total = r.u32()?;
            let start = r.u32()?;
            let count = usize::from(r.u16()?);
            if count > MAX_ENTRIES_PER_MESSAGE {
                return Err(DecodeError::TooLong);
            }
            // An entry is at least 10 bytes (two of its strings are not
            // empty).
            if count > r.bytes.len() / 10 {
                return Err(DecodeError::Truncated);
            }
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                entries.push(r.entry()?);
            }
            Reply::Entries(EntryList {
                total,
                start,
                entries,
            })
        }
        T_LESSON_PAGE => {
            // A pair is at least two strings of one byte and a weight.
            let (generation, total, start, count) = r.page_header(2 + 1 + 2 + 1 + 4)?;
            let mut lessons = Vec::with_capacity(count);
            for _ in 0..count {
                let (reading, surface) = r.pair()?;
                let weight = r.u32()? as i32;
                lessons.push(ListedLesson {
                    reading,
                    surface,
                    weight,
                });
            }
            Reply::Lessons(LessonPage {
                generation,
                total,
                start,
                lessons,
            })
        }
        T_HISTORY_PAGE => {
            let (generation, total, start, count) = r.page_header(2 + 1 + 2 + 1)?;
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                let (reading, text) = r.pair()?;
                entries.push(HistoryEntry { reading, text });
            }
            Reply::History(HistoryPage {
                generation,
                total,
                start,
                entries,
            })
        }
        T_USER_DATA_STATUS => {
            let flags = r.flags(FLAG_AVAILABLE | FLAG_LEARNING | FLAG_SECURE)?;
            Reply::UserData(UserDataStatus {
                available: flags & FLAG_AVAILABLE != 0,
                learning: flags & FLAG_LEARNING != 0,
                secure_input: flags & FLAG_SECURE != 0,
                entries: r.u32()?,
                lessons: r.u32()?,
            })
        }
        T_NEURAL_STATUS_REPLY => Reply::NeuralStatus(NeuralStatus {
            state: neural_state_from_wire(r.u8()?)?,
            restrictions: r.u16()?,
            threads: r.u16()?,
            worker_pid: r.u32()?,
            starts: r.u32()?,
            faults: r.u32()?,
            timeouts: r.u32()?,
            verified: r.u32()?,
            changed: r.u32()?,
            abandoned: r.u32()?,
            budget_millis: r.u32()?,
            start_millis: r.u32()?,
            hash_millis: r.u32()?,
            load_millis: r.u32()?,
            warm_micros: r.u32()?,
            last_micros: r.u32()?,
            longest_micros: r.u32()?,
            cancel_micros: r.u32()?,
            model: r.label(MAX_MODEL_NAME_BYTES)?,
            runtime: r.label(MAX_RUNTIME_BYTES)?,
        }),
        T_LIVE_STATUS_REPLY => Reply::LiveStatus(LiveStatus {
            enabled: r.flags(FLAG_ENABLED)? & FLAG_ENABLED != 0,
            policy: r.label(MAX_POLICY_BYTES)?,
            patience_millis: r.u32()?,
            pause_millis: r.u32()?,
            answers: r.u16()?,
            gaps: r.u16()?,
        }),
        T_DISPLAY => {
            let revision = r.u32()?;
            let flags = r.flags(FLAG_CHANGED | FLAG_MORE | FLAG_LIVE)?;
            let caret = r.u16()?;
            let reading = r.string(MAX_READING_BYTES)?;
            let pending = r.string(MAX_TEXT_BYTES)?;
            let count = usize::from(r.u16()?);
            if count > MAX_PIECES {
                return Err(DecodeError::TooLong);
            }
            // A piece is at least 6 bytes.
            if count > r.bytes.len() / 6 {
                return Err(DecodeError::Truncated);
            }
            let mut pieces = Vec::with_capacity(count);
            for _ in 0..count {
                let chars = r.u16()?;
                let state = piece_state_from_wire(r.u8()?)?;
                let flags = r.flags(FLAG_SETTLED | FLAG_UNSURE | FLAG_MODEL_CHANGED)?;
                pieces.push(DisplayPiece {
                    chars,
                    state,
                    settled: flags & FLAG_SETTLED != 0,
                    unsure: flags & FLAG_UNSURE != 0,
                    model_changed: flags & FLAG_MODEL_CHANGED != 0,
                    text: r.string(MAX_TEXT_BYTES)?,
                });
            }
            let suggestions = r.suggestions(true)?;
            let display = Display {
                revision,
                live: flags & FLAG_LIVE != 0,
                changed: flags & FLAG_CHANGED != 0,
                more: flags & FLAG_MORE != 0,
                reading,
                caret,
                pending,
                pieces,
                suggestions,
            };
            if !display_is_consistent(&display) {
                return Err(DecodeError::InvalidValue);
            }
            Reply::Display(display)
        }
        T_RECONVERSION => {
            let revision = r.u32()?;
            let found = r.flags(FLAG_FOUND)? & FLAG_FOUND != 0;
            let reconversion = Reconversion {
                revision,
                found,
                start: r.u16()?,
                end: r.u16()?,
                phrases: r.phrases()?,
            };
            if !is_reconversion_shape(&reconversion) {
                return Err(DecodeError::InvalidValue);
            }
            Reply::Reconversion(reconversion)
        }
        T_SETTING => {
            let generation = r.u32()?;
            let flags = r.flags(FLAG_USER_SET)?;
            Reply::Setting(SettingValue {
                generation,
                user_set: flags & FLAG_USER_SET != 0,
                value: r.string(MAX_SETTING_VALUE_BYTES)?,
            })
        }
        T_SUGGESTION_STATUS => {
            let flags = r.flags(FLAG_HISTORY_STORED | FLAG_HISTORY_SECURE)?;
            Reply::Suggestions(SuggestionStatus {
                stored: flags & FLAG_HISTORY_STORED != 0,
                secure_input: flags & FLAG_HISTORY_SECURE != 0,
                history: r.u32()?,
            })
        }
        T_ERROR => Reply::Error(ErrorCode::from_wire(r.u16()?)),
        _ => return Err(DecodeError::UnknownType { message_type, seq }),
    };
    r.finish()?;
    Ok((seq, reply))
}

/// Printable ASCII, spaces included.
fn is_label(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| (0x20..0x7f).contains(byte))
}

fn neural_state_to_wire(state: NeuralState) -> u8 {
    match state {
        NeuralState::Off => 0,
        NeuralState::Starting => 1,
        NeuralState::Ready => 2,
        NeuralState::NoModel => 3,
        NeuralState::WrongModel => 4,
        NeuralState::NoRuntime => 5,
        NeuralState::NoSandbox => 6,
        NeuralState::TooSlow => 7,
        NeuralState::Restarting => 8,
        NeuralState::Paused => 9,
        NeuralState::Failed => 10,
        NeuralState::OldProcessor => 11,
    }
}

fn neural_state_from_wire(value: u8) -> Result<NeuralState, DecodeError> {
    Ok(match value {
        0 => NeuralState::Off,
        1 => NeuralState::Starting,
        2 => NeuralState::Ready,
        3 => NeuralState::NoModel,
        4 => NeuralState::WrongModel,
        5 => NeuralState::NoRuntime,
        6 => NeuralState::NoSandbox,
        7 => NeuralState::TooSlow,
        8 => NeuralState::Restarting,
        9 => NeuralState::Paused,
        10 => NeuralState::Failed,
        11 => NeuralState::OldProcessor,
        _ => return Err(DecodeError::InvalidValue),
    })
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
            Request::CommitChosen {
                text: "今日は良い天気ですね".to_string(),
                how: Chosen::List,
            },
            Request::CommitChosen {
                text: "キョウハ".to_string(),
                how: Chosen::Key,
            },
            Request::Cancel,
            Request::SetLeftContext {
                text: "昨日、".to_string(),
            },
            Request::Configure(Setting::LateUpdates(Want::top(5))),
            Request::Configure(Setting::RomajiTable("ka\tか\nkk\tっ\tk\n".to_string())),
            Request::Configure(Setting::SecureInput(true)),
            Request::Configure(Setting::SecureInput(false)),
            Request::UndoCommit,
            Request::Phrases { fixed: Vec::new() },
            Request::Phrases {
                fixed: vec![
                    FixedPhrase {
                        chars: 4,
                        text: Some("今日は".to_string()),
                    },
                    FixedPhrase {
                        chars: 2,
                        text: None,
                    },
                ],
            },
            Request::PhraseCandidates {
                fixed: vec![FixedPhrase {
                    chars: 65_535,
                    text: None,
                }],
                count: 64,
            },
            Request::PhrasePage {
                fixed: vec![FixedPhrase {
                    chars: 2,
                    text: None,
                }],
                start: 0,
                count: 64,
            },
            Request::PhrasePage {
                fixed: vec![
                    FixedPhrase {
                        chars: 4,
                        text: Some("今日は".to_string()),
                    },
                    FixedPhrase {
                        chars: 2,
                        text: None,
                    },
                ],
                start: (MAX_LISTED - 1) as u16,
                count: 1,
            },
            Request::UserData,
            Request::NeuralStatus,
            Request::GetSetting {
                name: "keys.preset".to_string(),
            },
            Request::SetSetting {
                name: "keys.table".to_string(),
                value: "Composition\tCtrl k\tCommit\n".repeat(100),
            },
            Request::SetSetting {
                name: "keys.preset".to_string(),
                value: String::new(),
            },
            Request::SetLearning { on: true },
            Request::SetLearning { on: false },
            Request::ClearLearning,
            Request::AddEntry(entry("つばめ", "燕", "名詞", "鳥")),
            Request::AddEntry(entry("あ", "亜", "", "")),
            Request::RemoveEntry {
                reading: "つばめ".to_string(),
                word: "燕".to_string(),
            },
            Request::ListEntries { start: 0 },
            Request::ListEntries { start: u32::MAX },
            Request::LiveStatus,
            Request::Edit(Edit::Insert("ka".to_string())),
            Request::Edit(Edit::Backspace),
            Request::Edit(Edit::Delete),
            Request::Edit(Edit::Caret(0)),
            Request::Edit(Edit::Caret(u16::MAX)),
            Request::Edit(Edit::SetReading {
                reading: "きょうは".to_string(),
                caret: 2,
            }),
            Request::Edit(Edit::SetReading {
                reading: String::new(),
                caret: 0,
            }),
            Request::Edit(Edit::Flush),
            Request::Decide { fixed: Vec::new() },
            Request::Decide {
                fixed: vec![FixedPhrase {
                    chars: 3,
                    text: Some("京".to_string()),
                }],
            },
            Request::Converting { on: true },
            Request::Converting { on: false },
            Request::Reconvert {
                text: "昨日は雨でした".to_string(),
                start: 3,
                end: 4,
            },
            Request::Reconvert {
                text: "x".to_string(),
                start: 1,
                end: 1,
            },
            Request::Reconvert {
                text: "あ".repeat(MAX_RECONVERT_BYTES / 3),
                start: 0,
                end: (MAX_RECONVERT_BYTES / 3) as u16,
            },
            Request::Configure(Setting::Suggestions(0)),
            Request::Configure(Setting::Suggestions(MAX_SUGGESTIONS as u8)),
            Request::ForgetSuggestion {
                reading: "おせわになって".to_string(),
                text: "お世話になって".to_string(),
            },
            Request::SuggestionStatus,
            Request::ClearHistory,
            Request::ListLessons {
                kind: LessonKind::Spellings,
                search: String::new(),
                start: 0,
                count: MAX_PAGE_ITEMS as u16,
            },
            Request::ListLessons {
                kind: LessonKind::Words,
                search: "ツバメ".to_string(),
                start: u32::MAX,
                count: 0,
            },
            Request::ForgetLesson {
                reading: "はし".to_string(),
                surface: "箸".to_string(),
            },
            Request::ListHistory {
                search: "おせわ".to_string(),
                start: 40,
                count: 20,
            },
        ]
    }

    fn suggestion(text: &str, reading: &str, source: SuggestionSource) -> Suggestion {
        Suggestion {
            text: text.to_string(),
            reading: reading.to_string(),
            source,
        }
    }

    fn entry(reading: &str, word: &str, pos: &str, comment: &str) -> UserEntry {
        UserEntry {
            reading: reading.to_string(),
            word: word.to_string(),
            pos: pos.to_string(),
            comment: comment.to_string(),
        }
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
                protections: None,
            }),
            Reply::Status(Status {
                state: EngineState::Warming,
                protocol_version: 13,
                host_version: "0.5.0".to_string(),
                dictionary_entries: 0,
                connections: 1,
                late_updates_available: false,
                protections: Some(Protections {
                    wanted: 0x00ff,
                    held: 0x8077,
                    privileges: 1,
                }),
            }),
            Reply::Composition(Composition {
                revision: 17,
                kana: "きょ".to_string(),
                pending: "k".to_string(),
                reading: "きょk".to_string(),
                candidates: vec![candidate("今日", 2), candidate("京", 0)],
                truncated: false,
                suggestions: Vec::new(),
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
            Reply::Error(ErrorCode::UserDataUnavailable),
            Reply::Phrases(PhraseList {
                revision: 3,
                found: true,
                phrases: vec![
                    Phrase {
                        reading: "きょうは".to_string(),
                        text: "今日は".to_string(),
                    },
                    Phrase {
                        reading: "いい".to_string(),
                        text: "いい".to_string(),
                    },
                ],
            }),
            Reply::Phrases(PhraseList::default()),
            Reply::Texts(TextList {
                revision: 3,
                texts: vec!["今日".to_string(), "京".to_string(), String::new()],
                truncated: true,
            }),
            Reply::Texts(TextList::default()),
            Reply::TextPage(TextPage {
                revision: 3,
                start: 0,
                texts: vec!["高".to_string(), "公".to_string(), "こう".to_string()],
                more: true,
            }),
            Reply::TextPage(TextPage {
                revision: 4,
                start: 64,
                texts: vec!["交".to_string(), "構".to_string()],
                more: false,
            }),
            Reply::TextPage(TextPage {
                revision: 4,
                start: 128,
                texts: Vec::new(),
                more: false,
            }),
            Reply::TextPage(TextPage {
                revision: 5,
                start: (MAX_LISTED - 1) as u16,
                texts: vec!["鴻".to_string()],
                more: false,
            }),
            Reply::Count { count: 0 },
            Reply::Count { count: u32::MAX },
            Reply::Entries(EntryList {
                total: 2,
                start: 0,
                entries: vec![
                    entry("つばめ", "燕", "名詞", "鳥"),
                    entry("あ", "亜", "", ""),
                ],
            }),
            Reply::Entries(EntryList {
                total: 2,
                start: 2,
                entries: Vec::new(),
            }),
            Reply::UserData(UserDataStatus {
                available: true,
                learning: true,
                secure_input: false,
                entries: 12,
                lessons: 345,
            }),
            Reply::UserData(UserDataStatus::default()),
            Reply::NeuralStatus(NeuralStatus::default()),
            Reply::Setting(SettingValue::default()),
            Reply::Setting(SettingValue {
                generation: 7,
                user_set: true,
                value: "x".repeat(MAX_SETTING_VALUE_BYTES),
            }),
            Reply::NeuralStatus(NeuralStatus {
                state: NeuralState::Ready,
                restrictions: 0x1f,
                threads: 4,
                worker_pid: 4242,
                starts: 2,
                faults: 1,
                timeouts: 3,
                verified: 1000,
                changed: 37,
                abandoned: 512,
                budget_millis: 400,
                start_millis: 310,
                hash_millis: 90,
                load_millis: 120,
                warm_micros: 61_000,
                last_micros: 143_000,
                longest_micros: 498_000,
                cancel_micros: 9_500,
                model: "example-model-q5".to_string(),
                runtime: "llama.cpp b1234 (cpu)".to_string(),
            }),
            Reply::LiveStatus(LiveStatus::default()),
            Reply::LiveStatus(LiveStatus {
                enabled: true,
                policy: "calm,pause=500,window=off".to_string(),
                patience_millis: 210,
                pause_millis: 350,
                answers: 64,
                gaps: 12,
            }),
            Reply::Display(Display::default()),
            Reply::Display(Display {
                revision: 9,
                live: true,
                changed: true,
                more: true,
                reading: "きょうはいい".to_string(),
                caret: 4,
                pending: "t".to_string(),
                pieces: vec![
                    DisplayPiece {
                        chars: 3,
                        state: PieceState::Verified,
                        settled: true,
                        unsure: true,
                        model_changed: true,
                        text: "今日".to_string(),
                    },
                    DisplayPiece {
                        chars: 1,
                        state: PieceState::Manual,
                        settled: true,
                        unsure: false,
                        model_changed: false,
                        text: "は".to_string(),
                    },
                    DisplayPiece {
                        chars: 2,
                        state: PieceState::Kana,
                        settled: false,
                        unsure: false,
                        model_changed: false,
                        text: "いい".to_string(),
                    },
                ],
                suggestions: Vec::new(),
            }),
            Reply::Display(Display {
                revision: 2,
                live: false,
                changed: false,
                more: false,
                reading: "あ".to_string(),
                caret: 0,
                pending: String::new(),
                pieces: vec![DisplayPiece {
                    chars: 1,
                    state: PieceState::Draft,
                    settled: false,
                    unsure: false,
                    model_changed: false,
                    text: "亜".to_string(),
                }],
                suggestions: vec![
                    Suggestion {
                        text: "ありがとう".to_string(),
                        reading: "ありがとう".to_string(),
                        source: SuggestionSource::History,
                    },
                    Suggestion {
                        text: "朝".to_string(),
                        reading: "あさ".to_string(),
                        source: SuggestionSource::Other(9),
                    },
                ],
            }),
            Reply::Reconversion(Reconversion {
                revision: 8,
                found: true,
                start: 3,
                end: 7,
                phrases: vec![
                    Phrase {
                        reading: "あめ".to_string(),
                        text: "雨".to_string(),
                    },
                    Phrase {
                        reading: "でした".to_string(),
                        text: "でした".to_string(),
                    },
                ],
            }),
            Reply::Reconversion(Reconversion::default()),
            Reply::Composition(Composition {
                revision: 18,
                kana: "おせ".to_string(),
                pending: String::new(),
                reading: "おせ".to_string(),
                candidates: vec![candidate("おせ", 0)],
                truncated: false,
                suggestions: vec![
                    suggestion("お世話", "おせわ", SuggestionSource::History),
                    suggestion("お節", "おせち", SuggestionSource::UserDictionary),
                    suggestion("汚染", "おせん", SuggestionSource::Dictionary),
                    suggestion("お世辞", "おせじ", SuggestionSource::Other(9)),
                ],
            }),
            Reply::Suggestions(SuggestionStatus::default()),
            Reply::Suggestions(SuggestionStatus {
                stored: true,
                secure_input: true,
                history: 1234,
            }),
            Reply::Lessons(LessonPage {
                generation: 12,
                total: 3,
                start: 1,
                lessons: vec![
                    ListedLesson {
                        reading: "はし".to_string(),
                        surface: "箸".to_string(),
                        weight: -900,
                    },
                    ListedLesson {
                        reading: "はし".to_string(),
                        surface: "橋".to_string(),
                        weight: 900,
                    },
                ],
            }),
            Reply::Lessons(LessonPage {
                generation: 0,
                total: 20_000,
                start: 0,
                lessons: Vec::new(),
            }),
            Reply::History(HistoryPage {
                generation: 3,
                total: 1,
                start: 0,
                entries: vec![HistoryEntry {
                    reading: "おせわになっております".to_string(),
                    text: "お世話になっております".to_string(),
                }],
            }),
            Reply::History(HistoryPage::default()),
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
            if let Reply::Display(display) = reply {
                assert_eq!(display_len(display), frame.len(), "{display:?}");
            }
        }
    }

    #[test]
    fn status_keeps_its_shape_and_the_protections_come_after_it() {
        let plain = Status {
            state: EngineState::Ready,
            protocol_version: 12,
            host_version: "0.5.0".to_string(),
            dictionary_entries: 7,
            connections: 2,
            late_updates_available: false,
            protections: None,
        };
        let mut out = Vec::new();
        encode_reply(4, &Reply::Status(plain.clone()), &mut out).unwrap();
        assert_eq!(out[FRAME_HEADER_LEN], T_STATUS_REPLY);
        // What a frontend of protocol 1 to 12 decodes: 1 + 2 + 4 + 2 + 1
        // bytes and the version string.
        assert_eq!(out.len(), FRAME_HEADER_LEN + 5 + 10 + 2 + 5);
        let protected = Status {
            protocol_version: 13,
            protections: Some(Protections {
                wanted: 0x00ff,
                held: 0x00fe,
                privileges: 3,
            }),
            ..plain
        };
        let mut with_protections = Vec::new();
        encode_reply(4, &Reply::Status(protected.clone()), &mut with_protections).unwrap();
        assert_eq!(with_protections[FRAME_HEADER_LEN], T_STATUS_PROTECTIONS);
        assert_eq!(with_protections.len(), out.len() + 5);
        assert_eq!(
            &with_protections[with_protections.len() - 5..],
            &[0xff, 0x00, 0xfe, 0x00, 3]
        );
        // Under the old type, the protections are bytes too many.
        let mut old_type = body(&with_protections).to_vec();
        old_type[0] = T_STATUS_REPLY;
        assert_eq!(decode_reply(&old_type), Err(DecodeError::TrailingBytes));
        let (_, decoded) = decode_reply(body(&with_protections)).unwrap();
        assert_eq!(decoded, Reply::Status(protected));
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
    fn pages_stay_within_the_list() {
        let page = |fixed: Vec<FixedPhrase>, start: u16, count: u8| Request::PhrasePage {
            fixed,
            start,
            count,
        };
        let one = || {
            vec![FixedPhrase {
                chars: 2,
                text: None,
            }]
        };
        let mut out = vec![0xaa];
        assert_eq!(
            encode_request(1, &page(one(), 0, 65), &mut out),
            Err(EncodeError::FieldTooLong("count"))
        );
        assert_eq!(
            encode_request(1, &page(one(), 0, 0), &mut out),
            Err(EncodeError::InvalidValue("count"))
        );
        assert_eq!(
            encode_request(1, &page(one(), MAX_LISTED as u16, 1), &mut out),
            Err(EncodeError::InvalidValue("start"))
        );
        assert_eq!(out, [0xaa]);
        // The same, hand-encoded: start (u16), count, then `fixed`.
        let request = |start: u16, count: u8| {
            let mut body = vec![T_PHRASE_PAGE, 1, 0, 0, 0];
            body.extend_from_slice(&start.to_le_bytes());
            body.extend_from_slice(&[count, 1, 0, 2, 0, 0]);
            body
        };
        assert!(decode_request(&request(64, 64)).is_ok());
        assert_eq!(decode_request(&request(0, 65)), Err(DecodeError::TooLong));
        assert_eq!(
            decode_request(&request(0, 0)),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_request(&request(MAX_LISTED as u16, 1)),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_request(&request(u16::MAX, 1)),
            Err(DecodeError::InvalidValue)
        );
        // A fixed phrase of no characters, as everywhere.
        let mut zero = request(0, 1);
        zero[10] = 0;
        assert_eq!(decode_request(&zero), Err(DecodeError::InvalidValue));

        // Replies: revision, flags, start, count, texts.
        let reply = |flags: u8, start: u16, texts: &[&str]| {
            let mut body = vec![T_TEXT_PAGE, 0, 0, 0, 0, 7, 0, 0, 0, flags];
            body.extend_from_slice(&start.to_le_bytes());
            body.push(texts.len() as u8);
            for text in texts {
                body.extend_from_slice(&(text.len() as u16).to_le_bytes());
                body.extend_from_slice(text.as_bytes());
            }
            body
        };
        assert!(decode_reply(&reply(1, 0, &["高"])).is_ok());
        assert!(decode_reply(&reply(0, 0, &[])).is_ok());
        // More promised with nothing in the page, or past the list's end.
        assert_eq!(
            decode_reply(&reply(1, 0, &[])),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_reply(&reply(1, MAX_LISTED as u16 - 1, &["高"])),
            Err(DecodeError::InvalidValue)
        );
        assert!(decode_reply(&reply(0, MAX_LISTED as u16 - 1, &["高"])).is_ok());
        // A page beyond the list.
        assert_eq!(
            decode_reply(&reply(0, MAX_LISTED as u16, &["高"])),
            Err(DecodeError::TooLong)
        );
        assert_eq!(
            decode_reply(&reply(0, u16::MAX, &[])),
            Err(DecodeError::TooLong)
        );
        // An empty text, an unknown flag, 65 texts.
        assert_eq!(
            decode_reply(&reply(0, 0, &["高", ""])),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_reply(&reply(2, 0, &["高"])),
            Err(DecodeError::InvalidValue)
        );
        let many: Vec<&str> = vec!["高"; 65];
        assert_eq!(decode_reply(&reply(0, 0, &many)), Err(DecodeError::TooLong));
        // The encoder refuses the same.
        let text_page = |start: u16, texts: &[&str], more: bool| {
            Reply::TextPage(TextPage {
                revision: 1,
                start,
                texts: texts.iter().map(|t| t.to_string()).collect(),
                more,
            })
        };
        for (bad, why) in [
            (text_page(0, &[], true), EncodeError::InvalidValue("page")),
            (
                text_page(MAX_LISTED as u16 - 1, &["高"], true),
                EncodeError::InvalidValue("page"),
            ),
            (
                text_page(MAX_LISTED as u16, &["高"], false),
                EncodeError::InvalidValue("page"),
            ),
            (
                text_page(0, &[""], false),
                EncodeError::InvalidValue("text"),
            ),
            (
                text_page(0, &many, false),
                EncodeError::FieldTooLong("texts"),
            ),
        ] {
            assert_eq!(encode_reply(1, &bad, &mut out), Err(why), "{bad:?}");
            assert_eq!(out, [0xaa]);
        }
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
    fn invalid_content_of_protocol_5_is_rejected() {
        let with = |message_type: u8, fields: &[&[u8]], extra: &[u8]| {
            let mut body = vec![message_type, 1, 0, 0, 0];
            body.extend_from_slice(extra);
            for field in fields {
                body.extend_from_slice(&(field.len() as u16).to_le_bytes());
                body.extend_from_slice(field);
            }
            body
        };
        assert!(decode_request(&with(T_GET_SETTING, &[b"keys.preset"], &[])).is_ok());
        // A name is printable ASCII and short.
        for name in [&b"keys\tpreset"[..], "設定".as_bytes(), &[b'a'; 65][..]] {
            assert!(decode_request(&with(T_GET_SETTING, &[name], &[])).is_err());
            assert!(decode_request(&with(T_SET_SETTING, &[name, b"x"], &[])).is_err());
        }
        // A value has its limit, and is UTF-8.
        let long = vec![b'x'; MAX_SETTING_VALUE_BYTES + 1];
        assert_eq!(
            decode_request(&with(T_SET_SETTING, &[b"keys.table", &long], &[])),
            Err(DecodeError::TooLong)
        );
        assert_eq!(
            decode_request(&with(T_SET_SETTING, &[b"keys.table", &[0xff]], &[])),
            Err(DecodeError::InvalidUtf8)
        );
        // The reply's flags have one bit.
        assert!(decode_reply(&with(T_SETTING, &[b"x"], &[1, 0, 0, 0, 1])).is_ok());
        assert_eq!(
            decode_reply(&with(T_SETTING, &[b"x"], &[1, 0, 0, 0, 2])),
            Err(DecodeError::InvalidValue)
        );
        // And the encoder refuses what the decoder would.
        let mut out = Vec::new();
        let request = Request::GetSetting {
            name: "keys\npreset".to_string(),
        };
        assert_eq!(
            encode_request(1, &request, &mut out),
            Err(EncodeError::InvalidValue("name"))
        );
        assert!(out.is_empty());
    }

    #[test]
    fn invalid_content_of_protocol_2_is_rejected() {
        let header = |message_type: u8| vec![message_type, 1, 0, 0, 0];
        let with = |message_type: u8, rest: &[u8]| {
            let mut body = header(message_type);
            body.extend_from_slice(rest);
            body
        };
        // Booleans are 0 or 1.
        for body in [
            with(T_SET_LEARNING, &[2]),
            with(T_CONFIGURE, &[S_SECURE_INPUT, 2]),
        ] {
            assert_eq!(decode_request(&body), Err(DecodeError::InvalidValue));
        }
        // A fixed phrase of no characters; an unknown flag; more phrases
        // than the body holds, or than the protocol allows.
        for (rest, error) in [
            (&[1, 0, 0, 0, 0][..], DecodeError::InvalidValue),
            (&[1, 0, 3, 0, 2][..], DecodeError::InvalidValue),
            (&[2, 0, 3, 0, 0][..], DecodeError::Truncated),
            (&[0xff, 0xff][..], DecodeError::TooLong),
        ] {
            assert_eq!(decode_request(&with(T_PHRASES, rest)), Err(error));
        }
        assert_eq!(
            decode_request(&with(T_PHRASE_CANDIDATES, &[65, 0, 0])),
            Err(DecodeError::TooLong)
        );
        // An entry without a reading, without a word, with a control
        // character, with an over-long part of speech.
        let entry_body = |reading: &str, word: &str, pos: &str, comment: &str| {
            let mut body = header(T_ADD_ENTRY);
            for field in [reading, word, pos, comment] {
                body.extend_from_slice(&(field.len() as u16).to_le_bytes());
                body.extend_from_slice(field.as_bytes());
            }
            body
        };
        assert!(decode_request(&entry_body("よみ", "語", "名詞", "")).is_ok());
        for body in [
            entry_body("", "語", "名詞", ""),
            entry_body("よみ", "", "名詞", ""),
            entry_body("よ\tみ", "語", "名詞", ""),
            entry_body("よみ", "語", "名詞", "a\nb"),
        ] {
            assert_eq!(decode_request(&body), Err(DecodeError::InvalidValue));
        }
        let long = "あ".repeat(MAX_ENTRY_POS_BYTES / 3 + 1);
        assert_eq!(
            decode_request(&entry_body("よみ", "語", &long, "")),
            Err(DecodeError::TooLong)
        );
        let mut out = Vec::new();
        let bad = Request::AddEntry(entry("", "語", "", ""));
        assert_eq!(
            encode_request(1, &bad, &mut out),
            Err(EncodeError::InvalidValue("entry"))
        );
        let none = Request::Phrases {
            fixed: vec![FixedPhrase {
                chars: 0,
                text: None,
            }],
        };
        assert!(encode_request(1, &none, &mut out).is_err());
        assert!(out.is_empty());

        // Phrases without a conversion; flags that are not defined; counts
        // the body cannot hold.
        assert_eq!(
            decode_reply(&with(T_PHRASE_LIST, &[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0])),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_reply(&with(T_PHRASE_LIST, &[0, 0, 0, 0, 1, 9, 0, 0, 0, 0, 0])),
            Err(DecodeError::Truncated)
        );
        assert_eq!(
            decode_reply(&with(T_USER_DATA_STATUS, &[8, 0, 0, 0, 0, 0, 0, 0, 0])),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_reply(&with(T_ENTRY_LIST, &[0, 0, 0, 0, 0, 0, 0, 0, 9, 0])),
            Err(DecodeError::Truncated)
        );

        // A neural status with a state that is not defined, and one whose
        // model name is not a plain name.
        let numbers = 1 + 2 + 2 + 15 * 4;
        let mut status = vec![0u8; numbers + 2 + 2];
        assert!(decode_reply(&with(T_NEURAL_STATUS_REPLY, &status)).is_ok());
        status[0] = 12;
        assert_eq!(
            decode_reply(&with(T_NEURAL_STATUS_REPLY, &status)),
            Err(DecodeError::InvalidValue)
        );
        status[0] = 2;
        status[numbers] = 1;
        status.insert(numbers + 2, b'\n');
        assert_eq!(
            decode_reply(&with(T_NEURAL_STATUS_REPLY, &status)),
            Err(DecodeError::InvalidValue)
        );
        let named = Reply::NeuralStatus(NeuralStatus {
            model: "モデル".to_string(),
            ..NeuralStatus::default()
        });
        assert!(encode_reply(1, &named, &mut out).is_err());
        assert!(out.is_empty());
        assert_eq!(
            decode_reply(&with(T_TEXT_LIST, &[0, 0, 0, 0, 0, 65])),
            Err(DecodeError::TooLong)
        );
        let lost = Reply::Phrases(PhraseList {
            revision: 1,
            found: false,
            phrases: vec![Phrase {
                reading: "あ".to_string(),
                text: "亜".to_string(),
            }],
        });
        assert!(encode_reply(1, &lost, &mut out).is_err());
    }

    #[test]
    fn invalid_content_of_protocol_6_is_rejected() {
        let with = |message_type: u8, rest: &[u8]| {
            let mut body = vec![message_type, 1, 0, 0, 0];
            body.extend_from_slice(rest);
            body
        };
        // Unknown edit operations; keys that are empty or control
        // characters; a decision without a text; a boolean out of range.
        for body in [
            with(T_EDIT, &[0]),
            with(T_EDIT, &[7]),
            with(T_EDIT, &[E_INSERT, 0, 0]),
            with(T_EDIT, &[E_INSERT, 1, 0, b'\n']),
            with(T_DECIDE, &[1, 0, 3, 0, 0]),
            with(T_CONVERTING, &[2]),
        ] {
            assert_eq!(
                decode_request(&body),
                Err(DecodeError::InvalidValue),
                "{body:?}"
            );
        }
        // A live status with an unknown flag, or a policy that is not
        // printable ASCII.
        let numbers = [0u8; 12];
        for head in [&[2u8, 0, 0][..], &[1, 1, 0, b'\t']] {
            let mut rest = head.to_vec();
            rest.extend_from_slice(&numbers);
            assert_eq!(
                decode_reply(&with(T_LIVE_STATUS_REPLY, &rest)),
                Err(DecodeError::InvalidValue),
                "{rest:?}"
            );
        }
        assert_eq!(
            decode_request(&with(T_EDIT, &[E_CARET, 1])),
            Err(DecodeError::Truncated)
        );
        let mut out = Vec::new();
        for bad in [
            Request::Edit(Edit::Insert(String::new())),
            Request::Decide {
                fixed: vec![FixedPhrase {
                    chars: 1,
                    text: None,
                }],
            },
        ] {
            assert!(encode_request(1, &bad, &mut out).is_err(), "{bad:?}");
        }
        let bad = Reply::LiveStatus(LiveStatus {
            policy: "ていねい".to_string(),
            ..LiveStatus::default()
        });
        assert!(encode_reply(1, &bad, &mut out).is_err());
        assert!(out.is_empty());

        // A display whose pieces do not cover its reading, or have no
        // characters, or an unknown state; a caret past the reading.
        let display = |caret: u16, reading: &str, pieces: &[(u16, u8, u8, &str)]| {
            let mut rest = vec![7, 0, 0, 0, FLAG_LIVE];
            rest.extend_from_slice(&caret.to_le_bytes());
            rest.extend_from_slice(&(reading.len() as u16).to_le_bytes());
            rest.extend_from_slice(reading.as_bytes());
            rest.extend_from_slice(&[0, 0]);
            rest.extend_from_slice(&(pieces.len() as u16).to_le_bytes());
            for (chars, state, flags, text) in pieces {
                rest.extend_from_slice(&chars.to_le_bytes());
                rest.extend_from_slice(&[*state, *flags]);
                rest.extend_from_slice(&(text.len() as u16).to_le_bytes());
                rest.extend_from_slice(text.as_bytes());
            }
            // No suggestions.
            rest.push(0);
            with(T_DISPLAY, &rest)
        };
        assert!(decode_reply(&display(1, "あい", &[(1, 0, 0, "あ"), (1, 1, 1, "胃")])).is_ok());
        // Protocol 10: a converted piece the model was unsure of.
        assert!(decode_reply(&display(1, "あい", &[(1, 0, 0, "あ"), (1, 2, 3, "胃")])).is_ok());
        // Protocol 11: a verified piece the model changed, unsure or not.
        assert!(decode_reply(&display(1, "あい", &[(1, 0, 0, "あ"), (1, 2, 4, "胃")])).is_ok());
        assert!(decode_reply(&display(0, "あい", &[(2, 2, 7, "愛")])).is_ok());
        for body in [
            // Unsure, but in kana; changed by the model, but not verified;
            // an unknown flag bit.
            display(0, "あい", &[(2, 0, 2, "あい")]),
            display(0, "あい", &[(2, 0, 4, "あい")]),
            display(0, "あい", &[(2, 1, 4, "愛")]),
            display(0, "あい", &[(2, 3, 4, "愛")]),
            display(0, "あい", &[(2, 2, 8, "愛")]),
            display(0, "あい", &[(1, 0, 0, "あ")]),
            display(0, "あい", &[(3, 0, 0, "あい")]),
            display(0, "あい", &[(0, 0, 0, ""), (2, 0, 0, "あい")]),
            display(0, "あい", &[(2, 4, 0, "あい")]),
            display(0, "あい", &[(2, 0, 2, "あい")]),
            display(3, "あい", &[(2, 0, 0, "あい")]),
        ] {
            assert_eq!(
                decode_reply(&body),
                Err(DecodeError::InvalidValue),
                "{body:?}"
            );
        }
        let mut body = display(0, "", &[]);
        let count_at = body.len() - 3;
        body[count_at..count_at + 2].copy_from_slice(&9u16.to_le_bytes());
        assert_eq!(decode_reply(&body), Err(DecodeError::Truncated));
        // The suggestions: none is a count of 0 here (not left out, so a
        // display has one encoding); at most 16; each one's text and
        // reading 1 to 1024 bytes; nothing after them.
        let suggested = |list: &[(&str, &str)]| {
            let mut body = display(1, "あ", &[(1, 1, 0, "亜")]);
            let count_at = body.len() - 1;
            body[count_at] = list.len() as u8;
            for (text, reading) in list {
                for field in [text, reading] {
                    body.extend_from_slice(&(field.len() as u16).to_le_bytes());
                    body.extend_from_slice(field.as_bytes());
                }
                body.push(1);
            }
            body
        };
        let Ok((_, Reply::Display(decoded))) = decode_reply(&suggested(&[("朝", "あさ")]))
        else {
            panic!("a display with a suggestion decodes");
        };
        assert_eq!(decoded.suggestions.len(), 1);
        assert_eq!(decoded.suggestions[0].reading, "あさ");
        assert!(decode_reply(&suggested(&[])).is_ok());
        assert_eq!(
            decode_reply(&suggested(&[("朝", "あさ"); MAX_SUGGESTIONS + 1])),
            Err(DecodeError::TooLong)
        );
        assert_eq!(
            decode_reply(&suggested(&[("", "あさ")])),
            Err(DecodeError::InvalidValue)
        );
        let long = "あ".repeat(MAX_SUGGESTION_BYTES / 3 + 1);
        assert_eq!(
            decode_reply(&suggested(&[("朝", &long)])),
            Err(DecodeError::TooLong)
        );
        let mut trailing = suggested(&[("朝", "あさ")]);
        trailing.push(0);
        assert_eq!(decode_reply(&trailing), Err(DecodeError::TrailingBytes));
        let mut missing = display(1, "あ", &[(1, 1, 0, "亜")]);
        missing.pop();
        assert_eq!(decode_reply(&missing), Err(DecodeError::Truncated));
        let mut flags = display(0, "", &[]);
        flags[9] = 0x08;
        assert_eq!(decode_reply(&flags), Err(DecodeError::InvalidValue));
        let inconsistent = Reply::Display(Display {
            reading: "あい".to_string(),
            ..Display::default()
        });
        assert_eq!(
            encode_reply(1, &inconsistent, &mut out),
            Err(EncodeError::InvalidValue("pieces"))
        );
        assert!(out.is_empty());
    }

    #[test]
    fn invalid_content_of_protocol_4_is_rejected() {
        let reconvert = |start: u16, end: u16, text: &str| {
            let mut body = vec![T_RECONVERT, 1, 0, 0, 0];
            body.extend_from_slice(&start.to_le_bytes());
            body.extend_from_slice(&end.to_le_bytes());
            body.extend_from_slice(&(text.len() as u16).to_le_bytes());
            body.extend_from_slice(text.as_bytes());
            decode_request(&body)
        };
        assert!(reconvert(1, 2, "雨です").is_ok());
        assert!(reconvert(3, 3, "雨です").is_ok());
        // The range is in characters, not bytes, and within the text.
        assert_eq!(reconvert(0, 4, "雨です"), Err(DecodeError::InvalidValue));
        assert_eq!(reconvert(2, 1, "雨です"), Err(DecodeError::InvalidValue));
        // Empty text, a line break, another control character.
        assert_eq!(reconvert(0, 0, ""), Err(DecodeError::InvalidValue));
        assert_eq!(reconvert(0, 1, "雨\nです"), Err(DecodeError::InvalidValue));
        assert_eq!(reconvert(0, 1, "雨\u{7f}"), Err(DecodeError::InvalidValue));
        // Too long in bytes, and in characters while short enough in bytes.
        let long = "あ".repeat(MAX_RECONVERT_BYTES / 3 + 1);
        assert_eq!(reconvert(0, 1, &long), Err(DecodeError::TooLong));
        let many = "a".repeat(MAX_RECONVERT_CHARS + 1);
        assert_eq!(reconvert(0, 1, &many), Err(DecodeError::InvalidValue));
        assert!(reconvert(0, 1, &many[1..]).is_ok());
        // The encoder refuses the same.
        let mut out = Vec::new();
        for (text, start, end) in [("雨です", 0, 4), ("", 0, 0), ("雨\r", 0, 1)] {
            let request = Request::Reconvert {
                text: text.to_string(),
                start,
                end,
            };
            assert_eq!(
                encode_request(1, &request, &mut out),
                Err(EncodeError::InvalidValue("reconvert range"))
            );
        }
        assert!(out.is_empty());

        let reconversion = |found: u8, start: u16, end: u16, phrases: &[(&str, &str)]| {
            let mut body = vec![T_RECONVERSION, 1, 0, 0, 0, 9, 0, 0, 0, found];
            body.extend_from_slice(&start.to_le_bytes());
            body.extend_from_slice(&end.to_le_bytes());
            body.extend_from_slice(&(phrases.len() as u16).to_le_bytes());
            for (reading, text) in phrases {
                for field in [reading, text] {
                    body.extend_from_slice(&(field.len() as u16).to_le_bytes());
                    body.extend_from_slice(field.as_bytes());
                }
            }
            decode_reply(&body)
        };
        assert!(reconversion(1, 0, 1, &[("あめ", "雨")]).is_ok());
        assert!(reconversion(0, 0, 0, &[]).is_ok());
        // Found, but an empty range or no phrases.
        assert_eq!(
            reconversion(1, 1, 1, &[("あめ", "雨")]),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(reconversion(1, 0, 1, &[]), Err(DecodeError::InvalidValue));
        // Not found, but with something.
        assert_eq!(reconversion(0, 0, 1, &[]), Err(DecodeError::InvalidValue));
        assert_eq!(
            reconversion(0, 0, 0, &[("あめ", "雨")]),
            Err(DecodeError::InvalidValue)
        );
        // An unknown flag bit.
        assert_eq!(
            reconversion(3, 0, 1, &[("あめ", "雨")]),
            Err(DecodeError::InvalidValue)
        );
        // A phrase count the bytes cannot hold.
        let mut body = vec![T_RECONVERSION, 1, 0, 0, 0, 9, 0, 0, 0, 1, 0, 0, 1, 0];
        body.extend_from_slice(&1000u16.to_le_bytes());
        assert_eq!(decode_reply(&body), Err(DecodeError::Truncated));
        let mut list = Reconversion {
            revision: 1,
            found: true,
            start: 0,
            end: 1,
            phrases: Vec::new(),
        };
        assert_eq!(
            encode_reply(1, &Reply::Reconversion(list.clone()), &mut out),
            Err(EncodeError::InvalidValue("reconversion"))
        );
        list.phrases = vec![
            Phrase {
                reading: "あ".to_string(),
                text: "亜".to_string(),
            };
            MAX_PHRASES + 1
        ];
        assert_eq!(
            encode_reply(1, &Reply::Reconversion(list), &mut out),
            Err(EncodeError::FieldTooLong("phrases"))
        );
    }

    #[test]
    fn invalid_content_of_protocol_9_is_rejected() {
        let encode = |request: &Request| encode_request(1, request, &mut Vec::new());
        let list = |search: &str, count: u16| Request::ListLessons {
            kind: LessonKind::Spellings,
            search: search.to_string(),
            start: 0,
            count,
        };
        assert!(encode(&list("", MAX_PAGE_ITEMS as u16)).is_ok());
        assert_eq!(
            encode(&list("", MAX_PAGE_ITEMS as u16 + 1)),
            Err(EncodeError::FieldTooLong("count"))
        );
        assert!(encode(&list(&"あ".repeat(MAX_SEARCH_BYTES / 3), 1)).is_ok());
        assert_eq!(
            encode(&list(&"a".repeat(MAX_SEARCH_BYTES + 1), 1)),
            Err(EncodeError::FieldTooLong("search"))
        );
        assert_eq!(
            encode(&list("a\tb", 1)),
            Err(EncodeError::InvalidValue("search"))
        );
        let forget = |reading: &str, surface: &str| Request::ForgetLesson {
            reading: reading.to_string(),
            surface: surface.to_string(),
        };
        for (reading, surface) in [("", "箸"), ("はし", ""), ("は\nし", "箸")] {
            assert_eq!(
                encode(&forget(reading, surface)),
                Err(EncodeError::InvalidValue("lesson")),
                "{reading:?} {surface:?}"
            );
        }
        assert_eq!(
            encode(&forget(&"a".repeat(MAX_LISTED_BYTES + 1), "箸")),
            Err(EncodeError::FieldTooLong("reading"))
        );

        // A decoder refuses what an encoder would not write.
        let with = |message_type: u8, payload: &[u8]| {
            let mut body = vec![message_type, 1, 0, 0, 0];
            body.extend_from_slice(payload);
            body
        };
        // kind, start, count, search.
        assert!(decode_request(&with(T_LIST_LESSONS, &[1, 0, 0, 0, 0, 5, 0, 0, 0])).is_ok());
        assert!(decode_request(&with(T_LIST_LESSONS, &[2, 0, 0, 0, 0, 0, 0, 0, 0])).is_ok());
        for kind in [0, 3, 0xff] {
            assert_eq!(
                decode_request(&with(T_LIST_LESSONS, &[kind, 0, 0, 0, 0, 5, 0, 0, 0])),
                Err(DecodeError::InvalidValue),
                "kind {kind}"
            );
        }
        let count = (MAX_PAGE_ITEMS as u16 + 1).to_le_bytes();
        assert_eq!(
            decode_request(&with(
                T_LIST_HISTORY,
                &[0, 0, 0, 0, count[0], count[1], 0, 0]
            )),
            Err(DecodeError::TooLong)
        );
        assert_eq!(
            decode_request(&with(T_LIST_HISTORY, &[0, 0, 0, 0, 1, 0, 1, 0, b'\n'])),
            Err(DecodeError::InvalidValue),
            "a control character in the search"
        );
        let long = (MAX_SEARCH_BYTES as u16 + 1).to_le_bytes();
        assert_eq!(
            decode_request(&with(T_LIST_HISTORY, &[0, 0, 0, 0, 1, 0, long[0], long[1]])),
            Err(DecodeError::TooLong)
        );
        // An empty reading, or spelling, of a pair to forget.
        assert_eq!(
            decode_request(&with(T_FORGET_LESSON, &[0, 0, 1, 0, b'a'])),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_request(&with(T_FORGET_LESSON, &[1, 0, b'a', 0, 0])),
            Err(DecodeError::InvalidValue)
        );

        // Pages: never past their total, never more pairs than allowed,
        // never an empty or control string.
        let lesson = |reading: &str, surface: &str| ListedLesson {
            reading: reading.to_string(),
            surface: surface.to_string(),
            weight: 1,
        };
        let page = |total: u32, start: u32, lessons: Vec<ListedLesson>| {
            Reply::Lessons(LessonPage {
                generation: 1,
                total,
                start,
                lessons,
            })
        };
        let encode = |reply: &Reply| encode_reply(1, reply, &mut Vec::new());
        assert!(encode(&page(2, 1, vec![lesson("あ", "亜")])).is_ok());
        assert!(
            encode(&page(0, 9, Vec::new())).is_ok(),
            "past the end, empty"
        );
        assert_eq!(
            encode(&page(1, 1, vec![lesson("あ", "亜")])),
            Err(EncodeError::InvalidValue("page"))
        );
        assert_eq!(
            encode(&page(u32::MAX, u32::MAX, vec![lesson("あ", "亜")])),
            Err(EncodeError::InvalidValue("page"))
        );
        assert_eq!(
            encode(&page(5, 0, vec![lesson("", "亜")])),
            Err(EncodeError::InvalidValue("pair"))
        );
        assert_eq!(
            encode(&page(5, 0, vec![lesson("あ", "亜\t")])),
            Err(EncodeError::InvalidValue("pair"))
        );
        let many = vec![lesson("あ", "亜"); MAX_PAGE_ITEMS + 1];
        assert_eq!(
            encode(&page(u32::MAX, 0, many)),
            Err(EncodeError::FieldTooLong("page"))
        );
        // generation, total, start, count, then pairs.
        let header = |total: u32, start: u32, count: u16| {
            let mut payload = Vec::new();
            payload.extend_from_slice(&7u32.to_le_bytes());
            payload.extend_from_slice(&total.to_le_bytes());
            payload.extend_from_slice(&start.to_le_bytes());
            payload.extend_from_slice(&count.to_le_bytes());
            payload
        };
        let mut good = header(2, 1, 1);
        good.extend_from_slice(&[3, 0, 0xe3, 0x81, 0x82, 3, 0, 0xe4, 0xba, 0x9c, 1, 0, 0, 0]);
        assert!(decode_reply(&with(T_LESSON_PAGE, &good)).is_ok());
        let mut past = header(1, 1, 1);
        past.extend_from_slice(&good[14..]);
        assert_eq!(
            decode_reply(&with(T_LESSON_PAGE, &past)),
            Err(DecodeError::InvalidValue)
        );
        // More pairs announced than bytes for them: nothing is allocated.
        assert_eq!(
            decode_reply(&with(T_HISTORY_PAGE, &header(u32::MAX, 0, 1000))),
            Err(DecodeError::Truncated)
        );
        let mut empty = header(1, 0, 1);
        empty.extend_from_slice(&[0, 0, 2, 0, b'a', b'b']);
        assert_eq!(
            decode_reply(&with(T_HISTORY_PAGE, &empty)),
            Err(DecodeError::InvalidValue)
        );
        let mut too_many = header(u32::MAX, 0, MAX_PAGE_ITEMS as u16 + 1);
        too_many.extend(std::iter::repeat_n(0u8, 8 * (MAX_PAGE_ITEMS + 1)));
        assert_eq!(
            decode_reply(&with(T_HISTORY_PAGE, &too_many)),
            Err(DecodeError::TooLong)
        );
    }

    #[test]
    fn a_page_of_long_pairs_fits_in_a_frame_when_measured() {
        let lesson = ListedLesson {
            reading: "あ".repeat(MAX_LISTED_BYTES / 3),
            surface: "亜".repeat(MAX_LISTED_BYTES / 3),
            weight: -1,
        };
        let fits = (MAX_FRAME_LEN - PAGE_OVERHEAD) / listed_lesson_len(&lesson);
        let page = Reply::Lessons(LessonPage {
            generation: 1,
            total: u32::MAX,
            start: 0,
            lessons: vec![lesson.clone(); fits],
        });
        let mut frame = Vec::new();
        encode_reply(1, &page, &mut frame).unwrap();
        assert_eq!(
            body(&frame).len(),
            PAGE_OVERHEAD + fits * listed_lesson_len(&lesson)
        );
        let page = Reply::Lessons(LessonPage {
            generation: 1,
            total: u32::MAX,
            start: 0,
            lessons: vec![lesson; fits + 1],
        });
        assert_eq!(
            encode_reply(1, &page, &mut Vec::new()),
            Err(EncodeError::FrameTooLarge)
        );
        let entry = HistoryEntry {
            reading: "おせわ".to_string(),
            text: "お世話".to_string(),
        };
        let page = Reply::History(HistoryPage {
            generation: 1,
            total: 1,
            start: 0,
            entries: vec![entry.clone()],
        });
        let mut frame = Vec::new();
        encode_reply(1, &page, &mut frame).unwrap();
        assert_eq!(
            body(&frame).len(),
            PAGE_OVERHEAD + history_entry_len(&entry)
        );
    }

    #[test]
    fn suggestions_have_one_encoding_and_their_limits() {
        let header = |message_type: u8| vec![message_type, 1, 0, 0, 0];
        let with = |message_type: u8, rest: &[u8]| {
            let mut body = header(message_type);
            body.extend_from_slice(rest);
            body
        };
        // A composition without suggestions goes as protocols 1 to 3 send
        // it; with them, as its own type.
        let plain = Composition {
            revision: 3,
            kana: "あ".to_string(),
            reading: "あ".to_string(),
            ..Composition::default()
        };
        let mut out = Vec::new();
        encode_reply(7, &Reply::Composition(plain.clone()), &mut out).unwrap();
        assert_eq!(out[FRAME_HEADER_LEN], T_COMPOSITION);
        let suggested = Composition {
            suggestions: vec![suggestion(
                "ありがとう",
                "ありがとう",
                SuggestionSource::Dictionary,
            )],
            ..plain
        };
        let mut with_suggestions = Vec::new();
        encode_reply(
            7,
            &Reply::Composition(suggested.clone()),
            &mut with_suggestions,
        )
        .unwrap();
        assert_eq!(with_suggestions[FRAME_HEADER_LEN], T_SUGGESTED);
        // The suggested form is the plain form with the list after it.
        assert_eq!(
            with_suggestions[FRAME_HEADER_LEN + 1..FRAME_HEADER_LEN + 1 + out.len() - 5],
            out[FRAME_HEADER_LEN + 1..]
        );

        // An empty list under the suggested type, a suggestion without text
        // or reading, too many suggestions: refused both ways.
        let base = &body(&out)[5..];
        let mut empty = with(T_SUGGESTED, base);
        empty.push(0);
        assert_eq!(decode_reply(&empty), Err(DecodeError::InvalidValue));
        let mut no_text = with(T_SUGGESTED, base);
        no_text.extend_from_slice(&[1, 0, 0, 3, 0]);
        no_text.extend_from_slice("あい".as_bytes()[..3].as_ref());
        no_text.push(1);
        assert_eq!(decode_reply(&no_text), Err(DecodeError::InvalidValue));
        let mut too_many = with(T_SUGGESTED, base);
        too_many.push(MAX_SUGGESTIONS as u8 + 1);
        assert_eq!(decode_reply(&too_many), Err(DecodeError::TooLong));
        let mut long = with(T_SUGGESTED, base);
        long.extend_from_slice(&[1]);
        long.extend_from_slice(&((MAX_SUGGESTION_BYTES + 1) as u16).to_le_bytes());
        assert_eq!(decode_reply(&long), Err(DecodeError::TooLong));
        for (bad, field) in [
            (
                Composition {
                    suggestions: vec![suggestion("", "あ", SuggestionSource::History)],
                    ..suggested.clone()
                },
                EncodeError::InvalidValue("suggestion"),
            ),
            (
                Composition {
                    suggestions: vec![
                        suggestion("亜", "あ", SuggestionSource::History);
                        MAX_SUGGESTIONS + 1
                    ],
                    ..suggested.clone()
                },
                EncodeError::FieldTooLong("suggestions"),
            ),
            (
                Composition {
                    suggestions: vec![suggestion(
                        &"亜".repeat(MAX_SUGGESTION_BYTES / 3 + 1),
                        "あ",
                        SuggestionSource::History,
                    )],
                    ..suggested.clone()
                },
                EncodeError::FieldTooLong("suggestion.text"),
            ),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                encode_reply(1, &Reply::Composition(bad), &mut out),
                Err(field)
            );
            assert!(out.is_empty());
        }

        // The setting holds its range, and the status its flags.
        assert_eq!(
            decode_request(&with(
                T_CONFIGURE,
                &[S_SUGGESTIONS, MAX_SUGGESTIONS as u8 + 1]
            )),
            Err(DecodeError::TooLong)
        );
        assert_eq!(
            decode_reply(&with(T_SUGGESTION_STATUS, &[0x04, 0, 0, 0, 0])),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            decode_reply(&with(T_SUGGESTION_STATUS, &[0x03, 1, 0, 0, 0])).map(|(_, r)| r),
            Ok(Reply::Suggestions(SuggestionStatus {
                stored: true,
                secure_input: true,
                history: 1,
            }))
        );
        assert_eq!(
            decode_request(&with(T_FORGET_SUGGESTION, &[0, 0, 0, 0])),
            Err(DecodeError::InvalidValue)
        );
        let mut out = Vec::new();
        let bad = Request::Configure(Setting::Suggestions(MAX_SUGGESTIONS as u8 + 1));
        assert!(encode_request(1, &bad, &mut out).is_err());
        let bad = Request::ForgetSuggestion {
            reading: String::new(),
            text: "亜".to_string(),
        };
        assert!(encode_request(1, &bad, &mut out).is_err());
        assert!(out.is_empty());
    }

    /// The fuzzers start from `fuzz/seeds`: every seed there must be a
    /// message that decodes and encodes back to the same bytes, or the
    /// fuzzer starts from noise.
    #[test]
    fn the_fuzz_seeds_are_valid_messages() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds");
        for (dir, request) in [("decode_request", true), ("decode_reply", false)] {
            let mut count = 0;
            for entry in std::fs::read_dir(root.join(dir)).unwrap() {
                let path = entry.unwrap().path();
                let body = std::fs::read(&path).unwrap();
                let mut out = Vec::new();
                if request {
                    let (seq, message) =
                        decode_request(&body).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                    encode_request(seq, &message, &mut out).unwrap();
                } else {
                    let (seq, message) =
                        decode_reply(&body).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                    encode_reply(seq, &message, &mut out).unwrap();
                }
                assert_eq!(out[FRAME_HEADER_LEN..], body[..], "{}", path.display());
                count += 1;
            }
            assert!(count > 10, "{dir}");
        }
    }

    #[test]
    fn texts_are_fitted_to_the_frame() {
        let big = "漢".repeat(5000);
        let mut texts: Vec<String> = (0..10).map(|_| big.clone()).collect();
        assert!(fit_texts(&mut texts));
        assert_eq!(texts.len(), 4);
        let list = Reply::Texts(TextList {
            revision: 1,
            texts,
            truncated: true,
        });
        let mut frame = Vec::new();
        encode_reply(1, &list, &mut frame).unwrap();
        assert_eq!(decode_reply(body(&frame)).unwrap().1, list);
        let mut few = vec!["a".to_string()];
        assert!(!fit_texts(&mut few));

        // A page carries what fits, up to the first text no page can carry.
        let texts: Vec<String> = (0..10).map(|_| big.clone()).collect();
        let fits = fit_page(&texts);
        assert_eq!(fits, 4);
        let page = Reply::TextPage(TextPage {
            revision: 1,
            start: 0,
            texts: texts[..fits].to_vec(),
            more: true,
        });
        let mut frame = Vec::new();
        encode_reply(1, &page, &mut frame).unwrap();
        let size: usize = texts[..fits].iter().map(|t| 2 + t.len()).sum();
        assert_eq!(body(&frame).len(), TEXT_PAGE_OVERHEAD + size);
        let small: Vec<String> = (0..70).map(|n| n.to_string()).collect();
        assert_eq!(fit_page(&small), MAX_CANDIDATES);
        let blocked = vec!["a".to_string(), String::new(), "b".to_string()];
        assert_eq!(fit_page(&blocked), 1);
        let huge = vec!["a".repeat(MAX_TEXT_BYTES + 1)];
        assert_eq!(fit_page(&huge), 0);

        // The sizes the host budgets with are the sizes on the wire.
        let entries = vec![
            entry("つばめ", "燕", "名詞", "鳥"),
            entry("あ", "亜", "", ""),
        ];
        let size: usize = entries.iter().map(entry_len).sum();
        let list = Reply::Entries(EntryList {
            total: 2,
            start: 0,
            entries,
        });
        let mut frame = Vec::new();
        encode_reply(1, &list, &mut frame).unwrap();
        assert_eq!(body(&frame).len(), ENTRY_LIST_OVERHEAD + size);
        let phrases = vec![Phrase {
            reading: "きょうは".to_string(),
            text: "今日は".to_string(),
        }];
        let size: usize = phrases.iter().map(phrase_len).sum();
        let list = Reply::Phrases(PhraseList {
            revision: 1,
            found: true,
            phrases,
        });
        let mut frame = Vec::new();
        encode_reply(1, &list, &mut frame).unwrap();
        assert_eq!(body(&frame).len(), PHRASE_LIST_OVERHEAD + size);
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
            suggestions: Vec::new(),
        };
        let overhead = composition_overhead(&composition);
        let room = MAX_FRAME_LEN - overhead - CANDIDATE_LIST_HEADER - 8;
        let mut exact = vec![candidate(&"a".repeat(MAX_TEXT_BYTES), 0)];
        exact.push(candidate(&"a".repeat(room - MAX_TEXT_BYTES - 8), 0));
        assert!(!fit_candidates(&mut exact, overhead));
        let mut frame = Vec::new();
        let reply = Reply::Composition(Composition {
            candidates: exact,
            ..composition.clone()
        });
        encode_reply(1, &reply, &mut frame).unwrap();
        assert_eq!(frame.len(), MAX_FRAME_LEN + FRAME_HEADER_LEN);

        // Suggestions count against the frame too: the same fit, with
        // suggestions taking their bytes from the candidates.
        let suggested = Composition {
            suggestions: vec![
                suggestion("お世話", "おせわ", SuggestionSource::History);
                MAX_SUGGESTIONS
            ],
            ..composition
        };
        let overhead = composition_overhead(&suggested);
        let room = MAX_FRAME_LEN - overhead - CANDIDATE_LIST_HEADER - 8;
        let mut exact = vec![candidate(&"a".repeat(MAX_TEXT_BYTES), 0)];
        exact.push(candidate(&"a".repeat(room - MAX_TEXT_BYTES - 8), 0));
        assert!(!fit_candidates(&mut exact, overhead));
        let mut frame = Vec::new();
        let reply = Reply::Composition(Composition {
            candidates: exact,
            ..suggested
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
