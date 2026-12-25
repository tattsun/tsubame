//! The statement that names the CI key (docs/updater.md, "The CI key"):
//! `tsubame-update-key.json` in a release, with its signature
//! `tsubame-update-key.json.sig`, by the main key or the spare, in a
//! namespace of its own, `tsubame-update-key`, so that no manifest
//! signature can pass for a statement nor a statement's for a manifest.
//! Made and signed by hand (scripts/sign-ci-key.ps1); read only after its
//! signature has checked:
//!
//! ```json
//! {
//!   "format": 1,
//!   "product": "tsubame",
//!   "purpose": "update-ci-key",
//!   "serial": 1,
//!   "key": "SHA256:...",
//!   "made": 1797500000
//! }
//! ```
//!
//! `serial` grows with every statement. The updater refuses one below the
//! highest it has seen, or below the one it was built with
//! ([`crate::keys::CI_KEY_SERIAL_FLOOR`]), so a newer statement revokes
//! the key an older one named. `key` is the CI key's fingerprint
//! (OpenSSH's, SHA-256); empty, it names none. `made` is when it was made
//! (seconds since 1970), for people. Members not named here are ignored.
//!
//! The CI key signs the manifests of routine releases in the release
//! workflow. The statement is fetched whoever signed the manifest, and its
//! serial is remembered. (On Windows only beside a manifest that has a
//! signature; on the Mac first of all.) A manifest that the CI key signs
//! may not change keys ([`crate::decide`]).

#![forbid(unsafe_code)]

use crate::json::{self, Value};
use crate::keys::{self, Role, Trusted};
use crate::manifest::Platform;
use crate::sshsig::{self, Crypto};
use std::fmt;

/// The namespace statements are signed in (`ssh-keygen -Y sign -n`).
pub const NAMESPACE: &str = "tsubame-update-key";
/// What a statement is for: the only purpose there is.
pub const PURPOSE: &str = "update-ci-key";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub serial: u64,
    /// The CI key's fingerprint (`SHA256:...`); empty: no CI key.
    pub key: String,
    pub made: u64,
}

/// Why a statement cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    Json(json::Error),
    Field(&'static str),
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Invalid::Json(error) => write!(f, "the statement is not JSON ({error})"),
            Invalid::Field(name) => write!(f, "the statement's {name} is missing or wrong"),
        }
    }
}

fn string<'a>(value: &'a Value, name: &'static str) -> Result<&'a str, Invalid> {
    match value.get(name) {
        Some(Value::String(text)) => Ok(text),
        _ => Err(Invalid::Field(name)),
    }
}

fn integer(value: &Value, name: &'static str) -> Result<u64, Invalid> {
    match value.get(name) {
        Some(Value::Integer(number)) => Ok(*number),
        _ => Err(Invalid::Field(name)),
    }
}

/// Reads a statement whose signature has been checked.
pub fn parse(bytes: &[u8]) -> Result<Statement, Invalid> {
    let value = json::parse(bytes).map_err(Invalid::Json)?;
    if !matches!(value, Value::Object(_)) {
        return Err(Invalid::Field("top level"));
    }
    if integer(&value, "format")? != 1 {
        return Err(Invalid::Field("format"));
    }
    if string(&value, "product")? != "tsubame" {
        return Err(Invalid::Field("product"));
    }
    if string(&value, "purpose")? != PURPOSE {
        return Err(Invalid::Field("purpose"));
    }
    let serial = integer(&value, "serial")?;
    if serial == 0 {
        return Err(Invalid::Field("serial"));
    }
    let key = string(&value, "key")?;
    if !key.is_empty() && !keys::is_fingerprint(key) {
        return Err(Invalid::Field("key"));
    }
    let made = integer(&value, "made")?;
    Ok(Statement {
        serial,
        key: key.to_string(),
        made,
    })
}

/// Writes a statement as `scripts/sign-ci-key.ps1` does (for tests and
/// tools): the bytes that are signed.
pub fn render(statement: &Statement) -> String {
    format!(
        "{{\n  \"format\": 1,\n  \"product\": \"tsubame\",\n  \"purpose\": \"{PURPOSE}\",\n  \"serial\": {},\n  \"key\": \"{}\",\n  \"made\": {}\n}}\n",
        statement.serial, statement.key, statement.made
    )
}

/// Why a manifest's signature was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The manifest's own signature: by a key compiled in, or by the CI key
    /// the statement names.
    Signature(sshsig::Refused),
    /// Signed by a key that is not compiled in, and the release has no
    /// statement to name it.
    NoStatement,
    /// The statement's own signature.
    StatementSignature(sshsig::Refused),
    /// The statement cannot be read, though its signature checked.
    Statement(Invalid),
    /// A statement older than one seen before, or than the one built in.
    OlderStatement { lowest: u64, offered: u64 },
    /// The statement names no CI key.
    NoCiKey,
    /// The manifest is signed by a key that is not the one the statement
    /// names (an earlier CI key, revoked by this statement).
    OtherKey,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Signature(why) => write!(f, "{why}"),
            Refused::NoStatement => f.write_str(
                "signed by a key this updater does not trust, and the release has no statement naming a CI key",
            ),
            Refused::StatementSignature(why) => {
                write!(f, "the statement naming the CI key is refused: {why}")
            }
            Refused::Statement(why) => write!(f, "{why}"),
            Refused::OlderStatement { lowest, offered } => write!(
                f,
                "the statement naming the CI key is older (number {offered}) than one seen before ({lowest})"
            ),
            Refused::NoCiKey => f.write_str(
                "the statement names no CI key, so no manifest signed by one is accepted",
            ),
            Refused::OtherKey => {
                f.write_str("signed by a key that is not the CI key the statement names")
            }
        }
    }
}

/// The lowest serial accepted: the higher of the one remembered and the
/// one built in ([`crate::keys::CI_KEY_SERIAL_FLOOR`]).
pub fn lowest(remembered: Option<u64>) -> u64 {
    remembered.unwrap_or(0).max(keys::CI_KEY_SERIAL_FLOOR)
}

/// Checks a statement's signature, by one of the two keys compiled in,
/// then reads it, and refuses it below `lowest`.
pub fn verify_statement(
    bytes: &[u8],
    signature: &[u8],
    trusted: &Trusted,
    lowest: u64,
    crypto: &dyn Crypto,
) -> Result<Statement, Refused> {
    sshsig::verify_in(
        NAMESPACE,
        crate::STATEMENT_LIMIT,
        signature,
        bytes,
        trusted,
        crypto,
    )
    .map_err(Refused::StatementSignature)?;
    let read = parse(bytes).map_err(Refused::Statement)?;
    if read.serial < lowest {
        return Err(Refused::OlderStatement {
            lowest,
            offered: read.serial,
        });
    }
    Ok(read)
}

/// Checks a manifest's signature over its exact bytes: by one of the two
/// keys compiled in, or by the CI key that `statement` (its bytes and its
/// signature) names. `lowest` is the lowest serial accepted ([`lowest`]).
///
/// Returns which key signed, or why it is refused, and the statement's
/// serial to remember, whenever the statement was signed by one of the two
/// keys and is not older: also when the manifest is then refused, so that a
/// statement that revokes a key is remembered by the first run that sees
/// it, and also beside a manifest signed by a key compiled in, which needs
/// no statement. A revoking statement thus takes effect with the first
/// check that sees it, whoever signed the manifest (docs/updater.md, "The
/// CI key"). Beside such a manifest, a statement that is older or signed
/// otherwise is ignored: the manifest does not depend on it.
pub fn verify_manifest(
    signature: &[u8],
    manifest: &[u8],
    statement: Option<(&[u8], &[u8])>,
    trusted: &Trusted,
    lowest: u64,
    crypto: &dyn Crypto,
) -> (Result<Role, Refused>, Option<u64>) {
    verify_manifest_on(
        Platform::Windows,
        signature,
        manifest,
        statement,
        trusted,
        lowest,
        crypto,
    )
}

/// As [`verify_manifest`], for the manifest of `platform`, whose
/// signature must be in that platform's namespace
/// ([`Platform::namespace`]). The statement is the same for both.
pub fn verify_manifest_on(
    platform: Platform,
    signature: &[u8],
    manifest: &[u8],
    statement: Option<(&[u8], &[u8])>,
    trusted: &Trusted,
    lowest: u64,
    crypto: &dyn Crypto,
) -> (Result<Role, Refused>, Option<u64>) {
    let namespace = platform.namespace();
    let Some(blob) = sshsig::signer(signature).filter(|blob| trusted.role_of(blob).is_none())
    else {
        let checked = sshsig::verify_in(
            namespace,
            crate::MANIFEST_LIMIT,
            signature,
            manifest,
            trusted,
            crypto,
        );
        let remember = statement
            .and_then(|(bytes, statement_signature)| {
                verify_statement(bytes, statement_signature, trusted, lowest, crypto).ok()
            })
            .map(|read| read.serial);
        return (checked.map_err(Refused::Signature), remember);
    };
    let Some((bytes, statement_signature)) = statement else {
        return (Err(Refused::NoStatement), None);
    };
    let read = match verify_statement(bytes, statement_signature, trusted, lowest, crypto) {
        Ok(read) => read,
        Err(why) => return (Err(why), None),
    };
    let remember = Some(read.serial);
    if read.key.is_empty() {
        return (Err(Refused::NoCiKey), remember);
    }
    if keys::fingerprint(&crypto.sha256(&blob)) != read.key {
        return (Err(Refused::OtherKey), remember);
    }
    let key = match keys::parse_blob(&blob) {
        Ok(key) => key,
        Err(why) => {
            let why = Refused::Signature(sshsig::Refused::Malformed(why));
            return (Err(why), remember);
        }
    };
    match sshsig::verify_by_key_in(namespace, signature, manifest, &key, crypto) {
        Ok(()) => (Ok(Role::Ci), remember),
        Err(why) => (Err(Refused::Signature(why)), remember),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::keys::PublicKey;
    use crate::sshsig::tests::Fake;
    use crate::sshsig::{Signature, armor, encode_blob, signed_data};

    pub(crate) fn statement(serial: u64, key: &str) -> Statement {
        Statement {
            serial,
            key: key.to_string(),
            made: 1_797_500_000,
        }
    }

    #[test]
    fn reads_what_it_writes_and_nothing_else() {
        let good = statement(3, "SHA256:2bsOnSEZBv0cKLwokN+elbFmilPMbbXwcfTIXdFZQBg");
        assert_eq!(parse(render(&good).as_bytes()), Ok(good.clone()));
        let none = statement(4, "");
        assert_eq!(parse(render(&none).as_bytes()), Ok(none));
        let text = render(&good);
        for (from, to, field) in [
            ("\"format\": 1", "\"format\": 2", "format"),
            ("\"tsubame\"", "\"other\"", "product"),
            ("\"update-ci-key\"", "\"update-key\"", "purpose"),
            ("\"serial\": 3", "\"serial\": 0", "serial"),
            ("\"serial\": 3", "\"serial\": \"3\"", "serial"),
            ("SHA256:2bs", "SHA1:2bs", "key"),
            ("\"made\": 1797500000", "\"made\": -1", "made"),
        ] {
            let changed = text.replacen(from, to, 1);
            assert!(
                matches!(parse(changed.as_bytes()), Err(Invalid::Field(f)) if f == field)
                    || (field == "made"
                        && matches!(parse(changed.as_bytes()), Err(Invalid::Json(_)))),
                "{changed}"
            );
        }
        assert!(matches!(parse(b"[]"), Err(Invalid::Field("top level"))));
        assert!(matches!(parse(b"{"), Err(Invalid::Json(_))));
        // A member it does not know is ignored, as in the manifest.
        let more = text.replacen("\"made\"", "\"note\": \"x\",\n  \"made\"", 1);
        assert_eq!(parse(more.as_bytes()), Ok(good));
    }

    /// A stand-in CI key: a 4096-bit modulus, as `keys::parse_blob` wants.
    pub(crate) fn ci_key(byte: u8) -> PublicKey {
        let mut modulus = vec![byte | 0x80; 512];
        modulus[511] |= 1;
        let mut blob = Vec::new();
        for part in [&b"ssh-rsa"[..], &[1, 0, 1], &modulus] {
            let mut field = part.to_vec();
            if field[0] & 0x80 != 0 {
                field.insert(0, 0);
            }
            blob.extend_from_slice(&(field.len() as u32).to_be_bytes());
            blob.extend_from_slice(&field);
        }
        keys::parse_blob(&blob).unwrap()
    }

    pub(crate) fn sign(message: &[u8], key: &PublicKey, namespace: &str) -> Vec<u8> {
        let mut signature = Signature {
            public_key: key.blob.clone(),
            namespace: namespace.as_bytes().to_vec(),
            reserved: Vec::new(),
            hash_algorithm: b"sha512".to_vec(),
            signature_algorithm: b"rsa-sha2-512".to_vec(),
            signature: vec![0; 512],
        };
        let hash = Fake.sha512(&signed_data(
            &signature.namespace,
            &signature.reserved,
            &signature.hash_algorithm,
            &Fake.sha512(message),
        ));
        signature.signature[..64].copy_from_slice(&hash);
        armor(&encode_blob(&signature)).into_bytes()
    }

    pub(crate) fn fingerprint(key: &PublicKey) -> String {
        keys::fingerprint(&Fake.sha256(&key.blob))
    }

    #[test]
    fn the_two_keys_need_no_statement() {
        let trusted = Trusted::compiled();
        let manifest = b"{\"format\": 1}\n";
        for (key, role) in [
            (&trusted.signing, Role::Signing),
            (&trusted.spare, Role::Spare),
        ] {
            let signature = sign(manifest, key, sshsig::NAMESPACE);
            assert_eq!(
                verify_manifest(&signature, manifest, None, &trusted, 5, &Fake),
                (Ok(role), None)
            );
        }
        // Unreadable: the reason is the signature's.
        assert!(matches!(
            verify_manifest(b"junk", manifest, None, &trusted, 0, &Fake).0,
            Err(Refused::Signature(sshsig::Refused::Malformed(_)))
        ));
    }

    #[test]
    fn a_statement_beside_a_manifest_signed_by_hand_is_remembered() {
        let trusted = Trusted::compiled();
        let manifest = b"{\"format\": 1}\n";
        let by_owner = sign(manifest, &trusted.signing, sshsig::NAMESPACE);
        let ci = ci_key(0x44);
        let naming = render(&statement(7, &fingerprint(&ci)));
        let revoking = render(&statement(8, ""));
        let owners = |text: &str| sign(text.as_bytes(), &trusted.spare, NAMESPACE);
        let beside = |text: &str, statement_signature: &[u8], lowest| {
            verify_manifest(
                &by_owner,
                manifest,
                Some((text.as_bytes(), statement_signature)),
                &trusted,
                lowest,
                &Fake,
            )
        };
        // Signed by the spare, naming a key or revoking it: remembered.
        assert_eq!(
            beside(&naming, &owners(&naming), 5),
            (Ok(Role::Signing), Some(7))
        );
        assert_eq!(
            beside(&revoking, &owners(&revoking), 7),
            (Ok(Role::Signing), Some(8))
        );
        // Older than one seen, signed by the CI key itself, or not a
        // statement's signature: ignored, and the manifest still accepted.
        assert_eq!(
            beside(&naming, &owners(&naming), 8),
            (Ok(Role::Signing), None)
        );
        let by_ci = sign(naming.as_bytes(), &ci, NAMESPACE);
        assert_eq!(beside(&naming, &by_ci, 0), (Ok(Role::Signing), None));
        let as_manifest = sign(naming.as_bytes(), &trusted.signing, sshsig::NAMESPACE);
        assert_eq!(beside(&naming, &as_manifest, 0), (Ok(Role::Signing), None));
        // Once the revoking statement is remembered, the CI key's
        // manifest with the statement before it is refused.
        let by_ci_key = sign(manifest, &ci, sshsig::NAMESPACE);
        assert_eq!(
            verify_manifest(
                &by_ci_key,
                manifest,
                Some((naming.as_bytes(), &owners(&naming))),
                &trusted,
                lowest(Some(8)),
                &Fake
            ),
            (
                Err(Refused::OlderStatement {
                    lowest: 8,
                    offered: 7
                }),
                None
            )
        );
    }

    #[test]
    fn the_ci_key_signs_when_a_signed_statement_names_it() {
        let trusted = Trusted::compiled();
        let manifest = b"{\"format\": 1}\n";
        let ci = ci_key(0x11);
        let signature = sign(manifest, &ci, sshsig::NAMESPACE);
        let text = render(&statement(2, &fingerprint(&ci)));
        let by_main = sign(text.as_bytes(), &trusted.signing, NAMESPACE);
        let by_spare = sign(text.as_bytes(), &trusted.spare, NAMESPACE);
        for statement_signature in [&by_main, &by_spare] {
            assert_eq!(
                verify_manifest(
                    &signature,
                    manifest,
                    Some((text.as_bytes(), statement_signature)),
                    &trusted,
                    2,
                    &Fake
                ),
                (Ok(Role::Ci), Some(2))
            );
        }
        let with = |statement: &[u8], statement_signature: &[u8], lowest| {
            verify_manifest(
                &signature,
                manifest,
                Some((statement, statement_signature)),
                &trusted,
                lowest,
                &Fake,
            )
        };
        // No statement; a statement older than one seen.
        assert_eq!(
            verify_manifest(&signature, manifest, None, &trusted, 0, &Fake),
            (Err(Refused::NoStatement), None)
        );
        assert_eq!(
            with(text.as_bytes(), &by_main, 3),
            (
                Err(Refused::OlderStatement {
                    lowest: 3,
                    offered: 2
                }),
                None
            )
        );
        // Signed by the CI key itself, or by the main key as a manifest.
        let by_ci = sign(text.as_bytes(), &ci, NAMESPACE);
        assert_eq!(
            with(text.as_bytes(), &by_ci, 0),
            (
                Err(Refused::StatementSignature(sshsig::Refused::UnknownKey)),
                None
            )
        );
        let as_manifest = sign(text.as_bytes(), &trusted.signing, sshsig::NAMESPACE);
        assert_eq!(
            with(text.as_bytes(), &as_manifest, 0),
            (
                Err(Refused::StatementSignature(sshsig::Refused::WrongNamespace)),
                None
            )
        );
        // A statement changed after it was signed.
        let changed = text.replacen("\"serial\": 2", "\"serial\": 9", 1);
        assert_eq!(
            with(changed.as_bytes(), &by_main, 0),
            (
                Err(Refused::StatementSignature(sshsig::Refused::Invalid)),
                None
            )
        );
        // A newer statement naming another key, or none: refused, and its
        // serial remembered, so that the old key stays refused.
        let other = ci_key(0x22);
        for named in [fingerprint(&other), String::new()] {
            let newer = render(&statement(3, &named));
            let newer_signature = sign(newer.as_bytes(), &trusted.signing, NAMESPACE);
            let why = if named.is_empty() {
                Refused::NoCiKey
            } else {
                Refused::OtherKey
            };
            assert_eq!(
                with(newer.as_bytes(), &newer_signature, 2),
                (Err(why), Some(3))
            );
        }
        // The manifest changed, or signed in another namespace by the CI key.
        assert_eq!(
            verify_manifest(
                &signature,
                b"{\"format\": 2}\n",
                Some((text.as_bytes(), &by_main)),
                &trusted,
                0,
                &Fake
            ),
            (Err(Refused::Signature(sshsig::Refused::Invalid)), Some(2))
        );
        let in_key_namespace = sign(manifest, &ci, NAMESPACE);
        assert_eq!(
            verify_manifest(
                &in_key_namespace,
                manifest,
                Some((text.as_bytes(), &by_main)),
                &trusted,
                0,
                &Fake
            ),
            (
                Err(Refused::Signature(sshsig::Refused::WrongNamespace)),
                Some(2)
            )
        );
        // Too long to be read.
        let long = vec![b' '; crate::STATEMENT_LIMIT as usize + 1];
        assert_eq!(
            with(&long, &by_main, 0),
            (
                Err(Refused::StatementSignature(sshsig::Refused::TooLong)),
                None
            )
        );
    }

    /// An installed updater that remembers statement 1, and has 1 built in
    /// as the lowest, when a release brings statement 2 with a new CI key.
    #[test]
    fn an_updater_that_remembers_statement_1_takes_statement_2() {
        let trusted = Trusted::compiled();
        let manifest = b"{\"format\": 1}\n";
        let (old, new) = (ci_key(0x12), ci_key(0x23));
        let naming = |serial, key: &PublicKey| {
            let text = render(&statement(serial, &fingerprint(key)));
            let signature = sign(text.as_bytes(), &trusted.signing, NAMESPACE);
            (text, signature)
        };
        let (first, second) = (naming(1, &old), naming(2, &new));
        for platform in [Platform::Windows, Platform::Macos] {
            let check = |key: &PublicKey, named: &(String, Vec<u8>), lowest| {
                verify_manifest_on(
                    platform,
                    &sign(manifest, key, platform.namespace()),
                    manifest,
                    Some((named.0.as_bytes(), &named.1)),
                    &trusted,
                    lowest,
                    &Fake,
                )
            };
            assert_eq!(check(&old, &first, 1), (Ok(Role::Ci), Some(1)));
            // The new key's manifest is taken and 2 remembered; the old
            // key's is refused, beside either statement.
            assert_eq!(check(&new, &second, 1), (Ok(Role::Ci), Some(2)));
            assert_eq!(check(&old, &second, 1), (Err(Refused::OtherKey), Some(2)));
            let older = Refused::OlderStatement {
                lowest: 2,
                offered: 1,
            };
            assert_eq!(check(&old, &first, 2), (Err(older), None));
        }
    }

    #[test]
    fn each_platforms_manifest_is_signed_in_its_own_namespace() {
        let trusted = Trusted::compiled();
        let manifest = b"{\"format\": 1}\n";
        let ci = ci_key(0x55);
        let naming = render(&statement(2, &fingerprint(&ci)));
        let statement_signature = sign(naming.as_bytes(), &trusted.signing, NAMESPACE);
        let statement = Some((naming.as_bytes(), statement_signature.as_slice()));
        for (platform, other) in [
            (Platform::Windows, Platform::Macos),
            (Platform::Macos, Platform::Windows),
        ] {
            // By the CI key the statement names, and by the main key.
            for (signature, role) in [
                (sign(manifest, &ci, platform.namespace()), Role::Ci),
                (
                    sign(manifest, &trusted.signing, platform.namespace()),
                    Role::Signing,
                ),
            ] {
                let check = |on| {
                    verify_manifest_on(on, &signature, manifest, statement, &trusted, 1, &Fake).0
                };
                assert_eq!(check(platform), Ok(role), "{platform:?} {role:?}");
                assert_eq!(
                    check(other),
                    Err(Refused::Signature(sshsig::Refused::WrongNamespace)),
                    "{platform:?}'s signature taken for {other:?}'s"
                );
            }
        }
        // `verify_manifest` is the Windows manifest's check.
        let windows = sign(manifest, &ci, sshsig::NAMESPACE);
        assert_eq!(
            verify_manifest(&windows, manifest, statement, &trusted, 1, &Fake).0,
            Ok(Role::Ci)
        );
        let macos = sign(manifest, &ci, sshsig::MACOS_NAMESPACE);
        assert_eq!(
            verify_manifest(&macos, manifest, statement, &trusted, 1, &Fake).0,
            Err(Refused::Signature(sshsig::Refused::WrongNamespace))
        );
    }
}
