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
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(unix)]
use tsubame_ipc::clock;
use tsubame_ipc::clock::LocalTime;
use tsubame_ipc::transport::Endpoint;
#[cfg(target_os = "macos")]
use tsubame_ipc::transport::signing;

use tsubame_settings::word::WordForm;

use crate::app::App;
use crate::lists;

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

/// The folder of the user's data in the home folder `home`, as this
/// build's host keeps it.
fn data_dir(home: &Path) -> String {
    #[cfg(target_os = "macos")]
    let group = signing::group_id();
    #[cfg(not(target_os = "macos"))]
    let group: Option<String> = None;
    tsubame_ipc::store::macos_data_dir(home, group.as_deref())
        .display()
        .to_string()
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
    with_app_saying(|app| {
        call(app);
        app.view()
    })
}

/// Runs `call` on the app, and returns what it wrote (one of the other
/// windows, [`crate::lists`]) for the caller to free.
fn with_app_saying(call: impl FnOnce(&mut App) -> String) -> *mut c_char {
    if STOPPED.load(Ordering::Acquire) {
        return std::ptr::null_mut();
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut guard = APP.lock().ok()?;
        let app = guard.get_or_insert_with(|| App::new(None, None));
        Some(call(app))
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
/// only a release build accepts). `home` is the user's home folder, in
/// which the 覚えたこと page names the folder of the user's data, as the
/// host of this build keeps it ([`tsubame_ipc::store::macos_data_dir`]:
/// a release's app group's container; null: not known). Does no I/O.
/// Returns whether the host can be asked; the window shows that it cannot
/// be reached otherwise. A second call changes nothing.
///
/// # Safety
///
/// Each argument is null or a NUL-terminated UTF-8 string that outlives
/// the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_start(
    service: *const c_char,
    host_code: *const c_char,
    home: *const c_char,
) -> bool {
    // SAFETY: as the caller promises.
    let (service, host_code, home) = unsafe { (text(service), text(host_code), text(home)) };
    let data_dir = home.map(|home| data_dir(Path::new(home)));
    catch_unwind(|| {
        let Ok(mut app) = APP.lock() else {
            return false;
        };
        if app.is_none() {
            let endpoint = endpoint(service, host_code);
            let reachable = endpoint.is_some();
            *app = Some(App::new(endpoint, data_dir));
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

/// A moment, in seconds since 1970, by the time zone of the machine.
fn local_at(seconds: u64) -> Option<LocalTime> {
    #[cfg(unix)]
    let time = clock::local_at(seconds);
    // Built elsewhere for its tests only.
    #[cfg(not(unix))]
    let time = Some(seconds).and(None);
    time
}

/// The updater's switch and what it last found, as the Swift layer read
/// them from the updater's preferences: `on`, `forced` (a configuration
/// profile decides), `last` (the lines of `LastCheck`, or null). Returns
/// the window, without asking the host.
///
/// # Safety
///
/// `last` is null or a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_updates(
    on: bool,
    forced: bool,
    last: *const c_char,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let last = unsafe { text(last) };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    with_app(|app| app.set_updates(on, forced, last, now, local_at))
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

/// The rows `count` numbers at `rows` name, as places in a window's list.
///
/// # Safety
///
/// `rows` is null or points to `count` numbers that outlive the call.
unsafe fn places(rows: *const u32, count: usize) -> Vec<usize> {
    if rows.is_null() || count == 0 {
        return Vec::new();
    }
    // SAFETY: as the caller promises.
    unsafe { std::slice::from_raw_parts(rows, count) }
        .iter()
        .map(|&row| row as usize)
        .collect()
}

/// A form of the word registration window, from its four fields.
///
/// # Safety
///
/// Each argument is null or a NUL-terminated string that outlives the call.
unsafe fn form(
    word: *const c_char,
    reading: *const c_char,
    pos: *const c_char,
    comment: *const c_char,
) -> WordForm {
    let field = |raw| {
        // SAFETY: as the caller promises.
        unsafe { text(raw) }.unwrap_or("").to_string()
    };
    WordForm {
        word: field(word),
        reading: field(reading),
        pos: field(pos),
        comment: field(comment),
    }
}

/// The dictionary tool's window, searched for `query` (null: the search
/// as it was); with `reload`, read from the host first.
///
/// # Safety
///
/// `query` is null or a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_dictionary(
    query: *const c_char,
    reload: bool,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let query = unsafe { text(query) };
    with_app_saying(|app| app.dictionary(query, reload))
}

/// Adds a word; the dictionary tool's window after it.
///
/// # Safety
///
/// Each argument is null or a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_add_word(
    word: *const c_char,
    reading: *const c_char,
    pos: *const c_char,
    comment: *const c_char,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let form = unsafe { form(word, reading, pos, comment) };
    with_app_saying(|app| app.add_word(&form))
}

/// Changes the word in row `row` of the dictionary tool's list.
///
/// # Safety
///
/// Each argument is null or a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_edit_word(
    row: u32,
    word: *const c_char,
    reading: *const c_char,
    pos: *const c_char,
    comment: *const c_char,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let form = unsafe { form(word, reading, pos, comment) };
    with_app_saying(|app| app.edit_word(row as usize, &form))
}

/// Deletes the words in the `count` rows at `rows` of the dictionary
/// tool's list.
///
/// # Safety
///
/// `rows` is null or points to `count` numbers that outlive the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_delete_words(
    rows: *const u32,
    count: usize,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let rows = unsafe { places(rows, count) };
    with_app_saying(|app| app.delete_words(&rows))
}

/// The window of list `list` (0: what conversions taught, 1: the words
/// learned, 2: the input history, 3: what was taken off the suggestions),
/// searched for `search` (null: as it was); with `reload`, read from the
/// host first. Null for another number.
///
/// # Safety
///
/// `search` is null or a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_learned(
    list: u32,
    search: *const c_char,
    reload: bool,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let search = unsafe { text(search) };
    let Some(list) = lists::list(list) else {
        return std::ptr::null_mut();
    };
    with_app_saying(|app| app.learned(list, search, reload))
}

/// Forgets the `count` rows at `rows` of list `list`, the one open (list 3:
/// puts them back among the suggestions).
///
/// # Safety
///
/// `rows` is null or points to `count` numbers that outlive the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_forget(
    list: u32,
    rows: *const u32,
    count: usize,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let rows = unsafe { places(rows, count) };
    let Some(list) = lists::list(list) else {
        return std::ptr::null_mut();
    };
    with_app_saying(|app| app.forget(list, &rows))
}

/// The list's window closed: the core keeps nothing of it.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_settings_close_learned() {
    let closed = with_app_saying(|app| {
        app.close_learned();
        String::new()
    });
    // SAFETY: it came from `with_app_saying`, and is freed once.
    unsafe { tsubame_settings_free(closed) };
}

/// The import window as it is (opened if it was not).
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_settings_import() -> *mut c_char {
    with_app_saying(App::import_view)
}

/// Reads the dictionary file at `path`, which the user chose (the caller
/// holds the open panel's grant meanwhile), called `name` in the window.
/// The import window after it.
///
/// # Safety
///
/// Each argument is null or a NUL-terminated string that outlives the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tsubame_settings_import_open(
    path: *const c_char,
    name: *const c_char,
) -> *mut c_char {
    // SAFETY: as the caller promises.
    let (path, name) = unsafe { (text(path), text(name)) };
    let Some(path) = path else {
        return std::ptr::null_mut();
    };
    let name = name.unwrap_or(path);
    with_app_saying(|app| app.import_open(Path::new(path), name))
}

/// Starts adding the file's entries; the import window after it.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_settings_import_start() -> *mut c_char {
    with_app_saying(App::import_start)
}

/// Adds the next entries of a running import; the import window after it.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_settings_import_step() -> *mut c_char {
    with_app_saying(App::import_step)
}

/// Stops a running import; the import window after it.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_settings_import_stop() -> *mut c_char {
    with_app_saying(App::import_stop)
}

/// The import window closed: a running import stops, and the core forgets
/// the file's entries.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_settings_close_import() {
    let closed = with_app_saying(|app| {
        app.close_import();
        String::new()
    });
    // SAFETY: it came from `with_app_saying`, and is freed once.
    unsafe { tsubame_settings_free(closed) };
}

/// The question to ask before deleting `n` words (`what` 0) or forgetting
/// `n` rows of a list (`what` 1), to free with [`tsubame_settings_free`].
/// Asks nothing of the host: it may be called from the main thread.
#[unsafe(no_mangle)]
pub extern "C" fn tsubame_settings_question(what: u32, n: u32) -> *mut c_char {
    catch_unwind(|| lists::question(what, n as usize))
        .ok()
        .flatten()
        .and_then(|text| CString::new(text).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Frees a string one of these functions returned.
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
