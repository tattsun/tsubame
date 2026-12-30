//! The candidate window.
//!
//! A small pop-up owned by the text service: a numbered list of candidates
//! with the selected one marked and a position counter underneath. The
//! entries of the block of forms at the end of the list (all hiragana, all
//! katakana, full-width letters, ...; docs/candidate-list.md) have their
//! label at the right end of their rows, in the numbers' colours. It
//! never takes the focus or activation (the application must keep both,
//! or the composition would end), and it is not resizable.
//!
//! While the user types, the same pop-up lists the suggestions instead
//! (the two are never wanted at once: candidates are for a conversion,
//! suggestions for what is being typed). They are numbered once the user
//! has entered the list with Tab or Down, as only then do the digits pick
//! them. A line of smaller text underneath says the key that enters the
//! list, and then the key that takes the selected one off it for good, as
//! the user's key table has them (`tsubame_frontend::hints`). Neither the
//! numbers nor that line change the window's size when they come or go.
//!
//! # Look
//!
//! A flyout in Windows 11's manner, in the colours of the settings
//! program (`tsubame-look`): light or dark as the user has chosen for
//! applications, and in high contrast the scheme's own colours only
//! (`theme`). The selected entry has a rounded fill and a short mark in
//! the accent colour; in high contrast it is in the highlight colours. The
//! window asks Windows 11 for rounded corners and a frame in its colour
//! (`DWMWA_WINDOW_CORNER_PREFERENCE`, `DWMWA_BORDER_COLOR`), and draws a
//! frame of its own as well for Windows 10, which ignores both. Each paint
//! is drawn off screen, shapes anti-aliased on a 32-bit bitmap and text
//! with GDI over them, and put on screen at once. Where everything goes is
//! `layout`'s arithmetic.
//!
//! The theme is read when the window is made, every time it comes on
//! screen, and when Windows tells its windows that the colours or the
//! theme changed (the Settings app does when the user switches between
//! light and dark; Windows itself when high contrast goes on or off), so
//! that an open window changes with it.
//!
//! # The mouse
//!
//! A click on an entry chooses it, as its digit does: the candidate
//! becomes the phrase's, or the suggestion is committed. A list of
//! candidates longer than a page has buttons for the previous and the
//! next page under it, and the wheel turns pages too (one page a notch,
//! down for the next). An entry or a button under the pointer is shaded,
//! and a button that would do nothing is greyed. What a click does is
//! decided by the state machine (`Machine::choose`,
//! `Machine::turn_candidate_page`) through the callback the text service
//! gave the window; the window only says where the click was. It acts
//! when the button is released over what it was pressed on, as buttons
//! do. The window is never activated by a click
//! (`WM_MOUSEACTIVATE`, `WS_EX_NOACTIVATE`), so the application keeps the
//! keyboard and its composition. The wheel reaches the window only where
//! Windows sends it to the window under the pointer (Settings >
//! Bluetooth & devices > Mouse > "Scroll inactive windows when hovering
//! over them", on by default); otherwise the application gets it.
//!
//! # Position and scaling
//!
//! The window is created on the application's thread and therefore has the
//! thread's DPI awareness; it declares none of its own, as Microsoft asks
//! of input methods. That is what makes mixed-DPI setups work without
//! arithmetic of our own: the rectangle the application reports for the
//! text (`ITfContextView::GetTextExt`) and the coordinates this window is
//! placed with are in the same coordinate space, whatever that space is.
//! An application can change its thread's awareness as it goes; a window
//! made in another one is replaced before it is shown
//! ([`CandidateWindow::suits`]). Sizes are computed from the DPI Windows
//! reports for the window once it sits on the monitor the text is on, so
//! a per-monitor-aware application gets a sharp window of the right size
//! on each monitor, and an unaware application gets one that Windows
//! scales together with the rest of it. When the DPI changes under an
//! open window (`WM_DPICHANGED`: its monitor's scale was changed, or it
//! was moved to another), it is measured and placed again.
//!
//! The window is kept inside the work area of the monitor the text is on:
//! below the text if it fits, above it otherwise ([`layout::place`]).
//!
//! # Owner and events
//!
//! As Microsoft's requirements for input methods ask, the window is owned
//! by the application's window (`ITfContextView::GetWnd`, else the window
//! with the keyboard) while it is on screen, so that it is shown over the
//! running application; it is let go when hidden, so that it does not go
//! down with a window that closes. A window of another thread is never
//! taken as the owner (that would join the two threads' input). Showing,
//! hiding, moving and resizing it are announced with
//! `EVENT_OBJECT_IME_SHOW`, `_HIDE` and `_CHANGE`, which is how pop-ups
//! that close when something else appears ("light dismiss") know an input
//! method's window is not a reason to close. Windows destroys an owned
//! window with its owner; the window notes that, and the text service
//! makes a new one.
//!
//! # Screen readers
//!
//! The list is there for UI Automation as Microsoft's requirements for
//! input methods ask (`access`): Narrator reads the selected candidate as
//! the list opens and each time the selection moves, page or no page.
//!
//! # The note under the list
//!
//! The first list of an application that runs an older version of the
//! text service than the engine host has two lines under it that say so
//! (`notice`): the text service tells the window when the host is later
//! ([`CandidateWindow::show`]), and the window takes the note if no list
//! of the process has had it. It keeps it while it stays on screen,
//! whatever it lists meanwhile, and gives it up for good when it is hidden
//! or destroyed. A screen reader is told the note once, after the list.
//! The first list after private mode ended without the user switching it
//! off has two lines there that say that, in the same way; the text
//! service keeps when that is to be said.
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
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Once;
use std::time::Instant;

use tsubame_frontend::machine::PAGE_SIZE;
use tsubame_frontend::{CandidatePage, SuggestionList};
use tsubame_look::Canvas;
use windows_sys::Win32::Foundation::{LRESULT, SIZE};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CLEARTYPE_QUALITY, ClientToScreen,
    CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, FillRect, GdiFlush, GetDC,
    GetMonitorInfoW, GetTextExtentPoint32W, GetTextMetricsW, HDC, HFONT, HMONITOR, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, PAINTSTRUCT, ReleaseDC, SRCCOPY,
    SelectObject, SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT, TextOutW,
};
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetDpiForWindow, GetThreadDpiAwarenessContext,
    GetWindowDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_IME_CHANGE, EVENT_OBJECT_IME_HIDE, EVENT_OBJECT_IME_SHOW, GA_ROOT,
    GW_OWNER, GWLP_HWNDPARENT, GetAncestor, GetWindow, GetWindowThreadProcessId, OBJID_CLIENT,
    WM_DPICHANGED, WM_GETOBJECT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_DROPSHADOW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IsWindowVisible, LoadCursorW, MA_NOACTIVATE,
    RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WM_CAPTURECHANGED, WM_DWMCOLORIZATIONCOLORCHANGED, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_PAINT, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_THEMECHANGED, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::access::{self, Root, View};
use crate::com::{HWND, LPARAM, POINT, RECT, WPARAM, current_thread, wide};
use crate::guids::CANDIDATE_WINDOW_CLASS;
use crate::layout::{self, Hit, Layout, Measured};
use crate::notice::Note;
use crate::theme::{self, Kind, Theme};
use crate::trace::{self, Counter, Timer};
use crate::{dll, guard};

/// What [`CandidateWindow::warm`] measures and draws: the kinds of
/// characters a candidate list has.
const WARM_UP_TEXT: &str = "1 あア漢字 9/9";

/// Where the window is shown while it is prepared: where Windows itself
/// keeps windows that are not to be seen.
const OFF_SCREEN: i32 = -32000;

/// `WM_MOUSELEAVE` (in the common controls' part of the headers).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// How far the wheel turns for one notch (`WHEEL_DELTA`).
const WHEEL_DELTA: i32 = 120;

/// What a click or the wheel asks of the list on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// An entry of the list on screen: its place, from 0, and its text
    /// (what the user saw there, should the list have moved on since it
    /// was drawn).
    Entry(usize, String),
    /// The page `n` pages on (1 is the next, -1 the previous).
    Page(isize),
}

/// What the window calls with a [`Pick`]: the text service's.
pub type OnPick = Rc<dyn Fn(Pick)>;

/// What the window lists, whichever list it is.
#[derive(Clone, PartialEq, Eq)]
struct Listing {
    items: Vec<String>,
    selected: Option<usize>,
    /// Whether the items carry the digits that pick them.
    numbered: bool,
    /// A line under the items.
    footer: Option<String>,
    /// What the smaller line under the suggestions says now.
    hint: Option<String>,
    /// Everything that line can say while the list is up: the window keeps
    /// room for the widest. Empty: there is no such line.
    hints: Vec<String>,
    /// Whether this is the list of suggestions.
    suggestions: bool,
    /// For a list of more than one page: whether there is a page before
    /// this one, and one after it.
    pages: Option<(bool, bool)>,
    /// The place of the first item in the whole list, from 0, and the
    /// number of entries in it (for screen readers: "3 of 64").
    first: usize,
    total: usize,
    /// Which item is the language model's candidate: it has a star.
    model: Option<usize>,
    /// The label at the end of each item's row (`すべてカタカナ`, …): the
    /// entries of the block of forms have one, the others none.
    labels: Vec<Option<&'static str>>,
    /// The note under the list.
    note: Option<Note>,
}

impl Listing {
    fn of_page(page: &CandidatePage, model: Option<usize>) -> Listing {
        Listing {
            items: page.items.clone(),
            model: model.filter(|&index| index < page.items.len()),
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
            hint: None,
            hints: Vec::new(),
            suggestions: false,
            pages: pages_of(page),
            first: page.position.saturating_sub(1 + page.selected),
            total: page.total,
            labels: (0..page.items.len())
                .map(|index| page.label(index))
                .collect(),
            note: None,
        }
    }

    fn of_suggestions(list: &SuggestionList) -> Listing {
        let hints = &list.hints;
        Listing {
            items: list.items.clone(),
            selected: list.selected,
            numbered: list.selected.is_some(),
            footer: None,
            hint: list.hint().map(str::to_string),
            hints: [&hints.choose, &hints.remove]
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
            suggestions: true,
            pages: None,
            first: 0,
            total: list.items.len(),
            model: None,
            labels: Vec::new(),
            note: None,
        }
    }
}

/// For a list of more than one page, whether there is a page before the
/// one on screen and one after it.
fn pages_of(page: &CandidatePage) -> Option<(bool, bool)> {
    let first = page.position.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE;
    let previous = first > 0;
    let next = page.more || first + PAGE_SIZE < page.total;
    (previous || next).then_some((previous, next))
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
    /// The height of a line of text in `font`.
    line: i32,
    /// The font of the line under the suggestions, made with `font`, and the
    /// height of a line of text in it.
    hint_font: HFONT,
    hint_line: i32,
    /// The monitor the measurements were made for.
    monitor: HMONITOR,
    /// Where everything of `listing` goes.
    layout: Option<Layout>,
    /// The colours.
    theme: Theme,
    /// Where the text service hears of clicks and the wheel.
    on_pick: Option<OnPick>,
    /// What the pointer is over, and what the left button was pressed on
    /// (held until it is released).
    hover: Option<Hit>,
    pressed: Option<Hit>,
    /// Whether Windows will say when the pointer leaves.
    tracking: bool,
    /// How far the wheel has turned towards the next notch.
    wheel: i32,
    /// Set when the window is destroyed ([`CandidateWindow::gone`]).
    gone: Rc<Cell<bool>>,
    /// The list for UI Automation.
    root: Root,
    /// Counts the lists shown: another page, another list, or the same
    /// one shown again. An entry of UI Automation's is of one of them.
    generation: u32,
    /// This window has this note (`notice`) until it
    /// is hidden.
    noted: Option<Note>,
    /// Screen readers have been told the note.
    note_told: bool,
}

/// The candidate window of one text service instance.
#[derive(Debug)]
pub struct CandidateWindow {
    window: HWND,
    /// Set when the window was destroyed. Only `Drop` destroys it, except
    /// Windows, with an owner that closed while the window was on screen:
    /// after that the handle means nothing (it may even be another
    /// window's by then), and nothing is done with it.
    gone: Rc<Cell<bool>>,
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
    /// Creates the window, hidden. `on_pick` hears what clicks and the
    /// wheel ask for.
    pub fn create(on_pick: Option<OnPick>) -> Option<CandidateWindow> {
        register_class();
        let name = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: the class is registered; all pointers are valid or null
        // where null is allowed. The window has no owner and no parent.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                name.as_ptr(),
                core::ptr::null(),
                // No border of Windows': the window draws its own frame.
                WS_POPUP,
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
        let gone = Rc::new(Cell::new(false));
        let theme = theme::current();
        let corners = DWMWCP_ROUND;
        // SAFETY: the attribute takes a 32-bit value whose size is given;
        // a Windows that does not know it (Windows 10) refuses the call and
        // nothing changes.
        unsafe {
            DwmSetWindowAttribute(
                window,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const corners).cast(),
                size_of::<i32>() as u32,
            );
        }
        frame_color(window, &theme);
        let paint = Box::new(RefCell::new(Paint {
            listing: None,
            anchor: None,
            placed: None,
            dpi: 0,
            font: core::ptr::null_mut(),
            line: 0,
            hint_font: core::ptr::null_mut(),
            hint_line: 0,
            monitor: core::ptr::null_mut(),
            layout: None,
            theme,
            on_pick,
            hover: None,
            pressed: None,
            tracking: false,
            wheel: 0,
            gone: gone.clone(),
            root: Root::new(window, gone.clone()),
            generation: 0,
            noted: None,
            note_told: false,
        }));
        // SAFETY: the window was just created on this thread. The box is
        // owned by the window from here on and freed in WM_NCDESTROY.
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(paint) as _);
        }
        Some(CandidateWindow { window, gone })
    }

    fn paint(&self) -> Option<&RefCell<Paint>> {
        if self.gone.get() {
            return None;
        }
        // SAFETY: the pointer was stored by `create` and stays valid until
        // the window is destroyed, which `gone` says.
        unsafe {
            let raw = GetWindowLongPtrW(self.window, GWLP_USERDATA) as *const RefCell<Paint>;
            raw.as_ref()
        }
    }

    /// Whether the window can be shown for the application's text now:
    /// it exists, and was made in the DPI awareness the thread has now
    /// (the one the application's coordinates are in). Otherwise the text
    /// service makes another.
    pub fn suits(&self) -> bool {
        // SAFETY: plain queries on our own, live window.
        !self.gone.get()
            && unsafe {
                AreDpiAwarenessContextsEqual(
                    GetWindowDpiAwarenessContext(self.window),
                    GetThreadDpiAwarenessContext(),
                ) != 0
            }
    }

    /// Whether the window is on screen.
    pub fn is_visible(&self) -> bool {
        // SAFETY: the handle is ours and live.
        !self.gone.get() && unsafe { IsWindowVisible(self.window) != 0 }
    }

    /// Hides the window, and lets go of its owner.
    pub fn hide(&self) {
        if self.gone.get() {
            return;
        }
        let root = self
            .paint()
            .and_then(|cell| Some(cell.try_borrow().ok()?.root.clone()));
        // SAFETY: the handle is ours and live.
        unsafe {
            let visible = IsWindowVisible(self.window) != 0;
            ShowWindow(self.window, SW_HIDE);
            if visible {
                announce(self.window, EVENT_OBJECT_IME_HIDE);
                if let Some(root) = &root {
                    access::closed(root);
                }
            }
            if !GetWindow(self.window, GW_OWNER).is_null() {
                SetWindowLongPtrW(self.window, GWLP_HWNDPARENT, 0);
            }
        }
        if let Some(Ok(mut paint)) = self.paint().map(RefCell::try_borrow_mut) {
            // Nothing is under the pointer of a window that is not there.
            paint.hover = None;
            paint.tracking = false;
            paint.wheel = 0;
            // The list that had the note has gone, and the note with it.
            if let Some(note) = paint.noted.take() {
                note.gone();
            }
        }
    }

    /// Does, while nothing is waiting for it, the slow parts of the first
    /// [`CandidateWindow::show`]: creating the fonts and using them for
    /// Japanese text, and putting the window on screen once. The first
    /// program to use a font after Windows has started waits for it to be
    /// loaded, and a key press would have to wait with it. Windows keeps the
    /// font loaded for every program after that.
    pub fn warm(&self) {
        let Some(cell) = self.paint() else { return };
        let Ok(mut paint) = cell.try_borrow_mut() else {
            return;
        };
        // SAFETY: plain calls on our own window with valid pointers; every
        // object created here is deleted here, except the fonts, which the
        // window keeps and deletes with itself.
        unsafe {
            if paint.font.is_null() {
                let dpi = match GetDpiForWindow(self.window) {
                    0 => 96,
                    dpi => dpi,
                };
                set_font(self.window, &mut paint, dpi);
            }
            // Measured, and drawn where nobody sees it: both are part of
            // what the first use of a font costs.
            let window = GetDC(self.window);
            let memory = CreateCompatibleDC(window);
            let bitmap = CreateCompatibleBitmap(window, 160, 40);
            let surface = SelectObject(memory, bitmap);
            for font in [paint.font, paint.hint_font] {
                let previous = SelectObject(memory, font);
                text_width(memory, WARM_UP_TEXT);
                draw_text(memory, 0, 0, WARM_UP_TEXT);
                SelectObject(memory, previous);
            }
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
    /// candidates are for, in screen coordinates, over `owner`, the
    /// application's window (null if it has none). Entry `model` of the
    /// page, if any, is the language model's candidate and has a star.
    /// `note`: the note the list is to have under it, unless it has one
    /// (see the module's notes).
    pub fn show(
        &self,
        page: &CandidatePage,
        model: Option<usize>,
        anchor: RECT,
        owner: HWND,
        note: Option<Note>,
    ) {
        let listing = Listing::of_page(page, model);
        let starred = listing.model.is_some();
        let forms = listing.labels.iter().any(Option::is_some);
        self.show_listing(listing, anchor, owner, note);
        trace::count(Counter::WindowShown);
        if starred {
            trace::count(Counter::ModelListed);
        }
        if forms {
            trace::count(Counter::FormsListed);
        }
    }

    /// Shows the suggestions `list` under `anchor`, the rectangle of the
    /// composition they are for, in screen coordinates, over `owner`;
    /// `note` as for [`CandidateWindow::show`].
    pub fn show_suggestions(
        &self,
        list: &SuggestionList,
        anchor: RECT,
        owner: HWND,
        note: Option<Note>,
    ) {
        if self.show_listing(Listing::of_suggestions(list), anchor, owner, note) {
            trace::count(Counter::SuggestionsShown);
        }
    }

    /// The note the window has under its list: not the one it was last
    /// given, if it had another already.
    pub fn note(&self) -> Option<Note> {
        self.paint()?.try_borrow().ok()?.noted
    }

    /// Returns whether the window was drawn: false if it already showed
    /// this, there.
    fn show_listing(
        &self,
        mut page: Listing,
        anchor: RECT,
        owner: HWND,
        note: Option<Note>,
    ) -> bool {
        let Some(cell) = self.paint() else {
            return false;
        };
        {
            let Ok(mut paint) = cell.try_borrow_mut() else {
                return false;
            };
            if paint.noted.is_none()
                && let Some(note) = note.filter(|note| note.taken())
            {
                paint.noted = Some(note);
                paint.note_told = false;
                trace::count(match note {
                    Note::Older => Counter::NotesShown,
                    Note::PrivateEnded => Counter::EndedNotesShown,
                });
            }
            page.note = paint.noted;
        }
        adopt(self.window, owner);
        // SAFETY: the window is ours and live, `cell` its data.
        unsafe { place_listing(self.window, cell, page, anchor) }
    }
}

/// Makes the top-level window of `owner` the window's owner, if it is a
/// window of this thread; else the window has none.
fn adopt(window: HWND, owner: HWND) {
    // SAFETY: plain window queries and a change of our own window's owner.
    unsafe {
        let owner = if owner.is_null() {
            owner
        } else {
            GetAncestor(owner, GA_ROOT)
        };
        let owner = if !owner.is_null()
            && owner != window
            && GetWindowThreadProcessId(owner, core::ptr::null_mut()) == current_thread()
        {
            owner
        } else {
            core::ptr::null_mut()
        };
        if GetWindow(window, GW_OWNER) != owner {
            SetWindowLongPtrW(window, GWLP_HWNDPARENT, owner as _);
        }
    }
}

/// Tells whoever listens (pop-ups that close when another window comes
/// up, screen readers) that the input method's window came, went or
/// moved.
///
/// # Safety
/// `window` must be a live window.
unsafe fn announce(window: HWND, event: u32) {
    // SAFETY: as the caller promises.
    unsafe {
        NotifyWinEvent(event, window, OBJID_CLIENT, CHILDID_SELF as i32);
    }
}

/// Measures `page` and puts the window next to `anchor` with it. Returns
/// whether the window was drawn: false if it already showed this, there.
///
/// # Safety
/// `window` must be a live candidate window and `cell` its data.
unsafe fn place_listing(window: HWND, cell: &RefCell<Paint>, page: Listing, anchor: RECT) -> bool {
    let Ok(mut paint) = cell.try_borrow_mut() else {
        return false;
    };
    // While suggestions are listed the window is placed after most keys,
    // and again when the application has laid the text out. Showing what
    // is already on screen, where it already is, costs a measurement and a
    // move for nothing.
    let corners = [anchor.left, anchor.top, anchor.right, anchor.bottom];
    // SAFETY: plain calls on our own window with valid pointers; the
    // device context is released before returning.
    unsafe {
        let visible = IsWindowVisible(window) != 0;
        if visible && paint.anchor == Some(corners) && paint.listing.as_ref() == Some(&page) {
            return false;
        }
        if !visible {
            // Coming on screen: in the colours the user has now. (A hidden
            // window is not always told of a change.)
            let now = theme::current();
            if now != paint.theme {
                frame_color(window, &now);
                paint.theme = now;
            }
        }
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
        let work = [work.left, work.top, work.right, work.bottom];

        if paint.monitor != monitor || paint.dpi == 0 {
            // Put the window, tiny, onto the monitor the text is on, so
            // that the DPI Windows reports for it is that monitor's.
            let (x, y) = layout::place(corners, work, 1, 1, 0);
            SetWindowPos(
                window,
                core::ptr::null_mut(),
                x,
                y,
                1,
                1,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            paint.placed = None;
            paint.monitor = monitor;
        }
        // Every time: the monitor's scale may have changed since.
        let dpi = match GetDpiForWindow(window) {
            0 => 96,
            dpi => dpi,
        };
        if dpi != paint.dpi {
            set_font(window, &mut paint, dpi);
            paint.placed = None;
        }

        let measuring = Instant::now();
        let sizes = layout::metrics(paint.dpi);
        let dc = GetDC(window);
        let previous = SelectObject(dc, paint.font);
        // The suggestions are numbered once one is selected. Their column is
        // there before, so that they do not move aside then.
        let number = if page.numbered || page.suggestions {
            text_width(dc, "9")
        } else {
            0
        };
        let widest = page
            .items
            .iter()
            .map(|item| text_width(dc, item))
            .max()
            .unwrap_or(0);
        let label = page
            .labels
            .iter()
            .flatten()
            .map(|label| text_width(dc, label))
            .max()
            .unwrap_or(0);
        let footer = page.footer.as_deref().map(|footer| text_width(dc, footer));
        let note = page.note.map(|note| {
            let lines = note.lines();
            let widest = lines
                .iter()
                .map(|line| text_width(dc, line))
                .max()
                .unwrap_or(0);
            (widest, lines.len())
        });
        SelectObject(dc, paint.hint_font);
        let hint = page
            .hints
            .iter()
            .map(|hint| text_width(dc, hint))
            .max()
            .map(|widest| (widest, paint.hint_line));
        SelectObject(dc, previous);
        ReleaseDC(window, dc);

        let laid_out = Layout::new(
            sizes,
            Measured {
                rows: page.items.len(),
                number,
                widest,
                footer,
                pages: page.pages.is_some(),
                hint,
                line: paint.line,
                star: page.model.is_some(),
                label,
                note,
            },
        );
        let width = laid_out.width;
        // A list of suggestions under a composition that grows from the
        // same place keeps the width it has: entries come and go at every
        // key, and a window that narrows and widens again has to be moved
        // each time instead of only repainted.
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
        let height = laid_out.height;
        let (x, y) = layout::place(corners, work, width, height, sizes.gap);

        // Already there, at that size: only the contents change. (The
        // candidate window of a conversion is placed every time.)
        let place = [x, y, width, height];
        let moved = paint.placed != Some(place);
        let repaint = visible && page.suggestions && !moved;
        // What a screen reader is told: the list opened, or another entry
        // is selected (on the same page or another).
        let other = !visible
            || paint.listing.as_ref().is_none_or(|shown| {
                shown.items != page.items
                    || shown.suggestions != page.suggestions
                    || shown.first != page.first
            });
        if other {
            paint.generation = paint.generation.wrapping_add(1);
        }
        let moved_on = other
            || paint
                .listing
                .as_ref()
                .is_some_and(|shown| shown.selected != page.selected);
        // The note, once, after what the list itself is announced with.
        let note = page.note.filter(|_| !paint.note_told);
        if note.is_some() {
            paint.note_told = true;
        }
        let told = Told {
            root: paint.root.clone(),
            note,
            generation: paint.generation,
            selected: page.selected,
            opened: !visible,
            switched: visible
                && paint
                    .listing
                    .as_ref()
                    .is_some_and(|shown| shown.suggestions != page.suggestions),
            moved_on,
        };
        paint.listing = Some(page);
        paint.anchor = Some(corners);
        paint.placed = Some(place);
        // Drawn at the width the window has, which may be wider than the
        // list needs.
        paint.layout = Some(Layout { width, ..laid_out });
        drop(paint);
        trace::time(Timer::WindowMeasure, measuring.elapsed());
        if repaint {
            InvalidateRect(window, core::ptr::null(), 1);
            trace::count(Counter::ListsRepainted);
            told.tell();
            return true;
        }
        let placing = Instant::now();
        SetWindowPos(
            window,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(window, core::ptr::null(), 1);
        if !visible {
            announce(window, EVENT_OBJECT_IME_SHOW);
        } else if moved {
            announce(window, EVENT_OBJECT_IME_CHANGE);
        }
        trace::time(Timer::WindowPlace, placing.elapsed());
        told.tell();
    }
    true
}

/// What UI Automation's clients are told of a list just put on screen,
/// once nothing of the window is borrowed (they ask the window back for
/// what they read).
struct Told {
    root: Root,
    /// The note, if the list has just got it.
    note: Option<Note>,
    generation: u32,
    selected: Option<usize>,
    /// The window came on screen.
    opened: bool,
    /// It went from suggestions to candidates or back while on screen:
    /// for UI Automation, one list closed and the other opened.
    switched: bool,
    /// The list or its selection is not the one shown before.
    moved_on: bool,
}

impl Told {
    fn tell(self) {
        if self.switched {
            access::closed(&self.root);
        }
        if self.opened || self.switched {
            access::opened(&self.root, self.generation, self.selected);
        } else if self.moved_on
            && let Some(index) = self.selected
        {
            access::selected(&self.root, self.generation, index);
        }
        if let Some(note) = self.note {
            access::note(&self.root, note);
        }
    }
}

/// What UI Automation reads of the window `window`: what it shows now.
///
/// # Safety
/// `window` must be a live candidate window.
pub unsafe fn view(window: HWND) -> Option<View> {
    // SAFETY: as the caller promises: the user data is null or the
    // window's data.
    let paint =
        unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const RefCell<Paint>).as_ref()? }
            .try_borrow()
            .ok()?;
    let listing = paint.listing.as_ref()?;
    // SAFETY: as the caller promises.
    let visible = unsafe { IsWindowVisible(window) } != 0;
    let entries = paint.layout.map_or_else(Vec::new, |layout| {
        (0..listing.items.len())
            .map(|index| {
                let [left, top, right, bottom] = layout.slot(index);
                let mut corner = POINT { x: left, y: top };
                // SAFETY: as the caller promises; the point is valid.
                unsafe { ClientToScreen(window, &mut corner) };
                [
                    corner.x,
                    corner.y,
                    corner.x + (right - left),
                    corner.y + (bottom - top),
                ]
            })
            .collect()
    });
    Some(View {
        items: listing.items.clone(),
        selected: listing.selected,
        model: listing.model,
        labels: listing.labels.clone(),
        suggestions: listing.suggestions,
        first: listing.first,
        total: listing.total.max(listing.first + listing.items.len()),
        generation: paint.generation,
        entries,
        visible,
        note: listing.note.map(Note::text),
    })
}

/// `WM_DPICHANGED`: the scale of the window's monitor changed while it is
/// on screen (or it was moved to another monitor by Windows): the list is
/// measured and placed again at the new DPI, where it was asked for.
///
/// # Safety
/// `window` must be a live candidate window and `cell` its data.
unsafe fn dpi_changed(window: HWND, cell: &RefCell<Paint>) {
    // Borrowed: the window is being placed now, and that reads the DPI
    // again after the move that caused this.
    let Ok(mut paint) = cell.try_borrow_mut() else {
        return;
    };
    // SAFETY: as the caller promises.
    if unsafe { IsWindowVisible(window) } == 0 {
        // Read again when it is next shown.
        return;
    }
    let (Some(listing), Some([left, top, right, bottom])) = (paint.listing.clone(), paint.anchor)
    else {
        return;
    };
    // Not "already there".
    paint.anchor = None;
    drop(paint);
    // SAFETY: as the caller promises.
    unsafe {
        place_listing(
            window,
            cell,
            listing,
            RECT {
                left,
                top,
                right,
                bottom,
            },
        );
    }
}

impl Drop for CandidateWindow {
    fn drop(&mut self) {
        if self.gone.get() {
            return;
        }
        // SAFETY: the handle is ours and live, and this is the thread that
        // created the window (the service is bound to its thread).
        unsafe {
            DestroyWindow(self.window);
        }
    }
}

/// The window's font with an em of `height` pixels.
fn font(height: i32) -> HFONT {
    let face = wide("Yu Gothic UI");
    // SAFETY: the face name is NUL-terminated and outlives the call.
    unsafe {
        CreateFontW(
            -height,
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

/// Makes the fonts for `dpi` the window's, and measures their lines.
fn set_font(window: HWND, paint: &mut Paint, dpi: u32) {
    let sizes = layout::metrics(dpi);
    // SAFETY: plain GDI calls on objects created and released here, or
    // owned by the window (the fonts, deleted with it or replaced here).
    unsafe {
        for old in [paint.font, paint.hint_font] {
            if !old.is_null() {
                DeleteObject(old);
            }
        }
        paint.font = font(sizes.font);
        paint.hint_font = font(sizes.hint_font);
        paint.dpi = dpi;
        let dc = GetDC(window);
        let line = |font: HFONT, height: i32| {
            let mut metrics = TEXTMETRICW::default();
            let previous = SelectObject(dc, font);
            let measured = GetTextMetricsW(dc, &mut metrics) != 0;
            SelectObject(dc, previous);
            if measured {
                metrics.tmHeight
            } else {
                height * 4 / 3
            }
        };
        paint.line = line(paint.font, sizes.font);
        paint.hint_line = line(paint.hint_font, sizes.hint_font);
        ReleaseDC(window, dc);
    }
}

/// Asks Windows 11 for a frame in the theme's colour around the rounded
/// window. Windows 10 refuses, and has the window's own frame only.
fn frame_color(window: HWND, theme: &Theme) {
    let color = theme.palette.flyout_stroke.colorref();
    // SAFETY: the attribute takes a COLORREF whose size is given.
    unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_BORDER_COLOR as u32,
            (&raw const color).cast(),
            size_of::<u32>() as u32,
        );
    }
}

/// Reads the theme again after Windows said it changed, and repaints.
///
/// # Safety
/// `window` must be a live candidate window and `cell` its data.
unsafe fn theme_changed(window: HWND, cell: &RefCell<Paint>) {
    let Ok(mut paint) = cell.try_borrow_mut() else {
        return;
    };
    let now = theme::current();
    if now == paint.theme {
        return;
    }
    frame_color(window, &now);
    paint.theme = now;
    drop(paint);
    // SAFETY: the handle is the caller's live window.
    unsafe {
        if IsWindowVisible(window) != 0 {
            InvalidateRect(window, core::ptr::null(), 0);
        }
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

fn float(rect: layout::Rect) -> tsubame_look::Rect {
    rect.map(|value| value as f32)
}

/// A chevron in the middle of `rect`, pointing up or down, in thin
/// strokes as Windows 11 draws them.
fn chevron(canvas: &mut Canvas, rect: layout::Rect, up: bool, dpi: u32, color: tsubame_look::Rgb) {
    let scale = dpi.max(96) as f32 / 96.0;
    let x = (rect[0] + rect[2]) as f32 / 2.0;
    let y = (rect[1] + rect[3]) as f32 / 2.0;
    let (half_width, half_height) = (4.0 * scale, 2.0 * scale);
    let (tip, base) = if up {
        (y - half_height, y + half_height)
    } else {
        (y + half_height, y - half_height)
    };
    let width = 1.25 * scale;
    canvas.line((x - half_width, base), (x, tip), width, color);
    canvas.line((x, tip), (x + half_width, base), width, color);
}

/// The point a mouse message is about, in client coordinates.
fn point_of(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam & 0xFFFF) as u16 as i16;
    let y = ((lparam >> 16) & 0xFFFF) as u16 as i16;
    (i32::from(x), i32::from(y))
}

/// What is under `(x, y)`.
fn hit_at(paint: &Paint, x: i32, y: i32) -> Option<Hit> {
    paint.listing.as_ref()?;
    paint.layout?.hit(x, y)
}

/// What a click on `hit` asks for, if anything: a button whose page is
/// not there asks for nothing.
fn pick_of(paint: &Paint, hit: Hit) -> Option<Pick> {
    let listing = paint.listing.as_ref()?;
    let pages = listing.pages;
    match hit {
        Hit::Entry(index) => Some(Pick::Entry(index, listing.items.get(index)?.clone())),
        Hit::Previous => pages.filter(|(before, _)| *before).map(|_| Pick::Page(-1)),
        Hit::Next => pages.filter(|(_, after)| *after).map(|_| Pick::Page(1)),
    }
}

/// Repaints the window.
///
/// # Safety
/// `window` must be a live window.
unsafe fn repaint(window: HWND) {
    // SAFETY: as the caller promises.
    unsafe {
        InvalidateRect(window, core::ptr::null(), 0);
    }
}

/// `WM_MOUSEMOVE`: what is under the pointer is shaded.
///
/// # Safety
/// `window` must be a live candidate window and `cell` its data.
unsafe fn pointer_moved(window: HWND, cell: &RefCell<Paint>, (x, y): (i32, i32)) {
    let Ok(mut paint) = cell.try_borrow_mut() else {
        return;
    };
    if !paint.tracking {
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: window,
            dwHoverTime: 0,
        };
        // SAFETY: the structure is initialized with its size.
        paint.tracking = unsafe { TrackMouseEvent(&mut track) } != 0;
    }
    let hit = hit_at(&paint, x, y);
    if hit != paint.hover {
        paint.hover = hit;
        drop(paint);
        // SAFETY: as the caller promises.
        unsafe { repaint(window) };
    }
}

/// `WM_LBUTTONUP` and the wheel: tells the text service, with nothing of
/// the window borrowed (what it does comes back here to draw).
fn tell(callback: Option<OnPick>, pick: Option<Pick>) {
    if let (Some(callback), Some(pick)) = (callback, pick) {
        callback(pick);
    }
}

/// Paints the window.
///
/// # Safety
/// `window` must be a live candidate window and `paint` its data.
unsafe fn draw(window: HWND, paint: &Paint) {
    // SAFETY: BeginPaint and EndPaint bracket the drawing; every object
    // selected into a device context is selected out again, and every
    // object created here is deleted here. The bitmap's pixels are used
    // only while it exists, with the size it was made with.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut ps);
        if dc.is_null() {
            return;
        }
        let mut client = RECT::default();
        GetClientRect(window, &mut client);
        let (width, height) = (client.right.max(1), client.bottom.max(1));
        let theme = &paint.theme;
        let p = &theme.palette;
        trace::theme(theme);

        // The whole window is drawn off screen and put there at once.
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
        let memory = CreateCompatibleDC(dc);
        let mut bits: *mut c_void = core::ptr::null_mut();
        let bitmap = if memory.is_null() {
            core::ptr::null_mut()
        } else {
            CreateDIBSection(
                memory,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                core::ptr::null_mut(),
                0,
            )
        };
        let off_screen = !bitmap.is_null() && !bits.is_null();
        let surface = if off_screen {
            SelectObject(memory, bitmap)
        } else {
            core::ptr::null_mut()
        };
        let target = if off_screen { memory } else { dc };

        let laid_out = paint.layout.filter(|_| paint.listing.is_some());
        let selected = paint
            .listing
            .as_ref()
            .and_then(|listing| listing.selected)
            .filter(|&index| laid_out.is_some_and(|l| index < l.measured.rows));
        let pages = paint.listing.as_ref().and_then(|listing| listing.pages);
        let contrast = theme.kind == Kind::HighContrast;
        if off_screen {
            let pixels =
                core::slice::from_raw_parts_mut(bits.cast::<u32>(), (width * height) as usize);
            let mut canvas = Canvas {
                pixels,
                width: width as usize,
                height: height as usize,
                origin: (0.0, 0.0),
            };
            canvas.fill(p.flyout);
            if let (Some(l), Some(index)) = (laid_out, selected) {
                let m = l.metrics;
                canvas.round_rect(float(l.fill(index)), m.radius as f32, p.list_selected);
                if !contrast {
                    canvas.round_rect(float(l.mark(index)), m.mark.0 as f32 / 2.0, p.accent);
                }
            }
            if let Some(l) = laid_out {
                let radius = l.metrics.radius as f32;
                // What the pointer is over: shaded, or in high contrast
                // outlined in the highlight colour.
                let shade = |canvas: &mut Canvas, rect: layout::Rect, color| {
                    if contrast {
                        canvas.round_rect_stroke(float(rect), radius, 1.0, p.accent);
                    } else {
                        canvas.round_rect(float(rect), radius, color);
                    }
                };
                if let Some(Hit::Entry(index)) = paint.hover
                    && index < l.measured.rows
                    && Some(index) != selected
                {
                    shade(&mut canvas, l.fill(index), p.list_hover);
                }
                if let (Some((before, after)), Some(previous), Some(next)) =
                    (pages, l.previous(), l.next())
                {
                    for (rect, enabled, hit, up) in [
                        (previous, before, Hit::Previous, true),
                        (next, after, Hit::Next, false),
                    ] {
                        let over = paint.hover == Some(hit);
                        let held = over && paint.pressed == Some(hit);
                        let mut color = if enabled { p.text } else { p.text_disabled };
                        if enabled && held {
                            canvas.round_rect(float(rect), radius, p.list_selected);
                            color = p.list_selected_text;
                        } else if enabled && over {
                            shade(&mut canvas, rect, p.list_hover);
                        }
                        chevron(&mut canvas, rect, up, paint.dpi, color);
                    }
                }
            }
            // The star of the model's candidate: in the accent colour, or
            // in high contrast in the colour of its row's text.
            let starred = laid_out.and_then(|l| {
                paint
                    .listing
                    .as_ref()
                    .and_then(|listing| listing.model)
                    .filter(|&index| index < l.measured.rows)
            });
            trace::star(starred);
            if let (Some(l), Some(index)) = (laid_out, starred) {
                let color = match (contrast, selected == Some(index)) {
                    (false, _) => p.accent,
                    (true, true) => p.list_selected_text,
                    (true, false) => p.text,
                };
                let [left, top, right, bottom] = float(l.star(index));
                canvas.sparkle(
                    (left + right) / 2.0,
                    (top + bottom) / 2.0,
                    (right - left) / 2.0,
                    color,
                );
            }
            // The note's thin line, across the window inside its padding.
            if let Some((l, top)) = laid_out.and_then(|l| Some((l, l.note_rule()?))) {
                let [left, _, right, _] = l.slot(0);
                let padding = l.metrics.padding as f32;
                canvas.round_rect(
                    [
                        left as f32 + padding,
                        top as f32,
                        right as f32 - padding,
                        top as f32 + 1.0,
                    ],
                    0.0,
                    p.flyout_stroke,
                );
            }
            let frame = laid_out.map_or(1, |l| l.metrics.frame) as f32;
            canvas.round_rect_stroke(
                [0.0, 0.0, width as f32, height as f32],
                0.0,
                frame,
                p.flyout_stroke,
            );
            // The pixels are written; GDI draws over them next.
            GdiFlush();
        } else {
            // No memory for the picture: plain rectangles, on screen, and
            // no star (screen readers still hear which entry is the
            // model's, from access.rs).
            trace::star(None);
            let fill = |rect: RECT, color: tsubame_look::Rgb| {
                let brush = CreateSolidBrush(color.colorref());
                if !brush.is_null() {
                    FillRect(dc, &rect, brush);
                    DeleteObject(brush);
                }
            };
            fill(client, p.flyout);
            if let (Some(l), Some(index)) = (laid_out, selected) {
                let [left, top, right, bottom] = l.fill(index);
                fill(
                    RECT {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    p.list_selected,
                );
            }
        }

        if let (Some(page), Some(l)) = (&paint.listing, laid_out) {
            let previous = SelectObject(target, paint.font);
            SetBkMode(target, TRANSPARENT as i32);
            let mut labelled = Vec::new();
            for (index, item) in page.items.iter().enumerate() {
                let y = l.text_y(index);
                let chosen = selected == Some(index);
                if page.numbered {
                    let color = if chosen {
                        p.list_selected_text
                    } else {
                        p.text_secondary
                    };
                    SetTextColor(target, color.colorref());
                    draw_text(target, l.number_x(), y, &format!("{}", index + 1));
                }
                let color = if chosen { p.list_selected_text } else { p.text };
                SetTextColor(target, color.colorref());
                draw_text(target, l.text_x(), y, item);
                // Its label, if it is a form of the block: right-aligned,
                // in the numbers' colours.
                if let Some(label) = page.labels.get(index).copied().flatten() {
                    let color = if chosen {
                        p.list_selected_text
                    } else {
                        p.text_secondary
                    };
                    SetTextColor(target, color.colorref());
                    let width = text_width(target, label);
                    draw_text(target, l.label_right() - width, y, label);
                    labelled.push(index);
                }
            }
            trace::labels(&labelled);
            if let Some(footer) = &page.footer {
                SetTextColor(target, p.text_secondary.colorref());
                let width = text_width(target, footer);
                draw_text(
                    target,
                    l.footer_right() - width,
                    l.text_y(l.measured.rows),
                    footer,
                );
            }
            if let (Some(hint), Some(y)) = (&page.hint, l.hint_y()) {
                let font = SelectObject(target, paint.hint_font);
                SetTextColor(target, p.text_secondary.colorref());
                draw_text(target, l.text_x(), y, hint);
                SelectObject(target, font);
            }
            if let Some(note) = page.note {
                SetTextColor(target, p.text.colorref());
                for (index, line) in note.lines().iter().enumerate() {
                    if let Some(y) = l.note_y(index) {
                        draw_text(target, l.note_x(), y, line);
                    }
                }
            }
            SelectObject(target, previous);
        } else {
            trace::labels(&[]);
        }

        if off_screen {
            BitBlt(dc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
            SelectObject(memory, surface);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !memory.is_null() {
            DeleteDC(memory);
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
                WM_MOUSEMOVE => {
                    pointer_moved(window, data.as_ref()?, point_of(lparam));
                    Some(0)
                }
                WM_MOUSELEAVE => {
                    let mut paint = data.as_ref()?.try_borrow_mut().ok()?;
                    paint.tracking = false;
                    if paint.hover.take().is_some() {
                        drop(paint);
                        repaint(window);
                    }
                    Some(0)
                }
                // Pressed: held until released over the same thing. The
                // window keeps the pointer meanwhile; it is never
                // activated (above).
                WM_LBUTTONDOWN => {
                    let mut paint = data.as_ref()?.try_borrow_mut().ok()?;
                    let (x, y) = point_of(lparam);
                    paint.pressed = hit_at(&paint, x, y);
                    paint.hover = paint.pressed;
                    let held = paint.pressed.is_some();
                    drop(paint);
                    if held {
                        SetCapture(window);
                    }
                    repaint(window);
                    Some(0)
                }
                WM_LBUTTONUP => {
                    let (callback, pick) = {
                        let mut paint = data.as_ref()?.try_borrow_mut().ok()?;
                        let (x, y) = point_of(lparam);
                        let at = hit_at(&paint, x, y);
                        let pick = match paint.pressed.take() {
                            Some(pressed) if at == Some(pressed) => pick_of(&paint, pressed),
                            _ => None,
                        };
                        (paint.on_pick.clone(), pick)
                    };
                    ReleaseCapture();
                    repaint(window);
                    tell(callback, pick);
                    Some(0)
                }
                WM_CAPTURECHANGED => {
                    let mut paint = data.as_ref()?.try_borrow_mut().ok()?;
                    if paint.pressed.take().is_some() {
                        drop(paint);
                        repaint(window);
                    }
                    Some(0)
                }
                // A notch turns a page: towards the user is the next one.
                WM_MOUSEWHEEL => {
                    let (callback, pick) = {
                        let mut paint = data.as_ref()?.try_borrow_mut().ok()?;
                        if paint.listing.as_ref().is_none_or(|l| l.pages.is_none()) {
                            paint.wheel = 0;
                            return Some(0);
                        }
                        let delta = i32::from(((wparam >> 16) & 0xFFFF) as u16 as i16);
                        paint.wheel += delta;
                        let notches = paint.wheel / WHEEL_DELTA;
                        paint.wheel -= notches * WHEEL_DELTA;
                        let pick = (notches != 0).then_some(Pick::Page(-notches.signum() as isize));
                        (paint.on_pick.clone(), pick)
                    };
                    tell(callback, pick);
                    Some(0)
                }
                // Light or dark switched (the Settings app says
                // "ImmersiveColorSet"), high contrast on or off, another
                // theme or accent colour: read it again. Windows still
                // gets the message.
                WM_SETTINGCHANGE
                | WM_SYSCOLORCHANGE
                | WM_THEMECHANGED
                | WM_DWMCOLORIZATIONCOLORCHANGED => {
                    if let Some(cell) = data.as_ref() {
                        theme_changed(window, cell);
                    }
                    None
                }
                WM_DPICHANGED => {
                    trace::count(Counter::DpiChanges);
                    dpi_changed(window, data.as_ref()?);
                    Some(0)
                }
                // A UI Automation client asks for the list; for anything
                // else, Windows answers.
                WM_GETOBJECT => {
                    let root = data.as_ref()?.try_borrow().ok()?.root.clone();
                    access::answer(&root, wparam, lparam)
                }
                // Invoke on an entry: chosen as if clicked, if the list it
                // was in is still the one on screen.
                access::WM_INVOKE => {
                    let (callback, pick) = {
                        let paint = data.as_ref()?.try_borrow().ok()?;
                        let current =
                            paint.generation == lparam as u32 && IsWindowVisible(window) != 0;
                        let pick = current
                            .then(|| pick_of(&paint, Hit::Entry(wparam)))
                            .flatten();
                        (paint.on_pick.clone(), pick)
                    };
                    if pick.is_some() {
                        trace::count(Counter::Invoked);
                    }
                    tell(callback, pick);
                    Some(0)
                }
                WM_NCDESTROY => {
                    if !data.is_null() {
                        SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                        let paint = Box::from_raw(data);
                        let paint = paint.borrow();
                        paint.gone.set(true);
                        // Destroyed with the note on it: the list has gone.
                        if let Some(note) = paint.noted {
                            note.gone();
                        }
                        access::disconnect(&paint.root);
                        for font in [paint.font, paint.hint_font] {
                            if !font.is_null() {
                                DeleteObject(font);
                            }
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
