//! Signatures made by `ssh-keygen -Y sign`, as a release's are, with keys
//! `ssh-keygen` makes here for the test (never the project's): read on every
//! platform, verified with Windows' cryptography on Windows and with
//! Apple's on macOS (the Mac's updater).
//!
//! Needs `ssh-keygen` (OpenSSH; part of Windows since 10 1809).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use tsubame_update::keys;
use tsubame_update::sshsig;
use tsubame_update::statement;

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
fn the_compiled_keys_have_the_fingerprints_beside_them() {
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

#[test]
fn reads_a_statement_ssh_keygen_signs() {
    let dir = scratch("statement");
    let key = new_key(&dir, "main");
    let text = statement::render(&statement::Statement {
        serial: 1,
        key: keys::SPARE_FINGERPRINT.into(),
        made: 1_797_500_000,
    });
    let signature = sign(&dir, "main", text.as_bytes(), statement::NAMESPACE, &[]);
    let parsed = sshsig::parse_armored(&signature).unwrap();
    assert_eq!(parsed.public_key, key.blob);
    assert_eq!(parsed.namespace, b"tsubame-update-key");
    assert_eq!(statement::parse(text.as_bytes()).unwrap().serial, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The statement in the repository, if there is one, is signed by one of
/// the two keys compiled in, and its serial is the one built in as the
/// lowest, so that a new installation never takes an older statement.
#[test]
fn the_floor_is_the_repositorys_statement() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/update");
    let path = root.join("ci-key.json");
    let Ok(text) = std::fs::read(&path) else {
        assert_eq!(
            keys::CI_KEY_SERIAL_FLOOR,
            0,
            "no packaging/update/ci-key.json, so the floor is 0"
        );
        return;
    };
    let read = statement::parse(&text).expect("packaging/update/ci-key.json reads");
    assert_eq!(
        read.serial,
        keys::CI_KEY_SERIAL_FLOOR,
        "CI_KEY_SERIAL_FLOOR in keys.rs is the serial of packaging/update/ci-key.json"
    );
    let dir = scratch("floor");
    let signers = dir.join("allowed_signers");
    std::fs::write(
        &signers,
        format!(
            "owner namespaces=\"{0}\" {1}\nowner namespaces=\"{0}\" {2}\n",
            statement::NAMESPACE,
            keys::SIGNING,
            keys::SPARE
        ),
    )
    .unwrap();
    let output = Command::new("ssh-keygen")
        .args(["-Y", "verify", "-f"])
        .arg(&signers)
        .args(["-I", "owner", "-n", statement::NAMESPACE, "-s"])
        .arg(root.join("ci-key.json.sig"))
        .stdin(std::fs::File::open(&path).unwrap())
        .output()
        .expect("ssh-keygen (OpenSSH) is needed for these tests");
    assert!(
        output.status.success(),
        "packaging/update/ci-key.json.sig is not by a key in keys.rs: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The repository's statement, as an updater that remembers the one before
/// it checks it: with the keys compiled in and the platform's cryptography.
#[cfg(any(windows, target_os = "macos"))]
fn takes_the_repositorys_statement(crypto: &dyn sshsig::Crypto) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/update");
    let text = std::fs::read(root.join("ci-key.json")).unwrap();
    let signature = std::fs::read(root.join("ci-key.json.sig")).unwrap();
    let read = statement::verify_statement(
        &text,
        &signature,
        &keys::Trusted::compiled(),
        keys::CI_KEY_SERIAL_FLOOR - 1,
        crypto,
    )
    .expect("the updater takes packaging/update/ci-key.json");
    assert_eq!(read.serial, keys::CI_KEY_SERIAL_FLOOR);
}

/// The encoding of an RSA public key that Apple's Security framework
/// takes (the Mac's updater) is PKCS #1's, as `ssh-keygen -e -m PEM`
/// writes it.
#[test]
fn encodes_a_public_key_as_pkcs1() {
    let dir = scratch("pkcs1");
    let key = new_key(&dir, "key");
    let pem = ssh_keygen(&[
        "-e",
        "-m",
        "PEM",
        "-f",
        dir.join("key.pub").to_str().unwrap(),
    ]);
    let body: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let expected = tsubame_update::base64::decode(&body).unwrap();
    assert_eq!(keys::rsa_public_key_der(&key), expected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use sshsig::{Crypto, Refused};
    use tsubame_update::keys::{Role, Trusted};
    use tsubame_update::mac::{self, Apple};
    use tsubame_update::manifest::Platform;

    fn trusted(signing: &keys::PublicKey, spare: &keys::PublicKey) -> Trusted {
        Trusted {
            signing: signing.clone(),
            spare: spare.clone(),
            signing_fingerprint: keys::fingerprint(&Apple.sha256(&signing.blob)),
            spare_fingerprint: keys::fingerprint(&Apple.sha256(&spare.blob)),
        }
    }

    #[test]
    fn the_compiled_fingerprints_are_the_keys_sha256() {
        let compiled = Trusted::compiled();
        assert_eq!(
            keys::fingerprint(&Apple.sha256(&compiled.signing.blob)),
            keys::SIGNING_FINGERPRINT
        );
        assert_eq!(
            keys::fingerprint(&Apple.sha256(&compiled.spare.blob)),
            keys::SPARE_FINGERPRINT
        );
    }

    #[test]
    fn takes_the_repositorys_statement_with_apples_cryptography() {
        takes_the_repositorys_statement(&Apple);
    }

    #[test]
    fn verifies_with_apples_cryptography() {
        let dir = scratch("verify-apple");
        let signing = new_key(&dir, "signing");
        let spare = new_key(&dir, "spare");
        new_key(&dir, "other");
        let trusted = trusted(&signing, &spare);
        let message = b"{\"format\": 1}\n";
        let namespace = Platform::Macos.namespace();
        let verify = |signature: &[u8], message: &[u8]| {
            sshsig::verify_in(
                namespace,
                tsubame_update::MANIFEST_LIMIT,
                signature,
                message,
                &trusted,
                &Apple,
            )
        };

        let by_signing = sign(&dir, "signing", message, namespace, &[]);
        assert_eq!(verify(&by_signing, message), Ok(Role::Signing));
        let by_spare = sign(&dir, "spare", message, namespace, &[]);
        assert_eq!(verify(&by_spare, message), Ok(Role::Spare));
        assert_eq!(
            verify(&by_signing, b"{\"format\": 2}\n"),
            Err(Refused::Invalid)
        );
        let mut parsed = sshsig::parse_armored(&by_signing).unwrap();
        *parsed.signature.last_mut().unwrap() ^= 1;
        let changed = sshsig::armor(&sshsig::encode_blob(&parsed));
        assert_eq!(verify(changed.as_bytes(), message), Err(Refused::Invalid));
        let mut parsed = sshsig::parse_armored(&by_spare).unwrap();
        parsed.public_key = signing.blob.clone();
        let swapped = sshsig::armor(&sshsig::encode_blob(&parsed));
        assert_eq!(verify(swapped.as_bytes(), message), Err(Refused::Invalid));
        let by_other = sign(&dir, "other", message, namespace, &[]);
        assert_eq!(verify(&by_other, message), Err(Refused::UnknownKey));
        // A Windows manifest's signature is not a Mac manifest's.
        let for_windows = sign(&dir, "signing", message, sshsig::NAMESPACE, &[]);
        assert_eq!(verify(&for_windows, message), Err(Refused::WrongNamespace));
        let sha256 = sign(
            &dir,
            "signing",
            message,
            namespace,
            &["-O", "hashalg=sha256"],
        );
        assert_eq!(verify(&sha256, message), Err(Refused::WrongHash));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The macOS manifest's chain as CI makes it: a statement by the main
    /// key naming the CI key, which signs in the macOS namespace.
    #[test]
    fn verifies_the_macos_manifest_through_the_statement() {
        let dir = scratch("chain-apple");
        let signing = new_key(&dir, "signing");
        let spare = new_key(&dir, "spare");
        let ci = new_key(&dir, "ci");
        let trusted = trusted(&signing, &spare);
        let manifest = b"{\"format\": 1}\n";
        let text = statement::render(&statement::Statement {
            serial: 1,
            key: keys::fingerprint(&Apple.sha256(&ci.blob)),
            made: 1_797_500_000,
        });
        let by_owner = sign(&dir, "signing", text.as_bytes(), statement::NAMESPACE, &[]);
        let check = |signature: &[u8]| {
            statement::verify_manifest_on(
                Platform::Macos,
                signature,
                manifest,
                Some((text.as_bytes(), &by_owner)),
                &trusted,
                1,
                &Apple,
            )
        };
        let by_ci = sign(&dir, "ci", manifest, Platform::Macos.namespace(), &[]);
        assert_eq!(check(&by_ci), (Ok(Role::Ci), Some(1)));
        let windows = sign(&dir, "ci", manifest, sshsig::NAMESPACE, &[]);
        assert_eq!(
            check(&windows),
            (
                Err(statement::Refused::Signature(Refused::WrongNamespace)),
                Some(1)
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hashes_as_the_standards_say() {
        assert_eq!(
            tsubame_update::manifest::hex(&Apple.sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(
            tsubame_update::manifest::hex(&Apple.sha512(b"abc"))
                .starts_with("ddaf35a193617abacc417349ae204131")
        );
        let dir = scratch("hash-file");
        let path = dir.join("file");
        let bytes = vec![b'a'; 3 << 20];
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            mac::hash_file(&path).unwrap(),
            (Apple.sha256(&bytes), bytes.len() as u64)
        );
        // Not through a link.
        std::os::unix::fs::symlink(&path, dir.join("link")).unwrap();
        assert!(mac::hash_file(&dir.join("link")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn holds_its_lock_and_runs_programs_within_their_time() {
        let dir = scratch("lock");
        let path = dir.join("lock");
        // Another run is another process: while one holds the lock, the
        // other does not get it, and gets it once the first has ended.
        let try_from_another = || {
            Command::new("python3")
                .args([
                    "-I",
                    "-c",
                    "import fcntl, sys; f = open(sys.argv[1], 'a'); fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)",
                ])
                .arg(&path)
                .status()
                .expect("python3")
                .success()
        };
        let held = mac::lock(&path).unwrap();
        assert!(held.is_some());
        assert!(
            !try_from_another(),
            "another process took the lock it holds"
        );
        drop(held);
        assert!(try_from_another(), "the lock was not let go");
        let mut holder = Command::new("python3")
            .args([
                "-I",
                "-c",
                "import fcntl, sys, time; f = open(sys.argv[1], 'a'); fcntl.flock(f, fcntl.LOCK_EX); print('held', flush=True); time.sleep(30)",
            ])
            .arg(&path)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("python3");
        let mut said = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(holder.stdout.take().unwrap()),
            &mut said,
        )
        .unwrap();
        assert_eq!(said.trim(), "held");
        assert!(mac::lock(&path).unwrap().is_none());
        holder.kill().unwrap();
        holder.wait().unwrap();
        assert!(mac::lock(&path).unwrap().is_some());

        let ran = mac::tool(
            "/bin/sh",
            &[
                std::ffi::OsStr::new("-c"),
                std::ffi::OsStr::new("echo out; echo err >&2; env"),
            ],
            std::time::Duration::from_secs(10),
        )
        .unwrap();
        assert!(ran.success);
        assert!(ran.output.contains("out\n") && ran.output.contains("err\n"));
        // Nothing of the caller's environment but the home folder.
        for line in ran.output.lines().filter(|line| line.contains('=')) {
            let name = line.split('=').next().unwrap();
            assert!(
                [
                    "PATH",
                    "HOME",
                    "PWD",
                    "SHLVL",
                    "_",
                    "__CF_USER_TEXT_ENCODING"
                ]
                .contains(&name),
                "{line}"
            );
        }
        let slow = mac::tool(
            "/bin/sleep",
            &[std::ffi::OsStr::new("5")],
            std::time::Duration::from_millis(300),
        );
        assert!(slow.unwrap_err().contains("took longer"));
        let _ = std::fs::remove_dir_all(&dir);
    }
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
    fn takes_the_repositorys_statement_with_windows_cryptography() {
        takes_the_repositorys_statement(&Cng);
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

    /// The chain a release has: a statement signed by the main key (or the
    /// spare), naming the CI key, and a manifest signed by the CI key.
    #[test]
    fn verifies_the_ci_key_through_the_statement() {
        let dir = scratch("chain");
        let signing = new_key(&dir, "signing");
        let spare = new_key(&dir, "spare");
        let ci = new_key(&dir, "ci");
        let next = new_key(&dir, "next");
        let trusted = trusted(&signing, &spare);
        let manifest = b"{\"format\": 1}\n";
        let by_ci = sign(&dir, "ci", manifest, sshsig::NAMESPACE, &[]);
        let naming = |serial, key: &keys::PublicKey| {
            statement::render(&statement::Statement {
                serial,
                key: keys::fingerprint(&Cng.sha256(&key.blob)),
                made: 1_797_500_000,
            })
        };
        let first = naming(1, &ci);
        for owner in ["signing", "spare"] {
            let signature = sign(&dir, owner, first.as_bytes(), statement::NAMESPACE, &[]);
            assert_eq!(
                statement::verify_manifest(
                    &by_ci,
                    manifest,
                    Some((first.as_bytes(), &signature)),
                    &trusted,
                    1,
                    &Cng
                ),
                (Ok(Role::Ci), Some(1))
            );
        }
        // Signed by the CI key itself; a manifest changed; a newer
        // statement naming the next key revokes this one.
        let by_itself = sign(&dir, "ci", first.as_bytes(), statement::NAMESPACE, &[]);
        assert_eq!(
            statement::verify_manifest(
                &by_ci,
                manifest,
                Some((first.as_bytes(), &by_itself)),
                &trusted,
                0,
                &Cng
            )
            .0,
            Err(statement::Refused::StatementSignature(Refused::UnknownKey))
        );
        let signature = sign(&dir, "signing", first.as_bytes(), statement::NAMESPACE, &[]);
        assert_eq!(
            statement::verify_manifest(
                &by_ci,
                b"{\"format\": 2}\n",
                Some((first.as_bytes(), &signature)),
                &trusted,
                0,
                &Cng
            ),
            (
                Err(statement::Refused::Signature(Refused::Invalid)),
                Some(1)
            )
        );
        let second = naming(2, &next);
        let signature = sign(
            &dir,
            "signing",
            second.as_bytes(),
            statement::NAMESPACE,
            &[],
        );
        assert_eq!(
            statement::verify_manifest(
                &by_ci,
                manifest,
                Some((second.as_bytes(), &signature)),
                &trusted,
                1,
                &Cng
            ),
            (Err(statement::Refused::OtherKey), Some(2))
        );
        let by_next = sign(&dir, "next", manifest, sshsig::NAMESPACE, &[]);
        assert_eq!(
            statement::verify_manifest(
                &by_next,
                manifest,
                Some((second.as_bytes(), &signature)),
                &trusted,
                2,
                &Cng
            ),
            (Ok(Role::Ci), Some(2))
        );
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
