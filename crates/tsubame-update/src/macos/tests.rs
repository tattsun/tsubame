//! The Mac's updater with a fake machine: every check, in order, and
//! every refusal (docs/updater.md, "macOS"). The cryptography is the fake
//! of the other tests (signatures that are hashes); Apple's is tested on
//! macOS (tests/signatures.rs), and the whole program in CI with a
//! local server (scripts/macos-ci/frontend.sh, step `updater`).

use super::*;
use crate::keys::{CI_KEY_SERIAL_FLOOR, PublicKey};
use crate::manifest::tests::example_macos;
use crate::package::tests::product;
use crate::sshsig::tests::Fake;
use crate::sshsig::{MACOS_NAMESPACE, NAMESPACE};
use crate::statement::tests::{ci_key, fingerprint, sign, statement};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

const NOW: u64 = 1_797_900_000;
const TEAM: &str = "ABCDE12345";
/// The serial of the statement a release here has: the lowest this updater
/// accepts.
const SERIAL: u64 = CI_KEY_SERIAL_FLOOR;
const PACKAGE: &str = "tsubame-0.2.0-macos-arm64.pkg";
/// The fingerprint of a key no updater has.
const OTHER_KEY: &str = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const PACKAGE_URL: &str =
    "https://github.com/tattsun/tsubame/releases/download/v0.2.0/tsubame-0.2.0-macos-arm64.pkg";
/// The next release's.
const NEXT_URL: &str =
    "https://github.com/tattsun/tsubame/releases/download/v0.3.0/tsubame-0.3.0-macos-arm64.pkg";

fn good_pkgutil() -> Ran {
    Ran {
        success: true,
        output: format!(
            "Package \"{PACKAGE}\":\n   Status: signed by a developer certificate issued by Apple for distribution\n   Notarization: trusted by the Apple notary service\n   Signed with a trusted timestamp on: 2026-12-22 03:30:00 +0000\n   Certificate Chain:\n    1. Developer ID Installer: Example Owner ({TEAM})\n       Expires: 2031-12-01 00:00:00 +0000\n       SHA256 Fingerprint:\n           AB CD\n       ------------------------------------------------------------------------\n    2. Developer ID Certification Authority\n       Expires: 2031-09-17 00:00:00 +0000\n       ------------------------------------------------------------------------\n    3. Apple Root CA\n       Expires: 2035-02-09 21:40:36 +0000\n"
        ),
    }
}

fn good_assessment() -> Assessment {
    Assessment {
        verdict: Some(true),
        source: Some("Notarized Developer ID".into()),
        originator: Some(format!("Developer ID Installer: Example Owner ({TEAM})")),
        overridden: None,
        own_verdict: None,
    }
}

/// A machine whose network is a map of addresses to bodies.
struct FakeMachine {
    now: u64,
    bodies: HashMap<String, Vec<u8>>,
    /// Fetching fails with this.
    unreachable: Option<String>,
    /// Fetching this address alone fails.
    unreachable_at: Option<&'static str>,
    fetched: Vec<String>,
    pkgutil: Ran,
    assessment: Result<Assessment, String>,
    random: u64,
    opened: Vec<PathBuf>,
    open_fails: Option<String>,
    held_elsewhere: bool,
    /// The lock cannot be taken, whoever holds it.
    no_lock: bool,
    /// A folder made where the state's new file is to be, once the package
    /// is fetched or once Installer is opened: from then on the state
    /// cannot be written.
    blocks: Option<(Blocks, PathBuf)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Blocks {
    AtTheDownload,
    AtTheOpening,
}

impl FakeMachine {
    fn new() -> FakeMachine {
        FakeMachine {
            now: NOW,
            bodies: HashMap::new(),
            unreachable: None,
            unreachable_at: None,
            fetched: Vec::new(),
            pkgutil: good_pkgutil(),
            assessment: Ok(good_assessment()),
            random: 0,
            opened: Vec::new(),
            open_fails: None,
            held_elsewhere: false,
            no_lock: false,
            blocks: None,
        }
    }

    fn block(&self, now: Blocks) {
        if let Some((when, folder)) = &self.blocks
            && *when == now
        {
            fs::create_dir_all(folder).unwrap();
        }
    }
}

impl Machine for FakeMachine {
    fn now(&self) -> u64 {
        self.now
    }
    fn crypto(&self) -> &dyn Crypto {
        &Fake
    }
    fn fetch(&mut self, address: &str, limit: u64, into: &Path) -> Result<Fetched, String> {
        self.fetched.push(address.to_string());
        if let Some(why) = &self.unreachable {
            return Err(why.clone());
        }
        if self.unreachable_at == Some(address) {
            return Err("no answer".into());
        }
        match self.bodies.get(address) {
            None => Ok(Fetched::NotFound),
            Some(body) if body.len() as u64 > limit => {
                Err(format!("{address}: longer than {limit} bytes"))
            }
            Some(body) => {
                fs::write(into, body).unwrap();
                if address.ends_with(".pkg") {
                    self.block(Blocks::AtTheDownload);
                }
                Ok(Fetched::Body(body.len() as u64))
            }
        }
    }
    fn hash_file(&self, path: &Path) -> Result<([u8; 32], u64), String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        Ok((Fake.sha256(&bytes), bytes.len() as u64))
    }
    fn pkgutil(&self, _path: &Path) -> Result<Ran, String> {
        Ok(self.pkgutil.clone())
    }
    fn assess(&self, _path: &Path) -> Result<Assessment, String> {
        self.assessment.clone()
    }
    fn open_in_installer(&mut self, path: &Path) -> Result<(), String> {
        if let Some(why) = &self.open_fails {
            return Err(why.clone());
        }
        self.opened.push(path.to_path_buf());
        self.block(Blocks::AtTheOpening);
        Ok(())
    }
    fn lock(&mut self, _path: &Path) -> Result<bool, String> {
        match self.no_lock {
            true => Err("cannot be locked".into()),
            false => Ok(!self.held_elsewhere),
        }
    }
    fn random(&mut self) -> u64 {
        self.random
    }
}

/// A change to the release, what it is, and what the refusal says.
type Case = (&'static str, Box<dyn Fn(&mut World)>, &'static str);

/// A release on the fake network, and a configuration that reads it.
struct World {
    config: Config,
    machine: FakeMachine,
    ci: PublicKey,
    package: Vec<u8>,
    dir: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn scratch() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tsubame-update-macos-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

impl World {
    /// Version 0.2.0 offered to 0.1.0, signed by the CI key a statement
    /// (serial [`SERIAL`], by the main key) names.
    fn new() -> World {
        let dir = scratch();
        let package = product(PACKAGE_ID, "0.2.0");
        let mut manifest = example_macos();
        manifest.installers[0].size = package.len() as u64;
        manifest.installers[0].sha256 = Fake.sha256(&package);
        let ci = ci_key(0x71);
        let mut world = World {
            config: Config {
                addresses: Addresses::github(),
                policy: Policy::GitHub,
                trusted: Trusted::compiled(),
                installed: Version::parse("0.1.0").unwrap(),
                arch: "arm64",
                team: Some(TEAM.into()),
                state: dir.join("state"),
                downloads: dir.join("downloads"),
                apple_checks: true,
                gate: GATE,
                program: Some("100".into()),
            },
            machine: FakeMachine::new(),
            ci,
            package,
            dir,
        };
        world.publish(&manifest::render(&manifest), MACOS_NAMESPACE);
        world.state_statement(SERIAL, None);
        let package = world.package.clone();
        world.machine.bodies.insert(PACKAGE_URL.into(), package);
        world
    }

    /// The manifest, signed by the CI key in `namespace`.
    fn publish(&mut self, text: &str, namespace: &str) {
        let signature = sign(text.as_bytes(), &self.ci, namespace);
        self.machine
            .bodies
            .insert(crate::MACOS_MANIFEST_URL.into(), text.as_bytes().to_vec());
        self.machine
            .bodies
            .insert(crate::MACOS_SIGNATURE_URL.into(), signature);
    }

    /// The statement with `serial`, naming the CI key (or `key`), signed
    /// by the main key.
    fn state_statement(&mut self, serial: u64, key: Option<&str>) {
        let named = key.map_or_else(|| fingerprint(&self.ci), str::to_string);
        let text = crate::statement::render(&statement(serial, &named));
        let trusted = Trusted::compiled();
        let signature = sign(
            text.as_bytes(),
            &trusted.signing,
            crate::statement::NAMESPACE,
        );
        self.machine
            .bodies
            .insert(crate::STATEMENT_URL.into(), text.into_bytes());
        self.machine
            .bodies
            .insert(crate::STATEMENT_SIGNATURE_URL.into(), signature);
    }

    /// The manifest offers this package, and the release has it.
    fn offer(&mut self, package: Vec<u8>) {
        let mut manifest = example_macos();
        manifest.installers[0].size = package.len() as u64;
        manifest.installers[0].sha256 = Fake.sha256(&package);
        self.publish(&manifest::render(&manifest), MACOS_NAMESPACE);
        self.machine
            .bodies
            .insert(PACKAGE_URL.into(), package.clone());
        self.package = package;
    }

    /// Another release: this version, in a manifest with this number.
    fn release(&mut self, version: &str, sequence: u64) {
        self.package = product(PACKAGE_ID, version);
        let mut manifest = example_macos();
        manifest.version = Version::parse(version).unwrap();
        manifest.sequence = sequence;
        let installer = &mut manifest.installers[0];
        installer.name = Platform::Macos.installer_name(&manifest.version, "arm64");
        installer.url = Platform::Macos.installer_url(&manifest.version, "arm64");
        installer.size = self.package.len() as u64;
        installer.sha256 = Fake.sha256(&self.package);
        let url = installer.url.clone();
        self.publish(&manifest::render(&manifest), MACOS_NAMESPACE);
        self.machine.bodies.insert(url, self.package.clone());
    }

    /// The agent's run, this many days after the first.
    fn run_on_day(&mut self, day: u64) -> Ended {
        self.machine.now = NOW + day * BETWEEN;
        self.run()
    }

    /// One of the state's files, with this in it.
    fn put(&self, name: &str, text: &str) {
        fs::create_dir_all(&self.config.state).unwrap();
        fs::write(self.config.state.join(name), text).unwrap();
    }

    fn manifest_text(&self) -> String {
        String::from_utf8(self.machine.bodies[crate::MACOS_MANIFEST_URL].clone()).unwrap()
    }

    fn run(&mut self) -> Ended {
        run(
            &self.config,
            Mode::Scheduled { now: false },
            &mut self.machine,
        )
    }

    fn run_now(&mut self) -> Ended {
        run(
            &self.config,
            Mode::Scheduled { now: true },
            &mut self.machine,
        )
    }

    fn state(&self) -> MacState {
        MacState::parse(&fs::read_to_string(self.config.state.join("state.txt")).unwrap()).unwrap()
    }

    fn outcome(&self) -> Option<Outcome> {
        self.state().state.outcome
    }

    fn result(&self) -> String {
        self.state().state.result.unwrap_or_default()
    }

    fn downloaded(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.config.downloads)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

#[test]
fn opens_a_package_that_passes_every_check() {
    let mut world = World::new();
    let ended = world.run();
    assert_eq!(ended.code, 0, "{}", world.result());
    assert_eq!(
        world.outcome(),
        Some(Outcome::Offered),
        "{}",
        world.result()
    );
    let status = ended.status.unwrap();
    assert!(status.contains("outcome offered\n"), "{status}");
    assert!(status.contains("version 0.2.0\n"), "{status}");
    assert_eq!(
        world.machine.opened,
        vec![world.config.downloads.join(PACKAGE)]
    );
    assert_eq!(world.downloaded(), vec![PACKAGE.to_string()]);
    assert_eq!(
        fs::read(world.config.downloads.join(PACKAGE)).unwrap(),
        world.package
    );
    // What is remembered: the manifest's sequence and the statement's serial.
    let state = world.state();
    assert_eq!(state.state.sequence, Some(3));
    assert_eq!(state.state.key_serial, Some(SERIAL));
    assert_eq!(state.state.failures, 0);
    assert_eq!(state.checked_at, Some(NOW));
    // The log says each step.
    let log = fs::read_to_string(world.config.state.join("update.log")).unwrap();
    assert!(
        log.contains(&format!(
            "signed by the CI key that statement {SERIAL} names"
        )),
        "{log}"
    );
    assert!(log.contains(&format!("downloading {PACKAGE_URL}")), "{log}");
    assert!(
        log.contains("opening tsubame-0.2.0-macos-arm64.pkg in Installer"),
        "{log}"
    );
}

#[test]
fn checks_once_a_day_and_an_hour_after_github_was_not_reached() {
    let mut world = World::new();
    world.run();
    let fetched = world.machine.fetched.len();
    // Within the day: nothing at all.
    world.machine.now = NOW + BETWEEN - 1;
    assert_eq!(
        world.run(),
        Ended {
            code: 0,
            status: None
        }
    );
    assert_eq!(world.machine.fetched.len(), fetched);
    // A day on, due, but the gate holds this start back: nothing at all.
    world.machine.now = NOW + BETWEEN;
    world.machine.random = 1;
    assert_eq!(
        world.run(),
        Ended {
            code: 0,
            status: None
        }
    );
    assert_eq!(world.machine.fetched.len(), fetched);
    // The next start it lets through: checked again; the version opened
    // before waits to be installed, and is neither downloaded nor opened
    // again.
    world.machine.random = GATE;
    world.run();
    assert_eq!(world.outcome(), Some(Outcome::Offered));
    assert!(
        world.result().contains("waits to be installed"),
        "{}",
        world.result()
    );
    assert_eq!(
        world
            .machine
            .fetched
            .iter()
            .filter(|a| *a == PACKAGE_URL)
            .count(),
        1
    );
    assert_eq!(world.machine.opened.len(), 1);
    world.machine.random = 0;
    // GitHub not reached: the next check an hour later.
    world.machine.unreachable = Some("no connection".into());
    world.machine.now = NOW + 2 * BETWEEN;
    let ended = world.run();
    assert_eq!(ended.code, 1);
    assert_eq!(world.outcome(), Some(Outcome::CheckFailed));
    assert!(world.result().contains("no connection"));
    assert!(!due(&world.state(), NOW + 2 * BETWEEN + RETRY - 1));
    assert!(due(&world.state(), NOW + 2 * BETWEEN + RETRY));
    // The clock gone back: due.
    assert!(due(&world.state(), NOW));
    // By hand (`scheduled --now`): at once, and Installer opened again.
    world.machine.unreachable = None;
    world.machine.now = NOW + 2 * BETWEEN + 1;
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::Offered));
    assert_eq!(world.machine.opened.len(), 2);
    // Installed: up to date, the package gone, nothing waiting.
    world.config.installed = Version::parse("0.2.0").unwrap();
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::UpToDate));
    assert!(world.downloaded().is_empty());
    assert_eq!(world.state().offered, None);
}

#[test]
fn a_development_build_asks_nothing() {
    let mut world = World::new();
    world.config.team = None;
    assert_eq!(
        world.run_now(),
        Ended {
            code: 0,
            status: None
        }
    );
    assert!(world.machine.fetched.is_empty());
    assert!(!world.config.state.exists());
    // By hand, `check` says what is there, and opens nothing.
    let ended = run(&world.config, Mode::Check, &mut world.machine);
    assert_eq!(
        ended,
        Ended {
            code: 0,
            status: None
        }
    );
    assert!(world.machine.opened.is_empty());
    assert!(!world.config.state.exists());
}

#[test]
fn a_check_by_hand_downloads_and_remembers_nothing() {
    let mut world = World::new();
    let ended = run(&world.config, Mode::Check, &mut world.machine);
    assert_eq!(
        ended,
        Ended {
            code: 0,
            status: None
        }
    );
    assert!(!world.machine.fetched.iter().any(|a| a == PACKAGE_URL));
    assert!(world.machine.opened.is_empty());
    assert!(!world.config.state.exists() && !world.config.downloads.exists());
}

#[test]
fn says_when_the_release_has_no_manifest_or_no_signature() {
    let mut world = World::new();
    world.machine.bodies.remove(crate::MACOS_SIGNATURE_URL);
    assert_eq!(world.run_now().code, 0);
    assert_eq!(world.outcome(), Some(Outcome::NotSigned));
    world.machine.bodies.remove(crate::MACOS_MANIFEST_URL);
    assert_eq!(world.run_now().code, 0);
    assert_eq!(world.outcome(), Some(Outcome::NoRelease));
    assert!(world.machine.opened.is_empty());
}

/// Check 1, each refusal: the run ends there, nothing is downloaded.
#[test]
fn refuses_a_manifest_whose_signature_does_not_check() {
    let cases: Vec<Case> = vec![
        (
            "changed after it was signed",
            Box::new(|w: &mut World| {
                let signature = w.machine.bodies[crate::MACOS_SIGNATURE_URL].clone();
                let text = w
                    .manifest_text()
                    .replace("\"sequence\": 3", "\"sequence\": 4");
                w.machine
                    .bodies
                    .insert(crate::MACOS_MANIFEST_URL.into(), text.into_bytes());
                w.machine
                    .bodies
                    .insert(crate::MACOS_SIGNATURE_URL.into(), signature);
            }),
            "does not match",
        ),
        (
            "signed in the Windows manifest's namespace",
            Box::new(|w: &mut World| {
                let text = w.manifest_text();
                w.publish(&text, NAMESPACE);
            }),
            "namespace",
        ),
        (
            "no statement for a key that is not compiled in",
            Box::new(|w: &mut World| {
                w.machine.bodies.remove(crate::STATEMENT_URL);
            }),
            "no statement naming a CI key",
        ),
        (
            "a statement naming another key",
            Box::new(|w: &mut World| {
                let other = fingerprint(&ci_key(0x72));
                w.state_statement(SERIAL, Some(&other));
            }),
            "not the CI key the statement names",
        ),
        (
            "a statement that revokes the CI key",
            Box::new(|w: &mut World| w.state_statement(SERIAL + 1, Some(""))),
            "names no CI key",
        ),
        (
            "a statement the CI key signed itself",
            Box::new(|w: &mut World| {
                let text = crate::statement::render(&statement(SERIAL, &fingerprint(&w.ci)));
                let signature = sign(text.as_bytes(), &w.ci, crate::statement::NAMESPACE);
                w.machine
                    .bodies
                    .insert(crate::STATEMENT_SIGNATURE_URL.into(), signature);
            }),
            "statement naming the CI key is refused",
        ),
        (
            "a statement older than one seen",
            Box::new(|w: &mut World| {
                w.put("state.txt", "key-serial 5\nfailures 0\nchecked-at 1\n");
            }),
            "than one seen before (5)",
        ),
        (
            "the Windows manifest, signed for the Mac",
            Box::new(|w: &mut World| {
                let text = manifest::render(&crate::manifest::tests::example());
                w.publish(&text, MACOS_NAMESPACE);
            }),
            "the manifest's name is missing or wrong",
        ),
        (
            "an unreadable signature",
            Box::new(|w: &mut World| {
                w.machine
                    .bodies
                    .insert(crate::MACOS_SIGNATURE_URL.into(), b"junk".to_vec());
            }),
            "cannot be read",
        ),
    ];
    for (what, change, says) in cases {
        let mut world = World::new();
        change(&mut world);
        let ended = world.run_now();
        assert_eq!(ended.code, 1, "{what}");
        assert_eq!(
            world.outcome(),
            Some(Outcome::Refused),
            "{what}: {}",
            world.result()
        );
        assert!(world.result().contains(says), "{what}: {}", world.result());
        assert!(
            !world.machine.fetched.iter().any(|a| a == PACKAGE_URL),
            "{what}"
        );
        assert!(world.machine.opened.is_empty(), "{what}");
    }
}

#[test]
fn a_revoking_statement_is_remembered_though_the_manifest_is_refused() {
    let mut world = World::new();
    world.state_statement(4, Some(""));
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::Refused));
    assert_eq!(world.state().state.key_serial, Some(4));
    // The first statement again, naming the key: older than the one remembered.
    world.state_statement(SERIAL, None);
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::Refused));
    assert!(world.result().contains("older"), "{}", world.result());
}

/// Check 2: the version and the sequence number.
#[test]
fn installs_only_a_newer_version_from_a_manifest_not_older() {
    // The version installed: nothing to do, and an old package is cleared.
    let mut world = World::new();
    world.config.installed = Version::parse("0.2.0").unwrap();
    fs::create_dir_all(&world.config.downloads).unwrap();
    fs::write(
        world.config.downloads.join("tsubame-0.1.9-macos-arm64.pkg"),
        b"old",
    )
    .unwrap();
    assert_eq!(world.run_now().code, 0);
    assert_eq!(world.outcome(), Some(Outcome::UpToDate));
    assert!(world.downloaded().is_empty());
    assert!(!world.machine.fetched.iter().any(|a| a == PACKAGE_URL));

    // A newer one, but from an older manifest than one seen.
    let mut world = World::new();
    world.put("state.txt", "sequence 9\nfailures 0\nchecked-at 1\n");
    assert_eq!(world.run_now().code, 1);
    assert_eq!(world.outcome(), Some(Outcome::NotInstalled));
    assert!(
        world.result().contains("older (number 3)"),
        "{}",
        world.result()
    );
    assert_eq!(world.state().state.sequence, Some(9));

    // Too old for the version offered: only a person can install it.
    let mut world = World::new();
    let text = world.manifest_text().replace(
        "\"minimum_version\": \"0.1.0\"",
        "\"minimum_version\": \"0.1.5\"",
    );
    world.publish(&text, MACOS_NAMESPACE);
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::InstallByHand));
    assert!(
        world.result().contains("install it by hand"),
        "{}",
        world.result()
    );

    // The CI key may not change keys.
    for (key, says) in [
        (crate::keys::SIGNING_FINGERPRINT, "changes keys"),
        (crate::keys::SPARE_FINGERPRINT, "changes the spare key"),
    ] {
        let mut world = World::new();
        let text = world.manifest_text().replace(key, OTHER_KEY);
        world.publish(&text, MACOS_NAMESPACE);
        world.run_now();
        assert_eq!(world.outcome(), Some(Outcome::InstallByHand));
        assert!(world.result().contains(says), "{}", world.result());
        assert_eq!(world.state().state.sequence, None);
        assert!(world.machine.opened.is_empty());
        // Said also by hand, which remembers nothing.
        let ended = run(&world.config, Mode::Check, &mut world.machine);
        assert_eq!(ended.code, 1);
    }
}

/// The first release after the main key was replaced, to a version that
/// knows the old one. Its statement signed by the spare, which both know:
/// it says to install by hand. Signed by the new key: refused, and how long
/// that lasts is kept.
#[test]
fn a_replaced_main_key_is_said() {
    let mut world = World::new();
    let text = world
        .manifest_text()
        .replace(crate::keys::SIGNING_FINGERPRINT, OTHER_KEY);
    world.publish(&text, MACOS_NAMESPACE);
    let named = crate::statement::render(&statement(SERIAL + 1, &fingerprint(&world.ci)));
    let signed_by = |world: &mut World, key: &PublicKey| {
        let signature = sign(named.as_bytes(), key, crate::statement::NAMESPACE);
        let bodies = &mut world.machine.bodies;
        bodies.insert(crate::STATEMENT_URL.into(), named.clone().into_bytes());
        bodies.insert(crate::STATEMENT_SIGNATURE_URL.into(), signature);
    };
    signed_by(&mut world, &ci_key(0x73));
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::Refused));
    let first = Some(state::utc(NOW));
    assert_eq!(world.state().state.failing_since, first);
    world.machine.now = NOW + BETWEEN;
    world.run();
    assert_eq!(world.state().state.failing_since, first);
    signed_by(&mut world, &Trusted::compiled().spare);
    world.run_now();
    assert_eq!(
        world.outcome(),
        Some(Outcome::InstallByHand),
        "{}",
        world.result()
    );
    assert_eq!(world.state().state.key_serial, Some(SERIAL + 1));
    assert_eq!(world.state().state.failing_since, None);
    assert!(world.machine.opened.is_empty());
}

/// Since when the checks have come to nothing: kept over them, whatever
/// each came to, shown to the settings app, and gone with the first that
/// comes to something.
#[test]
fn keeps_since_when_the_checks_come_to_nothing() {
    let mut world = World::new();
    world.machine.unreachable = Some("no connection".into());
    let ended = world.run();
    let since = format!("failing-since {}\n", state::utc(NOW));
    assert!(ended.status.unwrap().contains(&since));
    world.machine.unreachable = None;
    let signature = world.machine.bodies.remove(crate::MACOS_SIGNATURE_URL);
    for (day, change, outcome) in [
        (1, None, Outcome::NotSigned),
        (2, signature, Outcome::NotInstalled),
    ] {
        if let Some(signature) = change {
            let bodies = &mut world.machine.bodies;
            bodies.insert(crate::MACOS_SIGNATURE_URL.into(), signature);
            world.machine.pkgutil.output = "Status: no signature\n".into();
        }
        world.machine.now = NOW + day * BETWEEN;
        let ended = world.run();
        assert_eq!(world.outcome(), Some(outcome), "{}", world.result());
        assert!(ended.status.unwrap().contains(&since), "{day}");
    }
    // A start that is not due changes nothing.
    assert_eq!(world.run().status, None);
    world.machine.pkgutil = good_pkgutil();
    world.machine.now = NOW + 3 * BETWEEN;
    let ended = world.run();
    assert_eq!(world.outcome(), Some(Outcome::Offered));
    assert!(!ended.status.unwrap().contains("failing-since"));
    assert_eq!(world.state().state.failing_since, None);
    // A clock that was set back: since the check that says so.
    let mut world = World::new();
    world.machine.unreachable = Some("no connection".into());
    world.run();
    world.machine.now = NOW - BETWEEN;
    world.run();
    let state = world.state().state;
    assert_eq!(state.failing_since, Some(state::utc(NOW - BETWEEN)));
}

/// Check 3: a package that is not the manifest's, counted.
#[test]
fn refuses_a_package_that_does_not_match() {
    let cases: Vec<Case> = vec![
        (
            "shorter",
            Box::new(|w: &mut World| {
                let mut body = w.package.clone();
                body.pop();
                w.machine.bodies.insert(PACKAGE_URL.into(), body);
            }),
            "bytes, the manifest says",
        ),
        (
            "another of the same size",
            Box::new(|w: &mut World| {
                let mut body = w.package.clone();
                body[0] ^= 1;
                w.machine.bodies.insert(PACKAGE_URL.into(), body);
            }),
            "SHA-256",
        ),
    ];
    for (what, change, says) in cases {
        let mut world = World::new();
        change(&mut world);
        assert_eq!(world.run_now().code, 1, "{what}");
        assert_eq!(world.outcome(), Some(Outcome::NotInstalled), "{what}");
        assert!(world.result().contains(says), "{what}: {}", world.result());
        assert_eq!(world.state().state.failures, 1, "{what}");
        assert!(
            world.downloaded().is_empty(),
            "{what}: {:?}",
            world.downloaded()
        );
        assert!(world.machine.opened.is_empty(), "{what}");
    }
}

/// A package that is not there, or whose download stops at the manifest's
/// size, is no refusal: however many days it lasts, the version is opened
/// once its package is there.
#[test]
fn a_package_that_is_not_there_is_not_counted() {
    type Change = fn(&mut World);
    let changes: [(&str, Change); 2] = [
        ("not in the release", |w| {
            w.machine.bodies.remove(PACKAGE_URL);
        }),
        ("longer than", |w| {
            let mut body = w.package.clone();
            body.push(0);
            w.machine.bodies.insert(PACKAGE_URL.into(), body);
        }),
    ];
    for (says, change) in changes {
        let mut world = World::new();
        change(&mut world);
        for day in 0..5 {
            assert_eq!(world.run_on_day(day).code, 1, "{says}");
            assert_eq!(world.outcome(), Some(Outcome::NotInstalled), "{says}");
            assert!(world.result().contains(says), "{}", world.result());
            assert_eq!(world.state().state.failures, 0, "{says}");
            assert_eq!(world.state().failed_sequence, None, "{says}");
            assert!(world.downloaded().is_empty(), "{:?}", world.downloaded());
        }
        assert!(world.machine.opened.is_empty(), "{says}");
        let package = world.package.clone();
        world.machine.bodies.insert(PACKAGE_URL.into(), package);
        assert_eq!(world.run_on_day(5).code, 0, "{says}");
        assert_eq!(world.outcome(), Some(Outcome::Offered), "{says}");
        assert_eq!(world.machine.opened.len(), 1, "{says}");
    }
    // It clears no count either: two refusals and a day without the
    // package are still two.
    let mut world = World::new();
    world.machine.pkgutil.output = "Status: no signature\n".into();
    world.run_on_day(0);
    world.run_on_day(1);
    world.machine.bodies.remove(PACKAGE_URL);
    world.run_on_day(2);
    assert_eq!(world.state().state.failures, 2);
    assert_eq!(world.state().failed_sequence, Some(3));
}

/// A version opened in Installer waits there for a person: the next
/// version does not take its package away, whatever becomes of its own.
#[test]
fn keeps_the_package_that_waits_in_installer() {
    let next = "tsubame-0.3.0-macos-arm64.pkg";
    let both = vec![PACKAGE.to_string(), next.to_string()];
    let waiting = || {
        let mut world = World::new();
        world.run_on_day(0);
        assert_eq!(world.state().offered.as_deref(), Some("0.2.0"));
        world.release("0.3.0", 4);
        world
    };
    let mut world = waiting();
    let first = fs::read(world.config.downloads.join(PACKAGE)).unwrap();
    world.run_on_day(1);
    assert_eq!(world.outcome(), Some(Outcome::Offered));
    assert_eq!(world.machine.opened.len(), 2);
    assert_eq!(world.downloaded(), both);
    let kept = fs::read(world.config.downloads.join(PACKAGE)).unwrap();
    assert_eq!(kept, first);
    world.run_on_day(2);
    assert_eq!(world.machine.opened.len(), 2);
    assert_eq!(world.downloaded(), both);
    // Never more than the last two.
    world.release("0.4.0", 5);
    world.run_on_day(3);
    assert_eq!(
        world.downloaded(),
        vec![next.to_string(), "tsubame-0.4.0-macos-arm64.pkg".into()]
    );
    // Installed: nothing is kept.
    world.config.installed = Version::parse("0.4.0").unwrap();
    world.run_on_day(4);
    assert_eq!(world.outcome(), Some(Outcome::UpToDate));
    assert!(world.downloaded().is_empty());

    // The next one refused, not there, or not to be read.
    type Change = fn(&mut World);
    let changes: [(Change, usize); 4] = [
        (
            |w| w.machine.pkgutil.output = "Status: no signature\n".into(),
            1,
        ),
        (|w| w.machine.unreachable_at = Some(NEXT_URL), 1),
        (|w| drop(w.machine.bodies.remove(NEXT_URL)), 1),
        (|w| w.machine.assessment = Err("no answer".into()), 2),
    ];
    for (change, left) in changes {
        let mut world = waiting();
        change(&mut world);
        assert_eq!(world.run_on_day(1).code, 1);
        assert_eq!(world.downloaded(), both[..left], "{}", world.result());
        assert_eq!(world.state().offered.as_deref(), Some("0.2.0"));
        assert_eq!(world.machine.opened.len(), 1);
    }

    // A package goes that waits no more: refused when it is checked again,
    // of a version newer than the release's now, or installed.
    let mut world = World::new();
    world.run_on_day(0);
    world.machine.pkgutil.output = "Status: no signature\n".into();
    world.run_now();
    assert!(world.downloaded().is_empty());
    let mut world = waiting();
    world.run_on_day(1);
    world.release("0.2.5", 5);
    world.run_on_day(2);
    let now = vec!["tsubame-0.2.5-macos-arm64.pkg".to_string()];
    assert_eq!(world.downloaded(), now);
    let mut world = waiting();
    world.config.installed = Version::parse("0.2.0").unwrap();
    world.run_on_day(1);
    assert_eq!(world.downloaded(), vec![next.to_string()]);
}

/// Two versions wait in Installer, and the older one is installed, or
/// installed last: the newer one is opened again, once.
#[test]
fn opens_a_version_again_after_another_was_installed() {
    let mut world = World::new();
    world.run_on_day(0);
    world.release("0.3.0", 4);
    world.run_on_day(1);
    assert_eq!(world.machine.opened.len(), 2);
    assert_eq!(world.state().offered_to.as_deref(), Some("0.1.0"));
    world.config.installed = Version::parse("0.2.0").unwrap();
    for day in 2..5 {
        world.run_on_day(day);
        assert_eq!(world.outcome(), Some(Outcome::Offered));
        assert_eq!(world.machine.opened.len(), 3, "{day}");
    }
    let newest = world.config.downloads.join("tsubame-0.3.0-macos-arm64.pkg");
    assert_eq!(world.machine.opened.last(), Some(&newest));
    assert_eq!(world.state().offered_to.as_deref(), Some("0.2.0"));
    // The same version installed again changes nothing.
    world.config.program = Some("101".into());
    world.run_on_day(5);
    assert_eq!(world.machine.opened.len(), 3);
    // Up to date: nothing is remembered as opened.
    world.config.installed = Version::parse("0.3.0").unwrap();
    world.run_on_day(6);
    assert_eq!(world.outcome(), Some(Outcome::UpToDate));
    assert_eq!(
        (world.state().offered, world.state().offered_to),
        (None, None)
    );
}

/// Checks 4 and 5, in that order, each refusal counted.
#[test]
fn refuses_a_package_apple_does_not_vouch_for() {
    let mut world = World::new();
    world.machine.pkgutil = Ran {
        success: false,
        output: format!("Package \"{PACKAGE}\":\n   Status: no signature\n"),
    };
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::NotInstalled));
    assert!(
        world
            .result()
            .contains("pkgutil: the package's signature does not check (no signature)"),
        "{}",
        world.result()
    );
    assert_eq!(world.state().state.failures, 1);
    assert!(world.downloaded().is_empty());

    let mut world = World::new();
    world.machine.assessment = Ok(Assessment {
        verdict: Some(false),
        source: Some("Unnotarized Developer ID".into()),
        ..good_assessment()
    });
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::NotInstalled));
    assert!(
        world
            .result()
            .contains("Gatekeeper: the package is not accepted (source: Unnotarized Developer ID)"),
        "{}",
        world.result()
    );
    assert!(world.machine.opened.is_empty());

    // What they say that this version cannot read is no refusal: not
    // counted, the package kept for the next check, which reads it again.
    for (pkgutil, assessment) in [
        (
            Ran {
                success: true,
                output: "Status: signed in a new way\n".into(),
            },
            Ok(good_assessment()),
        ),
        (good_pkgutil(), Err("syspolicyd did not answer".into())),
        (
            good_pkgutil(),
            Ok(Assessment {
                verdict: Some(true),
                source: None,
                ..good_assessment()
            }),
        ),
    ] {
        let mut world = World::new();
        world.machine.pkgutil = pkgutil;
        world.machine.assessment = assessment;
        assert_eq!(world.run_now().code, 1);
        assert_eq!(
            world.outcome(),
            Some(Outcome::CannotCheck),
            "{}",
            world.result()
        );
        assert!(
            world.result().contains("could not be checked"),
            "{}",
            world.result()
        );
        assert_eq!(world.state().state.failures, 0);
        assert_eq!(world.downloaded(), vec![PACKAGE.to_string()]);
        assert!(world.machine.opened.is_empty());
        // Read again next time, from the package kept.
        world.machine.pkgutil = good_pkgutil();
        world.machine.assessment = Ok(good_assessment());
        world.run_now();
        assert_eq!(world.outcome(), Some(Outcome::Offered));
        assert_eq!(
            world
                .machine
                .fetched
                .iter()
                .filter(|a| *a == PACKAGE_URL)
                .count(),
            1
        );
    }

    // A test build told so asks neither.
    let mut world = World::new();
    world.config.apple_checks = false;
    world.machine.pkgutil = Ran {
        success: false,
        output: String::new(),
    };
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::Offered));
}

#[test]
fn waits_after_three_refused_packages_and_installer_not_opening_is_no_failure() {
    let mut world = World::new();
    world.machine.pkgutil = Ran {
        success: false,
        output: "Status: no signature\n".into(),
    };
    for day in 0..3 {
        world.machine.now = NOW + day * BETWEEN;
        world.run();
    }
    assert_eq!(world.state().state.failures, 3);
    assert_eq!(world.state().failed_sequence, Some(3));
    // The same release: the manifest is checked every day, the package
    // not downloaded again.
    let packages = |world: &World| {
        world
            .machine
            .fetched
            .iter()
            .filter(|a| *a == PACKAGE_URL)
            .count()
    };
    let before = packages(&world);
    world.machine.now = NOW + 3 * BETWEEN;
    assert_eq!(world.run().code, 0);
    assert_eq!(world.outcome(), Some(Outcome::Waiting));
    assert_eq!(packages(&world), before);
    assert!(
        world
            .machine
            .fetched
            .contains(&crate::MACOS_MANIFEST_URL.to_string())
    );
    // A new manifest (the release fixed, or the next one) starts again.
    let text = world
        .manifest_text()
        .replace("\"sequence\": 3", "\"sequence\": 4");
    world.publish(&text, MACOS_NAMESPACE);
    world.machine.now = NOW + 4 * BETWEEN;
    world.run();
    assert_eq!(packages(&world), before + 1);
    assert_eq!(world.state().state.failures, 1);
    assert_eq!(world.state().failed_sequence, Some(4));
    // By hand it tries; a package that passes clears the count.
    world.machine.pkgutil = good_pkgutil();
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::Offered));
    assert_eq!(world.state().state.failures, 0);
    assert_eq!(world.state().failed_sequence, None);

    let mut world = World::new();
    world.machine.open_fails = Some("no Installer".into());
    assert_eq!(world.run_now().code, 1);
    assert_eq!(world.outcome(), Some(Outcome::NotInstalled));
    assert!(
        world
            .result()
            .contains("Installer could not be opened (no Installer)")
    );
    assert_eq!(world.state().state.failures, 0);
    // The checked package stays for the next run.
    assert_eq!(world.downloaded(), vec![PACKAGE.to_string()]);
}

#[test]
fn stops_for_another_run() {
    let mut world = World::new();
    world.machine.held_elsewhere = true;
    assert_eq!(
        world.run_now(),
        Ended {
            code: 0,
            status: None
        }
    );
    assert!(world.machine.fetched.is_empty());
}

/// The statement comes before the manifest: its serial is remembered
/// whatever the release has or lacks besides, and holds from then on.
#[test]
fn remembers_the_statement_of_a_release_without_a_signed_manifest() {
    let without = |addresses: &'static [&str], outcome, code| {
        let mut world = World::new();
        let release = world.machine.bodies.clone();
        world.state_statement(SERIAL + 1, Some(""));
        for address in addresses {
            world.machine.bodies.remove(*address);
        }
        assert_eq!(world.run_now().code, code);
        assert_eq!(world.outcome(), Some(outcome), "{}", world.result());
        assert_eq!(
            world.state().state.key_serial,
            Some(SERIAL + 1),
            "{addresses:?}"
        );
        // The first statement again, with the manifest of the key it names.
        world.machine.bodies = release;
        assert_eq!(world.run_now().code, 1);
        assert_eq!(world.outcome(), Some(Outcome::Refused));
        assert!(world.result().contains(&format!("older (number {SERIAL})")));
        assert!(world.machine.opened.is_empty());
    };
    let both = &[crate::MACOS_MANIFEST_URL, crate::MACOS_SIGNATURE_URL];
    without(both, Outcome::NoRelease, 0);
    without(&[crate::MACOS_SIGNATURE_URL], Outcome::NotSigned, 0);

    // Also when the manifest cannot be fetched.
    for address in [crate::MACOS_MANIFEST_URL, crate::MACOS_SIGNATURE_URL] {
        let mut world = World::new();
        world.state_statement(SERIAL + 1, None);
        world.machine.unreachable_at = Some(address);
        assert_eq!(world.run_now().code, 1);
        assert_eq!(world.outcome(), Some(Outcome::CheckFailed));
        assert_eq!(world.state().state.key_serial, Some(SERIAL + 1));
    }
    // A check by hand remembers nothing.
    let mut world = World::new();
    world.machine.bodies.remove(crate::MACOS_MANIFEST_URL);
    run(&world.config, Mode::Check, &mut world.machine);
    assert!(!world.config.state.exists());
}

/// A statement that cannot be fetched ends the check, whoever signed the
/// manifest; one that neither key compiled in signed, or an older one,
/// changes no number and lets no manifest through.
#[test]
fn a_statement_that_cannot_be_used_lets_nothing_through() {
    for address in [crate::STATEMENT_URL, crate::STATEMENT_SIGNATURE_URL] {
        for manifest in [true, false] {
            let mut world = World::new();
            if !manifest {
                world.machine.bodies.remove(crate::MACOS_MANIFEST_URL);
            }
            world.machine.unreachable_at = Some(address);
            assert_eq!(world.run_now().code, 1, "{address}");
            assert_eq!(world.outcome(), Some(Outcome::CheckFailed), "{address}");
            assert_eq!(world.state().state.key_serial, None);
            assert!(world.machine.opened.is_empty());
        }
    }
    type Change = fn(&mut World);
    let changes: [(&str, Change); 4] = [
        ("signed by the CI key", |w| {
            let text = crate::statement::render(&statement(9, &fingerprint(&w.ci)));
            let signature = sign(text.as_bytes(), &w.ci, crate::statement::NAMESPACE);
            let bodies = &mut w.machine.bodies;
            bodies.insert(crate::STATEMENT_URL.into(), text.into_bytes());
            bodies.insert(crate::STATEMENT_SIGNATURE_URL.into(), signature);
        }),
        ("changed after it was signed", |w| {
            let text = crate::statement::render(&statement(9, &fingerprint(&w.ci)));
            let bodies = &mut w.machine.bodies;
            bodies.insert(crate::STATEMENT_URL.into(), text.into_bytes());
        }),
        ("without its signature", |w| {
            w.machine.bodies.remove(crate::STATEMENT_SIGNATURE_URL);
        }),
        ("older than one seen", |w| w.state_statement(4, None)),
    ];
    for (what, change) in changes {
        for manifest in [true, false] {
            let mut world = World::new();
            world.put("state.txt", "key-serial 5\nfailures 0\nchecked-at 1\n");
            change(&mut world);
            let expected = if manifest {
                Outcome::Refused
            } else {
                world.machine.bodies.remove(crate::MACOS_MANIFEST_URL);
                Outcome::NoRelease
            };
            world.run_now();
            assert_eq!(
                world.outcome(),
                Some(expected),
                "{what}: {}",
                world.result()
            );
            assert_eq!(world.state().state.key_serial, Some(5), "{what}");
            assert!(world.machine.opened.is_empty(), "{what}");
        }
    }
}

/// Check 6: tsubame's own installer package, of the version offered.
#[test]
fn opens_only_tsubames_package_of_the_version_offered() {
    for (package, says) in [
        (product(PACKAGE_ID, "0.1.9"), "is of version 0.1.9"),
        (product(PACKAGE_ID, "0.3.0"), "is of version 0.3.0"),
        (product(PACKAGE_ID, "0.2.0.1"), "is of version 0.2.0.1"),
        (
            product("io.github.tattsun.tsubame.uninstall", "0.2.0"),
            "not tsubame's installer package",
        ),
    ] {
        let mut world = World::new();
        world.offer(package);
        assert_eq!(world.run_now().code, 1, "{says}");
        assert_eq!(world.outcome(), Some(Outcome::NotInstalled), "{says}");
        assert!(world.result().contains(says), "{}", world.result());
        // Refused, so counted and deleted.
        assert_eq!(world.state().state.failures, 1);
        assert!(world.downloaded().is_empty() && world.machine.opened.is_empty());
    }
    // One that cannot be read: not opened, not counted, kept.
    let mut cut = product(PACKAGE_ID, "0.2.0");
    cut.pop();
    for package in [cut, b"a package of another kind altogether".to_vec()] {
        let mut world = World::new();
        world.offer(package);
        assert_eq!(world.run_now().code, 1);
        assert_eq!(
            world.outcome(),
            Some(Outcome::CannotCheck),
            "{}",
            world.result()
        );
        assert!(world.result().contains("what the package is"));
        assert_eq!(world.state().state.failures, 0);
        assert_eq!(world.downloaded(), vec![PACKAGE.to_string()]);
        assert!(world.machine.opened.is_empty());
    }
    // Read only once Apple's checks passed: theirs is the refusal.
    let mut world = World::new();
    world.offer(product("another", "0.2.0"));
    world.machine.pkgutil.output = "Status: no signature\n".into();
    world.run_now();
    assert!(world.result().contains("pkgutil: "), "{}", world.result());
    // A test build that asks neither still reads what the package is.
    let mut world = World::new();
    world.config.apple_checks = false;
    world.offer(product("another", "0.2.0"));
    world.run_now();
    assert!(world.result().contains("not tsubame's"));
}

/// The state cut anywhere, empty, or with a line that cannot be read: the
/// numbers come from its copy, and both are whole again after the run.
#[test]
fn a_damaged_state_forgets_nothing() {
    let mut world = World::new();
    world.config.installed = Version::parse("0.2.0").unwrap();
    let seen = "sequence 1797033600\nkey-serial 12\nfailures 0\nchecked-at 1\n";
    world.put("state.txt", seen);
    world.run_now();
    let path = |name| world.config.state.join(name);
    let [state, copy] = STATE_FILES.map(path);
    let whole = fs::read_to_string(&state).unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), whole);
    let numbers = |state: &MacState| (state.state.sequence, state.state.key_serial);
    let kept = (Some(1_797_033_600), Some(12));

    let mut damaged: Vec<String> = (0..whole.len()).map(|cut| whole[..cut].into()).collect();
    damaged.extend([
        whole.replace("sequence 1", "sequence x"),
        whole.replace("key-serial 12\n", ""),
        whole.replace("key-serial 12", "\0\0\0\0\0\0\0\0\0\0\0\0\0"),
        whole.replace("format 2", "format 3"),
        "\0".repeat(whole.len()),
    ]);
    for text in &damaged {
        assert!(MacState::parse(text).is_err(), "{text:?}");
        for (broken, other) in [(&state, &copy), (&copy, &state)] {
            fs::write(broken, text).unwrap();
            fs::write(other, &whole).unwrap();
            let (read, _) = recall(&world.config).unwrap();
            assert_eq!(numbers(&read), kept, "{text:?}");
        }
    }
    // A whole run: what is older stays refused, and both files are whole.
    for (broken, text) in [(&state, ""), (&copy, "sequence 1"), (&state, "\0")] {
        fs::write(&state, &whole).unwrap();
        fs::write(&copy, &whole).unwrap();
        fs::write(broken, text).unwrap();
        world.run_now();
        assert_eq!(
            world.outcome(),
            Some(Outcome::Refused),
            "{}",
            world.result()
        );
        assert!(world.result().contains(&format!("older (number {SERIAL})")));
        for file in [&state, &copy] {
            let read = MacState::parse(&fs::read_to_string(file).unwrap()).unwrap();
            assert_eq!(numbers(&read), kept);
        }
    }
    for missing in [&state, &copy] {
        fs::remove_file(missing).unwrap();
        world.run_now();
        assert_eq!(numbers(&world.state()), kept);
        assert!(missing.exists());
    }
    // The power gone between the two files: the higher numbers.
    fs::write(&copy, whole.replace("key-serial 12", "key-serial 11")).unwrap();
    assert_eq!(numbers(&recall(&world.config).unwrap().0), kept);
    fs::write(&copy, whole.replace("key-serial 12", "key-serial 13")).unwrap();
    assert_eq!(recall(&world.config).unwrap().0.state.key_serial, Some(13));
    assert!(!world.config.state.join(UNREADABLE).exists());
}

/// No file of the state left to read: nothing is checked or opened, by
/// hand either, until tsubame is installed again.
#[test]
fn a_state_it_cannot_read_lasts_until_tsubame_is_installed_again() {
    let stopped = |world: &mut World| stops(world, Outcome::StateUnreadable);
    let broken = || {
        let mut world = World::new();
        world.put("state.txt", "");
        for day in 0..3 {
            world.machine.now = NOW + day * BETWEEN;
            stopped(&mut world);
        }
        world
    };
    for text in [
        "",
        "sequence many\nfailures 0\nchecked-at 1\n",
        "sequence 17",
    ] {
        for (name, other) in [
            ("state.txt", None),
            ("state.copy.txt", None),
            ("state.txt", Some("state.copy.txt")),
        ] {
            let mut world = World::new();
            world.put(name, text);
            if let Some(other) = other {
                world.put(other, "end 1\n");
            }
            stopped(&mut world);
            stopped(&mut world);
            // Left as it was.
            let file = world.config.state.join(name);
            assert_eq!(fs::read_to_string(file).unwrap(), text);
        }
    }
    // The same version installed again (another file), or another version.
    type Change = fn(&mut Config);
    let changes: [Change; 2] = [
        |config| config.program = Some("101".into()),
        |config| config.installed = Version::parse("0.1.1").unwrap(),
    ];
    for change in changes {
        let mut world = broken();
        change(&mut world.config);
        world.run_now();
        assert_eq!(
            world.outcome(),
            Some(Outcome::Offered),
            "{}",
            world.result()
        );
        assert_eq!(world.state().state.sequence, Some(3));
        assert!(!world.config.state.join(UNREADABLE).exists());
        let log = fs::read_to_string(world.config.state.join("update.log")).unwrap();
        assert!(log.contains("tsubame was installed again since"), "{log}");
        // Damaged once more: it takes another installation.
        for name in STATE_FILES {
            world.put(name, "");
        }
        world.machine.fetched.clear();
        world.machine.opened.clear();
        stopped(&mut world);
    }
    // A program that is not the installed one, of another version too:
    // no installation, and it changes nothing for the installed one.
    for installed in ["0.1.0", "0.1.1"] {
        let mut world = broken();
        world.config.program = None;
        world.config.installed = Version::parse(installed).unwrap();
        stops(&mut world, Outcome::Broken);
        world.config.program = Some("100".into());
        world.config.installed = Version::parse("0.1.0").unwrap();
        stopped(&mut world);
        world.config.program = Some("101".into());
        world.run_now();
        assert_eq!(world.outcome(), Some(Outcome::Offered));
    }
    // A note that cannot be read: no installation is taken for granted.
    for note in ["", "0.1.0", "0.1 100\n", "0.1.0 100", "0.1.0 -\n"] {
        let mut world = broken();
        world.put(UNREADABLE, note);
        world.config.program = Some("101".into());
        stopped(&mut world);
    }
}

/// A run that ends before it asks anything, and how the settings show it.
fn stops(world: &mut World, outcome: Outcome) {
    let ended = world.run_now();
    assert_eq!(ended.code, 1);
    let status = ended.status.unwrap();
    let shown = format!("outcome {}\n", outcome.word());
    assert!(status.contains(&shown), "{status}");
    assert!(world.machine.fetched.is_empty() && world.machine.opened.is_empty());
}

/// The settings say to install tsubame again only where that, done once,
/// lets the updater run: not where its folder or its lock cannot be used,
/// nor before the state that cannot be read is noted.
#[test]
fn says_to_install_again_only_where_that_helps() {
    let mut world = World::new();
    world.machine.no_lock = true;
    stops(&mut world, Outcome::Broken);
    let mut world = World::new();
    fs::write(&world.config.state, "a file, not a folder").unwrap();
    stops(&mut world, Outcome::Broken);
    // The note cannot be written yet; then it can.
    let mut world = World::new();
    world.put("state.txt", "");
    let new = world.config.state.join(UNREADABLE).with_extension("new");
    fs::create_dir(&new).unwrap();
    stops(&mut world, Outcome::Broken);
    fs::remove_dir(&new).unwrap();
    stops(&mut world, Outcome::StateUnreadable);
    world.config.program = Some("101".into());
    world.run_now();
    assert_eq!(world.outcome(), Some(Outcome::Offered));
}

/// The state is read again (a disk that answers again): nothing is left
/// of the time it was not, for the next one.
#[test]
fn a_state_that_is_read_leaves_no_note() {
    let mut world = World::new();
    world.run_now();
    let file = |name| world.config.state.join(name);
    let whole = fs::read_to_string(file("state.txt")).unwrap();
    let note = file(UNREADABLE);
    let [state, copy] = STATE_FILES.map(file);
    let damage = || [&state, &copy].map(|file| fs::write(file, "").unwrap());
    damage();
    assert!(recall(&world.config).is_err_and(|e| e.noted) && note.exists());
    fs::write(&copy, &whole).unwrap();
    // Not due: the run ends after it read the state.
    world.machine.random = 0;
    assert_eq!(world.run().status, None);
    assert!(!note.exists());
    // Updated in between, the ordinary way: still not started afresh.
    damage();
    world.config.program = Some("101".into());
    assert!(recall(&world.config).is_err());
}

/// The installed program: in its place, no link, root's, and nobody
/// else's to write.
#[test]
fn only_the_program_installer_put_in_its_place_is_installed() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    let number = |path: &Path| fs::symlink_metadata(path).unwrap().ino().to_string();
    let roots = Path::new("/etc/passwd");
    assert_eq!(installed_file(roots, roots), Some(number(roots)));
    // Root's as well, but it runs from another place, or is no file.
    assert_eq!(installed_file(Path::new("/tmp/passwd"), roots), None);
    for path in ["/dev/null", "/usr/bin", "/usr/bin/not-there"] {
        assert_eq!(installed_file(Path::new(path), Path::new(path)), None);
    }
    let dir = scratch();
    fs::create_dir_all(&dir).unwrap();
    let link = dir.join("link");
    symlink(roots, &link).unwrap();
    assert_eq!(installed_file(&link, &link), None);
    // A copy: the user's (unless the tests run as root), or for all to write.
    let copy = dir.join("copy");
    fs::copy(roots, &copy).unwrap();
    let root = fs::metadata(&copy).unwrap().uid() == 0;
    assert_eq!(
        installed_file(&copy, &copy),
        root.then(|| number(&copy)),
        "root: {root}"
    );
    for mode in [0o775, 0o757] {
        fs::set_permissions(&copy, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(installed_file(&copy, &copy), None);
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// A file system that does not know the request to flush the disk still
/// keeps the state; any other failure is one.
#[test]
fn a_state_is_kept_where_the_disk_cannot_be_flushed() {
    use std::io::Error;
    let not_known: &[i32] = if cfg!(target_os = "macos") {
        &[22, 25, 45, 102]
    } else {
        &[22, 25, 95]
    };
    let answer = |code: Option<i32>| code.map_or(Ok(()), |c| Err(Error::from_raw_os_error(c)));
    for &code in not_known {
        for (plain, kept) in [(None, true), (Some(code), true), (Some(28), false)] {
            let done = synced(answer(Some(code)), || answer(plain));
            assert_eq!(done.is_ok(), kept, "{code} {plain:?}");
        }
    }
    // EIO, EACCES, EFBIG, ENOSPC, EROFS, EDQUOT: no second try.
    let quota = if cfg!(target_os = "macos") { 69 } else { 122 };
    for code in [5, 13, 27, 28, 30, quota] {
        let done = synced(answer(Some(code)), || panic!("tried again after {code}"));
        assert_eq!(done.unwrap_err().raw_os_error(), Some(code));
    }
    assert!(synced(Ok(()), || panic!("tried again")).is_ok());
    // What Linux says of the two devices: one cannot be flushed (EINVAL),
    // one is full.
    #[cfg(target_os = "linux")]
    {
        let world = World::new();
        world.put("state.txt", "");
        let file = world.config.state.join("state.txt");
        for (device, kept) in [("/dev/null", true), ("/dev/full", false)] {
            std::os::unix::fs::symlink(device, file.with_extension("new")).unwrap();
            assert_eq!(write_file(&file, "x").is_ok(), kept, "{device}");
        }
    }
}

/// `state.txt` without the lines `format` and `end`: whole, its numbers
/// hold; cut short, its sequence number and serial are never read as less.
#[test]
fn reads_a_state_without_format_and_end() {
    let tried = "sequence 1797033600\nkey-serial 12\nfailures 1\nchecked 2026-12-22T10:00:00Z\noutcome offered\nversion 0.2.0\nresult 0.2.0 is downloaded and checked\nchecked-at 1797900000\nfailed-sequence 3\noffered 0.2.0\n";
    let read = MacState::parse(tried).unwrap();
    assert_eq!(read.state.sequence, Some(1_797_033_600));
    assert_eq!(read.state.key_serial, Some(12));
    assert_eq!(read.offered.as_deref(), Some("0.2.0"));
    for cut in 0..tried.len() {
        if let Ok(part) = MacState::parse(&tried[..cut]) {
            assert_eq!(part.state, read.state, "{cut}");
            assert_eq!(part.checked_at, read.checked_at, "{cut}");
        }
    }
    let mut world = World::new();
    world.put("state.txt", tried);
    world.run_now();
    assert!(world.result().contains(&format!("older (number {SERIAL})")));
    let kept = fs::read_to_string(world.config.state.join("state.txt")).unwrap();
    assert!(kept.starts_with("format 2\nsequence 1797033600\nkey-serial 12\n"));
}

/// Nothing is downloaded or opened that the state could not be kept for.
#[test]
fn acts_only_once_its_state_is_kept() {
    for name in STATE_FILES {
        let mut world = World::new();
        // A folder where the new file is to be: it cannot be written.
        let new = world.config.state.join(name).with_extension("new");
        fs::create_dir_all(&new).unwrap();
        for _ in 0..4 {
            let ended = world.run_now();
            assert_eq!(ended.code, 1);
            let status = ended.status.unwrap();
            assert!(status.contains("outcome not-installed\n"), "{status}");
            assert!(status.contains("the state could not be kept"), "{status}");
        }
        assert!(world.machine.opened.is_empty());
        assert!(!world.machine.fetched.iter().any(|a| a == PACKAGE_URL));
        // Once it can be: opened, once.
        fs::remove_dir(&new).unwrap();
        world.run_now();
        world.run();
        assert_eq!(world.machine.opened.len(), 1);
    }
    for name in STATE_FILES {
        // Kept before the download, and not after it: not opened.
        let mut world = World::new();
        let new = world.config.state.join(name).with_extension("new");
        world.machine.blocks = Some((Blocks::AtTheDownload, new.clone()));
        for hour in 0..6 {
            world.machine.now = NOW + hour * RETRY;
            assert_eq!(world.run_now().code, 1);
            assert!(world.machine.opened.is_empty());
        }
        // The package is there already, and it is opened once.
        world.machine.blocks = None;
        fs::remove_dir(&new).unwrap();
        world.run_now();
        world.run();
        let packages = world.machine.fetched.iter().filter(|a| *a == PACKAGE_URL);
        assert_eq!(packages.count(), 1);
        assert_eq!(world.machine.opened.len(), 1);

        // Kept before the opening, and not after it: the starts of that day
        // leave Installer alone.
        let mut world = World::new();
        let new = world.config.state.join(name).with_extension("new");
        world.machine.blocks = Some((Blocks::AtTheOpening, new));
        for hour in 0..22 {
            world.machine.now = NOW + hour * RETRY;
            world.run();
        }
        assert_eq!(world.machine.opened.len(), 1, "{name}");
    }
}

#[test]
fn verifies_a_releases_files_as_the_updater_would() {
    let world = World::new();
    let dir = world.dir.join("release");
    fs::create_dir_all(&dir).unwrap();
    let bodies = &world.machine.bodies;
    for (address, name) in [
        (
            crate::MACOS_MANIFEST_URL,
            crate::MACOS_MANIFEST_NAME.to_string(),
        ),
        (
            crate::MACOS_SIGNATURE_URL,
            format!("{}.sig", crate::MACOS_MANIFEST_NAME),
        ),
        (crate::STATEMENT_URL, crate::STATEMENT_NAME.to_string()),
        (
            crate::STATEMENT_SIGNATURE_URL,
            format!("{}.sig", crate::STATEMENT_NAME),
        ),
    ] {
        fs::write(dir.join(name), &bodies[address]).unwrap();
    }
    fs::write(dir.join(PACKAGE), &world.package).unwrap();
    let old = Version::parse("0.1.0").unwrap();
    let verify = |config: &Config, installed: &Version, trial| {
        let mut lines = Vec::new();
        verify_release(config, &dir, installed, trial, &world.machine, &mut lines).map(|()| lines)
    };
    let lines = verify(&world.config, &old, false).unwrap();
    let said = lines.join("\n");
    assert!(
        said.contains(&format!(
            "signed by the CI key, which statement {SERIAL} names"
        )),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "{PACKAGE}: pkgutil: signed by Developer ID Installer: Example Owner ({TEAM})"
        )),
        "{said}"
    );
    assert!(said.contains("Gatekeeper: accepted, notarized"), "{said}");
    assert!(
        said.ends_with(&format!("{PACKAGE}: tsubame's installer package, 0.2.0")),
        "{said}"
    );
    // As a trial's: refused, the manifest is a release's.
    assert!(verify(&world.config, &old, true).is_err());
    // The version offered is not newer than the one given.
    let same = Version::parse("0.2.0").unwrap();
    assert!(
        verify(&world.config, &same, false)
            .unwrap_err()
            .contains("not newer")
    );
    // A package that is not the manifest's; what passed before is said.
    fs::write(dir.join(PACKAGE), b"other").unwrap();
    let mut lines = Vec::new();
    let refused =
        verify_release(&world.config, &dir, &old, false, &world.machine, &mut lines).unwrap_err();
    assert!(refused.contains("bytes, the manifest says"), "{refused}");
    assert!(
        lines.join("\n").contains("signed by the CI key"),
        "{lines:?}"
    );
    // A development build: no team to check against.
    fs::write(dir.join(PACKAGE), &world.package).unwrap();
    let mut config = world.config.clone();
    config.team = None;
    assert!(verify(&config, &old, false).is_err());
}

#[test]
fn reads_what_pkgutil_says() {
    assert_eq!(
        pkgutil_verdict(&good_pkgutil(), TEAM),
        Verdict::Passed(format!("Developer ID Installer: Example Owner ({TEAM})"))
    );
    let good = good_pkgutil().output;
    let status = "signed by a developer certificate issued by Apple for distribution";
    // Refused, for reasons this version knows.
    for (output, success, says) in [
        (
            "   Status: no signature\n".to_string(),
            false,
            "does not check (no signature)",
        ),
        (
            good.replace(status, "signed by untrusted certificate"),
            true,
            "not signed with an Apple Developer ID (signed by untrusted certificate)",
        ),
        (
            good.replace(status, "signed by a certificate trusted on this system"),
            true,
            "not signed with an Apple Developer ID",
        ),
        (
            good.replace(TEAM, "ZZZZZ99999"),
            true,
            "not by the team's Developer ID Installer",
        ),
        (
            good.replace("Developer ID Installer:", "Developer ID Application:"),
            true,
            "not by the team's Developer ID Installer",
        ),
        (
            good.replace("Example Owner (ABCDE12345)", "Example Owner (ABCDE12345) x"),
            true,
            "not by the team's",
        ),
    ] {
        let ran = Ran { success, output };
        let Verdict::Refused(why) = pkgutil_verdict(&ran, TEAM) else {
            panic!("not refused: {ran:?}");
        };
        assert!(why.starts_with("pkgutil: "), "{why}");
        assert!(why.contains(says), "{says}: {why}");
    }
    // What this version cannot read: unclear, not refused.
    for (output, success, says) in [
        (
            good.replace(status, "signed in a way macOS 27 names"),
            true,
            "does not know",
        ),
        (
            "pkgutil: error: something\n".to_string(),
            false,
            "no status",
        ),
        (String::new(), false, "no status"),
        (
            good.replace("3. Apple Root CA", "3. Another Root"),
            true,
            "a chain",
        ),
        (
            good.replace("Certificate Chain:", "Chain:"),
            true,
            "no certificate chain",
        ),
        (good.clone(), false, "it failed"),
    ] {
        let ran = Ran { success, output };
        let Verdict::Unclear(why) = pkgutil_verdict(&ran, TEAM) else {
            panic!("not unclear: {ran:?}");
        };
        assert!(
            why.starts_with("pkgutil: ") && why.contains(says),
            "{says}: {why}"
        );
    }
    // A root renamed by Apple, with "Apple Root CA" still in its name.
    let renamed = good.replace("3. Apple Root CA", "3. Apple Root CA - G4");
    assert!(matches!(
        pkgutil_verdict(
            &Ran {
                success: true,
                output: renamed
            },
            TEAM
        ),
        Verdict::Passed(_)
    ));
}

#[test]
fn reads_what_gatekeeper_says() {
    assert_eq!(
        gatekeeper_verdict(&good_assessment(), TEAM),
        Verdict::Passed(format!("Developer ID Installer: Example Owner ({TEAM})"))
    );
    let good = good_assessment();
    let refused = |assessment: Assessment, says: &str| {
        let Verdict::Refused(why) = gatekeeper_verdict(&assessment, TEAM) else {
            panic!("not refused: {assessment:?}");
        };
        assert!(
            why.starts_with("Gatekeeper: ") && why.contains(says),
            "{says}: {why}"
        );
    };
    refused(
        Assessment {
            verdict: Some(false),
            source: Some("no usable signature".into()),
            ..good.clone()
        },
        "not accepted (source: no usable signature)",
    );
    refused(
        Assessment {
            source: Some("Developer ID".into()),
            ..good.clone()
        },
        "not notarized (source: Developer ID)",
    );
    refused(
        Assessment {
            originator: Some("Developer ID Installer: Someone (ZZZZZ99999)".into()),
            ..good.clone()
        },
        "not the team",
    );
    refused(
        Assessment {
            originator: Some(format!("Developer ID Application: Example Owner ({TEAM})")),
            ..good.clone()
        },
        "not the team",
    );
    let unclear = |assessment: Assessment, says: &str| {
        let Verdict::Unclear(why) = gatekeeper_verdict(&assessment, TEAM) else {
            panic!("not unclear: {assessment:?}");
        };
        assert!(why.contains(says), "{says}: {why}");
    };
    unclear(Assessment::default(), "no verdict");
    unclear(
        Assessment {
            verdict: Some(false),
            source: None,
            ..good.clone()
        },
        "without saying why",
    );
    // Assessments switched off: the verdict before the override is read,
    // as macOS 15 and 26 give it for an enforced assessment too; any other
    // override, or none kept, is not Gatekeeper's own verdict.
    refused(
        Assessment {
            verdict: Some(true),
            source: Some("no usable signature".into()),
            overridden: Some("security disabled".into()),
            own_verdict: Some(false),
            ..good.clone()
        },
        "not accepted (source: no usable signature)",
    );
    assert_eq!(
        gatekeeper_verdict(
            &Assessment {
                overridden: Some("security disabled".into()),
                own_verdict: Some(true),
                ..good.clone()
            },
            TEAM
        ),
        Verdict::Passed(format!("Developer ID Installer: Example Owner ({TEAM})"))
    );
    unclear(
        Assessment {
            overridden: Some("security disabled".into()),
            ..good.clone()
        },
        "not its own verdict (security disabled)",
    );
    unclear(
        Assessment {
            overridden: Some("a rule of the administrator's".into()),
            own_verdict: Some(true),
            ..good.clone()
        },
        "not its own verdict",
    );
    unclear(
        Assessment {
            source: None,
            ..good.clone()
        },
        "no source",
    );
    unclear(
        Assessment {
            originator: None,
            ..good
        },
        "without the signer",
    );
}

#[test]
fn fetches_from_github_only() {
    let policy = Policy::GitHub;
    for address in [
        crate::MACOS_MANIFEST_URL,
        crate::STATEMENT_URL,
        PACKAGE_URL,
        "https://release-assets.githubusercontent.com/github-production-release-asset/1?sp=r",
    ] {
        assert_eq!(policy.allows(address), Ok(()), "{address}");
        assert_eq!(policy.address(address), address);
    }
    for address in [
        "http://github.com/tattsun/tsubame",
        "https://example.com/tsubame-update-macos.json",
        "https://github.com:8443/x",
        "https://user@github.com/x",
        "http://127.0.0.1:8000/tattsun/tsubame/x",
    ] {
        assert!(policy.allows(address).is_err(), "{address}");
    }
}

#[test]
fn keeps_its_state_in_the_windows_form_and_when_it_checked() {
    let state = MacState {
        state: State {
            sequence: Some(7),
            key_serial: Some(2),
            failures: 1,
            checked: Some("2026-12-22T10:00:00Z".into()),
            outcome: Some(Outcome::Offered),
            version: Some("0.6.0".into()),
            failing_since: None,
            result: Some("opened".into()),
            ..State::default()
        },
        checked_at: Some(NOW),
        failed_sequence: Some(5),
        offered: Some("0.6.0".into()),
        offered_to: Some("0.5.3".into()),
    };
    let text = state.render();
    assert!(text.starts_with("format 2\nsequence 7\nkey-serial 2\nfailures 1\n"));
    assert!(text.contains("outcome offered\n") && text.contains(&format!("checked-at {NOW}\n")));
    assert!(
        text.ends_with("failed-sequence 5\noffered 0.6.0\noffered-to 0.5.3\nend 12\n"),
        "{text}"
    );
    assert_eq!(MacState::parse(&text), Ok(state));
    assert!(MacState::parse("failures 0\nchecked-at soon\n").is_err());
    let wrong = text.replace("offered-to 0.5.3", "offered-to 0.5");
    assert!(MacState::parse(&wrong).is_err());
}

/// The state as 0.5.2 writes it, which every later version must read: the
/// version it opened is not opened again, and is not taken for one that
/// another version opened.
#[test]
fn reads_the_state_of_0_5_2() {
    let kept = "format 2\nsequence 3\nkey-serial 2\nfailures 0\nchecked 2026-12-26T10:00:00Z\noutcome offered\nversion 0.2.0\nresult 0.2.0 is downloaded and checked, and open in Installer, which asks for an administrator's password to install it\nchecked-at 1797900000\noffered 0.2.0\nend 10\n";
    let read = MacState::parse(kept).unwrap();
    assert_eq!(read.offered.as_deref(), Some("0.2.0"));
    assert_eq!(read.offered_to, None);
    assert_eq!(read.render(), kept);
    let mut world = World::new();
    let serial = format!("key-serial {SERIAL}\n");
    world.put("state.txt", &kept.replace("key-serial 2\n", &serial));
    world.run_on_day(1);
    assert_eq!(
        world.outcome(),
        Some(Outcome::Offered),
        "{}",
        world.result()
    );
    assert!(world.machine.opened.is_empty());
}
