//! The manifest's signature as the updater downloads it: OpenSSH's armoured
//! file signature (`tsubame_update::sshsig`), read before anything about it
//! is known.
//!
//! Properties: reading never panics; a signature that reads writes back,
//! blob and armour, to a signature that reads the same; and checking one
//! against the compiled-in keys (with stand-in arithmetic that accepts
//! everything, so that the fuzzer reaches every rule before it) never
//! panics and never accepts a key other than the two.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_update::keys::{PublicKey, Trusted};
use tsubame_update::sshsig::{Crypto, armor, encode_blob, parse_armored, parse_blob, verify};

struct AcceptsAll;

impl Crypto for AcceptsAll {
    fn sha256(&self, _data: &[u8]) -> [u8; 32] {
        [0; 32]
    }
    fn sha512(&self, _data: &[u8]) -> [u8; 64] {
        [0; 64]
    }
    fn verify_rsa_sha512(&self, _key: &PublicKey, _hash: &[u8; 64], _signature: &[u8]) -> bool {
        true
    }
}

fuzz_target!(|bytes: &[u8]| {
    let trusted = Trusted::compiled();
    if let Ok(role) = verify(bytes, b"{}", &trusted, &AcceptsAll) {
        let signature = parse_armored(bytes).expect("what is accepted reads");
        assert!(trusted.role_of(&signature.public_key).map(|(r, _)| r) == Some(role));
    }
    for signature in [parse_armored(bytes), parse_blob(bytes)].into_iter().flatten() {
        let blob = encode_blob(&signature);
        assert!(parse_blob(&blob).as_ref() == Ok(&signature), "a blob reads back");
        let text = armor(&blob);
        assert!(parse_armored(text.as_bytes()).as_ref() == Ok(&signature), "armour reads back");
    }
});
