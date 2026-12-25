//! What the updaters would do with a release's files, decided before the
//! release is published, offline: `tsubame-update verify-release`, in the
//! release workflow (docs/release-ci.md, `windows-verify`).
//!
//! - [`crate::MANIFEST_NAME`], as this updater reads it: signed by one of
//!   the two keys compiled in, or by the CI key that the statement names
//!   (with the serial built in as the lowest, nothing remembered); then
//!   decided for the version given (the latest one published, or the oldest
//!   a release updates when there is none), on each architecture the
//!   manifest names.
//! - The statement, whenever the release has one, even if the manifest
//!   needs none: its signature and its serial.
//!
//! The installers themselves (size, SHA-256, Authenticode) are checked by
//! the caller, which has the files.
//!
//! A trial's files ([`Release::trial`]) are read the same way, but their
//! manifest must be a trial's ([`manifest::TRIAL_PRODUCT`]), which every
//! updater refuses to install from; a release's manifest is refused then.
//!
//! It decides with this updater's keys and rules. They are the latest
//! published version's unless this release changes them (keys, the
//! Authenticode settings). A release that changes the keys is signed by
//! hand, with the main or the spare key.

#![forbid(unsafe_code)]

use crate::decide::{self, Decision, Situation};
use crate::keys::{Role, Trusted};
use crate::manifest::{self, Installer, Manifest, Platform};
use crate::sshsig::Crypto;
use crate::statement;
use crate::version::Version;

/// A release's files: each with its signature.
#[derive(Debug, Clone, Copy)]
pub struct Release<'a> {
    pub manifest: (&'a [u8], &'a [u8]),
    pub statement: Option<(&'a [u8], &'a [u8])>,
    /// A trial's or a rehearsal's files, whose manifest is a trial's.
    pub trial: bool,
}

/// What this updater was built with, besides its keys.
#[derive(Debug, Clone, Copy)]
pub struct Rules<'a> {
    pub require_authenticode: bool,
    pub publisher: &'a str,
}

/// An installer the updater of the version given would install, and how
/// it would check it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub installer: Installer,
    pub authenticode: bool,
    pub publisher: String,
}

#[derive(Debug, Clone)]
pub struct Verified {
    pub manifest: Manifest,
    pub signed_by: Role,
    pub installs: Vec<Install>,
    /// What was found, a line each.
    pub lines: Vec<String>,
}

fn role(role: Role) -> &'static str {
    match role {
        Role::Signing => "the main key",
        Role::Spare => "the spare key",
        Role::Ci => "the CI key",
    }
}

/// Checks a release's files as the updaters would, and says what they
/// would do; the first refusal ends it.
pub fn verify(
    release: &Release<'_>,
    installed: &Version,
    trusted: &Trusted,
    rules: Rules<'_>,
    now: u64,
    crypto: &dyn Crypto,
) -> Result<Verified, String> {
    verify_on(
        Platform::Windows,
        release,
        installed,
        trusted,
        rules,
        now,
        crypto,
    )
}

/// As [`verify`], for the manifest of `platform`: for the Mac's,
/// `tsubame-update-macos.json` with the statement beside it.
pub fn verify_on(
    platform: Platform,
    release: &Release<'_>,
    installed: &Version,
    trusted: &Trusted,
    rules: Rules<'_>,
    now: u64,
    crypto: &dyn Crypto,
) -> Result<Verified, String> {
    let mut lines = Vec::new();
    let name = platform.manifest_name();
    if let Some((bytes, signature)) = release.statement {
        let read =
            statement::verify_statement(bytes, signature, trusted, statement::lowest(None), crypto)
                .map_err(|why| format!("{}: {why}", crate::STATEMENT_NAME))?;
        let names = if read.key.is_empty() {
            "no CI key".to_string()
        } else {
            format!("the CI key {}", read.key)
        };
        lines.push(format!(
            "{}: statement {} names {names}",
            crate::STATEMENT_NAME,
            read.serial
        ));
    }
    let (bytes, signature) = release.manifest;
    let (checked, serial) = statement::verify_manifest_on(
        platform,
        signature,
        bytes,
        release.statement,
        trusted,
        statement::lowest(None),
        crypto,
    );
    let signed_by = checked.map_err(|why| format!("{name}: refused: {why}"))?;
    let offered = manifest::parse_on(platform, bytes, release.trial).map_err(|why| {
        let kind = if release.trial {
            "a trial's"
        } else {
            "a release's"
        };
        format!("{name}: refused as {kind} manifest: {why}")
    })?;
    if release.trial {
        lines.push(format!(
            "{name}: a trial's manifest (product {}), which every updater refuses to install from",
            manifest::TRIAL_PRODUCT
        ));
    }
    let by = match serial {
        Some(serial) if signed_by == Role::Ci => {
            format!("the CI key, which statement {serial} names")
        }
        _ => role(signed_by).to_string(),
    };
    lines.push(format!(
        "{name}: signed by {by}; offers {} (updates {} and later), sequence {}",
        offered.version, offered.minimum_version, offered.sequence
    ));
    let mut installs = Vec::new();
    for installer in &offered.installers {
        let situation = Situation {
            installed: *installed,
            remembered: None,
            signed_by,
            trusted,
            require_authenticode: rules.require_authenticode,
            publisher: rules.publisher,
            arch: &installer.arch,
            now,
        };
        let arch = &installer.arch;
        match decide::decide(&offered, &situation).0 {
            Decision::Install {
                installer,
                authenticode,
                publisher,
            } => {
                let check = if authenticode {
                    format!("its Authenticode signature by \"{publisher}\"")
                } else {
                    "no Authenticode signature".to_string()
                };
                lines.push(format!(
                    "{arch}: the updater of {installed} installs {} ({} bytes), and checks {check}",
                    installer.name, installer.size
                ));
                installs.push(Install {
                    installer: installer.clone(),
                    authenticode,
                    publisher: publisher.to_string(),
                });
            }
            Decision::UpToDate => {
                return Err(format!(
                    "{arch}: the updater of {installed} installs nothing: {} is not newer",
                    offered.version
                ));
            }
            Decision::Refuse(why) => {
                return Err(format!("{arch}: the updater of {installed} refuses: {why}"));
            }
        }
    }
    Ok(Verified {
        manifest: offered,
        signed_by,
        installs,
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::CI_KEY_SERIAL_FLOOR;
    use crate::manifest::tests::example;
    use crate::sshsig::{self, tests::Fake};
    use crate::statement::tests::{ci_key, fingerprint, sign, statement};
    use crate::statement::{NAMESPACE, render};

    const NO_RULES: Rules<'static> = Rules {
        require_authenticode: false,
        publisher: "",
    };

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn says_what_each_updater_does() {
        let trusted = Trusted::compiled();
        let manifest = manifest::render(&example());
        let manifest = manifest.as_bytes();
        let ci = ci_key(0x33);
        let by_ci = sign(manifest, &ci, sshsig::NAMESPACE);
        let text = render(&statement(CI_KEY_SERIAL_FLOOR, &fingerprint(&ci)));
        let by_main = sign(text.as_bytes(), &trusted.signing, NAMESPACE);
        let release = Release {
            manifest: (manifest, &by_ci),
            statement: Some((text.as_bytes(), &by_main)),
            trial: false,
        };
        let verified = verify(&release, &version("0.1.0"), &trusted, NO_RULES, 0, &Fake).unwrap();
        assert_eq!(verified.signed_by, Role::Ci);
        assert_eq!(verified.installs.len(), 1);
        assert!(!verified.installs[0].authenticode);
        let said = verified.lines.join("\n");
        assert!(
            said.contains(&format!(
                "signed by the CI key, which statement {CI_KEY_SERIAL_FLOOR} names"
            )),
            "{said}"
        );
        assert!(
            said.contains("x64: the updater of 0.1.0 installs"),
            "{said}"
        );

        // The updater of the version offered installs nothing.
        let same = verify(&release, &version("0.2.0"), &trusted, NO_RULES, 0, &Fake);
        assert!(same.unwrap_err().contains("is not newer"));
        // No statement for a CI-signed manifest.
        let alone = Release {
            statement: None,
            ..release
        };
        let refused = verify(&alone, &version("0.1.0"), &trusted, NO_RULES, 0, &Fake);
        assert!(
            refused
                .unwrap_err()
                .contains("no statement naming a CI key")
        );
        // A statement signed by neither key compiled in, even when none is
        // needed.
        let by_ci_itself = sign(text.as_bytes(), &ci, NAMESPACE);
        let manifest_by_main = sign(manifest, &trusted.signing, sshsig::NAMESPACE);
        let owners = Release {
            manifest: (manifest, &manifest_by_main),
            statement: Some((text.as_bytes(), &by_ci_itself)),
            trial: false,
        };
        let refused = verify(&owners, &version("0.1.0"), &trusted, NO_RULES, 0, &Fake);
        assert!(
            refused
                .unwrap_err()
                .starts_with("tsubame-update-key.json: ")
        );
    }

    #[test]
    fn a_trial_is_checked_as_a_trial_only() {
        let trusted = Trusted::compiled();
        let real = manifest::render(&example());
        let trial = real.replacen(
            "\"product\": \"tsubame\"",
            "\"product\": \"tsubame-trial\"",
            1,
        );
        let ci = ci_key(0x55);
        let text = render(&statement(CI_KEY_SERIAL_FLOOR, &fingerprint(&ci)));
        let by_main = sign(text.as_bytes(), &trusted.signing, NAMESPACE);
        let trial_signed = sign(trial.as_bytes(), &ci, sshsig::NAMESPACE);
        let real_signed = sign(real.as_bytes(), &ci, sshsig::NAMESPACE);
        let old = version("0.1.0");
        let check = |manifest: &str, signature: &[u8], trial| {
            let files = Release {
                manifest: (manifest.as_bytes(), signature),
                statement: Some((text.as_bytes(), &by_main)),
                trial,
            };
            verify(&files, &old, &trusted, NO_RULES, 0, &Fake)
        };
        // A trial's manifest, signed by the CI key: as a trial's, the whole
        // chain verifies; as a release's, it is refused.
        let verified = check(&trial, &trial_signed, true).unwrap();
        assert_eq!(verified.signed_by, Role::Ci);
        assert!(verified.lines.join("\n").contains("a trial's manifest"));
        let refused = check(&trial, &trial_signed, false).unwrap_err();
        assert!(
            refused.contains("refused as a release's manifest"),
            "{refused}"
        );
        // A release's manifest is no trial's.
        let refused = check(&real, &real_signed, true).unwrap_err();
        assert!(
            refused.contains("refused as a trial's manifest"),
            "{refused}"
        );
    }

    #[test]
    fn checks_authenticode_as_built() {
        let trusted = Trusted::compiled();
        let manifest = manifest::render(&example());
        let signature = sign(manifest.as_bytes(), &trusted.signing, sshsig::NAMESPACE);
        let release = Release {
            manifest: (manifest.as_bytes(), &signature),
            statement: None,
            trial: false,
        };
        let rules = Rules {
            require_authenticode: true,
            publisher: "Built",
        };
        let verified = verify(&release, &version("0.1.0"), &trusted, rules, 0, &Fake).unwrap();
        assert_eq!(verified.signed_by, Role::Signing);
        assert_eq!(
            (
                verified.installs[0].authenticode,
                verified.installs[0].publisher.as_str()
            ),
            (true, "Built")
        );
        let unnamed = Rules {
            require_authenticode: true,
            publisher: "",
        };
        let refused = verify(&release, &version("0.1.0"), &trusted, unnamed, 0, &Fake);
        assert!(refused.unwrap_err().contains("refuses"));
    }

    #[test]
    fn the_macos_files_are_checked_as_the_macs_updater_takes_them() {
        let trusted = Trusted::compiled();
        let mac = manifest::render(&crate::manifest::tests::example_macos());
        let ci = ci_key(0x66);
        let text = render(&statement(CI_KEY_SERIAL_FLOOR, &fingerprint(&ci)));
        let by_main = sign(text.as_bytes(), &trusted.signing, NAMESPACE);
        let old = version("0.1.0");
        let check = |manifest: &str, signature: &[u8], trial| {
            let files = Release {
                manifest: (manifest.as_bytes(), signature),
                statement: Some((text.as_bytes(), &by_main)),
                trial,
            };
            verify_on(Platform::Macos, &files, &old, &trusted, NO_RULES, 0, &Fake)
        };
        let signed = sign(mac.as_bytes(), &ci, sshsig::MACOS_NAMESPACE);
        let verified = check(&mac, &signed, false).unwrap();
        assert_eq!(verified.signed_by, Role::Ci);
        let said = verified.lines.join("\n");
        assert!(
            said.contains(&format!(
                "tsubame-update-macos.json: signed by the CI key, which statement {CI_KEY_SERIAL_FLOOR} names"
            )),
            "{said}"
        );
        assert!(
            said.contains("arm64: the updater of 0.1.0 installs tsubame-0.2.0-macos-arm64.pkg"),
            "{said}"
        );
        // Signed in the Windows manifest's namespace: refused.
        let windows_signed = sign(mac.as_bytes(), &ci, sshsig::NAMESPACE);
        let refused = check(&mac, &windows_signed, false).unwrap_err();
        assert!(refused.contains("namespace"), "{refused}");
        // The Windows manifest, signed for the Mac: refused for what it names.
        let windows = manifest::render(&example());
        let refused = check(
            &windows,
            &sign(windows.as_bytes(), &ci, sshsig::MACOS_NAMESPACE),
            false,
        )
        .unwrap_err();
        assert!(
            refused.contains("refused as a release's manifest"),
            "{refused}"
        );
        // A trial's macOS manifest, as a trial's only.
        let trial = mac.replacen(
            "\"product\": \"tsubame\"",
            "\"product\": \"tsubame-trial\"",
            1,
        );
        let trial_signed = sign(trial.as_bytes(), &ci, sshsig::MACOS_NAMESPACE);
        assert!(check(&trial, &trial_signed, true).is_ok());
        assert!(check(&trial, &trial_signed, false).is_err());
    }
}
