//! The tsubame text service for Windows.
//!
//! This is the DLL (`tsubame_tsf.dll`) that the Text Services Framework
//! loads into every application the user types in while tsubame is the
//! selected input method. It is deliberately thin:
//!
//! * **what a key does** is decided by `tsubame-frontend`, a
//!   platform-independent state machine that is tested on every platform;
//! * **conversion** happens in the engine host, another process, reached
//!   with the thread-free client of `tsubame-ipc` whose calls have short
//!   deadlines;
//! * this crate only translates: key messages into key events, the state
//!   machine's outcome into edits of the application's document (always
//!   inside an edit session), its candidates into a small window.
//!
//! Three rules hold throughout, because the code runs inside other people's
//! programs:
//!
//! * **no panic leaves the DLL**: every function the system calls (COM
//!   methods, the exported functions, the window procedure, the thread-pool
//!   callback) runs inside `guard::run`, and after a panic the service
//!   lets every key through untouched;
//! * **no unbounded wait on the application's thread, and no thread of our
//!   own**: see `tsubame_ipc::inline`;
//! * **nothing typed is logged**: the diagnostics (`trace`) are counters,
//!   timings and states.
//!
//! `docs/windows-frontend.md` describes the design. On other platforms the
//! crate has only plain computation that is tested everywhere: [`closing`],
//! [`diff`], [`icon`], [`layout`] and [`notice`].

#![warn(missing_docs)]

// Everything in the Windows package must run on a freshly installed Windows,
// which has no Visual C++ runtime DLLs: see `.cargo/config.toml`. (rustdoc
// is not given the compiler's flags, so it is left out.)
#[cfg(all(
    windows,
    target_env = "msvc",
    not(target_feature = "crt-static"),
    not(doc),
    not(doctest)
))]
compile_error!(
    "tsubame's Windows binaries are linked with the static C runtime. It is switched on in \
     .cargo/config.toml; RUSTFLAGS in the environment replaces that setting, so add \
     `-C target-feature=+crt-static` to it."
);

#[cfg(windows)]
pub mod access;
#[cfg(windows)]
pub mod attrs;
pub mod closing;
#[cfg(windows)]
pub mod com;
pub mod diff;
#[cfg(windows)]
pub mod dll;
#[cfg(windows)]
pub mod edit;
#[cfg(windows)]
pub mod elements;
#[cfg(windows)]
pub mod guard;
#[cfg(windows)]
pub mod guids;
#[cfg(windows)]
pub mod host;
pub mod icon;
#[cfg(windows)]
pub mod keys;
pub mod layout;
#[cfg(windows)]
pub mod modebar;
#[cfg(windows)]
pub mod modes;
pub mod notice;
pub mod refusals;
#[cfg(windows)]
pub mod register;
#[cfg(windows)]
pub mod service;
#[cfg(windows)]
pub mod theme;
#[cfg(windows)]
pub mod ticker;
#[cfg(windows)]
pub mod tools;
#[cfg(windows)]
pub mod trace;
#[cfg(windows)]
pub mod window;
