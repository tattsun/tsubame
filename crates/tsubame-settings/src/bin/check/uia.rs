//! What UI Automation, the interface Narrator and other screen readers use,
//! sees of a window's controls: their control types and names.
//!
//! This is the native UI Automation client (`IUIAutomation`, the COM API in
//! UIAutomationCore.dll), which is what screen readers call. The .NET
//! client (`System.Windows.Automation`) is a different implementation with
//! its own proxies for Win32 controls: it reported every control of these
//! windows as a pane named by its own text, so an edit field was "named"
//! by what was typed in it. The answers here are the ones a screen reader
//! gets.
//!
//! The interfaces are declared by hand, as the text service declares its
//! own (crates/tsubame-tsf/src/com.rs), and `scripts/check-com-vtables.py`
//! compares them with Microsoft's `windows` crate in CI.

#![allow(non_snake_case)]

use core::ffi::c_void;
use core::ptr::{NonNull, null_mut};

use windows_sys::Win32::Foundation::{HWND, SysFreeString, SysStringLen};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::UI::Accessibility::{
    CUIAutomation, TreeScope, TreeScope_Children, TreeScope_Descendants, UIA_CONTROLTYPE_ID,
};
use windows_sys::core::{BOOL, BSTR, GUID, HRESULT};

/// One control directly in the window, as UI Automation reports it.
#[derive(Debug, Clone)]
pub struct Control {
    /// The control type's programmatic name without its prefix: `Button`,
    /// `Edit`, `Text`, ...
    pub kind: String,
    pub automation_id: String,
    pub class: String,
    pub focusable: bool,
    pub enabled: bool,
    pub name: String,
    /// The control's own window (a handle, as a number: this crosses
    /// threads), or 0.
    pub window: usize,
}

/// The controls directly in `window` (UI Automation's children of it), in
/// a thread of their own that joins the multithreaded apartment, as UI
/// Automation clients should: the windows asked about belong to another
/// process, and nothing here pumps messages.
pub fn controls(window: HWND) -> Result<Vec<Control>, String> {
    in_thread(window, TreeScope_Children)
}

/// Every element under `window`, at any depth: for windows whose controls
/// have no windows of their own (WinUI's), which are not `window`'s
/// children for UI Automation but its descendants.
pub fn descendants(window: HWND) -> Result<Vec<Control>, String> {
    in_thread(window, TreeScope_Descendants)
}

fn in_thread(window: HWND, scope: TreeScope) -> Result<Vec<Control>, String> {
    let window = window as usize;
    std::thread::spawn(move || {
        // SAFETY: initialises COM for this thread; undone below.
        let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED as u32) };
        if hr < 0 {
            return Err(format!("CoInitializeEx failed: {hr:#010x}"));
        }
        let result = in_apartment(window as HWND, scope);
        // SAFETY: balances the successful CoInitializeEx above; every COM
        // pointer of `in_apartment` has been released by now.
        unsafe { CoUninitialize() };
        result
    })
    .join()
    .map_err(|_| "the UI Automation thread panicked".to_string())?
}

fn in_apartment(window: HWND, scope: TreeScope) -> Result<Vec<Control>, String> {
    let automation: IUIAutomation = create(&CUIAutomation, "CUIAutomation")?;
    let mut raw = null_mut();
    // SAFETY: a live interface; the out-pointer is valid.
    check(
        unsafe { automation.ElementFromHandle(window, &mut raw) },
        "ElementFromHandle",
    )?;
    // SAFETY: on success, an element with a reference for us.
    let root = unsafe { IUIAutomationElement::from_raw(raw) }.ok_or("no element for the window")?;
    let mut raw = null_mut();
    // SAFETY: as above.
    check(
        unsafe { automation.CreateTrueCondition(&mut raw) },
        "CreateTrueCondition",
    )?;
    // SAFETY: as above.
    let all = unsafe { IUIAutomationCondition::from_raw(raw) }.ok_or("no condition")?;
    let mut raw = null_mut();
    // SAFETY: as above; the condition is alive for the call.
    check(
        unsafe { root.FindAll(scope, all.as_raw(), &mut raw) },
        "FindAll",
    )?;
    // SAFETY: as above.
    let found = unsafe { IUIAutomationElementArray::from_raw(raw) }.ok_or("no array")?;
    let mut length = 0;
    // SAFETY: as above.
    check(unsafe { found.Length(&mut length) }, "Length")?;
    let mut controls = Vec::new();
    for index in 0..length {
        let mut raw = null_mut();
        // SAFETY: as above, for an index below the length.
        check(unsafe { found.GetElement(index, &mut raw) }, "GetElement")?;
        // SAFETY: as above.
        let element = unsafe { IUIAutomationElement::from_raw(raw) }.ok_or("no element")?;
        controls.push(describe(&element)?);
    }
    Ok(controls)
}

fn describe(element: &IUIAutomationElement) -> Result<Control, String> {
    let mut kind: UIA_CONTROLTYPE_ID = 0;
    let (mut focusable, mut enabled): (BOOL, BOOL) = (0, 0);
    let mut window: HWND = null_mut();
    // SAFETY: a live element; each out-pointer is valid for its call.
    unsafe {
        check(element.CurrentControlType(&mut kind), "CurrentControlType")?;
        check(
            element.CurrentIsKeyboardFocusable(&mut focusable),
            "CurrentIsKeyboardFocusable",
        )?;
        check(element.CurrentIsEnabled(&mut enabled), "CurrentIsEnabled")?;
        check(
            element.CurrentNativeWindowHandle(&mut window),
            "CurrentNativeWindowHandle",
        )?;
    }
    Ok(Control {
        kind: kind_name(kind),
        // SAFETY: as above.
        automation_id: text(
            |out| unsafe { element.CurrentAutomationId(out) },
            "CurrentAutomationId",
        )?,
        // SAFETY: as above.
        class: text(
            |out| unsafe { element.CurrentClassName(out) },
            "CurrentClassName",
        )?,
        focusable: focusable != 0,
        enabled: enabled != 0,
        // SAFETY: as above.
        name: text(|out| unsafe { element.CurrentName(out) }, "CurrentName")?,
        window: window as usize,
    })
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

fn kind_name(kind: UIA_CONTROLTYPE_ID) -> String {
    const NAMES: [&str; 41] = [
        "Button",
        "Calendar",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "Image",
        "ListItem",
        "List",
        "Menu",
        "MenuBar",
        "MenuItem",
        "ProgressBar",
        "RadioButton",
        "ScrollBar",
        "Slider",
        "Spinner",
        "StatusBar",
        "Tab",
        "TabItem",
        "Text",
        "ToolBar",
        "ToolTip",
        "Tree",
        "TreeItem",
        "Custom",
        "Group",
        "Thumb",
        "DataGrid",
        "DataItem",
        "Document",
        "SplitButton",
        "Window",
        "Pane",
        "Header",
        "HeaderItem",
        "Table",
        "TitleBar",
        "Separator",
        "SemanticZoom",
        "AppBar",
    ];
    kind.checked_sub(50000)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| NAMES.get(index))
        .map_or_else(|| format!("type {kind}"), |name| (*name).to_string())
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
    skip GetRootElement;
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
    skip AddAutomationEventHandler;
    skip RemoveAutomationEventHandler;
    skip AddPropertyChangedEventHandlerNativeArray;
    skip AddPropertyChangedEventHandler;
    skip RemovePropertyChangedEventHandler;
    skip AddStructureChangedEventHandler;
    skip RemoveStructureChangedEventHandler;
    skip AddFocusChangedEventHandler;
    skip RemoveFocusChangedEventHandler;
    skip RemoveAllEventHandlers;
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
    skip GetCurrentPropertyValue;
    skip GetCurrentPropertyValueEx;
    skip GetCachedPropertyValue;
    skip GetCachedPropertyValueEx;
    skip GetCurrentPatternAs;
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
