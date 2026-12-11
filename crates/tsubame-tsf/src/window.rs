//! The candidate window.
//!
//! A small pop-up owned by the text service, drawn with GDI: a numbered
//! list of candidates with the selected one highlighted and a position
//! counter underneath. It never takes the focus or activation (the
//! application must keep both, or the composition would end), and it is
//! not resizable or clickable yet.
//!
//! While the user types, the same pop-up lists the suggestions instead
//! (the two are never wanted at once: candidates are for a conversion,
//! suggestions for what is being typed). They are numbered once the user
//! has entered the list with Tab or Down, as only then do the digits pick
//! them; when the selected one can be removed, the line underneath says
//! how.
//!
//! # Position and scaling
//!
//! The window is created on the application's thread and therefore has the
//! thread's DPI awareness. That is what makes mixed-DPI setups work without
//! arithmetic of our own: the rectangle the application reports for the
//! text (`ITfContextView::GetTextExt`) and the coordinates this window is
//! placed with are in the same coordinate space, whatever that space is.
//! Sizes are computed from the DPI Windows reports for the window once it
//! sits on the monitor the text is on, so a per-monitor-aware application
//! gets a sharp window of the right size on each monitor, and an unaware
//! application gets one that Windows scales together with the rest of it.
//!
//! The window is kept inside the work area of the monitor the text is on:
//! below the text if it fits, above it otherwise.
//!
//! # The list of suggestions
//!
//! The list changes at most keys, so showing it is kept cheap: the text
//! service draws it from a timer after the key, not during it
//! (`Core::draw_list`), and the window is only moved or resized when its
//! place or size changes. While the composition it is under grows from the
//! same place, the window keeps its width rather than becoming narrower,
//! so that most keys only repaint it.

use core::ffi::c_void;
use std::cell::RefCell;
use std::sync::Once;
use std::time::Instant;

use tsubame_frontend::{CandidatePage, SuggestionList};
use windows_sys::Win32::Foundation::{LRESULT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    COLOR_WINDOW, COLOR_WINDOWTEXT, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    DEFAULT_CHARSET, DeleteDC, DeleteObject, EndPaint, FillRect, GetDC, GetMonitorInfoW,
    GetSysColor, GetSysColorBrush, GetTextExtentPoint32W, HDC, HFONT, HMONITOR, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, PAINTSTRUCT, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DROPSHADOW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IsWindowVisible, LoadCursorW, MA_NOACTIVATE,
    RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_PAINT, WNDCLASSEXW,
    WS_BORDER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::com::{HWND, LPARAM, RECT, WPARAM, wide};
use crate::guids::CANDIDATE_WINDOW_CLASS;
use crate::trace::{self, Counter, Timer};
use crate::{dll, guard};

/// Text size in points.
const FONT_POINTS: i32 = 11;

/// What [`CandidateWindow::warm`] measures and draws: the kinds of
/// characters a candidate list has.
const WARM_UP_TEXT: &str = "1 あア漢字 9/9";

/// Where the window is shown while it is prepared: where Windows itself
/// keeps windows that are not to be seen.
const OFF_SCREEN: i32 = -32000;

/// What the line under a suggestion that can be removed says.
const REMOVE_HINT: &str = "Ctrl+Delete で削除";

/// What the window lists, whichever list it is.
#[derive(Clone, PartialEq, Eq)]
struct Listing {
    items: Vec<String>,
    selected: Option<usize>,
    /// Whether the items carry the digits that pick them.
    numbered: bool,
    /// A line under the items.
    footer: Option<String>,
    /// Whether this is the list of suggestions.
    suggestions: bool,
}

impl Listing {
    fn of_page(page: &CandidatePage) -> Listing {
        Listing {
            items: page.items.clone(),
            selected: Some(page.selected),
            numbered: true,
            // "12/64+": the list goes on after the 64 there are, and
            // moving past the last brings them.
            footer: Some(format!(
                "{}/{}{}",
                page.position,
                page.total,
                if page.more { "+" } else { "" }
            )),
            suggestions: false,
        }
    }

    fn of_suggestions(list: &SuggestionList) -> Listing {
        let removable = list
            .selected
            .is_some_and(|at| list.removable.get(at).copied().unwrap_or(false));
        Listing {
            items: list.items.clone(),
            selected: list.selected,
            numbered: list.selected.is_some(),
            footer: removable.then(|| REMOVE_HINT.to_string()),
            suggestions: true,
        }
    }
}

/// What the window procedure needs to paint.
struct Paint {
    listing: Option<Listing>,
    /// The rectangle the window was last placed against, as left, top,
    /// right, bottom.
    anchor: Option<[i32; 4]>,
    /// Where the window was last put, as left, top, width, height; `None`
    /// once it has been moved anywhere else.
    placed: Option<[i32; 4]>,
    dpi: u32,
    font: HFONT,
    /// The monitor the measurements were made for.
    monitor: HMONITOR,
}

/// Sizes that depend on the DPI, in pixels.
#[derive(Clone, Copy)]
struct Metrics {
    padding: i32,
    row: i32,
    gap: i32,
}

fn metrics(dpi: u32) -> Metrics {
    let scale = |value: i32| value * dpi as i32 / 96;
    Metrics {
        padding: scale(6),
        row: scale(FONT_POINTS * 96 / 72 + 8),
        gap: scale(2),
    }
}

/// The candidate window of one text service instance.
#[derive(Debug)]
pub struct CandidateWindow {
    window: HWND,
}

fn register_class() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        let name = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: the structure is fully initialized and the class name
        // outlives the call (the system copies it). The window procedure
        // is a function of this DLL, which stays loaded (`dll::pin`).
        unsafe {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_DROPSHADOW,
                lpfnWndProc: Some(window_procedure),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: dll::instance(),
                hIcon: core::ptr::null_mut(),
                hCursor: LoadCursorW(core::ptr::null_mut(), IDC_ARROW),
                hbrBackground: core::ptr::null_mut(),
                lpszMenuName: core::ptr::null(),
                lpszClassName: name.as_ptr(),
                hIconSm: core::ptr::null_mut(),
            };
            RegisterClassExW(&class);
        }
    });
}

impl CandidateWindow {
    /// Creates the window, hidden.
    pub fn create() -> Option<CandidateWindow> {
        register_class();
        let name = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: the class is registered; all pointers are valid or null
        // where null is allowed. The window has no owner and no parent.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                name.as_ptr(),
                core::ptr::null(),
                WS_POPUP | WS_BORDER,
                0,
                0,
                1,
                1,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                dll::instance(),
                core::ptr::null(),
            )
        };
        if window.is_null() {
            return None;
        }
        let paint = Box::new(RefCell::new(Paint {
            listing: None,
            anchor: None,
            placed: None,
            dpi: 0,
            font: core::ptr::null_mut(),
            monitor: core::ptr::null_mut(),
        }));
        // SAFETY: the window was just created on this thread. The box is
        // owned by the window from here on and freed in WM_NCDESTROY.
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(paint) as _);
        }
        Some(CandidateWindow { window })
    }

    fn paint(&self) -> Option<&RefCell<Paint>> {
        // SAFETY: the pointer was stored by `create` and stays valid until
        // the window is destroyed, which only `Drop` does.
        unsafe {
            let raw = GetWindowLongPtrW(self.window, GWLP_USERDATA) as *const RefCell<Paint>;
            raw.as_ref()
        }
    }

    /// Whether the window is on screen.
    pub fn is_visible(&self) -> bool {
        // SAFETY: the handle is ours.
        unsafe { IsWindowVisible(self.window) != 0 }
    }

    /// Hides the window.
    pub fn hide(&self) {
        // SAFETY: the handle is ours.
        unsafe {
            ShowWindow(self.window, SW_HIDE);
        }
    }

    /// Does, while nothing is waiting for it, the slow parts of the first
    /// [`CandidateWindow::show`]: creating the font and using it for
    /// Japanese text, and putting the window on screen once. The first
    /// program to use a font after Windows has started waits for it to be
    /// loaded; on a machine where nothing had drawn Japanese text yet the
    /// first show took 84 ms on CI, which a key press would otherwise have
    /// waited for. Windows keeps the font loaded for every program after
    /// that.
    pub fn warm(&self) {
        let Some(cell) = self.paint() else { return };
        let Ok(mut paint) = cell.try_borrow_mut() else {
            return;
        };
        // SAFETY: plain calls on our own window with valid pointers; every
        // object created here is deleted here, except the font, which the
        // window keeps and deletes with itself.
        unsafe {
            if paint.font.is_null() {
                let dpi = match GetDpiForWindow(self.window) {
                    0 => 96,
                    dpi => dpi,
                };
                paint.font = font(dpi);
                paint.dpi = dpi;
            }
            // Measured, and drawn where nobody sees it: both are part of
            // what the first use of a font costs.
            let window = GetDC(self.window);
            let memory = CreateCompatibleDC(window);
            let bitmap = CreateCompatibleBitmap(window, 160, 40);
            let surface = SelectObject(memory, bitmap);
            let previous = SelectObject(memory, paint.font);
            text_width(memory, WARM_UP_TEXT);
            draw_text(memory, 0, 0, WARM_UP_TEXT);
            SelectObject(memory, previous);
            SelectObject(memory, surface);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(self.window, window);
            // The first time a window is put on screen costs as well.
            // One pixel, far outside every monitor, and hidden again at
            // once: nobody sees it.
            if IsWindowVisible(self.window) == 0 {
                SetWindowPos(
                    self.window,
                    core::ptr::null_mut(),
                    OFF_SCREEN,
                    OFF_SCREEN,
                    1,
                    1,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                );
                ShowWindow(self.window, SW_HIDE);
                // Where it is now says nothing about the monitor the text
                // will be on.
                paint.monitor = core::ptr::null_mut();
                paint.placed = None;
            }
        }
    }

    /// Shows `page` next to `anchor`, the rectangle of the text the
    /// candidates are for, in screen coordinates.
    pub fn show(&self, page: &CandidatePage, anchor: RECT) {
        self.show_listing(Listing::of_page(page), anchor);
        trace::count(Counter::WindowShown);
    }

    /// Shows the suggestions `list` under `anchor`, the rectangle of the
    /// composition they are for, in screen coordinates.
    pub fn show_suggestions(&self, list: &SuggestionList, anchor: RECT) {
        if self.show_listing(Listing::of_suggestions(list), anchor) {
            trace::count(Counter::SuggestionsShown);
        }
    }

    /// Returns whether the window was drawn: false if it already showed
    /// this, there.
    fn show_listing(&self, page: Listing, anchor: RECT) -> bool {
        let Some(cell) = self.paint() else {
            return false;
        };
        let Ok(mut paint) = cell.try_borrow_mut() else {
            return false;
        };
        // While suggestions are listed the window is placed after most
        // keys, and again when the application has laid the text out.
        // Showing what is already on screen, where it already is, costs a
        // measurement and a move for nothing.
        let corners = [anchor.left, anchor.top, anchor.right, anchor.bottom];
        // SAFETY: the handle is ours.
        let visible = unsafe { IsWindowVisible(self.window) } != 0;
        if visible && paint.anchor == Some(corners) && paint.listing.as_ref() == Some(&page) {
            return false;
        }
        // SAFETY: plain calls on our own window with valid pointers; the
        // device context is released before returning.
        unsafe {
            let monitor = MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let work = if GetMonitorInfoW(monitor, &mut info) != 0 {
                info.rcWork
            } else {
                RECT {
                    left: anchor.left,
                    top: anchor.top,
                    right: anchor.left + 1,
                    bottom: anchor.bottom + 1,
                }
            };

            if paint.monitor != monitor || paint.dpi == 0 {
                // Put the window, tiny, onto the monitor the text is on, so
                // that the DPI Windows reports for it is that monitor's.
                let x = anchor
                    .left
                    .clamp(work.left, (work.right - 1).max(work.left));
                let y = anchor
                    .bottom
                    .clamp(work.top, (work.bottom - 1).max(work.top));
                SetWindowPos(
                    self.window,
                    core::ptr::null_mut(),
                    x,
                    y,
                    1,
                    1,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                paint.placed = None;
                let dpi = match GetDpiForWindow(self.window) {
                    0 => 96,
                    dpi => dpi,
                };
                if dpi != paint.dpi {
                    if !paint.font.is_null() {
                        DeleteObject(paint.font);
                    }
                    paint.font = font(dpi);
                    paint.dpi = dpi;
                }
                paint.monitor = monitor;
            }

            let measuring = Instant::now();
            let sizes = metrics(paint.dpi);
            let dc = GetDC(self.window);
            let previous = SelectObject(dc, paint.font);
            let number = number_width(dc, &page, sizes);
            let widest = page
                .items
                .iter()
                .map(|item| text_width(dc, item))
                .max()
                .unwrap_or(0);
            let footer = page
                .footer
                .as_deref()
                .map_or(0, |footer| text_width(dc, footer));
            SelectObject(dc, previous);
            ReleaseDC(self.window, dc);

            let border = 2;
            let width = (sizes.padding * 2 + number + widest)
                .max(sizes.padding * 2 + footer)
                .max(sizes.row * 3)
                + border;
            // A list of suggestions under a composition that grows from the
            // same place keeps the width it has: entries come and go at
            // every key, and a window that narrows and widens again has to
            // be moved each time instead of only repainted.
            let growing = visible
                && page.suggestions
                && paint
                    .listing
                    .as_ref()
                    .is_some_and(|shown| shown.suggestions)
                && paint
                    .anchor
                    .is_some_and(|[left, top, ..]| left == anchor.left && top == anchor.top);
            let width = match paint.placed {
                Some([_, _, shown, _]) if growing => width.max(shown),
                _ => width,
            };
            let rows = page.items.len() + usize::from(page.footer.is_some());
            let height = sizes.row * rows as i32 + border;

            // Below the text if it fits there, above otherwise, and inside
            // the work area either way.
            let mut y = anchor.bottom + sizes.gap;
            if y + height > work.bottom && anchor.top - sizes.gap - height >= work.top {
                y = anchor.top - sizes.gap - height;
            }
            let y = y.clamp(work.top, (work.bottom - height).max(work.top));
            let x = anchor
                .left
                .clamp(work.left, (work.right - width).max(work.left));

            // Already there, at that size: only the contents change. (The
            // candidate window of a conversion is placed every time, as it
            // always was.)
            let place = [x, y, width, height];
            let repaint = visible && page.suggestions && paint.placed == Some(place);
            paint.listing = Some(page);
            paint.anchor = Some(corners);
            paint.placed = Some(place);
            drop(paint);
            trace::time(Timer::WindowMeasure, measuring.elapsed());
            if repaint {
                InvalidateRect(self.window, core::ptr::null(), 1);
                trace::count(Counter::ListsRepainted);
                return true;
            }
            let placing = Instant::now();
            SetWindowPos(
                self.window,
                HWND_TOPMOST,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            InvalidateRect(self.window, core::ptr::null(), 1);
            trace::time(Timer::WindowPlace, placing.elapsed());
        }
        true
    }
}

impl Drop for CandidateWindow {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and this is the thread that created
        // the window (the service is bound to its thread).
        unsafe {
            DestroyWindow(self.window);
        }
    }
}

/// The font of the window at `dpi`.
fn font(dpi: u32) -> HFONT {
    let face = wide("Yu Gothic UI");
    // SAFETY: the face name is NUL-terminated and outlives the call.
    unsafe {
        CreateFontW(
            -(FONT_POINTS * dpi as i32 / 72),
            0,
            0,
            0,
            400,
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
}

/// The width of the column of digits, if the items have them.
///
/// # Safety
/// `dc` must be a valid device context.
unsafe fn number_width(dc: HDC, listing: &Listing, sizes: Metrics) -> i32 {
    if listing.numbered {
        // SAFETY: as the caller promises.
        unsafe { text_width(dc, "9 ") + sizes.padding }
    } else {
        0
    }
}

/// The width of `text` in the font selected into `dc`.
///
/// # Safety
/// `dc` must be a valid device context.
unsafe fn text_width(dc: HDC, text: &str) -> i32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    // SAFETY: `units` is valid for its length; `size` for writes.
    unsafe {
        GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32, &mut size);
    }
    size.cx
}

/// Draws `text` at a position.
///
/// # Safety
/// `dc` must be a valid device context.
unsafe fn draw_text(dc: HDC, x: i32, y: i32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: `units` is valid for its length.
    unsafe {
        TextOutW(dc, x, y, units.as_ptr(), units.len() as i32);
    }
}

/// Paints the window.
///
/// # Safety
/// `window` must be a live candidate window and `paint` its data.
unsafe fn draw(window: HWND, paint: &Paint) {
    // SAFETY: BeginPaint and EndPaint bracket the drawing; every object
    // selected into the device context is selected out again.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut ps);
        if dc.is_null() {
            return;
        }
        let mut client = RECT::default();
        windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(window, &mut client);
        FillRect(dc, &client, GetSysColorBrush(COLOR_WINDOW));
        if let Some(page) = &paint.listing {
            let sizes = metrics(paint.dpi.max(96));
            let previous = SelectObject(dc, paint.font);
            SetBkMode(dc, TRANSPARENT as i32);
            let number = number_width(dc, page, sizes);
            let inset = (sizes.row - FONT_POINTS * paint.dpi.max(96) as i32 / 72) / 2 - 1;
            for (index, item) in page.items.iter().enumerate() {
                let top = sizes.row * index as i32;
                if page.selected == Some(index) {
                    let row = RECT {
                        left: client.left,
                        top,
                        right: client.right,
                        bottom: top + sizes.row,
                    };
                    FillRect(dc, &row, GetSysColorBrush(COLOR_HIGHLIGHT));
                    SetTextColor(dc, GetSysColor(COLOR_HIGHLIGHTTEXT));
                } else {
                    SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                }
                if page.numbered {
                    draw_text(dc, sizes.padding, top + inset, &format!("{}", index + 1));
                }
                draw_text(dc, sizes.padding + number, top + inset, item);
            }
            if let Some(footer) = &page.footer {
                SetTextColor(dc, GetSysColor(COLOR_GRAYTEXT));
                let width = text_width(dc, footer);
                draw_text(
                    dc,
                    client.right - sizes.padding - width,
                    sizes.row * page.items.len() as i32 + inset,
                    footer,
                );
            }
            SelectObject(dc, previous);
        }
        EndPaint(window, &ps);
    }
}

unsafe extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let handled: Option<LRESULT> = guard::run(None, || {
        // SAFETY: the user data is null or the box stored by `create`,
        // which lives until WM_NCDESTROY takes it back here.
        unsafe {
            let data = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<Paint>;
            match message {
                // Never become the active window: the application's window
                // must keep the keyboard.
                WM_MOUSEACTIVATE => Some(MA_NOACTIVATE as LRESULT),
                // WM_PAINT covers the whole client area.
                WM_ERASEBKGND => Some(1),
                WM_PAINT => {
                    let paint = data.as_ref()?.try_borrow().ok()?;
                    draw(window, &paint);
                    Some(0)
                }
                WM_NCDESTROY => {
                    if !data.is_null() {
                        SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                        let paint = Box::from_raw(data);
                        let font = paint.borrow().font;
                        if !font.is_null() {
                            DeleteObject(font);
                        }
                    }
                    None
                }
                _ => None,
            }
        }
    });
    match handled {
        Some(result) => result,
        // SAFETY: forwarding the message we were given.
        None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Keeps the unused-parameter lint quiet about the raw pointer type on
/// targets where the handle types differ.
const _: fn(*mut c_void) = |_| {};
