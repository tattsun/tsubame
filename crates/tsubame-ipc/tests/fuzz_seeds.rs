//! The seed inputs of the fuzz targets (`fuzz/seeds`) must stay valid: a
//! seed that no longer decodes after a protocol change would silently stop
//! helping the fuzzer.

use std::path::{Path, PathBuf};

use tsubame_ipc::proto::codec::{decode_reply, decode_request};
use tsubame_ipc::proto::frame::FrameBuffer;
use tsubame_ipc::store::sealed::parse;

fn seeds(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/seeds")
        .join(target);
    let mut seeds: Vec<(PathBuf, Vec<u8>)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    seeds.sort();
    assert!(!seeds.is_empty(), "no seeds in {}", dir.display());
    seeds
}

#[test]
fn every_seed_is_a_valid_input() {
    let requests = seeds("decode_request");
    for (path, body) in &requests {
        decode_request(body).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
    }
    let replies = seeds("decode_reply");
    for (path, body) in &replies {
        decode_reply(body).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
    }

    // A `frames` seed is: a count, that many cut sizes, then a stream.
    for (path, data) in seeds("frames") {
        let stream = &data[1 + usize::from(data[0])..];
        let mut framer = FrameBuffer::new();
        framer.extend(stream);
        let mut frames = 0;
        while let Some(body) = framer.next_frame().unwrap() {
            assert!(
                decode_request(body).is_ok() || decode_reply(body).is_ok(),
                "{}: frame {frames} does not decode",
                path.display()
            );
            frames += 1;
        }
        assert_eq!(frames, requests.len() + replies.len(), "{}", path.display());
        assert!(!framer.has_partial_frame(), "{}", path.display());
    }

    for (path, file) in seeds("sealed_file") {
        parse(&file).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
    }

    // A `sandboxed_session` seed is a stream of request frames.
    for (path, stream) in seeds("sandboxed_session") {
        let mut framer = FrameBuffer::new();
        framer.extend(&stream);
        let mut frames = 0;
        while let Some(body) = framer.next_frame().unwrap() {
            decode_request(body)
                .unwrap_or_else(|e| panic!("{}: frame {frames}: {e:?}", path.display()));
            frames += 1;
        }
        assert!(frames > 0, "{}", path.display());
        assert!(!framer.has_partial_frame(), "{}", path.display());
    }
}
