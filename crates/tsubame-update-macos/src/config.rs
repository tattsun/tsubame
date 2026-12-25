//! What the updater is built with, and where it keeps its files
//! ([`Config`]): the shipped program's, from what is compiled in; or, in a
//! test build (feature `test-config`), from an environment variable the
//! tests set.

use std::path::{Path, PathBuf};
use tsubame_update::keys::Trusted;
use tsubame_update::macos::{self, Addresses, Config, Policy};
use tsubame_update::version::Version;

/// The name the updater goes by on the Mac: its bundle and code signing
/// identifier (`TSUBAME_UPDATE_ID` in packaging/macos/ids.sh), so its App
/// Sandbox container's, its launchd agent's label, and its folders' names
/// in the container.
pub const ID: &str = "io.github.tattsun.tsubame.updater";

/// The domain of its preferences (`TSUBAME_UPDATE_DOMAIN`): the user's
/// switch and what the settings app shows. Not the program's own
/// identifier, whose preferences App Sandbox would keep inside its
/// container: both the updater and the settings app reach this domain in
/// `~/Library/Preferences` through the same exception of their
/// entitlements, and a configuration profile names it.
pub const DOMAIN: &str = "io.github.tattsun.tsubame.update";

/// The Team ID a package must be signed by, given at build time
/// (`TSUBAME_TEAM_ID`, as for the other programs of a release); `None` in
/// a development build, which checks for nothing on its own.
pub const TEAM_ID: Option<&str> = team_id(option_env!("TSUBAME_TEAM_ID"));

/// The Team ID in the program's file, whole, after a prefix of its own:
/// what `check-release.sh` and `sign-programs.sh` look for to tell that
/// the updater was built for the team (a development build has dashes in
/// its place). The compiler would otherwise fold the Team ID into the code
/// that copies it, and leave it nowhere in the file as one string; the
/// program reads its team from here at run time, so it stays.
pub static TEAM_MARK: [u8; 40] = team_mark(TEAM_ID);

const TEAM_MARK_PREFIX: &[u8; 30] = b"tsubame-update built for team ";

const fn team_mark(team: Option<&str>) -> [u8; 40] {
    let mut out = [b'-'; 40];
    let mut i = 0;
    while i < TEAM_MARK_PREFIX.len() {
        out[i] = TEAM_MARK_PREFIX[i];
        i += 1;
    }
    if let Some(team) = team {
        let bytes = team.as_bytes();
        let mut j = 0;
        while j < bytes.len() {
            out[TEAM_MARK_PREFIX.len() + j] = bytes[j];
            j += 1;
        }
    }
    out
}

/// The team the program was built for, read from [`TEAM_MARK`].
pub fn team() -> Option<String> {
    let mark = std::hint::black_box(&TEAM_MARK);
    let id = &mark[TEAM_MARK_PREFIX.len()..];
    if id.iter().all(|b| *b == b'-') {
        None
    } else {
        Some(String::from_utf8_lossy(id).into_owned())
    }
}

/// `raw`, if it is set and not empty; the build fails for a value that is
/// not a Team ID (as tsubame-ipc's signing.rs).
const fn team_id(raw: Option<&'static str>) -> Option<&'static str> {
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

/// The folders in the program's home folder (its container's, in App
/// Sandbox): the state, the log and the lock; and the package.
pub fn folders(home: &Path) -> (PathBuf, PathBuf) {
    let library = home.join("Library");
    (
        library.join("Application Support").join(ID),
        library.join("Caches").join(ID),
    )
}

/// The shipped program's configuration: GitHub, the keys compiled in, the
/// version it is, the team it was built for.
pub fn shipped(home: &Path) -> Config {
    let (state, downloads) = folders(home);
    Config {
        addresses: Addresses::github(),
        policy: Policy::GitHub,
        trusted: Trusted::compiled(),
        installed: Version::parse(tsubame_update::INSTALLED_VERSION)
            .expect("tsubame's own version is a version"),
        arch: macos::ARCH,
        team: team(),
        state,
        downloads,
        apple_checks: true,
        gate: macos::GATE,
        program: installed_file(macos::PROGRAM),
    }
}

/// Which file the program that runs is, if it is the installed one, at
/// `place`.
fn installed_file(place: &str) -> Option<String> {
    let running = std::env::current_exe().ok()?;
    macos::installed_file(&running, Path::new(place))
}

/// The environment variable that holds a test build's configuration.
#[cfg(feature = "test-config")]
pub const TEST_CONFIG: &str = "TSUBAME_UPDATE_TEST_CONFIG";

/// A test build's configuration, from the text of the environment
/// variable [`TEST_CONFIG`] (in App Sandbox, the program can read no file
/// of the test's): one `name value` per line. Its folders stay in its
/// container, as the shipped program's.
///
/// ```text
/// server http://127.0.0.1:8123     in place of https://github.com
/// signing ssh-rsa AAAA...          the keys to trust, made for the test
/// spare ssh-rsa AAAA...
/// team 0000000000                  the Team ID packages must be signed by
/// installed 0.1.0                  the version installed
/// apple-checks off                 skip pkgutil and Gatekeeper (to open a
///                                  package no Developer ID signed)
/// installer skip                   take the package as opened without
///                                  asking Installer ([`installer_skipped`])
/// gate 1                           check at every start once one is due
/// program /Library/...             where Installer puts the test's program
/// ```
#[cfg(feature = "test-config")]
pub fn from_test_file(
    text: &str,
    home: &Path,
    crypto: &dyn tsubame_update::sshsig::Crypto,
) -> Result<Config, String> {
    use tsubame_update::keys;
    let mut config = shipped(home);
    let mut signing = None;
    let mut spare = None;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (name, value) = line.split_once(' ').unwrap_or((line, ""));
        match name {
            "server" => {
                let origin = value.trim_end_matches('/');
                if !origin.starts_with("http://127.0.0.1:") {
                    return Err(format!("the test server must be on 127.0.0.1: {value}"));
                }
                let local = |path: &str| format!("{origin}{path}");
                let latest = "/tattsun/tsubame/releases/latest/download/";
                config.addresses = Addresses {
                    manifest: local(&format!("{latest}{}", tsubame_update::MACOS_MANIFEST_NAME)),
                    signature: local(&format!(
                        "{latest}{}.sig",
                        tsubame_update::MACOS_MANIFEST_NAME
                    )),
                    statement: local(&format!("{latest}{}", tsubame_update::STATEMENT_NAME)),
                    statement_signature: local(&format!(
                        "{latest}{}.sig",
                        tsubame_update::STATEMENT_NAME
                    )),
                };
                config.policy = Policy::Local(origin.to_string());
            }
            "signing" => signing = Some(keys::parse_line(value).map_err(|e| e.to_string())?),
            "spare" => spare = Some(keys::parse_line(value).map_err(|e| e.to_string())?),
            "team" => config.team = Some(value.to_string()),
            "installed" => {
                config.installed =
                    Version::parse(value).ok_or(format!("not a version: {value}"))?;
            }
            "apple-checks" => config.apple_checks = value != "off",
            // Read by installer_skipped, for the machine.
            "installer" if value == "skip" || value == "open" => {}
            "gate" => {
                config.gate = value
                    .parse()
                    .map_err(|_| format!("not a number: {value}"))?;
            }
            "program" => config.program = installed_file(value),
            _ => return Err(format!("not a line of the test configuration: {line}")),
        }
    }
    if config.policy == Policy::GitHub {
        return Err("a test configuration names its server".into());
    }
    if let (Some(signing), Some(spare)) = (signing, spare) {
        config.trusted = Trusted {
            signing_fingerprint: keys::fingerprint(&crypto.sha256(&signing.blob)),
            spare_fingerprint: keys::fingerprint(&crypto.sha256(&spare.blob)),
            signing,
            spare,
        };
    }
    Ok(config)
}

/// Whether a test build's configuration `text` says `installer skip`: the
/// package is then taken as opened without asking Installer, for the steps
/// of packaging/macos/ci-update.sh after its one real opening, which
/// macOS's own check at opening may hold for the test's unsigned package
/// (Installer is never skipped otherwise).
#[cfg(feature = "test-config")]
pub fn installer_skipped(text: &str) -> bool {
    text.lines().any(|line| line.trim_end() == "installer skip")
}

/// A test build's commands (`test-…`), which look at what the program
/// keeps in its container and what App Sandbox lets it reach, for
/// packaging/macos/ci-update.sh, which cannot look there itself:
///
/// ```text
/// test-state             print state.txt
/// test-set-state <text>  write it (`\n` for a line's end)
/// test-set-copy <text>   write its copy, state.copy.txt, alike
/// test-reset             delete the state and the downloads
/// test-downloads         the names of the files in the downloads folder
/// test-read <path>       whether the program can read a file or a folder
/// test-write <path>      whether it can make a file
/// test-assess <path>     what Gatekeeper says of installing a package, as
///                        the program asks it, and how check 5 reads it
///                        (macOS)
/// test-pkgutil <path>    what pkgutil says of it, run from the program
/// ```
#[cfg(feature = "test-config")]
pub fn test_command(config: &Config, command: &str, args: &[&str]) -> tsubame_update::macos::Ended {
    use std::fs;
    let ended = |code| tsubame_update::macos::Ended { code, status: None };
    let state = config.state.join("state.txt");
    match (command, args) {
        ("test-state", []) => match fs::read_to_string(&state) {
            Ok(text) => {
                print!("{text}");
                ended(0)
            }
            Err(error) => {
                println!("no state ({error})");
                ended(1)
            }
        },
        ("test-set-state" | "test-set-copy", [text]) => {
            let file = match command {
                "test-set-copy" => config.state.join("state.copy.txt"),
                _ => state,
            };
            let written = fs::create_dir_all(&config.state)
                .and_then(|()| fs::write(file, text.replace("\\n", "\n")));
            ended(i32::from(written.is_err()))
        }
        ("test-reset", []) => {
            let _ = fs::remove_dir_all(&config.state);
            let _ = fs::remove_dir_all(&config.downloads);
            ended(0)
        }
        ("test-downloads", []) => {
            let mut names: Vec<String> = fs::read_dir(&config.downloads)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            for name in names {
                println!("{name}");
            }
            println!("in {}", config.downloads.display());
            ended(0)
        }
        ("test-read", [path]) => {
            let path = Path::new(path);
            let read = if path.is_dir() {
                fs::read_dir(path).map(|_| ())
            } else {
                fs::read(path).map(|_| ())
            };
            match read {
                Ok(()) => println!("allowed: {}", path.display()),
                Err(error) => println!("denied: {} ({error})", path.display()),
            }
            ended(0)
        }
        ("test-write", [path]) => {
            match fs::write(path, b"written by the updater's test build\n") {
                Ok(()) => println!("allowed: {path}"),
                Err(error) => println!("denied: {path} ({error})"),
            }
            ended(0)
        }
        #[cfg(target_os = "macos")]
        ("test-assess", [path]) => {
            match tsubame_update::mac::assess(Path::new(path)) {
                Ok(assessment) => {
                    println!("{assessment:?}");
                    let team = config.team.as_deref().unwrap_or_default();
                    let verdict = tsubame_update::macos::gatekeeper_verdict(&assessment, team);
                    println!("read as: {verdict:?}");
                }
                Err(why) => println!("no assessment: {why}"),
            }
            ended(0)
        }
        #[cfg(target_os = "macos")]
        ("test-pkgutil", [path]) => {
            match tsubame_update::mac::pkgutil(Path::new(path)) {
                Ok(ran) => println!("{ran:?}"),
                Err(why) => println!("not run: {why}"),
            }
            ended(0)
        }
        _ => {
            eprintln!("not a test command: {command} {args:?}");
            ended(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_program_fetches_from_github_into_its_container() {
        let home = "/Users/someone/Library/Containers/io.github.tattsun.tsubame.updater/Data";
        let config = shipped(Path::new(home));
        assert_eq!(config.policy, Policy::GitHub);
        assert_eq!(config.addresses, Addresses::github());
        assert_eq!(
            config.state,
            Path::new(home).join("Library/Application Support/io.github.tattsun.tsubame.updater")
        );
        assert_eq!(
            config.downloads,
            Path::new(home).join("Library/Caches/io.github.tattsun.tsubame.updater")
        );
        assert!(config.apple_checks);
        assert_eq!(
            config.installed.to_string(),
            tsubame_update::INSTALLED_VERSION
        );
        assert_eq!(config.team.as_deref(), TEAM_ID);
        // The test is not the program Installer put in its place.
        assert_eq!(config.program, None);
    }

    #[test]
    fn the_team_is_in_the_file_whole() {
        let mark = String::from_utf8(TEAM_MARK.to_vec()).unwrap();
        assert!(mark.starts_with("tsubame-update built for team "), "{mark}");
        match TEAM_ID {
            Some(id) => assert!(mark.ends_with(id)),
            None => assert!(mark.ends_with("----------")),
        }
        assert_eq!(team().as_deref(), TEAM_ID);
        let built = team_mark(Some("ABCDE12345"));
        assert_eq!(&built[..], b"tsubame-update built for team ABCDE12345");
    }

    #[test]
    fn the_names_are_the_ones_ids_sh_names() {
        let ids = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/macos/ids.sh"),
        )
        .unwrap();
        for (name, value) in [
            ("TSUBAME_UPDATE_ID", ID),
            ("TSUBAME_UPDATE_DOMAIN", DOMAIN),
            ("TSUBAME_PKG_ID", macos::PACKAGE_ID),
        ] {
            assert!(
                ids.lines().any(|line| line == format!("{name}={value}")),
                "packaging/macos/ids.sh names another {name}"
            );
        }
        assert_ne!(ID, DOMAIN);
        // And where Installer puts the program (ci-pkg.sh installs the
        // package and looks there).
        let folder = ids
            .lines()
            .find_map(|line| line.strip_prefix("TSUBAME_INPUT_METHODS="))
            .unwrap()
            .trim_matches('"');
        let program = "tsubame.app/Contents/MacOS/tsubame-update";
        assert_eq!(macos::PROGRAM, format!("{folder}/{program}"));
    }

    #[cfg(feature = "test-config")]
    #[test]
    fn a_test_build_reads_its_configuration() {
        use tsubame_update::keys;
        let line = keys::SIGNING;
        let text = format!(
            "server http://127.0.0.1:8123/\nsigning {line}\nspare {}\nteam 0000000000\ninstalled 0.1.0\napple-checks off\n",
            keys::SPARE
        );
        struct Plain;
        impl tsubame_update::sshsig::Crypto for Plain {
            fn sha256(&self, _: &[u8]) -> [u8; 32] {
                [0; 32]
            }
            fn sha512(&self, _: &[u8]) -> [u8; 64] {
                [0; 64]
            }
            fn verify_rsa_sha512(&self, _: &keys::PublicKey, _: &[u8; 64], _: &[u8]) -> bool {
                false
            }
        }
        let config = from_test_file(&text, Path::new("/Users/x"), &Plain).unwrap();
        assert_eq!(
            config.addresses.manifest,
            "http://127.0.0.1:8123/tattsun/tsubame/releases/latest/download/tsubame-update-macos.json"
        );
        assert!(config.policy.allows(&config.addresses.statement).is_ok());
        assert!(config.policy.allows("http://localhost:8123/x").is_err());
        assert!(
            config
                .policy
                .allows(tsubame_update::MACOS_MANIFEST_URL)
                .is_err()
        );
        assert_eq!(
            config.policy.address(
                "https://github.com/tattsun/tsubame/releases/download/v0.2.0/tsubame-0.2.0-macos-arm64.pkg"
            ),
            "http://127.0.0.1:8123/tattsun/tsubame/releases/download/v0.2.0/tsubame-0.2.0-macos-arm64.pkg"
        );
        assert_eq!(config.team.as_deref(), Some("0000000000"));
        assert!(!config.apple_checks);
        assert!(!installer_skipped(&text));
        let skipping = format!("{text}installer skip\n");
        assert!(from_test_file(&skipping, Path::new("/Users/x"), &Plain).is_ok());
        assert!(installer_skipped(&skipping));
        // Not the program Installer put there.
        let elsewhere = format!("{text}program /usr/bin/env\n");
        let elsewhere = from_test_file(&elsewhere, Path::new("/Users/x"), &Plain).unwrap();
        assert_eq!(elsewhere.program, None);
        assert!(
            from_test_file(&format!("{text}installer maybe\n"), Path::new("/"), &Plain).is_err()
        );
        assert!(from_test_file("team X\n", Path::new("/"), &Plain).is_err());
        assert!(from_test_file("server https://example.com\n", Path::new("/"), &Plain).is_err());
    }
}
