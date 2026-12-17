//! The statement naming the CI key (`tsubame_update::statement`): the
//! file the updater reads, after its signature checks, when a manifest is
//! signed by a key that is not compiled in.
//!
//! Properties: reading never panics; a statement that reads is written
//! back by `render` to text that reads as the same statement; and the
//! whole check of a CI-signed manifest, with the bytes as the statement
//! (with stand-in arithmetic that accepts every signature, so that the
//! fuzzer reaches the reader and every rule after it), never panics,
//! remembers a serial only from a statement that reads and is not older
//! than the lowest, and accepts the manifest only for a statement that
//! names the key that signed it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_update::keys::{self, PublicKey, Role, Trusted};
use tsubame_update::sshsig::{self, Crypto, Signature, armor, encode_blob};
use tsubame_update::statement::{self, Refused};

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

/// A stand-in CI key: an RSA 4096 key that is not compiled in.
fn ci_key() -> Vec<u8> {
    let mut modulus = vec![0x00; 513];
    modulus[1] = 0xc5;
    modulus[512] = 0x01;
    let mut blob = Vec::new();
    for part in [&b"ssh-rsa"[..], &[1, 0, 1], &modulus] {
        blob.extend_from_slice(&(part.len() as u32).to_be_bytes());
        blob.extend_from_slice(part);
    }
    blob
}

fn signed(key: &[u8], namespace: &str) -> Vec<u8> {
    armor(&encode_blob(&Signature {
        public_key: key.to_vec(),
        namespace: namespace.as_bytes().to_vec(),
        reserved: Vec::new(),
        hash_algorithm: b"sha512".to_vec(),
        signature_algorithm: b"rsa-sha2-512".to_vec(),
        signature: vec![0; 512],
    }))
    .into_bytes()
}

const LOWEST: u64 = 2;

fuzz_target!(|bytes: &[u8]| {
    let read = statement::parse(bytes);
    if let Ok(read) = &read {
        let text = statement::render(read);
        assert!(statement::parse(text.as_bytes()).as_ref() == Ok(read), "a statement reads back");
    }
    let trusted = Trusted::compiled();
    let ci = ci_key();
    assert!(keys::parse_blob(&ci).is_ok() && trusted.role_of(&ci).is_none());
    let manifest_signature = signed(&ci, sshsig::NAMESPACE);
    let statement_signature = signed(&trusted.signing.blob, statement::NAMESPACE);
    let (checked, remember) = statement::verify_manifest(
        &manifest_signature,
        b"{}",
        Some((bytes, &statement_signature)),
        &trusted,
        LOWEST,
        &AcceptsAll,
    );
    if bytes.len() as u64 > tsubame_update::STATEMENT_LIMIT {
        assert!(checked.is_err() && remember.is_none(), "too long to be read");
        return;
    }
    let fresh = read.as_ref().ok().filter(|r| r.serial >= LOWEST);
    assert!(remember == fresh.map(|r| r.serial), "a serial only from a statement not older");
    let named = keys::fingerprint(&AcceptsAll.sha256(&ci));
    match checked {
        Ok(role) => {
            assert!(role == Role::Ci);
            assert!(fresh.is_some_and(|r| r.key == named), "only the key the statement names");
        }
        Err(Refused::NoCiKey) => assert!(fresh.is_some_and(|r| r.key.is_empty())),
        Err(Refused::OtherKey) => {
            assert!(fresh.is_some_and(|r| !r.key.is_empty() && r.key != named));
        }
        Err(_) => assert!(fresh.is_none()),
    }
});
