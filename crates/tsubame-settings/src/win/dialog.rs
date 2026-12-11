//! Dialogs from templates built in memory.
//!
//! A dialog template places controls in *dialog units*, which Windows
//! converts to pixels from the size of the dialog's font: a horizontal unit
//! is a quarter of the font's average character width, a vertical one an
//! eighth of its height. The font is given in points, so the same template
//! comes out right at 100 %, 150 % or 200 %, and with per-monitor DPI
//! awareness (version 2) Windows rescales a dialog, font and controls,
//! when it moves to a monitor with another DPI. Nothing here is in pixels.
//!
//! What a fixed layout cannot know is how wide a text is in the user's
//! font. So the texts are measured first ([`Metrics`]), with the font the
//! dialog will use, and the layout is computed from that: a label is as
//! wide as its text, a paragraph as tall as its lines. A little room is
//! left over, because text does not scale exactly in proportion with the
//! font (hinting rounds each glyph to whole pixels).
//!
//! [`run`] shows a template as a modal dialog and hands its messages to a
//! [`Handler`].

use core::ptr::{null, null_mut};
use std::cell::RefCell;
use std::panic::AssertUnwindSafe;

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontIndirectW, DT_CALCRECT, DT_NOPREFIX, DT_SINGLELINE, DT_WORDBREAK,
    DeleteDC, DeleteObject, DrawTextW, GetTextExtentPoint32W, GetTextMetricsW, HDC, HFONT, HGDIOBJ,
    SelectObject, TEXTMETRICW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::NMHDR;
use windows_sys::Win32::UI::HiDpi::SystemParametersInfoForDpi;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateDialogIndirectParamW, DLGTEMPLATE, DS_SETFONT, DWLP_MSGRESULT, DestroyWindow,
    DialogBoxIndirectParamW, DispatchMessageW, EndDialog, FLASHW_TIMERNOFG, FLASHW_TRAY,
    FLASHWINFO, FlashWindowEx, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, IDCANCEL,
    IsDialogMessageW, IsWindow, MINMAXINFO, MSG, NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS,
    SW_SHOWNOACTIVATE, SetWindowLongPtrW, ShowWindow, SystemParametersInfoW, TranslateMessage,
    WA_INACTIVE, WM_ACTIVATE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLOREDIT,
    WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DPICHANGED, WM_GETMINMAXINFO, WM_INITDIALOG,
    WM_NOTIFY, WM_SIZE, WM_TIMER,
};

use super::Ui;
use super::wide;

/// Predefined window classes, by atom.
pub const BUTTON: Class = Class::Atom(0x0080);
pub const EDIT: Class = Class::Atom(0x0081);
pub const STATIC: Class = Class::Atom(0x0082);
pub const COMBOBOX: Class = Class::Atom(0x0085);
/// Common controls, by name.
pub const LIST_VIEW: Class = Class::Name("SysListView32");
pub const PROGRESS: Class = Class::Name("msctls_progress32");
pub const TAB: Class = Class::Name("SysTabControl32");

/// The window class of a control.
#[derive(Debug, Clone, Copy)]
pub enum Class {
    Atom(u16),
    Name(&'static str),
}

/// A control in a template.
#[derive(Debug, Clone)]
pub struct Control {
    pub class: Class,
    pub text: String,
    pub id: u16,
    pub style: u32,
    pub ex_style: u32,
    pub x: i16,
    pub y: i16,
    pub cx: i16,
    pub cy: i16,
}

/// A dialog template.
#[derive(Debug, Clone)]
pub struct Template {
    pub title: String,
    pub style: u32,
    pub ex_style: u32,
    pub cx: i16,
    pub cy: i16,
    pub controls: Vec<Control>,
}

impl Template {
    pub fn new(title: &str, style: u32, ex_style: u32) -> Template {
        Template {
            title: title.to_string(),
            style,
            ex_style,
            cx: 0,
            cy: 0,
            controls: Vec::new(),
        }
    }

    /// Adds a control; returns its index.
    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &mut self,
        class: Class,
        text: &str,
        id: u16,
        style: u32,
        x: i16,
        y: i16,
        cx: i16,
        cy: i16,
    ) -> usize {
        self.controls.push(Control {
            class,
            text: text.to_string(),
            id,
            style,
            ex_style: 0,
            x,
            y,
            cx,
            cy,
        });
        self.controls.len() - 1
    }

    /// The template in the binary form Windows reads (`DLGTEMPLATEEX`),
    /// in a buffer of 32-bit units so that it is aligned as required.
    pub fn build(&self, metrics: &Metrics) -> Vec<u32> {
        let mut out: Vec<u16> = Vec::new();
        let push_u32 = |out: &mut Vec<u16>, value: u32| {
            out.push(value as u16);
            out.push((value >> 16) as u16);
        };
        let push_str = |out: &mut Vec<u16>, text: &str| {
            out.extend(text.encode_utf16());
            out.push(0);
        };
        // DLGTEMPLATEEX
        out.push(1); // dlgVer
        out.push(0xFFFF); // signature
        push_u32(&mut out, 0); // helpID
        push_u32(&mut out, self.ex_style);
        push_u32(&mut out, self.style | DS_SETFONT as u32);
        out.push(self.controls.len() as u16);
        for value in [0i16, 0, self.cx, self.cy] {
            out.push(value as u16);
        }
        out.push(0); // no menu
        out.push(0); // the standard dialog class
        push_str(&mut out, &self.title);
        out.push(metrics.points);
        out.push(400); // weight: normal
        // Italic 0 in the low byte, DEFAULT_CHARSET (1) in the high one.
        out.push(0x0100);
        out.extend_from_slice(&metrics.face);
        out.push(0);
        for control in &self.controls {
            // Every item starts on a 32-bit boundary.
            if out.len() % 2 == 1 {
                out.push(0);
            }
            push_u32(&mut out, 0); // helpID
            push_u32(&mut out, control.ex_style);
            push_u32(&mut out, control.style);
            for value in [control.x, control.y, control.cx, control.cy] {
                out.push(value as u16);
            }
            push_u32(&mut out, u32::from(control.id));
            match control.class {
                Class::Atom(atom) => {
                    out.push(0xFFFF);
                    out.push(atom);
                }
                Class::Name(name) => push_str(&mut out, name),
            }
            push_str(&mut out, &control.text);
            out.push(0); // no creation data
        }
        if out.len() % 2 == 1 {
            out.push(0);
        }
        out.chunks(2)
            .map(|pair| u32::from(pair[0]) | (u32::from(pair[1]) << 16))
            .collect()
    }
}

/// The dialog font, and the size of texts in it, at 96 DPI.
///
/// The font is the one Windows uses for message boxes (the "message font"
/// of the non-client metrics): Yu Gothic UI on a Japanese Windows, Segoe UI
/// elsewhere, at the size the user has chosen.
pub struct Metrics {
    /// The face name, without its terminating zero.
    pub face: Vec<u16>,
    pub points: u16,
    /// Average character width and height in pixels at 96 DPI: the dialog
    /// base units.
    base_x: i32,
    base_y: i32,
    dc: HDC,
    font: HFONT,
    old: HGDIOBJ,
}

impl std::fmt::Debug for Metrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Metrics")
            .field("points", &self.points)
            .field("base_x", &self.base_x)
            .field("base_y", &self.base_y)
            .finish_non_exhaustive()
    }
}

impl Metrics {
    pub fn new() -> Metrics {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure is valid for writing and its size is given.
        let got = unsafe {
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&raw mut metrics).cast(),
                0,
                96,
            ) != 0
                || SystemParametersInfoW(
                    SPI_GETNONCLIENTMETRICS,
                    metrics.cbSize,
                    (&raw mut metrics).cast(),
                    0,
                ) != 0
        };
        let mut font = metrics.lfMessageFont;
        let (face, points) = if got && font.lfFaceName[0] != 0 && font.lfHeight != 0 {
            let len = font
                .lfFaceName
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(font.lfFaceName.len());
            let pixels = font.lfHeight.unsigned_abs() as i32;
            let points = ((pixels * 72 + 48) / 96).clamp(8, 24) as u16;
            (font.lfFaceName[..len].to_vec(), points)
        } else {
            ("Segoe UI".encode_utf16().collect(), 9)
        };
        // The font the dialog manager will create, at 96 DPI.
        font.lfHeight = -((i32::from(points) * 96 + 36) / 72);
        font.lfWidth = 0;
        font.lfWeight = 400;
        font.lfItalic = 0;
        font.lfUnderline = 0;
        font.lfStrikeOut = 0;
        font.lfFaceName = [0; 32];
        for (slot, unit) in font.lfFaceName.iter_mut().take(31).zip(&face) {
            *slot = *unit;
        }
        // SAFETY: plain GDI on objects created here and released in Drop;
        // the structures are valid for the calls.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let hfont = CreateFontIndirectW(&font);
            let old = SelectObject(dc, hfont);
            let letters: Vec<u16> = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
                .encode_utf16()
                .collect();
            let mut size = SIZE::default();
            GetTextExtentPoint32W(dc, letters.as_ptr(), letters.len() as i32, &mut size);
            let mut tm = TEXTMETRICW::default();
            GetTextMetricsW(dc, &mut tm);
            let base_x = if size.cx > 0 {
                (size.cx / 26 + 1) / 2
            } else {
                6
            };
            let base_y = if tm.tmHeight > 0 { tm.tmHeight } else { 13 };
            Metrics {
                face,
                points,
                base_x,
                base_y,
                dc,
                font: hfont,
                old,
            }
        }
    }

    fn to_dlu_x(&self, pixels: i32) -> i16 {
        ((pixels * 4 + self.base_x - 1) / self.base_x).clamp(0, 2000) as i16
    }

    fn to_dlu_y(&self, pixels: i32) -> i16 {
        ((pixels * 8 + self.base_y - 1) / self.base_y).clamp(0, 2000) as i16
    }

    /// The width of a one-line text, in dialog units, with room to spare.
    /// `&` marks an access key and takes no room.
    pub fn width(&self, text: &str) -> i16 {
        let text = wide(text);
        let mut rect = RECT::default();
        // SAFETY: the string is NUL-terminated (-1); the DC is ours.
        unsafe {
            DrawTextW(
                self.dc,
                text.as_ptr(),
                -1,
                &mut rect,
                DT_CALCRECT | DT_SINGLELINE,
            );
        }
        // About 8 % more, and two units: what grows faster than the font
        // between 100 % and 200 % stays inside.
        let dlu = self.to_dlu_x(rect.right - rect.left);
        dlu + dlu / 12 + 2
    }

    /// The height of `text` wrapped to `width` dialog units.
    pub fn height(&self, text: &str, width: i16) -> i16 {
        let text = wide(text);
        // Wrapped a little narrower than the control is wide, so that the
        // control has room to spare at every size and never needs a line
        // more than was counted here.
        let pixels = i32::from(width) * self.base_x / 4 * 92 / 100;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: pixels.max(1),
            bottom: 0,
        };
        // SAFETY: as in `width`.
        unsafe {
            DrawTextW(
                self.dc,
                text.as_ptr(),
                -1,
                &mut rect,
                DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
            );
        }
        self.to_dlu_y(rect.bottom - rect.top).max(8)
    }
}

impl Drop for Metrics {
    fn drop(&mut self) {
        // SAFETY: the objects were created in `new` and are released once,
        // the font after it has been selected out.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.font);
            DeleteDC(self.dc);
        }
    }
}

/// What a dialog does with its messages. Every method has a default that
/// does nothing.
pub trait Handler {
    /// `WM_INITDIALOG`. Returns whether Windows should put the focus on the
    /// first control (false: the handler has set it).
    fn init(&mut self, _ui: &Ui, _dialog: HWND) -> bool {
        true
    }
    /// `WM_COMMAND`. `IDCANCEL` (Escape, the close box) ends the dialog
    /// unless this returns true.
    fn command(&mut self, _ui: &Ui, _dialog: HWND, _id: u16, _code: u16) -> bool {
        false
    }
    /// `WM_NOTIFY`: `Some(result)` if handled.
    fn notify(
        &mut self,
        _ui: &Ui,
        _dialog: HWND,
        _header: &NMHDR,
        _lparam: LPARAM,
    ) -> Option<isize> {
        None
    }
    fn timer(&mut self, _ui: &Ui, _dialog: HWND, _id: usize) {}
    /// The dialog became the active window again (after another window, or
    /// another program, had been in front).
    fn activated(&mut self, _ui: &Ui, _dialog: HWND) {}
    /// The dialog's size changed (also after a change of DPI).
    fn resized(&mut self, _ui: &Ui, _dialog: HWND) {}
    /// The smallest size the user may make the dialog, in dialog units.
    fn min_size(&self) -> Option<(i16, i16)> {
        None
    }
}

struct Context<'a> {
    ui: &'a Ui,
    handler: RefCell<&'a mut dyn Handler>,
    /// Ended with DestroyWindow, not EndDialog.
    modeless: bool,
}

/// Shows `template` as a modal dialog owned by `owner` (null: none) and
/// returns what `EndDialog` was given; -1 if the dialog could not be
/// created.
pub fn run(ui: &Ui, template: &Template, owner: HWND, handler: &mut dyn Handler) -> isize {
    let bytes = template.build(&ui.metrics);
    let context = Context {
        ui,
        handler: RefCell::new(handler),
        modeless: false,
    };
    // SAFETY: the template is a well-formed DLGTEMPLATEEX, aligned, and
    // outlives the call, which returns only when the dialog has ended; so
    // does `context`, whose address the procedure keeps in the window.
    unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            bytes.as_ptr().cast::<DLGTEMPLATE>(),
            owner,
            Some(procedure),
            (&raw const context) as LPARAM,
        )
    }
}

/// Shows `template` as a window of its own without taking the focus from
/// the program the user is typing in (it flashes in the taskbar instead),
/// and runs its messages until it is closed. The handler closes it with
/// [`close`].
pub fn run_modeless(ui: &Ui, template: &Template, handler: &mut dyn Handler) {
    let bytes = template.build(&ui.metrics);
    let context = Context {
        ui,
        handler: RefCell::new(handler),
        modeless: true,
    };
    // SAFETY: as in `run`; the message loop below runs until the window is
    // gone, so the template's and the context's lifetimes cover it.
    unsafe {
        let dialog = CreateDialogIndirectParamW(
            GetModuleHandleW(null()),
            bytes.as_ptr().cast::<DLGTEMPLATE>(),
            null_mut(),
            Some(procedure),
            (&raw const context) as LPARAM,
        );
        if dialog.is_null() {
            return;
        }
        ShowWindow(dialog, SW_SHOWNOACTIVATE);
        let flash = FLASHWINFO {
            cbSize: size_of::<FLASHWINFO>() as u32,
            hwnd: dialog,
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 0,
            dwTimeout: 0,
        };
        FlashWindowEx(&flash);
        let mut message = MSG::default();
        while IsWindow(dialog) != 0 && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(dialog, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// Ends a dialog of [`run_modeless`].
pub fn close(dialog: HWND) {
    // SAFETY: the dialog is a window of this thread.
    unsafe { DestroyWindow(dialog) };
}

fn low_word(value: usize) -> u16 {
    value as u16
}

fn high_word(value: usize) -> u16 {
    (value >> 16) as u16
}

/// `SetWindowLongPtrW`. 32-bit Windows has it as `SetWindowLongW`, declared
/// with an `i32`, which is the width of a pointer there; nothing is lost.
///
/// # Safety
///
/// As for `SetWindowLongPtrW`: `window` is a window of this thread and
/// `index` one of its slots.
unsafe fn set_window_long(window: HWND, index: i32, value: isize) {
    #[cfg(target_pointer_width = "64")]
    // SAFETY: the caller's.
    unsafe {
        SetWindowLongPtrW(window, index, value)
    };
    #[cfg(target_pointer_width = "32")]
    // SAFETY: the caller's.
    unsafe {
        SetWindowLongPtrW(window, index, value as i32)
    };
}

unsafe extern "system" fn procedure(
    dialog: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    // SAFETY: GWLP_USERDATA holds the address of the `Context` of `run`,
    // which lives until the dialog has ended; before WM_INITDIALOG it is
    // zero and nothing is done.
    let context = unsafe {
        if message == WM_INITDIALOG {
            set_window_long(dialog, GWLP_USERDATA, lparam);
            lparam as *const Context<'_>
        } else {
            GetWindowLongPtrW(dialog, GWLP_USERDATA) as *const Context<'_>
        }
    };
    if context.is_null() {
        return 0;
    }
    // SAFETY: see above.
    let context = unsafe { &*context };
    // A panic must not unwind into Windows: the dialog ends instead.
    match std::panic::catch_unwind(AssertUnwindSafe(|| {
        handle(context, dialog, message, wparam, lparam)
    })) {
        Ok(result) => result,
        Err(_) => {
            // SAFETY: `dialog` is the dialog this procedure serves.
            unsafe { EndDialog(dialog, -1) };
            1
        }
    }
}

fn handle(
    context: &Context<'_>,
    dialog: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    let ui = context.ui;
    match message {
        WM_INITDIALOG => {
            ui.theme.apply(dialog);
            super::set_icon(dialog);
            match context.handler.try_borrow_mut() {
                Ok(mut handler) => isize::from(handler.init(ui, dialog)),
                Err(_) => 1,
            }
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
        | WM_CTLCOLORBTN => ui
            .theme
            .control_color(message, wparam as HDC, lparam as HWND)
            .unwrap_or(0),
        WM_COMMAND => {
            let id = low_word(wparam);
            let code = high_word(wparam);
            // While a handler is busy (it has a dialog of its own open, or
            // a message box) the owner's commands wait.
            let handled = match context.handler.try_borrow_mut() {
                Ok(mut handler) => handler.command(ui, dialog, id, code),
                Err(_) => true,
            };
            if !handled && i32::from(id) == IDCANCEL {
                if context.modeless {
                    close(dialog);
                } else {
                    // SAFETY: `dialog` is the dialog this procedure serves.
                    unsafe { EndDialog(dialog, IDCANCEL as isize) };
                }
            }
            1
        }
        WM_NOTIFY => {
            if lparam == 0 {
                return 0;
            }
            // SAFETY: WM_NOTIFY's lparam points to an NMHDR (at least) for
            // the duration of the message.
            let header = unsafe { &*(lparam as *const NMHDR) };
            let result = match context.handler.try_borrow_mut() {
                Ok(mut handler) => handler.notify(ui, dialog, header, lparam),
                Err(_) => None,
            };
            match result {
                Some(value) => {
                    // SAFETY: a dialog's result slot.
                    unsafe { set_window_long(dialog, DWLP_MSGRESULT as i32, value) };
                    1
                }
                None => 0,
            }
        }
        WM_TIMER => {
            if let Ok(mut handler) = context.handler.try_borrow_mut() {
                handler.timer(ui, dialog, wparam);
            }
            1
        }
        WM_ACTIVATE => {
            if u32::from(low_word(wparam)) != WA_INACTIVE
                && let Ok(mut handler) = context.handler.try_borrow_mut()
            {
                handler.activated(ui, dialog);
            }
            0
        }
        WM_SIZE => {
            if let Ok(mut handler) = context.handler.try_borrow_mut() {
                handler.resized(ui, dialog);
            }
            0
        }
        WM_DPICHANGED => {
            // The dialog manager rescales the dialog; it resizes it after
            // this message, and the handler hears of that through WM_SIZE.
            0
        }
        WM_GETMINMAXINFO => {
            let min = context.handler.try_borrow().ok().and_then(|h| h.min_size());
            if let (Some((cx, cy)), true) = (min, lparam != 0) {
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: i32::from(cx),
                    bottom: i32::from(cy),
                };
                // SAFETY: lparam points to the MINMAXINFO to fill in;
                // MapDialogRect converts with this dialog's units.
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::MapDialogRect(dialog, &mut rect);
                    let frame = super::frame_size(dialog);
                    let info = &mut *(lparam as *mut MINMAXINFO);
                    info.ptMinTrackSize.x = rect.right + frame.0;
                    info.ptMinTrackSize.y = rect.bottom + frame.1;
                }
                return 1;
            }
            0
        }
        _ => 0,
    }
}

/// The pointer a dialog procedure gets for a WM_NOTIFY of a given type.
///
/// # Safety
/// `lparam` must be the lparam of a WM_NOTIFY whose structure is `T`.
pub unsafe fn notification<'a, T>(lparam: LPARAM) -> &'a mut T {
    // SAFETY: the caller's promise.
    unsafe { &mut *(lparam as *mut T) }
}
