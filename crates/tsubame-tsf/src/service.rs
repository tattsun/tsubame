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
//!
//! # Japanese or direct input
//!
//! The mode is not the service's own: it lives in two compartments of the
//! thread, where the system, the application and other components read
//! and set it. `GUID_COMPARTMENT_KEYBOARD_OPENCLOSE` says whether the
//! input method is on; `GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION`
//! says what it types when it is on. tsubame has Microsoft IME's five
//! input modes and keeps them in the second compartment with Microsoft
//! IME's bits (`modes`); Japanese input is on when the first compartment
//! is non-zero and the second does not say half-width alphanumeric, which
//! is direct input (a compartment that was never set counts as
//! hiragana). Whoever changes either compartment, tsubame follows; when
//! tsubame switches (a key, the mode button), it writes them.
//!
//! **The service starts in the mode the compartments say**, and in direct
//! input if they say nothing. See [`starting_mode`] for why.

use core::ffi::c_void;
use core::mem::offset_of;
use core::ptr;
use std::cell::{Cell, RefCell, RefMut};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use tsubame_frontend::keymap::{Action as KeyAction, Stage};
use tsubame_frontend::machine::{PAGE_SIZE, RECONVERT_CONTEXT_CHARS, Stats};
use tsubame_frontend::private::PrivateMode;
use tsubame_frontend::user_keys::UserKeys;
use tsubame_frontend::version::is_later;
use tsubame_frontend::{
    CandidatePage, HostEngine, InputMode, Key, KeyEvent, Machine, Missed, Outcome, Phase, Policy,
    Reach, SuggestionList, Surrounding,
};
use tsubame_ipc::client::LinkState;
use tsubame_ipc::proto::MAX_RECONVERT_BYTES;
use tsubame_ipc::settings::{INPUT_METHOD, SUGGEST_HISTORY};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Variant::{VARIANT, VariantClear};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_F7, VK_KANJI};
use windows_sys::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION,
    GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, TF_ES_ASYNCDONTCARE, TF_ES_READ, TF_ES_READWRITE,
    TF_ES_SYNC, TF_MOD_ALT, TF_MOD_CONTROL, TF_MOD_IGNORE_ALL_MODIFIER, TF_PRESERVEDKEY,
    TF_S_ASYNC, TF_TMAE_SECUREMODE, TF_TMAE_UIELEMENTENABLEDONLY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetGUIThreadInfo, GetWindowRect, MB_ICONWARNING,
};

use crate::attrs;
use crate::closing::{self, AtKey};
use crate::com::{
    BOOL, BSTR, ComClass, E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, E_UNEXPECTED,
    GUID, HRESULT, IID_IUNKNOWN, ITfCategoryMgr, ITfCompartment, ITfCompartmentEventSink,
    ITfCompartmentEventSinkVtbl, ITfCompartmentMgr, ITfComposition, ITfCompositionSink,
    ITfCompositionSinkVtbl, ITfContext, ITfDisplayAttributeProvider,
    ITfDisplayAttributeProviderVtbl, ITfDocumentMgr, ITfEditSession, ITfEditSessionVtbl,
    ITfFnReconversion, ITfFnReconversionVtbl, ITfFunction, ITfFunctionProvider,
    ITfFunctionProviderVtbl, ITfKeyEventSink, ITfKeyEventSinkVtbl, ITfKeystrokeMgr,
    ITfLangBarItemMgr, ITfRange, ITfSource, ITfSourceSingle, ITfTextInputProcessor,
    ITfTextInputProcessorEx, ITfTextInputProcessorExVtbl, ITfTextLayoutSink, ITfTextLayoutSinkVtbl,
    ITfThreadMgr, ITfThreadMgrEventSink, ITfThreadMgrEventSinkVtbl, ITfUIElementMgr, IUnknown,
    IUnknownVtbl, Interface, LPARAM, RECT, S_OK, WPARAM, create_instance, current_thread,
    new_object, object_add_ref, object_data, object_query_interface, object_release, same_guid,
    variant_as_i32, variant_i32,
};
use crate::edit::{self, Atoms, Doc, same_context};
use crate::elements::{self, Act, Element, Kind, OnAct};
use crate::guids::{
    CLSID_TSUBAME, DISPLAY_CONVERTED, DISPLAY_FOCUSED, DISPLAY_FOCUSED_MODEL, DISPLAY_INPUT,
    DISPLAY_MODEL, DISPLAY_MODEL_UNSURE, DISPLAY_UNSURE, PRESERVED_ADD_WORD, PRESERVED_ALT_GRAVE,
    PRESERVED_ALT_IME_ON, PRESERVED_KANJI,
};
use crate::modebar::{self, Action, Face, ModeButton};
use crate::notice::{self, Note};
use crate::refusals::Refusals;
use crate::ticker::{Alarm, Ticker};
use crate::tools::{self, Tool};
use crate::trace::{self, Counter, Gauges, Timer};
use crate::window::{CandidateWindow, OnPick, Pick};
use crate::{guard, host, keys, modes};

/// Most pieces of committed text that may wait for an edit session.
const MAX_WAITING_COMMITS: usize = 64;

/// How much of a document is read on each side of the selection for a
/// reconversion, in UTF-16 units: the characters the state machine passes
/// on to the host, of which each takes at most two units.
const RECONVERT_AROUND: usize = 2 * RECONVERT_CONTEXT_CHARS;

/// The longest selection read for a reconversion, in UTF-16 units. A
/// longer one has more UTF-8 bytes than the host takes (each unit is at
/// least one byte), and is left alone.
const RECONVERT_MOST: usize = MAX_RECONVERT_BYTES;

/// A change to a document that waits for an edit session.
#[derive(Debug)]
enum Pending {
    /// Final text, UTF-16.
    Commit(Vec<u16>),
    /// The text of the last commit, UTF-16, which is to become the
    /// composition again (Ctrl+Backspace).
    Retract(Vec<u16>),
}

/// How often a conversion on screen looks for a better one pushed by the
/// host.
const POLL_INTERVAL_MS: u32 = 25;

/// How long after activation the candidate window is prepared, if the
/// application is idle then (a timer message is the last thing a message
/// loop delivers).
const WARM_UP_AFTER_MS: u32 = 200;

/// How long after a key the list of suggestions is drawn, at the least:
/// Windows' shortest timer (`USER_TIMER_MINIMUM`). Windows rounds it up to
/// its timer resolution (15.6 ms unless a program asked for a finer one)
/// and delivers it only once the thread has no input, no posted message
/// and nothing to paint left: after the application has shown the
/// composition, and after a burst of keys rather than during it.
const LIST_DELAY_MS: u32 = 10;

/// How long the list of suggestions may wait for its timer before a key
/// draws it itself. In an application whose message loop delivers the
/// timer, it goes off long before (a burst of keys holds it back only while
/// the keys are queued). One that fetches only its own window's messages
/// never delivers it; there the list comes at most a key late instead of
/// never.
const LIST_LATE: Duration = Duration::from_millis(100);

/// How long after the conversion it keeps looking. A better answer that
/// comes later than this would replace text the user has been reading for
/// a while; it is dropped instead. In a live composition: after the last
/// key or change (the longest pause the host adapts to is 1.2 s); what the
/// host pushes later is shown with the next key.
const POLL_FOR: Duration = Duration::from_millis(1500);

/// How long it keeps looking for a host that is on its way, while a
/// composition waits for it (`Machine::waits_for_engine`). The machine
/// stops waiting by itself three seconds after the link asked for a host
/// (`Link::host_starting`), unless the host is there and still loading its
/// dictionary; this bounds that too.
const WAIT_FOR_HOST: Duration = Duration::from_secs(10);

/// The key left of `1` on a US keyboard.
const VK_OEM_3: u32 = 0xC0;
/// The key that turns Japanese input on (あ on some keyboards).
const VK_IME_ON: u32 = 0x16;

/// The keys that switch the mode however the application handles its
/// keyboard: they are registered with the framework ("preserved"), which
/// then reports them through `OnPreservedKey`, also when Alt is held. With
/// Alt held that is the only way a key reaches a text service.
const PRESERVED_KEYS: [(GUID, TF_PRESERVEDKEY); 3] = [
    (
        PRESERVED_KANJI,
        TF_PRESERVEDKEY {
            uVKey: VK_KANJI as u32,
            uModifiers: TF_MOD_IGNORE_ALL_MODIFIER,
        },
    ),
    (
        PRESERVED_ALT_GRAVE,
        TF_PRESERVEDKEY {
            uVKey: VK_OEM_3,
            uModifiers: TF_MOD_ALT,
        },
    ),
    (
        PRESERVED_ALT_IME_ON,
        TF_PRESERVEDKEY {
            uVKey: VK_IME_ON,
            uModifiers: TF_MOD_ALT,
        },
    ),
];

/// The key that opens word registration, as in Microsoft IME: Ctrl+F7.
/// Preserved like the mode keys, but separately: it is not a mode key.
const ADD_WORD_KEY: (GUID, TF_PRESERVEDKEY) = (
    PRESERVED_ADD_WORD,
    TF_PRESERVEDKEY {
        uVKey: VK_F7 as u32,
        uModifiers: TF_MOD_CONTROL,
    },
);

/// Counts a reconversion that took nothing, and why.
fn nothing_taken(why: Counter) {
    trace::count(Counter::ReconversionsEmpty);
    trace::count(why);
}

/// The counter of why the state machine took nothing for a reconversion.
fn missed_counter(missed: Missed) -> Counter {
    match missed {
        Missed::NotIdle => Counter::ReconversionsEmptyNotIdle,
        Missed::NoText => Counter::ReconversionsEmptyNoText,
        Missed::HostAway => Counter::ReconversionsEmptyHostAway,
        Missed::HostRefused => Counter::ReconversionsEmptyHostRefused,
        Missed::NotFound => Counter::ReconversionsEmptyNotFound,
        Missed::Mismatch => Counter::ReconversionsEmptyMismatch,
    }
}

/// The mode the service starts in on a thread: what the compartments say,
/// and **direct input** when they say nothing.
///
/// The compartments are the system's record of what the user wants, and
/// Windows carries it from one application to the next for input methods
/// that keep their mode there. Switching to Japanese at every activation
/// would throw away what the user (or an application: a form field that
/// asks for alphanumeric input) has set, every time the focus comes to a
/// new thread.
fn starting_mode(open: Option<i32>, conversion: Option<i32>) -> Option<InputMode> {
    modes::from_compartments(open, conversion).flatten()
}

/// What the mode button shows for the machine's mode: `None` for direct
/// input.
fn shown_mode(machine: &Machine) -> Option<InputMode> {
    machine.is_open().then(|| machine.input_mode())
}

/// The key that switches private mode with tsubame's own key tables
/// ([`modebar::PRIVATE_KEY`]).
const PRIVATE_KEY: KeyEvent = KeyEvent {
    ctrl: true,
    shift: true,
    ..KeyEvent::plain(Key::HalfAlphanumeric)
};

/// The host did not take what the user switched, and nothing has changed: a
/// sound says so.
fn not_switched() {
    // SAFETY: no preconditions; the sound is played by the system.
    unsafe {
        MessageBeep(MB_ICONWARNING);
    }
}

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
    /// Make text of the document a composition again (read-write).
    Reconvert(Reach),
    /// Read the selection and open word registration with it (read-only).
    AddWord,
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
    /// Activated by an application that draws every list itself (a
    /// full-screen game in UI-less mode, `TF_TMAE_UIELEMENTENABLEDONLY`):
    /// the candidate window is not prepared in advance.
    elements_only: bool,
    machine: Machine,
    engine: HostEngine,
    /// The user's key table and input method, as the host has them.
    keys: UserKeys,
    /// Private mode, as the host has it.
    private: PrivateMode,
    /// Whether the suggestions leave the user's history out, as the host
    /// said when the menu last opened; `None` if it did not.
    presenting: Option<bool>,
    atoms: Atoms,
    thread_sink: Option<(ITfSource, u32)>,
    keystrokes: Option<ITfKeystrokeMgr>,
    /// Where our function provider (reconversion) is registered.
    functions: Option<ITfSourceSingle>,
    /// Whether the mode keys are registered with the framework.
    preserved: bool,
    /// The compartment that says whether the input method is on, for this
    /// thread.
    mode: Option<ITfCompartment>,
    mode_sink: Option<(ITfSource, u32)>,
    /// The compartment that says what the input method types when on.
    conversion: Option<ITfCompartment>,
    conversion_sink: Option<(ITfSource, u32)>,
    /// The compartments are being written by us: their sinks stay quiet.
    publishing: bool,
    /// The mode button, and the language bar it was added to.
    button: Option<ModeButton>,
    language_bar: Option<ITfLangBarItemMgr>,
    /// The timer that looks for pushed updates, and when it gives up.
    ticker: Option<Ticker>,
    /// Whether the candidate window has been prepared (or used) on this
    /// thread; until then the timer's first tick does that.
    warm: bool,
    polling_until: Option<Instant>,
    /// The last key press that went on to the application, so that it is
    /// counted once however often the framework asks about it.
    passed: Option<(WPARAM, LPARAM)>,
    /// The document that has the focus.
    focus: Option<ITfContext>,
    /// Whether the policy of `focus` has been established. Until it has,
    /// the policy is `Disabled`.
    policy_known: bool,
    /// Whether `focus` is disabled because it was closed to input
    /// ([`edit::is_closed_to_input`]), which can end without the focus
    /// moving ([`crate::closing`]).
    closed: bool,
    layout_sink: Option<(ITfSource, u32)>,
    /// The composition that is open in a document, if any.
    doc: Option<Doc>,
    /// What waits for an edit session, in order, each with its document.
    commits: Vec<(ITfContext, Pending)>,
    window: Option<CandidateWindow>,
    /// What a click in the candidate window does ([`Core::pointed`]),
    /// given to the window when it is made.
    on_pick: Option<OnPick>,
    /// The thread's UI element manager, to which the lists on screen are
    /// announced ([`elements`]).
    elements: Option<ITfUIElementMgr>,
    /// The list on screen as the application knows it, while there is
    /// one; ended when dropped.
    element: Option<Element>,
    /// What an application that draws the list itself asks of it
    /// ([`Core::element_act`]).
    on_act: Option<OnAct>,
    /// The composition the list of suggestions on screen was drawn for;
    /// `None` while the window is hidden or lists candidates.
    listed_for: Option<ITfComposition>,
    /// Whether the timer that draws the list of suggestions runs
    /// ([`Alarm::List`], [`Core::draw_list`]).
    list_timer: bool,
    /// Since when the list of suggestions has waited for the timer.
    list_since: Option<Instant>,
    /// Where the focused text last was.
    anchor: Option<RECT>,
    /// The application could not say where the text is; it will announce a
    /// layout change when it can.
    awaiting_layout: bool,
    /// An edit session of ours is running.
    syncing: bool,
    tested: Option<Tested>,
    /// What the application of `focus` refused in a row.
    refusals: Refusals,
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
        unsure: atom(&DISPLAY_UNSURE),
        model: atom(&DISPLAY_MODEL),
        model_unsure: atom(&DISPLAY_MODEL_UNSURE),
        focused_model: atom(&DISPLAY_FOCUSED_MODEL),
    }
}

/// A compartment of the thread.
fn thread_compartment(thread_manager: &ITfThreadMgr, id: &GUID) -> Option<ITfCompartment> {
    let manager = thread_manager.cast::<ITfCompartmentMgr>().ok()?;
    let mut raw = ptr::null_mut();
    // SAFETY: the identifier and out-pointer are valid; the compartment
    // comes with a reference for us.
    unsafe {
        if manager.GetCompartment(id, &mut raw) < 0 {
            return None;
        }
        ITfCompartment::from_raw(raw)
    }
}

/// The number a compartment holds; `None` if it was never set (or holds
/// something else).
fn read_number(compartment: &ITfCompartment) -> Option<i32> {
    let mut value = VARIANT::default();
    // SAFETY: the VARIANT is initialized and cleared after use.
    unsafe {
        let hr = compartment.GetValue(&mut value);
        let number = variant_as_i32(&value);
        VariantClear(&mut value);
        if hr == S_OK { number } else { None }
    }
}

/// Writes the mode Japanese input is on in to the conversion compartment;
/// the bits that are not the mode's stay as they are.
fn write_conversion(conversion: &ITfCompartment, client: u32, mode: InputMode, kana_input: bool) {
    let current = read_number(conversion);
    let wanted = modes::with_mode(current.unwrap_or(0) as u32, mode, kana_input) as i32;
    if current != Some(wanted) {
        write_number(conversion, client, wanted);
    }
}

fn write_number(compartment: &ITfCompartment, client: u32, number: i32) {
    let value = variant_i32(number);
    // SAFETY: the VARIANT holds a plain integer and outlives the call.
    unsafe {
        compartment.SetValue(client, &value);
    }
}

/// The thread's language bar item manager, where the mode button goes.
fn language_bar(thread_manager: &ITfThreadMgr) -> Option<ITfLangBarItemMgr> {
    type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
    if let Ok(manager) = thread_manager.cast::<ITfLangBarItemMgr>() {
        return Some(manager);
    }
    // The framework's own way to get it, for a thread manager that does
    // not answer for the interface; looked up by name like the category
    // manager's.
    // SAFETY: the names are NUL-terminated. The function, if present, has
    // the signature documented in msctf.h (one out-pointer, HRESULT).
    unsafe {
        let module = GetModuleHandleW(crate::com::wide("msctf.dll").as_ptr());
        if module.is_null() {
            return None;
        }
        let function = GetProcAddress(module, c"TF_CreateLangBarItemMgr".as_ptr().cast())?;
        let create: Create = core::mem::transmute(function);
        let mut raw = ptr::null_mut();
        if create(&mut raw) < 0 {
            return None;
        }
        ITfLangBarItemMgr::from_raw(raw)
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

/// What the candidate window lists.
enum Listed {
    /// A page of candidates, and which of them is the language model's
    /// (`Machine::model_candidate`).
    Candidates(CandidatePage, Option<usize>),
    Suggestions(SuggestionList),
}

/// The list on screen as an application that draws it reads it: in the
/// candidate window every candidate, on all pages.
fn whole_list(machine: &Machine, listed: &Listed) -> Option<elements::List> {
    Some(match listed {
        Listed::Candidates(..) => {
            let whole = machine.candidate_list()?;
            elements::List {
                kind: Kind::Candidates,
                items: whole.items,
                selected: Some(whole.selected),
                page: PAGE_SIZE,
            }
        }
        Listed::Suggestions(list) => elements::List {
            kind: Kind::Suggestions,
            items: list.items.clone(),
            selected: list.selected,
            page: list.items.len(),
        },
    })
}

/// What [`Core::place_window`] announces to the application, taken out
/// of the state while it calls out.
struct Announced {
    /// The list, if there is one.
    list: Option<elements::List>,
    /// The element the application knows, if any.
    element: Option<Element>,
    manager: Option<ITfUIElementMgr>,
    on_act: Option<OnAct>,
}

impl Announced {
    /// Tells the application about the list in `context`: the element it
    /// knows is updated, or a new one begun in place of one of the other
    /// list. `None` if there is no list or the application has no element
    /// manager to tell.
    fn announce(self, context: &ITfContext) -> Option<Element> {
        let list = self.list?;
        let document = document_of(context);
        match self.element {
            Some(element) if element.kind() == list.kind => {
                element.update(list, document);
                Some(element)
            }
            other => {
                // The other list ends before this one begins.
                drop(other);
                Element::begin(&self.manager?, list, document, self.on_act?)
            }
        }
    }
}

/// The document manager `context` belongs to.
fn document_of(context: &ITfContext) -> Option<ITfDocumentMgr> {
    let mut raw = ptr::null_mut();
    // SAFETY: the out-pointer is valid; on success it holds a reference
    // for us.
    unsafe {
        if context.GetDocumentMgr(&mut raw) < 0 {
            return None;
        }
        ITfDocumentMgr::from_raw(raw)
    }
}

/// Whether the machine has something for the candidate window to list.
fn lists(machine: &Machine) -> bool {
    machine.candidates().is_some() || machine.suggestions().is_some()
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
    /// Asks the host for the user's key table and input method if it is
    /// time ([`UserKeys::refresh`]), and has the machine use them if they
    /// changed; then live conversion's settings, if those may have changed
    /// too ([`Machine::settings_changed`]). Returns whether kana input was
    /// switched on or off, which the conversion compartment shows
    /// ([`Core::write_kana_input`]).
    fn refresh_keys(&mut self) -> bool {
        if self.secure {
            // A secure desktop's host keeps no user data.
            return false;
        }
        let questions = self.keys.questions();
        let started = Instant::now();
        let chosen = self.keys.refresh(&mut self.engine, started);
        if tools::has_private_mode() {
            if chosen.is_some() {
                self.private.settings_changed();
            }
            self.private.refresh(&mut self.engine, started);
        }
        if self.keys.questions() != questions {
            trace::time(Timer::Settings, started.elapsed());
        }
        let Some(chosen) = chosen else {
            return false;
        };
        trace::count(Counter::KeyTables);
        self.machine.set_keymap(chosen.keymap);
        let switched = self.machine.set_kana_input(chosen.kana_input);
        self.machine
            .settings_changed(chosen.generation, &mut self.engine);
        switched
    }

    /// Keeps the user's switch between kana and romaji input (Alt+あ) as
    /// their setting, so that every program follows it. A host without
    /// settings keeps nothing; the switch then lasts in this program until
    /// the host is next asked.
    fn keep_kana_input(&mut self) {
        if self.secure {
            return;
        }
        let value = if self.machine.kana_input() {
            "kana"
        } else {
            "romaji"
        };
        let link = self.engine.link_mut();
        let current = link.state() == LinkState::Connected
            && link
                .client()
                .is_some_and(|client| client.protocol_version() >= 5);
        if current {
            let now = Instant::now();
            if link
                .with(now, |client| client.set_setting(INPUT_METHOD, value))
                .is_ok()
            {
                trace::count(Counter::SettingsWritten);
            }
        }
    }

    /// Switches private mode, for every application. If the host does not
    /// take it the indicator stays as it is, and a sound says so.
    fn switch_private(&mut self, on: bool) {
        if self.secure || !tools::has_private_mode() {
            return;
        }
        if self.private.switch(&mut self.engine, Instant::now(), on) {
            trace::count(Counter::PrivateSwitches);
        } else {
            not_switched();
        }
    }

    /// Asks the host whether the suggestions leave the user's history out,
    /// for the menu.
    fn ask_presenting(&mut self, now: Instant) {
        self.presenting = self
            .engine
            .link_mut()
            .with(now, |client| client.setting(SUGGEST_HISTORY))
            .ok()
            .map(|setting| setting.value == "off");
    }

    /// Leaves the user's history out of the suggestions, in every
    /// application, or has it there again: the setting `suggest.history`,
    /// which the settings program has as well. The host's next answer
    /// follows it. If the host does not take it, a sound says so.
    fn switch_presenting(&mut self, on: bool) {
        if self.secure || !tools::has_private_mode() {
            return;
        }
        let value = if on { "off" } else { "on" };
        let done = self.engine.link_mut().with(Instant::now(), |client| {
            client.set_setting(SUGGEST_HISTORY, value)
        });
        if done.is_ok() {
            self.presenting = Some(on);
        } else {
            not_switched();
        }
    }

    /// What the mode button is to show.
    fn face(&self) -> Face {
        Face {
            mode: shown_mode(&self.machine),
            private: self.private.shown(),
            private_key: self.machine.keymap().action(Stage::Idle, &PRIVATE_KEY)
                == Some(KeyAction::TogglePrivateMode),
            presenting: self.presenting,
        }
    }

    fn is_focus(&self, context: &ITfContext) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|focus| same_context(focus, context))
    }

    /// Drops what waits for an edit session on `context`, and the
    /// composition that is open there.
    fn drop_edits(&mut self, context: &ITfContext) {
        self.commits
            .retain(|(home, _)| !same_context(home, context));
        if self
            .doc
            .as_ref()
            .is_some_and(|doc| same_context(&doc.context, context))
        {
            self.doc = None;
        }
    }

    /// Composes nothing more in the focused place: keys pass through as
    /// direct input until the focus moves.
    fn stop_composing(&mut self) {
        self.policy_known = true;
        self.closed = false;
        let _ = self.machine.enter(Policy::Disabled, &mut self.engine);
        self.hide_window();
        self.publish();
    }

    /// Hides the candidate window, whatever it lists, and drops a list of
    /// suggestions that waits to be drawn.
    fn hide_window(&mut self) {
        if let Some(window) = &self.window {
            window.hide();
        }
        // The application is told that the list went (its sink may read
        // the element, which never borrows the state).
        self.element = None;
        self.listed_for = None;
        self.stop_list_timer();
        self.list_since = None;
    }

    /// Has the timer draw the list of suggestions ([`Core::draw_list`]),
    /// unless it is already on its way. False if there is no timer.
    fn ask_for_list(&mut self) -> bool {
        let Some(ticker) = &self.ticker else {
            return false;
        };
        // Started once and not again at the next key: the keys and layout
        // changes that come before it goes off do not put it off.
        if !self.list_timer {
            ticker.start(Alarm::List, LIST_DELAY_MS);
            self.list_timer = true;
        }
        self.list_since.get_or_insert_with(Instant::now);
        true
    }

    /// Stops the timer that draws the list of suggestions.
    fn stop_list_timer(&mut self) {
        if self.list_timer {
            self.list_timer = false;
            if let Some(ticker) = &self.ticker {
                ticker.stop(Alarm::List);
            }
        }
    }

    /// Whether the window shows a list of suggestions drawn for another
    /// composition than `doc`, or the candidates of a conversion.
    fn shows_other_list(&self, doc: &Doc) -> bool {
        self.window
            .as_ref()
            .is_some_and(CandidateWindow::is_visible)
            && !self
                .listed_for
                .as_ref()
                .is_some_and(|listed| listed.as_raw() == doc.composition.as_raw())
    }

    fn publish(&self) {
        trace::gauges(Gauges {
            link: self.engine.link().state(),
            engine: self.machine.engine_available(),
            open: self.machine.is_open(),
            input_mode: self.machine.input_mode(),
            phase: self.machine.phase(),
            policy: self.machine.policy(),
            indicator: self.button.is_some() && self.language_bar.is_some(),
            stalls: self.engine.link().stalls(),
        });
    }

    /// Tells the state machine about a key press that goes on to the
    /// application, once per press: this is how it notices that the user
    /// takes back what was just committed.
    fn key_passed(&mut self, event: &KeyEvent, wparam: WPARAM, lparam: LPARAM) {
        // Bit 30 of the message's flags: the key was already down, so this
        // is a repeat, which counts again. Otherwise the same message seen
        // twice is the framework asking twice about one press.
        let repeat = lparam & (1 << 30) != 0;
        if !repeat && self.passed == Some((wparam, lparam)) {
            return;
        }
        self.passed = Some((wparam, lparam));
        let before = self.machine.stats();
        self.machine.key_passed(event, &mut self.engine);
        self.account(before);
    }

    /// Counts what the state machine has done since `before`.
    fn account(&self, before: Stats) {
        let now = self.machine.stats();
        if now.commits_undone != before.commits_undone {
            trace::count(Counter::CommitsUndone);
        }
        if now.resizes != before.resizes {
            trace::count(Counter::Resizes);
        }
        if now.updates_applied != before.updates_applied {
            trace::count(Counter::UpdatesApplied);
        }
        if now.suggestions_committed != before.suggestions_committed {
            trace::count(Counter::SuggestionsCommitted);
        }
        if now.suggestions_forgotten != before.suggestions_forgotten {
            trace::count(Counter::SuggestionsForgotten);
        }
        if now.displays != before.displays {
            trace::count(Counter::LiveDisplays);
        }
        if now.left_live != before.left_live {
            trace::count(Counter::LeftLive);
        }
        if now.pages != before.pages {
            trace::count(Counter::CandidatePages);
        }
        if now.unsure_jumps != before.unsure_jumps {
            trace::count(Counter::UnsureJumps);
        }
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
                elements_only: false,
                machine: Machine::new(false),
                engine: host::engine(),
                keys: UserKeys::new(),
                private: PrivateMode::new(),
                presenting: None,
                atoms: Atoms::default(),
                thread_sink: None,
                keystrokes: None,
                functions: None,
                preserved: false,
                mode: None,
                mode_sink: None,
                conversion: None,
                conversion_sink: None,
                publishing: false,
                button: None,
                language_bar: None,
                ticker: None,
                warm: false,
                polling_until: None,
                passed: None,
                focus: None,
                policy_known: false,
                closed: false,
                layout_sink: None,
                doc: None,
                commits: Vec::new(),
                window: None,
                on_pick: None,
                elements: None,
                element: None,
                on_act: None,
                listed_for: None,
                list_timer: false,
                list_since: None,
                anchor: None,
                awaiting_layout: false,
                syncing: false,
                tested: None,
                refusals: Refusals::default(),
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

        // The reconversion function, for applications that offer the user
        // a reconversion of their own (a menu item) or ask the system for
        // the input method's.
        let functions = thread_manager
            .cast::<ITfSourceSingle>()
            .ok()
            .filter(|source| {
                let provider = new_object(FunctionProvider(Rc::clone(self)));
                // SAFETY: as above, for an ITfFunctionProvider.
                let hr =
                    unsafe { source.AdviseSingleSink(client, &ITfFunctionProvider::IID, provider) };
                release(provider);
                if hr < 0 {
                    trace::note("the function provider was refused", i64::from(hr));
                }
                hr >= 0
            });

        // The mode keys. Without them the keys still arrive through the
        // key event sink in most applications; this makes the framework
        // itself deliver them.
        let mut preserved = true;
        for (id, key) in &PRESERVED_KEYS {
            let description = crate::com::wide(if same_guid(id, &PRESERVED_ALT_IME_ON) {
                "tsubame: kana or romaji input"
            } else {
                "tsubame: Japanese input on/off"
            });
            // SAFETY: the pointers are valid for the call and the length
            // is that of the description without its terminator.
            let hr = unsafe {
                keystrokes.PreserveKey(
                    client,
                    id,
                    key,
                    description.as_ptr(),
                    description.len() as u32 - 1,
                )
            };
            if hr < 0 {
                preserved = false;
                trace::note("a mode key could not be preserved", i64::from(hr));
            }
        }
        {
            let (id, key) = &ADD_WORD_KEY;
            let description = crate::com::wide("tsubame: add a word");
            // SAFETY: as above.
            let hr = unsafe {
                keystrokes.PreserveKey(
                    client,
                    id,
                    key,
                    description.as_ptr(),
                    description.len() as u32 - 1,
                )
            };
            if hr < 0 {
                trace::note(
                    "the word registration key could not be preserved",
                    i64::from(hr),
                );
            }
        }

        // Japanese or direct input is kept in compartments of the thread,
        // where the system and other components can see and change it.
        let mode = thread_compartment(&thread_manager, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE);
        let conversion = thread_compartment(
            &thread_manager,
            &GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION,
        );
        let conversion_mode = conversion.as_ref().and_then(read_number);
        let start = starting_mode(mode.as_ref().and_then(read_number), conversion_mode);
        if let (Some(compartment), None) = (&conversion, conversion_mode) {
            // Nobody has said what "on" types here: for tsubame, hiragana.
            write_number(
                compartment,
                client,
                modes::bits_of(InputMode::Hiragana) as i32,
            );
        }
        let watch = |compartment: &Option<ITfCompartment>| {
            compartment
                .as_ref()
                .and_then(|compartment| compartment.cast::<ITfSource>().ok())
                .and_then(|source| {
                    let sink = new_object(ModeSink(Rc::clone(self)));
                    let mut cookie = 0;
                    // SAFETY: as above, for an ITfCompartmentEventSink.
                    let hr = unsafe {
                        source.AdviseSink(&ITfCompartmentEventSink::IID, sink, &mut cookie)
                    };
                    release(sink);
                    (hr >= 0).then_some((source, cookie))
                })
        };
        let mode_sink = watch(&mode);
        let conversion_sink = watch(&conversion);

        // The mode button, for the input indicator of the taskbar. It
        // holds the service weakly: the system may keep the button longer
        // than the service lives.
        let weak = Rc::downgrade(self);
        let button = ModeButton::create(
            Face {
                mode: start,
                ..Face::default()
            },
            Rc::new(move |action| {
                if let Some(core) = weak.upgrade() {
                    core.mode_button(action);
                }
            }),
        );
        let language_bar = language_bar(&thread_manager).filter(|bar| {
            // SAFETY: the button is a live ITfLangBarItem; the language
            // bar takes its own reference.
            let hr = unsafe { bar.AddItem(button.as_raw()) };
            if hr < 0 {
                trace::note("the mode button was refused", i64::from(hr));
            }
            hr >= 0
        });

        // The timers that look for pushed updates and draw the list of
        // suggestions; they do not run yet.
        let weak = Rc::downgrade(self);
        let ticker = Ticker::create(Rc::new(move |alarm| {
            if let Some(core) = weak.upgrade() {
                match alarm {
                    Alarm::Poll => core.tick(),
                    Alarm::List => core.draw_list(),
                }
            }
        }));
        // What a click in the candidate window does. Weakly, as the
        // button: the window lives until deactivation, and a click may come
        // after.
        let weak = Rc::downgrade(self);
        let on_pick: OnPick = Rc::new(move |pick| {
            if let Some(core) = weak.upgrade() {
                core.pointed(pick);
            }
        });
        // What an application that draws the lists itself does with them.
        let weak = Rc::downgrade(self);
        let on_act: OnAct = Rc::new(move |act| {
            if let Some(core) = weak.upgrade() {
                core.element_act(act);
            }
        });
        let elements = thread_manager.cast::<ITfUIElementMgr>().ok();
        let atoms = register_atoms();

        {
            let Some(mut state) = self.borrow() else {
                return E_UNEXPECTED;
            };
            state.thread_manager = Some(thread_manager.clone());
            state.client = client;
            state.secure = flags & TF_TMAE_SECUREMODE != 0;
            state.elements_only = flags & TF_TMAE_UIELEMENTENABLEDONLY != 0;
            state.machine = Machine::new(start.is_some());
            let private_mode = !state.secure && tools::has_private_mode();
            state.machine.set_private_mode_key(private_mode);
            if let Some(mode) = start {
                let state = &mut *state;
                let _ = state.machine.set_input_mode(mode, &mut state.engine);
            }
            state.atoms = atoms;
            state.keystrokes = Some(keystrokes);
            state.functions = functions;
            state.preserved = preserved;
            state.thread_sink = thread_sink;
            state.mode = mode;
            state.mode_sink = mode_sink;
            state.conversion = conversion;
            state.conversion_sink = conversion_sink;
            state.publishing = false;
            state.button = Some(button);
            state.language_bar = language_bar;
            // The first tick, when the application has nothing else to do,
            // prepares the candidate window.
            state.warm = state.window.is_some();
            if !state.warm
                && let Some(ticker) = &ticker
            {
                ticker.start(Alarm::Poll, WARM_UP_AFTER_MS);
            }
            state.ticker = ticker;
            state.on_pick = Some(on_pick);
            state.elements = elements;
            state.on_act = Some(on_act);
            state.list_timer = false;
            state.list_since = None;
            state.listed_for = None;
            state.polling_until = None;
            state.passed = None;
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

        // Right after installation: the welcome, which offers to bring in
        // the dictionary of the input method used before. Once per process,
        // and the settings program shows it once per user.
        if flags & TF_TMAE_SECUREMODE == 0 {
            tools::offer_welcome();
        }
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
        let functions = state.functions.take();
        let mode = state.mode.take();
        let mode_sink = state.mode_sink.take();
        let conversion = state.conversion.take();
        let conversion_sink = state.conversion_sink.take();
        let button = state.button.take();
        let language_bar = state.language_bar.take();
        let ticker = state.ticker.take();
        state.on_pick = None;
        state.on_act = None;
        let element = state.element.take();
        let elements = state.elements.take();
        state.list_timer = false;
        state.list_since = None;
        let listed_for = state.listed_for.take();
        state.polling_until = None;
        state.passed = None;
        state.preserved = false;
        let layout_sink = state.layout_sink.take();
        let focus = state.focus.take();
        let doc = state.doc.take();
        let window = state.window.take();
        let commits = core::mem::take(&mut state.commits);
        // A new engine: dropping the old one closes its connection.
        let engine = core::mem::replace(&mut state.engine, host::engine());
        state.machine = Machine::new(false);
        state.policy_known = false;
        state.closed = false;
        state.tested = None;
        state.anchor = None;
        state.awaiting_layout = false;
        drop(guard);

        // SAFETY: the cookies and the client identifier are the ones the
        // sinks were installed with.
        unsafe {
            for (source, cookie) in [thread_sink, mode_sink, conversion_sink, layout_sink]
                .into_iter()
                .flatten()
            {
                source.UnadviseSink(cookie);
            }
            if let Some(keystrokes) = &keystrokes {
                for (id, key) in PRESERVED_KEYS.iter().chain([&ADD_WORD_KEY]) {
                    keystrokes.UnpreserveKey(id, key);
                }
                keystrokes.UnadviseKeyEventSink(client);
            }
            if let Some(functions) = &functions {
                functions.UnadviseSingleSink(client, &ITfFunctionProvider::IID);
            }
            if let (Some(bar), Some(button)) = (&language_bar, &button) {
                bar.RemoveItem(button.as_raw());
            }
        }
        if let Some(button) = &button {
            button.disconnect();
        }
        // The ticker's window is destroyed here, on its thread, and both its
        // timers with it: a list of suggestions that waited to be drawn is
        // not.
        drop(ticker);
        drop((
            element,
            elements,
            listed_for,
            window,
            doc,
            commits,
            focus,
            mode,
            conversion,
            button,
            language_bar,
            keystrokes,
            functions,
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
                        state
                            .commits
                            .push((home.clone(), Pending::Commit(utf16(&text))));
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
                state.passed = None;
                state.refusals = Refusals::default();
                state.hide_window();
            }
            // Until the new place has been looked at, nothing is composed
            // there: a password field must not see one converted key.
            state.policy_known = false;
            state.closed = false;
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
                self.inspect(context, false);
            }
            None => self.settle(None, Policy::Disabled, false),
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

    /// Establishes what may be done in `context`. `at_key`: a key is
    /// waiting for the answer.
    fn inspect(self: &Rc<Self>, context: &ITfContext, at_key: bool) {
        let secure = match self.active() {
            Some(state) => state.secure,
            None => return,
        };
        let closed = !secure && edit::is_closed_to_input(context);
        if secure || closed {
            self.settle(Some(context), Policy::Disabled, closed);
            return;
        }
        // Reading the input scopes needs a read lock on the document.
        if at_key {
            // While it handles a key the framework allows a lock to be
            // demanded at once, and the answer is there before the key is
            // decided. An application that grants locks only later was
            // asked when the focus arrived; if that has not come through
            // yet, this key passes as direct input, and is counted.
            if self.request_now(context, Purpose::Inspect) {
                return;
            }
            trace::count(Counter::KeysBeforePolicy);
        }
        // If it is refused the policy stays unknown, which means disabled,
        // and the next key asks again.
        self.request(context, Purpose::Inspect);
    }

    /// Records the policy of the place that has the focus, if that is
    /// still `context`; `closed`: it is disabled because the place is closed
    /// to input.
    fn settle(&self, context: Option<&ITfContext>, policy: Policy, closed: bool) {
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
        state.closed = closed && policy == Policy::Disabled;
        trace::count(match policy {
            Policy::Normal => Counter::PolicyNormal,
            Policy::Private => Counter::PolicyPrivate,
            Policy::Disabled => Counter::PolicyDisabled,
        });
        let _ = state.machine.enter(policy, &mut state.engine);
        // The user may have changed the key table while the focus was
        // elsewhere.
        self.refresh_settings(guard);
    }

    /// Asks the host for what the user has set, if it is time
    /// ([`State::refresh_keys`]), and shows what changed: kana input, and
    /// private mode, which another application may have switched.
    fn refresh_settings(&self, mut guard: RefMut<'_, State>) {
        let state = &mut *guard;
        let private = state.private.shown();
        let switched = state.refresh_keys();
        let private = state.private.shown() != private;
        state.publish();
        if switched {
            self.write_kana_input(guard);
        } else {
            drop(guard);
        }
        if private {
            self.show_mode();
        }
    }

    /// Writes the conversion compartment again after kana input was
    /// switched on or off: its `ROMAN` bit says which ([`modes`]).
    fn write_kana_input(&self, mut guard: RefMut<'_, State>) {
        let state = &mut *guard;
        if !state.machine.is_open() {
            return;
        }
        let Some(conversion) = state.conversion.clone() else {
            return;
        };
        let (client, input_mode, kana) = (
            state.client,
            state.machine.input_mode(),
            state.machine.kana_input(),
        );
        state.publishing = true;
        drop(guard);
        write_conversion(&conversion, client, input_mode, kana);
        if let Some(mut state) = self.borrow() {
            state.publishing = false;
        }
    }

    // -- Keys -----------------------------------------------------------------

    /// Makes sure the service is looking at the document the key is for,
    /// and knows what may be done there.
    fn follow(self: &Rc<Self>, context: *mut c_void) {
        let (matches, known, disabled, closed, focus) = match self.active() {
            Some(state) => (
                match &state.focus {
                    Some(focus) => focus.is(context),
                    None => context.is_null(),
                },
                state.policy_known,
                state.machine.policy() == Policy::Disabled,
                state.closed,
                state.focus.clone(),
            ),
            None => return,
        };
        if matches && let Some(focus) = &focus {
            self.ask_once_more(focus);
        }
        if !matches {
            // SAFETY: the framework passes null or a live context that it
            // keeps alive for the duration of the call.
            let context = unsafe { ITfContext::from_borrowed(context) };
            self.focus_context(context.clone());
            // The focus arrived with the key: the question was asked the
            // patient way just now; ask at once if it is still open.
            if let Some(context) = context
                && self.undecided()
            {
                self.inspect(&context, true);
            }
        } else if let Some(focus) = focus {
            // A place can close to input and open again without the focus
            // moving (crate::closing). Cheap to ask, so asked at every key.
            match closing::at_key(known, disabled, closed, || edit::is_closed_to_input(&focus)) {
                AtKey::Inspect => self.inspect(&focus, true),
                AtKey::Close => self.settle(Some(&focus), Policy::Disabled, true),
                AtKey::Reopen => {
                    // Looked at again the whole way: secure mode and the
                    // input scopes still decide, and a password field
                    // stays closed.
                    if let Some(mut state) = self.active() {
                        state.policy_known = false;
                        state.closed = false;
                    }
                    self.inspect(&focus, true);
                }
                AtKey::Keep => {}
            }
        }
    }

    /// Decides what may be done in `context` ([`edit::decide`]) and records
    /// it, with whether it is disabled because the place is closed to
    /// input. Needs a read cookie.
    fn decide_and_settle(&self, ec: u32, context: &ITfContext) {
        let secure = self.secure();
        let closed = !secure && edit::is_closed_to_input(context);
        self.settle(Some(context), edit::decide(ec, context, secure), closed);
    }

    /// Whether secure mode is on; also when the service is not active,
    /// where nothing should be read.
    fn secure(&self) -> bool {
        self.active().is_none_or(|state| state.secure)
    }

    /// Whether the policy of the focused place is still unknown.
    fn undecided(&self) -> bool {
        self.active()
            .is_some_and(|state| state.focus.is_some() && !state.policy_known)
    }

    /// `OnTestKeyDown`: would this key be consumed?
    fn test_key(self: &Rc<Self>, context: *mut c_void, wparam: WPARAM, lparam: LPARAM) -> bool {
        if guard::poisoned() {
            return false;
        }
        let started = Instant::now();
        self.follow(context);
        let Some(mut state) = self.active() else {
            return false;
        };
        let event = keys::event(wparam, lparam, state.machine.wants_kana());
        let eaten = state.machine.would_eat(&event);
        state.tested = Some(Tested {
            wparam,
            lparam,
            eaten,
        });
        if !eaten {
            state.key_passed(&event, wparam, lparam);
        }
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
        let event = keys::event(wparam, lparam, state.machine.wants_kana());
        if !state.machine.would_eat(&event) {
            if promised == Some(true) {
                // Something changed between the two calls. The promise is
                // kept; the key does nothing.
                trace::count(Counter::KeysSwallowed);
                return true;
            }
            // (If the key was tested, the test has told the state machine
            // that it passes; this does not count it twice.)
            state.key_passed(&event, wparam, lparam);
            return false;
        }
        // A key typed here: a host may be started from this process now,
        // also where it would end with the process's job (`host`).
        host::typed();
        let before = state.machine.stats();
        let out = state.machine.key_down(&event, &mut state.engine);
        state.account(before);
        trace::count(Counter::KeysEaten);
        if event.kana.is_some() {
            trace::count(Counter::KanaKeys);
        }
        trace::time(Timer::Machine, started.elapsed());
        self.apply(guard, out);
        trace::time(Timer::KeyDown, started.elapsed());
        true
    }

    /// `OnPreservedKey`: one of the mode keys registered with the
    /// framework was pressed.
    fn preserved_key(self: &Rc<Self>, context: *mut c_void, id: &GUID) -> bool {
        if guard::poisoned() {
            return false;
        }
        if same_guid(id, &ADD_WORD_KEY.0) {
            return self.add_word_key(context);
        }
        if !PRESERVED_KEYS.iter().any(|(known, _)| same_guid(known, id)) {
            return false;
        }
        // Alt+ImeOn is the key with Alt, and does what the key table says;
        // the others switch Japanese input on or off.
        let toggle = !same_guid(id, &PRESERVED_ALT_IME_ON);
        let event = if toggle {
            KeyEvent::plain(Key::ToggleMode)
        } else {
            KeyEvent {
                alt: true,
                ..KeyEvent::plain(Key::ModeOn)
            }
        };
        self.follow(context);
        let Some(mut guard) = self.active() else {
            return false;
        };
        let state = &mut *guard;
        trace::count(Counter::Keys);
        let out = if toggle && state.focus.is_some() && !state.policy_known {
            // What may be done here is not known yet (the application has
            // not let the document be read). Composing has to wait for
            // that; switching the mode does not.
            let open = !state.machine.is_open();
            state.machine.set_open(open, &mut state.engine)
        } else if state.machine.would_eat(&event) {
            state.machine.key_down(&event, &mut state.engine)
        } else {
            // In a place where nothing may be composed the key is not
            // ours.
            return false;
        };
        trace::count(Counter::KeysEaten);
        self.apply(guard, out);
        true
    }

    /// Ctrl+F7: word registration, with the selected text, in Japanese
    /// input while nothing is being composed. Anywhere else, and where the
    /// settings program may not be started (`tools`), the key is the
    /// application's.
    fn add_word_key(self: &Rc<Self>, context: *mut c_void) -> bool {
        if tools::availability().is_err() {
            return false;
        }
        self.follow(context);
        let focus = {
            let Some(state) = self.active() else {
                return false;
            };
            if state.secure
                || !state.machine.is_open()
                || state.machine.preedit().is_some()
                || state.machine.policy() == Policy::Disabled
            {
                return false;
            }
            state.focus.clone()
        };
        trace::count(Counter::Keys);
        trace::count(Counter::KeysEaten);
        // While a key is handled the document can be read at once.
        match focus {
            Some(focus) if self.request_now(&focus, Purpose::AddWord) => {}
            _ => tools::open(Tool::Word, None),
        }
        true
    }

    /// The mode button: a left click switches the mode, its menu switches
    /// private mode or the history in the suggestions, or opens a window of
    /// the settings program.
    fn mode_button(self: &Rc<Self>, action: Action) {
        match action {
            Action::ToggleMode => self.mode_clicked(),
            Action::MenuOpens => self.menu_opens(),
            Action::SetPrivate(on) => {
                if let Some(mut state) = self.active() {
                    state.switch_private(on);
                }
                self.show_mode();
            }
            Action::SetPresenting(on) => {
                if let Some(mut state) = self.active() {
                    state.switch_presenting(on);
                }
                self.show_mode();
            }
            Action::Open(Tool::Word) => {
                // The selection, if the application lets it be read soon.
                let focus = self.active().and_then(|state| {
                    (!state.secure && state.machine.policy() != Policy::Disabled)
                        .then(|| state.focus.clone())
                        .flatten()
                });
                match focus {
                    Some(focus) if self.request(&focus, Purpose::AddWord) => {}
                    _ => tools::open(Tool::Word, None),
                }
            }
            Action::Open(tool) => tools::open(tool, None),
        }
    }

    /// The menu of the mode button is about to open: it shows private mode,
    /// and whether the suggestions leave the history out, as the host has
    /// them now. Seeing it there, the user knows of private mode that was
    /// lost.
    fn menu_opens(&self) {
        if guard::poisoned() || !tools::has_private_mode() {
            return;
        }
        if let Some(mut guard) = self.active().filter(|state| !state.secure) {
            let state = &mut *guard;
            let now = Instant::now();
            state.engine.link_mut().poll(now);
            state.private.settings_changed();
            state.private.refresh(&mut state.engine, now);
            state.private.seen(&mut state.engine, now);
            state.ask_presenting(now);
        }
        self.show_mode();
    }

    /// The mode button was clicked: the other mode.
    fn mode_clicked(self: &Rc<Self>) {
        if guard::poisoned() {
            return;
        }
        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        trace::count(Counter::ModeClicks);
        let open = !state.machine.is_open();
        let out = state.machine.set_open(open, &mut state.engine);
        self.apply(guard, out);
    }

    /// The candidate window was clicked, or its wheel turned: what the
    /// keys that do the same would do. An entry is taken only if it is
    /// still the one the user saw there (a list of suggestions can be a
    /// key behind, [`Alarm::List`]).
    fn pointed(self: &Rc<Self>, pick: Pick) {
        if guard::poisoned() {
            return;
        }
        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        if !state.foreground || state.doc.is_none() {
            return;
        }
        let before = state.machine.stats();
        let out = match pick {
            Pick::Entry(index, text) => {
                let shown = match state.machine.candidates() {
                    Some(page) => page.items.get(index).cloned(),
                    None => state
                        .machine
                        .suggestions()
                        .and_then(|list| list.items.get(index).cloned()),
                };
                if shown.as_deref() != Some(text.as_str()) {
                    return;
                }
                state.machine.choose(index, &mut state.engine)
            }
            Pick::Page(by) => state.machine.turn_candidate_page(by, &mut state.engine),
        };
        state.account(before);
        if out.changed || out.commit.is_some() {
            trace::count(Counter::WindowPicks);
            self.apply(guard, out);
        }
    }

    /// What an application that draws the list on screen itself asked of
    /// it ([`elements`]): an entry selected, the selected one chosen or the
    /// list left, as the arrow keys, its digit and Escape do; or the
    /// window is to come or go.
    fn element_act(self: &Rc<Self>, act: Act) {
        if guard::poisoned() {
            return;
        }
        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        if !state.foreground || state.doc.is_none() {
            return;
        }
        if act == Act::Shown {
            let focus = state.focus.clone().filter(|_| lists(&state.machine));
            drop(guard);
            if let Some(focus) = focus {
                self.request(&focus, Purpose::Place);
            }
            return;
        }
        let before = state.machine.stats();
        let out = match act {
            Act::Select(index) => state.machine.select_listed(index),
            Act::Choose => {
                let selected = match state.machine.candidates() {
                    Some(page) => Some(page.selected),
                    None => state.machine.suggestions().and_then(|list| list.selected),
                };
                match selected {
                    Some(on_page) => state.machine.choose(on_page, &mut state.engine),
                    None => Outcome::default(),
                }
            }
            Act::Leave => state.machine.leave_list(),
            Act::Shown => Outcome::default(),
        };
        state.account(before);
        if out.changed || out.commit.is_some() {
            self.apply(guard, out);
        }
    }

    /// Prepares the candidate window, so that the first conversion does
    /// not wait for it. Called from the timer, when the application's
    /// message loop has nothing else to do.
    fn warm_up(self: &Rc<Self>) {
        let (window, on_pick, private) = {
            let Some(mut state) = self.active() else {
                return;
            };
            if state.warm {
                return;
            }
            state.warm = true;
            if state.elements_only {
                // Not even off screen: the application draws the lists,
                // and the window is made if it ever wants it.
                return;
            }
            (
                state.window.take(),
                state.on_pick.clone(),
                state.private.shown(),
            )
        };
        // Not while the state is borrowed: creating a window calls out.
        let started = Instant::now();
        let window = window.or_else(|| CandidateWindow::create(on_pick));
        if let Some(window) = &window {
            window.warm();
        }
        modebar::warm(private);
        trace::time(Timer::Warm, started.elapsed());
        if let Some(mut state) = self.borrow()
            && state.window.is_none()
        {
            state.window = window;
        }
        // The focus arrived before the host was connected: that private
        // mode is on shows before the first key.
        if let Some(guard) = self.active() {
            self.refresh_settings(guard);
        }
    }

    /// A tick of the timer: look for a better conversion, or for the host
    /// a composition waits for.
    fn tick(self: &Rc<Self>) {
        if guard::poisoned() {
            // Nothing is done any more: the timers stop.
            if let Some(mut state) = self.borrow() {
                state.polling_until = None;
                state.stop_list_timer();
                if let Some(ticker) = &state.ticker {
                    ticker.stop(Alarm::Poll);
                }
            }
            return;
        }
        self.warm_up();
        // (Busy: the next tick will do.)
        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        trace::count(Counter::Ticks);
        let expired = state
            .polling_until
            .is_none_or(|until| Instant::now() >= until);
        if expired || !state.machine.wants_poll() {
            state.polling_until = None;
            if let Some(ticker) = &state.ticker {
                ticker.stop(Alarm::Poll);
            }
            return;
        }
        let before = state.machine.stats();
        let out = state.machine.poll(&mut state.engine);
        state.account(before);
        if out.changed {
            self.apply(guard, out);
        }
    }

    /// A key was released. Never consumed.
    fn key_up(&self) {
        if guard::poisoned() {
            return;
        }
        if let Some(mut guard) = self.active() {
            let state = &mut *guard;
            state.tested = None;
            state.passed = None;
            state.machine.key_up(&mut state.engine);
            // The host is asked about the user's keys here, at most once a
            // second, where a round trip is not felt: a changed key table
            // is used from the next key on, and a changed live conversion
            // setting from the next composition, without waiting for the
            // focus to move.
            self.refresh_settings(guard);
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
        // The user asked for a reconversion: the document is read in a
        // session of its own, after this one.
        let reconvert = out.reconvert.zip(state.focus.clone());
        if let Some(text) = &out.retract {
            match &home {
                Some(home) => state
                    .commits
                    .push((home.clone(), Pending::Retract(utf16(text)))),
                // No document to take the text out of: it stays committed.
                None => {
                    let _ = state.machine.composition_terminated(&mut state.engine);
                }
            }
        }
        if let (Some(text), Some(home)) = (&out.commit, &home) {
            state
                .commits
                .push((home.clone(), Pending::Commit(utf16(text))));
            edit = true;
        }
        if state.commits.len() > MAX_WAITING_COMMITS {
            state.commits.remove(0);
        }
        let open = state.machine.is_open();
        let input_mode = state.machine.input_mode();
        let kana_input = state.machine.kana_input();
        if out.kana_input_changed {
            state.keep_kana_input();
        }
        if out.toggle_private_mode {
            state.switch_private(!state.private.is_on());
        }
        let mode = if out.mode_changed {
            trace::count(Counter::ModeSwitches);
            // The compartment sinks are called while the compartments are
            // written; they must not take a half-written pair for news.
            state.publishing = true;
            Some((state.mode.clone(), state.conversion.clone(), state.client))
        } else {
            None
        };
        // A conversion the host may still improve, or a composition that
        // waits for a host on its way: look for that for a while. Whatever
        // the key was, a machine that is no longer waiting stops the timer
        // at its next tick. A live composition is looked at for a while
        // after every key and every change: the host converts on a pause
        // after the last key. One that lost its host, and goes on as a
        // composition that waits for it, is given the wait's bound.
        if state.machine.wants_poll() {
            if let Some(ticker) = &state.ticker {
                let now = Instant::now();
                let waits = state.machine.waits_for_engine();
                match state.polling_until {
                    None => {
                        ticker.start(Alarm::Poll, POLL_INTERVAL_MS);
                        let bound = if waits { WAIT_FOR_HOST } else { POLL_FOR };
                        state.polling_until = Some(now + bound);
                    }
                    Some(_) if state.machine.is_live() => {
                        state.polling_until = Some(now + POLL_FOR);
                    }
                    // Set for a live composition or a conversion, not for
                    // the wait.
                    Some(until) if waits && until < now + POLL_FOR => {
                        state.polling_until = Some(now + WAIT_FOR_HOST);
                    }
                    Some(_) => {}
                }
            }
        } else if state.polling_until.take().is_some()
            && let Some(ticker) = &state.ticker
        {
            ticker.stop(Alarm::Poll);
        }
        state.publish();
        drop(guard);

        if let Some((mode, conversion, client)) = mode {
            if open && let Some(conversion) = &conversion {
                write_conversion(conversion, client, input_mode, kana_input);
            }
            if let Some(mode) = &mode {
                write_number(mode, client, i32::from(open));
            }
            if let Some(mut state) = self.borrow() {
                state.publishing = false;
            }
        }
        self.show_mode();
        if edit && let Some(home) = home {
            self.request(&home, Purpose::Sync);
        }
        if let Some((reach, focus)) = reconvert {
            self.reconvert(&focus, reach, None);
        }
    }

    /// Makes the mode button show the mode the state machine is in.
    fn show_mode(&self) {
        // A reference of our own, and the state released: telling the
        // button calls into the system, which may call back for the icon
        // and beyond.
        let (button, shown) = match self.active() {
            Some(state) => (state.button.clone(), state.face()),
            None => return,
        };
        if let Some(button) = button {
            button.show(shown);
        }
    }

    /// One of the mode compartments changed: follow it, unless the change
    /// is our own.
    fn mode_changed(self: &Rc<Self>) {
        let (mode, conversion) = match self.active() {
            Some(state) if !state.publishing => (state.mode.clone(), state.conversion.clone()),
            _ => return,
        };
        let Some(wanted) = modes::from_compartments(
            mode.as_ref().and_then(read_number),
            conversion.as_ref().and_then(read_number),
        ) else {
            return;
        };
        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        let current = shown_mode(&state.machine).filter(|&m| m != InputMode::HalfAlphanumeric);
        if current == wanted {
            return;
        }
        trace::count(Counter::ModeSwitches);
        let mut out = state.machine.choose_mode(wanted, &mut state.engine);
        // The compartments already have the new value.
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
                state.hide_window();
                return;
            }
            if !lists(&state.machine) {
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
        let flags = match purpose {
            Purpose::Sync | Purpose::Reconvert(_) => TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
            Purpose::Inspect | Purpose::Place | Purpose::AddWord => {
                TF_ES_ASYNCDONTCARE | TF_ES_READ
            }
        };
        let granted = self.request_with(context, purpose, flags, None);
        if !granted {
            trace::count(Counter::EditsRefused);
            if purpose == Purpose::Sync {
                self.refused(context);
            }
        }
        granted
    }

    /// Asks for a read-only session that runs inside this call or not at
    /// all. Returns whether it ran. Only while a key is being handled:
    /// the framework refuses the demand at other times.
    fn request_now(self: &Rc<Self>, context: &ITfContext, purpose: Purpose) -> bool {
        self.request_with(context, purpose, TF_ES_SYNC | TF_ES_READ, None)
    }

    /// Asks for a session that makes text of `context` a composition
    /// again: the text of `range` or, without one, the selection.
    fn reconvert(
        self: &Rc<Self>,
        context: &ITfContext,
        reach: Reach,
        range: Option<ITfRange>,
    ) -> bool {
        trace::count(Counter::ReconversionsAsked);
        let flags = TF_ES_ASYNCDONTCARE | TF_ES_READWRITE;
        let granted = self.request_with(context, Purpose::Reconvert(reach), flags, range);
        if !granted {
            trace::count(Counter::EditsRefused);
        }
        granted
    }

    fn request_with(
        self: &Rc<Self>,
        context: &ITfContext,
        purpose: Purpose,
        flags: u32,
        range: Option<ITfRange>,
    ) -> bool {
        let client = match self.active() {
            Some(state) => state.client,
            None => return false,
        };
        let when = Rc::new(Cell::new(When::Asked));
        let session = new_object(EditSession {
            core: Rc::clone(self),
            context: context.clone(),
            purpose,
            range,
            when: Rc::clone(&when),
        });
        let mut result = E_FAIL;
        // SAFETY: `session` is a live ITfEditSession; the framework takes
        // its own reference if it keeps the session for later. `result` is
        // valid for writes.
        let hr = unsafe { context.RequestEditSession(client, session, flags, &mut result) };
        release(session);
        let granted = hr >= 0 && result >= 0;
        if !granted {
            trace::note(
                "an edit session was refused",
                i64::from(if hr < 0 { hr } else { result }),
            );
        } else if result == TF_S_ASYNC && when.get() == When::Asked {
            // Granted for later: the framework runs it when the
            // application's lock allows.
            when.set(When::Queued);
            trace::count(Counter::EditsQueued);
        }
        granted
    }

    /// The application would not let us edit `context`. In the focused
    /// place what waits is kept until the next key, before which the
    /// application is asked once more ([`Core::ask_once_more`]).
    fn refused(&self, context: &ITfContext) {
        let Some(mut state) = self.active() else {
            return;
        };
        state.refusals.session_refused();
        if state.refusals.sessions_refused() && !state.is_focus(context) {
            state.drop_edits(context);
        }
    }

    /// Before a key in the focused place `focus`, if its application has
    /// refused the last few edits: asks for one more. If it is granted,
    /// everything typed meanwhile is in the document, and the key goes on
    /// from there. If not, tsubame stops composing there. What was typed is
    /// then lost: it cannot be put into the document now, and this key
    /// reaches the application, so that later it would stand in the wrong
    /// place.
    fn ask_once_more(self: &Rc<Self>, focus: &ITfContext) {
        let refusing = self.active().is_some_and(|state| {
            state.refusals.sessions_refused() && state.machine.policy() != Policy::Disabled
        });
        if !refusing || self.request(focus, Purpose::Sync) {
            return;
        }
        if let Some(mut state) = self.active()
            && state.is_focus(focus)
        {
            state.drop_edits(focus);
            state.stop_composing();
        }
    }

    /// The application let the session `ec` run and would not show the
    /// composition in `context`; `doc` is one that could be started and not
    /// written. After a few in a row tsubame stops composing there. What has
    /// been typed goes in as final text, which such an application takes,
    /// as when the focus leaves a composition.
    fn not_shown(self: &Rc<Self>, ec: u32, context: &ITfContext, doc: Option<Doc>) {
        let text = {
            let Some(mut guard) = self.active() else {
                return;
            };
            let state = &mut *guard;
            if !state.refusals.composition_refused() || !state.is_focus(context) {
                return;
            }
            let out = state.machine.finish(&mut state.engine);
            state.stop_composing();
            out.commit.unwrap_or_default()
        };
        if doc.is_some() || !text.is_empty() {
            self.commit(ec, context, doc, &utf16(&text));
        }
    }

    /// Puts final text into `context`, inside the session `ec`: in place of
    /// the composition it came from, if that is still open, otherwise at
    /// the cursor.
    fn commit(&self, ec: u32, context: &ITfContext, doc: Option<Doc>, text: &[u16]) {
        trace::count(Counter::Commits);
        let placed = match doc {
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

    /// Runs inside an edit session; `ec` is its cookie.
    fn edit(
        self: &Rc<Self>,
        ec: u32,
        context: &ITfContext,
        purpose: Purpose,
        range: Option<&ITfRange>,
    ) {
        let started = Instant::now();
        trace::count(Counter::EditSessions);
        match purpose {
            Purpose::Sync => self.sync(ec, context),
            Purpose::Reconvert(reach) => self.reconvert_now(ec, context, reach, range),
            Purpose::Inspect => self.decide_and_settle(ec, context),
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
                self.place_window(ec, context, doc.as_ref(), focused, false);
            }
            Purpose::AddWord => {
                // Never the contents of a password field, whatever was
                // known when the session was asked for.
                let selection = match edit::decide(ec, context, self.secure()) {
                    Policy::Disabled => None,
                    Policy::Normal | Policy::Private => {
                        edit::selected_text(ec, context, tools::MAX_SELECTION_UNITS)
                    }
                };
                tools::open(Tool::Word, selection);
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
                    in_place: false,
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

    /// Starts a composition over `text`, the last commit, if it still
    /// stands in front of the cursor of `context`, and records it. `None`
    /// leaves the document as it was.
    fn reopen(self: &Rc<Self>, ec: u32, context: &ITfContext, text: &[u16]) -> Option<Doc> {
        let sink = new_object(CompositionSink(Rc::clone(self)));
        // SAFETY: `sink` is a live ITfCompositionSink; the framework takes
        // its own reference.
        let started = unsafe { edit::start_composition_over(ec, context, text, sink) };
        release(sink);
        let doc = Doc {
            context: context.clone(),
            composition: started.ok()?,
            in_place: false,
        };
        trace::count(Counter::CompositionsStarted);
        self.borrow()?.doc = Some(doc.clone());
        Some(doc)
    }

    /// Makes text of `context` a composition again, inside a read-write
    /// session: the text of `range` or, without one, the selection (for
    /// [`Reach::Selection`], only if something is selected). The state
    /// machine takes the selection, or finds the phrase at a caret, with
    /// the host; the composition is then started over exactly that text,
    /// which reads the same until the user changes something.
    ///
    /// Everything happens in this one session, so that the text the host
    /// was given is the text the composition is made of: the application
    /// cannot change the document in between.
    fn reconvert_now(
        self: &Rc<Self>,
        ec: u32,
        context: &ITfContext,
        reach: Reach,
        range: Option<&ITfRange>,
    ) {
        // What waits for the document goes in first, so that what is read
        // is what the user sees.
        self.sync(ec, context);
        let (known, not_ready) = match self.active() {
            Some(state) => (
                state.policy_known,
                if !state.is_focus(context) {
                    Some(Counter::ReconversionsEmptyNotFocus)
                } else if state.doc.is_some() {
                    Some(Counter::ReconversionsEmptyComposition)
                } else if state.machine.phase() != Phase::Idle {
                    Some(Counter::ReconversionsEmptyNotIdle)
                } else {
                    None
                },
            ),
            None => return,
        };
        if let Some(why) = not_ready {
            nothing_taken(why);
            return;
        }
        // A program behind the compatibility layer: the document holds what
        // is composed, not the program's text.
        if edit::is_transitory(context) {
            nothing_taken(Counter::ReconversionsEmptyTransitory);
            return;
        }
        if !known {
            // An application that asks before anything was typed there.
            self.decide_and_settle(ec, context);
        }
        let read = match range {
            Some(range) => Ok(range.clone()),
            None => edit::selection(ec, context),
        }
        .and_then(|range| edit::read_around(ec, &range, RECONVERT_AROUND, RECONVERT_MOST));
        let Ok(around) = read else {
            nothing_taken(Counter::ReconversionsEmptyUnread);
            return;
        };
        if reach == Reach::Selection && around.start >= around.end {
            nothing_taken(Counter::ReconversionsEmptyUnselected);
            return;
        }
        let Some(surrounding) = Surrounding::from_utf16(&around.text, around.start, around.end)
        else {
            nothing_taken(Counter::ReconversionsEmptyUnread);
            return;
        };

        let Some(mut guard) = self.active() else {
            return;
        };
        let state = &mut *guard;
        let before = state.machine.stats();
        let mut out = state.machine.reconvert(&surrounding, &mut state.engine);
        state.account(before);
        let missed = out.missed;
        let taken = out
            .reconverted
            .take()
            .map(|chars| surrounding.utf16_range(chars));
        // The composition is made below, in this session.
        out.changed = false;
        self.apply(guard, out);
        let Some(taken) = taken else {
            match missed {
                Some(missed) => nothing_taken(missed_counter(missed)),
                // Not expected: the machine says why whenever it takes
                // nothing.
                None => trace::count(Counter::ReconversionsEmpty),
            }
            return;
        };
        if taken.is_some_and(|units| self.reconvert_over(ec, context, &around, units)) {
            trace::count(Counter::Reconversions);
        } else {
            trace::count(Counter::ReconversionsFailed);
            // The text stays as it is, and the state machine is told that
            // this is how the conversion ended.
            if let Some(mut guard) = self.borrow() {
                let state = &mut *guard;
                if state.machine.phase() != Phase::Idle {
                    let _ = state.machine.composition_terminated(&mut state.engine);
                }
                state.publish();
            }
        }
        // The conversion, and its candidates, on screen.
        self.sync(ec, context);
    }

    /// Starts a composition over the UTF-16 units `units` of what was read
    /// for a reconversion, and records it. False leaves the document as it
    /// was.
    fn reconvert_over(
        self: &Rc<Self>,
        ec: u32,
        context: &ITfContext,
        around: &edit::Around,
        units: core::ops::Range<usize>,
    ) -> bool {
        let Some(text) = around.text.get(units.clone()) else {
            return false;
        };
        let sink = new_object(CompositionSink(Rc::clone(self)));
        // SAFETY: `sink` is a live ITfCompositionSink; the framework takes
        // its own reference.
        let started = unsafe {
            edit::start_composition_on(
                ec,
                context,
                &around.whole,
                units.start,
                units.end,
                text,
                sink,
            )
        };
        release(sink);
        let composition = match started {
            Ok(composition) => composition,
            Err(hr) => {
                trace::count(Counter::EditFailures);
                trace::note(
                    "a reconversion could not start a composition",
                    i64::from(hr),
                );
                return false;
            }
        };
        trace::count(Counter::CompositionsStarted);
        // Its text is the document's: written only where the user changes
        // it, so that the rest keeps its formatting.
        let doc = Doc {
            context: context.clone(),
            composition,
            in_place: true,
        };
        match self.borrow() {
            Some(mut state) => {
                state.doc = Some(doc);
                true
            }
            None => {
                // Cannot be recorded: ended again, with the text as it is.
                let _ = edit::finish(ec, &doc, None);
                false
            }
        }
    }

    /// Whether a reconversion of the text of `range` could be made now,
    /// as far as can be told without reading it: in the focused document,
    /// where something may be composed, with nothing composed yet.
    fn can_reconvert(self: &Rc<Self>, range: &ITfRange) -> bool {
        let Ok(context) = edit::context_of(range) else {
            return false;
        };
        if edit::is_transitory(&context) {
            return false;
        }
        let known = match self.active() {
            Some(state) => {
                if !state.is_focus(&context) {
                    return false;
                }
                state.policy_known
            }
            None => return false,
        };
        if !known {
            // Asked before anything was typed here: look now, if the
            // application lets the document be read at once.
            self.request_now(&context, Purpose::Inspect);
        }
        self.active().is_some_and(|state| {
            state.is_focus(&context)
                && state.policy_known
                && state.machine.policy() != Policy::Disabled
                && state.doc.is_none()
                && state.machine.phase() == Phase::Idle
        })
    }

    /// An application asks for the text of `range` to be reconverted.
    fn reconvert_range(self: &Rc<Self>, range: &ITfRange) -> HRESULT {
        let Ok(context) = edit::context_of(range) else {
            return E_FAIL;
        };
        if !self.active().is_some_and(|state| state.is_focus(&context)) {
            return E_FAIL;
        }
        if self.reconvert(&context, Reach::SelectionOrCaret, Some(range.clone())) {
            S_OK
        } else {
            E_FAIL
        }
    }

    /// Makes the document `context` show what the state machine says:
    /// what waits (final text, a commit to take back) first, then the
    /// composition, then the candidate window.
    fn sync(self: &Rc<Self>, ec: u32, context: &ITfContext) {
        let (commits, mut doc, focused, preedit, atoms) = {
            let Some(mut guard) = self.active() else {
                return;
            };
            let state = &mut *guard;
            state.refusals.session_ran();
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
                state.machine.preedit().map(|preedit| {
                    let model = state.machine.model_changed().unwrap_or_default();
                    (preedit, model)
                })
            } else {
                None
            };
            (mine, doc, focused, preedit, state.atoms)
        };

        // A commit that could not be taken back: its text is still in the
        // document, so the next commit, which is that text again, is not
        // inserted.
        let mut kept = false;
        // The same, and what was made of it is still being composed.
        let mut stranded = false;
        for (index, (_, pending)) in commits.iter().enumerate() {
            let text = match pending {
                Pending::Commit(_) if kept => {
                    kept = false;
                    continue;
                }
                Pending::Commit(text) => text,
                Pending::Retract(text) => {
                    let reopened = match doc {
                        None => self.reopen(ec, context, text),
                        Some(_) => None,
                    };
                    if reopened.is_some() {
                        trace::count(Counter::Retractions);
                        doc = reopened;
                    } else {
                        trace::count(Counter::RetractionsFailed);
                        let later = commits.get(index + 1..).unwrap_or_default();
                        kept = later
                            .iter()
                            .any(|(_, pending)| matches!(pending, Pending::Commit(_)));
                        stranded = !kept;
                    }
                    continue;
                }
            };
            self.commit(ec, context, doc.take(), text);
        }
        let preedit = if stranded {
            // The state machine shows the commit as a composition again,
            // and the document still has it as text: the text stays, and
            // the state machine is told that this is how it ended.
            if let Some(mut guard) = self.borrow() {
                let state = &mut *guard;
                if state.machine.phase() != Phase::Idle {
                    let _ = state.machine.composition_terminated(&mut state.engine);
                }
                state.publish();
            }
            None
        } else {
            preedit
        };

        let mut failed = false;
        match (&preedit, focused) {
            (Some((preedit, model)), true) => {
                if doc.is_none() {
                    doc = self.open(ec, context);
                }
                let shown = doc
                    .as_ref()
                    .is_some_and(|open| edit::render(ec, open, preedit, model, atoms).is_ok());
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
                        .is_some_and(|open| edit::render(ec, open, preedit, model, atoms).is_ok());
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

        self.place_window(ec, context, doc.as_ref(), focused, true);
        if let Some(mut state) = self.borrow() {
            state.syncing = false;
            if focused && preedit.is_some() && !failed {
                state.refusals.composition_shown();
            }
        }
        if failed {
            trace::count(Counter::EditFailures);
            self.not_shown(ec, context, doc);
        }
    }

    /// Shows, moves or hides the candidate window, which lists the
    /// candidates of a conversion or the suggestions while typing.
    ///
    /// `later`: the session is a key's (or another change of the
    /// composition's). A list of suggestions is then not drawn here but
    /// left to a timer ([`Core::draw_list`]), which draws it once the key
    /// has been handled and the application has painted, in a read-only
    /// session of its own: a key that shows the list then costs what any
    /// other does. The candidates of a conversion, and a window that has
    /// nothing to list any more, are dealt with here.
    fn place_window(
        &self,
        ec: u32,
        context: &ITfContext,
        doc: Option<&Doc>,
        focused: bool,
        later: bool,
    ) {
        let (page, span, window, previous, since, on_pick, announced, note) = {
            let Some(mut guard) = self.active() else {
                return;
            };
            let state = &mut *guard;
            let page = if focused && state.foreground {
                match state.machine.candidates() {
                    Some(page) => Some(Listed::Candidates(page, state.machine.model_candidate())),
                    None => state.machine.suggestions().map(Listed::Suggestions),
                }
            } else {
                None
            };
            // Whether this application runs an older version than the
            // host: the list then has the note that says so, if no list of
            // the process has had it (`notice`). The host is asked once
            // per connection, before the first list shown on it. That
            // private mode ended goes first.
            let note = if page.is_none() {
                None
            } else if state.private.wants_note() {
                Some(Note::PrivateEnded)
            } else if notice::unseen()
                && state
                    .engine
                    .host_version()
                    .is_some_and(|host| is_later(host, notice::OWN_VERSION))
            {
                Some(Note::Older)
            } else {
                None
            };
            let span = state.machine.preedit().map(|preedit| preedit.focus_utf16());
            let late = state
                .list_since
                .is_some_and(|since| since.elapsed() >= LIST_LATE);
            if later && late && matches!(page, Some(Listed::Suggestions(_))) {
                trace::count(Counter::ListsLate);
            }
            if later
                && !late
                && matches!(page, Some(Listed::Suggestions(_)))
                && span.is_some()
                && let Some(doc) = doc
                && state.ask_for_list()
            {
                // Until the timer has drawn it, the window keeps the list
                // it shows for this composition, one key behind. A list it
                // shows for anything else (the composition before, or the
                // candidates of the conversion this key ended) goes now.
                if state.shows_other_list(doc)
                    && let Some(window) = &state.window
                {
                    window.hide();
                    state.listed_for = None;
                }
                // So does the candidate list of an application that draws
                // it.
                if state
                    .element
                    .as_ref()
                    .is_some_and(|element| element.kind() != Kind::Suggestions)
                {
                    state.element = None;
                }
                trace::count(Counter::ListsDeferred);
                return;
            }
            // Drawn or hidden now: nothing waits for the timer.
            state.stop_list_timer();
            // Taken out while it is used, so that nothing that happens
            // while the window is moved finds the state borrowed.
            state.warm = true;
            let announced = Announced {
                list: page
                    .as_ref()
                    .and_then(|page| whole_list(&state.machine, page)),
                element: state.element.take(),
                manager: state.elements.clone(),
                on_act: state.on_act.clone(),
            };
            (
                page,
                span,
                state.window.take(),
                state.anchor,
                state.list_since.take(),
                state.on_pick.clone(),
                announced,
                note,
            )
        };

        // The list is announced to the application first: one that draws
        // it itself says so, and the window stays hidden.
        let listing = page.is_some() && doc.is_some() && span.is_some();
        let element = if listing {
            announced.announce(context)
        } else {
            // Ended now, if there was one.
            drop(announced);
            None
        };
        let drawn_by_app = element.as_ref().is_some_and(|element| !element.shown());

        let mut anchor = previous;
        let mut awaiting = false;
        let mut listed_for = None;
        let mut told_ended = false;
        let window = match (page, doc, span) {
            (Some(page), Some(doc), Some(_)) if drawn_by_app => {
                if let Some(window) = &window {
                    window.hide();
                }
                if matches!(page, Listed::Suggestions(_)) {
                    listed_for = Some(doc.composition.clone());
                }
                window
            }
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
                let started = Instant::now();
                // A window made in another DPI awareness than the thread
                // has now, or destroyed by Windows with its owner, is
                // replaced.
                let window = match window {
                    Some(window) if !window.suits() => {
                        trace::count(Counter::WindowsReplaced);
                        drop(window);
                        None
                    }
                    window => window,
                };
                let window = window.or_else(|| CandidateWindow::create(on_pick));
                // Owned by the document's window, else by the window with
                // the keyboard, as Microsoft's requirements say.
                let owner = edit::window_of(context).unwrap_or_else(|| {
                    // SAFETY: no preconditions.
                    unsafe { GetFocus() }
                });
                if let (Some(window), Some(anchor)) = (&window, anchor) {
                    match &page {
                        Listed::Candidates(page, model) => {
                            window.show(page, *model, anchor, owner, note);
                        }
                        Listed::Suggestions(list) => {
                            window.show_suggestions(list, anchor, owner, note);
                            listed_for = Some(doc.composition.clone());
                            if let Some(since) = since {
                                trace::time(Timer::ListWait, since.elapsed());
                            }
                        }
                    }
                    told_ended = window.note() == Some(Note::PrivateEnded);
                }
                trace::time(Timer::Window, started.elapsed());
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
            // it and the other is destroyed; so is an element.
            state.window = window;
            state.element = element;
            state.anchor = anchor;
            state.awaiting_layout = awaiting;
            state.listed_for = listed_for;
            if told_ended {
                let state = &mut *state;
                state.private.noted(&mut state.engine, Instant::now());
            }
        }
    }

    /// The timer that draws the list of suggestions went off
    /// ([`Core::place_window`]): the keys before it have been handled and
    /// the application has painted. If the focused document still has a
    /// composition of ours with a list, a read-only session places and
    /// shows it; it runs at once if the application lets it. Otherwise
    /// nothing is drawn: the list of a composition that is gone, or of a
    /// service that is no longer active, never comes up.
    fn draw_list(self: &Rc<Self>) {
        let started = Instant::now();
        let context = {
            // The state is in use further up (a call into the framework
            // that runs a message loop): the timer goes off again.
            let Some(mut guard) = self.borrow() else {
                return;
            };
            let state = &mut *guard;
            if state.syncing {
                return;
            }
            state.stop_list_timer();
            if guard::poisoned() || state.thread_manager.is_none() {
                state.list_since = None;
                return;
            }
            trace::count(Counter::ListTimers);
            let listing = state.foreground
                && state.machine.candidates().is_none()
                && state.machine.suggestions().is_some();
            let open = state.focus.clone().filter(|focus| {
                state
                    .doc
                    .as_ref()
                    .is_some_and(|doc| same_context(&doc.context, focus))
            });
            match open {
                Some(context) if listing => context,
                _ => {
                    state.list_since = None;
                    return;
                }
            }
        };
        if !self.request(&context, Purpose::Place)
            && let Some(mut state) = self.active()
        {
            // No list one key behind stays on screen for good.
            state.hide_window();
        }
        trace::time(Timer::ListTimer, started.elapsed());
    }

    /// The application says the layout of `context` changed.
    fn layout_changed(self: &Rc<Self>, context: *mut c_void) {
        let focus = {
            let Some(mut guard) = self.active() else {
                return;
            };
            let state = &mut *guard;
            let showing = state
                .window
                .as_ref()
                .is_some_and(CandidateWindow::is_visible);
            // During our own edit the window is placed at the end anyway.
            let wanted = state.awaiting_layout || (showing && !state.syncing);
            let focus = match &state.focus {
                Some(focus) if wanted && focus.is(context) && lists(&state.machine) => {
                    focus.clone()
                }
                _ => return,
            };
            // The list of suggestions is placed again by its timer: one
            // session for however many layout changes come before it goes
            // off, and none while keys are still waiting.
            if state.machine.candidates().is_none() && state.ask_for_list() {
                return;
            }
            focus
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
            state.hide_window();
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
    this: *mut c_void,
    context: *mut c_void,
    id: *const GUID,
    eaten: *mut BOOL,
) -> HRESULT {
    // SAFETY: COM's contract; `id` is null or an identifier.
    unsafe {
        key_method(this, eaten, |core| {
            !id.is_null() && core.preserved_key(context, &*id)
        })
    }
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
            if !id.is_null()
                && (same_guid(&*id, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)
                    || same_guid(&*id, &GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION))
            {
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

sink!(
    /// Hands out tsubame's functions to applications that ask the
    /// framework for them: the one there is, the reconversion
    /// (`ReconvertFunction`).
    FunctionProvider, ITfFunctionProviderVtbl, ITfFunctionProvider, {
        GetType: functions_type,
        GetDescription: functions_description,
        GetFunction: functions_get,
    }
);

unsafe extern "system" fn functions_type(_this: *mut c_void, out: *mut GUID) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked above; COM's contract makes it valid for writes.
    unsafe { *out = CLSID_TSUBAME };
    S_OK
}

unsafe extern "system" fn functions_description(_this: *mut c_void, out: *mut BSTR) -> HRESULT {
    // SAFETY: `out` is null or valid for writes; checked by the callee.
    guard::run(E_UNEXPECTED, || unsafe {
        modebar::give_string(crate::guids::DISPLAY_NAME, out)
    })
}

unsafe extern "system" fn functions_get(
    this: *mut c_void,
    _reserved: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked above. Written first, so that every early exit
    // leaves nothing.
    unsafe { *out = ptr::null_mut() };
    if iid.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: COM's contract for `this`; the pointers were checked.
    unsafe {
        with_core::<FunctionProvider>(this, E_FAIL, |core, _| {
            let iid = &*iid;
            let known = same_guid(iid, &IID_IUNKNOWN)
                || ReconvertFunction::IIDS
                    .iter()
                    .any(|known| same_guid(iid, known));
            if !known {
                return E_NOINTERFACE;
            }
            // Every interface of the object is the same pointer; its one
            // reference goes to the caller.
            *out = new_object(ReconvertFunction(Rc::clone(core)));
            S_OK
        })
    }
}

/// The reconversion function (`ITfFnReconversion`): how an application
/// asks for text of its document to be made a composition again, when it
/// offers that itself (a menu item, say) or passes the request on from
/// the system.
struct ReconvertFunction(Rc<Core>);

impl Holder for ReconvertFunction {
    fn core(&self) -> &Rc<Core> {
        &self.0
    }
}

impl ComClass for ReconvertFunction {
    type Vtbl = ITfFnReconversionVtbl;
    const VTBL: &'static ITfFnReconversionVtbl = &ITfFnReconversionVtbl {
        base: IUnknownVtbl {
            QueryInterface: object_query_interface::<ReconvertFunction>,
            AddRef: object_add_ref::<ReconvertFunction>,
            Release: object_release::<ReconvertFunction>,
        },
        GetDisplayName: function_name,
        QueryRange: function_query_range,
        GetReconversion: function_candidates,
        Reconvert: function_reconvert,
    };
    const IIDS: &'static [GUID] = &[ITfFnReconversion::IID, ITfFunction::IID];
}

unsafe extern "system" fn function_name(_this: *mut c_void, out: *mut BSTR) -> HRESULT {
    // SAFETY: `out` is null or valid for writes; checked by the callee.
    guard::run(E_UNEXPECTED, || unsafe {
        modebar::give_string("再変換", out)
    })
}

/// `QueryRange`: whether the text of `range` can be reconverted, and
/// which text that would be. The answer is the range itself, without
/// reading the document: what a reconversion takes at a caret is only
/// known once the host has been asked, in `Core::reconvert_now`.
unsafe extern "system" fn function_query_range(
    this: *mut c_void,
    range: *mut c_void,
    new_range: *mut *mut c_void,
    convertible: *mut BOOL,
) -> HRESULT {
    if new_range.is_null() || convertible.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked above. Written first, so that every early exit
    // leaves "no".
    unsafe {
        *new_range = ptr::null_mut();
        *convertible = 0;
    }
    // SAFETY: COM's contract for `this`; `range` is null or a live range
    // for the duration of the call; the out-pointers were checked.
    unsafe {
        with_core::<ReconvertFunction>(this, E_FAIL, |core, _| {
            let Some(range) = ITfRange::from_borrowed(range) else {
                return E_INVALIDARG;
            };
            if guard::poisoned() || !core.can_reconvert(&range) {
                return S_OK;
            }
            // A range of the caller's own, with a reference for it.
            let hr = range.Clone(new_range);
            if hr >= 0 && !(*new_range).is_null() {
                *convertible = 1;
            }
            hr
        })
    }
}

/// `GetReconversion`: the candidates for the text of `range`, for an
/// application that shows them itself. Not offered: tsubame shows its own.
unsafe extern "system" fn function_candidates(
    _this: *mut c_void,
    _range: *mut c_void,
    out: *mut *mut c_void,
) -> HRESULT {
    if !out.is_null() {
        // SAFETY: checked; COM's contract makes it valid for writes.
        unsafe { *out = ptr::null_mut() };
    }
    E_NOTIMPL
}

/// `Reconvert`: make the text of `range` a composition again, with the
/// candidate window, as if it had been selected and the conversion key
/// pressed. An empty range is a caret: the phrase there is taken.
unsafe extern "system" fn function_reconvert(this: *mut c_void, range: *mut c_void) -> HRESULT {
    // SAFETY: COM's contract for `this`; `range` is null or a live range
    // for the duration of the call.
    unsafe {
        with_core::<ReconvertFunction>(this, E_FAIL, |core, _| {
            if guard::poisoned() {
                return E_FAIL;
            }
            match ITfRange::from_borrowed(range) {
                Some(range) => core.reconvert_range(&range),
                None => E_INVALIDARG,
            }
        })
    }
}

/// An edit session: the framework calls it back with a cookie when the
/// application grants access to the document.
struct EditSession {
    core: Rc<Core>,
    context: ITfContext,
    purpose: Purpose,
    /// The text a reconversion is asked for, if not the selection.
    range: Option<ITfRange>,
    /// Whether it ran inside the request or was queued, for the
    /// diagnostics.
    when: Rc<Cell<When>>,
}

/// Where an edit session is, for the diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    /// Asked for; the request has not returned.
    Asked,
    /// The request returned and the framework keeps it for later.
    Queued,
    /// It ran.
    Ran,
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
            let range = session.range.clone();
            if session.when.replace(When::Ran) == When::Queued {
                trace::count(Counter::EditsQueuedRan);
            }
            core.edit(ec, &context, purpose, range.as_ref());
            S_OK
        })
    }
}
