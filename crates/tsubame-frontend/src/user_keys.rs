//! The user's keys, as the engine host keeps them: the key table and
//! whether keys type romaji or kana.
//!
//! The user chooses a preset and may lay a table of their own over it
//! (`keys.preset` and `keys.table`, [`tsubame_ipc::settings`]), and
//! chooses romaji or kana input (`input.method`); the settings program and
//! the command-line tool change them in the host. A frontend asks for them
//! with [`UserKeys::refresh`] at moments when a round trip to the host is
//! not felt: when the focus moves, and after a key is released; at most
//! once a second on a connection, and with one short request when nothing
//! has changed. Nothing here is on the path of a key press.
//!
//! The table comes from a file the user can edit, so it is untrusted: it
//! is read by [`Keymap::overlaid`], whose bounds hold for any text.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tsubame_ipc::client::{ClientError, LinkState};
use tsubame_ipc::proto::ErrorCode;
use tsubame_ipc::settings::{INPUT_METHOD, KEYS_PRESET, KEYS_TABLE};

use crate::engine::HostEngine;
use crate::keymap::{Keymap, Preset, System};

/// Shortest time between two questions about the user's keys on one
/// connection. Moving the focus back and forth quickly, or typing, asks
/// once.
pub const ASK_AGAIN_AFTER: Duration = Duration::from_secs(1);

/// What the frontend knows about the user's keys.
#[derive(Debug)]
pub struct UserKeys {
    /// Whose keyboard the keys are on.
    system: System,
    /// The connection and the settings' generation the keys in use were
    /// made from.
    seen: Option<(u64, u32)>,
    /// When the host was last asked, and on which connection.
    asked: Option<(u64, Instant)>,
    /// How often the host was asked.
    questions: u64,
}

/// What the user's settings make of the keys.
#[derive(Debug, Clone)]
pub struct Chosen {
    /// The key table: the preset with the user's own lines laid over it.
    pub keymap: Arc<Keymap>,
    /// Keys type the kana printed on them (true) or romaji.
    pub kana_input: bool,
    /// The generation of the user's settings they were read at; 0 from a
    /// host without settings. Any setting moves it, so this is also how a
    /// frontend learns that the others may have changed
    /// ([`Machine::settings_changed`](crate::Machine::settings_changed)).
    pub generation: u32,
}

impl Chosen {
    /// The defaults on `system`.
    fn default_on(system: System) -> Chosen {
        Chosen {
            keymap: Preset::default().keymap_on(system),
            kana_input: false,
            generation: 0,
        }
    }
}

impl Default for UserKeys {
    fn default() -> UserKeys {
        UserKeys::on(System::THIS)
    }
}

impl UserKeys {
    /// Nothing known yet: the machine uses the defaults until the host is
    /// asked.
    pub fn new() -> UserKeys {
        UserKeys::default()
    }

    /// [`UserKeys::new`], for a keyboard of `system`.
    pub fn on(system: System) -> UserKeys {
        UserKeys {
            system,
            seen: None,
            asked: None,
            questions: 0,
        }
    }

    /// How often [`UserKeys::refresh`] has asked the host, for timing the
    /// questions and not the moments it let pass.
    pub fn questions(&self) -> u64 {
        self.questions
    }

    /// Asks the host for the user's keys if it is time, and returns them
    /// when the settings changed since the ones made last (any setting:
    /// the keys may then be the same). Never connects. Asks at
    /// most once in [`ASK_AGAIN_AFTER`] on a connection: one request, with
    /// the link's deadline, when nothing has changed; three when something
    /// has.
    ///
    /// A host without settings (protocol 4 or older) means the defaults;
    /// one that does not know `input.method` (older than this frontend) or
    /// does not tell it, romaji input with the key table it does tell. A
    /// failed request changes nothing; the next moment asks again.
    pub fn refresh(&mut self, engine: &mut HostEngine, now: Instant) -> Option<Chosen> {
        let link = engine.link_mut();
        if link.state() != LinkState::Connected {
            return None;
        }
        let connection = link.generation();
        if self.asked.is_some_and(|(on, at)| {
            on == connection && now.saturating_duration_since(at) < ASK_AGAIN_AFTER
        }) {
            return None;
        }
        self.asked = Some((connection, now));
        self.questions += 1;
        let known = self.seen.is_some_and(|(seen, _)| seen == connection);

        if link.client()?.protocol_version() < 5 {
            if known {
                return None;
            }
            self.seen = Some((connection, 0));
            return Some(Chosen::default_on(self.system));
        }
        let preset = link.with(now, |client| client.setting(KEYS_PRESET)).ok()?;
        if self.seen == Some((connection, preset.generation)) {
            return None;
        }
        let table = link.with(now, |client| client.setting(KEYS_TABLE)).ok()?;
        let method = match link.with(now, |client| client.setting(INPUT_METHOD)) {
            Ok(method) => Some(method),
            Err(ClientError::Host(ErrorCode::Unsupported | ErrorCode::NotPermitted)) => None,
            Err(_) => return None,
        };
        let generations_agree = table.generation == preset.generation
            && method
                .as_ref()
                .is_none_or(|method| method.generation == preset.generation);
        if !generations_agree {
            // Changed between the answers: the next moment asks again.
            self.asked = None;
            return None;
        }
        self.seen = Some((connection, preset.generation));
        let base = Preset::parse(&preset.value)
            .unwrap_or_default()
            .keymap_on(self.system);
        let keymap = if table.value.is_empty() {
            base
        } else {
            Arc::new(base.overlaid(&table.value).0)
        };
        Some(Chosen {
            keymap,
            kana_input: method.is_some_and(|method| method.value == "kana"),
            generation: preset.generation,
        })
    }
}
