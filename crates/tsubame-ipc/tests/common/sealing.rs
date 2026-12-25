//! What the tests of encrypted files encrypt with, in this crate and in
//! the engine host's (which takes this file by its path): Windows' own
//! cryptography on Windows, so that what is tested there is what ships, and
//! a stand-in elsewhere, so that the rest of the code is tested on every
//! system. And a wrapper that makes either fail.
//!
//! **The stand-in protects nothing.** It has the shape of the real thing (a
//! wrong key, a changed byte or a changed length is noticed) and is in no
//! program: only test code can name it.
#![allow(dead_code)]

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, DefaultHasher, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tsubame_ipc::store::sealed::{
    self, Crypto, KEY_BYTES, NONCE_BYTES, SealError, Secret, TAG_BYTES,
};

/// What this system encrypts with, or the stand-in where it has nothing.
pub fn crypto() -> Arc<dyn Crypto> {
    sealed::system().unwrap_or_else(|| Arc::new(StandIn { user: 0 }))
}

/// The text in a file of [`crypto`]'s, or the file itself where it is not
/// encrypted.
pub fn text_of(file: &[u8]) -> Result<Vec<u8>, SealError> {
    if !sealed::is_sealed(file) {
        return Ok(file.to_vec());
    }
    Ok(sealed::unseal(&*crypto(), file, file.len())?.to_vec())
}

/// A history file with these (reading, text) pairs, in plain text as
/// version 0.5.2 writes it (`docs/user-data.md`, "Damaged files").
pub fn plain_history<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let mut text = String::from("#tsubame-history\t1\n#clock\t9\n");
    let mut count = 0;
    for (reading, written) in pairs {
        text += &format!("{reading}\t{written}\t1000\t9\n");
        count += 1;
    }
    let sum = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |sum, byte| {
        (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    text + &format!("#end\t{count}\t{sum:016x}\n")
}

/// The stand-in for the cryptography of the user numbered `user`: another
/// user does not unwrap this one's keys.
#[derive(Debug, Clone, Copy)]
pub struct StandIn {
    pub user: u8,
}

fn hash(parts: &[&[u8]]) -> u64 {
    // With fixed keys, unlike a map's.
    let mut hasher = DefaultHasher::new();
    for part in parts {
        hasher.write_usize(part.len());
        hasher.write(part);
    }
    hasher.finish()
}

fn tag(key: &[u8], nonce: &[u8], covered: &[u8], sealed: &[u8]) -> [u8; TAG_BYTES] {
    let mut tag = [0; TAG_BYTES];
    for (half, bytes) in tag.chunks_mut(8).enumerate() {
        let sum = hash(&[&[half as u8], key, nonce, covered, sealed]);
        bytes.copy_from_slice(&sum.to_le_bytes());
    }
    tag
}

fn mix(key: &[u8], nonce: &[u8], from: &[u8], to: &mut [u8]) {
    for (block, (from, to)) in from.chunks(8).zip(to.chunks_mut(8)).enumerate() {
        let pad = hash(&[key, nonce, &block.to_le_bytes()]).to_le_bytes();
        for ((from, to), pad) in from.iter().zip(to).zip(pad) {
            *to = from ^ pad;
        }
    }
}

impl Crypto for StandIn {
    fn random(&self, out: &mut [u8]) -> Result<(), SealError> {
        for chunk in out.chunks_mut(8) {
            // A new hasher has new random keys.
            let random = RandomState::new().hash_one(0u8).to_le_bytes();
            chunk.copy_from_slice(&random[..chunk.len()]);
        }
        Ok(())
    }

    fn wrap(&self, key: &Secret) -> Result<Vec<u8>, SealError> {
        let mut wrapped = vec![0; key.len()];
        mix(&[self.user], b"wrap", key, &mut wrapped);
        wrapped.extend_from_slice(&hash(&[&[self.user], &key[..]]).to_le_bytes());
        Ok(wrapped)
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Secret, SealError> {
        let (wrapped, sum) = wrapped.split_last_chunk::<8>().ok_or(SealError::Key)?;
        let mut key = Secret::zeroed(wrapped.len());
        mix(&[self.user], b"wrap", wrapped, &mut key);
        if key.len() != KEY_BYTES || hash(&[&[self.user], &key[..]]).to_le_bytes() != *sum {
            return Err(SealError::Key);
        }
        Ok(key)
    }

    fn encrypt(
        &self,
        key: &Secret,
        nonce: &[u8; NONCE_BYTES],
        covered: &[u8],
        text: &[u8],
        out: &mut [u8],
    ) -> Result<[u8; TAG_BYTES], SealError> {
        mix(key, nonce, text, out);
        Ok(tag(key, nonce, covered, out))
    }

    fn decrypt(
        &self,
        key: &Secret,
        nonce: &[u8; NONCE_BYTES],
        covered: &[u8],
        sealed: &[u8],
        expected: &[u8; TAG_BYTES],
        out: &mut [u8],
    ) -> Result<(), SealError> {
        if tag(key, nonce, covered, sealed) != *expected {
            return Err(SealError::Altered);
        }
        mix(key, nonce, sealed, out);
        Ok(())
    }
}

/// Which call of [`Faulty`] fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Random,
    Wrap,
    Unwrap,
    Encrypt,
    /// Encrypts, but something else than it was given.
    EncryptWrongly,
}

/// [`crypto`], with a call that fails while a test wants it to, and a count
/// of the files that were begun.
#[derive(Debug)]
pub struct Faulty {
    inner: Arc<dyn Crypto>,
    fault: Mutex<Option<Fault>>,
    begun: AtomicUsize,
}

impl Faulty {
    pub fn new(fault: Option<Fault>) -> Arc<Faulty> {
        Arc::new(Faulty {
            inner: crypto(),
            fault: Mutex::new(fault),
            begun: AtomicUsize::new(0),
        })
    }

    pub fn set(&self, fault: Option<Fault>) {
        *self.fault.lock().unwrap() = fault;
    }

    /// How many files were begun: each asks for a key first.
    pub fn begun(&self) -> usize {
        self.begun.load(Ordering::SeqCst)
    }

    fn has(&self, fault: Fault) -> bool {
        *self.fault.lock().unwrap() == Some(fault)
    }
}

impl Crypto for Faulty {
    fn random(&self, out: &mut [u8]) -> Result<(), SealError> {
        if out.len() == KEY_BYTES {
            self.begun.fetch_add(1, Ordering::SeqCst);
        }
        if self.has(Fault::Random) {
            return Err(SealError::Random);
        }
        self.inner.random(out)
    }

    fn wrap(&self, key: &Secret) -> Result<Vec<u8>, SealError> {
        if self.has(Fault::Wrap) {
            return Err(SealError::Key);
        }
        self.inner.wrap(key)
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Secret, SealError> {
        if self.has(Fault::Unwrap) {
            return Err(SealError::Key);
        }
        self.inner.unwrap(wrapped)
    }

    fn encrypt(
        &self,
        key: &Secret,
        nonce: &[u8; NONCE_BYTES],
        covered: &[u8],
        text: &[u8],
        out: &mut [u8],
    ) -> Result<[u8; TAG_BYTES], SealError> {
        if self.has(Fault::Encrypt) {
            return Err(SealError::Encrypt);
        }
        if self.has(Fault::EncryptWrongly) {
            let other = vec![b'x'; text.len()];
            return self.inner.encrypt(key, nonce, covered, &other, out);
        }
        self.inner.encrypt(key, nonce, covered, text, out)
    }

    fn decrypt(
        &self,
        key: &Secret,
        nonce: &[u8; NONCE_BYTES],
        covered: &[u8],
        sealed: &[u8],
        tag: &[u8; TAG_BYTES],
        out: &mut [u8],
    ) -> Result<(), SealError> {
        self.inner.decrypt(key, nonce, covered, sealed, tag, out)
    }
}
