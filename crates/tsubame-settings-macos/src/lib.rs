//! The core of tsubame's macOS settings app.
//!
//! The app is a SwiftUI program (`swift/`) inside the input method's
//! bundle (`tsubame.app/Contents/Helpers/tsubame Settings.app`). It draws
//! what this crate describes and hands back what the user changes, through
//! a small C interface (`include/tsubame_settings.h`, [`ffi`]). What the
//! pages hold, what each item does and every text are those of the Windows
//! settings program (`tsubame-settings`), with the Mac's pages and the
//! Mac's wording where a Windows text would be untrue
//! (`tsubame_settings::settings::System::MacOs`). So the Swift layer has no
//! text of its own and decides nothing, and all of it is tested here, on
//! every platform:
//!
//! * [`app`]: the pages with what the engine host reports, as JSON, and
//!   the changes the user makes;
//! * [`lists`]: the windows the pages open, the dictionary tool and the
//!   lists of what was learned;
//! * [`importing`]: the import window, which reads the dictionary file the
//!   user chose;
//! * [`json`]: the JSON writing.
//!
//! The app reaches the host through the launchd agent's Mach service, as
//! the input method does: it runs in App Sandbox, which cannot open the
//! host's socket, and the two ends check each other's code signature
//! (`tsubame_ipc::transport::signing`). Nothing here logs, and nothing of
//! the user's data leaves the process except to the host. See
//! `docs/macos-frontend.md`, "The settings app".

pub mod app;
pub mod ffi;
pub mod importing;
pub mod json;
pub mod lists;
