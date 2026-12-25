//! Windows' cryptography for [`super::sealed`]: random numbers and
//! AES-256-GCM from CNG (`bcrypt.dll`), and DPAPI (`crypt32.dll`), which
//! wraps a key with one that Windows keeps for the user's account.
//!
//! Every `unsafe` block in this file is a call into the Windows API; each
//! says what makes it sound.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_AES_GCM_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO,
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION, BCRYPT_KEY_HANDLE,
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptDecrypt, BCryptDestroyKey, BCryptEncrypt,
    BCryptGenRandom, BCryptGenerateSymmetricKey, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
    CryptProtectData, CryptUnprotectData,
};

use super::sealed::{Crypto, KEY_BYTES, NONCE_BYTES, SealError, Secret, TAG_BYTES, erase};

/// Windows' cryptography.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cng;

/// An AES key of CNG's, destroyed when dropped.
struct AesKey(BCRYPT_KEY_HANDLE);

impl AesKey {
    fn new(key: &Secret) -> Option<AesKey> {
        if key.len() != KEY_BYTES {
            return None;
        }
        let mut handle: BCRYPT_KEY_HANDLE = null_mut();
        // SAFETY: the algorithm is one of CNG's constant handles, which
        // need not be opened or closed; `handle` is valid for writes; CNG
        // allocates the key object itself when given none; `key` is valid
        // for the length passed and only read.
        let status = unsafe {
            BCryptGenerateSymmetricKey(
                BCRYPT_AES_GCM_ALG_HANDLE,
                &raw mut handle,
                null_mut(),
                0,
                key.as_ptr(),
                KEY_BYTES as u32,
                0,
            )
        };
        (status == 0).then_some(AesKey(handle))
    }
}

impl Drop for AesKey {
    fn drop(&mut self) {
        // SAFETY: made by BCryptGenerateSymmetricKey, destroyed once.
        unsafe { BCryptDestroyKey(self.0) };
    }
}

/// What CNG is told about a message besides its text. The pointers are to
/// `nonce`, `covered` and `tag`, which must outlive the result's use; CNG
/// reads the first two whatever the type of its fields says, and writes
/// `tag` only when it encrypts.
fn mode(
    nonce: &[u8; NONCE_BYTES],
    covered: &[u8],
    tag: *mut u8,
) -> Option<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO> {
    Some(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: nonce.as_ptr().cast_mut(),
        cbNonce: NONCE_BYTES as u32,
        pbAuthData: covered.as_ptr().cast_mut(),
        cbAuthData: u32::try_from(covered.len()).ok()?,
        pbTag: tag,
        cbTag: TAG_BYTES as u32,
        ..Default::default()
    })
}

/// A buffer that DPAPI allocated, freed when dropped. One that holds an
/// unwrapped key is erased first.
struct Allocated {
    blob: CRYPT_INTEGER_BLOB,
    secret: bool,
}

impl Allocated {
    fn bytes(&mut self) -> &mut [u8] {
        if self.blob.pbData.is_null() {
            return &mut [];
        }
        // SAFETY: DPAPI set the pointer and the length together, to a
        // buffer it allocated for this caller, which lives until the drop
        // below and which nothing else knows of.
        unsafe { std::slice::from_raw_parts_mut(self.blob.pbData, self.blob.cbData as usize) }
    }
}

impl Drop for Allocated {
    fn drop(&mut self) {
        if self.secret {
            erase(self.bytes());
        }
        // SAFETY: allocated by DPAPI, to be freed with LocalFree, once; null
        // (nothing was allocated) is allowed.
        unsafe { LocalFree(self.blob.pbData.cast()) };
    }
}

/// `bytes` as DPAPI takes its input, which it only reads.
fn input(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB, SealError> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| SealError::Key)?,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

impl Crypto for Cng {
    fn random(&self, out: &mut [u8]) -> Result<(), SealError> {
        let len = u32::try_from(out.len()).map_err(|_| SealError::Random)?;
        // SAFETY: `out` is valid for writes of its length. With this flag
        // no algorithm handle is given: the system's preferred generator.
        let status = unsafe {
            BCryptGenRandom(
                null_mut(),
                out.as_mut_ptr(),
                len,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(SealError::Random)
        }
    }

    /// For the user's account, not for the machine
    /// (`CRYPTPROTECT_LOCAL_MACHINE` is not set), and never with a dialog.
    fn wrap(&self, key: &Secret) -> Result<Vec<u8>, SealError> {
        let data = input(key)?;
        let mut out = Allocated {
            blob: CRYPT_INTEGER_BLOB::default(),
            secret: false,
        };
        // SAFETY: `data` describes `key`, alive and only read; the optional
        // arguments are null; `out.blob` is valid for writes, and what the
        // call allocates for it is freed by `Allocated`.
        let ok = unsafe {
            CryptProtectData(
                &raw const data,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out.blob,
            )
        };
        if ok == 0 {
            return Err(SealError::Key);
        }
        Ok(out.bytes().to_vec())
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Secret, SealError> {
        let data = input(wrapped)?;
        let mut out = Allocated {
            blob: CRYPT_INTEGER_BLOB::default(),
            secret: true,
        };
        // SAFETY: as in `wrap`; no description is asked for.
        let ok = unsafe {
            CryptUnprotectData(
                &raw const data,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out.blob,
            )
        };
        if ok == 0 {
            return Err(SealError::Key);
        }
        Ok(Secret::from(out.bytes().to_vec()))
    }

    fn encrypt(
        &self,
        key: &Secret,
        nonce: &[u8; NONCE_BYTES],
        covered: &[u8],
        text: &[u8],
        out: &mut [u8],
    ) -> Result<[u8; TAG_BYTES], SealError> {
        let len = u32::try_from(text.len()).map_err(|_| SealError::TooLarge)?;
        if out.len() != text.len() {
            return Err(SealError::Encrypt);
        }
        let key = AesKey::new(key).ok_or(SealError::Encrypt)?;
        let mut tag = [0u8; TAG_BYTES];
        let info = mode(nonce, covered, tag.as_mut_ptr()).ok_or(SealError::Encrypt)?;
        let mut written = 0;
        // SAFETY: `key` is a live AES-GCM key; `text` and `out` are valid
        // for the length passed for each; `info` is what the GCM mode takes
        // for its padding argument, and points to `nonce`, `covered` and
        // `tag`, all alive, the last writable; GCM in one call takes no
        // initialization vector besides the nonce.
        let status = unsafe {
            BCryptEncrypt(
                key.0,
                text.as_ptr(),
                len,
                (&raw const info).cast(),
                null_mut(),
                0,
                out.as_mut_ptr(),
                len,
                &raw mut written,
                0,
            )
        };
        if status == 0 && written == len {
            Ok(tag)
        } else {
            Err(SealError::Encrypt)
        }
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
        let len = u32::try_from(sealed.len()).map_err(|_| SealError::TooLarge)?;
        if out.len() != sealed.len() {
            return Err(SealError::Altered);
        }
        let key = AesKey::new(key).ok_or(SealError::Key)?;
        // A copy, because the field is a pointer to mutable bytes.
        let mut tag = *tag;
        let info = mode(nonce, covered, tag.as_mut_ptr()).ok_or(SealError::Altered)?;
        let mut written = 0;
        // SAFETY: as in `encrypt`; decrypting reads the tag and compares.
        let status = unsafe {
            BCryptDecrypt(
                key.0,
                sealed.as_ptr(),
                len,
                (&raw const info).cast(),
                null_mut(),
                0,
                out.as_mut_ptr(),
                len,
                &raw mut written,
                0,
            )
        };
        if status == 0 && written == len {
            Ok(())
        } else {
            Err(SealError::Altered)
        }
    }
}
