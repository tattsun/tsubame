//! The frame splitter of the pipe between the host and its inference
//! process, fed a byte stream in arbitrary pieces, with both decoders
//! behind it.
//!
//! Properties: no panic; every frame handed out is within the format's
//! bounds; and how the stream was cut into reads makes no difference to
//! the frames that come out of it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_neural::wire::{Frames, MAX_FRAME_LEN, MIN_FRAME_LEN, decode_reply, decode_request};

/// Splits `stream` into frames, feeding it in pieces whose sizes are taken
/// from `cuts`. Returns the frames and whether the stream ended in an error.
fn split(stream: &[u8], cuts: &[u8]) -> (Vec<Vec<u8>>, bool) {
    let mut framer = Frames::new();
    let mut frames = Vec::new();
    let mut rest = stream;
    let mut cut = 0;
    loop {
        loop {
            match framer.next() {
                Ok(Some(body)) => {
                    assert!((MIN_FRAME_LEN..=MAX_FRAME_LEN).contains(&body.len()));
                    let _ = decode_request(body);
                    let _ = decode_reply(body);
                    frames.push(body.to_vec());
                }
                Ok(None) => break,
                Err(_) => return (frames, true),
            }
        }
        if rest.is_empty() {
            return (frames, false);
        }
        // Without cuts, everything at once; otherwise 1 to 256 bytes.
        let size = match cuts.get(cut) {
            Some(&n) => (usize::from(n) + 1).min(rest.len()),
            None => rest.len(),
        };
        cut += 1;
        let (piece, tail) = rest.split_at(size);
        framer.extend(piece);
        rest = tail;
    }
}

fuzz_target!(|data: &[u8]| {
    // The first byte says how many of the following bytes are cut sizes.
    let Some((&count, data)) = data.split_first() else {
        return;
    };
    let count = usize::from(count).min(data.len());
    let (cuts, stream) = data.split_at(count);
    let in_pieces = split(stream, cuts);
    let at_once = split(stream, &[]);
    assert_eq!(in_pieces, at_once);
});
