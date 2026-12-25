//! The host's decoder: what a frontend, or anything pretending to be one,
//! can make the host parse.
//!
//! Properties: decoding never panics and never allocates beyond the
//! protocol's limits (the fuzzer's memory limit catches that); whatever
//! decodes can be encoded again, to exactly the bytes it came from. The
//! second property means there is one encoding per message, so nothing can
//! hide in a frame that two implementations would read differently.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_ipc::proto::FRAME_HEADER_LEN;
use tsubame_ipc::proto::codec::{decode_request, encode_request};

fuzz_target!(|body: &[u8]| {
    if let Ok((seq, request)) = decode_request(body) {
        let mut frame = Vec::new();
        encode_request(seq, &request, &mut frame).expect("a decoded request encodes");
        assert_eq!(&frame[FRAME_HEADER_LEN..], body);
        // The redacted form must be printable for any content.
        let _ = format!("{request:?}");
    }
});
