//! The settings window: which settings there are, how they are grouped,
//! and what changing one does.
//!
//! The window builds its controls from [`PAGES`], so a new setting is an
//! entry there, a case in [`Settings`] and its text in `text.rs`; the
//! window code does not change. Settings take effect when they are changed
//! (there is no OK button), as in Windows' own settings.
//!
//! What exists today is what the engine host offers over its protocol:
//! learning on and off, clearing what was learned, private mode, the user
//! dictionary, and the state of the neural lane. Settings that live elsewhere (input modes, keys and the
//! romaji table, which another change is adding for the command line) get
//! their own kind of [`Item`] and their own store when they arrive.

use tsubame_ipc::proto::NeuralState;

use crate::host::{HostError, Neural, Status, UserDataHost};
use crate::text::T;

/// A switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    /// Learning from the user's choices (`SET_LEARNING`).
    Learning,
    /// Private mode (`PRIVATE_MODE`): nothing typed anywhere is learned or
    /// kept until it is switched off.
    PrivateMode,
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
/// one page.
#[derive(Debug)]
pub struct Page {
    pub title: T,
    pub groups: &'static [Group],
}

pub const PAGES: &[Page] = &[Page {
    title: T::PageGeneral,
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
        Group {
            title: T::GroupPrivateMode,
            items: &[Item::Toggle(Toggle::PrivateMode)],
        },
        Group {
            title: T::GroupNeural,
            items: &[Item::NeuralLane],
        },
    ],
}];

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
        // Private mode, too, is the host's and works without user data.
        self.private_mode = host.private_mode(None).ok();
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
            Item::Toggle(Toggle::PrivateMode) => self.private_mode.is_some(),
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
        }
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
            Toggle::PrivateMode => host.private_mode(Some(on)).map(|_| ()),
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
