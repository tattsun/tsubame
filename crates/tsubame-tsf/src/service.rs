//! The text service: the object the framework creates on every thread that
//! takes text input, and the sinks through which it tells us what happens.
//!
//! # Shape
//!
//! [`TextService`] is the COM object of the registered class. All state is
//! in a [`Core`] that the service and its sinks share. The core holds the
//! state machine and the engine connection of `tsubame-frontend`; the code
//! here feeds it events and carries out what it decides.
//!
//! # Rules this module keeps
//!
//! * **The two questions about a key get the same answer.** The framework
//!   asks whether a key would be consumed (`OnTestKeyDown`) and then hands
//!   it over (`OnKeyDown`). Both answers come from
//!   `Machine::would_eat`, which changes nothing, and the answer given to
//!   the test is remembered and honoured when the key arrives, whatever
//!   has happened in between.
//! * **The document is only touched inside an edit session.** A key event
//!   changes the state machine and *requests* a session; the session
//!   (`Core::sync`) then makes the document show whatever the state
//!   machine says at that moment. Because a session brings the document up
//!   to date rather than replaying one event, sessions that the
//!   application grants late or out of step cannot leave stale text
//!   behind.
//! * **The state is never borrowed across a call into the framework.**
//!   Such a call can come back into one of our sinks. The pattern
//!   throughout is: borrow, take what is needed, release, call, borrow
//!   again to record the result. A call that arrives while the state is
//!   borrowed all the same is turned away (counted as `reentered`) instead
//!   of panicking.
//! * **One thread.** The service belongs to the thread that created it; a
//!   call from any other thread is refused before it touches anything.

use core::ffi::c_void;
use core::mem::offset_of;
use core::ptr;
use std::cell::{RefCell, RefMut};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use tsubame_frontend::{HostEngine, Machine, Outcome, Phase, Policy};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Variant::{VARIANT, VariantClear};
use windows_sys::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, TF_ES_ASYNCDONTCARE, TF_ES_READ,
    TF_ES_READWRITE, TF_TMAE_SECUREMODE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo, GetWindowRect};

use crate::attrs;
use crate::com::{
    BOOL, ComClass, E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_POINTER, E_UNEXPECTED, GUID, HRESULT,
    IID_IUNKNOWN, ITfCategoryMgr, ITfCompartment, ITfCompartmentEventSink,
    ITfCompartmentEventSinkVtbl, ITfCompartmentMgr, ITfCompositionSink, ITfCompositionSinkVtbl,
    ITfContext, ITfDisplayAttributeProvider, ITfDisplayAttributeProviderVtbl, ITfDocumentMgr,
    ITfEditSession, ITfEditSessionVtbl, ITfKeyEventSink, ITfKeyEventSinkVtbl, ITfKeystrokeMgr,
    ITfSource, ITfTextInputProcessor, ITfTextInputProcessorEx, ITfTextInputProcessorExVtbl,
    ITfTextLayoutSink, ITfTextLayoutSinkVtbl, ITfThreadMgr, ITfThreadMgrEventSink,
    ITfThreadMgrEventSinkVtbl, IUnknown, IUnknownVtbl, Interface, LPARAM, RECT, S_OK, WPARAM,
    create_instance, current_thread, new_object, object_add_ref, object_data,
    object_query_interface, object_release, same_guid, variant_as_i32, variant_i32,
};
use crate::edit::{self, Atoms, Doc, same_context};
use crate::guids::{DISPLAY_CONVERTED, DISPLAY_FOCUSED, DISPLAY_INPUT};
use crate::trace::{self, Counter, Gauges, Timer};
use crate::window::CandidateWindow;
use crate::{guard, host, keys};

/// Most pieces of committed text that may wait for an edit session.
const MAX_WAITING_COMMITS: usize = 64;

/// How many edits in a row an application may refuse before tsubame stops
/// composing in that place.
const MAX_REFUSALS: u32 = 3;

// ---------------------------------------------------------------------------
// The COM object of the class
// ---------------------------------------------------------------------------

/// The object the class factory creates. It has two interfaces, so two
/// vtable pointers: the framework holds a pointer to one of the first two
/// fields, depending on which interface it asked for.
#[repr(C)]
pub struct TextService {
    processor: &'static ITfTextInputProcessorExVtbl,
    provider: &'static ITfDisplayAttributeProviderVtbl,
    references: AtomicU32,
    core: Rc<Core>,
}

impl core::fmt::Debug for TextService {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TextService").finish_non_exhaustive()
    }
}

static PROCESSOR_VTBL: ITfTextInputProcessorExVtbl = ITfTextInputProcessorExVtbl {
    base: IUnknownVtbl {
        QueryInterface: processor_query_interface,
        AddRef: processor_add_ref,
        Release: processor_release,
    },
    Activate: processor_activate,
    Deactivate: processor_deactivate,
    ActivateEx: processor_activate_ex,
};

static PROVIDER_VTBL: ITfDisplayAttributeProviderVtbl = ITfDisplayAttributeProviderVtbl {
    base: IUnknownVtbl {
        QueryInterface: provider_query_interface,
        AddRef: provider_add_ref,
        Release: provider_release,
    },
    EnumDisplayAttributeInfo: provider_enumerate,
    GetDisplayAttributeInfo: provider_info,
};

impl TextService {
    /// Creates a text service and returns the interface `iid` of it.
    ///
    /// # Safety
    /// `out` must be valid for writing a pointer.
    pub unsafe fn create(iid: &GUID, out: *mut *mut c_void) -> HRESULT {
        let service = Box::into_raw(Box::new(TextService {
            processor: &PROCESSOR_VTBL,
            provider: &PROVIDER_VTBL,
            references: AtomicU32::new(1),
            core: Core::new(),
        }));
        // SAFETY: `service` is a live object with one reference, which is
        // given up again after the interface was handed out (or was not).
        unsafe {
            let hr = (*service).query(iid, out);
            TextService::release(service);
            hr
        }
    }

    /// # Safety
    /// `out` must be valid for writing a pointer.
    unsafe fn query(&self, iid: &GUID, out: *mut *mut c_void) -> HRESULT {
        let pointer: *const c_void = if same_guid(iid, &IID_IUNKNOWN)
            || same_guid(iid, &ITfTextInputProcessor::IID)
            || same_guid(iid, &ITfTextInputProcessorEx::IID)
        {
            (&raw const self.processor).cast()
        } else if same_guid(iid, &ITfDisplayAttributeProvider::IID) {
            (&raw const self.provider).cast()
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
    /// `service` must be a live object created by [`TextService::create`]
    /// and the caller must own the reference it gives up.
    unsafe fn release(service: *const TextService) -> u32 {
        // SAFETY: the caller's promise: the object is live.
        let object = unsafe { &*service };
        let remaining = object.references.fetch_sub(1, Ordering::AcqRel) - 1;
        let home = object.core.thread;
        // Like `com::Object`: destroyed on its own thread or not at all.
        if remaining == 0 && home == current_thread() {
            guard::run((), || {
                // SAFETY: the last reference is gone; the object was
                // allocated as a `Box` by `create`.
                let service = unsafe { Box::from_raw(service.cast_mut()) };
                service.core.deactivate();
            });
        }
        remaining
    }

    /// The object behind a pointer to its first interface.
    ///
    /// # Safety
    /// `this` must be the `ITfTextInputProcessorEx` pointer of a live
    /// object.
    unsafe fn from_processor<'a>(this: *mut c_void) -> &'a TextService {
        // SAFETY: the first interface pointer is the object's address.
        unsafe { &*this.cast::<TextService>() }
    }

    /// The object behind a pointer to its second interface.
    ///
    /// # Safety
    /// `this` must be the `ITfDisplayAttributeProvider` pointer of a live
    /// object.
    unsafe fn from_provider<'a>(this: *mut c_void) -> &'a TextService {
        // SAFETY: the second interface pointer is the address of the
        // `provider` field; stepping back by its offset gives the object.
        unsafe {
            &*this
                .cast::<u8>()
                .sub(offset_of!(TextService, provider))
                .cast::<TextService>()
        }
    }
}

unsafe extern "system" fn processor_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract for `this`; the pointers were checked.
    unsafe { TextService::from_processor(this).query(&*iid, out) }
}

unsafe extern "system" fn processor_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    unsafe { TextService::from_processor(this) }
        .references
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn processor_release(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    unsafe { TextService::release(TextService::from_processor(this)) }
}

unsafe extern "system" fn provider_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM's contract for `this`; the pointers were checked.
    unsafe { TextService::from_provider(this).query(&*iid, out) }
}

unsafe extern "system" fn provider_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    unsafe { TextService::from_provider(this) }
        .references
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn provider_release(this: *mut c_void) -> u32 {
    // SAFETY: COM's contract for `this`.
    unsafe { TextService::release(TextService::from_provider(this)) }
}

unsafe extern "system" fn provider_enumerate(_this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    // SAFETY: `out` is checked by the callee.
    guard::run(E_UNEXPECTED, || unsafe { attrs::enumerate(out) })
}

unsafe extern "system" fn provider_info(
    _this: *mut c_void,
    guid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: the pointers are checked by the callee.
    guard::run(E_UNEXPECTED, || unsafe { attrs::info(guid, out) })
}

/// Runs `body` with the core of a text service, on its own thread only.
///
/// # Safety
/// `this` must be the `ITfTextInputProcessorEx` pointer of a live object.
unsafe fn with_service(this: *mut c_void, body: impl FnOnce(&Rc<Core>) -> HRESULT) -> HRESULT {
    guard::run(E_UNEXPECTED, || {
        // SAFETY: the caller's promise.
        let core = &unsafe { TextService::from_processor(this) }.core;
        if core.thread != current_thread() {
            trace::count(Counter::WrongThread);
            return E_UNEXPECTED;
        }
        let core = Rc::clone(core);
        body(&core)
    })
}

unsafe extern "system" fn processor_activate(
    this: *mut c_void,
    thread_manager: *mut c_void,
    client: u32,
) -> HRESULT {
    // SAFETY: same contract as the extended method.
    unsafe { processor_activate_ex(this, thread_manager, client, 0) }
}

unsafe extern "system" fn processor_activate_ex(
    this: *mut c_void,
    thread_manager: *mut c_void,
    client: u32,
    flags: u32,
) -> HRESULT {
    // SAFETY: COM's contract for `this`; `thread_manager` is null or a
    // live thread manager that the framework owns.
    unsafe {
        with_service(this, |core| {
            match ITfThreadMgr::from_borrowed(thread_manager) {
                Some(thread_manager) => core.activate(thread_manager, client, flags),
                None => E_INVALIDARG,
            }
        })
    }
}

unsafe extern "system" fn processor_deactivate(this: *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        with_service(this, |core| {
            core.deactivate();
            S_OK
        })
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// What an edit session is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// Make the document show what the state machine says (read-write).
    Sync,
    /// Find out what may be done in the document (read-only).
    Inspect,
    /// Move the candidate window to where the text is now (read-only).
    Place,
}

/// The answer given when a key was tested.
#[derive(Clone, Copy)]
struct Tested {
    wparam: WPARAM,
    lparam: LPARAM,
    eaten: bool,
}

struct State {
    /// The framework's thread manager; `None` while not activated.
    thread_manager: Option<ITfThreadMgr>,
    /// Our client identifier on this thread.
    client: u32,
    /// Activated on a secure desktop: never compose.
    secure: bool,
    machine: Machine,
    engine: HostEngine,
    atoms: Atoms,
    thread_sink: Option<(ITfSource, u32)>,
    keystrokes: Option<ITfKeystrokeMgr>,
    /// The compartment that holds Japanese/direct input for this thread.
    mode: Option<ITfCompartment>,
    mode_sink: Option<(ITfSource, u32)>,
    /// The document that has the focus.
    focus: Option<ITfContext>,
    /// Whether the policy of `focus` has been established. Until it has,
    /// the policy is `Disabled`.
    policy_known: bool,
    layout_sink: Option<(ITfSource, u32)>,
    /// The composition that is open in a document, if any.
    doc: Option<Doc>,
    /// Final text that waits for an edit session, with its document.
    commits: Vec<(ITfContext, Vec<u16>)>,
    window: Option<CandidateWindow>,
    /// Where the focused text last was.
    anchor: Option<RECT>,
    /// The application could not say where the text is; it will announce a
    /// layout change when it can.
    awaiting_layout: bool,
    /// An edit session of ours is running.
    syncing: bool,
    tested: Option<Tested>,
    /// Edits the application refused in a row.
    refusals: u32,
    /// Whether this thread has the keyboard.
    foreground: bool,
}

/// The state of one text service instance, shared with its sinks.
pub struct Core {
    /// The thread the service belongs to.
    thread: u32,
    state: RefCell<State>,
}

impl core::fmt::Debug for Core {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Core")
            .field("thread", &self.thread)
            .finish_non_exhaustive()
    }
}

/// Gives up a reference to a COM object held as a raw pointer.
fn release(raw: *mut c_void) {
    // SAFETY: every caller passes a pointer it owns one reference to.
    drop(unsafe { IUnknown::from_raw(raw) });
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn top_context(document: &ITfDocumentMgr) -> Option<ITfContext> {
    let mut raw = ptr::null_mut();
    // SAFETY: the out-pointer is valid; a returned context comes with a
    // reference for us.
    unsafe {
        if document.GetTop(&mut raw) < 0 {
            return None;
        }
        ITfContext::from_raw(raw)
    }
}

/// The framework's category manager, which also hands out the numbers for
/// display attributes.
fn category_manager() -> Option<ITfCategoryMgr> {
    type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
    // The framework can run where COM is not initialized, and
    // `CoCreateInstance` fails there. Its own DLL exports a function that
    // does the same without COM; it is necessarily loaded, since it is what
    // called us. It is looked up by name rather than imported so that a
    // Windows without it costs the underlines, not the whole input method.
    // SAFETY: the names are NUL-terminated. The function, if present, has
    // the signature documented in msctf.h (one out-pointer, HRESULT).
    unsafe {
        let module = GetModuleHandleW(crate::com::wide("msctf.dll").as_ptr());
        if !module.is_null()
            && let Some(function) = GetProcAddress(module, c"TF_CreateCategoryMgr".as_ptr().cast())
        {
            let create: Create = core::mem::transmute(function);
            let mut raw = ptr::null_mut();
            if create(&mut raw) >= 0
                && let Some(manager) = ITfCategoryMgr::from_raw(raw)
            {
                return Some(manager);
            }
        }
    }
    create_instance(&CLSID_TF_CategoryMgr).ok()
}

fn register_atoms() -> Atoms {
    let Some(manager) = category_manager() else {
        return Atoms::default();
    };
    let atom = |guid: &GUID| {
        let mut atom = 0;
        // SAFETY: both pointers are valid for the call.
        if unsafe { manager.RegisterGUID(guid, &mut atom) } >= 0 {
            atom
        } else {
            0
        }
    };
    Atoms {
        input: atom(&DISPLAY_INPUT),
        converted: atom(&DISPLAY_CONVERTED),
        focused: atom(&DISPLAY_FOCUSED),
    }
}

/// Japanese (true) or direct input as the compartment has it; `None` if it
/// was never set.
fn read_mode(compartment: &ITfCompartment) -> Option<bool> {
    let mut value = VARIANT::default();
    // SAFETY: the VARIANT is initialized and cleared after use.
    unsafe {
        let hr = compartment.GetValue(&mut value);
        let open = variant_as_i32(&value).map(|number| number != 0);
        VariantClear(&mut value);
        if hr == S_OK { open } else { None }
    }
}

fn write_mode(compartment: &ITfCompartment, client: u32, open: bool) {
    let value = variant_i32(i32::from(open));
    // SAFETY: the VARIANT holds a plain integer and outlives the call.
    unsafe {
        compartment.SetValue(client, &value);
    }
}

/// Where the system caret of this thread is, in screen coordinates. A
/// fallback for applications that cannot say where their text is.
fn caret_rectangle() -> Option<RECT> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is initialized with its size; the points are
    // valid for the conversions.
    unsafe {
        if GetGUIThreadInfo(current_thread(), &mut info) == 0 || info.hwndCaret.is_null() {
            return None;
        }
        let mut top_left = POINT {
            x: info.rcCaret.left,
            y: info.rcCaret.top,
        };
        let mut bottom_right = POINT {
            x: info.rcCaret.right,
            y: info.rcCaret.bottom,
        };
        if ClientToScreen(info.hwndCaret, &mut top_left) == 0
            || ClientToScreen(info.hwndCaret, &mut bottom_right) == 0
        {
            return None;
        }
        Some(RECT {
            left: top_left.x,
            top: top_left.y,
            right: bottom_right.x,
            bottom: bottom_right.y,
        })
    }
}

/// The last resort for placing the candidate window: the bottom left
/// corner of the window the document is shown in.
fn window_corner(context: &ITfContext) -> Option<RECT> {
    let window = edit::window_of(context)?;
    let mut frame = RECT::default();
    // SAFETY: the out-pointer is valid.
    if unsafe { GetWindowRect(window, &mut frame) } == 0 {
        return None;
    }
    Some(RECT {
        left: frame.left,
        top: frame.bottom - 1,
        right: frame.left + 1,
        bottom: frame.bottom,
    })
}

impl State {
    fn is_focus(&self, context: &ITfContext) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|focus| same_context(focus, context))
    }

    fn publish(&self) {
        trace::gauges(Gauges {
            link: self.engine.link().state(),
            engine: self.machine.engine_available(),
            open: self.machine.is_open(),
            phase: self.machine.phase(),
            policy: self.machine.policy(),
        });
    }
}

impl Core {
    fn new() -> Rc<Core> {
        Rc::new(Core {
            thread: current_thread(),
            state: RefCell::new(State {
                thread_manager: None,
                client: 0,
                secure: false,
                machine: Machine::new(true),
                engine: HostEngine::new(host::link_options()),
                atoms: Atoms::default(),
                thread_sink: None,
                keystrokes: None,
                mode: None,
                mode_sink: None,
                focus: None,
                policy_known: false,
                layout_sink: None,
                doc: None,
                commits: Vec::new(),
                window: None,
                anchor: None,
                awaiting_layout: false,
                syncing: false,
                tested: None,
                refusals: 0,
                foreground: true,
            }),
        })
    }

    /// The state, unless it is in use further up the call stack.
    fn borrow(&self) -> Option<RefMut<'_, State>> {
        match self.state.try_borrow_mut() {
            Ok(state) => Some(state),
            Err(_) => {
                trace::count(Counter::Reentered);
                None
            }
        }
    }

    /// The state, if the service is activated and the state is free.
    fn active(&self) -> Option<RefMut<'_, State>> {
        self.borrow().filter(|state| state.thread_manager.is_some())
    }

    // -- Activation ---------------------------------------------------------

    fn activate(self: &Rc<Self>, thread_manager: ITfThreadMgr, client: u32, flags: u32) -> HRESULT {
        // Activated twice without a deactivation in between: start afresh.
        self.deactivate();
        trace::count(Counter::Activations);

        // The key event sink is the one thing the service cannot do
        // without.
        let Ok(keystrokes) = thread_manager.cast::<ITfKeystrokeMgr>() else {
            return E_FAIL;
        };
        let sink = new_object(KeySink(Rc::clone(self)));
        // SAFETY: `sink` is a live ITfKeyEventSink; the framework takes its
        // own reference, ours is given up right after.
        let advised = unsafe { keystrokes.AdviseKeyEventSink(client, sink, 1) };
        release(sink);
        if advised < 0 {
            trace::note("the key event sink was refused", i64::from(advised));
            return E_FAIL;
        }

        let thread_sink = thread_manager.cast::<ITfSource>().ok().and_then(|source| {
            let sink = new_object(ThreadSink(Rc::clone(self)));
            let mut cookie = 0;
            // SAFETY: as above, for an ITfThreadMgrEventSink.
            let hr = unsafe { source.AdviseSink(&ITfThreadMgrEventSink::IID, sink, &mut cookie) };
            release(sink);
            (hr >= 0).then_some((source, cookie))
        });

        // Japanese or direct input is kept in a compartment of the thread,
        // where the system and other components can see and change it.
        let mode = thread_manager
            .cast::<ITfCompartmentMgr>()
            .ok()
            .and_then(|manager| {
                let mut raw = ptr::null_mut();
                // SAFETY: the identifier and out-pointer are valid; the
                // compartment comes with a reference for us.
                unsafe {
                    if manager.GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, &mut raw) < 0 {
                        return None;
                    }
                    ITfCompartment::from_raw(raw)
                }
            });
        // Activation starts in Japanese input, whatever the compartment was
        // left at (the system leaves it closed on a thread that began with
        // a keyboard layout, and another input method leaves its own
        // state). There is no mode indicator yet, so a text service that
        // came up in direct input would look as if it did nothing.
        if let Some(compartment) = &mode
            && read_mode(compartment) != Some(true)
        {
            write_mode(compartment, client, true);
        }
        let open = true;
        let mode_sink = mode
            .as_ref()
            .and_then(|compartment| compartment.cast::<ITfSource>().ok())
            .and_then(|source| {
                let sink = new_object(ModeSink(Rc::clone(self)));
                let mut cookie = 0;
                // SAFETY: as above, for an ITfCompartmentEventSink.
                let hr =
                    unsafe { source.AdviseSink(&ITfCompartmentEventSink::IID, sink, &mut cookie) };
                release(sink);
                (hr >= 0).then_some((source, cookie))
            });
        let atoms = register_atoms();

        {
            let Some(mut state) = self.borrow() else {
                return E_UNEXPECTED;
            };
            state.thread_manager = Some(thread_manager.clone());
            state.client = client;
            state.secure = flags & TF_TMAE_SECUREMODE != 0;
            state.machine = Machine::new(open);
            state.atoms = atoms;
            state.keystrokes = Some(keystrokes);
            state.thread_sink = thread_sink;
            state.mode = mode;
            state.mode_sink = mode_sink;
            state.foreground = true;
        }

        // The focus may already be somewhere.
        let mut raw = ptr::null_mut();
        // SAFETY: the out-pointer is valid; a returned document manager
        // comes with a reference for us.
        let document = unsafe {
            if thread_manager.GetFocus(&mut raw) >= 0 {
                ITfDocumentMgr::from_raw(raw)
            } else {
                None
            }
        };
        self.focus_document(document);
        S_OK
    }

    fn deactivate(&self) {
        let Some(mut guard) = self.borrow() else {
            return;
        };
        let state = &mut *guard;
        if state.thread_manager.is_none() {
            return;
        }
        trace::count(Counter::Deactivations);
        if state.machine.phase() != Phase::Idle {
            // The text stays in the document as it is displayed.
            let _ = state.machine.composition_terminated(&mut state.engine);
        }
        let client = state.client;
        let thread_manager = state.thread_manager.take();
        let thread_sink = state.thread_sink.take();
        let keystrokes = state.keystrokes.take();
        let mode = state.mode.take();
        let mode_sink = state.mode_sink.take();
        let layout_sink = state.layout_sink.take();
        let focus = state.focus.take();
        let doc = state.doc.take();
        let window = state.window.take();
        let commits = core::mem::take(&mut state.commits);
        // A new engine: dropping the old one closes its connection.
        let engine = core::mem::replace(&mut state.engine, HostEngine::new(host::link_options()));
        state.machine = Machine::new(true);
        state.policy_known = false;
        state.tested = None;
        state.anchor = None;
        state.awaiting_layout = false;
        drop(guard);

        // SAFETY: the cookies and the client identifier are the ones the
        // sinks were installed with.
        unsafe {
            for (source, cookie) in [thread_sink, mode_sink, layout_sink].into_iter().flatten() {
                source.UnadviseSink(cookie);
            }
            if let Some(keystrokes) = &keystrokes {
                keystrokes.UnadviseKeyEventSink(client);
            }
        }
        drop((
            window,
            doc,
            commits,
            focus,
            mode,
            keystrokes,
            engine,
            thread_manager,
        ));
    }

    // -- Focus ---------------------------------------------------------------

    fn focus_document(self: &Rc<Self>, document: Option<ITfDocumentMgr>) {
        let context = document.as_ref().and_then(top_context);
        self.focus_context(context);
    }

    /// Looks up where the focus is and follows it there.
    fn refocus(self: &Rc<Self>) {
        let Some(thread_manager) = self.active().and_then(|state| state.thread_manager.clone())
        else {
            return;
        };
        let mut raw = ptr::null_mut();
        // SAFETY: as in `activate`.
        let document = unsafe {
            if thread_manager.GetFocus(&mut raw) >= 0 {
                ITfDocumentMgr::from_raw(raw)
            } else {
                None
            }
        };
        self.focus_document(document);
    }

    /// The focus is in `new` now (or nowhere).
    fn focus_context(self: &Rc<Self>, new: Option<ITfContext>) {
        let started = Instant::now();
        let (flush, old_sink, moved) = {
            let Some(mut guard) = self.active() else {
                return;
            };
            let state = &mut *guard;
            let same = match (&state.focus, &new) {
                (Some(old), Some(new)) => same_context(old, new),
                (None, None) => true,
                _ => false,
            };
            if same && state.machine.phase() != Phase::Idle {
                // Told again about the place we are composing in.
                return;
            }
            let mut flush = None;
            let mut old_sink = None;
            if !same {
                trace::count(Counter::FocusChanges);
                let home = state
                    .doc
                    .as_ref()
                    .map(|doc| doc.context.clone())
                    .or_else(|| state.focus.clone());
                if state.machine.phase() != Phase::Idle {
                    // Leaving a composition behind: commit it where it is.
                    let out = state.machine.finish(&mut state.engine);
                    if let (Some(text), Some(home)) = (out.commit, &home) {
                        state.commits.push((home.clone(), utf16(&text)));
                    }
                    flush = home;
                } else if state.doc.is_some() {
                    flush = home;
                }
                old_sink = state.layout_sink.take();
                state.focus = new.clone();
                state.anchor = None;
                state.awaiting_layout = false;
                state.tested = None;
                state.refusals = 0;
                if let Some(window) = &state.window {
                    window.hide();
                }
            }
            // Until the new place has been looked at, nothing is composed
            // there: a password field must not see one converted key.
            state.policy_known = false;
            let _ = state.machine.enter(Policy::Disabled, &mut state.engine);
            state.publish();
            (flush, old_sink, !same)
        };

        if let Some((source, cookie)) = old_sink {
            // SAFETY: the cookie is the one the sink was installed with.
            unsafe {
                source.UnadviseSink(cookie);
            }
        }
        if let Some(home) = flush {
            self.request(&home, Purpose::Sync);
        }
        match &new {
            Some(context) => {
                if moved {
                    self.watch_layout(context);
                }
                self.inspect(context);
            }
            None => self.settle(None, Policy::Disabled),
        }
        trace::time(Timer::Focus, started.elapsed());
    }

    /// Asks to be told when the layout of `context` changes.
    fn watch_layout(self: &Rc<Self>, context: &ITfContext) {
        let Ok(source) = context.cast::<ITfSource>() else {
            return;
        };
        let sink = new_object(LayoutSink(Rc::clone(self)));
        let mut cookie = 0;
        // SAFETY: `sink` is a live ITfTextLayoutSink; the framework takes
        // its own reference.
        let hr = unsafe { source.AdviseSink(&ITfTextLayoutSink::IID, sink, &mut cookie) };
        release(sink);
        if hr < 0 {
            return;
        }
        let stale = match self.active() {
            Some(mut state) if state.is_focus(context) => {
                state.layout_sink.replace((source, cookie))
            }
            // The focus has moved on meanwhile.
            _ => Some((source, cookie)),
        };
        if let Some((source, cookie)) = stale {
            // SAFETY: the cookie belongs to this source.
            unsafe {
                source.UnadviseSink(cookie);
            }
        }
    }

    /// Establishes what may be done in `context`.
    fn inspect(self: &Rc<Self>, context: &ITfContext) {
        let secure = match self.active() {
            Some(state) => state.secure,
            None => return,
        };
        if secure || edit::is_closed_to_input(context) {
            self.settle(Some(context), Policy::Disabled);
        } else {
            // Reading the input scopes needs a read lock on the document.
            // If it is refused the policy stays unknown, which means
            // disabled, and the next key asks again.
            self.request(context, Purpose::Inspect);
        }
    }

    /// Records the policy of the place that has the focus, if that is
    /// still `context`.
    fn settle(&self, context: Option<&ITfContext>, policy: Policy) {
        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        let current = match (context, &state.focus) {
            (Some(context), Some(focus)) => same_context(context, focus),
            (None, None) => true,
            _ => false,
        };
        if !current || state.machine.phase() != Phase::Idle {
            return;
        }
        state.policy_known = true;
        trace::count(match policy {
            Policy::Normal => Counter::PolicyNormal,
            Policy::Private => Counter::PolicyPrivate,
            Policy::Disabled => Counter::PolicyDisabled,
        });
        let _ = state.machine.enter(policy, &mut state.engine);
        state.publish();
    }

    // -- Keys -----------------------------------------------------------------

    /// Makes sure the service is looking at the document the key is for,
    /// and knows what may be done there.
    fn follow(self: &Rc<Self>, context: *mut c_void) {
        let (matches, known, focus) = match self.active() {
            Some(state) => (
                match &state.focus {
                    Some(focus) => focus.is(context),
                    None => context.is_null(),
                },
                state.policy_known,
                state.focus.clone(),
            ),
            None => return,
        };
        if !matches {
            // SAFETY: the framework passes null or a live context that it
            // keeps alive for the duration of the call.
            let context = unsafe { ITfContext::from_borrowed(context) };
            self.focus_context(context);
        } else if !known && let Some(focus) = focus {
            self.inspect(&focus);
        }
    }

    /// `OnTestKeyDown`: would this key be consumed?
    fn test_key(self: &Rc<Self>, context: *mut c_void, wparam: WPARAM, lparam: LPARAM) -> bool {
        if guard::poisoned() {
            return false;
        }
        let started = Instant::now();
        let event = keys::event(wparam, lparam);
        self.follow(context);
        let Some(mut state) = self.active() else {
            return false;
        };
        let eaten = state.machine.would_eat(&event);
        state.tested = Some(Tested {
            wparam,
            lparam,
            eaten,
        });
        drop(state);
        trace::time(Timer::KeyTest, started.elapsed());
        eaten
    }

    /// `OnKeyDown`: the key itself.
    fn key_down(self: &Rc<Self>, context: *mut c_void, wparam: WPARAM, lparam: LPARAM) -> bool {
        if guard::poisoned() {
            return false;
        }
        let started = Instant::now();
        trace::count(Counter::Keys);
        let event = keys::event(wparam, lparam);
        // What was answered when this very key was tested, if it was.
        let promised = match self.active() {
            Some(mut state) => state
                .tested
                .take()
                .filter(|tested| tested.wparam == wparam && tested.lparam == lparam)
                .map(|tested| tested.eaten),
            None => return false,
        };
        match promised {
            Some(false) => return false,
            Some(true) => {}
            // Not tested first: this is the first we hear of the key.
            None => self.follow(context),
        }
        let Some(mut guard) = self.active() else {
            return promised.unwrap_or(false);
        };
        let state = &mut *guard;
        if !state.machine.would_eat(&event) {
            if promised == Some(true) {
                // Something changed between the two calls. The promise is
                // kept; the key does nothing.
                trace::count(Counter::KeysSwallowed);
                return true;
            }
            return false;
        }
        let out = state.machine.key_down(&event, &mut state.engine);
        trace::count(Counter::KeysEaten);
        self.apply(guard, out);
        trace::time(Timer::KeyDown, started.elapsed());
        true
    }

    /// A key was released. Never consumed.
    fn key_up(&self) {
        if guard::poisoned() {
            return;
        }
        if let Some(mut guard) = self.active() {
            let state = &mut *guard;
            state.tested = None;
            state.machine.key_up(&mut state.engine);
            state.publish();
        }
    }

    /// Carries out what the state machine decided: queue final text,
    /// publish a mode change, and ask for an edit session that brings the
    /// document up to date.
    fn apply(self: &Rc<Self>, mut guard: RefMut<'_, State>, out: Outcome) {
        let state = &mut *guard;
        let home = state
            .doc
            .as_ref()
            .map(|doc| doc.context.clone())
            .or_else(|| state.focus.clone());
        let mut edit = out.changed;
        if let (Some(text), Some(home)) = (&out.commit, &home) {
            if state.commits.len() >= MAX_WAITING_COMMITS {
                state.commits.remove(0);
            }
            state.commits.push((home.clone(), utf16(text)));
            edit = true;
        }
        let mode = if out.mode_changed {
            state
                .mode
                .clone()
                .map(|compartment| (compartment, state.client, state.machine.is_open()))
        } else {
            None
        };
        state.publish();
        drop(guard);

        if let Some((compartment, client, open)) = mode {
            // This calls our own compartment sink, which finds the state
            // machine already in the new mode and does nothing.
            write_mode(&compartment, client, open);
        }
        if edit && let Some(home) = home {
            self.request(&home, Purpose::Sync);
        }
    }

    /// The mode compartment changed: follow it, unless the change is our
    /// own.
    fn mode_changed(self: &Rc<Self>) {
        let Some(compartment) = self.active().and_then(|state| state.mode.clone()) else {
            return;
        };
        let Some(open) = read_mode(&compartment) else {
            return;
        };
        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        if state.machine.is_open() == open {
            return;
        }
        let mut out = state.machine.set_open(open, &mut state.engine);
        // The compartment already has the new value.
        out.mode_changed = false;
        self.apply(guard, out);
    }

    /// This thread got or lost the keyboard.
    fn foreground_changed(self: &Rc<Self>, foreground: bool) {
        let focus = {
            let Some(mut state) = self.active() else {
                return;
            };
            state.foreground = foreground;
            if !foreground {
                if let Some(window) = &state.window {
                    window.hide();
                }
                return;
            }
            if state.machine.candidates().is_none() {
                return;
            }
            state.focus.clone()
        };
        if let Some(focus) = focus {
            self.request(&focus, Purpose::Place);
        }
    }

    // -- Edit sessions ----------------------------------------------------------

    /// Asks the application for an edit session on `context`. The session
    /// runs inside this call if the application grants it at once, later
    /// otherwise. Returns whether it was granted or queued.
    fn request(self: &Rc<Self>, context: &ITfContext, purpose: Purpose) -> bool {
        let client = match self.active() {
            Some(state) => state.client,
            None => return false,
        };
        let session = new_object(EditSession {
            core: Rc::clone(self),
            context: context.clone(),
            purpose,
        });
        let flags = match purpose {
            Purpose::Sync => TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
            Purpose::Inspect | Purpose::Place => TF_ES_ASYNCDONTCARE | TF_ES_READ,
        };
        let mut result = E_FAIL;
        // SAFETY: `session` is a live ITfEditSession; the framework takes
        // its own reference if it keeps the session for later. `result` is
        // valid for writes.
        let hr = unsafe { context.RequestEditSession(client, session, flags, &mut result) };
        release(session);
        let granted = hr >= 0 && result >= 0;
        if !granted {
            trace::count(Counter::EditsRefused);
            trace::note(
                "an edit session was refused",
                i64::from(if hr < 0 { hr } else { result }),
            );
            if purpose == Purpose::Sync {
                self.refused(context);
            }
        }
        granted
    }

    /// The application would not let us edit `context`. After a few
    /// refusals in a row tsubame stops composing there: keys pass through
    /// as direct input until the focus moves.
    fn refused(&self, context: &ITfContext) {
        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        state.refusals += 1;
        if state.refusals < MAX_REFUSALS {
            return;
        }
        state
            .commits
            .retain(|(home, _)| !same_context(home, context));
        if state
            .doc
            .as_ref()
            .is_some_and(|doc| same_context(&doc.context, context))
        {
            state.doc = None;
        }
        if state.is_focus(context) {
            state.policy_known = true;
            let _ = state.machine.enter(Policy::Disabled, &mut state.engine);
            if let Some(window) = &state.window {
                window.hide();
            }
            state.publish();
        }
    }

    /// Runs inside an edit session; `ec` is its cookie.
    fn edit(self: &Rc<Self>, ec: u32, context: &ITfContext, purpose: Purpose) {
        let started = Instant::now();
        trace::count(Counter::EditSessions);
        match purpose {
            Purpose::Sync => self.sync(ec, context),
            Purpose::Inspect => {
                let policy = edit::policy(ec, context);
                self.settle(Some(context), policy);
            }
            Purpose::Place => {
                let (doc, focused) = match self.active() {
                    Some(state) => (
                        state
                            .doc
                            .clone()
                            .filter(|doc| same_context(&doc.context, context)),
                        state.is_focus(context),
                    ),
                    None => return,
                };
                self.place_window(ec, context, doc.as_ref(), focused);
            }
        }
        trace::time(Timer::Edit, started.elapsed());
    }

    /// Forgets `doc` as the open composition, before it is ended.
    fn forget(&self, doc: &Doc) {
        if let Some(mut state) = self.borrow()
            && state
                .doc
                .as_ref()
                .is_some_and(|open| open.composition.as_raw() == doc.composition.as_raw())
        {
            state.doc = None;
        }
    }

    /// Starts a composition at the cursor of `context` and records it.
    fn open(self: &Rc<Self>, ec: u32, context: &ITfContext) -> Option<Doc> {
        let sink = new_object(CompositionSink(Rc::clone(self)));
        // SAFETY: `sink` is a live ITfCompositionSink; the framework takes
        // its own reference.
        let started = unsafe { edit::start_composition(ec, context, sink) };
        release(sink);
        match started {
            Ok(composition) => {
                trace::count(Counter::CompositionsStarted);
                let doc = Doc {
                    context: context.clone(),
                    composition,
                };
                // Recorded at once: from here on the application can end
                // the composition, and the sink must recognize it.
                self.borrow()?.doc = Some(doc.clone());
                Some(doc)
            }
            Err(hr) => {
                trace::count(Counter::EditFailures);
                trace::note("a composition could not be started", i64::from(hr));
                None
            }
        }
    }

    /// Makes the document `context` show what the state machine says:
    /// final text first, then the composition, then the candidate window.
    fn sync(self: &Rc<Self>, ec: u32, context: &ITfContext) {
        let (commits, mut doc, focused, preedit, atoms) = {
            let Some(mut guard) = self.active() else {
                return;
            };
            let state = &mut *guard;
            state.refusals = 0;
            state.syncing = true;
            let (mine, others): (Vec<_>, Vec<_>) = core::mem::take(&mut state.commits)
                .into_iter()
                .partition(|(home, _)| same_context(home, context));
            state.commits = others;
            let doc = state
                .doc
                .clone()
                .filter(|doc| same_context(&doc.context, context));
            let focused = state.is_focus(context);
            let preedit = if focused {
                state.machine.preedit()
            } else {
                None
            };
            (mine, doc, focused, preedit, state.atoms)
        };

        for (_, text) in &commits {
            trace::count(Counter::Commits);
            // Final text replaces the composition it came from, if that is
            // still open; otherwise it goes in at the cursor.
            let placed = match doc.take() {
                Some(open) => {
                    self.forget(&open);
                    edit::finish(ec, &open, Some(text))
                        .or_else(|_| edit::insert_text(ec, context, text))
                }
                None => edit::insert_text(ec, context, text),
            };
            if let Err(hr) = placed {
                trace::count(Counter::EditFailures);
                trace::note("committed text could not be inserted", i64::from(hr));
            }
        }

        let mut failed = false;
        match (&preedit, focused) {
            (Some(preedit), true) => {
                if doc.is_none() {
                    doc = self.open(ec, context);
                }
                let shown = doc
                    .as_ref()
                    .is_some_and(|open| edit::render(ec, open, preedit, atoms).is_ok());
                if !shown {
                    // The composition is unusable (the application ended
                    // it without telling, perhaps). Try once with a new
                    // one.
                    if let Some(open) = doc.take() {
                        self.forget(&open);
                        let _ = edit::finish(ec, &open, None);
                    }
                    doc = self.open(ec, context);
                    failed = !doc
                        .as_ref()
                        .is_some_and(|open| edit::render(ec, open, preedit, atoms).is_ok());
                }
            }
            // Nothing is being composed here any more.
            (None, true) => {
                if let Some(open) = doc.take() {
                    self.forget(&open);
                    // Without final text the composition was cancelled:
                    // its text goes away.
                    let _ = edit::finish(ec, &open, Some(&[]));
                }
            }
            // The focus has left: what is displayed stays.
            (_, false) => {
                if let Some(open) = doc.take() {
                    self.forget(&open);
                    let _ = edit::finish(ec, &open, None);
                }
            }
        }

        self.place_window(ec, context, doc.as_ref(), focused);
        if let Some(mut state) = self.borrow() {
            state.syncing = false;
        }
        if failed {
            trace::count(Counter::EditFailures);
            // Treated like a refused edit: an application that will not
            // take a composition gets direct input.
            self.refused(context);
        }
    }

    /// Shows, moves or hides the candidate window.
    fn place_window(&self, ec: u32, context: &ITfContext, doc: Option<&Doc>, focused: bool) {
        let (page, span, window, previous) = {
            let Some(mut state) = self.active() else {
                return;
            };
            let page = if focused && state.foreground {
                state.machine.candidates()
            } else {
                None
            };
            let span = state.machine.preedit().map(|preedit| preedit.focus_utf16());
            // Taken out while it is used, so that nothing that happens
            // while the window is moved finds the state borrowed.
            (page, span, state.window.take(), state.anchor)
        };

        let mut anchor = previous;
        let mut awaiting = false;
        let window = match (page, doc, span) {
            (Some(page), Some(doc), Some((start, end))) => {
                match edit::text_rectangle(ec, doc, start, end) {
                    Ok(rectangle) => anchor = Some(rectangle),
                    Err(hr) => {
                        // The application has not laid the text out yet (or
                        // cannot say). Use the best position known and move
                        // when it announces a layout change.
                        trace::count(Counter::NoLayout);
                        trace::note("no layout for the composition", i64::from(hr));
                        awaiting = true;
                        anchor = previous
                            .or_else(caret_rectangle)
                            .or_else(|| window_corner(context));
                    }
                }
                let window = window.or_else(CandidateWindow::create);
                if let (Some(window), Some(anchor)) = (&window, anchor) {
                    window.show(&page, anchor);
                }
                window
            }
            _ => {
                if let Some(window) = &window {
                    window.hide();
                }
                window
            }
        };

        if let Some(mut state) = self.borrow() {
            // If another window was created meanwhile, this one replaces
            // it and the other is destroyed.
            state.window = window;
            state.anchor = anchor;
            state.awaiting_layout = awaiting;
        }
    }

    /// The application says the layout of `context` changed.
    fn layout_changed(self: &Rc<Self>, context: *mut c_void) {
        let focus = {
            let Some(state) = self.active() else {
                return;
            };
            let showing = state
                .window
                .as_ref()
                .is_some_and(CandidateWindow::is_visible);
            // During our own edit the window is placed at the end anyway.
            let wanted = state.awaiting_layout || (showing && !state.syncing);
            match &state.focus {
                Some(focus)
                    if wanted && focus.is(context) && state.machine.candidates().is_some() =>
                {
                    focus.clone()
                }
                _ => return,
            }
        };
        self.request(&focus, Purpose::Place);
    }

    /// The application ended our composition (a click elsewhere, for
    /// example). `ec` is a write cookie for the occasion.
    fn composition_terminated(&self, ec: u32, composition: *mut c_void) {
        let doc = {
            let Some(mut guard) = self.borrow() else {
                return;
            };
            let state = &mut *guard;
            // Only the composition on record: one that we are ending
            // ourselves has been forgotten before, and is not news.
            if !state
                .doc
                .as_ref()
                .is_some_and(|doc| doc.composition.is(composition))
            {
                return;
            }
            trace::count(Counter::CompositionsTerminated);
            let doc = state.doc.take();
            let _ = state.machine.composition_terminated(&mut state.engine);
            state.awaiting_layout = false;
            if let Some(window) = &state.window {
                window.hide();
            }
            state.publish();
            doc
        };
        if let Some(doc) = doc {
            // The text stays; it should not keep its underline.
            edit::undecorate(ec, &doc);
        }
    }
}

// ---------------------------------------------------------------------------
// Sinks
// ---------------------------------------------------------------------------

/// Something that holds the core.
trait Holder: ComClass {
    fn core(&self) -> &Rc<Core>;
}

/// Runs `body` with the core behind a sink, on the core's own thread only
/// and with panics contained.
///
/// # Safety
/// `this` must be the interface pointer of a live object of class `T`.
unsafe fn with_core<T: Holder>(
    this: *mut c_void,
    fallback: HRESULT,
    body: impl FnOnce(&Rc<Core>, &T) -> HRESULT,
) -> HRESULT {
    guard::run(fallback, || {
        // SAFETY: the caller's promise.
        let data = unsafe { object_data::<T>(this) };
        if data.core().thread != current_thread() {
            trace::count(Counter::WrongThread);
            return fallback;
        }
        // Kept alive for the duration of the call even if the sink is
        // released in the middle of it.
        let core = Rc::clone(data.core());
        body(&core, data)
    })
}

macro_rules! sink {
    ($(#[$meta:meta])* $name:ident, $vtbl:ident, $interface:ident, { $($method:ident: $function:expr),* $(,)? }) => {
        $(#[$meta])*
        struct $name(Rc<Core>);

        impl Holder for $name {
            fn core(&self) -> &Rc<Core> {
                &self.0
            }
        }

        impl ComClass for $name {
            type Vtbl = $vtbl;
            const VTBL: &'static $vtbl = &$vtbl {
                base: IUnknownVtbl {
                    QueryInterface: object_query_interface::<$name>,
                    AddRef: object_add_ref::<$name>,
                    Release: object_release::<$name>,
                },
                $($method: $function),*
            };
            const IIDS: &'static [GUID] = &[$interface::IID];
        }
    };
}

sink!(
    /// Told when the focus moves between documents.
    ThreadSink, ITfThreadMgrEventSinkVtbl, ITfThreadMgrEventSink, {
        OnInitDocumentMgr: thread_ignore,
        OnUninitDocumentMgr: thread_ignore,
        OnSetFocus: thread_set_focus,
        OnPushContext: thread_context_changed,
        OnPopContext: thread_context_changed,
    }
);

unsafe extern "system" fn thread_ignore(_this: *mut c_void, _document: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn thread_set_focus(
    this: *mut c_void,
    focus: *mut c_void,
    _previous: *mut c_void,
) -> HRESULT {
    // SAFETY: COM's contract for `this`; `focus` is null or a live
    // document manager for the duration of the call.
    unsafe {
        with_core::<ThreadSink>(this, S_OK, |core, _| {
            core.focus_document(ITfDocumentMgr::from_borrowed(focus));
            S_OK
        })
    }
}

unsafe extern "system" fn thread_context_changed(
    this: *mut c_void,
    _context: *mut c_void,
) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        with_core::<ThreadSink>(this, S_OK, |core, _| {
            // A document got a new top context, or lost one. If it is the
            // focused document, that is a change of focus for us.
            core.refocus();
            S_OK
        })
    }
}

sink!(
    /// Told about keys.
    KeySink, ITfKeyEventSinkVtbl, ITfKeyEventSink, {
        OnSetFocus: key_set_focus,
        OnTestKeyDown: key_test_down,
        OnTestKeyUp: key_test_up,
        OnKeyDown: key_down,
        OnKeyUp: key_up,
        OnPreservedKey: key_preserved,
    }
);

unsafe extern "system" fn key_set_focus(this: *mut c_void, foreground: BOOL) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        with_core::<KeySink>(this, S_OK, |core, _| {
            core.foreground_changed(foreground != 0);
            S_OK
        })
    }
}

/// Common shape of the four key methods: the answer goes to `eaten`, which
/// says "not consumed" whenever anything at all goes wrong.
///
/// # Safety
/// `this` must be a live key sink; `eaten` null or valid for writes.
unsafe fn key_method(
    this: *mut c_void,
    eaten: *mut BOOL,
    body: impl FnOnce(&Rc<Core>) -> bool,
) -> HRESULT {
    if eaten.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked above. Written first, so that every early exit
    // leaves "not consumed".
    unsafe { *eaten = 0 };
    // SAFETY: the caller's promise for `this`; `eaten` was checked.
    unsafe {
        with_core::<KeySink>(this, S_OK, |core, _| {
            *eaten = BOOL::from(body(core));
            S_OK
        })
    }
}

unsafe extern "system" fn key_test_down(
    this: *mut c_void,
    context: *mut c_void,
    wparam: WPARAM,
    lparam: LPARAM,
    eaten: *mut BOOL,
) -> HRESULT {
    // SAFETY: COM's contract.
    unsafe { key_method(this, eaten, |core| core.test_key(context, wparam, lparam)) }
}

unsafe extern "system" fn key_down(
    this: *mut c_void,
    context: *mut c_void,
    wparam: WPARAM,
    lparam: LPARAM,
    eaten: *mut BOOL,
) -> HRESULT {
    // SAFETY: COM's contract.
    unsafe { key_method(this, eaten, |core| core.key_down(context, wparam, lparam)) }
}

unsafe extern "system" fn key_test_up(
    this: *mut c_void,
    _context: *mut c_void,
    _wparam: WPARAM,
    _lparam: LPARAM,
    eaten: *mut BOOL,
) -> HRESULT {
    // SAFETY: COM's contract.
    unsafe {
        key_method(this, eaten, |core| {
            core.key_up();
            false
        })
    }
}

unsafe extern "system" fn key_up(
    this: *mut c_void,
    _context: *mut c_void,
    _wparam: WPARAM,
    _lparam: LPARAM,
    eaten: *mut BOOL,
) -> HRESULT {
    // SAFETY: COM's contract.
    unsafe {
        key_method(this, eaten, |core| {
            core.key_up();
            false
        })
    }
}

unsafe extern "system" fn key_preserved(
    _this: *mut c_void,
    _context: *mut c_void,
    _guid: *const GUID,
    eaten: *mut BOOL,
) -> HRESULT {
    // No keys are preserved.
    if !eaten.is_null() {
        // SAFETY: checked to be non-null; COM provides a valid pointer.
        unsafe { *eaten = 0 };
    }
    S_OK
}

sink!(
    /// Told when the application ends a composition of ours.
    CompositionSink, ITfCompositionSinkVtbl, ITfCompositionSink, {
        OnCompositionTerminated: composition_terminated,
    }
);

unsafe extern "system" fn composition_terminated(
    this: *mut c_void,
    ec: u32,
    composition: *mut c_void,
) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        with_core::<CompositionSink>(this, S_OK, |core, _| {
            core.composition_terminated(ec, composition);
            S_OK
        })
    }
}

sink!(
    /// Told when Japanese/direct input is switched from outside.
    ModeSink, ITfCompartmentEventSinkVtbl, ITfCompartmentEventSink, {
        OnChange: mode_changed,
    }
);

unsafe extern "system" fn mode_changed(this: *mut c_void, id: *const GUID) -> HRESULT {
    // SAFETY: COM's contract for `this`; `id` is null or an identifier.
    unsafe {
        with_core::<ModeSink>(this, S_OK, |core, _| {
            if !id.is_null() && same_guid(&*id, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) {
                core.mode_changed();
            }
            S_OK
        })
    }
}

sink!(
    /// Told when the application lays its text out anew.
    LayoutSink, ITfTextLayoutSinkVtbl, ITfTextLayoutSink, {
        OnLayoutChange: layout_changed,
    }
);

unsafe extern "system" fn layout_changed(
    this: *mut c_void,
    context: *mut c_void,
    _code: i32,
    _view: *mut c_void,
) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        with_core::<LayoutSink>(this, S_OK, |core, _| {
            core.layout_changed(context);
            S_OK
        })
    }
}

/// An edit session: the framework calls it back with a cookie when the
/// application grants access to the document.
struct EditSession {
    core: Rc<Core>,
    context: ITfContext,
    purpose: Purpose,
}

impl Holder for EditSession {
    fn core(&self) -> &Rc<Core> {
        &self.core
    }
}

impl ComClass for EditSession {
    type Vtbl = ITfEditSessionVtbl;
    const VTBL: &'static ITfEditSessionVtbl = &ITfEditSessionVtbl {
        base: IUnknownVtbl {
            QueryInterface: object_query_interface::<EditSession>,
            AddRef: object_add_ref::<EditSession>,
            Release: object_release::<EditSession>,
        },
        DoEditSession: do_edit_session,
    };
    const IIDS: &'static [GUID] = &[ITfEditSession::IID];
}

unsafe extern "system" fn do_edit_session(this: *mut c_void, ec: u32) -> HRESULT {
    // SAFETY: COM's contract for `this`.
    unsafe {
        with_core::<EditSession>(this, E_FAIL, |core, session| {
            // Our own references, in case the session object is released
            // while it runs.
            let context = session.context.clone();
            let purpose = session.purpose;
            core.edit(ec, &context, purpose);
            S_OK
        })
    }
}
