//! The input method's state, kept apart from InputMethodKit's controllers
//! (`IMKServer` makes one per client and does not release them): one state
//! machine and one connection to the engine host for the whole process,
//! with the client of the moment's composition.
//!
//! Every call returns a [`Reply`] that says everything the Swift layer has
//! to do: insert text, mark the composition, show or hide the candidate
//! window and the suggestions, switch the client's input mode, call
//! [`Core::poll`] again after a while.
//!
//! The host's Mach service can answer after connecting stopped waiting
//! (50 ms): in a release, both ends first check the other's Developer ID
//! signature, which takes longer the first time in a process. The answer is
//! kept for the next attempt, but the host closes a connection that has not
//! greeted it within two seconds. So while a host is on its way and nothing
//! is composed, the core asks to be polled ([`CONNECT_POLL_MS`]), and takes
//! the answer when it comes rather than at the next key, which may be long
//! after.

use std::time::{Duration, Instant};

use tsubame_frontend::user_keys::UserKeys;
use tsubame_frontend::{HostEngine, Machine, Outcome, Phase, Policy, Reach, Surrounding, System};
use tsubame_ipc::client::{ClientError, LinkState};
use tsubame_ipc::proto::ErrorCode;
use tsubame_ipc::settings::{DIRECT_APPS, PRIVATE, SUGGEST_HISTORY};

use crate::keys::{self, Keyboard, Translated};
use crate::menu::{self, Entry, Item};
use crate::modes;
use crate::reply::{Marked, Reply};

/// How often a conversion on screen looks for a better one the host pushes,
/// as the Windows text service does.
pub const POLL_INTERVAL_MS: u32 = 25;

/// How long after the conversion it keeps looking (in a live composition:
/// after the last key). A better answer that comes later would replace
/// text the user has been reading for a while; it is dropped.
const POLL_FOR: Duration = Duration::from_millis(1500);

/// How long it keeps looking for a host that is on its way, while a
/// composition waits for it.
const WAIT_FOR_HOST: Duration = Duration::from_secs(10);

/// How often, with nothing composed, it looks for a host that is on its
/// way and not connected yet (see the module documentation). Each look
/// that finds the service's answer still to come waits for it as long as
/// connecting may take (50 ms), so not every 25 ms.
pub const CONNECT_POLL_MS: u32 = 100;

/// How long what the input menu shows of the host's settings is used
/// before the host is asked again. InputMethodKit asks for the menu after
/// every change of the marked text, not only when it opens, so the host is
/// asked at most once a second for it, as for the user's keys, and again
/// after an item was chosen.
const MENU_ASK_AGAIN_AFTER: Duration = Duration::from_secs(1);

/// How the input method stands with the engine host, for its line in the
/// system log about the first key after an activation (`Session.swift`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostState {
    /// Connected.
    Connected,
    /// Not connected, and a host is on its way: what is typed is held for
    /// it.
    OnItsWay,
    /// Not connected, and none is on its way: keys go to the application
    /// unconverted.
    NotReached,
    /// The endpoint failed the trust checks, and is retried only slowly.
    Refused,
}

impl HostState {
    /// The words for the log.
    pub fn words(self) -> &'static std::ffi::CStr {
        match self {
            HostState::Connected => c"connected",
            HostState::OnItsWay => c"not connected, one on its way",
            HostState::NotReached => c"not connected, none on its way",
            HostState::Refused => c"refused by the trust checks",
        }
    }
}

/// The input method's state.
#[derive(Debug)]
pub struct Core {
    machine: Machine,
    engine: HostEngine,
    keys: UserKeys,
    /// Until when [`Core::poll`] is wanted for what is composed; `None`:
    /// not polling for it.
    polling_until: Option<Instant>,
    /// Until when [`Core::poll`] is wanted to look for a host on its way,
    /// with nothing composed; `None`: not looking.
    connecting_until: Option<Instant>,
    /// The text given to the last [`Core::reconvert`], for turning the
    /// machine's range of characters into the client's UTF-16 range.
    reconverting: Option<Surrounding>,
    /// Whether secure input was on at the last activation or key.
    secure: bool,
    /// The application typed into, by the bundle identifier it gave at its
    /// activation, if it gave one that can be ([`menu::is_bundle_id`]).
    app: Option<String>,
    /// The applications in which nothing is converted (`direct.apps`), as
    /// the host last said.
    direct_apps: Vec<String>,
    /// Whether [`Core::app`] is one of them.
    direct: bool,
    /// What the input menu last showed of the host's settings, and when
    /// the host was asked ([`MENU_ASK_AGAIN_AFTER`]).
    menu_known: Option<(Instant, MenuKnown)>,
}

/// The host's settings as the input menu shows them: private mode, the
/// history's suggestions, and whether `direct.apps` was read (into
/// [`Core::direct_apps`]); `None` where the host did not say.
#[derive(Clone, Copy, Debug)]
struct MenuKnown {
    private: Option<bool>,
    history: Option<bool>,
    listed: bool,
}

impl Core {
    /// A core that reaches the host through `engine`. Does no I/O. It
    /// starts in Japanese input, as the client's mode says otherwise at
    /// [`Core::activate`].
    pub fn new(engine: HostEngine) -> Core {
        Core {
            machine: Machine::on(System::MacOs, true),
            engine,
            keys: UserKeys::on(System::MacOs),
            polling_until: None,
            connecting_until: None,
            reconverting: None,
            secure: false,
            app: None,
            direct_apps: Vec::new(),
            direct: false,
            menu_known: None,
        }
    }

    /// What may be done in the client: while secure input is on, as in a
    /// password field on Windows, and in an application the user chose
    /// direct input for (このアプリでは直接入力), nothing is composed, no
    /// key is eaten and nothing is sent to the host.
    fn policy(&self) -> Policy {
        if self.secure || self.direct {
            Policy::Disabled
        } else {
            Policy::Normal
        }
    }

    /// Whether the application typed into is one of `direct.apps`.
    fn listed(&self) -> bool {
        self.app
            .as_deref()
            .is_some_and(|app| menu::listed(&self.direct_apps, app))
    }

    /// The machine, for tests and diagnostics.
    pub fn machine(&self) -> &Machine {
        &self.machine
    }

    /// The engine, for tests and diagnostics.
    pub fn engine_mut(&mut self) -> &mut HostEngine {
        &mut self.engine
    }

    /// A client became the one typed into (`activateServer`), in the input
    /// mode it is in (`None` if the Swift layer does not know it), with
    /// secure input on (`secure`: a password field, or a program that asks
    /// for it, such as a terminal at a password prompt) or off, in the
    /// application whose bundle identifier is `app` (what it says it is).
    /// While secure input is on, and in an application of `direct.apps`,
    /// nothing is composed and nothing is sent to the host
    /// ([`Policy::Disabled`]).
    ///
    /// `again`: it is the client typed into already, which macOS can
    /// activate a second time without having left it. What is composed in
    /// it goes on, unless secure input came on. For another client, any
    /// composition of the one before should have been finished with
    /// [`Core::finish`]; one that was not is dropped, never shown in or
    /// committed into this one.
    pub fn activate(
        &mut self,
        again: bool,
        mode: Option<&str>,
        secure: bool,
        app: Option<&str>,
        now: Instant,
    ) -> Reply {
        if again && !secure && !self.secure && self.machine.phase() != Phase::Idle {
            let mut out = Outcome::default();
            if let Some(chosen) = mode.and_then(modes::parse) {
                merge(&mut out, self.machine.choose_mode(chosen, &mut self.engine));
            }
            return self.reply(out, now);
        }
        self.secure = secure;
        self.app = app
            .filter(|app| menu::is_bundle_id(app))
            .map(str::to_string);
        self.direct = self.listed();
        let mut out = self.machine.enter(self.policy(), &mut self.engine);
        if let Some(chosen) = mode.and_then(modes::parse) {
            merge(&mut out, self.machine.choose_mode(chosen, &mut self.engine));
        }
        if !secure {
            self.refresh_keys(now);
            // The list may have changed since it was last read.
            if self.listed() != self.direct {
                self.direct = !self.direct;
                merge(
                    &mut out,
                    self.machine.enter(self.policy(), &mut self.engine),
                );
            }
        }
        self.reply(out, now)
    }

    /// The client stops being typed into (`deactivateServer`), or asks for
    /// the composition to be committed (`commitComposition`): what is shown
    /// is committed, as Enter would.
    pub fn finish(&mut self, now: Instant) -> Reply {
        let out = self.machine.finish(&mut self.engine);
        self.reply(out, now)
    }

    /// The client ended the composition on its own: the text that was
    /// marked stays as it is, and is forgotten here.
    pub fn terminated(&mut self, now: Instant) -> Reply {
        let mut out = self.machine.composition_terminated(&mut self.engine);
        out.changed = true;
        self.reply(out, now)
    }

    /// A key was pressed ([`keys::translate`] says what it is for), with
    /// secure input on (`secure`) or off. Secure input can come on or go
    /// off while the client is typed into (a terminal's password prompt):
    /// a change counts as a new activation, and a composition under way
    /// when it comes on is dropped, not committed.
    pub fn key(
        &mut self,
        code: u16,
        modifiers: u64,
        chars: &str,
        keyboard: Keyboard,
        secure: bool,
        now: Instant,
    ) -> Reply {
        let mut entered = Outcome::default();
        if secure != self.secure {
            self.secure = secure;
            entered = self.machine.enter(self.policy(), &mut self.engine);
        }
        let mut out = self.key_outcome(code, modifiers, chars, keyboard);
        merge(&mut out, entered);
        self.reply(out, now)
    }

    fn key_outcome(
        &mut self,
        code: u16,
        modifiers: u64,
        chars: &str,
        keyboard: Keyboard,
    ) -> Outcome {
        let wants_kana = self.machine.wants_kana();
        let event = match keys::translate(code, modifiers, chars, keyboard, wants_kana) {
            Translated::Key(event) => event,
            Translated::Shortcut => {
                // The application's shortcut, after the composition.
                let mut out = self.machine.finish(&mut self.engine);
                out.eaten = false;
                return out;
            }
            Translated::Other => return Outcome::default(),
        };
        if !self.machine.would_eat(&event) {
            self.machine.key_passed(&event, &mut self.engine);
            return Outcome::default();
        }
        self.machine.key_down(&event, &mut self.engine)
    }

    /// Once the client has had the key: what a key's release does on
    /// Windows (InputMethodKit reports no releases). The machine asks for
    /// an engine again if it had none, and the user's key table is asked
    /// for, at most once a second; neither while secure input is on nor in
    /// an application of `direct.apps`. If the application has become one
    /// of them (the command-line tool can change the list), what is shown
    /// is committed and nothing more is composed.
    pub fn after_key(&mut self, now: Instant) -> Reply {
        self.machine.key_up(&mut self.engine);
        let mut out = Outcome::default();
        if !self.secure && !self.direct && self.refresh_keys(now) {
            out.mode_changed = true;
        }
        if !self.direct && self.listed() {
            merge(&mut out, self.go_direct(true));
        }
        self.reply(out, now)
    }

    /// Starts or ends direct input in the application typed into: what is
    /// shown is committed first.
    fn go_direct(&mut self, on: bool) -> Outcome {
        let mut out = self.machine.finish(&mut self.engine);
        self.direct = on;
        merge(
            &mut out,
            self.machine.enter(self.policy(), &mut self.engine),
        );
        out.changed = true;
        out
    }

    /// The input method's items of the input menu, as they stand: the
    /// host's settings, read again if they were last read a second ago or
    /// more, or if an item was chosen since, so that a change made elsewhere
    /// (the settings app, the command-line tool) shows. `app`: the bundle
    /// identifier of the application in front, as it says.
    pub fn menu(&mut self, app: Option<&str>, now: Instant) -> Vec<Entry> {
        let app = app.filter(|app| menu::is_bundle_id(app));
        let known = match self.menu_known {
            Some((at, known)) if now.saturating_duration_since(at) < MENU_ASK_AGAIN_AFTER => known,
            _ => {
                let known = self.ask_for_menu(now);
                self.menu_known = Some((now, known));
                known
            }
        };
        let connected = self.engine.link().state() == LinkState::Connected;
        let direct = app
            .filter(|_| known.listed)
            .map(|app| menu::listed(&self.direct_apps, app));
        menu::entries(menu::State {
            private: known.private,
            history: known.history,
            direct,
            connected,
        })
    }

    /// The host's settings the input menu shows.
    fn ask_for_menu(&mut self, now: Instant) -> MenuKnown {
        let link = self.engine.link_mut();
        let private = link
            .with(now, |client| client.setting(PRIVATE))
            .ok()
            .map(|setting| setting.value == "on");
        let history = link
            .with(now, |client| client.setting(SUGGEST_HISTORY))
            .ok()
            .map(|setting| setting.value != "off");
        let listed = match link.with(now, |client| client.setting(DIRECT_APPS)) {
            Ok(setting) => {
                self.direct_apps = menu::apps(&setting.value);
                true
            }
            Err(_) => false,
        };
        MenuKnown {
            private,
            history,
            listed,
        }
    }

    /// The user chose the item called `id` in the input menu (one that
    /// asks first has been answered yes), in the application whose bundle
    /// identifier is `app`. The reply says what to tell the user, if
    /// anything; a change of direct input in the application typed into
    /// applies at once.
    pub fn menu_choose(&mut self, id: &str, app: Option<&str>, now: Instant) -> Reply {
        let app = app.filter(|app| menu::is_bundle_id(app));
        let mut out = Outcome::default();
        let said = match Item::parse(id) {
            Some(Item::Private) => self.flip(PRIVATE, "on", now).err(),
            Some(Item::Presenting) => self.flip(SUGGEST_HISTORY, "off", now).err(),
            Some(Item::Direct) => match app {
                Some(app) => match self.flip_direct(app, now) {
                    Ok(Some(more)) => {
                        out = more;
                        None
                    }
                    Ok(None) => None,
                    Err(said) => Some(said),
                },
                None => None,
            },
            Some(Item::ClearHistory) => Some(
                match self
                    .engine
                    .link_mut()
                    .with(now, |client| client.clear_history())
                {
                    Ok(()) => menu::HISTORY_CLEARED,
                    Err(error) => menu::failure(&error),
                },
            ),
            Some(Item::ClearLearning) => Some(
                match self
                    .engine
                    .link_mut()
                    .with(now, |client| client.clear_learning())
                {
                    Ok(()) => menu::LEARNING_CLEARED,
                    Err(error) => menu::failure(&error),
                },
            ),
            Some(Item::OpenSettings) | None => None,
        };
        // The menu shows the host's settings as they are now, the next
        // time it opens.
        self.menu_known = None;
        let mut reply = self.reply(out, now);
        reply.said = said;
        reply
    }

    /// Sets `name` to `marked` if it is not, and to the other of on and
    /// off if it is: the item with the check mark when the setting is
    /// `marked`.
    fn flip(&mut self, name: &str, marked: &str, now: Instant) -> Result<(), &'static str> {
        let link = self.engine.link_mut();
        let now_marked = link
            .with(now, |client| client.setting(name))
            .map_err(|error| menu::failure(&error))?
            .value
            == marked;
        let other = if marked == "on" { "off" } else { "on" };
        let value = if now_marked { other } else { marked };
        link.with(now, |client| client.set_setting(name, value))
            .map_err(|error| menu::failure(&error))
    }

    /// Puts `app` in `direct.apps` if it is not, and takes it out if it
    /// is. If it is the application typed into, the change applies at
    /// once: the outcome of that.
    fn flip_direct(&mut self, app: &str, now: Instant) -> Result<Option<Outcome>, &'static str> {
        let link = self.engine.link_mut();
        let current = link
            .with(now, |client| client.setting(DIRECT_APPS))
            .map_err(|error| menu::failure(&error))?;
        let apps = menu::apps(&current.value);
        let on = !menu::listed(&apps, app);
        let Some((changed, value)) = menu::with_app(&apps, app, on) else {
            return Err(menu::TOO_MANY_APPS);
        };
        match link.with(now, |client| client.set_setting(DIRECT_APPS, &value)) {
            Ok(()) => {}
            Err(ClientError::Host(ErrorCode::InvalidSetting)) => return Err(menu::TOO_MANY_APPS),
            Err(error) => return Err(menu::failure(&error)),
        }
        self.direct_apps = changed;
        if self.listed() != self.direct {
            return Ok(Some(self.go_direct(!self.direct)));
        }
        Ok(None)
    }

    /// The poll the last reply asked for.
    pub fn poll(&mut self, now: Instant) -> Reply {
        if self.polling_until.is_none() && self.connecting_until.is_some() {
            return self.look_for_host(now);
        }
        let expired = self.polling_until.is_none_or(|until| now >= until);
        if expired || !self.machine.wants_poll() {
            self.polling_until = None;
            return self.reply_without_polling(Outcome::default());
        }
        let out = self.machine.poll(&mut self.engine);
        self.reply(out, now)
    }

    /// A click on entry `index` of the candidate window's page, or of the
    /// suggestions.
    pub fn choose(&mut self, index: usize, now: Instant) -> Reply {
        let out = self.machine.choose(index, &mut self.engine);
        self.reply(out, now)
    }

    /// The user chose an input mode in the menu bar (`setValue:forTag:`).
    pub fn select_mode(&mut self, mode: &str, now: Instant) -> Reply {
        let Some(chosen) = modes::parse(mode) else {
            return self.reply(Outcome::default(), now);
        };
        let out = self.machine.choose_mode(chosen, &mut self.engine);
        self.reply(out, now)
    }

    /// The text around the selection, as the client has it, after a reply
    /// asked for a reconversion: `text`, with the selection from `start` to
    /// `end` (UTF-16 offsets in `text`).
    pub fn reconvert(&mut self, text: &str, start: usize, end: usize, now: Instant) -> Reply {
        let units: Vec<u16> = text.encode_utf16().collect();
        let Some(surrounding) = Surrounding::from_utf16(&units, start, end) else {
            return self.reply(Outcome::default(), now);
        };
        let out = self.machine.reconvert(&surrounding, &mut self.engine);
        self.reconverting = Some(surrounding);
        self.reply(out, now)
    }

    /// A poll with nothing composed, while a host is on its way: the
    /// connection is looked after as after a key's release, which takes
    /// the service's answer if it has come.
    fn look_for_host(&mut self, now: Instant) -> Reply {
        let expired = self.connecting_until.is_none_or(|until| now >= until);
        if expired || !self.awaits_host(now) {
            self.connecting_until = None;
            return self.reply_without_polling(Outcome::default());
        }
        self.machine.key_up(&mut self.engine);
        self.reply(Outcome::default(), now)
    }

    /// How it stands with the host at `now`. Does no I/O.
    pub fn host(&self, now: Instant) -> HostState {
        let link = self.engine.link();
        match link.state() {
            LinkState::Connected => HostState::Connected,
            LinkState::Blocked => HostState::Refused,
            LinkState::Connecting if link.host_starting(now) => HostState::OnItsWay,
            LinkState::Connecting => HostState::NotReached,
        }
    }

    /// Whether the input method waits for a host that is on its way and
    /// not connected yet, where it would ask for one: Japanese input on,
    /// secure input off, an application that is not one of `direct.apps`.
    fn awaits_host(&self, now: Instant) -> bool {
        let link = self.engine.link();
        !self.secure
            && !self.direct
            && self.machine.is_open()
            && link.state() != LinkState::Connected
            && link.host_starting(now)
    }

    /// Asks the host for the user's keys if it is time, and uses them;
    /// whether kana input was switched. When the settings have changed,
    /// `direct.apps` is read again too.
    fn refresh_keys(&mut self, now: Instant) -> bool {
        let Some(chosen) = self.keys.refresh(&mut self.engine, now) else {
            return false;
        };
        self.machine.set_keymap(chosen.keymap);
        let switched = self.machine.set_kana_input(chosen.kana_input);
        self.machine
            .settings_changed(chosen.generation, &mut self.engine);
        match self
            .engine
            .link_mut()
            .with(now, |client| client.setting(DIRECT_APPS))
        {
            Ok(setting) => self.direct_apps = menu::apps(&setting.value),
            // A host older than the list: there is none.
            Err(ClientError::Host(ErrorCode::Unsupported)) => self.direct_apps.clear(),
            Err(_) => {}
        }
        switched
    }

    /// What an outcome means for the client, with the polling it needs.
    fn reply(&mut self, out: Outcome, now: Instant) -> Reply {
        if self.machine.wants_poll() {
            let waits = self.machine.waits_for_engine();
            match self.polling_until {
                None => {
                    self.polling_until = Some(now + if waits { WAIT_FOR_HOST } else { POLL_FOR });
                }
                Some(_) if self.machine.is_live() => self.polling_until = Some(now + POLL_FOR),
                Some(until) if waits && until < now + POLL_FOR => {
                    self.polling_until = Some(now + WAIT_FOR_HOST);
                }
                Some(_) => {}
            }
        } else {
            self.polling_until = None;
        }
        if self.polling_until.is_none() && self.awaits_host(now) {
            self.connecting_until.get_or_insert(now + WAIT_FOR_HOST);
        } else {
            self.connecting_until = None;
        }
        let mut reply = self.reply_without_polling(out);
        if self.polling_until.is_some() {
            reply.poll = Some(POLL_INTERVAL_MS);
        } else if self.connecting_until.is_some() {
            reply.poll = Some(CONNECT_POLL_MS);
        }
        reply
    }

    fn reply_without_polling(&mut self, out: Outcome) -> Reply {
        let replace = match (out.reconverted.clone(), self.reconverting.take()) {
            (Some(chars), Some(surrounding)) => surrounding.utf16_range(chars),
            _ => None,
        };
        let changed = out.changed || out.commit.is_some() || out.retract.is_some();
        Reply {
            eaten: out.eaten,
            commit: out.commit,
            changed: changed || replace.is_some(),
            marked: self.machine.preedit().map(|preedit| Marked::of(&preedit)),
            candidates: self.machine.candidates(),
            suggestions: self.machine.suggestions(),
            mode: modes::id(self.machine.is_open(), self.machine.input_mode()),
            poll: None,
            retract: out.retract,
            reconvert: out.reconvert.map(|reach| match reach {
                Reach::Selection => "selection",
                Reach::SelectionOrCaret => "caret",
            }),
            replace,
            direct: self.direct,
            said: None,
        }
    }
}

/// Adds what `more` did to `out`.
fn merge(out: &mut Outcome, more: Outcome) {
    out.changed |= more.changed;
    out.mode_changed |= more.mode_changed;
    out.kana_input_changed |= more.kana_input_changed;
    match (&mut out.commit, more.commit) {
        (Some(text), Some(later)) => text.push_str(&later),
        (commit @ None, later) => *commit = later,
        (Some(_), None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commits_add_up() {
        let mut out = Outcome {
            commit: Some("あ".to_string()),
            ..Outcome::default()
        };
        merge(
            &mut out,
            Outcome {
                commit: Some("い".to_string()),
                changed: true,
                ..Outcome::default()
            },
        );
        assert_eq!(out.commit.as_deref(), Some("あい"));
        assert!(out.changed);
    }
}
