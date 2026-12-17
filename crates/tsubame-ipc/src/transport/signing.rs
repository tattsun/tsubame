//! Who may be at the other end of the Mach service, by code signature
//! (macOS).
//!
//! The rule of the socket, the same user in the same login session, does
//! not tell tsubame's programs from any other program of the user's. On a
//! Mac that matters: a program of the user cannot read what is typed into
//! other programs until the user grants it Input Monitoring, and through
//! an input method's connection it could. So both ends of the Mach service
//! check the other's code signature (`xpc_connection_set_peer_code_signing_requirement`):
//! the input method and the settings app accept only tsubame's engine
//! host, and the host accepts only tsubame's own programs (the input
//! method, the settings app, and its own `status` command).
//!
//! **A release** is built with `TSUBAME_TEAM_ID` set to the Team ID of the
//! Developer ID it is signed with. The Team ID is given at build time on
//! the Mac that signs, and never kept in the repository. The requirement
//! then names Apple's anchor, the team and the program's identifier.
//!
//! **A development build** (no `TSUBAME_TEAM_ID`: CI, the testers'
//! package, a build of one's own) has no team to check. The input method
//! then requires the host's identifier and the hash of the host's code,
//! which `packaging/macos/sign-bundle.sh` writes into the bundle's
//! `Info.plist` when it signs the host ([`host_requirement`]). The host
//! can only check its clients' identifiers, which anyone can give a
//! program signed ad hoc. A development build says what it is
//! (`tsubame-host signing`, [`describe`]), and
//! `packaging/macos/check-release.sh` refuses it as a release.

/// The input method's code signing identifier: its bundle identifier
/// (`TSUBAME_BUNDLE_ID` in `packaging/macos/ids.sh`).
pub const INPUT_METHOD_ID: &str = "io.github.tattsun.inputmethod.tsubame";

/// The engine host's code signing identifier, given by
/// `packaging/macos/sign-bundle.sh` (`TSUBAME_HOST_ID` in `ids.sh`).
pub const HOST_ID: &str = "io.github.tattsun.tsubame.host";

/// The settings app's code signing identifier: its bundle identifier
/// (`TSUBAME_SETTINGS_ID` in `ids.sh`).
pub const SETTINGS_ID: &str = "io.github.tattsun.tsubame.settings";

/// The inference program's code signing identifier (`TSUBAME_INFER_ID` in
/// `ids.sh`). Not accepted at either end: it gets its pipe and nothing
/// else.
pub const INFER_ID: &str = "io.github.tattsun.tsubame.infer";

/// The Team ID of the Developer ID a release is signed with, given at
/// build time; `None` for a development build.
pub const TEAM_ID: Option<&str> = team(option_env!("TSUBAME_TEAM_ID"));

/// `raw`, if it is set and not empty. Fails the build for a value that
/// is not a Team ID (ten upper-case letters and digits), which could
/// otherwise change the meaning of the requirement it is put in.
const fn team(raw: Option<&'static str>) -> Option<&'static str> {
    let Some(raw) = raw else {
        return None;
    };
    if raw.is_empty() {
        return None;
    }
    let bytes = raw.as_bytes();
    assert!(
        bytes.len() == 10,
        "TSUBAME_TEAM_ID must be a Team ID: ten upper-case letters and digits"
    );
    let mut i = 0;
    while i < bytes.len() {
        assert!(
            bytes[i].is_ascii_uppercase() || bytes[i].is_ascii_digit(),
            "TSUBAME_TEAM_ID must be a Team ID: ten upper-case letters and digits"
        );
        i += 1;
    }
    Some(raw)
}

/// Whether this is a development build: no Team ID, identifiers only.
pub const fn is_development() -> bool {
    TEAM_ID.is_none()
}

/// The requirement, in Apple's code requirement language, that a program
/// signed with one of `identifiers` meets: with the team for a release,
/// by identifier alone for a development build.
pub fn requirement(identifiers: &[&str]) -> String {
    let named = identifiers
        .iter()
        .map(|id| format!("identifier \"{id}\""))
        .collect::<Vec<_>>()
        .join(" or ");
    match TEAM_ID {
        Some(team) => {
            format!(
                "anchor apple generic and certificate leaf[subject.OU] = \"{team}\" and ({named})"
            )
        }
        None => named,
    }
}

/// What the host requires of the programs that ask its Mach service for a
/// connection: tsubame's input method, its settings app, or the host's
/// own `status` command.
pub fn client_requirement() -> String {
    requirement(&[INPUT_METHOD_ID, SETTINGS_ID, HOST_ID])
}

/// What a program of tsubame requires of the Mach service it asks: the
/// engine host, and with `cdhash` (see [`valid_cdhash`]) that very build of
/// it. The input method gives the hash `packaging/macos/sign-bundle.sh`
/// wrote into its `Info.plist` when it signed the host, which keeps a
/// development build from accepting any program signed ad hoc with the
/// host's identifier.
pub fn host_requirement(cdhash: Option<&str>) -> String {
    let named = requirement(&[HOST_ID]);
    match cdhash {
        Some(hash) => format!("{named} and cdhash H\"{hash}\""),
        None => named,
    }
}

/// Whether `hash` is a code directory hash as `codesign` shows it: 40
/// lower-case hexadecimal digits.
pub fn valid_cdhash(hash: &str) -> bool {
    hash.len() == 40 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// One line on how this build checks signatures, for status output and
/// logs.
pub fn describe() -> String {
    match TEAM_ID {
        Some(team) => format!(
            "a release build of team {team}: both ends of the Mach service check that the \
             other is signed by the team"
        ),
        None => "a development build, not for release: no Team ID was built in, so the Mach \
                 service's host is checked by its identifier and the hash of its code, and \
                 its clients by their identifier alone"
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value of `NAME=value` in `packaging/macos/ids.sh`.
    fn id(name: &str) -> String {
        let ids = include_str!("../../../../packaging/macos/ids.sh");
        ids.lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")))
            .unwrap_or_else(|| panic!("ids.sh has no {name}"))
            .to_string()
    }

    #[test]
    fn the_identifiers_are_those_of_the_packaging_scripts() {
        assert_eq!(INPUT_METHOD_ID, id("TSUBAME_BUNDLE_ID"));
        assert_eq!(HOST_ID, id("TSUBAME_HOST_ID"));
        assert_eq!(INFER_ID, id("TSUBAME_INFER_ID"));
        assert_eq!(SETTINGS_ID, id("TSUBAME_SETTINGS_ID"));
        // macOS takes a bundle whose identifier has this for an input
        // method.
        assert!(!SETTINGS_ID.contains(".inputmethod."));
    }

    #[test]
    fn a_team_id_is_ten_letters_and_digits() {
        assert_eq!(team(None), None);
        assert_eq!(team(Some("")), None);
        assert_eq!(team(Some("A1B2C3D4E5")), Some("A1B2C3D4E5"));
    }

    #[test]
    fn requirements_name_the_programs_and_the_team() {
        let host = host_requirement(None);
        let clients = client_requirement();
        match TEAM_ID {
            Some(team) => {
                let anchor =
                    format!("anchor apple generic and certificate leaf[subject.OU] = \"{team}\"");
                assert!(host.starts_with(&anchor), "{host}");
                assert!(clients.starts_with(&anchor), "{clients}");
            }
            None => {
                assert_eq!(host, "identifier \"io.github.tattsun.tsubame.host\"");
                assert_eq!(
                    clients,
                    "identifier \"io.github.tattsun.inputmethod.tsubame\" \
                     or identifier \"io.github.tattsun.tsubame.settings\" \
                     or identifier \"io.github.tattsun.tsubame.host\""
                );
                assert!(describe().starts_with("a development build"));
            }
        }
        assert!(!clients.contains(INFER_ID));
        let hash = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            host_requirement(Some(hash)),
            format!("{host} and cdhash H\"{hash}\"")
        );
    }

    #[test]
    fn a_cdhash_is_forty_hexadecimal_digits() {
        assert!(valid_cdhash("0123456789abcdef0123456789abcdef01234567"));
        for bad in [
            "",
            "0123456789abcdef0123456789abcdef0123456",
            "0123456789abcdef0123456789abcdef012345678",
            "0123456789ABCDEF0123456789abcdef01234567",
            "0123456789abcdef0123456789abcdef0123456\"",
        ] {
            assert!(!valid_cdhash(bad), "{bad:?}");
        }
    }
}
