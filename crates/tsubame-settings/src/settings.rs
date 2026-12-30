//! The settings window: which settings there are, how they are grouped,
//! and what changing one does.
//!
//! The window builds its controls from [`PAGES`], so a new setting is an
//! entry there, a case in [`Settings`] and its text in `text.rs`; the
//! window code does not change. Settings take effect when they are changed
//! (there is no OK button), as in Windows' own settings.
//!
//! Everything is the engine host's: learning on and off and clearing it
//! (protocol version 2), the state of the neural lane (3), the user's
//! settings of `tsubame_ipc::settings` (`GET_SETTING` and `SET_SETTING`,
//! 5), which the command line changes too (`tsubame settings`), and the
//! size of the input history and clearing it (6). A new setting of that
//! list that is a switch or a choice is a [`Toggle`] or a [`Choice`] here
//! and its texts. The user's own tables (the romaji table, the key table)
//! have a window of their own, opened from here ([`crate::table`]). A live
//! conversion policy in full (`live.policy`) stays with `tsubame live
//! policy`: it is a line of numbers that would need an editor of its own.
//!
//! The page 「覚えたこと」 shows how much was learned, opens the lists of
//! it ([`crate::learned`], protocol version 9) and says where it is kept;
//! the page 「安全のしくみ」 says what keeps the user's typing on the
//! machine and out of what is kept ([`Safety`]). Each line there is what
//! the host or the machine reports at the moment, read at every refresh.
//!
//! Only automatic updates (docs/updater.md) are not the host's: they are
//! the machine's on Windows and the user's on macOS. The window reads and
//! writes them itself ([`Updates`]); the updater is a program of its own,
//! and nothing here goes on the network.
//!
//! The macOS settings app (`crates/tsubame-settings-macos`) uses this
//! model without its windows: it shows [`MAC_PAGES`], the items of
//! [`PAGES`] that macOS has, with its own texts where they differ
//! ([`System`]).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use tsubame_ipc::proto::NeuralState;
use tsubame_ipc::settings::{
    self as user_settings, Ended, INPUT_METHOD, KEYS_PRESET, LIVE, LIVE_ENTER, LIVE_POLICY,
    LIVE_PRESET, LIVE_UNSURE, PRIVATE, PRIVATE_ENDED, SUGGEST_COUNT, SUGGEST_DICTIONARY,
    SUGGEST_HISTORY, SUGGEST_MIN_CHARS, SUGGEST_SHOW,
};
use tsubame_ipc::worker::restriction;

use crate::host::{HostError, Neural, Status, UserDataHost};
use crate::learned::List;
use crate::text::T;
use crate::updating::{Seen, Watch};

/// A switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    /// Learning from the user's choices (`SET_LEARNING`).
    Learning,
    /// Private mode (the setting `private`): nothing typed anywhere is
    /// learned or kept until it is switched off or the host restarts.
    PrivateMode,
    /// Live conversion (the setting `live`): the text converts while it is
    /// typed.
    LiveConversion,
    /// Marks under the phrases of a live conversion that the language
    /// model was unsure of (`live.unsure`).
    LiveUnsure,
    /// Suggestions while typing (`suggest.show`).
    Suggest,
    /// Suggestions from the input history and the user dictionary
    /// (`suggest.history`).
    SuggestHistory,
    /// Suggestions from the system dictionary (`suggest.dictionary`).
    SuggestDictionary,
}

impl Toggle {
    /// The user's setting it switches; `None` for learning, which has a
    /// request of its own.
    pub fn setting(self) -> Option<&'static str> {
        match self {
            Toggle::Learning => None,
            Toggle::PrivateMode => Some(PRIVATE),
            Toggle::LiveConversion => Some(LIVE),
            Toggle::LiveUnsure => Some(LIVE_UNSURE),
            Toggle::Suggest => Some(SUGGEST_SHOW),
            Toggle::SuggestHistory => Some(SUGGEST_HISTORY),
            Toggle::SuggestDictionary => Some(SUGGEST_DICTIONARY),
        }
    }
}

/// One of several values: one of the user's settings that is a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// The key table the user's own lines are laid over (`keys.preset`).
    KeyPreset,
    /// How live conversion shows what it converts (`live.preset`).
    LivePreset,
    /// What Enter does while part of a live conversion is kana
    /// (`live.enter`).
    LiveEnter,
    /// Romaji input or kana input (`input.method`).
    InputMethod,
    /// How many suggestions at most (`suggest.count`).
    SuggestCount,
    /// How many kana are typed before suggestions appear
    /// (`suggest.min-chars`).
    SuggestMinChars,
}

impl Choice {
    /// The name of the setting.
    pub fn name(self) -> &'static str {
        match self {
            Choice::KeyPreset => KEYS_PRESET,
            Choice::LivePreset => LIVE_PRESET,
            Choice::LiveEnter => LIVE_ENTER,
            Choice::InputMethod => INPUT_METHOD,
            Choice::SuggestCount => SUGGEST_COUNT,
            Choice::SuggestMinChars => SUGGEST_MIN_CHARS,
        }
    }

    /// The values it takes, in the order the window lists them.
    pub fn values(self) -> &'static [&'static str] {
        user_settings::spec(self.name()).map_or(&[], |spec| spec.choices())
    }
}

/// A button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Forget everything learned (`CLEAR_LEARNING`), after asking.
    ClearLearning,
    /// Open the word registration window.
    AddWord,
    /// Open the dictionary tool.
    OpenDictionary,
    /// Open the import window.
    ImportDictionary,
    /// Open the window of the romaji table.
    RomajiTable,
    /// Open the window of the user's own key table.
    KeyTable,
    /// Forget the whole input history (`CLEAR_HISTORY`), after asking.
    ClearHistory,
    /// Ask the updater to check now: its scheduled task, started as any
    /// user may start it.
    CheckForUpdates,
    /// Open the window of one of the lists of what was learned. The list is
    /// read only then: nothing typed shows on the page itself.
    ShowLearned(List),
    /// Open the folder of the user's data in Explorer.
    OpenDataFolder,
}

/// A number shown for information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    Entries,
    Lessons,
    /// Entries in the input history.
    History,
}

/// A read-only card of what keeps the user's typing on the machine and out
/// of what is kept (the page 「安全のしくみ」), or of where it is kept (the
/// page 「覚えたこと」). Each says what is so at the moment, as the host or
/// the machine reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Safety {
    /// How the language model's process is confined ([`ModelSafety`]).
    Model,
    /// What goes on the network: the updater's checks, and their state.
    Network,
    /// Password fields and private mode, and whether private mode is on.
    Private,
    /// Applications in a sandbox (Store apps and the like) teach nothing.
    Sandboxed,
    /// Where the data is, and what each file holds.
    Storage,
}

/// One line of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Toggle(Toggle),
    Choice(Choice),
    Action(Action),
    Count(Count),
    /// The state of the neural lane, with how to get the model when it has
    /// none. Read only: the host decides, and nothing here downloads.
    NeuralLane,
    /// Automatic updates on or off ([`Updates`]).
    Updates,
    /// The installed version, and what the updater last found.
    UpdateStatus,
    /// The sizes of the lists of what was learned. Read only.
    Learned,
    /// A card of [`Safety`]. Read only.
    Safety(Safety),
}

/// A titled box of items.
#[derive(Debug)]
pub struct Group {
    pub title: T,
    pub items: &'static [Item],
}

/// A page of groups. The window lists the pages beside them. Pages keep
/// the window short enough for a laptop's display at a high scale
/// (1920x1080 at 175% leaves about 600 pixels of height at 96 dpi). A page
/// that is still too tall scrolls.
#[derive(Debug)]
pub struct Page {
    pub title: T,
    pub groups: &'static [Group],
}

pub const PAGES: &[Page] = &[
    Page {
        title: T::PageGeneral,
        groups: &[
            Group {
                title: T::GroupInputMethod,
                items: &[
                    Item::Choice(Choice::InputMethod),
                    Item::Action(Action::RomajiTable),
                ],
            },
            Group {
                title: T::GroupPrivateMode,
                items: &[Item::Toggle(Toggle::PrivateMode)],
            },
        ],
    },
    Page {
        title: T::PageKeys,
        groups: &[Group {
            title: T::GroupKeys,
            items: &[
                Item::Choice(Choice::KeyPreset),
                Item::Action(Action::KeyTable),
            ],
        }],
    },
    Page {
        title: T::PageInput,
        groups: &[Group {
            title: T::GroupLive,
            items: &[
                Item::Toggle(Toggle::LiveConversion),
                Item::Choice(Choice::LivePreset),
                Item::Choice(Choice::LiveEnter),
                Item::Toggle(Toggle::LiveUnsure),
            ],
        }],
    },
    Page {
        title: T::PageSuggest,
        groups: &[Group {
            title: T::GroupSuggest,
            items: &[
                Item::Toggle(Toggle::Suggest),
                Item::Choice(Choice::SuggestCount),
                Item::Choice(Choice::SuggestMinChars),
                Item::Toggle(Toggle::SuggestHistory),
                Item::Toggle(Toggle::SuggestDictionary),
                Item::Count(Count::History),
                Item::Action(Action::ClearHistory),
            ],
        }],
    },
    Page {
        title: T::PageDictionary,
        groups: &[
            Group {
                title: T::GroupDictionary,
                items: &[
                    Item::Count(Count::Entries),
                    Item::Action(Action::AddWord),
                    Item::Action(Action::OpenDictionary),
                    Item::Action(Action::ImportDictionary),
                ],
            },
            Group {
                title: T::GroupLearning,
                items: &[
                    Item::Toggle(Toggle::Learning),
                    Item::Count(Count::Lessons),
                    Item::Action(Action::ClearLearning),
                ],
            },
        ],
    },
    Page {
        title: T::PageLearned,
        groups: &[
            Group {
                title: T::GroupLearnedLists,
                items: &[
                    Item::Learned,
                    Item::Action(Action::ShowLearned(List::Spellings)),
                    Item::Action(Action::ShowLearned(List::Words)),
                    Item::Action(Action::ShowLearned(List::History)),
                    Item::Action(Action::ShowLearned(List::Hidden)),
                ],
            },
            Group {
                title: T::GroupStorage,
                items: &[
                    Item::Safety(Safety::Storage),
                    Item::Action(Action::OpenDataFolder),
                ],
            },
        ],
    },
    // A page of its own: together with the lists it would be too tall.
    Page {
        title: T::PageSafety,
        groups: &[Group {
            title: T::GroupSafety,
            items: &[
                Item::Safety(Safety::Model),
                Item::Safety(Safety::Network),
                Item::Safety(Safety::Private),
                Item::Safety(Safety::Sandboxed),
            ],
        }],
    },
    Page {
        title: T::PageNeural,
        groups: &[Group {
            title: T::GroupNeural,
            items: &[Item::NeuralLane],
        }],
    },
    Page {
        title: T::PageUpdates,
        groups: &[Group {
            title: T::GroupUpdates,
            items: &[
                Item::Updates,
                Item::UpdateStatus,
                Item::Action(Action::CheckForUpdates),
            ],
        }],
    },
];

/// The system whose settings window shows the pages. Most items and texts
/// are the same on both; a few are one system's only, and some texts say
/// what only one system does ([`pages`], and the `_on` functions of
/// `text.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum System {
    /// The Win32 settings program, `tsubame-settings.exe`: [`PAGES`].
    #[default]
    Windows,
    /// The macOS settings app (`crates/tsubame-settings-macos`):
    /// [`MAC_PAGES`].
    MacOs,
}

/// The pages of a system's settings window.
pub fn pages(system: System) -> &'static [Page] {
    match system {
        System::Windows => PAGES,
        System::MacOs => MAC_PAGES,
    }
}

/// Every item of a system's pages, in their order.
pub fn items_on(system: System) -> impl Iterator<Item = Item> {
    pages(system)
        .iter()
        .flat_map(|page| page.groups)
        .flat_map(|group| group.items.iter().copied())
}

/// The pages of the macOS settings app: those of Windows, in the same
/// order and with the same titles, without these items:
///
/// * private mode, and clearing the input history and what was learned:
///   on macOS they are in the input menu
///   (`crates/tsubame-imk/src/menu.rs`), and the 安全のしくみ page says
///   where to switch private mode;
/// * the windows of the romaji table and of the user's own key table;
/// * the marks under phrases the model was unsure of, which the macOS
///   input method does not draw;
/// * the folder of the user's data opened in Finder: that takes
///   `NSWorkspace`, which opens web addresses as well, so the settings app
///   may not name it (`scripts/check-macho-imports.py`);
/// * *Check now*: the macOS updater checks once a day on its own
///   (docs/updater.md, "macOS"). The 更新 page has its switch, what it
///   last found, and how to update by hand ([`Item::UpdateStatus`]);
/// * the line on Store apps ([`Safety::Sandboxed`]), which is true on
///   Windows only: on macOS, tsubame learns in applications in App Sandbox
///   as in any other (docs/macos-frontend.md, "Applications in App
///   Sandbox").
pub const MAC_PAGES: &[Page] = &[
    Page {
        title: T::PageGeneral,
        groups: &[Group {
            title: T::GroupInputMethod,
            items: &[Item::Choice(Choice::InputMethod)],
        }],
    },
    Page {
        title: T::PageKeys,
        groups: &[Group {
            title: T::GroupKeys,
            items: &[Item::Choice(Choice::KeyPreset)],
        }],
    },
    Page {
        title: T::PageInput,
        groups: &[Group {
            title: T::GroupLive,
            items: &[
                Item::Toggle(Toggle::LiveConversion),
                Item::Choice(Choice::LivePreset),
                Item::Choice(Choice::LiveEnter),
            ],
        }],
    },
    Page {
        title: T::PageSuggest,
        groups: &[Group {
            title: T::GroupSuggest,
            items: &[
                Item::Toggle(Toggle::Suggest),
                Item::Choice(Choice::SuggestCount),
                Item::Choice(Choice::SuggestMinChars),
                Item::Toggle(Toggle::SuggestHistory),
                Item::Toggle(Toggle::SuggestDictionary),
                Item::Count(Count::History),
            ],
        }],
    },
    Page {
        title: T::PageDictionary,
        groups: &[
            Group {
                title: T::GroupDictionary,
                items: &[
                    Item::Count(Count::Entries),
                    Item::Action(Action::AddWord),
                    Item::Action(Action::OpenDictionary),
                    Item::Action(Action::ImportDictionary),
                ],
            },
            Group {
                title: T::GroupLearning,
                items: &[Item::Toggle(Toggle::Learning), Item::Count(Count::Lessons)],
            },
        ],
    },
    Page {
        title: T::PageLearned,
        groups: &[
            Group {
                title: T::GroupLearnedLists,
                items: &[
                    Item::Learned,
                    Item::Action(Action::ShowLearned(List::Spellings)),
                    Item::Action(Action::ShowLearned(List::Words)),
                    Item::Action(Action::ShowLearned(List::History)),
                    Item::Action(Action::ShowLearned(List::Hidden)),
                ],
            },
            Group {
                title: T::GroupStorage,
                items: &[Item::Safety(Safety::Storage)],
            },
        ],
    },
    Page {
        title: T::PageSafety,
        groups: &[Group {
            title: T::GroupSafety,
            items: &[
                Item::Safety(Safety::Model),
                Item::Safety(Safety::Network),
                Item::Safety(Safety::Private),
            ],
        }],
    },
    Page {
        title: T::PageNeural,
        groups: &[Group {
            title: T::GroupNeural,
            items: &[Item::NeuralLane],
        }],
    },
    Page {
        title: T::PageUpdates,
        groups: &[Group {
            title: T::GroupUpdates,
            items: &[Item::Updates, Item::UpdateStatus],
        }],
    },
];

/// Automatic updates as the window finds them on the machine
/// (docs/updater.md): the answer, which any user may change; an
/// organisation's policy, which decides instead; and what the updater
/// last found, from its `updates\status.txt`, the one file there users may
/// read. On the Mac, the user's own: the updater's preferences, which the
/// settings app reads (`AutomaticChecks`, absent: on; forced by a
/// configuration profile: the policy; `LastCheck`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Updates {
    /// The machine's answer; `None` while nobody has answered.
    pub answer: Option<bool>,
    /// An organisation's policy, if there is one.
    pub policy: Option<bool>,
    /// Whether this installation has the updater: the installer made the
    /// key of the answer (an installation by `install.ps1` has neither).
    pub installed: bool,
    /// The updater's last check.
    pub last: Option<LastCheck>,
    /// The programs that still run an older version of the text service
    /// than the one installed, by name, each once: they had it loaded
    /// when tsubame was updated (docs/updater.md).
    pub older: Vec<String>,
    /// The clock when this was read, in seconds since 1970, where the
    /// window says how long the updater has come to nothing (on the Mac).
    pub now: Option<u64>,
}

impl Updates {
    /// Whether the updater checks: the policy, or else the answer.
    pub fn on(&self) -> bool {
        self.policy.unwrap_or(self.answer == Some(true))
    }

    /// Whether the switch can change it here.
    pub fn changeable(&self) -> bool {
        self.installed && self.policy.is_none()
    }
}

/// The end of the updater's last check, as its `status.txt` has it
/// (`crates/tsubame-update/src/state.rs`, which this program does not
/// link).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LastCheck {
    /// When it ended, UTC, as `YYYY-MM-DDTHH:MM:SSZ`.
    pub checked: String,
    /// What it came to, in a word (`up-to-date`, `updated`, ...).
    pub outcome: String,
    /// The version that is about.
    pub version: Option<String>,
    /// When the first ended of the checks in a row that came to nothing,
    /// this one the last, in the form of `checked` (the Mac's updater).
    pub failing_since: Option<String>,
    /// The updater's sentence, in English: for its log, never shown.
    pub result: String,
    /// Why it came to nothing, in a word (`unreachable`, `timeout`, ...),
    /// and the number of the error, where the updater knows them.
    pub reason: Option<String>,
    pub code: Option<u32>,
    /// `checked` as the machine's clock shows it, `YYYY-MM-DD HH:MM`: the
    /// program with the window fills it in, which knows the time zone.
    pub local: Option<String>,
}

impl LastCheck {
    /// Reads `status.txt`; `None` if no check has ended.
    pub fn parse(text: &str) -> Option<LastCheck> {
        let mut last = LastCheck::default();
        for line in text.lines() {
            let (name, value) = line.split_once(' ').unwrap_or((line, ""));
            match name {
                "checked" => last.checked = value.to_string(),
                "outcome" => last.outcome = value.to_string(),
                "version" => last.version = Some(value.to_string()),
                "failing-since" => last.failing_since = Some(value.to_string()),
                "result" => last.result = value.to_string(),
                "reason" => last.reason = Some(value.to_string()),
                "code" => last.code = value.parse().ok(),
                _ => {}
            }
        }
        (!last.checked.is_empty()).then_some(last)
    }
}

/// Every item, in the order of the pages. The window numbers its
/// controls in this order.
pub fn items() -> impl Iterator<Item = Item> {
    PAGES
        .iter()
        .flat_map(|page| page.groups)
        .flat_map(|group| group.items.iter().copied())
}

/// The user's settings the window shows, read at every refresh. The
/// tables are not among them: their window reads them.
const SHOWN: &[&str] = &[
    PRIVATE,
    PRIVATE_ENDED,
    INPUT_METHOD,
    KEYS_PRESET,
    LIVE,
    LIVE_PRESET,
    LIVE_ENTER,
    LIVE_POLICY,
    LIVE_UNSURE,
    SUGGEST_SHOW,
    SUGGEST_COUNT,
    SUGGEST_MIN_CHARS,
    SUGGEST_HISTORY,
    SUGGEST_DICTIONARY,
];

/// How the neural lane is doing, in the terms the settings page uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneSummary {
    /// Verifying conversions.
    Active,
    /// Starting, restarting, or resting after time-outs: it will be back
    /// by itself.
    Resting,
    /// No model is installed; the page says how to get one.
    NoModel,
    /// Off for another reason, which the state names.
    Off,
    /// The host does not say (it is older than the lane, or unreachable).
    Unknown,
}

impl LaneSummary {
    pub fn of(state: Option<NeuralState>) -> LaneSummary {
        match state {
            None => LaneSummary::Unknown,
            Some(NeuralState::Ready) => LaneSummary::Active,
            Some(NeuralState::Starting | NeuralState::Restarting | NeuralState::Paused) => {
                LaneSummary::Resting
            }
            Some(NeuralState::NoModel) => LaneSummary::NoModel,
            Some(_) => LaneSummary::Off,
        }
    }
}

/// How the language model runs, as the 「安全のしくみ」 card says it. That
/// it cannot reach the network is said only while the host reports the
/// process running with the restrictions the host requires
/// ([`restriction::REQUIRED`]); otherwise what is so instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelSafety {
    /// Running, with files, sockets and other processes taken away.
    Confined,
    /// Running without all of that (a host told it may, for development).
    NotConfined,
    /// Resting after verifications that ran out of time; `confined` while
    /// its process still runs with the restrictions.
    Resting { confined: bool },
    /// Its process is starting, or being started again.
    Starting,
    /// Off, because the restrictions could not be put in place.
    CouldNotConfine,
    /// No model is installed.
    NoModel,
    /// Off for another reason, which the 言語モデル page names.
    Off,
    /// The host does not say.
    Unknown,
}

impl ModelSafety {
    pub fn of(neural: Option<&Neural>) -> ModelSafety {
        let Some(neural) = neural else {
            return ModelSafety::Unknown;
        };
        let required = restriction::REQUIRED;
        let confined = neural.restrictions & required == required;
        match neural.state {
            NeuralState::Ready if confined => ModelSafety::Confined,
            NeuralState::Ready => ModelSafety::NotConfined,
            NeuralState::Paused => ModelSafety::Resting { confined },
            NeuralState::Starting | NeuralState::Restarting => ModelSafety::Starting,
            NeuralState::NoSandbox => ModelSafety::CouldNotConfine,
            NeuralState::NoModel => ModelSafety::NoModel,
            _ => ModelSafety::Off,
        }
    }
}

/// The file that is in the data folder while the host cannot save the
/// input history (Windows; docs/user-data.md, "Encryption").
const HISTORY_UNSAVED_FILE: &str = "input-history.unsaved";
/// The file that holds an input history the host could not use.
const HISTORY_SET_ASIDE_FILE: &str = "input-history.tsv.damaged";

/// What the files in the data folder say about the input history, for the
/// card on where the data is kept.
///
/// Read from the folder, not asked of the host: it is of interest only
/// while something is wrong, and only to this window.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HistoryNotices {
    /// The host could not open the history, and began a new one.
    pub began_anew: bool,
    /// It has failed to save the history for a while, and is still trying.
    pub unsaved: bool,
}

impl HistoryNotices {
    /// What the folder `dir` says now.
    pub fn read(dir: &Path) -> HistoryNotices {
        HistoryNotices {
            began_anew: dir.join(HISTORY_SET_ASIDE_FILE).exists(),
            unsaved: dir.join(HISTORY_UNSAVED_FILE).exists(),
        }
    }
}

/// The values the window shows, as the host last reported them.
#[derive(Debug, Default)]
pub struct Settings {
    status: Option<Status>,
    /// The user's settings of [`SHOWN`] the host answered; one it did not
    /// (a host older than the setting) is missing, and stays disabled.
    values: BTreeMap<&'static str, String>,
    /// Entries in the input history; `None` from a host before protocol
    /// version 6 or one that keeps no user data.
    history: Option<u32>,
    neural: Option<Neural>,
    error: Option<HostError>,
    /// Automatic updates, which the window reads itself.
    updates: Option<Updates>,
    /// The run of the updater, on Windows ([`Watch`]).
    watch: Watch,
    /// The sizes of the lists of what was learned, in the order of
    /// [`List::ALL`]; `None` where the host has no such list (one before
    /// protocol version 9 has none).
    learned: [Option<u32>; List::ALL.len()],
    /// The folder of the user's data, as the window found it.
    data_dir: Option<String>,
    history_notices: HistoryNotices,
}

impl Settings {
    pub fn new() -> Self {
        Settings::default()
    }

    /// Asks the host again.
    pub fn refresh(&mut self, host: &dyn UserDataHost) {
        // The lane is the host's, not the user's: it is shown even by a
        // host that keeps no user data.
        self.neural = host.neural().ok();
        // The user's settings: a host that keeps no user data answers with
        // the defaults, and changes none (they are disabled below). A host
        // older than a setting does not know it: it stays unknown, and
        // disabled.
        self.values.clear();
        for &name in SHOWN {
            if let Ok(value) = host.setting(name) {
                self.values.insert(name, value);
            }
        }
        self.history = host.history().ok();
        self.learned = List::ALL.map(|list| host.learned_total(list).ok());
        match host.status() {
            Ok(status) if status.available => {
                self.status = Some(status);
                self.error = None;
            }
            Ok(_) => {
                self.status = None;
                self.error = Some(HostError::NoUserData);
            }
            Err(error) => {
                self.status = None;
                self.error = Some(error);
            }
        }
    }

    /// What the window read of automatic updates.
    pub fn set_updates(&mut self, updates: Updates) {
        self.updates = Some(updates);
    }

    pub fn updates(&self) -> Option<&Updates> {
        self.updates.as_ref()
    }

    /// What the window read of a run of the updater, after
    /// [`Settings::set_updates`] and at `at`; `installed` is this program's
    /// version.
    pub fn set_run(&mut self, seen: Option<Seen>, installed: &str, at: Instant) {
        let last = self.updates.as_ref().and_then(|u| u.last.as_ref());
        self.watch.look(seen, last, installed, at);
    }

    /// The run of the updater, for the page.
    pub fn watch(&self) -> &Watch {
        &self.watch
    }

    /// *Check now* was pressed at `at`.
    pub fn check_pressed(&mut self, at: Instant) {
        self.watch.pressed(at);
    }

    /// Windows did not start the check that was asked for.
    pub fn check_refused(&mut self) {
        self.watch.refused();
    }

    /// Where the window found the folder of the user's data.
    pub fn set_data_dir(&mut self, dir: Option<String>) {
        self.data_dir = dir;
    }

    pub fn data_dir(&self) -> Option<&str> {
        self.data_dir.as_deref()
    }

    /// What the files in that folder say about the input history.
    pub fn set_history_notices(&mut self, notices: HistoryNotices) {
        self.history_notices = notices;
    }

    pub fn history_notices(&self) -> HistoryNotices {
        self.history_notices
    }

    /// Looks at the folder of the user's data, which is `dir` once the host
    /// has made it.
    pub fn look_at_data_dir(&mut self, dir: Option<&Path>) {
        let dir = dir.filter(|dir| dir.is_dir());
        self.set_data_dir(dir.map(|dir| dir.display().to_string()));
        self.set_history_notices(dir.map(HistoryNotices::read).unwrap_or_default());
    }

    /// The size of a list of what was learned; `None` while not known.
    pub fn learned(&self, list: List) -> Option<u32> {
        let at = List::ALL.iter().position(|l| *l == list)?;
        self.status.and(self.learned[at])
    }

    /// How the language model runs, for the 「安全のしくみ」 card.
    pub fn model_safety(&self) -> ModelSafety {
        ModelSafety::of(self.neural.as_ref())
    }

    /// Whether private mode is on; `None` while not known.
    pub fn private_mode(&self) -> Option<bool> {
        self.toggle(Toggle::PrivateMode)
    }

    /// Whether private mode ended without the user switching it off, and
    /// they have not seen it said here yet.
    pub fn private_mode_ended(&self) -> bool {
        let ended = self.value(PRIVATE_ENDED).and_then(Ended::parse);
        self.private_mode() == Some(false) && ended.is_some_and(|ended| ended != Ended::No)
    }

    /// The window has said that private mode ended: nothing else says it any
    /// more. If the host does not hear it, it is said again.
    pub fn private_mode_end_seen(&self, host: &dyn UserDataHost) {
        let _ = host.set_setting(PRIVATE_ENDED, Ended::No.word());
    }

    /// The host could not be reached at all: nothing is known.
    pub fn unreachable(&mut self, error: HostError) {
        self.status = None;
        self.values.clear();
        self.history = None;
        self.learned = Default::default();
        self.neural = None;
        self.error = Some(error);
    }

    /// Why the values are not known, if they are not: the window shows
    /// this instead of the settings, and disables them.
    pub fn error(&self) -> Option<HostError> {
        self.error
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// Whether an item can be used now.
    pub fn enabled(&self, item: Item) -> bool {
        let keeps = self.status.is_some();
        // The choices of what is suggested mean nothing while nothing is.
        let suggesting = || self.toggle(Toggle::Suggest) == Some(true);
        match item {
            // Marks are part of live conversion.
            Item::Toggle(Toggle::LiveUnsure) => {
                keeps
                    && self.toggle(Toggle::LiveUnsure).is_some()
                    && self.toggle(Toggle::LiveConversion) == Some(true)
            }
            Item::Toggle(toggle @ (Toggle::SuggestHistory | Toggle::SuggestDictionary)) => {
                keeps && self.toggle(toggle).is_some() && suggesting()
            }
            Item::Choice(choice @ (Choice::SuggestCount | Choice::SuggestMinChars)) => {
                keeps && self.choice(choice).is_some() && suggesting()
            }
            Item::Toggle(Toggle::Learning) => keeps,
            Item::Toggle(toggle) => keeps && self.toggle(toggle).is_some(),
            Item::Choice(choice) => keeps && self.choice(choice).is_some(),
            Item::Count(Count::History) | Item::Action(Action::ClearHistory) => {
                keeps && self.history.is_some()
            }
            Item::Learned => keeps && self.learned.iter().any(Option::is_some),
            Item::Action(Action::ShowLearned(list)) => self.learned(list).is_some(),
            Item::Action(Action::OpenDataFolder) => self.data_dir.is_some(),
            // The tables are settings too: a host older than them has none.
            Item::Action(Action::RomajiTable | Action::KeyTable) => {
                keeps && self.value(KEYS_PRESET).is_some()
            }
            // Not the host's: it does not depend on what the host says.
            Item::Updates => self.updates.as_ref().is_some_and(Updates::changeable),
            Item::Action(Action::CheckForUpdates) => {
                // One run at a time: the page says what it is doing.
                self.updates.as_ref().is_some_and(|u| u.installed && u.on()) && !self.watch.busy()
            }
            Item::Count(_) | Item::Action(_) => keeps,
            Item::NeuralLane | Item::UpdateStatus | Item::Safety(_) => true,
        }
    }

    /// The neural lane's state, if the host reported one.
    pub fn neural(&self) -> Option<&Neural> {
        self.neural.as_ref()
    }

    pub fn lane(&self) -> LaneSummary {
        LaneSummary::of(self.neural.as_ref().map(|n| n.state))
    }

    /// The state of a switch; `None` while it is not known.
    pub fn toggle(&self, toggle: Toggle) -> Option<bool> {
        match toggle.setting() {
            None => self.status.map(|status| status.learning),
            Some(name) => self.value(name).map(|value| value == "on"),
        }
    }

    /// Which of [`Choice::values`] is chosen; `None` while it is not known,
    /// or if the host has a value this program does not list.
    pub fn choice(&self, choice: Choice) -> Option<usize> {
        let value = self.value(choice.name())?;
        choice.values().iter().position(|v| *v == value)
    }

    /// Chooses one of [`Choice::values`], then reads the values back from
    /// the host.
    pub fn choose(
        &mut self,
        host: &dyn UserDataHost,
        choice: Choice,
        index: usize,
    ) -> Result<(), HostError> {
        let result = match choice.values().get(index) {
            Some(value) => host.set_setting(choice.name(), value).and_then(|()| {
                // A policy in full would hide the preset chosen: it goes,
                // as with `tsubame live preset`.
                let policy_set = self.value(LIVE_POLICY).is_some_and(|p| !p.is_empty());
                if choice == Choice::LivePreset && policy_set {
                    host.set_setting(LIVE_POLICY, "")
                } else {
                    Ok(())
                }
            }),
            None => Err(HostError::Refused),
        };
        self.refresh(host);
        result
    }

    pub fn count(&self, count: Count) -> Option<u32> {
        match count {
            Count::Entries => self.status.map(|status| status.entries),
            Count::Lessons => self.status.map(|status| status.lessons),
            Count::History => self.status.and(self.history),
        }
    }

    /// Changes a switch, then reads the values back from the host, so that
    /// the window shows what the host has, not what was asked.
    pub fn set(
        &mut self,
        host: &dyn UserDataHost,
        toggle: Toggle,
        on: bool,
    ) -> Result<(), HostError> {
        let result = match toggle.setting() {
            None => host.set_learning(on),
            Some(name) => host.set_setting(name, if on { "on" } else { "off" }),
        };
        self.refresh(host);
        result
    }

    /// Whether an action asks the user first, and with which question.
    pub fn confirmation(action: Action) -> Option<T> {
        match action {
            Action::ClearLearning => Some(T::ClearLearningConfirm),
            Action::ClearHistory => Some(T::ClearHistoryConfirm),
            Action::AddWord
            | Action::OpenDictionary
            | Action::ImportDictionary
            | Action::RomajiTable
            | Action::KeyTable
            | Action::CheckForUpdates
            | Action::ShowLearned(_)
            | Action::OpenDataFolder => None,
        }
    }

    /// What the window says when an action that asked has been done.
    pub fn done(action: Action) -> Option<T> {
        match action {
            Action::ClearLearning => Some(T::ClearLearningDone),
            Action::ClearHistory => Some(T::ClearHistoryDone),
            _ => None,
        }
    }

    /// Runs an action that is a request to the host. Actions that open a
    /// window are the window layer's; for those this does nothing.
    pub fn run(&mut self, host: &dyn UserDataHost, action: Action) -> Result<(), HostError> {
        let result = match action {
            Action::ClearLearning => host.clear_learning(),
            Action::ClearHistory => host.clear_history(),
            Action::AddWord
            | Action::OpenDictionary
            | Action::ImportDictionary
            | Action::RomajiTable
            | Action::KeyTable
            | Action::CheckForUpdates
            | Action::ShowLearned(_)
            | Action::OpenDataFolder => Ok(()),
        };
        self.refresh(host);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_is_on_exactly_one_page() {
        let items: Vec<Item> = items().collect();
        for (index, item) in items.iter().enumerate() {
            assert!(!items[..index].contains(item), "{item:?} twice");
        }
        for item in [
            Item::Toggle(Toggle::Learning),
            Item::Toggle(Toggle::PrivateMode),
            Item::Toggle(Toggle::LiveConversion),
            Item::Toggle(Toggle::LiveUnsure),
            Item::Toggle(Toggle::Suggest),
            Item::Toggle(Toggle::SuggestHistory),
            Item::Toggle(Toggle::SuggestDictionary),
            Item::Choice(Choice::KeyPreset),
            Item::Choice(Choice::LivePreset),
            Item::Choice(Choice::LiveEnter),
            Item::Choice(Choice::InputMethod),
            Item::Choice(Choice::SuggestCount),
            Item::Choice(Choice::SuggestMinChars),
            Item::Action(Action::AddWord),
            Item::Action(Action::OpenDictionary),
            Item::Action(Action::ImportDictionary),
            Item::Action(Action::ClearLearning),
            Item::Action(Action::RomajiTable),
            Item::Action(Action::KeyTable),
            Item::Action(Action::ClearHistory),
            Item::Count(Count::Entries),
            Item::Count(Count::Lessons),
            Item::Count(Count::History),
            Item::NeuralLane,
            Item::Updates,
            Item::UpdateStatus,
            Item::Action(Action::CheckForUpdates),
            Item::Learned,
            Item::Action(Action::ShowLearned(List::Spellings)),
            Item::Action(Action::ShowLearned(List::Words)),
            Item::Action(Action::ShowLearned(List::History)),
            Item::Action(Action::ShowLearned(List::Hidden)),
            Item::Safety(Safety::Model),
            Item::Safety(Safety::Network),
            Item::Safety(Safety::Private),
            Item::Safety(Safety::Sandboxed),
            Item::Safety(Safety::Storage),
            Item::Action(Action::OpenDataFolder),
        ] {
            assert!(items.contains(&item), "{item:?} on no page");
        }
        for page in PAGES {
            assert!(!page.groups.is_empty(), "{:?} is empty", page.title);
        }
    }

    #[test]
    fn the_mac_pages_are_the_windows_pages_without_what_the_mac_lacks() {
        let mac: Vec<Item> = items_on(System::MacOs).collect();
        for (index, item) in mac.iter().enumerate() {
            assert!(!mac[..index].contains(item), "{item:?} twice");
        }
        // The same pages, in the same order.
        let titles = |system| pages(system).iter().map(|p| p.title).collect::<Vec<_>>();
        assert_eq!(titles(System::MacOs), titles(System::Windows));
        // Each item is one of Windows'.
        for item in &mac {
            assert!(items().any(|i| i == *item), "{item:?} is not on Windows");
        }
        // Not in the macOS app, or not true on macOS (see `MAC_PAGES`).
        for item in [
            Item::Toggle(Toggle::PrivateMode),
            Item::Toggle(Toggle::LiveUnsure),
            Item::Action(Action::ClearLearning),
            Item::Action(Action::ClearHistory),
            Item::Action(Action::RomajiTable),
            Item::Action(Action::KeyTable),
            Item::Action(Action::OpenDataFolder),
            Item::Action(Action::CheckForUpdates),
            Item::Safety(Safety::Sandboxed),
        ] {
            assert!(!mac.contains(&item), "{item:?} is on the Mac's pages");
        }
        // The switch of the macOS updater.
        assert!(mac.contains(&Item::Updates));
        for page in MAC_PAGES {
            assert!(!page.groups.is_empty(), "{:?} is empty", page.title);
            for group in page.groups {
                assert!(!group.items.is_empty(), "{:?} is empty", group.title);
            }
        }
        assert_eq!(items_on(System::Windows).count(), items().count());
    }

    #[test]
    fn reads_what_the_updater_last_found() {
        let text = "sequence 3\nfailures 0\nchecked 2026-12-12T10:00:00Z\noutcome up-to-date\n\
                    version 0.2.0\nresult up to date (0.2.0; the latest is 0.2.0)\n";
        let last = LastCheck::parse(text).unwrap();
        assert_eq!(last.checked, "2026-12-12T10:00:00Z");
        assert_eq!(last.outcome, "up-to-date");
        assert_eq!(last.version.as_deref(), Some("0.2.0"));
        assert_eq!(last.result, "up to date (0.2.0; the latest is 0.2.0)");
        assert_eq!(LastCheck::parse("sequence 3\nfailures 0\n"), None);
        assert_eq!(LastCheck::parse(""), None);
    }

    #[test]
    fn a_policy_decides_over_the_answer() {
        let mut updates = Updates {
            answer: None,
            policy: None,
            installed: true,
            last: None,
            older: Vec::new(),
            now: None,
        };
        assert!(!updates.on() && updates.changeable());
        updates.answer = Some(true);
        assert!(updates.on());
        updates.policy = Some(false);
        assert!(!updates.on() && !updates.changeable());
        updates.answer = Some(false);
        updates.policy = Some(true);
        assert!(updates.on());
        let mut settings = Settings::new();
        assert!(!settings.enabled(Item::Updates));
        assert!(!settings.enabled(Item::Action(Action::CheckForUpdates)));
        settings.set_updates(updates);
        assert!(!settings.enabled(Item::Updates), "the policy decides");
        assert!(settings.enabled(Item::Action(Action::CheckForUpdates)));
        settings.set_updates(Updates {
            installed: false,
            ..Updates::default()
        });
        assert!(!settings.enabled(Item::Updates), "no updater installed");
    }

    #[test]
    fn every_users_setting_is_in_the_window_or_said_not_to_be() {
        // What `tsubame settings list` lists: each is a switch or a choice
        // here, a table with a window of its own, or named as left out.
        let tables = [user_settings::KEYS_TABLE, user_settings::ROMAJI_TABLE];
        // The list of applications in direct input is changed from the
        // macOS input menu. How private mode ended is said beside its
        // switch. What was taken off the suggestions is one of the lists of
        // the page 「覚えたこと」.
        let left_out = [
            LIVE_POLICY,
            user_settings::DIRECT_APPS,
            user_settings::SUGGEST_HIDDEN,
            PRIVATE_ENDED,
        ];
        for spec in user_settings::ALL {
            let shown = items().any(|item| match item {
                Item::Toggle(toggle) => toggle.setting() == Some(spec.name),
                Item::Choice(choice) => choice.name() == spec.name,
                _ => false,
            });
            assert!(
                shown || tables.contains(&spec.name) || left_out.contains(&spec.name),
                "{} is in neither the window nor the lists here",
                spec.name
            );
            if shown {
                assert!(SHOWN.contains(&spec.name), "{} is not read", spec.name);
            }
        }
        // A choice offers exactly the values the setting takes.
        for item in items() {
            if let Item::Choice(choice) = item {
                assert!(!choice.values().is_empty(), "{choice:?}");
            }
        }
    }

    #[test]
    fn the_model_is_said_to_be_confined_only_while_it_is() {
        let of = |state, restrictions| {
            ModelSafety::of(Some(&Neural {
                state,
                model: String::new(),
                restrictions,
            }))
        };
        let all = restriction::REQUIRED | restriction::PRIORITY;
        let without_sockets = restriction::FILES | restriction::PROCESSES;
        assert_eq!(of(NeuralState::Ready, all), ModelSafety::Confined);
        assert_eq!(
            of(NeuralState::Ready, without_sockets),
            ModelSafety::NotConfined
        );
        assert_eq!(of(NeuralState::Ready, 0), ModelSafety::NotConfined);
        assert_eq!(
            of(NeuralState::Paused, all),
            ModelSafety::Resting { confined: true }
        );
        assert_eq!(
            of(NeuralState::Paused, without_sockets),
            ModelSafety::Resting { confined: false }
        );
        assert_eq!(of(NeuralState::Starting, all), ModelSafety::Starting);
        assert_eq!(of(NeuralState::Restarting, 0), ModelSafety::Starting);
        assert_eq!(of(NeuralState::NoSandbox, 0), ModelSafety::CouldNotConfine);
        assert_eq!(of(NeuralState::NoModel, 0), ModelSafety::NoModel);
        for state in [
            NeuralState::Off,
            NeuralState::WrongModel,
            NeuralState::NoRuntime,
            NeuralState::TooSlow,
            NeuralState::Failed,
            NeuralState::OldProcessor,
        ] {
            assert_eq!(of(state, 0), ModelSafety::Off, "{state:?}");
        }
        assert_eq!(ModelSafety::of(None), ModelSafety::Unknown);
    }

    #[test]
    fn the_page_of_what_was_learned_needs_a_host_that_lists_it() {
        use crate::learned::tests::ListHost;

        let host = ListHost::with(List::Spellings, &[("はし", "箸", -1), ("はし", "橋", 1)]);
        let mut settings = Settings::new();
        settings.refresh(&host);
        assert_eq!(settings.learned(List::Spellings), Some(2));
        assert_eq!(settings.learned(List::Words), Some(0));
        assert_eq!(settings.learned(List::History), Some(0));
        for list in List::ALL {
            assert!(settings.enabled(Item::Action(Action::ShowLearned(list))));
        }
        assert!(settings.enabled(Item::Learned));
        assert!(settings.enabled(Item::Safety(Safety::Model)));
        assert!(!settings.enabled(Item::Action(Action::OpenDataFolder)));
        settings.set_data_dir(Some("D:\\data\\tsubame".to_string()));
        assert!(settings.enabled(Item::Action(Action::OpenDataFolder)));
        assert_eq!(
            Settings::confirmation(Action::ShowLearned(List::Words)),
            None
        );

        // A host that takes only the history off the suggestions has the
        // other lists.
        host.without_hidden.set(true);
        settings.refresh(&host);
        assert_eq!(settings.learned(List::Hidden), None);
        assert!(!settings.enabled(Item::Action(Action::ShowLearned(List::Hidden))));
        assert_eq!(settings.learned(List::Spellings), Some(2));
        assert!(settings.enabled(Item::Learned));
        assert!(settings.enabled(Item::Action(Action::ShowLearned(List::History))));

        host.old.set(true);
        settings.refresh(&host);
        assert_eq!(settings.learned(List::Spellings), None);
        assert!(!settings.enabled(Item::Learned));
        assert!(!settings.enabled(Item::Action(Action::ShowLearned(List::History))));
        settings.unreachable(HostError::NotRunning);
        assert_eq!(settings.learned(List::Words), None);
        assert_eq!(settings.model_safety(), ModelSafety::Unknown);
        assert_eq!(settings.private_mode(), None);
    }
}
