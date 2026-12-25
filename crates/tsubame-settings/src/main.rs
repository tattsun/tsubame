//! `tsubame-settings.exe`: tsubame's settings window, word registration,
//! dictionary tool and import window, as Win32 dialogs drawn in the look
//! of Windows 11's Settings (`win::look`).
//!
//! ```text
//! tsubame-settings                      the settings window
//! tsubame-settings word [--selection-from-stdin]
//!                                       word registration; the text
//!                                       service passes the selected text
//!                                       on a pipe, never on the command line
//! tsubame-settings dictionary           the dictionary tool
//! tsubame-settings import [FILE]        the import window
//! tsubame-settings romaji [FILE]        the romaji table: what is in use,
//!                                       FILE described before it is used
//! tsubame-settings keys [FILE]          the user's own key table, the same
//! tsubame-settings learned [spellings|words|history]
//!                                       a list of what was learned
//!                                       (spellings if none is named)
//! tsubame-settings first-run            the welcome: offers the import once
//! ```
//!
//! What the windows show and do is the library's (`tsubame_settings`),
//! which has no window code and is tested on every platform. This program
//! is the thin layer that draws it with Windows' own controls: dialogs
//! built in memory and laid out in dialog units from the measured size of
//! their texts, so that they scale with the system font and the DPI of the
//! monitor. Everything it changes, it changes through the engine host.
//!
//! On other platforms the program only says that it is for Windows.

#![cfg_attr(windows, windows_subsystem = "windows")]

// Everything in the Windows package must run on a freshly installed
// Windows, which has no Visual C++ runtime DLLs: see `.cargo/config.toml`.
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

mod draw;
#[cfg(windows)]
mod win;

fn main() {
    #[cfg(windows)]
    std::process::exit(win::main());
    #[cfg(not(windows))]
    {
        eprintln!(
            "tsubame-settings is the settings window for Windows. Elsewhere, use the \
             command-line tool: `tsubame userdict`, `tsubame learning`, `tsubame settings`."
        );
        std::process::exit(2);
    }
}
