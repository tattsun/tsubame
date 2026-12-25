//! The windows' own drawing: Windows 11's look, painted over Windows' own
//! controls.
//!
//! The controls stay Windows' own (`dialog`): what they are to UI
//! Automation, to the keyboard and to input methods does not change. Only
//! how they look does. Each is painted here into a 32-bit bitmap
//! ([`Surface`]) that is then copied to the screen in one go: the shapes
//! with anti-aliased edges (`crate::draw`), the text with GDI. A control
//! first paints the part of the dialog's background it covers
//! ([`paint_backdrop`]), so that a rounded corner or the edge of a card
//! shows through around it.
//!
//! * Push buttons, check boxes, switches, and buttons that are whole
//!   cards: `NM_CUSTOMDRAW`, which a button sends before it draws itself;
//!   the answer is that it should not.
//! * Labels, drop-down lists and progress bars: their `WM_PAINT`, in a
//!   window procedure put in front of theirs (`dialog`).
//! * The list of pages and the items of an open drop-down list: owner
//!   drawn (`WM_DRAWITEM`).
//! * Text fields and lists draw their own text, in the colours of
//!   `WM_CTLCOLOR…`; their frame is part of the dialog's background.
//!
//! Sizes are WinUI's, in pixels at 96 DPI, scaled to the window's DPI; the
//! fonts' sizes follow the user's text size as well.

use core::ptr::null_mut;

use tsubame_settings::text::{Lang, T};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
    DeleteDC, DeleteObject, DrawTextW, EnumFontFamiliesExW, FW_NORMAL, FW_SEMIBOLD, GdiFlush,
    GetTextMetricsW, HBITMAP, HDC, HFONT, HGDIOBJ, LOGFONTW, SRCCOPY, SelectObject, SetBkMode,
    SetTextColor, TEXTMETRICW, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CB_GETCURSEL, CB_GETLBTEXT, CB_GETLBTEXTLEN, GWL_STYLE, GetWindowLongW, LB_GETTEXT,
    LB_GETTEXTLEN, SendMessageW, UISF_HIDEACCEL, UISF_HIDEFOCUS, WM_QUERYUISTATE, WS_VISIBLE,
};

use crate::draw::{Canvas, Palette, Rect, Rgb, cue_label, outset, shown_label};

/// Room around a control for its focus rectangle, which Windows 11 draws
/// outside the control.
pub const FOCUS: i32 = 3;
pub const RADIUS: i32 = 4;
/// The height of a button, a field or a drop-down list (more if the text is
/// larger).
pub const CONTROL_HEIGHT: i32 = 32;
pub const SWITCH_WIDTH: i32 = 40;
pub const SWITCH_HEIGHT: i32 = 20;
pub const CHECK_SIZE: i32 = 20;
/// Inside a card: the margin, and the column of its icon.
pub const CARD_PAD: i32 = 16;
pub const CARD_ICON: i32 = 20;
pub const NAV_ITEM: i32 = 36;
pub const LIST_ITEM: i32 = 32;
/// How far a drop-down list may open below its control.
pub const DROP_DOWN: i32 = 260;

const CHEVRON_DOWN: char = '\u{E70D}';
const CHEVRON_RIGHT: char = '\u{E76C}';
const CHECK_MARK: char = '\u{E73E}';

/// `value` pixels at 96 DPI, at `dpi`.
pub fn scale(value: i32, dpi: u32) -> i32 {
    let value = i64::from(value) * i64::from(dpi);
    let half = if value >= 0 { 48 } else { -48 };
    ((value + half) / 96) as i32
}

/// The styles of text, in the sizes and weights of WinUI's type ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// A page's title.
    Title,
    /// The title of a group of settings.
    Section,
    Body,
    /// Lines of body text of which the first, in the strong weight, says
    /// what is so now.
    State,
    /// What a setting does, under its name; smaller and grey.
    Help,
}

/// The faces the windows draw with, and the user's text size.
#[derive(Debug, Clone)]
pub struct Faces {
    /// NUL-terminated: the face of the message font (Yu Gothic UI on a
    /// Japanese Windows).
    pub text: Vec<u16>,
    /// NUL-terminated: Segoe Fluent Icons (Windows 11) or Segoe MDL2 Assets
    /// (Windows 10).
    pub icons: Vec<u16>,
    /// The user's text size: the message font's height over its default
    /// (12 pixels at 96 DPI).
    pub text_scale: f32,
}

impl Faces {
    /// `face`: the message font's face, without a terminating zero;
    /// `pixels`: its height at 96 DPI.
    pub fn new(face: &[u16], pixels: i32) -> Faces {
        let mut text = face.to_vec();
        text.push(0);
        let icons = if font_exists("Segoe Fluent Icons") {
            "Segoe Fluent Icons"
        } else {
            "Segoe MDL2 Assets"
        };
        Faces {
            text,
            icons: icons.encode_utf16().chain([0]).collect(),
            text_scale: (pixels as f32 / 12.0).clamp(0.75, 3.0),
        }
    }
}

fn font_exists(face: &str) -> bool {
    unsafe extern "system" fn found(
        _: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        data: LPARAM,
    ) -> i32 {
        // SAFETY: `data` is the address of the flag below, alive for the
        // enumeration.
        unsafe { *(data as *mut bool) = true };
        0
    }
    let mut font = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    for (slot, unit) in font.lfFaceName.iter_mut().take(31).zip(face.encode_utf16()) {
        *slot = unit;
    }
    let mut exists = false;
    // SAFETY: a memory DC for the enumeration, released after it; the
    // callback writes only the flag.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        EnumFontFamiliesExW(dc, &font, Some(found), (&raw mut exists) as LPARAM, 0);
        DeleteDC(dc);
    }
    exists
}

/// The fonts at one DPI.
#[derive(Debug)]
pub struct Fonts {
    pub body: HFONT,
    pub strong: HFONT,
    pub caption: HFONT,
    pub title: HFONT,
    pub icon: HFONT,
    pub icon_small: HFONT,
    pub icon_large: HFONT,
    /// The height of a line of body text, in pixels.
    pub line: i32,
}

impl Fonts {
    pub fn new(dpi: u32, faces: &Faces) -> Fonts {
        let make = |pixels: f32, weight: u32, face: &[u16]| -> HFONT {
            let height = -((pixels * dpi as f32 / 96.0).round() as i32).max(1);
            // SAFETY: the face name is NUL-terminated.
            unsafe {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    weight as i32,
                    0,
                    0,
                    0,
                    u32::from(DEFAULT_CHARSET),
                    0,
                    0,
                    u32::from(CLEARTYPE_QUALITY),
                    0,
                    face.as_ptr(),
                )
            }
        };
        let text = |pixels: f32, weight: u32| make(pixels * faces.text_scale, weight, &faces.text);
        let body = text(14.0, FW_NORMAL);
        Fonts {
            body,
            strong: text(14.0, FW_SEMIBOLD),
            caption: text(12.0, FW_NORMAL),
            title: text(28.0, FW_SEMIBOLD),
            icon: make(16.0, FW_NORMAL, &faces.icons),
            icon_small: make(12.0, FW_NORMAL, &faces.icons),
            icon_large: make(20.0, FW_NORMAL, &faces.icons),
            line: line_height(body).max(1),
        }
    }

    pub fn of(&self, kind: TextKind) -> HFONT {
        match kind {
            TextKind::Title => self.title,
            TextKind::Section => self.strong,
            TextKind::Body | TextKind::State => self.body,
            TextKind::Help => self.caption,
        }
    }

    fn all(&self) -> [HFONT; 7] {
        [
            self.body,
            self.strong,
            self.caption,
            self.title,
            self.icon,
            self.icon_small,
            self.icon_large,
        ]
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in self.all() {
            if !font.is_null() {
                // SAFETY: created in `new`, deleted once; the controls have
                // been given the next fonts before these are dropped.
                unsafe { DeleteObject(font as HGDIOBJ) };
            }
        }
    }
}

fn line_height(font: HFONT) -> i32 {
    let mut metrics = TEXTMETRICW::default();
    // SAFETY: a memory DC for measuring, released after; the font is
    // selected and put back.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, font as HGDIOBJ);
        GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, old);
        DeleteDC(dc);
    }
    metrics.tmHeight
}

/// `text` in UTF-16 with a terminating zero. DrawText reads the first
/// character even of an empty text, and the pointer of an empty `Vec` must
/// not be read: the program would crash.
fn terminated(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The size of `text` in `font`: one line, or wrapped to `width`.
pub fn text_size(font: HFONT, text: &str, width: i32, flags: u32) -> (i32, i32) {
    let units = terminated(text);
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width.max(1),
        bottom: 0,
    };
    // SAFETY: a memory DC for measuring, released after; the font is
    // selected and put back; the text's length is given.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, font as HGDIOBJ);
        DrawTextW(
            dc,
            units.as_ptr(),
            units.len() as i32 - 1,
            &mut rect,
            flags | DT_CALCRECT,
        );
        SelectObject(dc, old);
        DeleteDC(dc);
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}

/// A 32-bit bitmap to draw into, then copy to the screen in one go.
pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub width: i32,
    pub height: i32,
}

impl Surface {
    pub fn new(width: i32, height: i32) -> Option<Surface> {
        let (width, height) = (width.max(1), height.max(1));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: the first row is the top one.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        // SAFETY: plain GDI; on failure everything made is released.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap as HGDIOBJ);
                }
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap as HGDIOBJ);
            SetBkMode(dc, TRANSPARENT as i32);
            Some(Surface {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    /// The pixels, to draw shapes on; `origin` is where the bitmap's first
    /// pixel is in the coordinates the shapes are given in.
    pub fn canvas(&mut self, origin: (i32, i32)) -> Canvas<'_> {
        // SAFETY: GDI is done with the bitmap after GdiFlush; the bits are
        // width * height pixels, alive as long as `self`, and borrowed
        // mutably with it.
        unsafe {
            GdiFlush();
            Canvas {
                pixels: core::slice::from_raw_parts_mut(
                    self.bits,
                    (self.width * self.height) as usize,
                ),
                width: self.width as usize,
                height: self.height as usize,
                origin: (origin.0 as f32, origin.1 as f32),
            }
        }
    }

    /// Text in `rect` (the bitmap's coordinates). `flags` are DrawText's;
    /// without `DT_NOPREFIX` a `&` underlines the next character.
    pub fn text(&self, text: &str, font: HFONT, color: Rgb, rect: RECT, flags: u32) {
        if text.is_empty() {
            return;
        }
        let units = terminated(text);
        let mut rect = rect;
        // SAFETY: our DC; the font is selected and put back; the text's
        // length is given.
        unsafe {
            let old = SelectObject(self.dc, font as HGDIOBJ);
            SetTextColor(self.dc, color.colorref());
            DrawTextW(
                self.dc,
                units.as_ptr(),
                units.len() as i32 - 1,
                &mut rect,
                flags,
            );
            SelectObject(self.dc, old);
        }
    }

    /// How high `text` is when it is drawn in `width`.
    fn text_height(&self, text: &str, font: HFONT, width: i32, flags: u32) -> i32 {
        let units = terminated(text);
        let mut rect = RECT {
            right: width,
            ..RECT::default()
        };
        // SAFETY: as in `text`; DT_CALCRECT only measures, into `rect`.
        unsafe {
            let old = SelectObject(self.dc, font as HGDIOBJ);
            DrawTextW(
                self.dc,
                units.as_ptr(),
                units.len() as i32 - 1,
                &mut rect,
                flags | DT_CALCRECT,
            );
            SelectObject(self.dc, old);
        }
        rect.bottom
    }

    pub fn copy_to(&self, dc: HDC, x: i32, y: i32) {
        // SAFETY: both DCs are valid for the call.
        unsafe { BitBlt(dc, x, y, self.width, self.height, self.dc, 0, 0, SRCCOPY) };
    }

    fn rect(&self) -> RECT {
        RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: made in `new`, released once.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap as HGDIOBJ);
            DeleteDC(self.dc);
        }
    }
}

pub fn rect_f(rect: &RECT) -> Rect {
    [
        rect.left as f32,
        rect.top as f32,
        rect.right as f32,
        rect.bottom as f32,
    ]
}

/// What a control in a dialog is, for its drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// A static text: its style, whether `&` marks an access key, whether
    /// it wraps.
    Text {
        kind: TextKind,
        prefix: bool,
        wrap: bool,
    },
    /// A push button; the accent colour for the one that does what the
    /// dialog is for.
    Button {
        accent: bool,
    },
    CheckBox,
    /// A check box drawn as a switch, with "On" or "Off" before it.
    Switch,
    /// A push button that is a whole card: its icon, and a chevron if it
    /// opens a window.
    CardButton {
        icon: char,
        chevron: bool,
    },
    /// A text field inside a frame the dialog draws.
    Field {
        multiline: bool,
    },
    /// A drop-down list.
    Combo,
    /// A list view inside a frame the dialog draws.
    List,
    Progress,
    /// The list of pages: one icon per item.
    Nav(&'static [char]),
    /// Drawn by Windows.
    Other,
}

impl Kind {
    /// Whether the control paints itself here, in its `WM_PAINT`.
    pub fn paints(self) -> bool {
        matches!(self, Kind::Text { .. } | Kind::Combo | Kind::Progress)
    }

    /// Whether it is drawn on `NM_CUSTOMDRAW`.
    pub fn custom_drawn(self) -> bool {
        matches!(
            self,
            Kind::Button { .. } | Kind::CheckBox | Kind::Switch | Kind::CardButton { .. }
        )
    }

    /// Whether the user operates it (a label is not; its card is greyed
    /// with the control it names).
    pub fn operated(self) -> bool {
        !matches!(self, Kind::Text { .. } | Kind::Progress | Kind::Other)
    }

    /// Whether the dialog draws a frame around it.
    pub fn framed(self) -> bool {
        matches!(self, Kind::Field { .. } | Kind::List)
    }
}

/// A control of a dialog, where it is now.
#[derive(Clone)]
pub struct Child {
    pub window: HWND,
    pub id: u16,
    pub kind: Kind,
    /// Where the template put it: left, top, right, bottom in pixels at
    /// 96 DPI.
    pub design: [i32; 4],
    /// Where it is drawn now, in the dialog's client area (after
    /// scrolling); its window may be larger (room for the focus
    /// rectangle) or smaller (a field inside its frame).
    pub frame: RECT,
    /// The card it lies on.
    pub card: Option<usize>,
    /// Stays where it is when the dialog scrolls.
    pub pinned: bool,
    /// The control whose access key this label shows
    /// ([`Control::cue_of`](super::dialog::Control::cue_of)).
    pub cue_of: Option<HWND>,
}

/// A card the dialog draws, with the controls of one setting on it.
#[derive(Clone)]
pub struct Card {
    pub design: [i32; 4],
    pub frame: RECT,
    pub icon: Option<char>,
}

/// Everything a dialog draws, at its DPI.
pub struct Scene {
    pub dpi: u32,
    pub fonts: Fonts,
    pub children: Vec<Child>,
    pub cards: Vec<Card>,
    /// Where the row of buttons at the bottom starts, in pixels at 96 DPI:
    /// above it the content, in the colour of a card; below it the window's
    /// background.
    pub footer: Option<i32>,
    /// How far the content is scrolled, in pixels.
    pub scroll: i32,
    /// How tall the content is, in pixels, as far as it is shown.
    pub content: i32,
}

impl Scene {
    pub fn px(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }

    pub fn child(&self, window: HWND) -> Option<&Child> {
        self.children.iter().find(|c| c.window == window)
    }

    /// Whether any control on card `card` is shown (a settings page shows
    /// and hides its controls, and its cards with them).
    pub fn card_shown(&self, card: usize) -> bool {
        self.children
            .iter()
            .any(|c| c.card == Some(card) && shown(c.window))
    }

    /// Whether the controls on card `card` can be used: its labels and icon
    /// are grey when they cannot.
    pub fn card_enabled(&self, card: usize) -> bool {
        self.children
            .iter()
            .filter(|c| c.card == Some(card) && c.kind.operated())
            .all(|c| enabled(c.window))
    }
}

/// Whether a control is shown (its own flag: the dialog may not be shown
/// yet).
pub fn shown(window: HWND) -> bool {
    // SAFETY: a query of a window's style.
    unsafe { GetWindowLongW(window, GWL_STYLE) as u32 & WS_VISIBLE != 0 }
}

pub fn enabled(window: HWND) -> bool {
    // SAFETY: a query of a window's state.
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(window) != 0 }
}

/// Whether a control shows its focus rectangle and its access keys: both
/// are hidden until the keyboard is used.
pub fn cues(window: HWND) -> (bool, bool) {
    // SAFETY: a query of a control's state.
    let state = unsafe { SendMessageW(window, WM_QUERYUISTATE, 0, 0) } as u32;
    (state & UISF_HIDEFOCUS == 0, state & UISF_HIDEACCEL == 0)
}

/// How to draw: the colours, the fonts, the DPI, the language.
#[derive(Clone, Copy)]
pub struct Paint<'a> {
    pub palette: &'a Palette,
    pub scene: &'a Scene,
    pub lang: Lang,
}

/// The state of a control as it is drawn.
#[derive(Debug, Clone, Copy, Default)]
pub struct State {
    pub hot: bool,
    pub pressed: bool,
    pub enabled: bool,
    /// Has the focus, and shows it.
    pub focus: bool,
    /// Shows its access key.
    pub accel: bool,
}

impl Paint<'_> {
    fn s(&self) -> f32 {
        self.scene.dpi as f32 / 96.0
    }

    fn px(&self, value: i32) -> i32 {
        self.scene.px(value)
    }

    /// A line one pixel wide at 96 DPI, at least one pixel at any.
    fn hair(&self) -> f32 {
        self.s().round().max(1.0)
    }

    fn fonts(&self) -> &Fonts {
        &self.scene.fonts
    }

    /// Windows 11's focus rectangle: two pixels of the outer colour around
    /// `shape`, one pixel apart from it.
    fn focus_ring(&self, canvas: &mut Canvas<'_>, shape: Rect, radius: f32) {
        let s = self.s();
        let outer = outset(shape, 3.0 * s);
        canvas.round_rect_stroke(outer, radius + 3.0 * s, 2.0 * s, self.palette.focus_outer);
        let inner = outset(shape, s);
        canvas.round_rect_stroke(inner, radius + s, s, self.palette.focus_inner);
    }

    /// The same inside `shape`, for a control with no room around it.
    fn focus_ring_inside(&self, canvas: &mut Canvas<'_>, shape: Rect, radius: f32) {
        let s = self.s();
        canvas.round_rect_stroke(shape, radius, 2.0 * s, self.palette.focus_outer);
        let inner = outset(shape, -2.0 * s);
        canvas.round_rect_stroke(
            inner,
            (radius - 2.0 * s).max(0.0),
            s,
            self.palette.focus_inner,
        );
    }

    /// A button's body: its fill, its outline, and the darker lower edge.
    fn control_shape(&self, canvas: &mut Canvas<'_>, shape: Rect, fill: Rgb, edge: bool) {
        let p = self.palette;
        let r = RADIUS as f32 * self.s();
        let hair = self.hair();
        canvas.round_rect(shape, r, fill);
        canvas.round_rect_stroke(shape, r, hair, p.control_stroke);
        if edge {
            let lower = [shape[0], shape[3] - hair, shape[2], shape[3]];
            canvas.round_rect_stroke_in(shape, r, hair, p.control_stroke_bottom, lower);
        }
    }

    /// A label as it is shown: without its access key unless the keys are
    /// shown, and then with it underlined.
    fn label(text: &str, accel: bool) -> (String, u32) {
        if accel {
            (cue_label(text), 0)
        } else {
            (shown_label(text), DT_NOPREFIX)
        }
    }
}

/// The dialog's background as it is under `surface`, whose first pixel is
/// at `origin` in the dialog's client area: the window's colour, the
/// content above the row of buttons, the cards and their icons, and the
/// frames of the fields.
pub fn paint_backdrop(paint: &Paint<'_>, surface: &mut Surface, origin: (i32, i32)) {
    let p = paint.palette;
    let scene = paint.scene;
    let r = RADIUS as f32 * paint.s();
    let hair = paint.hair();
    let shown_cards: Vec<bool> = (0..scene.cards.len())
        .map(|i| scene.card_shown(i))
        .collect();
    {
        let mut canvas = surface.canvas(origin);
        canvas.fill(p.background);
        if let Some(top) = scene.footer {
            let top = paint.px(top) as f32;
            let far = 1.0e6;
            canvas.round_rect([-far, -far, far, top], 0.0, p.card);
            canvas.round_rect([-far, top, far, top + hair], 0.0, p.card_stroke);
        }
        for (card, _) in scene.cards.iter().zip(&shown_cards).filter(|(_, s)| **s) {
            let shape = rect_f(&card.frame);
            canvas.round_rect(shape, r, p.card);
            canvas.round_rect_stroke(shape, r, hair, p.card_stroke);
        }
        for child in &scene.children {
            if !child.kind.framed() || !shown(child.window) {
                continue;
            }
            let shape = rect_f(&child.frame);
            let on = enabled(child.window);
            canvas.round_rect(shape, r, if on { p.field } else { p.control_disabled });
            canvas.round_rect_stroke(shape, r, hair, p.control_stroke);
            if matches!(child.kind, Kind::Field { .. }) {
                // SAFETY: a query of this thread's focus.
                let focused = unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() == child.window
                };
                let (width, color) = if focused {
                    (2.0 * paint.s(), p.accent)
                } else {
                    (hair, p.field_stroke_bottom)
                };
                let lower = [shape[0], shape[3] - width, shape[2], shape[3]];
                canvas.round_rect_stroke_in(shape, r, width, color, lower);
            }
        }
    }
    for (index, card) in scene.cards.iter().enumerate() {
        let Some(icon) = card.icon else {
            continue;
        };
        if !shown_cards[index] {
            continue;
        }
        let color = if scene.card_enabled(index) {
            p.text
        } else {
            p.text_disabled
        };
        let rect = RECT {
            left: card.frame.left + paint.px(CARD_PAD) - origin.0,
            top: card.frame.top - origin.1,
            right: card.frame.left + paint.px(CARD_PAD + CARD_ICON) - origin.0,
            bottom: card.frame.bottom - origin.1,
        };
        if rect.right <= 0 || rect.left >= surface.width || rect.bottom <= 0 {
            continue;
        }
        surface.text(
            &icon.to_string(),
            paint.fonts().icon_large,
            color,
            rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

/// A static text.
pub fn paint_text(paint: &Paint<'_>, surface: &mut Surface, kind: Kind, text: &str, state: State) {
    let Kind::Text { kind, prefix, wrap } = kind else {
        return;
    };
    let p = paint.palette;
    let color = if !state.enabled {
        p.text_disabled
    } else if kind == TextKind::Help {
        p.text_secondary
    } else {
        p.text
    };
    let (shown, flags) = if prefix {
        Paint::label(text, state.accel)
    } else {
        (text.to_string(), DT_NOPREFIX)
    };
    let layout = if wrap {
        DT_WORDBREAK
    } else {
        DT_SINGLELINE | DT_END_ELLIPSIS
    };
    let mut rect = surface.rect();
    let mut shown = shown.as_str();
    if kind == TextKind::State {
        let (first, rest) = shown.split_once('\n').unwrap_or((shown, ""));
        let strong = paint.fonts().of(TextKind::Section);
        surface.text(first, strong, color, rect, flags | layout | DT_LEFT);
        rect.top += surface.text_height(first, strong, rect.right, flags | layout);
        shown = rest;
    }
    surface.text(
        shown,
        paint.fonts().of(kind),
        color,
        rect,
        flags | layout | DT_LEFT,
    );
}

/// A push button.
pub fn paint_button(
    paint: &Paint<'_>,
    surface: &mut Surface,
    text: &str,
    accent: bool,
    state: State,
) {
    let p = paint.palette;
    let m = paint.px(FOCUS) as f32;
    let (w, h) = (surface.width as f32, surface.height as f32);
    let shape = [m, m, w - m, h - m];
    let accent = accent && state.enabled;
    let (fill, color) = if accent {
        let fill = if state.pressed {
            p.accent_pressed
        } else if state.hot {
            p.accent_hover
        } else {
            p.accent
        };
        (fill, p.on_accent)
    } else if !state.enabled {
        (p.control_disabled, p.text_disabled)
    } else if state.pressed {
        (p.control_pressed, p.text_secondary)
    } else if state.hot {
        (p.control_hover, p.text)
    } else {
        (p.control, p.text)
    };
    {
        let mut canvas = surface.canvas((0, 0));
        if accent {
            canvas.round_rect(shape, RADIUS as f32 * paint.s(), fill);
        } else {
            paint.control_shape(&mut canvas, shape, fill, state.enabled && !state.pressed);
        }
        if state.focus {
            paint.focus_ring(&mut canvas, shape, RADIUS as f32 * paint.s());
        }
    }
    let (shown, flags) = Paint::label(text, state.accel);
    let m = m as i32;
    let rect = RECT {
        left: m + paint.px(8),
        top: m,
        right: surface.width - m - paint.px(8),
        bottom: surface.height - m,
    };
    surface.text(
        &shown,
        paint.fonts().body,
        color,
        rect,
        flags | DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

/// A check box: its box, ticked or not, and its label after it.
pub fn paint_check_box(
    paint: &Paint<'_>,
    surface: &mut Surface,
    text: &str,
    checked: bool,
    state: State,
) {
    let p = paint.palette;
    let s = paint.s();
    let m = paint.px(FOCUS) as f32;
    let size = CHECK_SIZE as f32 * s;
    let (w, h) = (surface.width as f32, surface.height as f32);
    let top = ((h - size) / 2.0).round();
    let shape = [m, top, m + size, top + size];
    let r = RADIUS as f32 * s;
    {
        let mut canvas = surface.canvas((0, 0));
        if checked {
            let fill = if !state.enabled {
                p.text_disabled
            } else if state.pressed {
                p.accent_pressed
            } else if state.hot {
                p.accent_hover
            } else {
                p.accent
            };
            canvas.round_rect(shape, r, fill);
        } else {
            let stroke = if state.enabled {
                p.toggle_stroke
            } else {
                p.text_disabled
            };
            let fill = if state.hot || state.pressed {
                p.control_hover
            } else {
                p.toggle_off
            };
            canvas.round_rect(shape, r, fill);
            canvas.round_rect_stroke(shape, r, paint.hair(), stroke);
        }
        if state.focus {
            paint.focus_ring(&mut canvas, [m, m, w - m, h - m], r);
        }
    }
    if checked {
        let mark = RECT {
            left: shape[0] as i32,
            top: shape[1] as i32,
            right: shape[2] as i32,
            bottom: shape[3] as i32,
        };
        surface.text(
            &CHECK_MARK.to_string(),
            paint.fonts().icon_small,
            p.on_accent,
            mark,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    let (shown, flags) = Paint::label(text, state.accel);
    let rect = RECT {
        left: (m + size) as i32 + paint.px(8),
        top: 0,
        right: surface.width - m as i32,
        bottom: surface.height,
    };
    let color = if state.enabled {
        p.text
    } else {
        p.text_disabled
    };
    surface.text(
        &shown,
        paint.fonts().body,
        color,
        rect,
        flags | DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

/// A switch: "On" or "Off", then the switch, at the right of its window.
pub fn paint_switch(paint: &Paint<'_>, surface: &mut Surface, on: bool, state: State) {
    let p = paint.palette;
    let s = paint.s();
    let m = paint.px(FOCUS) as f32;
    let (sw, sh) = (SWITCH_WIDTH as f32 * s, SWITCH_HEIGHT as f32 * s);
    let x = (surface.width as f32 - m - sw).round();
    let y = ((surface.height as f32 - sh) / 2.0).round();
    let shape = [x, y, x + sw, y + sh];
    {
        let mut canvas = surface.canvas((0, 0));
        let knob = if state.hot || state.pressed { 7.0 } else { 6.0 } * s;
        if on {
            let fill = if !state.enabled {
                p.text_disabled
            } else if state.pressed {
                p.accent_pressed
            } else if state.hot {
                p.accent_hover
            } else {
                p.accent
            };
            canvas.round_rect(shape, sh / 2.0, fill);
            canvas.circle(x + sw - 10.0 * s, y + sh / 2.0, knob, p.on_accent);
        } else {
            let stroke = if state.enabled {
                p.toggle_stroke
            } else {
                p.text_disabled
            };
            let fill = if state.hot || state.pressed {
                p.control_hover
            } else {
                p.toggle_off
            };
            canvas.round_rect(shape, sh / 2.0, fill);
            canvas.round_rect_stroke(shape, sh / 2.0, paint.hair(), stroke);
            let knob_color = if state.enabled {
                p.text_secondary
            } else {
                p.text_disabled
            };
            canvas.circle(x + 10.0 * s, y + sh / 2.0, knob, knob_color);
        }
        if state.focus {
            paint.focus_ring(&mut canvas, shape, sh / 2.0);
        }
    }
    let label = if on { T::SwitchOn } else { T::SwitchOff };
    let rect = RECT {
        left: 0,
        top: 0,
        right: (x - 12.0 * s) as i32,
        bottom: surface.height,
    };
    let color = if state.enabled {
        p.text
    } else {
        p.text_disabled
    };
    surface.text(
        label.get(paint.lang),
        paint.fonts().body,
        color,
        rect,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
}

/// A push button that is a whole card: its icon, its label, and a chevron
/// if it opens a window.
pub fn paint_card_button(
    paint: &Paint<'_>,
    surface: &mut Surface,
    text: &str,
    icon: char,
    chevron: bool,
    state: State,
) {
    let p = paint.palette;
    let s = paint.s();
    let r = RADIUS as f32 * s;
    let shape = [0.0, 0.0, surface.width as f32, surface.height as f32];
    {
        let mut canvas = surface.canvas((0, 0));
        let fill = if !state.enabled {
            p.card
        } else if state.pressed {
            p.card_pressed
        } else if state.hot {
            p.card_hover
        } else {
            p.card
        };
        canvas.round_rect(shape, r, fill);
        canvas.round_rect_stroke(shape, r, paint.hair(), p.card_stroke);
        if state.focus {
            paint.focus_ring_inside(&mut canvas, shape, r);
        }
    }
    let color = if state.enabled {
        p.text
    } else {
        p.text_disabled
    };
    let icon_rect = RECT {
        left: paint.px(CARD_PAD),
        top: 0,
        right: paint.px(CARD_PAD + CARD_ICON),
        bottom: surface.height,
    };
    surface.text(
        &icon.to_string(),
        paint.fonts().icon_large,
        color,
        icon_rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    let text_left = paint.px(CARD_PAD + CARD_ICON + CARD_PAD);
    let text_right = surface.width - paint.px(CARD_PAD + 16 + CARD_PAD);
    let (shown, flags) = Paint::label(text, state.accel);
    surface.text(
        &shown,
        paint.fonts().body,
        color,
        RECT {
            left: text_left,
            top: 0,
            right: text_right,
            bottom: surface.height,
        },
        flags | DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    if chevron {
        let rect = RECT {
            left: text_right,
            top: 0,
            right: surface.width - paint.px(CARD_PAD),
            bottom: surface.height,
        };
        surface.text(
            &CHEVRON_RIGHT.to_string(),
            paint.fonts().icon_small,
            color,
            rect,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

/// The text of item `index` of a combo box.
pub fn combo_text(combo: HWND, index: usize) -> String {
    // SAFETY: the buffer has room for the length the control reports.
    unsafe {
        let len = SendMessageW(combo, CB_GETLBTEXTLEN, index, 0);
        if len < 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let got = SendMessageW(combo, CB_GETLBTEXT, index, buffer.as_mut_ptr() as LPARAM);
        if got < 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..(got as usize).min(len as usize)])
    }
}

/// The text of item `index` of a list box.
pub fn list_text(list: HWND, index: usize) -> String {
    // SAFETY: as in `combo_text`.
    unsafe {
        let len = SendMessageW(list, LB_GETTEXTLEN, index, 0);
        if len < 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let got = SendMessageW(list, LB_GETTEXT, index, buffer.as_mut_ptr() as LPARAM);
        if got < 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..(got as usize).min(len as usize)])
    }
}

/// A drop-down list, closed: the value chosen and a chevron.
pub fn paint_combo(
    paint: &Paint<'_>,
    surface: &mut Surface,
    combo: HWND,
    open: bool,
    state: State,
) {
    let p = paint.palette;
    let m = paint.px(FOCUS) as f32;
    let (w, h) = (surface.width as f32, surface.height as f32);
    let shape = [m, m, w - m, h - m];
    let fill = if !state.enabled {
        p.control_disabled
    } else if open || state.pressed {
        p.control_pressed
    } else {
        p.control
    };
    {
        let mut canvas = surface.canvas((0, 0));
        paint.control_shape(&mut canvas, shape, fill, state.enabled);
        if state.focus {
            paint.focus_ring(&mut canvas, shape, RADIUS as f32 * paint.s());
        }
    }
    // SAFETY: a query of the control.
    let index = unsafe { SendMessageW(combo, CB_GETCURSEL, 0, 0) };
    let text = usize::try_from(index)
        .map(|i| combo_text(combo, i))
        .unwrap_or_default();
    let color = if state.enabled {
        p.text
    } else {
        p.text_disabled
    };
    let m = m as i32;
    let chevron_left = surface.width - m - paint.px(32);
    surface.text(
        &text,
        paint.fonts().body,
        color,
        RECT {
            left: m + paint.px(11),
            top: m,
            right: chevron_left,
            bottom: surface.height - m,
        },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    surface.text(
        &CHEVRON_DOWN.to_string(),
        paint.fonts().icon_small,
        if state.enabled {
            p.text_secondary
        } else {
            p.text_disabled
        },
        RECT {
            left: chevron_left,
            top: m,
            right: surface.width - m - paint.px(8),
            bottom: surface.height - m,
        },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
}

/// An item of an open drop-down list.
pub fn paint_combo_item(
    paint: &Paint<'_>,
    surface: &mut Surface,
    text: &str,
    selected: bool,
    enabled: bool,
) {
    let p = paint.palette;
    let s = paint.s();
    let (w, h) = (surface.width as f32, surface.height as f32);
    {
        let mut canvas = surface.canvas((0, 0));
        canvas.fill(p.flyout);
        if selected {
            let shape = [4.0 * s, 2.0 * s, w - 4.0 * s, h - 2.0 * s];
            canvas.round_rect(shape, RADIUS as f32 * s, p.nav_selected);
            let pill = 16.0 * s;
            let top = ((h - pill) / 2.0).round();
            let pill_color = if p.high_contrast {
                p.nav_selected_text
            } else {
                p.accent
            };
            canvas.round_rect([4.0 * s, top, 7.0 * s, top + pill], 1.5 * s, pill_color);
        }
    }
    let color = if !enabled {
        p.text_disabled
    } else if selected {
        p.nav_selected_text
    } else {
        p.text
    };
    surface.text(
        text,
        paint.fonts().body,
        color,
        RECT {
            left: paint.px(16),
            top: 0,
            right: surface.width - paint.px(8),
            bottom: surface.height,
        },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

/// An item of the list of pages: its icon and name; the page shown is
/// marked as Windows 11's Settings marks it.
pub fn paint_nav_item(
    paint: &Paint<'_>,
    surface: &mut Surface,
    text: &str,
    icon: Option<char>,
    selected: bool,
    focus: bool,
) {
    let p = paint.palette;
    let s = paint.s();
    let (w, h) = (surface.width as f32, surface.height as f32);
    let shape = [0.0, 2.0 * s, w, h - 2.0 * s];
    let r = RADIUS as f32 * s;
    {
        let mut canvas = surface.canvas((0, 0));
        canvas.fill(p.background);
        if selected {
            canvas.round_rect(shape, r, p.nav_selected);
            let pill = 16.0 * s;
            let top = ((h - pill) / 2.0).round();
            let pill_color = if p.high_contrast {
                p.nav_selected_text
            } else {
                p.accent
            };
            // Inside the focus ring, which takes the item's outer edge.
            canvas.round_rect([3.0 * s, top, 6.0 * s, top + pill], 1.5 * s, pill_color);
        }
        if focus {
            paint.focus_ring_inside(&mut canvas, shape, r);
        }
    }
    let color = if selected {
        p.nav_selected_text
    } else {
        p.text
    };
    if let Some(icon) = icon {
        surface.text(
            &icon.to_string(),
            paint.fonts().icon,
            color,
            RECT {
                left: paint.px(16),
                top: 0,
                right: paint.px(32),
                bottom: surface.height,
            },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    surface.text(
        text,
        paint.fonts().body,
        color,
        RECT {
            left: paint.px(48),
            top: 0,
            right: surface.width - paint.px(8),
            bottom: surface.height,
        },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

/// A progress bar: a thin line, and over it a thicker one as long as what
/// is done.
pub fn paint_progress(paint: &Paint<'_>, surface: &mut Surface, done: f32, enabled: bool) {
    let p = paint.palette;
    let s = paint.s();
    let (w, h) = (surface.width as f32, surface.height as f32);
    let middle = (h / 2.0).round();
    let mut canvas = surface.canvas((0, 0));
    let hair = paint.hair();
    let track = [0.0, middle - hair / 2.0, w, middle + hair / 2.0];
    canvas.round_rect(track, hair / 2.0, p.field_stroke_bottom);
    let done = done.clamp(0.0, 1.0);
    if done > 0.0 {
        let thick = (3.0 * s).round().max(2.0);
        let bar = [
            0.0,
            middle - thick / 2.0,
            (w * done).max(thick),
            middle + thick / 2.0,
        ];
        let color = if enabled { p.accent } else { p.text_disabled };
        canvas.round_rect(bar, thick / 2.0, color);
    }
}
