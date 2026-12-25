//! The Win32 layer: windows for the model of `tsubame_settings`.
//!
//! Every window is a modal dialog built in memory (`dialog`), drawn in
//! Windows 11's look by `look` in the colours of `theme`, with its texts
//! from `tsubame_settings::text`. The windows talk to the engine host
//! through one connection, made when it is first needed; if no host is
//! running, the one next to this program is started, with the same
//! arguments the text service would give it.
//!
//! Accessibility comes from the controls being Windows' own, however they
//! are drawn: each has an accessible name (its text, or for a field the
//! label placed just before it), every control can be reached with Tab,
//! and labels carry access keys. Only the drawing is this program's, and
//! in high contrast it uses the user's colours.

mod crash;
mod dialog;
mod dictionary;
mod import;
mod learned;
mod look;
pub(crate) mod older;
mod question;
mod replaced;
mod settings;
mod table;
mod theme;
mod updates;
mod welcome;
mod word;

use core::ptr::{null, null_mut};
use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tsubame_ipc::client::Client;
use tsubame_ipc::transport::{Endpoint, spawn_host};
use tsubame_settings::host::{HostError, connect};
use tsubame_settings::learned::List;
use tsubame_settings::table::Table;
use tsubame_settings::text::{self, Lang, T};
use tsubame_settings::word::WordForm;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE, RECT, SIZE,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetDC, GetTextExtentPoint32W, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::{
    BST_CHECKED, ICC_LISTVIEW_CLASSES, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES,
    INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetSystemMetricsForDpi,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, FindWindowExW, GetClientRect, GetDlgItem, GetLastActivePopup,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, HICON, ICON_BIG,
    ICON_SMALL, IMAGE_ICON, IsIconic, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON,
    SW_RESTORE, SendMessageW, SetForegroundWindow, SetWindowTextW, ShowWindow, WM_GETFONT,
    WM_SETICON,
};

use self::dialog::Metrics;
pub use self::question::{ask, tell};
use self::replaced::{FileId, Own, is_same_program};
use self::theme::Theme;

/// What the program was asked to show.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Settings,
    Word {
        selection_on_stdin: bool,
    },
    Dictionary,
    Import(Option<PathBuf>),
    /// The window of the romaji table or of the user's key table, with a
    /// file to read at once.
    Table(Table, Option<PathBuf>),
    /// The window of one list of what was learned, without the settings.
    Learned(List),
    Welcome,
}

fn parse(args: &[OsString]) -> (Command, Option<bool>) {
    let mut theme = None;
    let mut words: Vec<&OsString> = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            // For screenshots of both looks (docs/windows-testing.md).
            Some("--theme") => match iter.next().and_then(|v| v.to_str()) {
                Some("dark") => theme = Some(true),
                Some("light") => theme = Some(false),
                _ => {}
            },
            _ => words.push(arg),
        }
    }
    let command = match words.first().and_then(|w| w.to_str()) {
        Some("word") => Command::Word {
            selection_on_stdin: words
                .get(1)
                .and_then(|w| w.to_str())
                .is_some_and(|w| w == "--selection-from-stdin"),
        },
        Some("dictionary") => Command::Dictionary,
        Some("import") => Command::Import(words.get(1).map(PathBuf::from)),
        Some("romaji") => Command::Table(Table::Romaji, words.get(1).map(PathBuf::from)),
        Some("keys") => Command::Table(Table::Keys, words.get(1).map(PathBuf::from)),
        Some("learned") => match words.get(1).and_then(|w| w.to_str()) {
            Some("words") => Command::Learned(List::Words),
            Some("history") => Command::Learned(List::History),
            _ => Command::Learned(List::Spellings),
        },
        Some("first-run") => Command::Welcome,
        _ => Command::Settings,
    };
    (command, theme)
}

pub fn main() -> i32 {
    crash::install();
    // SAFETY: called before any window exists; the manifest asks for the
    // same, so this normally fails harmlessly with "already set".
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES | ICC_PROGRESS_CLASS | ICC_STANDARD_CLASSES,
    };
    // SAFETY: the structure is valid for the call.
    unsafe { InitCommonControlsEx(&controls) };

    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let (command, theme) = parse(&args);
    let ui = Ui::new(theme);
    match command {
        Command::Settings => {
            // Someone who found the settings has found the import too.
            mark_welcome_shown();
            settings::show(&ui);
        }
        Command::Word { selection_on_stdin } => {
            let selection = if selection_on_stdin {
                read_selection()
            } else {
                String::new()
            };
            word::show(&ui, null_mut(), WordForm::from_selection(&selection));
        }
        Command::Dictionary => dictionary::show(&ui, null_mut()),
        Command::Import(file) => import::show(&ui, null_mut(), file.as_deref()),
        Command::Table(which, file) => table::show(&ui, null_mut(), which, file.as_deref()),
        Command::Learned(list) => learned::show(&ui, null_mut(), list),
        Command::Welcome => welcome::show(&ui),
    }
    0
}

/// What every window shares.
pub struct Ui {
    pub lang: Lang,
    pub metrics: Metrics,
    pub theme: Theme,
    /// The directory of an installed tsubame (this program's, if the engine
    /// host is next to it, or an update is replacing it).
    pub install_dir: Option<PathBuf>,
    /// This program's file, which an update can replace meanwhile.
    pub own: Option<Own>,
    host: RefCell<Option<Rc<Client>>>,
    /// The engine host's file this window has started, once: an update
    /// brings another.
    started_host: Cell<Option<FileId>>,
    /// When the last connection was made.
    connected: Cell<Option<Instant>>,
}

/// How long the engine host must have answered for a window to start it
/// once more: one that ends right after its start is not started again and
/// again.
const HOST_LASTED: Duration = Duration::from_secs(10);

impl std::fmt::Debug for Ui {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ui")
            .field("lang", &self.lang)
            .finish_non_exhaustive()
    }
}

impl Ui {
    fn new(theme: Option<bool>) -> Ui {
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .filter(|dir| replaced::is_installation(dir));
        Ui {
            lang: Lang::Ja,
            metrics: Metrics::new(),
            theme: Theme::new(theme),
            install_dir,
            own: Own::now(),
            host: RefCell::new(None),
            started_host: Cell::new(None),
            connected: Cell::new(None),
        }
    }

    pub fn t(&self, text: T) -> &'static str {
        text.get(self.lang)
    }

    /// The connection to the engine host, made if there is none (or the
    /// last one broke). If no host is running, the installed one is started
    /// once and given a few seconds; not while it is being replaced, when
    /// one started now would be in the installer's way.
    pub fn host(&self) -> Result<Rc<Client>, HostError> {
        if let Some(client) = self.host.borrow().as_ref()
            && client.is_connected()
        {
            return Ok(Rc::clone(client));
        }
        let endpoint = Endpoint::new();
        let client = match connect(&endpoint) {
            Err(HostError::NotRunning)
                if self
                    .install_dir
                    .as_deref()
                    .is_some_and(replaced::installing) =>
            {
                return Err(HostError::Installing);
            }
            Err(HostError::NotRunning) if self.may_start_host() && self.start_host() => {
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    std::thread::sleep(Duration::from_millis(100));
                    match connect(&endpoint) {
                        Err(HostError::NotRunning) if Instant::now() < deadline => continue,
                        other => break other?,
                    }
                }
            }
            other => other?,
        };
        let client = Rc::new(client);
        *self.host.borrow_mut() = Some(Rc::clone(&client));
        self.connected.set(Some(Instant::now()));
        Ok(client)
    }

    /// Drops the connection after an error that may have broken it, so that
    /// the next request makes a new one.
    pub fn after(&self, error: HostError) {
        if matches!(error, HostError::Lost | HostError::NotRunning) {
            *self.host.borrow_mut() = None;
        }
    }

    /// Whether the engine host that is installed now has not been started
    /// from here yet; from then on it has. One that answered for a while may
    /// be started again: an installer that failed has stopped it and put
    /// the same one back.
    fn may_start_host(&self) -> bool {
        let Some(dir) = &self.install_dir else {
            return false;
        };
        if let Some(connected) = self.connected.take()
            && connected.elapsed() >= HOST_LASTED
        {
            self.started_host.set(None);
        }
        let host = FileId::of(&dir.join(replaced::HOST));
        host.is_some() && self.started_host.replace(host) != host
    }

    /// Starts the engine host of this installation, as the text service
    /// does.
    fn start_host(&self) -> bool {
        let Some(dir) = &self.install_dir else {
            return false;
        };
        let mut args: Vec<OsString> = vec![
            "serve".into(),
            "--dict".into(),
            dir.join(replaced::DICTIONARY).into_os_string(),
            "--quiet".into(),
        ];
        args.extend(Endpoint::new().host_args());
        spawn_host(&dir.join(replaced::HOST), &args).is_ok()
    }
}

/// The selected text the text service passed on standard input: a pipe it
/// writes once and closes (crates/tsubame-tsf/src/tools.rs). Anything that
/// is not such a pipe (a console, nothing) is not read, so that the program
/// never waits for input. At most 1 KiB; more is not a selection to
/// register.
fn read_selection() -> String {
    // SAFETY: GetStdHandle and GetFileType only look at the handle.
    let is_pipe = unsafe {
        let handle: HANDLE = GetStdHandle(STD_INPUT_HANDLE);
        !handle.is_null() && handle != INVALID_HANDLE_VALUE && GetFileType(handle) == FILE_TYPE_PIPE
    };
    if !is_pipe {
        return String::new();
    }
    let mut bytes = Vec::new();
    if std::io::stdin()
        .lock()
        .take(1025)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > 1024
    {
        return String::new();
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// The one window of a kind (the settings, the dictionary tool). Asking
/// for it again, from the menu or from the settings, brings the open one
/// forward instead: two dictionary tools would each show a list that the
/// other one changes. Word registration may be open more than once, each
/// with its own selection. The claim lasts as long as the value.
pub struct Single(HANDLE);

impl Single {
    /// Claims the window `name`. If another instance of this program has
    /// it, brings that one's window with the title `title` forward and
    /// returns `None`.
    ///
    /// The name is a mutex with default security, which another program in
    /// the user's login session can create first, together with a window of
    /// the same title. So the window brought forward must be of this
    /// program, at no lower integrity level ([`is_ours`]); if none appears
    /// within a moment, this one opens its own window rather than none.
    pub fn claim(name: &str, title: &str) -> Option<Single> {
        let mutex = wide(&format!("Local\\tsubame-settings-{name}"));
        // SAFETY: a named mutex with default security, which is never
        // waited for: only whether it existed is used. The window calls
        // take a window found just now; a window that has gone in between
        // makes them fail harmlessly.
        unsafe {
            let handle = CreateMutexW(null(), 0, mutex.as_ptr());
            if handle.is_null() || GetLastError() != ERROR_ALREADY_EXISTS {
                // Ours, or cannot tell: open the window.
                return Some(Single(handle));
            }
            // Another instance that has just started may not show its
            // window yet.
            let until = Instant::now() + Duration::from_secs(2);
            let window = loop {
                if let Some(window) = own_window(title, |window| is_ours(window, is_same_program)) {
                    break Some(window);
                }
                if Instant::now() >= until {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(100));
            };
            let Some(window) = window else {
                // Kept: closing it would not free the name for anyone.
                return Some(Single(handle));
            };
            CloseHandle(handle);
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            // The window on top of it, if it has a dialog open.
            SetForegroundWindow(GetLastActivePopup(window));
        }
        None
    }
}

/// The settings window of the program an update has put in this one's
/// place, once it is open.
pub fn newer_window() -> bool {
    own_window(T::SettingsTitle.get(Lang::Ja), |window| {
        is_ours(window, |path, own| {
            path.eq_ignore_ascii_case(&own.to_string_lossy())
        }) && process_of(window) != std::process::id()
    })
    .is_some()
}

/// The process that made `window`; 0 if the window has gone.
fn process_of(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: a window handle and a valid out-pointer.
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

/// The first top-level dialog window titled `title` that is `wanted`.
fn own_window(title: &str, wanted: impl Fn(HWND) -> bool) -> Option<HWND> {
    let class = wide("#32770");
    let title = wide(title);
    let mut after: HWND = null_mut();
    loop {
        // SAFETY: the strings are NUL-terminated and outlive the call;
        // `after` is null or a window this loop was given.
        let window = unsafe { FindWindowExW(null_mut(), after, class.as_ptr(), title.as_ptr()) };
        if window.is_null() {
            return None;
        }
        if wanted(window) {
            return Some(window);
        }
        after = window;
    }
}

/// Whether `window` belongs to an instance of this program (`file` says so,
/// given its program's path and this one's) at no lower integrity level
/// than this one.
fn is_ours(window: HWND, file: fn(&str, &Path) -> bool) -> bool {
    let Ok(own) = std::env::current_exe() else {
        return false;
    };
    let pid = process_of(window);
    if pid == 0 {
        return false;
    }
    // SAFETY: the handle is checked and closed once, below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    let mut buffer = [0u16; 1024];
    let mut size = buffer.len() as u32;
    // SAFETY: `buffer` has room for `size` units.
    let named = unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut size)
    } != 0;
    let theirs = integrity_of(process);
    // SAFETY: opened above, closed once.
    unsafe { CloseHandle(process) };
    // SAFETY: the pseudo-handle of this process needs no closing.
    let ours = integrity_of(unsafe { GetCurrentProcess() });
    let same_file = named && file(&String::from_utf16_lossy(&buffer[..size as usize]), &own);
    same_file && matches!((theirs, ours), (Some(theirs), Some(ours)) if theirs >= ours)
}

/// The integrity level (the label's RID: 0x1000 low, 0x2000 medium, 0x3000
/// high) of the process `process`, if its token can be read.
fn integrity_of(process: HANDLE) -> Option<u32> {
    let mut token: HANDLE = null_mut();
    // SAFETY: `process` is a live handle with query rights; the token
    // handle is closed once, below.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let mut buffer = [0u64; 16];
    let mut used = 0u32;
    // SAFETY: the buffer is aligned for TOKEN_MANDATORY_LABEL and has the
    // size passed; the SID it points to lies inside it.
    let level = unsafe {
        let ok = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut used,
        ) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }
        let sid = (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return None;
        }
        *GetSidSubAuthority(sid, u32::from(count) - 1)
    };
    Some(level)
}

impl Drop for Single {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle was opened in `claim` and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

const WELCOME_KEY: &str = "Software\\tsubame";
/// Also read by the text service (crates/tsubame-tsf/src/tools.rs), which
/// starts `first-run` while it is not set.
const WELCOME_VALUE: &str = "WelcomeShown";

pub fn welcome_shown() -> bool {
    let key = wide(WELCOME_KEY);
    let name = wide(WELCOME_VALUE);
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: NUL-terminated strings; a DWORD buffer with its size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    status == 0 && value != 0
}

pub fn mark_welcome_shown() {
    let key = wide(WELCOME_KEY);
    let name = wide(WELCOME_VALUE);
    let value: u32 = 1;
    // SAFETY: NUL-terminated strings; a DWORD with its size. The key is
    // created if it does not exist.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_DWORD,
            (&raw const value).cast(),
            size_of::<u32>() as u32,
        );
    }
}

/// A string as Windows wants it: UTF-16 with a terminating zero.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn item(dialog: HWND, id: u16) -> HWND {
    // SAFETY: GetDlgItem only looks the control up.
    unsafe { GetDlgItem(dialog, i32::from(id)) }
}

pub fn text_of(dialog: HWND, id: u16) -> String {
    let control = item(dialog, id);
    // SAFETY: the buffer has room for the length Windows reports and the
    // terminator.
    unsafe {
        let len = GetWindowTextLengthW(control).max(0) as usize;
        let mut buffer = vec![0u16; len + 1];
        let got = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32).max(0);
        String::from_utf16_lossy(&buffer[..got as usize])
    }
}

/// Sets a control's text, unless it is that already (a label is drawn
/// again when its text is set).
pub fn set_text(dialog: HWND, id: u16, text: &str) {
    if text_of(dialog, id) == text {
        return;
    }
    let text = wide(text);
    // SAFETY: NUL-terminated string.
    unsafe { SetWindowTextW(item(dialog, id), text.as_ptr()) };
}

/// Puts a file's path in a one-line label, shortened in the middle to the
/// label's width in the label's font ([`text::shorten_path`]), with room
/// for a character to spare. Called again when the dialog is rescaled.
pub fn set_path(dialog: HWND, id: u16, path: &Path) {
    let control = item(dialog, id);
    let full = path.display().to_string();
    let mut rect = RECT::default();
    // SAFETY: plain GDI on the label's own DC, released before returning;
    // its font is selected in and out again; every string passed has its
    // length given.
    let shown = unsafe {
        GetClientRect(control, &mut rect);
        let dc = GetDC(control);
        if dc.is_null() {
            full
        } else {
            let font = SendMessageW(control, WM_GETFONT, 0, 0) as HGDIOBJ;
            let old = if font.is_null() {
                null_mut()
            } else {
                SelectObject(dc, font)
            };
            let extent = |text: &str| {
                let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
                let mut size = SIZE::default();
                GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32 - 1, &mut size);
                size.cx
            };
            let room = (rect.right - rect.left) - extent("W");
            let shown = text::shorten_path(&full, |candidate| extent(candidate) <= room);
            if !old.is_null() {
                SelectObject(dc, old);
            }
            ReleaseDC(control, dc);
            shown
        }
    };
    set_text(dialog, id, &shown);
}

pub fn enable(dialog: HWND, id: u16, on: bool) {
    // SAFETY: EnableWindow on a control of the dialog.
    unsafe { EnableWindow(item(dialog, id), i32::from(on)) };
}

pub fn checked(dialog: HWND, id: u16) -> bool {
    // SAFETY: a button message.
    unsafe { SendMessageW(item(dialog, id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
}

pub fn set_checked(dialog: HWND, id: u16, on: bool) {
    // SAFETY: a button message.
    unsafe { SendMessageW(item(dialog, id), BM_SETCHECK, usize::from(on), 0) };
}

pub fn focus(dialog: HWND, id: u16) {
    // SAFETY: a control of the dialog, on this thread.
    unsafe { SetFocus(item(dialog, id)) };
}

/// The size of the window's frame and title bar: window minus client.
pub fn frame_size(window: HWND) -> (i32, i32) {
    let mut outer = RECT::default();
    let mut inner = RECT::default();
    // SAFETY: both rectangles are valid for writing.
    unsafe {
        GetWindowRect(window, &mut outer);
        GetClientRect(window, &mut inner);
    }
    (
        (outer.right - outer.left) - (inner.right - inner.left),
        (outer.bottom - outer.top) - (inner.bottom - inner.top),
    )
}

/// The standard dialog for choosing a file to open.
pub fn open_file(owner: HWND, title: &str, filter: &[(&str, &str)]) -> Option<PathBuf> {
    file_dialog(owner, title, filter, None, false)
}

/// The standard dialog for choosing where to save, with a suggested name.
pub fn save_file(owner: HWND, title: &str, filter: &[(&str, &str)], name: &str) -> Option<PathBuf> {
    file_dialog(owner, title, filter, Some(name), true)
}

fn file_dialog(
    owner: HWND,
    title: &str,
    filter: &[(&str, &str)],
    name: Option<&str>,
    save: bool,
) -> Option<PathBuf> {
    let mut filter_text: Vec<u16> = Vec::new();
    for (label, pattern) in filter {
        filter_text.extend(label.encode_utf16());
        filter_text.push(0);
        filter_text.extend(pattern.encode_utf16());
        filter_text.push(0);
    }
    filter_text.push(0);
    let title = wide(title);
    let extension = wide("txt");
    let mut file = vec![0u16; 32_768];
    if let Some(name) = name {
        for (slot, unit) in file.iter_mut().zip(name.encode_utf16()) {
            *slot = unit;
        }
    }
    let mut info = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter_text.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: extension.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY
            | OFN_PATHMUSTEXIST
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    // SAFETY: every buffer outlives the call and its size is given.
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut info)
        } else {
            GetOpenFileNameW(&mut info)
        }
    };
    if ok == 0 {
        return None;
    }
    let len = file.iter().position(|&u| u == 0).unwrap_or(file.len());
    use std::os::windows::ffi::OsStringExt;
    Some(PathBuf::from(OsString::from_wide(&file[..len])))
}

/// Gives `window` the program's icon, the swallow, at the two sizes Windows
/// shows for a window at its DPI (title bar and taskbar). They come from
/// the icon group `build.rs` puts into the program, which has the sizes of
/// 100, 125, 150 and 200 % (Windows scales the nearest one for others, such
/// as 28 and 56 pixels at 175 %). Called again when the window moves to a
/// display of another scale (`dialog.rs`, WM_DPICHANGED).
pub fn set_icon(window: HWND) {
    let (big, small) = icons(dialog::dpi(window));
    // SAFETY: WM_SETICON with icons that live as long as the process.
    unsafe {
        if !big.is_null() {
            SendMessageW(window, WM_SETICON, ICON_BIG as usize, big as isize);
        }
        if !small.is_null() {
            SendMessageW(window, WM_SETICON, ICON_SMALL as usize, small as isize);
        }
    }
}

/// The big and small icon for a DPI, each loaded once.
fn icons(dpi: u32) -> (HICON, HICON) {
    static ICONS: Mutex<Vec<(u32, usize, usize)>> = Mutex::new(Vec::new());
    let mut loaded = ICONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&(_, big, small)) = loaded.iter().find(|(at, _, _)| *at == dpi) {
        return (big as HICON, small as HICON);
    }
    // SAFETY: GetSystemMetricsForDpi only reads.
    let (big, small) = unsafe {
        (
            GetSystemMetricsForDpi(SM_CXICON, dpi),
            GetSystemMetricsForDpi(SM_CXSMICON, dpi),
        )
    };
    let (big, small) = (load_icon(big) as usize, load_icon(small) as usize);
    loaded.push((dpi, big, small));
    (big as HICON, small as HICON)
}

/// The icon group of `packaging/windows/icon/resource.rs` (`ICON_ID`).
const ICON_ID: u16 = 101;

/// The program's icon at `size` pixels, or null (a build without it: the
/// window then has Windows' default icon). Loaded once and never destroyed.
fn load_icon(size: i32) -> HICON {
    // SAFETY: the module is this program; a resource number in place of a
    // name is what MAKEINTRESOURCE makes.
    unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            usize::from(ICON_ID) as *const u16,
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_read() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(parse(&args(&[])).0, Command::Settings);
        assert_eq!(
            parse(&args(&["word", "--selection-from-stdin"])).0,
            Command::Word {
                selection_on_stdin: true
            }
        );
        assert_eq!(
            parse(&args(&["--theme", "dark", "dictionary"])),
            (Command::Dictionary, Some(true))
        );
        assert_eq!(
            parse(&args(&["import", "C:\\x.txt"])).0,
            Command::Import(Some(PathBuf::from("C:\\x.txt")))
        );
        assert_eq!(parse(&args(&["first-run"])).0, Command::Welcome);
        assert_eq!(
            parse(&args(&["romaji", "C:\\romantable.txt"])).0,
            Command::Table(Table::Romaji, Some(PathBuf::from("C:\\romantable.txt")))
        );
        assert_eq!(parse(&args(&["keys"])).0, Command::Table(Table::Keys, None));
        assert_eq!(
            parse(&args(&["learned", "history"])).0,
            Command::Learned(List::History)
        );
        assert_eq!(
            parse(&args(&["learned"])).0,
            Command::Learned(List::Spellings)
        );
    }
}
