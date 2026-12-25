//! The host's decoder for what the inference process sends: the one place
//! where bytes from the least trusted process of all, the one that runs
//! the model, are parsed by a process that holds the user's data. Same
//! properties as `wire_request`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_neural::wire::{FRAME_HEADER_LEN, decode_reply, encode_reply};

fuzz_target!(|body: &[u8]| {
    if let Ok((id, reply)) = decode_reply(body) {
        let mut frame = Vec::new();
        encode_reply(id, &reply, &mut frame).expect("a decoded reply encodes");
        assert_eq!(&frame[FRAME_HEADER_LEN..], body);
        let _ = format!("{reply:?}");
    }
});
