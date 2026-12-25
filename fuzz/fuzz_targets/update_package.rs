//! What a macOS installer package is, as the updater reads it from the
//! package itself (`tsubame_update::package`), once its signature has been
//! checked: the archive's header and table of contents, and the component's
//! `PackageInfo`, each decompressed and read as XML.
//!
//! Properties: reading never panics; what is decompressed has exactly the
//! length asked for; and a package that reads has an identifier and a
//! version, without the `&` of an entity. The parts are fuzzed on their own
//! too, since few changes to a whole package get past zlib's checksum.
#![no_main]

use libfuzzer_sys::fuzz_target;
use std::io::Cursor;
use tsubame_update::package::{self, Identity};

fn holds(read: &Identity) {
    for value in [&read.identifier, &read.version] {
        assert!(!value.is_empty() && !value.contains('&'));
    }
}

fuzz_target!(|bytes: &[u8]| {
    if let Ok(read) = package::identity(&mut Cursor::new(bytes)) {
        holds(&read);
    }
    if let Ok(read) = package::read_package_info(bytes) {
        holds(&read);
    }
    let _ = package::package_info(bytes);
    // The length, then a stream of zlib's.
    if let [low, high, stream @ ..] = bytes {
        let size = usize::from(u16::from_be_bytes([*high, *low]));
        if let Ok(plain) = package::decompress(stream, size) {
            assert!(plain.len() == size, "exactly as long as asked for");
        }
    }
});
