//! What the updaters would do with a release's files, decided before the
//! release is published, offline: `tsubame-update verify-release`, in the
//! release workflow (docs/release-ci.md, `windows-verify`).
//!
//! - [`crate::MANIFEST_NAME`], as this updater reads it: signed by one of
//!   the two keys compiled in, or by the CI key that the statement names
//!   (with the serial built in as the lowest, nothing remembered); then
//!   decided for the version given, the latest one published, on each
//!   architecture the manifest names.
//! - The statement, whenever the release has one, even if the manifest
//!   needs none: its signature and its serial.
//! - [`crate::BRIDGE_NAME`], the manifest of the updaters before the
//!   bridge release, as they read it: signed by one of the two keys, never
//!   by the CI key, which they do not know.
//!
//! The installers themselves (size, SHA-256, Authenticode) are checked by
//! the caller, which has the files.
//!
//! It decides with this updater's keys and rules. They are the latest
//! published version's unless this release changes them (keys, the
//! Authenticode settings), and such a release is signed by the owner, by
//! hand.

#![forbid(unsafe_code)]

use crate::decide::{self, Decision, Situation};
use crate::keys::{Role, Trusted};
use crate::manifest::{self, Installer, Manifest};
use crate::sshsig::{self, Crypto};
use crate::statement;
use crate::version::Version;

/// A release's files: each with its signature.
#[derive(Debug, Clone, Copy)]
pub struct Release<'a> {
    pub manifest: (&'a [u8], &'a [u8]),
    pub statement: Option<(&'a [u8], &'a [u8])>,
    pub bridge: Option<(&'a [u8], &'a [u8])>,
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
    let mut lines = Vec::new();
    let name = crate::MANIFEST_NAME;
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
    let (checked, serial) = statement::verify_manifest(
        signature,
        bytes,
        release.statement,
        trusted,
        statement::lowest(None),
        crypto,
    );
    let signed_by = checked.map_err(|why| format!("{name}: refused: {why}"))?;
    let offered = manifest::parse(bytes).map_err(|why| format!("{name}: refused: {why}"))?;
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
    if let Some((bytes, signature)) = release.bridge {
        let name = crate::BRIDGE_NAME;
        let signed_by = sshsig::verify(signature, bytes, trusted, crypto)
            .map_err(|why| format!("{name}: refused by the updaters before the bridge: {why}"))?;
        let bridge = manifest::parse(bytes).map_err(|why| format!("{name}: refused: {why}"))?;
        let same = if bytes == release.manifest.0 {
            format!(", the same bytes as {}", crate::MANIFEST_NAME)
        } else {
            String::new()
        };
        lines.push(format!(
            "{name}: signed by {}; offers {} to the updaters before the bridge{same}",
            role(signed_by),
            bridge.version
        ));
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
    use crate::manifest::tests::example;
    use crate::sshsig::tests::Fake;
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
        let text = render(&statement(1, &fingerprint(&ci)));
        let by_main = sign(text.as_bytes(), &trusted.signing, NAMESPACE);
        let bridge = sign(manifest, &trusted.signing, sshsig::NAMESPACE);
        let release = Release {
            manifest: (manifest, &by_ci),
            statement: Some((text.as_bytes(), &by_main)),
            bridge: Some((manifest, &bridge)),
        };
        let verified = verify(&release, &version("0.1.0"), &trusted, NO_RULES, 0, &Fake).unwrap();
        assert_eq!(verified.signed_by, Role::Ci);
        assert_eq!(verified.installs.len(), 1);
        assert!(!verified.installs[0].authenticode);
        let said = verified.lines.join("\n");
        assert!(
            said.contains("signed by the CI key, which statement 1 names"),
            "{said}"
        );
        assert!(
            said.contains("x64: the updater of 0.1.0 installs"),
            "{said}"
        );
        assert!(
            said.contains("the same bytes as tsubame-update-2.json"),
            "{said}"
        );

        // The updater of the version offered installs nothing.
        let same = verify(&release, &version("0.2.0"), &trusted, NO_RULES, 0, &Fake);
        assert!(same.unwrap_err().contains("is not newer"));
        // The CI key's signature as the bridge's: the old updaters refuse it.
        let wrong_bridge = Release {
            bridge: Some((manifest, &by_ci)),
            ..release
        };
        let refused = verify(
            &wrong_bridge,
            &version("0.1.0"),
            &trusted,
            NO_RULES,
            0,
            &Fake,
        );
        assert!(
            refused
                .unwrap_err()
                .starts_with("tsubame-update.json: refused by the updaters before the bridge")
        );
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
        // A statement that is not the owner's, even when none is needed.
        let by_ci_itself = sign(text.as_bytes(), &ci, NAMESPACE);
        let owners = Release {
            manifest: (manifest, &bridge),
            statement: Some((text.as_bytes(), &by_ci_itself)),
            bridge: None,
        };
        let refused = verify(&owners, &version("0.1.0"), &trusted, NO_RULES, 0, &Fake);
        assert!(
            refused
                .unwrap_err()
                .starts_with("tsubame-update-key.json: ")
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
            bridge: None,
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
}
