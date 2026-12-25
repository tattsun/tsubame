//! The core of tsubame's macOS input method.
//!
//! The input method is an InputMethodKit application written in Swift
//! (`swift/`), which only translates: it hands key events and the client's
//! requests to this crate through a small C interface
//! (`include/tsubame_imk.h`, [`ffi`]), and does what the reply says (mark
//! text, insert it, show the candidate window). Everything that decides is
//! here or in `tsubame-frontend`, and is tested on every platform:
//!
//! * [`keys`]: an `NSEvent`'s key code, modifiers and characters as the
//!   state machine's key events;
//! * [`modes`]: the input modes as `Info.plist` names them;
//! * [`core`]: one state machine and one connection to the engine host for
//!   the whole process, whichever client is typed into;
//! * [`menu`]: the input method's items in the input menu (private mode,
//!   direct input in an application, clearing what was learned);
//! * [`reply`]: what each call tells the Swift layer, as JSON.
//!
//! Nothing here logs, and nothing typed leaves the process except to the
//! engine host. See `docs/macos-frontend.md`.

pub mod core;
pub mod ffi;
pub mod keys;
pub mod menu;
pub mod modes;
pub mod reply;
