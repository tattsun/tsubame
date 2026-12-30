//! The platform-independent half of a tsubame frontend.
//!
//! A frontend is the part of tsubame that receives the user's keys and
//! edits the application's document. On Windows it is a text service DLL
//! loaded into every process the user types in, where a bug can freeze or
//! crash somebody else's program and where nothing can be tested without a
//! Windows desktop. So the frontend is split in two:
//!
//! * this crate decides **what a key does and what is displayed**: the
//!   composition state machine ([`machine`]), the keys it understands
//!   ([`key`]) and what they do ([`keymap`]), the input modes ([`mode`]),
//!   what it shows ([`view`]) and how it talks to the engine host
//!   ([`engine`]), whose version it compares with its own ([`version`]).
//!   It is safe Rust without operating-system calls of its own, and its
//!   tests type through a real engine host on any platform;
//! * the platform layer (`tsubame-tsf` on Windows, `tsubame-imk` on macOS)
//!   only translates: key messages into [`key::KeyEvent`]s,
//!   [`machine::Outcome`]s into edits of the application's document,
//!   [`view::CandidatePage`]s and [`view::SuggestionList`]s into windows.
//!
//! Nothing here logs. The types that hold the text of a composition or of
//! a candidate print its size, not its contents, under `Debug`; a single
//! [`key::KeyEvent`] prints its key.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod engine;
pub mod hints;
pub mod kana;
pub mod kana_input;
pub mod key;
pub mod keymap;
pub mod machine;
pub mod mode;
pub mod private;
pub mod user_keys;
pub mod version;
pub mod view;

pub use engine::{Engine, EngineError, Failure, HostEngine};
pub use hints::Hints;
pub use key::{Key, KeyEvent, RawKey, translate};
pub use keymap::{Action, Keymap, Preset, Stage, System};
pub use machine::{Machine, Missed, Outcome, Phase, Policy, Reach, Stats, Surrounding};
pub use mode::InputMode;
pub use view::{CandidatePage, Preedit, Span, SpanStyle, SuggestionList, WholeList};
