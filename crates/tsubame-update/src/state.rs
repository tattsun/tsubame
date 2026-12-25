//! What the updater remembers between runs: `updates\state.txt` in the
//! installation directory, which only the system account and
//! administrators can open (the updater sets that directory's access list
//! itself), and which an upgrade leaves alone. One `name value` per line:
//!
//! ```text
//! sequence 1797033600
//! key-serial 1
//! failures 0
//! checked 2026-12-12T10:00:00Z
//! outcome up-to-date
//! version 0.2.0
//! result up to date (0.2.0; the latest is 0.2.0)
//! ```
//!
//! The last four lines are also written to `updates\status.txt`
//! ([`State::render_status`]), which users may read: the settings program,
//! which must not link this crate, reads it and words the outcome (one word
//! of [`Outcome`]) in the user's language. A check or an update that came
//! to nothing may have two lines more, `reason` (a word of [`Reason`]) and
//! `code` (the number of the error). Nothing the updater decides by is in
//! it.

#![forbid(unsafe_code)]

use crate::trouble::Reason;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// The highest sequence number of a manifest acted on.
    pub sequence: Option<u64>,
    /// The highest serial of a statement naming the CI key seen
    /// ([`crate::statement`]). An updater that knows no statement skips the
    /// line and writes the file without it.
    pub key_serial: Option<u64>,
    /// Failed installations in a row; at three, only *Check now* tries.
    pub failures: u32,
    /// When the last check ended (UTC, `YYYY-MM-DDTHH:MM:SSZ`).
    pub checked: Option<String>,
    /// What it found, in a word.
    pub outcome: Option<Outcome>,
    /// The version the outcome is about (the latest, or the one installed).
    pub version: Option<String>,
    /// Why it came to nothing, in a word, and the number of the error.
    pub reason: Option<Reason>,
    pub code: Option<u32>,
    /// The Mac's updater: when the first ended of the checks in a row that
    /// did not come to what they are for ([`Outcome::settled`]), in the form
    /// of `checked`; `None` after one that did. The Windows updater writes no
    /// such line.
    pub failing_since: Option<String>,
    /// What it found, in a sentence.
    pub result: Option<String>,
}

/// What a run came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The installed version is the latest.
    UpToDate,
    /// A newer version was installed.
    Updated,
    /// A newer version is there; a check by hand does not install it.
    Available,
    /// The Mac's updater: a newer version is downloaded and checked, and
    /// open in Installer, which the user installs it with.
    Offered,
    /// The latest release has no manifest.
    NoRelease,
    /// The latest release's manifest has no signature yet.
    NotSigned,
    /// GitHub could not be reached, or answered wrongly.
    CheckFailed,
    /// The manifest or its signature was refused.
    Refused,
    /// A newer version was not installed: its installer did not check out,
    /// or the manifest does not allow it here.
    NotInstalled,
    /// Windows Installer failed.
    InstallFailed,
    /// Installations failed three times in a row: the daily check waits
    /// for *Check now*.
    Waiting,
    /// Something on this computer is wrong (the download directory).
    Broken,
    /// The Mac's updater: the package's checks answered what this version
    /// cannot read; not counted as a refusal, and tried again next time.
    CannotCheck,
    /// The Mac's updater: what it remembered cannot be read, and it stops
    /// until tsubame is installed again.
    StateUnreadable,
    /// The Mac's updater: the release is checked, and this version may not
    /// be updated to it (other keys than this version trusts, or too far
    /// ahead of it): a person installs it by hand.
    InstallByHand,
}

impl Outcome {
    pub const ALL: [Outcome; 15] = [
        Outcome::UpToDate,
        Outcome::Updated,
        Outcome::Available,
        Outcome::Offered,
        Outcome::NoRelease,
        Outcome::NotSigned,
        Outcome::CheckFailed,
        Outcome::Refused,
        Outcome::NotInstalled,
        Outcome::InstallFailed,
        Outcome::Waiting,
        Outcome::Broken,
        Outcome::CannotCheck,
        Outcome::StateUnreadable,
        Outcome::InstallByHand,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Outcome::UpToDate => "up-to-date",
            Outcome::Updated => "updated",
            Outcome::Available => "available",
            Outcome::Offered => "offered",
            Outcome::NoRelease => "no-release",
            Outcome::NotSigned => "not-signed",
            Outcome::CheckFailed => "check-failed",
            Outcome::Refused => "refused",
            Outcome::NotInstalled => "not-installed",
            Outcome::InstallFailed => "install-failed",
            Outcome::Waiting => "waiting",
            Outcome::Broken => "broken",
            Outcome::CannotCheck => "cannot-check",
            Outcome::StateUnreadable => "state-unreadable",
            Outcome::InstallByHand => "install-by-hand",
        }
    }

    /// Whether the check came to what it is for: the latest release is
    /// known and checked, and the user has it or is told how to get it.
    pub fn settled(self) -> bool {
        matches!(
            self,
            Outcome::UpToDate
                | Outcome::Updated
                | Outcome::Available
                | Outcome::Offered
                | Outcome::InstallByHand
        )
    }

    pub fn from_word(word: &str) -> Option<Outcome> {
        Outcome::ALL.into_iter().find(|o| o.word() == word)
    }
}

/// Failed installations in a row after which the daily check stops trying
/// (docs/updater.md); *Check now* still does.
pub const FAILURES: u32 = 3;

impl State {
    /// Reads the file. A number that cannot be read is an error, not a
    /// fresh start: the sequence number must never go back.
    pub fn parse(text: &str) -> Result<State, String> {
        let mut state = State::default();
        for line in text.lines() {
            let (name, value) = line.split_once(' ').unwrap_or((line, ""));
            match name {
                "sequence" => {
                    state.sequence = Some(
                        value
                            .parse()
                            .map_err(|_| format!("state.txt has a wrong sequence: {value:?}"))?,
                    );
                }
                "key-serial" => {
                    state.key_serial = Some(
                        value
                            .parse()
                            .map_err(|_| format!("state.txt has a wrong key-serial: {value:?}"))?,
                    );
                }
                "failures" => {
                    state.failures = value
                        .parse()
                        .map_err(|_| format!("state.txt has a wrong failures: {value:?}"))?;
                }
                "checked" => state.checked = Some(value.to_string()),
                "outcome" => state.outcome = Outcome::from_word(value),
                "version" => state.version = Some(value.to_string()),
                "reason" => state.reason = Reason::from_word(value),
                "code" => state.code = value.parse().ok(),
                "failing-since" => state.failing_since = Some(value.to_string()),
                "result" => state.result = Some(value.to_string()),
                _ => {}
            }
        }
        Ok(state)
    }

    /// The whole state, for `state.txt`.
    pub fn render(&self) -> String {
        let mut text = String::new();
        if let Some(sequence) = self.sequence {
            text.push_str(&format!("sequence {sequence}\n"));
        }
        if let Some(serial) = self.key_serial {
            text.push_str(&format!("key-serial {serial}\n"));
        }
        text.push_str(&format!("failures {}\n", self.failures));
        text.push_str(&self.render_status());
        text
    }

    /// What users may read, for `status.txt`: the last check.
    pub fn render_status(&self) -> String {
        let mut text = String::new();
        if let Some(checked) = &self.checked {
            text.push_str(&format!("checked {checked}\n"));
        }
        if let Some(outcome) = self.outcome {
            text.push_str(&format!("outcome {}\n", outcome.word()));
        }
        if let Some(version) = &self.version {
            text.push_str(&format!("version {version}\n"));
        }
        if let Some(reason) = self.reason {
            text.push_str(&format!("reason {}\n", reason.word()));
        }
        if let Some(code) = self.code {
            text.push_str(&format!("code {code}\n"));
        }
        if let Some(since) = &self.failing_since {
            text.push_str(&format!("failing-since {since}\n"));
        }
        if let Some(result) = &self.result {
            // One line, whatever the sentence holds.
            let line: String = result
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            text.push_str(&format!("result {line}\n"));
        }
        text
    }
}

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let state = State {
            sequence: Some(7),
            key_serial: Some(4),
            failures: 2,
            checked: Some(utc(0)),
            outcome: Some(Outcome::InstallFailed),
            version: Some("0.2.0".into()),
            reason: Some(Reason::Disk),
            code: Some(112),
            failing_since: Some(utc(0)),
            result: Some("failed:\nline".into()),
        };
        let back = State::parse(&state.render()).unwrap();
        assert_eq!(back.sequence, Some(7));
        assert_eq!(back.key_serial, Some(4));
        assert_eq!(back.failures, 2);
        assert_eq!(back.checked.as_deref(), Some("1970-01-01T00:00:00Z"));
        assert_eq!(back.result.as_deref(), Some("failed: line"));
        assert_eq!(back.outcome, Some(Outcome::InstallFailed));
        assert_eq!(back.version.as_deref(), Some("0.2.0"));
        assert_eq!((back.reason, back.code), (Some(Reason::Disk), Some(112)));
        assert_eq!(back.failing_since, Some(utc(0)));
        for outcome in Outcome::ALL {
            assert_eq!(Outcome::from_word(outcome.word()), Some(outcome));
        }
        assert_eq!(State::parse("other 1\n"), Ok(State::default()));
        assert!(State::parse("sequence x\n").is_err());
        assert!(State::parse("sequence 3\nfailures y\n").is_err());
        assert!(State::parse("sequence -1\n").is_err());
        assert!(State::parse("key-serial x\n").is_err());
        // What users may read has no number the updater decides by.
        let status = state.render_status();
        assert!(
            !status.contains("sequence")
                && !status.contains("serial")
                && !status.contains("failures")
        );
        assert_eq!(
            status,
            "checked 1970-01-01T00:00:00Z\noutcome install-failed\nversion 0.2.0\nreason disk\ncode 112\nfailing-since 1970-01-01T00:00:00Z\nresult failed: line\n"
        );
    }

    /// `state.txt` as a released Windows updater writes it, read whole and
    /// written again byte for byte: what a user has is what every later
    /// version must read.
    #[test]
    fn reads_the_files_windows_users_have() {
        let state =
            |sequence, key_serial, failures, outcome, version: Option<&str>, result: &str| State {
                sequence,
                key_serial,
                failures,
                checked: Some("2026-12-20T10:00:00Z".into()),
                outcome: Some(outcome),
                version: version.map(str::to_string),
                reason: None,
                code: None,
                failing_since: None,
                result: Some(result.into()),
            };
        for (text, read) in [
            (
                "sequence 1797638400\nkey-serial 1\nfailures 0\nchecked 2026-12-20T10:00:00Z\noutcome up-to-date\nversion 0.5.1\nresult up to date (0.5.1; the latest is 0.5.1)\n",
                state(
                    Some(1_797_638_400),
                    Some(1),
                    0,
                    Outcome::UpToDate,
                    Some("0.5.1"),
                    "up to date (0.5.1; the latest is 0.5.1)",
                ),
            ),
            // As an updater that knows no statement writes it: no key-serial.
            (
                "sequence 1797033600\nfailures 2\nchecked 2026-12-20T10:00:00Z\noutcome install-failed\nversion 0.4.0\nresult the installation of 0.4.0 failed (msiexec 1603; updates\\install.log)\n",
                state(
                    Some(1_797_033_600),
                    None,
                    2,
                    Outcome::InstallFailed,
                    Some("0.4.0"),
                    "the installation of 0.4.0 failed (msiexec 1603; updates\\install.log)",
                ),
            ),
            // A first check that reached nothing: no number yet.
            (
                "failures 0\nchecked 2026-12-20T10:00:00Z\noutcome check-failed\nresult the check failed: no connection\n",
                state(
                    None,
                    None,
                    0,
                    Outcome::CheckFailed,
                    None,
                    "the check failed: no connection",
                ),
            ),
        ] {
            assert_eq!(State::parse(text).as_ref(), Ok(&read), "{text}");
            assert_eq!(read.render(), text);
            // The same with the line ends of a file edited on Windows, and
            // with a line of a later version's.
            assert_eq!(State::parse(&text.replace('\n', "\r\n")), Ok(read.clone()));
            assert_eq!(State::parse(&format!("{text}later 1\n")), Ok(read));
        }
        // No file yet: the updater reads it as empty text, a first run.
        assert_eq!(State::parse(""), Ok(State::default()));
    }

    #[test]
    fn writes_utc_dates() {
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_797_033_600 + 3661), "2026-12-12T01:01:01Z");
    }
}
