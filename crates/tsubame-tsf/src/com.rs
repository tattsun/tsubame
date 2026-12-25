//! COM, by hand: the interfaces of the Text Services Framework that tsubame
//! calls or implements, declared as plain vtable structures.
//!
//! # Why by hand
//!
//! `windows-sys`, which tsubame already depends on, has functions,
//! structures and constants but no COM interfaces. The alternative is
//! Microsoft's `windows` crate, whose `#[implement]` and `#[interface]`
//! macros generate all of this; it would add sixteen packages to a product
//! that has four, among them `syn`, `quote`, `proc-macro2` and
//! `unicode-ident`, which are not Microsoft's and run at build time. A COM
//! interface is nothing more than a table of function pointers in a fixed
//! order, and that order has been frozen since the interfaces shipped, so
//! the tables are written out here instead.
//!
//! The price is that a method in the wrong position, or with the wrong
//! parameters, is a call through the wrong pointer in every application.
//! Two things guard against that:
//!
//! * every interface is declared with all of its methods, in order, with an
//!   interface identifier, in one uniform notation (`interface!`), and CI
//!   compares the declarations (identifier, method names, order, parameter
//!   types) with the tables in the `windows` crate, which Microsoft
//!   generates from the Windows SDK's metadata
//!   (`scripts/check-com-vtables.py`). Methods tsubame never calls are
//!   declared `skip`: they keep their place in the table and get no
//!   signature that could be wrong;
//! * the end-to-end test on the Windows runner goes through the methods
//!   that are called, in both a 64-bit and a 32-bit process.
//!
//! # Conventions
//!
//! A type declared by `interface!` owns one reference to a COM object, as a
//! smart pointer: `Clone` is `AddRef`, `Drop` is `Release`. Its methods are
//! thin `unsafe` wrappers with the parameters of the COM method; safe
//! helpers for the calls tsubame makes are in the modules that make them.
//! For an interface tsubame implements, the vtable structure declared here
//! is what the implementation fills in, so the compiler checks every
//! implemented method against the declaration.

// The declarations follow the Windows SDK's names, and the generated items
// are documented by the SDK, not here.
#![allow(
    non_snake_case,
    missing_docs,
    clippy::too_many_arguments,
    clippy::missing_safety_doc
)]

use core::ffi::c_void;
use core::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU32, Ordering};

pub use windows_sys::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_NOINTERFACE,
    E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, E_UNEXPECTED, HWND, LPARAM, POINT, RECT, S_FALSE, S_OK,
    WPARAM,
};
use windows_sys::Win32::System::Com::{FORMATETC, SAFEARRAY};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::System::Variant::VARIANT;
use windows_sys::Win32::UI::Accessibility::{
    NavigateDirection, ProviderOptions, UIA_PATTERN_ID, UIA_PROPERTY_ID, UiaRect,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows_sys::Win32::UI::TextServices::{
    TF_DISPLAYATTRIBUTE, TF_HALTCOND, TF_INPUTPROCESSORPROFILE, TF_LANGBARITEMINFO,
    TF_PRESERVEDKEY, TF_SELECTION, TS_ATTRVAL, TS_RUNINFO, TS_SELECTION_ACP, TS_STATUS,
    TS_TEXTCHANGE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::HICON;
pub use windows_sys::core::{BOOL, BSTR, GUID, HRESULT};

/// The three methods every COM interface starts with.
#[repr(C)]
#[derive(Debug)]
pub struct IUnknownVtbl {
    pub QueryInterface: unsafe extern "system" fn(
        this: *mut c_void,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT,
    pub AddRef: unsafe extern "system" fn(this: *mut c_void) -> u32,
    pub Release: unsafe extern "system" fn(this: *mut c_void) -> u32,
}

/// `IUnknown`'s identifier.
pub const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

/// Whether two identifiers are the same.
pub fn same_guid(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

/// Whether an `HRESULT` reports success.
pub fn succeeded(hr: HRESULT) -> bool {
    hr >= 0
}

/// `Ok` for a success code, the code itself otherwise.
pub fn check(hr: HRESULT) -> Result<(), HRESULT> {
    if succeeded(hr) { Ok(()) } else { Err(hr) }
}

/// Creates a COM object of a system class and returns the interface `T` of
/// it.
pub fn create_instance<T: Interface>(clsid: &GUID) -> Result<T, HRESULT> {
    let mut out: *mut c_void = ptr::null_mut();
    // SAFETY: the pointers are valid for the call; on success `out` is an
    // interface pointer of the requested type with a reference for us.
    unsafe {
        check(windows_sys::Win32::System::Com::CoCreateInstance(
            clsid,
            ptr::null_mut(),
            windows_sys::Win32::System::Com::CLSCTX_INPROC_SERVER,
            &T::IID,
            &mut out,
        ))?;
        T::from_raw(out).ok_or(E_NOINTERFACE)
    }
}

/// An owned reference to a COM object through one of its interfaces.
pub trait Interface: Sized {
    /// The interface's identifier.
    const IID: GUID;

    /// Takes over one reference. `None` for a null pointer.
    ///
    /// # Safety
    /// `raw` must be null or a pointer to this interface of a live COM
    /// object, and the caller must own a reference that it gives up.
    unsafe fn from_raw(raw: *mut c_void) -> Option<Self>;

    /// The interface pointer. The reference stays with `self`.
    fn as_raw(&self) -> *mut c_void;

    /// Adds a reference to a pointer somebody else owns. `None` for a null
    /// pointer.
    ///
    /// # Safety
    /// `raw` must be null or a pointer to this interface of a live COM
    /// object.
    unsafe fn from_borrowed(raw: *mut c_void) -> Option<Self> {
        if raw.is_null() {
            return None;
        }
        // SAFETY: `raw` points to a live COM object (the caller's promise),
        // whose first field is a pointer to a table that starts with the
        // three IUnknown methods.
        unsafe {
            let vtbl = *(raw as *const *const IUnknownVtbl);
            ((*vtbl).AddRef)(raw);
            Self::from_raw(raw)
        }
    }

    /// Asks the object for another of its interfaces.
    fn cast<T: Interface>(&self) -> Result<T, HRESULT> {
        let mut out: *mut c_void = ptr::null_mut();
        // SAFETY: `self` holds a reference to a live COM object; the
        // out-parameter is valid for writes. On success the object returns
        // a pointer to the requested interface with a reference for us.
        unsafe {
            let vtbl = *(self.as_raw() as *const *const IUnknownVtbl);
            let hr = ((*vtbl).QueryInterface)(self.as_raw(), &T::IID, &mut out);
            if !succeeded(hr) {
                return Err(hr);
            }
            T::from_raw(out).ok_or(E_NOINTERFACE)
        }
    }

    /// Whether `raw` is this very interface pointer.
    fn is(&self, raw: *mut c_void) -> bool {
        self.as_raw() == raw
    }
}

/// Declares a COM interface: its vtable structure (methods in order after
/// the three of `IUnknown`) and an owning pointer type with one wrapper per
/// declared method. `skip Name;` reserves the slot of a method that is not
/// called.
macro_rules! interface {
    ($(#[$meta:meta])* $name:ident, $vtbl:ident, $iid:literal; $($body:tt)*) => {
        interface!(@munch [$(#[$meta])*] $name, $vtbl, $iid, [] [] $($body)*);
    };
    (@munch $metas:tt $name:ident, $vtbl:ident, $iid:literal, [$($fields:tt)*] [$($methods:tt)*]
        fn $method:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty; $($rest:tt)*) => {
        interface!(@munch $metas $name, $vtbl, $iid,
            [$($fields)*
                pub $method: unsafe extern "system" fn(this: *mut c_void $(, $arg: $ty)*) -> $ret,]
            [$($methods)*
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
    (@munch $metas:tt $name:ident, $vtbl:ident, $iid:literal, [$($fields:tt)*] [$($methods:tt)*]
        skip $method:ident; $($rest:tt)*) => {
        interface!(@munch $metas $name, $vtbl, $iid,
            [$($fields)* pub $method: usize,] [$($methods)*] $($rest)*);
    };
    (@munch [$(#[$meta:meta])*] $name:ident, $vtbl:ident, $iid:literal,
        [$($fields:tt)*] [$($methods:tt)*]) => {
        #[repr(C)]
        #[derive(Debug)]
        #[allow(dead_code)]
        pub struct $vtbl {
            pub base: IUnknownVtbl,
            $($fields)*
        }

        $(#[$meta])*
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

        impl Clone for $name {
            fn clone(&self) -> Self {
                // SAFETY: `self` holds a reference to a live object.
                unsafe {
                    let vtbl = *(self.0.as_ptr() as *const *const IUnknownVtbl);
                    ((*vtbl).AddRef)(self.0.as_ptr());
                }
                $name(self.0)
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

        impl core::fmt::Debug for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(stringify!($name))
            }
        }
    };
}

// -- Interfaces tsubame calls -------------------------------------------------

interface!(IUnknown, IUnknownOnlyVtbl, 0x00000000_0000_0000_c000_000000000046;);

interface!(ITfThreadMgr, ITfThreadMgrVtbl, 0xaa80e801_2021_11d2_93e0_0060b067b86e;
    fn Activate(ptid: *mut u32) -> HRESULT;
    fn Deactivate() -> HRESULT;
    fn CreateDocumentMgr(ppdim: *mut *mut c_void) -> HRESULT;
    skip EnumDocumentMgrs;
    fn GetFocus(ppdimfocus: *mut *mut c_void) -> HRESULT;
    fn SetFocus(pdimfocus: *mut c_void) -> HRESULT;
    fn AssociateFocus(hwnd: HWND, pdimnew: *mut c_void, ppdimprev: *mut *mut c_void) -> HRESULT;
    skip IsThreadFocus;
    fn GetFunctionProvider(clsid: *const GUID, ppfuncprov: *mut *mut c_void) -> HRESULT;
    skip EnumFunctionProviders;
    skip GetGlobalCompartment;
);

// A document is made (`CreateContext`, `Push`, `Pop`) by the test probe
// only, for the text field of its own.
interface!(ITfDocumentMgr, ITfDocumentMgrVtbl, 0xaa80e7f4_2021_11d2_93e0_0060b067b86e;
    fn CreateContext(tidowner: u32, dwflags: u32, punk: *mut c_void, ppic: *mut *mut c_void, pectextstore: *mut u32) -> HRESULT;
    fn Push(pic: *mut c_void) -> HRESULT;
    fn Pop(dwflags: u32) -> HRESULT;
    fn GetTop(ppic: *mut *mut c_void) -> HRESULT;
    skip GetBase;
    skip EnumContexts;
);

interface!(ITfContext, ITfContextVtbl, 0xaa80e7fd_2021_11d2_93e0_0060b067b86e;
    fn RequestEditSession(tid: u32, pes: *mut c_void, dwflags: u32, phrsession: *mut HRESULT) -> HRESULT;
    skip InWriteSession;
    fn GetSelection(ec: u32, ulindex: u32, ulcount: u32, pselection: *mut TF_SELECTION, pcfetched: *mut u32) -> HRESULT;
    fn SetSelection(ec: u32, ulcount: u32, pselection: *const TF_SELECTION) -> HRESULT;
    skip GetStart;
    skip GetEnd;
    fn GetActiveView(ppview: *mut *mut c_void) -> HRESULT;
    skip EnumViews;
    fn GetStatus(pdcs: *mut TS_STATUS) -> HRESULT;
    fn GetProperty(guidprop: *const GUID, ppprop: *mut *mut c_void) -> HRESULT;
    fn GetAppProperty(guidprop: *const GUID, ppprop: *mut *mut c_void) -> HRESULT;
    skip TrackProperties;
    skip EnumProperties;
    fn GetDocumentMgr(ppdm: *mut *mut c_void) -> HRESULT;
    skip CreateRangeBackup;
);

interface!(ITfRange, ITfRangeVtbl, 0xaa80e7ff_2021_11d2_93e0_0060b067b86e;
    fn GetText(ec: u32, dwflags: u32, pchtext: *mut u16, cchmax: u32, pcch: *mut u32) -> HRESULT;
    fn SetText(ec: u32, dwflags: u32, pchtext: *const u16, cch: i32) -> HRESULT;
    fn GetFormattedText(ec: u32, ppdataobject: *mut *mut c_void) -> HRESULT;
    skip GetEmbedded;
    fn InsertEmbedded(ec: u32, dwflags: u32, pdataobject: *mut c_void) -> HRESULT;
    fn ShiftStart(ec: u32, cchreq: i32, pcch: *mut i32, phalt: *const TF_HALTCOND) -> HRESULT;
    fn ShiftEnd(ec: u32, cchreq: i32, pcch: *mut i32, phalt: *const TF_HALTCOND) -> HRESULT;
    skip ShiftStartToRange;
    skip ShiftEndToRange;
    skip ShiftStartRegion;
    skip ShiftEndRegion;
    fn IsEmpty(ec: u32, pfempty: *mut BOOL) -> HRESULT;
    fn Collapse(ec: u32, apos: i32) -> HRESULT;
    skip IsEqualStart;
    skip IsEqualEnd;
    skip CompareStart;
    skip CompareEnd;
    skip AdjustForInsert;
    skip GetGravity;
    skip SetGravity;
    fn Clone(ppclone: *mut *mut c_void) -> HRESULT;
    fn GetContext(ppcontext: *mut *mut c_void) -> HRESULT;
);

interface!(ITfInsertAtSelection, ITfInsertAtSelectionVtbl, 0x55ce16ba_3014_41c1_9ceb_fade1446ac6c;
    fn InsertTextAtSelection(ec: u32, dwflags: u32, pchtext: *const u16, cch: i32, pprange: *mut *mut c_void) -> HRESULT;
    skip InsertEmbeddedAtSelection;
);

interface!(ITfContextComposition, ITfContextCompositionVtbl, 0xd40c8aae_ac92_4fc7_9a11_0ee0e23aa39b;
    fn StartComposition(ecwrite: u32, pcompositionrange: *mut c_void, psink: *mut c_void, ppcomposition: *mut *mut c_void) -> HRESULT;
    skip EnumCompositions;
    skip FindComposition;
    skip TakeOwnership;
);

interface!(ITfComposition, ITfCompositionVtbl, 0x20168d64_5a8f_4a5a_b7bd_cfa29f4d0fd9;
    fn GetRange(pprange: *mut *mut c_void) -> HRESULT;
    skip ShiftStart;
    skip ShiftEnd;
    fn EndComposition(ecwrite: u32) -> HRESULT;
);

interface!(ITfContextView, ITfContextViewVtbl, 0x2433bf8e_0f9b_435c_ba2c_180611978c30;
    skip GetRangeFromPoint;
    fn GetTextExt(ec: u32, prange: *mut c_void, prc: *mut RECT, pfclipped: *mut BOOL) -> HRESULT;
    fn GetScreenExt(prc: *mut RECT) -> HRESULT;
    fn GetWnd(phwnd: *mut HWND) -> HRESULT;
);

interface!(ITfSourceSingle, ITfSourceSingleVtbl, 0x73131f9c_56a9_49dd_b0ee_d046633f7528;
    fn AdviseSingleSink(tid: u32, riid: *const GUID, punk: *mut c_void) -> HRESULT;
    fn UnadviseSingleSink(tid: u32, riid: *const GUID) -> HRESULT;
);

interface!(ITfSource, ITfSourceVtbl, 0x4ea48a35_60ae_446f_8fd6_e6a8d82459f7;
    fn AdviseSink(riid: *const GUID, punk: *mut c_void, pdwcookie: *mut u32) -> HRESULT;
    fn UnadviseSink(dwcookie: u32) -> HRESULT;
);

// The four key methods (`TestKeyDown` to `KeyUp`) are called by the test
// probe only, which hands keys to the framework the way an application's
// message loop does.
interface!(ITfKeystrokeMgr, ITfKeystrokeMgrVtbl, 0xaa80e7f0_2021_11d2_93e0_0060b067b86e;
    fn AdviseKeyEventSink(tid: u32, psink: *mut c_void, fforeground: BOOL) -> HRESULT;
    fn UnadviseKeyEventSink(tid: u32) -> HRESULT;
    skip GetForeground;
    fn TestKeyDown(wparam: WPARAM, lparam: LPARAM, pfeaten: *mut BOOL) -> HRESULT;
    fn TestKeyUp(wparam: WPARAM, lparam: LPARAM, pfeaten: *mut BOOL) -> HRESULT;
    fn KeyDown(wparam: WPARAM, lparam: LPARAM, pfeaten: *mut BOOL) -> HRESULT;
    fn KeyUp(wparam: WPARAM, lparam: LPARAM, pfeaten: *mut BOOL) -> HRESULT;
    skip GetPreservedKey;
    skip IsPreservedKey;
    fn PreserveKey(tid: u32, rguid: *const GUID, prekey: *const TF_PRESERVEDKEY, pchdesc: *const u16, cchdesc: u32) -> HRESULT;
    fn UnpreserveKey(rguid: *const GUID, pprekey: *const TF_PRESERVEDKEY) -> HRESULT;
    skip SetPreservedKeyDescription;
    skip GetPreservedKeyDescription;
    skip SimulatePreservedKey;
);

interface!(ITfCategoryMgr, ITfCategoryMgrVtbl, 0xc3acefb5_f69d_4905_938f_fcadcf4be830;
    fn RegisterCategory(rclsid: *const GUID, rcatid: *const GUID, rguid: *const GUID) -> HRESULT;
    fn UnregisterCategory(rclsid: *const GUID, rcatid: *const GUID, rguid: *const GUID) -> HRESULT;
    skip EnumCategoriesInItem;
    skip EnumItemsInCategory;
    skip FindClosestCategory;
    skip RegisterGUIDDescription;
    skip UnregisterGUIDDescription;
    skip GetGUIDDescription;
    skip RegisterGUIDDWORD;
    skip UnregisterGUIDDWORD;
    skip GetGUIDDWORD;
    fn RegisterGUID(rguid: *const GUID, pguidatom: *mut u32) -> HRESULT;
    skip GetGUID;
    skip IsEqualTfGuidAtom;
);

interface!(ITfInputProcessorProfileMgr, ITfInputProcessorProfileMgrVtbl, 0x71c6e74c_0f28_11d8_a82a_00065b84435c;
    fn ActivateProfile(dwprofiletype: u32, langid: u16, clsid: *const GUID, guidprofile: *const GUID, hkl: HKL, dwflags: u32) -> HRESULT;
    skip DeactivateProfile;
    skip GetProfile;
    fn EnumProfiles(langid: u16, ppenum: *mut *mut c_void) -> HRESULT;
    skip ReleaseInputProcessor;
    fn RegisterProfile(rclsid: *const GUID, langid: u16, guidprofile: *const GUID, pchdesc: *const u16, cchdesc: u32, pchiconfile: *const u16, cchfile: u32, uiconindex: u32, hklsubstitute: HKL, dwpreferredlayout: u32, benabledbydefault: BOOL, dwflags: u32) -> HRESULT;
    fn UnregisterProfile(rclsid: *const GUID, langid: u16, guidprofile: *const GUID, dwflags: u32) -> HRESULT;
    fn GetActiveProfile(catid: *const GUID, pprofile: *mut TF_INPUTPROCESSORPROFILE) -> HRESULT;
);

interface!(IEnumTfInputProcessorProfiles, IEnumTfInputProcessorProfilesVtbl, 0x71c6e74d_0f28_11d8_a82a_00065b84435c;
    skip Clone;
    fn Next(ulcount: u32, pprofile: *mut TF_INPUTPROCESSORPROFILE, pcfetch: *mut u32) -> HRESULT;
    skip Reset;
    skip Skip;
);

interface!(ITfCompartmentMgr, ITfCompartmentMgrVtbl, 0x7dcf57ac_18ad_438b_824d_979bffb74b7c;
    fn GetCompartment(rguid: *const GUID, ppcomp: *mut *mut c_void) -> HRESULT;
    skip ClearCompartment;
    skip EnumCompartments;
);

interface!(ITfCompartment, ITfCompartmentVtbl, 0xbb08f7a9_607a_4384_8623_056892b64371;
    fn SetValue(tid: u32, pvarvalue: *const VARIANT) -> HRESULT;
    fn GetValue(pvarvalue: *mut VARIANT) -> HRESULT;
);

interface!(ITfReadOnlyProperty, ITfReadOnlyPropertyVtbl, 0x17d49a3d_f8b8_4b2f_b254_52319dd64c53;
    skip GetType;
    skip EnumRanges;
    fn GetValue(ec: u32, prange: *mut c_void, pvarvalue: *mut VARIANT) -> HRESULT;
    skip GetContext;
);

interface!(ITfProperty, ITfPropertyVtbl, 0xe2449660_9542_11d2_bf46_00105a2799b5;
    skip GetType;
    skip EnumRanges;
    skip GetValue;
    skip GetContext;
    skip FindRange;
    skip SetValueStore;
    fn SetValue(ec: u32, prange: *mut c_void, pvarvalue: *const VARIANT) -> HRESULT;
    fn Clear(ec: u32, prange: *mut c_void) -> HRESULT;
);

interface!(ITfInputScope, ITfInputScopeVtbl, 0xfde1eaee_6924_4cdf_91e7_da38cff5559d;
    fn GetInputScopes(pprginputscopes: *mut *mut i32, pccount: *mut u32) -> HRESULT;
    skip GetPhrase;
    skip GetRegularExpression;
    skip GetSRGS;
    skip GetXML;
);

interface!(ITfLangBarItemMgr, ITfLangBarItemMgrVtbl, 0xba468c55_9956_4fb1_a59d_52a7dd7cc6aa;
    skip EnumItems;
    fn GetItem(rguid: *const GUID, ppitem: *mut *mut c_void) -> HRESULT;
    fn AddItem(punk: *mut c_void) -> HRESULT;
    fn RemoveItem(punk: *mut c_void) -> HRESULT;
    skip AdviseItemSink;
    skip UnadviseItemSink;
    skip GetItemFloatingRect;
    skip GetItemsStatus;
    skip GetItemNum;
    skip GetItems;
    skip AdviseItemsSink;
    skip UnadviseItemsSink;
);

interface!(ITfLangBarItemSink, ITfLangBarItemSinkVtbl, 0x57dbe1a0_de25_11d2_afdd_00105a2799b5;
    fn OnUpdate(dwflags: u32) -> HRESULT;
);

// UI elements: how the lists on screen are announced to an application
// that may draw them itself, a full-screen game in UI-less mode
// (crates/tsubame-tsf/src/elements.rs). The probe calls the methods the
// application calls.

interface!(ITfUIElementMgr, ITfUIElementMgrVtbl, 0xea1ea135_19df_11d7_a6d2_00065b84435c;
    fn BeginUIElement(pelement: *mut c_void, pbshow: *mut BOOL, pdwuielementid: *mut u32) -> HRESULT;
    fn UpdateUIElement(dwuielementid: u32) -> HRESULT;
    fn EndUIElement(dwuielementid: u32) -> HRESULT;
    fn GetUIElement(dwuielementid: u32, ppelement: *mut *mut c_void) -> HRESULT;
    skip EnumUIElements;
);

// -- Interfaces tsubame implements --------------------------------------------
//
// For these the vtable structure is what matters; the pointer types and
// their wrappers exist only because the same macro declares them.

interface!(ITfUIElement, ITfUIElementVtbl, 0xea1ea137_19df_11d7_a6d2_00065b84435c;
    fn GetDescription(pbstrdescription: *mut BSTR) -> HRESULT;
    fn GetGUID(pguid: *mut GUID) -> HRESULT;
    fn Show(bshow: BOOL) -> HRESULT;
    fn IsShown(pbshow: *mut BOOL) -> HRESULT;
);

// `ITfCandidateListUIElement` extends `ITfUIElement`, and
// `ITfCandidateListUIElementBehavior` extends it: one table of all three
// is what the lists on screen are (crates/tsubame-tsf/src/elements.rs).
interface!(ITfCandidateListUIElement, ITfCandidateListUIElementVtbl, 0xea1ea138_19df_11d7_a6d2_00065b84435c;
    fn GetDescription(pbstrdescription: *mut BSTR) -> HRESULT;
    fn GetGUID(pguid: *mut GUID) -> HRESULT;
    fn Show(bshow: BOOL) -> HRESULT;
    fn IsShown(pbshow: *mut BOOL) -> HRESULT;
    fn GetUpdatedFlags(pdwflags: *mut u32) -> HRESULT;
    fn GetDocumentMgr(ppdim: *mut *mut c_void) -> HRESULT;
    fn GetCount(pucount: *mut u32) -> HRESULT;
    fn GetSelection(puindex: *mut u32) -> HRESULT;
    fn GetString(uindex: u32, pstr: *mut BSTR) -> HRESULT;
    fn GetPageIndex(pindex: *mut u32, size: u32, pupagecnt: *mut u32) -> HRESULT;
    fn SetPageIndex(pindex: *const u32, upagecnt: u32) -> HRESULT;
    fn GetCurrentPage(pupage: *mut u32) -> HRESULT;
);

interface!(ITfCandidateListUIElementBehavior, ITfCandidateListUIElementBehaviorVtbl, 0x85fad185_58ce_497a_9460_355366b64b9a;
    fn GetDescription(pbstrdescription: *mut BSTR) -> HRESULT;
    fn GetGUID(pguid: *mut GUID) -> HRESULT;
    fn Show(bshow: BOOL) -> HRESULT;
    fn IsShown(pbshow: *mut BOOL) -> HRESULT;
    fn GetUpdatedFlags(pdwflags: *mut u32) -> HRESULT;
    fn GetDocumentMgr(ppdim: *mut *mut c_void) -> HRESULT;
    fn GetCount(pucount: *mut u32) -> HRESULT;
    fn GetSelection(puindex: *mut u32) -> HRESULT;
    fn GetString(uindex: u32, pstr: *mut BSTR) -> HRESULT;
    fn GetPageIndex(pindex: *mut u32, size: u32, pupagecnt: *mut u32) -> HRESULT;
    fn SetPageIndex(pindex: *const u32, upagecnt: u32) -> HRESULT;
    fn GetCurrentPage(pupage: *mut u32) -> HRESULT;
    fn SetSelection(nindex: u32) -> HRESULT;
    fn Finalize() -> HRESULT;
    fn Abort() -> HRESULT;
);

// Implemented by the probe, as an application in UI-less mode does.
interface!(ITfUIElementSink, ITfUIElementSinkVtbl, 0xea1ea136_19df_11d7_a6d2_00065b84435c;
    fn BeginUIElement(dwuielementid: u32, pbshow: *mut BOOL) -> HRESULT;
    fn UpdateUIElement(dwuielementid: u32) -> HRESULT;
    fn EndUIElement(dwuielementid: u32) -> HRESULT;
);

interface!(IClassFactory, IClassFactoryVtbl, 0x00000001_0000_0000_c000_000000000046;
    fn CreateInstance(punkouter: *mut c_void, riid: *const GUID, ppvobject: *mut *mut c_void) -> HRESULT;
    fn LockServer(flock: BOOL) -> HRESULT;
);

interface!(ITfTextInputProcessor, ITfTextInputProcessorVtbl, 0xaa80e7f7_2021_11d2_93e0_0060b067b86e;
    fn Activate(ptim: *mut c_void, tid: u32) -> HRESULT;
    fn Deactivate() -> HRESULT;
);

interface!(ITfTextInputProcessorEx, ITfTextInputProcessorExVtbl, 0x6e4e2102_f9cd_433d_b496_303ce03a6507;
    fn Activate(ptim: *mut c_void, tid: u32) -> HRESULT;
    fn Deactivate() -> HRESULT;
    fn ActivateEx(ptim: *mut c_void, tid: u32, dwflags: u32) -> HRESULT;
);

interface!(ITfThreadMgrEventSink, ITfThreadMgrEventSinkVtbl, 0xaa80e80e_2021_11d2_93e0_0060b067b86e;
    fn OnInitDocumentMgr(pdim: *mut c_void) -> HRESULT;
    fn OnUninitDocumentMgr(pdim: *mut c_void) -> HRESULT;
    fn OnSetFocus(pdimfocus: *mut c_void, pdimprevfocus: *mut c_void) -> HRESULT;
    fn OnPushContext(pic: *mut c_void) -> HRESULT;
    fn OnPopContext(pic: *mut c_void) -> HRESULT;
);

interface!(ITfKeyEventSink, ITfKeyEventSinkVtbl, 0xaa80e7f5_2021_11d2_93e0_0060b067b86e;
    fn OnSetFocus(fforeground: BOOL) -> HRESULT;
    fn OnTestKeyDown(pic: *mut c_void, wparam: WPARAM, lparam: LPARAM, pfeaten: *mut BOOL) -> HRESULT;
    fn OnTestKeyUp(pic: *mut c_void, wparam: WPARAM, lparam: LPARAM, pfeaten: *mut BOOL) -> HRESULT;
    fn OnKeyDown(pic: *mut c_void, wparam: WPARAM, lparam: LPARAM, pfeaten: *mut BOOL) -> HRESULT;
    fn OnKeyUp(pic: *mut c_void, wparam: WPARAM, lparam: LPARAM, pfeaten: *mut BOOL) -> HRESULT;
    fn OnPreservedKey(pic: *mut c_void, rguid: *const GUID, pfeaten: *mut BOOL) -> HRESULT;
);

interface!(ITfCompositionSink, ITfCompositionSinkVtbl, 0xa781718c_579a_4b15_a280_32b8577acc5e;
    fn OnCompositionTerminated(ecwrite: u32, pcomposition: *mut c_void) -> HRESULT;
);

interface!(ITfCompartmentEventSink, ITfCompartmentEventSinkVtbl, 0x743abd5f_f26d_48df_8cc5_238492419b64;
    fn OnChange(rguid: *const GUID) -> HRESULT;
);

interface!(ITfTextLayoutSink, ITfTextLayoutSinkVtbl, 0x2af2d06a_dd5b_4927_a0b4_54f19c91fade;
    fn OnLayoutChange(pic: *mut c_void, lcode: i32, pview: *mut c_void) -> HRESULT;
);

interface!(ITfEditSession, ITfEditSessionVtbl, 0xaa80e803_2021_11d2_93e0_0060b067b86e;
    fn DoEditSession(ec: u32) -> HRESULT;
);

interface!(ITfLangBarItem, ITfLangBarItemVtbl, 0x73540d69_edeb_4ee9_96c9_23aa30b25916;
    fn GetInfo(pinfo: *mut TF_LANGBARITEMINFO) -> HRESULT;
    fn GetStatus(pdwstatus: *mut u32) -> HRESULT;
    fn Show(fshow: BOOL) -> HRESULT;
    fn GetTooltipString(pbstrtooltip: *mut BSTR) -> HRESULT;
);

// `ITfLangBarItemButton` extends `ITfLangBarItem`: its table starts with
// the four methods above. The point of a click is passed by value.
interface!(ITfLangBarItemButton, ITfLangBarItemButtonVtbl, 0x28c7f1d0_de25_11d2_afdd_00105a2799b5;
    fn GetInfo(pinfo: *mut TF_LANGBARITEMINFO) -> HRESULT;
    fn GetStatus(pdwstatus: *mut u32) -> HRESULT;
    fn Show(fshow: BOOL) -> HRESULT;
    fn GetTooltipString(pbstrtooltip: *mut BSTR) -> HRESULT;
    fn OnClick(click: i32, pt: POINT, prcarea: *const RECT) -> HRESULT;
    fn InitMenu(pmenu: *mut c_void) -> HRESULT;
    fn OnMenuSelect(wid: u32) -> HRESULT;
    fn GetIcon(phicon: *mut HICON) -> HRESULT;
    fn GetText(pbstrtext: *mut BSTR) -> HRESULT;
);

interface!(ITfFunctionProvider, ITfFunctionProviderVtbl, 0x101d6610_0990_11d3_8df0_00105a2799b5;
    fn GetType(pguid: *mut GUID) -> HRESULT;
    fn GetDescription(pbstrdesc: *mut BSTR) -> HRESULT;
    fn GetFunction(rguid: *const GUID, riid: *const GUID, ppunk: *mut *mut c_void) -> HRESULT;
);

interface!(ITfFunction, ITfFunctionVtbl, 0xdb593490_098f_11d3_8df0_00105a2799b5;
    fn GetDisplayName(pbstrname: *mut BSTR) -> HRESULT;
);

// `ITfFnReconversion` extends `ITfFunction`: its table starts with the one
// method above.
interface!(ITfFnReconversion, ITfFnReconversionVtbl, 0x4cea93c0_0a58_11d3_8df0_00105a2799b5;
    fn GetDisplayName(pbstrname: *mut BSTR) -> HRESULT;
    fn QueryRange(prange: *mut c_void, ppnewrange: *mut *mut c_void, pfconvertable: *mut BOOL) -> HRESULT;
    fn GetReconversion(prange: *mut c_void, ppcandlist: *mut *mut c_void) -> HRESULT;
    fn Reconvert(prange: *mut c_void) -> HRESULT;
);

interface!(ITfDisplayAttributeProvider, ITfDisplayAttributeProviderVtbl, 0xfee47777_163c_4769_996a_6e9c50ad8f54;
    fn EnumDisplayAttributeInfo(ppenum: *mut *mut c_void) -> HRESULT;
    fn GetDisplayAttributeInfo(guid: *const GUID, ppinfo: *mut *mut c_void) -> HRESULT;
);

interface!(ITfDisplayAttributeInfo, ITfDisplayAttributeInfoVtbl, 0x70528852_2f26_4aea_8c96_215150578932;
    fn GetGUID(pguid: *mut GUID) -> HRESULT;
    fn GetDescription(pbstrdesc: *mut BSTR) -> HRESULT;
    fn GetAttributeInfo(pda: *mut TF_DISPLAYATTRIBUTE) -> HRESULT;
    fn SetAttributeInfo(pda: *const TF_DISPLAYATTRIBUTE) -> HRESULT;
    fn Reset() -> HRESULT;
);

interface!(IEnumTfDisplayAttributeInfo, IEnumTfDisplayAttributeInfoVtbl, 0x7cef04d7_cb75_4e80_a7ab_5f5bc7d332de;
    fn Clone(ppenum: *mut *mut c_void) -> HRESULT;
    fn Next(ulcount: u32, rginfo: *mut *mut c_void, pcfetched: *mut u32) -> HRESULT;
    fn Reset() -> HRESULT;
    fn Skip(ulcount: u32) -> HRESULT;
);

// UI Automation, as a provider: what the candidate window gives screen
// readers (crates/tsubame-tsf/src/access.rs). The `windows` crate names
// the property getters without their `get_` prefix, and so do these.

interface!(IRawElementProviderSimple, IRawElementProviderSimpleVtbl, 0xd6dd68d1_86fd_4332_8666_9abedea2d24c;
    fn ProviderOptions(retval: *mut ProviderOptions) -> HRESULT;
    fn GetPatternProvider(patternid: UIA_PATTERN_ID, retval: *mut *mut c_void) -> HRESULT;
    fn GetPropertyValue(propertyid: UIA_PROPERTY_ID, retval: *mut VARIANT) -> HRESULT;
    fn HostRawElementProvider(retval: *mut *mut c_void) -> HRESULT;
);

interface!(IRawElementProviderFragment, IRawElementProviderFragmentVtbl, 0xf7063da8_8359_439c_9297_bbc5299a7d87;
    fn Navigate(direction: NavigateDirection, retval: *mut *mut c_void) -> HRESULT;
    fn GetRuntimeId(retval: *mut *mut SAFEARRAY) -> HRESULT;
    fn BoundingRectangle(retval: *mut UiaRect) -> HRESULT;
    fn GetEmbeddedFragmentRoots(retval: *mut *mut SAFEARRAY) -> HRESULT;
    fn SetFocus() -> HRESULT;
    fn FragmentRoot(retval: *mut *mut c_void) -> HRESULT;
);

interface!(IRawElementProviderFragmentRoot, IRawElementProviderFragmentRootVtbl, 0x620ce2a5_ab8f_40a9_86cb_de3c75599b58;
    fn ElementProviderFromPoint(x: f64, y: f64, retval: *mut *mut c_void) -> HRESULT;
    fn GetFocus(retval: *mut *mut c_void) -> HRESULT;
);

interface!(ISelectionProvider, ISelectionProviderVtbl, 0xfb8b03af_3bdf_48d4_bd36_1a65793be168;
    fn GetSelection(retval: *mut *mut SAFEARRAY) -> HRESULT;
    fn CanSelectMultiple(retval: *mut BOOL) -> HRESULT;
    fn IsSelectionRequired(retval: *mut BOOL) -> HRESULT;
);

interface!(ISelectionItemProvider, ISelectionItemProviderVtbl, 0x2acad808_b2d4_452d_a407_91ff1ad167b2;
    fn Select() -> HRESULT;
    fn AddToSelection() -> HRESULT;
    fn RemoveFromSelection() -> HRESULT;
    fn IsSelected(retval: *mut BOOL) -> HRESULT;
    fn SelectionContainer(retval: *mut *mut c_void) -> HRESULT;
);

interface!(IInvokeProvider, IInvokeProviderVtbl, 0x54fcb24b_e18e_47a2_b4d3_eccbe77599a2;
    fn Invoke() -> HRESULT;
);

// -- Objects tsubame implements -----------------------------------------------

// -- Interfaces the test probe implements ------------------------------------
//
// An application's side of the framework: a text field with a text engine
// of its own (crates/tsubame-tsf/src/bin/probe/field.rs). The text service
// uses none of them.

interface!(ITextStoreACP, ITextStoreACPVtbl, 0x28888fe3_c2a0_483a_a3ea_8cb1ce51ff3d;
    fn AdviseSink(riid: *const GUID, punk: *mut c_void, dwmask: u32) -> HRESULT;
    fn UnadviseSink(punk: *mut c_void) -> HRESULT;
    fn RequestLock(dwlockflags: u32, phrsession: *mut HRESULT) -> HRESULT;
    fn GetStatus(pdcs: *mut TS_STATUS) -> HRESULT;
    fn QueryInsert(acpteststart: i32, acptestend: i32, cch: u32, pacpresultstart: *mut i32, pacpresultend: *mut i32) -> HRESULT;
    fn GetSelection(ulindex: u32, ulcount: u32, pselection: *mut TS_SELECTION_ACP, pcfetched: *mut u32) -> HRESULT;
    fn SetSelection(ulcount: u32, pselection: *const TS_SELECTION_ACP) -> HRESULT;
    fn GetText(acpstart: i32, acpend: i32, pchplain: *mut u16, cchplainreq: u32, pcchplainret: *mut u32, prgruninfo: *mut TS_RUNINFO, cruninforeq: u32, pcruninforet: *mut u32, pacpnext: *mut i32) -> HRESULT;
    fn SetText(dwflags: u32, acpstart: i32, acpend: i32, pchtext: *const u16, cch: u32, pchange: *mut TS_TEXTCHANGE) -> HRESULT;
    fn GetFormattedText(acpstart: i32, acpend: i32, ppdataobject: *mut *mut c_void) -> HRESULT;
    fn GetEmbedded(acppos: i32, rguidservice: *const GUID, riid: *const GUID, ppunk: *mut *mut c_void) -> HRESULT;
    fn QueryInsertEmbedded(pguidservice: *const GUID, pformatetc: *const FORMATETC, pfinsertable: *mut BOOL) -> HRESULT;
    fn InsertEmbedded(dwflags: u32, acpstart: i32, acpend: i32, pdataobject: *mut c_void, pchange: *mut TS_TEXTCHANGE) -> HRESULT;
    fn InsertTextAtSelection(dwflags: u32, pchtext: *const u16, cch: u32, pacpstart: *mut i32, pacpend: *mut i32, pchange: *mut TS_TEXTCHANGE) -> HRESULT;
    fn InsertEmbeddedAtSelection(dwflags: u32, pdataobject: *mut c_void, pacpstart: *mut i32, pacpend: *mut i32, pchange: *mut TS_TEXTCHANGE) -> HRESULT;
    fn RequestSupportedAttrs(dwflags: u32, cfilterattrs: u32, pafilterattrs: *const GUID) -> HRESULT;
    fn RequestAttrsAtPosition(acppos: i32, cfilterattrs: u32, pafilterattrs: *const GUID, dwflags: u32) -> HRESULT;
    fn RequestAttrsTransitioningAtPosition(acppos: i32, cfilterattrs: u32, pafilterattrs: *const GUID, dwflags: u32) -> HRESULT;
    fn FindNextAttrTransition(acpstart: i32, acphalt: i32, cfilterattrs: u32, pafilterattrs: *const GUID, dwflags: u32, pacpnext: *mut i32, pffound: *mut BOOL, plfoundoffset: *mut i32) -> HRESULT;
    fn RetrieveRequestedAttrs(ulcount: u32, paattrvals: *mut TS_ATTRVAL, pcfetched: *mut u32) -> HRESULT;
    fn GetEndACP(pacp: *mut i32) -> HRESULT;
    fn GetActiveView(pvcview: *mut u32) -> HRESULT;
    fn GetACPFromPoint(vcview: u32, ptscreen: *const POINT, dwflags: u32, pacp: *mut i32) -> HRESULT;
    fn GetTextExt(vcview: u32, acpstart: i32, acpend: i32, prc: *mut RECT, pfclipped: *mut BOOL) -> HRESULT;
    fn GetScreenExt(vcview: u32, prc: *mut RECT) -> HRESULT;
    fn GetWnd(vcview: u32, phwnd: *mut HWND) -> HRESULT;
);

interface!(ITextStoreACPSink, ITextStoreACPSinkVtbl, 0x22d44c94_a419_4542_a272_ae26093ececf;
    fn OnTextChange(dwflags: u32, pchange: *const TS_TEXTCHANGE) -> HRESULT;
    fn OnSelectionChange() -> HRESULT;
    skip OnLayoutChange;
    skip OnStatusChange;
    skip OnAttrsChange;
    fn OnLockGranted(dwlockflags: u32) -> HRESULT;
    skip OnStartEditTransaction;
    skip OnEndEditTransaction;
);

interface!(ITfContextOwnerCompositionSink, ITfContextOwnerCompositionSinkVtbl, 0x5f20aa40_b57a_4f34_96ab_3576f377cc79;
    fn OnStartComposition(pcomposition: *mut c_void, pfok: *mut BOOL) -> HRESULT;
    fn OnUpdateComposition(pcomposition: *mut c_void, prangenew: *mut c_void) -> HRESULT;
    fn OnEndComposition(pcomposition: *mut c_void) -> HRESULT;
);

/// A COM class with a single interface (besides `IUnknown`), implemented
/// by a Rust value.
pub trait ComClass: Sized + 'static {
    /// The vtable structure of the interface.
    type Vtbl: 'static;
    /// The vtable. Its first three entries must be [`object_query_interface`],
    /// [`object_add_ref`] and [`object_release`] for this type.
    const VTBL: &'static Self::Vtbl;
    /// The identifiers the object answers to, besides `IUnknown`.
    const IIDS: &'static [GUID];
}

/// The memory layout of an object of class `T`: a COM object whose only
/// interface pointer is the address of the object itself.
///
/// The objects of a text service belong to the thread that created them
/// (their data is not `Send`), and the framework calls them on that thread.
/// The reference count is atomic all the same, and an object whose last
/// reference is released on another thread is leaked instead of destroyed:
/// a caller that breaks the rule costs a few bytes, not memory safety.
#[repr(C)]
pub struct Object<T: ComClass> {
    vtbl: &'static T::Vtbl,
    refs: AtomicU32,
    /// The thread that created the object.
    thread: u32,
    data: T,
}

impl<T: ComClass> core::fmt::Debug for Object<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Object")
            .field("refs", &self.refs)
            .field("thread", &self.thread)
            .finish_non_exhaustive()
    }
}

/// The identifier of the calling thread.
pub fn current_thread() -> u32 {
    // SAFETY: no preconditions.
    unsafe { GetCurrentThreadId() }
}

/// Creates an object and returns its interface pointer, with one reference
/// that the caller owns.
pub fn new_object<T: ComClass>(data: T) -> *mut c_void {
    Box::into_raw(Box::new(Object {
        vtbl: T::VTBL,
        refs: AtomicU32::new(1),
        thread: current_thread(),
        data,
    }))
    .cast()
}

/// The Rust value behind an interface pointer of class `T`.
///
/// # Safety
/// `this` must be a pointer returned by [`new_object`] for the same `T`
/// whose reference count has not dropped to zero, and the result must not
/// outlive the reference the caller relies on.
pub unsafe fn object_data<'a, T: ComClass>(this: *mut c_void) -> &'a T {
    // SAFETY: see above; `data` is never mutated through this pointer
    // except by interior mutability of `T` itself.
    unsafe { &(*(this as *const Object<T>)).data }
}

/// `IUnknown::QueryInterface` for objects of class `T`.
pub unsafe extern "system" fn object_query_interface<T: ComClass>(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: `out` was checked; COM guarantees that `iid` points to an
    // identifier and that `this` is a live object of this class.
    unsafe {
        *out = ptr::null_mut();
        if iid.is_null() {
            return E_INVALIDARG;
        }
        let iid = &*iid;
        if same_guid(iid, &IID_IUNKNOWN) || T::IIDS.iter().any(|known| same_guid(iid, known)) {
            object_add_ref::<T>(this);
            *out = this;
            return S_OK;
        }
    }
    E_NOINTERFACE
}

/// `IUnknown::AddRef` for objects of class `T`.
pub unsafe extern "system" fn object_add_ref<T: ComClass>(this: *mut c_void) -> u32 {
    // SAFETY: COM guarantees that `this` is a live object of this class.
    let object = unsafe { &*(this as *const Object<T>) };
    object.refs.fetch_add(1, Ordering::Relaxed) + 1
}

/// `IUnknown::Release` for objects of class `T`.
pub unsafe extern "system" fn object_release<T: ComClass>(this: *mut c_void) -> u32 {
    // SAFETY: COM guarantees that `this` is a live object of this class.
    let object = unsafe { &*(this as *const Object<T>) };
    let remaining = object.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 && object.thread == current_thread() {
        // A destructor that panics must not unwind into the caller, which
        // is not Rust.
        crate::guard::run((), || {
            // SAFETY: the last reference is gone, so nobody else can reach
            // the object; it was allocated by `new_object` as a `Box`.
            drop(unsafe { Box::from_raw(this as *mut Object<T>) });
        });
    }
    remaining
}

/// Creates a `VARIANT` holding a 32-bit integer (`VT_I4`).
pub fn variant_i32(value: i32) -> VARIANT {
    // A zeroed VARIANT is VT_EMPTY; writing the discriminant and the
    // matching member of the union makes it a VT_I4. (Writing to a field
    // of a union is safe; only reading one is not.)
    let mut variant = VARIANT::default();
    variant.Anonymous.Anonymous.vt = windows_sys::Win32::System::Variant::VT_I4;
    variant.Anonymous.Anonymous.Anonymous.lVal = value;
    variant
}

/// The 32-bit integer in a `VARIANT`, if that is what it holds.
pub fn variant_as_i32(variant: &VARIANT) -> Option<i32> {
    // SAFETY: the discriminant says which member of the union is valid.
    unsafe {
        if variant.Anonymous.Anonymous.vt == windows_sys::Win32::System::Variant::VT_I4 {
            Some(variant.Anonymous.Anonymous.Anonymous.lVal)
        } else {
            None
        }
    }
}

/// A NUL-terminated UTF-16 copy of `text`.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
