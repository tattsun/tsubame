//! The user's settings: their names, values, defaults and limits.
//!
//! The engine host keeps them with the rest of the user's data, in the
//! user-data directory (`docs/user-data.md`); frontends read them over the
//! protocol (`GET_SETTING`, version 5) and the command-line tool changes
//! them (`SET_SETTING`). A host that keeps no user data, such as the one
//! that serves elevated programs on Windows, answers every setting with
//! its default and changes none.
//!
//! A value is checked where it arrives (the host, against [`Spec::check`])
//! and again where it is used (the frontend, which parses a table with its
//! own bounds): a user's table is untrusted input to both.
//!
//! Most settings are kept on disk. One, [`PRIVATE`], is kept in the host's
//! memory only ([`Spec::saved`] is false): it is back to its default
//! whenever the host starts.

use std::fmt;

/// Name of the setting that chooses the key table's preset.
pub const KEYS_PRESET: &str = "keys.preset";
/// Name of the setting that holds the user's own key table, laid over the
/// preset.
pub const KEYS_TABLE: &str = "keys.table";
/// Longest key table, in bytes.
pub const MAX_KEY_TABLE_BYTES: usize = 32 * 1024;
/// Name of the setting that switches live conversion on (`on`) or off.
pub const LIVE: &str = "live";
/// Name of the setting that chooses live conversion's preset.
pub const LIVE_PRESET: &str = "live.preset";
/// Name of the setting that gives live conversion's display policy in full
/// (`calm,pause=500`), in place of the preset when it is not empty.
pub const LIVE_POLICY: &str = "live.policy";
/// Name of the setting that says what Enter does while part of a live
/// conversion is still kana.
pub const LIVE_ENTER: &str = "live.enter";
/// Longest display policy, in bytes.
pub const MAX_LIVE_POLICY_BYTES: usize = 512;
/// Name of the setting that switches private mode on (`on`) and off: while
/// it is on, the host serves every connection as if it were in secure
/// input, whatever the connection says.
pub const PRIVATE: &str = "private";

/// What values a setting takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One of these words.
    Choice(&'static [&'static str]),
    /// One line of printable ASCII (spaces included) of at most
    /// `max_bytes` bytes, kept with the choices. What it means is checked
    /// by whoever uses it.
    Line {
        /// Longest value.
        max_bytes: usize,
    },
    /// A table: text of at most `max_bytes` bytes, without control
    /// characters other than tabs and line ends. The host keeps it in a
    /// file of its own, `file`, so that it can be read and edited there.
    Table {
        /// Longest value.
        max_bytes: usize,
        /// The file in the user-data directory.
        file: &'static str,
    },
}

/// A setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    /// Its name.
    pub name: &'static str,
    /// The values it takes.
    pub kind: Kind,
    /// Its value until the user sets it.
    pub default: &'static str,
    /// What it does, in a line.
    pub summary: &'static str,
    /// Whether the host keeps it on disk. If not, it lives in the host's
    /// memory only: never read from a file or written to one, and back to
    /// its default whenever the host starts.
    pub saved: bool,
}

/// Every setting.
pub const ALL: &[Spec] = &[
    Spec {
        name: KEYS_PRESET,
        kind: Kind::Choice(&["ms-ime", "atok", "kotoeri", "none"]),
        default: "ms-ime",
        summary: "the key table the user's own lines are laid over",
        saved: true,
    },
    Spec {
        name: KEYS_TABLE,
        kind: Kind::Table {
            max_bytes: MAX_KEY_TABLE_BYTES,
            file: "keys.tsv",
        },
        default: "",
        summary: "the user's own key bindings, in Google Japanese Input's keymap format",
        saved: true,
    },
    Spec {
        name: PRIVATE,
        kind: Kind::Choice(&["off", "on"]),
        default: "off",
        summary: "private mode: nothing typed anywhere is learned or kept, until it is switched off or the host restarts",
        saved: false,
    },
    Spec {
        name: LIVE,
        kind: Kind::Choice(&["off", "on"]),
        default: "off",
        summary: "live conversion: the text converts while it is typed",
        saved: true,
    },
    Spec {
        name: LIVE_PRESET,
        kind: Kind::Choice(&["steady", "eager", "calm", "held", "raw"]),
        default: "steady",
        summary: "how live conversion shows what it converts (docs/live-conversion.md)",
        saved: true,
    },
    Spec {
        name: LIVE_POLICY,
        kind: Kind::Line {
            max_bytes: MAX_LIVE_POLICY_BYTES,
        },
        default: "",
        summary: "live conversion's display policy in full, in place of the preset (calm,pause=500)",
        saved: true,
    },
    Spec {
        name: LIVE_ENTER,
        kind: Kind::Choice(&["shown", "convert", "twice"]),
        default: "shown",
        summary: "Enter while part of a live conversion is kana: commit it as shown, convert and commit, or convert and commit at a second Enter",
        saved: true,
    },
];

/// The setting with this name.
pub fn spec(name: &str) -> Option<&'static Spec> {
    ALL.iter().find(|spec| spec.name == name)
}

/// Why a value was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    /// Not one of the setting's words.
    NotAChoice,
    /// Not one line of printable ASCII.
    NotALine,
    /// Longer than the setting allows.
    TooLong,
    /// A control character other than a tab or a line end.
    ControlCharacter,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Invalid::NotAChoice => "not one of the values the setting takes",
            Invalid::NotALine => "not one line of printable ASCII",
            Invalid::TooLong => "longer than the setting allows",
            Invalid::ControlCharacter => "contains a control character",
        })
    }
}

impl Spec {
    /// Whether `value` is one this setting takes. The empty value, which
    /// stands for the default, is not checked here.
    pub fn check(&self, value: &str) -> Result<(), Invalid> {
        match self.kind {
            Kind::Choice(words) => {
                if words.contains(&value) {
                    Ok(())
                } else {
                    Err(Invalid::NotAChoice)
                }
            }
            Kind::Line { max_bytes } => {
                if value.len() > max_bytes {
                    Err(Invalid::TooLong)
                } else if !value.bytes().all(|b| (0x20..0x7f).contains(&b)) {
                    Err(Invalid::NotALine)
                } else {
                    Ok(())
                }
            }
            Kind::Table { max_bytes, .. } => {
                if value.len() > max_bytes {
                    Err(Invalid::TooLong)
                } else if value
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
                {
                    Err(Invalid::ControlCharacter)
                } else {
                    Ok(())
                }
            }
        }
    }

    /// The words of a choice; empty for a line or a table.
    pub fn choices(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Choice(words) => words,
            Kind::Line { .. } | Kind::Table { .. } => &[],
        }
    }

    /// Whether its value is kept in the settings file with the others, on
    /// a line of its own: a choice or a line, not a table.
    pub fn is_inline(&self) -> bool {
        !matches!(self.kind, Kind::Table { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{MAX_SETTING_NAME_BYTES, MAX_SETTING_VALUE_BYTES};

    #[test]
    fn every_setting_fits_the_protocol() {
        for spec in ALL {
            assert!(spec.name.len() <= MAX_SETTING_NAME_BYTES);
            assert!(spec.name.bytes().all(|b| b.is_ascii_graphic()));
            match spec.kind {
                Kind::Table { max_bytes, file } => {
                    assert!(max_bytes <= MAX_SETTING_VALUE_BYTES);
                    assert!(file.ends_with(".tsv"));
                }
                Kind::Line { max_bytes } => assert!(max_bytes <= MAX_SETTING_VALUE_BYTES),
                Kind::Choice(words) => assert!(words.contains(&spec.default)),
            }
            assert!(spec.default.is_empty() || spec.check(spec.default).is_ok());
            assert_eq!(super::spec(spec.name), Some(spec));
        }
        assert_eq!(super::spec("keys"), None);
        // A setting kept in memory only is a choice: a table has a file.
        assert!(
            ALL.iter()
                .all(|spec| spec.saved || matches!(spec.kind, Kind::Choice(_)))
        );
    }

    #[test]
    fn values_are_checked() {
        let preset = spec(KEYS_PRESET).unwrap();
        assert_eq!(preset.check("atok"), Ok(()));
        assert_eq!(preset.check("ATOK"), Err(Invalid::NotAChoice));
        assert_eq!(preset.check("../x"), Err(Invalid::NotAChoice));
        let table = spec(KEYS_TABLE).unwrap();
        assert_eq!(table.check("Composition\tCtrl k\tCommit\r\n"), Ok(()));
        assert_eq!(table.check("a\u{0}b"), Err(Invalid::ControlCharacter));
        assert_eq!(table.check("a\u{1b}b"), Err(Invalid::ControlCharacter));
        assert_eq!(
            table.check(&"x".repeat(MAX_KEY_TABLE_BYTES + 1)),
            Err(Invalid::TooLong)
        );
        let policy = spec(LIVE_POLICY).unwrap();
        assert_eq!(policy.check("calm,pause=500"), Ok(()));
        assert_eq!(policy.check("calm\npause=500"), Err(Invalid::NotALine));
        assert_eq!(policy.check("ていねい"), Err(Invalid::NotALine));
        assert_eq!(
            policy.check(&"x".repeat(MAX_LIVE_POLICY_BYTES + 1)),
            Err(Invalid::TooLong)
        );
        assert_eq!(spec(LIVE).unwrap().check("on"), Ok(()));
        assert_eq!(spec(LIVE_ENTER).unwrap().check("twice"), Ok(()));
        assert_eq!(
            spec(LIVE_PRESET).unwrap().check("fast"),
            Err(Invalid::NotAChoice)
        );
    }
}
