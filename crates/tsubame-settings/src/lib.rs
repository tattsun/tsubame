//! What tsubame's settings window, word registration window, dictionary
//! tool and import window show and do, without the windows.
//!
//! On Windows these are Win32 windows in a program of their own
//! (`tsubame-settings.exe`), started from the input indicator's menu. They
//! are a thin layer over this crate, which has no user interface and no
//! operating-system calls, so that it is tested on every platform, and so
//! that a different toolkit, or a frontend on another system, replaces
//! only that layer.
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
//!   method (Microsoft IME, Google Japanese Input).
//! * [`table`]: the user's romaji table and key table: reading one from a
//!   file and saying what it holds before it is used, writing one, and
//!   going back to the built-in one.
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
pub mod word;
