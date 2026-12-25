//! Light, dark and high contrast.
//!
//! The windows draw their controls themselves (`look`), in the colours of
//! a [`Palette`]: Windows 11's for light and dark, and in high contrast the
//! user's scheme, nothing else. What Windows still draws:
//!
//! * the title bar: dark with `DWMWA_USE_IMMERSIVE_DARK_MODE` (Windows 10
//!   20H1 and later), and with the system's backdrop (Mica) through
//!   `DWMWA_SYSTEMBACKDROP_TYPE` (Windows 11 22H2 and later); where the
//!   attribute is not known the call fails and the title bar is plain;
//! * the text inside fields and lists, in the colours given here through
//!   `WM_CTLCOLOR…` and the list view's colour messages;
//! * scroll bars and the header of a list. They have no documented dark
//!   look. Windows' own programs use theme classes named
//!   `DarkMode_Explorer`, `DarkMode_CFD` and `DarkMode_ItemsView`; they are
//!   asked for with `SetWindowTheme`, which keeps the ordinary look where
//!   they do not exist;
//! * the file dialogs. The questions are the program's own windows
//!   (`question`).
//!
//! Dark is used when the user has chosen dark for applications (the
//! documented setting `AppsUseLightTheme`, 0) and high contrast is off. The
//! choice is made when the program starts.

use core::ptr::null;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    COLOR_WINDOW, COLOR_WINDOWTEXT, CreateSolidBrush, DeleteObject, GetSysColor, HBRUSH, HDC,
    SetBkColor, SetTextColor,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::{
    LVM_GETHEADER, LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR, LVM_SETTEXTCOLOR, SetWindowTheme,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SendMessageW, SystemParametersInfoW,
};

use super::wide;
use crate::draw::{Palette, Rgb, SystemColors};

/// The brushes of [`Theme::brush`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brush {
    Background,
    Field,
    Flyout,
}

/// The colours of the windows, decided once when the program starts.
pub struct Theme {
    pub palette: Palette,
    dark: bool,
    brushes: [HBRUSH; 3],
}

impl std::fmt::Debug for Theme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Theme")
            .field("dark", &self.dark)
            .field("high_contrast", &self.palette.high_contrast)
            .finish()
    }
}

impl Theme {
    /// The theme the user has chosen. `force_dark`: `Some` overrides it
    /// (for screenshots of both); high contrast overrides both.
    pub fn new(force_dark: Option<bool>) -> Theme {
        let high_contrast = high_contrast();
        let dark = !high_contrast && force_dark.unwrap_or_else(apps_use_dark);
        let palette = if high_contrast {
            // SAFETY: GetSysColor only reads.
            let sys = |index| Rgb::from_colorref(unsafe { GetSysColor(index) });
            Palette::high_contrast(&SystemColors {
                window: sys(COLOR_WINDOW),
                window_text: sys(COLOR_WINDOWTEXT),
                button: sys(COLOR_BTNFACE),
                button_text: sys(COLOR_BTNTEXT),
                highlight: sys(COLOR_HIGHLIGHT),
                highlight_text: sys(COLOR_HIGHLIGHTTEXT),
                gray_text: sys(COLOR_GRAYTEXT),
            })
        } else if dark {
            Palette::dark()
        } else {
            Palette::light()
        };
        // SAFETY: plain GDI; the brushes are released in Drop.
        let brushes = unsafe {
            [palette.background, palette.field, palette.flyout]
                .map(|color| CreateSolidBrush(color.colorref()))
        };
        Theme {
            palette,
            dark,
            brushes,
        }
    }

    pub fn brush(&self, which: Brush) -> HBRUSH {
        self.brushes[which as usize]
    }

    /// Prepares a dialog's title bar. Called once it exists.
    pub fn apply(&self, dialog: HWND) {
        if self.palette.high_contrast {
            return;
        }
        let dark: i32 = i32::from(self.dark);
        let backdrop: i32 = DWMSBT_MAINWINDOW;
        // SAFETY: each attribute takes a 32-bit value whose size is given;
        // on a Windows that does not know one the call fails and nothing
        // changes.
        unsafe {
            DwmSetWindowAttribute(
                dialog,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark).cast(),
                size_of::<i32>() as u32,
            );
            DwmSetWindowAttribute(
                dialog,
                DWMWA_SYSTEMBACKDROP_TYPE as u32,
                (&raw const backdrop).cast(),
                size_of::<i32>() as u32,
            );
        }
        if self.dark {
            // The dialog's own scroll bar, if it gets one.
            set_theme(dialog, "DarkMode_Explorer");
        }
    }

    /// Dark scroll bars for a field, a drop-down list or a list, and the
    /// list's colours.
    pub fn prepare(&self, control: HWND, what: Prepare) {
        if self.dark {
            match what {
                Prepare::Field | Prepare::List => set_theme(control, "DarkMode_Explorer"),
                Prepare::Combo => set_theme(control, "DarkMode_CFD"),
            }
        }
        if what == Prepare::List {
            let p = &self.palette;
            // SAFETY: documented list view messages with colour values.
            unsafe {
                SendMessageW(control, LVM_SETBKCOLOR, 0, p.field.colorref() as isize);
                SendMessageW(control, LVM_SETTEXTBKCOLOR, 0, p.field.colorref() as isize);
                SendMessageW(control, LVM_SETTEXTCOLOR, 0, p.text.colorref() as isize);
                if self.dark {
                    let header = SendMessageW(control, LVM_GETHEADER, 0, 0) as HWND;
                    if !header.is_null() {
                        set_theme(header, "DarkMode_ItemsView");
                    }
                }
            }
        }
    }

    /// The colours for `WM_CTLCOLOR…`: sets the text's on `dc` and returns
    /// the brush of `back`.
    pub fn colors(&self, dc: HDC, back: Brush) -> isize {
        let p = &self.palette;
        let color = match back {
            Brush::Background => p.background,
            Brush::Field => p.field,
            Brush::Flyout => p.flyout,
        };
        // SAFETY: the DC is the one Windows passed with the message.
        unsafe {
            SetTextColor(dc, p.text.colorref());
            SetBkColor(dc, color.colorref());
        }
        self.brush(back) as isize
    }
}

/// What [`Theme::prepare`] is preparing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prepare {
    Field,
    Combo,
    List,
}

impl Drop for Theme {
    fn drop(&mut self) {
        for brush in self.brushes {
            if !brush.is_null() {
                // SAFETY: created in `new`, deleted once.
                unsafe { DeleteObject(brush) };
            }
        }
    }
}

fn set_theme(control: HWND, name: &str) {
    let name = wide(name);
    // SAFETY: a NUL-terminated string that outlives the call.
    unsafe { SetWindowTheme(control, name.as_ptr(), null()) };
}

fn high_contrast() -> bool {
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
fn apps_use_dark() -> bool {
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut value: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the strings are NUL-terminated; the buffer holds a DWORD and
    // its size is given.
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
    status == 0 && value == 0
}
