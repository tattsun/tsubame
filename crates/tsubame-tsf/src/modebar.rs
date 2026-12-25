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
//! system uses for small icons in the calling process. In private mode the
//! icon is the other way round, dark on a white box, and it has a mark once
//! private mode was lost ([`crate::icon`]); the tooltip says so in words.
//!
//! The right button opens a menu: private mode, and no history in the
//! suggestions, each on or off, and the settings program's windows (word
//! registration, the dictionary tool, the settings). `OnClick` with the
//! right button shows a popup menu on the application's thread that returns
//! the chosen item (`TPM_RETURNCMD`), owned by the window that has the
//! focus. Where the items cannot be used (`crate::tools`), they
//! are greyed and a last line says why.
//!
//! The button knows nothing about the state machine. It is told what to
//! show ([`ModeButton::show`]) and reports clicks through a callback, which
//! also hears that the menu opens, so that what it shows is up to date.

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
    HICON, ICONINFO, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, SM_CXSMICON, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
};

use tsubame_frontend::InputMode;
use tsubame_frontend::private::Shown;

use crate::com::{
    BOOL, BSTR, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, E_UNEXPECTED,
    GUID, HRESULT, IID_IUNKNOWN, ITfLangBarItem, ITfLangBarItemButton, ITfLangBarItemButtonVtbl,
    ITfLangBarItemSink, ITfSource, ITfSourceVtbl, IUnknown, IUnknownVtbl, Interface, POINT, RECT,
    S_OK, current_thread, same_guid, wide,
};
use crate::guard;
use crate::guids::CLSID_TSUBAME;
use crate::icon;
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
    /// A right click: the menu is about to open.
    MenuOpens,
    /// An item of the menu: private mode on or off.
    SetPrivate(bool),
    /// An item of the menu: no history in the suggestions, on or off.
    SetPresenting(bool),
    /// An item of the menu: a window of the settings program.
    Open(Tool),
}

/// What the button shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Face {
    /// The input mode; `None`: direct input.
    pub mode: Option<InputMode>,
    /// Private mode.
    pub private: Shown,
    /// Whether [`PRIVATE_KEY`] switches private mode with this user's key
    /// table, which the menu then says.
    pub private_key: bool,
    /// Whether the suggestions leave the user's history out, as the menu
    /// shows it; `None` while the host has not said.
    pub presenting: Option<bool>,
}

/// What a click is reported to.
pub type Callback = Rc<dyn Fn(Action)>;

/// The first item of the menu: identifier and text. Private mode is called
/// what the settings program and the Mac input method call it.
pub const PRIVATE_ITEM: (usize, &str) = (4, "プライベート モード(&P)");

/// The second item: `suggest.history` switched off, until it is chosen
/// again, under the name it has in the Mac input method's menu.
pub const PRESENTING_ITEM: (usize, &str) = (5, "発表中は履歴を出さない(&H)");

/// The key that switches private mode with tsubame's own key tables, as
/// the menu shows it.
pub const PRIVATE_KEY: &str = "Ctrl+Shift+F10";

/// The menu's other items, after a line: identifier (never 0, which means
/// nothing was chosen), text,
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
        Unavailable::Elevated => {
            "管理者として実行中のアプリからは使えません（入力した内容は覚えません）"
        }
        Unavailable::Sandboxed => "このアプリからは使えません（入力した内容は覚えません）",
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

/// The text and tooltip of the button.
fn tooltip(face: Face) -> String {
    let (_, mode) = labels(face.mode);
    match face.private {
        Shown::Off => mode.to_string(),
        Shown::On => format!("{mode}（プライベート モード）"),
        Shown::Ended => format!("{mode}（プライベート モードは終わりました）"),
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
    /// What is shown.
    shown: Cell<Face>,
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
        Button::from_item(this).guarded(|button| give_string(&tooltip(button.shown.get()), out))
    }
}

unsafe extern "system" fn item_text(this: *mut c_void, out: *mut BSTR) -> HRESULT {
    // SAFETY: COM's contract for `this`; `out` is checked by the callee.
    unsafe {
        Button::from_item(this).guarded(|button| give_string(&tooltip(button.shown.get()), out))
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
        // Taken out of the cell before it is called: the callback changes
        // the mode, which comes back here through `show`.
        let tell = |action| {
            let callback = button
                .click
                .try_borrow()
                .ok()
                .and_then(|click| click.clone());
            if let Some(callback) = callback {
                callback(action);
            }
        };
        if click == TF_LBI_CLK_LEFT {
            tell(Action::ToggleMode);
        } else if click == TF_LBI_CLK_RIGHT {
            tell(Action::MenuOpens);
            if let Some(action) = menu(point, button.shown.get()) {
                tell(action);
            }
        }
        S_OK
    })
}

/// Shows the menu at `point` (screen coordinates) and waits for the user
/// to choose, as menus do. Nothing of the service is borrowed meanwhile:
/// the menu's loop lets the application's messages, and the framework's
/// calls, through.
fn menu(point: POINT, face: Face) -> Option<Action> {
    let available = tools::availability();
    let private_on = face.private == Shown::On;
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
        {
            let switch = |id: usize, text: &str, on: Option<bool>| {
                let mut state = if on == Some(true) { MF_CHECKED } else { 0 };
                if on.is_none() || !tools::has_private_mode() {
                    state |= MF_GRAYED;
                }
                AppendMenuW(menu, MF_STRING | state, id, wide(text).as_ptr());
            };
            switch(
                PRIVATE_ITEM.0,
                &private_text(face.private_key),
                Some(private_on),
            );
            switch(PRESENTING_ITEM.0, PRESENTING_ITEM.1, face.presenting);
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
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
        if chosen == PRIVATE_ITEM.0 {
            return Some(Action::SetPrivate(!private_on));
        }
        if chosen == PRESENTING_ITEM.0 {
            return Some(Action::SetPresenting(face.presenting != Some(true)));
        }
        MENU.iter()
            .find(|(id, _, _)| *id == chosen)
            .map(|(_, _, tool)| Action::Open(*tool))
    }
}

/// The text of private mode's item, with its key if it has that.
pub fn private_text(key: bool) -> String {
    match key {
        true => format!("{}\t{PRIVATE_KEY}", PRIVATE_ITEM.1),
        false => PRIVATE_ITEM.1.to_string(),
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
        let icon = face_icon(button.shown.get());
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
    /// A button that shows `shown` and calls
    /// `click` with what the user asked for.
    pub fn create(shown: Face, click: Callback) -> ModeButton {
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

    /// Makes the button show this, and has
    /// the system fetch the icon again if it changed.
    pub fn show(&self, shown: Face) {
        let button = self.object();
        let before = button.shown.replace(shown);
        if (before.mode, before.private) == (shown.mode, shown.private) {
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
/// As private mode is shown now: switching it is rare.
pub fn warm(private: Shown) {
    for mode in SHOWN {
        let icon = face_icon(Face {
            mode,
            private,
            ..Face::default()
        });
        if !icon.is_null() {
            // SAFETY: the icon was just created here and nobody else has
            // it.
            unsafe {
                DestroyIcon(icon);
            }
        }
    }
}

/// Draws the icon. The caller owns the result; null if the
/// system would not make one.
fn face_icon(face: Face) -> HICON {
    let glyph: Vec<u16> = labels(face.mode).0.encode_utf16().collect();
    // How large the glyph is drawn, how far from the middle, and what its
    // coverage becomes.
    type Paint = fn(&mut [u32], &[u32], usize);
    let (percent, shift, paint): (i32, (i32, i32), Paint) = match face.private {
        Shown::Off => (100, (0, 0), icon::outline),
        Shown::On => (icon::BOXED_PERCENT, (0, 0), icon::boxed),
        Shown::Ended => (icon::MARKED_PERCENT, icon::MARKED_SHIFT, icon::marked),
    };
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
            -(size * 13 * percent / 1600),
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
            // (In 1/256 of the icon, rounded.)
            let (left, up) = ((size * shift.0 + 128) / 256, (size * shift.1 + 128) / 256);
            let mut area = RECT {
                left: -left,
                top: -up,
                right: size - left,
                bottom: size - up,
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
            paint(pixels, &coverage, side);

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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_tooltip_says_what_the_icon_shows_of_private_mode() {
        let face = |private| Face {
            mode: Some(InputMode::Hiragana),
            private,
            ..Face::default()
        };
        assert_eq!(tooltip(face(Shown::Off)), "tsubame: ひらがな");
        assert_eq!(
            tooltip(face(Shown::On)),
            "tsubame: ひらがな（プライベート モード）"
        );
        assert_eq!(
            tooltip(face(Shown::Ended)),
            "tsubame: ひらがな（プライベート モードは終わりました）"
        );
    }

    #[test]
    fn every_icon_can_be_drawn() {
        for mode in SHOWN {
            for private in [Shown::Off, Shown::On, Shown::Ended] {
                let icon = face_icon(Face {
                    mode,
                    private,
                    ..Face::default()
                });
                assert!(!icon.is_null(), "{mode:?} {private:?}");
                // SAFETY: the icon was just made here.
                unsafe {
                    DestroyIcon(icon);
                }
            }
        }
    }

    #[test]
    fn the_description_fits_the_structure() {
        assert!(DESCRIPTION.encode_utf16().count() <= 31);
    }

    #[test]
    fn menu_items_have_distinct_identifiers_and_access_keys() {
        let items: Vec<(usize, &str)> = MENU
            .iter()
            .map(|(id, text, _)| (*id, *text))
            .chain([PRIVATE_ITEM, PRESENTING_ITEM])
            .collect();
        let mut ids: Vec<usize> = items.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), items.len());
        assert!(!ids.contains(&0));
        let mut keys: Vec<char> = items
            .iter()
            .map(|(_, text)| {
                let at = text.find('&').expect("an access key");
                text[at + 1..].chars().next().unwrap()
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), items.len());
    }
}
