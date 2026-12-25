//! A text field with a text engine of its own, as browsers, editors and
//! office programs have them: it gives the framework its document itself
//! (`ITextStoreACP`) instead of being a control of Windows. The probe is
//! the application behind it, and has it refuse what an application may
//! refuse and Windows' controls never do:
//!
//! * a composition ([`Field::refuse_compositions`]): the framework asks the
//!   owner of the document before one starts
//!   (`ITfContextOwnerCompositionSink`), and final text still gets in;
//! * every edit ([`Field::refuse_edits`]): no lock on the document, without
//!   which nobody reads or writes it.
//!
//! Keys that no text service takes reach the field's window and type their
//! character.

use core::cell::{Cell, RefCell};
use core::ffi::c_void;
use core::ptr::{null, null_mut};
use std::rc::Rc;

use tsubame_tsf::com::{
    BOOL, ComClass, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, E_UNEXPECTED, GUID, HRESULT, HWND,
    ITextStoreACP, ITextStoreACPSink, ITextStoreACPVtbl, ITfContext,
    ITfContextOwnerCompositionSink, ITfContextOwnerCompositionSinkVtbl, ITfDocumentMgr,
    ITfThreadMgr, IUnknown, IUnknownVtbl, Interface, LPARAM, POINT, RECT, S_OK, WPARAM, new_object,
    object_add_ref, object_data, object_query_interface, object_release, same_guid, wide,
};
use windows_sys::Win32::Foundation::LRESULT;
use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, ClientToScreen};
use windows_sys::Win32::System::Com::FORMATETC;
use windows_sys::Win32::UI::TextServices::{
    TF_POPF_ALL, TS_AE_END, TS_ATTRVAL, TS_DEFAULT_SELECTION, TS_E_INVALIDPOS, TS_E_NOLOCK,
    TS_E_NOOBJECT, TS_E_NOSELECTION, TS_E_SYNCHRONOUS, TS_IAS_NOQUERY, TS_IAS_QUERYONLY,
    TS_LF_READ, TS_LF_READWRITE, TS_LF_SYNC, TS_RT_PLAIN, TS_RUNINFO, TS_S_ASYNC, TS_SELECTION_ACP,
    TS_SELECTIONSTYLE, TS_SS_NOHIDDENTEXT, TS_STATUS, TS_TEXTCHANGE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, RegisterClassExW, WM_CHAR,
    WNDCLASSEXW, WS_BORDER, WS_CHILD, WS_VISIBLE,
};

const CLASS: &str = "TsubameProbeField";
/// The one view of the document, as the framework knows it.
const VIEW: u32 = 1;
/// How wide a character is, for the framework: nothing is drawn.
const CHARACTER: i32 = 10;

/// What the document, its window and the probe share.
struct Text {
    window: Cell<HWND>,
    units: RefCell<Vec<u16>>,
    selection: Cell<(usize, usize)>,
    /// Told about locks and changes: the framework.
    sink: RefCell<Option<ITextStoreACPSink>>,
    /// The lock that is held, 0 for none.
    lock: Cell<u32>,
    /// Somebody who may read asked to write too, as soon as they are done.
    write_wanted: Cell<bool>,
    refuse_compositions: Cell<bool>,
    refuse_edits: Cell<bool>,
    compositions_refused: Cell<u32>,
    edits_refused: Cell<u32>,
}

thread_local! {
    /// The field whose window this thread has, for the window's procedure.
    static FIELD: RefCell<Option<Rc<Text>>> = const { RefCell::new(None) };
}

impl Text {
    /// Gives the framework the lock it asked for, for as long as it runs.
    fn grant(&self, flags: u32) -> HRESULT {
        let Some(sink) = self.sink.borrow().clone() else {
            return E_UNEXPECTED;
        };
        self.lock.set(flags);
        // SAFETY: the sink is live; plain numbers.
        let hr = unsafe { sink.OnLockGranted(flags) };
        self.lock.set(0);
        hr
    }

    fn may_read(&self) -> bool {
        self.lock.get() & TS_LF_READ != 0
    }

    fn may_write(&self) -> bool {
        self.lock.get() & TS_LF_READWRITE == TS_LF_READWRITE
    }

    /// The part `start..end` of the text (-1: to its end), if there is one.
    fn part(&self, start: i32, end: i32) -> Option<(usize, usize)> {
        let len = self.units.borrow().len();
        let start = usize::try_from(start).ok()?;
        let end = if end == -1 {
            len
        } else {
            usize::try_from(end).ok()?
        };
        (start <= end && end <= len).then_some((start, end))
    }

    /// Writes `new` over `start..end` and puts the cursor behind it.
    fn replace(&self, start: usize, end: usize, new: &[u16]) -> TS_TEXTCHANGE {
        self.units
            .borrow_mut()
            .splice(start..end, new.iter().copied());
        let after = start + new.len();
        self.selection.set((after, after));
        TS_TEXTCHANGE {
            acpStart: start as i32,
            acpOldEnd: end as i32,
            acpNewEnd: after as i32,
        }
    }

    /// Changes the text as the application itself does, outside every lock,
    /// and tells the framework.
    fn change(&self, start: usize, end: usize, new: &[u16]) {
        let change = self.replace(start, end, new);
        let sink = self.sink.borrow().clone();
        if let Some(sink) = sink {
            // SAFETY: the sink is live; the structure outlives the call.
            unsafe {
                sink.OnTextChange(0, &change);
                sink.OnSelectionChange();
            }
        }
    }

    /// A character that reached the window: it is typed over the selection.
    fn typed(&self, unit: u16) {
        let (start, end) = self.selection.get();
        // Enter, Escape and the like type nothing here.
        if unit >= 0x20 {
            self.change(start, end, &[unit]);
        }
    }

    /// Where `start..end` is on the screen.
    fn rectangle(&self, start: i32, end: i32) -> RECT {
        let mut corner = POINT { x: 4, y: 4 };
        // SAFETY: the point is valid for writes.
        unsafe {
            ClientToScreen(self.window.get(), &mut corner);
        }
        RECT {
            left: corner.x + start * CHARACTER,
            top: corner.y,
            right: corner.x + end.max(start + 1) * CHARACTER,
            bottom: corner.y + 2 * CHARACTER,
        }
    }
}

unsafe extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_CHAR {
        let text = FIELD.with(|field| field.borrow().clone());
        if let Some(text) = text.filter(|text| text.window.get() == window) {
            text.typed(wparam as u16);
            return 0;
        }
    }
    // SAFETY: forwarding the message as received.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// The field, from the application's side.
pub struct Field {
    text: Rc<Text>,
    manager: ITfThreadMgr,
    document: ITfDocumentMgr,
}

impl Field {
    /// Makes the field in `parent`, on the framework's thread manager of
    /// this thread, where the probe is `client`.
    pub fn open(manager: &ITfThreadMgr, client: u32, parent: HWND) -> Result<Field, String> {
        let text = Rc::new(Text {
            window: Cell::new(null_mut()),
            units: RefCell::default(),
            selection: Cell::new((0, 0)),
            sink: RefCell::new(None),
            lock: Cell::new(0),
            write_wanted: Cell::new(false),
            refuse_compositions: Cell::new(false),
            refuse_edits: Cell::new(false),
            compositions_refused: Cell::new(0),
            edits_refused: Cell::new(0),
        });
        let class_name = wide(CLASS);
        // SAFETY: plain window calls with NUL-terminated names; the parent
        // is the probe's own window. (A second registration of the class
        // fails and changes nothing.)
        let window = unsafe {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_procedure),
                lpszClassName: class_name.as_ptr(),
                hbrBackground: (COLOR_WINDOW + 1) as usize as *mut c_void,
                ..Default::default()
            };
            RegisterClassExW(&class);
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                null(),
                WS_CHILD | WS_VISIBLE | WS_BORDER,
                10,
                220,
                560,
                60,
                parent,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if window.is_null() {
            return Err("no window for the field".into());
        }
        text.window.set(window);
        FIELD.with(|field| *field.borrow_mut() = Some(Rc::clone(&text)));
        match Field::document(manager, client, &text) {
            Ok(document) => Ok(Field {
                text,
                manager: manager.clone(),
                document,
            }),
            Err(why) => {
                close(window);
                Err(why)
            }
        }
    }

    /// The field's document, which has the focus whenever its window has.
    fn document(
        manager: &ITfThreadMgr,
        client: u32,
        text: &Rc<Text>,
    ) -> Result<ITfDocumentMgr, String> {
        let failed = |what: &str, hr: HRESULT| format!("{what}: {:#010x}", hr as u32);
        // SAFETY: the out-pointers are valid; what they receive comes with
        // a reference for us. The store is a live object of ours, of which
        // the framework takes its own references.
        unsafe {
            let mut raw = null_mut();
            let hr = manager.CreateDocumentMgr(&mut raw);
            let document = ITfDocumentMgr::from_raw(raw)
                .filter(|_| hr >= 0)
                .ok_or_else(|| failed("no document", hr))?;
            let store = new_object(Store(Rc::clone(text)));
            let (mut raw, mut cookie) = (null_mut(), 0);
            let hr = document.CreateContext(client, 0, store, &mut raw, &mut cookie);
            object_release::<Store>(store);
            let context = ITfContext::from_raw(raw)
                .filter(|_| hr >= 0)
                .ok_or_else(|| failed("no context", hr))?;
            let hr = document.Push(context.as_raw());
            if hr < 0 {
                return Err(failed("the context was not taken", hr));
            }
            let mut before = null_mut();
            let hr = manager.AssociateFocus(text.window.get(), document.as_raw(), &mut before);
            drop(ITfDocumentMgr::from_raw(before));
            if hr < 0 {
                return Err(failed("the window was not taken", hr));
            }
            Ok(document)
        }
    }

    pub fn window(&self) -> HWND {
        self.text.window.get()
    }

    /// What the field holds, a composition included.
    pub fn text(&self) -> String {
        String::from_utf16_lossy(&self.text.units.borrow())
    }

    /// Empties the field, as its application.
    pub fn clear(&self) {
        let len = self.text.units.borrow().len();
        self.text.change(0, len, &[]);
    }

    /// From now on no composition starts, or they start again. One that is
    /// open stays.
    pub fn refuse_compositions(&self, refuse: bool) {
        self.text.refuse_compositions.set(refuse);
    }

    /// From now on nobody gets to the document, or they do again.
    pub fn refuse_edits(&self, refuse: bool) {
        self.text.refuse_edits.set(refuse);
    }

    /// How many compositions and how many locks have been refused.
    pub fn refused(&self) -> (u32, u32) {
        (
            self.text.compositions_refused.get(),
            self.text.edits_refused.get(),
        )
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        // SAFETY: undoes what `document` did; the window is ours.
        unsafe {
            let mut before = null_mut();
            self.manager
                .AssociateFocus(self.window(), null_mut(), &mut before);
            drop(ITfDocumentMgr::from_raw(before));
            self.document.Pop(TF_POPF_ALL);
        }
        close(self.window());
    }
}

fn close(window: HWND) {
    // SAFETY: a window of ours.
    unsafe {
        DestroyWindow(window);
    }
    FIELD.with(|field| *field.borrow_mut() = None);
}

/// The document as the framework sees it.
struct Store(Rc<Text>);

impl ComClass for Store {
    type Vtbl = ITextStoreACPVtbl;
    const VTBL: &'static ITextStoreACPVtbl = &ITextStoreACPVtbl {
        base: IUnknownVtbl {
            QueryInterface: store_query_interface,
            AddRef: object_add_ref::<Store>,
            Release: object_release::<Store>,
        },
        AdviseSink: advise_sink,
        UnadviseSink: unadvise_sink,
        RequestLock: request_lock,
        GetStatus: get_status,
        QueryInsert: query_insert,
        GetSelection: get_selection,
        SetSelection: set_selection,
        GetText: get_text,
        SetText: set_text,
        GetFormattedText: get_formatted_text,
        GetEmbedded: get_embedded,
        QueryInsertEmbedded: query_insert_embedded,
        InsertEmbedded: insert_embedded,
        InsertTextAtSelection: insert_text_at_selection,
        InsertEmbeddedAtSelection: insert_embedded_at_selection,
        RequestSupportedAttrs: request_supported_attrs,
        RequestAttrsAtPosition: request_attrs,
        RequestAttrsTransitioningAtPosition: request_attrs,
        FindNextAttrTransition: find_next_attr_transition,
        RetrieveRequestedAttrs: retrieve_requested_attrs,
        GetEndACP: get_end,
        GetActiveView: get_active_view,
        GetACPFromPoint: get_position_from_point,
        GetTextExt: get_text_extent,
        GetScreenExt: get_screen_extent,
        GetWnd: get_window,
    };
    const IIDS: &'static [GUID] = &[ITextStoreACP::IID];
}

/// The owner of the document, which is asked about every composition.
struct Owner(Rc<Text>);

impl ComClass for Owner {
    type Vtbl = ITfContextOwnerCompositionSinkVtbl;
    const VTBL: &'static ITfContextOwnerCompositionSinkVtbl = &ITfContextOwnerCompositionSinkVtbl {
        base: IUnknownVtbl {
            QueryInterface: object_query_interface::<Owner>,
            AddRef: object_add_ref::<Owner>,
            Release: object_release::<Owner>,
        },
        OnStartComposition: composition_starts,
        OnUpdateComposition: composition_changes,
        OnEndComposition: composition_ends,
    };
    const IIDS: &'static [GUID] = &[ITfContextOwnerCompositionSink::IID];
}

/// The text behind a store.
///
/// # Safety
/// `this` must be the interface pointer of a live [`Store`]; the result must
/// not outlive the call.
unsafe fn text_of<'a>(this: *mut c_void) -> &'a Text {
    // SAFETY: the caller's promise.
    unsafe { &object_data::<Store>(this).0 }
}

/// The framework asks the store for the owner's interface: an object of its
/// own answers for it.
unsafe extern "system" fn store_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: COM's contract; the pointers are checked before they are used.
    unsafe {
        if !iid.is_null()
            && !out.is_null()
            && same_guid(&*iid, &ITfContextOwnerCompositionSink::IID)
        {
            *out = new_object(Owner(Rc::clone(&object_data::<Store>(this).0)));
            return S_OK;
        }
        object_query_interface::<Store>(this, iid, out)
    }
}

unsafe extern "system" fn composition_starts(
    this: *mut c_void,
    _composition: *mut c_void,
    ok: *mut BOOL,
) -> HRESULT {
    if ok.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; `ok` was checked.
    unsafe {
        let text = &object_data::<Owner>(this).0;
        let refused = text.refuse_compositions.get();
        if refused {
            text.compositions_refused
                .set(text.compositions_refused.get() + 1);
        }
        *ok = BOOL::from(!refused);
    }
    S_OK
}

unsafe extern "system" fn composition_changes(
    _this: *mut c_void,
    _composition: *mut c_void,
    _range: *mut c_void,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn composition_ends(
    _this: *mut c_void,
    _composition: *mut c_void,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn advise_sink(
    this: *mut c_void,
    _iid: *const GUID,
    sink: *mut c_void,
    _mask: u32,
) -> HRESULT {
    // SAFETY: COM's contract: `sink` is null or a live object, which is
    // asked for the interface itself.
    unsafe {
        let Some(unknown) = IUnknown::from_borrowed(sink) else {
            return E_INVALIDARG;
        };
        match unknown.cast::<ITextStoreACPSink>() {
            Ok(sink) => {
                *text_of(this).sink.borrow_mut() = Some(sink);
                S_OK
            }
            Err(hr) => hr,
        }
    }
}

unsafe extern "system" fn unadvise_sink(this: *mut c_void, _sink: *mut c_void) -> HRESULT {
    // SAFETY: COM's contract. The sink is released after the borrow ended.
    let sink = unsafe { text_of(this) }.sink.borrow_mut().take();
    drop(sink);
    S_OK
}

unsafe extern "system" fn request_lock(
    this: *mut c_void,
    flags: u32,
    session: *mut HRESULT,
) -> HRESULT {
    if session.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; `session` was checked.
    unsafe {
        let text = text_of(this);
        if text.refuse_edits.get() {
            text.edits_refused.set(text.edits_refused.get() + 1);
            *session = E_FAIL;
            return S_OK;
        }
        if text.lock.get() != 0 {
            if flags & TS_LF_SYNC != 0 {
                *session = TS_E_SYNCHRONOUS;
                return S_OK;
            }
            if text.may_write() || flags & TS_LF_READWRITE != TS_LF_READWRITE {
                return E_FAIL;
            }
            text.write_wanted.set(true);
            *session = TS_S_ASYNC;
            return S_OK;
        }
        *session = text.grant(flags & TS_LF_READWRITE);
        while text.write_wanted.replace(false) {
            text.grant(TS_LF_READWRITE);
        }
    }
    S_OK
}

unsafe extern "system" fn get_status(_this: *mut c_void, status: *mut TS_STATUS) -> HRESULT {
    if status.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked.
    unsafe {
        *status = TS_STATUS {
            dwDynamicFlags: 0,
            dwStaticFlags: TS_SS_NOHIDDENTEXT,
        };
    }
    S_OK
}

unsafe extern "system" fn query_insert(
    this: *mut c_void,
    start: i32,
    end: i32,
    _units: u32,
    result_start: *mut i32,
    result_end: *mut i32,
) -> HRESULT {
    if result_start.is_null() || result_end.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; the pointers were checked.
    unsafe {
        if text_of(this).part(start, end).is_none() {
            return TS_E_INVALIDPOS;
        }
        *result_start = start;
        *result_end = end;
    }
    S_OK
}

unsafe extern "system" fn get_selection(
    this: *mut c_void,
    index: u32,
    count: u32,
    selection: *mut TS_SELECTION_ACP,
    fetched: *mut u32,
) -> HRESULT {
    if selection.is_null() || fetched.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; the pointers were checked, and there is room
    // for one selection if `count` says so.
    unsafe {
        *fetched = 0;
        let text = text_of(this);
        if !text.may_read() {
            return TS_E_NOLOCK;
        }
        if count == 0 || (index != 0 && index != TS_DEFAULT_SELECTION) {
            return TS_E_NOSELECTION;
        }
        let (start, end) = text.selection.get();
        *selection = TS_SELECTION_ACP {
            acpStart: start as i32,
            acpEnd: end as i32,
            style: TS_SELECTIONSTYLE {
                ase: TS_AE_END,
                fInterimChar: 0,
            },
        };
        *fetched = 1;
    }
    S_OK
}

unsafe extern "system" fn set_selection(
    this: *mut c_void,
    count: u32,
    selection: *const TS_SELECTION_ACP,
) -> HRESULT {
    if selection.is_null() || count == 0 {
        return E_INVALIDARG;
    }
    // SAFETY: COM's contract; there is at least one selection.
    unsafe {
        let text = text_of(this);
        if !text.may_write() {
            return TS_E_NOLOCK;
        }
        let Some(part) = text.part((*selection).acpStart, (*selection).acpEnd) else {
            return TS_E_INVALIDPOS;
        };
        text.selection.set(part);
    }
    S_OK
}

unsafe extern "system" fn get_text(
    this: *mut c_void,
    start: i32,
    end: i32,
    plain: *mut u16,
    room: u32,
    got: *mut u32,
    runs: *mut TS_RUNINFO,
    run_room: u32,
    runs_got: *mut u32,
    next: *mut i32,
) -> HRESULT {
    if got.is_null() || runs_got.is_null() || next.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract: the buffers are valid for the lengths passed
    // with them; the out-pointers were checked.
    unsafe {
        *got = 0;
        *runs_got = 0;
        let text = text_of(this);
        if !text.may_read() {
            return TS_E_NOLOCK;
        }
        let Some((from, to)) = text.part(start, end) else {
            return TS_E_INVALIDPOS;
        };
        // Without a buffer only the runs are asked for.
        let mut len = to - from;
        if room > 0 && !plain.is_null() {
            len = len.min(room as usize);
            let units = text.units.borrow();
            core::ptr::copy_nonoverlapping(units[from..].as_ptr(), plain, len);
            *got = len as u32;
        }
        if run_room > 0 && !runs.is_null() && len > 0 {
            *runs = TS_RUNINFO {
                uCount: len as u32,
                r#type: TS_RT_PLAIN,
            };
            *runs_got = 1;
        }
        *next = (from + len) as i32;
    }
    S_OK
}

/// A slice of the characters the framework passes.
///
/// # Safety
/// `units` must be valid for `count` units, or `count` 0.
unsafe fn passed<'a>(units: *const u16, count: u32) -> &'a [u16] {
    if units.is_null() || count == 0 {
        return &[];
    }
    // SAFETY: the caller's promise.
    unsafe { core::slice::from_raw_parts(units, count as usize) }
}

unsafe extern "system" fn set_text(
    this: *mut c_void,
    _flags: u32,
    start: i32,
    end: i32,
    units: *const u16,
    count: u32,
    change: *mut TS_TEXTCHANGE,
) -> HRESULT {
    if change.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; `change` was checked.
    unsafe {
        let text = text_of(this);
        if !text.may_write() {
            return TS_E_NOLOCK;
        }
        let Some((start, end)) = text.part(start, end) else {
            return TS_E_INVALIDPOS;
        };
        *change = text.replace(start, end, passed(units, count));
    }
    S_OK
}

unsafe extern "system" fn insert_text_at_selection(
    this: *mut c_void,
    flags: u32,
    units: *const u16,
    count: u32,
    result_start: *mut i32,
    result_end: *mut i32,
    change: *mut TS_TEXTCHANGE,
) -> HRESULT {
    // SAFETY: COM's contract; what may be null is checked.
    unsafe {
        let text = text_of(this);
        let (start, end) = text.selection.get();
        let (mut from, mut to) = (start as i32, end as i32);
        if flags & TS_IAS_QUERYONLY != 0 {
            if !text.may_read() {
                return TS_E_NOLOCK;
            }
        } else {
            if !text.may_write() {
                return TS_E_NOLOCK;
            }
            let made = text.replace(start, end, passed(units, count));
            (from, to) = (made.acpStart, made.acpNewEnd);
            if !change.is_null() {
                *change = made;
            }
        }
        if flags & TS_IAS_NOQUERY == 0 && !result_start.is_null() && !result_end.is_null() {
            *result_start = from;
            *result_end = to;
        }
    }
    S_OK
}

unsafe extern "system" fn get_formatted_text(
    _this: *mut c_void,
    _start: i32,
    _end: i32,
    _object: *mut *mut c_void,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn get_embedded(
    _this: *mut c_void,
    _position: i32,
    _service: *const GUID,
    _iid: *const GUID,
    _object: *mut *mut c_void,
) -> HRESULT {
    TS_E_NOOBJECT
}

unsafe extern "system" fn query_insert_embedded(
    _this: *mut c_void,
    _service: *const GUID,
    _format: *const FORMATETC,
    insertable: *mut BOOL,
) -> HRESULT {
    if insertable.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked.
    unsafe { *insertable = 0 };
    S_OK
}

unsafe extern "system" fn insert_embedded(
    _this: *mut c_void,
    _flags: u32,
    _start: i32,
    _end: i32,
    _object: *mut c_void,
    _change: *mut TS_TEXTCHANGE,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn insert_embedded_at_selection(
    _this: *mut c_void,
    _flags: u32,
    _object: *mut c_void,
    _start: *mut i32,
    _end: *mut i32,
    _change: *mut TS_TEXTCHANGE,
) -> HRESULT {
    E_NOTIMPL
}

// The field has no attributes (an input scope would be one): asked about
// any, it has none to tell.

unsafe extern "system" fn request_supported_attrs(
    _this: *mut c_void,
    _flags: u32,
    _count: u32,
    _wanted: *const GUID,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn request_attrs(
    _this: *mut c_void,
    _position: i32,
    _count: u32,
    _wanted: *const GUID,
    _flags: u32,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn find_next_attr_transition(
    _this: *mut c_void,
    start: i32,
    _halt: i32,
    _count: u32,
    _wanted: *const GUID,
    _flags: u32,
    next: *mut i32,
    found: *mut BOOL,
    offset: *mut i32,
) -> HRESULT {
    if next.is_null() || found.is_null() || offset.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked.
    unsafe {
        *next = start;
        *found = 0;
        *offset = 0;
    }
    S_OK
}

unsafe extern "system" fn retrieve_requested_attrs(
    _this: *mut c_void,
    _count: u32,
    _values: *mut TS_ATTRVAL,
    fetched: *mut u32,
) -> HRESULT {
    if fetched.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked.
    unsafe { *fetched = 0 };
    S_OK
}

unsafe extern "system" fn get_end(this: *mut c_void, end: *mut i32) -> HRESULT {
    if end.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; `end` was checked.
    unsafe {
        let text = text_of(this);
        if !text.may_read() {
            return TS_E_NOLOCK;
        }
        *end = text.units.borrow().len() as i32;
    }
    S_OK
}

unsafe extern "system" fn get_active_view(_this: *mut c_void, view: *mut u32) -> HRESULT {
    if view.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked.
    unsafe { *view = VIEW };
    S_OK
}

unsafe extern "system" fn get_position_from_point(
    _this: *mut c_void,
    _view: u32,
    _point: *const POINT,
    _flags: u32,
    _position: *mut i32,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn get_text_extent(
    this: *mut c_void,
    _view: u32,
    start: i32,
    end: i32,
    rectangle: *mut RECT,
    clipped: *mut BOOL,
) -> HRESULT {
    if rectangle.is_null() || clipped.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; the pointers were checked.
    unsafe {
        let text = text_of(this);
        if !text.may_read() {
            return TS_E_NOLOCK;
        }
        let Some((start, end)) = text.part(start, end) else {
            return TS_E_INVALIDPOS;
        };
        *rectangle = text.rectangle(start as i32, end as i32);
        *clipped = 0;
    }
    S_OK
}

unsafe extern "system" fn get_screen_extent(
    this: *mut c_void,
    _view: u32,
    rectangle: *mut RECT,
) -> HRESULT {
    if rectangle.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; `rectangle` was checked, the others are ours.
    unsafe {
        let window = text_of(this).window.get();
        let mut inside = RECT::default();
        let mut corner = POINT::default();
        if GetClientRect(window, &mut inside) == 0 || ClientToScreen(window, &mut corner) == 0 {
            return E_FAIL;
        }
        *rectangle = RECT {
            left: corner.x,
            top: corner.y,
            right: corner.x + inside.right,
            bottom: corner.y + inside.bottom,
        };
    }
    S_OK
}

unsafe extern "system" fn get_window(this: *mut c_void, _view: u32, window: *mut HWND) -> HRESULT {
    if window.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract; `window` was checked.
    unsafe { *window = text_of(this).window.get() };
    S_OK
}
