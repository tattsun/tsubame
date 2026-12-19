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
//! (50 ms; a release's first answer in a process came 0.1 to 0.45 s after
//! the question, while both ends checked the other's Developer ID
//! signature). The answer is kept for the next attempt, and the host closes
//! a connection that has not greeted it within two seconds. So while a
//! host is on its way and there is no connection, with nothing composed,
//! the core asks to be polled ([`CONNECT_POLL_MS`]), and takes the answer
//! when it comes rather than at the next key, which may be long after.

use std::time::{Duration, Instant};

use tsubame_frontend::user_keys::UserKeys;
use tsubame_frontend::{HostEngine, Machine, Outcome, Policy, Reach, Surrounding};
use tsubame_ipc::client::LinkState;

use crate::keys::{self, Keyboard, Translated};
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
}

/// What may be done while secure input is on (`secure`) or off: while it
/// is on, as in a password field on Windows, nothing is composed, no key
/// is eaten and nothing is sent to the host.
fn policy(secure: bool) -> Policy {
    if secure {
        Policy::Disabled
    } else {
        Policy::Normal
    }
}

impl Core {
    /// A core that reaches the host through `engine`. Does no I/O. It
    /// starts in Japanese input, as the client's mode says otherwise at
    /// [`Core::activate`].
    pub fn new(engine: HostEngine) -> Core {
        Core {
            machine: Machine::new(true),
            engine,
            keys: UserKeys::new(),
            polling_until: None,
            connecting_until: None,
            reconverting: None,
            secure: false,
        }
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
    /// for it, such as a terminal at a password prompt) or off. While it
    /// is on, nothing is composed and nothing is sent to the host
    /// ([`Policy::Disabled`]). Any composition of the previous client
    /// should have been finished with [`Core::finish`].
    pub fn activate(&mut self, mode: Option<&str>, secure: bool, now: Instant) -> Reply {
        self.secure = secure;
        let mut out = self.machine.enter(policy(secure), &mut self.engine);
        if let Some(chosen) = mode.and_then(modes::parse) {
            merge(&mut out, self.machine.choose_mode(chosen, &mut self.engine));
        }
        if !secure {
            self.refresh_keys(now);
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
            entered = self.machine.enter(policy(secure), &mut self.engine);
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
    /// for, at most once a second; neither while secure input is on.
    pub fn after_key(&mut self, now: Instant) -> Reply {
        self.machine.key_up(&mut self.engine);
        let mut out = Outcome::default();
        if !self.secure && self.refresh_keys(now) {
            out.mode_changed = true;
        }
        self.reply(out, now)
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

    /// Whether the input method waits for a host that is on its way and
    /// not connected yet, where it would ask for one: Japanese input on,
    /// secure input off.
    fn awaits_host(&self, now: Instant) -> bool {
        let link = self.engine.link();
        !self.secure
            && self.machine.is_open()
            && link.state() != LinkState::Connected
            && link.host_starting(now)
    }

    /// Asks the host for the user's keys if it is time, and uses them;
    /// whether kana input was switched.
    fn refresh_keys(&mut self, now: Instant) -> bool {
        let Some(chosen) = self.keys.refresh(&mut self.engine, now) else {
            return false;
        };
        self.machine.set_keymap(chosen.keymap);
        let switched = self.machine.set_kana_input(chosen.kana_input);
        self.machine
            .settings_changed(chosen.generation, &mut self.engine);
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
