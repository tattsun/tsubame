//! Display attributes: how applications should draw the composition.
//!
//! tsubame marks the text of a composition with one of seven attributes
//! and applications ask this provider what each means. The answers follow
//! the customary look: a dotted underline for what is typed, a solid one
//! for what is converted, a bold one for the segment whose candidates are
//! being chosen. The others are tsubame's own:
//!
//! * a dashed underline for converted text the language model was unsure
//!   of in a live conversion, fainter than the solid line and unlike the
//!   dots of typed text (a wavy line would read as a spelling error);
//! * the same lines in blue (`crLine`, [`tsubame_look::MODEL_LINE`]) for
//!   text the language model changed: solid, dashed where the model was
//!   also unsure, bold where the segment is focused.
//!
//! No text or background colour is ever set, so the application's own are
//! kept. The blue is the only colour, and in high contrast it is left out
//! too: the attribute then asks for the application's line colour, and
//! the text looks as it would without the model. Which applications draw
//! `crLine` is in `docs/windows-frontend.md`; one that does not draws its
//! usual line.

use core::ffi::c_void;
use std::cell::Cell;

use windows_sys::Win32::Foundation::SysAllocString;
use windows_sys::Win32::UI::TextServices::{
    TF_ATTR_CONVERTED, TF_ATTR_INPUT, TF_ATTR_TARGET_CONVERTED, TF_CT_COLORREF, TF_DA_COLOR,
    TF_DA_COLOR_0, TF_DISPLAYATTRIBUTE, TF_LS_DASH, TF_LS_DOT, TF_LS_SOLID,
};

use crate::com::{
    BSTR, ComClass, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, GUID, HRESULT,
    IEnumTfDisplayAttributeInfo, IEnumTfDisplayAttributeInfoVtbl, ITfDisplayAttributeInfo,
    ITfDisplayAttributeInfoVtbl, IUnknownVtbl, Interface, S_FALSE, S_OK, new_object,
    object_add_ref, object_data, object_query_interface, object_release, same_guid, wide,
};
use crate::guard;
use crate::guids::{
    DISPLAY_CONVERTED, DISPLAY_FOCUSED, DISPLAY_FOCUSED_MODEL, DISPLAY_INPUT, DISPLAY_MODEL,
    DISPLAY_MODEL_UNSURE, DISPLAY_UNSURE,
};
use crate::theme;

/// The seven attributes, in the order they are enumerated.
const ATTRIBUTES: [(GUID, &str); 7] = [
    (DISPLAY_INPUT, "tsubame: input"),
    (DISPLAY_CONVERTED, "tsubame: converted"),
    (DISPLAY_FOCUSED, "tsubame: focused segment"),
    (DISPLAY_UNSURE, "tsubame: converted, the model was unsure"),
    (DISPLAY_MODEL, "tsubame: converted, changed by the model"),
    (
        DISPLAY_MODEL_UNSURE,
        "tsubame: converted, changed by the model, which was unsure",
    ),
    (
        DISPLAY_FOCUSED_MODEL,
        "tsubame: focused segment, changed by the model",
    ),
];

fn appearance(index: usize) -> TF_DISPLAYATTRIBUTE {
    look(index, theme::high_contrast())
}

/// What attribute `index` of [`ATTRIBUTES`] asks for, with high contrast
/// on or off.
fn look(index: usize, high_contrast: bool) -> TF_DISPLAYATTRIBUTE {
    // Line style, bold, what it is, and whether it is the model's.
    let (style, bold, info, model) = match index {
        0 => (TF_LS_DOT, false, TF_ATTR_INPUT, false),
        1 => (TF_LS_SOLID, false, TF_ATTR_CONVERTED, false),
        3 => (TF_LS_DASH, false, TF_ATTR_CONVERTED, false),
        4 => (TF_LS_SOLID, false, TF_ATTR_CONVERTED, true),
        5 => (TF_LS_DASH, false, TF_ATTR_CONVERTED, true),
        6 => (TF_LS_SOLID, true, TF_ATTR_TARGET_CONVERTED, true),
        _ => (TF_LS_SOLID, true, TF_ATTR_TARGET_CONVERTED, false),
    };
    // Zeroed colours are TF_CT_NONE: "use the application's".
    let mut attribute = TF_DISPLAYATTRIBUTE {
        lsStyle: style,
        fBoldLine: i32::from(bold),
        bAttr: info,
        ..TF_DISPLAYATTRIBUTE::default()
    };
    if model && !high_contrast {
        attribute.crLine = TF_DA_COLOR {
            r#type: TF_CT_COLORREF,
            Anonymous: TF_DA_COLOR_0 {
                cr: tsubame_look::MODEL_LINE.colorref(),
            },
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::TextServices::TF_CT_NONE;

    #[test]
    fn only_the_models_lines_have_a_colour_and_not_in_high_contrast() {
        for (index, (_, name)) in ATTRIBUTES.iter().enumerate() {
            let model = name.contains("changed by the model");
            for high_contrast in [false, true] {
                let attribute = look(index, high_contrast);
                assert_eq!(attribute.crText.r#type, TF_CT_NONE, "{name}");
                assert_eq!(attribute.crBk.r#type, TF_CT_NONE, "{name}");
                let coloured = model && !high_contrast;
                let expected = if coloured { TF_CT_COLORREF } else { TF_CT_NONE };
                assert_eq!(attribute.crLine.r#type, expected, "{name}");
                if coloured {
                    // SAFETY: the type says which field of the union is set.
                    let cr = unsafe { attribute.crLine.Anonymous.cr };
                    assert_eq!(cr, tsubame_look::MODEL_LINE.colorref(), "{name}");
                }
            }
        }
        // The same lines as without the model: solid, dashed, bold.
        let pairs = [(1, 4), (3, 5), (2, 6)];
        for (plain, model) in pairs {
            let (a, b) = (look(plain, false), look(model, false));
            assert_eq!(
                (a.lsStyle, a.fBoldLine, a.bAttr),
                (b.lsStyle, b.fBoldLine, b.bAttr),
                "{} / {}",
                ATTRIBUTES[plain].1,
                ATTRIBUTES[model].1
            );
        }
    }
}
