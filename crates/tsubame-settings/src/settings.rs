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
//! Except automatic updates (Windows, docs/updater.md): the machine's, not
//! the host's. The window reads and writes them itself ([`Updates`]); the
//! updater is a program of its own, and nothing here goes on the network.

use std::collections::BTreeMap;

use tsubame_ipc::proto::NeuralState;
use tsubame_ipc::settings::{
    self as user_settings, INPUT_METHOD, KEYS_PRESET, LIVE, LIVE_ENTER, LIVE_POLICY, LIVE_PRESET,
    PRIVATE, SUGGEST_COUNT, SUGGEST_DICTIONARY, SUGGEST_HISTORY, SUGGEST_MIN_CHARS, SUGGEST_SHOW,
};

use crate::host::{HostError, Neural, Status, UserDataHost};
use crate::text::T;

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
}

/// A number shown for information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    Entries,
    Lessons,
    /// Entries in the input history.
    History,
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
    /// Automatic updates on or off: the machine's answer ([`Updates`]).
    Updates,
    /// The installed version, and what the updater last found.
    UpdateStatus,
}

/// A titled box of items.
#[derive(Debug)]
pub struct Group {
    pub title: T,
    pub items: &'static [Item],
}

/// A page of groups. The window lists the pages beside them. Pages keep
/// the window short enough for a laptop's display at a high scale
/// (1920x1080 at 175% leaves about 600 pixels of height at 96 dpi): all
/// groups on one page came to about 840. A page that is still too tall
/// scrolls.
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

/// Automatic updates as the window finds them on the machine
/// (docs/updater.md): the answer, which any user may change; an
/// organisation's policy, which decides instead; and what the updater
/// last found, from its `updates\status.txt`, the one file there users may
/// read.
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
    /// The updater's sentence, in English.
    pub result: String,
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
                "result" => last.result = value.to_string(),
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
    INPUT_METHOD,
    KEYS_PRESET,
    LIVE,
    LIVE_PRESET,
    LIVE_ENTER,
    LIVE_POLICY,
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
    /// Automatic updates: the machine's, read by the window.
    updates: Option<Updates>,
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

    /// The host could not be reached at all: nothing is known.
    pub fn unreachable(&mut self, error: HostError) {
        self.status = None;
        self.values.clear();
        self.history = None;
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
            // The tables are settings too: a host older than them has none.
            Item::Action(Action::RomajiTable | Action::KeyTable) => {
                keeps && self.value(KEYS_PRESET).is_some()
            }
            // The machine's, whatever the host says.
            Item::Updates => self.updates.as_ref().is_some_and(Updates::changeable),
            Item::Action(Action::CheckForUpdates) => {
                self.updates.as_ref().is_some_and(|u| u.installed && u.on())
            }
            Item::Count(_) | Item::Action(_) => keeps,
            Item::NeuralLane | Item::UpdateStatus => true,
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
            | Action::CheckForUpdates => None,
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
            | Action::CheckForUpdates => Ok(()),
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
        ] {
            assert!(items.contains(&item), "{item:?} on no page");
        }
        for page in PAGES {
            assert!(!page.groups.is_empty(), "{:?} is empty", page.title);
        }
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
        let left_out = [LIVE_POLICY];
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
}
