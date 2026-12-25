//! A file whose contents are encrypted for the user: what the engine host
//! writes the input history as on Windows (`docs/user-data.md`,
//! "Encryption").
//!
//! This module is the form of the file and the order of the work, the same
//! code on every system. The cryptography itself is the system's, behind
//! [`Crypto`]: on Windows AES-256-GCM and random numbers from CNG, and
//! DPAPI for the key ([`system`]). There is none of tsubame's own.
//!
//! # The form
//!
//! | Bytes | |
//! | --- | --- |
//! | 8 | [`MAGIC`]. Its first byte is no UTF-8, so a version of tsubame that knows only the text takes the file for a damaged one and sets it aside |
//! | 2 | the version of the form, 1 (little-endian, like the next) |
//! | 2 | the length of the wrapped key, at most [`MAX_WRAPPED_KEY_BYTES`] |
//! | 12 | the nonce |
//! | as said | the key, wrapped by the system for this user |
//! | the rest | the encrypted contents, exactly as long as the contents |
//! | 16 | the authentication tag, over the contents and everything before them |
//!
//! The key is in the file it encrypts: the two cannot be mixed up or lost
//! one without the other, two hosts that share the folder need not agree on
//! a key, and deleting the file deletes its key.
//!
//! **No nonce is used twice with a key**, because no key is used twice:
//! [`seal`] makes a new one, from the system's random numbers, for every
//! file it writes, and forgets it when it returns.
//!
//! # What is erased from memory
//!
//! The key, and each copy of the contents that this module or its callers
//! hold in a [`Secret`], are overwritten when they are dropped. That is as
//! far as it goes. Not erased are copies that others make: Windows' own
//! while it wraps, unwraps and expands a key; the smaller buffers a string
//! leaves behind as it grows (the text of the history is built in one); and
//! whatever the system wrote to its page file or a crash dump. The host
//! also keeps the history itself in memory, unencrypted, while it runs:
//! erasing the copies shortens how long there are several of them, no more.

use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// How a sealed file begins.
pub const MAGIC: [u8; 8] = *b"\x89TSBSEAL";
/// The version of the form this build writes, and the only one it reads.
const VERSION: u16 = 1;
/// The length of a key (AES-256).
pub const KEY_BYTES: usize = 32;
/// The length of a nonce.
pub const NONCE_BYTES: usize = 12;
/// The length of an authentication tag.
pub const TAG_BYTES: usize = 16;
/// The longest wrapped key that is read or written. DPAPI makes about 300
/// bytes of a key.
pub const MAX_WRAPPED_KEY_BYTES: usize = 4096;
/// What comes before the wrapped key.
const FIXED_BYTES: usize = MAGIC.len() + 2 + 2 + NONCE_BYTES;
/// How much longer than its contents a sealed file can be.
pub const MAX_OVERHEAD: usize = FIXED_BYTES + MAX_WRAPPED_KEY_BYTES + TAG_BYTES;

/// Why something could not be encrypted, or a file not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealError {
    /// Not a sealed file, or one that was cut short.
    Malformed,
    /// Of a version of the form that this build does not know.
    UnknownVersion,
    /// The contents are larger than the caller allows.
    TooLarge,
    /// The system gave no random numbers.
    Random,
    /// The system did not wrap the key, or did not unwrap it for this user.
    Key,
    /// The system could not encrypt.
    Encrypt,
    /// The file is not what was written: it was altered, or the key is not
    /// its own.
    Altered,
}

impl SealError {
    /// What went wrong, in a fixed phrase.
    pub fn reason(self) -> &'static str {
        match self {
            SealError::Malformed => "not an encrypted file, or an incomplete one",
            SealError::UnknownVersion => "encrypted in a form this version does not know",
            SealError::TooLarge => "the encrypted file is too large",
            SealError::Random => "the system gave no random numbers",
            SealError::Key => "the system did not give or take the key",
            SealError::Encrypt => "the system could not encrypt",
            SealError::Altered => "the encrypted file was altered",
        }
    }
}

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::error::Error for SealError {}

/// Bytes that are overwritten when they are dropped: a key, or a copy of
/// what is encrypted. On the heap, so that moving one copies nothing.
/// See the module documentation for what this does not reach.
#[derive(PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl Secret {
    /// `len` zeros, to be filled in place.
    pub fn zeroed(len: usize) -> Secret {
        Secret(vec![0; len])
    }
}

impl From<Vec<u8>> for Secret {
    /// Takes the bytes over; there is no second copy.
    fn from(bytes: Vec<u8>) -> Secret {
        Secret(bytes)
    }
}

impl Deref for Secret {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl DerefMut for Secret {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        erase(&mut self.0);
    }
}

/// Its size only.
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secret(<{} bytes>)", self.0.len())
    }
}

/// Overwrites `bytes` with zeros in a way the compiler may not leave out,
/// though nothing reads them again.
#[allow(unsafe_code)]
pub(super) fn erase(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: `byte` is a valid, exclusive reference to a byte.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// The system's cryptography, as [`seal`] and [`unseal`] use it. Shipped
/// code has one implementation, [`system`]'s; tests bring their own to make
/// it fail, or to run where the system has none.
pub trait Crypto: Send + Sync + fmt::Debug {
    /// Fills `out` with random bytes.
    fn random(&self, out: &mut [u8]) -> Result<(), SealError>;
    /// Wraps `key` so that only this user can unwrap it.
    fn wrap(&self, key: &Secret) -> Result<Vec<u8>, SealError>;
    /// What [`Crypto::wrap`] wrapped.
    fn unwrap(&self, wrapped: &[u8]) -> Result<Secret, SealError>;
    /// Encrypts `text` into `out`, which is as long, and returns the tag
    /// over it and `covered`.
    fn encrypt(
        &self,
        key: &Secret,
        nonce: &[u8; NONCE_BYTES],
        covered: &[u8],
        text: &[u8],
        out: &mut [u8],
    ) -> Result<[u8; TAG_BYTES], SealError>;
    /// Decrypts `sealed` into `out`, which is as long, if `tag` is the one
    /// over it and `covered`. `out` holds nothing to be used otherwise.
    fn decrypt(
        &self,
        key: &Secret,
        nonce: &[u8; NONCE_BYTES],
        covered: &[u8],
        sealed: &[u8],
        tag: &[u8; TAG_BYTES],
        out: &mut [u8],
    ) -> Result<(), SealError>;
}

/// What this system encrypts a user's file with. `None` where tsubame does
/// not: everywhere but on Windows (`docs/user-data.md` says why).
pub fn system() -> Option<Arc<dyn Crypto>> {
    #[cfg(windows)]
    return Some(Arc::new(super::cng::Cng));
    #[cfg(not(windows))]
    None
}

/// The parts of a sealed file.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Parts<'a> {
    /// Everything before the encrypted contents, which the tag covers too.
    pub covered: &'a [u8],
    /// The nonce.
    pub nonce: &'a [u8; NONCE_BYTES],
    /// The key, wrapped.
    pub wrapped_key: &'a [u8],
    /// The contents, encrypted.
    pub sealed: &'a [u8],
    /// The tag.
    pub tag: &'a [u8; TAG_BYTES],
}

impl fmt::Debug for Parts<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Parts")
            .field("wrapped_key_bytes", &self.wrapped_key.len())
            .field("sealed_bytes", &self.sealed.len())
            .finish()
    }
}

/// Whether a file that begins with `start` is a sealed one, whole or not.
pub fn is_sealed(start: &[u8]) -> bool {
    start.starts_with(&MAGIC)
}

/// Takes a sealed file apart. Nothing in it is trusted before the tag has
/// been checked: this looks at lengths, and copies and allocates nothing.
pub fn parse(file: &[u8]) -> Result<Parts<'_>, SealError> {
    let rest = file.strip_prefix(&MAGIC).ok_or(SealError::Malformed)?;
    let (version, rest) = rest.split_first_chunk().ok_or(SealError::Malformed)?;
    if u16::from_le_bytes(*version) != VERSION {
        return Err(SealError::UnknownVersion);
    }
    let (key_len, rest) = rest.split_first_chunk().ok_or(SealError::Malformed)?;
    let key_len = usize::from(u16::from_le_bytes(*key_len));
    let (nonce, rest) = rest.split_first_chunk().ok_or(SealError::Malformed)?;
    if key_len == 0 || key_len > MAX_WRAPPED_KEY_BYTES {
        return Err(SealError::Malformed);
    }
    let (wrapped_key, rest) = rest.split_at_checked(key_len).ok_or(SealError::Malformed)?;
    let (sealed, tag) = rest.split_last_chunk().ok_or(SealError::Malformed)?;
    Ok(Parts {
        covered: &file[..FIXED_BYTES + key_len],
        nonce,
        wrapped_key,
        sealed,
        tag,
    })
}

/// `text` as a sealed file, with a key of its own.
///
/// An error leaves nothing to write: there is no falling back to a weaker
/// key, or to none.
pub fn seal(crypto: &dyn Crypto, text: &[u8]) -> Result<Vec<u8>, SealError> {
    let mut key = Secret::zeroed(KEY_BYTES);
    crypto.random(&mut key)?;
    let mut nonce = [0; NONCE_BYTES];
    crypto.random(&mut nonce)?;
    let wrapped = crypto.wrap(&key)?;
    let key_len = match u16::try_from(wrapped.len()) {
        Ok(len) if len > 0 && wrapped.len() <= MAX_WRAPPED_KEY_BYTES => len,
        _ => return Err(SealError::Key),
    };

    let covered = FIXED_BYTES + wrapped.len();
    let mut file = Vec::with_capacity(covered + text.len() + TAG_BYTES);
    file.extend_from_slice(&MAGIC);
    file.extend_from_slice(&VERSION.to_le_bytes());
    file.extend_from_slice(&key_len.to_le_bytes());
    file.extend_from_slice(&nonce);
    file.extend_from_slice(&wrapped);
    file.resize(covered + text.len(), 0);
    let (head, out) = file.split_at_mut(covered);
    let tag = crypto.encrypt(&key, &nonce, head, text, out)?;
    file.extend_from_slice(&tag);
    Ok(file)
}

/// The contents of a sealed file, if they are at most `max_bytes` and the
/// file is whole, unaltered and this user's. The length is known, and
/// checked, before anything is decrypted.
pub fn unseal(crypto: &dyn Crypto, file: &[u8], max_bytes: usize) -> Result<Secret, SealError> {
    let parts = parse(file)?;
    if parts.sealed.len() > max_bytes {
        return Err(SealError::TooLarge);
    }
    let key = crypto.unwrap(parts.wrapped_key)?;
    if key.len() != KEY_BYTES {
        return Err(SealError::Key);
    }
    let mut text = Secret::zeroed(parts.sealed.len());
    crypto.decrypt(
        &key,
        parts.nonce,
        parts.covered,
        parts.sealed,
        parts.tag,
        &mut text,
    )?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a dropped [`Secret`] does to its bytes. (That it is done on
    /// drop cannot be looked at: the memory is no longer ours by then.)
    #[test]
    fn erasing_leaves_zeros() {
        let mut bytes = "打った文".as_bytes().to_vec();
        erase(&mut bytes);
        assert!(bytes.iter().all(|&b| b == 0));
        assert_eq!(bytes.len(), "打った文".len());
        erase(&mut []);
    }

    #[test]
    fn a_secret_prints_its_size_only() {
        let printed = format!("{:?}", Secret::from(b"himitsu".to_vec()));
        assert_eq!(printed, "Secret(<7 bytes>)");
    }
}
