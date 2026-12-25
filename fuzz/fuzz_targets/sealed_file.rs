//! The form of an encrypted file (`tsubame_ipc::store::sealed`): what the
//! engine host reads from the data folder on Windows before any of it has
//! been authenticated. Taking it apart must not panic, must account for
//! every byte, and must hold the contents to the caller's limit before
//! anything is unwrapped or decrypted; and putting the parts together again
//! gives the same file.
//!
//! The system's cryptography is not what is fuzzed: it is replaced by one
//! that gives back what the file holds.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_ipc::store::sealed::{
    Crypto, KEY_BYTES, MAGIC, MAX_OVERHEAD, MAX_WRAPPED_KEY_BYTES, NONCE_BYTES, SealError, Secret,
    TAG_BYTES, parse, seal, unseal,
};

const LIMIT: usize = 4096;

/// "Encrypts" to the file the parts are of.
#[derive(Debug)]
struct Replay {
    nonce: [u8; NONCE_BYTES],
    wrapped_key: Vec<u8>,
    tag: [u8; TAG_BYTES],
}

impl Crypto for Replay {
    fn random(&self, out: &mut [u8]) -> Result<(), SealError> {
        if out.len() == NONCE_BYTES {
            out.copy_from_slice(&self.nonce);
        }
        Ok(())
    }

    fn wrap(&self, _: &Secret) -> Result<Vec<u8>, SealError> {
        Ok(self.wrapped_key.clone())
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Secret, SealError> {
        assert_eq!(wrapped, self.wrapped_key);
        Ok(Secret::zeroed(KEY_BYTES))
    }

    fn encrypt(
        &self,
        _: &Secret,
        nonce: &[u8; NONCE_BYTES],
        _: &[u8],
        text: &[u8],
        out: &mut [u8],
    ) -> Result<[u8; TAG_BYTES], SealError> {
        assert_eq!(*nonce, self.nonce);
        out.copy_from_slice(text);
        Ok(self.tag)
    }

    fn decrypt(
        &self,
        _: &Secret,
        nonce: &[u8; NONCE_BYTES],
        _: &[u8],
        sealed: &[u8],
        tag: &[u8; TAG_BYTES],
        out: &mut [u8],
    ) -> Result<(), SealError> {
        assert_eq!((nonce, tag), (&self.nonce, &self.tag));
        assert!(sealed.len() <= LIMIT, "decrypted beyond the limit");
        out.copy_from_slice(sealed);
        Ok(())
    }
}

fuzz_target!(|file: &[u8]| {
    let Ok(parts) = parse(file) else {
        return;
    };
    assert!(file.starts_with(&MAGIC));
    assert_eq!([parts.covered, parts.sealed, parts.tag].concat(), file);
    assert!(parts.covered.ends_with(parts.wrapped_key));
    assert!((1..=MAX_WRAPPED_KEY_BYTES).contains(&parts.wrapped_key.len()));
    assert!(file.len() <= parts.sealed.len() + MAX_OVERHEAD);

    let crypto = Replay {
        nonce: *parts.nonce,
        wrapped_key: parts.wrapped_key.to_vec(),
        tag: *parts.tag,
    };
    match unseal(&crypto, file, LIMIT) {
        Ok(text) => assert_eq!(&text[..], parts.sealed),
        Err(error) => {
            assert_eq!(error, SealError::TooLarge);
            assert!(parts.sealed.len() > LIMIT);
        }
    }
    assert_eq!(seal(&crypto, parts.sealed).unwrap(), file);
});
