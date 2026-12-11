//! The user's settings: their names, values, defaults and limits.
//!
//! The engine host keeps them with the rest of the user's data, in the
//! user-data directory (`docs/user-data.md`); frontends read them over the
//! protocol (`GET_SETTING`, version 5) and the command-line tool changes
//! them (`SET_SETTING`). A host that keeps no user data, such as the one
//! that serves elevated programs on Windows, answers every setting with
//! its default and changes none.
//!
//! A value is checked where it arrives (the host, against [`Spec::check`],
//! and a romaji table against the rules of the table itself) and again
//! where it is used (the frontend, which parses a key table with its own
//! bounds; the host, which reads a romaji table it loads again): a user's
//! table is untrusted input to both.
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
/// Name of the setting that chooses how keys type kana: `romaji` (the
/// default) or `kana`, the kana printed on the keys of a Japanese
/// keyboard.
pub const INPUT_METHOD: &str = "input.method";
/// Name of the setting that holds the user's romaji table, in Google
/// Japanese Input's format, in the place of the built-in one.
pub const ROMAJI_TABLE: &str = "romaji.table";
/// Longest romaji table, in bytes: what `CONFIGURE` takes too.
pub const MAX_ROMAJI_TABLE_BYTES: usize = crate::proto::MAX_ROMAJI_TABLE_BYTES;
/// Name of the setting that shows or hides suggestions while typing.
pub const SUGGEST_SHOW: &str = "suggest.show";
/// Name of the setting for how many suggestions are shown at most.
pub const SUGGEST_COUNT: &str = "suggest.count";
/// Name of the setting for how many kana are typed before suggestions
/// appear.
pub const SUGGEST_MIN_CHARS: &str = "suggest.min-chars";
/// Name of the setting that suggests from the input history and the user
/// dictionary.
pub const SUGGEST_HISTORY: &str = "suggest.history";
/// Name of the setting that suggests from the system dictionary.
pub const SUGGEST_DICTIONARY: &str = "suggest.dictionary";

const ON_OFF: &[&str] = &["on", "off"];
const ONE_TO_NINE: &[&str] = &["1", "2", "3", "4", "5", "6", "7", "8", "9"];
/// Name of the setting that switches private mode on (`on`) and off: while
/// it is on, the host serves every connection as if it were in secure
/// input, whatever the connection says.
pub const PRIVATE: &str = "private";

/// What values a setting takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One of these words.
    Choice(&'static [&'static str]),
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
        name: INPUT_METHOD,
        kind: Kind::Choice(&["romaji", "kana"]),
        default: "romaji",
        summary: "how keys type kana: spelled in romaji, or the kana printed on a Japanese keyboard",
        saved: true,
    },
    Spec {
        name: ROMAJI_TABLE,
        kind: Kind::Table {
            max_bytes: MAX_ROMAJI_TABLE_BYTES,
            file: "romaji.tsv",
        },
        default: "",
        summary: "the user's romaji table, in Google Japanese Input's format, in the place of the built-in one",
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
        name: SUGGEST_SHOW,
        kind: Kind::Choice(ON_OFF),
        default: "on",
        summary: "whether suggestions are shown under what is typed",
        saved: true,
    },
    Spec {
        name: SUGGEST_COUNT,
        kind: Kind::Choice(ONE_TO_NINE),
        default: "5",
        summary: "how many suggestions are shown at most",
        saved: true,
    },
    Spec {
        name: SUGGEST_MIN_CHARS,
        kind: Kind::Choice(ONE_TO_NINE),
        default: "1",
        summary: "how many kana are typed before suggestions appear",
        saved: true,
    },
    Spec {
        name: SUGGEST_HISTORY,
        kind: Kind::Choice(ON_OFF),
        default: "on",
        summary: "suggest what the user typed before, and their own words",
        saved: true,
    },
    Spec {
        name: SUGGEST_DICTIONARY,
        kind: Kind::Choice(ON_OFF),
        default: "on",
        summary: "suggest words of the system dictionary",
        saved: true,
    },
];

/// The suggestion settings as values, read together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Suggest {
    /// [`SUGGEST_SHOW`].
    pub show: bool,
    /// [`SUGGEST_COUNT`]: 1 to 9.
    pub count: u8,
    /// [`SUGGEST_MIN_CHARS`]: 1 to 9.
    pub min_chars: u8,
    /// [`SUGGEST_HISTORY`].
    pub history: bool,
    /// [`SUGGEST_DICTIONARY`].
    pub dictionary: bool,
}

impl Default for Suggest {
    /// The defaults of the settings: as Microsoft IME starts, on from the
    /// first kana, five at a time, from every source.
    fn default() -> Self {
        Suggest::read(|_| None)
    }
}

impl Suggest {
    /// The settings from the value of each (`None` for one the user did
    /// not set). A value the setting does not take counts as its default.
    pub fn read(value: impl Fn(&'static str) -> Option<String>) -> Suggest {
        let word = |name: &'static str| -> String {
            let spec = spec(name).expect("a suggestion setting");
            value(name)
                .filter(|v| spec.check(v).is_ok())
                .unwrap_or_else(|| spec.default.to_string())
        };
        let number = |name| word(name).parse().unwrap_or(1);
        Suggest {
            show: word(SUGGEST_SHOW) == "on",
            count: number(SUGGEST_COUNT),
            min_chars: number(SUGGEST_MIN_CHARS),
            history: word(SUGGEST_HISTORY) == "on",
            dictionary: word(SUGGEST_DICTIONARY) == "on",
        }
    }
}

/// The setting with this name.
pub fn spec(name: &str) -> Option<&'static Spec> {
    ALL.iter().find(|spec| spec.name == name)
}

/// Why a value was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    /// Not one of the setting's words.
    NotAChoice,
    /// Longer than the setting allows.
    TooLong,
    /// A control character other than a tab or a line end.
    ControlCharacter,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Invalid::NotAChoice => "not one of the values the setting takes",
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

    /// The words of a choice; empty for a table.
    pub fn choices(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Choice(words) => words,
            Kind::Table { .. } => &[],
        }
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
            if let Kind::Table { max_bytes, file } = spec.kind {
                assert!(max_bytes <= MAX_SETTING_VALUE_BYTES);
                assert!(file.ends_with(".tsv"));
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
    fn the_suggestion_settings_read_as_values() {
        assert_eq!(
            Suggest::default(),
            Suggest {
                show: true,
                count: 5,
                min_chars: 1,
                history: true,
                dictionary: true,
            }
        );
        let set = |name: &'static str| match name {
            SUGGEST_SHOW => Some("off".to_string()),
            SUGGEST_COUNT => Some("9".to_string()),
            SUGGEST_MIN_CHARS => Some("10".to_string()),
            SUGGEST_DICTIONARY => Some("off".to_string()),
            _ => None,
        };
        assert_eq!(
            Suggest::read(set),
            Suggest {
                show: false,
                count: 9,
                // Not a value it takes: the default.
                min_chars: 1,
                history: true,
                dictionary: false,
            }
        );
    }

    #[test]
    fn values_are_checked() {
        let preset = spec(KEYS_PRESET).unwrap();
        assert_eq!(preset.check("atok"), Ok(()));
        let method = spec(INPUT_METHOD).unwrap();
        assert_eq!(method.check("kana"), Ok(()));
        assert_eq!(method.check("Kana"), Err(Invalid::NotAChoice));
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
    }
}
