//! The inference process's decoder: what a host can make it parse.
//!
//! Properties: no panic; what decodes encodes again to the same bytes; and
//! printing a message for debugging never fails (it prints sizes, not
//! text).
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_neural::wire::{FRAME_HEADER_LEN, decode_request, encode_request};

fuzz_target!(|body: &[u8]| {
    if let Ok((id, request)) = decode_request(body) {
        let mut frame = Vec::new();
        encode_request(id, &request, &mut frame).expect("a decoded request encodes");
        assert_eq!(&frame[FRAME_HEADER_LEN..], body);
        let _ = format!("{request:?}");
    }
});
