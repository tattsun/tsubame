//! What UI Automation, the interface Narrator and other screen readers use,
//! reads of the candidate window: the probe's own client of it.
//!
//! The native client (`IUIAutomation` of UIAutomationCore.dll), as screen
//! readers use it and as the settings program's checker does
//! (crates/tsubame-settings/src/bin/check/uia.rs, which this follows). The
//! candidate window belongs to the probe's own thread, so every call here
//! runs in a thread of its own that joins the multithreaded apartment while
//! the probe's thread handles its messages ([`pumping`]): that is how UI
//! Automation reaches the window's provider. Events are watched by a
//! handler registered on the desktop for the whole tree ([`Watcher`]), as a
//! screen reader's are; so are notifications, the sentences an element
//! asks a screen reader to read out (`Watcher::notices`, through
//! `IUIAutomation5`).
//!
//! The interfaces are declared by hand, and `scripts/check-com-vtables.py`
//! compares them with Microsoft's `windows` crate in CI.

#![allow(non_snake_case)]

use core::ffi::c_void;
use core::mem::ManuallyDrop;
use core::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, SysFreeString, SysStringLen};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Variant::{VARIANT, VT_BOOL, VT_BSTR, VT_I4, VariantClear};
use windows_sys::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, NotificationKind, NotificationProcessing, TreeScope,
    TreeScope_Children, TreeScope_Subtree, UIA_CONTROLTYPE_ID, UIA_EVENT_ID,
    UIA_HelpTextPropertyId, UIA_InvokePatternId, UIA_MenuClosedEventId, UIA_MenuOpenedEventId,
    UIA_PATTERN_ID, UIA_PROPERTY_ID, UIA_PositionInSetPropertyId,
    UIA_SelectionItem_ElementSelectedEventId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_SizeOfSetPropertyId,
};
use windows_sys::core::{BOOL, BSTR, GUID, HRESULT};

/// An element, as UI Automation reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    /// The control type (`UIA_ListControlTypeId`, ...).
    pub kind: i32,
    pub automation_id: String,
    pub name: String,
    /// `SelectionItemIsSelected`.
    pub selected: bool,
    /// `PositionInSet` and `SizeOfSet`, 0 where there are none.
    pub position: i32,
    pub size: i32,
}

/// A list and its entries.
#[derive(Debug, Clone, Default)]
pub struct List {
    pub list: Element,
    pub entries: Vec<Element>,
}

/// What a [`Watcher`] saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// `opened`, `closed` or `selected`.
    pub kind: &'static str,
    /// The element the event is about.
    pub element: Element,
}

/// A notification a [`Watcher::notices`] heard: what a screen reader is
/// asked to read out, and the name of the kind of notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub activity: String,
}

/// Runs `body` with UI Automation, in a thread of its own in the
/// multithreaded apartment, calling `pump` on this thread until it is done.
pub fn pumping<T: Send + 'static>(
    pump: &dyn Fn(),
    body: impl FnOnce(&IUIAutomation) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let thread = std::thread::spawn(move || in_apartment(body));
    while !thread.is_finished() {
        pump();
    }
    thread
        .join()
        .map_err(|_| "the UI Automation thread panicked".to_string())?
}

fn in_apartment<T>(body: impl FnOnce(&IUIAutomation) -> Result<T, String>) -> Result<T, String> {
    in_apartment_of(&CUIAutomation, "CUIAutomation", body)
}

fn in_apartment_of<A: Interface, T>(
    class: &GUID,
    what: &str,
    body: impl FnOnce(&A) -> Result<T, String>,
) -> Result<T, String> {
    // SAFETY: initialises COM for this thread; undone below.
    let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED as u32) };
    if hr < 0 {
        return Err(format!("CoInitializeEx failed: {hr:#010x}"));
    }
    let result = create(class, what).and_then(|automation| body(&automation));
    // SAFETY: balances the successful CoInitializeEx above; every COM
    // pointer of `body` has been released by now.
    unsafe { CoUninitialize() };
    result
}

/// The element of `window` and its children.
pub fn list(automation: &IUIAutomation, window: HWND) -> Result<List, String> {
    let root = element_of(automation, window)?;
    let mut entries = Vec::new();
    for child in children(automation, &root)? {
        entries.push(describe(&child)?);
    }
    Ok(List {
        list: describe(&root)?,
        entries,
    })
}

/// The help text of the element of `window` (`HelpText`), which a screen
/// reader reads after its name.
pub fn help_text(automation: &IUIAutomation, window: HWND) -> Result<String, String> {
    let root = element_of(automation, window)?;
    Ok(match property(&root, UIA_HelpTextPropertyId)? {
        Value::Text(text) => text,
        _ => String::new(),
    })
}

/// Invokes child `index` of the element of `window`.
pub fn invoke(automation: &IUIAutomation, window: HWND, index: usize) -> Result<(), String> {
    let root = element_of(automation, window)?;
    let child = children(automation, &root)?
        .into_iter()
        .nth(index)
        .ok_or_else(|| format!("no child {index}"))?;
    let mut raw = null_mut();
    // SAFETY: a live element; the identifier and the out-pointer are
    // valid for the call.
    check(
        unsafe {
            child.GetCurrentPatternAs(
                UIA_InvokePatternId,
                &IUIAutomationInvokePattern::IID,
                &mut raw,
            )
        },
        "GetCurrentPatternAs(Invoke)",
    )?;
    // SAFETY: on success, the pattern with a reference for us, or null.
    let pattern = unsafe { IUIAutomationInvokePattern::from_raw(raw) }
        .ok_or("the entry has no Invoke pattern")?;
    // SAFETY: a live pattern.
    check(unsafe { pattern.Invoke() }, "Invoke")
}

fn element_of(automation: &IUIAutomation, window: HWND) -> Result<IUIAutomationElement, String> {
    let mut raw = null_mut();
    // SAFETY: a live interface; the out-pointer is valid.
    check(
        unsafe { automation.ElementFromHandle(window, &mut raw) },
        "ElementFromHandle",
    )?;
    // SAFETY: on success, an element with a reference for us.
    unsafe { IUIAutomationElement::from_raw(raw) }.ok_or_else(|| "no element for the window".into())
}

fn children(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
) -> Result<Vec<IUIAutomationElement>, String> {
    let mut raw = null_mut();
    // SAFETY: as in `element_of`.
    check(
        unsafe { automation.CreateTrueCondition(&mut raw) },
        "CreateTrueCondition",
    )?;
    // SAFETY: as in `element_of`.
    let all = unsafe { IUIAutomationCondition::from_raw(raw) }.ok_or("no condition")?;
    let mut raw = null_mut();
    // SAFETY: as in `element_of`; the condition is alive for the call.
    check(
        unsafe { element.FindAll(TreeScope_Children, all.as_raw(), &mut raw) },
        "FindAll",
    )?;
    // SAFETY: as in `element_of`.
    let found = unsafe { IUIAutomationElementArray::from_raw(raw) }.ok_or("no array")?;
    let mut length = 0;
    // SAFETY: as in `element_of`.
    check(unsafe { found.Length(&mut length) }, "Length")?;
    let mut elements = Vec::new();
    for index in 0..length {
        let mut raw = null_mut();
        // SAFETY: as in `element_of`, for an index below the length.
        check(unsafe { found.GetElement(index, &mut raw) }, "GetElement")?;
        // SAFETY: as in `element_of`.
        elements.push(unsafe { IUIAutomationElement::from_raw(raw) }.ok_or("no element")?);
    }
    Ok(elements)
}

fn describe(element: &IUIAutomationElement) -> Result<Element, String> {
    let mut kind: UIA_CONTROLTYPE_ID = 0;
    // SAFETY: a live element; the out-pointer is valid.
    check(
        unsafe { element.CurrentControlType(&mut kind) },
        "CurrentControlType",
    )?;
    Ok(Element {
        kind,
        // SAFETY: as above.
        automation_id: text(
            |out| unsafe { element.CurrentAutomationId(out) },
            "CurrentAutomationId",
        )?,
        // SAFETY: as above.
        name: text(|out| unsafe { element.CurrentName(out) }, "CurrentName")?,
        selected: property(element, UIA_SelectionItemIsSelectedPropertyId)? == Value::Bool(true),
        position: property(element, UIA_PositionInSetPropertyId)?.int(),
        size: property(element, UIA_SizeOfSetPropertyId)?.int(),
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Value {
    Other,
    Bool(bool),
    Int(i32),
    Text(String),
}

impl Value {
    fn int(&self) -> i32 {
        match self {
            Value::Int(value) => *value,
            _ => 0,
        }
    }
}

fn property(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Result<Value, String> {
    let mut variant = VARIANT::default();
    // SAFETY: a live element; the VARIANT is valid for writes.
    check(
        unsafe { element.GetCurrentPropertyValue(id, &mut variant) },
        "GetCurrentPropertyValue",
    )?;
    // SAFETY: the discriminant says which member is valid; the VARIANT is
    // ours to clear, once.
    unsafe {
        let inner = &variant.Anonymous.Anonymous;
        let value = match inner.vt {
            VT_BOOL => Value::Bool(inner.Anonymous.boolVal != 0),
            VT_I4 => Value::Int(inner.Anonymous.lVal),
            VT_BSTR => {
                let text = inner.Anonymous.bstrVal;
                Value::Text(if text.is_null() {
                    String::new()
                } else {
                    String::from_utf16_lossy(core::slice::from_raw_parts(
                        text,
                        SysStringLen(text) as usize,
                    ))
                })
            }
            _ => Value::Other,
        };
        VariantClear(&mut variant);
        Ok(value)
    }
}

/// A string property: the BSTR is copied and freed.
fn text(get: impl FnOnce(*mut BSTR) -> HRESULT, what: &str) -> Result<String, String> {
    let mut value: BSTR = core::ptr::null();
    check(get(&mut value), what)?;
    if value.is_null() {
        return Ok(String::new());
    }
    // SAFETY: a BSTR the callee allocated: its length precedes it, and it
    // is ours to free, once.
    unsafe {
        let units = core::slice::from_raw_parts(value, SysStringLen(value) as usize);
        let text = String::from_utf16_lossy(units);
        SysFreeString(value);
        Ok(text)
    }
}

// -- Events ---------------------------------------------------------------------

/// The events of input methods' lists (opened, closed, selected), or the
/// notifications of any element, as a screen reader registers for them: on
/// the desktop, for every element.
#[derive(Debug)]
pub struct Watcher<T = Event> {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<T>>>,
    thread: Option<JoinHandle<Result<(), String>>>,
}

const WATCHED: [(UIA_EVENT_ID, &str); 3] = [
    (UIA_MenuOpenedEventId, "opened"),
    (UIA_MenuClosedEventId, "closed"),
    (UIA_SelectionItem_ElementSelectedEventId, "selected"),
];

impl Watcher<Event> {
    /// Registers, calling `pump` until it has.
    pub fn start(pump: &dyn Fn()) -> Result<Watcher, String> {
        Watcher::listen(pump, |seen, stop, ready| {
            in_apartment(|automation| {
                let result = watch(automation, &seen, &stop, &ready);
                // Nothing more comes once this returns.
                // SAFETY: a live interface.
                unsafe { automation.RemoveAllEventHandlers() };
                result
            })
        })
    }
}

impl Watcher<Notice> {
    /// Registers for every element's notifications, calling `pump` until
    /// it has.
    pub fn notices(pump: &dyn Fn()) -> Result<Watcher<Notice>, String> {
        Watcher::listen(pump, |seen, stop, ready| {
            in_apartment_of(
                &CUIAutomation8,
                "CUIAutomation8",
                |automation: &IUIAutomation5| {
                    let result = listen(automation, &seen, &stop, &ready);
                    // SAFETY: a live interface.
                    unsafe { automation.RemoveAllEventHandlers() };
                    result
                },
            )
        })
    }
}

impl<T: Clone + Send + 'static> Watcher<T> {
    /// Runs `register` on a thread of its own, which says when it has
    /// registered (1 in `ready`) and then waits for `stop`.
    fn listen(
        pump: &dyn Fn(),
        register: impl FnOnce(Arc<Mutex<Vec<T>>>, Arc<AtomicBool>, Arc<AtomicU32>) -> Result<(), String>
        + Send
        + 'static,
    ) -> Result<Watcher<T>, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let ready = Arc::new(AtomicU32::new(0));
        let thread = {
            let (stop, seen, ready) = (stop.clone(), seen.clone(), ready.clone());
            std::thread::spawn(move || {
                let failed = ready.clone();
                register(seen, stop, ready).inspect_err(|_| failed.store(2, Ordering::Release))
            })
        };
        let until = Instant::now() + Duration::from_secs(10);
        while ready.load(Ordering::Acquire) == 0 && !thread.is_finished() && Instant::now() < until
        {
            pump();
        }
        let mut watcher = Watcher {
            stop,
            seen,
            thread: Some(thread),
        };
        if watcher.thread.as_ref().is_some_and(JoinHandle::is_finished)
            || ready.load(Ordering::Acquire) != 1
        {
            return Err(watcher
                .finish(pump)
                .err()
                .unwrap_or_else(|| "the handlers were not registered in time".into()));
        }
        Ok(watcher)
    }

    /// What was seen so far.
    pub fn seen(&self) -> Vec<T> {
        self.seen
            .lock()
            .map(|seen| seen.clone())
            .unwrap_or_default()
    }

    /// Unregisters, calling `pump` until it has.
    pub fn finish(&mut self, pump: &dyn Fn()) -> Result<(), String> {
        self.stop.store(true, Ordering::Release);
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        while !thread.is_finished() {
            pump();
        }
        thread
            .join()
            .map_err(|_| "the UI Automation thread panicked".to_string())?
    }
}

fn watch(
    automation: &IUIAutomation,
    seen: &Arc<Mutex<Vec<Event>>>,
    stop: &AtomicBool,
    ready: &AtomicU32,
) -> Result<(), String> {
    let mut raw = null_mut();
    // SAFETY: a live interface; the out-pointer is valid.
    check(
        unsafe { automation.GetRootElement(&mut raw) },
        "GetRootElement",
    )?;
    // SAFETY: on success, an element with a reference for us.
    let desktop = unsafe { IUIAutomationElement::from_raw(raw) }.ok_or("no desktop")?;
    for (event, kind) in WATCHED {
        let handler = Handler::create(seen.clone(), kind);
        // SAFETY: live interfaces; UI Automation takes a reference to the
        // handler, and the one made here is given up after the call.
        let hr = unsafe {
            let hr = automation.AddAutomationEventHandler(
                event,
                desktop.as_raw(),
                TreeScope_Subtree,
                null_mut(),
                handler.cast(),
            );
            release::<Handler>(handler.cast());
            hr
        };
        check(hr, "AddAutomationEventHandler")?;
    }
    ready.store(1, Ordering::Release);
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn listen(
    automation: &IUIAutomation5,
    seen: &Arc<Mutex<Vec<Notice>>>,
    stop: &AtomicBool,
    ready: &AtomicU32,
) -> Result<(), String> {
    let mut raw = null_mut();
    // SAFETY: a live interface; the out-pointer is valid.
    check(
        unsafe { automation.GetRootElement(&mut raw) },
        "GetRootElement",
    )?;
    // SAFETY: on success, an element with a reference for us.
    let desktop = unsafe { IUIAutomationElement::from_raw(raw) }.ok_or("no desktop")?;
    let listener = Listener::create(seen.clone());
    // SAFETY: live interfaces; UI Automation takes a reference to the
    // listener, and the one made here is given up after the call.
    let hr = unsafe {
        let hr = automation.AddNotificationEventHandler(
            desktop.as_raw(),
            TreeScope_Subtree,
            null_mut(),
            listener.cast(),
        );
        release::<Listener>(listener.cast());
        hr
    };
    check(hr, "AddNotificationEventHandler")?;
    ready.store(1, Ordering::Release);
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// `IUIAutomationEventHandler`, for one kind of event: notes each in
/// `seen`, with what the element says of itself.
#[repr(C)]
struct Handler {
    vtbl: &'static IUIAutomationEventHandlerVtbl,
    references: AtomicU32,
    seen: Arc<Mutex<Vec<Event>>>,
    kind: &'static str,
}

static HANDLER: IUIAutomationEventHandlerVtbl = IUIAutomationEventHandlerVtbl {
    base: IUnknownVtbl {
        QueryInterface: query::<Handler>,
        AddRef: add_ref::<Handler>,
        Release: release::<Handler>,
    },
    HandleAutomationEvent: handle_event,
};

impl Handler {
    /// With one reference, for the caller.
    fn create(seen: Arc<Mutex<Vec<Event>>>, kind: &'static str) -> *mut Handler {
        Box::into_raw(Box::new(Handler {
            vtbl: &HANDLER,
            references: AtomicU32::new(1),
            seen,
            kind,
        }))
    }
}

/// `IUIAutomationNotificationEventHandler`: notes each notification in
/// `seen`.
#[repr(C)]
struct Listener {
    vtbl: &'static IUIAutomationNotificationEventHandlerVtbl,
    references: AtomicU32,
    seen: Arc<Mutex<Vec<Notice>>>,
}

static LISTENER: IUIAutomationNotificationEventHandlerVtbl =
    IUIAutomationNotificationEventHandlerVtbl {
        base: IUnknownVtbl {
            QueryInterface: query::<Listener>,
            AddRef: add_ref::<Listener>,
            Release: release::<Listener>,
        },
        HandleNotificationEvent: handle_notification,
    };

impl Listener {
    /// With one reference, for the caller.
    fn create(seen: Arc<Mutex<Vec<Notice>>>) -> *mut Listener {
        Box::into_raw(Box::new(Listener {
            vtbl: &LISTENER,
            references: AtomicU32::new(1),
            seen,
        }))
    }
}

/// A COM object of this file: the interface it implements besides
/// `IUnknown`, and its count of references.
trait Object {
    const IID: GUID;
    fn references(&self) -> &AtomicU32;
}

impl Object for Handler {
    const IID: GUID = IUIAutomationEventHandler::IID;
    fn references(&self) -> &AtomicU32 {
        &self.references
    }
}

impl Object for Listener {
    const IID: GUID = IUIAutomationNotificationEventHandler::IID;
    fn references(&self) -> &AtomicU32 {
        &self.references
    }
}

const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

fn same(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

unsafe extern "system" fn query<O: Object>(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as HRESULT;
    const E_POINTER: HRESULT = 0x8000_4003_u32 as HRESULT;
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract: `iid` points to an identifier, `out` is
    // valid for writes, `this` is a live handler.
    unsafe {
        if same(&*iid, &IID_IUNKNOWN) || same(&*iid, &O::IID) {
            add_ref::<O>(this);
            *out = this;
            0
        } else {
            *out = null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn add_ref<O: Object>(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    let object = unsafe { &*this.cast::<O>() };
    object.references().fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release<O: Object>(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    let object = unsafe { &*this.cast::<O>() };
    let remaining = object.references().fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 {
        // SAFETY: the last reference is gone; made by `Box::into_raw` in
        // the object's `create`.
        drop(unsafe { Box::from_raw(this.cast::<O>()) });
    }
    remaining
}

unsafe extern "system" fn handle_event(
    this: *mut c_void,
    sender: *mut c_void,
    _event: UIA_EVENT_ID,
) -> HRESULT {
    // SAFETY: COM's contract for `this`; `sender` is an element the caller
    // keeps a reference to for the call, borrowed here (never released).
    let (handler, sender) = unsafe {
        (
            &*this.cast::<Handler>(),
            NonNull::new(sender).map(|sender| ManuallyDrop::new(IUIAutomationElement(sender))),
        )
    };
    let element = sender
        .as_deref()
        .and_then(|sender| describe(sender).ok())
        .unwrap_or_default();
    if let Ok(mut seen) = handler.seen.lock() {
        seen.push(Event {
            kind: handler.kind,
            element,
        });
    }
    0
}

unsafe extern "system" fn handle_notification(
    this: *mut c_void,
    _sender: *mut c_void,
    _kind: NotificationKind,
    _processing: NotificationProcessing,
    display: BSTR,
    activity: BSTR,
) -> HRESULT {
    // SAFETY: COM's contract for `this`; the strings are the caller's,
    // valid for the call (or null), and only read.
    let (listener, text, activity) = unsafe {
        (
            &*this.cast::<Listener>(),
            borrowed(display),
            borrowed(activity),
        )
    };
    if let Ok(mut seen) = listener.seen.lock() {
        seen.push(Notice { text, activity });
    }
    0
}

/// A copy of a BSTR someone else owns.
///
/// # Safety
/// `text` must be null or a live BSTR.
unsafe fn borrowed(text: BSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller's; a BSTR's length precedes it.
    unsafe {
        String::from_utf16_lossy(core::slice::from_raw_parts(
            text,
            SysStringLen(text) as usize,
        ))
    }
}

fn check(hr: HRESULT, what: &str) -> Result<(), String> {
    if hr < 0 {
        Err(format!("{what} failed: {hr:#010x}"))
    } else {
        Ok(())
    }
}

fn create<T: Interface>(clsid: &GUID, what: &str) -> Result<T, String> {
    let mut out = null_mut();
    // SAFETY: the pointers are valid for the call; on success `out` is an
    // interface pointer of the requested type with a reference for us.
    unsafe {
        check(
            CoCreateInstance(clsid, null_mut(), CLSCTX_INPROC_SERVER, &T::IID, &mut out),
            what,
        )?;
        T::from_raw(out).ok_or_else(|| format!("{what}: no interface"))
    }
}

/// The control types the checks expect.
pub const LIST: i32 = windows_sys::Win32::UI::Accessibility::UIA_ListControlTypeId;
pub const LIST_ITEM: i32 = windows_sys::Win32::UI::Accessibility::UIA_ListItemControlTypeId;

// -- COM, as much as is used here ---------------------------------------------

#[repr(C)]
pub struct IUnknownVtbl {
    pub QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    pub AddRef: unsafe extern "system" fn(*mut c_void) -> u32,
    pub Release: unsafe extern "system" fn(*mut c_void) -> u32,
}

pub trait Interface: Sized {
    const IID: GUID;

    /// Takes over one reference. `None` for a null pointer.
    ///
    /// # Safety
    /// `raw` must be null or a pointer to this interface of a live COM
    /// object, and the caller must own a reference that it gives up.
    unsafe fn from_raw(raw: *mut c_void) -> Option<Self>;

    fn as_raw(&self) -> *mut c_void;
}

/// Declares a COM interface: its vtable (methods in order after the three
/// of `IUnknown`) and an owning pointer with a wrapper per declared method.
/// `skip Name;` reserves the slot of a method that is not called. The same
/// form as in crates/tsubame-tsf/src/com.rs, which the comparison script
/// reads.
macro_rules! interface {
    ($name:ident, $vtbl:ident, $iid:literal; $($body:tt)*) => {
        interface!(@munch $name, $vtbl, $iid, [] [] $($body)*);
    };
    (@munch $name:ident, $vtbl:ident, $iid:literal, [$($fields:tt)*] [$($methods:tt)*]
        fn $method:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty; $($rest:tt)*) => {
        interface!(@munch $name, $vtbl, $iid,
            [$($fields)*
                pub $method: unsafe extern "system" fn(this: *mut c_void $(, $arg: $ty)*) -> $ret,]
            [$($methods)*
                /// # Safety
                /// The arguments must be valid for the method.
                #[allow(dead_code)]
                #[inline]
                pub unsafe fn $method(&self $(, $arg: $ty)*) -> $ret {
                    // SAFETY: `self` holds a reference to a live object
                    // whose vtable has the layout declared here; the
                    // arguments are the caller's responsibility.
                    unsafe { ((*self.vtbl()).$method)(self.0.as_ptr() $(, $arg)*) }
                }
            ]
            $($rest)*);
    };
    (@munch $name:ident, $vtbl:ident, $iid:literal, [$($fields:tt)*] [$($methods:tt)*]
        skip $method:ident; $($rest:tt)*) => {
        interface!(@munch $name, $vtbl, $iid,
            [$($fields)* pub $method: usize,] [$($methods)*] $($rest)*);
    };
    (@munch $name:ident, $vtbl:ident, $iid:literal, [$($fields:tt)*] [$($methods:tt)*]) => {
        #[repr(C)]
        #[allow(dead_code)]
        pub struct $vtbl {
            pub base: IUnknownVtbl,
            $($fields)*
        }

        #[repr(transparent)]
        pub struct $name(NonNull<c_void>);

        impl $name {
            #[allow(dead_code)]
            #[inline]
            fn vtbl(&self) -> *const $vtbl {
                // SAFETY: a COM interface pointer points to a pointer to
                // its vtable.
                unsafe { *(self.0.as_ptr() as *const *const $vtbl) }
            }

            $($methods)*
        }

        impl Interface for $name {
            const IID: GUID = GUID::from_u128($iid);

            unsafe fn from_raw(raw: *mut c_void) -> Option<Self> {
                NonNull::new(raw).map($name)
            }

            fn as_raw(&self) -> *mut c_void {
                self.0.as_ptr()
            }
        }

        impl Drop for $name {
            fn drop(&mut self) {
                // SAFETY: `self` owns one reference to a live object and
                // gives it up here, exactly once.
                unsafe {
                    let vtbl = *(self.0.as_ptr() as *const *const IUnknownVtbl);
                    ((*vtbl).Release)(self.0.as_ptr());
                }
            }
        }
    };
}

// -- The interfaces -----------------------------------------------------------

interface!(IUIAutomation, IUIAutomationVtbl, 0x30cbe57d_d9d0_452a_ab13_7ac5ac4825ee;
    skip CompareElements;
    skip CompareRuntimeIds;
    fn GetRootElement(root: *mut *mut c_void) -> HRESULT;
    fn ElementFromHandle(hwnd: HWND, element: *mut *mut c_void) -> HRESULT;
    skip ElementFromPoint;
    skip GetFocusedElement;
    skip GetRootElementBuildCache;
    skip ElementFromHandleBuildCache;
    skip ElementFromPointBuildCache;
    skip GetFocusedElementBuildCache;
    skip CreateTreeWalker;
    skip ControlViewWalker;
    skip ContentViewWalker;
    skip RawViewWalker;
    skip RawViewCondition;
    skip ControlViewCondition;
    skip ContentViewCondition;
    skip CreateCacheRequest;
    fn CreateTrueCondition(newcondition: *mut *mut c_void) -> HRESULT;
    skip CreateFalseCondition;
    skip CreatePropertyCondition;
    skip CreatePropertyConditionEx;
    skip CreateAndCondition;
    skip CreateAndConditionFromArray;
    skip CreateAndConditionFromNativeArray;
    skip CreateOrCondition;
    skip CreateOrConditionFromArray;
    skip CreateOrConditionFromNativeArray;
    skip CreateNotCondition;
    fn AddAutomationEventHandler(eventid: UIA_EVENT_ID, element: *mut c_void, scope: TreeScope, cacherequest: *mut c_void, handler: *mut c_void) -> HRESULT;
    skip RemoveAutomationEventHandler;
    skip AddPropertyChangedEventHandlerNativeArray;
    skip AddPropertyChangedEventHandler;
    skip RemovePropertyChangedEventHandler;
    skip AddStructureChangedEventHandler;
    skip RemoveStructureChangedEventHandler;
    skip AddFocusChangedEventHandler;
    skip RemoveFocusChangedEventHandler;
    fn RemoveAllEventHandlers() -> HRESULT;
    skip IntNativeArrayToSafeArray;
    skip IntSafeArrayToNativeArray;
    skip RectToVariant;
    skip VariantToRect;
    skip SafeArrayToRectNativeArray;
    skip CreateProxyFactoryEntry;
    skip ProxyFactoryMapping;
    skip GetPropertyProgrammaticName;
    skip GetPatternProgrammaticName;
    skip PollForPotentialSupportedPatterns;
    skip PollForPotentialSupportedProperties;
    skip CheckNotSupported;
    skip ReservedNotSupportedValue;
    skip ReservedMixedAttributeValue;
    skip ElementFromIAccessible;
    skip ElementFromIAccessibleBuildCache;
);

interface!(IUIAutomationElement, IUIAutomationElementVtbl, 0xd22108aa_8ac5_49a5_837b_37bbb3d7591e;
    skip SetFocus;
    skip GetRuntimeId;
    skip FindFirst;
    fn FindAll(scope: TreeScope, condition: *mut c_void, found: *mut *mut c_void) -> HRESULT;
    skip FindFirstBuildCache;
    skip FindAllBuildCache;
    skip BuildUpdatedCache;
    fn GetCurrentPropertyValue(propertyid: UIA_PROPERTY_ID, retval: *mut VARIANT) -> HRESULT;
    skip GetCurrentPropertyValueEx;
    skip GetCachedPropertyValue;
    skip GetCachedPropertyValueEx;
    fn GetCurrentPatternAs(patternid: UIA_PATTERN_ID, riid: *const GUID, patternobject: *mut *mut c_void) -> HRESULT;
    skip GetCachedPatternAs;
    skip GetCurrentPattern;
    skip GetCachedPattern;
    skip GetCachedParent;
    skip GetCachedChildren;
    skip CurrentProcessId;
    fn CurrentControlType(retval: *mut UIA_CONTROLTYPE_ID) -> HRESULT;
    skip CurrentLocalizedControlType;
    fn CurrentName(retval: *mut BSTR) -> HRESULT;
    skip CurrentAcceleratorKey;
    skip CurrentAccessKey;
    skip CurrentHasKeyboardFocus;
    fn CurrentIsKeyboardFocusable(retval: *mut BOOL) -> HRESULT;
    fn CurrentIsEnabled(retval: *mut BOOL) -> HRESULT;
    fn CurrentAutomationId(retval: *mut BSTR) -> HRESULT;
    fn CurrentClassName(retval: *mut BSTR) -> HRESULT;
    skip CurrentHelpText;
    skip CurrentCulture;
    skip CurrentIsControlElement;
    skip CurrentIsContentElement;
    skip CurrentIsPassword;
    fn CurrentNativeWindowHandle(retval: *mut HWND) -> HRESULT;
    skip CurrentItemType;
    skip CurrentIsOffscreen;
    skip CurrentOrientation;
    skip CurrentFrameworkId;
    skip CurrentIsRequiredForForm;
    skip CurrentItemStatus;
    skip CurrentBoundingRectangle;
    skip CurrentLabeledBy;
    skip CurrentAriaRole;
    skip CurrentAriaProperties;
    skip CurrentIsDataValidForForm;
    skip CurrentControllerFor;
    skip CurrentDescribedBy;
    skip CurrentFlowsTo;
    skip CurrentProviderDescription;
    skip CachedProcessId;
    skip CachedControlType;
    skip CachedLocalizedControlType;
    skip CachedName;
    skip CachedAcceleratorKey;
    skip CachedAccessKey;
    skip CachedHasKeyboardFocus;
    skip CachedIsKeyboardFocusable;
    skip CachedIsEnabled;
    skip CachedAutomationId;
    skip CachedClassName;
    skip CachedHelpText;
    skip CachedCulture;
    skip CachedIsControlElement;
    skip CachedIsContentElement;
    skip CachedIsPassword;
    skip CachedNativeWindowHandle;
    skip CachedItemType;
    skip CachedIsOffscreen;
    skip CachedOrientation;
    skip CachedFrameworkId;
    skip CachedIsRequiredForForm;
    skip CachedItemStatus;
    skip CachedBoundingRectangle;
    skip CachedLabeledBy;
    skip CachedAriaRole;
    skip CachedAriaProperties;
    skip CachedIsDataValidForForm;
    skip CachedControllerFor;
    skip CachedDescribedBy;
    skip CachedFlowsTo;
    skip CachedProviderDescription;
    skip GetClickablePoint;
);

interface!(IUIAutomationElementArray, IUIAutomationElementArrayVtbl, 0x14314595_b4bc_4055_95f2_58f2e42c9855;
    fn Length(length: *mut i32) -> HRESULT;
    fn GetElement(index: i32, element: *mut *mut c_void) -> HRESULT;
);

interface!(IUIAutomationCondition, IUIAutomationConditionVtbl, 0x352ffba8_0973_437c_a61f_f64cafd81df9;
);

interface!(IUIAutomationInvokePattern, IUIAutomationInvokePatternVtbl, 0xfb377fbe_8ea6_46d5_9c73_6499642d3059;
    fn Invoke() -> HRESULT;
);

interface!(IUIAutomationEventHandler, IUIAutomationEventHandlerVtbl, 0x146c3c17_f12e_4e22_8c27_f894b9b79c69;
    fn HandleAutomationEvent(sender: *mut c_void, eventid: UIA_EVENT_ID) -> HRESULT;
);

// IUIAutomation and the interfaces after it, up to the one that registers
// for notifications (Windows 10 1709): their methods in one vtable, as each
// extends the one before (IUIAutomation's, then from AutoSetFocus on
// IUIAutomation2's, 3's, 4's and 5's).
interface!(IUIAutomation5, IUIAutomation5Vtbl, 0x25f700c8_d816_4057_a9dc_3cbdee77e256;
    skip CompareElements;
    skip CompareRuntimeIds;
    fn GetRootElement(root: *mut *mut c_void) -> HRESULT;
    skip ElementFromHandle;
    skip ElementFromPoint;
    skip GetFocusedElement;
    skip GetRootElementBuildCache;
    skip ElementFromHandleBuildCache;
    skip ElementFromPointBuildCache;
    skip GetFocusedElementBuildCache;
    skip CreateTreeWalker;
    skip ControlViewWalker;
    skip ContentViewWalker;
    skip RawViewWalker;
    skip RawViewCondition;
    skip ControlViewCondition;
    skip ContentViewCondition;
    skip CreateCacheRequest;
    skip CreateTrueCondition;
    skip CreateFalseCondition;
    skip CreatePropertyCondition;
    skip CreatePropertyConditionEx;
    skip CreateAndCondition;
    skip CreateAndConditionFromArray;
    skip CreateAndConditionFromNativeArray;
    skip CreateOrCondition;
    skip CreateOrConditionFromArray;
    skip CreateOrConditionFromNativeArray;
    skip CreateNotCondition;
    skip AddAutomationEventHandler;
    skip RemoveAutomationEventHandler;
    skip AddPropertyChangedEventHandlerNativeArray;
    skip AddPropertyChangedEventHandler;
    skip RemovePropertyChangedEventHandler;
    skip AddStructureChangedEventHandler;
    skip RemoveStructureChangedEventHandler;
    skip AddFocusChangedEventHandler;
    skip RemoveFocusChangedEventHandler;
    fn RemoveAllEventHandlers() -> HRESULT;
    skip IntNativeArrayToSafeArray;
    skip IntSafeArrayToNativeArray;
    skip RectToVariant;
    skip VariantToRect;
    skip SafeArrayToRectNativeArray;
    skip CreateProxyFactoryEntry;
    skip ProxyFactoryMapping;
    skip GetPropertyProgrammaticName;
    skip GetPatternProgrammaticName;
    skip PollForPotentialSupportedPatterns;
    skip PollForPotentialSupportedProperties;
    skip CheckNotSupported;
    skip ReservedNotSupportedValue;
    skip ReservedMixedAttributeValue;
    skip ElementFromIAccessible;
    skip ElementFromIAccessibleBuildCache;
    skip AutoSetFocus;
    skip SetAutoSetFocus;
    skip ConnectionTimeout;
    skip SetConnectionTimeout;
    skip TransactionTimeout;
    skip SetTransactionTimeout;
    skip AddTextEditTextChangedEventHandler;
    skip RemoveTextEditTextChangedEventHandler;
    skip AddChangesEventHandler;
    skip RemoveChangesEventHandler;
    fn AddNotificationEventHandler(element: *mut c_void, scope: TreeScope, cacherequest: *mut c_void, handler: *mut c_void) -> HRESULT;
    skip RemoveNotificationEventHandler;
);

interface!(IUIAutomationNotificationEventHandler, IUIAutomationNotificationEventHandlerVtbl, 0xc7cb2637_e6c2_4d0c_85de_4948c02175c7;
    fn HandleNotificationEvent(sender: *mut c_void, kind: NotificationKind, processing: NotificationProcessing, display: BSTR, activity: BSTR) -> HRESULT;
);
