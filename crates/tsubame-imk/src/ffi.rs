//! The C interface the Swift layer calls (`include/tsubame_imk.h`).
//!
//! Every function is called on the main thread, where InputMethodKit calls
//! the controllers. Each returns a reply as a JSON string ([`Reply`]) that
//! the caller frees with [`tsubame_free`], or null if the core is not
//! started or has stopped: the Swift layer then lets the key through and
//! shows nothing. A panic stops the core for good (it is caught here and
//! never crosses into Swift); typing then goes to the application
//! unconverted, as it does without a host.

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tsubame_frontend::HostEngine;
use tsubame_ipc::inline::{InlineOptions, LinkOptions};
use tsubame_ipc::transport::Endpoint;
#[cfg(target_os = "macos")]
use tsubame_ipc::transport::signing;

use crate::core::Core;
use crate::keys::Keyboard;
use crate::menu;
use crate::reply::Reply;

/// Longest a request to the host may keep the client waiting: the client
/// application waits for the answer to every key. A conversion takes a
/// small part of this; the limit is for a host that is stuck.
const CALL_TIMEOUT: Duration = Duration::from_millis(100);

/// Longest connecting may take. Through the Mach service the answer comes
/// on a thread of its own; one that is later than this is kept for the
/// next attempt.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(50);

static CORE: Mutex<Option<Core>> = Mutex::new(None);

/// Set once a call panicked: nothing is done any more.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Runs `call` on the core, and returns its reply for the caller to free.
fn with_core(call: impl FnOnce(&mut Core, Instant) -> Reply) -> *mut c_char {
    json_of(|core, now| call(core, now).to_json())
}

/// Runs `call` on the core, and returns the JSON it makes for the caller
/// to free.
fn json_of(call: impl FnOnce(&mut Core, Instant) -> String) -> *mut c_char {
    if STOPPED.load(Ordering::Acquire) {
        return std::ptr::null_mut();
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut guard = CORE.lock().ok()?;
        let core = guard.as_mut()?;
        Some(call(core, Instant::now()))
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

/// How the input method reaches the host: through the Mach service
/// `service` on macOS, whose host must be the build of it whose code
/// directory hash is `host_code`; the socket elsewhere (tests on other
/// systems). A development build, which has no Team ID to check the host's
/// signature by, must be given the hash: without it, any program signed ad
/// hoc with the host's identifier would do.
fn link_options(service: Option<&str>, host_code: Option<&str>) -> Option<LinkOptions> {
    let endpoint = match service {
        #[cfg(target_os = "macos")]
        Some(name) => {
            let endpoint = Endpoint::new().with_service(name).ok()?;
            match host_code {
                Some(hash) => endpoint.with_host_code(hash).ok()?,
                None if signing::is_development() => return None,
                None => endpoint,
            }
        }
        #[cfg(not(target_os = "macos"))]
        Some(_) => {
            let _ = host_code;
            return None;
        }
        None => Endpoint::new(),
    };
    let mut options = LinkOptions::new(endpoint);
    options.client = InlineOptions {
        call_timeout: CALL_TIMEOUT,
        connect_timeout: CONNECT_TIMEOUT,
    };
    options.settings = vec![
        HostEngine::update_setting(),
        HostEngine::suggestion_setting(),
    ];
    // Looking the service up is what has launchd start the host: a host is
    // on its way whenever none answers, and what is typed meanwhile is
    // held for it.
    if service.is_some() {
        options.start_host = Some(Box::new(|| true));
    }
    Some(options)
}

/// Starts the core, which will reach the host through the Mach service
/// `service` (the launchd agent's), whose program must have the code
/// directory hash `host_code` (null: any build signed as the host, which
/// only a release build accepts). Returns whether it is started; a second
/// call changes nothing. Does no I/O.
///
/// # Safety
///
/// `service` is a NUL-terminated UTF-8 string that outlives the call;
/// `host_code` is null or one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_start(service: *const c_char, host_code: *const c_char) -> bool {
    // SAFETY: as the caller promises.
    let service = unsafe { text(service) };
    // SAFETY: as the caller promises.
    let host_code = unsafe { text(host_code) };
    catch_unwind(|| {
        let Ok(mut core) = CORE.lock() else {
            return false;
        };
        if core.is_none() {
            let Some(options) = link_options(service, host_code) else {
                return false;
            };
            *core = Some(Core::new(HostEngine::new(options)));
        }
        true
    })
    .unwrap_or(false)
}

/// `activateServer`: a client is typed into, in input mode `mode` (null if
/// unknown); `again`: it is the one typed into already, and what is
/// composed in it goes on; `secure`: secure input is on (nothing is
/// composed or sent to the host); `app`: the bundle identifier the client's
/// application gives (null if none).
///
/// # Safety
///
/// `mode` and `app` are null or NUL-terminated strings that outlive the
/// call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_activate(
    again: bool,
    mode: *const c_char,
    secure: bool,
    app: *const c_char,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let mode = unsafe { text(mode) };
    // SAFETY: as the caller promises.
    let app = unsafe { text(app) };
    with_core(|core, now| core.activate(again, mode, secure, app, now))
}

/// The input method's items of the input menu, as JSON (`menu::to_json`),
/// for the application whose bundle identifier is `app` (null if none).
///
/// # Safety
///
/// `app` is null or a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_menu(app: *const c_char) -> *mut c_char {
    // SAFETY: as the caller promises.
    let app = unsafe { text(app) };
    json_of(|core, now| menu::to_json(&core.menu(app, now)))
}

/// The item `id` of the input menu was chosen (and a question it asks was
/// answered yes), in the application whose bundle identifier is `app`.
///
/// # Safety
///
/// `id` is a NUL-terminated string, and `app` null or one, that outlive
/// the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_menu_choose(id: *const c_char, app: *const c_char) -> *mut c_char {
    // SAFETY: as the caller promises.
    let id = unsafe { text(id) }.unwrap_or("");
    // SAFETY: as the caller promises.
    let app = unsafe { text(app) };
    with_core(|core, now| core.menu_choose(id, app, now))
}

/// `deactivateServer` and `commitComposition`: commit what is shown.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_finish() -> *mut c_char {
    with_core(|core, now| core.finish(now))
}

/// The client ended the composition itself; what is marked stays.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_terminated() -> *mut c_char {
    with_core(|core, now| core.terminated(now))
}

/// A key press: the event's `keyCode`, `modifierFlags.rawValue`, the
/// characters with Shift and Caps Lock applied, whether the keyboard is a
/// JIS one, and whether secure input is on (asked for every key: it can
/// come on while a client is typed into).
///
/// # Safety
///
/// `chars` is null or a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_key(
    code: u16,
    modifiers: u64,
    chars: *const c_char,
    jis: bool,
    secure: bool,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let chars = unsafe { text(chars) }.unwrap_or("");
    let keyboard = if jis { Keyboard::Jis } else { Keyboard::Other };
    with_core(|core, now| core.key(code, modifiers, chars, keyboard, secure, now))
}

/// Called once the client has had a key (queued on the main thread after
/// it): what a key release does elsewhere.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_after_key() -> *mut c_char {
    with_core(|core, now| core.after_key(now))
}

/// The poll a reply asked for.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_poll() -> *mut c_char {
    with_core(|core, now| core.poll(now))
}

/// A click on entry `index` of the candidates or suggestions shown.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_choose(index: u32) -> *mut c_char {
    with_core(|core, now| core.choose(index as usize, now))
}

/// The user chose input mode `mode` in the menu bar.
///
/// # Safety
///
/// `mode` is a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_select_mode(mode: *const c_char) -> *mut c_char {
    // SAFETY: as the caller promises.
    let mode = unsafe { text(mode) }.unwrap_or("");
    with_core(|core, now| core.select_mode(mode, now))
}

/// The text around the selection, for a reconversion a reply asked for:
/// the selection is `start..end` in UTF-16 units of `text`.
///
/// # Safety
///
/// `text` is a NUL-terminated UTF-8 string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_reconvert(
    text: *const c_char,
    start: u32,
    end: u32,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let Some(text) = (unsafe { self::text(text) }) else {
        return std::ptr::null_mut();
    };
    with_core(|core, now| core.reconvert(text, start as usize, end as usize, now))
}

/// How the core stands with the engine host, in words for the input
/// method's log (`HostState::words`), or "stopped" if the core is not
/// started or has stopped. A static string, never freed. Does no I/O.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_host() -> *const c_char {
    const STOPPED_WORDS: &CStr = c"stopped";
    if STOPPED.load(Ordering::Acquire) {
        return STOPPED_WORDS.as_ptr();
    }
    let words = catch_unwind(|| {
        let guard = CORE.lock().ok()?;
        Some(guard.as_ref()?.host(Instant::now()).words())
    });
    match words {
        Ok(Some(words)) => words.as_ptr(),
        _ => STOPPED_WORDS.as_ptr(),
    }
}

/// Frees a reply.
///
/// # Safety
///
/// `reply` is null or a reply returned by one of these functions, not
/// freed before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_free(reply: *mut c_char) {
    if !reply.is_null() {
        // SAFETY: the pointer came from `CString::into_raw` and is freed
        // once, as the caller promises.
        drop(unsafe { CString::from_raw(reply) });
    }
}
