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
//! ([`State::render_status`]), the one file there users may read: the
//! settings program, which must not link this crate, reads it and words
//! the outcome (one word of [`Outcome`]) in the user's language. Nothing
//! the updater decides by is in it.

#![forbid(unsafe_code)]

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// The highest sequence number of a manifest acted on.
    pub sequence: Option<u64>,
    /// The highest serial of a statement naming the CI key seen
    /// ([`crate::statement`]). Versions before the bridge release skip
    /// the line and write the file without it.
    pub key_serial: Option<u64>,
    /// Failed installations in a row; at three, only *Check now* tries.
    pub failures: u32,
    /// When the last check ended (UTC, `YYYY-MM-DDTHH:MM:SSZ`).
    pub checked: Option<String>,
    /// What it found, in a word.
    pub outcome: Option<Outcome>,
    /// The version the outcome is about (the latest, or the one installed).
    pub version: Option<String>,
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
}

impl Outcome {
    pub const ALL: [Outcome; 11] = [
        Outcome::UpToDate,
        Outcome::Updated,
        Outcome::Available,
        Outcome::NoRelease,
        Outcome::NotSigned,
        Outcome::CheckFailed,
        Outcome::Refused,
        Outcome::NotInstalled,
        Outcome::InstallFailed,
        Outcome::Waiting,
        Outcome::Broken,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Outcome::UpToDate => "up-to-date",
            Outcome::Updated => "updated",
            Outcome::Available => "available",
            Outcome::NoRelease => "no-release",
            Outcome::NotSigned => "not-signed",
            Outcome::CheckFailed => "check-failed",
            Outcome::Refused => "refused",
            Outcome::NotInstalled => "not-installed",
            Outcome::InstallFailed => "install-failed",
            Outcome::Waiting => "waiting",
            Outcome::Broken => "broken",
        }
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
        assert!(status.starts_with("checked 1970-01-01T00:00:00Z\noutcome install-failed\n"));
    }

    #[test]
    fn writes_utc_dates() {
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_797_033_600 + 3661), "2026-12-12T01:01:01Z");
    }
}
