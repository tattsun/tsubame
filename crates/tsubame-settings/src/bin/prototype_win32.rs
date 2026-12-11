//! A prototype for TSU-53, not shipped and not in the package: the first
//! page (全般) of the settings window in the style of Windows 11's
//! Settings, built with nothing but Win32 (`windows-sys`, as the real
//! window). It shows the model's first page (`PAGES[0]`) with made-up
//! values and changes nothing: no engine host is asked or told anything.
//!
//! What it tries out, for the owner to compare with other toolkits:
//!
//! * The controls stay Windows' own: a list box for the pages, a combo
//!   box, check boxes and push buttons. UI Automation, the keyboard (Tab,
//!   arrows, Space, access keys) and the IME work as they do in the real
//!   window. Only their drawing is replaced: owner draw for the list box,
//!   the combo box's items and the labels, custom draw (`NM_CUSTOMDRAW`)
//!   for the buttons, and the combo box's own `WM_PAINT`.
//! * Rounded shapes with anti-aliasing come from a few lines of arithmetic
//!   ([`raster`]); text is GDI's, with ClearType.
//! * Light, dark and high contrast. The system backdrop (Mica) on the
//!   title bar where Windows 11 offers it (the client area is opaque: GDI
//!   cannot draw on a translucent surface). Segoe Fluent Icons, or Segoe
//!   MDL2 Assets on Windows 10, which has no Segoe Fluent Icons.
//!
//! ```text
//! tsubame-settings-prototype-win32 [--theme light|dark]
//! ```

#[cfg(not(windows))]
fn main() {
    eprintln!("tsubame-settings-prototype-win32 only does something on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(fluent::main());
}

/// Anti-aliased shapes on the pixels of a 32-bit bitmap. Plain arithmetic,
/// tested on every system.
#[cfg_attr(not(windows), allow(dead_code))]
mod raster {
    /// A colour.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Rgb(pub u8, pub u8, pub u8);

    impl Rgb {
        pub const fn hex(value: u32) -> Rgb {
            Rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
        }

        /// As GDI's COLORREF (0x00BBGGRR).
        pub fn colorref(self) -> u32 {
            u32::from(self.0) | (u32::from(self.1) << 8) | (u32::from(self.2) << 16)
        }

        pub fn from_colorref(value: u32) -> Rgb {
            Rgb(value as u8, (value >> 8) as u8, (value >> 16) as u8)
        }

        /// As a pixel of a 32-bit bitmap (0x00RRGGBB).
        pub fn pixel(self) -> u32 {
            (u32::from(self.0) << 16) | (u32::from(self.1) << 8) | u32::from(self.2)
        }

        fn from_pixel(pixel: u32) -> Rgb {
            Rgb((pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8)
        }

        /// `self` laid over `under` with opacity `alpha` (0 to 1).
        pub fn over(self, under: Rgb, alpha: f32) -> Rgb {
            let mix =
                |a: u8, b: u8| (f32::from(a) * alpha + f32::from(b) * (1.0 - alpha)).round() as u8;
            Rgb(
                mix(self.0, under.0),
                mix(self.1, under.1),
                mix(self.2, under.2),
            )
        }
    }

    /// The pixels of a bitmap, top row first.
    #[derive(Debug)]
    pub struct Canvas<'a> {
        pub pixels: &'a mut [u32],
        pub width: usize,
        pub height: usize,
    }

    /// A rectangle in pixels: left, top, right, bottom. Pixel `x` covers
    /// `x..x + 1`, so a rectangle from 0 to 10 covers ten pixels exactly.
    pub type Rect = [f32; 4];

    impl Canvas<'_> {
        pub fn fill(&mut self, color: Rgb) {
            self.pixels.fill(color.pixel());
        }

        #[cfg_attr(not(test), allow(dead_code))]
        pub fn get(&self, x: usize, y: usize) -> Rgb {
            Rgb::from_pixel(self.pixels[y * self.width + x])
        }

        /// Paints every pixel of `area` with `color`, as much as `coverage`
        /// says (0 to 1) for the pixel's centre.
        fn shape(&mut self, area: Rect, color: Rgb, coverage: impl Fn(f32, f32) -> f32) {
            let left = area[0].floor().max(0.0) as usize;
            let top = area[1].floor().max(0.0) as usize;
            let right = (area[2].ceil().max(0.0) as usize).min(self.width);
            let bottom = (area[3].ceil().max(0.0) as usize).min(self.height);
            for y in top..bottom {
                for x in left..right {
                    let alpha = coverage(x as f32 + 0.5, y as f32 + 0.5);
                    if alpha <= 0.0 {
                        continue;
                    }
                    let index = y * self.width + x;
                    let under = Rgb::from_pixel(self.pixels[index]);
                    self.pixels[index] = color.over(under, alpha.min(1.0)).pixel();
                }
            }
        }

        /// A filled rectangle with rounded corners.
        pub fn round_rect(&mut self, rect: Rect, radius: f32, color: Rgb) {
            self.shape(rect, color, |x, y| coverage(distance(x, y, rect, radius)));
        }

        /// The outline of a rectangle with rounded corners, `width` pixels
        /// wide, inside `rect`.
        pub fn round_rect_stroke(&mut self, rect: Rect, radius: f32, width: f32, color: Rgb) {
            let inner = [
                rect[0] + width,
                rect[1] + width,
                rect[2] - width,
                rect[3] - width,
            ];
            let inner_radius = (radius - width).max(0.0);
            self.shape(rect, color, |x, y| {
                let outside = coverage(distance(x, y, rect, radius));
                let inside = if inner[0] < inner[2] && inner[1] < inner[3] {
                    coverage(distance(x, y, inner, inner_radius))
                } else {
                    0.0
                };
                outside - inside
            });
        }

        /// A filled circle.
        pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, color: Rgb) {
            let area = [cx - radius, cy - radius, cx + radius, cy + radius];
            self.shape(area, color, |x, y| {
                coverage(((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - radius)
            });
        }
    }

    /// The signed distance from a point to a rounded rectangle: negative
    /// inside.
    fn distance(x: f32, y: f32, rect: Rect, radius: f32) -> f32 {
        let [left, top, right, bottom] = rect;
        let radius = radius
            .min((right - left) / 2.0)
            .min((bottom - top) / 2.0)
            .max(0.0);
        let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
        let qx = (x - cx).abs() - ((right - left) / 2.0 - radius);
        let qy = (y - cy).abs() - ((bottom - top) / 2.0 - radius);
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        outside + qx.max(qy).min(0.0) - radius
    }

    /// How much of a pixel a shape covers, from the distance of the pixel's
    /// centre to the shape's edge.
    fn coverage(distance: f32) -> f32 {
        (0.5 - distance).clamp(0.0, 1.0)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn canvas(pixels: &mut Vec<u32>, size: usize) -> Canvas<'_> {
            pixels.resize(size * size, 0);
            Canvas {
                pixels,
                width: size,
                height: size,
            }
        }

        #[test]
        fn a_rectangle_without_corners_covers_its_pixels_exactly() {
            let mut pixels = Vec::new();
            let mut c = canvas(&mut pixels, 10);
            c.round_rect([2.0, 2.0, 8.0, 8.0], 0.0, Rgb(255, 255, 255));
            assert_eq!(c.get(2, 2), Rgb(255, 255, 255));
            assert_eq!(c.get(7, 7), Rgb(255, 255, 255));
            assert_eq!(c.get(1, 5), Rgb(0, 0, 0));
            assert_eq!(c.get(8, 5), Rgb(0, 0, 0));
        }

        #[test]
        fn rounded_corners_are_partly_covered() {
            let mut pixels = Vec::new();
            let mut c = canvas(&mut pixels, 20);
            c.round_rect([0.0, 0.0, 20.0, 20.0], 8.0, Rgb(200, 200, 200));
            // The corner pixel is outside the arc, the middle of an edge is
            // inside, and a pixel on the arc is in between.
            assert_eq!(c.get(0, 0), Rgb(0, 0, 0));
            assert_eq!(c.get(10, 0), Rgb(200, 200, 200));
            let arc = c.get(2, 2).0;
            assert!(arc > 0 && arc < 200, "{arc}");
        }

        #[test]
        fn a_stroke_leaves_the_inside_alone() {
            let mut pixels = Vec::new();
            let mut c = canvas(&mut pixels, 20);
            c.round_rect_stroke([0.0, 0.0, 20.0, 20.0], 4.0, 1.0, Rgb(255, 0, 0));
            assert_eq!(c.get(10, 0), Rgb(255, 0, 0));
            assert_eq!(c.get(10, 10), Rgb(0, 0, 0));
            assert_eq!(c.get(10, 1), Rgb(0, 0, 0));
        }

        #[test]
        fn colours_convert_both_ways() {
            let color = Rgb::hex(0x005FB8);
            assert_eq!(color, Rgb(0x00, 0x5F, 0xB8));
            assert_eq!(color.colorref(), 0x00B8_5F00);
            assert_eq!(Rgb::from_colorref(color.colorref()), color);
            assert_eq!(
                Rgb(255, 255, 255).over(Rgb(0, 0, 0), 0.5),
                Rgb(128, 128, 128)
            );
        }
    }
}

/// Strips what the window does not show of a label: the access key in
/// brackets as Japanese labels write it (`(&M)`), a lone `&`, and a
/// trailing colon or ellipsis.
#[cfg_attr(not(windows), allow(dead_code))]
fn shown_label(label: &str) -> String {
    let mut out = String::new();
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' if chars.peek() == Some(&'&') => {
                // "(&X)": skip it all.
                let rest: String = chars.clone().take(3).collect();
                if rest.chars().nth(2) == Some(')') {
                    for _ in 0..3 {
                        chars.next();
                    }
                } else {
                    out.push(c);
                }
            }
            '&' => {
                if chars.peek() == Some(&'&') {
                    out.push('&');
                    chars.next();
                }
            }
            _ => out.push(c),
        }
    }
    let trimmed = out
        .trim_end()
        .trim_end_matches("...")
        .trim_end_matches('…')
        .trim_end_matches(':')
        .trim_end_matches('：')
        .trim_end();
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::shown_label;

    #[test]
    fn labels_lose_their_access_keys_and_colons() {
        assert_eq!(
            shown_label("ローマ字入力・かな入力(&M):"),
            "ローマ字入力・かな入力"
        );
        assert_eq!(shown_label("ローマ字テーブル(&R)..."), "ローマ字テーブル");
        assert_eq!(shown_label("&Save && quit"), "Save & quit");
        assert_eq!(shown_label("(a) b"), "(a) b");
    }
}

#[cfg(windows)]
mod fluent {
    use core::ptr::{null, null_mut};
    use std::cell::{Cell, RefCell};

    use tsubame_settings::settings::{Action, Choice, Count, Item, PAGES, Toggle};
    use tsubame_settings::text::{self, Lang, T};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DwmSetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CLEARTYPE_QUALITY, COLOR_BTNFACE,
        COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
        COLOR_WINDOWTEXT, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
        DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
        DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, ENUMLOGFONTEXW,
        EndPaint, EnumFontFamiliesExW, FW_NORMAL, FW_SEMIBOLD, GdiFlush, GetSysColor, HBITMAP,
        HBRUSH, HDC, HFONT, HGDIOBJ, InvalidateRect, LOGFONTW, PAINTSTRUCT, SRCCOPY, SelectObject,
        SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT, UpdateWindow,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::System::SystemServices::{SS_NOPREFIX, SS_NOTIFY};
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::UI::Controls::{
        CDDS_PREPAINT, CDIS_DISABLED, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDIS_SHOWKEYBOARDCUES,
        CDRF_DODEFAULT, CDRF_SKIPDEFAULT, DRAWITEMSTRUCT, ICC_STANDARD_CLASSES,
        INITCOMMONCONTROLSEX, InitCommonControlsEx, MEASUREITEMSTRUCT, NM_CUSTOMDRAW, NMCUSTOMDRAW,
        NMHDR, ODS_COMBOBOXEDIT, ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED,
        ODT_COMBOBOX, ODT_LISTBOX,
    };
    use windows_sys::Win32::UI::HiDpi::{
        AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
        SetProcessDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BS_AUTOCHECKBOX, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_GETLBTEXT, CB_GETLBTEXTLEN,
        CB_SETCURSEL, CB_SETITEMHEIGHT, CBN_SELCHANGE, CBS_DROPDOWNLIST, CBS_HASSTRINGS,
        CBS_OWNERDRAWFIXED, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CallWindowProcW,
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
        GWLP_WNDPROC, GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowTextLengthW,
        GetWindowTextW, IDC_ARROW, IsDialogMessageW, LB_ADDSTRING, LB_GETTEXT, LB_GETTEXTLEN,
        LB_SETCURSEL, LB_SETITEMHEIGHT, LBS_HASSTRINGS, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY,
        LBS_OWNERDRAWFIXED, LoadCursorW, MINMAXINFO, MSG, PostQuitMessage, RegisterClassExW,
        SM_CXSCREEN, SM_CYSCREEN, SPI_GETHIGHCONTRAST, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
        SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW,
        TranslateMessage, UISF_HIDEFOCUS, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORLISTBOX,
        WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM, WM_ENABLE, WM_ERASEBKGND, WM_GETMINMAXINFO,
        WM_KILLFOCUS, WM_MEASUREITEM, WM_NOTIFY, WM_PAINT, WM_PRINTCLIENT, WM_QUERYUISTATE,
        WM_SETFOCUS, WM_SETFONT, WM_SETTEXT, WM_SIZE, WM_UPDATEUISTATE, WNDCLASSEXW, WNDPROC,
        WS_CHILD, WS_CLIPCHILDREN, WS_EX_CONTROLPARENT, WS_OVERLAPPEDWINDOW, WS_TABSTOP,
        WS_VISIBLE, WS_VSCROLL,
    };

    use super::raster::{Canvas, Rect, Rgb};
    use super::shown_label;

    const LANG: Lang = Lang::Ja;

    // Sizes in device-independent pixels (96 dpi), as WinUI's Settings
    // pages use them.
    const NAV_WIDTH: i32 = 280;
    const NAV_ITEM: i32 = 36;
    const CONTENT_GAP: i32 = 20;
    const CONTENT_RIGHT: i32 = 28;
    const CARD_PAD: i32 = 16;
    const CARD_ICON: i32 = 20;
    const CARD_GAP: i32 = 4;
    const CARD_RADIUS: f32 = 4.0;
    const CONTROL_HEIGHT: i32 = 32;
    const SWITCH_WIDTH: i32 = 40;
    const SWITCH_HEIGHT: i32 = 20;
    /// Room around a control for the focus rectangle, which Fluent draws
    /// outside the control.
    const FOCUS: i32 = 3;
    const WIDTH: i32 = 880;
    const MIN_HEIGHT: i32 = 460;

    const ID_NAV_LABEL: u16 = 10;
    const ID_NAV: u16 = 11;
    const FIRST_ID: u16 = 100;

    /// One page icon per page of `PAGES`, from Segoe Fluent Icons.
    const PAGE_ICONS: [char; 6] = [
        '\u{E713}', // Settings
        '\u{E765}', // KeyboardClassic
        '\u{E8D2}', // Font
        '\u{EA80}', // Lightbulb
        '\u{E82D}', // Dictionary
        '\u{E99A}', // Robot
    ];
    const CHEVRON_DOWN: char = '\u{E70D}';
    const CHEVRON_RIGHT: char = '\u{E76C}';

    fn item_icon(item: Item) -> char {
        match item {
            Item::Choice(Choice::InputMethod) => '\u{E765}',
            Item::Action(Action::RomajiTable) => '\u{E8C1}', // Characters
            Item::Toggle(Toggle::PrivateMode) => '\u{E727}', // InPrivate
            Item::Toggle(_) => '\u{E8D2}',
            Item::Choice(_) => '\u{E713}',
            Item::Action(_) => '\u{E8A5}', // Document
            Item::Count(_) | Item::NeuralLane => '\u{E946}', // Info
        }
    }

    /// The colours, from WinUI's theme resources laid over the background
    /// (GDI has no translucency), or the system's in high contrast.
    #[derive(Debug, Clone, Copy)]
    struct Palette {
        background: Rgb,
        card: Rgb,
        card_hover: Rgb,
        card_pressed: Rgb,
        card_stroke: Rgb,
        text: Rgb,
        text_secondary: Rgb,
        text_disabled: Rgb,
        control: Rgb,
        control_stroke: Rgb,
        accent: Rgb,
        on_accent: Rgb,
        switch_off: Rgb,
        switch_stroke: Rgb,
        nav_selected: Rgb,
        nav_selected_text: Rgb,
        flyout: Rgb,
        focus_outer: Rgb,
        focus_inner: Rgb,
        high_contrast: bool,
    }

    impl Palette {
        fn light() -> Palette {
            Palette {
                background: Rgb::hex(0xF3F3F3),
                card: Rgb::hex(0xFBFBFB),
                card_hover: Rgb::hex(0xF6F6F6),
                card_pressed: Rgb::hex(0xF5F5F5),
                card_stroke: Rgb::hex(0xE5E5E5),
                text: Rgb::hex(0x1A1A1A),
                text_secondary: Rgb::hex(0x5D5D5D),
                text_disabled: Rgb::hex(0xA0A0A0),
                control: Rgb::hex(0xFEFEFE),
                control_stroke: Rgb::hex(0xDADADA),
                accent: Rgb::hex(0x005FB8),
                on_accent: Rgb::hex(0xFFFFFF),
                switch_off: Rgb::hex(0xF5F5F5),
                switch_stroke: Rgb::hex(0x8B8B8B),
                nav_selected: Rgb::hex(0xEAEAEA),
                nav_selected_text: Rgb::hex(0x1A1A1A),
                flyout: Rgb::hex(0xF9F9F9),
                focus_outer: Rgb::hex(0x1A1A1A),
                focus_inner: Rgb::hex(0xFFFFFF),
                high_contrast: false,
            }
        }

        fn dark() -> Palette {
            Palette {
                background: Rgb::hex(0x202020),
                card: Rgb::hex(0x2B2B2B),
                card_hover: Rgb::hex(0x323232),
                card_pressed: Rgb::hex(0x282828),
                card_stroke: Rgb::hex(0x1D1D1D),
                text: Rgb::hex(0xFFFFFF),
                text_secondary: Rgb::hex(0xCFCFCF),
                text_disabled: Rgb::hex(0x787878),
                control: Rgb::hex(0x373737),
                control_stroke: Rgb::hex(0x434343),
                accent: Rgb::hex(0x60CDFF),
                on_accent: Rgb::hex(0x000000),
                switch_off: Rgb::hex(0x272727),
                switch_stroke: Rgb::hex(0x9E9E9E),
                nav_selected: Rgb::hex(0x2D2D2D),
                nav_selected_text: Rgb::hex(0xFFFFFF),
                flyout: Rgb::hex(0x2C2C2C),
                focus_outer: Rgb::hex(0xFFFFFF),
                focus_inner: Rgb::hex(0x000000),
                high_contrast: false,
            }
        }

        fn high_contrast() -> Palette {
            // SAFETY: GetSysColor only reads.
            let sys = |index| Rgb::from_colorref(unsafe { GetSysColor(index) });
            let window = sys(COLOR_WINDOW);
            let text = sys(COLOR_WINDOWTEXT);
            Palette {
                background: window,
                card: window,
                card_hover: window,
                card_pressed: window,
                card_stroke: text,
                text,
                text_secondary: text,
                text_disabled: sys(COLOR_GRAYTEXT),
                control: sys(COLOR_BTNFACE),
                control_stroke: sys(COLOR_BTNTEXT),
                accent: sys(COLOR_HIGHLIGHT),
                on_accent: sys(COLOR_HIGHLIGHTTEXT),
                switch_off: window,
                switch_stroke: text,
                nav_selected: sys(COLOR_HIGHLIGHT),
                nav_selected_text: sys(COLOR_HIGHLIGHTTEXT),
                flyout: window,
                focus_outer: text,
                focus_inner: window,
                high_contrast: true,
            }
        }
    }

    /// The fonts at the window's DPI.
    #[derive(Debug)]
    struct Fonts {
        body: HFONT,
        strong: HFONT,
        caption: HFONT,
        title: HFONT,
        icon: HFONT,
        icon_small: HFONT,
        icon_large: HFONT,
    }

    impl Fonts {
        fn new(dpi: u32, text_face: &[u16], icon_face: &[u16]) -> Fonts {
            let make = |pixels: i32, weight: u32, face: &[u16]| -> HFONT {
                let height = -(pixels * dpi as i32 + 48) / 96;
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
                        DEFAULT_CHARSET as u32,
                        0,
                        0,
                        CLEARTYPE_QUALITY as u32,
                        0,
                        face.as_ptr(),
                    )
                }
            };
            Fonts {
                body: make(14, FW_NORMAL, text_face),
                strong: make(14, FW_SEMIBOLD, text_face),
                caption: make(12, FW_NORMAL, text_face),
                title: make(28, FW_SEMIBOLD, text_face),
                icon: make(16, FW_NORMAL, icon_face),
                icon_small: make(12, FW_NORMAL, icon_face),
                icon_large: make(20, FW_NORMAL, icon_face),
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
                // SAFETY: created in `new`, deleted once, no longer selected
                // anywhere (every DC here selects its old font back).
                unsafe { DeleteObject(font as HGDIOBJ) };
            }
        }
    }

    /// What a child window is.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Role {
        /// A label drawn by the window: its text, font and whether it lies
        /// on a card.
        Label {
            kind: LabelKind,
            on_card: bool,
        },
        Nav,
        Combo,
        Switch,
        /// A whole card that is a push button: its icon and explanation.
        CardButton {
            icon: char,
            help: Option<&'static str>,
        },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum LabelKind {
        Title,
        Section,
        Header,
        Help,
    }

    #[derive(Debug, Clone)]
    struct Child {
        window: HWND,
        role: Role,
        /// What is drawn (the window text may differ: it is the accessible
        /// name and keeps the access key).
        shown: String,
        /// The card it belongs to, as an index in `Layout::cards`.
        card: Option<usize>,
    }

    #[derive(Default, Clone)]
    struct Layout {
        /// The cards the window paints, in pixels, and their icons.
        cards: Vec<(RECT, Option<char>)>,
        height: i32,
    }

    struct App {
        window: Cell<HWND>,
        palette: Palette,
        dark: bool,
        text_face: Vec<u16>,
        icon_face: Vec<u16>,
        dpi: Cell<u32>,
        fonts: RefCell<Option<Fonts>>,
        children: RefCell<Vec<Child>>,
        layout: RefCell<Layout>,
        background: HBRUSH,
        flyout: HBRUSH,
    }

    thread_local! {
        static APP: RefCell<Option<std::rc::Rc<App>>> = const { RefCell::new(None) };
    }

    fn app() -> Option<std::rc::Rc<App>> {
        APP.with(|app| app.borrow().clone())
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn scale(value: i32, dpi: u32) -> i32 {
        (value * dpi as i32 + 48) / 96
    }

    pub fn main() -> i32 {
        // SAFETY: before any window exists.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let controls = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        // SAFETY: the structure is valid for the call.
        unsafe { InitCommonControlsEx(&controls) };

        let args: Vec<String> = std::env::args().skip(1).collect();
        let forced = args
            .windows(2)
            .find(|pair| pair[0] == "--theme")
            .map(|pair| pair[1] == "dark");
        let high_contrast = high_contrast();
        let dark = !high_contrast && forced.unwrap_or_else(apps_use_dark);
        let palette = if high_contrast {
            Palette::high_contrast()
        } else if dark {
            Palette::dark()
        } else {
            Palette::light()
        };
        // Japanese text in the font Windows uses for Japanese UI text;
        // symbols from Segoe Fluent Icons (Windows 11) or Segoe MDL2 Assets
        // (Windows 10).
        let text_face = if font_exists("Yu Gothic UI") {
            wide("Yu Gothic UI")
        } else {
            wide("Segoe UI")
        };
        let icon_face = if font_exists("Segoe Fluent Icons") {
            wide("Segoe Fluent Icons")
        } else {
            wide("Segoe MDL2 Assets")
        };
        // SAFETY: plain GDI objects, released at the end of `main`.
        let (background, flyout) = unsafe {
            (
                CreateSolidBrush(palette.background.colorref()),
                CreateSolidBrush(palette.flyout.colorref()),
            )
        };
        let app = std::rc::Rc::new(App {
            window: Cell::new(null_mut()),
            palette,
            dark,
            text_face,
            icon_face,
            dpi: Cell::new(96),
            fonts: RefCell::new(None),
            children: RefCell::new(Vec::new()),
            layout: RefCell::new(Layout::default()),
            background,
            flyout,
        });
        APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));

        let class = wide("TsubameSettingsPrototypeWin32");
        // SAFETY: the class structure and strings are valid for the calls;
        // the window procedure handles every message it is given.
        let window = unsafe {
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let title = wide(T::SettingsTitle.get(LANG));
            CreateWindowExW(
                WS_EX_CONTROLPARENT,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        if window.is_null() {
            return 1;
        }
        // SAFETY: plain window calls on our own window; the message loop
        // hands keys to the dialog manager first, for Tab and access keys.
        unsafe {
            ShowWindow(window, SW_SHOW);
            UpdateWindow(window);
            let mut message = MSG::default();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                if IsDialogMessageW(window, &message) == 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        APP.with(|slot| *slot.borrow_mut() = None);
        drop(app.fonts.borrow_mut().take());
        // SAFETY: created above, no longer used by any window.
        unsafe {
            DeleteObject(background as HGDIOBJ);
            DeleteObject(flyout as HGDIOBJ);
        }
        0
    }

    fn font_exists(face: &str) -> bool {
        unsafe extern "system" fn found(
            _: *const LOGFONTW,
            _: *const TEXTMETRICW,
            _: u32,
            data: LPARAM,
        ) -> i32 {
            // SAFETY: `data` is the address of the flag below, alive for
            // the enumeration.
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
        // SAFETY: a screen DC for the enumeration, released after it; the
        // callback writes only the flag.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            EnumFontFamiliesExW(dc, &font, Some(found), (&raw mut exists) as LPARAM, 0);
            DeleteDC(dc);
        }
        let _ = size_of::<ENUMLOGFONTEXW>();
        exists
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

    fn apps_use_dark() -> bool {
        let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let name = wide("AppsUseLightTheme");
        let mut value: u32 = 1;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: NUL-terminated strings; a DWORD buffer with its size.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&raw mut value).cast(),
                &mut size,
            )
        };
        status == 0 && value == 0
    }

    // -- Drawing -----------------------------------------------------------

    /// A 32-bit bitmap to draw into, then copy to the screen in one go.
    struct Surface {
        dc: HDC,
        bitmap: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u32,
        width: i32,
        height: i32,
    }

    impl Surface {
        fn new(width: i32, height: i32) -> Option<Surface> {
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
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bitmap.is_null() || bits.is_null() {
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

        fn canvas(&mut self) -> Canvas<'_> {
            // SAFETY: GDI is done with the bitmap after GdiFlush; the bits
            // are width * height pixels, alive as long as `self`.
            unsafe {
                GdiFlush();
                Canvas {
                    pixels: core::slice::from_raw_parts_mut(
                        self.bits,
                        (self.width * self.height) as usize,
                    ),
                    width: self.width as usize,
                    height: self.height as usize,
                }
            }
        }

        fn text(&self, text: &str, font: HFONT, color: Rgb, rect: RECT, flags: u32) {
            let text: Vec<u16> = text.encode_utf16().collect();
            let mut rect = rect;
            // SAFETY: our DC; the font is selected and put back; the text's
            // length is given.
            unsafe {
                let old = SelectObject(self.dc, font as HGDIOBJ);
                SetTextColor(self.dc, color.colorref());
                DrawTextW(
                    self.dc,
                    text.as_ptr(),
                    text.len() as i32,
                    &mut rect,
                    flags | DT_NOPREFIX,
                );
                SelectObject(self.dc, old);
            }
        }

        fn copy_to(&self, dc: HDC, x: i32, y: i32) {
            // SAFETY: both DCs are valid for the call.
            unsafe { BitBlt(dc, x, y, self.width, self.height, self.dc, 0, 0, SRCCOPY) };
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

    fn rect_f(rect: &RECT) -> Rect {
        [
            rect.left as f32,
            rect.top as f32,
            rect.right as f32,
            rect.bottom as f32,
        ]
    }

    fn inset(rect: Rect, by: f32) -> Rect {
        [rect[0] + by, rect[1] + by, rect[2] - by, rect[3] - by]
    }

    /// Fluent's focus rectangle: two pixels of the outer colour around
    /// `shape`, one of the inner colour between, at this DPI.
    fn focus_ring(canvas: &mut Canvas<'_>, shape: Rect, radius: f32, palette: &Palette, s: f32) {
        let outer = inset(shape, -3.0 * s);
        canvas.round_rect_stroke(outer, radius + 3.0 * s, 2.0 * s, palette.focus_outer);
        let inner = inset(shape, -s);
        canvas.round_rect_stroke(inner, radius + 1.0 * s, 1.0 * s, palette.focus_inner);
    }

    fn text_size(font: HFONT, text: &str, width: i32, flags: u32) -> (i32, i32) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: 0,
        };
        // SAFETY: a memory DC for measuring, released after; the font is
        // selected and put back.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let old = SelectObject(dc, font as HGDIOBJ);
            DrawTextW(
                dc,
                wide.as_ptr(),
                wide.len() as i32,
                &mut rect,
                flags | DT_CALCRECT | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            DeleteDC(dc);
        }
        (rect.right - rect.left, rect.bottom - rect.top)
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

    fn keyboard_cues(window: HWND) -> bool {
        // SAFETY: a query of a control's state.
        let state = unsafe { SendMessageW(window, WM_QUERYUISTATE, 0, 0) } as u32;
        state & UISF_HIDEFOCUS == 0
    }

    // -- The window --------------------------------------------------------

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let Some(app) = app() else {
            // SAFETY: the default handling.
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        };
        match message {
            WM_CREATE => {
                app.window.set(window);
                // SAFETY: our window.
                let dpi = unsafe { GetDpiForWindow(window) }.max(96);
                app.dpi.set(dpi);
                *app.fonts.borrow_mut() = Some(Fonts::new(dpi, &app.text_face, &app.icon_face));
                look(&app, window);
                build(&app, window);
                let height = measure(&app, scale(WIDTH, dpi)).height;
                size_window(
                    window,
                    dpi,
                    scale(WIDTH, dpi),
                    height.max(scale(MIN_HEIGHT, dpi)),
                );
                0
            }
            WM_SIZE => {
                place(&app);
                0
            }
            WM_DPICHANGED => {
                let dpi = u32::from((wparam >> 16) as u16).max(96);
                app.dpi.set(dpi);
                *app.fonts.borrow_mut() = Some(Fonts::new(dpi, &app.text_face, &app.icon_face));
                set_fonts(&app);
                // SAFETY: lparam is the suggested rectangle, valid for the
                // message.
                let rect = unsafe { &*(lparam as *const RECT) };
                // SAFETY: our window.
                unsafe {
                    SetWindowPos(
                        window,
                        null_mut(),
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    InvalidateRect(window, null(), 1);
                }
                0
            }
            WM_GETMINMAXINFO => {
                // SAFETY: lparam is the structure Windows passes.
                let info = unsafe { &mut *(lparam as *mut MINMAXINFO) };
                let dpi = app.dpi.get();
                info.ptMinTrackSize.x = scale(640, dpi);
                info.ptMinTrackSize.y = scale(360, dpi);
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                // SAFETY: the window's own paint cycle.
                let dc = unsafe { BeginPaint(window, &mut paint) };
                paint_window(&app, window, dc);
                // SAFETY: as above.
                unsafe { EndPaint(window, &paint) };
                0
            }
            WM_PRINTCLIENT => {
                paint_window(&app, window, wparam as HDC);
                0
            }
            WM_CTLCOLORLISTBOX => {
                let nav = app
                    .children
                    .borrow()
                    .iter()
                    .any(|c| c.window == lparam as HWND && c.role == Role::Nav);
                if nav {
                    app.background as LRESULT
                } else {
                    app.flyout as LRESULT
                }
            }
            WM_MEASUREITEM => {
                // SAFETY: lparam is the structure Windows passes.
                let item = unsafe { &mut *(lparam as *mut MEASUREITEMSTRUCT) };
                let dpi = app.dpi.get();
                item.itemHeight = match item.CtlType {
                    ODT_LISTBOX => scale(NAV_ITEM, dpi) as u32,
                    // The selection field: the control's height less its
                    // frame; the items of the list a little taller.
                    ODT_COMBOBOX if item.itemID == u32::MAX => {
                        (scale(CONTROL_HEIGHT + 2 * FOCUS, dpi) - 6).max(8) as u32
                    }
                    _ => scale(CONTROL_HEIGHT, dpi) as u32,
                };
                1
            }
            WM_DRAWITEM => {
                // SAFETY: lparam is the structure Windows passes.
                let item = unsafe { &*(lparam as *const DRAWITEMSTRUCT) };
                draw_item(&app, item);
                1
            }
            WM_NOTIFY => {
                // SAFETY: lparam is at least an NMHDR for every WM_NOTIFY.
                let header = unsafe { &*(lparam as *const NMHDR) };
                if header.code == NM_CUSTOMDRAW {
                    // SAFETY: NM_CUSTOMDRAW from a button carries an
                    // NMCUSTOMDRAW.
                    let draw = unsafe { &*(lparam as *const NMCUSTOMDRAW) };
                    return custom_draw(&app, draw);
                }
                0
            }
            WM_COMMAND => {
                let code = (wparam >> 16) as u32;
                let control = lparam as HWND;
                if code == CBN_SELCHANGE {
                    // SAFETY: a control of ours.
                    unsafe { InvalidateRect(control, null(), 0) };
                }
                0
            }
            WM_CLOSE => {
                // SAFETY: our window.
                unsafe { DestroyWindow(window) };
                0
            }
            WM_DESTROY => {
                // SAFETY: ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
                0
            }
            // SAFETY: the default handling.
            _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
    }

    /// Dark title bar, and the system backdrop on it (Windows 11 22H2 and
    /// later; elsewhere the call fails and nothing changes).
    fn look(app: &App, window: HWND) {
        let dark: i32 = i32::from(app.dark);
        let backdrop: i32 = DWMSBT_MAINWINDOW;
        // SAFETY: each attribute takes a 32-bit value of the given size.
        unsafe {
            DwmSetWindowAttribute(
                window,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark).cast(),
                4,
            );
            if !app.palette.high_contrast {
                DwmSetWindowAttribute(
                    window,
                    DWMWA_SYSTEMBACKDROP_TYPE as u32,
                    (&raw const backdrop).cast(),
                    4,
                );
            }
        }
    }

    fn size_window(window: HWND, dpi: u32, width: i32, height: i32) {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // SAFETY: plain window calls on our own window.
        unsafe {
            AdjustWindowRectExForDpi(&mut rect, WS_OVERLAPPEDWINDOW, 0, WS_EX_CONTROLPARENT, dpi);
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            let screen_w =
                windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(SM_CXSCREEN);
            let screen_h =
                windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(SM_CYSCREEN);
            SetWindowPos(
                window,
                null_mut(),
                ((screen_w - w) / 2).max(0),
                ((screen_h - h) / 2).max(0),
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn create(parent: HWND, class: &str, text: &str, style: u32, id: u16) -> HWND {
        let class = wide(class);
        let text = wide(text);
        // SAFETY: NUL-terminated strings; a child of our window.
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                parent,
                id as usize as _,
                GetModuleHandleW(null()),
                null(),
            )
        }
    }

    type Procedure = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

    /// Replaces a control's window procedure with one that calls it. The
    /// original is kept in the control's user data (the application's to
    /// use), where `original` finds it from the first message on.
    fn subclass(control: HWND, procedure: Procedure) {
        // SAFETY: our control; a window procedure of the right type.
        // (Get/SetWindowLongW, of 32 bits, on 32-bit Windows.)
        unsafe {
            let original = GetWindowLongPtrW(control, GWLP_WNDPROC);
            SetWindowLongPtrW(control, GWLP_USERDATA, original);
            SetWindowLongPtrW(control, GWLP_WNDPROC, procedure as *const () as usize as _);
        }
    }

    /// The window procedure `subclass` replaced (None before it did).
    fn original(control: HWND) -> WNDPROC {
        // SAFETY: the user data is 0 or a window procedure (`subclass`).
        unsafe {
            core::mem::transmute::<isize, WNDPROC>(
                GetWindowLongPtrW(control, GWLP_USERDATA) as isize
            )
        }
    }

    /// Creates the controls of the first page, in the order Tab visits
    /// them: the list of pages, then each group's items. A field's label
    /// comes just before it, which is how Windows names fields.
    fn build(app: &App, window: HWND) {
        let mut children = Vec::new();
        let mut id = FIRST_ID;
        let mut next = || {
            id += 1;
            id
        };
        let label = |children: &mut Vec<Child>,
                     text: &str,
                     kind: LabelKind,
                     card: Option<usize>,
                     id: u16| {
            // Plain static text, so that UI Automation calls it text (an
            // owner-drawn static is an image to it); painted by
            // `static_proc`.
            let style = if kind == LabelKind::Header && text.contains('&') {
                SS_NOTIFY
            } else {
                SS_NOPREFIX
            };
            let shown = shown_label(text);
            let hwnd = create(window, "STATIC", text, style, id);
            subclass(hwnd, static_proc);
            children.push(Child {
                window: hwnd,
                role: Role::Label {
                    kind,
                    on_card: card.is_some(),
                },
                shown,
                card,
            });
        };

        // The list of pages, named by a label before it, as fields are.
        let name = T::Pages.get(LANG);
        let hwnd = create(window, "STATIC", name, SS_NOPREFIX, ID_NAV_LABEL);
        children.push(Child {
            window: hwnd,
            role: Role::Label {
                kind: LabelKind::Help,
                on_card: false,
            },
            shown: String::new(),
            card: None,
        });
        let nav = create(
            window,
            "LISTBOX",
            name,
            (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32
                | WS_TABSTOP,
            ID_NAV,
        );
        for page in PAGES {
            let title = wide(page.title.get(LANG));
            // SAFETY: a NUL-terminated string for the list box to copy.
            unsafe { SendMessageW(nav, LB_ADDSTRING, 0, title.as_ptr() as LPARAM) };
        }
        // SAFETY: a message to our list box.
        unsafe { SendMessageW(nav, LB_SETCURSEL, 0, 0) };
        children.push(Child {
            window: nav,
            role: Role::Nav,
            shown: String::new(),
            card: None,
        });

        let page = &PAGES[0];
        label(
            &mut children,
            page.title.get(LANG),
            LabelKind::Title,
            None,
            next(),
        );
        let mut card = 0;
        for group in page.groups {
            label(
                &mut children,
                group.title.get(LANG),
                LabelKind::Section,
                None,
                next(),
            );
            for &item in group.items {
                let help = text::item_help(LANG, item);
                match item {
                    Item::Choice(choice) => {
                        label(
                            &mut children,
                            text::item_label(LANG, item),
                            LabelKind::Header,
                            Some(card),
                            next(),
                        );
                        let combo = create(
                            window,
                            "COMBOBOX",
                            "",
                            (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32
                                | WS_TABSTOP
                                | WS_VSCROLL,
                            next(),
                        );
                        for value in choice.values() {
                            let shown = wide(text::choice_value(LANG, choice, value));
                            // SAFETY: a NUL-terminated string to copy.
                            unsafe {
                                SendMessageW(combo, CB_ADDSTRING, 0, shown.as_ptr() as LPARAM)
                            };
                        }
                        // Made-up: the first value is chosen.
                        // SAFETY: a message to our combo box.
                        unsafe { SendMessageW(combo, CB_SETCURSEL, 0, 0) };
                        subclass(combo, combo_proc);
                        children.push(Child {
                            window: combo,
                            role: Role::Combo,
                            shown: String::new(),
                            card: Some(card),
                        });
                        if let Some(help) = help {
                            label(&mut children, help, LabelKind::Help, Some(card), next());
                        }
                    }
                    Item::Toggle(_) => {
                        let text = text::item_label(LANG, item);
                        let header =
                            create(window, "STATIC", &shown_label(text), SS_NOPREFIX, next());
                        subclass(header, static_proc);
                        children.push(Child {
                            window: header,
                            role: Role::Label {
                                kind: LabelKind::Header,
                                on_card: true,
                            },
                            shown: shown_label(text),
                            card: Some(card),
                        });
                        if let Some(help) = help {
                            label(&mut children, help, LabelKind::Help, Some(card), next());
                        }
                        // The switch: a check box, so that UI Automation,
                        // Space and the access key work as for any check
                        // box; drawn as a switch.
                        let switch = create(
                            window,
                            "BUTTON",
                            text,
                            BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
                            next(),
                        );
                        children.push(Child {
                            window: switch,
                            role: Role::Switch,
                            shown: String::new(),
                            card: Some(card),
                        });
                    }
                    Item::Action(_) => {
                        let text = text::item_label(LANG, item);
                        let button = create(
                            window,
                            "BUTTON",
                            text,
                            BS_PUSHBUTTON as u32 | WS_TABSTOP,
                            next(),
                        );
                        children.push(Child {
                            window: button,
                            role: Role::CardButton {
                                icon: item_icon(item),
                                help,
                            },
                            shown: shown_label(text),
                            card: Some(card),
                        });
                    }
                    Item::Count(count) => {
                        let value = match count {
                            Count::Entries => 12,
                            Count::Lessons => 345,
                            Count::History => 67,
                        };
                        let shown = text::count(LANG, count, Some(value));
                        label(&mut children, &shown, LabelKind::Header, Some(card), next());
                    }
                    Item::NeuralLane => {
                        label(
                            &mut children,
                            text::neural_state(LANG, None).as_str(),
                            LabelKind::Header,
                            Some(card),
                            next(),
                        );
                    }
                }
                card += 1;
            }
        }
        *app.children.borrow_mut() = children;
        set_fonts(app);
        // SAFETY: our list box.
        unsafe { SetFocus(nav) };
    }

    fn set_fonts(app: &App) {
        let fonts = app.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else {
            return;
        };
        let dpi = app.dpi.get();
        for child in app.children.borrow().iter() {
            let font = match child.role {
                Role::Label {
                    kind: LabelKind::Title,
                    ..
                } => fonts.title,
                Role::Label {
                    kind: LabelKind::Section,
                    ..
                } => fonts.strong,
                Role::Label {
                    kind: LabelKind::Help,
                    ..
                } => fonts.caption,
                _ => fonts.body,
            };
            // SAFETY: messages to our controls; the fonts outlive them
            // (replaced only after the controls have the new ones).
            unsafe {
                SendMessageW(child.window, WM_SETFONT, font as WPARAM, 0);
                match child.role {
                    Role::Nav => {
                        SendMessageW(
                            child.window,
                            LB_SETITEMHEIGHT,
                            0,
                            scale(NAV_ITEM, dpi) as LPARAM,
                        );
                    }
                    Role::Combo => {
                        SendMessageW(
                            child.window,
                            CB_SETITEMHEIGHT,
                            usize::MAX,
                            (scale(CONTROL_HEIGHT + 2 * FOCUS, dpi) - 6).max(8) as LPARAM,
                        );
                        SendMessageW(
                            child.window,
                            CB_SETITEMHEIGHT,
                            0,
                            scale(CONTROL_HEIGHT, dpi) as LPARAM,
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    /// Where everything goes for a client area `width` pixels wide.
    struct Placed {
        rects: Vec<RECT>,
        layout: Layout,
        height: i32,
    }

    fn measure(app: &App, width: i32) -> Placed {
        let dpi = app.dpi.get();
        let s = |v: i32| scale(v, dpi);
        let fonts = app.fonts.borrow();
        let fonts = fonts.as_ref().expect("fonts are made before the layout");
        let children = app.children.borrow();
        let mut rects = vec![RECT::default(); children.len()];
        let mut layout = Layout::default();

        let left = s(NAV_WIDTH) + s(CONTENT_GAP);
        let right = (width - s(CONTENT_RIGHT)).max(left + s(200));
        let mut y = s(12);
        let mut first_section = true;
        let mut index = 0;
        while index < children.len() {
            let child = &children[index];
            match child.role {
                Role::Nav => {
                    rects[index] = RECT {
                        left: s(4),
                        top: s(8),
                        right: s(NAV_WIDTH) - s(4),
                        bottom: 0, // to the bottom, below
                    };
                    index += 1;
                }
                Role::Label {
                    kind: LabelKind::Title,
                    ..
                } => {
                    let (_, h) = text_size(fonts.title, &child.shown, right - left, DT_SINGLELINE);
                    rects[index] = RECT {
                        left,
                        top: y,
                        right,
                        bottom: y + h,
                    };
                    y += h;
                    index += 1;
                }
                Role::Label {
                    kind: LabelKind::Section,
                    ..
                } => {
                    y += if first_section { s(16) } else { s(28) };
                    first_section = false;
                    let (_, h) = text_size(fonts.strong, &child.shown, right - left, DT_WORDBREAK);
                    rects[index] = RECT {
                        left: left + s(2),
                        top: y,
                        right,
                        bottom: y + h,
                    };
                    y += h + s(8);
                    index += 1;
                }
                _ if child.card.is_some() => {
                    // All the children of this card.
                    let card = child.card;
                    let end = children[index..]
                        .iter()
                        .position(|c| c.card != card)
                        .map_or(children.len(), |n| index + n);
                    let members = index..end;
                    let top = y;
                    let card_rect = place_card(
                        &children[members.clone()],
                        &mut rects[members.clone()],
                        fonts,
                        dpi,
                        left,
                        right,
                        top,
                    );
                    let icon = children[members.clone()].iter().find_map(|c| match c.role {
                        Role::CardButton { .. } => None,
                        _ => Some(()),
                    });
                    let is_button = children[members.clone()]
                        .iter()
                        .any(|c| matches!(c.role, Role::CardButton { .. }));
                    if !is_button {
                        layout.cards.push((
                            card_rect,
                            icon.map(|()| card_icon(&children[members.clone()])),
                        ));
                    }
                    y = card_rect.bottom + s(CARD_GAP);
                    index = end;
                }
                _ => {
                    // The label of the list of pages: no room of its own.
                    rects[index] = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    index += 1;
                }
            }
        }
        let height = y + s(24);
        layout.height = height;
        Placed {
            rects,
            layout,
            height,
        }
    }

    fn card_icon(members: &[Child]) -> char {
        // The icon of the card's item: found again from what its controls
        // are (the model's item is not kept per control).
        if members.iter().any(|c| c.role == Role::Switch) {
            '\u{E727}'
        } else if members.iter().any(|c| c.role == Role::Combo) {
            '\u{E765}'
        } else {
            '\u{E946}'
        }
    }

    /// Places the controls of one card from `top`; returns the card.
    fn place_card(
        members: &[Child],
        rects: &mut [RECT],
        fonts: &Fonts,
        dpi: u32,
        left: i32,
        right: i32,
        top: i32,
    ) -> RECT {
        let s = |v: i32| scale(v, dpi);
        let focus = s(FOCUS);
        // A card that is a button: one control, the whole card.
        if let Some((i, child)) = members
            .iter()
            .enumerate()
            .find(|(_, c)| matches!(c.role, Role::CardButton { .. }))
        {
            let help = match child.role {
                Role::CardButton { help, .. } => help,
                _ => None,
            };
            let text_left = left + s(CARD_PAD + CARD_ICON + CARD_PAD);
            let text_width = right - s(CARD_PAD + 12 + CARD_PAD) - text_left;
            let (_, header) = text_size(fonts.body, &child.shown, text_width, DT_WORDBREAK);
            let help_h = help.map_or(0, |h| {
                text_size(fonts.caption, h, text_width, DT_WORDBREAK).1
            });
            let height = (header + help_h + s(26)).max(s(if help.is_some() { 62 } else { 48 }));
            rects[i] = RECT {
                left: left - focus,
                top: top - focus,
                right: right + focus,
                bottom: top + height + focus,
            };
            return RECT {
                left,
                top,
                right,
                bottom: top + height,
            };
        }
        // The control on the right, and its width.
        let control = members
            .iter()
            .position(|c| matches!(c.role, Role::Combo | Role::Switch));
        let control_width = control.map_or(0, |i| match members[i].role {
            Role::Combo => {
                // As wide as its longest value, and at least 160.
                let mut widest = 0;
                let count = 16;
                for index in 0..count {
                    let text = combo_text(members[i].window, index);
                    if text.is_empty() {
                        break;
                    }
                    widest = widest.max(text_size(fonts.body, &text, 10_000, DT_SINGLELINE).0);
                }
                (widest + s(11 + 12 + 12 + 12)).max(s(160))
            }
            _ => {
                let label = text_size(fonts.body, "オフ", 10_000, DT_SINGLELINE).0;
                label + s(12 + SWITCH_WIDTH)
            }
        });
        let text_left = left + s(CARD_PAD + CARD_ICON + CARD_PAD);
        let text_right = right - s(CARD_PAD) - control_width - s(CARD_PAD);
        let text_width = (text_right - text_left).max(s(120));
        let mut heights = Vec::new();
        for child in members {
            let h = match child.role {
                Role::Label {
                    kind: LabelKind::Header,
                    ..
                } => text_size(fonts.body, &child.shown, text_width, DT_WORDBREAK).1,
                Role::Label {
                    kind: LabelKind::Help,
                    ..
                } => text_size(fonts.caption, &child.shown, text_width, DT_WORDBREAK).1,
                _ => 0,
            };
            heights.push(h);
        }
        let texts: i32 = heights.iter().sum::<i32>()
            + if heights.iter().filter(|h| **h > 0).count() > 1 {
                s(2)
            } else {
                0
            };
        let has_help = members.iter().any(|c| {
            matches!(
                c.role,
                Role::Label {
                    kind: LabelKind::Help,
                    ..
                }
            )
        });
        let height = (texts + s(26)).max(s(if has_help { 62 } else { 48 }));
        let mut y = top + (height - texts) / 2;
        // Header first, then help, whatever the order of the controls.
        for kind in [LabelKind::Header, LabelKind::Help] {
            for (i, child) in members.iter().enumerate() {
                if child.role
                    == (Role::Label {
                        kind,
                        on_card: true,
                    })
                {
                    rects[i] = RECT {
                        left: text_left,
                        top: y,
                        right: text_left + text_width,
                        bottom: y + heights[i],
                    };
                    y += heights[i] + s(2);
                }
            }
        }
        if let Some(i) = control {
            let h = s(CONTROL_HEIGHT);
            let cy = top + (height - h) / 2;
            let x = right - s(CARD_PAD) - control_width;
            rects[i] = RECT {
                left: x - focus,
                top: cy - focus,
                right: x + control_width + focus,
                bottom: cy + h + focus,
            };
        }
        RECT {
            left,
            top,
            right,
            bottom: top + height,
        }
    }

    fn combo_text(combo: HWND, index: usize) -> String {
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
            String::from_utf16_lossy(&buffer[..got as usize])
        }
    }

    fn list_text(list: HWND, index: usize) -> String {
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
            String::from_utf16_lossy(&buffer[..got as usize])
        }
    }

    /// Moves every control to its place for the current client size.
    fn place(app: &App) {
        let window = app.window.get();
        let mut client = RECT::default();
        // SAFETY: our window.
        unsafe { GetClientRect(window, &mut client) };
        let placed = measure(app, client.right);
        let windows: Vec<(HWND, Role)> = app
            .children
            .borrow()
            .iter()
            .map(|c| (c.window, c.role))
            .collect();
        let dpi = app.dpi.get();
        *app.layout.borrow_mut() = placed.layout;
        for ((hwnd, role), rect) in windows.iter().zip(&placed.rects) {
            let mut rect = *rect;
            if *role == Role::Combo {
                // A combo box's height holds its open list too; the closed
                // control is as tall as its selection field.
                rect.bottom += scale(240, dpi);
            }
            if rect.bottom == 0 && rect.right > 0 && rect.top > 0 {
                // The list of pages: down to the bottom.
                rect.bottom = client.bottom - scale(8, dpi);
            }
            // SAFETY: our controls.
            unsafe {
                SetWindowPos(
                    *hwnd,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        // SAFETY: our window.
        unsafe { InvalidateRect(window, null(), 0) };
    }

    fn paint_window(app: &App, window: HWND, dc: HDC) {
        let mut client = RECT::default();
        // SAFETY: our window.
        unsafe { GetClientRect(window, &mut client) };
        let Some(mut surface) = Surface::new(client.right, client.bottom) else {
            return;
        };
        let palette = app.palette;
        let s = app.dpi.get() as f32 / 96.0;
        let layout = app.layout.borrow();
        {
            let mut canvas = surface.canvas();
            canvas.fill(palette.background);
            for (card, _) in &layout.cards {
                let shape = rect_f(card);
                canvas.round_rect(shape, CARD_RADIUS * s, palette.card);
                canvas.round_rect_stroke(shape, CARD_RADIUS * s, 1.0, palette.card_stroke);
            }
        }
        let fonts = app.fonts.borrow();
        if let Some(fonts) = fonts.as_ref() {
            let dpi = app.dpi.get();
            for (card, icon) in &layout.cards {
                if let Some(icon) = icon {
                    let rect = RECT {
                        left: card.left + scale(CARD_PAD, dpi),
                        top: card.top,
                        right: card.left + scale(CARD_PAD + CARD_ICON, dpi),
                        bottom: card.bottom,
                    };
                    surface.text(
                        &icon.to_string(),
                        fonts.icon_large,
                        palette.text,
                        rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
        }
        surface.copy_to(dc, 0, 0);
    }

    fn draw_item(app: &App, item: &DRAWITEMSTRUCT) {
        let rect = item.rcItem;
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let Some(mut surface) = Surface::new(width, height) else {
            return;
        };
        let palette = app.palette;
        let dpi = app.dpi.get();
        let s = dpi as f32 / 96.0;
        let fonts = app.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else {
            return;
        };
        let local = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        match item.CtlType {
            ODT_LISTBOX => {
                let selected = item.itemState & ODS_SELECTED != 0;
                let mut canvas = surface.canvas();
                canvas.fill(palette.background);
                let shape = [0.0, 2.0 * s, width as f32, height as f32 - 2.0 * s];
                if selected {
                    canvas.round_rect(shape, 4.0 * s, palette.nav_selected);
                    let pill_h = 16.0 * s;
                    let top = (height as f32 - pill_h) / 2.0;
                    canvas.round_rect(
                        [0.0, top, 3.0 * s, top + pill_h],
                        1.5 * s,
                        if palette.high_contrast {
                            palette.nav_selected_text
                        } else {
                            palette.accent
                        },
                    );
                }
                if item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0 {
                    canvas.round_rect_stroke(shape, 4.0 * s, 2.0 * s, palette.focus_outer);
                }
                let color = if selected {
                    palette.nav_selected_text
                } else {
                    palette.text
                };
                let index = item.itemID as usize;
                if let Some(icon) = PAGE_ICONS.get(index) {
                    let icon_rect = RECT {
                        left: scale(16, dpi),
                        top: 0,
                        right: scale(16 + 16, dpi),
                        bottom: height,
                    };
                    surface.text(
                        &icon.to_string(),
                        fonts.icon,
                        color,
                        icon_rect,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
                let text_rect = RECT {
                    left: scale(16 + 16 + 16, dpi),
                    ..local
                };
                let text = list_text(item.hwndItem, index);
                surface.text(
                    &text,
                    fonts.body,
                    color,
                    text_rect,
                    DT_VCENTER | DT_SINGLELINE,
                );
            }
            ODT_COMBOBOX if item.itemState & ODS_COMBOBOXEDIT != 0 => {
                // The selection field, should the control draw it itself.
                draw_combo(app, item.hwndItem, &mut surface, false);
            }
            ODT_COMBOBOX => {
                // An item of the open list.
                let selected = item.itemState & ODS_SELECTED != 0;
                let mut canvas = surface.canvas();
                canvas.fill(palette.flyout);
                let shape = [
                    4.0 * s,
                    2.0 * s,
                    width as f32 - 4.0 * s,
                    height as f32 - 2.0 * s,
                ];
                if selected {
                    canvas.round_rect(shape, 4.0 * s, palette.nav_selected);
                    let pill_h = 16.0 * s;
                    let top = (height as f32 - pill_h) / 2.0;
                    canvas.round_rect(
                        [4.0 * s, top, 7.0 * s, top + pill_h],
                        1.5 * s,
                        palette.accent,
                    );
                }
                let text = combo_text(item.hwndItem, item.itemID as usize);
                let color = if item.itemState & ODS_DISABLED != 0 {
                    palette.text_disabled
                } else if selected {
                    palette.nav_selected_text
                } else {
                    palette.text
                };
                let text_rect = RECT {
                    left: scale(16, dpi),
                    ..local
                };
                surface.text(
                    &text,
                    fonts.body,
                    color,
                    text_rect,
                    DT_VCENTER | DT_SINGLELINE,
                );
            }
            _ => return,
        }
        surface.copy_to(item.hDC, rect.left, rect.top);
    }

    /// Draws a combo box: the control, its value and its chevron.
    fn draw_combo(app: &App, combo: HWND, surface: &mut Surface, whole: bool) {
        let palette = app.palette;
        let dpi = app.dpi.get();
        let s = dpi as f32 / 96.0;
        let fonts = app.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else {
            return;
        };
        let (width, height) = (surface.width, surface.height);
        // SAFETY: queries of our control.
        let (focused, enabled) = unsafe { (GetFocus() == combo, IsWindowEnabled(combo) != 0) };
        let margin = if whole { FOCUS as f32 * s } else { 0.0 };
        let shape = [
            margin,
            margin,
            width as f32 - margin,
            height as f32 - margin,
        ];
        {
            let mut canvas = surface.canvas();
            canvas.fill(palette.card);
            canvas.round_rect(shape, 4.0 * s, palette.control);
            canvas.round_rect_stroke(shape, 4.0 * s, 1.0, palette.control_stroke);
            if whole && focused && keyboard_cues(combo) {
                focus_ring(&mut canvas, shape, 4.0 * s, &palette, s);
            }
        }
        // SAFETY: a query of our control.
        let index = unsafe { SendMessageW(combo, CB_GETCURSEL, 0, 0) };
        let text = if index >= 0 {
            combo_text(combo, index as usize)
        } else {
            String::new()
        };
        let color = if enabled {
            palette.text
        } else {
            palette.text_disabled
        };
        let m = margin as i32;
        let text_rect = RECT {
            left: m + scale(11, dpi),
            top: m,
            right: width - m - scale(32, dpi),
            bottom: height - m,
        };
        surface.text(
            &text,
            fonts.body,
            color,
            text_rect,
            DT_VCENTER | DT_SINGLELINE,
        );
        let chevron = RECT {
            left: width - m - scale(32, dpi),
            top: m,
            right: width - m - scale(8, dpi),
            bottom: height - m,
        };
        surface.text(
            &CHEVRON_DOWN.to_string(),
            fonts.icon_small,
            palette.text_secondary,
            chevron,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    /// Draws a label: its text on the card's or the page's background.
    fn draw_label(app: &App, label: HWND, surface: &mut Surface) {
        let palette = app.palette;
        let fonts = app.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else {
            return;
        };
        let children = app.children.borrow();
        let Some(child) = children.iter().find(|c| c.window == label) else {
            return;
        };
        let Role::Label { kind, on_card } = child.role else {
            return;
        };
        surface.canvas().fill(if on_card {
            palette.card
        } else {
            palette.background
        });
        let (font, color, flags) = match kind {
            LabelKind::Title => (fonts.title, palette.text, DT_SINGLELINE),
            LabelKind::Section => (fonts.strong, palette.text, DT_WORDBREAK),
            LabelKind::Header => (fonts.body, palette.text, DT_WORDBREAK),
            LabelKind::Help => (fonts.caption, palette.text_secondary, DT_WORDBREAK),
        };
        let local = RECT {
            left: 0,
            top: 0,
            right: surface.width,
            bottom: surface.height,
        };
        surface.text(&child.shown, font, color, local, flags | DT_LEFT);
    }

    /// A label's own window procedure: the static control, painted by us.
    unsafe extern "system" fn static_proc(
        label: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let procedure = original(label);
        let (Some(app), Some(_)) = (app(), procedure) else {
            // SAFETY: the default handling.
            return unsafe { DefWindowProcW(label, message, wparam, lparam) };
        };
        let paint = |dc: HDC| {
            let mut rect = RECT::default();
            // SAFETY: our control.
            unsafe { GetClientRect(label, &mut rect) };
            if let Some(mut surface) = Surface::new(rect.right, rect.bottom) {
                draw_label(&app, label, &mut surface);
                surface.copy_to(dc, 0, 0);
            }
        };
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                // SAFETY: the control's own paint cycle.
                let dc = unsafe { BeginPaint(label, &mut ps) };
                paint(dc);
                // SAFETY: as above.
                unsafe { EndPaint(label, &ps) };
                0
            }
            WM_PRINTCLIENT => {
                paint(wparam as HDC);
                0
            }
            WM_ERASEBKGND => 1,
            _ => {
                // SAFETY: the control's original procedure.
                let result = unsafe { CallWindowProcW(procedure, label, message, wparam, lparam) };
                if matches!(message, WM_UPDATEUISTATE | WM_ENABLE | WM_SETTEXT) {
                    // The control may draw on these by itself: draw over it.
                    // SAFETY: our control.
                    unsafe { InvalidateRect(label, null(), 0) };
                }
                result
            }
        }
    }

    /// The combo box's own window procedure, with its painting replaced.
    unsafe extern "system" fn combo_proc(
        combo: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let Some(app) = app() else {
            // SAFETY: the default handling.
            return unsafe { DefWindowProcW(combo, message, wparam, lparam) };
        };
        let procedure = original(combo);
        if procedure.is_none() {
            // SAFETY: the default handling.
            return unsafe { DefWindowProcW(combo, message, wparam, lparam) };
        }
        let paint = |dc: HDC| {
            let mut rect = RECT::default();
            // SAFETY: our control.
            unsafe { GetClientRect(combo, &mut rect) };
            if let Some(mut surface) = Surface::new(rect.right, rect.bottom) {
                draw_combo(&app, combo, &mut surface, true);
                surface.copy_to(dc, 0, 0);
            }
        };
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                // SAFETY: the control's own paint cycle.
                let dc = unsafe { BeginPaint(combo, &mut ps) };
                paint(dc);
                // SAFETY: as above.
                unsafe { EndPaint(combo, &ps) };
                return 0;
            }
            WM_PRINTCLIENT => {
                paint(wparam as HDC);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            _ => {}
        }
        // SAFETY: the control's original procedure, for everything else.
        let result = unsafe { CallWindowProcW(procedure, combo, message, wparam, lparam) };
        if matches!(
            message,
            WM_SETFOCUS | WM_KILLFOCUS | WM_UPDATEUISTATE | CB_SETCURSEL
        ) {
            // The control draws on these by itself: draw over it.
            // SAFETY: our control.
            unsafe {
                InvalidateRect(combo, null(), 0);
                UpdateWindow(combo);
            }
        }
        result
    }

    /// Draws a switch or a card button (`NM_CUSTOMDRAW`), in place of
    /// Windows' drawing.
    fn custom_draw(app: &App, draw: &NMCUSTOMDRAW) -> LRESULT {
        if draw.dwDrawStage != CDDS_PREPAINT {
            return CDRF_DODEFAULT as LRESULT;
        }
        let role = app
            .children
            .borrow()
            .iter()
            .find(|c| c.window == draw.hdr.hwndFrom)
            .map(|c| (c.role, c.shown.clone()));
        let Some((role, shown)) = role else {
            return CDRF_DODEFAULT as LRESULT;
        };
        let control = draw.hdr.hwndFrom;
        let rect = draw.rc;
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let Some(mut surface) = Surface::new(width, height) else {
            return CDRF_DODEFAULT as LRESULT;
        };
        let palette = app.palette;
        let dpi = app.dpi.get();
        let s = dpi as f32 / 96.0;
        let state = draw.uItemState;
        let hot = state & CDIS_HOT != 0;
        let pressed = state & CDIS_SELECTED != 0;
        let disabled = state & CDIS_DISABLED != 0;
        let focused = state & CDIS_FOCUS != 0 && state & CDIS_SHOWKEYBOARDCUES != 0;
        let fonts = app.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else {
            return CDRF_DODEFAULT as LRESULT;
        };
        let margin = FOCUS as f32 * s;
        match role {
            Role::Switch => {
                // SAFETY: a query of our check box.
                let on = unsafe {
                    SendMessageW(
                        control,
                        windows_sys::Win32::UI::WindowsAndMessaging::BM_GETCHECK,
                        0,
                        0,
                    )
                } == 1;
                let (sw, sh) = (SWITCH_WIDTH as f32 * s, SWITCH_HEIGHT as f32 * s);
                let x = width as f32 - margin - sw;
                let y = (height as f32 - sh) / 2.0;
                let shape = [x, y, x + sw, y + sh];
                {
                    let mut canvas = surface.canvas();
                    canvas.fill(palette.card);
                    let knob = if hot || pressed { 7.0 } else { 6.0 } * s;
                    if on {
                        let fill = if disabled {
                            palette.text_disabled
                        } else {
                            palette.accent
                        };
                        canvas.round_rect(shape, sh / 2.0, fill);
                        canvas.circle(x + sw - 10.0 * s, y + sh / 2.0, knob, palette.on_accent);
                    } else {
                        let stroke = if disabled {
                            palette.text_disabled
                        } else {
                            palette.switch_stroke
                        };
                        canvas.round_rect(shape, sh / 2.0, palette.switch_off);
                        canvas.round_rect_stroke(shape, sh / 2.0, 1.0 * s.max(1.0), stroke);
                        let knob_color = if disabled {
                            palette.text_disabled
                        } else {
                            palette.text_secondary
                        };
                        canvas.circle(x + 10.0 * s, y + sh / 2.0, knob, knob_color);
                    }
                    if focused {
                        focus_ring(&mut canvas, shape, sh / 2.0, &palette, s);
                    }
                }
                let label = if on { "オン" } else { "オフ" };
                let text_rect = RECT {
                    left: 0,
                    top: 0,
                    right: (x - 12.0 * s) as i32,
                    bottom: height,
                };
                let color = if disabled {
                    palette.text_disabled
                } else {
                    palette.text
                };
                surface.text(
                    label,
                    fonts.body,
                    color,
                    text_rect,
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                );
            }
            Role::CardButton { icon, help } => {
                let shape = [
                    margin,
                    margin,
                    width as f32 - margin,
                    height as f32 - margin,
                ];
                {
                    let mut canvas = surface.canvas();
                    canvas.fill(palette.background);
                    let fill = if pressed {
                        palette.card_pressed
                    } else if hot {
                        palette.card_hover
                    } else {
                        palette.card
                    };
                    canvas.round_rect(shape, CARD_RADIUS * s, fill);
                    canvas.round_rect_stroke(shape, CARD_RADIUS * s, 1.0, palette.card_stroke);
                    if focused {
                        focus_ring(&mut canvas, shape, CARD_RADIUS * s, &palette, s);
                    }
                }
                let m = margin as i32;
                let color = if disabled {
                    palette.text_disabled
                } else {
                    palette.text
                };
                let icon_rect = RECT {
                    left: m + scale(CARD_PAD, dpi),
                    top: m,
                    right: m + scale(CARD_PAD + CARD_ICON, dpi),
                    bottom: height - m,
                };
                surface.text(
                    &icon.to_string(),
                    fonts.icon_large,
                    color,
                    icon_rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                let text_left = m + scale(CARD_PAD + CARD_ICON + CARD_PAD, dpi);
                let text_right = width - m - scale(CARD_PAD + 12 + CARD_PAD, dpi);
                let (_, header_h) =
                    text_size(fonts.body, &shown, text_right - text_left, DT_WORDBREAK);
                let help_h = help.map_or(0, |h| {
                    text_size(fonts.caption, h, text_right - text_left, DT_WORDBREAK).1
                });
                let total = header_h
                    + if help.is_some() {
                        scale(2, dpi) + help_h
                    } else {
                        0
                    };
                let top = (height - total) / 2;
                surface.text(
                    &shown,
                    fonts.body,
                    color,
                    RECT {
                        left: text_left,
                        top,
                        right: text_right,
                        bottom: top + header_h,
                    },
                    DT_WORDBREAK,
                );
                if let Some(help) = help {
                    let top = top + header_h + scale(2, dpi);
                    surface.text(
                        help,
                        fonts.caption,
                        palette.text_secondary,
                        RECT {
                            left: text_left,
                            top,
                            right: text_right,
                            bottom: top + help_h,
                        },
                        DT_WORDBREAK,
                    );
                }
                let chevron = RECT {
                    left: text_right,
                    top: m,
                    right: width - m - scale(CARD_PAD, dpi),
                    bottom: height - m,
                };
                surface.text(
                    &CHEVRON_RIGHT.to_string(),
                    fonts.icon_small,
                    color,
                    chevron,
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                );
            }
            _ => return CDRF_DODEFAULT as LRESULT,
        }
        surface.copy_to(draw.hdc, rect.left, rect.top);
        let _ = window_text(control);
        CDRF_SKIPDEFAULT as LRESULT
    }
}
