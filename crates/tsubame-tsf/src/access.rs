//! UI Automation for the candidate window: what Narrator and other screen
//! readers read of it.
//!
//! # The convention
//!
//! Microsoft's requirements for input methods ("IME accessibility") say
//! what a candidate list must do for screen readers, and this follows it:
//!
//! * the list's `AutomationId` is `IME_Candidate_Window` for the
//!   candidates of a conversion and `IME_Prediction_Window` for a list of
//!   predictions (tsubame's suggestions);
//! * it raises `MenuOpened` when it appears and `MenuClosed` when it goes;
//! * when the selected candidate changes, the list raises
//!   `SelectionItem_ElementSelected` on it, and that element's
//!   `SelectionItemIsSelected` is true;
//! * each entry's `Name` is the candidate.
//!
//! Beyond the convention: the list is a `List` with `ListItem` entries and
//! the Selection pattern; each entry has its place in the whole list and
//! the list's size (`PositionInSet`, `SizeOfSet`), so that a reader can say
//! "3 of 64"; Invoke on an entry chooses it, as a click does. When the
//! window opens with an entry selected, `ElementSelected` follows
//! `MenuOpened`, so that the reader says which.
//!
//! The note under the first list of an application that runs an older
//! version than the engine host (`notice`) is the list's `HelpText` while
//! it is there, and is announced once, when the list gets it, after the
//! events above: a UI Automation notification (`UiaRaiseNotificationEvent`,
//! kind `Other`, every one of them read in turn), which is how a program
//! has Narrator read a message that is not where the focus is. Windows
//! older than 10 version 1709 lack the function; there the help text is
//! all.
//!
//! # Nothing where nobody listens
//!
//! UIAutomationCore.dll is not linked (that would load it into every
//! application): it is loaded from System32 the first time a client asks
//! the window for its provider (`WM_GETOBJECT` with `UiaRootObjectId`),
//! or when the window opens while Windows says a screen reader runs
//! (`SPI_GETSCREENREADER`) or something else in the process loaded it.
//! Events are raised only when it says clients listen.
//!
//! # Threads
//!
//! The window's thread is a single-threaded COM apartment (the framework
//! needs one), and the providers say so (`ProviderOptions_UseComThreading`):
//! UI Automation calls them through COM, on that thread. Every method checks
//! the thread and refuses calls from another; an object whose last
//! reference goes on another thread is never freed, as the text service's
//! other objects.

// The SDK's constants (`UIA_NamePropertyId`) are matched as patterns.
#![allow(non_upper_case_globals)]

use core::ffi::c_void;
use core::mem::offset_of;
use core::ptr;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{LRESULT, SysAllocString, SysFreeString};
use windows_sys::Win32::System::Com::SAFEARRAY;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows_sys::Win32::System::Variant::{VARIANT, VT_BOOL, VT_BSTR, VT_I4, VT_UNKNOWN};
use windows_sys::Win32::UI::Accessibility::{
    NavigateDirection, NavigateDirection_FirstChild, NavigateDirection_LastChild,
    NavigateDirection_NextSibling, NavigateDirection_Parent, NavigateDirection_PreviousSibling,
    NotificationKind, NotificationKind_Other, NotificationProcessing, NotificationProcessing_All,
    ProviderOptions, ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading,
    UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_E_ELEMENTNOTAVAILABLE,
    UIA_E_INVALIDOPERATION, UIA_HasKeyboardFocusPropertyId, UIA_HelpTextPropertyId,
    UIA_InvokePatternId, UIA_IsKeyboardFocusablePropertyId, UIA_ItemStatusPropertyId,
    UIA_ListControlTypeId, UIA_ListItemControlTypeId, UIA_MenuClosedEventId, UIA_MenuOpenedEventId,
    UIA_NamePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID, UIA_PositionInSetPropertyId,
    UIA_SelectionItem_ElementSelectedEventId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_SelectionItemPatternId, UIA_SelectionPatternId, UIA_SizeOfSetPropertyId,
    UiaAppendRuntimeId, UiaRect, UiaRootObjectId,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SPI_GETSCREENREADER, SystemParametersInfoW, WM_APP,
};

use crate::com::{
    BOOL, E_NOINTERFACE, E_OUTOFMEMORY, E_POINTER, E_UNEXPECTED, GUID, HRESULT, HWND, IID_IUNKNOWN,
    IInvokeProvider, IInvokeProviderVtbl, IRawElementProviderFragment,
    IRawElementProviderFragmentRoot, IRawElementProviderFragmentRootVtbl,
    IRawElementProviderFragmentVtbl, IRawElementProviderSimple, IRawElementProviderSimpleVtbl,
    ISelectionItemProvider, ISelectionItemProviderVtbl, ISelectionProvider, ISelectionProviderVtbl,
    IUnknownVtbl, Interface, LPARAM, S_OK, WPARAM, current_thread, same_guid, wide,
};
use crate::trace::{self, Counter};
use crate::{guard, window};

/// What the window posts itself when an entry is invoked: `wParam` is the
/// entry, `lParam` the generation of the list it was in. Handled as a
/// click on it, after the call that asked has returned.
pub const WM_INVOKE: u32 = WM_APP + 0x22;

/// The `AutomationId`s of Microsoft's convention.
const CANDIDATES_ID: &str = "IME_Candidate_Window";
const PREDICTIONS_ID: &str = "IME_Prediction_Window";

/// What a screen reader is told of the language model's candidate, after
/// its text.
pub(crate) const MODEL_STATUS: &str = "言語モデルが選んだ候補";

/// The lists' names, as the settings program calls them.
pub(crate) const CANDIDATES_NAME: &str = "変換候補";
pub(crate) const PREDICTIONS_NAME: &str = "サジェスト";

/// What the providers read of the window, at the moment they are asked.
#[derive(Clone, Default)]
pub struct View {
    /// The entries on screen, in order.
    pub items: Vec<String>,
    /// Which of them is selected.
    pub selected: Option<usize>,
    /// Which of them is the language model's candidate (protocol 11): its
    /// `ItemStatus` says so, as its star does on screen.
    pub model: Option<usize>,
    /// The label of each entry that is a form of the block at the end of
    /// the candidates (`すべてカタカナ`, …): its `ItemStatus`, as on screen
    /// at the end of its row.
    pub labels: Vec<Option<&'static str>>,
    /// Whether this is the list of suggestions.
    pub suggestions: bool,
    /// The place of the first entry in the whole list, from 0.
    pub first: usize,
    /// The number of entries in the whole list.
    pub total: usize,
    /// Changes whenever the entries do (another page, another list).
    pub generation: u32,
    /// Where each entry is on screen, as left, top, right, bottom.
    pub entries: Vec<[i32; 4]>,
    /// Whether the window is on screen.
    pub visible: bool,
    /// The note under the list, if it has one (`notice`): the list's help
    /// text.
    pub note: Option<String>,
}

/// Without the entries' text, as everything of the text service that
/// could end up in a log.
impl core::fmt::Debug for View {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("View")
            .field("items", &self.items.len())
            .field("selected", &self.selected)
            .field("suggestions", &self.suggestions)
            .field("first", &self.first)
            .field("total", &self.total)
            .field("generation", &self.generation)
            .field("visible", &self.visible)
            .field("note", &self.note.is_some())
            .finish_non_exhaustive()
    }
}

// -- UIAutomationCore, loaded when needed --------------------------------------

type ReturnRawElementProvider =
    unsafe extern "system" fn(HWND, WPARAM, LPARAM, *mut c_void) -> LRESULT;
type HostProviderFromHwnd = unsafe extern "system" fn(HWND, *mut *mut c_void) -> HRESULT;
type RaiseAutomationEvent = unsafe extern "system" fn(*mut c_void, i32) -> HRESULT;
type ClientsAreListening = unsafe extern "system" fn() -> BOOL;
type DisconnectProvider = unsafe extern "system" fn(*mut c_void) -> HRESULT;
type RaiseNotificationEvent = unsafe extern "system" fn(
    *mut c_void,
    NotificationKind,
    NotificationProcessing,
    windows_sys::core::BSTR,
    windows_sys::core::BSTR,
) -> HRESULT;
/// What `GetProcAddress` finds.
type Found = unsafe extern "system" fn() -> isize;

/// The functions of UIAutomationCore.dll the providers use.
struct Core {
    return_raw: ReturnRawElementProvider,
    host: HostProviderFromHwnd,
    raise: RaiseAutomationEvent,
    listening: ClientsAreListening,
    disconnect: DisconnectProvider,
    /// Not in Windows 10 before version 1709.
    notify: Option<RaiseNotificationEvent>,
}

static CORE: OnceLock<Option<Core>> = OnceLock::new();

const CORE_DLL: &str = "UIAutomationCore.dll";

/// UI Automation's core: loaded now if `load`, or if a screen reader runs
/// or something else in the process has loaded it already; `None`
/// otherwise, or if it cannot be loaded.
fn core(load: bool) -> Option<&'static Core> {
    if let Some(core) = CORE.get() {
        return core.as_ref();
    }
    if !load && !screen_reader() && !loaded() {
        return None;
    }
    // SAFETY: loads a DLL of Windows from System32 only and looks up
    // functions whose signatures are declared above as documented.
    CORE.get_or_init(|| unsafe { open() }).as_ref()
}

/// Whether Windows says a screen reader runs.
fn screen_reader() -> bool {
    let mut on: BOOL = 0;
    // SAFETY: the value is a BOOL, valid for writes.
    unsafe {
        SystemParametersInfoW(SPI_GETSCREENREADER, 0, (&raw mut on).cast(), 0) != 0 && on != 0
    }
}

/// Whether UIAutomationCore.dll is in the process already.
fn loaded() -> bool {
    // SAFETY: the name is NUL-terminated.
    !unsafe { GetModuleHandleW(wide(CORE_DLL).as_ptr()) }.is_null()
}

/// # Safety
/// Only as `core` calls it.
unsafe fn open() -> Option<Core> {
    // SAFETY: as the caller promises; the names are NUL-terminated, and
    // each function found is given the signature UIAutomationClient.h and
    // UIAutomationCoreApi.h document for it.
    unsafe {
        let module = LoadLibraryExW(
            wide(CORE_DLL).as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return None;
        }
        let find = |name: &core::ffi::CStr| GetProcAddress(module, name.as_ptr().cast());
        Some(Core {
            return_raw: core::mem::transmute::<Found, ReturnRawElementProvider>(find(
                c"UiaReturnRawElementProvider",
            )?),
            host: core::mem::transmute::<Found, HostProviderFromHwnd>(find(
                c"UiaHostProviderFromHwnd",
            )?),
            raise: core::mem::transmute::<Found, RaiseAutomationEvent>(find(
                c"UiaRaiseAutomationEvent",
            )?),
            listening: core::mem::transmute::<Found, ClientsAreListening>(find(
                c"UiaClientsAreListening",
            )?),
            disconnect: core::mem::transmute::<Found, DisconnectProvider>(find(
                c"UiaDisconnectProvider",
            )?),
            notify: find(c"UiaRaiseNotificationEvent")
                .map(|found| core::mem::transmute::<Found, RaiseNotificationEvent>(found)),
        })
    }
}

// -- The list, as the window keeps it ------------------------------------------

/// The list's provider, held by the window: one reference to it.
#[derive(Debug)]
pub struct Root(*mut Element);

impl Root {
    /// The provider of the candidate window `window`; `gone` says when the
    /// window is no more.
    pub fn new(window: HWND, gone: Rc<Cell<bool>>) -> Root {
        Root(Element::create(window, gone, None, ptr::null_mut()))
    }

    /// The window.
    fn window(&self) -> HWND {
        // SAFETY: the root holds a reference: the object is live.
        unsafe { (*self.0).window }
    }

    /// The `IRawElementProviderSimple` pointer, without a reference of its
    /// own (the root keeps one).
    fn simple(&self) -> *mut c_void {
        // SAFETY: the root holds a reference: the object is live.
        unsafe { Element::interface(self.0, offset_of!(Element, simple)) }
    }

    /// An entry of the list, with a reference for the caller.
    fn entry(&self, generation: u32, index: usize) -> *mut Element {
        // SAFETY: as above.
        let (window, gone) = unsafe { ((*self.0).window, (*self.0).gone.clone()) };
        // The entry takes a reference to the list.
        Element::create(window, gone, Some((generation, index)), self.0)
    }
}

impl Clone for Root {
    fn clone(&self) -> Root {
        // SAFETY: the root holds a reference: the object is live.
        unsafe { add_ref(self.0) };
        Root(self.0)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        // SAFETY: gives up the root's own reference.
        unsafe { release(self.0) };
    }
}

/// `WM_GETOBJECT` to the root's window: the list's provider, for a client
/// that asks for UI Automation's object; `None` for any other object (the
/// window's default answer).
pub fn answer(root: &Root, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if lparam as i32 != UiaRootObjectId {
        return None;
    }
    let core = core(true)?;
    trace::count(Counter::AccessAnswers);
    // SAFETY: the provider is live (the root holds it) and its window's.
    Some(unsafe { (core.return_raw)(root.window(), wparam, lparam, root.simple()) })
}

/// The root's window is being destroyed: UI Automation lets go of its
/// provider.
pub fn disconnect(root: &Root) {
    if let Some(core) = CORE.get().and_then(Option::as_ref) {
        // SAFETY: the calls documented for a window that is being
        // destroyed, with its own provider.
        unsafe {
            (core.return_raw)(root.window(), 0, 0, ptr::null_mut());
            (core.disconnect)(root.simple());
        }
    }
}

/// The window came on screen: `MenuOpened`, then `ElementSelected` on the
/// selected entry, if there is one.
pub fn opened(root: &Root, generation: u32, selected: Option<usize>) {
    raise(root.simple(), UIA_MenuOpenedEventId);
    if let Some(index) = selected {
        self::selected(root, generation, index);
    }
}

/// The window went off screen: `MenuClosed`.
pub fn closed(root: &Root) {
    raise(root.simple(), UIA_MenuClosedEventId);
}

/// Entry `index` of the list drawn in `generation` is selected now.
pub fn selected(root: &Root, generation: u32, index: usize) {
    let entry = root.entry(generation, index);
    // SAFETY: the entry was just created, with a reference for us.
    unsafe {
        raise(
            Element::interface(entry, offset_of!(Element, simple)),
            UIA_SelectionItem_ElementSelectedEventId,
        );
        release(entry);
    }
}

/// The list has just got the note `text`: read it out once, after
/// what the list was announced with.
pub fn note(root: &Root, text: &str) {
    let Some(core) = core(false) else {
        return;
    };
    let Some(notify) = core.notify else {
        return;
    };
    // SAFETY: a documented call.
    if unsafe { (core.listening)() } == 0 {
        return;
    }
    let text = wide(text);
    let activity = wide(NOTE_ACTIVITY);
    // SAFETY: NUL-terminated strings; the strings made are freed after the
    // call, which copies them; the provider is live (the root holds it).
    unsafe {
        let text = SysAllocString(text.as_ptr());
        let activity = SysAllocString(activity.as_ptr());
        if !text.is_null() && !activity.is_null() {
            trace::count(Counter::NotesAnnounced);
            notify(
                root.simple(),
                NotificationKind_Other,
                NotificationProcessing_All,
                text,
                activity,
            );
        }
        SysFreeString(text);
        SysFreeString(activity);
    }
}

/// The activity the note's notification belongs to (screen readers may
/// let users choose by it).
const NOTE_ACTIVITY: &str = "tsubame.older-version";

fn raise(provider: *mut c_void, event: i32) {
    if let Some(core) = core(false)
        // SAFETY: documented calls; the provider is live.
        && unsafe { (core.listening)() } != 0
    {
        trace::count(Counter::AccessEvents);
        // SAFETY: as above.
        unsafe { (core.raise)(provider, event) };
    }
}

// -- The objects -----------------------------------------------------------------

/// A provider: the list itself (`entry` is `None`), or one of its entries.
/// One object has every interface; `QueryInterface` gives each kind only
/// its own.
#[repr(C)]
struct Element {
    simple: &'static IRawElementProviderSimpleVtbl,
    fragment: &'static IRawElementProviderFragmentVtbl,
    fragment_root: &'static IRawElementProviderFragmentRootVtbl,
    selection: &'static ISelectionProviderVtbl,
    selection_item: &'static ISelectionItemProviderVtbl,
    invoke: &'static IInvokeProviderVtbl,
    references: AtomicU32,
    thread: u32,
    window: HWND,
    /// Set when the window is destroyed: nothing is read of it after.
    gone: Rc<Cell<bool>>,
    /// For an entry: the generation of the list it is in, and its place.
    entry: Option<(u32, usize)>,
    /// For an entry: the list, with a reference.
    parent: *mut Element,
}

impl Element {
    /// A new element, with one reference for the caller; `parent`, if not
    /// null, gets one more.
    fn create(
        window: HWND,
        gone: Rc<Cell<bool>>,
        entry: Option<(u32, usize)>,
        parent: *mut Element,
    ) -> *mut Element {
        if !parent.is_null() {
            // SAFETY: the caller holds a reference to the parent.
            unsafe { add_ref(parent) };
        }
        Box::into_raw(Box::new(Element {
            simple: &SIMPLE,
            fragment: &FRAGMENT,
            fragment_root: &FRAGMENT_ROOT,
            selection: &SELECTION,
            selection_item: &SELECTION_ITEM,
            invoke: &INVOKE,
            references: AtomicU32::new(1),
            thread: current_thread(),
            window,
            gone,
            entry,
            parent,
        }))
    }

    /// The interface whose vtable pointer is the field at `offset`.
    ///
    /// # Safety
    /// `element` must be live.
    unsafe fn interface(element: *mut Element, offset: usize) -> *mut c_void {
        // SAFETY: the field is inside the object.
        unsafe { element.cast::<u8>().add(offset).cast() }
    }

    /// The object behind an interface pointer whose vtable pointer is the
    /// field at `offset`.
    ///
    /// # Safety
    /// `this` must be that interface of a live element.
    unsafe fn from(this: *mut c_void, offset: usize) -> *mut Element {
        // SAFETY: as the caller promises.
        unsafe { this.cast::<u8>().sub(offset).cast() }
    }

    /// What the window shows now, if it is still there.
    fn view(&self) -> Option<View> {
        if self.gone.get() {
            return None;
        }
        // SAFETY: the window is live (not gone) and a candidate window.
        unsafe { window::view(self.window) }
    }

    /// For an entry still on screen in its list: the view and its place.
    fn current(&self) -> Option<(View, usize)> {
        let (generation, index) = self.entry?;
        let view = self.view()?;
        (view.visible && view.generation == generation && index < view.items.len())
            .then_some((view, index))
    }

    /// A new element for entry `index` of the list of `generation`, as the
    /// interface at `offset`, with a reference for the caller.
    fn sibling(&self, generation: u32, index: usize, offset: usize) -> *mut c_void {
        let parent = if self.entry.is_none() {
            ptr::from_ref(self).cast_mut()
        } else {
            self.parent
        };
        let entry = Element::create(
            self.window,
            self.gone.clone(),
            Some((generation, index)),
            parent,
        );
        // SAFETY: just created.
        unsafe { Element::interface(entry, offset) }
    }

    /// The list, as the interface at `offset`, with a reference for the
    /// caller.
    fn list(&self, offset: usize) -> *mut c_void {
        let list = if self.entry.is_none() {
            ptr::from_ref(self).cast_mut()
        } else {
            self.parent
        };
        // SAFETY: the list is live: this element is, or holds a reference
        // to it.
        unsafe {
            add_ref(list);
            Element::interface(list, offset)
        }
    }
}

/// # Safety
/// `element` must be live.
unsafe fn add_ref(element: *mut Element) -> u32 {
    // SAFETY: as the caller promises.
    unsafe { (*element).references.fetch_add(1, Ordering::Relaxed) + 1 }
}

/// # Safety
/// `element` must be live and the caller must own the reference it gives
/// up.
unsafe fn release(element: *mut Element) -> u32 {
    // SAFETY: as the caller promises.
    let object = unsafe { &*element };
    let remaining = object.references.fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 && object.thread == current_thread() {
        guard::run((), || {
            // SAFETY: the last reference is gone; the object was made as a
            // `Box` by `Element::create`.
            let object = unsafe { Box::from_raw(element) };
            if !object.parent.is_null() {
                // SAFETY: the reference taken in `create`.
                unsafe { release(object.parent) };
            }
        });
    }
    remaining
}

/// # Safety
/// `element` must be live; `out` valid for writes.
unsafe fn query(element: *mut Element, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: as the caller promises.
    let (object, iid) = unsafe { (&*element, &*iid) };
    let list = object.entry.is_none();
    let offset = if same_guid(iid, &IID_IUNKNOWN) || same_guid(iid, &IRawElementProviderSimple::IID)
    {
        Some(offset_of!(Element, simple))
    } else if same_guid(iid, &IRawElementProviderFragment::IID) {
        Some(offset_of!(Element, fragment))
    } else if list && same_guid(iid, &IRawElementProviderFragmentRoot::IID) {
        Some(offset_of!(Element, fragment_root))
    } else if list && same_guid(iid, &ISelectionProvider::IID) {
        Some(offset_of!(Element, selection))
    } else if !list && same_guid(iid, &ISelectionItemProvider::IID) {
        Some(offset_of!(Element, selection_item))
    } else if !list && same_guid(iid, &IInvokeProvider::IID) {
        Some(offset_of!(Element, invoke))
    } else {
        None
    };
    // SAFETY: `out` was checked; the object is live.
    unsafe {
        match offset {
            Some(offset) => {
                add_ref(element);
                *out = Element::interface(element, offset);
                S_OK
            }
            None => {
                *out = ptr::null_mut();
                E_NOINTERFACE
            }
        }
    }
}

/// Runs `body` for the element behind `this` (the interface at `offset`),
/// on its own thread, with panics contained.
///
/// # Safety
/// `this` must be that interface of a live element.
unsafe fn on(this: *mut c_void, offset: usize, body: impl FnOnce(&Element) -> HRESULT) -> HRESULT {
    guard::run(E_UNEXPECTED, || {
        // SAFETY: as the caller promises.
        let element = unsafe { &*Element::from(this, offset) };
        if element.thread != current_thread() {
            return E_UNEXPECTED;
        }
        body(element)
    })
}

/// Writes `value` to `out`, if `out` is not null.
///
/// # Safety
/// `out` must be null or valid for writes.
unsafe fn give<T>(out: *mut T, value: T) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: as the caller promises.
    unsafe { out.write(value) };
    S_OK
}

/// Not on screen any more, or never was.
const GONE: HRESULT = UIA_E_ELEMENTNOTAVAILABLE as HRESULT;

macro_rules! unknown {
    ($field:ident, $query:ident, $add:ident, $release:ident) => {
        unsafe extern "system" fn $query(
            this: *mut c_void,
            iid: *const GUID,
            out: *mut *mut c_void,
        ) -> HRESULT {
            // SAFETY: COM's contract for `this`.
            unsafe { query(Element::from(this, offset_of!(Element, $field)), iid, out) }
        }

        unsafe extern "system" fn $add(this: *mut c_void) -> u32 {
            // SAFETY: COM's contract for `this`.
            unsafe { add_ref(Element::from(this, offset_of!(Element, $field))) }
        }

        unsafe extern "system" fn $release(this: *mut c_void) -> u32 {
            // SAFETY: COM's contract for `this`.
            unsafe { release(Element::from(this, offset_of!(Element, $field))) }
        }
    };
}

unknown!(simple, simple_query, simple_add_ref, simple_release);
unknown!(fragment, fragment_query, fragment_add_ref, fragment_release);
unknown!(fragment_root, root_query, root_add_ref, root_release);
unknown!(
    selection,
    selection_query,
    selection_add_ref,
    selection_release
);
unknown!(selection_item, item_query, item_add_ref, item_release);
unknown!(invoke, invoke_query, invoke_add_ref, invoke_release);

static SIMPLE: IRawElementProviderSimpleVtbl = IRawElementProviderSimpleVtbl {
    base: IUnknownVtbl {
        QueryInterface: simple_query,
        AddRef: simple_add_ref,
        Release: simple_release,
    },
    ProviderOptions: provider_options,
    GetPatternProvider: pattern_provider,
    GetPropertyValue: property_value,
    HostRawElementProvider: host_provider,
};

static FRAGMENT: IRawElementProviderFragmentVtbl = IRawElementProviderFragmentVtbl {
    base: IUnknownVtbl {
        QueryInterface: fragment_query,
        AddRef: fragment_add_ref,
        Release: fragment_release,
    },
    Navigate: navigate,
    GetRuntimeId: runtime_id,
    BoundingRectangle: bounding_rectangle,
    GetEmbeddedFragmentRoots: embedded_roots,
    SetFocus: set_focus,
    FragmentRoot: fragment_root,
};

static FRAGMENT_ROOT: IRawElementProviderFragmentRootVtbl = IRawElementProviderFragmentRootVtbl {
    base: IUnknownVtbl {
        QueryInterface: root_query,
        AddRef: root_add_ref,
        Release: root_release,
    },
    ElementProviderFromPoint: from_point,
    GetFocus: focus,
};

static SELECTION: ISelectionProviderVtbl = ISelectionProviderVtbl {
    base: IUnknownVtbl {
        QueryInterface: selection_query,
        AddRef: selection_add_ref,
        Release: selection_release,
    },
    GetSelection: selection,
    CanSelectMultiple: can_select_multiple,
    IsSelectionRequired: selection_required,
};

static SELECTION_ITEM: ISelectionItemProviderVtbl = ISelectionItemProviderVtbl {
    base: IUnknownVtbl {
        QueryInterface: item_query,
        AddRef: item_add_ref,
        Release: item_release,
    },
    Select: select,
    AddToSelection: select,
    RemoveFromSelection: deselect,
    IsSelected: is_selected,
    SelectionContainer: selection_container,
};

static INVOKE: IInvokeProviderVtbl = IInvokeProviderVtbl {
    base: IUnknownVtbl {
        QueryInterface: invoke_query,
        AddRef: invoke_add_ref,
        Release: invoke_release,
    },
    Invoke: invoke,
};

// -- IRawElementProviderSimple -------------------------------------------------

unsafe extern "system" fn provider_options(
    this: *mut c_void,
    out: *mut ProviderOptions,
) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, simple), |_| {
            give(
                out,
                ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading,
            )
        })
    }
}

unsafe extern "system" fn pattern_provider(
    this: *mut c_void,
    pattern: UIA_PATTERN_ID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, simple), |element| {
            let offset = match (element.entry.is_none(), pattern) {
                (true, UIA_SelectionPatternId) => Some(offset_of!(Element, selection)),
                (false, UIA_SelectionItemPatternId) => Some(offset_of!(Element, selection_item)),
                (false, UIA_InvokePatternId) => Some(offset_of!(Element, invoke)),
                _ => None,
            };
            let pointer = match offset {
                Some(offset) => {
                    let object = ptr::from_ref(element).cast_mut();
                    add_ref(object);
                    Element::interface(object, offset)
                }
                None => ptr::null_mut(),
            };
            give(out, pointer)
        })
    }
}

unsafe extern "system" fn property_value(
    this: *mut c_void,
    property: UIA_PROPERTY_ID,
    out: *mut VARIANT,
) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, simple), |element| {
            if out.is_null() {
                return E_POINTER;
            }
            out.write(VARIANT::default());
            let value = match element.entry {
                None => {
                    let suggestions = element.view().is_some_and(|view| view.suggestions);
                    match property {
                        UIA_ControlTypePropertyId => Value::Int(UIA_ListControlTypeId),
                        UIA_AutomationIdPropertyId => Value::Text(if suggestions {
                            PREDICTIONS_ID
                        } else {
                            CANDIDATES_ID
                        }),
                        UIA_NamePropertyId => Value::Text(if suggestions {
                            PREDICTIONS_NAME
                        } else {
                            CANDIDATES_NAME
                        }),
                        UIA_IsKeyboardFocusablePropertyId | UIA_HasKeyboardFocusPropertyId => {
                            Value::Bool(false)
                        }
                        UIA_HelpTextPropertyId => match element.view().and_then(|view| view.note) {
                            Some(note) => Value::Owned(note),
                            None => Value::Empty,
                        },
                        _ => Value::Empty,
                    }
                }
                Some(_) => {
                    let Some((view, index)) = element.current() else {
                        return GONE;
                    };
                    match property {
                        UIA_ControlTypePropertyId => Value::Int(UIA_ListItemControlTypeId),
                        UIA_NamePropertyId => Value::Owned(view.items[index].clone()),
                        UIA_PositionInSetPropertyId => {
                            Value::Int((view.first + index + 1).min(i32::MAX as usize) as i32)
                        }
                        UIA_SizeOfSetPropertyId => {
                            Value::Int(view.total.min(i32::MAX as usize) as i32)
                        }
                        UIA_SelectionItemIsSelectedPropertyId => {
                            Value::Bool(view.selected == Some(index))
                        }
                        UIA_ItemStatusPropertyId => {
                            match view.labels.get(index).copied().flatten() {
                                Some(label) => Value::Text(label),
                                None if view.model == Some(index) => Value::Text(MODEL_STATUS),
                                None => Value::Empty,
                            }
                        }
                        UIA_IsKeyboardFocusablePropertyId | UIA_HasKeyboardFocusPropertyId => {
                            Value::Bool(false)
                        }
                        _ => Value::Empty,
                    }
                }
            };
            value.write(&mut *out)
        })
    }
}

/// A property's value, before it is a `VARIANT`.
enum Value {
    Empty,
    Int(i32),
    Bool(bool),
    Text(&'static str),
    Owned(String),
}

impl Value {
    /// Fills in `variant` (empty to begin with).
    fn write(self, variant: &mut VARIANT) -> HRESULT {
        let text = |text: &str, variant: &mut VARIANT| {
            let text = wide(text);
            // SAFETY: the string is NUL-terminated.
            let copy = unsafe { SysAllocString(text.as_ptr()) };
            if copy.is_null() {
                return E_OUTOFMEMORY;
            }
            variant.Anonymous.Anonymous.vt = VT_BSTR;
            variant.Anonymous.Anonymous.Anonymous.bstrVal = copy;
            S_OK
        };
        match self {
            Value::Empty => S_OK,
            Value::Int(value) => {
                variant.Anonymous.Anonymous.vt = VT_I4;
                variant.Anonymous.Anonymous.Anonymous.lVal = value;
                S_OK
            }
            Value::Bool(value) => {
                variant.Anonymous.Anonymous.vt = VT_BOOL;
                // VARIANT_TRUE is all bits set.
                variant.Anonymous.Anonymous.Anonymous.boolVal = if value { -1 } else { 0 };
                S_OK
            }
            Value::Text(value) => text(value, variant),
            Value::Owned(value) => text(&value, variant),
        }
    }
}

unsafe extern "system" fn host_provider(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, simple), |element| {
            if out.is_null() {
                return E_POINTER;
            }
            out.write(ptr::null_mut());
            // The list is the window's; the window's own provider (its
            // class, its handle) is Windows'.
            match CORE.get().and_then(Option::as_ref) {
                Some(core) if element.entry.is_none() && !element.gone.get() => {
                    (core.host)(element.window, out)
                }
                _ => S_OK,
            }
        })
    }
}

// -- IRawElementProviderFragment -----------------------------------------------

unsafe extern "system" fn navigate(
    this: *mut c_void,
    direction: NavigateDirection,
    out: *mut *mut c_void,
) -> HRESULT {
    let fragment = offset_of!(Element, fragment);
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, fragment, |element| {
            if out.is_null() {
                return E_POINTER;
            }
            let found = match element.entry {
                None => match element.view() {
                    Some(view) if view.visible && !view.items.is_empty() => match direction {
                        NavigateDirection_FirstChild => {
                            element.sibling(view.generation, 0, fragment)
                        }
                        NavigateDirection_LastChild => {
                            element.sibling(view.generation, view.items.len() - 1, fragment)
                        }
                        _ => ptr::null_mut(),
                    },
                    _ => ptr::null_mut(),
                },
                Some(_) => {
                    let Some((view, index)) = element.current() else {
                        return GONE;
                    };
                    match direction {
                        NavigateDirection_Parent => element.list(fragment),
                        NavigateDirection_NextSibling if index + 1 < view.items.len() => {
                            element.sibling(view.generation, index + 1, fragment)
                        }
                        NavigateDirection_PreviousSibling if index > 0 => {
                            element.sibling(view.generation, index - 1, fragment)
                        }
                        _ => ptr::null_mut(),
                    }
                }
            };
            give(out, found)
        })
    }
}

unsafe extern "system" fn runtime_id(this: *mut c_void, out: *mut *mut SAFEARRAY) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, fragment), |element| {
            if out.is_null() {
                return E_POINTER;
            }
            out.write(ptr::null_mut());
            // The list: the window's own identity, which UI Automation
            // takes from the window.
            let Some((generation, index)) = element.entry else {
                return S_OK;
            };
            let parts = [UiaAppendRuntimeId as i32, generation as i32, index as i32];
            let array = SafeArrayCreateVector(VT_I4, 0, parts.len() as u32);
            if array.is_null() {
                return E_OUTOFMEMORY;
            }
            for (at, part) in parts.iter().enumerate() {
                let at = at as i32;
                SafeArrayPutElement(array, &at, ptr::from_ref(part).cast());
            }
            out.write(array);
            S_OK
        })
    }
}

unsafe extern "system" fn bounding_rectangle(this: *mut c_void, out: *mut UiaRect) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, fragment), |element| {
            let empty = UiaRect {
                left: 0.0,
                top: 0.0,
                width: 0.0,
                height: 0.0,
            };
            // The list: the window's rectangle, which UI Automation knows.
            if element.entry.is_none() {
                return give(out, empty);
            }
            let Some((view, index)) = element.current() else {
                return GONE;
            };
            let [left, top, right, bottom] = view.entries.get(index).copied().unwrap_or_default();
            give(
                out,
                UiaRect {
                    left: f64::from(left),
                    top: f64::from(top),
                    width: f64::from(right - left),
                    height: f64::from(bottom - top),
                },
            )
        })
    }
}

unsafe extern "system" fn embedded_roots(this: *mut c_void, out: *mut *mut SAFEARRAY) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, fragment), |_| {
            give(out, ptr::null_mut())
        })
    }
}

unsafe extern "system" fn set_focus(this: *mut c_void) -> HRESULT {
    // Nothing of the window takes the keyboard: the application keeps it.
    // SAFETY: COM's contract for `this`.
    unsafe { on(this, offset_of!(Element, fragment), |_| S_OK) }
}

unsafe extern "system" fn fragment_root(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, fragment), |element| {
            give(out, element.list(offset_of!(Element, fragment_root)))
        })
    }
}

// -- IRawElementProviderFragmentRoot -------------------------------------------

unsafe extern "system" fn from_point(
    this: *mut c_void,
    x: f64,
    y: f64,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, fragment_root), |element| {
            let found = element.view().filter(|view| view.visible).and_then(|view| {
                let index = view
                    .entries
                    .iter()
                    .position(|&[left, top, right, bottom]| {
                        x >= f64::from(left)
                            && x < f64::from(right)
                            && y >= f64::from(top)
                            && y < f64::from(bottom)
                    })?;
                Some(element.sibling(view.generation, index, offset_of!(Element, fragment)))
            });
            // Null: the point is on the list itself.
            give(out, found.unwrap_or(ptr::null_mut()))
        })
    }
}

unsafe extern "system" fn focus(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, fragment_root), |_| {
            give(out, ptr::null_mut())
        })
    }
}

// -- ISelectionProvider ----------------------------------------------------------

unsafe extern "system" fn selection(this: *mut c_void, out: *mut *mut SAFEARRAY) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, selection), |element| {
            if out.is_null() {
                return E_POINTER;
            }
            let selected = element
                .view()
                .filter(|view| view.visible)
                .and_then(|view| Some((view.generation, view.selected?)));
            let array = SafeArrayCreateVector(VT_UNKNOWN, 0, u32::from(selected.is_some()));
            if array.is_null() {
                return E_OUTOFMEMORY;
            }
            if let Some((generation, index)) = selected {
                let entry = element.sibling(generation, index, offset_of!(Element, simple));
                // The array takes a reference of its own.
                SafeArrayPutElement(array, &0, entry);
                release(Element::from(entry, offset_of!(Element, simple)));
            }
            out.write(array);
            S_OK
        })
    }
}

unsafe extern "system" fn can_select_multiple(this: *mut c_void, out: *mut BOOL) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe { on(this, offset_of!(Element, selection), |_| give(out, 0)) }
}

unsafe extern "system" fn selection_required(this: *mut c_void, out: *mut BOOL) -> HRESULT {
    // A list of suggestions has nothing selected until the user enters it.
    // SAFETY: COM's contract for `this` and `out`.
    unsafe { on(this, offset_of!(Element, selection), |_| give(out, 0)) }
}

// -- ISelectionItemProvider --------------------------------------------------------

/// Selecting what is selected does nothing; anything else is the user's
/// to do with the keys (selecting a candidate is not choosing it, and the
/// list has no way to move its selection by itself), or with Invoke.
unsafe extern "system" fn select(this: *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        on(
            this,
            offset_of!(Element, selection_item),
            |element| match element.current() {
                None => GONE,
                Some((view, index)) if view.selected == Some(index) => S_OK,
                Some(_) => UIA_E_INVALIDOPERATION as HRESULT,
            },
        )
    }
}

unsafe extern "system" fn deselect(this: *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        on(
            this,
            offset_of!(Element, selection_item),
            |element| match element.current() {
                None => GONE,
                Some((view, index)) if view.selected == Some(index) => {
                    UIA_E_INVALIDOPERATION as HRESULT
                }
                Some(_) => S_OK,
            },
        )
    }
}

unsafe extern "system" fn is_selected(this: *mut c_void, out: *mut BOOL) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(
            this,
            offset_of!(Element, selection_item),
            |element| match element.current() {
                None => GONE,
                Some((view, index)) => give(out, BOOL::from(view.selected == Some(index))),
            },
        )
    }
}

unsafe extern "system" fn selection_container(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this` and `out`.
    unsafe {
        on(this, offset_of!(Element, selection_item), |element| {
            give(out, element.list(offset_of!(Element, simple)))
        })
    }
}

// -- IInvokeProvider ---------------------------------------------------------------

/// Chooses the entry, as a click does: posted to the window, so that this
/// call returns at once, as Invoke must.
unsafe extern "system" fn invoke(this: *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        on(this, offset_of!(Element, invoke), |element| {
            let Some((generation, index)) = element.entry else {
                return E_UNEXPECTED;
            };
            if element.current().is_none() {
                return GONE;
            }
            PostMessageW(
                element.window,
                WM_INVOKE,
                index as WPARAM,
                generation as LPARAM,
            );
            S_OK
        })
    }
}
