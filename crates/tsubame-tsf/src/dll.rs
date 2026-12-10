//! The functions Windows calls by name: the DLL entry point, the four
//! functions of an in-process COM server, and the diagnostics export.

use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{
    DisableThreadLibraryCalls, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
/// The `reason` of the call that loads the DLL into a process.
const DLL_PROCESS_ATTACH: u32 = 1;

use crate::com::{
    BOOL, CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_NOINTERFACE, E_POINTER, E_UNEXPECTED,
    GUID, HRESULT, IClassFactory, IClassFactoryVtbl, IID_IUNKNOWN, IUnknownVtbl, Interface,
    S_FALSE, S_OK, same_guid,
};
use crate::guids::CLSID_TSUBAME;
use crate::service::TextService;
use crate::{guard, register, trace};

static INSTANCE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());
static PINNED: AtomicBool = AtomicBool::new(false);

/// The module handle of this DLL; null in a program that links this crate
/// as a library (the test probe).
pub fn instance() -> HMODULE {
    INSTANCE.load(Ordering::Relaxed)
}

/// Keeps the DLL loaded until the process ends.
///
/// Once the text service has been created, code of this DLL can be called
/// at times nobody can cancel: the window procedure of the candidate
/// window's class, a thread-pool callback that is still queued. Unloading
/// is never needed (the framework keeps an input method loaded for the life
/// of the process anyway), so it is ruled out instead of made safe.
fn pin() {
    if PINNED.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut module: HMODULE = core::ptr::null_mut();
    // SAFETY: with FROM_ADDRESS the "name" is an address inside the module
    // to look up, here a function of this DLL; `module` is valid for
    // writes. With PIN the reference count is not changed and the module
    // stays loaded.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            pin as *const () as *const u16,
            &mut module,
        );
    }
}

/// The DLL entry point. Runs under the loader lock, so it does nothing but
/// remember the module handle.
///
/// # Safety
/// Called by the Windows loader only.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(
    module: HMODULE,
    reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        INSTANCE.store(module, Ordering::Relaxed);
        // SAFETY: `module` is this DLL's handle. Thread notifications are
        // not needed.
        unsafe { DisableThreadLibraryCalls(module) };
    }
    1
}

/// The class factory: a COM object without state, so it is a static that
/// is never destroyed and does not count references.
#[repr(C)]
struct Factory {
    vtbl: &'static IClassFactoryVtbl,
}

static FACTORY: Factory = Factory {
    vtbl: &IClassFactoryVtbl {
        base: IUnknownVtbl {
            QueryInterface: factory_query_interface,
            AddRef: factory_add_ref,
            Release: factory_release,
        },
        CreateInstance: factory_create_instance,
        LockServer: factory_lock_server,
    },
};

unsafe extern "system" fn factory_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: both pointers were checked; COM passes an identifier and a
    // place for the result.
    unsafe {
        if same_guid(&*iid, &IID_IUNKNOWN) || same_guid(&*iid, &IClassFactory::IID) {
            *out = this;
            S_OK
        } else {
            *out = core::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn factory_add_ref(_this: *mut c_void) -> u32 {
    2
}

unsafe extern "system" fn factory_release(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn factory_create_instance(
    _this: *mut c_void,
    outer: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    guard::run(E_UNEXPECTED, || {
        if out.is_null() || iid.is_null() {
            return E_POINTER;
        }
        // SAFETY: `out` was checked.
        unsafe { *out = core::ptr::null_mut() };
        if !outer.is_null() {
            return CLASS_E_NOAGGREGATION;
        }
        // SAFETY: `iid` and `out` were checked and are COM's to provide.
        unsafe { TextService::create(&*iid, out) }
    })
}

unsafe extern "system" fn factory_lock_server(_this: *mut c_void, _lock: BOOL) -> HRESULT {
    S_OK
}

/// Hands out the class factory of the text service.
///
/// # Safety
/// The pointers must be null or valid, as COM guarantees.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    guard::run(E_UNEXPECTED, || {
        if out.is_null() || clsid.is_null() || iid.is_null() {
            return E_POINTER;
        }
        // SAFETY: the pointers were checked; the factory is a static.
        unsafe {
            *out = core::ptr::null_mut();
            if !same_guid(&*clsid, &CLSID_TSUBAME) {
                return CLASS_E_CLASSNOTAVAILABLE;
            }
            pin();
            factory_query_interface((&raw const FACTORY).cast_mut().cast(), iid, out)
        }
    })
}

/// Whether the DLL may be unloaded: only while nothing has used the text
/// service (registration, for example).
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if PINNED.load(Ordering::Acquire) {
        S_FALSE
    } else {
        S_OK
    }
}

/// Registers the text service; called by `regsvr32`.
#[unsafe(no_mangle)]
pub extern "system" fn DllRegisterServer() -> HRESULT {
    guard::run(E_UNEXPECTED, register::register)
}

/// Removes the registration; called by `regsvr32 /u`.
#[unsafe(no_mangle)]
pub extern "system" fn DllUnregisterServer() -> HRESULT {
    guard::run(E_UNEXPECTED, register::unregister)
}

/// Copies the diagnostics of this process (see [`trace`]) into `buffer` as
/// NUL-terminated UTF-16 and returns the number of units the whole text
/// needs, without the NUL. The text is ASCII and contains nothing typed.
///
/// # Safety
/// `buffer` must be null or valid for writing `capacity` units.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn TsubameDiagnostics(buffer: *mut u16, capacity: u32) -> u32 {
    guard::run(0, || {
        let report: Vec<u16> = trace::report().encode_utf16().collect();
        if !buffer.is_null() && capacity > 0 {
            let copied = report.len().min(capacity as usize - 1);
            // SAFETY: the caller provides `capacity` units at `buffer`;
            // `copied + 1` does not exceed it.
            unsafe {
                core::ptr::copy_nonoverlapping(report.as_ptr(), buffer, copied);
                *buffer.add(copied) = 0;
            }
        }
        report.len() as u32
    })
}
