//! Windows' cryptography (CNG, `bcrypt.dll`): SHA-256, SHA-512 and RSA
//! signatures. No cryptographic code of tsubame's own.

use crate::keys::PublicKey;
use crate::sshsig::Crypto;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_KEY_HANDLE, BCRYPT_PAD_PKCS1,
    BCRYPT_PKCS1_PADDING_INFO, BCRYPT_RSA_ALGORITHM, BCRYPT_RSAPUBLIC_BLOB, BCRYPT_RSAPUBLIC_MAGIC,
    BCRYPT_SHA256_ALGORITHM, BCRYPT_SHA512_ALGORITHM, BCryptCloseAlgorithmProvider,
    BCryptCreateHash, BCryptDestroyHash, BCryptDestroyKey, BCryptFinishHash, BCryptHashData,
    BCryptImportKeyPair, BCryptOpenAlgorithmProvider, BCryptVerifySignature,
};
use windows_sys::core::PCWSTR;

/// An algorithm provider, closed when dropped.
struct Provider(BCRYPT_ALG_HANDLE);

impl Provider {
    fn open(algorithm: PCWSTR) -> Option<Provider> {
        let mut handle: BCRYPT_ALG_HANDLE = null_mut();
        // SAFETY: the algorithm's name is a constant, NUL-terminated.
        let status = unsafe { BCryptOpenAlgorithmProvider(&mut handle, algorithm, null(), 0) };
        (status == 0).then_some(Provider(handle))
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        // SAFETY: opened by BCryptOpenAlgorithmProvider, closed once.
        unsafe { BCryptCloseAlgorithmProvider(self.0, 0) };
    }
}

/// A hash being computed, in pieces (an installer is hashed as it
/// arrives).
pub struct Hasher {
    // Declared first: dropped before the provider it was made from.
    hash: BCRYPT_HASH_HANDLE,
    _provider: Provider,
    length: usize,
}

impl Hasher {
    fn new(algorithm: PCWSTR, length: usize) -> Hasher {
        let provider = Provider::open(algorithm).expect("Windows has SHA-256 and SHA-512");
        let mut hash: BCRYPT_HASH_HANDLE = null_mut();
        // SAFETY: a provider opened above; CNG allocates the hash object
        // itself when given none.
        let status =
            unsafe { BCryptCreateHash(provider.0, &mut hash, null_mut(), 0, null(), 0, 0) };
        assert_eq!(status, 0, "BCryptCreateHash");
        Hasher {
            hash,
            _provider: provider,
            length,
        }
    }

    pub fn sha256() -> Hasher {
        Hasher::new(BCRYPT_SHA256_ALGORITHM, 32)
    }

    pub fn sha512() -> Hasher {
        Hasher::new(BCRYPT_SHA512_ALGORITHM, 64)
    }

    pub fn update(&mut self, data: &[u8]) {
        for chunk in data.chunks(1 << 30) {
            // SAFETY: a live hash object; the chunk is valid for its length.
            let status =
                unsafe { BCryptHashData(self.hash, chunk.as_ptr(), chunk.len() as u32, 0) };
            assert_eq!(status, 0, "BCryptHashData");
        }
    }

    pub fn finish(self) -> Vec<u8> {
        let mut out = vec![0u8; self.length];
        // SAFETY: the buffer has the hash's length.
        let status = unsafe { BCryptFinishHash(self.hash, out.as_mut_ptr(), out.len() as u32, 0) };
        assert_eq!(status, 0, "BCryptFinishHash");
        out
    }
}

impl std::fmt::Debug for Hasher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Hasher({} bytes)", self.length)
    }
}

impl Drop for Hasher {
    fn drop(&mut self) {
        // SAFETY: created by BCryptCreateHash, destroyed once.
        unsafe { BCryptDestroyHash(self.hash) };
    }
}

/// CNG as the checks' cryptography.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cng;

impl Crypto for Cng {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        let mut hasher = Hasher::sha256();
        hasher.update(data);
        hasher.finish().try_into().expect("32 bytes")
    }

    fn sha512(&self, data: &[u8]) -> [u8; 64] {
        let mut hasher = Hasher::sha512();
        hasher.update(data);
        hasher.finish().try_into().expect("64 bytes")
    }

    fn verify_rsa_sha512(&self, key: &PublicKey, hash: &[u8; 64], signature: &[u8]) -> bool {
        let Some(provider) = Provider::open(BCRYPT_RSA_ALGORITHM) else {
            return false;
        };
        // BCRYPT_RSAKEY_BLOB, then the exponent and the modulus, big-endian.
        let mut blob = Vec::with_capacity(24 + key.exponent.len() + key.modulus.len());
        for field in [
            BCRYPT_RSAPUBLIC_MAGIC,
            (key.modulus.len() * 8) as u32,
            key.exponent.len() as u32,
            key.modulus.len() as u32,
            0,
            0,
        ] {
            blob.extend_from_slice(&field.to_le_bytes());
        }
        blob.extend_from_slice(&key.exponent);
        blob.extend_from_slice(&key.modulus);
        let mut handle: BCRYPT_KEY_HANDLE = null_mut();
        // SAFETY: a public-key blob of the documented layout and length.
        let status = unsafe {
            BCryptImportKeyPair(
                provider.0,
                null_mut(),
                BCRYPT_RSAPUBLIC_BLOB,
                &mut handle,
                blob.as_ptr(),
                blob.len() as u32,
                0,
            )
        };
        if status != 0 {
            return false;
        }
        let padding = BCRYPT_PKCS1_PADDING_INFO {
            pszAlgId: BCRYPT_SHA512_ALGORITHM,
        };
        // SAFETY: a key imported above; the hash and signature buffers are
        // valid for their lengths; PKCS #1 v1.5 padding naming SHA-512.
        let status = unsafe {
            BCryptVerifySignature(
                handle,
                &padding as *const BCRYPT_PKCS1_PADDING_INFO as *const c_void,
                hash.as_ptr(),
                hash.len() as u32,
                signature.as_ptr(),
                signature.len() as u32,
                BCRYPT_PAD_PKCS1,
            )
        };
        // SAFETY: imported above, destroyed once.
        unsafe { BCryptDestroyKey(handle) };
        status == 0
    }
}
