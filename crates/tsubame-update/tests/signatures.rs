//! Signatures made by `ssh-keygen -Y sign`, as the owner makes them, with
//! keys `ssh-keygen` makes here for the test (never the owner's): read on
//! every platform, verified with Windows' cryptography on Windows.
//!
//! Needs `ssh-keygen` (OpenSSH; part of Windows since 10 1809).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use tsubame_update::keys;
use tsubame_update::sshsig;

fn ssh_keygen(args: &[&str]) -> String {
    let output = Command::new("ssh-keygen")
        .args(args)
        .output()
        .expect("ssh-keygen (OpenSSH) is needed for these tests");
    assert!(
        output.status.success(),
        "ssh-keygen {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tsubame-update-test-{}-{}-{name}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A new RSA 4096 key pair in `dir`: `<name>` and `<name>.pub`.
fn new_key(dir: &Path, name: &str) -> keys::PublicKey {
    let path = dir.join(name);
    ssh_keygen(&[
        "-q",
        "-t",
        "rsa",
        "-b",
        "4096",
        "-N",
        "",
        "-C",
        "test",
        "-f",
        path.to_str().unwrap(),
    ]);
    keys::parse_line(&std::fs::read_to_string(dir.join(format!("{name}.pub"))).unwrap()).unwrap()
}

/// Signs `message` with the key `name` in `dir`, with extra options.
fn sign(dir: &Path, name: &str, message: &[u8], namespace: &str, options: &[&str]) -> Vec<u8> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let file = dir.join(format!("message-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&file, message).unwrap();
    let key = dir.join(name);
    let mut args = vec!["-Y", "sign", "-n", namespace, "-f", key.to_str().unwrap()];
    args.extend_from_slice(options);
    args.push(file.to_str().unwrap());
    ssh_keygen(&args);
    std::fs::read(dir.join(format!(
        "{}.sig",
        file.file_name().unwrap().to_str().unwrap()
    )))
    .unwrap()
}

#[test]
fn the_compiled_keys_have_the_owners_fingerprints() {
    let dir = scratch("fingerprints");
    for (line, fingerprint) in [
        (keys::SIGNING, keys::SIGNING_FINGERPRINT),
        (keys::SPARE, keys::SPARE_FINGERPRINT),
    ] {
        let path = dir.join("key.pub");
        std::fs::write(&path, format!("{line}\n")).unwrap();
        let listed = ssh_keygen(&["-l", "-f", path.to_str().unwrap()]);
        assert!(
            listed.starts_with(&format!("4096 {fingerprint} ")),
            "{listed}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reads_what_ssh_keygen_signs() {
    let dir = scratch("read");
    let key = new_key(&dir, "signing");
    let signature = sign(&dir, "signing", b"{}\n", sshsig::NAMESPACE, &[]);
    let parsed = sshsig::parse_armored(&signature).unwrap();
    assert_eq!(parsed.public_key, key.blob);
    assert_eq!(parsed.namespace, sshsig::NAMESPACE.as_bytes());
    assert_eq!(parsed.hash_algorithm, b"sha512");
    assert_eq!(parsed.signature_algorithm, b"rsa-sha2-512");
    assert_eq!(parsed.signature.len(), 512);
    // What the tools in this repository write back is the same text.
    assert_eq!(
        sshsig::armor(&sshsig::encode_blob(&parsed)).replace("\r\n", "\n"),
        String::from_utf8(signature).unwrap().replace("\r\n", "\n")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
mod windows {
    use super::*;
    use sshsig::{Crypto, Refused};
    use tsubame_update::keys::{Role, Trusted};
    use tsubame_update::win::cng::Cng;

    fn trusted(signing: &keys::PublicKey, spare: &keys::PublicKey) -> Trusted {
        Trusted {
            signing: signing.clone(),
            spare: spare.clone(),
            signing_fingerprint: keys::fingerprint(&Cng.sha256(&signing.blob)),
            spare_fingerprint: keys::fingerprint(&Cng.sha256(&spare.blob)),
        }
    }

    #[test]
    fn the_compiled_fingerprints_are_the_keys_sha256() {
        let compiled = Trusted::compiled();
        assert_eq!(
            keys::fingerprint(&Cng.sha256(&compiled.signing.blob)),
            keys::SIGNING_FINGERPRINT
        );
        assert_eq!(
            keys::fingerprint(&Cng.sha256(&compiled.spare.blob)),
            keys::SPARE_FINGERPRINT
        );
    }

    #[test]
    fn verifies_with_windows_cryptography() {
        let dir = scratch("verify");
        let signing = new_key(&dir, "signing");
        let spare = new_key(&dir, "spare");
        let other = new_key(&dir, "other");
        let trusted = trusted(&signing, &spare);
        let message = b"{\"format\": 1}\n";

        let by_signing = sign(&dir, "signing", message, sshsig::NAMESPACE, &[]);
        assert_eq!(
            sshsig::verify(&by_signing, message, &trusted, &Cng),
            Ok(Role::Signing)
        );
        let by_spare = sign(&dir, "spare", message, sshsig::NAMESPACE, &[]);
        assert_eq!(
            sshsig::verify(&by_spare, message, &trusted, &Cng),
            Ok(Role::Spare)
        );

        // Another message, a byte changed, a byte more.
        assert_eq!(
            sshsig::verify(&by_signing, b"{\"format\": 2}\n", &trusted, &Cng),
            Err(Refused::Invalid)
        );
        assert_eq!(
            sshsig::verify(&by_signing, b"{\"format\": 1}\n\n", &trusted, &Cng),
            Err(Refused::Invalid)
        );
        // A signature changed in its last byte.
        let mut parsed = sshsig::parse_armored(&by_signing).unwrap();
        *parsed.signature.last_mut().unwrap() ^= 1;
        let changed = sshsig::armor(&sshsig::encode_blob(&parsed));
        assert_eq!(
            sshsig::verify(changed.as_bytes(), message, &trusted, &Cng),
            Err(Refused::Invalid)
        );
        // The spare's signature presented as the signing key's.
        let mut parsed = sshsig::parse_armored(&by_spare).unwrap();
        parsed.public_key = signing.blob.clone();
        let swapped = sshsig::armor(&sshsig::encode_blob(&parsed));
        assert_eq!(
            sshsig::verify(swapped.as_bytes(), message, &trusted, &Cng),
            Err(Refused::Invalid)
        );

        // A key not trusted; another namespace; SHA-256.
        let by_other = sign(&dir, "other", message, sshsig::NAMESPACE, &[]);
        assert_eq!(
            sshsig::verify(&by_other, message, &trusted, &Cng),
            Err(Refused::UnknownKey)
        );
        let for_git = sign(&dir, "signing", message, "git", &[]);
        assert_eq!(
            sshsig::verify(&for_git, message, &trusted, &Cng),
            Err(Refused::WrongNamespace)
        );
        let sha256 = sign(
            &dir,
            "signing",
            message,
            sshsig::NAMESPACE,
            &["-O", "hashalg=sha256"],
        );
        assert_eq!(
            sshsig::verify(&sha256, message, &trusted, &Cng),
            Err(Refused::WrongHash)
        );
        assert_ne!(other, signing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hashes_as_the_standards_say() {
        let abc256 = Cng.sha256(b"abc");
        assert_eq!(
            tsubame_update::manifest::hex(&abc256),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let abc512 = Cng.sha512(b"abc");
        assert!(
            tsubame_update::manifest::hex(&abc512).starts_with("ddaf35a193617abacc417349ae204131")
        );
    }
}
