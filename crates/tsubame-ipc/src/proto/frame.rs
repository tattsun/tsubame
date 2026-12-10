//! Splitting a byte stream into frames.
//!
//! [`FrameBuffer`] holds the bytes read from a connection that have not been
//! consumed yet. It rejects a frame as soon as its length prefix is seen to
//! be out of range, before any of the body is buffered, so a peer cannot make
//! it hold more than one maximum-size frame plus whatever one read returned.

use std::fmt;

use super::{FRAME_HEADER_LEN, MAX_FRAME_LEN, MIN_FRAME_LEN};

/// A frame whose length prefix is outside what the protocol allows. The
/// stream cannot be resynchronised after this; the connection must be closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    /// The length prefix is larger than [`MAX_FRAME_LEN`].
    TooLarge,
    /// The length prefix is smaller than [`MIN_FRAME_LEN`].
    TooSmall,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::TooLarge => f.write_str("frame is larger than the protocol allows"),
            FrameError::TooSmall => f.write_str("frame is too small to hold a message"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Accumulates bytes from a stream and hands out complete frame bodies.
#[derive(Debug, Default)]
pub struct FrameBuffer {
    bytes: Vec<u8>,
    /// Start of the unconsumed part of `bytes`.
    start: usize,
}

impl FrameBuffer {
    /// An empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends bytes read from the stream.
    ///
    /// Call [`FrameBuffer::next_frame`] until it returns `None` before
    /// appending more, so that the buffer stays bounded.
    pub fn extend(&mut self, bytes: &[u8]) {
        if self.start > 0 {
            self.bytes.drain(..self.start);
            self.start = 0;
        }
        self.bytes.extend_from_slice(bytes);
    }

    /// The body of the next complete frame, if there is one.
    pub fn next_frame(&mut self) -> Result<Option<&[u8]>, FrameError> {
        let pending = &self.bytes[self.start..];
        if pending.len() < FRAME_HEADER_LEN {
            return Ok(None);
        }
        let len = u32::from_le_bytes([pending[0], pending[1], pending[2], pending[3]]) as usize;
        if len > MAX_FRAME_LEN {
            return Err(FrameError::TooLarge);
        }
        if len < MIN_FRAME_LEN {
            return Err(FrameError::TooSmall);
        }
        if pending.len() < FRAME_HEADER_LEN + len {
            return Ok(None);
        }
        let begin = self.start + FRAME_HEADER_LEN;
        self.start = begin + len;
        Ok(Some(&self.bytes[begin..begin + len]))
    }

    /// True if part of a frame has been received but not all of it. A peer
    /// that leaves a connection in this state for long is stalling.
    pub fn has_partial_frame(&self) -> bool {
        self.start < self.bytes.len()
    }

    /// Number of buffered bytes that have not been handed out yet.
    pub fn pending_len(&self) -> usize {
        self.bytes.len() - self.start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn frames_arrive_whole_split_or_together() {
        let a = frame(&[1, 2, 3, 4, 5]);
        let b = frame(&[9; 300]);
        let mut stream = a.clone();
        stream.extend_from_slice(&b);
        stream.extend_from_slice(&a);

        // Everything at once.
        let mut buffer = FrameBuffer::new();
        buffer.extend(&stream);
        assert_eq!(buffer.next_frame().unwrap(), Some(&[1u8, 2, 3, 4, 5][..]));
        assert_eq!(buffer.next_frame().unwrap(), Some(&[9u8; 300][..]));
        assert!(buffer.has_partial_frame());
        assert_eq!(buffer.next_frame().unwrap(), Some(&[1u8, 2, 3, 4, 5][..]));
        assert_eq!(buffer.next_frame().unwrap(), None);
        assert!(!buffer.has_partial_frame());

        // One byte at a time.
        let mut buffer = FrameBuffer::new();
        let mut bodies = Vec::new();
        for byte in &stream {
            buffer.extend(std::slice::from_ref(byte));
            while let Some(body) = buffer.next_frame().unwrap() {
                bodies.push(body.to_vec());
            }
        }
        assert_eq!(bodies.len(), 3);
        assert_eq!(bodies[1], [9; 300]);
        assert_eq!(buffer.pending_len(), 0);
    }

    #[test]
    fn bad_lengths_are_rejected_from_the_prefix_alone() {
        let mut buffer = FrameBuffer::new();
        buffer.extend(&(MAX_FRAME_LEN as u32 + 1).to_le_bytes());
        assert_eq!(buffer.next_frame(), Err(FrameError::TooLarge));

        let mut buffer = FrameBuffer::new();
        buffer.extend(&u32::MAX.to_le_bytes());
        assert_eq!(buffer.next_frame(), Err(FrameError::TooLarge));

        let mut buffer = FrameBuffer::new();
        buffer.extend(&4u32.to_le_bytes());
        assert_eq!(buffer.next_frame(), Err(FrameError::TooSmall));

        // The largest allowed frame is accepted once it is complete.
        let mut buffer = FrameBuffer::new();
        buffer.extend(&(MAX_FRAME_LEN as u32).to_le_bytes());
        assert_eq!(buffer.next_frame(), Ok(None));
        buffer.extend(&vec![7; MAX_FRAME_LEN - 1]);
        assert_eq!(buffer.next_frame(), Ok(None));
        buffer.extend(&[7]);
        assert_eq!(
            buffer.next_frame().unwrap().map(<[u8]>::len),
            Some(MAX_FRAME_LEN)
        );
    }
}
