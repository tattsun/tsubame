//! Display attributes: how applications should draw the composition.
//!
//! tsubame marks the text of a composition with one of four attributes
//! and applications ask this provider what each means. The answers follow
//! the customary look: a dotted underline for what is typed, a solid one
//! for what is converted, a bold one for the segment whose candidates are
//! being chosen. The fourth is tsubame's own: a dashed underline for
//! converted text the language model was unsure of in a live conversion,
//! fainter than the solid line and unlike the dots of typed text (a wavy
//! line would read as a spelling error). No colours are set, so the
//! application's own text and background colours (and any high-contrast
//! theme) are kept.

use core::ffi::c_void;
use std::cell::Cell;

use windows_sys::Win32::Foundation::SysAllocString;
use windows_sys::Win32::UI::TextServices::{
    TF_ATTR_CONVERTED, TF_ATTR_INPUT, TF_ATTR_TARGET_CONVERTED, TF_DISPLAYATTRIBUTE, TF_LS_DASH,
    TF_LS_DOT, TF_LS_SOLID,
};

use crate::com::{
    BSTR, ComClass, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, GUID, HRESULT,
    IEnumTfDisplayAttributeInfo, IEnumTfDisplayAttributeInfoVtbl, ITfDisplayAttributeInfo,
    ITfDisplayAttributeInfoVtbl, IUnknownVtbl, Interface, S_FALSE, S_OK, new_object,
    object_add_ref, object_data, object_query_interface, object_release, same_guid, wide,
};
use crate::guard;
use crate::guids::{DISPLAY_CONVERTED, DISPLAY_FOCUSED, DISPLAY_INPUT, DISPLAY_UNSURE};

/// The four attributes, in the order they are enumerated.
const ATTRIBUTES: [(GUID, &str); 4] = [
    (DISPLAY_INPUT, "tsubame: input"),
    (DISPLAY_CONVERTED, "tsubame: converted"),
    (DISPLAY_FOCUSED, "tsubame: focused segment"),
    (DISPLAY_UNSURE, "tsubame: converted, the model was unsure"),
];

fn appearance(index: usize) -> TF_DISPLAYATTRIBUTE {
    // Zeroed colours are TF_CT_NONE: "use the application's".
    let mut attribute = TF_DISPLAYATTRIBUTE::default();
    match index {
        0 => {
            attribute.lsStyle = TF_LS_DOT;
            attribute.bAttr = TF_ATTR_INPUT;
        }
        1 => {
            attribute.lsStyle = TF_LS_SOLID;
            attribute.bAttr = TF_ATTR_CONVERTED;
        }
        3 => {
            attribute.lsStyle = TF_LS_DASH;
            attribute.bAttr = TF_ATTR_CONVERTED;
        }
        _ => {
            attribute.lsStyle = TF_LS_SOLID;
            attribute.fBoldLine = 1;
            attribute.bAttr = TF_ATTR_TARGET_CONVERTED;
        }
    }
    attribute
}

/// `ITfDisplayAttributeInfo` for one of the attributes.
#[derive(Debug)]
struct Info {
    index: usize,
}

impl ComClass for Info {
    type Vtbl = ITfDisplayAttributeInfoVtbl;
    const VTBL: &'static ITfDisplayAttributeInfoVtbl = &ITfDisplayAttributeInfoVtbl {
        base: IUnknownVtbl {
            QueryInterface: object_query_interface::<Info>,
            AddRef: object_add_ref::<Info>,
            Release: object_release::<Info>,
        },
        GetGUID: info_get_guid,
        GetDescription: info_get_description,
        GetAttributeInfo: info_get_attribute,
        SetAttributeInfo: info_set_attribute,
        Reset: info_reset,
    };
    const IIDS: &'static [GUID] = &[ITfDisplayAttributeInfo::IID];
}

unsafe extern "system" fn info_get_guid(this: *mut c_void, guid: *mut GUID) -> HRESULT {
    guard::run(E_INVALIDARG, || {
        if guid.is_null() {
            return E_POINTER;
        }
        // SAFETY: `this` is a live `Info` object (COM's contract) and
        // `guid` was checked to be non-null.
        unsafe {
            *guid = ATTRIBUTES[object_data::<Info>(this).index].0;
        }
        S_OK
    })
}

unsafe extern "system" fn info_get_description(
    this: *mut c_void,
    description: *mut BSTR,
) -> HRESULT {
    guard::run(E_INVALIDARG, || {
        if description.is_null() {
            return E_POINTER;
        }
        // SAFETY: `this` is a live `Info` object; the string is
        // NUL-terminated; the out-pointer was checked.
        unsafe {
            let text = wide(ATTRIBUTES[object_data::<Info>(this).index].1);
            let copy = SysAllocString(text.as_ptr());
            *description = copy;
            if copy.is_null() { E_OUTOFMEMORY } else { S_OK }
        }
    })
}

unsafe extern "system" fn info_get_attribute(
    this: *mut c_void,
    attribute: *mut TF_DISPLAYATTRIBUTE,
) -> HRESULT {
    guard::run(E_INVALIDARG, || {
        if attribute.is_null() {
            return E_POINTER;
        }
        // SAFETY: `this` is a live `Info` object; the out-pointer was
        // checked.
        unsafe {
            *attribute = appearance(object_data::<Info>(this).index);
        }
        S_OK
    })
}

unsafe extern "system" fn info_set_attribute(
    _this: *mut c_void,
    _attribute: *const TF_DISPLAYATTRIBUTE,
) -> HRESULT {
    // The appearance is not configurable.
    E_NOTIMPL
}

unsafe extern "system" fn info_reset(_this: *mut c_void) -> HRESULT {
    S_OK
}

/// `IEnumTfDisplayAttributeInfo` over the attributes.
#[derive(Debug)]
struct Enumerator {
    next: Cell<usize>,
}

impl ComClass for Enumerator {
    type Vtbl = IEnumTfDisplayAttributeInfoVtbl;
    const VTBL: &'static IEnumTfDisplayAttributeInfoVtbl = &IEnumTfDisplayAttributeInfoVtbl {
        base: IUnknownVtbl {
            QueryInterface: object_query_interface::<Enumerator>,
            AddRef: object_add_ref::<Enumerator>,
            Release: object_release::<Enumerator>,
        },
        Clone: enum_clone,
        Next: enum_next,
        Reset: enum_reset,
        Skip: enum_skip,
    };
    const IIDS: &'static [GUID] = &[IEnumTfDisplayAttributeInfo::IID];
}

unsafe extern "system" fn enum_clone(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    guard::run(E_INVALIDARG, || {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: `this` is a live `Enumerator`; the out-pointer was
        // checked.
        unsafe {
            let next = object_data::<Enumerator>(this).next.get();
            *out = new_object(Enumerator {
                next: Cell::new(next),
            });
        }
        S_OK
    })
}

unsafe extern "system" fn enum_next(
    this: *mut c_void,
    count: u32,
    items: *mut *mut c_void,
    fetched: *mut u32,
) -> HRESULT {
    guard::run(E_INVALIDARG, || {
        if items.is_null() {
            return E_POINTER;
        }
        // SAFETY: `this` is a live `Enumerator`; the caller provides room
        // for `count` pointers at `items`, and `fetched` may be null.
        unsafe {
            let position = &object_data::<Enumerator>(this).next;
            let mut written = 0;
            while written < count && position.get() < ATTRIBUTES.len() {
                *items.add(written as usize) = new_object(Info {
                    index: position.get(),
                });
                position.set(position.get() + 1);
                written += 1;
            }
            if !fetched.is_null() {
                *fetched = written;
            }
            if written == count { S_OK } else { S_FALSE }
        }
    })
}

unsafe extern "system" fn enum_reset(this: *mut c_void) -> HRESULT {
    guard::run(E_INVALIDARG, || {
        // SAFETY: `this` is a live `Enumerator`.
        unsafe { object_data::<Enumerator>(this).next.set(0) };
        S_OK
    })
}

unsafe extern "system" fn enum_skip(this: *mut c_void, count: u32) -> HRESULT {
    guard::run(E_INVALIDARG, || {
        // SAFETY: `this` is a live `Enumerator`.
        let position = unsafe { &object_data::<Enumerator>(this).next };
        let target = position.get().saturating_add(count as usize);
        position.set(target.min(ATTRIBUTES.len()));
        if target <= ATTRIBUTES.len() {
            S_OK
        } else {
            S_FALSE
        }
    })
}

/// `ITfDisplayAttributeProvider::EnumDisplayAttributeInfo`.
///
/// # Safety
/// `out` must be null or valid for writing a pointer.
pub unsafe fn enumerate(out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked above.
    unsafe {
        *out = new_object(Enumerator { next: Cell::new(0) });
    }
    S_OK
}

/// `ITfDisplayAttributeProvider::GetDisplayAttributeInfo`.
///
/// # Safety
/// `guid` must be null or point to an identifier; `out` must be null or
/// valid for writing a pointer.
pub unsafe fn info(guid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || guid.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked above.
    unsafe {
        *out = core::ptr::null_mut();
        match ATTRIBUTES
            .iter()
            .position(|(known, _)| same_guid(known, &*guid))
        {
            Some(index) => {
                *out = new_object(Info { index });
                S_OK
            }
            None => E_INVALIDARG,
        }
    }
}
