//! The platform-independent half of a tsubame frontend.
//!
//! A frontend is the part of tsubame that lives inside an application. On
//! Windows that is a text service DLL loaded into every process the user
//! types in, where a bug can freeze or crash somebody else's program and
//! where nothing can be tested without a Windows desktop. So the frontend
//! is split in two:
//!
//! * this crate decides **what a key does and what is displayed**: the
//!   composition state machine ([`machine`]), the keys it understands
//!   ([`key`]) and what they do ([`keymap`]), the input modes ([`mode`]),
//!   what it shows ([`view`]) and how it talks to the engine host
//!   ([`engine`]), whose version it compares with its own ([`version`]). It is pure, safe Rust with no operating-system calls,
//!   and its tests type through a real engine host on any platform;
//! * the platform layer (`tsubame-tsf` on Windows) only translates: key
//!   messages into [`key::KeyEvent`]s, [`machine::Outcome`]s into edits of
//!   the application's document, [`view::CandidatePage`]s and
//!   [`view::SuggestionList`]s into windows.
//!
//! Nothing here logs, and every type that holds typed or converted text
//! prints its size, not its contents, under `Debug`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod engine;
pub mod kana;
pub mod kana_input;
pub mod key;
pub mod keymap;
pub mod machine;
pub mod mode;
pub mod user_keys;
pub mod version;
pub mod view;

pub use engine::{Engine, EngineError, Failure, HostEngine};
pub use key::{Key, KeyEvent, RawKey, translate};
pub use keymap::{Action, Keymap, Preset, Stage};
pub use machine::{Machine, Missed, Outcome, Phase, Policy, Reach, Stats, Surrounding};
pub use mode::InputMode;
pub use view::{CandidatePage, Preedit, Span, SpanStyle, SuggestionList, WholeList};
