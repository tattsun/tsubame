//! The updater on Windows: the run of the scheduled task, and the commands
//! for people and CI.
//!
//! ```text
//! tsubame-update scheduled             the scheduled task's run (local system
//!                                      account only): check, download, install
//! tsubame-update check                 check only, by anyone: fetch and
//!                                      verify the manifest and say what
//!                                      would happen; it touches neither the
//!                                      download directory nor the request
//!                                      to check now, so nothing is
//!                                      downloaded, logged or remembered,
//!                                      and the sequence number the task
//!                                      remembered is not known to it
//! tsubame-update read-manifest <file>  read a manifest (no signature, no
//!                                      network): for the release workflow
//! tsubame-update verify-release <directory> <version> [--trial]
//!                                      what the updaters would do with a
//!                                      release's files in a directory, as
//!                                      the updater of <version> (the latest
//!                                      published, or the oldest a release
//!                                      updates), offline: signatures,
//!                                      statement, decision, the installers'
//!                                      size, SHA-256 and Authenticode; and
//!                                      the manifest updaters up to v0.4.0
//!                                      read, when it is there. For the
//!                                      release workflow ([`crate::release`]);
//!                                      --trial: a trial's files, whose
//!                                      manifest updaters refuse
//! tsubame-update install-file <msi>    (the local system account only)
//!                                      install a tsubame installer from a
//!                                      file as an update does once it has
//!                                      checked a download: copied into the
//!                                      download directory, held there, run
//!                                      with msiexec. No manifest, no
//!                                      network: for CI's test of an update
//!                                      replacing the running updater. It
//!                                      can do nothing an administrator
//!                                      cannot do with msiexec, and the task
//!                                      never passes it (its argument is
//!                                      fixed)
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
use crate::keys::{Role, Trusted};
use crate::state::{self, Outcome, State};
use crate::version::Version;
use crate::{manifest, release, statement};
use cng::Cng;
use files::Failed;
use http::{Got, Session};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A NUL-terminated UTF-16 copy of a string.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

const USAGE: &str = "usage: tsubame-update scheduled | check | read-manifest <file> | verify-release <directory> <version> [--trial] | install-file <msi>  (docs/updater.md)";

pub fn main(args: Vec<String>) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["scheduled"] => run(true),
        ["check"] => run(false),
        ["read-manifest", path] => read_manifest(Path::new(path)),
        ["verify-release", directory, version] => {
            verify_release(Path::new(directory), version, false)
        }
        ["verify-release", directory, version, "--trial"] => {
            verify_release(Path::new(directory), version, true)
        }
        ["install-file", path] => install_file(Path::new(path)),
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
            println!("publisher {:?}", m.publisher);
            println!("keys signing {} spare {}", m.keys.signing, m.keys.spare);
            0
        }
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

/// A file's bytes and its signature's.
type Signed = (Vec<u8>, Vec<u8>);

/// A release's file with its signature, if it has both; `None` if it has
/// neither.
fn read_signed(directory: &Path, name: &str, limit: u64) -> Result<Option<Signed>, String> {
    let read = |name: &str, limit: u64| -> Result<Option<Vec<u8>>, String> {
        let path = directory.join(name);
        match std::fs::metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{name}: {error}")),
            Ok(metadata) if metadata.len() > limit => Err(format!(
                "{name} has more than {limit} bytes, the most the updater fetches"
            )),
            Ok(_) => std::fs::read(&path)
                .map(Some)
                .map_err(|error| format!("{name}: {error}")),
        }
    };
    let signature = format!("{name}.sig");
    match (
        read(name, limit)?,
        read(&signature, crate::SIGNATURE_LIMIT)?,
    ) {
        (Some(bytes), Some(signature)) => Ok(Some((bytes, signature))),
        (None, None) => Ok(None),
        (Some(_), None) => Err(format!("{name} has no signature ({signature})")),
        (None, Some(_)) => Err(format!("{signature} has no {name}")),
    }
}

/// A file and its signature, borrowed.
fn pair(file: &Signed) -> (&[u8], &[u8]) {
    (&file.0, &file.1)
}

/// `verify-release`: what the updaters would do with a release's files.
fn verify_release(directory: &Path, installed: &str, trial: bool) -> i32 {
    let Some(installed) = Version::parse(installed) else {
        eprintln!("{installed:?} is not a version");
        return 2;
    };
    let files = (|| {
        let manifest = read_signed(directory, crate::MANIFEST_NAME, crate::MANIFEST_LIMIT)?
            .ok_or_else(|| format!("no {} in the directory", crate::MANIFEST_NAME))?;
        let statement = read_signed(directory, crate::STATEMENT_NAME, crate::STATEMENT_LIMIT)?;
        Ok::<_, String>((manifest, statement))
    })();
    let (manifest, statement) = match files {
        Ok(files) => files,
        Err(why) => {
            eprintln!("{why}");
            return 1;
        }
    };
    let files = release::Release {
        manifest: pair(&manifest),
        statement: statement.as_ref().map(pair),
        trial,
    };
    let rules = release::Rules {
        require_authenticode: crate::REQUIRE_AUTHENTICODE,
        publisher: crate::PUBLISHER,
    };
    let trusted = Trusted::compiled();
    let verified = match release::verify(&files, &installed, &trusted, rules, seconds(), &Cng) {
        Ok(verified) => verified,
        Err(why) => {
            eprintln!("{why}");
            return 1;
        }
    };
    for line in &verified.lines {
        println!("{line}");
    }
    for install in &verified.installs {
        let installer = &install.installer;
        let path = directory.join(&installer.name);
        let held = match files::open_checked(&path, installer) {
            Ok(held) => held,
            Err(why) => {
                eprintln!("{}: {why}", installer.name);
                return 1;
            }
        };
        println!(
            "{}: its size and SHA-256 are the manifest's",
            installer.name
        );
        if install.authenticode {
            if let Err(why) = trust::check(&held.path, held.handle(), &install.publisher) {
                eprintln!("{}: {why}", installer.name);
                return 1;
            }
            println!(
                "{}: signed by \"{}\", with a timestamp",
                installer.name, install.publisher
            );
        }
    }
    0
}

/// `install-file`: the end of an update, from a file.
fn install_file(source: &Path) -> i32 {
    if !system::is_local_system() {
        eprintln!("`tsubame-update install-file` runs as the local system account only");
        return 2;
    }
    let installation = match system::own_directory() {
        Ok(directory) => directory,
        Err(why) => {
            eprintln!("{why}");
            return 1;
        }
    };
    let updates = match files::prepare(&installation) {
        Ok(updates) => updates,
        Err(why) => {
            eprintln!("{why}");
            return 1;
        }
    };
    let _lock = match files::lock(&updates) {
        Ok(lock) => lock,
        Err((code, why)) => {
            eprintln!("the lock cannot be taken (error {code}: {why})");
            return 1;
        }
    };
    let say = |line: &str| {
        println!("{line}");
        files::log_line(&updates, &format!("{} {line}", now()));
    };
    say(&format!(
        "tsubame {} installs {} from a file (install-file)",
        crate::INSTALLED_VERSION,
        source.display()
    ));
    let held = match files::copy_in(source, &updates) {
        Ok(held) => held,
        Err(why) => {
            say(&format!("not installed: {why}"));
            return 1;
        }
    };
    let result = system::msiexec(&held.path, &updates.join("install.log"));
    drop(held);
    files::clean(&updates);
    match result {
        Ok(code @ (0 | 3010)) => {
            say(&format!("installed (msiexec {code})"));
            0
        }
        Ok(code) => {
            say(&format!(
                "the installation failed (msiexec {code}; updates\\install.log)"
            ));
            1
        }
        Err(why) => {
            say(&format!("the installation failed: {why}"));
            1
        }
    }
}

/// Where a run reports: the console, and with a download directory the
/// updater's log and state there.
struct Report {
    updates: Option<PathBuf>,
    state: State,
    /// The sequence number read at the start: never written lower.
    read_sequence: Option<u64>,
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
            self.state.sequence = self.state.sequence.max(self.read_sequence);
            if let Err(error) =
                files::write_text(&updates.join("state.txt"), &self.state.render(), None)
            {
                self.say(&format!("the state could not be kept: {error}"));
            }
            // What the settings program shows; nothing depends on it.
            if let Err(error) = files::write_text(
                &updates.join("status.txt"),
                &self.state.render_status(),
                Some(files::STATUS_SDDL),
            ) {
                self.say(&format!(
                    "the status for the settings could not be written: {error}"
                ));
            }
        }
        code
    }
}

/// The machine's clock, in seconds since 1970.
fn seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now() -> String {
    state::utc(seconds())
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
        read_sequence: None,
    };
    // The download directory, the state and the request to check now: the
    // scheduled task's alone (a check, by anyone, touches none of them).
    let _lock;
    let mut check_now = false;
    if scheduled {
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
            Err((code, why)) => {
                // Logged, not kept as the state: the run that holds the
                // lock (or whatever does) is not interfered with.
                let line = if code == files::SHARING_VIOLATION {
                    format!("another run holds the lock (error {code}); this one stops")
                } else {
                    format!("the lock cannot be taken (error {code}: {why}); not checked")
                };
                println!("{line}");
                files::log_line(&updates, &format!("{} {line}", now()));
                return if code == files::SHARING_VIOLATION {
                    0
                } else {
                    1
                };
            }
        };
        let read =
            files::read_text(&updates.join("state.txt")).and_then(|text| State::parse(&text));
        report.updates = Some(updates);
        match read {
            Ok(state) => {
                report.read_sequence = state.sequence;
                report.state = state;
            }
            Err(why) => {
                // Not a fresh start: that would forget the sequence number.
                // An administrator deletes state.txt to start afresh.
                let why = format!("not checked: the state cannot be read ({why})");
                report.updates = None;
                let updates = installation.join("updates");
                files::log_line(&updates, &format!("{} {why}", now()));
                println!("{why}");
                let shown = State {
                    checked: Some(now()),
                    outcome: Some(Outcome::Broken),
                    result: Some(why),
                    ..State::default()
                };
                let _ = files::write_text(
                    &updates.join("status.txt"),
                    &shown.render_status(),
                    Some(files::STATUS_SDDL),
                );
                return 1;
            }
        }
        check_now = system::take_check_now();
    }
    if scheduled && !check_now && report.state.failures >= state::FAILURES {
        let why = format!(
            "{} updates in a row failed or were refused after the download; the daily check waits for Check now in the settings",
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
    // The statement naming the CI key, with every signed manifest: one
    // signed by the CI key needs it, and beside one signed by a key
    // compiled in it is still remembered, so that a statement revoking the
    // CI key takes effect with the first check that reads it
    // (docs/updater.md, "The CI key"). At most STATEMENT_LIMIT bytes.
    let fetched =
        fetch_small(&session, crate::STATEMENT_URL, crate::STATEMENT_LIMIT).and_then(|bytes| {
            let Some(bytes) = bytes else { return Ok(None) };
            let signature = fetch_small(
                &session,
                crate::STATEMENT_SIGNATURE_URL,
                crate::SIGNATURE_LIMIT,
            )?;
            Ok(signature.map(|signature| (bytes, signature)))
        });
    let statement_files = match fetched {
        Ok(files) => files,
        Err(why) => {
            return report.end(
                Outcome::CheckFailed,
                None,
                &format!("the check failed: {why}"),
                1,
            );
        }
    };
    let lowest = statement::lowest(report.state.key_serial);
    let (checked, serial) = statement::verify_manifest(
        &signature,
        &manifest_bytes,
        statement_files
            .as_ref()
            .map(|(bytes, signature)| (bytes.as_slice(), signature.as_slice())),
        &trusted,
        lowest,
        &Cng,
    );
    // Kept even when the manifest is refused, and whoever signed it: a
    // statement that revokes a key is remembered by the first run that
    // sees it.
    report.state.key_serial = report.state.key_serial.max(serial);
    let role = match checked {
        Ok(role) => role,
        Err(why) => return report.end(Outcome::Refused, None, &format!("refused: {why}"), 1),
    };
    if role == Role::Ci {
        report.say(&format!(
            "the manifest is signed by the CI key that statement {} names",
            serial.unwrap_or(0)
        ));
    }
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
        publisher: crate::PUBLISHER,
        arch: crate::ARCH,
        now: seconds(),
    };
    let (decision, remember) = decide::decide(&offered, &situation);
    if let Some(sequence) = remember {
        report.state.sequence = Some(sequence);
    }
    let (installer, authenticode, publisher) = match decision {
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
            publisher,
        } => (installer, authenticode, publisher),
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
        Err(Failed::Trouble(why)) => {
            return report.end(
                Outcome::NotInstalled,
                Some(&offered.version),
                &format!("not installed: {why}"),
                1,
            );
        }
        Err(Failed::Refused(why)) => {
            report.state.failures += 1;
            return report.end(
                Outcome::NotInstalled,
                Some(&offered.version),
                &format!("not installed: {why}"),
                1,
            );
        }
    };
    if authenticode && let Err(why) = trust::check(&held.path, held.handle(), publisher) {
        drop(held);
        files::clean(&updates);
        // Refused after the whole download: counted, so that it is not
        // downloaded again every day.
        report.state.failures += 1;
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
