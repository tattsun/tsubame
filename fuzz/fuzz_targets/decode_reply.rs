//! The frontend's decoder: what a host, or anything pretending to be one,
//! can make an application parse. Same properties as `decode_request`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_ipc::proto::FRAME_HEADER_LEN;
use tsubame_ipc::proto::codec::{decode_reply, encode_reply};

fuzz_target!(|body: &[u8]| {
    if let Ok((seq, reply)) = decode_reply(body) {
        let mut frame = Vec::new();
        encode_reply(seq, &reply, &mut frame).expect("a decoded reply encodes");
        assert_eq!(&frame[FRAME_HEADER_LEN..], body);
        let _ = format!("{reply:?}");
    }
});
