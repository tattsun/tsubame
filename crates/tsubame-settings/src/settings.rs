//! The settings window: which settings there are, how they are grouped,
//! and what changing one does.
//!
//! The window builds its controls from [`PAGES`], so a new setting is an
//! entry there, a case in [`Settings`] and its text in `text.rs`; the
//! window code does not change. Settings take effect when they are changed
//! (there is no OK button), as in Windows' own settings.
//!
//! Everything is the engine host's: learning on and off and clearing it
//! (protocol version 2), the state of the neural lane (3), and the user's
//! settings of `tsubame_ipc::settings` (`GET_SETTING` and `SET_SETTING`,
//! 5), which the command line changes too (`tsubame settings`): private
//! mode, the key preset and live conversion's switch, preset and Enter. A
//! new setting of that list that is a choice is a [`Choice`] here and its
//! texts; the user's own key table, a table of up to 32 KB, stays with
//! `tsubame keys`, and a live conversion policy in full (`live.policy`)
//! with `tsubame live policy`.

use tsubame_ipc::proto::NeuralState;
use tsubame_ipc::settings::{
    self as user_settings, KEYS_PRESET, LIVE, LIVE_ENTER, LIVE_POLICY, LIVE_PRESET, PRIVATE,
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
}

impl Choice {
    /// The name of the setting.
    pub fn name(self) -> &'static str {
        match self {
            Choice::KeyPreset => KEYS_PRESET,
            Choice::LivePreset => LIVE_PRESET,
            Choice::LiveEnter => LIVE_ENTER,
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
}

/// A number shown for information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    Entries,
    Lessons,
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
}

/// A titled box of items.
#[derive(Debug)]
pub struct Group {
    pub title: T,
    pub items: &'static [Item],
}

/// A page of groups. The window shows tabs only when there is more than
/// one page. Pages keep the window short enough for a laptop's display at
/// a high scale (1920x1080 at 175% leaves about 600 pixels of height at
/// 96 dpi): all groups on one page came to about 840.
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
                title: T::GroupKeys,
                items: &[Item::Choice(Choice::KeyPreset)],
            },
            Group {
                title: T::GroupPrivateMode,
                items: &[Item::Toggle(Toggle::PrivateMode)],
            },
        ],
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
    private_mode: Option<bool>,
    key_preset: Option<String>,
    live: Option<bool>,
    live_preset: Option<String>,
    live_enter: Option<String>,
    /// `live.policy`: a policy in full, used instead of the preset while
    /// it is not empty.
    live_policy: Option<String>,
    neural: Option<Neural>,
    error: Option<HostError>,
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
        // the defaults, and changes none (they are disabled below).
        self.private_mode = host.setting(PRIVATE).ok().map(|value| value == "on");
        self.key_preset = host.setting(KEYS_PRESET).ok();
        // A host older than live conversion does not know its settings:
        // they stay unknown, and disabled.
        self.live = host.setting(LIVE).ok().map(|value| value == "on");
        self.live_preset = host.setting(LIVE_PRESET).ok();
        self.live_enter = host.setting(LIVE_ENTER).ok();
        self.live_policy = host.setting(LIVE_POLICY).ok();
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

    /// The host could not be reached at all: nothing is known.
    pub fn unreachable(&mut self, error: HostError) {
        self.status = None;
        self.private_mode = None;
        self.key_preset = None;
        self.live = None;
        self.live_preset = None;
        self.live_enter = None;
        self.live_policy = None;
        self.neural = None;
        self.error = Some(error);
    }

    /// Why the values are not known, if they are not: the window shows
    /// this instead of the settings, and disables them.
    pub fn error(&self) -> Option<HostError> {
        self.error
    }

    /// Whether an item can be used now.
    pub fn enabled(&self, item: Item) -> bool {
        match item {
            Item::Toggle(toggle @ (Toggle::PrivateMode | Toggle::LiveConversion)) => {
                self.status.is_some() && self.toggle(toggle).is_some()
            }
            Item::Choice(choice) => self.status.is_some() && self.choice(choice).is_some(),
            Item::Count(_) | Item::Toggle(Toggle::Learning) | Item::Action(_) => {
                self.status.is_some()
            }
            Item::NeuralLane => true,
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
        match toggle {
            Toggle::Learning => self.status.map(|status| status.learning),
            Toggle::PrivateMode => self.private_mode,
            Toggle::LiveConversion => self.live,
        }
    }

    /// Which of [`Choice::values`] is chosen; `None` while it is not known,
    /// or if the host has a value this program does not list.
    pub fn choice(&self, choice: Choice) -> Option<usize> {
        let value = match choice {
            Choice::KeyPreset => self.key_preset.as_deref()?,
            Choice::LivePreset => self.live_preset.as_deref()?,
            Choice::LiveEnter => self.live_enter.as_deref()?,
        };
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
                let policy_set = self.live_policy.as_deref().is_some_and(|p| !p.is_empty());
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
        let status = self.status?;
        Some(match count {
            Count::Entries => status.entries,
            Count::Lessons => status.lessons,
        })
    }

    /// Changes a switch, then reads the values back from the host, so that
    /// the window shows what the host has, not what was asked.
    pub fn set(
        &mut self,
        host: &dyn UserDataHost,
        toggle: Toggle,
        on: bool,
    ) -> Result<(), HostError> {
        let result = match toggle {
            Toggle::Learning => host.set_learning(on),
            Toggle::PrivateMode => host.set_setting(PRIVATE, if on { "on" } else { "off" }),
            Toggle::LiveConversion => host.set_setting(LIVE, if on { "on" } else { "off" }),
        };
        self.refresh(host);
        result
    }

    /// Whether an action asks the user first, and with which question.
    pub fn confirmation(action: Action) -> Option<T> {
        match action {
            Action::ClearLearning => Some(T::ClearLearningConfirm),
            Action::AddWord | Action::OpenDictionary | Action::ImportDictionary => None,
        }
    }

    /// Runs an action that is a request to the host. Actions that open a
    /// window are the window layer's; for those this does nothing.
    pub fn run(&mut self, host: &dyn UserDataHost, action: Action) -> Result<(), HostError> {
        let result = match action {
            Action::ClearLearning => host.clear_learning(),
            Action::AddWord | Action::OpenDictionary | Action::ImportDictionary => Ok(()),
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
        let items: Vec<Item> = PAGES
            .iter()
            .flat_map(|page| page.groups)
            .flat_map(|group| group.items.iter().copied())
            .collect();
        for (index, item) in items.iter().enumerate() {
            assert!(!items[..index].contains(item), "{item:?} twice");
        }
        for item in [
            Item::Toggle(Toggle::Learning),
            Item::Toggle(Toggle::PrivateMode),
            Item::Toggle(Toggle::LiveConversion),
            Item::Choice(Choice::KeyPreset),
            Item::Choice(Choice::LivePreset),
            Item::Choice(Choice::LiveEnter),
            Item::Action(Action::AddWord),
            Item::Action(Action::OpenDictionary),
            Item::Action(Action::ImportDictionary),
            Item::Action(Action::ClearLearning),
            Item::Count(Count::Entries),
            Item::Count(Count::Lessons),
            Item::NeuralLane,
        ] {
            assert!(items.contains(&item), "{item:?} on no page");
        }
        for page in PAGES {
            assert!(!page.groups.is_empty(), "{:?} is empty", page.title);
        }
    }
}
