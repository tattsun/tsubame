//! The C interface the Swift layer calls (`include/tsubame_settings.h`).
//!
//! The Swift layer calls these from one serial queue of its own, never
//! from the main thread: a request to the host may wait for it (up to the
//! deadlines of `tsubame_settings::host::connect`). Each returns the whole
//! window as a JSON string ([`App::view`]) that the caller frees with
//! [`tsubame_settings_free`], or null after a panic, which stops the core
//! for good (it is caught here and never crosses into Swift): the window
//! then says nothing new.

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tsubame_ipc::transport::Endpoint;
#[cfg(target_os = "macos")]
use tsubame_ipc::transport::signing;

use crate::app::App;

static APP: Mutex<Option<App>> = Mutex::new(None);

/// Set once a call panicked: nothing is done any more.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// The text of a C string, if there is one and it is UTF-8.
///
/// # Safety
///
/// `text` is null or a NUL-terminated string that outlives the call.
unsafe fn text<'a>(text: *const c_char) -> Option<&'a str> {
    if text.is_null() {
        return None;
    }
    // SAFETY: the caller promises a NUL-terminated string.
    unsafe { CStr::from_ptr(text) }.to_str().ok()
}

/// How the app reaches the host: through the Mach service `service` on
/// macOS, whose host must be the build of it whose code directory hash is
/// `host_code`; the socket elsewhere. A development build, which has no
/// Team ID to check the host's signature by, must be given the hash:
/// without it, any program signed ad hoc with the host's identifier would
/// do, and nothing is asked. As the input method does
/// (`tsubame_imk::ffi`).
fn endpoint(service: Option<&str>, host_code: Option<&str>) -> Option<Endpoint> {
    match service {
        #[cfg(target_os = "macos")]
        Some(name) => {
            let endpoint = Endpoint::new().with_service(name).ok()?;
            match host_code {
                Some(hash) => endpoint.with_host_code(hash).ok(),
                None if signing::is_development() => None,
                None => Some(endpoint),
            }
        }
        #[cfg(not(target_os = "macos"))]
        Some(_) => {
            let _ = host_code;
            None
        }
        None => Some(Endpoint::new()),
    }
}

/// Runs `call` on the app, and returns the window for the caller to free.
fn with_app(call: impl FnOnce(&mut App)) -> *mut c_char {
    if STOPPED.load(Ordering::Acquire) {
        return std::ptr::null_mut();
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut guard = APP.lock().ok()?;
        let app = guard.get_or_insert_with(|| App::new(None, None));
        call(app);
        Some(app.view())
    }));
    match result {
        Ok(Some(json)) => CString::new(json).map_or(std::ptr::null_mut(), CString::into_raw),
        Ok(None) => std::ptr::null_mut(),
        Err(_) => {
            STOPPED.store(true, Ordering::Release);
            std::ptr::null_mut()
        }
    }
}

/// Starts the core, which will reach the host through the Mach service
/// `service` (the launchd agent's), whose program must have the code
/// directory hash `host_code` (null: any build signed as the host, which
/// only a release build accepts). `data_dir` is the folder of the user's
/// data, for the 覚えたこと page (null: not known). Does no I/O. Returns
/// whether the host can be asked; the window shows that it cannot be
/// reached otherwise. A second call changes nothing.
///
/// # Safety
///
/// Each argument is null or a NUL-terminated UTF-8 string that outlives
/// the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_start(
    service: *const c_char,
    host_code: *const c_char,
    data_dir: *const c_char,
) -> bool {
    // SAFETY: as the caller promises.
    let (service, host_code, data_dir) =
        unsafe { (text(service), text(host_code), text(data_dir)) };
    catch_unwind(|| {
        let Ok(mut app) = APP.lock() else {
            return false;
        };
        if app.is_none() {
            let endpoint = endpoint(service, host_code);
            let reachable = endpoint.is_some();
            *app = Some(App::new(endpoint, data_dir.map(str::to_string)));
            return reachable;
        }
        true
    })
    .unwrap_or(false)
}

/// The window; with `ask`, after asking the host again (connecting if
/// needed), otherwise as last known.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_settings_view(ask: bool) -> *mut c_char {
    with_app(|app| {
        if ask {
            app.refresh();
        }
    })
}

/// The user switched the switch `id` on or off.
///
/// # Safety
///
/// `id` is a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_toggle(id: *const c_char, on: bool) -> *mut c_char {
    // SAFETY: as the caller promises.
    let id = unsafe { text(id) }.unwrap_or("");
    with_app(|app| app.toggle(id, on))
}

/// The user chose value `index` of the choice `id`.
///
/// # Safety
///
/// `id` is a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_choose(id: *const c_char, index: u32) -> *mut c_char {
    // SAFETY: as the caller promises.
    let id = unsafe { text(id) }.unwrap_or("");
    with_app(|app| app.choose(id, index as usize))
}

/// Frees a window.
///
/// # Safety
///
/// `text` is null or a string returned by one of these functions, not
/// freed before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: the pointer came from `CString::into_raw` and is freed
        // once, as the caller promises.
        drop(unsafe { CString::from_raw(text) });
    }
}
