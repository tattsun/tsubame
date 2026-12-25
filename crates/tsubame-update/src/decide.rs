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
    /// The publisher this updater was built with (empty: none).
    pub publisher: &'a str,
    /// This machine's architecture, as the manifest names it.
    pub arch: &'a str,
    /// The machine's clock, in seconds since 1970 (UTC).
    pub now: u64,
}

/// How far past the machine's clock a remembered sequence number may be.
/// A manifest's sequence is when it was written, so a real one is never
/// ahead of the clock by more than the clock is wrong; one far ahead
/// (a mistake, or a stolen key) is acted on but remembered only up to
/// here, so that it cannot hold back every real manifest for years.
pub const AHEAD: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision<'a> {
    /// Nothing newer is offered.
    UpToDate,
    /// Install this; check its Authenticode signature if `authenticode`,
    /// for `publisher`.
    Install {
        installer: &'a Installer,
        authenticode: bool,
        publisher: &'a str,
    },
    Refuse(Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// An older manifest than one seen before: replayed, or a mistake.
    OlderSequence { remembered: u64, offered: u64 },
    /// The manifest replaces or drops the spare key but was not signed by it.
    SpareChangedWithoutSpare,
    /// The CI key signed a manifest that changes keys, which only the two
    /// keys compiled in may sign.
    KeysChangedByCiKey,
    /// This version is older than the oldest the offered one may update.
    TooOld { minimum: Version },
    /// Nothing for this machine's architecture.
    NoInstaller,
    /// Authenticode is required, and no publisher's name to require.
    NoPublisher,
}

impl Refusal {
    /// Whether no later release changes it for this version: its user
    /// installs a new one by hand.
    pub fn by_hand(&self) -> bool {
        match self {
            Refusal::SpareChangedWithoutSpare
            | Refusal::KeysChangedByCiKey
            | Refusal::TooOld { .. } => true,
            Refusal::OlderSequence { .. } | Refusal::NoInstaller | Refusal::NoPublisher => false,
        }
    }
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
            Refusal::KeysChangedByCiKey => f.write_str(
                "the manifest changes keys but was signed by the CI key, which may not",
            ),
            Refusal::TooOld { minimum } => write!(
                f,
                "this version is older than {minimum}, the oldest the new one updates; install it by hand"
            ),
            Refusal::NoInstaller => {
                f.write_str("the release has no installer for this machine's architecture")
            }
            Refusal::NoPublisher => f.write_str(
                "the installer's Authenticode signature is required, and neither this updater nor the manifest names its publisher",
            ),
        }
    }
}

/// The decision, and the sequence number to remember (`None`: remember
/// nothing, the manifest was not acceptable).
pub fn decide<'a>(
    manifest: &'a Manifest,
    situation: &Situation<'a>,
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
    // the spare by the spare itself: the main key alone must not take away
    // the key that can replace it.
    if manifest.keys.spare != situation.trusted.spare_fingerprint
        && situation.signed_by != Role::Spare
    {
        return (Decision::Refuse(Refusal::SpareChangedWithoutSpare), None);
    }
    // The CI key signs routine releases only, never a change of keys, the
    // main key's included. (This limits the manifest, not the installer:
    // the CI key can offer one that does anything, as the main key can.
    // docs/updater.md, "The CI key".)
    if situation.signed_by == Role::Ci
        && manifest.keys.signing != situation.trusted.signing_fingerprint
    {
        return (Decision::Refuse(Refusal::KeysChangedByCiKey), None);
    }
    // Never lower than before, never far past the clock.
    let remember = Some(
        manifest
            .sequence
            .min(situation.now.saturating_add(AHEAD))
            .max(situation.remembered.unwrap_or(0)),
    );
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
        Some(installer) => {
            let authenticode = situation.require_authenticode || manifest.authenticode;
            // The name built in (signed releases' updaters have one). The
            // manifest's, which its signature covers, only for an updater
            // built without one (the unsigned versions, for the first
            // signed installers), or when the spare key signed it and names
            // one: only the spare can bring in a certificate under another
            // name.
            let publisher = if situation.publisher.is_empty()
                || (situation.signed_by == Role::Spare && !manifest.publisher.is_empty())
            {
                manifest.publisher.as_str()
            } else {
                situation.publisher
            };
            if authenticode && publisher.is_empty() {
                return (Decision::Refuse(Refusal::NoPublisher), remember);
            }
            (
                Decision::Install {
                    installer,
                    authenticode,
                    publisher,
                },
                remember,
            )
        }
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
            publisher: "",
            arch: "x64",
            now: 1_800_000_000,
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
                authenticode: false,
                publisher: "",
            }
        );
        assert_eq!(remember, Some(3));
        // Asked for by the manifest or by the build: Authenticode, for the
        // publisher built in or else the manifest's.
        let mut asking = example();
        asking.authenticode = true;
        asking.publisher = "Signed".into();
        assert!(matches!(
            decide(&asking, &situation(&trusted)).0,
            Decision::Install {
                authenticode: true,
                publisher: "Signed",
                ..
            }
        ));
        let built = Situation {
            require_authenticode: true,
            publisher: "Built",
            ..situation(&trusted)
        };
        assert!(matches!(
            decide(&manifest, &built).0,
            Decision::Install {
                authenticode: true,
                publisher: "Built",
                ..
            }
        ));
        assert!(matches!(
            decide(&asking, &built).0,
            Decision::Install {
                publisher: "Built",
                ..
            }
        ));
    }

    /// The main key cannot change the name built in; the spare key can.
    #[test]
    fn only_the_spare_key_names_another_publisher() {
        let trusted = Trusted::compiled();
        let mut renamed = example();
        renamed.authenticode = true;
        renamed.publisher = "Renamed".into();
        let built = Situation {
            require_authenticode: true,
            publisher: "Built",
            ..situation(&trusted)
        };
        assert!(matches!(
            decide(&renamed, &built).0,
            Decision::Install {
                publisher: "Built",
                ..
            }
        ));
        let by_spare = Situation {
            signed_by: Role::Spare,
            ..built
        };
        assert!(matches!(
            decide(&renamed, &by_spare).0,
            Decision::Install {
                publisher: "Renamed",
                ..
            }
        ));
        // A spare-signed manifest that names none keeps the name built in.
        let mut unnamed = renamed.clone();
        unnamed.publisher = String::new();
        assert!(matches!(
            decide(&unnamed, &by_spare).0,
            Decision::Install {
                publisher: "Built",
                ..
            }
        ));
    }

    #[test]
    fn refuses_authenticode_without_a_publisher_before_downloading() {
        let trusted = Trusted::compiled();
        let mut asking = example();
        asking.authenticode = true;
        assert_eq!(
            decide(&asking, &situation(&trusted)),
            (Decision::Refuse(Refusal::NoPublisher), Some(3))
        );
        let built = Situation {
            require_authenticode: true,
            ..situation(&trusted)
        };
        assert_eq!(
            decide(&example(), &built).0,
            Decision::Refuse(Refusal::NoPublisher)
        );
    }

    #[test]
    fn remembers_no_sequence_far_past_the_clock_and_none_lower() {
        let trusted = Trusted::compiled();
        let s = situation(&trusted);
        let mut far = example();
        far.sequence = 1_900_000_000;
        assert_eq!(decide(&far, &s).1, Some(s.now + AHEAD));
        // The next real manifest, a day and a bit later, is not older.
        let later = Situation {
            now: s.now + AHEAD + 60,
            remembered: Some(s.now + AHEAD),
            ..situation(&trusted)
        };
        let mut next = example();
        next.sequence = s.now + AHEAD + 30;
        assert_eq!(decide(&next, &later).1, Some(s.now + AHEAD + 30));
        // A clock that is behind never lowers what was remembered.
        let behind = Situation {
            now: 1_000,
            remembered: Some(2_000_000),
            ..situation(&trusted)
        };
        let mut newer = example();
        newer.sequence = 3_000_000;
        assert_eq!(decide(&newer, &behind).1, Some(2_000_000));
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
    fn the_ci_key_signs_routine_releases_only() {
        let trusted = Trusted::compiled();
        let by_ci = Situation {
            signed_by: Role::Ci,
            ..situation(&trusted)
        };
        assert!(matches!(
            decide(&example(), &by_ci),
            (Decision::Install { .. }, Some(3))
        ));
        let mut new_signing = example();
        new_signing.keys.signing = "SHA256:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB".into();
        assert_eq!(
            decide(&new_signing, &by_ci),
            (Decision::Refuse(Refusal::KeysChangedByCiKey), None)
        );
        let mut new_spare = example();
        new_spare.keys.spare = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into();
        assert_eq!(
            decide(&new_spare, &by_ci),
            (Decision::Refuse(Refusal::SpareChangedWithoutSpare), None)
        );
        // Like the main key, it cannot replace the publisher built in.
        let mut renamed = example();
        renamed.authenticode = true;
        renamed.publisher = "Renamed".into();
        let built = Situation {
            publisher: "Built",
            ..by_ci
        };
        assert!(matches!(
            decide(&renamed, &built).0,
            Decision::Install {
                publisher: "Built",
                ..
            }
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
