//! The user's settings: their names, values, defaults and limits.
//!
//! The engine host keeps them with the rest of the user's data, in the
//! user-data directory (`docs/user-data.md`); frontends read them over the
//! protocol (`GET_SETTING`, version 5) and the command-line tool changes
//! them (`SET_SETTING`). A host that keeps no user data, such as the one
//! that serves elevated programs on Windows, answers every setting with
//! its default, live conversion with off ([`Spec::without_user_data`]),
//! and changes none.
//!
//! A value is checked where it arrives (the host, against [`Spec::check`],
//! and a romaji table against the rules of the table itself) and again
//! where it is used (the frontend, which parses a key table with its own
//! bounds; the host, which reads a romaji table it loads again): a user's
//! table is untrusted input to both.
//!
//! Most settings are kept on disk with the others. Three are not
//! ([`Spec::saved`] is false). Two are private mode, [`PRIVATE`], and
//! [`PRIVATE_ENDED`], which says that it ended without being switched off.
//! On macOS they are kept in the host's memory only and are back to their
//! defaults whenever the host starts. On Windows the host keeps them in a
//! file of their own, for as long as the user is signed in
//! (`docs/user-data.md`). The third, [`SUGGEST_HIDDEN`], is the user's data
//! more than their choice, and is kept the way the input history is.

use std::fmt;

/// Name of the setting that chooses the key table's preset.
pub const KEYS_PRESET: &str = "keys.preset";

/// The default of [`KEYS_PRESET`]: Kotoeri's keys on macOS, Microsoft IME's
/// elsewhere.
pub const DEFAULT_KEYS_PRESET: &str = if cfg!(target_os = "macos") {
    "kotoeri"
} else {
    "ms-ime"
};
/// Name of the setting that holds the user's own key table, laid over the
/// preset.
pub const KEYS_TABLE: &str = "keys.table";
/// Longest key table, in bytes.
pub const MAX_KEY_TABLE_BYTES: usize = 32 * 1024;
/// Name of the setting that switches live conversion on (`on`, the
/// default) or off.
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
/// Name of the setting that marks, during live conversion, the phrases the
/// language model was unsure of (`on`, the default) or not.
pub const LIVE_UNSURE: &str = "live.unsure";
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
/// Name of the setting that lists the words the user took off the
/// suggestions and the dictionaries would go on offering
/// (`FORGET_SUGGESTION` puts them there): `reading<TAB>text` lines, the last
/// taken off first.
///
/// Setting it can only take words off the list, that is, have them suggested
/// again: those of the list that the value does not have. What it has
/// besides is passed over, so a program that read the list a moment ago
/// takes nothing off that was not there; the empty value empties the list.
/// A change of it is not counted in the generation of the settings: nothing
/// that types depends on it.
pub const SUGGEST_HIDDEN: &str = "suggest.hidden";
/// Longest list of [`SUGGEST_HIDDEN`], in bytes.
pub const MAX_HIDDEN_BYTES: usize = 48 * 1024;

const ON_OFF: &[&str] = &["on", "off"];
const ONE_TO_NINE: &[&str] = &["1", "2", "3", "4", "5", "6", "7", "8", "9"];
/// Name of the setting that switches private mode on (`on`) and off: while
/// it is on, the host serves every connection as if it were in secure
/// input, whatever the connection says. (Not a sandboxed one, which keeps
/// and teaches nothing in any case.)
pub const PRIVATE: &str = "private";
/// Name of the setting that says whether private mode ended without the
/// user switching it off, and whether the user has been told
/// ([`Ended`]): what the host keeps so that private mode never ends in
/// silence. A frontend shows it, and sets it once it has; it can only take
/// it forward (see [`Ended`]).
pub const PRIVATE_ENDED: &str = "private.ended";
/// Name of the setting that lists the applications in which the macOS
/// input method converts nothing (このアプリでは直接入力 in its input
/// menu): their bundle identifiers, separated by spaces. The host keeps it
/// as a line; the input method reads it and ignores a word that cannot be
/// a bundle identifier (`tsubame-imk`, `menu.rs`). Nothing on Windows
/// reads it.
pub const DIRECT_APPS: &str = "direct.apps";
/// Longest list of [`DIRECT_APPS`], in bytes: some forty applications of
/// typical names.
pub const MAX_DIRECT_APPS_BYTES: usize = 2048;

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
    /// Its value until the user sets it. The host does not store a choice
    /// equal to the default, so changing a default also changes it for the
    /// users who had chosen the old one.
    pub default: &'static str,
    /// What it does, in a line.
    pub summary: &'static str,
    /// Whether the host keeps it on disk with the other settings. If not,
    /// it is never in their files, neither read nor written; see the
    /// module's notes for how long it lasts.
    pub saved: bool,
}

/// Every setting.
pub const ALL: &[Spec] = &[
    Spec {
        name: KEYS_PRESET,
        kind: Kind::Choice(&["ms-ime", "atok", "kotoeri", "none"]),
        default: DEFAULT_KEYS_PRESET,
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
        summary: if cfg!(windows) {
            "private mode: nothing typed anywhere is learned or kept, until it is switched off or the user signs out"
        } else {
            "private mode: nothing typed anywhere is learned or kept, until it is switched off or the host restarts"
        },
        saved: false,
    },
    Spec {
        name: PRIVATE_ENDED,
        kind: Kind::Choice(Ended::WORDS),
        default: "no",
        summary: "Windows: whether private mode ended without being switched off, and whether that was shown (set by the input method)",
        saved: false,
    },
    Spec {
        name: LIVE,
        kind: Kind::Choice(&["off", "on"]),
        // Off in a host that keeps no user data
        // ([`Spec::without_user_data`]).
        default: "on",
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
        kind: Kind::Choice(&["twice", "shown", "convert"]),
        // The default first: the settings window lists them in this order.
        default: "twice",
        summary: "Enter while part of a live conversion is kana: commit it as shown, convert and commit, or convert and commit at a second Enter",
        saved: true,
    },
    Spec {
        name: LIVE_UNSURE,
        kind: Kind::Choice(ON_OFF),
        default: "on",
        summary: "live conversion: a faint mark under the phrases the language model was unsure of",
        saved: true,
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
    Spec {
        name: SUGGEST_HIDDEN,
        kind: Kind::Table {
            max_bytes: MAX_HIDDEN_BYTES,
            file: "hidden-suggestions.tsv",
        },
        default: "",
        summary: "words of the dictionaries that are no longer suggested, because the user took them off the list",
        saved: false,
    },
    Spec {
        name: DIRECT_APPS,
        kind: Kind::Line {
            max_bytes: MAX_DIRECT_APPS_BYTES,
        },
        default: "",
        summary: "macOS: the applications (bundle identifiers, separated by spaces) in which nothing is converted, chosen in the input menu",
        saved: true,
    },
];

/// What [`PRIVATE_ENDED`] says.
///
/// The host finds [`Ended::SignedOut`] by itself when it starts. It cannot
/// see that it lost track of private mode; a frontend that had it on with
/// the host before says so by setting `lost`, which the host takes only if
/// it does not know better (the user may have switched private mode off
/// elsewhere). A frontend that has shown the note under a list sets the
/// same word with `-noted`, and `no` once the user has seen the rest, too.
/// Any other change is none: several frontends may do this at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ended {
    /// It did not: it is on, or the user switched it off.
    #[default]
    No,
    /// The user signed out, or the machine restarted, while it was on.
    SignedOut {
        /// The note under the list was shown.
        noted: bool,
    },
    /// It could not be continued although the user is still signed in.
    Lost {
        /// The note under the list was shown.
        noted: bool,
    },
}

impl Ended {
    /// The words [`PRIVATE_ENDED`] takes.
    pub const WORDS: &'static [&'static str] =
        &["no", "signed-out", "signed-out-noted", "lost", "lost-noted"];

    /// Its word.
    pub fn word(self) -> &'static str {
        match self {
            Ended::No => "no",
            Ended::SignedOut { noted: false } => "signed-out",
            Ended::SignedOut { noted: true } => "signed-out-noted",
            Ended::Lost { noted: false } => "lost",
            Ended::Lost { noted: true } => "lost-noted",
        }
    }

    /// What `word` says; `None` for another word.
    pub fn parse(word: &str) -> Option<Ended> {
        [
            Ended::No,
            Ended::SignedOut { noted: false },
            Ended::SignedOut { noted: true },
            Ended::Lost { noted: false },
            Ended::Lost { noted: true },
        ]
        .into_iter()
        .find(|ended| ended.word() == word)
    }

    /// The same, once the note under a list was shown.
    pub fn noted(self) -> Ended {
        match self {
            Ended::No => Ended::No,
            Ended::SignedOut { .. } => Ended::SignedOut { noted: true },
            Ended::Lost { .. } => Ended::Lost { noted: true },
        }
    }

    /// Whether a list is still to show the note.
    pub fn wants_note(self) -> bool {
        self != self.noted()
    }
}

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
    /// The defaults of the settings: on from the first kana, five at a
    /// time, from every source.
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
    /// Not one line of printable ASCII.
    NotALine,
    /// Longer than the setting allows.
    TooLong,
    /// A control character other than a tab or a line end.
    ControlCharacter,
    /// Not pairs of a reading and a text, one a line ([`SUGGEST_HIDDEN`]).
    NotPairs,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Invalid::NotAChoice => "not one of the values the setting takes",
            Invalid::NotALine => "not one line of printable ASCII",
            Invalid::TooLong => "longer than the setting allows",
            Invalid::ControlCharacter => "contains a control character",
            Invalid::NotPairs => "not lines of a reading, a tab and a text",
        })
    }
}

/// The pairs of a value of [`SUGGEST_HIDDEN`], as (reading, text), the last
/// taken off first.
pub fn hidden_pairs(value: &str) -> impl Iterator<Item = (&str, &str)> {
    value.lines().filter_map(|line| line.split_once('\t'))
}

/// A value of [`SUGGEST_HIDDEN`] without the pairs that `offer` picks, and
/// how many they were: what to set to have these suggested again. The host
/// offers again whatever a value lacks, so the value has to be read right
/// before.
pub fn without_hidden(value: &str, mut offer: impl FnMut(&str, &str) -> bool) -> (String, usize) {
    let mut stay = String::with_capacity(value.len());
    let mut offered = 0;
    for (reading, text) in hidden_pairs(value) {
        if offer(reading, text) {
            offered += 1;
        } else {
            for part in [reading, "\t", text, "\n"] {
                stay.push_str(part);
            }
        }
    }
    (stay, offered)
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

    /// Its value in a host that keeps no user data (the one that serves
    /// elevated programs on Windows, one started with `--no-user-data`):
    /// the default, except that live conversion is off there. Such a host
    /// cannot read what the user chose, and a user who switched live
    /// conversion off must not get it in those programs.
    pub fn without_user_data(&self) -> &'static str {
        match self.name {
            LIVE => "off",
            _ => self.default,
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
        // A table not kept with the others has a keeper of its own.
        assert!(ALL.iter().all(|spec| spec.saved
            || spec.name == SUGGEST_HIDDEN
            || matches!(spec.kind, Kind::Choice(_))));
    }

    #[test]
    fn pairs_are_taken_out_of_the_list_of_what_is_not_suggested() {
        let value = "にほん\t二本\nさかな\t魚\nにほん\t日本\n";
        assert_eq!(
            hidden_pairs(value).collect::<Vec<_>>(),
            [("にほん", "二本"), ("さかな", "魚"), ("にほん", "日本")]
        );
        let (rest, offered) = without_hidden(value, |reading, _| reading == "にほん");
        assert_eq!((rest.as_str(), offered), ("さかな\t魚\n", 2));
        assert_eq!(without_hidden(value, |_, _| false), (value.to_string(), 0));
        assert_eq!(without_hidden("", |_, _| true), (String::new(), 0));
    }

    #[test]
    fn what_ended_private_mode_is_a_word_and_back() {
        for word in Ended::WORDS {
            let ended = Ended::parse(word).unwrap();
            assert_eq!(ended.word(), *word);
            assert!(!ended.noted().wants_note());
            assert_eq!(ended.wants_note(), matches!(*word, "signed-out" | "lost"));
        }
        assert_eq!(Ended::parse(""), None);
        assert_eq!(
            Ended::parse(spec(PRIVATE_ENDED).unwrap().default),
            Some(Ended::No)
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
        let direct = spec(DIRECT_APPS).unwrap();
        assert_eq!(direct.check("com.apple.Terminal com.example.game"), Ok(()));
        assert_eq!(direct.check("a\nb"), Err(Invalid::NotALine));
        assert_eq!(
            direct.check(&"x".repeat(MAX_DIRECT_APPS_BYTES + 1)),
            Err(Invalid::TooLong)
        );
    }
}
