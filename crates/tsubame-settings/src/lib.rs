//! What tsubame's settings window, word registration window, dictionary
//! tool and import window show and do, without the windows.
//!
//! On Windows these are Win32 windows in a program of their own
//! (`tsubame-settings.exe`), started from the input indicator's menu; on
//! macOS, an app (`crates/tsubame-settings-macos`). Both are a thin layer
//! over this crate, which has no user interface and no operating-system
//! calls, so that it is tested on every platform.
//!
//! * [`host`]: the requests to the engine host. Everything is read and
//!   changed through it, as the command-line tool does; nothing here
//!   touches the host's files.
//! * [`settings`]: the settings there are and what they do.
//! * [`word`]: the word registration form.
//! * [`dictionary`]: the dictionary tool's list and its operations.
//! * [`learned`]: the lists of what was learned and kept, read and
//!   forgotten from one pair at a time.
//! * [`import`]: bringing over a dictionary exported by another input
//!   method (Microsoft IME, Google Japanese Input, macOS's).
//! * [`table`]: the user's romaji table and key table: reading one from a
//!   file and saying what it holds before it is used, writing one, and
//!   going back to the built-in one.
//! * [`updating`]: what the 更新 page shows of a run of the Windows
//!   updater, from the file the updater writes.
//! * [`text`]: every text shown, in one place.
//!
//! The user dictionary and the lists of what was learned are the user's
//! typing: no type here prints their contents under `Debug`, and nothing
//! is logged.
#![forbid(unsafe_code)]

pub mod dictionary;
pub mod host;
pub mod import;
pub mod learned;
pub mod settings;
pub mod table;
pub mod text;
pub mod updating;
pub mod word;
