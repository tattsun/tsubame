//! The input mode button: how Windows learns whether tsubame is in
//! Japanese or direct input, and lets the user switch with the mouse.
//!
//! Since Windows 8 there is no language bar on screen. What is left of it
//! is one item per input method, the one registered under
//! `GUID_LBI_INPUTMODE`, which the input indicator of the taskbar shows
//! next to the input method's name: the glyph of the input mode (あ, カ,
//! ｶ, Ａ) in Japanese input, A in direct input, as Microsoft IME shows
//! them. Items with any other identifier are ignored. The item is a COM
//! object that the text service adds to the thread's language bar item
//! manager; the system asks it for an icon and a tooltip, tells it about
//! clicks, and is told through a sink when the icon should be fetched
//! again.
//!
//! The icon is drawn when it is asked for, with the system's own font, so
//! the DLL carries no image: a white glyph with a thin dark outline, which
//! is what Microsoft's guidelines for mode icons describe, at the size the
//! system uses for small icons in the calling process.
//!
//! The right button opens a menu of the settings program's windows (word
//! registration, the dictionary tool, the settings), as Microsoft IME's and
//! Mozc's buttons do. Mozc shows it the same way: `OnClick` with the right
//! button, and a popup menu on the application's thread that returns the
//! chosen item (`TPM_RETURNCMD`), owned by the window that has the focus.
//! Where the program may not be started (`crate::tools`), the items are
//! greyed and a last line says why.
//!
//! The button knows nothing about the state machine. It is told the mode
//! ([`ModeButton::show`]) and reports clicks through a callback.

use core::ffi::c_void;
use core::mem::offset_of;
use core::ptr;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use windows_sys::Win32::Foundation::SysAllocString;
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_NOCLIP,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FW_BOLD, GdiFlush,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus};
use windows_sys::Win32::UI::TextServices::{
    GUID_LBI_INPUTMODE, TF_LANGBARITEMINFO, TF_LBI_CLK_LEFT, TF_LBI_CLK_RIGHT, TF_LBI_ICON,
    TF_LBI_STYLE_BTN_BUTTON, TF_LBI_STYLE_SHOWNINTRAY, TF_LBI_TEXT, TF_LBI_TOOLTIP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetSystemMetrics,
    HICON, ICONINFO, MF_GRAYED, MF_SEPARATOR, MF_STRING, SM_CXSMICON, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenuEx,
};

use tsubame_frontend::InputMode;

use crate::com::{
    BOOL, BSTR, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, E_UNEXPECTED,
    GUID, HRESULT, IID_IUNKNOWN, ITfLangBarItem, ITfLangBarItemButton, ITfLangBarItemButtonVtbl,
    ITfLangBarItemSink, ITfSource, ITfSourceVtbl, IUnknown, IUnknownVtbl, Interface, POINT, RECT,
    S_OK, current_thread, same_guid, wide,
};
use crate::guard;
use crate::guids::CLSID_TSUBAME;
use crate::tools::{self, Tool, Unavailable};
use crate::trace::{self, Timer};

/// `CONNECT_E_NOCONNECTION`: the cookie is not that of an advised sink.
const NO_CONNECTION: HRESULT = 0x8004_0200_u32 as HRESULT;
/// `CONNECT_E_ADVISELIMIT`: there is a sink already.
const ADVISE_LIMIT: HRESULT = 0x8004_0201_u32 as HRESULT;
/// `CONNECT_E_CANNOTCONNECT`: the object is not a sink of the right kind.
const CANNOT_CONNECT: HRESULT = 0x8004_0202_u32 as HRESULT;

/// The cookie handed out for the one sink the item can have.
const SINK_COOKIE: u32 = 1;

/// The name of the item, as the system lists it. At most 31 characters.
const DESCRIPTION: &str = "tsubame input mode";

/// What the user asked for with the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// A left click: the other mode.
    ToggleMode,
    /// An item of the menu: a window of the settings program.
    Open(Tool),
}

/// What a click is reported to.
pub type Callback = Rc<dyn Fn(Action)>;

/// The menu: identifier (never 0, which means nothing was chosen), text,
/// and the window it opens. The texts follow tsubame-settings' window
/// titles.
pub const MENU: [(usize, &str, Tool); 3] = [
    (1, "単語の登録(&W)...", Tool::Word),
    (2, "辞書ツール(&T)...", Tool::Dictionary),
    (3, "設定(&S)...", Tool::Settings),
];

/// The last, greyed line of the menu where its items cannot be used.
pub fn unavailable_text(reason: Unavailable) -> &'static str {
    match reason {
        Unavailable::Elevated => "管理者として実行中のアプリからは開けません",
        Unavailable::Sandboxed => "このアプリからは開けません",
        Unavailable::Missing => "設定プログラムが見つかりません",
    }
}

/// What the button shows in each mode (`None`: direct input): the glyph
/// of the icon, and the text and tooltip.
fn labels(shown: Option<InputMode>) -> (&'static str, &'static str) {
    match shown {
        None => ("A", "tsubame: 直接入力"),
        Some(InputMode::Hiragana) => ("あ", "tsubame: ひらがな"),
        Some(InputMode::FullKatakana) => ("カ", "tsubame: 全角カタカナ"),
        Some(InputMode::HalfKatakana) => ("ｶ", "tsubame: 半角カタカナ"),
        Some(InputMode::FullAlphanumeric) => ("Ａ", "tsubame: 全角英数"),
        Some(InputMode::HalfAlphanumeric) => ("A", "tsubame: 半角英数"),
    }
}

/// Every mode the button shows.
const SHOWN: [Option<InputMode>; 6] = [
    None,
    Some(InputMode::Hiragana),
    Some(InputMode::FullKatakana),
    Some(InputMode::HalfKatakana),
    Some(InputMode::FullAlphanumeric),
    Some(InputMode::HalfAlphanumeric),
];

/// The COM object. It has two interfaces (`ITfLangBarItemButton`, which
/// includes `ITfLangBarItem`, and `ITfSource`), so two vtable pointers; an
/// interface pointer is the address of one of the first two fields.
#[repr(C)]
struct Button {
    item: &'static ITfLangBarItemButtonVtbl,
    source: &'static ITfSourceVtbl,
    references: AtomicU32,
    /// The thread the button belongs to; calls from others are refused.
    thread: u32,
    /// The mode shown; `None`: direct input.
    shown: Cell<Option<InputMode>>,
    /// Where the system wants to hear that the icon changed.
    sink: RefCell<Option<ITfLangBarItemSink>>,
    /// Called for a click; `None` once the service is deactivated.
    click: RefCell<Option<Callback>>,
}

static ITEM_VTBL: ITfLangBarItemButtonVtbl = ITfLangBarItemButtonVtbl {
    base: IUnknownVtbl {
        QueryInterface: item_query_interface,
        AddRef: item_add_ref,
        Release: item_release,
    },
    GetInfo: item_info,
    GetStatus: item_status,
    Show: item_show,
    GetTooltipString: item_tooltip,
    OnClick: item_click,
    InitMenu: item_init_menu,
    OnMenuSelect: item_menu_select,
    GetIcon: item_icon,
    GetText: item_text,
};

static SOURCE_VTBL: ITfSourceVtbl = ITfSourceVtbl {
    base: IUnknownVtbl {
        QueryInterface: source_query_interface,
        AddRef: source_add_ref,
        Release: source_release,
    },
    AdviseSink: source_advise,
    UnadviseSink: source_unadvise,
};

impl Button {
    /// The object behind a pointer to its first interface.
    ///
    /// # Safety
    /// `this` must be the `ITfLangBarItemButton` pointer of a live button.
    unsafe fn from_item<'a>(this: *mut c_void) -> &'a Button {
        // SAFETY: the first interface pointer is the object's address.
        unsafe { &*this.cast::<Button>() }
    }

    /// The object behind a pointer to its second interface.
    ///
    /// # Safety
    /// `this` must be the `ITfSource` pointer of a live button.
    unsafe fn from_source<'a>(this: *mut c_void) -> &'a Button {
        // SAFETY: the second interface pointer is the address of the
        // `source` field; stepping back by its offset gives the object.
        unsafe {
            &*this
                .cast::<u8>()
                .sub(offset_of!(Button, source))
                .cast::<Button>()
        }
    }

    /// # Safety
    /// `out` must be valid for writing a pointer.
    unsafe fn query(&self, iid: &GUID, out: *mut *mut c_void) -> HRESULT {
        let pointer: *const c_void = if same_guid(iid, &IID_IUNKNOWN)
            || same_guid(iid, &ITfLangBarItem::IID)
            || same_guid(iid, &ITfLangBarItemButton::IID)
        {
            (&raw const self.item).cast()
        } else if same_guid(iid, &ITfSource::IID) {
            (&raw const self.source).cast()
        } else {
            // SAFETY: the caller's promise.
            unsafe { *out = ptr::null_mut() };
            return E_NOINTERFACE;
        };
        self.references.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's promise.
        unsafe { *out = pointer.cast_mut() };
        S_OK
    }

    /// # Safety
    /// `button` must be a live button and the caller must own the
    /// reference it gives up.
    unsafe fn release(button: *const Button) -> u32 {
        // SAFETY: the caller's promise: the object is live.
        let object = unsafe { &*button };
        let remaining = object.references.fetch_sub(1, Ordering::AcqRel) - 1;
        // Like `com::Object`: destroyed on its own thread or not at all.
        if remaining == 0 && object.thread == current_thread() {
            guard::run((), || {
                // SAFETY: the last reference is gone; the object was
                // allocated as a `Box` by `ModeButton::create`.
                drop(unsafe { Box::from_raw(button.cast_mut()) });
            });
        }
        remaining
    }

    /// Runs `body` on the button's own thread, with panics contained.
    fn guarded(&self, body: impl FnOnce(&Button) -> HRESULT) -> HRESULT {
        guard::run(E_UNEXPECTED, || {
            if self.thread != current_thread() {
                return E_UNEXPECTED;
            }
            body(self)
        })
    }
}

/// Copies `text` into a string the caller frees (`BSTR`).
///
/// # Safety
/// `out` must be null or valid for writing a pointer.
pub(crate) unsafe fn give_string(text: &str, out: *mut BSTR) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let text = wide(text);
    // SAFETY: the string is NUL-terminated; `out` was checked.
    unsafe {
        let copy = SysAllocString(text.as_ptr());
        *out = copy;
        if copy.is_null() { E_OUTOFMEMORY } else { S_OK }
    }
}

unsafe extern "system" fn item_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract for `this`; the pointers were checked.
    unsafe { Button::from_item(this).query(&*iid, out) }
}

unsafe extern "system" fn item_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::from_item(this) }
        .references
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn item_release(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::release(Button::from_item(this)) }
}

unsafe extern "system" fn source_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract for `this`; the pointers were checked.
    unsafe { Button::from_source(this).query(&*iid, out) }
}

unsafe extern "system" fn source_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::from_source(this) }
        .references
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn source_release(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::release(Button::from_source(this)) }
}

unsafe extern "system" fn item_info(this: *mut c_void, info: *mut TF_LANGBARITEMINFO) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::from_item(this) }.guarded(|_| {
        if info.is_null() {
            return E_INVALIDARG;
        }
        let mut description = [0u16; 32];
        // The last unit stays zero: the string is NUL-terminated.
        for (slot, unit) in description
            .iter_mut()
            .take(31)
            .zip(DESCRIPTION.encode_utf16())
        {
            *slot = unit;
        }
        // SAFETY: `info` was checked and is the caller's structure.
        unsafe {
            *info = TF_LANGBARITEMINFO {
                clsidService: CLSID_TSUBAME,
                guidItem: GUID_LBI_INPUTMODE,
                dwStyle: TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_SHOWNINTRAY,
                ulSort: 0,
                szDescription: description,
            };
        }
        S_OK
    })
}

unsafe extern "system" fn item_status(this: *mut c_void, status: *mut u32) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::from_item(this) }.guarded(|_| {
        if status.is_null() {
            return E_INVALIDARG;
        }
        // Neither hidden nor disabled.
        // SAFETY: `status` was checked.
        unsafe { *status = 0 };
        S_OK
    })
}

unsafe extern "system" fn item_show(_this: *mut c_void, _show: BOOL) -> HRESULT {
    // The item cannot be hidden by the user (it has no style that says so).
    E_NOTIMPL
}

unsafe extern "system" fn item_tooltip(this: *mut c_void, out: *mut BSTR) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by the callee.
    unsafe {
        Button::from_item(this).guarded(|button| give_string(labels(button.shown.get()).1, out))
    }
}

unsafe extern "system" fn item_text(this: *mut c_void, out: *mut BSTR) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by the callee.
    unsafe {
        Button::from_item(this).guarded(|button| give_string(labels(button.shown.get()).1, out))
    }
}

unsafe extern "system" fn item_click(
    this: *mut c_void,
    click: i32,
    point: POINT,
    _area: *const RECT,
) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::from_item(this) }.guarded(|button| {
        let action = if click == TF_LBI_CLK_LEFT {
            Some(Action::ToggleMode)
        } else if click == TF_LBI_CLK_RIGHT {
            menu(point)
        } else {
            None
        };
        let Some(action) = action else {
            return S_OK;
        };
        // Taken out of the cell before it is called: the callback changes
        // the mode, which comes back here through `show`.
        let callback = button
            .click
            .try_borrow()
            .ok()
            .and_then(|click| click.clone());
        if let Some(callback) = callback {
            callback(action);
        }
        S_OK
    })
}

/// Shows the menu at `point` (screen coordinates) and waits for the user
/// to choose, as menus do. Nothing of the service is borrowed meanwhile:
/// the menu's loop lets the application's messages, and the framework's
/// calls, through.
fn menu(point: POINT) -> Option<Action> {
    let available = tools::availability();
    // SAFETY: plain menu calls on a menu created and destroyed here; the
    // strings outlive the calls that copy them. The owner window is one of
    // this thread's, as the call requires.
    unsafe {
        let owner = match GetFocus() {
            window if !window.is_null() => window,
            _ => GetActiveWindow(),
        };
        if owner.is_null() {
            return None;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let state = if available.is_ok() { 0 } else { MF_GRAYED };
        for (id, text, _) in MENU {
            let text = wide(text);
            AppendMenuW(menu, MF_STRING | state, id, text.as_ptr());
        }
        if let Err(reason) = available {
            let text = wide(unavailable_text(reason));
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, text.as_ptr());
        }
        let chosen = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            owner,
            ptr::null(),
        );
        DestroyMenu(menu);
        let chosen = usize::try_from(chosen).ok()?;
        MENU.iter()
            .find(|(id, _, _)| *id == chosen)
            .map(|(_, _, tool)| Action::Open(*tool))
    }
}

unsafe extern "system" fn item_init_menu(_this: *mut c_void, _menu: *mut c_void) -> HRESULT {
    // A push button has no menu.
    S_OK
}

unsafe extern "system" fn item_menu_select(_this: *mut c_void, _id: u32) -> HRESULT {
    S_OK
}

unsafe extern "system" fn item_icon(this: *mut c_void, out: *mut HICON) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::from_item(this) }.guarded(|button| {
        if out.is_null() {
            return E_INVALIDARG;
        }
        let started = Instant::now();
        let icon = mode_icon(button.shown.get());
        trace::time(Timer::Icon, started.elapsed());
        // The caller owns the icon and destroys it.
        // SAFETY: `out` was checked.
        unsafe { *out = icon };
        if icon.is_null() { E_UNEXPECTED } else { S_OK }
    })
}

unsafe extern "system" fn source_advise(
    this: *mut c_void,
    iid: *const GUID,
    sink: *mut c_void,
    cookie: *mut u32,
) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::from_source(this) }.guarded(|button| {
        if iid.is_null() || sink.is_null() || cookie.is_null() {
            return E_INVALIDARG;
        }
        // SAFETY: the pointers were checked; `sink` is a live COM object
        // for the duration of the call (COM's contract).
        unsafe {
            *cookie = 0;
            if !same_guid(&*iid, &ITfLangBarItemSink::IID) {
                return CANNOT_CONNECT;
            }
            let Some(unknown) = IUnknown::from_borrowed(sink) else {
                return E_INVALIDARG;
            };
            let Ok(sink) = unknown.cast::<ITfLangBarItemSink>() else {
                return CANNOT_CONNECT;
            };
            let Ok(mut slot) = button.sink.try_borrow_mut() else {
                return E_UNEXPECTED;
            };
            if slot.is_some() {
                return ADVISE_LIMIT;
            }
            *slot = Some(sink);
            *cookie = SINK_COOKIE;
        }
        S_OK
    })
}

unsafe extern "system" fn source_unadvise(this: *mut c_void, cookie: u32) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe { Button::from_source(this) }.guarded(|button| {
        if cookie != SINK_COOKIE {
            return NO_CONNECTION;
        }
        // Released after the cell is free again: releasing calls out.
        let sink = match button.sink.try_borrow_mut() {
            Ok(mut slot) => slot.take(),
            Err(_) => return E_UNEXPECTED,
        };
        match sink {
            Some(sink) => {
                drop(sink);
                S_OK
            }
            None => NO_CONNECTION,
        }
    })
}

/// The mode button of one text service instance: one reference to the COM
/// object, which the language bar holds on to as well while it is added.
#[derive(Debug)]
pub struct ModeButton {
    button: ptr::NonNull<Button>,
}

impl core::fmt::Debug for Button {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Button").finish_non_exhaustive()
    }
}

impl ModeButton {
    /// A button that shows `shown` (`None`: direct input) and calls
    /// `click` with what the user asked for.
    pub fn create(shown: Option<InputMode>, click: Callback) -> ModeButton {
        let button = Box::new(Button {
            item: &ITEM_VTBL,
            source: &SOURCE_VTBL,
            references: AtomicU32::new(1),
            thread: current_thread(),
            shown: Cell::new(shown),
            sink: RefCell::new(None),
            click: RefCell::new(Some(click)),
        });
        ModeButton {
            button: ptr::NonNull::from(Box::leak(button)),
        }
    }

    fn object(&self) -> &Button {
        // SAFETY: `self` owns a reference, so the object is live.
        unsafe { self.button.as_ref() }
    }

    /// The `ITfLangBarItem` pointer, for adding the button to the language
    /// bar and removing it. The reference stays with `self`.
    pub fn as_raw(&self) -> *mut c_void {
        self.button.as_ptr().cast()
    }

    /// Makes the button show this mode (`None`: direct input), and has
    /// the system fetch the icon again if it changed.
    pub fn show(&self, shown: Option<InputMode>) {
        let button = self.object();
        if button.shown.replace(shown) == shown {
            return;
        }
        // Cloned out of the cell: the system may come back for the icon
        // while it is being told.
        let sink = button.sink.try_borrow().ok().and_then(|sink| sink.clone());
        if let Some(sink) = sink {
            // SAFETY: the sink is a live COM object; the flags say what to
            // fetch again.
            unsafe {
                sink.OnUpdate(TF_LBI_ICON | TF_LBI_TEXT | TF_LBI_TOOLTIP);
            }
        }
    }

    /// Cuts the button off from the service: clicks do nothing from here
    /// on, and the system's sink is let go. For deactivation, after which
    /// the system may still hold the object for a while.
    pub fn disconnect(&self) {
        let button = self.object();
        let click = button
            .click
            .try_borrow_mut()
            .ok()
            .and_then(|mut click| click.take());
        let sink = button
            .sink
            .try_borrow_mut()
            .ok()
            .and_then(|mut sink| sink.take());
        drop((click, sink));
    }
}

impl Clone for ModeButton {
    fn clone(&self) -> Self {
        self.object().references.fetch_add(1, Ordering::Relaxed);
        ModeButton {
            button: self.button,
        }
    }
}

impl Drop for ModeButton {
    fn drop(&mut self) {
        // SAFETY: `self` owns one reference and gives it up here.
        unsafe {
            Button::release(self.button.as_ptr());
        }
    }
}

/// Draws the icons of every mode once and throws them away, while nothing
/// waits for them: the first drawing of a glyph is slow on a system that
/// has not drawn it yet (see `CandidateWindow::warm`), and the icon of
/// another mode is otherwise first drawn by the key that switches to it.
pub fn warm() {
    for shown in SHOWN {
        let icon = mode_icon(shown);
        if !icon.is_null() {
            // SAFETY: the icon was just created here and nobody else has
            // it.
            unsafe {
                DestroyIcon(icon);
            }
        }
    }
}

/// Draws the icon of a mode. The caller owns the result; null if the
/// system would not make one.
fn mode_icon(shown: Option<InputMode>) -> HICON {
    let glyph: Vec<u16> = labels(shown).0.encode_utf16().collect();
    // SAFETY: plain GDI on objects created here. Every object is released
    // before returning, selected out of the device context first. The
    // pixel buffer belongs to the bitmap and is only touched while the
    // bitmap exists and after GDI has finished drawing into it.
    unsafe {
        // The size of a small icon as this process sees it, which follows
        // its DPI awareness.
        let size = GetSystemMetrics(SM_CXSMICON).clamp(16, 96);
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return ptr::null_mut();
        }
        let header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                // Negative: the first row is the top one.
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = ptr::null_mut();
        let color = CreateDIBSection(dc, &header, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        let mask = CreateBitmap(size, size, 1, 1, ptr::null());
        let face = wide("Yu Gothic UI");
        let font = CreateFontW(
            -(size * 13 / 16),
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            // Grey levels, not sub-pixels: the levels become the alpha
            // channel.
            ANTIALIASED_QUALITY as u32,
            0,
            face.as_ptr(),
        );
        let mut icon: HICON = ptr::null_mut();
        if !color.is_null() && !bits.is_null() && !mask.is_null() && !font.is_null() {
            let old_bitmap = SelectObject(dc, color);
            let old_font = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00FF_FFFF);
            let mut area = RECT {
                left: 0,
                top: 0,
                right: size,
                bottom: size,
            };
            // White on the zeroed (black) bitmap: afterwards each pixel's
            // brightness is how much of it the glyph covers.
            DrawTextW(
                dc,
                glyph.as_ptr(),
                glyph.len() as i32,
                &mut area,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP,
            );
            GdiFlush();
            SelectObject(dc, old_font);
            SelectObject(dc, old_bitmap);

            let side = size as usize;
            let pixels = core::slice::from_raw_parts_mut(bits.cast::<u32>(), side * side);
            let coverage: Vec<u32> = pixels.iter().map(|pixel| pixel & 0xFF).collect();
            outline(pixels, &coverage, side);

            let info = ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            };
            icon = CreateIconIndirect(&info);
        }
        for object in [font, mask, color] {
            if !object.is_null() {
                DeleteObject(object);
            }
        }
        DeleteDC(dc);
        icon
    }
}

/// Turns the coverage of a glyph into the pixels of the icon: the glyph in
/// white, and around it one pixel of black at half opacity so that it can
/// be read on a light taskbar as well as on a dark one. `pixels` are
/// 32-bit BGRA with straight alpha, `side` by `side`.
fn outline(pixels: &mut [u32], coverage: &[u32], side: usize) {
    for y in 0..side {
        for x in 0..side {
            let glyph = coverage[y * side + x];
            // The most any neighbour is covered.
            let mut around = 0;
            for ny in y.saturating_sub(1)..=(y + 1).min(side - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(side - 1) {
                    around = around.max(coverage[ny * side + nx]);
                }
            }
            let alpha = glyph.max(around / 2);
            // White where the glyph is, black where only the outline is.
            let grey = (255 * glyph).checked_div(alpha).unwrap_or(0).min(255);
            pixels[y * side + x] = (alpha << 24) | (grey << 16) | (grey << 8) | grey;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_is_dark_and_half_transparent_and_the_glyph_white() {
        // One covered pixel in the middle of 3 by 3.
        let mut coverage = vec![0u32; 9];
        coverage[4] = 255;
        let mut pixels = vec![0u32; 9];
        outline(&mut pixels, &coverage, 3);
        assert_eq!(pixels[4], 0xFFFF_FFFF);
        for index in [0, 1, 2, 3, 5, 6, 7, 8] {
            assert_eq!(pixels[index], 0x7F00_0000, "{index}");
        }
        // Nothing covered: nothing drawn.
        let mut pixels = vec![1u32; 4];
        outline(&mut pixels, &[0; 4], 2);
        assert_eq!(pixels, [0; 4]);
    }

    #[test]
    fn each_mode_shows_its_glyph_and_name() {
        for mode in InputMode::ALL {
            let (glyph, tooltip) = labels(Some(mode));
            assert_eq!(glyph, mode.glyph());
            assert_eq!(tooltip, format!("tsubame: {}", mode.label()));
            assert!(SHOWN.contains(&Some(mode)));
        }
        assert_eq!(labels(None).0, "A");
    }

    #[test]
    fn the_description_fits_the_structure() {
        assert!(DESCRIPTION.encode_utf16().count() <= 31);
    }

    #[test]
    fn menu_items_have_distinct_identifiers_and_access_keys() {
        let mut ids: Vec<usize> = MENU.iter().map(|(id, _, _)| *id).collect();
        ids.dedup();
        assert_eq!(ids.len(), MENU.len());
        assert!(!ids.contains(&0));
        let mut keys: Vec<char> = MENU
            .iter()
            .map(|(_, text, _)| {
                let at = text.find('&').expect("an access key");
                text[at + 1..].chars().next().unwrap()
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), MENU.len());
    }
}
