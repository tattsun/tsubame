//! Private mode as a frontend shows and switches it.
//!
//! The host has private mode (`private` in [`tsubame_ipc::settings`]) and
//! keeps it while the user is signed in; a frontend shows it, and must
//! never go on showing it, or stop, without a word. So this remembers what
//! the host said last, and notices when another host says otherwise:
//!
//! * the host found that private mode ended with the sign-in: the user is
//!   told in a note under the next list, once ([`PrivateMode::wants_note`]);
//! * private mode was on with the host before and is off with this one,
//!   which has no record of it: it was lost, although the user is still
//!   signed in. That is told to the host, which has every application show
//!   it, and shown until the user has seen it ([`Shown::Ended`]).
//!
//! A frontend asks at the moments it asks for the user's keys
//! ([`crate::user_keys`]), and only if the settings may have changed: it
//! calls [`PrivateMode::settings_changed`], then [`PrivateMode::refresh`].

use std::time::Instant;

use tsubame_ipc::client::{ClientError, LinkState};
use tsubame_ipc::proto::ErrorCode;
use tsubame_ipc::settings::{Ended, PRIVATE, PRIVATE_ENDED};

use crate::engine::HostEngine;

/// What the frontend's indicator shows of private mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shown {
    /// Nothing: it is off.
    #[default]
    Off,
    /// It is on.
    On,
    /// It ended although the user is still signed in, which the user has
    /// not seen yet.
    Ended,
}

/// What the frontend knows of private mode.
#[derive(Debug, Default)]
pub struct PrivateMode {
    on: bool,
    /// How it ended, as the host says.
    ended: Ended,
    /// How it ended, as only this frontend knows: the host keeps no record.
    ended_here: Ended,
    /// The connection on which `on` was heard.
    heard_on: Option<u64>,
    /// The settings may have changed since the host was asked.
    stale: bool,
}

impl PrivateMode {
    /// Nothing heard yet: shown as off.
    pub fn new() -> PrivateMode {
        PrivateMode::default()
    }

    /// Whether private mode is on, as far as the frontend knows.
    pub fn is_on(&self) -> bool {
        self.on
    }

    fn ended(&self) -> Ended {
        match self.ended {
            Ended::No => self.ended_here,
            ended => ended,
        }
    }

    /// What the indicator shows.
    pub fn shown(&self) -> Shown {
        match self.ended() {
            _ if self.on => Shown::On,
            Ended::Lost { .. } => Shown::Ended,
            Ended::No | Ended::SignedOut { .. } => Shown::Off,
        }
    }

    /// Whether the next list is to have the note that private mode ended.
    pub fn wants_note(&self) -> bool {
        !self.on && self.ended().wants_note()
    }

    /// The settings may have changed, or the host is another one:
    /// [`PrivateMode::refresh`] asks again.
    pub fn settings_changed(&mut self) {
        self.stale = true;
    }

    /// Asks the host, if there is a reason to
    /// ([`PrivateMode::settings_changed`]) and a connection. Never
    /// connects. A request that fails changes nothing: the next moment asks
    /// again.
    pub fn refresh(&mut self, engine: &mut HostEngine, now: Instant) {
        let link = engine.link_mut();
        if !self.stale || link.state() != LinkState::Connected {
            return;
        }
        let connection = link.generation();
        let Some((on, ended)) = ask(engine, now) else {
            return;
        };
        self.ended = ended;
        let lost = self.on
            && !on
            && self.heard_on != Some(connection)
            && !matches!(ended, Ended::Lost { .. });
        if lost {
            // The host may know better: the user switched it off in
            // another application. Then this changes nothing there.
            let told = Ended::Lost { noted: false };
            match engine
                .link_mut()
                .with(now, |client| client.set_setting(PRIVATE_ENDED, told.word()))
            {
                Ok(()) => match ask(engine, now) {
                    Some((false, ended)) => self.ended = ended,
                    // Switched on meanwhile, or no answer: asked again.
                    _ => return,
                },
                // A host that keeps nothing, or knows no such setting.
                Err(ClientError::Host(_)) => self.ended_here = told,
                Err(_) => return,
            }
        }
        if on {
            self.ended_here = Ended::No;
        }
        self.on = on;
        self.heard_on = Some(connection);
        self.stale = false;
    }

    /// Switches private mode on or off, for every application. False if
    /// the host did not take it: then nothing is changed here, and the host
    /// is asked again.
    pub fn switch(&mut self, engine: &mut HostEngine, now: Instant, on: bool) -> bool {
        let word = if on { "on" } else { "off" };
        let link = engine.link_mut();
        let done = link
            .with(now, |client| client.set_setting(PRIVATE, word))
            .is_ok();
        if done {
            *self = PrivateMode {
                on,
                heard_on: Some(link.generation()),
                ..PrivateMode::default()
            };
        } else {
            self.stale = true;
        }
        done
    }

    /// A list has shown the note.
    pub fn noted(&mut self, engine: &mut HostEngine, now: Instant) {
        self.tell(engine, now, Ended::noted);
    }

    /// The user has seen that private mode was lost: they opened the menu,
    /// which shows it as off.
    pub fn seen(&mut self, engine: &mut HostEngine, now: Instant) {
        if self.shown() == Shown::Ended {
            self.tell(engine, now, |_| Ended::No);
        }
    }

    /// Takes how it ended forward, here and in the host. If the host does
    /// not hear it, it says the same again.
    fn tell(&mut self, engine: &mut HostEngine, now: Instant, next: fn(Ended) -> Ended) {
        self.ended_here = next(self.ended_here);
        let ended = next(self.ended);
        if ended != self.ended {
            self.ended = ended;
            let _ = engine.link_mut().with(now, |client| {
                client.set_setting(PRIVATE_ENDED, ended.word())
            });
        }
    }
}

/// Whether private mode is on in the host, and how it ended; `None` if the
/// host did not say, or both answers are not of the same moment.
fn ask(engine: &mut HostEngine, now: Instant) -> Option<(bool, Ended)> {
    let mut setting = |name: &str| {
        match engine.link_mut().with(now, |client| client.setting(name)) {
            Ok(setting) => Some(Some(setting)),
            // An older host, or a sandboxed connection.
            Err(ClientError::Host(ErrorCode::Unsupported | ErrorCode::NotPermitted)) => Some(None),
            Err(_) => None,
        }
    };
    let Some(on) = setting(PRIVATE)? else {
        return Some((false, Ended::No));
    };
    let ended = setting(PRIVATE_ENDED)?;
    if ended
        .as_ref()
        .is_some_and(|ended| ended.generation != on.generation)
    {
        return None;
    }
    let ended = ended.and_then(|ended| Ended::parse(&ended.value));
    Some((on.value == "on", ended.unwrap_or_default()))
}
