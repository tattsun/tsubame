//! OpenSSH's file signatures (`ssh-keygen -Y sign`, the format of
//! PROTOCOL.sshsig): reading one, and checking it over a message.
//!
//! Only this is accepted: an RSA key the updater trusts (one of the two
//! compiled in, or the CI key a statement names), the namespace
//! `tsubame-update` for the Windows manifest ([`MACOS_NAMESPACE`] for the
//! macOS one, `tsubame-update-key` for a statement, [`crate::statement`]),
//! the hash `sha512`, the signature algorithm `rsa-sha2-512`. The RSA
//! arithmetic is the system's (Windows' CNG, Apple's Security framework,
//! through [`Crypto`]); this module only reads bytes and puts together
//! what was signed, and is fuzzed (fuzz/fuzz_targets/update_signature.rs).

#![forbid(unsafe_code)]

use crate::keys::{Malformed, PublicKey, Reader, Role, Trusted};
use std::fmt;

/// The namespace of the Windows manifest's signature (`ssh-keygen -Y sign
/// -n`).
pub const NAMESPACE: &str = "tsubame-update";

/// The namespace of the macOS manifest's signature
/// ([`crate::manifest::Platform::Macos`]): a Windows manifest's signature
/// is never taken for the Mac's, nor the Mac's for a Windows one.
pub const MACOS_NAMESPACE: &str = "tsubame-update-macos";

const MAGIC: &[u8; 6] = b"SSHSIG";
const BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
const END: &str = "-----END SSH SIGNATURE-----";

/// A signature as read, before anything is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// The signer's public key, as OpenSSH encodes it.
    pub public_key: Vec<u8>,
    pub namespace: Vec<u8>,
    pub reserved: Vec<u8>,
    pub hash_algorithm: Vec<u8>,
    pub signature_algorithm: Vec<u8>,
    /// The RSA signature itself.
    pub signature: Vec<u8>,
}

/// The armoured text `ssh-keygen -Y sign` writes: the base64 of the blob
/// between two marker lines.
pub fn parse_armored(text: &[u8]) -> Result<Signature, Malformed> {
    let text = std::str::from_utf8(text).map_err(|_| Malformed("the signature is not text"))?;
    let mut lines = text.lines().map(str::trim_end);
    if lines.next() != Some(BEGIN) {
        return Err(Malformed("the signature does not start as OpenSSH's"));
    }
    let mut body = String::new();
    let mut ended = false;
    for line in lines.by_ref() {
        if line == END {
            ended = true;
            break;
        }
        if line.len() > 76 {
            return Err(Malformed("a line of the signature is too long"));
        }
        body.push_str(line);
    }
    if !ended || lines.any(|line| !line.is_empty()) {
        return Err(Malformed("the signature does not end as OpenSSH's"));
    }
    let blob = crate::base64::decode(&body).ok_or(Malformed("the signature is not base64"))?;
    parse_blob(&blob)
}

/// The blob: magic, version 1, the public key, the namespace, a reserved
/// field, the hash algorithm, and the signature (its algorithm and bytes).
pub fn parse_blob(blob: &[u8]) -> Result<Signature, Malformed> {
    let mut reader = Reader::new(blob);
    if reader.take(MAGIC.len())? != MAGIC {
        return Err(Malformed("not an OpenSSH signature"));
    }
    if reader.u32()? != 1 {
        return Err(Malformed("not version 1 of OpenSSH's signatures"));
    }
    let public_key = reader.string()?.to_vec();
    let namespace = reader.string()?.to_vec();
    let reserved = reader.string()?.to_vec();
    let hash_algorithm = reader.string()?.to_vec();
    let encoded = reader.string()?;
    if !reader.is_empty() {
        return Err(Malformed("bytes after the signature"));
    }
    let mut inner = Reader::new(encoded);
    let signature_algorithm = inner.string()?.to_vec();
    let signature = inner.string()?.to_vec();
    if !inner.is_empty() {
        return Err(Malformed("bytes after the signature's value"));
    }
    Ok(Signature {
        public_key,
        namespace,
        reserved,
        hash_algorithm,
        signature_algorithm,
        signature,
    })
}

/// What OpenSSH signs for a file signature: magic, namespace, reserved
/// field, hash algorithm and the message's hash.
pub fn signed_data(
    namespace: &[u8],
    reserved: &[u8],
    hash_algorithm: &[u8],
    message_hash: &[u8],
) -> Vec<u8> {
    let mut data = MAGIC.to_vec();
    for field in [namespace, reserved, hash_algorithm, message_hash] {
        data.extend_from_slice(&(field.len() as u32).to_be_bytes());
        data.extend_from_slice(field);
    }
    data
}

/// The cryptography the checks need: the system's in the program,
/// something simpler in tests of the rules around it.
pub trait Crypto {
    fn sha256(&self, data: &[u8]) -> [u8; 32];
    fn sha512(&self, data: &[u8]) -> [u8; 64];
    /// Whether `signature` is an RSA PKCS #1 v1.5 signature with SHA-512 by
    /// `key` of data whose SHA-512 is `hash`.
    fn verify_rsa_sha512(&self, key: &PublicKey, hash: &[u8; 64], signature: &[u8]) -> bool;
}

/// Why a signature was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Malformed(Malformed),
    TooLong,
    UnknownKey,
    WrongNamespace,
    WrongHash,
    WrongAlgorithm,
    WrongLength,
    Invalid,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Malformed(why) => write!(f, "the signature cannot be read ({why})"),
            Refused::TooLong => f.write_str("the file or its signature is longer than allowed"),
            Refused::UnknownKey => f.write_str("signed by a key this updater does not trust"),
            Refused::WrongNamespace => {
                f.write_str("signed for another use than this file's (its namespace)")
            }
            Refused::WrongHash => f.write_str("the signature's hash is not SHA-512"),
            Refused::WrongAlgorithm => f.write_str("the signature's algorithm is not rsa-sha2-512"),
            Refused::WrongLength => f.write_str("the signature's length is not the key's"),
            Refused::Invalid => f.write_str("the signature does not match the manifest"),
        }
    }
}

/// Checks `signature` (the armoured text) over a manifest, `message` (its
/// exact bytes): which of the two keys compiled in signed it, or why it is
/// refused. A manifest signed by the CI key is checked by
/// [`crate::statement::verify_manifest`].
pub fn verify(
    signature: &[u8],
    message: &[u8],
    trusted: &Trusted,
    crypto: &dyn Crypto,
) -> Result<Role, Refused> {
    verify_in(
        NAMESPACE,
        crate::MANIFEST_LIMIT,
        signature,
        message,
        trusted,
        crypto,
    )
}

/// As [`verify`], for a message of at most `limit` bytes signed in
/// `namespace` by one of the two keys compiled in.
pub fn verify_in(
    namespace: &str,
    limit: u64,
    signature: &[u8],
    message: &[u8],
    trusted: &Trusted,
    crypto: &dyn Crypto,
) -> Result<Role, Refused> {
    let parsed = read(signature, message, limit)?;
    let (role, key) = trusted
        .role_of(&parsed.public_key)
        .ok_or(Refused::UnknownKey)?;
    check(&parsed, message, namespace, key, crypto)?;
    Ok(role)
}

/// Checks `signature` over a manifest, `message`, by `key`, a key that is
/// not compiled in: the CI key, once a statement has named it.
pub fn verify_by_key(
    signature: &[u8],
    message: &[u8],
    key: &PublicKey,
    crypto: &dyn Crypto,
) -> Result<(), Refused> {
    verify_by_key_in(NAMESPACE, signature, message, key, crypto)
}

/// As [`verify_by_key`], for a manifest signed in `namespace`.
pub fn verify_by_key_in(
    namespace: &str,
    signature: &[u8],
    message: &[u8],
    key: &PublicKey,
    crypto: &dyn Crypto,
) -> Result<(), Refused> {
    let parsed = read(signature, message, crate::MANIFEST_LIMIT)?;
    if parsed.public_key != key.blob {
        return Err(Refused::UnknownKey);
    }
    check(&parsed, message, namespace, key, crypto)
}

/// The key that made a signature, as OpenSSH encodes it, if the signature
/// can be read at all (nothing is checked).
pub fn signer(signature: &[u8]) -> Option<Vec<u8>> {
    if signature.len() as u64 > crate::SIGNATURE_LIMIT {
        return None;
    }
    parse_armored(signature).ok().map(|s| s.public_key)
}

/// Both within their limits, and the signature read.
fn read(signature: &[u8], message: &[u8], limit: u64) -> Result<Signature, Refused> {
    if signature.len() as u64 > crate::SIGNATURE_LIMIT || message.len() as u64 > limit {
        return Err(Refused::TooLong);
    }
    parse_armored(signature).map_err(Refused::Malformed)
}

/// Everything about a signature by `key` but who made it.
fn check(
    parsed: &Signature,
    message: &[u8],
    namespace: &str,
    key: &PublicKey,
    crypto: &dyn Crypto,
) -> Result<(), Refused> {
    if parsed.namespace != namespace.as_bytes() {
        return Err(Refused::WrongNamespace);
    }
    if parsed.hash_algorithm != b"sha512" {
        return Err(Refused::WrongHash);
    }
    if parsed.signature_algorithm != b"rsa-sha2-512" {
        return Err(Refused::WrongAlgorithm);
    }
    if parsed.signature.len() != key.modulus.len() {
        return Err(Refused::WrongLength);
    }
    let message_hash = crypto.sha512(message);
    let data = signed_data(
        &parsed.namespace,
        &parsed.reserved,
        &parsed.hash_algorithm,
        &message_hash,
    );
    let data_hash = crypto.sha512(&data);
    if crypto.verify_rsa_sha512(key, &data_hash, &parsed.signature) {
        Ok(())
    } else {
        Err(Refused::Invalid)
    }
}

/// Writes a blob as `ssh-keygen` armours it (for tests and tools).
pub fn armor(blob: &[u8]) -> String {
    let coded = crate::base64::encode(blob);
    let mut text = String::from(BEGIN);
    text.push('\n');
    for chunk in coded.as_bytes().chunks(70) {
        text.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        text.push('\n');
    }
    text.push_str(END);
    text.push('\n');
    text
}

/// Puts a signature's fields together as a blob (for tests and tools).
pub fn encode_blob(signature: &Signature) -> Vec<u8> {
    let mut inner = Vec::new();
    for field in [&signature.signature_algorithm, &signature.signature] {
        inner.extend_from_slice(&(field.len() as u32).to_be_bytes());
        inner.extend_from_slice(field);
    }
    let mut blob = MAGIC.to_vec();
    blob.extend_from_slice(&1u32.to_be_bytes());
    for field in [
        &signature.public_key,
        &signature.namespace,
        &signature.reserved,
        &signature.hash_algorithm,
        &inner,
    ] {
        blob.extend_from_slice(&(field.len() as u32).to_be_bytes());
        blob.extend_from_slice(field);
    }
    blob
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// "Signatures" that are the hash itself: enough to test everything
    /// around the RSA arithmetic, which is the system's (tested on Windows
    /// and macOS with keys `ssh-keygen` makes in the test:
    /// tests/signatures.rs).
    pub struct Fake;
    impl Crypto for Fake {
        fn sha256(&self, data: &[u8]) -> [u8; 32] {
            let mut out = [0u8; 32];
            for (i, b) in data.iter().enumerate() {
                out[i % 32] = out[i % 32].wrapping_mul(31).wrapping_add(*b);
            }
            out
        }
        fn sha512(&self, data: &[u8]) -> [u8; 64] {
            let mut out = [0u8; 64];
            for (i, b) in data.iter().enumerate() {
                out[i % 64] = out[i % 64].wrapping_mul(31).wrapping_add(*b ^ (i as u8));
            }
            out
        }
        fn verify_rsa_sha512(&self, _key: &PublicKey, hash: &[u8; 64], signature: &[u8]) -> bool {
            signature.len() == 512
                && signature[..64] == hash[..]
                && signature[64..].iter().all(|&b| b == 0)
        }
    }

    fn signed(message: &[u8], key: &PublicKey, change: impl Fn(&mut Signature)) -> Vec<u8> {
        let mut signature = Signature {
            public_key: key.blob.clone(),
            namespace: NAMESPACE.as_bytes().to_vec(),
            reserved: Vec::new(),
            hash_algorithm: b"sha512".to_vec(),
            signature_algorithm: b"rsa-sha2-512".to_vec(),
            signature: vec![0; 512],
        };
        change(&mut signature);
        let hash = Fake.sha512(&signed_data(
            &signature.namespace,
            &signature.reserved,
            &signature.hash_algorithm,
            &Fake.sha512(message),
        ));
        if signature.signature.len() == 512 {
            signature.signature[..64].copy_from_slice(&hash);
        }
        armor(&encode_blob(&signature)).into_bytes()
    }

    #[test]
    fn accepts_either_trusted_key_and_says_which() {
        let trusted = Trusted::compiled();
        let message = b"{\"format\": 1}\n";
        assert_eq!(
            verify(
                &signed(message, &trusted.signing, |_| ()),
                message,
                &trusted,
                &Fake
            ),
            Ok(Role::Signing)
        );
        assert_eq!(
            verify(
                &signed(message, &trusted.spare, |_| ()),
                message,
                &trusted,
                &Fake
            ),
            Ok(Role::Spare)
        );
    }

    #[test]
    fn refuses_everything_else() {
        let trusted = Trusted::compiled();
        let message = b"{\"format\": 1}\n";
        let key = &trusted.signing;
        let cases: Vec<(Vec<u8>, Refused)> = vec![
            (
                signed(message, key, |s| s.namespace = b"git".to_vec()),
                Refused::WrongNamespace,
            ),
            (
                signed(message, key, |s| s.hash_algorithm = b"sha256".to_vec()),
                Refused::WrongHash,
            ),
            (
                signed(message, key, |s| {
                    s.signature_algorithm = b"ssh-rsa".to_vec()
                }),
                Refused::WrongAlgorithm,
            ),
            (
                signed(message, key, |s| {
                    s.signature_algorithm = b"rsa-sha2-256".to_vec()
                }),
                Refused::WrongAlgorithm,
            ),
            (
                signed(message, key, |s| s.signature = vec![0; 511]),
                Refused::WrongLength,
            ),
            (
                signed(message, key, |s| s.public_key[30] ^= 1),
                Refused::UnknownKey,
            ),
        ];
        for (signature, why) in cases {
            assert_eq!(verify(&signature, message, &trusted, &Fake), Err(why));
        }
        // Another message, or a byte more.
        let signature = signed(message, key, |_| ());
        assert_eq!(
            verify(&signature, b"{\"format\": 2}\n", &trusted, &Fake),
            Err(Refused::Invalid)
        );
        assert_eq!(
            verify(&signature, b"{\"format\": 1}\n\n", &trusted, &Fake),
            Err(Refused::Invalid)
        );
        // Too long to be read at all.
        let long = vec![b' '; crate::MANIFEST_LIMIT as usize + 1];
        assert_eq!(
            verify(&signature, &long, &trusted, &Fake),
            Err(Refused::TooLong)
        );
    }

    #[test]
    fn reads_only_the_armoured_form() {
        let trusted = Trusted::compiled();
        let message = b"m";
        let good = String::from_utf8(signed(message, &trusted.signing, |_| ())).unwrap();
        assert!(verify(good.as_bytes(), message, &trusted, &Fake).is_ok());
        // Windows line ends are fine; anything around the markers is not.
        let crlf = good.replace('\n', "\r\n");
        assert!(verify(crlf.as_bytes(), message, &trusted, &Fake).is_ok());
        for bad in [
            format!("x{good}"),
            format!("{good}trailing"),
            good.replacen("-----END SSH SIGNATURE-----", "", 1),
            good.replacen("SIGNATURE-----\n", "SIGNATURE-----\n!", 1),
        ] {
            assert!(
                matches!(
                    verify(bad.as_bytes(), message, &trusted, &Fake),
                    Err(Refused::Malformed(_))
                ),
                "{bad}"
            );
        }
        assert!(parse_blob(b"SSHSIG\0\0\0\x02").is_err());
    }
}
