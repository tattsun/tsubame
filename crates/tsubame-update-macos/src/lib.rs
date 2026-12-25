//! The core of tsubame's macOS updater, `tsubame.app/Contents/MacOS/
//! tsubame-update` (docs/updater.md, "macOS"): the checks of
//! `tsubame-update` ([`tsubame_update::macos`]) behind a small C
//! interface for its Swift program (swift/), which fetches with
//! URLSession, opens the package in Installer and keeps the user's switch
//! and the last result in the preferences the settings app reads. This
//! crate holds no network code; the import check allows the program
//! URLSession and nothing else that reaches the network
//! (scripts/check-macho-imports.py).
//!
//! [`config`] is what the program is built with; `ffi` (macOS) is the C
//! interface (`include/tsubame_update.h`).

// The Mac's updater is tsubame-update's `macos` module, which is Unix only
// (tested on Linux too); on Windows this crate is empty.
#[cfg(unix)]
pub mod config;
#[cfg(target_os = "macos")]
mod ffi;
#[cfg(unix)]
pub mod stream;
