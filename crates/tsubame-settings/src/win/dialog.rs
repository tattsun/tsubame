//! Dialogs from templates built in memory, in Windows 11's look.
//!
//! A dialog is still Windows' own: a template in memory (`DLGTEMPLATEEX`)
//! that the dialog manager makes into a window of Windows' controls, and
//! then runs. Tab and the arrow keys, access keys, Enter and Escape, and
//! what UI Automation and input methods see, are the dialog manager's and
//! the controls' own.
//!
//! What is this program's is where the controls go and how they look. A
//! template places each control in pixels at 96 DPI, the unit WinUI's
//! sizes are given in. Once the dialog exists it places every control
//! again, exactly, at the window's DPI, gives each the font of its kind,
//! and sizes itself; and again whenever it moves to a display with another
//! DPI. The dialog manager's own rescaling, which keeps dialog units and
//! one font, is switched off for that (`SetDialogDpiChangeBehavior`). The
//! dialog and its controls are drawn by `look`.
//!
//! A dialog whose content may be taller than the screen scrolls it
//! ([`Template::scrolls`]): the controls not pinned move up and down,
//! and the dialog gets a scroll bar when it needs one. A control that gets
//! the focus is scrolled into view.
//!
//! What a layout cannot know is how wide a text is in the user's font. So
//! the texts are measured first ([`Metrics`]), with the fonts the window
//! will use, at 96 DPI, and the layout is computed from that. A little
//! room is left over, because text does not grow exactly in proportion
//! with the DPI (hinting rounds each glyph to whole pixels).
//!
//! [`run`] shows a template as a modal dialog and hands its messages to a
//! [`Handler`].

use core::ptr::{null, null_mut};
use std::cell::{Cell, RefCell};
use std::panic::AssertUnwindSafe;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateFontIndirectW, DT_NOPREFIX, DT_SINGLELINE, DT_WORDBREAK,
    DeleteDC, DeleteObject, EndPaint, GetMonitorInfoW, GetTextExtentPoint32W, GetTextMetricsW, HDC,
    HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MapWindowPoints,
    MonitorFromWindow, PAINTSTRUCT, RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
    SelectObject, TEXTMETRICW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{SS_LEFTNOWORDWRAP, SS_NOPREFIX, SS_TYPEMASK};
use windows_sys::Win32::UI::Controls::{
    CDDS_PREPAINT, CDIS_DISABLED, CDIS_HOT, CDIS_SELECTED, CDRF_DODEFAULT, CDRF_SKIPDEFAULT,
    DRAWITEMSTRUCT, EM_SETMARGINS, MEASUREITEMSTRUCT, NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR,
    ODS_COMBOBOXEDIT, ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED, ODT_COMBOBOX,
    ODT_LISTBOX, PBM_DELTAPOS, PBM_GETPOS, PBM_GETRANGE, PBM_SETPOS, PBM_SETRANGE, PBM_SETRANGE32,
    PBM_STEPIT, PBRANGE, SetScrollInfo,
};
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, DCDC_DISABLE_FONT_UPDATE, DCDC_DISABLE_RELAYOUT, DDC_DISABLE_ALL,
    GetDpiForWindow, SetDialogControlDpiChangeBehavior, SetDialogDpiChangeBehavior,
    SystemParametersInfoForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, VK_LBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BS_AUTOCHECKBOX, BS_CHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BS_TYPEMASK,
    CB_GETDROPPEDSTATE, CB_RESETCONTENT, CB_SETCURSEL, CB_SETITEMHEIGHT, CBS_HASSTRINGS,
    CBS_OWNERDRAWFIXED, CallWindowProcW, CreateDialogIndirectParamW, DLGTEMPLATE, DS_SETFONT,
    DWLP_MSGRESULT, DefWindowProcW, DestroyWindow, DialogBoxIndirectParamW, DispatchMessageW,
    EC_LEFTMARGIN, EC_RIGHTMARGIN, ES_MULTILINE, EndDialog, FLASHW_TIMERNOFG, FLASHW_TRAY,
    FLASHWINFO, FlashWindowEx, GW_CHILD, GW_HWNDNEXT, GW_OWNER, GWL_EXSTYLE, GWL_STYLE,
    GWLP_USERDATA, GWLP_WNDPROC, GetClientRect, GetDlgCtrlID, GetMessageW, GetParent,
    GetScrollInfo, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IDCANCEL, IsChild, IsDialogMessageW, IsWindow, KillTimer, LB_SETITEMHEIGHT,
    MINMAXINFO, MSG, NONCLIENTMETRICSW, SB_BOTTOM, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP,
    SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE,
    SIF_TRACKPOS, SPI_GETNONCLIENTMETRICS, SPI_GETWHEELSCROLLLINES, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOREDRAW, SWP_NOZORDER, SendMessageW, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage, WA_INACTIVE, WM_ACTIVATE,
    WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORSTATIC, WM_DPICHANGED, WM_DRAWITEM, WM_ENABLE, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_INITDIALOG, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_MEASUREITEM, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_NOTIFY, WM_PAINT, WM_PRINTCLIENT, WM_SETFOCUS, WM_SETFONT, WM_SETTEXT, WM_SIZE, WM_TIMER,
    WM_UPDATEUISTATE, WM_VSCROLL, WNDPROC, WS_CHILD, WS_CLIPCHILDREN, WS_TABSTOP, WS_THICKFRAME,
    WS_VISIBLE,
};

use super::Ui;
use super::look::{
    self, CONTROL_HEIGHT, Card, Child, DROP_DOWN, FOCUS, Faces, Fonts, Kind, LIST_ITEM, NAV_ITEM,
    Paint, Scene, State, Surface, TextKind, scale, text_size,
};
use super::theme::{Brush, Prepare};

/// Predefined window classes, by atom.
pub const BUTTON: Class = Class::Atom(0x0080);
pub const EDIT: Class = Class::Atom(0x0081);
pub const STATIC: Class = Class::Atom(0x0082);
pub const LIST_BOX: Class = Class::Atom(0x0083);
pub const COMBOBOX: Class = Class::Atom(0x0085);
/// Common controls, by name.
pub const LIST_VIEW: Class = Class::Name("SysListView32");
pub const PROGRESS: Class = Class::Name("msctls_progress32");

/// The window class of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Atom(u16),
    Name(&'static str),
}

/// How a control looks, beyond what its class and style make it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Look {
    /// What its class and style make it: a label, a push button (in the
    /// accent colour if it is the default one), a check box, a text field
    /// in a frame, a drop-down list, a list in a frame, a progress bar.
    Plain,
    /// A static text in one of the type ramp's styles.
    Text(TextKind),
    /// A check box drawn as a switch.
    Switch,
    /// A push button that is a whole card.
    CardButton { icon: char, chevron: bool },
    /// A list box that is the list of pages, with an icon per page.
    Nav(&'static [char]),
}

/// A control in a template.
#[derive(Debug, Clone)]
pub struct Control {
    pub class: Class,
    pub text: String,
    pub id: u16,
    pub style: u32,
    pub ex_style: u32,
    /// Where it goes, in pixels at 96 DPI: x, y, width, height. For a text
    /// field, a list, a button and a drop-down list, this is the control as
    /// it is drawn; its window is a little larger or smaller.
    pub rect: [i32; 4],
    pub look: Look,
    pub card: Option<usize>,
    /// Stays where it is when the dialog scrolls.
    pub pinned: bool,
    /// For a label without an access key of its own (`SS_NOPREFIX`): the
    /// control whose access key it shows, underlined as that control's own
    /// text would be. A switch shows only オン or オフ, so its setting's
    /// name, beside it, shows the key that switches it.
    pub cue_of: Option<u16>,
}

/// A card under the controls of one setting.
#[derive(Debug, Clone)]
pub struct CardSpec {
    /// x, y, width, height in pixels at 96 DPI.
    pub rect: [i32; 4],
    pub icon: Option<char>,
}

/// A dialog template.
#[derive(Debug, Clone)]
pub struct Template {
    pub title: String,
    pub style: u32,
    pub ex_style: u32,
    /// The client area, in pixels at 96 DPI.
    pub cx: i32,
    pub cy: i32,
    pub controls: Vec<Control>,
    pub cards: Vec<CardSpec>,
    /// Where the row of buttons at the bottom begins (pixels at 96 DPI):
    /// the content above it is in the colour of a card.
    pub footer: Option<i32>,
    /// The content scrolls if the screen is too small for it.
    pub scrolls: bool,
    /// Opened over the middle of its owner, not of the display (a
    /// question about what the owner shows).
    pub over_owner: bool,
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
            cards: Vec::new(),
            footer: None,
            scrolls: false,
            over_owner: false,
        }
    }

    /// Adds a control, placed in pixels at 96 DPI; returns its index.
    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &mut self,
        class: Class,
        text: &str,
        id: u16,
        style: u32,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
    ) -> usize {
        self.controls.push(Control {
            class,
            text: text.to_string(),
            id,
            style,
            ex_style: 0,
            rect: [x, y, cx, cy],
            look: Look::Plain,
            card: None,
            pinned: false,
            cue_of: None,
        });
        self.controls.len() - 1
    }

    /// Adds a card; returns its index.
    pub fn add_card(&mut self, rect: [i32; 4], icon: Option<char>) -> usize {
        self.cards.push(CardSpec { rect, icon });
        self.cards.len() - 1
    }

    /// The template in the binary form Windows reads (`DLGTEMPLATEEX`),
    /// in a buffer of 32-bit units so that it is aligned as required. The
    /// places are converted to dialog units, roughly: the dialog places
    /// every control again in pixels once it exists.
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
        // A title in a template is text only if its first unit is not
        // 0xFFFF: Windows reads such a title as a resource number, then the
        // next unit as the size of creation data to skip, and parses what
        // follows (past the end of the buffer, possibly) as further
        // controls. A NUL ends a title early, with the same effect. Text
        // from outside the program (a word selected in another program, an
        // imported dictionary) goes into a control once it exists
        // (`set_text`); here, such text is left out (security review of
        // 2026-12-12).
        let push_title = |out: &mut Vec<u16>, text: &str| {
            if text.starts_with('\u{FFFF}') || text.contains('\0') {
                out.push(0);
            } else {
                push_str(out, text);
            }
        };
        let dlu_x = |px: i32| (px * 4 / metrics.base_x.max(1)).clamp(-2000, 2000) as i16;
        let dlu_y = |px: i32| (px * 8 / metrics.base_y.max(1)).clamp(-2000, 2000) as i16;
        // DLGTEMPLATEEX
        out.push(1); // dlgVer
        out.push(0xFFFF); // signature
        push_u32(&mut out, 0); // helpID
        push_u32(&mut out, self.ex_style);
        push_u32(&mut out, self.style | DS_SETFONT as u32 | WS_CLIPCHILDREN);
        out.push(self.controls.len() as u16);
        for value in [0, 0, dlu_x(self.cx), dlu_y(self.cy)] {
            out.push(value as u16);
        }
        out.push(0); // no menu
        out.push(0); // the standard dialog class
        push_title(&mut out, &self.title);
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
            let mut style = control.style;
            if control.class == COMBOBOX {
                // Drawn here, with its values kept as strings for UI
                // Automation.
                style |= (CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32;
            }
            push_u32(&mut out, 0); // helpID
            push_u32(&mut out, control.ex_style);
            push_u32(&mut out, style);
            let [x, y, cx, cy] = control.rect;
            for value in [dlu_x(x), dlu_y(y), dlu_x(cx), dlu_y(cy)] {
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
            push_title(&mut out, &control.text);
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

/// Room around a dialog's content and its row of buttons, in pixels at 96
/// DPI, as Windows 11's dialogs have.
pub const PADDING: i32 = 24;

/// How wide a push button with `text` is.
pub fn button_width(metrics: &Metrics, text: &str) -> i32 {
    (metrics.width(TextKind::Body, text) + 24).max(96)
}

/// A button of a dialog's row of buttons: its identifier, its text, and
/// whether it is the default one (in the accent colour).
pub type FooterButton<'a> = (u16, &'a str, bool);

/// Adds the row of buttons at the bottom of a dialog, from `top`: `left`
/// ones from the left, `right` ones to the right, in the order given (the
/// order Tab goes through them). The dialog must be as wide as it will be.
/// Returns the dialog's height.
pub fn add_footer(
    t: &mut Template,
    metrics: &Metrics,
    top: i32,
    left: &[FooterButton<'_>],
    right: &[FooterButton<'_>],
) -> i32 {
    t.footer = Some(top);
    let height = metrics.control_height();
    let y = top + PADDING;
    let style = |default: bool| {
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | if default {
                BS_DEFPUSHBUTTON
            } else {
                BS_PUSHBUTTON
            } as u32
    };
    let mut x = PADDING;
    for &(id, text, default) in left {
        let width = button_width(metrics, text);
        t.add(BUTTON, text, id, style(default), x, y, width, height);
        x += width + 8;
    }
    let widths: Vec<i32> = right
        .iter()
        .map(|(_, text, _)| button_width(metrics, text))
        .collect();
    let total: i32 = widths.iter().sum::<i32>() + 8 * (widths.len() as i32 - 1).max(0);
    let mut x = t.cx - PADDING - total;
    for (&(id, text, default), width) in right.iter().zip(widths) {
        t.add(BUTTON, text, id, style(default), x, y, width, height);
        x += width + 8;
    }
    y + height + PADDING
}

/// The fonts, and the size of texts in them, at 96 DPI.
///
/// The text is in the face of the font Windows uses for message boxes (the
/// "message font" of the non-client metrics): Yu Gothic UI on a Japanese
/// Windows. Its sizes are WinUI's, grown by the user's text size.
pub struct Metrics {
    faces: Faces,
    /// The fonts at 96 DPI, which text is measured in.
    fonts: Fonts,
    /// A line of each kind of text ([`TEXT_KINDS`]' order) at 96 DPI, and
    /// the tallest it is at any of [`MEASURED`], in pixels at 96 DPI.
    lines: [(i32, i32); 4],
    /// The template's font: the message font's face, without its
    /// terminating zero, and its size in points.
    face: Vec<u16>,
    points: u16,
    /// The template font's average character width and height at 96 DPI:
    /// the dialog base units.
    base_x: i32,
    base_y: i32,
}

impl std::fmt::Debug for Metrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Metrics")
            .field("points", &self.points)
            .field("text_scale", &self.faces.text_scale)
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
        let (face, pixels) = if got && font.lfFaceName[0] != 0 && font.lfHeight != 0 {
            let len = font
                .lfFaceName
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(font.lfFaceName.len());
            (
                font.lfFaceName[..len].to_vec(),
                font.lfHeight.unsigned_abs() as i32,
            )
        } else {
            ("Segoe UI".encode_utf16().collect(), 12)
        };
        let points = ((pixels * 72 + 48) / 96).clamp(8, 24) as u16;
        // The template's font as the dialog manager will make it at 96
        // DPI, for the dialog base units.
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
        // SAFETY: plain GDI on objects created and released here; the
        // structures are valid for the calls.
        let (base_x, base_y) = unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let hfont = CreateFontIndirectW(&font);
            let old = SelectObject(dc, hfont as HGDIOBJ);
            let letters: Vec<u16> = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
                .encode_utf16()
                .collect();
            let mut size = SIZE::default();
            GetTextExtentPoint32W(dc, letters.as_ptr(), letters.len() as i32, &mut size);
            let mut tm = TEXTMETRICW::default();
            GetTextMetricsW(dc, &mut tm);
            SelectObject(dc, old);
            DeleteObject(hfont as HGDIOBJ);
            DeleteDC(dc);
            (
                if size.cx > 0 {
                    (size.cx / 26 + 1) / 2
                } else {
                    6
                },
                if tm.tmHeight > 0 { tm.tmHeight } else { 13 },
            )
        };
        let faces = Faces::new(&face, pixels);
        let fonts = Fonts::new(96, &faces);
        let line = |fonts: &Fonts, kind| text_size(fonts.of(kind), "Ag", 10_000, DT_SINGLELINE).1;
        let mut lines = TEXT_KINDS.map(|kind| {
            let one = line(&fonts, kind);
            (one, one)
        });
        for dpi in MEASURED {
            let at = Fonts::new(dpi, &faces);
            for (slot, kind) in lines.iter_mut().zip(TEXT_KINDS) {
                let dpi = dpi as i32;
                slot.1 = slot.1.max((line(&at, kind) * 96 + dpi - 1) / dpi);
            }
        }
        Metrics {
            faces,
            fonts,
            lines,
            face,
            points,
            base_x,
            base_y,
        }
    }

    pub fn faces(&self) -> &Faces {
        &self.faces
    }

    /// The width of a one-line text, in pixels at 96 DPI, with room to
    /// spare. `&` marks an access key and takes no room.
    pub fn width(&self, kind: TextKind, text: &str) -> i32 {
        let (width, _) = text_size(self.fonts.of(kind), text, 10_000, DT_SINGLELINE);
        // About 8 % more, and two pixels: what grows faster than the font
        // between 100 % and 200 % stays inside.
        width + width / 12 + 2
    }

    /// The height of `text` wrapped to `width` pixels: its lines at 96 DPI,
    /// each as tall as the tallest it is at any scale. A line of text does
    /// not grow in proportion to the scale (font heights are rounded per
    /// size: at 175 % a line of the caption font is a few per cent taller
    /// than 1.75 times its height at 100 %), and a text laid out for 100 %
    /// lost its last line at 175 %. Wrapping the whole text again at every
    /// scale did as well, and tripled the settings window's start.
    pub fn height(&self, kind: TextKind, text: &str, width: i32) -> i32 {
        // Wrapped a little narrower than it will be, so that it never needs
        // a line more than was counted here.
        let (_, height) = text_size(
            self.fonts.of(kind),
            text,
            width * 92 / 100,
            DT_WORDBREAK | DT_NOPREFIX,
        );
        let (one, tallest) = self.lines[text_kind_index(kind)];
        let lines = ((height + one / 2) / one.max(1)).max(1);
        let height = lines * tallest;
        height + height / 16
    }

    /// The height of one line, the tallest it is at any scale.
    pub fn line(&self, kind: TextKind) -> i32 {
        self.lines[text_kind_index(kind)].1
    }

    /// The height of a button, a field or a drop-down list.
    pub fn control_height(&self) -> i32 {
        CONTROL_HEIGHT.max(self.line(TextKind::Body) + 12)
    }
}

/// The DPIs a line of text is measured at for a template, besides 96:
/// 125 % to 200 %. Above, text is laid out as at 200 %.
const MEASURED: [u32; 4] = [120, 144, 168, 192];

const TEXT_KINDS: [TextKind; 4] = [
    TextKind::Title,
    TextKind::Section,
    TextKind::Body,
    TextKind::Help,
];

fn text_kind_index(kind: TextKind) -> usize {
    match kind {
        TextKind::Title => 0,
        TextKind::Section => 1,
        TextKind::Body => 2,
        TextKind::Help => 3,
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
    /// The smallest size the user may make the dialog's client area, in
    /// pixels at 96 DPI.
    fn min_size(&self) -> Option<(i32, i32)> {
        None
    }
}

struct Context<'a> {
    ui: &'a Ui,
    template: &'a Template,
    handler: RefCell<&'a mut dyn Handler>,
    /// Ended with DestroyWindow, not EndDialog.
    modeless: bool,
    /// What is drawn; made in WM_INITDIALOG.
    scene: RefCell<Option<Scene>>,
    /// The handler's `init` has run: it may be told of a new size.
    ready: Cell<bool>,
}

/// The timer that lays a dialog out again once its handler is free: after
/// a change of DPI while the handler had a dialog of its own open.
const RELAYOUT_TIMER: usize = 0x7453;

/// Shows `template` as a modal dialog owned by `owner` (null: none) and
/// returns what `EndDialog` was given; -1 if the dialog could not be
/// created.
pub fn run(ui: &Ui, template: &Template, owner: HWND, handler: &mut dyn Handler) -> isize {
    let bytes = template.build(&ui.metrics);
    let context = Context {
        ui,
        template,
        handler: RefCell::new(handler),
        modeless: false,
        scene: RefCell::new(None),
        ready: Cell::new(false),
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
        template,
        handler: RefCell::new(handler),
        modeless: true,
        scene: RefCell::new(None),
        ready: Cell::new(false),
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

fn get_window_long(window: HWND, index: i32) -> isize {
    // SAFETY: a query of a window of this thread.
    unsafe { GetWindowLongPtrW(window, index) as isize }
}

/// The context of a dialog of this module, from any of its controls'
/// procedures.
///
/// # Safety
///
/// `dialog` is a window of this thread. Its user data is zero or the
/// address of the `Context` of `run`, which lives until the dialog has
/// ended; the reference must not outlive the message being handled.
unsafe fn context_of<'a>(dialog: HWND) -> Option<&'a Context<'a>> {
    if dialog.is_null() {
        return None;
    }
    let pointer = get_window_long(dialog, GWLP_USERDATA) as *const Context<'a>;
    // SAFETY: the caller's.
    unsafe { pointer.as_ref() }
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
            (lparam as *const Context<'_>).as_ref()
        } else {
            context_of(dialog)
        }
    };
    let Some(context) = context else {
        return 0;
    };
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

/// A dialog procedure's answer with a result of its own.
fn result(dialog: HWND, value: isize) -> isize {
    // SAFETY: a dialog's result slot.
    unsafe { set_window_long(dialog, DWLP_MSGRESULT as i32, value) };
    1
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
            prepare(context, dialog);
            super::set_icon(dialog);
            let focus = match context.handler.try_borrow_mut() {
                Ok(mut handler) => isize::from(handler.init(ui, dialog)),
                Err(_) => 1,
            };
            context.ready.set(true);
            update_scroll(context, dialog);
            focus
        }
        WM_ERASEBKGND => result(dialog, 1),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            // SAFETY: the dialog's own paint cycle.
            let dc = unsafe { BeginPaint(dialog, &mut paint) };
            paint_dialog(context, dc, paint.rcPaint);
            // SAFETY: as above.
            unsafe { EndPaint(dialog, &paint) };
            1
        }
        WM_PRINTCLIENT => {
            paint_dialog(context, wparam as HDC, client(dialog));
            1
        }
        WM_CTLCOLORDLG | WM_CTLCOLORBTN | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT
        | WM_CTLCOLORLISTBOX => {
            let kind = kind_of(context, lparam as HWND);
            let back = match (message, kind) {
                (WM_CTLCOLOREDIT, _) | (WM_CTLCOLORSTATIC, Some(Kind::Field { .. })) => {
                    Brush::Field
                }
                (WM_CTLCOLORLISTBOX, Some(Kind::Nav(_))) => Brush::Background,
                (WM_CTLCOLORLISTBOX, _) => Brush::Flyout,
                _ => Brush::Background,
            };
            ui.theme.colors(wparam as HDC, back)
        }
        WM_MEASUREITEM => measure_item(context, lparam),
        WM_DRAWITEM => {
            if lparam != 0 {
                // SAFETY: WM_DRAWITEM's lparam points to a DRAWITEMSTRUCT
                // for the duration of the message.
                draw_item(context, dialog, unsafe {
                    &*(lparam as *const DRAWITEMSTRUCT)
                });
            }
            1
        }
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
            if header.code == NM_CUSTOMDRAW
                && let Some(answer) = custom_draw(context, dialog, header, lparam)
            {
                return result(dialog, answer);
            }
            let answer = match context.handler.try_borrow_mut() {
                Ok(mut handler) => handler.notify(ui, dialog, header, lparam),
                Err(_) => None,
            };
            match answer {
                Some(value) => result(dialog, value),
                None => 0,
            }
        }
        WM_TIMER if wparam == RELAYOUT_TIMER => {
            relayout(context, dialog);
            1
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
            update_scroll(context, dialog);
            // Not before `init`: `prepare` sizes the dialog first.
            if context.ready.get()
                && let Ok(mut handler) = context.handler.try_borrow_mut()
            {
                handler.resized(ui, dialog);
            }
            0
        }
        WM_DPICHANGED => {
            if lparam != 0 {
                // SAFETY: WM_DPICHANGED's lparam points to the suggested
                // window rectangle for the duration of the message.
                let suggested = unsafe { *(lparam as *const RECT) };
                dpi_changed(context, dialog, u32::from(high_word(wparam)), suggested);
            }
            // The icons at the sizes for the new scale.
            super::set_icon(dialog);
            1
        }
        WM_GETMINMAXINFO => {
            let min = context.handler.try_borrow().ok().and_then(|h| h.min_size());
            if let (Some((cx, cy)), true) = (min, lparam != 0) {
                let dpi = dpi(dialog);
                let frame = super::frame_size(dialog);
                // SAFETY: lparam points to the MINMAXINFO to fill in.
                let info = unsafe { &mut *(lparam as *mut MINMAXINFO) };
                info.ptMinTrackSize.x = scale(cx, dpi) + frame.0;
                info.ptMinTrackSize.y = scale(cy, dpi) + frame.1;
                return 1;
            }
            0
        }
        WM_VSCROLL if context.template.scrolls => {
            scroll_by_bar(context, dialog, low_word(wparam));
            1
        }
        WM_MOUSEWHEEL if context.template.scrolls => {
            let delta = i32::from(high_word(wparam) as i16);
            let mut lines: u32 = 3;
            // SAFETY: the value is a UINT, written to a valid location.
            unsafe {
                SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&raw mut lines).cast(), 0)
            };
            let lines = lines.clamp(1, 20) as i32;
            let step = scale(16, dpi(dialog)) * lines;
            let now = scene_value(context, |scene| scene.scroll).unwrap_or(0);
            scroll_to(context, dialog, now - delta * step / 120);
            result(dialog, 0)
        }
        WM_LBUTTONDOWN => {
            // A click on a field's frame, around the field: into the field.
            let point = POINT {
                x: i32::from(low_word(lparam as usize) as i16),
                y: i32::from(high_word(lparam as usize) as i16),
            };
            let field = scene_value(context, |scene| {
                scene
                    .children
                    .iter()
                    .find(|c| {
                        matches!(c.kind, Kind::Field { .. })
                            && look::shown(c.window)
                            && look::enabled(c.window)
                            && contains(&c.frame, point)
                    })
                    .map(|c| c.window)
            })
            .flatten();
            if let Some(field) = field {
                // SAFETY: a control of this dialog.
                unsafe { SetFocus(field) };
            }
            0
        }
        _ => 0,
    }
}

fn contains(rect: &RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

fn client(window: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: the rectangle is valid for writing.
    unsafe { GetClientRect(window, &mut rect) };
    rect
}

/// The DPI of a window (96 if it cannot be told).
pub fn dpi(window: HWND) -> u32 {
    // SAFETY: a query of a window.
    let dpi = unsafe { GetDpiForWindow(window) };
    if dpi == 0 { 96 } else { dpi }
}

/// `value` pixels at 96 DPI, at the DPI of `dialog`.
pub fn px(dialog: HWND, value: i32) -> i32 {
    scale(value, dpi(dialog))
}

fn scene_value<T>(context: &Context<'_>, f: impl FnOnce(&Scene) -> T) -> Option<T> {
    context.scene.try_borrow().ok()?.as_ref().map(f)
}

fn kind_of(context: &Context<'_>, window: HWND) -> Option<Kind> {
    scene_value(context, |scene| scene.child(window).map(|c| c.kind)).flatten()
}

/// What a control of the template is, for its drawing.
fn kind(control: &Control) -> Kind {
    match control.look {
        Look::Text(kind) => text_kind(control, kind),
        Look::Switch => Kind::Switch,
        Look::CardButton { icon, chevron } => Kind::CardButton { icon, chevron },
        Look::Nav(icons) => Kind::Nav(icons),
        Look::Plain => match control.class {
            STATIC => text_kind(control, TextKind::Body),
            BUTTON => match (control.style & BS_TYPEMASK as u32) as i32 {
                BS_PUSHBUTTON => Kind::Button { accent: false },
                BS_DEFPUSHBUTTON => Kind::Button { accent: true },
                BS_AUTOCHECKBOX | BS_CHECKBOX => Kind::CheckBox,
                _ => Kind::Other,
            },
            EDIT => Kind::Field {
                multiline: control.style & ES_MULTILINE as u32 != 0,
            },
            COMBOBOX => Kind::Combo,
            LIST_VIEW => Kind::List,
            PROGRESS => Kind::Progress,
            _ => Kind::Other,
        },
    }
}

fn text_kind(control: &Control, kind: TextKind) -> Kind {
    Kind::Text {
        kind,
        prefix: control.style & SS_NOPREFIX == 0,
        wrap: kind != TextKind::Title && control.style & SS_TYPEMASK != SS_LEFTNOWORDWRAP,
    }
}

fn design(rect: [i32; 4]) -> [i32; 4] {
    let [x, y, cx, cy] = rect;
    [x, y, x + cx, y + cy]
}

/// Prepares a dialog that has just been made: its controls' looks,
/// fonts and places, its size and its title bar.
fn prepare(context: &Context<'_>, dialog: HWND) {
    let ui = context.ui;
    let template = context.template;
    // SAFETY: plain calls on the dialog and its controls, on this thread.
    unsafe { SetDialogDpiChangeBehavior(dialog, DDC_DISABLE_ALL, DDC_DISABLE_ALL) };
    let dpi = dpi(dialog);
    // The dialog manager makes the controls in the template's order, which
    // is their order among the dialog's children.
    let mut children = Vec::new();
    // SAFETY: as above.
    let mut window = unsafe { GetWindow(dialog, GW_CHILD) };
    for control in &template.controls {
        // SAFETY: as above.
        if window.is_null() || unsafe { GetDlgCtrlID(window) } as u16 != control.id {
            break;
        }
        let kind = kind(control);
        let behaviour = DCDC_DISABLE_FONT_UPDATE | DCDC_DISABLE_RELAYOUT;
        // SAFETY: as above.
        unsafe { SetDialogControlDpiChangeBehavior(window, behaviour, behaviour) };
        match kind {
            Kind::Field { multiline: true } => ui.theme.prepare(window, Prepare::Field),
            Kind::Combo => ui.theme.prepare(window, Prepare::Combo),
            Kind::List => ui.theme.prepare(window, Prepare::List),
            _ => {}
        }
        if kind != Kind::Other {
            subclass(window);
        }
        children.push(Child {
            window,
            id: control.id,
            kind,
            design: design(control.rect),
            frame: RECT::default(),
            card: control.card,
            pinned: control.pinned || !template.scrolls,
            cue_of: None,
        });
        // SAFETY: as above.
        window = unsafe { GetWindow(window, GW_HWNDNEXT) };
    }
    for (index, control) in template.controls.iter().enumerate() {
        if let Some(id) = control.cue_of {
            let target = children.iter().find(|c| c.id == id).map(|c| c.window);
            if let Some(child) = children.get_mut(index) {
                child.cue_of = target;
            }
        }
    }
    let cards = template
        .cards
        .iter()
        .map(|card| Card {
            design: design(card.rect),
            frame: RECT::default(),
            icon: card.icon,
        })
        .collect();
    let mut scene = Scene {
        dpi,
        fonts: Fonts::new(dpi, ui.metrics.faces()),
        children,
        cards,
        footer: template.footer,
        scroll: 0,
        content: 0,
    };
    arrange(&mut scene);
    *context.scene.borrow_mut() = Some(scene);
    apply_fonts(context);
    place_windows(context, dialog);
    fit_window(context, dialog, dpi, None);
    ui.theme.apply(dialog);
}

/// Every control's frame at the scene's DPI, from the template.
fn arrange(scene: &mut Scene) {
    let dpi = scene.dpi;
    let scroll = scene.scroll;
    let to_device = |design: [i32; 4], dy: i32| RECT {
        left: scale(design[0], dpi),
        top: scale(design[1], dpi) - dy,
        right: scale(design[2], dpi),
        bottom: scale(design[3], dpi) - dy,
    };
    for child in &mut scene.children {
        child.frame = to_device(child.design, if child.pinned { 0 } else { scroll });
    }
    for card in &mut scene.cards {
        card.frame = to_device(card.design, scroll);
    }
}

/// Gives every control the font of its kind, and the sizes that go with
/// it.
fn apply_fonts(context: &Context<'_>) {
    let (work, dpi, line) = {
        let Ok(scene) = context.scene.try_borrow() else {
            return;
        };
        let Some(scene) = scene.as_ref() else {
            return;
        };
        let fonts = &scene.fonts;
        let mut work = Vec::new();
        for child in &scene.children {
            let font = match child.kind {
                Kind::Text { kind, .. } => fonts.of(kind),
                Kind::Other => continue,
                _ => fonts.body,
            };
            work.push((child.window, child.kind, font, child.frame));
        }
        (work, scene.dpi, fonts.line)
    };
    let px = |v| scale(v, dpi);
    let hair = px(1).max(1);
    for (window, kind, font, frame) in work {
        // SAFETY: messages to controls of this dialog; the fonts live in
        // the scene until the controls have been given the next ones.
        unsafe {
            SendMessageW(window, WM_SETFONT, font as WPARAM, 0);
            match kind {
                Kind::Combo => {
                    let field = (frame.bottom - frame.top) + 2 * px(FOCUS) - 6;
                    SendMessageW(
                        window,
                        CB_SETITEMHEIGHT,
                        usize::MAX,
                        field.max(line) as LPARAM,
                    );
                    SendMessageW(window, CB_SETITEMHEIGHT, 0, px(LIST_ITEM) as LPARAM);
                }
                Kind::Nav(_) => {
                    SendMessageW(window, LB_SETITEMHEIGHT, 0, px(NAV_ITEM) as LPARAM);
                }
                Kind::Field { multiline } => {
                    let left = (px(10) - hair).max(0) as u32;
                    let right = if multiline { px(4) } else { px(10) - hair }.max(0) as u32;
                    SendMessageW(
                        window,
                        EM_SETMARGINS,
                        (EC_LEFTMARGIN | EC_RIGHTMARGIN) as WPARAM,
                        ((right << 16) | (left & 0xFFFF)) as LPARAM,
                    );
                }
                _ => {}
            }
        }
    }
}

/// The window of a control drawn in `frame`.
fn window_rect(scene: &Scene, child: &Child) -> RECT {
    let px = |v| scale(v, scene.dpi);
    let hair = px(1).max(1);
    let f = child.frame;
    let outset = |by: i32| RECT {
        left: f.left - by,
        top: f.top - by,
        right: f.right + by,
        bottom: f.bottom + by,
    };
    match child.kind {
        Kind::Button { .. } | Kind::CheckBox | Kind::Switch => outset(px(FOCUS)),
        Kind::Combo => {
            let mut rect = outset(px(FOCUS));
            rect.bottom += px(DROP_DOWN);
            rect
        }
        Kind::Field { multiline: false } => {
            let height = scene.fonts.line + 2;
            let top = f.top + ((f.bottom - f.top) - height) / 2;
            RECT {
                left: f.left + hair,
                top,
                right: f.right - hair,
                bottom: top + height,
            }
        }
        Kind::Field { multiline: true } => RECT {
            left: f.left + hair,
            top: f.top + px(5),
            right: f.right - hair,
            bottom: f.bottom - px(5),
        },
        Kind::List => outset(-(hair + 1)),
        _ => f,
    }
}

/// Moves every control to its place.
fn place_windows(context: &Context<'_>, dialog: HWND) {
    let moves: Vec<(HWND, RECT)> = match context.scene.try_borrow() {
        Ok(scene) => match scene.as_ref() {
            Some(scene) => scene
                .children
                .iter()
                .filter(|c| c.kind != Kind::Other || c.design != [0, 0, 0, 0])
                .map(|c| (c.window, window_rect(scene, c)))
                .collect(),
            None => return,
        },
        Err(_) => return,
    };
    for (window, rect) in moves {
        // SAFETY: controls of this dialog.
        unsafe {
            SetWindowPos(
                window,
                null_mut(),
                rect.left,
                rect.top,
                (rect.right - rect.left).max(0),
                (rect.bottom - rect.top).max(0),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW,
            );
        }
    }
    redraw(dialog);
}

fn redraw(dialog: HWND) {
    // SAFETY: the dialog and its controls are repainted.
    unsafe {
        RedrawWindow(dialog, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}

/// Sizes the dialog for its template at `dpi`: at `at` (the rectangle
/// Windows suggests after a change of DPI), or centred on its owner
/// (`over_owner`) or display.
fn fit_window(context: &Context<'_>, dialog: HWND, dpi: u32, at: Option<RECT>) {
    let template = context.template;
    let style = get_window_long(dialog, GWL_STYLE) as u32;
    let ex_style = get_window_long(dialog, GWL_EXSTYLE) as u32;
    let mut size = RECT {
        left: 0,
        top: 0,
        right: scale(template.cx, dpi),
        bottom: scale(template.cy, dpi),
    };
    // SAFETY: a query on the dialog.
    let owner = if template.over_owner {
        unsafe { GetWindow(dialog, GW_OWNER) }
    } else {
        null_mut()
    };
    // SAFETY: plain queries on the display of the dialog, or of its owner.
    let work = unsafe {
        let monitor = MonitorFromWindow(
            if owner.is_null() { dialog } else { owner },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info);
        info.rcWork
    };
    let frame = {
        let mut outer = RECT::default();
        // SAFETY: the rectangle is valid for writing.
        unsafe { AdjustWindowRectExForDpi(&mut outer, style, 0, ex_style, dpi) };
        (outer.right - outer.left, outer.bottom - outer.top)
    };
    if template.scrolls {
        // No taller than the display: the content scrolls.
        let room = (work.bottom - work.top) - frame.1;
        size.bottom = size.bottom.min(room).max(scale(320, dpi));
    }
    let (width, height) = (size.right + frame.0, size.bottom + frame.1);
    let resizable = style & WS_THICKFRAME != 0;
    let (x, y, width, height) = match at {
        Some(at) if resizable => (at.left, at.top, at.right - at.left, at.bottom - at.top),
        Some(at) => (at.left, at.top, width, height),
        None if !owner.is_null() => {
            let mut over = RECT::default();
            // SAFETY: the rectangle is valid for writing.
            unsafe { GetWindowRect(owner, &mut over) };
            let x = over.left + ((over.right - over.left) - width) / 2;
            let y = over.top + ((over.bottom - over.top) - height) / 2;
            // On the display, whole if it fits.
            (
                x.min(work.right - width).max(work.left),
                y.min(work.bottom - height).max(work.top),
                width,
                height,
            )
        }
        None => (
            (work.left + ((work.right - work.left) - width) / 2).max(work.left),
            (work.top + ((work.bottom - work.top) - height) / 2).max(work.top),
            width,
            height,
        ),
    };
    // SAFETY: the dialog of this thread.
    unsafe {
        SetWindowPos(
            dialog,
            null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn dpi_changed(context: &Context<'_>, dialog: HWND, dpi: u32, suggested: RECT) {
    let dpi = if dpi == 0 { 96 } else { dpi };
    let old = {
        let Ok(mut scene) = context.scene.try_borrow_mut() else {
            return;
        };
        let Some(scene) = scene.as_mut() else {
            return;
        };
        let fonts = Fonts::new(dpi, context.ui.metrics.faces());
        let old = std::mem::replace(&mut scene.fonts, fonts);
        scene.scroll = scene.scroll * dpi as i32 / scene.dpi.max(1) as i32;
        scene.dpi = dpi;
        arrange(scene);
        old
    };
    apply_fonts(context);
    // The controls have their new fonts: the old ones can go.
    drop(old);
    place_windows(context, dialog);
    fit_window(context, dialog, dpi, Some(suggested));
    update_scroll(context, dialog);
    // A dialog that lays itself out does so again at the new DPI, even if
    // its size in pixels happens to be the same; if its handler is busy
    // (a dialog of its own is open), as soon as it is free.
    if context.ready.get() {
        match context.handler.try_borrow_mut() {
            Ok(mut handler) => handler.resized(context.ui, dialog),
            // SAFETY: a timer of this dialog, on this thread.
            Err(_) => unsafe {
                SetTimer(dialog, RELAYOUT_TIMER, 250, None);
            },
        }
    }
    redraw(dialog);
}

/// The relayout that waited for a busy handler.
fn relayout(context: &Context<'_>, dialog: HWND) {
    if let Ok(mut handler) = context.handler.try_borrow_mut() {
        // SAFETY: the timer `dpi_changed` set.
        unsafe { KillTimer(dialog, RELAYOUT_TIMER) };
        handler.resized(context.ui, dialog);
        redraw(dialog);
    }
}

/// Places a control of a dialog that lays itself out (in `resized`):
/// `frame` is the control as it is drawn, in pixels of the client area.
pub fn place(dialog: HWND, id: u16, frame: RECT) {
    // SAFETY: called by a handler of a dialog of this module.
    let Some(context) = (unsafe { context_of(dialog) }) else {
        return;
    };
    let rect = {
        let Ok(mut scene) = context.scene.try_borrow_mut() else {
            return;
        };
        let Some(scene) = scene.as_mut() else {
            return;
        };
        let Some(index) = scene.children.iter().position(|c| c.id == id) else {
            return;
        };
        scene.children[index].frame = frame;
        let child = &scene.children[index];
        (child.window, window_rect(scene, child))
    };
    let (window, rect) = rect;
    // SAFETY: a control of this dialog.
    unsafe {
        SetWindowPos(
            window,
            null_mut(),
            rect.left,
            rect.top,
            (rect.right - rect.left).max(1),
            (rect.bottom - rect.top).max(1),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// The height of a button, a field or a drop-down list in `dialog`, in
/// pixels.
pub fn control_height(dialog: HWND) -> i32 {
    // SAFETY: called by a handler of a dialog of this module.
    let context = unsafe { context_of(dialog) };
    let dpi = dpi(dialog);
    let line = context
        .and_then(|c| scene_value(c, |scene| scene.fonts.line))
        .unwrap_or(20);
    scale(CONTROL_HEIGHT, dpi).max(line + scale(12, dpi))
}

/// After a dialog has shown some controls and hidden others (a page of
/// the settings): scrolled back to the top, its scroll bar fitted to what
/// is shown, and drawn again.
pub fn content_changed(dialog: HWND) {
    // SAFETY: called by a handler of a dialog of this module.
    let Some(context) = (unsafe { context_of(dialog) }) else {
        return;
    };
    scroll_to(context, dialog, 0);
    update_scroll(context, dialog);
    redraw(dialog);
}

/// The scroll bar, fitted to what is shown now.
fn update_scroll(context: &Context<'_>, dialog: HWND) {
    if !context.template.scrolls {
        return;
    }
    let page = client(dialog).bottom;
    let (content, scroll) = {
        let Ok(mut scene) = context.scene.try_borrow_mut() else {
            return;
        };
        let Some(scene) = scene.as_mut() else {
            return;
        };
        let mut bottom = 0;
        for child in &scene.children {
            if !child.pinned && look::shown(child.window) {
                bottom = bottom.max(child.frame.bottom + scene.scroll);
            }
        }
        for (index, card) in scene.cards.iter().enumerate() {
            if scene.card_shown(index) {
                bottom = bottom.max(card.frame.bottom + scene.scroll);
            }
        }
        scene.content = bottom + scene.px(24);
        (scene.content, scene.scroll)
    };
    let info = SCROLLINFO {
        cbSize: size_of::<SCROLLINFO>() as u32,
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
        nMin: 0,
        nMax: (content - 1).max(0),
        nPage: page.max(0) as u32,
        nPos: scroll,
        nTrackPos: 0,
    };
    // SAFETY: the dialog's own scroll bar, with a complete structure.
    unsafe { SetScrollInfo(dialog, SB_VERT, &info, 1) };
    if scroll > (content - page).max(0) {
        scroll_to(context, dialog, content - page);
    }
}

/// Scrolls the content to `target` pixels from its top.
fn scroll_to(context: &Context<'_>, dialog: HWND, target: i32) {
    if !context.template.scrolls {
        return;
    }
    let page = client(dialog).bottom;
    let moved = {
        let Ok(mut scene) = context.scene.try_borrow_mut() else {
            return;
        };
        let Some(scene) = scene.as_mut() else {
            return;
        };
        let target = target.clamp(0, (scene.content - page).max(0));
        let delta = target - scene.scroll;
        if delta == 0 {
            return;
        }
        scene.scroll = target;
        for child in scene.children.iter_mut().filter(|c| !c.pinned) {
            child.frame.top -= delta;
            child.frame.bottom -= delta;
        }
        for card in &mut scene.cards {
            card.frame.top -= delta;
            card.frame.bottom -= delta;
        }
        target
    };
    place_windows(context, dialog);
    let info = SCROLLINFO {
        cbSize: size_of::<SCROLLINFO>() as u32,
        fMask: SIF_POS,
        nPos: moved,
        ..Default::default()
    };
    // SAFETY: the dialog's own scroll bar; the dialog and its controls are
    // repainted at once.
    unsafe {
        SetScrollInfo(dialog, SB_VERT, &info, 1);
        RedrawWindow(
            dialog,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
}

fn scroll_by_bar(context: &Context<'_>, dialog: HWND, code: u16) {
    let page = client(dialog).bottom;
    let line = px(dialog, 40);
    let now = scene_value(context, |scene| scene.scroll).unwrap_or(0);
    let target = match i32::from(code) {
        SB_LINEUP => now - line,
        SB_LINEDOWN => now + line,
        SB_PAGEUP => now - (page - line).max(line),
        SB_PAGEDOWN => now + (page - line).max(line),
        SB_TOP => 0,
        SB_BOTTOM => i32::MAX / 2,
        SB_THUMBTRACK | SB_THUMBPOSITION => {
            let mut info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_TRACKPOS,
                ..Default::default()
            };
            // SAFETY: the dialog's own scroll bar, with a structure valid
            // for writing.
            unsafe { GetScrollInfo(dialog, SB_VERT, &mut info) };
            info.nTrackPos
        }
        _ => return,
    };
    scroll_to(context, dialog, target);
}

/// Scrolls a control that got the focus into view, with its card.
fn ensure_visible(context: &Context<'_>, dialog: HWND, window: HWND) {
    if !context.template.scrolls {
        return;
    }
    let page = client(dialog).bottom;
    let target = scene_value(context, |scene| {
        let child = scene.child(window)?;
        if child.pinned {
            return None;
        }
        let rect = child
            .card
            .and_then(|card| scene.cards.get(card))
            .map_or(child.frame, |card| card.frame);
        let margin = scene.px(12);
        if rect.top < margin {
            Some(scene.scroll + rect.top - margin)
        } else if rect.bottom > page - margin {
            let down = rect.bottom - (page - margin);
            // Never so far that its top goes out of view.
            Some(scene.scroll + down.min((rect.top - margin).max(0)))
        } else {
            None
        }
    })
    .flatten();
    if let Some(target) = target {
        scroll_to(context, dialog, target);
    }
}

/// Paints `area` of the dialog's client area.
fn paint_dialog(context: &Context<'_>, dc: HDC, area: RECT) {
    let Ok(scene) = context.scene.try_borrow() else {
        return;
    };
    let Some(scene) = scene.as_ref() else {
        return;
    };
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if width <= 0 || height <= 0 {
        return;
    }
    let Some(mut surface) = Surface::new(width, height) else {
        return;
    };
    let paint = Paint {
        palette: &context.ui.theme.palette,
        scene,
        lang: context.ui.lang,
    };
    look::paint_backdrop(&paint, &mut surface, (area.left, area.top));
    surface.copy_to(dc, area.left, area.top);
}

/// Where a control's client area is in the dialog's.
fn origin(window: HWND, dialog: HWND) -> (i32, i32) {
    let mut point = [POINT { x: 0, y: 0 }];
    // SAFETY: one point, converted between two windows of this thread.
    unsafe { MapWindowPoints(window, dialog, point.as_mut_ptr(), 1) };
    (point[0].x, point[0].y)
}

fn window_text(window: HWND) -> String {
    // SAFETY: the buffer has room for the length and the terminator.
    unsafe {
        let len = GetWindowTextLengthW(window).max(0) as usize;
        let mut buffer = vec![0u16; len + 1];
        let got = GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32).max(0);
        String::from_utf16_lossy(&buffer[..got as usize])
    }
}

/// Paints a label, a drop-down list or a progress bar.
fn paint_child(context: &Context<'_>, dialog: HWND, window: HWND, dc: HDC) {
    let Ok(scene) = context.scene.try_borrow() else {
        return;
    };
    let Some(scene) = scene.as_ref() else {
        return;
    };
    let Some(child) = scene.child(window) else {
        return;
    };
    let rect = client(window);
    let Some(mut surface) = Surface::new(rect.right, rect.bottom) else {
        return;
    };
    let paint = Paint {
        palette: &context.ui.theme.palette,
        scene,
        lang: context.ui.lang,
    };
    look::paint_backdrop(&paint, &mut surface, origin(window, dialog));
    let (focus, accel) = look::cues(window);
    // SAFETY: a query of this thread's focus.
    let focused = unsafe { GetFocus() } == window;
    let mut state = State {
        enabled: look::enabled(window),
        focus: focused && focus,
        accel,
        ..State::default()
    };
    match child.kind {
        Kind::Text { kind, wrap, .. } => {
            state.enabled &= child.card.is_none_or(|card| scene.card_enabled(card));
            let (text, kind) = match child.cue_of {
                Some(other) => (
                    window_text(other),
                    Kind::Text {
                        kind,
                        prefix: true,
                        wrap,
                    },
                ),
                None => (window_text(window), child.kind),
            };
            look::paint_text(&paint, &mut surface, kind, &text, state);
        }
        Kind::Combo => {
            // SAFETY: a query of the control.
            let open = unsafe { SendMessageW(window, CB_GETDROPPEDSTATE, 0, 0) } != 0;
            look::paint_combo(&paint, &mut surface, window, open, state);
        }
        Kind::Progress => {
            let mut range = PBRANGE::default();
            // SAFETY: queries of the progress bar, with a structure valid
            // for writing.
            let position = unsafe {
                SendMessageW(window, PBM_GETRANGE, 0, (&raw mut range) as LPARAM);
                SendMessageW(window, PBM_GETPOS, 0, 0)
            } as i32;
            let span = (range.iHigh - range.iLow).max(1);
            let done = (position - range.iLow) as f32 / span as f32;
            look::paint_progress(&paint, &mut surface, done, state.enabled);
        }
        _ => return,
    }
    surface.copy_to(dc, 0, 0);
}

/// Draws a button on its `NM_CUSTOMDRAW`.
fn custom_draw(
    context: &Context<'_>,
    dialog: HWND,
    header: &NMHDR,
    lparam: LPARAM,
) -> Option<isize> {
    let kind = kind_of(context, header.hwndFrom)?;
    if !kind.custom_drawn() {
        return None;
    }
    // SAFETY: NM_CUSTOMDRAW from a button carries an NMCUSTOMDRAW, valid
    // for the duration of the message.
    let draw = unsafe { &*(lparam as *const NMCUSTOMDRAW) };
    if draw.dwDrawStage != CDDS_PREPAINT {
        return Some(CDRF_DODEFAULT as isize);
    }
    let window = header.hwndFrom;
    let scene = context.scene.try_borrow().ok()?;
    let scene = scene.as_ref()?;
    let rect = draw.rc;
    let mut surface = Surface::new(rect.right - rect.left, rect.bottom - rect.top)?;
    let paint = Paint {
        palette: &context.ui.theme.palette,
        scene,
        lang: context.ui.lang,
    };
    let (origin_x, origin_y) = origin(window, dialog);
    look::paint_backdrop(
        &paint,
        &mut surface,
        (origin_x + rect.left, origin_y + rect.top),
    );
    let (focus, accel) = look::cues(window);
    // SAFETY: a query of this thread's focus.
    let focused = unsafe { GetFocus() } == window;
    let flags = draw.uItemState;
    let state = State {
        hot: flags & CDIS_HOT != 0,
        pressed: flags & CDIS_SELECTED != 0,
        enabled: flags & CDIS_DISABLED == 0,
        focus: focused && focus,
        accel,
    };
    let text = window_text(window);
    match kind {
        Kind::Button { accent } => look::paint_button(&paint, &mut surface, &text, accent, state),
        Kind::CheckBox | Kind::Switch => {
            // SAFETY: a query of the check box.
            let on = unsafe { SendMessageW(window, BM_GETCHECK, 0, 0) } == 1;
            if kind == Kind::Switch {
                look::paint_switch(&paint, &mut surface, on, state);
            } else {
                look::paint_check_box(&paint, &mut surface, &text, on, state);
            }
        }
        Kind::CardButton { icon, chevron } => {
            look::paint_card_button(&paint, &mut surface, &text, icon, chevron, state);
        }
        _ => return Some(CDRF_DODEFAULT as isize),
    }
    surface.copy_to(draw.hdc, rect.left, rect.top);
    Some(CDRF_SKIPDEFAULT as isize)
}

fn measure_item(context: &Context<'_>, lparam: LPARAM) -> isize {
    if lparam == 0 {
        return 0;
    }
    // SAFETY: WM_MEASUREITEM's lparam points to a MEASUREITEMSTRUCT for the
    // duration of the message.
    let item = unsafe { &mut *(lparam as *mut MEASUREITEMSTRUCT) };
    let height = scene_value(context, |scene| {
        let child = scene
            .children
            .iter()
            .find(|c| u32::from(c.id) == item.CtlID)?;
        Some(match (item.CtlType, child.kind) {
            (ODT_LISTBOX, _) => scene.px(NAV_ITEM),
            (ODT_COMBOBOX, _) if item.itemID == u32::MAX => {
                (child.frame.bottom - child.frame.top) + 2 * scene.px(FOCUS) - 6
            }
            _ => scene.px(LIST_ITEM),
        })
    })
    .flatten();
    match height {
        Some(height) => {
            item.itemHeight = height.max(1) as u32;
            1
        }
        None => 0,
    }
}

fn draw_item(context: &Context<'_>, dialog: HWND, item: &DRAWITEMSTRUCT) {
    if item.itemID == u32::MAX {
        return;
    }
    if item.CtlType == ODT_COMBOBOX && item.itemState & ODS_COMBOBOXEDIT != 0 {
        // The closed list's value, which the control may draw by itself
        // when it changes: drawn whole again instead.
        // SAFETY: a control of this dialog.
        unsafe { InvalidateRect(item.hwndItem, null(), 0) };
        return;
    }
    let _ = dialog;
    let Ok(scene) = context.scene.try_borrow() else {
        return;
    };
    let Some(scene) = scene.as_ref() else {
        return;
    };
    let rect = item.rcItem;
    let Some(mut surface) = Surface::new(rect.right - rect.left, rect.bottom - rect.top) else {
        return;
    };
    let paint = Paint {
        palette: &context.ui.theme.palette,
        scene,
        lang: context.ui.lang,
    };
    let index = item.itemID as usize;
    let selected = item.itemState & ODS_SELECTED != 0;
    match item.CtlType {
        ODT_LISTBOX => {
            let icons = match scene.child(item.hwndItem).map(|c| c.kind) {
                Some(Kind::Nav(icons)) => icons,
                _ => &[],
            };
            let focus = item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0;
            look::paint_nav_item(
                &paint,
                &mut surface,
                &look::list_text(item.hwndItem, index),
                icons.get(index).copied(),
                selected,
                focus,
            );
        }
        ODT_COMBOBOX => look::paint_combo_item(
            &paint,
            &mut surface,
            &look::combo_text(item.hwndItem, index),
            selected,
            item.itemState & ODS_DISABLED == 0,
        ),
        _ => return,
    }
    surface.copy_to(item.hDC, rect.left, rect.top);
}

/// Puts [`child_procedure`] in front of a control's window procedure. The
/// original is kept in the control's user data (the application's to use;
/// Windows' controls do not), where the new one finds it.
fn subclass(control: HWND) {
    let original = get_window_long(control, GWLP_WNDPROC);
    let procedure: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
        child_procedure;
    // SAFETY: a control of this thread; a window procedure of the right
    // type.
    unsafe {
        set_window_long(control, GWLP_USERDATA, original);
        set_window_long(control, GWLP_WNDPROC, procedure as usize as isize);
    }
}

/// The window procedure `subclass` replaced.
fn original(control: HWND) -> WNDPROC {
    let original = get_window_long(control, GWLP_USERDATA);
    // SAFETY: the user data is a window procedure (`subclass`), or zero,
    // which is `None`.
    unsafe { core::mem::transmute::<isize, WNDPROC>(original) }
}

unsafe extern "system" fn child_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let original = original(window);
    if original.is_none() {
        // SAFETY: the default handling.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    if message == WM_NCDESTROY {
        // The control is going: its own procedure back, then its last
        // message.
        // SAFETY: a control of this thread.
        unsafe {
            set_window_long(window, GWLP_WNDPROC, get_window_long(window, GWLP_USERDATA));
            set_window_long(window, GWLP_USERDATA, 0);
            return CallWindowProcW(original, window, message, wparam, lparam);
        }
    }
    // A panic must not unwind into Windows: the control's own procedure
    // handles the message instead.
    match std::panic::catch_unwind(AssertUnwindSafe(|| {
        child_message(window, original, message, wparam, lparam)
    })) {
        Ok(result) => result,
        // SAFETY: the control's own procedure.
        Err(_) => unsafe { CallWindowProcW(original, window, message, wparam, lparam) },
    }
}

fn child_message(
    window: HWND,
    original: WNDPROC,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the control's own procedure, for what is not handled here.
    let call = || unsafe { CallWindowProcW(original, window, message, wparam, lparam) };
    // SAFETY: plain query; the context is the dialog's, alive while its
    // controls get messages.
    let dialog = unsafe { GetParent(window) };
    let Some(context) = (unsafe { context_of(dialog) }) else {
        return call();
    };
    let Some(kind) = kind_of(context, window) else {
        return call();
    };
    match message {
        WM_PAINT if kind.paints() => {
            let mut paint = PAINTSTRUCT::default();
            // SAFETY: the control's own paint cycle.
            let dc = unsafe { BeginPaint(window, &mut paint) };
            paint_child(context, dialog, window, dc);
            // SAFETY: as above.
            unsafe { EndPaint(window, &paint) };
            return 0;
        }
        WM_PRINTCLIENT if kind.paints() => {
            paint_child(context, dialog, window, wparam as HDC);
            return 0;
        }
        WM_ERASEBKGND if kind.paints() => return 1,
        // A label paints itself at once, in Windows' way, when its text
        // changes or it is enabled or disabled, and our WM_PAINT paints it
        // again after: a flash, on a card in the wrong colour. The text is
        // kept (and the change told to screen readers) by the default
        // procedure, as the label's own would; only the drawing is ours.
        WM_SETTEXT | WM_ENABLE if matches!(kind, Kind::Text { .. }) => {
            // SAFETY: the default handling of the message.
            let result = unsafe { DefWindowProcW(window, message, wparam, lparam) };
            if message == WM_ENABLE {
                card_changed(context, dialog, window);
            }
            // SAFETY: a control of this dialog.
            unsafe { InvalidateRect(window, null(), 0) };
            return result;
        }
        WM_MOUSEWHEEL
            if kind == Kind::Combo
                && context.template.scrolls
                // SAFETY: a query of the control.
                && unsafe { SendMessageW(window, CB_GETDROPPEDSTATE, 0, 0) } == 0 =>
        {
            // The wheel over a closed list scrolls the page; it does not
            // change the setting.
            // SAFETY: the dialog of this control.
            unsafe { SendMessageW(dialog, WM_MOUSEWHEEL, wparam, lparam) };
            return 0;
        }
        _ => {}
    }
    let result = call();
    let invalidate = |target: HWND, rect: Option<RECT>| {
        // SAFETY: windows of this dialog.
        unsafe {
            InvalidateRect(
                target,
                rect.as_ref().map_or(null(), |r| r as *const RECT),
                0,
            );
        }
    };
    match message {
        WM_SETFOCUS | WM_KILLFOCUS => {
            // Scrolled into view when the focus moved within the dialog by
            // the keyboard: not on a click (the control would move from
            // under the pointer and the click be lost), and not when the
            // dialog is activated again (the page stays where the user
            // left it).
            let from = wparam as HWND;
            // SAFETY: plain queries.
            let by_keyboard = unsafe {
                !from.is_null()
                    && IsChild(dialog, from) != 0
                    && GetKeyState(i32::from(VK_LBUTTON)) >= 0
            };
            if message == WM_SETFOCUS && by_keyboard {
                ensure_visible(context, dialog, window);
            }
            if kind.framed() {
                // The frame's lower edge shows the focus.
                if let Some(frame) = scene_value(context, |s| s.child(window).map(|c| c.frame)) {
                    invalidate(dialog, frame);
                }
            } else if kind.paints() {
                invalidate(window, None);
            }
        }
        WM_ENABLE => {
            card_changed(context, dialog, window);
            if kind.paints() {
                invalidate(window, None);
            }
        }
        WM_SETTEXT | WM_UPDATEUISTATE if kind.paints() => invalidate(window, None),
        CB_SETCURSEL | CB_RESETCONTENT if kind == Kind::Combo => invalidate(window, None),
        PBM_SETPOS | PBM_DELTAPOS | PBM_STEPIT | PBM_SETRANGE | PBM_SETRANGE32
            if kind == Kind::Progress =>
        {
            invalidate(window, None);
        }
        _ => {}
    }
    result
}

/// A control was enabled or disabled: its card's labels and icon are grey
/// with it, so the card is drawn again.
fn card_changed(context: &Context<'_>, dialog: HWND, window: HWND) {
    let area = scene_value(context, |scene| {
        let child = scene.child(window)?;
        Some(
            child
                .card
                .and_then(|card| scene.cards.get(card))
                .map_or(child.frame, |card| card.frame),
        )
    })
    .flatten();
    if let Some(area) = area {
        // SAFETY: the dialog and its controls in that area.
        unsafe {
            RedrawWindow(dialog, &area, null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads a DLGTEMPLATEEX as Windows documents it and returns each
    /// control's id and title, or where it went wrong.
    fn read_template(units: &[u16]) -> Result<Vec<(u32, Vec<u16>)>, String> {
        let mut at = 0usize;
        let unit = |at: &mut usize| -> Result<u16, String> {
            let value = *units.get(*at).ok_or(format!("read past the end at {at}"))?;
            *at += 1;
            Ok(value)
        };
        let dword = |at: &mut usize| -> Result<u32, String> {
            Ok(u32::from(unit(at)?) | (u32::from(unit(at)?) << 16))
        };
        // A string, or 0xFFFF and a number, or nothing.
        let sz_or_ord = |at: &mut usize| -> Result<Vec<u16>, String> {
            let first = unit(at)?;
            if first == 0xFFFF {
                return Ok(vec![0xFFFF, unit(at)?]);
            }
            let mut text = Vec::new();
            let mut next = first;
            while next != 0 {
                text.push(next);
                next = unit(at)?;
            }
            Ok(text)
        };
        assert_eq!((unit(&mut at)?, unit(&mut at)?), (1, 0xFFFF));
        dword(&mut at)?; // helpID
        dword(&mut at)?; // exStyle
        let style = dword(&mut at)?;
        let count = unit(&mut at)?;
        at += 4; // x, y, cx, cy
        sz_or_ord(&mut at)?; // menu
        sz_or_ord(&mut at)?; // class
        sz_or_ord(&mut at)?; // title
        if style & DS_SETFONT as u32 != 0 {
            at += 3; // points, weight, italic and character set
            sz_or_ord(&mut at)?;
        }
        let mut controls = Vec::new();
        for _ in 0..count {
            at = at.next_multiple_of(2);
            at += 6; // helpID, exStyle, style
            at += 4; // x, y, cx, cy
            let id = dword(&mut at)?;
            sz_or_ord(&mut at)?; // class
            let title = sz_or_ord(&mut at)?;
            let extra = unit(&mut at)?;
            at += usize::from(extra).div_ceil(2);
            controls.push((id, title));
        }
        if at.next_multiple_of(2) != units.len() {
            return Err(format!("{} units read of {}", at, units.len()));
        }
        Ok(controls)
    }

    #[test]
    fn text_that_a_template_cannot_hold_is_left_out() {
        let mut t = Template::new("title", 0, 0);
        t.add(EDIT, "\u{FFFF}ああ", 101, 0, 0, 0, 10, 10);
        t.add(STATIC, "x", 102, 0, 0, 0, 10, 10);
        t.add(EDIT, "\u{FFFF}", 103, 0, 0, 0, 10, 10);
        t.add(EDIT, "a\0b", 104, 0, 0, 0, 10, 10);
        t.add(STATIC, "語", 105, 0, 0, 0, 10, 10);
        let built = t.build(&Metrics::new());
        let units: Vec<u16> = built
            .iter()
            .flat_map(|pair| [*pair as u16, (*pair >> 16) as u16])
            .collect();
        let controls = read_template(&units).expect("the template reads as Windows reads it");
        let ids: Vec<u32> = controls.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [101, 102, 103, 104, 105]);
        let title = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(controls[0].1, title(""));
        assert_eq!(controls[1].1, title("x"));
        assert_eq!(controls[2].1, title(""));
        assert_eq!(controls[3].1, title(""));
        assert_eq!(controls[4].1, title("語"));
    }
}
