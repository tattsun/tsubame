//! `tsubame-settings-check`: opens each window of the settings program the
//! way a user gets to it, checks what it shows and what it does through the
//! engine host, checks that the controls have accessible names (asking UI
//! Automation, as a screen reader does; see `check/uia.rs`), and saves
//! screenshots.
//!
//! For CI on Windows, after installation (`docs/windows-testing.md`). It is
//! not in the package, as it changes the user's data: it adds made-up words
//! to the user dictionary and removes them again; commits a few words so
//! that they are learned, and forgets everything learned for their readings;
//! changes the settings and the romaji and key tables and puts them back,
//! but leaves private mode off; clears the mark that the welcome was shown;
//! with `--scale` changes the display scale and puts it back; with
//! `--high-contrast on` switches high contrast on and off again. Every
//! window is photographed in the light and the dark look, at `--scale` too,
//! and in high contrast if asked.
//!
//! ```text
//! tsubame-settings-check --program <tsubame-settings.exe> --out <dir>
//!                        [--scale <percent>] [--high-contrast on]
//!                        [--integrity medium]
//!                        [--repeat-delete <attempts> [--input tsubame|us]]
//!                        [--updates-page <application>]
//!                        [--update-states <dir>]
//! tsubame-settings-check --older-apps <install dir> [--integrity medium]
//! ```
//!
//! If the question that the Delete key asks in a list of what was learned
//! does not come, the checker writes down what the program was doing
//! (`check/hang.rs`): its input method and focus, every thread's stack and
//! wait chain, and a dump of its threads. `--repeat-delete` does only that
//! part of the checks, many times (`Check::repeat_delete`).
//!
//! `--older-apps` prints the programs of this user, in this login session,
//! that still have a text service loaded that an update set aside, as the
//! settings window's 更新 page finds them (`src/win/older.rs`).
//! `--updates-page` checks that the page names `<application>` and
//! photographs it in the light and the dark look. The installer's upgrade
//! check runs both while programs hold the earlier build's text service
//! (`scripts/ci-installer-checks.ps1`).
//!
//! `--update-states` shows the 更新 page every state of a run of the
//! updater, and photographs each, in the light and the dark look, and
//! again at `--scale`. Only an administrator can write the updater's two
//! files, so the checker says in `<dir>` what they are to be, and the
//! script puts them in place (`Check::update_states`). Last it presses
//! *Check now* and follows the real updater, which the script has cut off
//! from the network, to its end.
//!
//! The settings program gets only a few named variables of the checker's
//! environment (`check/environment.rs`), never the workflow step's others;
//! `setup/environment` checks that.
//!
//! `--integrity medium` makes an elevated checker start itself again at the
//! integrity level of an ordinary program and report that run's result. The
//! shell of a CI runner is elevated, and an elevated program talks to a
//! different engine host, which keeps no user data.
//!
//! The windows are driven with messages, as their own controls would send
//! them (`WM_COMMAND` for a button, `BM_SETCHECK` then `WM_COMMAND` for a
//! check box, `WM_SETTEXT` for a field), not with the mouse: the checks are
//! about what the windows do, not where things are on the screen. The
//! screenshots are for people to look at.

#[cfg(not(windows))]
fn main() {
    eprintln!("tsubame-settings-check only does something on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(check::main());
}

#[cfg(windows)]
#[path = "check/uia.rs"]
mod uia;

#[cfg(windows)]
#[path = "check/hang.rs"]
mod hang;

// The settings window's own code, so that what is checked is what it asks.
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../win/older.rs"]
mod older;

// Not only on Windows, so that its tests run on every CI runner.
#[cfg_attr(not(windows), allow(dead_code))]
#[path = "check/environment.rs"]
mod environment;

#[cfg(windows)]
mod check {
    use core::ptr::{null, null_mut};
    use std::fmt::Write as _;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use tsubame_frontend::keymap::Preset;
    use tsubame_ipc::client::Client;
    use tsubame_ipc::proto::Want;
    use tsubame_ipc::settings::{KEYS_PRESET, KEYS_TABLE, LIVE, PRIVATE, ROMAJI_TABLE};
    use tsubame_ipc::store::PrivateDir;
    use tsubame_ipc::transport::Endpoint;
    use tsubame_settings::host::{UserDataHost, connect};
    use tsubame_settings::learned::List;
    use tsubame_settings::settings::{
        Action, Choice, Count, Item, LastCheck, PAGES, Safety, Settings, Toggle, Updates, items,
    };
    use tsubame_settings::table::{self, InUse, Preview, Table};
    use tsubame_settings::text::{self, Lang, T};
    use tsubame_settings::updating::Now;
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
        DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
        QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, HWND, LPARAM, LUID, LocalFree, RECT,
    };
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ChangeDisplaySettingsExW,
        CreateCompatibleBitmap, CreateCompatibleDC, DEVMODEW, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetDC, GetDIBits, ReleaseDC,
        SRCCOPY, SelectObject,
    };
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, GetLengthSid, GetSidSubAuthority, GetSidSubAuthorityCount,
        GetTokenInformation, PSID, SID_AND_ATTRIBUTES, SecurityImpersonation, SetTokenInformation,
        TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL,
        TOKEN_QUERY, TokenIntegrityLevel, TokenPrimary,
    };
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegDeleteKeyValueW, RegGetValueW,
    };
    use windows_sys::Win32::System::Threading::{
        CreateMutexW, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, INFINITE,
        OpenMutexW, OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW,
        SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED};
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, IsWindowEnabled, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
        VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_HOME, VK_TAB,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BM_GETCHECK, BM_SETCHECK, CB_GETCOUNT, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
        CreateWindowExW, DestroyWindow, EnumChildWindows, EnumWindows, FindWindowExW,
        GUITHREADINFO, GetClassNameW, GetDlgCtrlID, GetDlgItem, GetForegroundWindow,
        GetGUIThreadInfo, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IDCANCEL, IDOK,
        IsWindowVisible, LB_GETCOUNT, LB_GETCURSEL, LB_SETCURSEL, LBN_SELCHANGE,
        PW_RENDERFULLCONTENT, PostMessageW, SMTO_ABORTIFHUNG, SPI_GETHIGHCONTRAST,
        SPI_SETHIGHCONTRAST, SPIF_SENDCHANGE, SendMessageTimeoutW, SetForegroundWindow,
        SystemParametersInfoW, WM_CLOSE, WM_COMMAND, WM_GETTEXT, WM_GETTEXTLENGTH,
        WM_INPUTLANGCHANGEREQUEST, WM_KEYDOWN, WM_KEYUP, WM_NEXTDLGCTL, WM_SETTEXT,
        WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    use crate::environment;
    use crate::hang;

    const LANG: Lang = Lang::Ja;
    const VERSION: &str = env!("CARGO_PKG_VERSION");

    /// List view: the number of rows.
    const LVM_GETITEMCOUNT: u32 = 0x1004;
    /// List view: the number of selected rows.
    const LVM_GETSELECTEDCOUNT: u32 = 0x1032;

    // Control identifiers of the windows (crates/tsubame-settings/src/win).
    const SETTINGS_NEURAL_STATE: i32 = 91;
    const SETTINGS_UPDATE_STATE: i32 = 95;
    /// The settings window numbers the controls of its items from here, in
    /// the order of the pages (`tsubame_settings::settings::items`).
    const SETTINGS_FIRST_ITEM: i32 = 100;
    const TABLE_IN_USE: i32 = 101;
    const TABLE_FILE: i32 = 103;
    const TABLE_REPORT: i32 = 104;
    const TABLE_ALONE: i32 = 105;
    const TABLE_APPLY: i32 = 107;
    const WORD_WORD: i32 = 101;
    const WORD_READING: i32 = 102;
    const WORD_STATUS: i32 = 105;
    const DICTIONARY_SEARCH: i32 = 101;
    const DICTIONARY_LIST: i32 = 103;
    const LEARNED_SEARCH: i32 = 101;
    const LEARNED_LIST: i32 = 103;
    const LEARNED_DELETE: i32 = 110;
    const LEARNED_STATUS: i32 = 120;
    /// The buttons "yes" and "no" of the program's questions and the
    /// question's text (`win/question.rs`).
    const ASK_YES: i32 = 100;
    const ASK_NO: i32 = IDCANCEL;
    const ASK_TEXT: i32 = 110;
    const IMPORT_SUMMARY: i32 = 103;
    const IMPORT_STATUS: i32 = 105;
    const IMPORT_START: i32 = 106;

    /// Made-up test data: a word as if selected in an application, and its
    /// reading.
    const SELECTED_WORD: &str = "鶺鴒堂";
    const SELECTED_READING: &str = "せきれいどう";

    /// A made-up export of Microsoft IME's user dictionary tool, in the
    /// format it writes (UTF-16 with a byte order mark, CRLF).
    const MSIME_EXPORT: &str = "!Microsoft IME Dictionary Tool\r\n\
        !Version:\r\n\
        !Format:WORDLIST\r\n\
        !User Dictionary Name: (left out)\r\n\
        !Output File Name: (left out)\r\n\
        !DateTime: 2026/12/10 10:00:00\r\n\
        \r\n\
        つばめどう\t燕堂\t名詞\r\n\
        かお\t(^_^)\t顔文字\r\n\
        ふるい\t古語\tナ変動詞\r\n";

    /// Everything the checker adds, removed again at the end.
    const ADDED: [(&str, &str); 4] = [
        (SELECTED_READING, SELECTED_WORD),
        ("つばめどう", "燕堂"),
        ("かお", "(^_^)"),
        ("ふるい", "古語"),
    ];

    /// Readings committed with their second candidate, for the lists of
    /// what was learned: each teaches a spelling chosen and one passed over,
    /// and adds to the input history. Forgotten again at the end.
    const TAUGHT: [&str; 2] = ["きしゃ", "はし"];
    /// A made-up word in katakana that the dictionary can only spell one
    /// character at a time: a word learned. (One whose kana each have a
    /// katakana entry, ツバメドウ say, teaches spellings of its pieces.)
    const TAUGHT_WORD: (&str, &str) = ("ぢゅぢぇ", "ヂュヂェ");
    /// A word of the dictionary, taken off the suggestions for their list
    /// and put back from it.
    const TAKEN_OFF: (&str, &str) = ("ありがとう", "有難う");
    /// A made-up romaji table, as a user's editor would save it (UTF-8,
    /// CRLF): three rules, one with a capital letter, and a line without a
    /// tab that is left out.
    const ROMAJI_FILE: &str = "zq\tねこ\r\nka\tカ\r\nKy\tキ\r\nタブのない行\r\n";
    /// A made-up romaji table that could hang a key: refused.
    const ROMAJI_HANGING: &str = "ka\tか\nn\tん\tnn\n";
    /// A made-up key table in Google Japanese Input's format: two bindings
    /// and a line with a command nobody has.
    const KEYMAP_FILE: &str = "status\tkey\tcommand\n\
        Composition\tCtrl k\tCommit\n\
        Conversion\tCtrl k\tCommit\n\
        Composition\tCtrl j\tFlyAway\n";

    /// The display scales Windows offers, in its order.
    const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

    fn t(text: T) -> &'static str {
        text.get(LANG)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn sleep(duration: Duration) {
        std::thread::sleep(duration);
    }

    /// Polls `condition` until it holds or `timeout` has passed.
    fn wait_for(timeout: Duration, condition: impl FnMut() -> bool) -> bool {
        wait_every(Duration::from_millis(100), timeout, condition)
    }

    /// `wait_for`, polling every `step`.
    fn wait_every(step: Duration, timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + timeout;
        loop {
            if condition() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            sleep(step);
        }
    }

    /// The title of a top-level window.
    fn title_of(window: HWND) -> String {
        let mut buffer = [0u16; 256];
        // SAFETY: the buffer is as long as announced.
        let len = unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }

    /// The visible top-level window of process `pid` titled `title`.
    fn window_of(pid: u32, title: &str) -> Option<HWND> {
        struct Search {
            pid: u32,
            title: String,
            found: HWND,
        }
        unsafe extern "system" fn each(window: HWND, data: LPARAM) -> i32 {
            // SAFETY: `data` is the search below, alive during EnumWindows.
            let search = unsafe { &mut *(data as *mut Search) };
            let mut owner = 0;
            // SAFETY: a window handle EnumWindows gave; the out-pointer is
            // valid.
            unsafe { GetWindowThreadProcessId(window, &mut owner) };
            // SAFETY: as above.
            if owner == search.pid
                && unsafe { IsWindowVisible(window) } != 0
                && title_of(window) == search.title
            {
                search.found = window;
                return 0;
            }
            1
        }
        let mut search = Search {
            pid,
            title: title.to_string(),
            found: null_mut(),
        };
        // SAFETY: the callback only uses the search, which outlives the call.
        unsafe { EnumWindows(Some(each), (&raw mut search) as LPARAM) };
        (!search.found.is_null()).then_some(search.found)
    }

    /// The visible top-level windows with this title, of any process, with
    /// their process ids.
    fn windows_titled(title: &str) -> Vec<(HWND, u32)> {
        struct Search {
            title: String,
            found: Vec<(HWND, u32)>,
        }
        unsafe extern "system" fn each(window: HWND, data: LPARAM) -> i32 {
            // SAFETY: `data` is the search below, alive during EnumWindows.
            let search = unsafe { &mut *(data as *mut Search) };
            // SAFETY: a window handle EnumWindows gave.
            if unsafe { IsWindowVisible(window) } != 0 && title_of(window) == search.title {
                let mut owner = 0;
                // SAFETY: as above; the out-pointer is valid.
                unsafe { GetWindowThreadProcessId(window, &mut owner) };
                search.found.push((window, owner));
            }
            1
        }
        let mut search = Search {
            title: title.to_string(),
            found: Vec::new(),
        };
        // SAFETY: the callback only uses the search, which outlives the call.
        unsafe { EnumWindows(Some(each), (&raw mut search) as LPARAM) };
        search.found
    }

    /// A process's program name and its parent's id and program name, as
    /// far as they are still known.
    fn lineage(pid: u32) -> String {
        let mut table = Vec::new();
        // SAFETY: a snapshot handle, closed below; the entry's size is set
        // as the calls require.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot.is_null() || snapshot as isize == -1 {
                return format!("process {pid}");
            }
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            while more {
                let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(260);
                table.push((
                    entry.th32ProcessID,
                    entry.th32ParentProcessID,
                    String::from_utf16_lossy(&entry.szExeFile[..end]),
                ));
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        let name = |pid: u32| {
            table
                .iter()
                .find(|(id, _, _)| *id == pid)
                .map_or_else(|| "gone".to_string(), |(_, _, name)| name.clone())
        };
        let parent = table
            .iter()
            .find(|(id, _, _)| *id == pid)
            .map(|(_, parent, _)| *parent);
        match parent {
            Some(parent) => format!(
                "process {pid} ({}), started by process {parent} ({})",
                name(pid),
                name(parent)
            ),
            None => format!("process {pid}"),
        }
    }

    /// Whether some process holds the lock that lets only one welcome be
    /// shown at a time (crates/tsubame-settings/src/win/welcome.rs).
    fn welcome_lock_held() -> bool {
        let name = wide("Local\\tsubame-settings-welcome");
        // SAFETY: a NUL-terminated name; the handle is closed at once.
        unsafe {
            let mutex = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr());
            if mutex.is_null() {
                return false;
            }
            CloseHandle(mutex);
            true
        }
    }

    /// Sends a message to a window of another process, giving up after a
    /// few seconds if it hangs.
    fn send(window: HWND, message: u32, wparam: usize, lparam: LPARAM) -> Option<usize> {
        let mut result = 0usize;
        // SAFETY: the system marshals the messages used here (text,
        // commands, check states, counts) between processes; pointers in
        // them are valid for the call.
        let ok = unsafe {
            SendMessageTimeoutW(
                window,
                message,
                wparam,
                lparam,
                SMTO_ABORTIFHUNG,
                10_000,
                &mut result,
            )
        };
        (ok != 0).then_some(result)
    }

    fn item(window: HWND, id: i32) -> HWND {
        // SAFETY: a lookup; a window that has gone gives null.
        unsafe { GetDlgItem(window, id) }
    }

    fn text_of(control: HWND) -> String {
        if control.is_null() {
            return String::new();
        }
        let len = send(control, WM_GETTEXTLENGTH, 0, 0).unwrap_or(0).min(8192);
        let mut buffer = vec![0u16; len + 1];
        let copied = send(
            control,
            WM_GETTEXT,
            buffer.len(),
            buffer.as_mut_ptr() as LPARAM,
        )
        .unwrap_or(0)
        .min(len);
        String::from_utf16_lossy(&buffer[..copied])
    }

    fn set_text(control: HWND, text: &str) {
        let text = wide(text);
        send(control, WM_SETTEXT, 0, text.as_ptr() as LPARAM);
    }

    /// What a click on button `id` sends to its dialog.
    fn click(window: HWND, id: i32) {
        let button = item(window, id);
        // BN_CLICKED is 0: the high word stays empty.
        send(window, WM_COMMAND, id as u16 as usize, button as LPARAM);
    }

    /// The class of each of `window`'s controls, in order.
    fn classes_of(window: HWND) -> Vec<String> {
        unsafe extern "system" fn each(control: HWND, data: LPARAM) -> i32 {
            // SAFETY: `data` is the list below, for the call.
            let classes = unsafe { &mut *(data as *mut Vec<String>) };
            let mut name = [0u16; 64];
            // SAFETY: the buffer's length is given; no message is sent.
            let n = unsafe { GetClassNameW(control, name.as_mut_ptr(), name.len() as i32) };
            classes.push(String::from_utf16_lossy(&name[..n.max(0) as usize]));
            1
        }
        let mut classes: Vec<String> = Vec::new();
        // SAFETY: the callback gets the list for the duration of the call.
        unsafe { EnumChildWindows(window, Some(each), (&raw mut classes) as LPARAM) };
        classes
    }

    /// The control of `class` whose text is `text`.
    fn control_by_text(window: HWND, class: &str, text: &str) -> HWND {
        let (class, text) = (wide(class), wide(text));
        // SAFETY: NUL-terminated strings; a window that has gone gives null.
        unsafe { FindWindowExW(window, null_mut(), class.as_ptr(), text.as_ptr()) }
    }

    /// Switches high contrast on or off for the user, as the Settings app
    /// does, with the scheme Windows has as the default one. On a thread of
    /// its own, given a minute: Windows tells every window and waits.
    fn set_high_contrast(on: bool) -> bool {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut info = HIGHCONTRASTW {
                cbSize: size_of::<HIGHCONTRASTW>() as u32,
                ..Default::default()
            };
            // SAFETY: the structure is valid for reading and writing and its
            // size is given; the scheme name it gets points into memory
            // Windows keeps, and is handed back to Windows unchanged.
            let ok = unsafe {
                SystemParametersInfoW(SPI_GETHIGHCONTRAST, info.cbSize, (&raw mut info).cast(), 0);
                if on {
                    info.dwFlags |= HCF_HIGHCONTRASTON;
                } else {
                    info.dwFlags &= !HCF_HIGHCONTRASTON;
                }
                SystemParametersInfoW(
                    SPI_SETHIGHCONTRAST,
                    info.cbSize,
                    (&raw mut info).cast(),
                    SPIF_SENDCHANGE,
                ) != 0
            };
            let _ = send.send(ok);
        });
        receive
            .recv_timeout(Duration::from_secs(60))
            .unwrap_or(false)
    }

    /// What a click on a page's name in the list of pages does: the name
    /// is chosen, and the list tells its window.
    fn choose_page(window: HWND, list: HWND, index: usize) {
        send(list, LB_SETCURSEL, index, 0);
        // SAFETY: a query on a window handle.
        let id = unsafe { GetDlgCtrlID(list) } as u16 as usize;
        send(
            window,
            WM_COMMAND,
            id | ((LBN_SELCHANGE as usize) << 16),
            list as LPARAM,
        );
    }

    fn is_checked(control: HWND) -> bool {
        send(control, BM_GETCHECK, 0, 0) == Some(BST_CHECKED as usize)
    }

    /// Whether a path label shows `path` whole, or its start, "…" and the
    /// file's name (`text::shorten_path`), as a label too narrow for it
    /// should.
    fn shows_path(shown: &str, path: &Path) -> bool {
        let full = path.display().to_string();
        if shown == full {
            return true;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        match (shown.split_once('…'), name) {
            (Some((start, rest)), Some(name)) => {
                full.starts_with(start) && rest.ends_with(&name) && full.ends_with(rest)
            }
            _ => false,
        }
    }

    fn is_enabled(control: HWND) -> bool {
        // SAFETY: a query on a window handle.
        !control.is_null() && unsafe { IsWindowEnabled(control) } != 0
    }

    /// The settings window's control for `wanted`.
    fn settings_item(window: HWND, wanted: Item) -> HWND {
        match items().position(|item| item == wanted) {
            Some(index) => item(window, SETTINGS_FIRST_ITEM + index as i32),
            None => null_mut(),
        }
    }

    /// Where the program writes how it died, if it does.
    fn crash_note() -> PathBuf {
        std::env::temp_dir().join("tsubame-settings-crash.txt")
    }

    /// A command for `program` as the settings program is started: the few
    /// variables of `check/environment.rs`, and where to write a note of a
    /// crash.
    fn program_command(program: &Path) -> Command {
        let mut command = environment::command(program);
        command.env(environment::CRASH_NOTE, crash_note());
        command
    }

    /// The argument that makes the checker print the names of its
    /// environment's variables, one a line, and nothing else (no values):
    /// for `setup/environment`.
    const PRINT_ENVIRONMENT: &str = "--print-environment";

    /// Writes a made-up file for a window to read; its path.
    fn made_up_file(name: &str, text: &str) -> std::io::Result<PathBuf> {
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, text)?;
        Ok(path)
    }

    /// Whether the host has private mode on (`None`: it did not say).
    fn private_on(host: &dyn UserDataHost) -> Option<bool> {
        host.setting(PRIVATE).ok().map(|value| value == "on")
    }

    /// Chooses an entry of a drop-down list as a person would: the
    /// selection, then the notification its dialog acts on.
    fn select(window: HWND, combo: HWND, index: usize) {
        send(combo, CB_SETCURSEL, index, 0);
        // SAFETY: a lookup on a window handle.
        let id = unsafe { GetDlgCtrlID(combo) } as u16 as usize;
        send(
            window,
            WM_COMMAND,
            id | ((CBN_SELCHANGE as usize) << 16),
            combo as LPARAM,
        );
    }

    /// Presses and releases keys as the keyboard would, for the window in
    /// the foreground: `(key, down)`.
    fn press_keys(keys: &[(VIRTUAL_KEY, bool)]) {
        let inputs: Vec<INPUT> = keys
            .iter()
            .map(|&(key, down)| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: key,
                        wScan: 0,
                        dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            })
            .collect();
        // SAFETY: the array is valid for its length and element size.
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
    }

    /// What a click on a check box does: the box changes, then the dialog
    /// hears of it.
    fn toggle(window: HWND, control: HWND) {
        let state = if is_checked(control) {
            BST_UNCHECKED
        } else {
            BST_CHECKED
        };
        send(control, BM_SETCHECK, state as usize, 0);
        // SAFETY: a lookup on a window handle.
        let id = unsafe { GetDlgCtrlID(control) };
        send(window, WM_COMMAND, id as u16 as usize, control as LPARAM);
    }

    /// The rectangle a window shows on screen, without the invisible
    /// borders Windows adds for resizing.
    fn visible_rect(window: HWND) -> RECT {
        let mut rect = RECT::default();
        // SAFETY: the out-pointers are valid for their sizes.
        unsafe {
            if DwmGetWindowAttribute(
                window,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut rect).cast(),
                size_of::<RECT>() as u32,
            ) < 0
            {
                GetWindowRect(window, &mut rect);
            }
        }
        rect
    }

    /// Saves a picture of `window` as a 24-bit BMP. The window draws itself
    /// into it (`PrintWindow`), so it need not be in front.
    fn screenshot(window: HWND, path: &Path) -> Result<(i32, i32), String> {
        // SAFETY: plain GDI calls on objects created and released here; the
        // pixel buffer has the size the header announces.
        unsafe {
            let mut frame = RECT::default();
            GetWindowRect(window, &mut frame);
            let visible = visible_rect(window);
            let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
            if width <= 0 || height <= 0 {
                return Err("the window has no size".into());
            }
            let screen = GetDC(null_mut());
            let memory = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let previous = SelectObject(memory, bitmap);
            if PrintWindow(window, memory, PW_RENDERFULLCONTENT) == 0 {
                BitBlt(
                    memory, 0, 0, width, height, screen, frame.left, frame.top, SRCCOPY,
                );
            }
            SelectObject(memory, previous);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // Negative: the first row is the top one.
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 24,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let stride = ((width * 3 + 3) & !3) as usize;
            let mut pixels = vec![0u8; stride * height as usize];
            let lines = GetDIBits(
                memory,
                bitmap,
                0,
                height as u32,
                pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            );
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(null_mut(), screen);
            if lines == 0 {
                return Err("the picture could not be read".into());
            }
            // Only the part that is visible on screen.
            let left = (visible.left - frame.left).clamp(0, width);
            let top = (visible.top - frame.top).clamp(0, height);
            let right = (visible.right - frame.left).clamp(left, width);
            let bottom = (visible.bottom - frame.top).clamp(top, height);
            let (out_width, out_height) = (right - left, bottom - top);
            let out_stride = ((out_width * 3 + 3) & !3) as usize;
            let mut out = vec![0u8; out_stride * out_height as usize];
            // BMP rows go from the bottom up.
            for row in 0..out_height as usize {
                let from = (top as usize + row) * stride + left as usize * 3;
                let to = (out_height as usize - 1 - row) * out_stride;
                out[to..to + out_width as usize * 3]
                    .copy_from_slice(&pixels[from..from + out_width as usize * 3]);
            }
            let mut file = Vec::with_capacity(54 + out.len());
            file.extend_from_slice(b"BM");
            file.extend_from_slice(&(54 + out.len() as u32).to_le_bytes());
            file.extend_from_slice(&0u32.to_le_bytes());
            file.extend_from_slice(&54u32.to_le_bytes());
            file.extend_from_slice(&40u32.to_le_bytes());
            file.extend_from_slice(&out_width.to_le_bytes());
            file.extend_from_slice(&out_height.to_le_bytes());
            file.extend_from_slice(&1u16.to_le_bytes());
            file.extend_from_slice(&24u16.to_le_bytes());
            file.extend_from_slice(&[0u8; 24]);
            file.extend_from_slice(&out);
            std::fs::write(path, file).map_err(|error| error.to_string())?;
            Ok((out_width, out_height))
        }
    }

    // -- The welcome mark ---------------------------------------------------

    const WELCOME_KEY: &str = "Software\\tsubame";
    const WELCOME_VALUE: &str = "WelcomeShown";

    fn welcome_shown() -> bool {
        let (key, name) = (wide(WELCOME_KEY), wide(WELCOME_VALUE));
        let mut value = 0u32;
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

    fn forget_welcome() {
        let (key, name) = (wide(WELCOME_KEY), wide(WELCOME_VALUE));
        // SAFETY: NUL-terminated strings.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
    }

    // -- Integrity ------------------------------------------------------------

    /// The integrity level of this process: 0x2000 medium, 0x3000 high.
    fn integrity_level() -> Option<u32> {
        let mut buffer = [0usize; 16];
        // SAFETY: the buffer is writable for the size passed and aligned for
        // the structure; the SID read is the one the system wrote into it.
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut used = 0;
            let read = GetTokenInformation(
                token,
                TokenIntegrityLevel,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer) as u32,
                &mut used,
            );
            CloseHandle(token);
            if read == 0 {
                return None;
            }
            let label = &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
            let count = *GetSidSubAuthorityCount(label.Label.Sid);
            (count > 0).then(|| *GetSidSubAuthority(label.Label.Sid, u32::from(count) - 1))
        }
    }

    /// Starts this program again with `arguments` at medium integrity,
    /// writing to the same output, and returns its exit code. The probe of
    /// the text service does the same (crates/tsubame-tsf/src/bin/probe.rs).
    fn run_at_medium_integrity(arguments: &[String]) -> i32 {
        let Ok(exe) = std::env::current_exe() else {
            return 2;
        };
        let mut command = format!("\"{}\" --integrity is-medium", exe.display());
        for argument in arguments {
            // Paths may contain spaces; nothing here contains a quote.
            command.push_str(&format!(" \"{argument}\""));
        }
        let mut command = wide(&command);
        // SAFETY: every pointer passed points to a live local of the right
        // type; handles are checked before use and closed once; the SID is
        // freed after its last use.
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
                &mut token,
            ) == 0
            {
                println!("check: FAILED  could not open the process token");
                return 1;
            }
            let mut copy: HANDLE = null_mut();
            let duplicated = DuplicateTokenEx(
                token,
                0,
                null(),
                SecurityImpersonation,
                TokenPrimary,
                &mut copy,
            );
            CloseHandle(token);
            if duplicated == 0 {
                println!("check: FAILED  could not duplicate the process token");
                return 1;
            }
            let mut sid: PSID = null_mut();
            if ConvertStringSidToSidW(wide("S-1-16-8192").as_ptr(), &mut sid) == 0 {
                CloseHandle(copy);
                return 1;
            }
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES {
                    Sid: sid,
                    // SE_GROUP_INTEGRITY
                    Attributes: 0x20,
                },
            };
            let lowered = SetTokenInformation(
                copy,
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(sid),
            );
            LocalFree(sid);
            if lowered == 0 {
                println!("check: FAILED  could not lower the integrity level of the token");
                CloseHandle(copy);
                return 1;
            }
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut info = PROCESS_INFORMATION::default();
            let created = CreateProcessAsUserW(
                copy,
                null(),
                command.as_mut_ptr(),
                null(),
                null(),
                1,
                0,
                null(),
                null(),
                &startup,
                &mut info,
            );
            CloseHandle(copy);
            if created == 0 {
                println!(
                    "check: FAILED  could not start again at medium integrity: {}",
                    std::io::Error::last_os_error()
                );
                return 1;
            }
            println!("check: running again at medium integrity, as an ordinary program would");
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 1u32;
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hThread);
            CloseHandle(info.hProcess);
            code as i32
        }
    }

    // -- The display scale ----------------------------------------------------

    #[repr(C)]
    struct ScaleGet {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        min: i32,
        current: i32,
        max: i32,
    }

    #[repr(C)]
    struct ScaleSet {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        scale: i32,
    }

    /// The source of the first active display: adapter and source number.
    fn display_source() -> Option<(LUID, u32)> {
        let (mut paths, mut modes) = (0u32, 0u32);
        // SAFETY: the arrays have the sizes the first call returned.
        unsafe {
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) != 0 {
                return None;
            }
            let mut path_info = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
            let mut mode_info = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut paths,
                path_info.as_mut_ptr(),
                &mut modes,
                mode_info.as_mut_ptr(),
                null_mut(),
            ) != 0
            {
                return None;
            }
            path_info
                .first()
                .map(|path| (path.sourceInfo.adapterId, path.sourceInfo.id))
        }
    }

    /// The scales the display allows, as indexes into `SCALES`: the
    /// recommended one, the current one, the largest. Not documented by
    /// Microsoft; this is how the Settings app's own requests are known to
    /// be laid out (packet type -3), and it is checked against what the
    /// windows report.
    fn scale_range() -> Option<(LUID, u32, usize, usize, usize)> {
        let (adapter, source) = display_source()?;
        let mut packet = ScaleGet {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: -3,
                size: size_of::<ScaleGet>() as u32,
                adapterId: adapter,
                id: source,
            },
            min: 0,
            current: 0,
            max: 0,
        };
        // SAFETY: the packet starts with its header and has the size it
        // says.
        if unsafe { DisplayConfigGetDeviceInfo(&mut packet.header) } != 0 {
            return None;
        }
        let recommended = packet.min.unsigned_abs() as usize;
        let at = |relative: i32| recommended.checked_add_signed(relative as isize);
        Some((
            adapter,
            source,
            recommended,
            at(packet.current)?,
            at(packet.max)?.min(SCALES.len() - 1),
        ))
    }

    /// Sets the display scale to `percent`. Returns whether the display
    /// accepted it.
    fn set_scale(percent: u32) -> bool {
        let Some((adapter, source, recommended, _, max)) = scale_range() else {
            return false;
        };
        let Some(index) = SCALES.iter().position(|&scale| scale == percent) else {
            return false;
        };
        if index > max {
            return false;
        }
        let packet = ScaleSet {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: -4,
                size: size_of::<ScaleSet>() as u32,
                adapterId: adapter,
                id: source,
            },
            scale: index as i32 - recommended as i32,
        };
        // SAFETY: as in `scale_range`.
        unsafe { DisplayConfigSetDeviceInfo(&packet.header) == 0 }
    }

    fn current_scale() -> Option<u32> {
        scale_range().map(|(_, _, _, current, _)| SCALES[current])
    }

    fn largest_scale() -> Option<u32> {
        scale_range().map(|(_, _, _, _, max)| SCALES[max])
    }

    /// The current display mode, and the largest one the display offers.
    fn display_modes() -> Option<(DEVMODEW, DEVMODEW)> {
        let empty = || DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let mut current = empty();
        // SAFETY: the structures are initialized with their size.
        unsafe {
            if EnumDisplaySettingsW(null(), ENUM_CURRENT_SETTINGS, &mut current) == 0 {
                return None;
            }
            let mut largest = current;
            let mut index = 0;
            loop {
                let mut mode = empty();
                if EnumDisplaySettingsW(null(), index, &mut mode) == 0 {
                    break;
                }
                let area =
                    |mode: &DEVMODEW| u64::from(mode.dmPelsWidth) * u64::from(mode.dmPelsHeight);
                if mode.dmBitsPerPel == current.dmBitsPerPel && area(&mode) > area(&largest) {
                    largest = mode;
                }
                index += 1;
            }
            Some((current, largest))
        }
    }

    /// Puts the display back as it was when dropped.
    struct DisplayRestore {
        scale: Option<u32>,
        mode_changed: bool,
    }

    impl Drop for DisplayRestore {
        fn drop(&mut self) {
            if let Some(scale) = self.scale {
                let back = set_scale(scale);
                println!("check: note    display/restore: the scale is {scale}% again: {back}");
            }
            if self.mode_changed {
                // SAFETY: null asks for the mode stored in the registry,
                // which this program never changed.
                let result =
                    unsafe { ChangeDisplaySettingsExW(null(), null(), null_mut(), 0, null()) };
                println!(
                    "check: note    display/restore: the display mode is the stored one again: {}",
                    result == 0
                );
            }
        }
    }

    // -- The checks -------------------------------------------------------------

    /// A pass over windows in a look, at a scale (`Check::at_scale`).
    type Pictures<'a> = dyn Fn(&mut Check, Option<&'static str>, Option<u32>) + 'a;

    struct Opened {
        child: Child,
        window: HWND,
    }

    impl std::fmt::Debug for Opened {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Opened").finish_non_exhaustive()
        }
    }

    #[derive(Debug)]
    struct Check {
        program: PathBuf,
        out: PathBuf,
        failures: Vec<String>,
        /// Appended to the names of screenshots (`-200` at 200%).
        suffix: String,
    }

    impl Check {
        /// Checks that the table window's label shows `file` whole or
        /// shortened in the middle, never cut at its end.
        fn path_label(&mut self, name: &str, window: HWND, file: &Path) {
            let shown = text_of(item(window, TABLE_FILE));
            self.check(
                &format!("{name}/path"),
                shows_path(&shown, file),
                format!("the file's label shows {shown:?}"),
            );
        }

        /// The environment the settings program gets (`check/environment.rs`):
        /// this program, started the same way, prints the names of its
        /// variables, and each must be one the settings program is meant to
        /// get. A note names the variables of this checker's environment
        /// (the workflow step's) that are left out, without their values.
        fn environment(&mut self) {
            let printed = std::env::current_exe().and_then(|exe| {
                program_command(&exe)
                    .arg(PRINT_ENVIRONMENT)
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
            });
            match printed {
                Ok(output) if output.status.success() => {
                    let text = String::from_utf8_lossy(&output.stdout);
                    let mut got: Vec<&str> = text.lines().collect();
                    got.sort_unstable_by_key(|name| name.to_ascii_lowercase());
                    let unexpected: Vec<&str> = got
                        .iter()
                        .copied()
                        .filter(|name| !environment::expected(name))
                        .collect();
                    self.check(
                        "setup/environment",
                        unexpected.is_empty(),
                        format!(
                            "the settings program gets {} variable(s): {}{}",
                            got.len(),
                            got.join(" "),
                            if unexpected.is_empty() {
                                String::new()
                            } else {
                                format!("; not meant for it: {}", unexpected.join(" "))
                            }
                        ),
                    );
                }
                Ok(output) => self.check(
                    "setup/environment",
                    false,
                    format!(
                        "this program, asked for its variables, ended with {}",
                        output.status
                    ),
                ),
                Err(error) => self.check(
                    "setup/environment",
                    false,
                    format!("could not start this program to ask for its variables: {error}"),
                ),
            }
            let mut own: Vec<String> = std::env::vars_os()
                .map(|(name, _)| name.to_string_lossy().into_owned())
                .collect();
            let all = own.len();
            own.retain(|name| !environment::expected(name));
            own.sort_unstable_by_key(|name| name.to_ascii_lowercase());
            self.note(
                "setup/environment-left-out",
                format!(
                    "{} of this checker's {all} variables are not passed on: {}",
                    own.len(),
                    own.join(" ")
                ),
            );
        }

        fn check(&mut self, name: &str, ok: bool, detail: impl AsRef<str>) {
            if ok {
                println!("check: ok      {name}: {}", detail.as_ref());
            } else {
                println!("check: FAILED  {name}: {}", detail.as_ref());
                self.failures.push(name.to_string());
            }
        }

        fn note(&self, name: &str, detail: impl AsRef<str>) {
            println!("check: note    {name}: {}", detail.as_ref());
        }

        fn start(&self, args: &[&str], stdin: Option<&str>) -> std::io::Result<Child> {
            let _ = std::fs::remove_file(crash_note());
            let mut command = program_command(&self.program);
            command
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            command.stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            });
            let mut child = command.spawn()?;
            if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
                pipe.write_all(text.as_bytes())?;
            }
            Ok(child)
        }

        /// Starts the program with `args` and waits for its window.
        fn open(
            &mut self,
            name: &str,
            args: &[&str],
            stdin: Option<&str>,
            title: &str,
        ) -> Option<Opened> {
            let started = Instant::now();
            let mut child = match self.start(args, stdin) {
                Ok(child) => child,
                Err(error) => {
                    self.check(
                        &format!("{name}/open"),
                        false,
                        format!("could not start: {error}"),
                    );
                    return None;
                }
            };
            let pid = child.id();
            let mut window = None;
            // Every 10 ms, so that the time reported is right to about 10 ms.
            let shown = wait_every(Duration::from_millis(10), Duration::from_secs(30), || {
                window = window_of(pid, title);
                window.is_some()
            });
            let exited = child.try_wait().ok().flatten();
            let detail = if shown {
                format!(
                    "`{}` showed its window in {} ms",
                    args.join(" "),
                    started.elapsed().as_millis()
                )
            } else {
                format!(
                    "`{}` showed no window in {} ms; {}",
                    args.join(" "),
                    started.elapsed().as_millis(),
                    match exited {
                        Some(status) => format!("it ended ({status})"),
                        None => "it is still running".to_string(),
                    }
                )
            };
            self.check(&format!("{name}/open"), shown, detail);
            if !shown {
                let _ = child.kill();
                return None;
            }
            let window = window?;
            // Let it finish drawing.
            sleep(Duration::from_millis(500));
            Some(Opened { child, window })
        }

        fn shoot(&mut self, opened: &Opened, picture: &str) {
            self.shoot_window(opened.window, picture);
        }

        fn shoot_window(&mut self, window: HWND, picture: &str) {
            let path = self
                .out
                .join(format!("settings-{picture}{}.bmp", self.suffix));
            // SAFETY: a query on a window handle.
            let dpi = unsafe { GetDpiForWindow(window) };
            match screenshot(window, &path) {
                Ok((width, height)) => self.note(
                    &format!("{picture}/screenshot"),
                    format!(
                        "{} ({width}x{height} pixels, the window reports {dpi} dpi = {}%)",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        dpi * 100 / 96
                    ),
                ),
                Err(error) => self.check(&format!("{picture}/screenshot"), false, error),
            }
        }

        /// Asks UI Automation what the window's controls are and what they
        /// are called, as a screen reader does, and checks that every
        /// control a user can reach or operate has a name, and that no
        /// field is named only by what is in it (a field takes its name
        /// from the label in front of it).
        fn names(&mut self, opened: &Opened, name: &str) {
            self.names_of(opened.window, name);
        }

        fn names_of(&mut self, window: HWND, name: &str) {
            let check = format!("{name}{}/accessible-names", self.suffix);
            let controls = match crate::uia::controls(window) {
                Ok(controls) => controls,
                Err(error) => {
                    self.check(&check, false, format!("UI Automation: {error}"));
                    return;
                }
            };
            let path = self
                .out
                .join(format!("settings-{name}{}-uia.txt", self.suffix));
            // Type, automation id, class, keyboard-focusable, enabled, name.
            let mut report = String::new();
            let mut operable = 0;
            let mut problems = Vec::new();
            for control in &controls {
                let _ = writeln!(
                    report,
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    control.kind,
                    control.automation_id,
                    control.class,
                    control.focusable,
                    control.enabled,
                    control.name.replace(['\r', '\n', '\t'], " ")
                );
                let field = matches!(
                    control.kind.as_str(),
                    "Edit" | "ComboBox" | "List" | "DataGrid" | "Table" | "Tree" | "Slider"
                );
                let operated = field
                    || matches!(
                        control.kind.as_str(),
                        "Button" | "CheckBox" | "RadioButton" | "SplitButton" | "Hyperlink"
                    );
                // Parts of the window frame (the title bar) have no window
                // of their own and are not this program's controls.
                if control.window == 0 || !(control.focusable || operated) {
                    continue;
                }
                operable += 1;
                let which = format!("{} {}", control.kind, control.automation_id);
                if control.name.trim().is_empty() {
                    problems.push(format!("{which} has no name"));
                } else if field && control.window != 0 {
                    let own = text_of(control.window as HWND);
                    if !own.is_empty() && own.trim() == control.name.trim() {
                        problems.push(format!("{which} is named by its own contents"));
                    }
                }
            }
            let _ = std::fs::write(&path, &report);
            self.check(
                &check,
                operable > 0 && problems.is_empty(),
                format!(
                    "{} control(s) seen by UI Automation, {operable} of them operable; {} ({})",
                    controls.len(),
                    if problems.is_empty() {
                        "each of those has a name of its own".to_string()
                    } else {
                        problems.join(", ")
                    },
                    path.file_name().unwrap_or_default().to_string_lossy()
                ),
            );
        }

        /// Closes the window as its close box would and waits for the
        /// program to end.
        fn close(&mut self, mut opened: Opened, name: &str) {
            // SAFETY: a posted message; a window that has gone ignores it.
            unsafe { PostMessageW(opened.window, WM_CLOSE, 0, 0) };
            let mut status = None;
            let ended = wait_for(Duration::from_secs(10), || {
                status = opened.child.try_wait().ok().flatten();
                status.is_some()
            });
            self.check(
                &format!("{name}/close"),
                ended && status.is_some_and(|s| s.success()),
                format!("the program ended when the window was closed: {ended} ({status:?})"),
            );
            if !ended {
                let _ = opened.child.kill();
            }
            self.crash_note(name);
        }

        /// What the program wrote about an exception or a panic, if it
        /// did (see `src/win/crash.rs`).
        fn crash_note(&self, name: &str) {
            let note = crash_note();
            if let Ok(text) = std::fs::read_to_string(&note) {
                for line in text.lines().take(200) {
                    self.note(&format!("{name}/crash"), line);
                }
                let _ = std::fs::remove_file(&note);
            }
        }

        /// The user's engine host, through the settings model's interface
        /// (the client's own methods of the same names answer differently).
        fn host(&self) -> Option<Box<dyn UserDataHost>> {
            let mut client = None;
            wait_for(Duration::from_secs(20), || {
                client = connect(&Endpoint::new()).ok();
                client.is_some()
            });
            client.map(|client: Client| Box::new(client) as Box<dyn UserDataHost>)
        }

        // -- The windows ------------------------------------------------------

        fn welcome(&mut self) {
            let host = self.host();
            let status = host.as_ref().and_then(|host| host.status().ok());
            // The text service starts the host and the welcome at about the
            // same time; here the host may or may not be running already.
            self.note(
                "welcome/host",
                format!(
                    "before the welcome starts, an engine host answers for this user: {}",
                    status.is_some()
                ),
            );
            let empty = host
                .and_then(|host| host.entries().ok())
                .is_none_or(|entries| entries.is_empty());
            if !empty {
                self.note(
                    "welcome",
                    "the user dictionary is not empty: the welcome is not offered then",
                );
            }
            // The text service starts a welcome by itself the first time it
            // is used while the mark is not set, and such a welcome waits
            // until someone answers it. One open now would keep this one
            // from showing: say where it came from, and close it.
            for (window, pid) in windows_titled(t(T::FirstRunTitle)) {
                self.note(
                    "welcome/already-open",
                    format!("a welcome was open before this check: {}", lineage(pid)),
                );
                // SAFETY: a posted message; a window that has gone ignores it.
                unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
                wait_for(Duration::from_secs(10), || !welcome_lock_held());
            }
            let held = welcome_lock_held();
            forget_welcome();
            let Some(opened) = self.open("welcome", &["first-run"], None, t(T::FirstRunTitle))
            else {
                // Why not, as far as can be seen from here: it marks the
                // welcome as shown only after it has the lock and has
                // found the mark unset.
                self.note(
                    "welcome/why-not",
                    format!(
                        "before the start, another process held the single-welcome lock: \
                         {held}; the host reported {status:?} (None: no host was running, \
                         the welcome starts one); afterwards the mark is set: {}",
                        welcome_shown()
                    ),
                );
                return;
            };
            // SAFETY: a query.
            let foreground = unsafe { GetForegroundWindow() };
            self.check(
                "welcome/no-focus",
                foreground != opened.window,
                format!(
                    "the welcome did not take the focus (it waits in the taskbar): {}",
                    foreground != opened.window
                ),
            );
            self.check(
                "welcome/marked",
                welcome_shown(),
                format!("the mark that it was shown is set: {}", welcome_shown()),
            );
            self.shoot(&opened, "welcome");
            self.names(&opened, "welcome");
            self.close(opened, "welcome");

            // A second start shows nothing and ends.
            match self.start(&["first-run"], None) {
                Ok(mut child) => {
                    let mut status = None;
                    let ended = wait_for(Duration::from_secs(15), || {
                        status = child.try_wait().ok().flatten();
                        status.is_some()
                    });
                    let shown = window_of(child.id(), t(T::FirstRunTitle)).is_some();
                    self.check(
                        "welcome/once",
                        ended && !shown,
                        format!(
                            "started again, it ended without a window: {}",
                            ended && !shown
                        ),
                    );
                    if !ended {
                        let _ = child.kill();
                    }
                }
                Err(error) => self.check("welcome/once", false, error.to_string()),
            }
        }

        /// The one settings window. Another process that holds the mutex
        /// name the program uses and shows a window of the same title must
        /// not keep the program from opening, nor have its window brought
        /// forward instead. A second start of the program itself brings the
        /// first one's window forward and opens none.
        fn single(&mut self) {
            let title = t(T::SettingsTitle);
            let name = wide("Local\\tsubame-settings-main");
            let class = wide("#32770");
            let text = wide(title);
            // SAFETY: a named mutex and a window of the system's dialog
            // class, made by this thread and closed and destroyed below.
            let (mutex, impostor) = unsafe {
                let mutex = CreateMutexW(null(), 0, name.as_ptr());
                let window = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    text.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    40,
                    40,
                    320,
                    200,
                    null_mut(),
                    null_mut(),
                    GetModuleHandleW(null()),
                    null(),
                );
                (mutex, window)
            };
            if mutex.is_null() || impostor.is_null() {
                self.check(
                    "single/impostor",
                    false,
                    "the impostor's name or window could not be made",
                );
            } else if let Some(opened) = self.open("single/impostor", &[], None, title) {
                match self.start(&[], None) {
                    Ok(mut second) => {
                        let mut status = None;
                        let ended = wait_for(Duration::from_secs(10), || {
                            status = second.try_wait().ok().flatten();
                            status.is_some()
                        });
                        let own = windows_titled(title)
                            .iter()
                            .filter(|(_, pid)| *pid == second.id())
                            .count();
                        self.check(
                            "single/again",
                            ended && own == 0,
                            format!(
                                "a second start ended ({status:?}) with {own} window(s) of its own"
                            ),
                        );
                        if !ended {
                            let _ = second.kill();
                        }
                    }
                    Err(error) => self.check("single/again", false, error.to_string()),
                }
                self.close(opened, "single");
            }
            // SAFETY: made above by this thread (null ones are skipped).
            unsafe {
                if !impostor.is_null() {
                    DestroyWindow(impostor);
                }
                if !mutex.is_null() {
                    CloseHandle(mutex);
                }
            }
        }

        fn settings(&mut self) {
            let Some(opened) = self.open("settings", &[], None, t(T::SettingsTitle)) else {
                return;
            };
            let window = opened.window;
            let neural = text_of(item(window, SETTINGS_NEURAL_STATE));
            self.check(
                "settings/neural",
                !neural.trim().is_empty(),
                format!(
                    "the state of the neural lane is shown: {}",
                    neural.replace(['\r', '\n'], " ")
                ),
            );
            let host = self.host();
            let learning = control_by_text(window, "Button", t(T::LearningToggle));
            let status = host.as_ref().and_then(|host| host.status().ok());
            self.check(
                "settings/learning",
                !learning.is_null()
                    && status
                        .as_ref()
                        .is_some_and(|status| status.learning == is_checked(learning)),
                format!(
                    "the learning box shows what the host says: {:?} / {:?}",
                    (!learning.is_null()).then(|| is_checked(learning)),
                    status.as_ref().map(|status| status.learning)
                ),
            );
            let private = control_by_text(window, "Button", t(T::PrivateModeToggle));
            if private.is_null() || host.is_none() {
                self.check(
                    "settings/private-mode",
                    false,
                    "no private mode box, or no host",
                );
            } else if let Some(host) = &host {
                let before = private_on(&**host);
                toggle(window, private);
                let on = private_on(&**host);
                self.shoot(&opened, "settings-private");
                toggle(window, private);
                let off = private_on(&**host);
                self.check(
                    "settings/private-mode",
                    before == Some(false) && on == Some(true) && off == Some(false),
                    format!(
                        "the box switches private mode in the host: before {before:?}, after one click \
                         {on:?}, after two {off:?}"
                    ),
                );
            }
            // Live conversion's switch, on a page not shown yet: the box
            // is clicked as on the private mode one, and put back.
            let live = control_by_text(window, "Button", t(T::LiveToggle));
            match &host {
                Some(host) if !live.is_null() => {
                    let on = || host.setting(LIVE).ok().map(|value| value == "on");
                    let before = on();
                    let shown = is_checked(live);
                    toggle(window, live);
                    let switched = on();
                    toggle(window, live);
                    let back = on();
                    self.check(
                        "settings/live",
                        before == Some(shown) && switched == before.map(|on| !on) && back == before,
                        format!(
                            "the box shows the host's live conversion ({shown} / {before:?}) and \
                             switches it: {switched:?} after one click, {back:?} after two"
                        ),
                    );
                }
                _ => self.check("settings/live", false, "no live conversion box, or no host"),
            }
            if let Some(host) = &host {
                self.choice(window, &**host, Choice::KeyPreset, "settings/key-preset");
                self.choice(
                    window,
                    &**host,
                    Choice::InputMethod,
                    "settings/input-method",
                );
                self.suggestions(window, &**host);
            } else {
                self.check("settings/choices", false, "no host");
            }
            self.pages(&opened, "settings", true);
            self.close(opened, "settings");

            if let Some(opened) = self.open(
                "settings-dark",
                &["--theme", "dark"],
                None,
                t(T::SettingsTitle),
            ) {
                self.pages(&opened, "settings-dark", false);
                self.close(opened, "settings-dark");
            }
        }

        /// A list of the settings window: it shows the host's value; choosing
        /// another sets the host's, and choosing the first again puts it
        /// back.
        fn choice(&mut self, window: HWND, host: &dyn UserDataHost, choice: Choice, name: &str) {
            let combo = settings_item(window, Item::Choice(choice));
            if combo.is_null() {
                self.check(name, false, "no list");
                return;
            }
            let values = choice.values();
            let count = send(combo, CB_GETCOUNT, 0, 0);
            let before = host.setting(choice.name()).ok();
            let shown = send(combo, CB_GETCURSEL, 0, 0)
                .and_then(|index| values.get(index))
                .copied();
            let other = values
                .iter()
                .position(|value| Some(*value) != before.as_deref())
                .unwrap_or(0);
            select(window, combo, other);
            let chosen = host.setting(choice.name()).ok();
            if let Some(index) = before
                .as_deref()
                .and_then(|before| values.iter().position(|value| *value == before))
            {
                select(window, combo, index);
            }
            let restored = host.setting(choice.name()).ok();
            self.check(
                name,
                count == Some(values.len())
                    && shown.is_some()
                    && shown == before.as_deref()
                    && chosen.as_deref() == Some(values[other])
                    && restored == before,
                format!(
                    "the list has {count:?} values and shows the host's ({shown:?} / {before:?}); \
                     choosing {:?} set the host's to {chosen:?}, and choosing the first again \
                     to {restored:?}",
                    values[other]
                ),
            );
        }

        /// The suggestion page: its switch switches the host's, and the
        /// choices of what is suggested are offered only while it is on;
        /// the size of the input history is the host's.
        fn suggestions(&mut self, window: HWND, host: &dyn UserDataHost) {
            self.choice(window, host, Choice::SuggestCount, "settings/suggest-count");
            let switch = settings_item(window, Item::Toggle(Toggle::Suggest));
            let count = settings_item(window, Item::Choice(Choice::SuggestCount));
            let sources = settings_item(window, Item::Toggle(Toggle::SuggestHistory));
            let on = || host.setting(tsubame_ipc::settings::SUGGEST_SHOW).ok();
            let offered = || (is_enabled(count), is_enabled(sources));
            let before = on();
            let was_on = before.as_deref() == Some("on");
            let shown = is_checked(switch);
            toggle(window, switch);
            let switched = on();
            let first = offered();
            toggle(window, switch);
            let back = on();
            let second = offered();
            // What is offered while the switch is on, and while it is off.
            let (when_on, when_off) = if was_on {
                (second, first)
            } else {
                (first, second)
            };
            self.check(
                "settings/suggest",
                !switch.is_null()
                    && shown == was_on
                    && switched.as_deref() == Some(if was_on { "off" } else { "on" })
                    && back == before
                    && when_on == (true, true)
                    && when_off == (false, false),
                format!(
                    "the box shows the host's ({shown} / {before:?}) and switches it: \
                     {switched:?} after one click, {back:?} after two; the number and the \
                     sources are offered (number, sources) while it is on: {when_on:?}, off: \
                     {when_off:?}"
                ),
            );
            let history = host.history().ok();
            let label = text_of(settings_item(window, Item::Count(Count::History)));
            self.check(
                "settings/history",
                history.is_some() && label == text::count(LANG, Count::History, history),
                format!("the line says {label:?}; the host counts {history:?} entries"),
            );
        }

        /// The window of the romaji table and of the user's key table, each
        /// with a made-up file read at once: what it says of the file is
        /// what the model says, and using the file gives the host its text.
        /// What the host had before is put back.
        fn tables(&mut self) {
            let Some(host) = self.host() else {
                self.check("tables", false, "no host");
                return;
            };

            let before = host.setting(ROMAJI_TABLE).unwrap_or_default();
            match made_up_file("tsubame-check-romantable.txt", ROMAJI_FILE) {
                Ok(file) => {
                    let path = file.to_string_lossy().into_owned();
                    if let Some(opened) =
                        self.open("romaji", &["romaji", &path], None, t(T::RomajiTitle))
                    {
                        let window = opened.window;
                        let text = table::read(&file, Table::Romaji).unwrap_or_default();
                        let expected =
                            text::table_report(LANG, Preview::romaji(text.clone()).report())
                                .join("\r\n");
                        let report = text_of(item(window, TABLE_REPORT));
                        self.check(
                            "romaji/report",
                            !text.is_empty() && report == expected,
                            format!(
                                "the window describes the file as the model does: {}",
                                report.replace(['\r', '\n'], " ")
                            ),
                        );
                        self.shoot(&opened, "romaji");
                        self.names(&opened, "romaji");
                        self.path_label("romaji", window, &file);
                        click(window, TABLE_APPLY);
                        let used = host.setting(ROMAJI_TABLE).ok();
                        let in_use = text_of(item(window, TABLE_IN_USE));
                        let expected_in_use =
                            text::table_in_use(LANG, &InUse::OwnRomaji { rules: 3 });
                        self.check(
                            "romaji/use",
                            used.as_deref() == Some(text.as_str())
                                && in_use == expected_in_use
                                && !is_enabled(item(window, TABLE_APPLY)),
                            format!(
                                "the host has the file's table: {}; the window says {in_use:?}",
                                used.as_deref() == Some(text.as_str())
                            ),
                        );
                        self.shoot(&opened, "romaji-used");
                        self.close(opened, "romaji");
                    }
                    let _ = std::fs::remove_file(&file);
                }
                Err(error) => self.check("romaji/file", false, error.to_string()),
            }
            match made_up_file("tsubame-check-hanging.txt", ROMAJI_HANGING) {
                Ok(file) => {
                    let path = file.to_string_lossy().into_owned();
                    if let Some(opened) =
                        self.open("romaji", &["romaji", &path], None, t(T::RomajiTitle))
                    {
                        let report = text_of(item(opened.window, TABLE_REPORT));
                        let expected = text::table_report(
                            LANG,
                            Preview::romaji(ROMAJI_HANGING.to_string()).report(),
                        )
                        .join("\r\n");
                        self.check(
                            "romaji/refused",
                            report == expected && !is_enabled(item(opened.window, TABLE_APPLY)),
                            format!(
                                "a table that could hang a key is not offered for use: {}",
                                report.replace(['\r', '\n'], " ")
                            ),
                        );
                        self.path_label("romaji-refused", opened.window, &file);
                        self.shoot(&opened, "romaji-refused");
                        self.close(opened, "romaji");
                    }
                    let _ = std::fs::remove_file(&file);
                }
                Err(error) => self.check("romaji/file", false, error.to_string()),
            }
            let _ = host.set_setting(ROMAJI_TABLE, &before);

            let preset = host.setting(KEYS_PRESET).unwrap_or_default();
            let before = host.setting(KEYS_TABLE).unwrap_or_default();
            match made_up_file("tsubame-check-keymap.txt", KEYMAP_FILE) {
                Ok(file) => {
                    let path = file.to_string_lossy().into_owned();
                    if let Some(opened) =
                        self.open("keys", &["keys", &path], None, t(T::KeyTableTitle))
                    {
                        let window = opened.window;
                        let over = Preset::parse(&preset).unwrap_or_default();
                        let describe = |alone| {
                            text::table_report(
                                LANG,
                                Preview::keys(KEYMAP_FILE.to_string(), over, alone).report(),
                            )
                            .join("\r\n")
                        };
                        let report = text_of(item(window, TABLE_REPORT));
                        self.check(
                            "keys/report",
                            report == describe(false),
                            format!(
                                "the window describes the file over the preset {preset:?} as the \
                                 model does: {}",
                                report.replace(['\r', '\n'], " ")
                            ),
                        );
                        self.shoot(&opened, "keys");
                        self.names(&opened, "keys");
                        self.path_label("keys", window, &file);
                        toggle(window, item(window, TABLE_ALONE));
                        let alone = text_of(item(window, TABLE_REPORT));
                        click(window, TABLE_APPLY);
                        let used = host.setting(KEYS_TABLE).ok();
                        let preset_now = host.setting(KEYS_PRESET).ok();
                        self.check(
                            "keys/use",
                            alone == describe(true)
                                && used.as_deref() == Some(KEYMAP_FILE)
                                && preset_now.as_deref() == Some("none"),
                            format!(
                                "used alone, the file is described again ({}) and given to the \
                                 host: {}; the preset is now {preset_now:?}",
                                alone == describe(true),
                                used.as_deref() == Some(KEYMAP_FILE)
                            ),
                        );
                        self.shoot(&opened, "keys-used");
                        self.close(opened, "keys");
                    }
                    let _ = std::fs::remove_file(&file);
                }
                Err(error) => self.check("keys/file", false, error.to_string()),
            }
            let _ = host.set_setting(KEYS_TABLE, &before);
            let _ = host.set_setting(KEYS_PRESET, &preset);
        }

        /// Chooses each page of the settings window in turn, as a click on
        /// its name in the list of pages would; checks that its groups, and
        /// only those, are shown; photographs it and, with `names`, asks UI
        /// Automation about its controls.
        fn pages(&mut self, opened: &Opened, name: &str, names: bool) {
            let class = wide("ListBox");
            // SAFETY: a lookup among the window's children.
            let list = unsafe { FindWindowExW(opened.window, null_mut(), class.as_ptr(), null()) };
            let count = if list.is_null() {
                None
            } else {
                send(list, LB_GETCOUNT, 0, 0)
            };
            self.check(
                &format!("{name}{}/pages", self.suffix),
                count == Some(PAGES.len()),
                format!(
                    "{count:?} names in the list of pages for {} pages",
                    PAGES.len()
                ),
            );
            for (index, page) in PAGES.iter().enumerate() {
                if !list.is_null() {
                    choose_page(opened.window, list, index);
                    sleep(Duration::from_millis(300));
                }
                let right = PAGES.iter().enumerate().all(|(other, page)| {
                    page.groups.iter().all(|group| {
                        let control = control_by_text(opened.window, "Static", t(group.title));
                        // SAFETY: a query on a window handle.
                        !control.is_null()
                            && (unsafe { IsWindowVisible(control) } != 0) == (other == index)
                    })
                });
                let picture = format!("{name}-{}", index + 1);
                self.check(
                    &format!("{name}{}/page-{}", self.suffix, index + 1),
                    right,
                    format!(
                        "the page {} shows its groups and hides the others': {right}",
                        t(page.title)
                    ),
                );
                self.shoot(opened, &picture);
                if names {
                    self.names(opened, &picture);
                }
            }
            if names && !list.is_null() {
                self.next_page_key(opened, list, name);
            }
        }

        /// Ctrl+Tab, pressed as a person would, chooses the next page. Keys
        /// go to the window in the foreground, so this is tried only if
        /// the settings window is there (or can be brought there).
        fn next_page_key(&mut self, opened: &Opened, list: HWND, name: &str) {
            let check = format!("{name}{}/ctrl-tab", self.suffix);
            // SAFETY: plain window calls; Windows may refuse the first.
            let front = unsafe {
                SetForegroundWindow(opened.window);
                sleep(Duration::from_millis(300));
                GetForegroundWindow() == opened.window
            };
            if !front {
                self.note(
                    &check,
                    "skipped: the window is not in the foreground, so keys pressed now would \
                     go to another window",
                );
                return;
            }
            let before = send(list, LB_GETCURSEL, 0, 0);
            press_keys(&[
                (VK_CONTROL, true),
                (VK_TAB, true),
                (VK_TAB, false),
                (VK_CONTROL, false),
            ]);
            sleep(Duration::from_millis(300));
            let after = send(list, LB_GETCURSEL, 0, 0);
            let expected = before.map(|index| (index + 1) % PAGES.len());
            let shown = after
                .and_then(|index| PAGES.get(index))
                .is_some_and(|page| {
                    page.groups.iter().all(|group| {
                        let control = control_by_text(opened.window, "Static", t(group.title));
                        // SAFETY: a query on a window handle.
                        !control.is_null() && unsafe { IsWindowVisible(control) } != 0
                    })
                });
            self.check(
                &check,
                after.is_some() && after == expected && shown,
                format!(
                    "Ctrl+Tab went from page {before:?} to {after:?} (expected {expected:?}); \
                     its groups are shown: {shown}"
                ),
            );
        }

        fn word(&mut self) {
            let Some(opened) = self.open(
                "word",
                &["word", "--selection-from-stdin"],
                Some(SELECTED_WORD),
                t(T::WordTitle),
            ) else {
                return;
            };
            let window = opened.window;
            let word = text_of(item(window, WORD_WORD));
            let reading = text_of(item(window, WORD_READING));
            self.check(
                "word/selection",
                word == SELECTED_WORD && reading.is_empty(),
                format!(
                    "the selection passed on standard input is the word ({}), the reading is \
                     left to the user ({})",
                    word == SELECTED_WORD,
                    reading.is_empty()
                ),
            );
            set_text(item(window, WORD_READING), SELECTED_READING);
            sleep(Duration::from_millis(200));
            self.shoot(&opened, "word");
            self.names(&opened, "word");
            click(window, IDOK);
            let status = text_of(item(window, WORD_STATUS));
            let registered = self
                .host()
                .and_then(|host| host.entries().ok())
                .is_some_and(|entries| {
                    entries.iter().any(|entry| {
                        entry.word == SELECTED_WORD && entry.reading == SELECTED_READING
                    })
                });
            self.check(
                "word/register",
                registered && status == t(T::Registered),
                format!(
                    "registering adds the word to the user dictionary: {registered}; the window \
                     says so: {}",
                    status == t(T::Registered)
                ),
            );
            self.shoot(&opened, "word-registered");
            self.close(opened, "word");
        }

        fn dictionary(&mut self, theme: Option<&str>) {
            let mut args = vec!["dictionary"];
            let name = if let Some(theme) = theme {
                args.extend(["--theme", theme]);
                "dictionary-dark"
            } else {
                "dictionary"
            };
            let Some(opened) = self.open(name, &args, None, t(T::DictionaryTitle)) else {
                return;
            };
            let window = opened.window;
            let list = item(window, DICTIONARY_LIST);
            let rows = || send(list, LVM_GETITEMCOUNT, 0, 0).unwrap_or(usize::MAX);
            let entries = self
                .host()
                .and_then(|host| host.entries().ok())
                .map_or(usize::MAX, |entries| entries.len());
            if theme.is_none() {
                let all = rows();
                let search = item(window, DICTIONARY_SEARCH);
                set_text(search, "せきれい");
                let found = wait_for(Duration::from_secs(3), || rows() == 1);
                set_text(search, "zzz");
                let none = wait_for(Duration::from_secs(3), || rows() == 0);
                set_text(search, "");
                let back = wait_for(Duration::from_secs(3), || rows() == all);
                self.check(
                    "dictionary/list",
                    all == entries && entries > 0 && found && none && back,
                    format!(
                        "the list has as many rows as the user dictionary has entries ({all} / \
                         {entries}); searching narrows it to the one word: {found}, to nothing: \
                         {none}, and back: {back}"
                    ),
                );
                self.names(&opened, name);
            }
            self.shoot(&opened, name);
            self.close(opened, name);
        }

        /// Commits made up for the lists of what was learned, through the
        /// host as a text service makes them ([`TAUGHT`], [`TAUGHT_WORD`]).
        fn teach(&mut self) {
            let mut client = None;
            wait_for(Duration::from_secs(20), || {
                client = connect(&Endpoint::new()).ok();
                client.is_some()
            });
            let Some(client) = client else {
                self.check("learned/teach", false, "no host");
                return;
            };
            let mut taught = Vec::new();
            for reading in TAUGHT {
                let second = client
                    .set_reading(reading, Want::top(2))
                    .ok()
                    .and_then(|composition| composition.candidates.get(1).cloned());
                if let Some(candidate) = second
                    && client.commit(&candidate.text).is_ok()
                {
                    taught.push(format!("{reading} {}", candidate.text));
                }
            }
            let (reading, word) = TAUGHT_WORD;
            let word_taught =
                client.set_reading(reading, Want::BEST).is_ok() && client.commit(word).is_ok();
            // A word of the dictionary, taken off the suggestions as the
            // frontends do it.
            let (reading, hidden) = TAKEN_OFF;
            let taken_off = client
                .forget_suggestion(reading, hidden)
                .is_ok_and(|n| n == 1);
            self.check(
                "learned/teach",
                taught.len() == TAUGHT.len() && word_taught && taken_off,
                format!(
                    "made-up commits through the host: {}; and {word}: {word_taught}; {hidden} \
                     taken off the suggestions: {taken_off}",
                    taught.join(", ")
                ),
            );
        }

        /// What the host lists of `list`, as the window would show it.
        fn rows_of(host: &dyn UserDataHost, list: List, search: &str) -> Option<usize> {
            host.learned(list, search).ok().map(|rows| rows.len())
        }

        /// The pages 「覚えたこと」 and 「安全のしくみ」 say what the host
        /// says, and each list's window, opened with its button, shows the
        /// host's rows, narrows them with a search, and forgets one with
        /// the Delete key and the question's yes.
        fn learned(&mut self) {
            let Some(host) = self.host() else {
                self.check("learned", false, "no host");
                return;
            };
            let Some(opened) = self.open("learned", &[], None, t(T::SettingsTitle)) else {
                return;
            };
            let window = opened.window;
            let pid = opened.child.id();
            let class = wide("ListBox");
            // SAFETY: a lookup among the window's children.
            let pages = unsafe { FindWindowExW(window, null_mut(), class.as_ptr(), null()) };
            let index = |title: T| PAGES.iter().position(|page| page.title == title);

            // What the window shows is what the model makes of the host.
            let mut settings = Settings::new();
            settings.refresh(&*host);
            settings.look_at_data_dir(PrivateDir::default_path().as_deref());
            if let Some(at) = index(T::PageLearned) {
                choose_page(window, pages, at);
                sleep(Duration::from_millis(500));
            }
            let sizes = text_of(settings_item(window, Item::Learned));
            self.check(
                "learned/sizes",
                sizes == text::learned_sizes(LANG, &settings)
                    && List::ALL
                        .iter()
                        .all(|list| settings.learned(*list).is_some()),
                format!("the page says {sizes:?}"),
            );
            let storage = text_of(settings_item(window, Item::Safety(Safety::Storage)));
            self.check(
                "learned/storage",
                storage == text::safety(LANG, Safety::Storage, &settings)
                    && settings
                        .data_dir()
                        .is_some_and(|dir| storage.starts_with(dir)),
                format!(
                    "the folder's card starts with the folder the host uses ({:?}); \
                     the folder button is enabled: {}",
                    settings.data_dir(),
                    is_enabled(settings_item(window, Item::Action(Action::OpenDataFolder)))
                ),
            );
            if let Some(at) = index(T::PageSafety) {
                choose_page(window, pages, at);
                sleep(Duration::from_millis(500));
            }
            for (safety, name) in [
                (Safety::Model, "model"),
                (Safety::Private, "private"),
                (Safety::Sandboxed, "sandboxed"),
            ] {
                let shown = text_of(settings_item(window, Item::Safety(safety)));
                let expected = text::safety(LANG, safety, &settings);
                self.check(
                    &format!("learned/safety-{name}"),
                    shown == expected,
                    format!("the card says {:?}", shown.replace('\n', " ")),
                );
            }
            let network = text_of(settings_item(window, Item::Safety(Safety::Network)));
            self.check(
                "learned/safety-network",
                network.starts_with("tsubame が通信するのは、更新の確認とダウンロードだけです。"),
                format!("the card says {:?}", network.replace('\n', " ")),
            );
            if let Some(at) = index(T::PageLearned) {
                choose_page(window, pages, at);
                sleep(Duration::from_millis(500));
            }

            for (list, name) in [
                (List::Spellings, "learned-spellings"),
                (List::Words, "learned-words"),
                (List::History, "learned-history"),
                (List::Hidden, "learned-hidden"),
            ] {
                let title = text::list_title(LANG, list);
                let button = settings_item(window, Item::Action(Action::ShowLearned(list)));
                // Posted, as a click is: the window it opens is modal, and
                // this waits for it rather than for the click.
                // SAFETY: a posted message to a window of the program.
                unsafe {
                    PostMessageW(
                        window,
                        WM_COMMAND,
                        // SAFETY: a lookup on a window handle.
                        GetDlgCtrlID(button) as u16 as usize,
                        button as LPARAM,
                    )
                };
                let mut shown = None;
                let opened_list = wait_for(Duration::from_secs(10), || {
                    shown = window_of(pid, title);
                    shown.is_some()
                });
                let Some(list_window) = shown.filter(|_| opened_list) else {
                    self.check(&format!("{name}/open"), false, "no window");
                    continue;
                };
                sleep(Duration::from_millis(500));
                let view = item(list_window, LEARNED_LIST);
                let rows = || send(view, LVM_GETITEMCOUNT, 0, 0);
                let all = Self::rows_of(&*host, list, "");
                self.check(
                    &format!("{name}/rows"),
                    rows() == all && all.is_some_and(|n| n > 0),
                    format!("the window lists {:?} rows; the host has {all:?}", rows()),
                );
                if list == List::Spellings {
                    let reading = TAUGHT[0];
                    let search = item(list_window, LEARNED_SEARCH);
                    set_text(search, reading);
                    let some = Self::rows_of(&*host, list, reading);
                    let narrowed =
                        wait_for(Duration::from_secs(3), || rows() == some && some.is_some());
                    self.check(
                        &format!("{name}/search"),
                        narrowed && some.is_some_and(|n| n > 0) && some < all,
                        format!("searching {reading} shows {:?} rows ({some:?})", rows()),
                    );
                    self.shoot_window(list_window, name);
                    self.names_of(list_window, name);
                    // The first row, chosen with the Home key, then the
                    // Delete key: the question, and yes. Delete with no row
                    // chosen does nothing, so Home is pressed again until
                    // the list says a row is chosen.
                    let chosen = || send(view, LVM_GETSELECTEDCOUNT, 0, 0);
                    let mut homes = 0u32;
                    let choosing = Instant::now();
                    let selected = wait_for(Duration::from_secs(10), || {
                        homes += 1;
                        // SAFETY: posted messages to a control of the program.
                        unsafe {
                            PostMessageW(view, WM_KEYDOWN, usize::from(VK_HOME), 0);
                            PostMessageW(view, WM_KEYUP, usize::from(VK_HOME), 0);
                        }
                        sleep(Duration::from_millis(300));
                        chosen().is_some_and(|n| n > 0)
                    });
                    let chose_in = choosing.elapsed().as_millis();
                    self.note(&format!("{name}/input"), hang::input_and_focus(list_window));
                    let pressed = Instant::now();
                    // SAFETY: as above.
                    unsafe { PostMessageW(view, WM_KEYDOWN, usize::from(VK_DELETE), 0) };
                    let mut question = None;
                    // Every 10 ms, so that the time reported is right to
                    // about 10 ms.
                    let asked =
                        wait_every(Duration::from_millis(10), Duration::from_secs(10), || {
                            question = windows_titled(title)
                                .into_iter()
                                .find(|&(other, of)| of == pid && other != list_window)
                                .map(|(other, _)| other);
                            question.is_some()
                        });
                    let took = pressed.elapsed().as_millis();
                    self.note(
                        &format!("{name}/question"),
                        format!(
                            "{} {took} ms after Delete; Home was pressed {homes} time(s), \
                             {chose_in} ms, until the list said a row was chosen ({selected})",
                            if asked {
                                "the question came"
                            } else {
                                "no question within"
                            }
                        ),
                    );
                    match question.filter(|_| asked) {
                        Some(question) => {
                            sleep(Duration::from_millis(300));
                            self.shoot_window(question, "learned-confirm");
                            // The program's own window, not a task dialog
                            // (`win/question.rs`), saying what it asks.
                            let classes = classes_of(question);
                            let said =
                                [ASK_TEXT, ASK_YES, ASK_NO].map(|id| text_of(item(question, id)));
                            self.check(
                                &format!("{name}/question-window"),
                                classes == ["Static", "Button", "Button"]
                                    && said[0] == text::forget_confirm(LANG, 1)
                                    && said[1..] == [t(T::Yes), t(T::No)],
                                format!("its controls are {classes:?}, saying {said:?}"),
                            );
                            self.names_of(question, "learned-confirm");
                            click(question, ASK_YES);
                            let left = some.map(|n| n - 1);
                            let forgotten = wait_for(Duration::from_secs(10), || {
                                Self::rows_of(&*host, list, reading) == left && rows() == left
                            });
                            let status = text_of(item(list_window, LEARNED_STATUS));
                            self.check(
                                &format!("{name}/forget"),
                                forgotten && status == text::forgotten(LANG, list, 1),
                                format!(
                                    "after yes the host has {:?} rows of {reading} \
                                     (of {some:?}), the window {:?}; it says {status:?}",
                                    Self::rows_of(&*host, list, reading),
                                    rows()
                                ),
                            );
                            self.shoot_window(list_window, "learned-spellings-forgotten");
                        }
                        None => {
                            // What the program was doing: the input method
                            // and focus, every thread's stack, a dump.
                            let chosen = chosen();
                            let state = hang::input_and_focus(list_window);
                            let (thread, _) = hang::thread_of(list_window);
                            let captured =
                                hang::capture(pid, thread, &self.out, &format!("{name}-hang"));
                            self.check(
                                &format!("{name}/forget"),
                                false,
                                format!(
                                    "the Delete key asked nothing ({chosen:?} rows chosen; \
                                     the list said a row was chosen: {selected}); {state}; {captured}"
                                ),
                            );
                        }
                    }
                    set_text(search, "");
                    sleep(Duration::from_millis(300));
                } else {
                    self.shoot_window(list_window, name);
                    self.names_of(list_window, name);
                }
                if list == List::Hidden {
                    // The first row, chosen with the Home key, goes back
                    // with the button: nothing is asked, and the word is
                    // off the list.
                    let button = item(list_window, LEARNED_DELETE);
                    let label = text_of(button);
                    let chosen = wait_for(Duration::from_secs(10), || {
                        // SAFETY: posted messages to a control of the program.
                        unsafe {
                            PostMessageW(view, WM_KEYDOWN, usize::from(VK_HOME), 0);
                            PostMessageW(view, WM_KEYUP, usize::from(VK_HOME), 0);
                        }
                        sleep(Duration::from_millis(300));
                        is_enabled(button)
                    });
                    click(list_window, LEARNED_DELETE);
                    let left = all.map(|n| n.saturating_sub(1));
                    let back = wait_for(Duration::from_secs(10), || {
                        Self::rows_of(&*host, list, "") == left && rows() == left
                    });
                    let status = text_of(item(list_window, LEARNED_STATUS));
                    self.check(
                        &format!("{name}/put-back"),
                        chosen
                            && back
                            && label == t(T::PutBack)
                            && status == text::forgotten(LANG, list, 1),
                        format!(
                            "the button {label:?} leaves {:?} rows of {all:?}; it says {status:?}",
                            rows()
                        ),
                    );
                }
                // SAFETY: a posted message; a window that has gone ignores it.
                unsafe { PostMessageW(list_window, WM_CLOSE, 0, 0) };
                let closed = wait_for(Duration::from_secs(10), || window_of(pid, title).is_none());
                self.check(
                    &format!("{name}/close"),
                    closed,
                    format!("the window closed: {closed}"),
                );
            }
            self.close(opened, "learned");
        }

        /// `--repeat-delete <attempts>`: the Delete key's part of
        /// [`Self::learned`], many times, each in a program started for it:
        /// the page 「覚えたこと」, the list of spellings opened with its
        /// button, a search, a screenshot and UI Automation's view of the
        /// list, the first row chosen, Delete, and the question answered:
        /// yes every tenth time (the host forgets the row; the made-up
        /// commits are made again when fewer than two are left), no
        /// otherwise. With `input`, that input method is selected for the
        /// program's thread first.
        ///
        /// Each attempt's line says how long the question took, the thread's
        /// keyboard layout, and whether tsubame's text service was loaded in
        /// the program. If the question does not come within 10 s, the
        /// program's state, every thread's stack and (for the first two) a
        /// dump of its threads are written (`hang.rs`), and the program is
        /// ended.
        fn repeat_delete(&mut self, attempts: u32, input: Input) {
            let Some(host) = self.host() else {
                self.check("repeat/host", false, "no host");
                return;
            };
            let list = List::Spellings;
            let reading = TAUGHT[0];
            let title = text::list_title(LANG, list);
            let mut times: Vec<u128> = Vec::new();
            let mut hangs = 0u32;
            let mut layouts: Vec<(String, u32)> = Vec::new();
            for attempt in 1..=attempts {
                let name = format!("repeat-{}-{attempt:03}", input.name());
                if Self::rows_of(&*host, list, reading).unwrap_or(0) < 2 {
                    self.teach();
                }
                let Some(opened) = self.open(&name, &[], None, t(T::SettingsTitle)) else {
                    continue;
                };
                let window = opened.window;
                let pid = opened.child.id();
                let (thread, _) = hang::thread_of(window);
                if let Some(layout) = input.layout() {
                    // What the language bar does when the user picks an
                    // input method: the window asks for it.
                    // SAFETY: a posted message to a window of the program.
                    unsafe { PostMessageW(window, WM_INPUTLANGCHANGEREQUEST, 0, layout as LPARAM) };
                    wait_for(Duration::from_secs(3), || {
                        hang::layout_of(thread) & 0xffff == layout & 0xffff
                    });
                }
                let class = wide("ListBox");
                // SAFETY: a lookup among the window's children.
                let pages = unsafe { FindWindowExW(window, null_mut(), class.as_ptr(), null()) };
                if let Some(at) = PAGES.iter().position(|page| page.title == T::PageLearned) {
                    choose_page(window, pages, at);
                    sleep(Duration::from_millis(500));
                }
                let button = settings_item(window, Item::Action(Action::ShowLearned(list)));
                // SAFETY: a posted message to a window of the program.
                unsafe {
                    PostMessageW(
                        window,
                        WM_COMMAND,
                        // SAFETY: a lookup on a window handle.
                        GetDlgCtrlID(button) as u16 as usize,
                        button as LPARAM,
                    )
                };
                let mut shown = None;
                let opened_list = wait_for(Duration::from_secs(10), || {
                    shown = window_of(pid, title);
                    shown.is_some()
                });
                let Some(list_window) = shown.filter(|_| opened_list) else {
                    self.check(&format!("{name}/list"), false, "no window");
                    self.close(opened, &name);
                    continue;
                };
                sleep(Duration::from_millis(500));
                let view = item(list_window, LEARNED_LIST);
                let search = item(list_window, LEARNED_SEARCH);
                set_text(search, reading);
                let some = Self::rows_of(&*host, list, reading);
                wait_for(Duration::from_secs(3), || {
                    send(view, LVM_GETITEMCOUNT, 0, 0) == some && some.is_some()
                });
                self.shoot_window(list_window, "repeat-list");
                self.names_of(list_window, "repeat-list");
                let chosen = || send(view, LVM_GETSELECTEDCOUNT, 0, 0);
                let selected = wait_for(Duration::from_secs(10), || {
                    // SAFETY: posted messages to a control of the program.
                    unsafe {
                        PostMessageW(view, WM_KEYDOWN, usize::from(VK_HOME), 0);
                        PostMessageW(view, WM_KEYUP, usize::from(VK_HOME), 0);
                    }
                    sleep(Duration::from_millis(300));
                    chosen().is_some_and(|n| n > 0)
                });
                let layout = format!(
                    "{:08x}, text service loaded: {}",
                    hang::layout_of(thread),
                    hang::text_service_loaded(pid)
                );
                match layouts.iter_mut().find(|(seen, _)| *seen == layout) {
                    Some((_, count)) => *count += 1,
                    None => layouts.push((layout.clone(), 1)),
                }
                let pressed = Instant::now();
                // SAFETY: as above.
                unsafe { PostMessageW(view, WM_KEYDOWN, usize::from(VK_DELETE), 0) };
                let mut question = None;
                let asked = wait_every(Duration::from_millis(10), Duration::from_secs(10), || {
                    question = windows_titled(title)
                        .into_iter()
                        .find(|&(other, of)| of == pid && other != list_window)
                        .map(|(other, _)| other);
                    question.is_some()
                });
                let took = pressed.elapsed().as_millis();
                match question.filter(|_| asked) {
                    Some(question) => {
                        times.push(took);
                        let yes = attempt % 10 == 0;
                        sleep(Duration::from_millis(300));
                        click(question, if yes { ASK_YES } else { ASK_NO });
                        let answered = wait_for(Duration::from_secs(10), || {
                            windows_titled(title)
                                .into_iter()
                                .all(|(other, _)| other != question)
                        });
                        self.check(
                            &name,
                            answered,
                            format!(
                                "the question came after {took} ms (a row was chosen: {selected}); \
                                 answered {}: {answered}; keyboard layout {layout}",
                                if yes { "yes" } else { "no" }
                            ),
                        );
                        // SAFETY: a posted message; a window that has gone
                        // ignores it.
                        unsafe { PostMessageW(list_window, WM_CLOSE, 0, 0) };
                        wait_for(Duration::from_secs(10), || window_of(pid, title).is_none());
                        self.close(opened, &name);
                    }
                    None => {
                        hangs += 1;
                        let chosen = chosen();
                        let state = hang::input_and_focus(list_window);
                        let (list_thread, _) = hang::thread_of(list_window);
                        let captured = if hangs <= 2 {
                            hang::capture(pid, list_thread, &self.out, &format!("{name}-hang"))
                        } else {
                            hang::capture_stacks(
                                pid,
                                list_thread,
                                &self.out,
                                &format!("{name}-hang"),
                            )
                        };
                        self.check(
                            &name,
                            false,
                            format!(
                                "the Delete key asked nothing in {took} ms ({chosen:?} rows \
                                 chosen; the list said a row was chosen: {selected}); \
                                 {state}; {captured}"
                            ),
                        );
                        let mut child = opened.child;
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                }
            }
            times.sort_unstable();
            let ms = |time: Option<&u128>| time.map_or("-".to_owned(), |time| format!("{time} ms"));
            let median = ms(times.get(times.len() / 2));
            let slowest = ms(times.last());
            self.note(
                &format!("repeat-{}", input.name()),
                format!(
                    "{attempts} attempt(s), {} question(s), {hangs} without one; the question \
                     came after {median} (median), {slowest} at most; keyboard layouts \
                     at Delete: {}",
                    times.len(),
                    layouts
                        .iter()
                        .map(|(layout, count)| format!("{layout} ({count}x)"))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            );
        }

        fn import(&mut self) {
            let file = std::env::temp_dir().join("tsubame-check-msime-export.txt");
            let mut bytes = vec![0xFF, 0xFE];
            for unit in MSIME_EXPORT.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            if let Err(error) = std::fs::write(&file, bytes) {
                self.check("import/file", false, error.to_string());
                return;
            }
            let path = file.to_string_lossy().into_owned();
            let Some(opened) = self.open("import", &["import", &path], None, t(T::ImportTitle))
            else {
                return;
            };
            let window = opened.window;
            let summary = text_of(item(window, IMPORT_SUMMARY));
            self.check(
                "import/summary",
                !summary.trim().is_empty(),
                format!(
                    "the window describes the file: {}",
                    summary.replace(['\r', '\n'], " ")
                ),
            );
            self.shoot(&opened, "import");
            self.names(&opened, "import");
            let start = item(window, IMPORT_START);
            click(window, IMPORT_START);
            let done = wait_for(Duration::from_secs(30), || {
                text_of(start) == t(T::ImportStart)
                    && !text_of(item(window, IMPORT_STATUS)).is_empty()
            });
            let status = text_of(item(window, IMPORT_STATUS));
            let imported = self
                .host()
                .and_then(|host| host.entries().ok())
                .is_some_and(|entries| entries.iter().any(|entry| entry.word == "燕堂"));
            self.check(
                "import/run",
                done && imported,
                format!(
                    "the import finished: {done}; its words are in the user dictionary: \
                     {imported}; the window says: {}",
                    status.replace(['\r', '\n'], " ")
                ),
            );
            self.shoot(&opened, "import-done");
            self.close(opened, "import");
            let _ = std::fs::remove_file(&file);
        }

        /// `pictures`, in the light and the dark look, at another display
        /// scale.
        fn at_scale(&mut self, percent: u32, pictures: &Pictures<'_>) {
            let before = current_scale();
            let mut restore = DisplayRestore {
                scale: None,
                mode_changed: false,
            };
            if largest_scale().is_some_and(|largest| largest < percent) {
                // The display is too small for that scale: Windows offers
                // larger scales on larger displays.
                if let Some((current, largest)) = display_modes()
                    && largest.dmPelsWidth > current.dmPelsWidth
                {
                    // SAFETY: a mode the display listed; 0 changes it for
                    // now, not in the registry.
                    let result = unsafe {
                        ChangeDisplaySettingsExW(null(), &largest, null_mut(), 0, null())
                    };
                    restore.mode_changed = result == 0;
                    self.note(
                        "display/mode",
                        format!(
                            "{}x{} -> {}x{}: {}",
                            current.dmPelsWidth,
                            current.dmPelsHeight,
                            largest.dmPelsWidth,
                            largest.dmPelsHeight,
                            if result == 0 {
                                "changed".to_string()
                            } else {
                                format!("refused ({result})")
                            }
                        ),
                    );
                    sleep(Duration::from_secs(2));
                }
            }
            // Windows offers scales up to a limit that depends on the
            // display's size (175% at 1920x1080). If the asked scale is
            // beyond it, the largest one offered still shows the windows
            // at a high DPI, and at a fractional scale at that.
            let asked = percent;
            let percent = match largest_scale() {
                Some(largest) if largest < asked && largest > 100 => {
                    self.note(
                        "display/scale",
                        format!(
                            "{asked}% is not offered at this display's size; the largest \
                             scale offered, {largest}%, is used instead"
                        ),
                    );
                    largest
                }
                _ => asked,
            };
            let set = set_scale(percent);
            if set {
                restore.scale = before;
            }
            sleep(Duration::from_secs(3));
            let now = current_scale();
            self.note(
                "display/scale",
                format!(
                    "asked for {percent}%: {}; the display was at {before:?}%, is at {now:?}%, \
                     allows up to {:?}%",
                    if set { "accepted" } else { "refused" },
                    largest_scale()
                ),
            );
            if !set || now != Some(percent) {
                self.note(
                    "display/scale",
                    format!(
                        "no pictures at {percent}%: the display of this machine does not go there"
                    ),
                );
                return;
            }
            self.suffix = format!("-{percent}");
            pictures(self, None, Some(percent));
            self.suffix = format!("-{percent}-dark");
            pictures(self, Some("dark"), None);
            self.suffix.clear();
            drop(restore);
        }

        /// `--updates-page`: the 更新 page, in the light and the dark look,
        /// names `application` among the programs that still run an older
        /// version (`text::older_programs`), and is photographed.
        fn updates_page(&mut self, application: &str) {
            let older = text::older_programs(LANG, &[application.to_string()]);
            let (Some(first), Some(second)) = (older.first(), older.get(1)) else {
                return;
            };
            let intro = first.split(':').next().unwrap_or(first).to_string();
            for theme in ["light", "dark"] {
                self.suffix = if theme == "dark" {
                    "-dark".to_string()
                } else {
                    String::new()
                };
                let name = format!("updates-older{}", self.suffix);
                let Some(opened) = self.open_updates_page(&name, theme) else {
                    continue;
                };
                let state = text_of(item(opened.window, SETTINGS_UPDATE_STATE));
                let line = state
                    .lines()
                    .find(|line| line.starts_with(&intro))
                    .unwrap_or("")
                    .to_string();
                self.check(
                    &format!("{name}/names"),
                    line.split_once(": ")
                        .is_some_and(|(_, names)| names.split('、').any(|n| n == application))
                        && state.contains(second.as_str()),
                    format!(
                        "the 更新 page names {application} among the programs that run the \
                         earlier version: {}",
                        state.replace(['\r', '\n'], " ")
                    ),
                );
                self.shoot(&opened, "updates-older");
                self.close(opened, &name);
            }
            self.suffix.clear();
        }

        /// Opens the settings window at its 更新 page.
        fn open_updates_page(&mut self, name: &str, theme: &str) -> Option<Opened> {
            let opened = self.open(name, &["--theme", theme], None, t(T::SettingsTitle))?;
            let class = wide("ListBox");
            // SAFETY: a lookup among the window's children.
            let list = unsafe { FindWindowExW(opened.window, null_mut(), class.as_ptr(), null()) };
            let index = PAGES.iter().position(|p| p.title == T::PageUpdates);
            if let (false, Some(index)) = (list.is_null(), index) {
                choose_page(opened.window, list, index);
                sleep(Duration::from_millis(500));
            }
            Some(opened)
        }

        /// Asks the script, through `dir`, for the updater's two files: with
        /// these lines, `progress.txt` held open as a run that goes on does,
        /// or closed. Empty lines: no file.
        fn ask_for_files(dir: &Path, status: &str, progress: &str, held: bool) {
            let one_line = |text: &str| text.trim_end().replace('\n', ";");
            let text = format!(
                "{}\n{}\n{}\n",
                if held { "held" } else { "closed" },
                one_line(status),
                one_line(progress)
            );
            // In one step, so that no half of it is read.
            let new = dir.join("request.new");
            if std::fs::write(&new, text).is_ok() {
                let _ = std::fs::rename(&new, dir.join("request.txt"));
            }
        }

        /// `--update-states`: the 更新 page in every state of a run
        /// (docs/updater.md, "What the user is told").
        fn update_states(&mut self, dir: &Path, theme: Option<&str>) {
            const STARTED: &str = "started 2026-12-25T01:23:45Z\n";
            const BEFORE: &str = "checked 2026-12-24T05:05:00Z\noutcome up-to-date\n";
            // The version after this one.
            let next = match VERSION.rsplit_once('.') {
                Some((start, patch)) => {
                    format!("{start}.{}", patch.parse::<u32>().unwrap_or(0) + 1)
                }
                None => "99.0.0".to_string(),
            };
            let version = || Some(next.clone());
            // The run: its phase, and whether it goes on.
            let going = |phase: &str| (BEFORE.to_string(), format!("{STARTED}{phase}end\n"), true);
            let over = |outcome: &str| {
                (
                    format!("checked 2026-12-25T01:24:00Z\n{outcome}"),
                    format!("{STARTED}phase ended\nend\n"),
                    false,
                )
            };
            let (status, progress, _) = going("phase checking\n");
            let cut_off = (status, progress, false);
            let states = [
                (
                    "checking",
                    going("phase checking\n"),
                    Now::Checking { slow: false },
                ),
                (
                    "downloading",
                    going(&format!("phase downloading\nversion {next}\npercent 45\n")),
                    Now::Downloading {
                        version: version(),
                        percent: Some(45),
                        slow: false,
                    },
                ),
                (
                    "installing",
                    going(&format!("phase installing\nversion {next}\n")),
                    Now::Installing { version: version() },
                ),
                (
                    "updated",
                    over(&format!("outcome updated\nversion {VERSION}\n")),
                    Now::Quiet,
                ),
                ("up-to-date", over("outcome up-to-date\n"), Now::Quiet),
                (
                    "unreachable",
                    over("outcome check-failed\nreason unreachable\ncode 12007\n"),
                    Now::Quiet,
                ),
                (
                    "unverified",
                    over(&format!(
                        "outcome not-installed\nversion {next}\nreason unverified\n"
                    )),
                    Now::Quiet,
                ),
                (
                    "install-failed",
                    over(&format!(
                        "outcome install-failed\nversion {next}\ncode 1603\n"
                    )),
                    Now::Quiet,
                ),
                ("cut-off", cut_off, Now::CutOff),
            ];
            let theme = theme.unwrap_or("light");
            let name = format!("update-states{}", self.suffix);
            let Some(opened) = self.open_updates_page(&name, theme) else {
                return;
            };
            let button = settings_item(opened.window, Item::Action(Action::CheckForUpdates));
            for (state, (status, progress, held), now) in states {
                Self::ask_for_files(dir, &status, &progress, held);
                let updates = Updates {
                    answer: Some(true),
                    policy: None,
                    installed: true,
                    last: LastCheck::parse(&status),
                    older: Vec::new(),
                    now: None,
                };
                // All of the page's lines but the time of the last check,
                // which the page has by the machine's clock.
                let expected = text::updates_page(LANG, Some(&updates), &now, VERSION);
                let expected: Vec<&str> = expected
                    .lines()
                    .filter(|line| !line.starts_with("最後の確認"))
                    .collect();
                let mut said = String::new();
                let there = wait_for(Duration::from_secs(20), || {
                    said = text_of(item(opened.window, SETTINGS_UPDATE_STATE)).replace('\r', "");
                    let lines: Vec<&str> = said.lines().collect();
                    lines.first() == expected.first()
                        && expected.iter().all(|line| lines.contains(line))
                        // The button waits while a run goes on, and only then.
                        && is_enabled(button) != held
                });
                self.check(
                    &format!("update-{state}{}", self.suffix),
                    there && !said.contains("(UTC)"),
                    format!(
                        "the page says: {} | Check now is enabled: {}",
                        said.replace('\n', " / "),
                        is_enabled(button)
                    ),
                );
                self.shoot(&opened, &format!("update-{state}"));
            }
            self.close(opened, &name);
        }

        /// *Check now* pressed, with the updater there and no way to
        /// GitHub: no message box, the page says at once that it checks,
        /// and then why it could not.
        fn check_now(&mut self, dir: &Path) {
            Self::ask_for_files(dir, "", "", false);
            let Some(opened) = self.open_updates_page("check-now", "light") else {
                return;
            };
            let button = settings_item(opened.window, Item::Action(Action::CheckForUpdates));
            let page = || text_of(item(opened.window, SETTINGS_UPDATE_STATE)).replace('\r', "");
            let never = "まだ一度も確認していません。";
            let ready = wait_for(Duration::from_secs(20), || {
                page().starts_with(never) && is_enabled(button)
            });
            self.check(
                "check-now/before",
                ready,
                format!("before: {}", page().replace('\n', " / ")),
            );
            // As the Tab key does, the focus on the button.
            send(opened.window, WM_NEXTDLGCTL, button as usize, 1);
            let focus = || {
                let mut info = GUITHREADINFO {
                    cbSize: size_of::<GUITHREADINFO>() as u32,
                    ..Default::default()
                };
                // SAFETY: queries on a window handle, with a structure of
                // the size it says.
                unsafe {
                    let thread = GetWindowThreadProcessId(opened.window, null_mut());
                    GetGUIThreadInfo(thread, &mut info);
                    GetDlgCtrlID(info.hwndFocus)
                }
            };
            // SAFETY: a query on a window handle.
            let button_id = unsafe { GetDlgCtrlID(button) };
            let before = focus();
            let pressed = Instant::now();
            send(
                opened.window,
                WM_COMMAND,
                button_id as u16 as usize,
                button as LPARAM,
            );
            let said = page();
            let took = pressed.elapsed();
            self.check(
                "check-now/at-once",
                said.starts_with("新しいバージョンがあるか確認しています…")
                    && !is_enabled(button)
                    && took < Duration::from_secs(1),
                format!(
                    "{} ms after the button was pressed: {}",
                    took.as_millis(),
                    said.replace('\n', " / ")
                ),
            );
            let during = focus();
            // The page tells it itself: the updater ran, and ended.
            let mut seen = vec![said];
            let ended = wait_every(Duration::from_millis(100), Duration::from_secs(150), || {
                let said = page();
                if seen.last() != Some(&said) {
                    seen.push(said.clone());
                }
                is_enabled(button)
            });
            let said = page();
            self.check(
                "check-now/result",
                ended && said.starts_with("github.com ") && said.contains("(エラー "),
                format!(
                    "after {} ms, one after the other: {}",
                    pressed.elapsed().as_millis(),
                    seen.join(" => ").replace('\n', " / ")
                ),
            );
            let after = focus();
            self.check(
                "check-now/focus",
                before != button_id || (during != button_id && after == button_id),
                format!(
                    "the control with the focus: {before} before, {during} while the button \
                     waits, {after} after (the button is {button_id})"
                ),
            );
            // SAFETY: a query on a window handle.
            let free = unsafe { IsWindowEnabled(opened.window) } != 0;
            self.check(
                "check-now/no-message",
                free,
                "no message box was opened over the window",
            );
            self.shoot(&opened, "update-check-now");
            self.close(opened, "check-now");
        }

        /// Pictures of every window (the welcome aside), each page of the
        /// settings with what UI Automation sees of it: in `theme` if
        /// given, and named with the suffix set. With `percent`, checks
        /// that the settings window was made for that scale.
        fn pictures(&mut self, theme: Option<&str>, percent: Option<u32>) {
            let with_theme = |args: &[&'static str]| {
                let mut args = args.to_vec();
                if let Some(theme) = theme {
                    args.extend(["--theme", if theme == "dark" { "dark" } else { "light" }]);
                }
                args
            };
            if let Some(opened) = self.open("settings", &with_theme(&[]), None, t(T::SettingsTitle))
            {
                if let Some(percent) = percent {
                    // SAFETY: a query on a window handle.
                    let dpi = unsafe { GetDpiForWindow(opened.window) };
                    self.check(
                        &format!("scale-{percent}/dpi"),
                        dpi * 100 / 96 == percent,
                        format!(
                            "the settings window was made for {dpi} dpi ({}%)",
                            dpi * 100 / 96
                        ),
                    );
                }
                self.pages(&opened, "settings", true);
                self.close(opened, "settings");
            }
            if let Some(opened) = self.open("word", &with_theme(&["word"]), None, t(T::WordTitle)) {
                self.shoot(&opened, "word");
                self.names(&opened, "word");
                self.close(opened, "word");
            }
            if let Some(opened) = self.open(
                "dictionary",
                &with_theme(&["dictionary"]),
                None,
                t(T::DictionaryTitle),
            ) {
                self.shoot(&opened, "dictionary");
                self.names(&opened, "dictionary");
                self.close(opened, "dictionary");
            }
            if let Some(opened) =
                self.open("import", &with_theme(&["import"]), None, t(T::ImportTitle))
            {
                self.shoot(&opened, "import");
                self.names(&opened, "import");
                self.close(opened, "import");
            }
            if let Some(opened) = self.open(
                "learned-spellings",
                &with_theme(&["learned", "spellings"]),
                None,
                text::list_title(LANG, List::Spellings),
            ) {
                self.shoot(&opened, "learned-spellings");
                self.question_picture(&opened, text::list_title(LANG, List::Spellings));
                self.close(opened, "learned-spellings");
            }
            for (name, file, text, title) in [
                (
                    "romaji",
                    "tsubame-check-romantable.txt",
                    ROMAJI_FILE,
                    T::RomajiTitle,
                ),
                (
                    "keys",
                    "tsubame-check-keymap.txt",
                    KEYMAP_FILE,
                    T::KeyTableTitle,
                ),
            ] {
                let Ok(file) = made_up_file(file, text) else {
                    continue;
                };
                let path = file.to_string_lossy().into_owned();
                let mut args = vec![name, path.as_str()];
                args.extend(with_theme(&[]));
                if let Some(opened) = self.open(name, &args, None, t(title)) {
                    self.shoot(&opened, name);
                    self.names(&opened, name);
                    self.close(opened, name);
                }
                let _ = std::fs::remove_file(&file);
            }
        }

        /// The question the Delete key asks in the list `opened`, in the look
        /// of the pass: the first row chosen, Delete, a screenshot, and no.
        fn question_picture(&mut self, opened: &Opened, title: &str) {
            let name = "learned-confirm";
            let view = item(opened.window, LEARNED_LIST);
            let chosen = wait_for(Duration::from_secs(10), || {
                // SAFETY: posted messages to a control of the program.
                unsafe {
                    PostMessageW(view, WM_KEYDOWN, usize::from(VK_HOME), 0);
                    PostMessageW(view, WM_KEYUP, usize::from(VK_HOME), 0);
                }
                sleep(Duration::from_millis(300));
                send(view, LVM_GETSELECTEDCOUNT, 0, 0).is_some_and(|n| n > 0)
            });
            if !chosen {
                self.note(&format!("{name}{}", self.suffix), "no row to choose");
                return;
            }
            // SAFETY: as above.
            unsafe { PostMessageW(view, WM_KEYDOWN, usize::from(VK_DELETE), 0) };
            let pid = opened.child.id();
            let mut question = None;
            let asked = wait_for(Duration::from_secs(10), || {
                question = windows_titled(title)
                    .into_iter()
                    .find(|&(other, of)| of == pid && other != opened.window)
                    .map(|(other, _)| other);
                question.is_some()
            });
            let Some(question) = question.filter(|_| asked) else {
                self.check(
                    &format!("{name}{}/question", self.suffix),
                    false,
                    "the Delete key asked nothing",
                );
                return;
            };
            sleep(Duration::from_millis(300));
            self.shoot_window(question, name);
            click(question, ASK_NO);
            let answered = wait_for(Duration::from_secs(10), || {
                windows_titled(title)
                    .into_iter()
                    .all(|(other, _)| other != question)
            });
            self.check(
                &format!("{name}{}/no", self.suffix),
                answered,
                format!("answered no: {answered}"),
            );
        }

        /// The windows in high contrast: switched on for the user as the
        /// Settings app does, photographed, and switched off again.
        fn high_contrast(&mut self) {
            let on = set_high_contrast(true);
            self.note("high-contrast", format!("switched on: {on}"));
            if !on {
                return;
            }
            sleep(Duration::from_secs(5));
            self.suffix = "-hc".to_string();
            self.pictures(None, None);
            self.suffix.clear();
            let off = set_high_contrast(false);
            self.note("high-contrast", format!("switched off again: {off}"));
            sleep(Duration::from_secs(5));
        }

        /// The last line, and the exit code: 0 when every check passed.
        fn summary(&self) -> i32 {
            if self.failures.is_empty() {
                println!("check: all checks passed");
                0
            } else {
                println!(
                    "check: {} check(s) FAILED: {}",
                    self.failures.len(),
                    self.failures.join(", ")
                );
                1
            }
        }

        /// Removes what the checks added, and leaves private mode off.
        fn clean_up(&mut self) {
            let Some(host) = self.host() else {
                self.check("cleanup", false, "no host to clean up with");
                return;
            };
            let mut removed = 0;
            for (reading, word) in ADDED {
                removed += host.remove(reading, word).unwrap_or(0);
            }
            let off = host
                .set_setting(PRIVATE, "")
                .ok()
                .and_then(|()| private_on(&*host))
                .map(|on| !on);
            let forgotten = forget_taught(&*host);
            let left = host
                .entries()
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|entry| {
                            ADDED
                                .iter()
                                .any(|(r, w)| entry.reading == *r && entry.word == *w)
                        })
                        .count()
                })
                .unwrap_or(usize::MAX);
            self.check(
                "cleanup",
                left == 0 && off == Some(true) && forgotten.is_some(),
                format!(
                    "{removed} test entries removed, {left} left; private mode off: {off:?}; \
                     made-up pairs forgotten: {forgotten:?}"
                ),
            );
        }
    }

    /// Forgets the pairs the made-up commits taught ([`TAUGHT`],
    /// [`TAUGHT_WORD`]) from every list, and puts [`TAKEN_OFF`] back; how
    /// many, or `None` if the host would not list them.
    fn forget_taught(host: &dyn UserDataHost) -> Option<u32> {
        let ours = |reading: &str| {
            TAUGHT.contains(&reading) || [TAUGHT_WORD.0, TAKEN_OFF.0].contains(&reading)
        };
        let mut forgotten = 0;
        for list in List::ALL {
            for row in host.learned(list, "").ok()? {
                if ours(&row.reading) {
                    forgotten += host.forget(list, &row.reading, &row.text).ok()?;
                }
            }
        }
        Some(forgotten)
    }

    pub fn main() -> i32 {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        if arguments == [PRINT_ENVIRONMENT] {
            for (name, _) in std::env::vars_os() {
                println!("{}", name.to_string_lossy());
            }
            return 0;
        }
        let mut program = None;
        let mut out = None;
        let mut scale = None;
        let mut medium = false;
        let mut expect_medium = false;
        let mut high_contrast = false;
        let mut repeat_delete = None;
        let mut updates_page = None;
        let mut update_states = None;
        let mut older_apps = None;
        let mut input = Input::AsIs;
        let mut passed_on = Vec::new();
        for pair in arguments.chunks(2) {
            let [option, value] = pair else {
                return usage();
            };
            match option.as_str() {
                "--program" => program = Some(PathBuf::from(value)),
                "--out" => out = Some(PathBuf::from(value)),
                "--scale" => match value.parse::<u32>() {
                    Ok(percent) => scale = Some(percent),
                    Err(_) => return usage(),
                },
                "--high-contrast" => high_contrast = value == "on",
                "--repeat-delete" => match value.parse::<u32>() {
                    Ok(attempts) => repeat_delete = Some(attempts),
                    Err(_) => return usage(),
                },
                "--updates-page" => updates_page = Some(value.clone()),
                "--update-states" => update_states = Some(PathBuf::from(value)),
                "--older-apps" => older_apps = Some(PathBuf::from(value)),
                "--input" => {
                    input = match value.as_str() {
                        "tsubame" => Input::Tsubame,
                        "us" => Input::Us,
                        _ => return usage(),
                    }
                }
                "--integrity" if value == "medium" => {
                    medium = true;
                    continue;
                }
                "--integrity" if value == "is-medium" => {
                    expect_medium = true;
                    continue;
                }
                _ => return usage(),
            }
            passed_on.extend([option.clone(), value.clone()]);
        }
        if let Some(dir) = older_apps {
            if medium {
                return run_at_medium_integrity(&passed_on);
            }
            return print_older_apps(&dir, expect_medium);
        }
        let (Some(program), Some(out)) = (program, out) else {
            return usage();
        };
        if medium {
            return run_at_medium_integrity(&passed_on);
        }
        // SAFETY: before any window; screenshots and sizes in real pixels.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let _ = std::fs::create_dir_all(&out);
        let mut check = Check {
            program,
            out,
            failures: Vec::new(),
            suffix: String::new(),
        };
        let level = integrity_level();
        check.check(
            "setup/integrity",
            !expect_medium || level == Some(0x2000),
            format!(
                "this process runs at integrity level {} (0x2000 medium)",
                level.map_or("unknown".into(), |level| format!("{level:#x}"))
            ),
        );
        check.environment();
        check.note(
            "setup/display",
            format!(
                "the display scale is {:?}%, up to {:?}%",
                current_scale(),
                largest_scale()
            ),
        );
        // Whatever an earlier run left.
        if let Some(host) = check.host() {
            for (reading, word) in ADDED {
                let _ = host.remove(reading, word);
            }
            let _ = host.set_setting(PRIVATE, "");
            let _ = forget_taught(&*host);
        }

        if let Some(application) = updates_page {
            check.updates_page(&application);
            return check.summary();
        }

        if let Some(dir) = update_states {
            check.update_states(&dir, None);
            check.suffix = "-dark".to_string();
            check.update_states(&dir, Some("dark"));
            check.suffix.clear();
            if let Some(percent) = scale {
                check.at_scale(percent, &|check, theme, _| {
                    check.update_states(&dir, theme);
                });
            }
            check.check_now(&dir);
            return check.summary();
        }

        if let Some(attempts) = repeat_delete {
            check.teach();
            check.repeat_delete(attempts, input);
            check.clean_up();
            return check.summary();
        }

        check.welcome();
        check.single();
        // Before the settings, so that their pages show made-up pairs.
        check.teach();
        check.settings();
        check.learned();
        check.word();
        check.dictionary(None);
        check.dictionary(Some("dark"));
        check.import();
        check.tables();
        // Every window in the dark look too.
        check.suffix = "-dark".to_string();
        check.pictures(Some("dark"), None);
        check.suffix.clear();
        if let Some(percent) = scale {
            check.at_scale(percent, &|check, theme, percent| {
                check.pictures(theme, percent);
            });
        }
        if high_contrast {
            check.high_contrast();
        }
        check.clean_up();
        check.summary()
    }

    /// The input method `--repeat-delete` selects for the settings
    /// program's thread (`--input`), or none.
    #[derive(Clone, Copy)]
    enum Input {
        AsIs,
        /// Japanese: tsubame, if it is the only Japanese input method
        /// installed, as on the CI runner.
        Tsubame,
        /// The US keyboard: no text service.
        Us,
    }

    impl Input {
        fn name(self) -> &'static str {
            match self {
                Input::AsIs => "as-is",
                Input::Tsubame => "tsubame",
                Input::Us => "us",
            }
        }

        /// The keyboard layout to ask for.
        fn layout(self) -> Option<usize> {
            match self {
                Input::AsIs => None,
                Input::Tsubame => Some(0x0411_0411),
                Input::Us => Some(0x0409_0409),
            }
        }
    }

    /// `--older-apps`: one line for each program, its process number and
    /// its name, then how long Windows took to answer.
    fn print_older_apps(dir: &Path, expect_medium: bool) -> i32 {
        let level = integrity_level();
        println!(
            "older-apps: integrity level {}",
            level.map_or("unknown".into(), |level| format!("{level:#x}"))
        );
        if expect_medium && level != Some(0x2000) {
            println!("older-apps: FAILED  not at medium integrity");
            return 1;
        }
        for file in crate::older::set_aside(dir) {
            println!(
                "older-apps: set aside {}",
                file.strip_prefix(dir).unwrap_or(&file).display()
            );
        }
        let started = Instant::now();
        let found = crate::older::running(dir);
        let took = started.elapsed().as_millis();
        match found {
            Ok(older) => {
                for program in &older {
                    println!("older-apps: {} {}", program.pid, program.name);
                }
                println!("older-apps: found {} program(s) in {took} ms", older.len());
                0
            }
            Err(code) => {
                println!("older-apps: FAILED  Restart Manager answered {code} in {took} ms");
                1
            }
        }
    }

    fn usage() -> i32 {
        eprintln!(
            "usage: tsubame-settings-check --program <tsubame-settings.exe> --out <dir> \
             [--scale <percent>] [--high-contrast on] [--integrity medium] \
             [--repeat-delete <attempts> [--input tsubame|us]] [--updates-page <application>] \
             [--update-states <dir>]\n       \
             tsubame-settings-check --older-apps <install dir> [--integrity medium]"
        );
        2
    }
}
