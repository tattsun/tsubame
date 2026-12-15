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
use std::sync::OnceLock;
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
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER,
    DT_NOCLIP, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FW_BOLD,
    FillRect, GdiFlush, GetDC, GetTextExtentPoint32W, HGDIOBJ, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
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
    INITCOMMONCONTROLSEX, InitCommonControlsEx, TASKDIALOG_BUTTON, TASKDIALOGCONFIG,
    TASKDIALOGCONFIG_0, TD_INFORMATION_ICON, TD_WARNING_ICON, TDF_ALLOW_DIALOG_CANCELLATION,
    TDF_POSITION_RELATIVE_TO_WINDOW, TaskDialogIndirect,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, CreateIconIndirect, FindWindowExW, GetClientRect, GetDlgItem,
    GetLastActivePopup, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, HICON, ICON_BIG, ICON_SMALL, ICONINFO, IsIconic, SM_CXICON,
    SM_CXSMICON, SW_RESTORE, SendMessageW, SetForegroundWindow, SetWindowTextW, ShowWindow,
    WM_GETFONT, WM_SETICON,
};

use self::dialog::Metrics;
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
    /// host is next to it).
    pub install_dir: Option<PathBuf>,
    host: RefCell<Option<Rc<Client>>>,
    started_host: Cell<bool>,
}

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
            .filter(|dir| dir.join("tsubame-host.exe").is_file());
        Ui {
            lang: Lang::Ja,
            metrics: Metrics::new(),
            theme: Theme::new(theme),
            install_dir,
            host: RefCell::new(None),
            started_host: Cell::new(false),
        }
    }

    pub fn t(&self, text: T) -> &'static str {
        text.get(self.lang)
    }

    /// The connection to the engine host, made if there is none (or the
    /// last one broke). If no host is running, the installed one is started
    /// once and given a few seconds.
    pub fn host(&self) -> Result<Rc<Client>, HostError> {
        if let Some(client) = self.host.borrow().as_ref()
            && client.is_connected()
        {
            return Ok(Rc::clone(client));
        }
        let endpoint = Endpoint::new();
        let client = match connect(&endpoint) {
            Err(HostError::NotRunning) if !self.started_host.replace(true) && self.start_host() => {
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
        Ok(client)
    }

    /// Drops the connection after an error that may have broken it, so that
    /// the next request makes a new one.
    pub fn after(&self, error: HostError) {
        if matches!(error, HostError::Lost | HostError::NotRunning) {
            *self.host.borrow_mut() = None;
        }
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
            dir.join("tsubame.dic").into_os_string(),
            "--quiet".into(),
        ];
        args.extend(Endpoint::new().host_args());
        spawn_host(&dir.join("tsubame-host.exe"), &args).is_ok()
    }
}

/// The selected text the text service passed on standard input: a pipe it
/// writes once and closes (crates/tsubame-tsf/src/tools.rs). Anything that is not
/// such a pipe (a console, nothing) is not read, so that the program never
/// waits for input. At most 1 KiB; more is not a selection to register.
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
    /// The name is a mutex with default security, which another process of
    /// the user's session can make first (round 1 counted low-integrity
    /// ones too), together with a window of the same title. So the window brought forward must
    /// be of this program, at no lower integrity level ([`is_ours`]); if
    /// none appears within a moment, this one opens its own window rather
    /// than none (second security review).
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
                if let Some(window) = own_window(title) {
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

/// The first top-level dialog window titled `title` that [`is_ours`].
fn own_window(title: &str) -> Option<HWND> {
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
        if is_ours(window) {
            return Some(window);
        }
        after = window;
    }
}

/// Whether `window` belongs to an instance of this program (the same file)
/// at no lower integrity level than this one.
fn is_ours(window: HWND) -> bool {
    let Ok(own) = std::env::current_exe() else {
        return false;
    };
    let mut pid = 0;
    // SAFETY: a window handle and a valid out-pointer.
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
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
    let same_file = named
        && String::from_utf16_lossy(&buffer[..size as usize])
            .eq_ignore_ascii_case(&own.to_string_lossy());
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

/// Asks a question with two answers; true for `yes`. Escape is `no`.
pub fn ask(ui: &Ui, owner: HWND, title: &str, question: &str, yes: &str, no: &str) -> bool {
    task_dialog(
        ui,
        owner,
        title,
        question,
        &[(100, yes), (101, no)],
        101,
        true,
    ) == 100
}

/// Tells the user something.
pub fn tell(ui: &Ui, owner: HWND, title: &str, message: &str) {
    task_dialog(
        ui,
        owner,
        title,
        message,
        &[(100, ui.t(T::Close))],
        100,
        false,
    );
}

fn task_dialog(
    _ui: &Ui,
    owner: HWND,
    title: &str,
    content: &str,
    buttons: &[(i32, &str)],
    default: i32,
    warning: bool,
) -> i32 {
    let title = wide(title);
    let content = wide(content);
    let texts: Vec<Vec<u16>> = buttons.iter().map(|(_, text)| wide(text)).collect();
    let list: Vec<TASKDIALOG_BUTTON> = buttons
        .iter()
        .zip(&texts)
        .map(|((id, _), text)| TASKDIALOG_BUTTON {
            nButtonID: *id,
            pszButtonText: text.as_ptr(),
        })
        .collect();
    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner,
        // SAFETY: GetModuleHandleW(null) is this program.
        hInstance: unsafe { GetModuleHandleW(null()) },
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
        pszWindowTitle: title.as_ptr(),
        Anonymous1: TASKDIALOGCONFIG_0 {
            pszMainIcon: if warning {
                TD_WARNING_ICON
            } else {
                TD_INFORMATION_ICON
            },
        },
        pszContent: content.as_ptr(),
        cButtons: list.len() as u32,
        pButtons: list.as_ptr(),
        nDefaultButton: default,
        ..Default::default()
    };
    let mut pressed = 0;
    // SAFETY: every string and the button list outlive the call; the
    // structure is complete. Version 6 of the common controls is there
    // (the manifest asks for it).
    let hr = unsafe { TaskDialogIndirect(&config, &mut pressed, null_mut(), null_mut()) };
    if hr < 0 { 0 } else { pressed }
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

/// The program's icon: あ, white on blue, at the two sizes Windows shows.
fn icons() -> (HICON, HICON) {
    static ICONS: OnceLock<(usize, usize)> = OnceLock::new();
    let (big, small) = *ICONS.get_or_init(|| {
        // SAFETY: GetSystemMetrics only reads.
        let (big, small) = unsafe { (GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CXSMICON)) };
        (draw_icon(big) as usize, draw_icon(small) as usize)
    });
    (big as HICON, small as HICON)
}

pub fn set_icon(window: HWND) {
    let (big, small) = icons();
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

fn draw_icon(size: i32) -> HICON {
    let size = size.clamp(16, 256);
    let glyph: Vec<u16> = "あ".encode_utf16().collect();
    // SAFETY: plain GDI on objects created here and released before
    // returning; the pixel buffer belongs to the bitmap and is only touched
    // after GDI has finished drawing into it.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return null_mut();
        }
        let header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let color = CreateDIBSection(dc, &header, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mask = CreateBitmap(size, size, 1, 1, null());
        let face = wide("Yu Gothic UI");
        let font = CreateFontW(
            -(size * 3 / 4),
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            face.as_ptr(),
        );
        let brush = CreateSolidBrush(0x00B0_6C2B);
        let mut icon: HICON = null_mut();
        if !color.is_null() && !bits.is_null() && !mask.is_null() && !font.is_null() {
            let old_bitmap = SelectObject(dc, color);
            let old_font = SelectObject(dc, font);
            let mut area = RECT {
                left: 0,
                top: 0,
                right: size,
                bottom: size,
            };
            FillRect(dc, &area, brush);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00FF_FFFF);
            DrawTextW(
                dc,
                glyph.as_ptr(),
                glyph.len() as i32,
                &mut area,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP,
            );
            GdiFlush();
            SelectObject(dc, old_font);
            SelectObject(dc, old_bitmap);
            // GDI leaves alpha at zero: the whole square is opaque.
            let pixels =
                core::slice::from_raw_parts_mut(bits.cast::<u32>(), (size * size) as usize);
            for pixel in pixels.iter_mut() {
                *pixel |= 0xFF00_0000;
            }
            let info = ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            };
            icon = CreateIconIndirect(&info);
        }
        for object in [brush, font, mask, color] {
            if !object.is_null() {
                DeleteObject(object);
            }
        }
        DeleteDC(dc);
        icon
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
