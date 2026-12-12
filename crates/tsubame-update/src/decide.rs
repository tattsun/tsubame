//! Whether to install what a manifest offers (docs/updater.md,
//! "Authenticity"): the rules, apart from everything that fetches,
//! checks bytes or installs.

#![forbid(unsafe_code)]

use crate::keys::{Role, Trusted};
use crate::manifest::{Installer, Manifest};
use crate::version::Version;
use std::fmt;

/// What the updater knows besides the manifest.
#[derive(Debug, Clone)]
pub struct Situation<'a> {
    /// The version installed (the updater's own).
    pub installed: Version,
    /// The highest sequence number of a manifest acted on before, if any.
    pub remembered: Option<u64>,
    /// Which key signed this manifest.
    pub signed_by: Role,
    pub trusted: &'a Trusted,
    /// Whether this updater requires Authenticode whatever the manifest says.
    pub require_authenticode: bool,
    /// This machine's architecture, as the manifest names it.
    pub arch: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision<'a> {
    /// Nothing newer is offered.
    UpToDate,
    /// Install this; check its Authenticode signature if `authenticode`.
    Install {
        installer: &'a Installer,
        authenticode: bool,
    },
    Refuse(Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// An older manifest than one seen before: replayed, or a mistake.
    OlderSequence { remembered: u64, offered: u64 },
    /// The manifest replaces or drops the spare key but was not signed by it.
    SpareChangedWithoutSpare,
    /// This version is older than the oldest the offered one may update.
    TooOld { minimum: Version },
    /// Nothing for this machine's architecture.
    NoInstaller,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::OlderSequence {
                remembered,
                offered,
            } => {
                write!(
                    f,
                    "the manifest is older (number {offered}) than one seen before ({remembered})"
                )
            }
            Refusal::SpareChangedWithoutSpare => f.write_str(
                "the manifest changes the spare key but was not signed by the spare key",
            ),
            Refusal::TooOld { minimum } => write!(
                f,
                "this version is older than {minimum}, the oldest the new one updates; install it by hand"
            ),
            Refusal::NoInstaller => {
                f.write_str("the release has no installer for this machine's architecture")
            }
        }
    }
}

/// The decision, and the sequence number to remember (`None`: remember
/// nothing, the manifest was not acceptable).
pub fn decide<'a>(
    manifest: &'a Manifest,
    situation: &Situation<'_>,
) -> (Decision<'a>, Option<u64>) {
    if let Some(remembered) = situation.remembered
        && manifest.sequence < remembered
    {
        let refusal = Refusal::OlderSequence {
            remembered,
            offered: manifest.sequence,
        };
        return (Decision::Refuse(refusal), None);
    }
    // A change of keys must be signed by a key trusted now (it is: the
    // signature was checked against them), and one that drops or replaces
    // the spare by the spare itself, so that a stolen signing key cannot
    // take away the way back.
    if manifest.keys.spare != situation.trusted.spare_fingerprint
        && situation.signed_by != Role::Spare
    {
        return (Decision::Refuse(Refusal::SpareChangedWithoutSpare), None);
    }
    let remember = Some(manifest.sequence.max(situation.remembered.unwrap_or(0)));
    if manifest.version <= situation.installed {
        return (Decision::UpToDate, remember);
    }
    if situation.installed < manifest.minimum_version {
        let refusal = Refusal::TooOld {
            minimum: manifest.minimum_version,
        };
        return (Decision::Refuse(refusal), remember);
    }
    match manifest
        .installers
        .iter()
        .find(|i| i.arch == situation.arch)
    {
        Some(installer) => (
            Decision::Install {
                installer,
                authenticode: situation.require_authenticode || manifest.authenticode,
            },
            remember,
        ),
        None => (Decision::Refuse(Refusal::NoInstaller), remember),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::tests::example;

    fn situation(trusted: &Trusted) -> Situation<'_> {
        Situation {
            installed: Version::parse("0.1.0").unwrap(),
            remembered: Some(2),
            signed_by: Role::Signing,
            trusted,
            require_authenticode: false,
            arch: "x64",
        }
    }

    #[test]
    fn installs_a_newer_version() {
        let trusted = Trusted::compiled();
        let manifest = example();
        let (decision, remember) = decide(&manifest, &situation(&trusted));
        assert_eq!(
            decision,
            Decision::Install {
                installer: &manifest.installers[0],
                authenticode: false
            }
        );
        assert_eq!(remember, Some(3));
        // Asked for by the manifest or by the build: Authenticode.
        let mut asking = example();
        asking.authenticode = true;
        assert!(matches!(
            decide(&asking, &situation(&trusted)).0,
            Decision::Install {
                authenticode: true,
                ..
            }
        ));
        let built = Situation {
            require_authenticode: true,
            ..situation(&trusted)
        };
        assert!(matches!(
            decide(&manifest, &built).0,
            Decision::Install {
                authenticode: true,
                ..
            }
        ));
    }

    #[test]
    fn stays_with_the_same_or_a_newer_version() {
        let trusted = Trusted::compiled();
        let manifest = example();
        for installed in ["0.2.0", "0.3.0"] {
            let s = Situation {
                installed: Version::parse(installed).unwrap(),
                ..situation(&trusted)
            };
            assert_eq!(decide(&manifest, &s), (Decision::UpToDate, Some(3)));
        }
        // The same manifest again, the next day: nothing new, no refusal.
        let again = Situation {
            installed: Version::parse("0.2.0").unwrap(),
            remembered: Some(3),
            ..situation(&trusted)
        };
        assert_eq!(decide(&manifest, &again), (Decision::UpToDate, Some(3)));
    }

    #[test]
    fn refuses_an_older_manifest() {
        let trusted = Trusted::compiled();
        let s = Situation {
            remembered: Some(4),
            ..situation(&trusted)
        };
        assert_eq!(
            decide(&example(), &s),
            (
                Decision::Refuse(Refusal::OlderSequence {
                    remembered: 4,
                    offered: 3
                }),
                None
            )
        );
    }

    #[test]
    fn a_change_of_the_spare_needs_the_spare() {
        let trusted = Trusted::compiled();
        let mut manifest = example();
        manifest.keys.spare = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into();
        assert_eq!(
            decide(&manifest, &situation(&trusted)),
            (Decision::Refuse(Refusal::SpareChangedWithoutSpare), None)
        );
        let by_spare = Situation {
            signed_by: Role::Spare,
            ..situation(&trusted)
        };
        assert!(matches!(
            decide(&manifest, &by_spare).0,
            Decision::Install { .. }
        ));
        // A new signing key alone: either key may sign it.
        let mut new_signing = example();
        new_signing.keys.signing = "SHA256:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB".into();
        assert!(matches!(
            decide(&new_signing, &situation(&trusted)).0,
            Decision::Install { .. }
        ));
    }

    #[test]
    fn refuses_what_does_not_fit_this_machine() {
        let trusted = Trusted::compiled();
        let mut manifest = example();
        manifest.minimum_version = Version::parse("0.1.5").unwrap();
        assert_eq!(
            decide(&manifest, &situation(&trusted)).0,
            Decision::Refuse(Refusal::TooOld {
                minimum: Version::parse("0.1.5").unwrap()
            })
        );
        let arm = Situation {
            arch: "arm64",
            ..situation(&trusted)
        };
        assert_eq!(
            decide(&example(), &arm).0,
            Decision::Refuse(Refusal::NoInstaller)
        );
    }
}
