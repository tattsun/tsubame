//! The custom actions of tsubame's Windows installer.
//!
//! Windows Installer does most of the installation from the tables of the
//! package (`packaging/windows/installer/tsubame.wxs`): files, the sign-in
//! entry of the engine host, the Start menu, the entry in Settings > Apps.
//! The text service is registered by `regsvr32`, which calls the DLL's own
//! `DllRegisterServer` (Microsoft's documented way: `RegisterProfile`, not
//! registry entries written by hand). This DLL does the rest, which Windows
//! Installer cannot do by itself:
//!
//! * **an upgrade while programs have tsubame loaded**: the files they may
//!   hold are renamed before the new ones are written, the engine hosts are
//!   stopped (the text service starts the new one), and the old files are
//!   deleted when nothing holds them any more, or when Windows next starts.
//!   Without this Windows Installer would replace the DLL only at the next
//!   restart, and ask for one;
//! * **enabling tsubame for the user who installs it** (`InstallLayoutOrTip`,
//!   as Microsoft's requirements for input methods recommend), and taking it
//!   out of that user's keyboards when uninstalling;
//! * **the language of the installer's pages**: Japanese when the user's
//!   display language is, which Windows Installer's own registry search
//!   cannot tell (see [`japanese_pages`]);
//! * **what an engine host can leave behind**: the AppContainer profiles of
//!   inference processes whose host was killed at the wrong moment, for the
//!   user who installs or uninstalls, as that user; and the firewall rules
//!   that older versions added for the inference process.
//!
//! What runs with the installation's privileges (as the local system
//! account) touches only the installation directory, which the package
//! fixes to `tsubame` in Program Files and each action checks, the
//! machine's registry and firewall rules, and processes running from the
//! installation directory. Anything in a user's profile or registry is done
//! as that user, or not at all: an elevated action that followed paths a
//! user controls could be steered by that user into deleting or changing
//! what they may not (docs/installer.md, "What runs elevated").
//!
//! Every action logs what it did into the installation's log (`msiexec /l*v`)
//! and none of them fails the installation: each one's failure leaves a
//! working tsubame (at worst, Windows Installer replaces a file at the next
//! restart, or the user adds tsubame to their keyboards by hand).
//!
//! It is stored in the installer's Binary table and runs inside Windows
//! Installer only; it is not installed.

#[cfg(windows)]
mod actions;
pub mod files;

/// The text service's class identifier, as `crates/tsubame-tsf/src/guids.rs`
/// has it.
pub const CLSID: &str = "{5D2A4971-57DA-45F1-975C-4A413454E9F7}";

/// The text service's Japanese language profile, as `guids.rs` has it.
pub const PROFILE: &str = "{3517F251-76BE-44A2-81E0-D582196CAE09}";

/// What `InstallLayoutOrTip` is given: language, class and profile.
pub fn tip() -> String {
    format!("0411:{CLSID}{PROFILE}")
}

/// The names under which an engine host registers the AppContainer profile
/// of an inference process (`tsubame-ipc`, `worker/windows.rs`).
pub const PROFILE_PREFIX: &str = "tsubame.inference.";

/// The engine host's process id in the name of one of its profiles
/// (`tsubame.inference.<process id>.<count>`), if the name has one.
pub fn host_of(moniker: &str) -> Option<u32> {
    let prefix = moniker.get(..PROFILE_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(PROFILE_PREFIX) {
        return None;
    }
    let (pid, count) = moniker[PROFILE_PREFIX.len()..].split_once('.')?;
    count.parse::<u32>().ok()?;
    pid.parse().ok()
}

/// The programs of an installation that run on their own.
pub const PROGRAMS: [&str; 3] = ["tsubame-host.exe", "tsubame-infer.exe", SETTINGS];

/// The one of them with windows: what the user may be in the middle of.
pub const SETTINGS: &str = "tsubame-settings.exe";

/// Which of [`PROGRAMS`] a process runs, by its file's name (in lower
/// case): under that name, or under the one an earlier update gave the
/// file while the program ran ([`files::ASIDE`]).
pub fn program(name: &str) -> Option<&'static str> {
    PROGRAMS.into_iter().find(|program| {
        name.strip_prefix(program)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(files::ASIDE))
    })
}

/// Whether a program is stopped before the files are replaced or removed.
/// All are, but one: a newer version replacing this one (`upgrade`) leaves
/// the settings' windows open. Their file is renamed like any other that is
/// held, and what is being written in them stays; the settings window says
/// itself that it is of the version before (docs/updater.md).
pub fn is_stopped(program: &str, upgrade: bool) -> bool {
    !(upgrade && program == SETTINGS)
}

/// Whether the installer's pages are in Japanese (`PickLanguage`): the
/// display language the user chose, the first of the list Settings records
/// (`HKCU\Control Panel\Desktop`, `PreferredUILanguages`), when there is
/// one; else the display language Windows uses (`GetUserDefaultUILanguage`,
/// which also follows a policy, the machine's choice and the language
/// Windows was installed in). Windows reads the user's choice when they
/// sign in; the installer reads it at once, so a choice made since counts.
///
/// Windows Installer cannot find this out by itself: the choices are lists
/// (`REG_MULTI_SZ`), which a registry search hands to a property as text
/// that starts with a NUL, so a condition sees nothing.
pub fn japanese_pages(choice: Option<&str>, display: u16) -> bool {
    match choice {
        Some(name) => is_japanese_name(name),
        None => is_japanese(display),
    }
}

/// Whether a language name (`ja-JP`) is Japanese, of any region.
pub fn is_japanese_name(name: &str) -> bool {
    let name = name.trim();
    name.eq_ignore_ascii_case("ja")
        || name
            .get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case("ja-"))
}

/// Whether a language identifier (`LANGID`, as `GetUserDefaultUILanguage`
/// returns it) is Japanese, of any region: its primary language, the low
/// ten bits, is `LANG_JAPANESE` (0x11).
pub fn is_japanese(language: u16) -> bool {
    language & 0x3FF == 0x11
}

/// The firewall rules that older versions added for the inference
/// process, whose AppContainer needs none (install.ps1 removes them too).
pub const OLD_FIREWALL_RULES: [&str; 2] = ["tsubame-infer-out", "tsubame-infer-in"];

#[cfg(test)]
mod tests {
    use super::*;

    /// The identifiers must be the text service's own: a typo would enable
    /// nothing, silently.
    #[test]
    fn identifiers_are_the_text_services() {
        let guids = include_str!("../../../../crates/tsubame-tsf/src/guids.rs");
        assert!(guids.contains(&format!("\"{CLSID}\"")), "class");
        let profile = PROFILE.trim_matches(|c| c == '{' || c == '}');
        assert!(guids.contains(&format!("`{{{profile}}}`")), "profile");
    }

    #[test]
    fn programs_are_known_by_either_name() {
        assert_eq!(program("tsubame-host.exe"), Some("tsubame-host.exe"));
        assert_eq!(program("tsubame-settings.exe"), Some(SETTINGS));
        assert_eq!(program("tsubame-settings.exe.old-abc-1"), Some(SETTINGS));
        for other in [
            "tsubame-settings.exe.bak",
            "tsubame-settings",
            "tsubame-update.exe",
            "my-tsubame-host.exe",
        ] {
            assert_eq!(program(other), None, "{other}");
        }
    }

    /// An update leaves the settings' windows alone, and nothing else;
    /// uninstalling stops every program.
    #[test]
    fn only_an_update_leaves_the_settings_open() {
        for name in PROGRAMS {
            assert!(is_stopped(name, false), "{name}");
            assert_eq!(is_stopped(name, true), name != SETTINGS, "{name}");
        }
    }

    #[test]
    fn host_of_profiles() {
        assert_eq!(host_of("tsubame.inference.4321.0"), Some(4321));
        assert_eq!(host_of("TSUBAME.Inference.12.3"), Some(12));
        assert_eq!(host_of("tsubame.inference.12"), None);
        assert_eq!(host_of("tsubame.inference.x.1"), None);
        assert_eq!(host_of("tsubame.inference.1.x"), None);
        assert_eq!(host_of("other.inference.1.1"), None);
        assert_eq!(host_of("tsubame.infer"), None);
        assert_eq!(host_of("tsubame.inférence.1.1"), None);
    }

    #[test]
    fn japanese_of_any_region() {
        assert!(is_japanese(0x0411));
        assert!(is_japanese(0x0011));
        assert!(!is_japanese(0x0409));
        assert!(!is_japanese(0x0809));
        assert!(!is_japanese(0x0412));
        assert!(!is_japanese(0x0000));
        // A primary language (ten bits) that shares only its low byte.
        assert!(!is_japanese(0x0011 | 0x0200 | 0x0001));
    }

    #[test]
    fn japanese_names() {
        assert!(is_japanese_name("ja-JP"));
        assert!(is_japanese_name("JA-jp"));
        assert!(is_japanese_name("ja"));
        assert!(is_japanese_name("ja-Latn-JP"));
        assert!(!is_japanese_name("jv-Latn-ID"));
        assert!(!is_japanese_name("en-US"));
        assert!(!is_japanese_name("jam"));
        assert!(!is_japanese_name("j"));
        assert!(!is_japanese_name(""));
    }

    /// The user's choice comes first; Windows' display language only when
    /// there is none.
    #[test]
    fn the_users_choice_first() {
        assert!(japanese_pages(Some("ja-JP"), 0x0409));
        assert!(!japanese_pages(Some("en-US"), 0x0411));
        assert!(japanese_pages(None, 0x0411));
        assert!(!japanese_pages(None, 0x0409));
    }

    /// The prefix must be the one the engine host uses.
    #[test]
    fn profile_prefix_is_the_hosts() {
        let worker = include_str!("../../../../crates/tsubame-ipc/src/worker/windows.rs");
        assert!(worker.contains(&format!("\"{PROFILE_PREFIX}\"")), "prefix");
    }
}
