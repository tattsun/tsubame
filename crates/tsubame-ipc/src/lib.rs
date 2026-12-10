//! IPC between tsubame frontends and the engine host.
//!
//! An input method sees every keystroke, passwords included. On Windows its
//! frontend is a DLL loaded into every application, so it must stay tiny and
//! must not crash or hang its host; conversion therefore runs in a separate
//! per-user process, the *engine host*, and this crate is what the two sides
//! share:
//!
//! * [`proto`]: the wire protocol (messages, limits, encoder, strict
//!   decoder). Pure, safe code; specified in `docs/ipc-protocol.md`.
//! * [`transport`]: the local channel the protocol runs over (named pipes
//!   on Windows, Unix domain sockets on macOS and Linux) and the rules about
//!   who may connect to whom. This is the only part with `unsafe` code, all
//!   of it calls into the operating system. There is no network code.
//! * [`settings`]: the names, values and defaults of the user's settings,
//!   which the host keeps and frontends read over the protocol.
//! * [`store`]: files that only the user may read, for the host's user data
//!   (the user dictionary and what was learned). It is here because it needs
//!   the same operating-system checks as the transport.
//! * [`client`]: what a frontend that owns its process uses: calls with
//!   timeouts, prompt detection of a dead host, delivery of pushed updates,
//!   and [`client::Supervisor`], which reconnects and restarts the host in
//!   the background so that a keystroke never waits for either.
//! * [`inline`]: the same for a frontend that lives inside somebody else's
//!   process and must not own threads there (the Windows text service):
//!   [`inline::InlineClient`] does each call on the calling thread, and
//!   [`inline::Link`] reconnects when the caller gives it the chance,
//!   spacing its attempts by the clock the caller passes in.
//! * [`worker`]: a helper process with fewer rights than the host, for the
//!   language model, and the private pipe to it. The other place with
//!   `unsafe` code, for the same reason.
//!
//! The security model and its known gaps are in `docs/ipc-security.md`.

// The exceptions are the operating-system calls in `transport`, `store` and
// `worker`.
#![deny(unsafe_code)]

pub mod client;
pub mod inline;
pub mod proto;
pub mod settings;
pub mod store;
pub mod transport;
pub mod worker;
