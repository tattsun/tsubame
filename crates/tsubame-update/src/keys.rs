//! The keys that sign manifests, compiled in, and OpenSSH's encoding of
//! an RSA public key.
//!
//! Two keys, both RSA 4096 (docs/updater.md, "Authenticity"): the signing
//! key, also called the main key, and the spare, which is meant for a
//! change of keys. Their fingerprints are OpenSSH's (`ssh-keygen -l`),
//! checked against these lines by the tests. A third key, the CI key that
//! signs the manifests of routine releases in the release workflow, is
//! not compiled in: a statement signed by one of the two names it
//! ([`crate::statement`]).

#![forbid(unsafe_code)]

use std::fmt;

/// The signing key, the main one (fingerprint [`SIGNING_FINGERPRINT`]).
pub const SIGNING: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAACAQDGtrOCF0B653TXaNicjIYdkcp3u5OCv7FjgDvLklHqlUQdjcJ5JyrhU4xoB4FxcUCBf+Iua3172YRdI7AXrGfD1gltSXFmZ/YRLnp28ZT4+uAWRV+qCm6OEhXd+jEmaKoQGOZGjEdUQ7eCenWke9cQSbvyxnOAtGES0i4Sh5eMFodpCtAyqsciKbo3WQmVzgyTMSV2L6sOKNWDIzf9/9RcfwLtAjXOpvDOU03joW/vVJULZ9A5av0w4tNyISZOIw7DzbTXQ1m224vDSHzTppbJggg1yaveXopisU/u4nR0oDn0SA4L5FkMJT8DHrVCWQ+1d9Qr1cmzZRJJVc3XKcyZkWk5t+0PQHVB8JyUQGq3mOnhtc8JMd1dt/1YyDcCO6KgBKazQUYVyVUHgOpCrm8rt1aIgqdO7mnxY8caYKKDhzOrp2MxqTb8GFxKNgNr7J5nz+7LGl9cKbbXvDFHayyN3aZg1RYyeLtSO4d+SJ87+Ghy5sNZpILE+pcD/686y1mMNypp5+Xu9AzJc+yJ9ioHHsF1LktD792GNZFf+4soCsszZGWPrfD0CzBYRrjhAHB12P5xKOQ1yb5zqu/VvjfUeeaRjBhd6pgRAREwGC/9FfgBKXPWbjUg5Aekbv/1lkCJODG/sZXqN5O9rJYa0orNO2bKxThB4RsPmGQj+4wfiQ== tsubame-update";
pub const SIGNING_FINGERPRINT: &str = "SHA256:xWlOaXBk+4ZoxdlQeIsyRh2lU/XtdaZo87K3N4vY78I";

/// The spare key (fingerprint [`SPARE_FINGERPRINT`]).
pub const SPARE: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAACAQDbpW0Gl0Pa6a6CwD/sSes30myQLSfnGEFBdqWuzDPLHCqDGpOZR1mdZ8wjuGh+XjWD9Boye2nNc9m444fZjgtqwCe/0WNusjMX/mYCrNuFzJCD2/Y3CVrjr+P/Yqn5wqYF8ahRkYHhNn3dXW9+z8zfABFLpQPyyLLkMJTkUvf4XC3+E8k+sPxKLkJteyeSTUor8A5QedLWjZirQkEyCvPrLH4thrKedxDiRZqcflDZCiI77RUAjeRyl11C1kQ0mZGWzj6W/idEjVJvOLh3f8s58KTcAEhaz62n+qXb0JfqhCJHRvJLH4+vbTbIhbvfqnKF5th52idIwRymZqd5d8EUiHxM/NfO1mvLH8R0Y0bWj77XZTgjXEPaXEiG955y9qjlwnJbxVvgs7NwXphSb0jCY8FarLo7lHUbuEojADAFYqXuatSJ2pWDDyT0+hBo+hkTSXzDvfu6s4Tkeo6+2JQuGHghZ/8NPGstw4vKJaisMMWggrtKvhH46PESwKVLNViUeZ1j8gFHF0zyE8ZimnoshbAe6a6TgtF95+5YaluclTvRWGRwdYtq4NA3Aunho4h6ptZXn/Bgo5WB07ljPYiJU+EBR/4VRxYtwJmGpZCwwADB5Bz/RonCTqK+QdqOuUsXTtWuvvrReG3b9wICC2FJHF/9quJYNTSuLk4t3yD47w== tsubame-update";
pub const SPARE_FINGERPRINT: &str = "SHA256:2bsOnSEZBv0cKLwokN+elbFmilPMbbXwcfTIXdFZQBg";

/// The size of every key the updater trusts, in bits.
pub const BITS: usize = 4096;

/// The lowest serial of a statement naming the CI key that this updater
/// accepts: the serial of the statement in the repository when it was
/// built (`packaging/update/ci-key.json`, checked by the tests), so that
/// a new installation never takes an older one. 0 while there is none.
pub const CI_KEY_SERIAL_FLOOR: u64 = 1;

/// Which key signed: one of the two compiled in, or the CI key a
/// statement by one of them names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Signing,
    Spare,
    Ci,
}

/// An RSA public key: OpenSSH's encoding of it (`blob`), and its exponent
/// and modulus, big-endian, without leading zero bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct PublicKey {
    pub blob: Vec<u8>,
    pub exponent: Vec<u8>,
    pub modulus: Vec<u8>,
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey(RSA, {} bits)", self.modulus.len() * 8)
    }
}

/// A key or signature that is not what the updater accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Malformed(pub &'static str);

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Reads SSH's wire encoding (RFC 4251): big-endian lengths, strings
/// prefixed by their length.
#[derive(Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes }
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8], Malformed> {
        if self.bytes.len() < count {
            return Err(Malformed("ends too early"));
        }
        let (head, rest) = self.bytes.split_at(count);
        self.bytes = rest;
        Ok(head)
    }

    pub fn u32(&mut self) -> Result<u32, Malformed> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn string(&mut self) -> Result<&'a [u8], Malformed> {
        let length = self.u32()? as usize;
        self.take(length)
    }

    /// A positive multiple-precision integer, without its leading zero.
    pub fn positive_mpint(&mut self) -> Result<&'a [u8], Malformed> {
        let bytes = self.string()?;
        match bytes {
            [] => Err(Malformed("a number is zero")),
            [first, ..] if first & 0x80 != 0 => Err(Malformed("a number is negative")),
            [0, second, ..] if second & 0x80 != 0 => Ok(&bytes[1..]),
            [0, ..] => Err(Malformed("a number has a needless leading zero")),
            _ => Ok(bytes),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

/// Reads OpenSSH's encoding of a public key: RSA, of [`BITS`] bits, with
/// an odd exponent of at most four bytes.
pub fn parse_blob(blob: &[u8]) -> Result<PublicKey, Malformed> {
    let mut reader = Reader::new(blob);
    if reader.string()? != b"ssh-rsa" {
        return Err(Malformed("not an RSA key"));
    }
    let exponent = reader.positive_mpint()?;
    let modulus = reader.positive_mpint()?;
    if !reader.is_empty() {
        return Err(Malformed("bytes after the key"));
    }
    if modulus.len() * 8 != BITS || modulus[0] & 0x80 == 0 {
        return Err(Malformed("not a 4096-bit key"));
    }
    if exponent.len() > 4 || exponent[exponent.len() - 1] & 1 == 0 || exponent == [1] {
        return Err(Malformed("not a usual RSA exponent"));
    }
    Ok(PublicKey {
        blob: blob.to_vec(),
        exponent: exponent.to_vec(),
        modulus: modulus.to_vec(),
    })
}

/// Reads a line as `ssh-keygen` writes a public key:
/// `ssh-rsa <base64> [comment]`.
pub fn parse_line(line: &str) -> Result<PublicKey, Malformed> {
    let mut fields = line.split_ascii_whitespace();
    if fields.next() != Some("ssh-rsa") {
        return Err(Malformed("not an RSA key"));
    }
    let blob = fields
        .next()
        .and_then(crate::base64::decode)
        .ok_or(Malformed("the key is not base64"))?;
    parse_blob(&blob)
}

/// The two keys this updater trusts, with their fingerprints.
#[derive(Debug, Clone)]
pub struct Trusted {
    pub signing: PublicKey,
    pub spare: PublicKey,
    pub signing_fingerprint: String,
    pub spare_fingerprint: String,
}

impl Trusted {
    /// The keys compiled in.
    pub fn compiled() -> Trusted {
        Trusted {
            signing: parse_line(SIGNING).expect("the signing key compiled in is a key"),
            spare: parse_line(SPARE).expect("the spare key compiled in is a key"),
            signing_fingerprint: SIGNING_FINGERPRINT.to_string(),
            spare_fingerprint: SPARE_FINGERPRINT.to_string(),
        }
    }

    /// Which key this is, if it is one of the two (compared as OpenSSH
    /// encodes them, byte for byte).
    pub fn role_of(&self, blob: &[u8]) -> Option<(Role, &PublicKey)> {
        if blob == self.signing.blob.as_slice() {
            Some((Role::Signing, &self.signing))
        } else if blob == self.spare.blob.as_slice() {
            Some((Role::Spare, &self.spare))
        } else {
            None
        }
    }
}

/// PKCS #1's encoding of an RSA public key (DER: a SEQUENCE of the
/// modulus and the exponent as INTEGERs), as Apple's Security framework
/// takes it (`SecKeyCreateWithData`; the Mac's updater, `crate::mac`).
pub fn rsa_public_key_der(key: &PublicKey) -> Vec<u8> {
    fn length(count: usize, out: &mut Vec<u8>) {
        if count < 0x80 {
            out.push(count as u8);
        } else {
            let bytes: Vec<u8> = count
                .to_be_bytes()
                .into_iter()
                .skip_while(|b| *b == 0)
                .collect();
            out.push(0x80 | bytes.len() as u8);
            out.extend_from_slice(&bytes);
        }
    }
    fn integer(value: &[u8], out: &mut Vec<u8>) {
        // Positive: a leading zero byte when the first bit is set.
        let pad = value.first().is_some_and(|b| b & 0x80 != 0);
        out.push(0x02);
        length(value.len() + usize::from(pad), out);
        if pad {
            out.push(0);
        }
        out.extend_from_slice(value);
    }
    let mut body = Vec::new();
    integer(&key.modulus, &mut body);
    integer(&key.exponent, &mut body);
    let mut out = vec![0x30];
    length(body.len(), &mut out);
    out.extend_from_slice(&body);
    out
}

/// OpenSSH's fingerprint of a key, given the SHA-256 of its blob.
pub fn fingerprint(sha256_of_blob: &[u8; 32]) -> String {
    format!("SHA256:{}", crate::base64::encode_unpadded(sha256_of_blob))
}

/// Whether text has the form of an OpenSSH SHA-256 fingerprint.
pub fn is_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:").is_some_and(|rest| {
        rest.len() == 43
            && rest
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compiled_keys_are_two_different_4096_bit_rsa_keys() {
        let trusted = Trusted::compiled();
        assert_eq!(trusted.signing.modulus.len(), 512);
        assert_eq!(trusted.spare.modulus.len(), 512);
        assert_eq!(trusted.signing.exponent, [1, 0, 1]);
        assert_ne!(trusted.signing.blob, trusted.spare.blob);
        assert!(is_fingerprint(SIGNING_FINGERPRINT));
        assert!(is_fingerprint(SPARE_FINGERPRINT));
        assert_eq!(
            trusted.role_of(&trusted.spare.blob).map(|(role, _)| role),
            Some(Role::Spare)
        );
        assert!(trusted.role_of(b"ssh-rsa").is_none());
    }

    #[test]
    fn refuses_other_keys() {
        // An Ed25519 key's line.
        assert!(parse_line("ssh-ed25519 AAAA x").is_err());
        // A 2048-bit RSA key (made for this test).
        let mut blob = Vec::new();
        for part in [&b"ssh-rsa"[..], &[1, 0, 1], &[0x80; 256]] {
            let mut field = part.to_vec();
            if field[0] & 0x80 != 0 {
                field.insert(0, 0);
            }
            blob.extend_from_slice(&(field.len() as u32).to_be_bytes());
            blob.extend_from_slice(&field);
        }
        assert_eq!(parse_blob(&blob), Err(Malformed("not a 4096-bit key")));
        let good = Trusted::compiled().signing.blob;
        let mut longer = good.clone();
        longer.push(0);
        assert_eq!(parse_blob(&longer), Err(Malformed("bytes after the key")));
        assert_eq!(
            parse_blob(&good[..good.len() - 1]),
            Err(Malformed("ends too early"))
        );
    }
}
