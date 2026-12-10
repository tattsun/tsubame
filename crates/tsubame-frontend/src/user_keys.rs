//! The user's key table, as the engine host keeps it.
//!
//! The user chooses a preset and may lay a table of their own over it
//! (`keys.preset` and `keys.table`, [`tsubame_ipc::settings`]); the
//! command-line tool changes them in the host. A frontend asks for them
//! with [`UserKeys::refresh`] at moments when a round trip to the host is
//! not felt: when the focus moves, and after a key is released when the
//! connection is new. Nothing here is on the path of a key press.
//!
//! The table comes from a file the user can edit, so it is untrusted: it
//! is read by [`Keymap::overlaid`], whose bounds hold for any text.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tsubame_ipc::client::LinkState;
use tsubame_ipc::settings::{KEYS_PRESET, KEYS_TABLE};

use crate::engine::HostEngine;
use crate::keymap::{Keymap, Preset};

/// Shortest time between two questions about the key table on one
/// connection. Moving the focus back and forth quickly asks once.
pub const ASK_AGAIN_AFTER: Duration = Duration::from_secs(1);

/// What the frontend knows about the user's key table.
#[derive(Debug, Default)]
pub struct UserKeys {
    /// The connection and the settings' generation the key map in use
    /// was made from.
    seen: Option<(u64, u32)>,
    /// When the host was last asked, and on which connection.
    asked: Option<(u64, Instant)>,
}

/// Why [`UserKeys::refresh`] asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// The focus moved: the user may have changed the table meanwhile.
    Focus,
    /// A key was released: only a connection that has not answered yet
    /// is asked.
    KeyUp,
}

impl UserKeys {
    /// Nothing known yet: the machine uses the default preset until the
    /// host is asked.
    pub fn new() -> UserKeys {
        UserKeys::default()
    }

    /// Asks the host for the user's key table if it is time, and returns
    /// the key map to use when it differs from the one made last. Never
    /// connects; at most three requests, each with the link's deadline.
    ///
    /// A host without settings (protocol 3 or older) means the default
    /// preset. A failed request changes nothing; the next moment asks
    /// again.
    pub fn refresh(
        &mut self,
        engine: &mut HostEngine,
        moment: Moment,
        now: Instant,
    ) -> Option<Arc<Keymap>> {
        let link = engine.link_mut();
        if link.state() != LinkState::Connected {
            return None;
        }
        let connection = link.generation();
        let known = self.seen.is_some_and(|(seen, _)| seen == connection);
        if known && moment == Moment::KeyUp {
            return None;
        }
        if self.asked.is_some_and(|(on, at)| {
            on == connection && now.saturating_duration_since(at) < ASK_AGAIN_AFTER
        }) {
            return None;
        }
        self.asked = Some((connection, now));

        if link.client()?.protocol_version() < 4 {
            if known {
                return None;
            }
            self.seen = Some((connection, 0));
            return Some(Preset::default().keymap());
        }
        let preset = link.with(now, |client| client.setting(KEYS_PRESET)).ok()?;
        if self.seen == Some((connection, preset.generation)) {
            return None;
        }
        let table = link.with(now, |client| client.setting(KEYS_TABLE)).ok()?;
        if table.generation != preset.generation {
            // Changed between the two answers: the next moment asks again.
            self.asked = None;
            return None;
        }
        self.seen = Some((connection, preset.generation));
        let base = Preset::parse(&preset.value).unwrap_or_default().keymap();
        if table.value.is_empty() {
            return Some(base);
        }
        Some(Arc::new(base.overlaid(&table.value).0))
    }
}
