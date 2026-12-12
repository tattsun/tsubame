//! The updater on Windows: the run of the scheduled task, and the commands
//! for people and CI.
//!
//! ```text
//! tsubame-update scheduled             the scheduled task's run (local system
//!                                      account only): check, download, install
//! tsubame-update check                 check only: fetch and verify the
//!                                      manifest and say what would happen;
//!                                      nothing is downloaded or remembered
//! tsubame-update read-manifest <file>  read a manifest (no signature, no
//!                                      network): for the release workflow
//! ```
//!
//! Both `scheduled` and `check` touch the network only when the machine's
//! answer (or an organisation's policy) says yes.

pub mod cng;
pub mod files;
pub mod http;
pub mod system;
pub mod trust;

use crate::decide::{self, Decision, Situation};
use crate::keys::Trusted;
use crate::state::{self, Outcome, State};
use crate::version::Version;
use crate::{manifest, sshsig};
use cng::Cng;
use http::{Got, Session};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A NUL-terminated UTF-16 copy of a string.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

const USAGE: &str =
    "usage: tsubame-update scheduled | check | read-manifest <file>  (docs/updater.md)";

pub fn main(args: Vec<String>) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["scheduled"] => run(true),
        ["check"] => run(false),
        ["read-manifest", path] => read_manifest(Path::new(path)),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn read_manifest(path: &Path) -> i32 {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            return 1;
        }
    };
    match manifest::parse(&bytes) {
        Ok(m) => {
            println!("sequence {}", m.sequence);
            println!(
                "version {} (updates {} and later)",
                m.version, m.minimum_version
            );
            for i in &m.installers {
                println!(
                    "installer {} {} bytes sha256 {} {}",
                    i.arch,
                    i.size,
                    manifest::hex(&i.sha256),
                    i.url
                );
            }
            println!("authenticode {}", m.authenticode);
            println!("keys signing {} spare {}", m.keys.signing, m.keys.spare);
            0
        }
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

/// Where a run reports: the console, and with a download directory the
/// updater's log and state there.
struct Report {
    updates: Option<PathBuf>,
    state: State,
}

impl Report {
    fn say(&self, line: &str) {
        println!("{line}");
        if let Some(updates) = &self.updates {
            files::log_line(updates, &format!("{} {line}", now()));
        }
    }

    /// Ends the run: says the result, and keeps it with the state, with
    /// its outcome and the version it is about.
    fn end(mut self, outcome: Outcome, version: Option<&Version>, result: &str, code: i32) -> i32 {
        self.say(result);
        if let Some(updates) = &self.updates {
            self.state.checked = Some(now());
            self.state.outcome = Some(outcome);
            self.state.version = version.map(Version::to_string);
            self.state.result = Some(result.to_string());
            if let Err(error) = files::write_text(&updates.join("state.txt"), &self.state.render())
            {
                self.say(&format!("the state could not be kept: {error}"));
            }
        }
        code
    }
}

fn now() -> String {
    state::utc(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    )
}

/// Whether to go on the network at all: policy first, then the answer.
fn allowed() -> Result<(), &'static str> {
    match system::policy() {
        Some(false) => Err("automatic updates are off by the organisation's policy"),
        Some(true) => Ok(()),
        None => match system::answer() {
            Some(true) => Ok(()),
            Some(false) => Err("automatic updates are off"),
            None => Err(
                "nobody has answered whether to update automatically; nothing is fetched until someone does",
            ),
        },
    }
}

/// Fetches a small file whole.
fn fetch_small(session: &Session, address: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let mut body = Vec::new();
    let got = session.get(address, limit, &mut |chunk| {
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(match got {
        Got::Body(_) => Some(body),
        Got::NotFound => None,
    })
}

fn run(scheduled: bool) -> i32 {
    let system = system::is_local_system();
    if scheduled && !system {
        eprintln!(
            "`tsubame-update scheduled` is the scheduled task's, run as the local system account"
        );
        return 2;
    }
    if let Err(why) = allowed() {
        println!("{why}");
        return 0;
    }
    let mut report = Report {
        updates: None,
        state: State::default(),
    };
    // The download directory and the state: the system account's (a check
    // by someone else downloads nothing and remembers nothing).
    let _lock;
    let mut check_now = false;
    if system {
        let installation = match system::own_directory() {
            Ok(directory) => directory,
            Err(why) => return report.end(Outcome::Broken, None, &why, 1),
        };
        let updates = match files::prepare(&installation) {
            Ok(updates) => updates,
            Err(why) => {
                return report.end(Outcome::Broken, None, &format!("not checked: {why}"), 1);
            }
        };
        _lock = match files::lock(&updates) {
            Ok(lock) => lock,
            Err(why) => {
                println!("{why}");
                return 0;
            }
        };
        report.state = State::parse(&files::read_text(&updates.join("state.txt")));
        report.updates = Some(updates);
        check_now = system::take_check_now();
    }
    if scheduled && !check_now && report.state.failures >= state::FAILURES {
        let why = format!(
            "{} installations in a row failed; the daily check waits for Check now in the settings",
            report.state.failures
        );
        return report.end(Outcome::Waiting, None, &why, 0);
    }
    report.say(&format!(
        "tsubame {} checks for updates",
        crate::INSTALLED_VERSION
    ));

    let session = match Session::new() {
        Ok(session) => session,
        Err(why) => {
            return report.end(
                Outcome::CheckFailed,
                None,
                &format!("no connection: {why}"),
                1,
            );
        }
    };
    let manifest_bytes = match fetch_small(&session, crate::MANIFEST_URL, crate::MANIFEST_LIMIT) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return report.end(
                Outcome::NoRelease,
                None,
                "no release offers updates yet (no manifest in the latest release)",
                0,
            );
        }
        Err(why) => {
            return report.end(
                Outcome::CheckFailed,
                None,
                &format!("the check failed: {why}"),
                1,
            );
        }
    };
    let signature = match fetch_small(&session, crate::SIGNATURE_URL, crate::SIGNATURE_LIMIT) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return report.end(
                Outcome::NotSigned,
                None,
                "the latest release's manifest is not signed (yet); nothing is installed",
                0,
            );
        }
        Err(why) => {
            return report.end(
                Outcome::CheckFailed,
                None,
                &format!("the check failed: {why}"),
                1,
            );
        }
    };
    let trusted = Trusted::compiled();
    let role = match sshsig::verify(&signature, &manifest_bytes, &trusted, &Cng) {
        Ok(role) => role,
        Err(why) => return report.end(Outcome::Refused, None, &format!("refused: {why}"), 1),
    };
    let offered = match manifest::parse(&manifest_bytes) {
        Ok(offered) => offered,
        Err(why) => return report.end(Outcome::Refused, None, &format!("refused: {why}"), 1),
    };
    let installed =
        Version::parse(crate::INSTALLED_VERSION).expect("tsubame's own version is a version");
    let situation = Situation {
        installed,
        remembered: report.state.sequence,
        signed_by: role,
        trusted: &trusted,
        require_authenticode: crate::REQUIRE_AUTHENTICODE,
        arch: crate::ARCH,
    };
    let (decision, remember) = decide::decide(&offered, &situation);
    if let Some(sequence) = remember {
        report.state.sequence = Some(sequence);
    }
    let (installer, authenticode) = match decision {
        Decision::UpToDate => {
            let why = format!(
                "up to date ({installed}; the latest is {})",
                offered.version
            );
            return report.end(Outcome::UpToDate, Some(&offered.version), &why, 0);
        }
        Decision::Refuse(why) => {
            let why = format!("not installed: {why}");
            return report.end(Outcome::NotInstalled, Some(&offered.version), &why, 1);
        }
        Decision::Install {
            installer,
            authenticode,
        } => (installer, authenticode),
    };
    let updates = match (&report.updates, scheduled) {
        (Some(updates), true) => updates.clone(),
        _ => {
            let why = format!(
                "{} is available; the scheduled task installs it",
                offered.version
            );
            return report.end(Outcome::Available, Some(&offered.version), &why, 0);
        }
    };
    report.say(&format!("downloading {}", installer.url));
    let held = match files::download(&session, installer, &updates) {
        Ok(held) => held,
        Err(why) => {
            return report.end(
                Outcome::NotInstalled,
                Some(&offered.version),
                &format!("not installed: {why}"),
                1,
            );
        }
    };
    if authenticode && let Err(why) = trust::check(&held.path, held.handle(), crate::PUBLISHER) {
        drop(held);
        files::clean(&updates);
        return report.end(
            Outcome::NotInstalled,
            Some(&offered.version),
            &format!("not installed: {why}"),
            1,
        );
    }
    report.say(&format!("installing {}", offered.version));
    let result = system::msiexec(&held.path, &updates.join("install.log"));
    drop(held);
    files::clean(&updates);
    match result {
        // 3010: done, a restart would finish it (the installer avoids it).
        Ok(0 | 3010) => {
            report.state.failures = 0;
            report.end(
                Outcome::Updated,
                Some(&offered.version),
                &format!("updated to {}", offered.version),
                0,
            )
        }
        Ok(code) => {
            report.state.failures += 1;
            let why = format!(
                "the installation of {} failed (msiexec {code}; updates\\install.log)",
                offered.version
            );
            report.end(Outcome::InstallFailed, Some(&offered.version), &why, 1)
        }
        Err(why) => {
            report.state.failures += 1;
            let why = format!("the installation of {} failed: {why}", offered.version);
            report.end(Outcome::InstallFailed, Some(&offered.version), &why, 1)
        }
    }
}
