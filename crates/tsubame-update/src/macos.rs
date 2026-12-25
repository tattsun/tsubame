//! The Mac's updater, apart from what touches the system: the order of
//! its checks, what it remembers, and how it reads what `pkgutil` and
//! Gatekeeper say (docs/updater.md, "macOS").
//!
//! The program is `tsubame.app/Contents/MacOS/tsubame-update`: Swift over
//! this crate (`crates/tsubame-update-macos`), in App Sandbox with the
//! network client's entitlement and nothing else of the user's but the
//! updater's own preferences. Swift fetches with URLSession and opens the
//! package in Installer; everything else is here, behind [`Machine`], so
//! that the tests run it anywhere with a fake one. It runs as the user,
//! never as root: a launchd agent of each logged-in user starts it every
//! 20 minutes, and once a check is due ([`due`]) one start in [`GATE`],
//! at random, checks, so that the requests are at no set time of day.
//!
//! The statement naming the CI key comes first, before the manifest and
//! whatever becomes of it: its serial is remembered also when the release
//! has no macOS manifest, or an unsigned one. Then, before it opens a
//! package, in this order (the first refusal ends it):
//!
//! 1. the manifest's signature, over its exact bytes, before anything
//!    reads them: by one of the two keys compiled in, or by the CI key a
//!    statement signed by one of them names, in the macOS manifest's own
//!    namespace, the statement's serial not below the floor built in or
//!    the highest seen ([`crate::statement::verify_manifest_on`]);
//! 2. the version (newer than the one installed, which is this program's
//!    own) and the sequence number (not older than one seen)
//!    ([`crate::decide`]);
//! 3. the package's size and SHA-256, as the manifest names them;
//! 4. `pkgutil --check-signature`: signed with a Developer ID Installer
//!    certificate that Apple issued to the team this program was built
//!    for ([`pkgutil_verdict`]);
//! 5. Gatekeeper's verdict on installing it (the Security framework's
//!    assessment, enforced even where assessments are switched off):
//!    notarized, by the same team ([`gatekeeper_verdict`]);
//! 6. what the package is, read from it only now: tsubame's installer
//!    package ([`PACKAGE_ID`]), of the version the manifest offers
//!    ([`crate::package`]).
//!
//! Then the SHA-256 once more. An answer from `pkgutil` or Gatekeeper that
//! this version cannot read, or a package it cannot, is no refusal and no
//! pass: the package is kept, unopened, and checked again at the next
//! check ([`Verdict::Unclear`]). The package stays in the program's own
//! container from its download to Installer, and stays while it waits there
//! (`waiting`). The daily run opens a version there once
//! ([`MacState::offered`]; a run by hand opens it again), and Installer asks
//! the user for an administrator's password. The program installs nothing
//! itself.
//!
//! What a run learned of the manifest's and the statement's numbers is on
//! the disk before it downloads anything (`Report::keep_state`), in two
//! files, so that one damaged file forgets nothing (`recall`).

#![forbid(unsafe_code)]

use crate::decide::{self, Decision, Situation};
use crate::keys::{Role, Trusted};
use crate::manifest::{self, Installer, Manifest, Platform};
use crate::package;
use crate::release::{self, Release, Rules};
use crate::sshsig::Crypto;
use crate::state::{self, Outcome, State};
use crate::statement;
use crate::version::Version;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The architecture of the package this program installs.
#[cfg(target_arch = "x86_64")]
pub const ARCH: &str = "x64";
#[cfg(not(target_arch = "x86_64"))]
pub const ARCH: &str = "arm64";

/// The identifier of tsubame's installer package (`TSUBAME_PKG_ID` in
/// packaging/macos/ids.sh), the only package this program opens (check 6).
pub const PACKAGE_ID: &str = "io.github.tattsun.tsubame.pkg";

/// The shortest time between two checks: a day, less an hour.
pub const BETWEEN: u64 = 23 * 60 * 60;

/// After a check that could not reach GitHub, the next one an hour later
/// (a laptop that was offline at its time checks once it is back).
pub const RETRY: u64 = 60 * 60;

/// Once a check is due, one start of the agent in this many, at random,
/// checks: with a start every 20 minutes, two hours later on average. So
/// the checks of a Mac fall at no set time, and seldom right when it wakes
/// or a user logs in.
pub const GATE: u64 = 6;

/// The most `update.log` holds before it starts again.
const LOG_LIMIT: u64 = 256 * 1024;

/// Where the files are fetched from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addresses {
    pub manifest: String,
    pub signature: String,
    pub statement: String,
    pub statement_signature: String,
}

impl Addresses {
    /// The latest release on GitHub.
    pub fn github() -> Addresses {
        Addresses {
            manifest: crate::MACOS_MANIFEST_URL.to_string(),
            signature: crate::MACOS_SIGNATURE_URL.to_string(),
            statement: crate::STATEMENT_URL.to_string(),
            statement_signature: crate::STATEMENT_SIGNATURE_URL.to_string(),
        }
    }
}

/// Which addresses may be fetched, and followed to by a redirect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Policy {
    /// `https` on port 443 to GitHub's two hosts, nothing else
    /// ([`crate::url`]): the program as it is shipped.
    GitHub,
    /// A test build's local server, `http://127.0.0.1:<port>`, in place of
    /// `https://github.com` (`crates/tsubame-update-macos`, feature
    /// `test-config`). Not in a shipped program.
    #[cfg(feature = "test-config")]
    Local(String),
}

impl Policy {
    /// Whether `address` may be fetched, or followed to.
    pub fn allows(&self, address: &str) -> Result<(), String> {
        match self {
            Policy::GitHub => crate::url::parse(address, None)
                .map(|_| ())
                .map_err(|e| e.0),
            #[cfg(feature = "test-config")]
            Policy::Local(origin) => {
                let rest = address
                    .strip_prefix(origin.as_str())
                    .ok_or_else(|| format!("not the test server: {address}"))?;
                if rest.starts_with('/')
                    && !rest.contains('@')
                    && address.len() <= crate::url::LONGEST
                {
                    Ok(())
                } else {
                    Err(format!("not the test server: {address}"))
                }
            }
        }
    }

    /// The address to fetch for one a manifest names (always on GitHub).
    pub fn address(&self, named: &str) -> String {
        match self {
            Policy::GitHub => named.to_string(),
            #[cfg(feature = "test-config")]
            Policy::Local(origin) => match named.strip_prefix("https://github.com") {
                Some(path) => format!("{origin}{path}"),
                None => named.to_string(),
            },
        }
    }
}

/// What the program is built with, and where it keeps its files.
#[derive(Debug, Clone)]
pub struct Config {
    pub addresses: Addresses,
    pub policy: Policy,
    pub trusted: Trusted,
    /// The version installed: this program's own.
    pub installed: Version,
    /// The architecture of the package it installs ([`ARCH`]).
    pub arch: &'static str,
    /// The Team ID the package must be signed by, compiled in
    /// (`TSUBAME_TEAM_ID`); `None` in a development build, which checks
    /// nothing on its own and installs nothing.
    pub team: Option<String>,
    /// `Library/Application Support/io.github.tattsun.tsubame.updater` in
    /// the program's container: the state, the log and the lock.
    pub state: PathBuf,
    /// `Library/Caches/io.github.tattsun.tsubame.updater` in the
    /// container: the package, from its download to Installer.
    pub downloads: PathBuf,
    /// Checks 4 and 5 ([`pkgutil_verdict`], [`gatekeeper_verdict`]).
    /// Always on, but in a test build told otherwise, to open a package no
    /// Developer ID signed.
    pub apple_checks: bool,
    /// Once a check is due, one start in this many checks: [`GATE`]; 1 in
    /// a test build, whose runs must be known in advance.
    pub gate: u64,
    /// Which file the program is, if it is the one Installer put in its
    /// place ([`installed_file`]): another one once tsubame was installed
    /// again (`recall`).
    pub program: Option<String>,
}

/// Where tsubame's installer package puts this program
/// (`TSUBAME_INPUT_METHODS` in packaging/macos/ids.sh; the package's own
/// test, packaging/macos/ci-pkg.sh, finds it there).
pub const PROGRAM: &str = "/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-update";

/// Which file on the disk the installed program is (its file number), if
/// it is the one that runs (`running`): at its `place`, itself and no
/// link, root's, and for nobody else to write. Installing tsubame again,
/// the same version too, puts a new file there, which only an
/// administrator can. Anything else, a copy of the program too, is not an
/// installed one. (Not its volume's number, which another start of the
/// Mac may change.)
pub fn installed_file(running: &Path, place: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    if running != place {
        return None;
    }
    let file = fs::symlink_metadata(place).ok()?;
    let roots = file.is_file() && file.uid() == 0 && file.mode() & 0o022 == 0;
    roots.then(|| file.ino().to_string())
}

/// What a fetch came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetched {
    /// The body, of this many bytes, is in the file.
    Body(u64),
    /// 404: not there.
    NotFound,
}

/// What a program it ran said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// Whether it exited with 0.
    pub success: bool,
    /// Its output, standard output and standard error together.
    pub output: String,
}

/// What Gatekeeper answered about installing a package (the Security
/// framework's `SecAssessmentCopyResult`), as far as the checks read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Assessment {
    /// Whether it allows the installation.
    pub verdict: Option<bool>,
    /// Its source of authority (`Notarized Developer ID`, ...).
    pub source: Option<String>,
    /// Who signed the package, as its certificate names them.
    pub originator: Option<String>,
    /// Set when the verdict is not Gatekeeper's own: `security disabled`
    /// on a Mac with its assessments switched off, which turns a refusal
    /// into an approval (macOS 15 and 26 do so for an enforced assessment
    /// too).
    pub overridden: Option<String>,
    /// The verdict before that override, which Gatekeeper keeps beside
    /// it: its own.
    pub own_verdict: Option<bool>,
}

/// The override of a Mac with Gatekeeper's assessments switched off.
pub const SWITCHED_OFF: &str = "security disabled";

/// What a check of the package came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Passed: the signer.
    Passed(String),
    /// Refused, for a reason this version knows: counted.
    Refused(String),
    /// An answer this version cannot read (a new macOS wording, a tool that
    /// did not run): not counted, and tried again at the next check.
    Unclear(String),
}

/// What the program asks of the system.
pub trait Machine {
    /// The clock, in seconds since 1970.
    fn now(&self) -> u64;
    fn crypto(&self) -> &dyn Crypto;
    /// GET `address` (allowed by the policy), at most `limit` bytes, into
    /// the file `into` (made new, or emptied); redirects only where the
    /// policy allows.
    fn fetch(&mut self, address: &str, limit: u64, into: &Path) -> Result<Fetched, String>;
    /// The SHA-256 of a file, and its size.
    fn hash_file(&self, path: &Path) -> Result<([u8; 32], u64), String>;
    /// `/usr/sbin/pkgutil --check-signature <path>`.
    fn pkgutil(&self, path: &Path) -> Result<Ran, String>;
    /// Gatekeeper's assessment of installing the package, enforced
    /// (`SecAssessmentCreate`); `Err` when it could not judge.
    fn assess(&self, path: &Path) -> Result<Assessment, String>;
    /// Opens the package in Installer, without bringing it to the front.
    fn open_in_installer(&mut self, path: &Path) -> Result<(), String>;
    /// Takes the lock of the state folder (the file `path`) for the rest
    /// of the run: `false` if another run holds it.
    fn lock(&mut self, path: &Path) -> Result<bool, String>;
    /// A random number (for [`GATE`]).
    fn random(&mut self) -> u64;
}

/// What the program was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The agent's run, every 20 minutes: when a check is due ([`due`])
    /// and the [`GATE`] lets it, or `now` (`scheduled --now`, by hand),
    /// check, download, verify, open.
    Scheduled { now: bool },
    /// By hand: fetch and verify the manifest, and say what would happen.
    /// Nothing is downloaded, remembered or opened, and nothing it
    /// remembered is used.
    Check,
}

/// How a run ended: its exit code, and what the settings app shows of
/// it (the lines of [`State::render_status`]), if it is to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub code: i32,
    pub status: Option<String>,
}

/// What the program remembers: the lines of the Windows updater's
/// `state.txt` (crate::state), with when the last check ended in seconds
/// (`checked-at`), the sequence number of the manifest whose packages were
/// refused (`failed-sequence`: a new manifest clears the count), the
/// version last opened in Installer (`offered`), and the version installed
/// then (`offered-to`; 0.5.2 neither writes nor reads that line). They stand
/// between two lines of the Mac's own, by which a file that is not whole is
/// known:
///
/// ```text
/// format 2
/// sequence 1797033600
/// ...
/// end 9
/// ```
///
/// `end` counts the lines before it. A file with neither of the two is
/// read as whole once it has its `checked-at`, which stands after the
/// sequence number, the serial and the failures.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacState {
    pub state: State,
    pub checked_at: Option<u64>,
    pub failed_sequence: Option<u64>,
    /// The version opened in Installer: not opened again but by a run by
    /// hand, and shown as waiting to be installed, until a newer one comes,
    /// or it or another version is installed.
    pub offered: Option<String>,
    /// The version installed when that one was opened, if known. Another one
    /// installed since, and `offered` still newer: that one was not
    /// installed, or was replaced, so it is opened again.
    pub offered_to: Option<String>,
}

/// The first line of the state's files.
const FORMAT: &str = "format 2";

impl MacState {
    /// Reads a whole file; anything else is an error, never a state with
    /// less in it.
    pub fn parse(text: &str) -> Result<MacState, String> {
        let body = text.strip_suffix('\n').ok_or("it is empty or cut short")?;
        if body.contains(|c: char| c.is_control() && c != '\n') {
            return Err("it holds what is no text".into());
        }
        let lines: Vec<&str> = body.split('\n').collect();
        let has = |name: &str| lines.iter().any(|line| line.starts_with(name));
        let whole = if has("format ") {
            lines[0] == FORMAT && lines.last() == Some(&&*format!("end {}", lines.len() - 1))
        } else {
            has("failures ") && has("checked-at ")
        };
        if !whole {
            return Err("it is not whole".into());
        }
        let state = State::parse(text)?;
        let number = |name: &str, value: &str| -> Result<u64, String> {
            value
                .parse()
                .map_err(|_| format!("state.txt has a wrong {name}: {value:?}"))
        };
        let mut read = MacState {
            state,
            ..MacState::default()
        };
        let version = |name: &str, value: &str| -> Result<String, String> {
            Version::parse(value)
                .map(|version| version.to_string())
                .ok_or(format!("state.txt has a wrong {name}: {value:?}"))
        };
        for line in lines {
            if let Some(value) = line.strip_prefix("checked-at ") {
                read.checked_at = Some(number("checked-at", value)?);
            } else if let Some(value) = line.strip_prefix("failed-sequence ") {
                read.failed_sequence = Some(number("failed-sequence", value)?);
            } else if let Some(value) = line.strip_prefix("offered ") {
                read.offered = Some(version("offered", value)?);
            } else if let Some(value) = line.strip_prefix("offered-to ") {
                read.offered_to = Some(version("offered-to", value)?);
            }
        }
        Ok(read)
    }

    pub fn render(&self) -> String {
        let mut text = format!("{FORMAT}\n{}", self.state.render());
        if let Some(at) = self.checked_at {
            text.push_str(&format!("checked-at {at}\n"));
        }
        if let Some(sequence) = self.failed_sequence {
            text.push_str(&format!("failed-sequence {sequence}\n"));
        }
        if let Some(version) = &self.offered {
            text.push_str(&format!("offered {version}\n"));
        }
        if let Some(version) = &self.offered_to {
            text.push_str(&format!("offered-to {version}\n"));
        }
        let lines = text.lines().count();
        text.push_str(&format!("end {lines}\n"));
        text
    }
}

/// The state's two files in the state folder, with the same in both: the
/// second is written once the first is on the disk ([`write_state`]).
const STATE_FILES: [&str; 2] = ["state.txt", "state.copy.txt"];

/// Which installed program found the state unreadable, beside it: its
/// version and its file ([`installed_file`]). Not there while the state can
/// be read.
const UNREADABLE: &str = "unreadable.txt";

/// Reads one of the state's files: `Ok(None)` if there is none.
fn read_state(path: &Path) -> Result<Option<MacState>, String> {
    /// More than a state ever has.
    const MOST: u64 = 64 * 1024;
    let read = fs::File::open(path).and_then(|file| {
        let mut text = String::new();
        file.take(MOST).read_to_string(&mut text)?;
        Ok(text)
    });
    match read {
        Ok(text) => MacState::parse(&text).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// What the program remembers, and what is to be said of it, from the
/// state's two files. One that is damaged or missing forgets nothing: the
/// other has the same. Neither there: a first run. None that can be read,
/// and one there: an error.
fn read_states(dir: &Path) -> Result<(MacState, Option<String>), String> {
    let [first, second] = STATE_FILES.map(|name| read_state(&dir.join(name)));
    match (first, second) {
        (Ok(None), Ok(None)) => Ok((MacState::default(), None)),
        (Ok(Some(mut state)), Ok(other)) => {
            if let Some(other) = other {
                let (state, other) = (&mut state.state, other.state);
                state.sequence = state.sequence.max(other.sequence);
                state.key_serial = state.key_serial.max(other.key_serial);
            }
            Ok((state, None))
        }
        (Ok(Some(state)), Err(why)) => {
            let said = format!("the state's copy is written again: {why}");
            Ok((state, Some(said)))
        }
        (first, Ok(Some(state))) => {
            let why = first.err().unwrap_or("it is missing".into());
            let said = format!("the state is read from its copy: {why}");
            Ok((state, Some(said)))
        }
        (Err(why), _) | (_, Err(why)) => Err(why),
    }
}

/// A state that cannot be read, which ends the run.
#[derive(Debug)]
struct Unreadable {
    why: String,
    /// Whether that is noted ([`UNREADABLE`]), so that installing tsubame
    /// again, once, starts afresh.
    noted: bool,
}

/// The state a run begins with, and what is to be said of it. One that
/// cannot be read ends the run, because a start afresh would forget the
/// manifest's sequence number and the statement's serial. It lasts until
/// tsubame is installed again, by hand (nothing updates it meanwhile): an
/// installed program that is another file, or another version, than the
/// installed one that found the state unreadable starts afresh, as on a
/// Mac that never had tsubame, from the serial it was built with and its
/// own version. A program that is not the installed one changes nothing.
fn recall(config: &Config) -> Result<(MacState, Option<String>), Unreadable> {
    let marker = config.state.join(UNREADABLE);
    let why = match read_states(&config.state) {
        Ok(read) => {
            let _ = fs::remove_file(&marker);
            return Ok(read);
        }
        Err(why) => why,
    };
    let Some(program) = &config.program else {
        return Err(Unreadable { why, noted: false });
    };
    let this = format!("{} {program}\n", config.installed);
    let found = fs::read_to_string(&marker).unwrap_or_default();
    if found == this {
        return Err(Unreadable { why, noted: true });
    }
    let whole = found
        .strip_suffix('\n')
        .and_then(|line| line.split_once(' '))
        .is_some_and(|(version, file)| {
            Version::parse(version).is_some() && file.parse::<u64>().is_ok()
        });
    if whole {
        let said = format!(
            "the state could not be read ({why}); tsubame was installed again since, and starts afresh"
        );
        return Ok((MacState::default(), Some(said)));
    }
    let noted = write_file(&marker, &this).is_ok();
    Err(Unreadable { why, noted })
}

/// Keeps the state: each file whole or as it was, one after the other, so
/// that whenever the power goes, one of them has the state before or this
/// one.
fn write_state(dir: &Path, state: &MacState) -> Result<(), String> {
    let text = state.render();
    for name in STATE_FILES {
        write_file(&dir.join(name), &text)?;
    }
    let _ = fs::remove_file(dir.join(UNREADABLE));
    Ok(())
}

/// Whether the agent's run checks now: never checked, the clock gone
/// back, a day since the last check, or an hour since one that could not
/// reach GitHub.
pub fn due(state: &MacState, now: u64) -> bool {
    match state.checked_at {
        None => true,
        Some(at) if at > now => true,
        Some(at) => {
            let wait = if state.state.outcome == Some(Outcome::CheckFailed) {
                RETRY
            } else {
                BETWEEN
            };
            now - at >= wait
        }
    }
}

/// The statuses `pkgutil --check-signature` gives a package that is not
/// signed by an Apple Developer ID, which refuse it. Any other status but
/// [`DEVELOPER_ID`] is one this version does not know: unclear.
const NOT_DEVELOPER_ID: [&str; 8] = [
    "no signature",
    "signed by untrusted certificate",
    "signed by a certificate trusted on this system",
    "signed by a certificate trusted by Mac OS X",
    "signed by a certificate trusted by macOS",
    "signed Apple Software",
    "signed by a certificate that has since expired",
    "signed by a revoked certificate",
];

/// `pkgutil`'s status for a package signed with an Apple Developer ID.
const DEVELOPER_ID: &str = "signed by a developer certificate issued by Apple for distribution";

/// What `pkgutil --check-signature` must say of a package by the team:
/// its status line, Apple's Developer ID for distribution, and a chain
/// whose first certificate is the team's Developer ID Installer and whose
/// last is Apple's root. Passed: the signer's line. A status of
/// `NOT_DEVELOPER_ID`, or a Developer ID of another team, refuses it;
/// anything this version cannot read is unclear.
///
/// ```text
/// Package "tsubame-0.6.0-macos-arm64.pkg":
///    Status: signed by a developer certificate issued by Apple for distribution
///    ...
///    Certificate Chain:
///     1. Developer ID Installer: <name> (<Team ID>)
///        ...
///     2. Developer ID Certification Authority
///        ...
///     3. Apple Root CA
/// ```
pub fn pkgutil_verdict(ran: &Ran, team: &str) -> Verdict {
    let refuse = |why: String| Verdict::Refused(format!("pkgutil: {why}"));
    let unclear = |why: String| Verdict::Unclear(format!("pkgutil: {why}"));
    let lines: Vec<&str> = ran.output.lines().map(str::trim).collect();
    let Some(status) = lines.iter().find_map(|line| line.strip_prefix("Status: ")) else {
        let first = lines
            .iter()
            .find(|line| !line.is_empty())
            .unwrap_or(&"nothing");
        return unclear(format!("no status in what it said ({first})"));
    };
    if status != DEVELOPER_ID {
        if !NOT_DEVELOPER_ID.contains(&status) {
            return unclear(format!("a status this version does not know ({status})"));
        }
        if !ran.success {
            return refuse(format!("the package's signature does not check ({status})"));
        }
        return refuse(format!(
            "the package is not signed with an Apple Developer ID ({status})"
        ));
    }
    if !ran.success {
        return unclear(format!("it failed, with the status {status}"));
    }
    let Some(start) = lines.iter().position(|line| *line == "Certificate Chain:") else {
        return unclear("no certificate chain".into());
    };
    let chain: Vec<&str> = lines[start + 1..]
        .iter()
        .filter_map(|line| {
            let (number, name) = line.split_once(". ")?;
            number.parse::<u32>().ok().map(|_| name)
        })
        .collect();
    let (Some(leaf), Some(root)) = (chain.first(), chain.last()) else {
        return unclear("no certificate in the chain".into());
    };
    let by_team = leaf
        .strip_prefix("Developer ID Installer: ")
        .is_some_and(|name| name.ends_with(&format!(" ({team})")));
    if !by_team {
        return refuse(format!(
            "signed by {leaf}, not by the team's Developer ID Installer ({team})"
        ));
    }
    if chain.len() < 3 || !root.starts_with("Apple Root CA") {
        return unclear(format!("a chain this version does not know ({chain:?})"));
    }
    Verdict::Passed(leaf.to_string())
}

/// What Gatekeeper must say of installing a package by the team: allowed,
/// with the source of authority "Notarized Developer ID", signed by the
/// team's Developer ID Installer. A rejection with a reason, another
/// source, or another signer refuses it; an answer without them is
/// unclear.
pub fn gatekeeper_verdict(assessment: &Assessment, team: &str) -> Verdict {
    let refuse = |why: String| Verdict::Refused(format!("Gatekeeper: {why}"));
    let unclear = |why: String| Verdict::Unclear(format!("Gatekeeper: {why}"));
    // Assessments switched off: the verdict Gatekeeper came to before the
    // switch made it an approval. Any other override: not its own.
    let verdict = match assessment.overridden.as_deref() {
        None => assessment.verdict,
        Some(SWITCHED_OFF) if assessment.own_verdict.is_some() => assessment.own_verdict,
        Some(overridden) => return unclear(format!("not its own verdict ({overridden})")),
    };
    let Some(verdict) = verdict else {
        return unclear("no verdict".into());
    };
    let source = assessment.source.as_deref();
    if !verdict {
        return match source {
            Some(source) => refuse(format!("the package is not accepted (source: {source})")),
            None => unclear("rejected, without saying why".into()),
        };
    }
    match source {
        None => return unclear("accepted, with no source".into()),
        Some("Notarized Developer ID") => {}
        Some(other) => return refuse(format!("the package is not notarized (source: {other})")),
    }
    let Some(origin) = assessment.originator.as_deref() else {
        return unclear("accepted as notarized, without the signer".into());
    };
    let by_team = origin
        .strip_prefix("Developer ID Installer: ")
        .is_some_and(|name| name.ends_with(&format!(" ({team})")));
    if !by_team {
        return refuse(format!(
            "the package's origin is {origin}, not the team ({team})"
        ));
    }
    Verdict::Passed(origin.to_string())
}

/// One line in the log, `update.log` in the state folder, started again
/// past [`LOG_LIMIT`]. Nothing if it cannot be written.
fn log_line(dir: &Path, line: &str) {
    let path = dir.join("update.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let _ = fs::rename(&path, dir.join("update.old.log"));
    }
    if let Ok(mut file) = fs::OpenOptions::new().append(true).create(true).open(&path) {
        let _ = writeln!(file, "{line}");
    }
}

/// A folder of the user's, made if it is not there, for the user alone.
fn private_dir(path: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let metadata =
        fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !metadata.is_dir() {
        return Err(format!("{} is not a folder", path.display()));
    }
    Ok(())
}

/// Whether a file system says that it does not know a request: `EINVAL`,
/// `ENOTTY`, `ENOTSUP` or `EOPNOTSUPP`, as macOS's kernel reads its file
/// systems. A full disk or an error of the disk is another answer.
fn not_known(error: &std::io::Error) -> bool {
    const ANSWERS: &[i32] = if cfg!(target_os = "macos") {
        &[22, 25, 45, 102]
    } else {
        &[22, 25, 95]
    };
    error.raw_os_error().is_some_and(|e| ANSWERS.contains(&e))
}

/// How a file's bytes got to the disk: `full`, through the drive's own
/// memory too (F_FULLFSYNC); where the file system does not know that (a
/// home on a server), as `plain` (fsync) gets them there; where it knows
/// neither, as writing did. Any other failure is one.
fn synced(
    full: std::io::Result<()>,
    plain: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    match full {
        Err(error) if not_known(&error) => match plain() {
            Err(error) if not_known(&error) => Ok(()),
            done => done,
        },
        done => done,
    }
}

/// fsync(2), which `File::sync_all` is but on macOS.
fn plain_sync(file: &fs::File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    return crate::mac::sync(file);
    #[cfg(not(target_os = "macos"))]
    file.sync_all()
}

/// Writes a file whole: a new file beside it, on the disk before it is
/// renamed over the old one ([`synced`]), so that the name has either the
/// old file or all of the new one.
fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let new = path.with_extension("new");
    fs::File::create(&new)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            synced(file.sync_all(), || plain_sync(&file))
        })
        .map_err(|error| format!("{}: {error}", new.display()))?;
    fs::rename(&new, path).map_err(|error| format!("{}: {error}", path.display()))?;
    // The new name on the disk as well, where the file system can say so.
    if let Some(dir) = path.parent() {
        let _ = fs::File::open(dir).and_then(|dir| dir.sync_all());
    }
    Ok(())
}

/// Where a run reports: standard output, and in a scheduled run the log
/// and the state.
struct Report<'a> {
    config: &'a Config,
    keep: bool,
    state: MacState,
    /// The sequence number read at the start: never written lower.
    read_sequence: Option<u64>,
    now: u64,
}

impl Report<'_> {
    fn say(&self, line: &str) {
        println!("{line}");
        if self.keep {
            log_line(
                &self.config.state,
                &format!("{} {line}", state::utc(self.now)),
            );
        }
    }

    /// Writes what is remembered to the disk, no number lower than it was.
    fn keep_state(&mut self) -> Result<(), String> {
        let state = &mut self.state.state;
        state.sequence = state.sequence.max(self.read_sequence);
        write_state(&self.config.state, &self.state)
    }

    fn end(
        mut self,
        outcome: Outcome,
        version: Option<&Version>,
        result: &str,
        code: i32,
    ) -> Ended {
        self.say(result);
        if !self.keep {
            return Ended { code, status: None };
        }
        let state = &mut self.state.state;
        state.checked = Some(state::utc(self.now));
        state.outcome = Some(outcome);
        state.version = version.map(Version::to_string);
        // The first of the checks in a row that came to nothing; not one
        // ahead of a clock that was set back.
        let ended = state::utc(self.now);
        let first = state.failing_since.take().filter(|since| *since <= ended);
        state.failing_since = (!outcome.settled()).then(|| first.unwrap_or(ended));
        state.result = Some(result.to_string());
        self.state.checked_at = Some(self.now);
        if let Err(error) = self.keep_state() {
            self.say(&format!("the state could not be kept: {error}"));
        }
        Ended {
            code,
            status: Some(self.state.state.render_status()),
        }
    }
}

/// Why a download, or the checks of the package, came to nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Failed {
    /// The connection, this computer, or a release without its package: may
    /// well work next time.
    Trouble(String),
    /// What arrived was refused: counted, so that the same package is not
    /// fetched every day.
    Refused(String),
    /// `pkgutil` or Gatekeeper answered what this version cannot read: not
    /// counted; the package is kept and checked again next time.
    Unclear(String),
}

/// Runs the program as `mode` asks.
pub fn run(config: &Config, mode: Mode, machine: &mut dyn Machine) -> Ended {
    let now = machine.now();
    let mut report = Report {
        config,
        keep: false,
        state: MacState::default(),
        read_sequence: None,
        now,
    };
    let Mode::Scheduled { now: by_hand } = mode else {
        return check(report, machine);
    };
    if config.team.is_none() {
        // A build without a team, as CI's: nothing it could install (checks
        // 4 and 5 need the team), so no reason to ask GitHub.
        println!("a development build does not check for updates");
        return Ended {
            code: 0,
            status: None,
        };
    }
    if let Err(why) = private_dir(&config.state).and_then(|()| private_dir(&config.downloads)) {
        return stopped(now, Outcome::Broken, &format!("not checked: {why}"));
    }
    match machine.lock(&config.state.join("lock")) {
        Ok(true) => {}
        Ok(false) => {
            println!("another run holds the lock; this one stops");
            return Ended {
                code: 0,
                status: None,
            };
        }
        Err(why) => {
            let why = format!("not checked: the lock: {why}");
            return stopped(now, Outcome::Broken, &why);
        }
    }
    let said = match recall(config) {
        Ok((state, said)) => {
            report.read_sequence = state.state.sequence;
            report.state = state;
            said
        }
        Err(Unreadable { why, noted }) => {
            let why = format!("not checked: the state cannot be read ({why})");
            log_line(&config.state, &format!("{} {why}", state::utc(now)));
            let outcome = match noted {
                true => Outcome::StateUnreadable,
                false => Outcome::Broken,
            };
            return stopped(now, outcome, &why);
        }
    };
    if !by_hand
        && (!due(&report.state, now) || !machine.random().is_multiple_of(config.gate.max(1)))
    {
        return Ended {
            code: 0,
            status: None,
        };
    }
    report.keep = true;
    if let Some(said) = said {
        report.say(&said);
    }
    scheduled(report, machine, by_hand)
}

/// A run that has no state to begin with: said, and shown in the settings,
/// with nothing remembered.
fn stopped(now: u64, outcome: Outcome, why: &str) -> Ended {
    println!("{why}");
    let shown = State {
        checked: Some(state::utc(now)),
        outcome: Some(outcome),
        result: Some(why.to_string()),
        ..State::default()
    };
    Ended {
        code: 1,
        status: Some(shown.render_status()),
    }
}

/// The manifest of the latest release, checked and read; or how the run
/// ends.
struct Offered {
    manifest: Manifest,
    role: Role,
}

/// A small file whole, or `None` if it is not there.
fn fetch_small(
    config: &Config,
    machine: &mut dyn Machine,
    address: &str,
    limit: u64,
    scratch: &Path,
) -> Result<Option<Vec<u8>>, String> {
    config.policy.allows(address)?;
    let fetched = machine.fetch(address, limit, scratch)?;
    let bytes = match fetched {
        Fetched::NotFound => None,
        Fetched::Body(_) => {
            let bytes =
                fs::read(scratch).map_err(|error| format!("{}: {error}", scratch.display()))?;
            if bytes.len() as u64 > limit {
                return Err(format!("{address}: longer than {limit} bytes"));
            }
            Some(bytes)
        }
    };
    let _ = fs::remove_file(scratch);
    Ok(bytes)
}

/// Fetches the statement, the manifest and its signature, and checks
/// them (checks 1 and 2 begin here). `Err` is how the run ends.
fn offered(
    report: &mut Report<'_>,
    machine: &mut dyn Machine,
    scratch: &Path,
) -> Result<Offered, (Outcome, String, i32)> {
    let config = report.config;
    let failed = |why: String| (Outcome::CheckFailed, format!("the check failed: {why}"), 1);
    let addresses = &config.addresses;
    // The statement naming the CI key, on every check and first: whatever
    // the release has or lacks besides, a statement that revokes the CI key
    // is remembered by the first check that sees it (docs/updater.md, "The
    // CI key"). One that cannot be fetched ends the check; one that neither
    // key compiled in signed, or an older one, is not used, here nor for
    // the manifest below.
    let statement_files = fetch_small(
        config,
        machine,
        &addresses.statement,
        crate::STATEMENT_LIMIT,
        scratch,
    )
    .and_then(|bytes| {
        let Some(bytes) = bytes else { return Ok(None) };
        let signature = fetch_small(
            config,
            machine,
            &addresses.statement_signature,
            crate::SIGNATURE_LIMIT,
            scratch,
        )?;
        Ok(signature.map(|signature| (bytes, signature)))
    })
    .map_err(failed)?;
    let statement_files = statement_files
        .as_ref()
        .map(|(bytes, signature)| (bytes.as_slice(), signature.as_slice()));
    let lowest = statement::lowest(report.state.state.key_serial);
    if let Some((bytes, signature)) = statement_files {
        match statement::verify_statement(
            bytes,
            signature,
            &config.trusted,
            lowest,
            machine.crypto(),
        ) {
            Ok(read) => {
                let serial = &mut report.state.state.key_serial;
                *serial = (*serial).max(Some(read.serial));
            }
            Err(why) => report.say(&format!("the statement is not used: {why}")),
        }
    }
    let manifest_bytes = match fetch_small(
        config,
        machine,
        &addresses.manifest,
        crate::MANIFEST_LIMIT,
        scratch,
    ) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Err((
                Outcome::NoRelease,
                "no release offers updates for the Mac yet (no macOS manifest in the latest release)"
                    .into(),
                0,
            ));
        }
        Err(why) => return Err(failed(why)),
    };
    let signature = match fetch_small(
        config,
        machine,
        &addresses.signature,
        crate::SIGNATURE_LIMIT,
        scratch,
    ) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Err((
                Outcome::NotSigned,
                "the latest release's macOS manifest is not signed (yet); nothing is opened".into(),
                0,
            ));
        }
        Err(why) => return Err(failed(why)),
    };
    let (checked, serial) = statement::verify_manifest_on(
        Platform::Macos,
        &signature,
        &manifest_bytes,
        statement_files,
        &config.trusted,
        lowest,
        machine.crypto(),
    );
    let role = checked.map_err(|why| (Outcome::Refused, format!("refused: {why}"), 1))?;
    if role == Role::Ci {
        report.say(&format!(
            "the manifest is signed by the CI key that statement {} names",
            serial.unwrap_or(0)
        ));
    }
    let manifest = manifest::parse_on(Platform::Macos, &manifest_bytes, false)
        .map_err(|why| (Outcome::Refused, format!("refused: {why}"), 1))?;
    Ok(Offered { manifest, role })
}

/// How a run ends whose manifest `why` keeps from being acted on.
fn refused_by(why: &decide::Refusal) -> Outcome {
    match why.by_hand() {
        true => Outcome::InstallByHand,
        false => Outcome::NotInstalled,
    }
}

fn situation<'a>(config: &'a Config, report: &Report<'_>, role: Role) -> Situation<'a> {
    Situation {
        installed: config.installed,
        remembered: if report.keep {
            report.state.state.sequence
        } else {
            None
        },
        signed_by: role,
        trusted: &config.trusted,
        require_authenticode: false,
        publisher: "",
        arch: config.arch,
        now: report.now,
    }
}

/// `check`: what the latest release offers, and what a scheduled run
/// would do with it, without downloading anything.
fn check(report: Report<'_>, machine: &mut dyn Machine) -> Ended {
    let mut report = report;
    report.say(&format!(
        "tsubame {} checks for updates (by hand: nothing is downloaded or remembered)",
        report.config.installed
    ));
    static CHECKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let scratch = std::env::temp_dir().join(format!(
        "tsubame-update-check-{}-{}",
        std::process::id(),
        CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let result = offered(&mut report, machine, &scratch);
    let _ = fs::remove_file(&scratch);
    let offered = match result {
        Ok(offered) => offered,
        Err((outcome, why, code)) => return report.end(outcome, None, &why, code),
    };
    let config = report.config;
    let (decision, _) =
        decide::decide(&offered.manifest, &situation(config, &report, offered.role));
    let version = offered.manifest.version;
    match decision {
        Decision::UpToDate => {
            let why = format!("up to date ({}; the latest is {version})", config.installed);
            report.end(Outcome::UpToDate, Some(&version), &why, 0)
        }
        Decision::Refuse(why) => report.end(
            refused_by(&why),
            Some(&version),
            &format!("not installed: {why}"),
            1,
        ),
        Decision::Install { installer, .. } => {
            let why = if config.team.is_some() {
                format!(
                    "{version} is available ({}); the scheduled run downloads and checks it, and opens it in Installer",
                    installer.name
                )
            } else {
                format!(
                    "{version} is available ({}); a development build opens nothing, having no team to check the package's signature against",
                    installer.name
                )
            };
            report.end(Outcome::Available, Some(&version), &why, 0)
        }
    }
}

/// The scheduled run, once it is due and the lock is held.
fn scheduled(mut report: Report<'_>, machine: &mut dyn Machine, by_hand: bool) -> Ended {
    let config = report.config;
    report.say(&format!("tsubame {} checks for updates", config.installed));
    let scratch = config.downloads.join("fetched.part");
    let offered = match offered(&mut report, machine, &scratch) {
        Ok(offered) => offered,
        Err((outcome, why, code)) => return report.end(outcome, None, &why, code),
    };
    let (decision, remember) =
        decide::decide(&offered.manifest, &situation(config, &report, offered.role));
    if let Some(sequence) = remember {
        report.state.state.sequence = Some(sequence);
    }
    // A manifest other than the one whose packages were refused starts the
    // count again: a release fixed, or the next one.
    let sequence = offered.manifest.sequence;
    if report
        .state
        .failed_sequence
        .is_some_and(|failed| failed != sequence)
    {
        report.state.state.failures = 0;
        report.state.failed_sequence = None;
    }
    let version = offered.manifest.version;
    let installer = match decision {
        Decision::UpToDate => {
            clean(&config.downloads, &[]);
            report.state.offered = None;
            report.state.offered_to = None;
            let why = format!("up to date ({}; the latest is {version})", config.installed);
            return report.end(Outcome::UpToDate, Some(&version), &why, 0);
        }
        Decision::Refuse(why) => {
            let outcome = refused_by(&why);
            let why = format!("not installed: {why}");
            return report.end(outcome, Some(&version), &why, 1);
        }
        Decision::Install { installer, .. } => installer.clone(),
    };
    let Some(team) = config.team.as_deref() else {
        let why = format!("{version} is available; a development build opens nothing");
        return report.end(Outcome::Available, Some(&version), &why, 0);
    };
    if !by_hand && report.state.state.failures >= state::FAILURES {
        let why = format!(
            "{} packages of this release in a row were refused; the next release, or a run by hand, tries again",
            report.state.state.failures
        );
        return report.end(Outcome::Waiting, Some(&version), &why, 0);
    }
    let installed = config.installed.to_string();
    let opened = report.state.offered.as_deref() == Some(version.to_string().as_str())
        && report
            .state
            .offered_to
            .as_ref()
            .is_none_or(|to| *to == installed);
    if !by_hand && opened {
        let why = format!(
            "{version} was downloaded, checked and opened in Installer before; it waits to be installed"
        );
        return report.end(Outcome::Offered, Some(&version), &why, 0);
    }
    // The numbers this run learned, on the disk before it acts on them:
    // where they cannot be kept, nothing is downloaded or opened.
    if let Err(why) = report.keep_state() {
        return not_kept(report, &version, &why);
    }
    // Another version's package that waits in Installer stays there,
    // whatever becomes of this one.
    let waiting = waiting(config, &report.state, version);
    let waiting = waiting.as_deref();
    let refused = |report: &mut Report<'_>| {
        clean(&config.downloads, waiting.as_slice());
        report.state.state.failures += 1;
        report.state.failed_sequence = Some(sequence);
    };
    let path = match download(&mut report, machine, &installer, waiting) {
        Ok(path) => path,
        Err(Failed::Trouble(why) | Failed::Unclear(why)) => {
            let why = format!("not installed: {why}");
            return report.end(Outcome::NotInstalled, Some(&version), &why, 1);
        }
        Err(Failed::Refused(why)) => {
            refused(&mut report);
            let why = format!("not installed: {why}");
            return report.end(Outcome::NotInstalled, Some(&version), &why, 1);
        }
    };
    match check_package(config, machine, &path, &installer, team, version) {
        Ok(()) => {}
        Err(Failed::Refused(why)) => {
            // Refused after the whole download: counted, so that it is not
            // downloaded again every day.
            refused(&mut report);
            let why = format!("not installed: {why}");
            return report.end(Outcome::NotInstalled, Some(&version), &why, 1);
        }
        Err(Failed::Unclear(why)) => {
            // Kept, and checked again at the next check.
            let why = format!("not opened: the package could not be checked ({why})");
            return report.end(Outcome::CannotCheck, Some(&version), &why, 1);
        }
        Err(Failed::Trouble(why)) => {
            clean(&config.downloads, waiting.as_slice());
            let why = format!("not installed: {why}");
            return report.end(Outcome::NotInstalled, Some(&version), &why, 1);
        }
    }
    // Kept once more, with the time, so that whatever becomes of this run,
    // the starts after it today leave Installer alone.
    report.state.checked_at = Some(report.now);
    if let Err(why) = report.keep_state() {
        return not_kept(report, &version, &why);
    }
    report.say(&format!("opening {} in Installer", installer.name));
    match machine.open_in_installer(&path) {
        Ok(()) => {
            report.state.state.failures = 0;
            report.state.failed_sequence = None;
            report.state.offered = Some(version.to_string());
            report.state.offered_to = Some(installed);
            let why = format!(
                "{version} is downloaded and checked, and open in Installer, which asks for an administrator's password to install it"
            );
            report.end(Outcome::Offered, Some(&version), &why, 0)
        }
        Err(why) => {
            let why = format!("not installed: Installer could not be opened ({why})");
            report.end(Outcome::NotInstalled, Some(&version), &why, 1)
        }
    }
}

/// The end of a run that could not keep its state before it acted.
fn not_kept(report: Report<'_>, version: &Version, why: &str) -> Ended {
    let why = format!("not installed: the state could not be kept ({why})");
    report.end(Outcome::NotInstalled, Some(version), &why, 1)
}

/// The package of the version opened in Installer before, if it may still
/// wait there: one between the version installed and `offered`, the one the
/// release has now. Its window may need the file when the user goes on, a day
/// or a week later. (One newer than the release's was withdrawn: it is not
/// kept.)
fn waiting(config: &Config, state: &MacState, offered: Version) -> Option<String> {
    let version = Version::parse(state.offered.as_deref()?)?;
    (config.installed < version && version < offered)
        .then(|| Platform::Macos.installer_name(&version, config.arch))
}

/// Deletes what the downloads folder holds but the files `keep`.
fn clean(dir: &Path, keep: &[&str]) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if keep.iter().any(|name| entry.file_name() == *name) {
            continue;
        }
        let _ = fs::remove_file(entry.path());
    }
}

/// The package, in the downloads folder with its size and SHA-256 (check
/// 3): the one fetched before if it still has them, else fetched now. What
/// else the folder holds goes, but for the package `waiting`.
fn download(
    report: &mut Report<'_>,
    machine: &mut dyn Machine,
    installer: &Installer,
    waiting: Option<&str>,
) -> Result<PathBuf, Failed> {
    let config = report.config;
    let path = config.downloads.join(&installer.name);
    let mut keep = vec![installer.name.as_str()];
    keep.extend(waiting);
    clean(&config.downloads, &keep);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        if matches_manifest(machine, &path, installer).is_ok() {
            report.say(&format!("{} was downloaded before", installer.name));
            return Ok(path);
        }
        let _ = fs::remove_file(&path);
    }
    let address = config.policy.address(&installer.url);
    config.policy.allows(&address).map_err(Failed::Refused)?;
    report.say(&format!("downloading {address}"));
    let part = config.downloads.join(format!("{}.part", installer.name));
    let fetched = machine.fetch(&address, installer.size, &part);
    let fetched = match fetched {
        Ok(fetched) => fetched,
        Err(why) => {
            let _ = fs::remove_file(&part);
            return Err(Failed::Trouble(why));
        }
    };
    // Not there says nothing against the package, which may be there
    // tomorrow; counted, three such days would end the daily tries.
    if fetched == Fetched::NotFound {
        let _ = fs::remove_file(&part);
        return Err(Failed::Trouble(
            "the package the manifest names is not in the release".into(),
        ));
    }
    if let Err(why) = matches_manifest(machine, &part, installer) {
        let _ = fs::remove_file(&part);
        return Err(why);
    }
    fs::rename(&part, &path)
        .map_err(|error| Failed::Trouble(format!("{}: {error}", path.display())))?;
    Ok(path)
}

/// Check 3: the file has the manifest's size and SHA-256.
fn matches_manifest(
    machine: &dyn Machine,
    path: &Path,
    installer: &Installer,
) -> Result<(), Failed> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| Failed::Trouble(error.to_string()))?;
    if !metadata.is_file() {
        return Err(Failed::Refused(format!("{} is not a file", path.display())));
    }
    let (sum, size) = machine.hash_file(path).map_err(Failed::Trouble)?;
    if size != installer.size {
        return Err(Failed::Refused(format!(
            "the package has {size} bytes, the manifest says {}",
            installer.size
        )));
    }
    if sum != installer.sha256 {
        return Err(Failed::Refused(format!(
            "the package's SHA-256 is {}, the manifest's {}",
            manifest::hex(&sum),
            manifest::hex(&installer.sha256)
        )));
    }
    Ok(())
}

/// Checks 4 to 6, then check 3 again, right before Installer opens it.
fn check_package(
    config: &Config,
    machine: &dyn Machine,
    path: &Path,
    installer: &Installer,
    team: &str,
    version: Version,
) -> Result<(), Failed> {
    if config.apple_checks {
        apple_checks(machine, path, team)?;
    }
    is_tsubame(path, version)?;
    matches_manifest(machine, path, installer)
}

/// Check 6: the package is tsubame's installer package, of the version
/// the manifest offers. One that is another is refused; one that cannot be
/// read is unclear.
fn is_tsubame(path: &Path, version: Version) -> Result<(), Failed> {
    let package = fs::File::open(path)
        .map_err(|error| error.to_string())
        .and_then(|mut file| package::identity(&mut file))
        .map_err(|why| Failed::Unclear(format!("what the package is: {why}")))?;
    if package.identifier != PACKAGE_ID {
        return Err(Failed::Refused(format!(
            "the package is {}, not tsubame's installer package ({PACKAGE_ID})",
            package.identifier
        )));
    }
    if package.version != version.to_string() {
        return Err(Failed::Refused(format!(
            "the package is of version {}, the manifest's is {version}",
            package.version
        )));
    }
    Ok(())
}

/// Checks 4 and 5: the signers they name.
fn apple_checks(machine: &dyn Machine, path: &Path, team: &str) -> Result<[String; 2], Failed> {
    let into = |verdict| match verdict {
        Verdict::Passed(signer) => Ok(signer),
        Verdict::Refused(why) => Err(Failed::Refused(why)),
        Verdict::Unclear(why) => Err(Failed::Unclear(why)),
    };
    let ran = machine
        .pkgutil(path)
        .map_err(|why| Failed::Unclear(format!("pkgutil: {why}")))?;
    let signer = into(pkgutil_verdict(&ran, team))?;
    let assessment = machine
        .assess(path)
        .map_err(|why| Failed::Unclear(format!("Gatekeeper could not judge: {why}")))?;
    let origin = into(gatekeeper_verdict(&assessment, team))?;
    Ok([signer, origin])
}

/// `verify-release <dir> <version> [--trial]`: a release's macOS files as
/// the updater of `installed` (the latest published version, or the oldest
/// a release updates when there is none) would take them, offline: the
/// macOS manifest with the statement beside it (checks 1 and 2,
/// [`release::verify_on`]), then the package it names in the folder (checks
/// 3 to 6). For the release workflow's `macos-try`,
/// on the signed files. What passed goes into `lines`, a line each, also
/// when a later check refuses.
pub fn verify_release(
    config: &Config,
    dir: &Path,
    installed: &Version,
    trial: bool,
    machine: &dyn Machine,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    let read = |name: &str, limit: u64| -> Result<Option<Vec<u8>>, String> {
        let path = dir.join(name);
        match fs::read(&path) {
            Ok(bytes) if bytes.len() as u64 <= limit => Ok(Some(bytes)),
            Ok(_) => Err(format!("{name}: longer than {limit} bytes")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    };
    let name = crate::MACOS_MANIFEST_NAME;
    let manifest = read(name, crate::MANIFEST_LIMIT)?.ok_or(format!("no {name}"))?;
    let signature =
        read(&format!("{name}.sig"), crate::SIGNATURE_LIMIT)?.ok_or(format!("no {name}.sig"))?;
    let statement = read(crate::STATEMENT_NAME, crate::STATEMENT_LIMIT)?;
    let statement_signature = read(
        &format!("{}.sig", crate::STATEMENT_NAME),
        crate::SIGNATURE_LIMIT,
    )?;
    let statement = match (&statement, &statement_signature) {
        (Some(bytes), Some(signature)) => Some((bytes.as_slice(), signature.as_slice())),
        (None, None) => None,
        _ => return Err("the statement without its signature, or the other way round".into()),
    };
    let release = Release {
        manifest: (&manifest, &signature),
        statement,
        trial,
    };
    let rules = Rules {
        require_authenticode: false,
        publisher: "",
    };
    let verified = release::verify_on(
        Platform::Macos,
        &release,
        installed,
        &config.trusted,
        rules,
        machine.now(),
        machine.crypto(),
    )?;
    lines.extend(verified.lines);
    let team = config
        .team
        .as_deref()
        .ok_or("a development build has no team to check the package's signature against")?;
    for install in &verified.installs {
        let installer = &install.installer;
        let path = dir.join(&installer.name);
        let named = |why: String| format!("{}: {why}", installer.name);
        let said = |why: Failed| match why {
            Failed::Trouble(why) | Failed::Refused(why) => named(why),
            Failed::Unclear(why) => named(format!("could not be checked: {why}")),
        };
        matches_manifest(machine, &path, installer).map_err(said)?;
        lines.push(named("the manifest's size and SHA-256".into()));
        if config.apple_checks {
            let [signer, origin] = apple_checks(machine, &path, team).map_err(said)?;
            lines.push(named(format!("pkgutil: signed by {signer}")));
            lines.push(named(format!(
                "Gatekeeper: accepted, notarized, signed by {origin}"
            )));
        } else {
            lines.push(named(
                "pkgutil and Gatekeeper not asked (a test build told so)".into(),
            ));
        }
        let version = verified.manifest.version;
        is_tsubame(&path, version).map_err(said)?;
        lines.push(named(format!("tsubame's installer package, {version}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
