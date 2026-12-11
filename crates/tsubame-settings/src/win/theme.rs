//! Light and dark, as far as plain Win32 goes.
//!
//! Windows has a dark mode for applications, and Win32 controls mostly do
//! not follow it. What is documented and done here:
//!
//! * the title bar: `DWMWA_USE_IMMERSIVE_DARK_MODE` (Windows 10 20H1 and
//!   later; earlier versions ignore it);
//! * the dialog background and the colours of static text, edit fields
//!   and lists: the `WM_CTLCOLOR…` messages and the list view's colour
//!   messages.
//!
//! What is not documented: push buttons, scroll bars and the list's header
//! are drawn by the visual style, which has no dark variant one can ask
//! for. Windows' own programs use theme classes named `DarkMode_Explorer`
//! and `DarkMode_CFD`; they are not documented, so they are asked for with
//! `SetWindowTheme`, which falls back to the ordinary look where they do
//! not exist. Check boxes and group boxes draw their text in the theme's
//! colour, which would be black on dark grey: in dark mode their theme is
//! taken away, and they are drawn the classic way, in the colours given
//! here. Task dialogs (the questions) and the file dialogs stay light;
//! Windows draws them.
//!
//! Dark is used when the user has chosen dark for applications (the
//! documented setting `AppsUseLightTheme`, 0) and high contrast is off. In
//! high contrast nothing is coloured here: Windows' colours apply.

use core::ptr::null;

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, HBRUSH, HDC, SetBkColor, SetTextColor,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::{
    LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR, LVM_SETTEXTCOLOR, SetWindowTheme,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_CHECKBOX, BS_GROUPBOX, BS_RADIOBUTTON, BS_TYPEMASK,
    EnumChildWindows, GWL_STYLE, GetClassNameW, GetWindowLongW, SPI_GETHIGHCONTRAST, SendMessageW,
    SystemParametersInfoW, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
};

use super::wide;

const BACKGROUND: COLORREF = 0x0020_2020;
const FIELD: COLORREF = 0x002B_2B2B;
const TEXT: COLORREF = 0x00F0_F0F0;

/// The colours of the windows, decided once when the program starts.
pub struct Theme {
    dark: bool,
    background: HBRUSH,
    field: HBRUSH,
}

impl std::fmt::Debug for Theme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Theme").field("dark", &self.dark).finish()
    }
}

impl Theme {
    /// The theme the user has chosen. `force_dark`: `Some` overrides it
    /// (for screenshots of both).
    pub fn new(force_dark: Option<bool>) -> Theme {
        let dark = !high_contrast() && force_dark.unwrap_or_else(apps_use_dark);
        if !dark {
            return Theme {
                dark,
                background: core::ptr::null_mut(),
                field: core::ptr::null_mut(),
            };
        }
        // SAFETY: plain GDI; the brushes are released in Drop.
        unsafe {
            Theme {
                dark,
                background: CreateSolidBrush(BACKGROUND),
                field: CreateSolidBrush(FIELD),
            }
        }
    }

    /// Prepares a dialog and its controls. Called once they exist.
    pub fn apply(&self, dialog: HWND) {
        if !self.dark {
            return;
        }
        let on: i32 = 1;
        // SAFETY: the attribute takes a BOOL, whose size is given; on a
        // Windows that does not know it the call fails and nothing changes.
        unsafe {
            DwmSetWindowAttribute(
                dialog,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const on).cast(),
                size_of::<i32>() as u32,
            );
            EnumChildWindows(dialog, Some(prepare_control), 0);
        }
    }

    /// Answers a `WM_CTLCOLOR…` message: the brush to paint with, after
    /// setting the colours of the text. `None`: Windows' own colours.
    pub fn control_color(&self, message: u32, dc: HDC, _control: HWND) -> Option<isize> {
        if !self.dark {
            return None;
        }
        let field = matches!(message, WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX);
        // SAFETY: the DC is the one Windows passed with the message.
        unsafe {
            SetTextColor(dc, TEXT);
            SetBkColor(dc, if field { FIELD } else { BACKGROUND });
        }
        let brush = if field { self.field } else { self.background };
        Some(brush as isize)
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        for brush in [self.background, self.field] {
            if !brush.is_null() {
                // SAFETY: created in `new`, deleted once.
                unsafe { DeleteObject(brush) };
            }
        }
    }
}

/// Gives one control of a dark dialog its dark look.
unsafe extern "system" fn prepare_control(control: HWND, _: LPARAM) -> i32 {
    let mut class = [0u16; 64];
    // SAFETY: the buffer is valid for its length; `control` is a child
    // window Windows enumerates.
    let len = unsafe { GetClassNameW(control, class.as_mut_ptr(), class.len() as i32) };
    let class = String::from_utf16_lossy(&class[..len.max(0) as usize]).to_ascii_lowercase();
    // SAFETY: as above.
    let style = unsafe { GetWindowLongW(control, GWL_STYLE) } as u32;
    let theme = |name: Option<&str>| {
        let name = name.map(wide);
        let empty = wide("");
        // SAFETY: the strings are NUL-terminated and outlive the call; an
        // empty pair takes the visual style away.
        unsafe {
            match &name {
                Some(name) => SetWindowTheme(control, name.as_ptr(), null()),
                None => SetWindowTheme(control, empty.as_ptr(), empty.as_ptr()),
            };
        }
    };
    match class.as_str() {
        "button" => {
            let kind = style & BS_TYPEMASK as u32;
            let classic = [
                BS_CHECKBOX,
                BS_AUTOCHECKBOX,
                BS_RADIOBUTTON,
                BS_AUTORADIOBUTTON,
                BS_GROUPBOX,
            ]
            .iter()
            .any(|k| *k as u32 == kind);
            if classic {
                theme(None);
            } else {
                theme(Some("DarkMode_Explorer"));
            }
        }
        "edit" | "combobox" => theme(Some("DarkMode_CFD")),
        "syslistview32" => {
            theme(Some("DarkMode_Explorer"));
            // SAFETY: documented list view messages with colour values.
            unsafe {
                SendMessageW(control, LVM_SETBKCOLOR, 0, FIELD as isize);
                SendMessageW(control, LVM_SETTEXTBKCOLOR, 0, FIELD as isize);
                SendMessageW(control, LVM_SETTEXTCOLOR, 0, TEXT as isize);
            }
        }
        _ => {}
    }
    1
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
