//! Light, dark and high contrast, for the candidate window.
//!
//! The window takes its colours from a [`Palette`] of `tsubame-look`, the
//! same as the settings program's: Windows 11's light or dark one, as the
//! user has chosen for applications, or in high contrast the scheme's own
//! system colours and nothing else.
//!
//! * **Dark or light** is the documented setting `AppsUseLightTheme` (0 for
//!   dark) under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\
//!   Personalize`, which the Settings app writes and every program reads.
//!   Where it cannot be read (it is not there, or a sandbox may not read
//!   it), the window is light, Windows' default.
//! * **High contrast** is `SPI_GETHIGHCONTRAST`; it overrides the choice.
//!
//! Nothing else is read, and nothing is written. The window reads the
//! theme when it is created, again each time it comes on screen, and when
//! Windows tells its windows that the colours changed (the Settings app
//! does, after switching), so it changes while it is open.

use std::time::Instant;

use tsubame_look::{Palette, Rgb, SystemColors};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};

use crate::com::wide;
use crate::trace::{self, Timer};

/// Which of the three looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Windows 11's light colours.
    Light,
    /// Windows 11's dark colours.
    Dark,
    /// The high contrast scheme's system colours.
    HighContrast,
}

/// What [`current`] found about the user's choice of light or dark, for
/// the diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// The value was read.
    Read,
    /// There is no such value: Windows' default, light.
    Unset,
    /// It could not be read (a sandbox, for example): light.
    Unreadable,
}

/// The colours to draw with, and where they came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Which look.
    pub kind: Kind,
    /// Its colours.
    pub palette: Palette,
    /// What was found about light or dark.
    pub choice: Choice,
}

impl Theme {
    /// The light theme, without reading anything: what a window has before
    /// it has looked.
    pub const fn light() -> Theme {
        Theme {
            kind: Kind::Light,
            palette: Palette::light(),
            choice: Choice::Unset,
        }
    }
}

/// The theme the user has chosen now.
pub fn current() -> Theme {
    let started = Instant::now();
    let (dark, choice) = apps_use_dark();
    let theme = if high_contrast() {
        // SAFETY: GetSysColor only reads.
        let sys = |index| Rgb::from_colorref(unsafe { GetSysColor(index) });
        Theme {
            kind: Kind::HighContrast,
            palette: Palette::high_contrast(&SystemColors {
                window: sys(COLOR_WINDOW),
                window_text: sys(COLOR_WINDOWTEXT),
                button: sys(COLOR_BTNFACE),
                button_text: sys(COLOR_BTNTEXT),
                highlight: sys(COLOR_HIGHLIGHT),
                highlight_text: sys(COLOR_HIGHLIGHTTEXT),
                gray_text: sys(COLOR_GRAYTEXT),
            }),
            choice,
        }
    } else if dark {
        Theme {
            kind: Kind::Dark,
            palette: Palette::dark(),
            choice,
        }
    } else {
        Theme {
            kind: Kind::Light,
            palette: Palette::light(),
            choice,
        }
    };
    trace::time(Timer::Theme, started.elapsed());
    theme
}

/// Whether high contrast is on now.
pub fn high_contrast() -> bool {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is valid for writing and its size is given.
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, info.cbSize, (&raw mut info).cast(), 0)
    };
    ok != 0 && info.dwFlags & HCF_HIGHCONTRASTON != 0
}

/// Whether the user has chosen dark for applications.
fn apps_use_dark() -> (bool, Choice) {
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut value: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the strings are NUL-terminated and outlive the call; `value`
    // is a buffer of `size` bytes for the DWORD that RRF_RT_REG_DWORD
    // restricts the result to.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            core::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    match status {
        ERROR_SUCCESS => (value == 0, Choice::Read),
        ERROR_FILE_NOT_FOUND => (false, Choice::Unset),
        _ => (false, Choice::Unreadable),
    }
}
