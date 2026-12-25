//! What went wrong with the network or a download: a sentence for the log,
//! and for the settings program a word and Windows' (or HTTP's) number,
//! which it words in the user's language (docs/updater.md, "The outcomes").

#![forbid(unsafe_code)]

use std::fmt;

/// Why a check or an update came to nothing, in a word of `status.txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// GitHub cannot be reached: no network, no such name, no connection,
    /// or no secure one.
    Unreachable,
    /// It did not answer in time.
    Timeout,
    /// It answered with an error, or with what is no release's.
    Server,
    /// The disk is full.
    Disk,
    /// The installer is not the one the release names.
    Unverified,
    /// The installed version is too old to be updated by itself.
    TooOld,
}

impl Reason {
    pub const ALL: [Reason; 6] = [
        Reason::Unreachable,
        Reason::Timeout,
        Reason::Server,
        Reason::Disk,
        Reason::Unverified,
        Reason::TooOld,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Reason::Unreachable => "unreachable",
            Reason::Timeout => "timeout",
            Reason::Server => "server",
            Reason::Disk => "disk",
            Reason::Unverified => "unverified",
            Reason::TooOld => "too-old",
        }
    }

    pub fn from_word(word: &str) -> Option<Reason> {
        Reason::ALL.into_iter().find(|r| r.word() == word)
    }
}

/// `ERROR_WINHTTP_TIMEOUT`.
const WINHTTP_TIMEOUT: u32 = 12002;
/// The statuses with which a server says it, or another behind it, took
/// too long.
const HTTP_TIMEOUTS: [u32; 2] = [408, 504];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    /// The sentence, in English, for the log.
    pub why: String,
    pub reason: Option<Reason>,
    /// The number of the error: Windows', or an HTTP status.
    pub code: Option<u32>,
}

impl Trouble {
    pub fn new(reason: Reason, why: impl Into<String>) -> Trouble {
        Trouble {
            why: why.into(),
            reason: Some(reason),
            code: None,
        }
    }

    /// A call of WinHTTP that failed with `code`.
    pub fn winhttp(what: &str, code: u32) -> Trouble {
        Trouble {
            why: format!("{what} failed (error {code})"),
            reason: Some(if code == WINHTTP_TIMEOUT {
                Reason::Timeout
            } else {
                Reason::Unreachable
            }),
            code: Some(code),
        }
    }

    /// An HTTP status that is neither a file, a redirect nor "not there".
    pub fn status(host: &str, status: u32) -> Trouble {
        Trouble {
            why: format!("{host} answered HTTP {status}"),
            reason: Some(if HTTP_TIMEOUTS.contains(&status) {
                Reason::Timeout
            } else {
                Reason::Server
            }),
            code: Some(status),
        }
    }

    /// A file of this computer that could not be written or read.
    pub fn io(what: &str, error: &std::io::Error) -> Trouble {
        Trouble {
            why: format!("{what}: {error}"),
            reason: (error.kind() == std::io::ErrorKind::StorageFull).then_some(Reason::Disk),
            code: error
                .raw_os_error()
                .and_then(|code| u32::try_from(code).ok()),
        }
    }
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_trouble_has_its_reason_and_number() {
        for (trouble, why, reason, code) in [
            // No such name: no network, most often.
            (
                Trouble::winhttp("connecting to github.com", 12007),
                "connecting to github.com failed (error 12007)",
                Some(Reason::Unreachable),
                Some(12007),
            ),
            (
                Trouble::winhttp("the answer of github.com", 12002),
                "the answer of github.com failed (error 12002)",
                Some(Reason::Timeout),
                Some(12002),
            ),
            (
                Trouble::status("github.com", 503),
                "github.com answered HTTP 503",
                Some(Reason::Server),
                Some(503),
            ),
            (
                Trouble::status("github.com", 504),
                "github.com answered HTTP 504",
                Some(Reason::Timeout),
                Some(504),
            ),
            (
                Trouble::new(Reason::Unverified, "the installer has 3 bytes"),
                "the installer has 3 bytes",
                Some(Reason::Unverified),
                None,
            ),
        ] {
            assert_eq!(trouble.to_string(), why);
            assert_eq!((trouble.reason, trouble.code), (reason, code), "{why}");
        }
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert_eq!(
            Trouble::io("writing the installer", &full).reason,
            Some(Reason::Disk)
        );
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(Trouble::io("writing the installer", &denied).reason, None);
        for reason in Reason::ALL {
            assert_eq!(Reason::from_word(reason.word()), Some(reason));
        }
        assert_eq!(Reason::from_word("else"), None);
    }
}
