//! `tsubame-tsf-probe`: types into real edit controls through the installed
//! text service and checks what arrives.
//!
//! This is the end-to-end test of the Windows frontend. It needs a desktop
//! session with tsubame installed and registered, so it is a program, not a
//! `cargo test`: CI runs it on the Windows runner, and it can be run on a
//! real machine for diagnosis (`docs/windows-testing.md`).
//!
//! It creates a window with a rich edit control (which talks to the Text
//! Services Framework directly) and a plain edit control (which goes
//! through the framework's compatibility layer for older applications),
//! selects tsubame for its own process, and then presses keys with
//! `SendInput`, exactly as a keyboard would, and compares the text of the
//! control with what the keys should have produced. Everything in between
//! is the real thing: the framework, the DLL, the pipe, the engine host
//! and the dictionary.
//!
//! The only text it handles is its own test input and what that converts
//! to, which it prints as code points.
//!
//! It also opens the settings program the ways a user does: Ctrl+F7 over a
//! selection (the word registration window must show the selected word)
//! and the input indicator's right-click menu (its items, and the settings
//! window from it), and closes what opened. Elevated, it checks that none
//! of this opens anything and that the menu says why.
//!
//! Private mode is switched with its key and from the same menu, and must
//! never end without a word: the probe ends the host while it is on, types
//! in between, and checks that the next host has it on and learned
//! nothing. Then it takes the host's record away as well, and checks that
//! the indicator and the first list say that private mode ended, and, with
//! the record of another sign-in, that the first list and the settings do
//! but not the indicator. It is off at the end.
//!
//! Run as an ordinary program it talks to the user's own engine host. It
//! switches learning off while it types and back to what it was at the
//! end, and removes the two made-up words it imports into the user
//! dictionary; the one lesson of the learning test is taken back by the
//! test itself. Live conversion, on unless the user switched it off, is
//! checked first as it is (for a user who never chose: on), then switched
//! off for the checks written for it off, and put back at the end. If the
//! probe is interrupted, `tsubame learning on`, `tsubame live status` and
//! `tsubame userdict list` show and repair what it left behind.
//!
//! ```text
//! tsubame-tsf-probe run [--host <tsubame-host.exe>] [--screenshot <file.bmp>]
//!                       [--integrity medium]
//! tsubame-tsf-probe sandboxed --as <low|appcontainer> [--host <tsubame-host.exe>]
//!                       [--integrity medium]
//! tsubame-tsf-probe timing [--host <tsubame-host.exe>] [--label <name>]
//!                       [--rounds <n>] [--pause-ms <ms>] [--live <on|off>]
//!                       [--integrity medium]
//! tsubame-tsf-probe marks --screenshot <file.bmp> [--host <tsubame-host.exe>]
//!                       [--integrity medium]
//! tsubame-tsf-probe older --screenshot <file.bmp> [--high-contrast on]
//!                       [--host <tsubame-host.exe>] [--integrity medium]
//! tsubame-tsf-probe strict [--controls <directory>] [--integrity medium]
//! tsubame-tsf-probe exports <tsubame_tsf.dll>
//! tsubame-tsf-probe ordinary <program> [<argument>...]
//! ```
//!
//! `--integrity medium` makes an elevated probe start itself again the way
//! an ordinary program runs, and report that run's result. CI needs it: the
//! runner's account is elevated, and an elevated program uses a different
//! host and pipe than the programs people type in.
//!
//! `timing` measures how long keys take, from outside the DLL, so that two
//! builds of it can be compared on one machine (CI does that on demand:
//! `docs/ci.md`). It prints one line per key and changes nothing but what
//! `run` changes too (learning is off while it types). With `--live` it
//! types with live conversion on or off, whatever the user's setting, and
//! puts the setting back after, so that one build can be timed both ways.
//!
//! `marks` shows how the mark under a phrase the language model was unsure
//! of looks. It needs the model installed (CI runs it after fetching the
//! model): it types a sentence the model hesitates over (the first of a
//! few that it marks) into its own rich
//! edit and plain edit controls, into Microsoft Edge and into Notepad, with
//! live conversion waiting for the model, and photographs each, then goes
//! to the marked phrase with Ctrl+. and photographs its candidates. In its
//! own controls it checks, from the text service's counters, that the mark
//! was drawn and the key opened the list; in the other programs it can
//! only take the pictures. The same sentence has a phrase the model
//! changed (字, which the dictionary writes 地): in its own controls the
//! probe checks that its line was drawn, then opens that phrase's list
//! and checks, on the screen, that the model's candidate has its star, in
//! light, dark and high contrast. In every program it counts the pixels of
//! the line's colour, to say which programs draw it. Learning is off while
//! it types, and the live conversion and theme settings are put back
//! after.
//!
//! `older` checks the note an application that runs an older version of
//! the text service than the host shows under its first list. CI runs it
//! with a text service built to say it is 0.1.0
//! (`TSUBAME_TSF_TEST_VERSION`) installed in place of the real one, so that
//! the host is newer. The note must be under the first list the probe
//! opens (the suggestions, or else the candidates), with its text as the
//! list's help text and told to a screen reader once as a notification;
//! it must stay while light and dark are switched with the list open, and
//! be gone, for good, once the list has closed: the next list has none.
//! Each is photographed. With `--high-contrast on` it switches high
//! contrast on before the first list (and off at the end). Learning is off
//! while it types; nothing is committed.
//!
//! `strict` types in a program that runs in strict mode: it starts itself
//! again with strict Control Flow Guard and, where the machine has them,
//! strict shadow stacks, as some browsers start their processes, and there
//! checks that the policies are in force, that a control DLL from
//! `--controls` built without Control Flow Guard (`no-guard.dll`) is
//! refused (where given), and that the text service loads and types. Before
//! that it starts itself without a window, where shadow stacks also refuse
//! DLLs not marked /CETCOMPAT, and checks that `no-guard.dll` and
//! `no-cet.dll` (built without /CETCOMPAT) are refused there and the text
//! service's DLL is loaded: a process with that policy cannot show a
//! window on the runners' Windows (see `probe/strict.rs`). Where there are
//! no shadow stacks it says so and checks Control Flow Guard alone.
//! Learning and live conversion are off while it types and put back after.
//!
//! `ordinary` runs another program the way an ordinary program runs when
//! the user is an administrator but has not chosen "Run as administrator":
//! medium integrity, the Administrators group for deny only, no
//! privileges. CI starts the installed engine host that way to see it start
//! the inference process as it does on a user's machine (the runner's
//! shell is elevated). It writes where the probe writes and ends with the
//! program's exit code.
//!
//! `sandboxed` checks what a sandboxed application gets. As an ordinary
//! program it adds a made-up word to the user dictionary, teaches the
//! user's host one lesson and switches live conversion on, then starts
//! itself in a sandbox: in an
//! AppContainer of its own (as Store applications run) or at low integrity
//! (as some browsers' sandboxes run). In there it talks to the host
//! through the sandboxed endpoint (the word and the lesson must be there; a
//! commit must teach nothing; every request that reads or changes the
//! user's data, and live conversion's, must be refused) and types through
//! the text service, which must not be live. Back outside it checks that
//! the user's data is as it left it, then takes the word, the lesson and
//! the live conversion settings back. The AppContainer needs the probe to be
//! installed (in `%ProgramFiles%`, which AppContainers can read).

#[cfg(not(windows))]
fn main() {
    eprintln!("tsubame-tsf-probe only does something on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(probe::main());
}

#[cfg(windows)]
mod probe {
    mod field;
    mod strict;
    mod uia;
    mod uiless;

    use core::ffi::c_void;
    use core::ptr::{null, null_mut};
    use std::cell::{Cell, RefCell};
    use std::collections::HashSet;
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use tsubame_frontend::version::is_later;
    use tsubame_frontend::{InputMode, kana_input};
    use tsubame_ipc::client::{Client, ClientError, ClientOptions};
    use tsubame_ipc::confine::{self, protection};
    use tsubame_ipc::inline::{InlineClient, InlineOptions};
    use tsubame_ipc::proto::{
        Edit, EngineState, EnterMode, ErrorCode, FixedPhrase, NeuralState, Setting, UserDataStatus,
        UserEntry, Want,
    };
    use tsubame_ipc::settings::{
        INPUT_METHOD, KEYS_PRESET, KEYS_TABLE, LIVE, LIVE_ENTER, LIVE_POLICY, LIVE_PRESET,
        LIVE_UNSURE, PRIVATE, PRIVATE_ENDED, ROMAJI_TABLE, SUGGEST_HIDDEN, SUGGEST_HISTORY,
        SUGGEST_SHOW, Suggest,
    };
    use tsubame_ipc::store::PrivateDir;
    use tsubame_ipc::transport::{Endpoint, children_stay_in_job, pipe_name, spawn_host};
    use tsubame_look::{MODEL_LINE, Palette, Rgb, SystemColors};
    use tsubame_tsf::com::{
        BOOL, BSTR, ComClass, GUID, HRESULT, HWND, IEnumTfInputProcessorProfiles, ITfCompartment,
        ITfCompartmentMgr, ITfContext, ITfDocumentMgr, ITfEditSession, ITfEditSessionVtbl,
        ITfFnReconversion, ITfFunctionProvider, ITfInputProcessorProfileMgr, ITfKeystrokeMgr,
        ITfLangBarItemButton, ITfLangBarItemMgr, ITfRange, ITfThreadMgr, IUnknown, IUnknownVtbl,
        Interface, LPARAM, RECT, WPARAM, create_instance, new_object, object_add_ref, object_data,
        object_query_interface, object_release, same_guid, variant_as_i32, variant_i32, wide,
    };
    use tsubame_tsf::guids::{
        CANDIDATE_WINDOW_CLASS, CLSID_TSUBAME, DLL_NAME, LANGID_JAPANESE, PROFILE_TSUBAME,
    };
    use tsubame_tsf::layout::{self, Layout, Measured};
    use tsubame_tsf::modebar::{MENU, PRESENTING_ITEM, private_text, unavailable_text};
    use tsubame_tsf::modes;
    use tsubame_tsf::notice::Note;
    use tsubame_tsf::tools::Unavailable;
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
        DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
        QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, LocalFree, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Foundation::{LRESULT, POINT, SysFreeString, SysStringLen};
    use windows_sys::Win32::Foundation::{LUID, POINTL};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BLACKNESS, BitBlt, COLOR_BTNFACE,
        COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
        COLOR_WINDOWTEXT, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, GetObjectW, GetPixel,
        GetSysColor, PatBlt, ReleaseDC, SRCCOPY, SelectObject, UpdateWindow, WHITENESS,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        ChangeDisplaySettingsExW, DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows_sys::Win32::Security::{
        CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, DuplicateTokenEx, FreeSid, GetLengthSid,
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, LUA_TOKEN, PSID,
        SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES, SecurityImpersonation, SetTokenInformation,
        TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_ELEVATION,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenElevation, TokenIntegrityLevel,
        TokenIsAppContainer, TokenPrimary,
    };
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
        LoadLibraryW,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegDeleteKeyValueW, RegGetValueW,
        RegSetKeyValueW,
    };
    use windows_sys::Win32::System::Threading::{
        AttachThreadInput, CreateProcessAsUserW, CreateProcessW, DeleteProcThreadAttributeList,
        EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetCurrentThreadId, GetExitCodeProcess,
        INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess,
        OpenProcessToken, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute,
        WaitForSingleObject,
    };
    use windows_sys::Win32::System::Variant::{VARIANT, VariantClear};
    use windows_sys::Win32::UI::Accessibility::{
        HCF_HIGHCONTRASTON, HIGHCONTRASTW, HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent,
    };
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetWindowDpiAwarenessContext,
        SetThreadDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetFocus, MOUSE_EVENT_FLAGS, MOUSEEVENTF_MOVE, MOUSEEVENTF_WHEEL,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MAPVK_VSC_TO_VK,
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, MapVirtualKeyW, SendInput, SetFocus,
        ToUnicode, VkKeyScanW,
    };
    use windows_sys::Win32::UI::TextServices::{
        CLSID_TF_InputProcessorProfiles, CLSID_TF_ThreadMgr,
        GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, GUID_COMPARTMENT_KEYBOARD_OPENCLOSE,
        GUID_LBI_INPUTMODE, GUID_SYSTEM_FUNCTIONPROVIDER, GUID_TFCAT_TIP_KEYBOARD, TF_CLUIE_COUNT,
        TF_CLUIE_CURRENTPAGE, TF_CLUIE_DOCUMENTMGR, TF_CLUIE_PAGEINDEX, TF_CLUIE_SELECTION,
        TF_CLUIE_STRING, TF_CONVERSIONMODE_FULLSHAPE, TF_CONVERSIONMODE_NATIVE,
        TF_DEFAULT_SELECTION, TF_ES_ASYNCDONTCARE, TF_ES_READ, TF_ES_READWRITE,
        TF_INPUTPROCESSORPROFILE, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_ENABLEPROFILE,
        TF_IPPMF_FORPROCESS, TF_IPPMF_FORSESSION, TF_LANGBARITEMINFO, TF_LBI_CLK_LEFT,
        TF_LBI_CLK_RIGHT, TF_PROFILETYPE_INPUTPROCESSOR, TF_SELECTION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, CreateWindowExW, DI_NORMAL, DefWindowProcW, DestroyIcon, DestroyWindow,
        DispatchMessageW, DrawIconEx, FindWindowExW, FindWindowW, GUITHREADINFO, GetClassNameW,
        GetClientRect, GetForegroundWindow, GetGUIThreadInfo, GetIconInfo, GetWindowRect,
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, HICON, ICONINFO,
        IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, PostMessageW, RegisterClassExW, SW_SHOW,
        SendMessageW, SetCursorPos, SetForegroundWindow, SetWindowTextW, ShowWindow,
        TranslateMessage, WM_CLOSE, WM_KEYDOWN, WM_SYSKEYDOWN, WNDCLASSEXW, WS_CHILD,
        WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CHILDID_SELF, EVENT_OBJECT_IME_CHANGE, EVENT_OBJECT_IME_HIDE, EVENT_OBJECT_IME_SHOW,
        GA_ROOT, GW_OWNER, GetAncestor, GetWindow, OBJID_CLIENT, SW_SHOWNOACTIVATE,
        WINEVENT_OUTOFCONTEXT, WM_DPICHANGED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        WindowFromPoint,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, HWND_BROADCAST, SPI_GETHIGHCONTRAST, SPI_GETMOUSEWHEELROUTING,
        SPI_SETHIGHCONTRAST, SPIF_SENDCHANGE, SystemParametersInfoW, WM_SETTINGCHANGE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetDlgItem, GetMenuItemCount, GetMenuState, GetMenuStringW, HMENU, KillTimer,
        MF_BYPOSITION, MF_CHECKED, MF_GRAYED, MsgWaitForMultipleObjects, PM_QS_INPUT,
        PM_QS_SENDMESSAGE, QS_ALLINPUT, QS_INPUT, QS_POSTMESSAGE, QS_SENDMESSAGE, SMTO_ABORTIFHUNG,
        SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW, SetTimer, SetWindowPos,
        WM_GETTEXT, WM_GETTEXTLENGTH, WM_KEYUP, WM_SYSKEYUP, WM_TIMER,
    };

    // Virtual-key codes the tests press.
    const VK_BACK: u16 = 0x08;
    const VK_TAB: u16 = 0x09;
    const VK_RETURN: u16 = 0x0D;
    const VK_SHIFT: u16 = 0x10;
    const VK_CONTROL: u16 = 0x11;
    const VK_MENU: u16 = 0x12;
    const VK_KANJI: u16 = 0x19;
    const VK_ESCAPE: u16 = 0x1B;
    const VK_CONVERT: u16 = 0x1C;
    /// What a key press the input method consumed arrives as, through
    /// IMM32.
    const VK_PROCESSKEY: WPARAM = 0xE5;
    const VK_SPACE: u16 = 0x20;
    const VK_NEXT: u16 = 0x22;
    const VK_END: u16 = 0x23;
    const VK_HOME: u16 = 0x24;
    const VK_LEFT: u16 = 0x25;
    const VK_UP: u16 = 0x26;
    const VK_RIGHT: u16 = 0x27;
    const VK_DOWN: u16 = 0x28;
    const VK_DELETE: u16 = 0x2E;
    const VK_F6: u16 = 0x75;
    const VK_F7: u16 = 0x76;
    const VK_F8: u16 = 0x77;
    const VK_F9: u16 = 0x78;
    const VK_F10: u16 = 0x79;
    const VK_CAPITAL: u16 = 0x14;
    const VK_NONCONVERT: u16 = 0x1D;
    const VK_J: u16 = 0x4A;
    /// The ImeOn (あ) and ImeOff (A) keys of newer Japanese keyboards.
    const VK_IME_ON: u16 = 0x16;
    const VK_IME_OFF: u16 = 0x1A;
    const VK_KANA: u16 = 0x15;
    /// The keys of a Japanese keyboard: 英数, Shift+カタカナ (the
    /// katakana key), カタカナ・ひらがな.
    const VK_DBE_ALPHANUMERIC: u16 = 0xF0;
    const VK_DBE_KATAKANA: u16 = 0xF1;
    const VK_DBE_HIRAGANA: u16 = 0xF2;
    /// The key of `/` and `?`, on the American and the Japanese layout.
    const VK_OEM_2: u16 = 0xBF;
    /// The key left of 1 on a US keyboard; with Alt, the usual stand-in for
    /// the key that switches Japanese input on and off.
    const VK_OEM_3: u16 = 0xC0;
    /// The Japanese layout's ¥ key and ろ key on a Japanese keyboard, and
    /// the , key (ね in kana input).
    const VK_OEM_5: u16 = 0xDC;
    const VK_OEM_102: u16 = 0xE2;
    const VK_OEM_COMMA: u16 = 0xBC;
    const VK_OEM_PERIOD: u16 = 0xBE;
    const EM_GETSEL: u32 = 0x00B0;
    const EM_SETSEL: u32 = 0x00B1;
    /// Asks a popup menu's window for its menu.
    const MN_GETHMENU: u32 = 0x01E1;
    /// The titles of the settings program's windows that the text service
    /// opens (crates/tsubame-settings/src/text.rs).
    const WORD_TITLE: &str = "単語の登録 - tsubame";
    const SETTINGS_TITLE: &str = "tsubame の設定";
    const EM_SETREADONLY: u32 = 0x00CF;
    /// Sets an edit control's margins; with `EC_LEFTMARGIN`, the left one
    /// (the low word of the `lParam`), in pixels.
    const EM_SETMARGINS: u32 = 0x00D3;
    const EC_LEFTMARGIN: WPARAM = 0x0001;
    /// Where a character of a rich edit control is: `wParam` points to a
    /// `POINTL` that receives its client coordinates, `lParam` is its index.
    const EM_POSFROMCHAR: u32 = 0x00D6;
    /// The display scales Windows offers, in order: the Settings app's
    /// steps (as the settings program's check has them).
    const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

    // Edit control styles and messages that are not in the bindings used.
    const ES_MULTILINE: u32 = 0x0004;
    const ES_PASSWORD: u32 = 0x0020;
    const WS_BORDER: u32 = 0x0080_0000;
    const EM_SETEDITSTYLE: u32 = 0x0400 + 204;
    /// Makes a rich edit control use the Text Services Framework.
    const SES_USECTF: isize = 0x0001_0000;
    // Character formats and the undo history of a rich edit control
    // (richedit.h, winuser.h; values as in Microsoft's `windows` crate).
    const EM_GETCHARFORMAT: u32 = 0x0400 + 58;
    const EM_SETCHARFORMAT: u32 = 0x0400 + 68;
    const EM_CANUNDO: u32 = 0x00C6;
    const EM_UNDO: u32 = 0x00C7;
    const EM_REPLACESEL: u32 = 0x00C2;
    const EM_EMPTYUNDOBUFFER: u32 = 0x00CD;
    const EM_STOPGROUPTYPING: u32 = 0x0400 + 88;
    const SCF_SELECTION: WPARAM = 0x0001;
    const CFM_BOLD: u32 = 0x0001;
    const CFM_ITALIC: u32 = 0x0002;
    const CFE_BOLD: u32 = CFM_BOLD;
    const CFE_ITALIC: u32 = CFM_ITALIC;
    /// The input scope of a password field.
    const IS_PASSWORD: i32 = 31;
    /// The input scope of a field whose text must not be kept (a private
    /// browser window).
    const IS_PRIVATE: i32 = 61;
    /// `GUITHREADINFO` flags: a menu is being walked with the keyboard.
    const GUI_INMENUMODE: u32 = 0x4;
    const GUI_SYSTEMMENUMODE: u32 = 0x8;
    /// How long after a key the stub host of the pushed-update test
    /// publishes its second answer.
    const STUB_UPDATE_DELAY_MS: u32 = 400;

    /// How long a key gets to take effect before the next one is pressed.
    const KEY_PAUSE: Duration = Duration::from_millis(40);
    /// How long the text of a control may take to become what is expected.
    const TEXT_TIMEOUT: Duration = Duration::from_secs(5);

    type Diagnostics = unsafe extern "system" fn(*mut u16, u32) -> u32;

    fn code_points(text: &str) -> String {
        if text.is_empty() {
            return "(empty)".to_string();
        }
        text.chars()
            .map(|c| format!("U+{:04X}", c as u32))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn hex(hr: HRESULT) -> String {
        format!("{:#010x}", hr as u32)
    }

    thread_local! {
        /// The keys that reached the windows (that no text service took),
        /// while they are being written down.
        static ARRIVED: RefCell<Option<Vec<u16>>> = const { RefCell::new(None) };
        /// Timer messages [`queue_keys`] took out of the queue between the
        /// keys and did not hand on.
        static TIMERS_HELD: Cell<u64> = const { Cell::new(0) };
        /// The message [`pump`] took longest to handle since
        /// [`longest_message`] was last asked, and how long.
        static LONGEST: Cell<(u32, Duration)> = const { Cell::new((0, Duration::ZERO)) };
    }

    /// The message [`pump`] took longest to handle since this was last
    /// called, as `0x0113 for 2 ms`; then starts again.
    fn longest_message() -> String {
        let (message, took) = LONGEST.with(|longest| longest.replace((0, Duration::ZERO)));
        format!("{message:#06x} for {} ms", took.as_millis())
    }

    /// Starts writing down the keys that reach the windows.
    fn watch_keys() {
        ARRIVED.with(|keys| *keys.borrow_mut() = Some(Vec::new()));
    }

    /// The keys that reached the windows since [`watch_keys`], as
    /// virtual-key codes; stops writing them down.
    fn keys_arrived() -> String {
        let keys = ARRIVED
            .with(|keys| keys.borrow_mut().take())
            .unwrap_or_default();
        if keys.is_empty() {
            return "none".to_string();
        }
        keys.iter()
            .map(|vk| format!("{vk:#04x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Handles the messages that are waiting, for at least `duration`.
    fn pump(duration: Duration) {
        let until = Instant::now() + duration;
        loop {
            let mut message = MSG::default();
            // SAFETY: `message` is valid for writes; the messages are this
            // thread's own.
            unsafe {
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if message.message == WM_KEYDOWN || message.message == WM_SYSKEYDOWN {
                        ARRIVED.with(|keys| {
                            if let Some(keys) = keys.borrow_mut().as_mut() {
                                keys.push(message.wParam as u16);
                            }
                        });
                    }
                    let handled = Instant::now();
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                    let took = handled.elapsed();
                    LONGEST.with(|longest| {
                        if took > longest.get().1 {
                            longest.set((message.message, took));
                        }
                    });
                }
            }
            if Instant::now() >= until {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Handles the messages that come for `duration`, as [`pump`] does, and
    /// says how much of that time the thread spent on them rather than
    /// waiting for them: what the application could not do meanwhile.
    fn pump_busy(duration: Duration) -> Duration {
        let started = Instant::now();
        let until = started + duration;
        let mut waited = Duration::ZERO;
        loop {
            let mut message = MSG::default();
            // SAFETY: `message` is valid for writes; the messages are this
            // thread's own.
            unsafe {
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            let now = Instant::now();
            if now >= until {
                break;
            }
            let left = (until - now).as_millis().clamp(1, u128::from(u32::MAX)) as u32;
            // SAFETY: no handles; it returns when a message comes or the
            // time is up.
            unsafe {
                MsgWaitForMultipleObjects(0, null(), 0, left, QS_ALLINPUT);
            }
            waited += now.elapsed();
        }
        started.elapsed().saturating_sub(waited)
    }

    /// The `lParam` of a key message for `vk`: one press with the key's
    /// scan code, and for a release the bits that say it was down and goes
    /// up.
    fn key_lparam(vk: u16, up: bool) -> LPARAM {
        // SAFETY: a plain query of the keyboard layout.
        let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } & 0xFF;
        let flags = 1 | scan << 16 | if up { 0xC000_0000 } else { 0 };
        flags as usize as LPARAM
    }

    /// Hands a key to the framework the way an application's own message
    /// loop does (`ITfKeystrokeMgr`: asked first, then handed over if it is
    /// to be consumed), down and then up, without a key message. Unlike
    /// [`press`] this handles no message: a run of calls is a burst of keys
    /// with nothing in between. Returns whether the key went down into the
    /// text service, and how long the framework took over the press and
    /// over the release: what an application waits for.
    fn hand_key(keys: &ITfKeystrokeMgr, vk: u16) -> (bool, Duration, Duration) {
        let wparam = vk as WPARAM;
        let lparam = key_lparam(vk, false);
        let mut eaten: BOOL = 0;
        let started = Instant::now();
        // SAFETY: calls on this thread's own framework; the out-pointer is
        // valid.
        let consumed = unsafe {
            keys.TestKeyDown(wparam, lparam, &mut eaten) >= 0
                && eaten != 0
                && keys.KeyDown(wparam, lparam, &mut eaten) >= 0
                && eaten != 0
        };
        let down = started.elapsed();
        let lparam = key_lparam(vk, true);
        let mut eaten: BOOL = 0;
        let started = Instant::now();
        // SAFETY: as above.
        unsafe {
            if keys.TestKeyUp(wparam, lparam, &mut eaten) >= 0 && eaten != 0 {
                keys.KeyUp(wparam, lparam, &mut eaten);
            }
        }
        (consumed, down, started.elapsed())
    }

    /// Puts `vks` into this thread's input queue, each pressed and
    /// released, all in one go, and then handles the thread's input, posted
    /// and sent messages until the releases have been handled and nothing
    /// of that kind is waiting. Timers and painting wait: as with
    /// [`hand_key`], nothing comes between the keys, as far as this loop
    /// decides (a timer message that comes out of the queue anyway is held
    /// back and counted, [`timers_held`]). This is the way to
    /// hand keys to a control that takes them through IMM32, such as the
    /// plain edit control; the framework does not take keys handed to its
    /// keystroke manager directly there. Returns how many presses the
    /// input method consumed (IMM32 hands those on as `VK_PROCESSKEY`), and
    /// whether every release arrived within half a second.
    fn queue_keys(vks: &[u16]) -> (usize, bool) {
        let inputs: Vec<INPUT> = vks
            .iter()
            .flat_map(|&vk| [key_input(vk, false), key_input(vk, true)])
            .collect();
        // SAFETY: the structures are fully initialized; their number and
        // size are passed.
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            );
        }
        // Not PM_QS_POSTMESSAGE: that one includes the timers.
        let wanted = PM_REMOVE | PM_QS_INPUT | PM_QS_SENDMESSAGE | (QS_POSTMESSAGE << 16);
        let until = Instant::now() + Duration::from_millis(500);
        let (mut consumed, mut released) = (0, 0);
        loop {
            let mut message = MSG::default();
            // SAFETY: `message` is valid for writes; the messages are this
            // thread's own.
            unsafe {
                while PeekMessageW(&mut message, null_mut(), 0, 0, wanted) != 0 {
                    match message.message {
                        WM_KEYDOWN | WM_SYSKEYDOWN if message.wParam == VK_PROCESSKEY => {
                            consumed += 1;
                        }
                        WM_KEYUP | WM_SYSKEYUP => released += 1,
                        // A timer that had fallen due, which something on
                        // this thread had already made into a posted
                        // message (a look at the queue that leaves the
                        // message there does that). Not handed on: the
                        // timer stays set and goes off again once the
                        // thread handles all its messages.
                        WM_TIMER => {
                            TIMERS_HELD.with(|held| held.set(held.get() + 1));
                            continue;
                        }
                        _ => {}
                    }
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if released >= vks.len() || left.is_zero() {
                return (consumed, released >= vks.len());
            }
            // SAFETY: no handles; wakes on the same kinds of message.
            unsafe {
                MsgWaitForMultipleObjects(
                    0,
                    null(),
                    0,
                    left.as_millis() as u32 + 1,
                    QS_INPUT | QS_POSTMESSAGE | QS_SENDMESSAGE,
                );
            }
        }
    }

    /// How many timer messages [`queue_keys`] has held back so far.
    fn timers_held() -> u64 {
        TIMERS_HELD.with(Cell::get)
    }

    /// The text service's counters that say who drew the list of
    /// suggestions: a key itself (`late`: only when the list has waited
    /// too long for its timer), or the timer (`timers`) after keys left it
    /// to it (`deferred`).
    #[derive(Clone, Copy)]
    struct ListCounts {
        drawn: u64,
        deferred: u64,
        late: u64,
        timers: u64,
    }

    impl ListCounts {
        fn now() -> ListCounts {
            ListCounts {
                drawn: counter("suggestions_shown"),
                deferred: counter("lists_deferred"),
                late: counter("lists_late"),
                timers: counter("list_timers"),
            }
        }

        /// What happened since `before`.
        fn since(self, before: ListCounts) -> ListCounts {
            ListCounts {
                drawn: self.drawn.saturating_sub(before.drawn),
                deferred: self.deferred.saturating_sub(before.deferred),
                late: self.late.saturating_sub(before.late),
                timers: self.timers.saturating_sub(before.timers),
            }
        }

        /// Nothing was drawn and no timer went off: the keys were handled
        /// as one burst.
        fn burst(self) -> bool {
            self.drawn == 0 && self.timers == 0
        }

        fn said(self) -> String {
            format!(
                "drawn {} time(s), keys that drew it themselves {}, keys that left it to the \
                 timer {}, the timer went off {} time(s)",
                self.drawn, self.late, self.deferred, self.timers
            )
        }
    }

    /// How the probe hands keys over when nothing else is to be handled
    /// between them: no timer, no painting.
    enum Hand {
        /// To the framework's keystroke manager, as the message loop of an
        /// application that speaks the framework does ([`hand_key`]). The
        /// rich edit control.
        Direct(ITfKeystrokeMgr),
        /// Through the input queue ([`queue_keys`]). The plain edit
        /// control, which takes its keys through IMM32.
        Queued,
    }

    impl Hand {
        /// The way for the control of `kind` (`richedit` or `edit`).
        fn for_kind(kind: &str, keys: Option<ITfKeystrokeMgr>) -> Option<Hand> {
            if kind == "edit" {
                Some(Hand::Queued)
            } else {
                keys.map(Hand::Direct)
            }
        }

        /// Hands one key over, pressed and released. Returns whether the
        /// text service consumed it, and how long the press and the release
        /// took. Queued, the first is the time from putting the key in the
        /// queue until both had been handled, and the second zero.
        fn key(&self, vk: u16) -> (bool, Duration, Duration) {
            match self {
                Hand::Direct(keys) => hand_key(keys, vk),
                Hand::Queued => {
                    let started = Instant::now();
                    let (consumed, arrived) = queue_keys(&[vk]);
                    (consumed == 1 && arrived, started.elapsed(), Duration::ZERO)
                }
            }
        }

        /// Hands `vks` over, one after the other with nothing in between;
        /// whether the text service consumed every one. Every key is
        /// handed over, even after one that was not consumed.
        fn keys(&self, vks: &[u16]) -> bool {
            match self {
                Hand::Direct(keys) => {
                    vks.iter()
                        .map(|&vk| hand_key(keys, vk).0)
                        .filter(|eaten| !eaten)
                        .count()
                        == 0
                }
                Hand::Queued => queue_keys(vks) == (vks.len(), true),
            }
        }

        /// The keys of a lower-case word.
        fn word(&self, word: &str) -> bool {
            let vks: Vec<u16> = word
                .chars()
                .map(|c| c.to_ascii_uppercase() as u16)
                .collect();
            self.keys(&vks)
        }
    }

    /// Where the candidate window, which also lists the suggestions, is on
    /// screen; an empty rectangle if there is none.
    fn list_rect() -> RECT {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        let mut rectangle = RECT::default();
        // SAFETY: the class name is NUL-terminated; the rectangle is valid
        // for writes.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            if !window.is_null() {
                GetWindowRect(window, &mut rectangle);
            }
        }
        rectangle
    }

    /// Pumps messages until `condition` holds or `timeout` has passed.
    fn wait_for(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + timeout;
        loop {
            pump(Duration::from_millis(10));
            if condition() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
        }
    }

    fn key_event(vk: u16, up: bool) {
        let input = key_input(vk, up);
        // SAFETY: the structure is fully initialized and its size passed.
        unsafe {
            SendInput(1, &input, size_of::<INPUT>() as i32);
        }
    }

    /// A key pressed or released, as `SendInput` takes it.
    fn key_input(vk: u16, up: bool) -> INPUT {
        // The arrow keys and their neighbours are "extended" keys on a
        // real keyboard; without the flag they are the number pad's, which
        // Shift treats differently.
        let extended = if (0x21..=0x28).contains(&vk) || vk == VK_DELETE {
            KEYEVENTF_EXTENDEDKEY
        } else {
            0
        };
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    // SAFETY: no pointers involved.
                    wScan: unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16,
                    dwFlags: extended | if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    /// Presses and releases a key, and lets it take effect.
    fn press(vk: u16) {
        key_event(vk, false);
        pump(Duration::from_millis(10));
        key_event(vk, true);
        pump(KEY_PAUSE);
    }

    /// Presses a key while a modifier is held.
    fn chord(modifier: u16, vk: u16) {
        key_event(modifier, false);
        pump(Duration::from_millis(10));
        key_event(vk, false);
        pump(Duration::from_millis(10));
        key_event(vk, true);
        pump(Duration::from_millis(10));
        key_event(modifier, true);
        pump(KEY_PAUSE);
    }

    /// Whether this thread is walking a menu with the keyboard: what a
    /// window falls into when Alt is released and nothing took the key
    /// pressed with it.
    fn in_menu_mode() -> bool {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure is initialized with its size.
        unsafe {
            GetGUIThreadInfo(GetCurrentThreadId(), &mut info) != 0
                && info.flags & (GUI_INMENUMODE | GUI_SYSTEMMENUMODE) != 0
        }
    }

    /// Closes the menu this thread has open, if any. A key that is left to
    /// the application can open one (Shift+F10 is a context menu's), and the
    /// menu's own loop, inside the dispatching of that key, then waits for
    /// the user for ever: a timer runs this in it.
    unsafe extern "system" fn close_menu(_window: HWND, _message: u32, _id: usize, _time: u32) {
        // SAFETY: no preconditions; without a menu it does nothing.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::EndMenu();
        }
    }

    /// The arrangement of the kana of the Japanese layout this thread has:
    /// a Japanese keyboard's if the layout has its ろ and ¥ keys.
    fn layout_arrangement() -> kana_input::Arrangement {
        // SAFETY: plain queries of the keyboard layout.
        let (ro, yen) = unsafe {
            (
                MapVirtualKeyW(0x73, MAPVK_VSC_TO_VK),
                MapVirtualKeyW(0x7D, MAPVK_VSC_TO_VK),
            )
        };
        if ro == u32::from(VK_OEM_102) && yen == u32::from(VK_OEM_5) {
            kana_input::Arrangement::Jis
        } else {
            kana_input::Arrangement::Us
        }
    }

    /// What the keyboard layout types for a key with the kana lock on, and
    /// the key's virtual-key code.
    fn layout_kana(scan: u32, shift: bool) -> (u32, Option<char>) {
        // SAFETY: plain queries with buffers of the sizes passed.
        unsafe {
            let vk = MapVirtualKeyW(scan, MAPVK_VSC_TO_VK);
            let mut state = [0u8; 256];
            state[usize::from(VK_KANA)] = 0x81;
            if shift {
                state[usize::from(VK_SHIFT)] = 0x80;
            }
            let mut units = [0u16; 8];
            let count = ToUnicode(
                vk,
                scan,
                state.as_ptr(),
                units.as_mut_ptr(),
                units.len() as i32,
                1 << 2,
            );
            (
                vk,
                (count == 1)
                    .then(|| char::from_u32(u32::from(units[0])))
                    .flatten(),
            )
        }
    }

    /// Types lower-case letters and digits.
    fn type_text(text: &str) {
        for c in text.chars() {
            assert!(c.is_ascii_lowercase() || c.is_ascii_digit());
            press(c.to_ascii_uppercase() as u16);
        }
    }

    /// Types a character with the key the keyboard layout has it on,
    /// with Shift if it takes it. False if the layout has no key for it.
    fn type_symbol(c: char) -> bool {
        // SAFETY: a plain query of the keyboard layout.
        let found = unsafe { VkKeyScanW(c as u16) };
        if found == -1 {
            return false;
        }
        let vk = (found & 0xFF) as u16;
        match (found >> 8) & 0xFF {
            0 => press(vk),
            1 => chord(VK_SHIFT, vk),
            _ => return false,
        }
        true
    }

    fn text_of(control: HWND) -> String {
        // SAFETY: the buffer is as long as announced.
        unsafe {
            let len = GetWindowTextLengthW(control).max(0) as usize;
            let mut buffer = vec![0u16; len + 1];
            let copied = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32);
            String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
        }
    }

    /// Gives the control `text` and selects `from..to` of it (UTF-16
    /// units; `to` -1 is the end), as the user would with the mouse.
    fn put_text(control: HWND, text: &str, from: isize, to: isize) {
        // SAFETY: a NUL-terminated string, and a message to our own
        // control.
        unsafe {
            SetWindowTextW(control, wide(text).as_ptr());
            SendMessageW(control, EM_SETSEL, from as WPARAM, to as LPARAM);
        }
        pump(Duration::from_millis(100));
    }

    /// `CHARFORMATW` of richedit.h, which the bindings used do not have:
    /// as far as the probe sets and reads it (bold and italic).
    #[repr(C)]
    struct CharFormat {
        size: u32,
        mask: u32,
        effects: u32,
        height: i32,
        offset: i32,
        color: u32,
        charset: u8,
        pitch_and_family: u8,
        face: [u16; 32],
    }

    impl CharFormat {
        fn new(mask: u32, effects: u32) -> Self {
            CharFormat {
                size: size_of::<CharFormat>() as u32,
                mask,
                effects,
                height: 0,
                offset: 0,
                color: 0,
                charset: 0,
                pitch_and_family: 0,
                face: [0; 32],
            }
        }
    }

    /// Makes `from..to` (UTF-16 units) of a rich edit control plain,
    /// bold or italic.
    fn set_effects(control: HWND, from: isize, to: isize, effects: u32) {
        let format = CharFormat::new(CFM_BOLD | CFM_ITALIC, effects);
        // SAFETY: messages to our own control; the structure is
        // initialized with its size and outlives the call.
        unsafe {
            SendMessageW(control, EM_SETSEL, from as WPARAM, to as LPARAM);
            SendMessageW(
                control,
                EM_SETCHARFORMAT,
                SCF_SELECTION,
                &format as *const CharFormat as LPARAM,
            );
        }
    }

    /// The bold and italic of each UTF-16 unit of a rich edit control:
    /// `.` plain, `b` bold, `i` italic, `B` both. Moves the selection.
    fn effects_of(control: HWND) -> String {
        let units = text_of(control).encode_utf16().count();
        (0..units)
            .map(|at| {
                let mut format = CharFormat::new(0, 0);
                // SAFETY: messages to our own control; the structure is
                // initialized with its size and valid for writes.
                unsafe {
                    SendMessageW(control, EM_SETSEL, at as WPARAM, (at + 1) as LPARAM);
                    SendMessageW(
                        control,
                        EM_GETCHARFORMAT,
                        SCF_SELECTION,
                        &mut format as *mut CharFormat as LPARAM,
                    );
                }
                match (
                    format.effects & CFE_BOLD != 0,
                    format.effects & CFE_ITALIC != 0,
                ) {
                    (false, false) => '.',
                    (true, false) => 'b',
                    (false, true) => 'i',
                    (true, true) => 'B',
                }
            })
            .collect()
    }

    /// Types `letter` at the end of a rich edit control as an edit the
    /// control can undo, and closes it, so that nothing that comes after
    /// is merged into it: the history that a reconversion must leave
    /// alone.
    fn type_undoable(control: HWND, letter: &str) {
        let units = text_of(control).encode_utf16().count();
        // SAFETY: messages to our own control; the string is
        // NUL-terminated and outlives the call.
        unsafe {
            SendMessageW(control, EM_SETSEL, units as WPARAM, units as LPARAM);
            SendMessageW(control, EM_REPLACESEL, 1, wide(letter).as_ptr() as LPARAM);
            SendMessageW(control, EM_STOPGROUPTYPING, 0, 0);
        }
        pump(Duration::from_millis(50));
    }

    /// Whether the control has something to undo, then what undoing
    /// once leaves: its text and its formatting.
    fn undo_once(control: HWND) -> (bool, String, String) {
        // SAFETY: messages to our own control.
        let undoable = unsafe { SendMessageW(control, EM_CANUNDO, 0, 0) } != 0;
        if undoable {
            // SAFETY: as above.
            unsafe {
                SendMessageW(control, EM_UNDO, 0, 0);
            }
            pump(Duration::from_millis(100));
        }
        (undoable, text_of(control), effects_of(control))
    }

    /// Whether the candidate window comes up within a few seconds.
    fn list_shown() -> bool {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        wait_for(Duration::from_secs(3), || {
            // SAFETY: the class name is NUL-terminated.
            unsafe {
                let window = FindWindowW(class.as_ptr(), null());
                !window.is_null() && IsWindowVisible(window) != 0
            }
        })
    }

    /// The diagnostics of the tsubame DLL loaded into this process, if it
    /// is loaded.
    fn diagnostics() -> Option<String> {
        // SAFETY: the names are NUL-terminated; the function has the
        // signature documented in the DLL (`dll::TsubameDiagnostics`); the
        // buffer is as long as announced.
        unsafe {
            let module = GetModuleHandleW(wide(DLL_NAME).as_ptr());
            if module.is_null() {
                return None;
            }
            let function = GetProcAddress(module, c"TsubameDiagnostics".as_ptr().cast())?;
            let function: Diagnostics = core::mem::transmute(function);
            let mut buffer = vec![0u16; 16 * 1024];
            let len = function(buffer.as_mut_ptr(), buffer.len() as u32) as usize;
            Some(String::from_utf16_lossy(
                &buffer[..len.min(buffer.len() - 1)],
            ))
        }
    }

    fn diagnostic(name: &str) -> Option<String> {
        let report = diagnostics()?;
        let prefix = format!("{name}=");
        report
            .split_whitespace()
            .find_map(|item| item.strip_prefix(&prefix).map(str::to_string))
    }

    fn counter(name: &str) -> u64 {
        diagnostic(&format!("count.{name}"))
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
    }

    /// Every counter of the text service in this process, by name.
    fn counters() -> Vec<(String, u64)> {
        let Some(report) = diagnostics() else {
            return Vec::new();
        };
        report
            .split_whitespace()
            .filter_map(|item| {
                let (name, value) = item.strip_prefix("count.")?.split_once('=')?;
                Some((name.to_string(), value.parse().ok()?))
            })
            .collect()
    }

    /// The counters that differ between `before` and `after`, with the
    /// difference.
    fn counted(before: &[(String, u64)], after: &[(String, u64)]) -> String {
        let changes: Vec<String> = after
            .iter()
            .filter_map(|(name, now)| {
                let was = before
                    .iter()
                    .find_map(|(other, was)| (other == name).then_some(*was))
                    .unwrap_or(0);
                (*now != was).then(|| format!("{name} {:+}", i128::from(*now) - i128::from(was)))
            })
            .collect();
        if changes.is_empty() {
            "nothing".to_string()
        } else {
            changes.join(", ")
        }
    }

    unsafe extern "system" fn window_procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: forwarding the message as received.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// The probe's own access to the Text Services Framework of its
    /// thread: the same thread manager the controls and the text service
    /// use, reached the way an application reaches it.
    struct Framework {
        manager: ITfThreadMgr,
        client: u32,
    }

    /// An edit session of the probe's own, which does `work` while it has
    /// the document locked.
    struct Busy {
        work: fn() -> u64,
        result: Cell<Option<u64>>,
    }

    impl ComClass for Busy {
        type Vtbl = ITfEditSessionVtbl;
        const VTBL: &'static ITfEditSessionVtbl = &ITfEditSessionVtbl {
            base: IUnknownVtbl {
                QueryInterface: object_query_interface::<Busy>,
                AddRef: object_add_ref::<Busy>,
                Release: object_release::<Busy>,
            },
            DoEditSession: busy_session,
        };
        const IIDS: &'static [GUID] = &[ITfEditSession::IID];
    }

    unsafe extern "system" fn busy_session(this: *mut c_void, _ec: u32) -> HRESULT {
        // SAFETY: the framework calls this with the object it was given,
        // which the probe keeps alive until the session has run.
        let busy = unsafe { object_data::<Busy>(this) };
        busy.result.set(Some((busy.work)()));
        0
    }

    /// An edit session of the probe's own that takes the selection of a
    /// document, as an application does before it asks for a
    /// reconversion.
    struct Grab {
        context: ITfContext,
        range: Cell<Option<ITfRange>>,
        done: Cell<bool>,
    }

    impl ComClass for Grab {
        type Vtbl = ITfEditSessionVtbl;
        const VTBL: &'static ITfEditSessionVtbl = &ITfEditSessionVtbl {
            base: IUnknownVtbl {
                QueryInterface: object_query_interface::<Grab>,
                AddRef: object_add_ref::<Grab>,
                Release: object_release::<Grab>,
            },
            DoEditSession: grab_session,
        };
        const IIDS: &'static [GUID] = &[ITfEditSession::IID];
    }

    unsafe extern "system" fn grab_session(this: *mut c_void, ec: u32) -> HRESULT {
        // SAFETY: the framework calls this with the object it was given,
        // which the probe keeps alive until the session has run.
        let grab = unsafe { object_data::<Grab>(this) };
        let mut selection = TF_SELECTION::default();
        let mut fetched = 0;
        // SAFETY: there is room for the one selection asked for; a
        // returned range comes with a reference for us.
        unsafe {
            let hr = grab.context.GetSelection(
                ec,
                TF_DEFAULT_SELECTION,
                1,
                &mut selection,
                &mut fetched,
            );
            let range = ITfRange::from_raw(selection.range);
            if hr >= 0 && fetched == 1 {
                grab.range.set(range);
            }
        }
        grab.done.set(true);
        0
    }

    /// What an [`Experiment`] does with the selection, given the edit
    /// cookie; it says what happened.
    type Work = Box<dyn Fn(u32, &ITfRange) -> String>;

    /// A read-write edit session of the probe's own that does `work` with
    /// the selection of a document, as another text service could: to see
    /// what the control itself does with what a text service writes.
    struct Experiment {
        context: ITfContext,
        work: Work,
        result: Cell<Option<String>>,
        done: Cell<bool>,
    }

    impl ComClass for Experiment {
        type Vtbl = ITfEditSessionVtbl;
        const VTBL: &'static ITfEditSessionVtbl = &ITfEditSessionVtbl {
            base: IUnknownVtbl {
                QueryInterface: object_query_interface::<Experiment>,
                AddRef: object_add_ref::<Experiment>,
                Release: object_release::<Experiment>,
            },
            DoEditSession: experiment_session,
        };
        const IIDS: &'static [GUID] = &[ITfEditSession::IID];
    }

    unsafe extern "system" fn experiment_session(this: *mut c_void, ec: u32) -> HRESULT {
        // SAFETY: the framework calls this with the object it was given,
        // which the probe keeps alive until the session has run.
        let experiment = unsafe { object_data::<Experiment>(this) };
        let mut selection = TF_SELECTION::default();
        let mut fetched = 0;
        // SAFETY: there is room for the one selection asked for; a
        // returned range comes with a reference for us.
        let said = unsafe {
            let hr = experiment.context.GetSelection(
                ec,
                TF_DEFAULT_SELECTION,
                1,
                &mut selection,
                &mut fetched,
            );
            match ITfRange::from_raw(selection.range) {
                Some(range) if hr >= 0 && fetched == 1 => (experiment.work)(ec, &range),
                _ => format!("the selection could not be read: {}", hex(hr)),
            }
        };
        experiment.result.set(Some(said));
        experiment.done.set(true);
        0
    }

    /// The text of `range`, as code points.
    fn range_text(ec: u32, range: &ITfRange) -> String {
        let mut text = [0u16; 64];
        let mut got = 0u32;
        // SAFETY: the buffer is valid for the length passed; flags 0 do
        // not move the range.
        let hr = unsafe { range.GetText(ec, 0, text.as_mut_ptr(), text.len() as u32, &mut got) };
        if hr < 0 {
            return format!("unreadable ({})", hex(hr));
        }
        code_points(&String::from_utf16_lossy(
            &text[..(got as usize).min(text.len())],
        ))
    }

    /// Types `neko` and Enter, and says how many edit sessions the text
    /// service was given meanwhile.
    fn type_while_locked() -> u64 {
        let before = counter("edit_sessions");
        type_text("neko");
        press(VK_RETURN);
        counter("edit_sessions") - before
    }

    impl Framework {
        fn open() -> Result<Framework, String> {
            type GetThreadMgr = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
            // The thread manager the controls already use, if msctf.dll
            // hands it out; else what creating one gives (the framework
            // keeps one per thread).
            // SAFETY: the names are NUL-terminated; the function has the
            // signature documented in msctf.h (one out-pointer), and the
            // pointer it returns comes with a reference for us.
            let existing = unsafe {
                let module = GetModuleHandleW(wide("msctf.dll").as_ptr());
                if module.is_null() {
                    None
                } else {
                    GetProcAddress(module, c"TF_GetThreadMgr".as_ptr().cast()).and_then(
                        |function| {
                            let function: GetThreadMgr = core::mem::transmute(function);
                            let mut raw = null_mut();
                            if function(&mut raw) < 0 {
                                None
                            } else {
                                ITfThreadMgr::from_raw(raw)
                            }
                        },
                    )
                }
            };
            let manager = match existing {
                Some(manager) => manager,
                None => create_instance(&CLSID_TF_ThreadMgr)
                    .map_err(|hr| format!("no thread manager: {}", hex(hr)))?,
            };
            let mut client = 0;
            // SAFETY: the out-pointer is valid.
            let hr = unsafe { manager.Activate(&mut client) };
            if hr < 0 {
                return Err(format!(
                    "the thread manager gave no client identifier: {}",
                    hex(hr)
                ));
            }
            Ok(Framework { manager, client })
        }

        fn compartment(&self, id: &GUID) -> Option<ITfCompartment> {
            let manager = self.manager.cast::<ITfCompartmentMgr>().ok()?;
            let mut raw = null_mut();
            // SAFETY: the identifier and out-pointer are valid; the
            // compartment comes with a reference for us.
            unsafe {
                if manager.GetCompartment(id, &mut raw) < 0 {
                    return None;
                }
                ITfCompartment::from_raw(raw)
            }
        }

        /// The number in a compartment of the thread; `None` if nobody has
        /// set it.
        fn number(&self, id: &GUID) -> Option<i32> {
            let compartment = self.compartment(id)?;
            let mut value = VARIANT::default();
            // SAFETY: the VARIANT is initialized and cleared after use.
            unsafe {
                let hr = compartment.GetValue(&mut value);
                let number = variant_as_i32(&value);
                VariantClear(&mut value);
                if hr == 0 { number } else { None }
            }
        }

        fn set_number(&self, id: &GUID, number: i32) -> bool {
            let Some(compartment) = self.compartment(id) else {
                return false;
            };
            let value = variant_i32(number);
            // SAFETY: the VARIANT holds a plain integer and outlives the
            // call.
            unsafe { compartment.SetValue(self.client, &value) >= 0 }
        }

        /// The document that has the focus on this thread, as the
        /// framework knows it.
        fn focused_document(&self) -> Option<ITfContext> {
            let mut raw = null_mut();
            // SAFETY: the out-pointers are valid; what they receive comes
            // with a reference for us.
            unsafe {
                if self.manager.GetFocus(&mut raw) < 0 {
                    return None;
                }
                let documents = ITfDocumentMgr::from_raw(raw)?;
                let mut raw = null_mut();
                if documents.GetTop(&mut raw) < 0 {
                    return None;
                }
                ITfContext::from_raw(raw)
            }
        }

        /// The selection of `context`, read in an edit session of the
        /// probe's own.
        fn selection(&self, context: &ITfContext) -> Option<ITfRange> {
            let session = new_object(Grab {
                context: context.clone(),
                range: Cell::new(None),
                done: Cell::new(false),
            });
            let mut granted = -1;
            // SAFETY: `session` is a live ITfEditSession that outlives the
            // call and the wait below; `granted` is valid for writes.
            unsafe {
                let hr = context.RequestEditSession(
                    self.client,
                    session,
                    TF_ES_ASYNCDONTCARE | TF_ES_READ,
                    &mut granted,
                );
                if hr < 0 || granted < 0 {
                    object_release::<Grab>(session);
                    return None;
                }
                let grab = object_data::<Grab>(session);
                wait_for(Duration::from_secs(5), || grab.done.get());
                let range = grab.range.take();
                object_release::<Grab>(session);
                range
            }
        }

        /// The reconversion function of a function provider: tsubame's
        /// own (by its class), or the system's.
        fn reconversion(&self, provider: &GUID) -> Result<ITfFnReconversion, String> {
            let mut raw = null_mut();
            // SAFETY: the identifiers and out-pointers are valid; what is
            // returned comes with a reference for us.
            unsafe {
                let hr = self.manager.GetFunctionProvider(provider, &mut raw);
                let provider = ITfFunctionProvider::from_raw(raw)
                    .filter(|_| hr >= 0)
                    .ok_or_else(|| format!("no function provider: {}", hex(hr)))?;
                let mut raw = null_mut();
                let hr =
                    provider.GetFunction(&GUID::from_u128(0), &ITfFnReconversion::IID, &mut raw);
                ITfFnReconversion::from_raw(raw)
                    .filter(|_| hr >= 0)
                    .ok_or_else(|| format!("no reconversion function: {}", hex(hr)))
            }
        }

        /// Runs `work` inside an edit session of the probe's own on
        /// `context`: while it runs the document is locked, as it is in an
        /// application that is busy with it. `write` asks for the lock
        /// that excludes everybody. Returns what `work` returns, or `None`
        /// if the session was not granted in time.
        fn while_locked(
            &self,
            context: &ITfContext,
            write: bool,
            work: fn() -> u64,
        ) -> Option<u64> {
            let session = new_object(Busy {
                work,
                result: Cell::new(None),
            });
            let mut granted = -1;
            let flags = TF_ES_ASYNCDONTCARE | if write { TF_ES_READWRITE } else { TF_ES_READ };
            // SAFETY: `session` is a live ITfEditSession that outlives the
            // call and the wait below (our reference is released after
            // them); `granted` is valid for writes.
            unsafe {
                let hr = context.RequestEditSession(self.client, session, flags, &mut granted);
                if hr < 0 || granted < 0 {
                    object_release::<Busy>(session);
                    return None;
                }
                // Granted at once, or when the application gets to it.
                let busy = object_data::<Busy>(session);
                wait_for(Duration::from_secs(5), || busy.result.get().is_some());
                let result = busy.result.get();
                object_release::<Busy>(session);
                result
            }
        }

        /// Runs `work` on the selection of `context` in a read-write edit
        /// session of the probe's own ([`Experiment`]); what it says, or
        /// why it did not run.
        fn experiment(
            &self,
            context: &ITfContext,
            work: impl Fn(u32, &ITfRange) -> String + 'static,
        ) -> String {
            let session = new_object(Experiment {
                context: context.clone(),
                work: Box::new(work),
                result: Cell::new(None),
                done: Cell::new(false),
            });
            let mut granted = -1;
            // SAFETY: `session` is a live ITfEditSession that outlives the
            // call and the wait below; `granted` is valid for writes.
            unsafe {
                let hr = context.RequestEditSession(
                    self.client,
                    session,
                    TF_ES_ASYNCDONTCARE | TF_ES_READWRITE,
                    &mut granted,
                );
                if hr < 0 || granted < 0 {
                    object_release::<Experiment>(session);
                    return format!("no edit session: {}, {}", hex(hr), hex(granted));
                }
                let experiment = object_data::<Experiment>(session);
                wait_for(Duration::from_secs(5), || experiment.done.get());
                let said = experiment.result.take();
                object_release::<Experiment>(session);
                said.unwrap_or_else(|| "the session did not run".to_string())
            }
        }

        /// The item of the thread's language bar that shows the input
        /// mode: the one the taskbar's input indicator draws.
        fn mode_button(&self) -> Result<ITfLangBarItemButton, String> {
            type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
            let bar = match self.manager.cast::<ITfLangBarItemMgr>() {
                Ok(bar) => bar,
                // SAFETY: as in `open`.
                Err(_) => unsafe {
                    let module = GetModuleHandleW(wide("msctf.dll").as_ptr());
                    let function = (!module.is_null())
                        .then(|| GetProcAddress(module, c"TF_CreateLangBarItemMgr".as_ptr().cast()))
                        .flatten()
                        .ok_or("no language bar item manager")?;
                    let function: Create = core::mem::transmute(function);
                    let mut raw = null_mut();
                    if function(&mut raw) < 0 {
                        return Err("no language bar item manager".into());
                    }
                    ITfLangBarItemMgr::from_raw(raw).ok_or("no language bar item manager")?
                },
            };
            let mut raw = null_mut();
            // SAFETY: the identifier and out-pointer are valid; the item
            // comes with a reference for us.
            let item = unsafe {
                let hr = bar.GetItem(&GUID_LBI_INPUTMODE, &mut raw);
                if hr != 0 {
                    return Err(format!(
                        "the language bar has no input mode item: {}",
                        hex(hr)
                    ));
                }
                IUnknown::from_raw(raw).ok_or("the language bar has no input mode item")?
            };
            item.cast::<ITfLangBarItemButton>()
                .map_err(|hr| format!("the input mode item is not a button: {}", hex(hr)))
        }
    }

    impl Drop for Framework {
        fn drop(&mut self) {
            // SAFETY: balances the `Activate` in `open`.
            unsafe {
                self.manager.Deactivate();
            }
        }
    }

    /// The pixels of an icon.
    struct Picture {
        size: i32,
        /// Pixels that are not fully transparent.
        drawn: usize,
        pixels: Vec<u8>,
    }

    fn icon_picture(icon: HICON) -> Option<Picture> {
        // SAFETY: plain GDI calls; the buffer has the size the header
        // announces; the two bitmaps `GetIconInfo` creates are deleted.
        unsafe {
            let mut info = ICONINFO::default();
            if GetIconInfo(icon, &mut info) == 0 {
                return None;
            }
            let mut bitmap = BITMAP::default();
            let read = GetObjectW(
                info.hbmColor,
                size_of::<BITMAP>() as i32,
                (&raw mut bitmap).cast(),
            );
            let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
            let mut lines = 0;
            let mut pixels = Vec::new();
            if read != 0 && width > 0 && height > 0 {
                pixels = vec![0u8; width as usize * height as usize * 4];
                let mut header = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let screen = GetDC(null_mut());
                lines = GetDIBits(
                    screen,
                    info.hbmColor,
                    0,
                    height as u32,
                    pixels.as_mut_ptr().cast(),
                    &mut header,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(null_mut(), screen);
            }
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
            if lines == 0 {
                return None;
            }
            let drawn = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[3] != 0)
                .count();
            Some(Picture {
                size: width,
                drawn,
                pixels,
            })
        }
    }

    /// What the host of this process's kind keeps for the user, asked over
    /// a connection of the probe's own.
    fn user_data() -> Option<UserDataStatus> {
        let client = Client::connect(&Endpoint::new(), ClientOptions::default()).ok()?;
        client.user_data().ok()
    }

    /// Live conversion's settings, each with its value if the user set it
    /// (`None`: the default).
    type LiveSettings = Vec<(&'static str, Option<String>)>;

    /// The live conversion settings of the host of this process's kind.
    fn live_settings() -> Option<LiveSettings> {
        let client = Client::connect(&Endpoint::new(), ClientOptions::default()).ok()?;
        [LIVE, LIVE_PRESET, LIVE_POLICY, LIVE_ENTER]
            .into_iter()
            .map(|name| {
                let setting = client.setting(name).ok()?;
                Some((name, setting.user_set.then_some(setting.value)))
            })
            .collect()
    }

    /// The setting `live` of the host of this process's kind: its value, and
    /// whether the user set it.
    fn live_switch() -> Option<(String, bool)> {
        user_setting(LIVE)
    }

    /// One of the user's settings in the host of this process's kind: its
    /// value, and whether the user set it.
    fn user_setting(name: &str) -> Option<(String, bool)> {
        let client = Client::connect(&Endpoint::new(), ClientOptions::default()).ok()?;
        let setting = client.setting(name).ok()?;
        Some((setting.value, setting.user_set))
    }

    /// Sets the live conversion settings of the host of this process's
    /// kind, as `tsubame settings set` does; `None` puts one back to its
    /// default.
    fn set_live(settings: &LiveSettings) -> bool {
        Client::connect(&Endpoint::new(), ClientOptions::default()).is_ok_and(|client| {
            settings.iter().all(|(name, value)| {
                client
                    .set_setting(name, value.as_deref().unwrap_or(""))
                    .is_ok()
            })
        })
    }

    /// How the user's suggestions are set in the host of this process's
    /// kind.
    fn suggestion_settings() -> Option<Suggest> {
        let client = Client::connect(&Endpoint::new(), ClientOptions::default()).ok()?;
        // A host that cannot say has no settings to read.
        client.setting(SUGGEST_SHOW).ok()?;
        Some(Suggest::read(|name| {
            client.setting(name).ok().map(|setting| setting.value)
        }))
    }

    /// Switches private mode (the user's setting `private`) in the host of
    /// this process's kind, as the settings window does.
    fn set_private_mode(on: bool) -> Result<(), String> {
        let client = Client::connect(&Endpoint::new(), ClientOptions::default())
            .map_err(|error| error.to_string())?;
        client
            .set_setting(PRIVATE, if on { "on" } else { "off" })
            .map_err(|error| error.to_string())
    }

    /// Whether the candidate window, which also lists the suggestions, is
    /// on screen.
    fn list_visible() -> bool {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: the class name is NUL-terminated.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            !window.is_null() && IsWindowVisible(window) != 0
        }
    }

    /// Switches learning on or off in the host of this process's kind.
    fn set_learning(on: bool) -> bool {
        Client::connect(&Endpoint::new(), ClientOptions::default())
            .and_then(|client| client.set_learning(on))
            .is_ok()
    }

    /// The command-line tool of the package: next to the probe, or one
    /// directory up (the 32-bit probe has a directory of its own).
    fn command_line_tool() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let directory = exe.parent()?;
        [Some(directory), directory.parent()]
            .into_iter()
            .flatten()
            .map(|directory| directory.join("tsubame.exe"))
            .find(|tool| tool.is_file())
    }

    /// The label of the settings window that says that private mode ended
    /// (`ID_PRIVATE_ENDED` in crates/tsubame-settings/src/win/settings.rs).
    const PRIVATE_ENDED_LABEL: i32 = 96;

    /// The host's record of private mode, in the user's data folder.
    const PRIVATE_RECORD: &str = "private.session";

    /// The visible top-level window of class `class` whose title starts
    /// with `title`.
    fn find_window(class: &str, title: &str) -> Option<HWND> {
        let class = wide(class);
        let mut window: HWND = null_mut();
        loop {
            // SAFETY: the class name is NUL-terminated; `window` is null
            // or a window the previous call returned.
            window = unsafe { FindWindowExW(null_mut(), window, class.as_ptr(), null()) };
            if window.is_null() {
                return None;
            }
            // SAFETY: a window handle; a stale one makes the call fail.
            if unsafe { IsWindowVisible(window) } != 0 && text_of(window).starts_with(title) {
                return Some(window);
            }
        }
    }

    /// The text of control `id` of a window of another program.
    fn dialog_text(window: HWND, id: i32) -> String {
        // SAFETY: the messages are marshalled by the system; the buffer is
        // as long as announced. A window that has gone makes them fail.
        unsafe {
            let control = GetDlgItem(window, id);
            if control.is_null() {
                return String::new();
            }
            let mut len = 0usize;
            SendMessageTimeoutW(
                control,
                WM_GETTEXTLENGTH,
                0,
                0,
                SMTO_ABORTIFHUNG,
                2000,
                &mut len,
            );
            let mut buffer = vec![0u16; len.min(4096) + 1];
            let mut copied = 0usize;
            SendMessageTimeoutW(
                control,
                WM_GETTEXT,
                buffer.len(),
                buffer.as_mut_ptr() as LPARAM,
                SMTO_ABORTIFHUNG,
                2000,
                &mut copied,
            );
            String::from_utf16_lossy(&buffer[..copied.min(buffer.len())])
        }
    }

    /// Closes a dialog of another program as its close box would, and
    /// waits until it has gone.
    fn close_window(class: &str, title: &str) -> bool {
        if let Some(window) = find_window(class, title) {
            // SAFETY: a posted message; a window that has gone ignores it.
            unsafe {
                PostMessageW(window, WM_CLOSE, 0, 0);
            }
        }
        wait_for(Duration::from_secs(10), || {
            find_window(class, title).is_none()
        })
    }

    /// What the menu test saw while the mode button's menu was open.
    #[derive(Default)]
    struct MenuVisit {
        /// The key that ends the visit: an item's access key, or Escape.
        key: u16,
        /// For the screenshot: the probe's window, and where to put it.
        frame: HWND,
        screenshot: Option<PathBuf>,
        /// The items. `None` if no menu was open.
        items: Option<Vec<MenuItem>>,
    }

    /// An item of the mode button's menu, a line having no text.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct MenuItem {
        text: String,
        greyed: bool,
        checked: bool,
    }

    impl MenuItem {
        fn new(text: &str, greyed: bool) -> MenuItem {
            MenuItem {
                text: text.to_string(),
                greyed,
                checked: false,
            }
        }
    }

    thread_local! {
        static MENU_VISIT: std::cell::RefCell<MenuVisit> = std::cell::RefCell::default();
    }

    /// Runs inside the menu's own message loop, once: reads the menu, takes
    /// the screenshot and presses the key. Pumps nothing itself: the key
    /// must reach the menu's loop, not this probe's.
    unsafe extern "system" fn menu_timer(_window: HWND, _message: u32, id: usize, _time: u32) {
        // SAFETY: plain calls on the thread's own timer and menu; the
        // buffers are as long as announced.
        unsafe {
            KillTimer(null_mut(), id);
            let popup = FindWindowW(wide("#32768").as_ptr(), null());
            if popup.is_null() {
                return;
            }
            let menu = SendMessageW(popup, MN_GETHMENU, 0, 0) as HMENU;
            let mut items = Vec::new();
            for position in 0..GetMenuItemCount(menu).max(0) as u32 {
                let mut text = [0u16; 128];
                let len = GetMenuStringW(
                    menu,
                    position,
                    text.as_mut_ptr(),
                    text.len() as i32,
                    MF_BYPOSITION,
                );
                let state = GetMenuState(menu, position, MF_BYPOSITION);
                let text = String::from_utf16_lossy(&text[..len.max(0) as usize]);
                // A separator has no text; whether it counts as greyed
                // does not matter.
                let greyed = !text.is_empty() && state & MF_GRAYED != 0;
                items.push(MenuItem {
                    text,
                    greyed,
                    checked: state & MF_CHECKED != 0,
                });
            }
            let (key, frame, path) = MENU_VISIT.with(|visit| {
                let mut visit = visit.borrow_mut();
                visit.items = Some(items);
                (visit.key, visit.frame, visit.screenshot.clone())
            });
            if let Some(path) = path {
                let mut area = RECT::default();
                GetWindowRect(popup, &mut area);
                let _ = screenshot(frame, Some(area), &path);
            }
            key_event(key, false);
            key_event(key, true);
        }
    }

    /// Where Microsoft Edge is installed, if it is: as the machine's
    /// registry says (App Paths, which only administrators can change), not
    /// environment variables. Any program of the user can set those for the
    /// next elevated program (`HKCU\\Environment`), and an elevated probe
    /// would start whatever `msedge.exe` they pointed at.
    fn edge() -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::Registry::{
            HKEY_LOCAL_MACHINE, RRF_NOEXPAND, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY,
            RRF_SUBKEY_WOW6464KEY, RegGetValueW,
        };
        let key = wide("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\msedge.exe");
        [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY]
            .into_iter()
            .find_map(|view| {
                let mut buffer = [0u16; 1024];
                let mut size = size_of_val(&buffer) as u32;
                // SAFETY: `key` is NUL-terminated and outlives the call (a
                // null value name reads the key's default value); `buffer`
                // has `size` bytes for the string RRF_RT_REG_SZ restricts
                // the result to.
                let status = unsafe {
                    RegGetValueW(
                        HKEY_LOCAL_MACHINE,
                        key.as_ptr(),
                        null(),
                        RRF_RT_REG_SZ | RRF_NOEXPAND | view,
                        null_mut(),
                        buffer.as_mut_ptr().cast(),
                        &mut size,
                    )
                };
                if status != 0 {
                    return None;
                }
                let length = buffer.iter().position(|&unit| unit == 0)?;
                let path = PathBuf::from(OsString::from_wide(&buffer[..length]));
                // Nothing expanded from the environment either.
                let plain = !buffer[..length].contains(&u16::from(b'%'));
                (plain && path.is_absolute() && path.is_file()).then_some(path)
            })
    }

    /// A new directory, of a name no other program can know beforehand,
    /// for files a check writes and then deletes. For an ordinary probe in
    /// the user's temporary directory. For an elevated one, not there: the
    /// user's programs can change that directory, and name another as it
    /// (`TEMP` in `HKCU\\Environment`), and so turn what the probe writes
    /// or deletes there into another file, with an administrator's rights.
    /// So under Windows' own temporary directory, where they can create but
    /// not rename or delete, with an access list of SYSTEM and
    /// Administrators only.
    fn scratch_dir(stem: &str) -> Result<PathBuf, String> {
        use std::hash::{BuildHasher, Hasher};
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
        use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
        let random = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        let name = format!("{stem}-{}-{random:016x}", std::process::id());
        if integrity_level().is_some_and(|level| level < 0x3000) {
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
            return Ok(dir);
        }
        let mut windows = [0u16; 260];
        // SAFETY: the buffer has room for the number of units passed.
        let length =
            unsafe { GetSystemWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) };
        if length == 0 || length as usize >= windows.len() {
            return Err("where Windows is: unknown".into());
        }
        let dir = PathBuf::from(String::from_utf16_lossy(&windows[..length as usize]))
            .join("Temp")
            .join(name);
        let sddl = wide("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
        let path = wide(&dir.to_string_lossy());
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: the strings are NUL-terminated and outlive the calls; the
        // descriptor the system allocates is freed once, after its use.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(format!(
                    "an access list: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            // Fails if anything is there already: never someone else's.
            let made = CreateDirectoryW(path.as_ptr(), &attributes) != 0;
            let error = std::io::Error::last_os_error();
            LocalFree(descriptor);
            if !made {
                return Err(format!("{}: {error}", dir.display()));
            }
        }
        Ok(dir)
    }

    thread_local! {
        /// The program the probe waited longest for, and how long.
        static SLOWEST: Cell<(Duration, &'static str)> =
            const { Cell::new((Duration::ZERO, "")) };
    }

    /// Runs a program to its end while this thread goes on handling the
    /// messages of its windows, and says how long it took: the probe's
    /// window stays the window of an application that is responding, which
    /// is what the text service is written for.
    fn run_pumping(
        name: &'static str,
        command: &mut std::process::Command,
    ) -> (Option<std::process::ExitStatus>, Duration) {
        let started = Instant::now();
        let status = match command.spawn() {
            Ok(mut child) => loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Some(status),
                    Ok(None) => pump(Duration::from_millis(5)),
                    Err(_) => break None,
                }
            },
            Err(_) => None,
        };
        let took = started.elapsed();
        SLOWEST.with(|slowest| {
            if took > slowest.get().0 {
                slowest.set((took, name));
            }
        });
        (status, took)
    }

    /// Runs a program quietly to its end, handling messages meanwhile.
    /// Whether it succeeded.
    fn succeeds(name: &'static str, command: &mut std::process::Command) -> bool {
        let command = command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        run_pumping(name, command)
            .0
            .is_some_and(|status| status.success())
    }

    /// The programs that run, as (id, parent's id, program).
    fn processes() -> Vec<(u32, u32, String)> {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        let mut found = Vec::new();
        // SAFETY: a snapshot of this moment, closed below; the entry's size
        // is set as the calls require.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return found;
            }
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            while more {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(entry.szExeFile.len());
                found.push((
                    entry.th32ProcessID,
                    entry.th32ParentProcessID,
                    String::from_utf16_lossy(&entry.szExeFile[..len]),
                ));
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        found
    }

    /// The files of the modules loaded in the process `pid`, its program
    /// first. A 32-bit program sees only the 32-bit modules of another.
    fn modules_of(pid: u32) -> Result<Vec<String>, String> {
        use windows_sys::Win32::Foundation::{ERROR_BAD_LENGTH, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW,
            TH32CS_SNAPMODULE,
        };
        let mut snapshot = INVALID_HANDLE_VALUE;
        // A process that is loading a module at that moment is answered
        // with ERROR_BAD_LENGTH; asking again is what Microsoft advises.
        for _ in 0..10 {
            // SAFETY: a snapshot of this moment, closed below.
            snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
            if snapshot != INVALID_HANDLE_VALUE
                || std::io::Error::last_os_error().raw_os_error() != Some(ERROR_BAD_LENGTH as i32)
            {
                break;
            }
        }
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(format!(
                "its modules could not be listed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut found = Vec::new();
        // SAFETY: the snapshot is live until it is closed at the end; the
        // entry's size is set as the calls require.
        unsafe {
            let mut entry = MODULEENTRY32W {
                dwSize: size_of::<MODULEENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Module32FirstW(snapshot, &mut entry) != 0;
            while more {
                let len = entry
                    .szExePath
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(entry.szExePath.len());
                found.push(String::from_utf16_lossy(&entry.szExePath[..len]));
                more = Module32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        Ok(found)
    }

    /// Watches the programs every 10 ms until `watching` is cleared, and
    /// returns the engine hosts that appeared meanwhile that this process
    /// did not start, each as "id from the parent's program (its id)". The
    /// parent is named as it was last seen: the helpers that load the text
    /// service may be gone again by the next look.
    fn hosts_started_elsewhere(watching: Arc<AtomicBool>) -> std::thread::JoinHandle<Vec<String>> {
        std::thread::spawn(move || {
            let me = std::process::id();
            let mut seen = processes();
            let mut found = Vec::new();
            while watching.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
                let now = processes();
                for (id, parent, name) in &now {
                    if seen.iter().any(|(other, _, _)| other == id) {
                        continue;
                    }
                    if name.eq_ignore_ascii_case("tsubame-host.exe") && *parent != me {
                        let from = now
                            .iter()
                            .chain(seen.iter())
                            .find(|(other, _, _)| other == parent)
                            .map_or("a program that is gone", |(_, _, name)| name.as_str());
                        found.push(format!("{id} from {from} ({parent})"));
                    }
                }
                for entry in now {
                    if !seen.iter().any(|(other, _, _)| *other == entry.0) {
                        seen.push(entry);
                    }
                }
            }
            found
        })
    }

    /// Ends every engine host this process may end. Whether that worked,
    /// and how long it took.
    fn kill_host() -> (bool, Duration) {
        let (status, took) = run_pumping(
            "taskkill",
            std::process::Command::new("taskkill")
                .args(["/F", "/IM", "tsubame-host.exe"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
        (status.is_some_and(|status| status.success()), took)
    }

    /// What a connection of the probe's own finds at the host's endpoint:
    /// the state of the host that listens there, or `None` if none does.
    fn host_listening() -> Option<EngineState> {
        let options = InlineOptions {
            call_timeout: Duration::from_millis(500),
            connect_timeout: Duration::from_millis(500),
        };
        InlineClient::connect(&Endpoint::new(), options)
            .ok()
            .map(|client| client.engine_state())
    }

    /// A thread of the probe's own that looks at the foreground window
    /// every few milliseconds and writes down each change, with the class
    /// of the window and the program it belongs to, while that window still
    /// exists. It sees what happens while the probe's own thread is busy.
    struct ForegroundWatch {
        stop: Arc<AtomicBool>,
        thread: std::thread::JoinHandle<Vec<String>>,
    }

    impl ForegroundWatch {
        fn start(probe: HWND) -> Self {
            let stop = Arc::new(AtomicBool::new(false));
            let probe = probe as usize;
            let thread = {
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    let started = Instant::now();
                    let mut seen = Vec::new();
                    // SAFETY: a plain call.
                    let mut last = unsafe { GetForegroundWindow() } as usize;
                    while !stop.load(Ordering::Relaxed) {
                        // SAFETY: a plain call.
                        let now = unsafe { GetForegroundWindow() } as usize;
                        if now != last {
                            let what = if now == probe {
                                "the probe".to_string()
                            } else {
                                describe_window(now as HWND)
                            };
                            seen.push(format!("+{} ms {what}", started.elapsed().as_millis()));
                            last = now;
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    seen
                })
            };
            ForegroundWatch { stop, thread }
        }

        /// What was seen, or that the foreground never changed.
        fn stop(self) -> String {
            self.stop.store(true, Ordering::Relaxed);
            let seen = self.thread.join().unwrap_or_default();
            if seen.is_empty() {
                "never changed".to_string()
            } else {
                seen.join(", ")
            }
        }
    }

    /// The class of a window and the file name of its program; never its
    /// title.
    fn describe_window(window: HWND) -> String {
        if window.is_null() {
            return "no window".to_string();
        }
        let (class, program) = class_and_program(window);
        format!("`{class}` of {program}")
    }

    /// The class of a window and the file name of its program (`?` if it
    /// cannot be read).
    fn class_and_program(window: HWND) -> (String, String) {
        let mut class = [0u16; 128];
        // SAFETY: the buffer is valid for its length; a window that is gone
        // gives 0.
        let class_len = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
        let class = String::from_utf16_lossy(&class[..class_len.max(0) as usize]);
        let mut pid = 0u32;
        // SAFETY: `pid` is valid for writes.
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
        }
        let mut program = String::from("?");
        // SAFETY: the handle is checked and closed; the buffer is valid for
        // the length given.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !process.is_null() {
                let mut path = [0u16; 520];
                let mut len = path.len() as u32;
                if QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    path.as_mut_ptr(),
                    &mut len,
                ) != 0
                {
                    let path = String::from_utf16_lossy(&path[..len as usize]);
                    program = path.rsplit('\\').next().unwrap_or("?").to_string();
                }
                CloseHandle(process);
            }
        }
        (class, program)
    }

    struct Probe {
        frame: HWND,
        host: Option<PathBuf>,
        screenshot: Option<PathBuf>,
        framework: Option<Framework>,
        /// The mode icons the text service handed out, kept to be drawn
        /// into the screenshot.
        icons: Vec<HICON>,
        /// Whether learning was on when the probe started, if the host
        /// keeps data for the user. The probe switches it off while it
        /// types, so that its test input teaches the user's host nothing,
        /// and puts it back at the end.
        learning_was: Option<bool>,
        failures: Vec<String>,
        notes: Vec<String>,
        /// The text service's counters when the last line was written, so
        /// that a failing line can say what was counted for it.
        counted: Vec<(String, u64)>,
    }

    impl Probe {
        fn control(&self, class: &str, style: u32, slot: i32) -> HWND {
            // SAFETY: the class name is NUL-terminated; the parent is our
            // own window.
            let control = unsafe {
                CreateWindowExW(
                    0,
                    wide(class).as_ptr(),
                    null(),
                    WS_CHILD | WS_VISIBLE | WS_BORDER | style,
                    10,
                    10 + slot * 70,
                    560,
                    60,
                    self.frame,
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(!control.is_null(), "could not create a {class} control");
            control
        }

        /// Gives `control` the keyboard and waits until the text service
        /// has looked at it.
        fn focus(&self, control: HWND) {
            // SAFETY: the window is ours.
            unsafe {
                SetFocus(control);
            }
            pump(Duration::from_millis(150));
        }

        /// Gives `control` the keyboard and returns at once: the next key
        /// is pressed before the text service has been told anything
        /// about the control that it did not ask for itself.
        fn focus_now(&self, control: HWND) {
            // SAFETY: the window is ours.
            unsafe {
                SetFocus(control);
            }
        }

        fn mode(&self) -> String {
            diagnostic("mode").unwrap_or_default()
        }

        /// Waits for the text service to be in the mode `wanted`.
        fn mode_becomes(&self, wanted: &str) -> bool {
            wait_for(Duration::from_secs(2), || self.mode() == wanted)
        }

        fn phase(&self) -> String {
            diagnostic("phase").unwrap_or_default()
        }

        /// What the compartments of this thread say the mode is; `None`
        /// while nobody has set them. Half-width alphanumeric (neither
        /// the native nor the full-width bit) is direct input.
        fn compartment_mode(&self) -> Option<&'static str> {
            let framework = self.framework.as_ref()?;
            let open = framework.number(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)?;
            let typing = self.conversion().is_none_or(|mode| {
                mode as u32 & (TF_CONVERSIONMODE_NATIVE | TF_CONVERSIONMODE_FULLSHAPE) != 0
            });
            Some(if open != 0 && typing {
                "japanese"
            } else {
                "direct"
            })
        }

        /// The conversion-mode compartment of this thread.
        fn conversion(&self) -> Option<i32> {
            self.framework
                .as_ref()?
                .number(&GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION)
        }

        fn set_conversion(&self, bits: i32) -> bool {
            self.framework.as_ref().is_some_and(|framework| {
                framework.set_number(&GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION, bits)
            })
        }

        fn input_mode(&self) -> String {
            diagnostic("input_mode").unwrap_or_default()
        }

        fn set_open(&self, open: bool) -> bool {
            self.framework.as_ref().is_some_and(|framework| {
                framework.set_number(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE, i32::from(open))
            })
        }

        /// Puts the text service into Japanese input, hiragana, if an
        /// earlier test left it elsewhere, so that one failure is not
        /// reported as many. (The input mode outlives the process: the
        /// system keeps it for the next one.)
        fn japanese(&self) {
            if self.mode() != "japanese" {
                self.set_open(true);
                if !self.mode_becomes("japanese") {
                    press(VK_KANJI);
                    self.mode_becomes("japanese");
                }
            }
            if self.input_mode() != "hiragana" {
                let current = self.conversion().unwrap_or(0) as u32;
                let kana = current & modes::ROMAN == 0 && self.conversion().is_some();
                self.set_conversion(modes::with_mode(current, InputMode::Hiragana, kana) as i32);
                wait_for(Duration::from_secs(2), || self.input_mode() == "hiragana");
            }
        }

        fn check(&mut self, name: &str, ok: bool, detail: String) {
            let now = counters();
            if ok {
                println!("probe: ok      {name}: {detail}");
            } else {
                println!(
                    "probe: FAILED  {name}: {detail} [counted since the line before: {}]",
                    counted(&self.counted, &now)
                );
                self.failures.push(name.to_string());
            }
            self.counted = now;
        }

        fn note(&mut self, name: &str, detail: String) {
            println!("probe: note    {name}: {detail}");
            self.notes.push(format!("{name}: {detail}"));
            self.counted = counters();
        }

        /// Waits for the control to hold `expected` and records the result.
        fn expect_text(&mut self, name: &str, control: HWND, expected: &str) -> bool {
            let ok = wait_for(TEXT_TIMEOUT, || text_of(control) == expected);
            let got = text_of(control);
            self.check(
                name,
                ok,
                if ok {
                    code_points(&got)
                } else {
                    format!(
                        "expected {}, the control has {}",
                        code_points(expected),
                        code_points(&got)
                    )
                },
            );
            ok
        }

        /// Empties the control, ending whatever is being composed first.
        fn clear(&self, control: HWND) {
            // Three: the candidate list, the conversion, the kana.
            press(VK_ESCAPE);
            press(VK_ESCAPE);
            press(VK_ESCAPE);
            // SAFETY: an empty NUL-terminated string.
            unsafe {
                SetWindowTextW(control, wide("").as_ptr());
            }
            pump(Duration::from_millis(50));
        }

        fn engine_ready(&self) -> bool {
            diagnostic("engine").as_deref() == Some("ready")
        }

        /// Presses Shift now and then, which makes a text service that has
        /// no engine ask for one again, until the engine is there. In
        /// direct input a key does not (the text service asks when Japanese
        /// input is switched on, and when a document gets the keyboard):
        /// there the keyboard goes to the window and back to the control
        /// instead, which leaves the mode as it is. Shift alone would not
        /// do: the text service starts in direct input, and would never ask
        /// again for a host that was ready only after the last focus change
        /// of the setup.
        fn wait_for_engine(&self, timeout: Duration) -> bool {
            let until = Instant::now() + timeout;
            while Instant::now() < until {
                if self.engine_ready() {
                    return true;
                }
                // SAFETY: no preconditions.
                let focused = unsafe { GetFocus() };
                if self.mode() == "direct" && !focused.is_null() && focused != self.frame {
                    self.focus(self.frame);
                    self.focus(focused);
                } else {
                    press(VK_SHIFT);
                }
                pump(Duration::from_millis(200));
            }
            self.engine_ready()
        }

        fn host_status(&self) -> Option<bool> {
            let host = self.host.as_ref()?;
            Some(succeeds(
                "tsubame-host status",
                std::process::Command::new(host).arg("status"),
            ))
        }

        /// What the engine host took away from itself as it started
        /// (`tsubame_ipc::confine`): what it says in `STATUS`, what is seen
        /// of its process from outside, and what it has loaded. The host is
        /// the one the text service started for this pass: the ordinary
        /// one at medium integrity, the elevated one otherwise. Where the
        /// probe's job keeps what it starts (the CI runner's does), the
        /// text service started it at the first key from inside that job.
        fn confinement(&mut self) {
            let options = InlineOptions {
                call_timeout: Duration::from_secs(2),
                connect_timeout: Duration::from_secs(2),
            };
            let asked = InlineClient::connect(&Endpoint::new(), options).and_then(|mut client| {
                let pid = client.host_pid();
                let version = client.protocol_version();
                client
                    .status()
                    .map(|status| (pid, version, status.protections))
            });
            let (pid, protections) = match asked {
                Ok((Some(pid), _, Some(protections))) => (pid, protections),
                Ok((pid, version, protections)) => {
                    let said = if protections.is_some() {
                        "said"
                    } else {
                        "did not say"
                    };
                    self.check(
                        "setup/host-confined",
                        false,
                        format!(
                            "the host {said} what it took away from itself (protocol \
                             {version}); its process: {pid:?}"
                        ),
                    );
                    return;
                }
                Err(error) => {
                    self.check(
                        "setup/host-confined",
                        false,
                        format!("the host could not be asked: {error}"),
                    );
                    return;
                }
            };
            let missing = protections.wanted & !protections.held;
            self.check(
                "setup/host-confined",
                protections.wanted == protection::WINDOWS
                    && missing == 0
                    && protections.privileges == 1,
                format!(
                    "host {pid} says: in force: {}; did not take: {}; privileges left: {}",
                    protection::describe(protections.held),
                    protection::describe(missing),
                    protections.privileges
                ),
            );
            match confine::inspect(pid) {
                Ok(outside) => {
                    let integrity = outside
                        .integrity
                        .map_or("unknown".to_string(), |rid| format!("{rid:#x}"));
                    let in_job = outside
                        .in_job
                        .map_or("unknown".to_string(), |in_job| in_job.to_string());
                    self.check(
                        "setup/host-confined-outside",
                        outside.held == protections.held
                            && outside.privileges == ["SeChangeNotifyPrivilege"],
                        format!(
                            "seen from outside: in force: {}; privileges: {}; integrity \
                             level {integrity}; in a job: {in_job}",
                            protection::describe(outside.held),
                            outside.privileges.join(" "),
                        ),
                    );
                }
                Err(error) => self.check(
                    "setup/host-confined-outside",
                    false,
                    format!("host {pid} could not be looked at from outside: {error}"),
                ),
            }
            if cfg!(target_pointer_width = "32") {
                self.note(
                    "setup/host-modules",
                    "skipped: a 32-bit program cannot list a 64-bit program's modules".into(),
                );
                return;
            }
            // Microsoft-signed images only: what the host loaded before it
            // took that policy must be Windows' own as well.
            let windows = std::env::var("SystemRoot")
                .unwrap_or_else(|_| r"C:\Windows".to_string())
                .to_lowercase();
            match modules_of(pid) {
                Ok(modules) if !modules.is_empty() => {
                    let others: Vec<&str> = modules[1..]
                        .iter()
                        .filter(|path| !path.to_lowercase().starts_with(&format!("{windows}\\")))
                        .map(|path| path.rsplit('\\').next().unwrap_or(path))
                        .collect();
                    self.check(
                        "setup/host-modules",
                        others.is_empty(),
                        format!(
                            "{} modules besides the program; outside the Windows directory: {}",
                            modules.len() - 1,
                            if others.is_empty() {
                                "none".to_string()
                            } else {
                                others.join(", ")
                            }
                        ),
                    );
                }
                Ok(_) => self.check(
                    "setup/host-modules",
                    false,
                    format!("host {pid} has no modules"),
                ),
                Err(error) => {
                    self.check("setup/host-modules", false, format!("host {pid}: {error}"))
                }
            }
        }

        /// The typing tests that every kind of control must pass.
        fn typing(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            let policy = diagnostic("policy").unwrap_or_default();
            self.check(
                &format!("{kind}/policy"),
                policy == "normal",
                format!("the text service sees the control as `{policy}`"),
            );

            self.clear(control);
            type_text("neko");
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/kana"), control, "ねこ");

            self.clear(control);
            type_text("nihongo");
            press(VK_SPACE);
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/convert"), control, "日本語");

            self.clear(control);
            type_text("neko");
            press(VK_ESCAPE);
            pump(Duration::from_millis(200));
            self.expect_text(&format!("{kind}/escape"), control, "");

            self.clear(control);
            type_text("nekoo");
            press(VK_BACK);
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/backspace"), control, "ねこ");

            // Two compositions in a row, the second started by typing on
            // while the first is still being converted.
            self.clear(control);
            type_text("nihongo");
            press(VK_SPACE);
            type_text("neko");
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/type-on"), control, "日本語ねこ");
        }

        fn candidates(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let class = wide(CANDIDATE_WINDOW_CLASS);
            // SAFETY: the class name is NUL-terminated; the rectangle is
            // valid for writes.
            let (visible, rectangle) = unsafe {
                let mut window = null_mut();
                let shown = wait_for(Duration::from_secs(3), || {
                    window = FindWindowW(class.as_ptr(), null());
                    !window.is_null() && IsWindowVisible(window) != 0
                });
                let mut rectangle = RECT::default();
                if shown {
                    GetWindowRect(window, &mut rectangle);
                }
                (shown, rectangle)
            };
            let mut anchor = RECT::default();
            // SAFETY: the rectangle is valid for writes.
            unsafe {
                GetWindowRect(control, &mut anchor);
            }
            let (width, height) = (
                rectangle.right - rectangle.left,
                rectangle.bottom - rectangle.top,
            );
            self.check(
                &format!("{kind}/candidate-window"),
                visible && width > 20 && height > 20,
                format!("visible={visible}, {width}x{height}"),
            );
            // Where it is relative to the control, for the reader of the
            // log: the application decides how well it can say where its
            // text is, so this is reported, not asserted.
            self.note(
                &format!("{kind}/candidate-window-position"),
                format!(
                    "left edge {} px from the control's, top edge {} px below the control's top \
                     (control is {} px high); no_layout so far: {}",
                    rectangle.left - anchor.left,
                    rectangle.top - anchor.top,
                    anchor.bottom - anchor.top,
                    counter("no_layout")
                ),
            );
            if let Some(path) = self.screenshot.clone() {
                self.paint_icons();
                let path = path.with_file_name(format!(
                    "{}-{kind}.bmp",
                    path.file_stem().and_then(|s| s.to_str()).unwrap_or("probe")
                ));
                match screenshot(self.frame, visible.then_some(rectangle), &path) {
                    Ok(()) => println!("probe: screenshot written to {}", path.display()),
                    Err(error) => println!("probe: no screenshot: {error}"),
                }
            }
            // The second candidate is selected now; which word that is
            // depends on the dictionary, so only "something was committed"
            // is asserted.
            press(VK_DOWN);
            press(VK_RETURN);
            let chosen = wait_for(TEXT_TIMEOUT, || !text_of(control).is_empty());
            let got = text_of(control);
            self.check(
                &format!("{kind}/choose-candidate"),
                chosen,
                format!("the control has {}", code_points(&got)),
            );
            // SAFETY: as above.
            let hidden = wait_for(Duration::from_secs(2), || unsafe {
                let window = FindWindowW(class.as_ptr(), null());
                window.is_null() || IsWindowVisible(window) == 0
            });
            self.check(
                &format!("{kind}/candidate-window-closes"),
                hidden,
                format!("hidden={hidden}"),
            );
            self.candidate_pages(kind, control);
        }

        /// The candidate window follows light, dark and high contrast.
        /// Dark is switched on while it is open, as the Settings app
        /// switches it: the value it writes for the user, and the message
        /// it then sends every window (`ImmersiveColorSet`). High contrast
        /// is switched on as the Settings app does, through Windows, which
        /// tells every window itself; if the switch ends the composition
        /// (and with it the window), the probe says what became of it and
        /// opens the window again, as the user would (`theme_shown`).
        /// Each time the window's colours are read off the screen (the room
        /// inside its frame, the selected entry's fill and its mark) and
        /// compared with what the theme says, and photographed; then
        /// everything is put back.
        fn themes(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            if !list_shown() {
                self.check(
                    &format!("{kind}/theme"),
                    false,
                    "no candidate window to look at".into(),
                );
                press(VK_ESCAPE);
                press(VK_ESCAPE);
                self.clear(control);
                return;
            }
            if diagnostic("theme").as_deref() == Some("high-contrast") {
                // Not switched off and on again under a user who has it.
                self.note(
                    &format!("{kind}/theme"),
                    "high contrast is on already; not switched".into(),
                );
                press(VK_ESCAPE);
                press(VK_ESCAPE);
                self.clear(control);
                return;
            }
            let was = apps_theme();
            let start = if was == Some(0) { "dark" } else { "light" };
            let seen = wait_for(Duration::from_secs(3), || {
                window_look().is_some_and(|look| look.matches(start))
            });
            self.check(
                &format!("{kind}/theme-{start}"),
                seen,
                format!(
                    "AppsUseLightTheme {was:?}; the window shows {}",
                    describe_look()
                ),
            );
            self.forms_picture(kind, start);

            // Dark while open, as the Settings app switches it.
            let set = set_apps_theme(Some(0));
            let dark = set
                && wait_for(Duration::from_secs(5), || {
                    window_look().is_some_and(|look| look.matches("dark"))
                });
            self.check(
                &format!("{kind}/theme-dark-while-open"),
                dark,
                format!("switched: {set}; the window shows {}", describe_look()),
            );
            self.theme_picture(kind, "dark");
            if start != "dark" {
                self.forms_picture(kind, "dark");
            }

            // High contrast with the window open, as Windows switches it.
            // Windows runs its accessibility helper for that (`sethc.exe`,
            // in a job of `winlogon.exe`'s that it ends about five minutes
            // later), which loads the text service: that must not start an
            // engine host, which would die with the job.
            let watching = Arc::new(AtomicBool::new(true));
            let watcher = hosts_started_elsewhere(Arc::clone(&watching));
            let on = set_high_contrast(true);
            let (contrast, how) = self.theme_shown(control, "high-contrast");
            self.check(
                &format!("{kind}/theme-high-contrast"),
                on && contrast,
                format!("switched on: {on}; {how}"),
            );
            self.theme_picture(kind, "hc");
            self.forms_picture(kind, "hc");
            let off = set_high_contrast(false);
            let back = set_apps_theme(was);
            let (restored, how) = self.theme_shown(control, start);
            self.check(
                &format!("{kind}/theme-back"),
                off && back && restored,
                format!(
                    "high contrast off: {off}; AppsUseLightTheme back to {was:?}: {back}; {how}"
                ),
            );
            watching.store(false, Ordering::Relaxed);
            let elsewhere = watcher
                .join()
                .unwrap_or_else(|_| vec!["(the watch failed)".into()]);
            self.check(
                &format!("{kind}/theme-starts-no-host"),
                elsewhere.is_empty(),
                format!(
                    "engine hosts started by other programs while high contrast was switched on \
                     and off: {}",
                    if elsewhere.is_empty() {
                        "none".to_string()
                    } else {
                        elsewhere.join(", ")
                    }
                ),
            );
            press(VK_ESCAPE);
            press(VK_ESCAPE);
            self.clear(control);
        }

        /// The mouse in the candidate window, as a person uses it: the
        /// entry under the pointer is shaded, and no longer once it has
        /// gone; a click on a candidate takes it as its digit does; the
        /// page buttons and the wheel turn pages as PageDown and PageUp
        /// do; a click on a suggestion commits it as Tab and Enter do.
        /// Each is compared with what the keys give, whatever the words
        /// are. The application keeps the foreground and the keyboard
        /// throughout: the window is never activated.
        fn mouse(&mut self, kind: &str, control: HWND) {
            let mut was = POINT::default();
            // SAFETY: the point is valid for writes.
            unsafe {
                GetCursorPos(&mut was);
            }
            self.focus(control);
            self.japanese();
            let picks = counter("window_picks");
            let kept = |probe: &Self| {
                // SAFETY: plain queries.
                unsafe { GetForegroundWindow() == probe.frame && GetFocus() == control }
            };

            // The first candidate (the second is selected after two
            // Spaces), by its digit and by a click.
            self.clear(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            type_text("1");
            press(VK_RETURN);
            let by_key = self.committed(control);
            self.clear(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let Some((frame, laid_out)) = list_shown().then(|| window_layout(9)).flatten() else {
                self.check(
                    &format!("{kind}/mouse"),
                    false,
                    "no candidate window to click".into(),
                );
                self.clear(control);
                return;
            };
            let (x, y) = entry_point(&frame, &laid_out, 0);
            point_at(x, y);
            let theme = diagnostic("theme").unwrap_or_default();
            let palette = match theme.as_str() {
                "dark" => Some(Palette::dark()),
                "light" => Some(Palette::light()),
                _ => None,
            };
            let fill = laid_out.fill(0);
            let (shade_x, shade_y) = (
                frame.left + (laid_out.mark(0)[2] + laid_out.number_x()) / 2,
                frame.top + (fill[1] + fill[3]) / 2,
            );
            match palette {
                Some(palette) => {
                    let shaded = wait_for(Duration::from_secs(2), || {
                        pixel(shade_x, shade_y) == palette.list_hover.colorref()
                    });
                    let under = pixel(shade_x, shade_y);
                    // Away from the window: the shade goes.
                    point_at(frame.right + 40, frame.bottom + 40);
                    let gone = wait_for(Duration::from_secs(2), || {
                        pixel(shade_x, shade_y) == palette.flyout.colorref()
                    });
                    self.check(
                        &format!("{kind}/mouse-hover"),
                        shaded && gone,
                        format!(
                            "theme {theme}: under the pointer #{under:06X}, wanted #{:06X}; \
                             shade gone when it left: {gone} (as COLORREF, BGR)",
                            palette.list_hover.colorref()
                        ),
                    );
                }
                None => self.note(
                    &format!("{kind}/mouse-hover"),
                    format!("theme {theme}: the outline is not measured"),
                ),
            }
            click_at(x, y);
            let closed = wait_for(Duration::from_secs(2), || !list_visible());
            let phase = self.phase();
            let focus_kept = kept(self);
            press(VK_RETURN);
            let by_click = self.committed(control);
            self.check(
                &format!("{kind}/mouse-chooses-candidate"),
                !by_key.is_empty() && by_click == by_key && closed && focus_kept,
                format!(
                    "digit 1 gave {}, a click on the first gave {}; the window closed: {closed}, \
                     the text service was `{phase}`; the application kept the foreground and \
                     the keyboard: {focus_kept}",
                    code_points(&by_key),
                    code_points(&by_click)
                ),
            );

            // The second of the second page, by PageDown and its digit, by
            // the page buttons (on twice, back once) and a click, and by
            // the wheel (a notch towards the user) and the digit. Chosen,
            // not committed: a commit teaches the engine, and the next
            // attempt would be compared with a list in another order.
            self.clear(control);
            type_text("kou");
            press(VK_SPACE);
            press(VK_SPACE);
            press(VK_NEXT);
            type_text("2");
            let by_key = self.chosen(control);
            self.clear(control);
            type_text("kou");
            press(VK_SPACE);
            press(VK_SPACE);
            let buttons =
                list_shown()
                    .then(|| window_layout(9))
                    .flatten()
                    .and_then(|(frame, laid_out)| {
                        let point = |[left, top, right, bottom]: layout::Rect| {
                            (
                                frame.left + (left + right) / 2,
                                frame.top + (top + bottom) / 2,
                            )
                        };
                        Some((
                            point(laid_out.previous()?),
                            point(laid_out.next()?),
                            entry_point(&frame, &laid_out, 1),
                        ))
                    });
            let mut by_buttons = String::new();
            let mut focus_kept = false;
            if let Some((previous, next, second)) = buttons {
                click_at(next.0, next.1);
                point_at(next.0, next.1);
                self.theme_picture(kind, "pages");
                click_at(next.0, next.1);
                click_at(previous.0, previous.1);
                click_at(second.0, second.1);
                wait_for(Duration::from_secs(2), || !list_visible());
                focus_kept = kept(self);
                by_buttons = self.chosen(control);
            }
            let kana = |text: &str| ["こう", "コウ", "ｺｳ"].contains(&text);
            self.check(
                &format!("{kind}/mouse-page-buttons"),
                !by_key.is_empty() && !kana(&by_key) && by_buttons == by_key && focus_kept,
                format!(
                    "buttons found: {}; PageDown and 2 gave {}, the buttons and a click gave {}; \
                     the application kept the foreground and the keyboard: {focus_kept}",
                    buttons.is_some(),
                    code_points(&by_key),
                    code_points(&by_buttons)
                ),
            );
            let mut routing = 0u32;
            // SAFETY: the value is a u32, valid for writes.
            unsafe {
                SystemParametersInfoW(SPI_GETMOUSEWHEELROUTING, 0, (&raw mut routing).cast(), 0);
            }
            self.clear(control);
            type_text("kou");
            press(VK_SPACE);
            press(VK_SPACE);
            let mut by_wheel = String::new();
            if let Some((frame, laid_out)) = list_shown().then(|| window_layout(9)).flatten() {
                let (x, y) = entry_point(&frame, &laid_out, 0);
                point_at(x, y);
                mouse_input(MOUSEEVENTF_WHEEL, -120);
                pump(Duration::from_millis(200));
                type_text("2");
                by_wheel = self.chosen(control);
            }
            // 2 is "the window under the pointer", as Windows 10 and 11 have
            // it unless the user switched "Scroll inactive windows" off;
            // otherwise the wheel goes to the application.
            let name = format!("{kind}/mouse-wheel");
            let details = format!(
                "wheel routing {routing}; PageDown and 2 gave {}, a notch and 2 gave {}",
                code_points(&by_key),
                code_points(&by_wheel)
            );
            if routing == 2 {
                self.check(&name, !by_key.is_empty() && by_wheel == by_key, details);
            } else {
                self.note(&name, details);
            }

            // A suggestion: the first, by Tab and Enter and by a click.
            if suggestion_settings().is_some_and(|settings| settings.show) {
                self.clear(control);
                type_text("arigatou");
                let mut by_key = String::new();
                if wait_for(Duration::from_secs(3), list_visible) {
                    press(VK_TAB);
                    press(VK_RETURN);
                    by_key = self.committed(control);
                }
                self.clear(control);
                type_text("arigatou");
                let mut by_click = String::new();
                if wait_for(Duration::from_secs(3), list_visible) {
                    // Where the list settled once the application laid the
                    // text out.
                    pump(Duration::from_millis(300));
                    if let Some((frame, laid_out)) = window_layout(9) {
                        let (x, y) = entry_point(&frame, &laid_out, 0);
                        click_at(x, y);
                        by_click = self.committed(control);
                    }
                }
                let focus_kept = kept(self);
                self.check(
                    &format!("{kind}/mouse-chooses-suggestion"),
                    !by_key.is_empty() && by_click == by_key && focus_kept,
                    format!(
                        "Tab and Enter gave {}, a click on the first gave {}; the application \
                         kept the foreground and the keyboard: {focus_kept}",
                        code_points(&by_key),
                        code_points(&by_click)
                    ),
                );
            } else {
                self.note(
                    &format!("{kind}/mouse-chooses-suggestion"),
                    "skipped: suggestions are switched off for this user".into(),
                );
            }
            self.note(
                &format!("{kind}/mouse-picks"),
                format!("window_picks counted {}", counter("window_picks") - picks),
            );
            // SAFETY: plain call.
            unsafe {
                SetCursorPos(was.x, was.y);
            }
            self.clear(control);
        }

        /// What a screen reader reads of the candidate window, through the
        /// probe's own UI Automation client (`uia`): Microsoft's convention
        /// for input methods' lists (`IME_Candidate_Window` and
        /// `IME_Prediction_Window`, `MenuOpened`, `ElementSelected` on the
        /// selected entry, named by its candidate, `MenuClosed`), each
        /// entry's place in the whole list, and Invoke choosing one.
        fn access(&mut self, kind: &str, control: HWND) {
            let step = || pump(Duration::from_millis(5));
            longest_message();
            let mut watcher = match uia::Watcher::start(&step) {
                Ok(watcher) => watcher,
                Err(why) => {
                    self.check(
                        &format!("{kind}/access"),
                        false,
                        format!(
                            "UI Automation's events could not be watched: {why}; the \
                             longest message on the probe's thread meanwhile: {}",
                            longest_message()
                        ),
                    );
                    return;
                }
            };
            self.note(
                &format!("{kind}/access-watcher"),
                format!(
                    "registered: {}; the longest message on the probe's thread \
                     meanwhile: {}",
                    watcher.started(),
                    longest_message()
                ),
            );
            let answers = counter("access_answers");
            let events = counter("access_events");
            let invoked = counter("entries_invoked");
            let read = || {
                let window = candidate_window() as usize;
                uia::pumping(&step, move |automation| {
                    uia::list(automation, window as HWND)
                })
            };
            // The event `kind` about an element named `name` (any name if
            // `None`) with the `AutomationId` `id`, among those seen from
            // `from` on: its index.
            let find =
                |watcher: &uia::Watcher, from: usize, kind: &str, id: &str, name: Option<&str>| {
                    watcher
                        .seen()
                        .iter()
                        .enumerate()
                        .skip(from)
                        .find(|(_, event)| {
                            event.kind == kind
                                && event.element.automation_id == id
                                && name.is_none_or(|name| event.element.name == name)
                        })
                        .map(|(at, _)| at)
                };
            let selected = |list: &uia::List| {
                let picked: Vec<_> = list.entries.iter().filter(|entry| entry.selected).collect();
                match picked.as_slice() {
                    [one] => Some((*one).clone()),
                    _ => None,
                }
            };
            let describe = |list: &uia::List| {
                let picked = selected(list);
                format!(
                    "the list: type {}, AutomationId {:?}, name {}; {} entries ({} list items); \
                     selected: {}",
                    list.list.kind,
                    list.list.automation_id,
                    code_points(&list.list.name),
                    list.entries.len(),
                    list.entries
                        .iter()
                        .filter(|e| e.kind == uia::LIST_ITEM)
                        .count(),
                    picked.map_or_else(
                        || "none or several".to_string(),
                        |entry| format!(
                            "{} at {} of {}",
                            code_points(&entry.name),
                            entry.position,
                            entry.size
                        )
                    ),
                )
            };

            self.focus(control);
            self.japanese();
            self.clear(control);

            // Opened, the second candidate selected.
            let mark = watcher.seen().len();
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let shown = list_shown();
            let phrase = text_of(control);
            let told = wait_for(Duration::from_secs(5), || {
                find(&watcher, mark, "selected", "", Some(&phrase)).is_some()
            });
            let opened_at = find(&watcher, mark, "opened", "IME_Candidate_Window", None);
            let selected_at = find(&watcher, mark, "selected", "", Some(&phrase));
            let list = read();
            match &list {
                Ok(list) => {
                    let picked = selected(list);
                    let places = list
                        .entries
                        .iter()
                        .enumerate()
                        .all(|(at, entry)| entry.position == at as i32 + 1);
                    self.check(
                        &format!("{kind}/access-list"),
                        shown
                            && list.list.kind == uia::LIST
                            && list.list.automation_id == "IME_Candidate_Window"
                            && list.list.name == "変換候補"
                            && list.entries.len() == 9
                            && list.entries.iter().all(|e| e.kind == uia::LIST_ITEM)
                            && places
                            && picked.is_some_and(|entry| {
                                entry.name == phrase && entry.position == 2 && entry.size >= 9
                            }),
                        format!(
                            "{}; the composition {}; places 1 to 9: {places}",
                            describe(list),
                            code_points(&phrase)
                        ),
                    );
                }
                Err(why) => self.check(
                    &format!("{kind}/access-list"),
                    false,
                    format!("shown: {shown}; UI Automation: {why}"),
                ),
            }
            self.check(
                &format!("{kind}/access-opened"),
                told && opened_at.is_some_and(|opened| selected_at.is_some_and(|at| opened < at)),
                format!(
                    "MenuOpened on IME_Candidate_Window: {opened_at:?}, then ElementSelected on \
                     the entry {}: {selected_at:?} (events from {mark})",
                    code_points(&phrase)
                ),
            );

            // The selection moves: Space, then PageDown to the next page.
            let mut moves = Vec::new();
            for (key, position) in [(VK_SPACE, 2), (VK_NEXT, 9)] {
                let mark = watcher.seen().len();
                press(key);
                pump(Duration::from_millis(100));
                let now = text_of(control);
                let told = wait_for(Duration::from_secs(3), || {
                    find(&watcher, mark, "selected", "", Some(&now)).is_some()
                });
                let place = read()
                    .ok()
                    .and_then(|list| selected(&list))
                    .map(|entry| entry.position);
                moves.push((told && place == Some(position + 1), now, place));
            }
            self.check(
                &format!("{kind}/access-selection-moves"),
                moves.iter().all(|(ok, ..)| *ok),
                moves
                    .iter()
                    .zip(["Space", "PageDown"])
                    .map(|((ok, now, place), key)| {
                        format!(
                            "after {key}: ElementSelected on {} and selected at {place:?}: {ok}",
                            code_points(now)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            );

            // Invoke on the second entry of the page chooses it.
            let mark = watcher.seen().len();
            let second = read()
                .ok()
                .and_then(|list| list.entries.get(1).map(|entry| entry.name.clone()));
            let window = candidate_window() as usize;
            let done = uia::pumping(&step, move |automation| {
                uia::invoke(automation, window as HWND, 1)
            });
            let closed = wait_for(Duration::from_secs(3), || !list_visible());
            pump(Duration::from_millis(100));
            let chosen = text_of(control);
            let told_closed = wait_for(Duration::from_secs(3), || {
                find(&watcher, mark, "closed", "IME_Candidate_Window", None).is_some()
            });
            self.check(
                &format!("{kind}/access-invoke"),
                done.is_ok() && closed && second.as_deref() == Some(chosen.as_str()) && told_closed,
                format!(
                    "Invoke: {done:?}; the second entry {}, the composition after {}; the \
                     window closed: {closed}; MenuClosed: {told_closed}",
                    second.as_deref().map_or_else(|| "?".into(), code_points),
                    code_points(&chosen)
                ),
            );

            // The list of suggestions is the prediction window.
            if suggestion_settings().is_some_and(|settings| settings.show) {
                self.clear(control);
                let mark = watcher.seen().len();
                type_text("arigatou");
                let shown = wait_for(Duration::from_secs(3), list_visible);
                pump(Duration::from_millis(300));
                let list = read();
                let told = wait_for(Duration::from_secs(3), || {
                    find(&watcher, mark, "opened", "IME_Prediction_Window", None).is_some()
                });
                self.check(
                    &format!("{kind}/access-suggestions"),
                    shown
                        && told
                        && list.as_ref().is_ok_and(|list| {
                            list.list.automation_id == "IME_Prediction_Window"
                                && list.list.name == "サジェスト"
                                && !list.entries.is_empty()
                        }),
                    format!(
                        "shown: {shown}; MenuOpened on IME_Prediction_Window: {told}; {}",
                        list.as_ref()
                            .map_or_else(|why| format!("UI Automation: {why}"), describe)
                    ),
                );
            }
            self.clear(control);
            let finished = watcher.finish(&step);
            self.note(
                &format!("{kind}/access-counts"),
                format!(
                    "the window answered WM_GETOBJECT {} time(s), raised {} event(s), was \
                     invoked {} time(s); the watcher ended: {finished:?}",
                    counter("access_answers") - answers,
                    counter("access_events") - events,
                    counter("entries_invoked") - invoked
                ),
            );
        }

        /// UI-less mode (crates/tsubame-tsf/src/elements.rs), as a
        /// full-screen game uses it: a sink of the probe's on the thread
        /// manager answers that it draws tsubame's lists itself, reads
        /// them when told they changed and selects, chooses and leaves
        /// entries through them. The candidate window must stay hidden
        /// throughout.
        fn uiless(&mut self, kind: &str, control: HWND) {
            let name = |check: &str| format!("{kind}/{check}");
            let Some(thread) = self
                .framework
                .as_ref()
                .map(|framework| framework.manager.clone())
            else {
                self.check(
                    &name("uiless"),
                    false,
                    "the probe has no thread manager".into(),
                );
                return;
            };
            let game = match uiless::Game::start(&thread) {
                Ok(game) => game,
                Err(why) => {
                    self.check(&name("uiless"), false, why);
                    return;
                }
            };
            let counts = [
                "elements_begun",
                "elements_drawn_by_app",
                "element_updates",
                "element_acts",
            ]
            .map(counter);
            let describe = |read: &uiless::Read| {
                format!(
                    "flags {:#x}, {} entries, selection {:?} ({}), pages {:?}, page {}, \
                     shown {}, document {}, description {}{}",
                    read.flags,
                    read.items.len(),
                    read.selection,
                    read.selection
                        .and_then(|at| read.item(at))
                        .map_or_else(|| "-".into(), code_points),
                    read.pages,
                    read.current_page,
                    read.shown,
                    read.document,
                    code_points(&read.description),
                    if read.errors.is_empty() {
                        String::new()
                    } else {
                        format!("; errors: {}", read.errors.join(", "))
                    }
                )
            };
            // The last read of `list` from `mark` on that `ok` says yes
            // to, waited for.
            let last = |mark: usize, list: uiless::Kind, ok: &dyn Fn(&uiless::Read) -> bool| {
                wait_for(Duration::from_secs(5), || {
                    game.reads(mark, list).last().is_some_and(ok)
                });
                game.reads(mark, list).pop()
            };
            let all = TF_CLUIE_DOCUMENTMGR
                | TF_CLUIE_COUNT
                | TF_CLUIE_SELECTION
                | TF_CLUIE_STRING
                | TF_CLUIE_PAGEINDEX
                | TF_CLUIE_CURRENTPAGE;

            self.focus(control);
            self.japanese();
            self.clear(control);

            // The list comes up drawn by the game: everything in the
            // first update, the second candidate selected.
            let mark = game.mark();
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let first = last(mark, "candidates", &|read| read.selection == Some(1));
            pump(Duration::from_millis(300));
            let hidden = !list_visible();
            let phrase = text_of(control);
            let first_flags = game
                .reads(mark, "candidates")
                .first()
                .map(|read| read.flags);
            self.check(
                &name("uiless-candidates"),
                hidden
                    && first_flags == Some(all)
                    && first.as_ref().is_some_and(|read| {
                        read.errors.is_empty()
                            && read.items.len() >= 9
                            && read.item(1) == Some(phrase.as_str())
                            && read.pages.first() == Some(&0)
                            && read.pages.get(1).is_none_or(|second| *second == 9)
                            && read.current_page == 0
                            && !read.shown
                            && read.document
                            && read.description == "変換候補"
                    }),
                format!(
                    "the window hidden: {hidden}; the first update's flags {first_flags:#x?}; \
                     the last: {}; the composition {}",
                    first.as_ref().map_or_else(|| "no update".into(), describe),
                    code_points(&phrase)
                ),
            );

            // The keys move the selection; the game is told.
            let mut moves = Vec::new();
            for (key, at, flag, label) in [
                (VK_SPACE, 2, TF_CLUIE_SELECTION, "Space"),
                (
                    VK_NEXT,
                    9,
                    TF_CLUIE_SELECTION | TF_CLUIE_CURRENTPAGE,
                    "PageDown",
                ),
            ] {
                let mark = game.mark();
                press(key);
                let read = last(mark, "candidates", &|read| read.selection == Some(at));
                pump(Duration::from_millis(100));
                let now = text_of(control);
                let ok = read.as_ref().is_some_and(|read| {
                    read.flags & flag == flag && read.item(at) == Some(now.as_str())
                });
                moves.push(format!(
                    "after {label}: {} with the composition {}: {ok}",
                    read.as_ref().map_or_else(|| "no update".into(), describe),
                    code_points(&now)
                ));
                if !ok {
                    moves.push("stopped".into());
                    break;
                }
            }
            let hidden = !list_visible();
            self.check(
                &name("uiless-keys"),
                hidden
                    && !moves
                        .iter()
                        .any(|line| line.ends_with("false") || line == "stopped"),
                format!("{}; the window hidden: {hidden}", moves.join("; ")),
            );

            // The game selects the fifth candidate, then chooses it.
            let open = game.open("candidates");
            let element = open.map(|id| game.element(id));
            let wanted = open
                .map(|id| game.read(id, "candidates"))
                .and_then(|read| read.item(4).map(str::to_string));
            let mark = game.mark();
            let selected = match &element {
                // SAFETY: a live element of tsubame's.
                Some(Ok(element)) => unsafe { element.SetSelection(4) },
                _ => -1,
            };
            let read = last(mark, "candidates", &|read| read.selection == Some(4));
            wait_for(Duration::from_secs(3), || Some(text_of(control)) == wanted);
            let now = text_of(control);
            self.check(
                &name("uiless-select"),
                selected == 0 && wanted.as_deref() == Some(now.as_str()) && !list_visible(),
                format!(
                    "SetSelection(4): {selected:#x}; the fifth entry {}, the composition {}; \
                     then {}",
                    wanted.as_deref().map_or_else(|| "?".into(), code_points),
                    code_points(&now),
                    read.as_ref().map_or_else(|| "no update".into(), describe)
                ),
            );
            let mark = game.mark();
            let finalized = match &element {
                // SAFETY: as above.
                Some(Ok(element)) => unsafe { element.Finalize() },
                _ => -1,
            };
            let ended = wait_for(Duration::from_secs(3), || {
                open.is_some_and(|id| game.ended(mark, id))
            });
            pump(Duration::from_millis(100));
            let chosen = text_of(control);
            self.check(
                &name("uiless-finalize"),
                finalized == 0
                    && ended
                    && wanted.as_deref() == Some(chosen.as_str())
                    && !list_visible(),
                format!(
                    "Finalize: {finalized:#x}; the list ended: {ended}; the composition {} \
                     (uncommitted)",
                    code_points(&chosen)
                ),
            );
            drop(element);

            // Opened again with Space, left as Escape leaves it.
            let mark = game.mark();
            press(VK_SPACE);
            let again = last(mark, "candidates", &|_| true);
            let open = game.open("candidates");
            let mark = game.mark();
            let aborted = match open.map(|id| game.element(id)) {
                // SAFETY: as above.
                Some(Ok(element)) => unsafe { element.Abort() },
                _ => -1,
            };
            let ended = wait_for(Duration::from_secs(3), || {
                open.is_some_and(|id| game.ended(mark, id))
            });
            pump(Duration::from_millis(100));
            let back = text_of(control);
            self.check(
                &name("uiless-abort"),
                again.is_some() && aborted == 0 && ended && back == chosen && !list_visible(),
                format!(
                    "opened again: {}; Abort: {aborted:#x}; the list ended: {ended}; the \
                     composition {} (before: {})",
                    again.as_ref().map_or_else(|| "no update".into(), describe),
                    code_points(&back),
                    code_points(&chosen)
                ),
            );

            // The game lets tsubame draw the list after all, then not.
            press(VK_SPACE);
            let open = wait_for(Duration::from_secs(3), || game.open("candidates").is_some())
                .then(|| game.open("candidates"))
                .flatten();
            let element = open.map(|id| game.element(id));
            let (shown, hidden_again) = match &element {
                Some(Ok(element)) => {
                    // SAFETY: as above.
                    let on = unsafe { element.Show(1) };
                    let shown = on == 0 && wait_for(Duration::from_secs(3), list_visible);
                    // SAFETY: as above.
                    let off = unsafe { element.Show(0) };
                    let hidden = off == 0 && wait_for(Duration::from_secs(3), || !list_visible());
                    (shown, hidden)
                }
                _ => (false, false),
            };
            self.check(
                &name("uiless-show"),
                shown && hidden_again,
                format!(
                    "Show(TRUE) brought the window: {shown}; Show(FALSE) hid it again: \
                     {hidden_again}{}",
                    match &element {
                        Some(Err(why)) => format!(" ({why})"),
                        None => " (no list open)".into(),
                        _ => String::new(),
                    }
                ),
            );
            drop(element);
            self.clear(control);

            // The list of suggestions is a list of its own, without a
            // selection until the game makes one.
            if suggestion_settings().is_some_and(|settings| settings.show) {
                let mark = game.mark();
                type_text("arigatou");
                let read = last(mark, "suggestions", &|read| !read.items.is_empty());
                pump(Duration::from_millis(300));
                let hidden = !list_visible();
                let open = game.open("suggestions");
                let selected = match open.map(|id| game.element(id)) {
                    // SAFETY: as above.
                    Some(Ok(element)) => unsafe { element.SetSelection(0) },
                    _ => -1,
                };
                let wanted = read
                    .as_ref()
                    .and_then(|read| read.item(0))
                    .map(str::to_string);
                wait_for(Duration::from_secs(3), || Some(text_of(control)) == wanted);
                let now = text_of(control);
                self.check(
                    &name("uiless-suggestions"),
                    hidden
                        && read.as_ref().is_some_and(|read| {
                            read.selection.is_none()
                                && read.errors.is_empty()
                                && read.pages == [0]
                                && read.description == "サジェスト"
                        })
                        && selected == 0
                        && wanted.as_deref() == Some(now.as_str()),
                    format!(
                        "the window hidden: {hidden}; {}; SetSelection(0): {selected:#x}, the \
                         composition {}",
                        read.as_ref().map_or_else(|| "no update".into(), describe),
                        code_points(&now)
                    ),
                );
                self.clear(control);
            }

            // Without the game, the window is back.
            let calls = game.calls();
            let finished = game.finish();
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let shown = list_shown();
            self.check(
                &name("uiless-off"),
                finished.is_ok() && shown,
                format!("the sink unadvised: {finished:?}; the window shown again: {shown}"),
            );
            self.clear(control);
            let [begun, drawn, updates, acts] = [
                "elements_begun",
                "elements_drawn_by_app",
                "element_updates",
                "element_acts",
            ]
            .map(counter);
            self.note(
                &name("uiless-counts"),
                format!(
                    "lists begun {}, drawn by the game {}, updates {}, acts {}; the sink was \
                     called {calls} time(s)",
                    begun - counts[0],
                    drawn - counts[1],
                    updates - counts[2],
                    acts - counts[3]
                ),
            );
        }

        /// The candidate window's place among the application's windows
        /// and on the screen, as Microsoft's requirements for input
        /// methods ask: owned by the application's window while it is up
        /// and by none when hidden; `EVENT_OBJECT_IME_SHOW`, `_CHANGE` and
        /// `_HIDE` as it comes, moves with the text and goes (counted by a
        /// WinEvent hook, as pop-ups that close when something else comes
        /// up would see them); inside the screen's work area, above the
        /// text, when the text is in the bottom right corner; made again in
        /// the DPI awareness the application's thread has when it changes
        /// it; and laid out again at the new DPI when the display's scale
        /// changes while it is open.
        fn screens(&mut self, kind: &str, control: HWND) {
            IME_EVENTS.with(|counts| counts.set([0; 3]));
            // SAFETY: the procedure is a function of this program; the
            // hook is removed below.
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_IME_SHOW,
                    EVENT_OBJECT_IME_CHANGE,
                    null_mut(),
                    Some(ime_event),
                    std::process::id(),
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let shown = list_shown();
            let owner = candidate_owner();
            // The control lower in its window: the text moves, and the
            // window with it.
            const SHIFT: i32 = 40;
            let before = list_rect();
            let mut place = RECT::default();
            // SAFETY: our own windows; the rectangle and the point are
            // valid for writes.
            let corner = unsafe {
                GetWindowRect(control, &mut place);
                let mut corner = POINT {
                    x: place.left,
                    y: place.top,
                };
                ScreenToClient(self.frame, &mut corner);
                SetWindowPos(
                    control,
                    null_mut(),
                    corner.x,
                    corner.y + SHIFT,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                corner
            };
            let followed = wait_for(Duration::from_secs(2), || {
                list_rect().top - before.top >= SHIFT - 8
            });
            let moved_by = list_rect().top - before.top;
            press(VK_ESCAPE);
            let hidden = wait_for(Duration::from_secs(2), || !list_visible());
            pump(Duration::from_millis(200));
            let owner_hidden = candidate_owner();
            let [came, went, changed] = IME_EVENTS.with(Cell::get);
            // SAFETY: our own control, put back where it was.
            unsafe {
                SetWindowPos(
                    control,
                    null_mut(),
                    corner.x,
                    corner.y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            self.check(
                &format!("{kind}/candidate-window-owner"),
                shown && owner == self.frame && hidden && owner_hidden.is_null(),
                format!(
                    "shown: {shown}; owned by the probe's window while up: {}; hidden: {hidden}; \
                     owned by none when hidden: {}",
                    owner == self.frame,
                    owner_hidden.is_null()
                ),
            );
            self.check(
                &format!("{kind}/ime-events"),
                came >= 1 && changed >= 1 && went >= 1 && followed,
                format!(
                    "EVENT_OBJECT_IME_SHOW {came}, _CHANGE {changed}, _HIDE {went}; with the \
                     control {SHIFT} px lower the window moved {moved_by} px"
                ),
            );
            if !hook.is_null() {
                // SAFETY: the hook installed above.
                unsafe {
                    UnhookWinEvent(hook);
                }
            }
            self.clear(control);
            self.at_the_edge(kind, control);
            self.dpi_awareness(kind, control);
            self.clear(control);
        }

        /// The probe's window moved so that the control's text is in the
        /// bottom right corner of the work area: the candidate window
        /// stays inside the work area, above the text.
        fn at_the_edge(&mut self, kind: &str, control: HWND) {
            let mut frame = RECT::default();
            let mut place = RECT::default();
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: our own windows; the structures are valid for writes.
            unsafe {
                GetWindowRect(self.frame, &mut frame);
                GetWindowRect(control, &mut place);
                GetMonitorInfoW(
                    MonitorFromWindow(self.frame, MONITOR_DEFAULTTONEAREST),
                    &mut info,
                );
            }
            let work = info.rcWork;
            // The control's top left corner 90 px from the right edge and
            // 50 px above the bottom one.
            let (x, y) = (
                frame.left + (work.right - 90 - place.left),
                frame.top + (work.bottom - 50 - place.top),
            );
            // SAFETY: our own window.
            unsafe {
                SetWindowPos(
                    self.frame,
                    null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            pump(Duration::from_millis(200));
            self.focus(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let shown = list_shown();
            let window = list_rect();
            let text_top = text_top(control);
            let inside = window.left >= work.left
                && window.top >= work.top
                && window.right <= work.right
                && window.bottom <= work.bottom;
            let above = text_top.is_some_and(|top| window.bottom <= top);
            self.check(
                &format!("{kind}/candidate-window-at-the-edge"),
                shown && inside && above,
                format!(
                    "work area {:?}; the window {:?}; the text's top {text_top:?}; inside: \
                     {inside}, above the text: {above}",
                    [work.left, work.top, work.right, work.bottom],
                    [window.left, window.top, window.right, window.bottom]
                ),
            );
            self.clear(control);
            // SAFETY: our own window, put back.
            unsafe {
                SetWindowPos(
                    self.frame,
                    null_mut(),
                    frame.left,
                    frame.top,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            pump(Duration::from_millis(200));
        }

        /// The application's thread switched to per-monitor awareness (v2)
        /// and back, as applications that mix awareness do: the candidate
        /// window is made again in the awareness the thread has when it is
        /// shown. Then, per-monitor aware, the display's scale is changed
        /// while the window is open (larger display mode first if the
        /// runner's is too small for a larger scale, as the settings
        /// program's check does): the window must be at the new DPI and of
        /// the height its layout has there; then everything is put back.
        fn dpi_awareness(&mut self, kind: &str, control: HWND) {
            let replaced = counter("windows_replaced");
            // SAFETY: changes this thread's awareness; put back below.
            let previous =
                unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            self.focus(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let aware =
                list_shown() && candidate_awareness(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let scaled = self.scale_while_open(kind, control);
            self.clear(control);
            // SAFETY: the awareness the thread had.
            unsafe {
                SetThreadDpiAwarenessContext(previous);
            }
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let back = list_shown() && candidate_awareness(previous);
            let made = counter("windows_replaced") - replaced;
            self.check(
                &format!("{kind}/candidate-window-dpi-awareness"),
                aware && back && made >= 2,
                format!(
                    "made per-monitor aware for a per-monitor-aware thread: {aware}; made \
                     again in the thread's own awareness after: {back}; windows replaced: {made}"
                ),
            );
            match scaled {
                Ok((ok, details)) => self.check(
                    &format!("{kind}/candidate-window-scale-change"),
                    ok,
                    details,
                ),
                Err(why) => self.note(&format!("{kind}/candidate-window-scale-change"), why),
            }
            self.clear(control);
        }

        /// With a per-monitor-aware candidate window open, the display's
        /// scale changed: whether the window is at the new DPI and of the
        /// height its layout has there, while open if Windows tells it
        /// (`WM_DPICHANGED`) and once shown again in any case; then the
        /// same back at the old scale. A plain per-monitor-aware window of
        /// the probe's, not owned by anything, says whether Windows told
        /// windows at all: on the CI runner it may not, and then only the
        /// reopened window is checked. `Err` when the display could not be
        /// switched.
        fn scale_while_open(
            &mut self,
            kind: &str,
            control: HWND,
        ) -> Result<(bool, String), String> {
            let Some(before) = current_scale() else {
                return Err("not tried: the display's scale could not be read".into());
            };
            let mut mode = None;
            if largest_scale().is_none_or(|largest| largest < 150)
                && let Some((current, largest)) = display_modes()
                && largest.dmPelsWidth > current.dmPelsWidth
            {
                // SAFETY: a mode the display listed; 0 changes it for now,
                // not in the registry.
                let result =
                    unsafe { ChangeDisplaySettingsExW(null(), &largest, null_mut(), 0, null()) };
                if result == 0 {
                    mode = Some(current);
                }
                pump(Duration::from_secs(2));
            }
            let put_back = |mode: Option<DEVMODEW>| {
                if mode.is_some() {
                    // SAFETY: null asks for the mode stored in the
                    // registry, which this program never changed.
                    unsafe {
                        ChangeDisplaySettingsExW(null(), null(), null_mut(), 0, null());
                    }
                    pump(Duration::from_secs(2));
                }
            };
            let target = if largest_scale().is_some_and(|largest| largest >= 150) {
                150
            } else {
                put_back(mode);
                return Err(format!(
                    "not tried: the display offers no scale of 150% (largest {:?}%)",
                    largest_scale()
                ));
            };
            let wanted = |dpi: u32| {
                Layout::new(
                    layout::metrics(dpi),
                    Measured {
                        rows: 9,
                        footer: Some(1),
                        ..Measured::default()
                    },
                )
                .height
            };
            let at = |dpi: u32| {
                candidate_dpi_and_height()
                    .is_some_and(|(now, height)| now == dpi && height == wanted(dpi))
            };
            let witness = dpi_witness();
            // To `percent`: what the open window did, and what Windows
            // told; then the window shown again.
            let step = |probe: &mut Self, percent: u32, picture: Option<&str>| {
                let dpi = percent * 96 / 100;
                let ours = counter("dpi_changes");
                let theirs = WITNESS_TOLD.load(Ordering::Relaxed);
                let set = set_scale(percent);
                // Windows tells every per-monitor-aware window at once, the
                // witness too. When the witness has heard nothing two
                // seconds after the change, Windows told nobody (as on the
                // CI runner), and waiting the full ten seconds for the open
                // window would be for nothing.
                let started = Instant::now();
                let nobody_told = || {
                    !witness.is_null()
                        && WITNESS_TOLD.load(Ordering::Relaxed) == theirs
                        && started.elapsed() >= Duration::from_secs(2)
                };
                let open = set
                    && wait_for(Duration::from_secs(10), || at(dpi) || nobody_told())
                    && at(dpi);
                let seen = candidate_dpi_and_height();
                let told = counter("dpi_changes") - ours;
                let witness_told = WITNESS_TOLD.load(Ordering::Relaxed) - theirs;
                // The window that was open while the scale changed: drawn
                // at the new scale only where Windows told it so.
                if let Some(picture) = picture {
                    probe.theme_picture(kind, picture);
                }
                probe.clear(control);
                type_text("neko");
                press(VK_SPACE);
                press(VK_SPACE);
                let reopened = list_shown() && wait_for(Duration::from_secs(2), || at(dpi));
                let seen_again = candidate_dpi_and_height();
                // The open window must follow if anything was told.
                let ok = set && reopened && (open || (told == 0 && witness_told == 0));
                (
                    ok,
                    format!(
                        "at {percent}%: {set}; the open window (DPI, height) {seen:?}, wanted \
                         ({dpi}, {}), told {told} time(s), the probe's own window {witness_told}; \
                         shown again {seen_again:?}",
                        wanted(dpi)
                    ),
                )
            };
            let (up, up_details) = step(self, target, Some("150-open"));
            let (down, down_details) = step(self, before, None);
            if !witness.is_null() {
                // SAFETY: our own window.
                unsafe { DestroyWindow(witness) };
            }
            put_back(mode);
            Ok((
                up && down,
                format!(
                    "display {}{up_details}; back {down_details}",
                    if mode.is_some() {
                        "in a larger mode, "
                    } else {
                        ""
                    }
                ),
            ))
        }

        /// The composition once a candidate was chosen and the window
        /// closed, still uncommitted.
        fn chosen(&self, control: HWND) -> String {
            wait_for(TEXT_TIMEOUT, || {
                !list_visible() && !text_of(control).is_empty()
            });
            pump(Duration::from_millis(100));
            text_of(control)
        }

        /// Waits for a commit to end in `control` and returns its text.
        fn committed(&self, control: HWND) -> String {
            wait_for(TEXT_TIMEOUT, || {
                !text_of(control).is_empty() && self.phase() == "idle"
            });
            text_of(control)
        }

        /// Waits for the candidate window to show `theme`. If it closes
        /// instead (on the CI runner, switching high contrast ends the
        /// composition), says what became of it, opens it again as the
        /// user would (the probe's window brought back, `neko` and Space
        /// twice) and looks again. Returns whether it shows `theme`, and
        /// what happened.
        fn theme_shown(&mut self, control: HWND, theme: &str) -> (bool, String) {
            let shows = || window_look().is_some_and(|look| look.matches(theme));
            wait_for(Duration::from_secs(15), || shows() || !list_visible());
            // A window that closed for a moment (the keyboard went away
            // and came back) is shown again by the text service.
            if !list_visible() {
                wait_for(Duration::from_secs(2), list_visible);
            }
            if list_visible() {
                // It may still close: the end of the composition can come
                // after the window was shown again.
                wait_for(Duration::from_secs(2), || shows() || !list_visible());
                // Something may lie over it for a while, such as a screen
                // Windows shows while it changes the theme: wait for that
                // to go, and say what it was.
                let mut over = String::new();
                if list_visible()
                    && !shows()
                    && let Some(other) = covering()
                {
                    let gone = wait_for(Duration::from_secs(10), || {
                        covering().is_none() && (shows() || !list_visible())
                    });
                    over = format!("{other} lay over it (gone after: {gone}); ");
                }
                if list_visible() {
                    return (
                        shows(),
                        format!("{over}it stayed open and shows {}", describe_look()),
                    );
                }
            }
            let what = format!(
                "it closed: the text service is `{}`, the control has {}, the foreground \
                 window is {}",
                self.phase(),
                code_points(&text_of(control)),
                describe_foreground(self.frame)
            );
            let back = take_foreground(self.frame);
            self.focus(control);
            self.clear(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            let shown = list_shown() && wait_for(Duration::from_secs(3), shows);
            (
                shown,
                format!(
                    "{what}; opened again (the probe's window in front again: {back}), it shows {}",
                    describe_look()
                ),
            )
        }

        /// A picture of the probe's window with the candidate window, named
        /// after `suffix`.
        fn theme_picture(&mut self, kind: &str, suffix: &str) {
            let Some(path) = self.screenshot.clone() else {
                return;
            };
            let path = path.with_file_name(format!(
                "{}-{kind}-{suffix}.bmp",
                path.file_stem().and_then(|s| s.to_str()).unwrap_or("probe")
            ));
            let area = list_rect();
            match screenshot(self.frame, Some(area), &path) {
                Ok(()) => println!("probe: screenshot written to {}", path.display()),
                Err(error) => println!("probe: no screenshot: {error}"),
            }
        }

        /// A picture of the block of forms at the end of the list, with
        /// `theme`'s colours, named after it: from the second candidate,
        /// where the themes' checks look, ↑ twice goes to the first and
        /// round to the last, the block's; ↓ twice comes back.
        fn forms_picture(&mut self, kind: &str, theme: &str) {
            if self.screenshot.is_none() {
                return;
            }
            press(VK_UP);
            press(VK_UP);
            wait_for(Duration::from_secs(2), || {
                diagnostic("labels").is_some_and(|labels| labels != "none")
            });
            pump(Duration::from_millis(100));
            self.theme_picture(kind, &format!("forms-{theme}"));
            press(VK_DOWN);
            press(VK_DOWN);
            pump(Duration::from_millis(100));
        }

        /// The block of forms at the end of the candidates (all hiragana,
        /// all katakana, full-width and half-width letters, capitalised,
        /// lowercase; docs/candidate-list.md): ↑ from the first candidate
        /// goes to its last entry at once, which writes the keys as typed;
        /// the window draws the block's labels beside its entries and
        /// tells UI Automation the same (`ItemStatus`); Enter commits what
        /// is selected.
        fn forms(&mut self, kind: &str, control: HWND) {
            const LABELS: [&str; 6] = [
                "すべてひらがな",
                "すべてカタカナ",
                "全角英字",
                "半角英字",
                "先頭だけ大文字",
                "すべて小文字",
            ];
            let step = || pump(Duration::from_millis(5));
            self.focus(control);
            self.japanese();
            self.clear(control);
            let listed_before = counter("forms_listed");
            type_text("neko");
            press(VK_SPACE);
            press(VK_UP);
            let shown = list_shown();
            let lowercase = wait_for(TEXT_TIMEOUT, || text_of(control) == "neko");
            let window = candidate_window() as usize;
            let read = uia::pumping(&step, move |automation| {
                uia::list(automation, window as HWND)
            });
            let (read_ok, how) = match &read {
                Ok(list) => {
                    let entries = &list.entries;
                    let labelled: Vec<usize> = entries
                        .iter()
                        .enumerate()
                        .filter(|(_, entry)| LABELS.contains(&entry.status.as_str()))
                        .map(|(at, _)| at)
                        .collect();
                    let statuses: Vec<&str> = labelled
                        .iter()
                        .map(|&at| entries[at].status.as_str())
                        .collect();
                    // The block ends the list: its labels are the last
                    // entries of the last page, in their order.
                    let tail = LABELS.len().min(entries.len());
                    let ends = statuses.len() == tail
                        && statuses == LABELS[LABELS.len() - tail..]
                        && labelled.first() == Some(&(entries.len() - tail));
                    let selected = entries.iter().find(|entry| entry.selected);
                    let last = selected.is_some_and(|entry| {
                        entry.name == "neko"
                            && entry.status == "すべて小文字"
                            && entry.position == entry.size
                    });
                    // Drawn beside the same entries (the window records
                    // which when it paints, which may come a little later).
                    let expected = labelled
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(",");
                    let drawn = wait_for(Duration::from_secs(2), || {
                        diagnostic("labels").as_deref() == Some(expected.as_str())
                    });
                    (
                        ends && last && drawn,
                        format!(
                            "{} entries; labelled (ItemStatus) {labelled:?}: {}; drawn with a \
                             label: {}; selected: {}",
                            entries.len(),
                            statuses.join(" "),
                            diagnostic("labels").unwrap_or_default(),
                            selected.map_or_else(
                                || "none".to_string(),
                                |entry| format!(
                                    "{} ({}) at {} of {}",
                                    code_points(&entry.name),
                                    entry.status,
                                    entry.position,
                                    entry.size
                                )
                            )
                        ),
                    )
                }
                Err(why) => (false, format!("UI Automation: {why}")),
            };
            // The form above it, and back.
            press(VK_UP);
            let capitalised = wait_for(TEXT_TIMEOUT, || text_of(control) == "Neko");
            press(VK_DOWN);
            let again = wait_for(TEXT_TIMEOUT, || text_of(control) == "neko");
            let listed = counter("forms_listed") - listed_before;
            self.check(
                &format!("{kind}/candidate-forms"),
                shown && lowercase && read_ok && capitalised && again && listed > 0,
                format!(
                    "after neko, Space and ↑ the window is up: {shown}, the composition is \
                     neko: {lowercase}; {how}; ↑ once more gives Neko: {capitalised}, ↓ neko \
                     again: {again}; pages with the block shown: {listed}"
                ),
            );
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/candidate-forms-commit"), control, "neko");
            self.clear(control);
        }

        /// A list longer than one request brings (protocol 8): こう has
        /// more candidates than 64, every kanji read so after its words.
        /// Moving past the last candidate there is brings the next page,
        /// with ↓ and with PageDown, and a digit picks from the window page
        /// shown, far down the list.
        fn candidate_pages(&mut self, kind: &str, control: HWND) {
            self.clear(control);
            type_text("kou");
            press(VK_SPACE);
            press(VK_SPACE);
            let pages = counter("candidate_pages");
            // Window pages of nine: seven on from the first is the one
            // with the 64th candidate, the last of the first page.
            for _ in 0..7 {
                press(VK_NEXT);
            }
            let within = counter("candidate_pages") - pages;
            // Past it with ↓: the second page, and the 65th selected.
            press(VK_DOWN);
            let by_arrow = counter("candidate_pages") - pages;
            // Seven window pages on is the one with the 127th and 128th,
            // the last of the second page; one more is past it: the third.
            for _ in 0..8 {
                press(VK_NEXT);
            }
            let by_page = counter("candidate_pages") - pages;
            // The second of the window page shown: the 137th.
            type_text("2");
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || !text_of(control).is_empty());
            let got = text_of(control);
            let kana = ["こう", "コウ", "ｺｳ"].contains(&got.as_str());
            self.check(
                &format!("{kind}/candidate-pages"),
                within == 0 && by_arrow == 1 && by_page == 2 && committed && !kana,
                format!(
                    "pages brought within the first: {within}, after ↓ past its end: {by_arrow}, \
                     after PageDown past the second's: {by_page}; the control has {}",
                    code_points(&got)
                ),
            );
        }

        /// Suggestions while typing: listed under the composition without
        /// Space, entered with Tab, committed with Enter. Which words they
        /// are is the dictionary's business (and the user's history, which
        /// is off while the probe types); that a list comes, that it keeps
        /// its size once one of them is selected (the line under them then
        /// says another key), and that what is committed is one of them and
        /// not what was typed is checked here.
        fn suggestions(&mut self, kind: &str, control: HWND) {
            match suggestion_settings() {
                Some(settings) if !settings.show => {
                    self.note(
                        &format!("{kind}/suggestions"),
                        "skipped: suggestions are switched off for this user".into(),
                    );
                    return;
                }
                Some(_) => {}
                None => {
                    self.check(
                        &format!("{kind}/suggestions"),
                        false,
                        "the host did not say how suggestions are set".into(),
                    );
                    return;
                }
            }
            self.focus(control);
            self.japanese();
            self.clear(control);
            let shown_before = counter("suggestions_shown");
            let taken_before = counter("suggestions_committed");
            type_text("arigatou");
            let listed = wait_for(Duration::from_secs(3), list_visible);
            let phase = self.phase();
            let shown = counter("suggestions_shown") - shown_before;
            self.check(
                &format!("{kind}/suggestions-listed"),
                listed && shown > 0 && phase == "composing",
                format!(
                    "the list is on screen: {listed}; shown {shown} time(s); the text service \
                     is `{phase}`"
                ),
            );
            if let Some(path) = self.screenshot.clone() {
                self.paint_icons();
                let path = path.with_file_name(format!(
                    "{}-{kind}-suggestions.bmp",
                    path.file_stem().and_then(|s| s.to_str()).unwrap_or("probe")
                ));
                let mut rectangle = RECT::default();
                let class = wide(CANDIDATE_WINDOW_CLASS);
                // SAFETY: the class name is NUL-terminated; the rectangle
                // is valid for writes.
                unsafe {
                    let window = FindWindowW(class.as_ptr(), null());
                    if !window.is_null() {
                        GetWindowRect(window, &mut rectangle);
                    }
                }
                match screenshot(self.frame, listed.then_some(rectangle), &path) {
                    Ok(()) => println!("probe: screenshot written to {}", path.display()),
                    Err(error) => println!("probe: no screenshot: {error}"),
                }
            }
            let before = list_rect();
            press(VK_TAB);
            let entered = self.phase();
            let after = list_rect();
            let size = |of: RECT| (of.right - of.left, of.bottom - of.top);
            self.check(
                &format!("{kind}/suggestions-keep-their-size"),
                size(before) == size(after) && size(after).0 > 0,
                format!(
                    "the list was {:?} at {:?}, and with a suggestion selected is {:?} at {:?}",
                    size(before),
                    (before.left, before.top),
                    size(after),
                    (after.left, after.top)
                ),
            );
            self.theme_picture(kind, "suggestions-selected");
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || {
                !text_of(control).is_empty() && self.phase() == "idle"
            });
            let got = text_of(control);
            let taken = counter("suggestions_committed") - taken_before;
            self.check(
                &format!("{kind}/suggestion-commits"),
                committed && taken == 1 && got != "ありがとう",
                format!(
                    "after Tab the text service is `{entered}`; {taken} suggestion(s) committed; \
                     the control has {}",
                    code_points(&got)
                ),
            );
            let hidden = wait_for(Duration::from_secs(2), || !list_visible());
            self.check(
                &format!("{kind}/suggestions-close"),
                hidden,
                format!("hidden={hidden}"),
            );

            self.suggestion_taken_off(kind, control);
            self.suggestions_in_the_dark(kind, control);

            // Private mode, switched on for the whole host as the settings
            // window does: no list at all, as in secure input.
            let name = format!("{kind}/suggestions-private-mode");
            match set_private_mode(true) {
                Err(reason) => self.note(
                    &name,
                    format!("skipped: private mode could not be switched on: {reason}"),
                ),
                Ok(()) => {
                    self.clear(control);
                    let shown_before = counter("suggestions_shown");
                    type_text("arigatou");
                    let listed = wait_for(Duration::from_secs(1), list_visible);
                    let shown = counter("suggestions_shown") - shown_before;
                    press(VK_RETURN);
                    let off = set_private_mode(false);
                    self.check(
                        &name,
                        !listed && shown == 0 && off.is_ok(),
                        format!(
                            "with private mode on the list is on screen: {listed}; shown \
                             {shown} time(s); private mode off again: {off:?}"
                        ),
                    );
                    self.clear(control);
                }
            }
        }

        /// Shift+Delete on a selected suggestion takes it off, for the host
        /// and on screen; then it is put back, as the settings window does.
        /// Skipped for a user who typed the words before: their input
        /// history would lose the entry.
        fn suggestion_taken_off(&mut self, kind: &str, control: HWND) {
            let name = format!("{kind}/suggestion-taken-off");
            let client = match Client::connect(&Endpoint::new(), ClientOptions::default()) {
                Ok(client) => client,
                Err(error) => {
                    self.check(&name, false, format!("no host: {error}"));
                    return;
                }
            };
            let skipped = match client.history_entries("おめでと") {
                Ok(entries) if entries.is_empty() => None,
                Ok(_) => Some("skipped: the words are in the input history".to_string()),
                Err(error) => Some(format!("skipped: no input history to look at: {error}")),
            };
            if let Some(why) = skipped {
                self.note(&name, why);
                return;
            }
            let hidden = || {
                let setting = client.setting(SUGGEST_HIDDEN);
                setting.map(|setting| setting.value).unwrap_or_default()
            };
            let lines = |of: &str| of.lines().count();
            let was = hidden();
            self.clear(control);
            type_text("omedeto");
            let listed = wait_for(Duration::from_secs(3), list_visible);
            press(VK_TAB);
            chord(VK_SHIFT, VK_DELETE);
            let phase = self.phase();
            let taken = wait_for(Duration::from_secs(3), || hidden() != was);
            let now = hidden();
            let back = client.set_setting(SUGGEST_HIDDEN, &was).is_ok() && hidden() == was;
            self.check(
                &name,
                listed && taken && lines(&now) == lines(&was) + 1 && back,
                format!(
                    "the list came: {listed}; after Tab and Shift+Delete the host has {} words \
                     off the suggestions, {} before; the text service is `{phase}`; put back: \
                     {back}",
                    lines(&now),
                    lines(&was)
                ),
            );
            self.clear(control);
        }

        /// Pictures of the suggestions, with one selected and with none,
        /// with the dark theme's colours.
        fn suggestions_in_the_dark(&mut self, kind: &str, control: HWND) {
            if self.screenshot.is_none() || diagnostic("theme").as_deref() == Some("high-contrast")
            {
                return;
            }
            let was = apps_theme();
            self.clear(control);
            type_text("arigatou");
            wait_for(Duration::from_secs(3), list_visible);
            // The second entry: where the look of the window is read.
            press(VK_TAB);
            press(VK_TAB);
            let set = set_apps_theme(Some(0));
            let dark = set
                && wait_for(Duration::from_secs(5), || {
                    window_look().is_some_and(|look| look.matches("dark"))
                });
            self.note(
                &format!("{kind}/suggestions-dark"),
                format!("switched: {set}; the window shows {}", describe_look()),
            );
            if dark {
                self.theme_picture(kind, "suggestions-selected-dark");
                self.clear(control);
                type_text("arigatou");
                if wait_for(Duration::from_secs(3), list_visible) {
                    self.theme_picture(kind, "suggestions-dark");
                }
            }
            let back = set_apps_theme(was);
            self.check(
                &format!("{kind}/suggestions-theme-back"),
                back,
                format!("AppsUseLightTheme back to {was:?}: {back}"),
            );
            self.clear(control);
        }

        /// The framework's keystroke manager of this thread, through which
        /// an application hands keys over itself.
        fn keystrokes(&self) -> Option<ITfKeystrokeMgr> {
            self.framework.as_ref()?.manager.cast().ok()
        }

        /// Whether suggestions are shown for this user; notes why a check
        /// of them is skipped if not.
        fn suggesting(&mut self, name: &str) -> bool {
            match suggestion_settings() {
                Some(settings) if settings.show => true,
                Some(_) => {
                    self.note(
                        name,
                        "skipped: suggestions are switched off for this user".into(),
                    );
                    false
                }
                None => {
                    self.check(
                        name,
                        false,
                        "the host did not say how suggestions are set".into(),
                    );
                    false
                }
            }
        }

        /// The list of suggestions is drawn after the keys, not while they
        /// are handled. Keys handed over one after the other, with no timer
        /// or painting in between ([`Hand`]: to the keystroke manager in
        /// the rich edit control, through the input queue in the plain
        /// one), are a burst: none of them draws the list, and it is drawn
        /// once afterwards. Tab and Enter work on the suggestions the state
        /// machine holds, before anything was drawn. A composition that is
        /// gone before the timer goes off (Escape, or the focus moving to
        /// `other`) gets no list. And where the timer is not delivered, a
        /// later key draws the list itself.
        ///
        /// The checks go by the text service's counters ([`ListCounts`]):
        /// that no key drew the list itself is required in every attempt.
        /// The rest needs the keys handled as one burst, which the counters
        /// show (nothing drawn and no timer gone off meanwhile). Through the
        /// input queue the timer can go off between the keys on a slow
        /// machine; such an attempt is reported and repeated, at most three
        /// times.
        fn deferred_list(&mut self, kind: &str, control: HWND, other: HWND) {
            let name = |what: &str| format!("{kind}/{what}");
            if !self.suggesting(&name("suggestions-later")) {
                return;
            }
            let Some(hand) = Hand::for_kind(kind, self.keystrokes()) else {
                self.check(
                    &name("suggestions-later"),
                    false,
                    "the framework's keystroke manager is not available".into(),
                );
                return;
            };
            let arigatou: Vec<u16> = "ARIGATOU".bytes().map(u16::from).collect();
            let with = |more: &[u16]| [arigatou.as_slice(), more].concat();
            // How often a scenario is tried until its keys are handled as
            // one burst.
            const ATTEMPTS: usize = 3;
            let held_from = |held: u64| {
                let held = timers_held() - held;
                if held > 0 {
                    format!(", timer messages the probe held back between the keys: {held}")
                } else {
                    String::new()
                }
            };
            self.focus(control);
            self.japanese();

            let mut tries = Vec::new();
            let mut verdict = None;
            for _ in 0..ATTEMPTS {
                self.clear(control);
                let (before, held) = (ListCounts::now(), timers_held());
                let eaten = hand.keys(&arigatou);
                let keys = ListCounts::now().since(before);
                let held = held_from(held);
                let up_in_keys = list_visible();
                let listed = wait_for(Duration::from_secs(2), list_visible);
                // Long enough for a second drawing, if anything asked for one.
                pump(Duration::from_millis(300));
                let all = ListCounts::now().since(before);
                tries.push(format!(
                    "all consumed: {eaten}; while the keys were handled: {}{held}, on screen: \
                     {up_in_keys}; on screen afterwards: {listed}; drawn {} time(s) in all",
                    keys.said(),
                    all.drawn
                ));
                if keys.late > 0 {
                    verdict = Some(false);
                    break;
                }
                if keys.burst() {
                    verdict =
                        Some(eaten && keys.deferred > 0 && !up_in_keys && listed && all.drawn == 1);
                    break;
                }
            }
            self.check(
                &name("suggestions-after-keys"),
                verdict == Some(true),
                format!(
                    "`arigatou` handed over as a burst: {}",
                    tries.join("; again: ")
                ),
            );

            let mut tries = Vec::new();
            let mut verdict = None;
            for _ in 0..ATTEMPTS {
                self.clear(control);
                let (before, held) = (ListCounts::now(), timers_held());
                let taken_before = counter("suggestions_committed");
                let eaten = hand.keys(&with(&[VK_TAB, VK_RETURN]));
                let keys = ListCounts::now().since(before);
                let held = held_from(held);
                let committed = wait_for(TEXT_TIMEOUT, || {
                    !text_of(control).is_empty() && self.phase() == "idle"
                });
                pump(Duration::from_millis(200));
                let got = text_of(control);
                let all = ListCounts::now().since(before);
                let taken = counter("suggestions_committed") - taken_before;
                let up = list_visible();
                tries.push(format!(
                    "all consumed: {eaten}; while the keys were handled: {}{held}; {taken} \
                     suggestion(s) committed; drawn {} time(s) in all, on screen afterwards: \
                     {up}; the control has {}",
                    keys.said(),
                    all.drawn,
                    code_points(&got)
                ));
                if keys.late > 0 {
                    verdict = Some(false);
                    break;
                }
                if keys.burst() {
                    verdict = Some(
                        eaten
                            && committed
                            && taken == 1
                            && all.drawn == 0
                            && !up
                            && got != "ありがとう",
                    );
                    break;
                }
            }
            self.check(
                &name("suggestion-before-drawn"),
                verdict == Some(true),
                format!(
                    "`arigatou`, Tab and Enter handed over as a burst: {}",
                    tries.join("; again: ")
                ),
            );

            // The composition ends before the timer goes off, by Escape in
            // the same burst or by the focus moving to `other` after it:
            // nothing is drawn afterwards, and no list is on screen.
            let mut said = Vec::new();
            let mut verdicts = Vec::new();
            for by_focus in [false, true] {
                let mut tries = Vec::new();
                let mut verdict = None;
                for _ in 0..ATTEMPTS {
                    self.focus(control);
                    self.clear(control);
                    let (before, held) = (ListCounts::now(), timers_held());
                    let eaten = if by_focus {
                        hand.keys(&arigatou)
                    } else {
                        hand.keys(&with(&[VK_ESCAPE]))
                    };
                    let keys = ListCounts::now().since(before);
                    let held = held_from(held);
                    if by_focus {
                        self.focus_now(other);
                    }
                    pump(Duration::from_millis(300));
                    let after = ListCounts::now().since(before);
                    let up = list_visible();
                    tries.push(format!(
                        "all consumed: {eaten}; while the keys were handled: {}{held}; drawn {} \
                         time(s) afterwards, on screen: {up}; the control has {}",
                        keys.said(),
                        after.drawn - keys.drawn,
                        code_points(&text_of(control))
                    ));
                    if keys.late > 0 {
                        verdict = Some(false);
                        break;
                    }
                    if keys.burst() {
                        verdict = Some(eaten && after.drawn == 0 && !up);
                        break;
                    }
                }
                said.push(format!(
                    "{}: {}",
                    if by_focus {
                        "by the focus moving to the other control"
                    } else {
                        "by Escape"
                    },
                    tries.join("; again: ")
                ));
                verdicts.push(verdict == Some(true));
            }
            self.focus(control);
            self.check(
                &name("suggestions-gone"),
                verdicts.iter().all(|&ok| ok),
                format!(
                    "compositions ended before the timer went off: {}",
                    said.join(". ")
                ),
            );

            // A message loop that never delivers the timer (one that only
            // fetches its own window's messages): nothing is handled
            // between the keys, and the last one comes after the list has
            // waited longer than the text service lets it. That key draws
            // the list itself.
            let mut tries = Vec::new();
            let mut verdict = None;
            for _ in 0..ATTEMPTS {
                self.clear(control);
                let (before, held) = (ListCounts::now(), timers_held());
                let eaten = hand.word("arig");
                let first = ListCounts::now().since(before);
                let held = held_from(held);
                std::thread::sleep(Duration::from_millis(150));
                let eaten = eaten && hand.key(b'A'.into()).0;
                let all = ListCounts::now().since(before);
                let up = list_visible();
                tries.push(format!(
                    "all consumed: {eaten}; while `arig` was handled: {}{held}; after 150 ms \
                     without a message and `a`: drawn {} time(s) in all, keys that drew it \
                     because the timer was late {}; on screen: {up}",
                    first.said(),
                    all.drawn,
                    all.late
                ));
                if first.late > 0 {
                    verdict = Some(false);
                    break;
                }
                if first.burst() {
                    verdict = Some(eaten && all.drawn == 1 && all.late == 1 && up);
                    break;
                }
            }
            self.check(
                &name("suggestions-late-timer"),
                verdict == Some(true),
                format!(
                    "`arig`, 150 ms without a message, `a`: {}",
                    tries.join("; again: ")
                ),
            );
            self.clear(control);
        }

        /// The list of suggestions follows the composition when the
        /// application lays its text out anew without a key. Three ways of
        /// moving the text are tried: a wider left margin, the control moved
        /// down in its window, and text the application puts in front of
        /// the composition. Each is reported; the check needs one that the
        /// list followed.
        fn list_follows_layout(&mut self, kind: &str, control: HWND) {
            let name = format!("{kind}/suggestions-follow-layout");
            if !self.suggesting(&name) {
                return;
            }
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("arigatou");
            if !wait_for(Duration::from_secs(3), list_visible) {
                self.check(&name, false, "the list did not come up".into());
                self.clear(control);
                return;
            }
            const SHIFT: i32 = 60;
            let timers_before = counter("list_timers");
            let mut said = Vec::new();
            let mut followed = false;
            // A wider left margin: the text moves right.
            let before = list_rect();
            // SAFETY: a message to our own control.
            unsafe {
                SendMessageW(control, EM_SETMARGINS, EC_LEFTMARGIN, SHIFT as LPARAM);
            }
            let moved = wait_for(Duration::from_secs(2), || {
                list_rect().left - before.left >= SHIFT - 8
            });
            said.push(format!(
                "margin +{SHIFT} px: the list moved {} px right",
                list_rect().left - before.left
            ));
            followed |= moved;
            // The control moved down in its window: the text moves down.
            let before = list_rect();
            let mut place = RECT::default();
            // SAFETY: our own windows; the rectangle and the point are
            // valid for writes.
            let corner = unsafe {
                GetWindowRect(control, &mut place);
                let mut corner = POINT {
                    x: place.left,
                    y: place.top,
                };
                ScreenToClient(self.frame, &mut corner);
                SetWindowPos(
                    control,
                    null_mut(),
                    corner.x,
                    corner.y + SHIFT,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                corner
            };
            let moved = wait_for(Duration::from_secs(2), || {
                list_rect().top - before.top >= SHIFT - 8
            });
            said.push(format!(
                "control {SHIFT} px lower: the list moved {} px down",
                list_rect().top - before.top
            ));
            followed |= moved;
            // Text put in front of the composition by the application.
            let before = list_rect();
            // SAFETY: messages to our own control; the text is
            // NUL-terminated and outlives the call.
            unsafe {
                SendMessageW(control, EM_SETSEL, 0, 0);
                let text = wide("XXXXXXXXXX");
                SendMessageW(control, EM_REPLACESEL, 0, text.as_ptr() as LPARAM);
            }
            let moved = wait_for(Duration::from_secs(2), || {
                list_rect().left - before.left >= 20
            });
            said.push(format!(
                "text in front: the list moved {} px right; the text service is `{}`",
                list_rect().left - before.left,
                self.phase()
            ));
            followed |= moved;
            let timers = counter("list_timers") - timers_before;
            // Back as it was.
            // SAFETY: as above.
            unsafe {
                SendMessageW(control, EM_SETMARGINS, EC_LEFTMARGIN, 0);
                SetWindowPos(
                    control,
                    null_mut(),
                    corner.x,
                    corner.y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            self.check(
                &name,
                followed,
                format!(
                    "{}; the timer that draws the list went off {timers} time(s)",
                    said.join("; ")
                ),
            );
            self.clear(control);
        }

        /// What the mode is when tsubame has just been selected, and
        /// switching it on the way an application or the system does.
        fn starting_mode(&mut self) {
            let mode = self.mode();
            let said = self.compartment_mode();
            self.check(
                "mode/start",
                mode == said.unwrap_or("direct"),
                format!(
                    "a newly selected tsubame is in `{mode}` input; the thread's compartments \
                     say {}",
                    said.unwrap_or("nothing, which means direct input")
                ),
            );
            let before = counter("mode_switches");
            let written = self.set_open(true);
            let on = self.mode_becomes("japanese");
            self.check(
                "mode/compartment-on",
                written && on,
                format!(
                    "writing 1 to the open/close compartment: written={written}, the text \
                     service is in `{}` input after {} switch(es)",
                    self.mode(),
                    counter("mode_switches") - before
                ),
            );
            self.japanese();
        }

        /// The settings program from the text service
        /// (crates/tsubame-tsf/src/tools.rs): Ctrl+F7 opens word
        /// registration with the selected text, and the mode button's menu
        /// opens the settings. In an elevated program (`ordinary` false)
        /// the menu's items are greyed with a line that says why, and
        /// Ctrl+F7 is left to the application.
        fn tools(&mut self, control: HWND, ordinary: bool) {
            // Made-up test input, as a selection.
            let selected = "ツバメ";
            self.focus(control);
            self.japanese();
            self.clear(control);
            // SAFETY: a NUL-terminated string, and a message, to our own
            // control.
            unsafe {
                SetWindowTextW(control, wide(selected).as_ptr());
                SendMessageW(control, EM_SETSEL, 0, -1);
            }
            pump(Duration::from_millis(150));
            chord(VK_CONTROL, VK_F7);
            let word_window = || find_window("#32770", WORD_TITLE);
            if ordinary {
                let opened = wait_for(Duration::from_secs(20), || word_window().is_some());
                let word = word_window()
                    .map(|window| dialog_text(window, 101))
                    .unwrap_or_default();
                self.check(
                    "tools/add-word-key",
                    opened && word == selected,
                    format!(
                        "Ctrl+F7 opened word registration: {opened}; the word it shows is the \
                         selection: {} ({})",
                        word == selected,
                        code_points(&word)
                    ),
                );
                let closed = close_window("#32770", WORD_TITLE);
                self.check(
                    "tools/add-word-close",
                    closed,
                    format!("the window closed: {closed}"),
                );
            } else {
                let opened = wait_for(Duration::from_secs(3), || word_window().is_some());
                self.check(
                    "tools/add-word-key",
                    !opened,
                    format!("Ctrl+F7 in an elevated program opens nothing: {}", !opened),
                );
                close_window("#32770", WORD_TITLE);
            }
            self.expect_text("tools/add-word-key-text", control, selected);

            if ordinary {
                // In direct input the key belongs to the application.
                self.set_open(false);
                self.mode_becomes("direct");
                // SAFETY: a message to our own control.
                unsafe {
                    SendMessageW(control, EM_SETSEL, 0, -1);
                }
                chord(VK_CONTROL, VK_F7);
                let opened = wait_for(Duration::from_secs(3), || word_window().is_some());
                self.check(
                    "tools/add-word-key-direct",
                    !opened,
                    format!("Ctrl+F7 in direct input opens nothing: {}", !opened),
                );
                close_window("#32770", WORD_TITLE);
                self.japanese();
            }
            self.clear(control);

            // The menu of the mode button, as a right click on the input
            // indicator opens it.
            let key = if ordinary { u16::from(b'S') } else { VK_ESCAPE };
            let items = match self.visit_menu(key, "menu") {
                Ok(items) => items,
                Err(reason) => {
                    self.check("tools/menu", false, reason);
                    return;
                }
            };
            let mut expected = vec![
                MenuItem::new(&private_text(true), !ordinary),
                MenuItem::new(PRESENTING_ITEM.1, !ordinary),
                MenuItem::new("", false),
            ];
            expected.extend(
                MENU.iter()
                    .map(|(_, text, _)| MenuItem::new(text, !ordinary)),
            );
            if !ordinary {
                expected.push(MenuItem::new("", false));
                expected.push(MenuItem::new(unavailable_text(Unavailable::Elevated), true));
            }
            let listed: Vec<String> = items
                .iter()
                .map(|item| {
                    format!(
                        "{}{}{}",
                        code_points(&item.text),
                        if item.greyed { " (greyed)" } else { "" },
                        if item.checked { " (checked)" } else { "" }
                    )
                })
                .collect();
            self.check(
                "tools/menu",
                items == expected,
                format!(
                    "a right click opens the menu with {} item(s), as expected: {}; {}",
                    items.len(),
                    items == expected,
                    listed.join(" | ")
                ),
            );
            if ordinary {
                let opened = wait_for(Duration::from_secs(20), || {
                    find_window("#32770", SETTINGS_TITLE).is_some()
                });
                self.check(
                    "tools/menu-settings",
                    opened,
                    format!("choosing the settings with its access key opened them: {opened}"),
                );
                close_window("#32770", SETTINGS_TITLE);
            }
        }

        /// Opens the menu of the mode button, as a right click on the input
        /// indicator does, photographs it (`<the screenshot>-<picture>.bmp`)
        /// and ends it with `key`: an item's access key, or Escape. Returns
        /// the items it had.
        fn visit_menu(&self, key: u16, picture: &str) -> Result<Vec<MenuItem>, String> {
            let button = match self.framework.as_ref().map(Framework::mode_button) {
                Some(Ok(button)) => button,
                Some(Err(reason)) => return Err(reason),
                None => return Err("no thread manager".into()),
            };
            let mut frame = RECT::default();
            // SAFETY: our own window.
            unsafe {
                GetWindowRect(self.frame, &mut frame);
            }
            let point = POINT {
                x: (frame.left + frame.right) / 2,
                y: frame.top + 60,
            };
            let screenshot = self.screenshot.as_ref().map(|path| {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                path.with_file_name(format!("{stem}-{picture}.bmp"))
            });
            MENU_VISIT.with(|visit| {
                *visit.borrow_mut() = MenuVisit {
                    key,
                    frame: self.frame,
                    screenshot,
                    items: None,
                };
            });
            let area = RECT::default();
            // SAFETY: timers of this thread with callbacks of this
            // program; the rectangle outlives the call, which returns when
            // the menu closes.
            let hr = unsafe {
                let timer = SetTimer(null_mut(), 0, 700, Some(menu_timer));
                // If the key closes nothing (its item is greyed), the check
                // is to fail, not to wait for the user.
                let limit = SetTimer(null_mut(), 0, 10_000, Some(close_menu));
                let hr = button.OnClick(TF_LBI_CLK_RIGHT, point, &area);
                KillTimer(null_mut(), limit);
                KillTimer(null_mut(), timer);
                hr
            };
            pump(Duration::from_millis(100));
            MENU_VISIT
                .with(|visit| visit.borrow_mut().items.take())
                .ok_or_else(|| format!("a right click opened no menu ({})", hex(hr)))
        }

        /// The tooltip of the mode button, which says what its icon shows.
        fn tooltip(&self) -> String {
            let Some(Ok(button)) = self.framework.as_ref().map(Framework::mode_button) else {
                return String::new();
            };
            let mut text: BSTR = null();
            // SAFETY: the out-pointer is valid; the string is ours to free
            // and has the length the system says.
            unsafe {
                if button.GetTooltipString(&mut text) < 0 || text.is_null() {
                    return String::new();
                }
                let units = core::slice::from_raw_parts(text, SysStringLen(text) as usize);
                let said = String::from_utf16_lossy(units);
                SysFreeString(text);
                said
            }
        }

        /// Waits until the mode button's tooltip ends as `wanted`. The text
        /// service asks the host about private mode when the keyboard
        /// arrives in a control, at most once a second, so the keyboard
        /// goes to the window and back.
        fn tooltip_becomes(&self, control: HWND, wanted: &str) -> bool {
            for _ in 0..25 {
                if self.tooltip().ends_with(wanted) {
                    return true;
                }
                self.focus(self.frame);
                self.focus(control);
                pump(Duration::from_millis(300));
            }
            self.tooltip().ends_with(wanted)
        }

        /// Private mode: its key, its item in the menu, what the indicator
        /// shows, and that it never ends without a word when the host does.
        /// In an elevated program (`ordinary` false), whose host keeps
        /// nothing, the key is left to the application.
        fn private_mode(&mut self, control: HWND, ordinary: bool) {
            /// How the tooltip ends in private mode, and once it was lost.
            const ON: &str = "（プライベート モード）";
            const ENDED: &str = "（プライベート モードは終わりました）";
            /// How it ends when there is nothing to say.
            const HIRAGANA: &str = "ひらがな";
            let private = || user_setting(PRIVATE).map(|(value, _)| value);
            let ended = || user_setting(PRIVATE_ENDED).map(|(value, _)| value);
            let on = || private().as_deref() == Some("on");
            let off = || private().as_deref() == Some("off");
            // Returns whether the text service consumed the key.
            let press_key = || {
                let eaten = counter("keys_eaten");
                let hold = |down: bool| {
                    key_event(VK_CONTROL, !down);
                    key_event(VK_SHIFT, !down);
                    pump(Duration::from_millis(30));
                };
                // F10 opens a menu in a window that is handed it.
                // SAFETY: a timer of this thread with a callback of this
                // program.
                let timer = unsafe { SetTimer(null_mut(), 0, 200, Some(close_menu)) };
                hold(true);
                press(VK_F10);
                hold(false);
                pump(Duration::from_millis(300));
                // SAFETY: the timer set above.
                unsafe {
                    KillTimer(null_mut(), timer);
                }
                counter("keys_eaten") > eaten
            };
            let switches = || counter("private_switches");

            self.focus(control);
            self.japanese();
            self.clear(control);
            if !ordinary {
                let before = switches();
                let consumed = press_key();
                let switched = switches() - before;
                self.check(
                    "private-mode/key-elevated",
                    !consumed && switched == 0 && self.tooltip().ends_with(HIRAGANA),
                    format!(
                        "Ctrl+Shift+F10 in an elevated program is left to it: {}; private \
                         mode switched {switched} time(s)",
                        !consumed
                    ),
                );
                return;
            }
            let Some(Ok(button)) = self.framework.as_ref().map(Framework::mode_button) else {
                self.check("private-mode/key", false, "no mode button".into());
                return;
            };
            let was = set_private_mode(false);
            let plain = self.tooltip_becomes(control, HIRAGANA);
            let ordinary_icon = self.icon_of(&button);

            // The key.
            let before = switches();
            let consumed = press_key();
            let switched = wait_for(Duration::from_secs(5), on);
            let tooltip = self.tooltip();
            let private_icon = self.icon_of(&button);
            self.check(
                "private-mode/key",
                was.is_ok()
                    && plain
                    && consumed
                    && switched
                    && switches() == before + 1
                    && tooltip.ends_with(ON)
                    && text_of(control).is_empty(),
                format!(
                    "Ctrl+Shift+F10 switches private mode on: {switched} ({} time(s)); the \
                     tooltip says so: {}; the control has {}",
                    switches() - before,
                    tooltip.ends_with(ON),
                    code_points(&text_of(control))
                ),
            );
            let looks = |a: &Option<Picture>, b: &Option<Picture>| match (a, b) {
                (Some(a), Some(b)) => a.pixels != b.pixels && a.drawn > 0 && b.drawn > 0,
                _ => false,
            };
            self.check(
                "private-mode/icon",
                looks(&ordinary_icon, &private_icon),
                format!(
                    "the icon in private mode differs from the ordinary one: {}; {} and {} \
                     pixels drawn",
                    looks(&ordinary_icon, &private_icon),
                    private_icon.as_ref().map_or(0, |icon| icon.drawn),
                    ordinary_icon.as_ref().map_or(0, |icon| icon.drawn)
                ),
            );

            // In direct input it is the application's key.
            self.set_open(false);
            self.mode_becomes("direct");
            let before = switches();
            let consumed = press_key();
            let direct = self.tooltip();
            self.check(
                "private-mode/key-direct",
                !consumed && switches() == before && on() && direct.ends_with(ON),
                format!(
                    "Ctrl+Shift+F10 in direct input is left to the application: {}; private \
                     mode is still on: {}; the tooltip says so in direct input too: {}",
                    !consumed,
                    on(),
                    direct.ends_with(ON)
                ),
            );
            self.japanese();

            // The menu: checked while on; its item switches.
            let checked = |visit: &Result<Vec<MenuItem>, String>| {
                visit
                    .as_ref()
                    .ok()
                    .and_then(|items| items.first())
                    .map(|item| item.text == private_text(true) && item.checked)
            };
            let letter = u16::from(b'P');
            let first = self.visit_menu(letter, "menu-private");
            let switched_off = wait_for(Duration::from_secs(5), off);
            let tooltip_off = self.tooltip();
            let second = self.visit_menu(letter, "menu-ordinary");
            let switched_on = wait_for(Duration::from_secs(5), on);
            let tooltip_on = self.tooltip();
            self.check(
                "private-mode/menu",
                checked(&first) == Some(true)
                    && switched_off
                    && tooltip_off.ends_with(HIRAGANA)
                    && checked(&second) == Some(false)
                    && switched_on
                    && tooltip_on.ends_with(ON),
                format!(
                    "checked while on: {:?}, and choosing it switched it off: {switched_off}; \
                     checked while off: {:?}, and choosing it switched it on: {switched_on}; \
                     {}",
                    checked(&first),
                    checked(&second),
                    [first.err(), second.err()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            );

            // The host is ended while private mode is on. What is typed
            // until the next one is there is not learned, and private mode
            // is on in it.
            self.focus(control);
            self.japanese();
            self.clear(control);
            // On disk too, so that it is on in the next host.
            let learning = set_learning(true)
                && wait_for(Duration::from_secs(5), || {
                    PrivateDir::default_path()
                        .is_some_and(|dir| dir.is_dir() && !dir.join("learning.off").exists())
                });
            let kept = || {
                let client = Client::connect(&Endpoint::new(), ClientOptions::default()).ok()?;
                let lessons = client.user_data().ok()?.lessons;
                Some((lessons, client.suggestion_status().ok()?.history))
            };
            let before = kept();
            let (killed, _) = kill_host();
            let gone = wait_for(Duration::from_secs(10), || host_listening().is_none());
            type_text("sakana");
            let shown_meanwhile = self.tooltip();
            let ready = self.wait_for_engine(Duration::from_secs(30))
                && wait_for(TEXT_TIMEOUT, || text_of(control) == "さかな");
            let learning = learning && user_data().is_some_and(|status| status.learning);
            press(VK_SPACE);
            press(VK_SPACE);
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || {
                !text_of(control).is_empty() && self.phase() == "idle"
            });
            let still = on();
            let after = kept();
            let shows = self.tooltip_becomes(control, ON);
            self.check(
                "private-mode/host-ended",
                killed
                    && gone
                    && ready
                    && learning
                    && committed
                    && still
                    && shown_meanwhile.ends_with(ON)
                    && shows
                    && before.is_some()
                    && before == after
                    && ended().as_deref() == Some("no"),
                format!(
                    "the host was ended: {}; the word typed over the change of hosts came \
                     back: {ready}, and was committed: {committed}; private mode is on in the \
                     next host: {still}, and the tooltip says so: {shows}; learning is on: \
                     {learning}; (lessons, history) before: {before:?}, after: {after:?}; \
                     ended: {:?}",
                    killed && gone,
                    ended()
                ),
            );

            // The next one finds no record of it: private mode cannot go
            // on, and that is said wherever the user may look.
            self.clear(control);
            let (killed, _) = kill_host();
            let gone = wait_for(Duration::from_secs(10), || host_listening().is_none());
            let removed = PrivateDir::default_path()
                .is_some_and(|dir| std::fs::remove_file(dir.join(PRIVATE_RECORD)).is_ok());
            let ready = self.wait_for_engine(Duration::from_secs(30));
            let shows = self.tooltip_becomes(control, ENDED);
            let ended_icon = self.icon_of(&button);
            let said = ended();
            self.check(
                "private-mode/lost",
                killed
                    && gone
                    && removed
                    && ready
                    && shows
                    && off()
                    && said.as_deref() == Some("lost")
                    && looks(&ordinary_icon, &ended_icon)
                    && looks(&private_icon, &ended_icon),
                format!(
                    "the host was ended: {}, its record taken away: {removed}; the tooltip \
                     says that private mode ended: {shows}; the host says `{said:?}`; the icon \
                     differs from the ordinary one: {}, from private mode's: {}",
                    killed && gone,
                    looks(&ordinary_icon, &ended_icon),
                    looks(&private_icon, &ended_icon)
                ),
            );
            // Ordinary, in private mode and with the mark, for the eye.
            self.paint_icons();
            marks_picture(self, self.frame, "private-icons");
            set_learning(false);
            let notes = counter("ended_notes_shown");
            self.clear(control);
            type_text("arigatou");
            let first = open_first_list();
            let noted = wait_for(Duration::from_secs(3), || {
                counter("ended_notes_shown") > notes
            });
            pump(Duration::from_millis(200));
            let help = list_help_text();
            marks_picture(self, self.frame, "private-ended");
            self.clear(control);
            wait_for(Duration::from_secs(3), || !list_visible());
            type_text("arigatou");
            let second = open_first_list();
            pump(Duration::from_millis(200));
            let times = counter("ended_notes_shown") - notes;
            let still = self.tooltip();
            let told = ended();
            self.check(
                "private-mode/lost-note",
                first.is_some()
                    && second.is_some()
                    && noted
                    && times == 1
                    && help.as_deref() == Ok(Note::PrivateEnded.text().as_str())
                    && still.ends_with(ENDED)
                    && told.as_deref() == Some("lost-noted"),
                format!(
                    "the first list ({}) has the note: {noted}; two lists had it {times} \
                     time(s); it is the list's help text: {}; the tooltip still says it: {}; \
                     the host says `{told:?}`",
                    first.unwrap_or("none came"),
                    help.as_deref() == Ok(Note::PrivateEnded.text().as_str()),
                    still.ends_with(ENDED)
                ),
            );
            self.clear(control);

            // Opening the menu is seeing it: nothing is said any more.
            let visit = self.visit_menu(VK_ESCAPE, "menu-ended");
            let tooltip = self.tooltip();
            let said = ended();
            self.check(
                "private-mode/lost-seen",
                checked(&visit) == Some(false)
                    && tooltip.ends_with(HIRAGANA)
                    && said.as_deref() == Some("no")
                    && off(),
                format!(
                    "after the menu was opened the tooltip is the ordinary one: {}; the host \
                     says `{said:?}`",
                    tooltip.ends_with(HIRAGANA)
                ),
            );

            // On again, and the next host finds the record of another
            // sign-in, as it would after a sign-out: the first list says
            // that private mode ended, and the settings; the indicator does
            // not. This program must not hear that it is on: one that did
            // is still running, so the user did not sign out, and it would
            // say that private mode was lost.
            let on_again = set_private_mode(true).is_ok() && on();
            let unheard = self.tooltip().ends_with(HIRAGANA);
            let (killed, _) = kill_host();
            let gone = wait_for(Duration::from_secs(10), || host_listening().is_none());
            let changed = PrivateDir::default_path().is_some_and(|dir| {
                let path = dir.join(PRIVATE_RECORD);
                let record = std::fs::read_to_string(&path).unwrap_or_default();
                let words: Vec<&str> = record.split_whitespace().collect();
                let ["on", id, started] = words[..] else {
                    return false;
                };
                let id = u64::from_str_radix(id, 16).unwrap_or_default() ^ 1;
                std::fs::write(&path, format!("on {id:016x} {started}\n")).is_ok()
            });
            let ready = self.wait_for_engine(Duration::from_secs(30));
            // Long enough for the text service to have asked this host.
            for _ in 0..5 {
                self.focus(self.frame);
                self.focus(control);
                pump(Duration::from_millis(300));
            }
            let quiet = self.tooltip().ends_with(HIRAGANA);
            let said = ended();
            let notes = counter("ended_notes_shown");
            let mut lists = Vec::new();
            for _ in 0..2 {
                self.clear(control);
                wait_for(Duration::from_secs(3), || !list_visible());
                type_text("arigatou");
                lists.push(open_first_list().is_some());
                pump(Duration::from_millis(300));
            }
            self.clear(control);
            let times = counter("ended_notes_shown") - notes;
            let told = ended();
            self.check(
                "private-mode/signed-out",
                on_again
                    && unheard
                    && killed
                    && gone
                    && changed
                    && ready
                    && quiet
                    && off()
                    && said.as_deref() == Some("signed-out")
                    && lists == [true, true]
                    && times == 1
                    && told.as_deref() == Some("signed-out-noted"),
                format!(
                    "private mode was on again: {on_again}, unknown to this program: {unheard}; \
                     the host was ended: {}, the record made another sign-in's: {changed}; \
                     the host says `{said:?}`; the tooltip is the ordinary one: {quiet}; two \
                     lists {lists:?} had the note {times} time(s); then the host says \
                     `{told:?}`",
                    killed && gone
                ),
            );
            self.settings_say_private_mode_ended();
            let said = ended();
            self.check(
                "private-mode/signed-out-seen",
                said.as_deref() == Some("no") && off(),
                format!("after the settings said it the host says `{said:?}`"),
            );
        }

        /// No history in the suggestions, as the menu switches it: a word
        /// the user registered leaves the list and comes back, and the
        /// system dictionary's suggestions stay.
        fn presenting(&mut self, control: HWND) {
            let name = "presenting/menu";
            if !self.suggesting(name) {
                return;
            }
            /// A made-up word: no dictionary has one that begins so.
            const KEYS: &str = "nupotesu";
            const READING: &str = "ぬぽてすと";
            const WORD: &str = "発表試験語";
            let connect = || Client::connect(&Endpoint::new(), ClientOptions::default());
            let set = |value: &str| {
                connect()
                    .and_then(|client| client.set_setting(SUGGEST_HISTORY, value))
                    .is_ok()
            };
            let is = |value: &str| {
                wait_for(Duration::from_secs(5), || {
                    user_setting(SUGGEST_HISTORY).is_some_and(|(now, _)| now == value)
                })
            };
            // Whether typing `keys` ends with a list on screen.
            let lists = |probe: &Probe, keys: &str, wanted: bool| {
                probe.focus(control);
                probe.japanese();
                probe.clear(control);
                wait_for(Duration::from_secs(3), || !list_visible());
                type_text(keys);
                wait_for(Duration::from_secs(3), || list_visible() == wanted);
                pump(Duration::from_millis(500));
                let listed = list_visible();
                probe.clear(control);
                listed
            };
            let was = user_setting(SUGGEST_HISTORY);
            let entry = UserEntry {
                reading: READING.to_string(),
                word: WORD.to_string(),
                pos: "名詞".to_string(),
                comment: String::new(),
            };
            // The user's own words are suggested only with learning on.
            let ready = set_learning(true)
                && set("on")
                && connect()
                    .and_then(|client| client.add_entry(&entry))
                    .is_ok();
            let before = lists(self, KEYS, true);

            let checked = |visit: &Result<Vec<MenuItem>, String>| {
                visit
                    .as_ref()
                    .ok()
                    .and_then(|items| items.get(1))
                    .map(|item| item.text == PRESENTING_ITEM.1 && item.checked)
            };
            let letter = u16::from(b'H');
            let first = self.visit_menu(letter, "menu-not-presenting");
            let on = is("off");
            let own = lists(self, KEYS, false);
            let dictionary = lists(self, "arigatou", true);
            let second = self.visit_menu(letter, "menu-presenting");
            let off = is("on");
            let after = lists(self, KEYS, true);
            self.check(
                name,
                ready
                    && checked(&first) == Some(false)
                    && on
                    && checked(&second) == Some(true)
                    && off,
                format!(
                    "set up: {ready}; checked before: {:?}, and choosing it switched the \
                     history off: {on}; checked then: {:?}, and choosing it switched the \
                     history on again: {off}; {}",
                    checked(&first),
                    checked(&second),
                    [first.err(), second.err()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            );
            self.check(
                "presenting/list",
                before && !own && dictionary && after,
                format!(
                    "a registered word is suggested before: {before}, while it is on: {own}, \
                     and after: {after}; the system dictionary's words are suggested while it \
                     is on: {dictionary}"
                ),
            );

            let removed = connect()
                .and_then(|client| client.remove_entry(READING, WORD))
                .is_ok();
            let value = match &was {
                Some((value, true)) => value.as_str(),
                _ => "",
            };
            let restored = set_learning(false) && set(value);
            self.check(
                "presenting/cleanup",
                removed && restored,
                format!("the word removed: {removed}; the setting as it was: {restored}"),
            );
        }

        /// The settings window says that private mode ended, on the page it
        /// opens with.
        fn settings_say_private_mode_ended(&mut self) {
            let name = "private-mode/settings";
            let program = self
                .host
                .as_ref()
                .map(|host| host.with_file_name("tsubame-settings.exe"));
            let Some(program) = program else {
                self.note(name, "skipped: no --host given".into());
                return;
            };
            let started = std::process::Command::new(&program).spawn();
            let opened = wait_for(Duration::from_secs(20), || {
                find_window("#32770", SETTINGS_TITLE).is_some()
            });
            pump(Duration::from_millis(1000));
            let window = find_window("#32770", SETTINGS_TITLE);
            let said = window
                .map(|window| dialog_text(window, PRIVATE_ENDED_LABEL))
                .unwrap_or_default();
            let picture = window.zip(self.screenshot.as_ref()).map(|(window, path)| {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let path = path.with_file_name(format!("{stem}-settings-private-ended.bmp"));
                screenshot(window, None, &path).is_ok()
            });
            self.check(
                name,
                started.is_ok() && opened && said.contains("終わりました"),
                format!(
                    "the settings opened: {opened}; they say that private mode ended: {}; \
                     photographed: {picture:?}",
                    code_points(&said)
                ),
            );
            close_window("#32770", SETTINGS_TITLE);
        }

        /// The mode button: the thing the taskbar's input indicator shows.
        fn indicator(&mut self) {
            let state = diagnostic("indicator").unwrap_or_default();
            self.check(
                "indicator/registered",
                state == "registered",
                format!("the text service says its mode button is `{state}`"),
            );
            let button = match self.framework.as_ref().map(Framework::mode_button) {
                Some(Ok(button)) => button,
                Some(Err(reason)) => {
                    self.check("indicator/item", false, reason);
                    return;
                }
                None => {
                    self.check("indicator/item", false, "no thread manager".into());
                    return;
                }
            };
            let mut info = TF_LANGBARITEMINFO::default();
            // SAFETY: the out-pointer is valid.
            let hr = unsafe { button.GetInfo(&mut info) };
            self.check(
                "indicator/item",
                hr >= 0
                    && same_guid(&info.guidItem, &GUID_LBI_INPUTMODE)
                    && same_guid(&info.clsidService, &CLSID_TSUBAME),
                format!(
                    "the language bar of this thread has an input mode item, and it is \
                     tsubame's ({}, style {:#x})",
                    hex(hr),
                    info.dwStyle
                ),
            );
            self.japanese();
            let japanese = self.icon_of(&button);
            let clicks = counter("mode_clicks");
            let area = RECT::default();
            // SAFETY: the rectangle outlives the call.
            let hr = unsafe { button.OnClick(TF_LBI_CLK_LEFT, POINT::default(), &area) };
            let off = self.mode_becomes("direct");
            let direct = self.icon_of(&button);
            // SAFETY: as above.
            unsafe {
                button.OnClick(TF_LBI_CLK_LEFT, POINT::default(), &area);
            }
            let on = self.mode_becomes("japanese");
            let clicked = counter("mode_clicks") - clicks;
            self.check(
                "indicator/click",
                hr >= 0 && off && on && clicked == 2,
                format!(
                    "a click switches to direct input: {off}, another one back: {on} ({}, \
                     {clicked} click(s) counted)",
                    hex(hr)
                ),
            );
            match (japanese, direct) {
                (Some(japanese), Some(direct)) => self.check(
                    "indicator/icons",
                    japanese.drawn > 0 && direct.drawn > 0 && japanese.pixels != direct.pixels,
                    format!(
                        "{0}x{0} and {1}x{1} pixels; {2} and {3} of them drawn; the two \
                         pictures differ: {4}",
                        japanese.size,
                        direct.size,
                        japanese.drawn,
                        direct.drawn,
                        japanese.pixels != direct.pixels
                    ),
                ),
                (japanese, direct) => self.check(
                    "indicator/icons",
                    false,
                    format!(
                        "icon for Japanese input: {}, for direct input: {}",
                        japanese.is_some(),
                        direct.is_some()
                    ),
                ),
            }
        }

        fn icon_of(&mut self, button: &ITfLangBarItemButton) -> Option<Picture> {
            let mut icon: HICON = null_mut();
            // SAFETY: the out-pointer is valid; the icon is ours to destroy.
            let hr = unsafe { button.GetIcon(&mut icon) };
            if hr < 0 || icon.is_null() {
                return None;
            }
            self.icons.push(icon);
            icon_picture(icon)
        }

        /// Draws the mode icons on a dark strip at the bottom of the probe
        /// window (they are white, as the taskbar wants them), large and
        /// in their own size, so that they are in the screenshot.
        fn paint_icons(&self) {
            if self.icons.is_empty() {
                return;
            }
            // SAFETY: plain GDI calls on our own window with icons we own.
            unsafe {
                let dc = GetDC(self.frame);
                PatBlt(dc, 10, 222, 560, 48, BLACKNESS);
                for (index, icon) in self.icons.iter().take(5).enumerate() {
                    let index = index as i32;
                    DrawIconEx(
                        dc,
                        200 + index * 44,
                        230,
                        *icon,
                        32,
                        32,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                    DrawIconEx(
                        dc,
                        430 + index * 28,
                        238,
                        *icon,
                        0,
                        0,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                }
                ReleaseDC(self.frame, dc);
            }
        }

        /// One press of a key that switches the mode: the mode is `to`
        /// afterwards, the switch happened exactly once, and the
        /// compartment says the same.
        fn switch(&mut self, name: &str, to: &str, press_it: impl FnOnce()) -> bool {
            let before = counter("mode_switches");
            press_it();
            let arrived = self.mode_becomes(to);
            pump(Duration::from_millis(100));
            let switches = counter("mode_switches") - before;
            let said = self.compartment_mode();
            let menu = in_menu_mode();
            let ok = arrived && self.mode() == to && switches == 1 && said == Some(to) && !menu;
            self.check(
                name,
                ok,
                format!(
                    "the text service is in `{}` input after {switches} switch(es); the \
                     compartments say {}; the window is left in menu mode: {menu}",
                    self.mode(),
                    said.unwrap_or("nothing")
                ),
            );
            if menu {
                press(VK_ESCAPE);
            }
            ok
        }

        fn modes(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            self.clear(control);
            self.switch(&format!("{kind}/hankaku-zenkaku-off"), "direct", || {
                press(VK_KANJI);
            });
            type_text("neko");
            self.expect_text(&format!("{kind}/direct-input"), control, "neko");
            self.switch(&format!("{kind}/hankaku-zenkaku-on"), "japanese", || {
                press(VK_KANJI);
            });
            self.clear(control);
            type_text("neko");
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/japanese-again"), control, "ねこ");
        }

        /// The other ways to switch the mode.
        fn mode_keys(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            self.clear(control);
            // Alt+` is what a keyboard without the Japanese keys has.
            self.switch(&format!("{kind}/alt-grave-off"), "direct", || {
                chord(VK_MENU, VK_OEM_3);
            });
            type_text("neko");
            self.expect_text(&format!("{kind}/alt-grave-direct"), control, "neko");
            self.switch(&format!("{kind}/alt-grave-on"), "japanese", || {
                chord(VK_MENU, VK_OEM_3);
            });
            // The conversion key switches Japanese input on.
            self.switch(&format!("{kind}/henkan-prepare"), "direct", || {
                press(VK_KANJI);
            });
            self.switch(&format!("{kind}/henkan-on"), "japanese", || {
                press(VK_CONVERT);
            });
            // An application (or the system's own switch) writes the
            // compartment; the text service follows.
            let written = self.set_open(false);
            let off = self.mode_becomes("direct");
            self.clear(control);
            type_text("neko");
            let direct = wait_for(TEXT_TIMEOUT, || text_of(control) == "neko");
            let back = self.set_open(true) && self.mode_becomes("japanese");
            self.check(
                &format!("{kind}/compartment-off-and-on"),
                written && off && direct && back,
                format!(
                    "0 written: {written}, direct input: {off}, typed as letters: {direct}, \
                     Japanese input again after 1 is written: {back}"
                ),
            );
            self.japanese();
        }

        /// The five input modes: the keys of a Japanese keyboard that
        /// choose them, what each types, what the compartment says, and
        /// the mode an application writes into the compartment.
        fn input_modes(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            // Name, keys, input mode, compartment, typed, committed.
            type Step = (
                &'static str,
                fn(),
                &'static str,
                i32,
                &'static str,
                &'static str,
            );
            let steps: [Step; 4] = [
                (
                    "katakana-key",
                    || press(VK_DBE_KATAKANA),
                    "full-katakana",
                    0x1b,
                    "neko",
                    "ネコ",
                ),
                (
                    "shift-muhenkan-full-width",
                    || chord(VK_SHIFT, VK_NONCONVERT),
                    "full-alphanumeric",
                    0x18,
                    "ok",
                    "ｏｋ",
                ),
                (
                    "eisu-hiragana",
                    || press(VK_DBE_ALPHANUMERIC),
                    "hiragana",
                    0x19,
                    "neko",
                    "ねこ",
                ),
                (
                    "hiragana-key",
                    || {
                        press(VK_DBE_KATAKANA);
                        press(VK_DBE_HIRAGANA);
                    },
                    "hiragana",
                    0x19,
                    "ne",
                    "ね",
                ),
            ];
            for (name, keys, mode, bits, typed, committed) in steps {
                self.clear(control);
                keys();
                let arrived = wait_for(Duration::from_secs(2), || self.input_mode() == mode);
                let said = self.conversion();
                self.check(
                    &format!("{kind}/mode-{name}"),
                    arrived && self.mode() == "japanese" && said == Some(bits),
                    format!(
                        "input mode `{}` (wanted `{mode}`), `{}` input, the conversion \
                         compartment holds {:#x?} (wanted {bits:#x})",
                        self.input_mode(),
                        self.mode(),
                        said
                    ),
                );
                type_text(typed);
                press(VK_RETURN);
                self.expect_text(&format!("{kind}/mode-{name}-typed"), control, committed);
            }
            // 英数 from hiragana: direct input, shown as A.
            self.clear(control);
            self.switch(&format!("{kind}/mode-eisu-direct"), "direct", || {
                press(VK_DBE_ALPHANUMERIC);
            });
            type_text("ok");
            self.expect_text(&format!("{kind}/mode-eisu-direct-typed"), control, "ok");
            // An application asks for half-width katakana.
            self.clear(control);
            let written = self.set_conversion(0x13) && self.set_open(true);
            let arrived = wait_for(Duration::from_secs(2), || {
                self.input_mode() == "half-katakana" && self.mode() == "japanese"
            });
            self.check(
                &format!("{kind}/mode-compartment-half-katakana"),
                written && arrived,
                format!(
                    "0x13 and 1 written: {written}; the text service is in `{}` input, mode \
                     `{}`",
                    self.mode(),
                    self.input_mode()
                ),
            );
            type_text("neko");
            press(VK_RETURN);
            self.expect_text(
                &format!("{kind}/mode-compartment-half-katakana-typed"),
                control,
                "ﾈｺ",
            );
            // Ctrl+Caps Lock is the ひらがな key of a keyboard without one.
            // Whether Windows still toggles Caps Lock under it, and which
            // key the layout makes of it, is the keyboard layout's
            // business, not the text service's: noted.
            self.clear(control);
            // SAFETY: plain queries of this thread's keyboard state and
            // layout.
            let (caps_before, layout) = unsafe {
                (
                    GetKeyState(i32::from(VK_CAPITAL)) & 1 != 0,
                    GetKeyboardLayout(0) as usize,
                )
            };
            let taken = counter("keys");
            watch_keys();
            chord(VK_CONTROL, VK_CAPITAL);
            let arrived = wait_for(Duration::from_secs(2), || self.input_mode() == "hiragana");
            let passed = keys_arrived();
            let taken = counter("keys") - taken;
            // SAFETY: as above.
            let caps_after = unsafe { GetKeyState(i32::from(VK_CAPITAL)) } & 1 != 0;
            self.check(
                &format!("{kind}/mode-ctrl-caps-lock"),
                arrived,
                format!(
                    "input mode `{}` (wanted `hiragana`); the text service took {taken} key(s); \
                     the window got {passed}",
                    self.input_mode()
                ),
            );
            self.note(
                &format!("{kind}/mode-ctrl-caps-lock-toggle"),
                format!(
                    "Caps Lock was {}, and is {} after Ctrl+Caps Lock; keyboard layout {layout:#x}",
                    if caps_before { "on" } else { "off" },
                    if caps_after { "on" } else { "off" }
                ),
            );
            if caps_after != caps_before {
                press(VK_CAPITAL);
            }

            // The ImeOn (あ) and ImeOff (A) keys with modifiers, as
            // Microsoft's template has them: Shift+あ katakana, あ
            // hiragana; while typing Ctrl+A the next kana type, Shift+A
            // full-width letters.
            self.clear(control);
            chord(VK_SHIFT, VK_IME_ON);
            let katakana = wait_for(Duration::from_secs(2), || {
                self.input_mode() == "full-katakana"
            });
            press(VK_IME_ON);
            let hiragana = wait_for(Duration::from_secs(2), || self.input_mode() == "hiragana");
            self.check(
                &format!("{kind}/mode-shift-ime-on"),
                katakana && hiragana,
                format!(
                    "Shift+ImeOn gave full-width katakana: {katakana}; ImeOn then hiragana: \
                     {hiragana} (`{}`)",
                    self.input_mode()
                ),
            );
            for (name, modifier, expected) in [
                ("ctrl-ime-off-typing", VK_CONTROL, "ネコ"),
                ("shift-ime-off-typing", VK_SHIFT, "ｎｅｋｏ"),
            ] {
                self.clear(control);
                type_text("neko");
                chord(modifier, VK_IME_OFF);
                press(VK_RETURN);
                self.expect_text(&format!("{kind}/mode-{name}"), control, expected);
            }
            self.clear(control);
            self.japanese();
        }

        /// What the keyboard layout types with the kana lock on, compared
        /// with tsubame's copy of the arrangement it has
        /// ([`kana_input::Arrangement`]): the one for a Japanese keyboard,
        /// or the one for a 101/102-key keyboard. The arrangement is
        /// returned, for typing kana with it.
        fn kana_layout(&mut self) -> Option<kana_input::Arrangement> {
            let name = "kana-input/layout-table";
            // SAFETY: a plain query of this thread's keyboard layout.
            let layout = unsafe { GetKeyboardLayout(0) } as usize;
            if layout & 0xFFFF != 0x0411 {
                self.note(
                    name,
                    format!("skipped: keyboard layout {layout:#x} is not Japanese"),
                );
                return None;
            }
            let arrangement = layout_arrangement();
            let mut differ = Vec::new();
            let mut compared = 0;
            for (scan, _, _) in arrangement.keys() {
                for shift in [false, true] {
                    let (vk, got) = layout_kana(scan, shift);
                    compared += 1;
                    let from_layout = got.and_then(kana_input::from_layout);
                    let table = arrangement.kana(scan, shift);
                    if from_layout != table {
                        let show = |c: Option<char>| {
                            c.map_or("nothing".to_string(), |c| code_points(&c.to_string()))
                        };
                        differ.push(format!(
                            "scan {scan:#04x}{} (VK {vk:#04x}): the layout {}, the table {}",
                            if shift { " with Shift" } else { "" },
                            show(got),
                            show(table)
                        ));
                    }
                }
            }
            self.check(
                name,
                differ.is_empty(),
                format!(
                    "layout {layout:#x}, the arrangement for {}: {compared} keys and Shift \
                     forms compared; {}",
                    match arrangement {
                        kana_input::Arrangement::Jis => "a Japanese keyboard (106/109 keys)",
                        kana_input::Arrangement::Us => "a 101/102-key keyboard",
                    },
                    if differ.is_empty() {
                        "all agree".to_string()
                    } else {
                        differ.join("; ")
                    }
                ),
            );
            Some(arrangement)
        }

        /// Kana input, switched on with the command-line tool: the keys
        /// type the kana printed on them, the sound marks join the kana
        /// before them, the ろ and ¥ keys type different kana, Shift types
        /// the small kana, and Alt+あ switches back to romaji.
        fn kana_input(&mut self, control: HWND) {
            let arrangement = self.kana_layout().unwrap_or(kana_input::Arrangement::Jis);
            let name = "kana-input/setting";
            if !user_data().is_some_and(|status| status.available) {
                self.note(name, "skipped: this host keeps nothing for the user".into());
                return;
            }
            let method = || {
                Client::connect(&Endpoint::new(), ClientOptions::default())
                    .ok()
                    .and_then(|client| client.setting(INPUT_METHOD).ok())
            };
            match method() {
                None => {
                    self.note(name, "skipped: this host has no settings".into());
                    return;
                }
                Some(setting) if setting.user_set => {
                    // On a person's machine the choice is theirs.
                    self.note(name, "skipped: the user has chosen an input method".into());
                    return;
                }
                Some(_) => {}
            }
            let Some(tool) = command_line_tool() else {
                self.note(name, "skipped: tsubame.exe is not next to the probe".into());
                return;
            };
            let run = |arguments: &[&str]| {
                std::process::Command::new(&tool)
                    .args(arguments)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success())
            };
            self.focus(control);
            self.japanese();
            self.clear(control);
            let tables = counter("key_tables");
            let set = run(&["settings", "set", "input.method", "kana"]);
            // Taken at a key release, at most a second later.
            let taken = wait_for(Duration::from_secs(10), || {
                press(VK_SHIFT);
                pump(Duration::from_millis(200));
                counter("key_tables") > tables
            });
            let conversion = self.conversion();
            let roman = conversion.map(|bits| bits as u32 & modes::ROMAN != 0);
            self.check(
                name,
                set && taken && roman == Some(false),
                format!(
                    "set: {set}; taken by the text service at a key release: {taken}; the \
                     conversion compartment holds {conversion:#x?}, ROMAN set: {roman:?}"
                ),
            );

            // か ゛ は ゜ う ゛ ろ ー ぁ を っ, on the keys the layout's
            // arrangement has them on: ろ and ー are where the two differ.
            self.clear(control);
            let kana_keys = counter("kana_keys");
            let mut keys = Vec::new();
            for kana in "か゛は゜う゛ろーぁをっ".chars() {
                let Some((scan, shift)) = arrangement.keys().find_map(|(scan, plain, shifted)| {
                    (plain == kana)
                        .then_some((scan, false))
                        .or((shifted == kana).then_some((scan, true)))
                }) else {
                    continue;
                };
                // SAFETY: a plain query of the keyboard layout.
                let vk = unsafe { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK) } as u16;
                keys.push(format!("{}{scan:#04x}", if shift { "Shift+" } else { "" }));
                if shift {
                    chord(VK_SHIFT, vk);
                } else {
                    press(vk);
                }
            }
            let kana_keys = counter("kana_keys") - kana_keys;
            press(VK_RETURN);
            self.expect_text("kana-input/typed", control, "がぱゔろーぁをっ");
            self.note(
                "kana-input/typed-keys",
                format!(
                    "{kana_keys} of the {} keys typed a kana; by scan code: {}",
                    keys.len(),
                    keys.join(" ")
                ),
            );
            // ね こ, converted.
            self.clear(control);
            press(VK_OEM_COMMA);
            press(b'B' as u16);
            press(VK_SPACE);
            press(VK_RETURN);
            self.expect_text("kana-input/converted", control, "猫");
            // F10 writes the keys: ち か were A and T.
            self.clear(control);
            press(b'A' as u16);
            press(b'T' as u16);
            press(VK_F10);
            if in_menu_mode() {
                press(VK_ESCAPE);
            }
            press(VK_RETURN);
            self.expect_text("kana-input/f10", control, "at");

            // Alt+あ: back to romaji, kept as the user's setting.
            self.clear(control);
            let written = counter("settings_written");
            watch_keys();
            chord(VK_MENU, VK_IME_ON);
            let passed = keys_arrived();
            let menu = in_menu_mode();
            if menu {
                press(VK_ESCAPE);
            }
            let back = wait_for(Duration::from_secs(3), || {
                method().is_some_and(|setting| setting.value == "romaji")
            });
            let written = counter("settings_written") - written;
            let conversion = self.conversion();
            let roman = conversion.map(|bits| bits as u32 & modes::ROMAN != 0);
            self.check(
                "kana-input/alt-ime-on",
                back && written == 1 && roman == Some(true) && !menu,
                format!(
                    "the setting is romaji again: {back}; written by the text service: \
                     {written}; the conversion compartment holds {conversion:#x?}, ROMAN set: \
                     {roman:?}; the window got {passed}; a menu opened: {menu}"
                ),
            );
            type_text("ka");
            press(VK_RETURN);
            self.expect_text("kana-input/romaji-again", control, "か");
            let reset = run(&["settings", "reset", "input.method"]);
            if !reset {
                self.check(
                    "kana-input/reset",
                    false,
                    "the setting could not be put back".into(),
                );
            }
            // Taken before the next test types.
            let tables = counter("key_tables");
            wait_for(Duration::from_secs(5), || {
                press(VK_SHIFT);
                pump(Duration::from_millis(200));
                counter("key_tables") > tables
            });
            self.clear(control);
            self.japanese();
        }

        /// A romaji table of the user's own, imported with the
        /// command-line tool in Google Japanese Input's format: the next
        /// word follows it, a symbol key in it (`;`) included, and the
        /// built-in table is back after `romaji reset`.
        fn romaji_table(&mut self, control: HWND) {
            let name = "romaji-table/import";
            if !user_data().is_some_and(|status| status.available) {
                self.note(name, "skipped: this host keeps nothing for the user".into());
                return;
            }
            let table = || {
                Client::connect(&Endpoint::new(), ClientOptions::default())
                    .ok()
                    .and_then(|client| client.setting(ROMAJI_TABLE).ok())
            };
            match table() {
                None => {
                    self.note(name, "skipped: this host has no settings".into());
                    return;
                }
                Some(setting) if setting.user_set => {
                    // On a person's machine the table may be their own.
                    self.note(name, "skipped: the user has a romaji table".into());
                    return;
                }
                Some(_) => {}
            }
            let Some(tool) = command_line_tool() else {
                self.note(name, "skipped: tsubame.exe is not next to the probe".into());
                return;
            };
            let run = |arguments: &[&std::ffi::OsStr]| {
                std::process::Command::new(&tool)
                    .args(arguments)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success())
            };
            // The built-in table as `romaji export` prints it, and two
            // rules of the user's: `zq` for a word, `;` for っ.
            let exported = std::process::Command::new(&tool)
                .args(["romaji", "export"])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
                .unwrap_or_default();
            let file = std::env::temp_dir().join("tsubame-probe-romaji.txt");
            let written = std::fs::write(&file, format!("{exported}zq\t猫\n;\tっ\n")).is_ok();
            let imported =
                written && run(&["romaji".as_ref(), "import".as_ref(), file.as_os_str()]);
            let _ = std::fs::remove_file(&file);
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("zq");
            let semicolon = type_symbol(';');
            type_text("ka");
            press(VK_RETURN);
            let ok = imported && semicolon;
            let rules = exported.lines().count();
            let text = text_of(control);
            self.check(
                name,
                ok && text == "猫っか",
                format!(
                    "the built-in table exported: {rules} rules; imported with two more: \
                     {imported}; `zq` `;` `ka` typed {} (a key for `;`: {semicolon})",
                    code_points(&text)
                ),
            );
            let reset = run(&["romaji".as_ref(), "reset".as_ref()]);
            self.clear(control);
            type_text("zq");
            press(VK_ESCAPE);
            press(VK_ESCAPE);
            type_text("ka");
            press(VK_RETURN);
            self.expect_text("romaji-table/reset", control, "か");
            if !reset {
                self.check(
                    "romaji-table/reset-command",
                    false,
                    "the table could not be put back".into(),
                );
            }
            self.clear(control);
        }

        /// A key table of the user's own, imported with the command-line
        /// tool: the text service takes it from the host when the focus
        /// moves, and a key bound only there works.
        fn key_table(&mut self, control: HWND, other: HWND) {
            let name = "key-table/import";
            if !user_data().is_some_and(|status| status.available) {
                self.note(name, "skipped: this host keeps nothing for the user".into());
                return;
            }
            // On a person's machine the keys may be their own: left alone.
            let chosen = Client::connect(&Endpoint::new(), ClientOptions::default())
                .ok()
                .and_then(|client| {
                    let preset = client.setting(KEYS_PRESET).ok()?;
                    let table = client.setting(KEYS_TABLE).ok()?;
                    Some(preset.user_set || table.user_set)
                });
            match chosen {
                None => {
                    self.note(name, "skipped: this host has no settings".into());
                    return;
                }
                Some(true) => {
                    self.note(
                        name,
                        "skipped: the user has chosen keys of their own".into(),
                    );
                    return;
                }
                Some(false) => {}
            }
            let Some(tool) = command_line_tool() else {
                self.note(name, "skipped: tsubame.exe is not next to the probe".into());
                return;
            };
            let run = |arguments: &[&std::ffi::OsStr]| {
                succeeds("tsubame", std::process::Command::new(&tool).args(arguments))
            };
            let typed = |probe: &mut Probe| {
                probe.focus(control);
                probe.japanese();
                probe.clear(control);
                type_text("neko");
                chord(VK_CONTROL, VK_J);
                press(VK_RETURN);
                wait_for(TEXT_TIMEOUT, || !text_of(control).is_empty());
                text_of(control)
            };
            // Microsoft IME's keys bind nothing to Ctrl+J while typing.
            let before = typed(self);
            let file =
                std::env::temp_dir().join(format!("tsubame-keys-{}.txt", std::process::id()));
            let table = "status\tkey\tcommand\nComposition\tCtrl j\tConvertToFullKatakana\n";
            if std::fs::write(&file, table).is_err() {
                self.check(name, false, "could not write the file to import".into());
                return;
            }
            let tables = counter("key_tables");
            let imported = run(&["keys".as_ref(), "import".as_ref(), file.as_os_str()]);
            let _ = std::fs::remove_file(&file);
            // The text service asks again after a key is released, at most
            // once a second: the focus need not move.
            let asked = Instant::now();
            let taken = wait_for(Duration::from_secs(10), || {
                press(VK_SHIFT);
                pump(Duration::from_millis(200));
                counter("key_tables") > tables
            });
            let took = asked.elapsed();
            let after = typed(self);
            self.check(
                name,
                imported && taken && before == "ねこ" && after == "ネコ",
                format!(
                    "imported: {imported}; taken by the text service at a key release, \
                     without a focus change: {taken}, {} ms after the import; Ctrl+J while \
                     typing gave {} before and {} after",
                    took.as_millis(),
                    code_points(&before),
                    code_points(&after)
                ),
            );
            let tables = counter("key_tables");
            let reset = run(&["keys".as_ref(), "reset".as_ref()]);
            let taken = wait_for(Duration::from_secs(10), || {
                self.focus(other);
                pump(Duration::from_millis(600));
                self.focus(control);
                counter("key_tables") > tables
            });
            let again = typed(self);
            self.check(
                "key-table/reset",
                reset && taken && again == "ねこ",
                format!(
                    "reset: {reset}; taken: {taken}; Ctrl+J while typing gives {}",
                    code_points(&again)
                ),
            );
            self.clear(control);
        }

        /// The everyday keys of a Japanese input method.
        fn keys(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            for (name, key, expected) in [
                ("f7-katakana", VK_F7, "ネコ"),
                ("f8-half-width-katakana", VK_F8, "ﾈｺ"),
                ("f9-full-width-letters", VK_F9, "ｎｅｋｏ"),
                ("f10-letters", VK_F10, "neko"),
            ] {
                self.clear(control);
                type_text("neko");
                press(key);
                let menu = in_menu_mode();
                if menu {
                    // F10 opens the menu of a window that lets it through.
                    self.check(
                        &format!("{kind}/{name}-menu"),
                        false,
                        "the key reached the window and opened its menu".into(),
                    );
                    press(VK_ESCAPE);
                }
                press(VK_RETURN);
                self.expect_text(&format!("{kind}/{name}"), control, expected);
            }
            self.clear(control);
            type_text("neko");
            press(VK_F7);
            press(VK_F6);
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/f6-hiragana"), control, "ねこ");

            // Escape goes back one step at a time: the list, the
            // conversion, the kana.
            self.clear(control);
            type_text("nihongo");
            press(VK_SPACE);
            press(VK_SPACE);
            let class = wide(CANDIDATE_WINDOW_CLASS);
            let listed = wait_for(Duration::from_secs(3), || {
                // SAFETY: the class name is NUL-terminated.
                unsafe {
                    let window = FindWindowW(class.as_ptr(), null());
                    !window.is_null() && IsWindowVisible(window) != 0
                }
            });
            press(VK_ESCAPE);
            let closed = wait_for(Duration::from_secs(2), || {
                // SAFETY: as above.
                unsafe {
                    let window = FindWindowW(class.as_ptr(), null());
                    window.is_null() || IsWindowVisible(window) == 0
                }
            });
            let first = self.phase();
            press(VK_ESCAPE);
            let second = self.phase();
            self.check(
                &format!("{kind}/escape-levels"),
                listed && closed && first == "converting" && second == "composing",
                format!(
                    "the list was open: {listed}; after one Escape it is closed: {closed} and \
                     the text service is `{first}`; after another it is `{second}`"
                ),
            );
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/escape-to-kana"), control, "にほんご");

            // With nothing being composed, the space bar types the
            // full-width space.
            self.clear(control);
            press(VK_SPACE);
            self.expect_text(&format!("{kind}/full-width-space"), control, "\u{3000}");

            // A digit picks from the open list.
            self.clear(control);
            type_text("neko");
            press(VK_SPACE);
            press(VK_SPACE);
            type_text("2");
            press(VK_RETURN);
            let picked = wait_for(TEXT_TIMEOUT, || !text_of(control).is_empty());
            let got = text_of(control);
            self.check(
                &format!("{kind}/digit-picks"),
                picked && !got.contains('2') && self.phase() == "idle",
                format!("the control has {}", code_points(&got)),
            );

            // Shift+Left makes the phrase shorter, Shift+Right longer. What
            // the words become is the dictionary's business; that the keys
            // arrive and nothing is lost is checked here.
            self.clear(control);
            let before = counter("resizes");
            type_text("kyouhaharedesu");
            press(VK_SPACE);
            chord(VK_SHIFT, VK_LEFT);
            let shorter = counter("resizes") - before;
            chord(VK_SHIFT, VK_RIGHT);
            let both = counter("resizes") - before;
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || {
                !text_of(control).is_empty() && self.phase() == "idle"
            });
            let got = text_of(control);
            self.check(
                &format!("{kind}/resize-phrase"),
                committed && shorter == 1 && both == 2,
                format!(
                    "resized {shorter} time(s) after Shift+Left and {both} after Shift+Right; \
                     the control has {}",
                    code_points(&got)
                ),
            );
        }

        /// Character widths, a Latin word, the cursor inside the
        /// composition, and taking a commit back.
        fn editing(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();

            // Symbols and digits are full-width in Japanese input.
            self.clear(control);
            type_text("neko");
            chord(VK_SHIFT, VK_OEM_2);
            chord(VK_SHIFT, u16::from(b'1'));
            type_text("12");
            press(VK_RETURN);
            self.expect_text(
                &format!("{kind}/full-width-symbols-and-digits"),
                control,
                "ねこ？！１２",
            );

            // A capital letter starts a Latin word, digits included.
            self.clear(control);
            type_text("neko");
            chord(VK_SHIFT, u16::from(b'W'));
            type_text("indows11");
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/latin-word"), control, "ねこWindows11");

            // After two capitals a small letter is kana again.
            self.clear(control);
            chord(VK_SHIFT, u16::from(b'P'));
            chord(VK_SHIFT, u16::from(b'C'));
            type_text("wo");
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/latin-abbreviation"), control, "PCを");

            // The cursor moves inside the composition; keys are typed
            // where it is.
            self.clear(control);
            type_text("nekosakana");
            press(VK_LEFT);
            press(VK_LEFT);
            press(VK_LEFT);
            let (mut from, mut to) = (0u32, 0u32);
            // SAFETY: both pointers are valid for the call, which writes
            // one number to each.
            unsafe {
                SendMessageW(
                    control,
                    EM_GETSEL,
                    &raw mut from as WPARAM,
                    &raw mut to as LPARAM,
                );
            }
            self.note(
                &format!("{kind}/cursor-inside"),
                format!(
                    "with the cursor moved three kana back in a composition of five, the \
                     control reports its selection as {from}..{to}"
                ),
            );
            type_text("ga");
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/cursor-inside"), control, "ねこがさかな");

            // Delete and Backspace on either side of it.
            self.clear(control);
            type_text("nekogasakana");
            press(VK_HOME);
            press(VK_DELETE);
            press(VK_DELETE);
            press(VK_END);
            press(VK_BACK);
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/delete-inside"), control, "がさか");

            // Ctrl+Backspace right after a commit makes it a conversion
            // again. That needs the committed text from the document; a
            // control that keeps it from the text service keeps the text.
            self.clear(control);
            type_text("nihongo");
            press(VK_SPACE);
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || text_of(control) == "日本語");
            let taken = counter("retractions");
            let failed = counter("retractions_failed");
            chord(VK_CONTROL, VK_BACK);
            let taken = counter("retractions") - taken;
            let failed = counter("retractions_failed") - failed;
            let phase = self.phase();
            // Out of the conversion, and commit the kana instead.
            press(VK_ESCAPE);
            press(VK_RETURN);
            let expected = if taken == 1 {
                "にほんご"
            } else {
                "日本語"
            };
            let settled = wait_for(TEXT_TIMEOUT, || {
                text_of(control) == expected && self.phase() == "idle"
            });
            let got = text_of(control);
            let consistent = if taken == 1 {
                failed == 0 && phase == "converting"
            } else {
                taken == 0 && failed == 1 && phase == "idle"
            };
            self.check(
                &format!("{kind}/take-commit-back"),
                committed && settled && consistent,
                format!(
                    "taken back: {taken}, could not be: {failed}; the text service was \
                     `{phase}` afterwards; after Escape and Enter the control has {}",
                    code_points(&got)
                ),
            );
            if kind == "richedit" {
                self.check(
                    &format!("{kind}/take-commit-back-works"),
                    taken == 1,
                    "a control that gives the text service its text lets it take a \
                     commit back"
                        .into(),
                );
            }

            // The same when the text has changed since the commit: the
            // text stays, and nothing is composed.
            self.clear(control);
            type_text("nihongo");
            press(VK_SPACE);
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || text_of(control) == "日本語");
            // SAFETY: a NUL-terminated string.
            unsafe {
                SetWindowTextW(control, wide("x").as_ptr());
            }
            pump(KEY_PAUSE);
            let failed = counter("retractions_failed");
            chord(VK_CONTROL, VK_BACK);
            let failed = counter("retractions_failed") - failed;
            let phase = self.phase();
            let got = text_of(control);
            self.check(
                &format!("{kind}/take-back-changed-text"),
                committed && failed == 1 && phase == "idle" && got == "x",
                format!(
                    "could not be taken back: {failed}; the text service is `{phase}`; the \
                     control has {}",
                    code_points(&got)
                ),
            );
        }

        /// Escape after a reconversion goes back one step at a time: the
        /// list closes, the reading shows (`reading`: the whole control),
        /// the text is as it was (`original`). Says whether the reading
        /// and then the original were seen.
        fn escape_back(&self, control: HWND, reading: &str, original: &str) -> (bool, bool) {
            press(VK_ESCAPE);
            press(VK_ESCAPE);
            let read = wait_for(TEXT_TIMEOUT, || text_of(control) == reading);
            press(VK_ESCAPE);
            let restored = wait_for(TEXT_TIMEOUT, || {
                text_of(control) == original && self.phase() == "idle"
            });
            (read, restored)
        }

        /// An application asks for a reconversion of its selection through
        /// the function of `provider` (tsubame's, or the system's, which
        /// may pass it on): `QueryRange`, then `Reconvert` on what that
        /// returned. Says whether the range was convertible and what
        /// `Reconvert` returned.
        fn ask_reconversion(&self, provider: &GUID) -> Result<(bool, HRESULT), String> {
            let framework = self.framework.as_ref().ok_or("no framework")?;
            let context = framework
                .focused_document()
                .ok_or("the framework would not say which document has the focus")?;
            let range = framework
                .selection(&context)
                .ok_or("the selection could not be read")?;
            let function = framework.reconversion(provider)?;
            let mut raw = null_mut();
            let mut convertible = 0;
            // SAFETY: the range is live; the out-pointers are valid, and a
            // returned range comes with a reference for us.
            let (hr, new_range) = unsafe {
                let hr = function.QueryRange(range.as_raw(), &mut raw, &mut convertible);
                (hr, ITfRange::from_raw(raw))
            };
            if hr < 0 {
                return Err(format!("QueryRange failed: {}", hex(hr)));
            }
            let Some(new_range) = new_range.filter(|_| convertible != 0) else {
                return Ok((false, 0));
            };
            // SAFETY: the range is live.
            let hr = unsafe { function.Reconvert(new_range.as_raw()) };
            pump(Duration::from_millis(100));
            Ok((true, hr))
        }

        /// Committed text becomes a conversion again (再変換): the
        /// selection with the conversion key, the phrase at a caret, in
        /// direct input, and when the application asks.
        fn reconversion(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            // A control that keeps its text from the text service cannot
            // have it reconverted; there nothing may change. Where it
            // works, all of it is checked.
            let rich = kind == "richedit";

            // The selection and the conversion key.
            self.clear(control);
            put_text(control, "日本語", 0, -1);
            let made = counter("reconversions");
            let empty = counter("reconversions_empty");
            press(VK_CONVERT);
            let made = counter("reconversions") - made;
            let empty = counter("reconversions_empty") - empty;
            let phase = self.phase();
            let listed = made == 1 && list_shown();
            let kept = text_of(control);
            let (read, restored) = if made == 1 {
                self.escape_back(control, "にほんご", "日本語")
            } else {
                (false, text_of(control) == "日本語")
            };
            let consistent = if made == 1 {
                phase == "converting" && listed && kept == "日本語" && read && restored
            } else {
                made == 0 && empty == 1 && phase == "idle" && restored
            };
            self.check(
                &format!("{kind}/reconvert-selection"),
                consistent && (made == 1 || !rich),
                format!(
                    "reconverted: {made}, nothing to take: {empty}; the text service was \
                     `{phase}`, the list shown: {listed}, the control had {}; Escape twice \
                     showed the reading: {read}; once more, the original is back: {restored}",
                    code_points(&kept)
                ),
            );

            // Another candidate replaces the selection, and only it.
            self.clear(control);
            put_text(control, "日本語", 0, -1);
            let made = counter("reconversions");
            press(VK_CONVERT);
            let made = counter("reconversions") - made;
            press(VK_DOWN);
            press(VK_RETURN);
            let settled = wait_for(TEXT_TIMEOUT, || {
                self.phase() == "idle" && text_of(control) != "日本語"
            });
            let got = text_of(control);
            let replaced = settled && !got.contains("日本語") && got.chars().count() <= 4;
            let consistent = if made == 1 {
                replaced
            } else {
                text_of(control) == "日本語"
            };
            self.check(
                &format!("{kind}/reconvert-choose"),
                consistent && (made == 1 || !rich),
                format!(
                    "reconverted: {made}; after Down and Enter the control has {}",
                    code_points(&got)
                ),
            );

            // A caret: the phrase there, and only it (two phrases:
            // 日本語を | 話す).
            self.clear(control);
            put_text(control, "日本語を話す", 1, 1);
            let made = counter("reconversions");
            press(VK_CONVERT);
            let made = counter("reconversions") - made;
            let phase = self.phase();
            let (read, restored) = if made == 1 {
                self.escape_back(control, "にほんごを話す", "日本語を話す")
            } else {
                (false, text_of(control) == "日本語を話す")
            };
            let consistent = if made == 1 {
                phase == "converting" && read && restored
            } else {
                phase == "idle" && restored
            };
            self.check(
                &format!("{kind}/reconvert-caret"),
                consistent && (made == 1 || !rich),
                format!(
                    "reconverted: {made}; the text service was `{phase}`; Escape twice showed \
                     the reading of the phrase only: {read}; the original is back: {restored}"
                ),
            );

            // In direct input the key switches Japanese input on and takes
            // a selection; a caret alone is left alone.
            self.clear(control);
            put_text(control, "日本語", 0, -1);
            let off = self.set_open(false) && self.mode_becomes("direct");
            let made = counter("reconversions");
            press(VK_CONVERT);
            let made = counter("reconversions") - made;
            let on = self.mode_becomes("japanese");
            let (read, restored) = if made == 1 {
                self.escape_back(control, "にほんご", "日本語")
            } else {
                (false, text_of(control) == "日本語")
            };
            put_text(control, "日本語", 1, 1);
            let off_again = self.set_open(false) && self.mode_becomes("direct");
            let caret = counter("reconversions");
            press(VK_CONVERT);
            let caret = counter("reconversions") - caret;
            let on_again = self.mode_becomes("japanese");
            let untouched = text_of(control) == "日本語" && self.phase() == "idle";
            let consistent = off
                && on
                && off_again
                && on_again
                && caret == 0
                && untouched
                && restored
                && (made == 0 || read);
            self.check(
                &format!("{kind}/reconvert-in-direct-input"),
                consistent && (made == 1 || !rich),
                format!(
                    "direct input: {off}; the key switched Japanese input on: {on} and \
                     reconverted the selection: {made}, which Escape put back: {restored}; with \
                     a caret it switched on: {on_again} and reconverted {caret}; the text is \
                     untouched: {untouched}"
                ),
            );
            self.japanese();

            // An application that asks (a menu item of its own), through
            // the function tsubame registers with the framework.
            self.clear(control);
            put_text(control, "日本語", 0, -1);
            let made = counter("reconversions");
            let asked = self.ask_reconversion(&CLSID_TSUBAME);
            let made = counter("reconversions") - made;
            let phase = self.phase();
            let (read, restored) = if made == 1 {
                self.escape_back(control, "にほんご", "日本語")
            } else {
                (false, text_of(control) == "日本語")
            };
            // Where the text service cannot see the program's text,
            // QueryRange says so and nothing changes.
            let consistent = match &asked {
                Ok((true, hr)) if *hr >= 0 => {
                    made == 1 && phase == "converting" && read && restored
                }
                Ok((false, _)) => made == 0 && phase == "idle" && restored,
                _ => false,
            };
            self.check(
                &format!("{kind}/reconvert-asked-by-application"),
                consistent && (made == 1 || !rich),
                format!(
                    "QueryRange and Reconvert: {asked:?}; reconverted: {made}; the text service \
                     was `{phase}`; Escape showed the reading: {read}, then the original: \
                     {restored}"
                ),
            );

            // The same through the system's function provider, which
            // applications also use. Whether the system passes the request
            // on to the input method is Windows's business: reported.
            self.clear(control);
            put_text(control, "日本語", 0, -1);
            let made = counter("reconversions");
            let asked = self.ask_reconversion(&GUID_SYSTEM_FUNCTIONPROVIDER);
            let made = counter("reconversions") - made;
            let phase = self.phase();
            let (read, restored) = if made == 1 {
                self.escape_back(control, "にほんご", "日本語")
            } else {
                (false, text_of(control) == "日本語")
            };
            self.note(
                &format!("{kind}/reconvert-through-system-provider"),
                format!(
                    "QueryRange and Reconvert: {asked:?}; reconverted by tsubame: {made}; the \
                     text service was `{phase}`; Escape showed the reading: {read}, then the \
                     original: {restored}"
                ),
            );
            self.check(
                &format!("{kind}/reconvert-through-system-provider-leaves-text"),
                restored,
                format!(
                    "whatever the system did, the control has {}",
                    code_points(&text_of(control))
                ),
            );

            // Reconverting teaches nothing by itself: not when it is
            // cancelled, not when the text is committed unchanged.
            if rich && self.learning_was.is_some() {
                let on = set_learning(true);
                let before = user_data().map_or(u32::MAX, |status| status.lessons);
                self.clear(control);
                put_text(control, "日本語", 0, -1);
                press(VK_CONVERT);
                let (_, cancelled) = self.escape_back(control, "にほんご", "日本語");
                put_text(control, "日本語", 0, -1);
                press(VK_CONVERT);
                press(VK_RETURN);
                let unchanged = wait_for(TEXT_TIMEOUT, || {
                    text_of(control) == "日本語" && self.phase() == "idle"
                });
                let after = user_data().map_or(0, |status| status.lessons);
                set_learning(false);
                self.check(
                    &format!("{kind}/reconvert-teaches-nothing-by-itself"),
                    on && cancelled && unchanged && after == before,
                    format!(
                        "learning on: {on}; cancelled: {cancelled}; committed unchanged: \
                         {unchanged}; lessons before: {before}, after: {after}"
                    ),
                );
            }
            self.clear(control);
        }

        /// Puts `日本語を話す` into a rich edit control with `effects` (bold
        /// or italic, by UTF-16 unit) and nothing to undo, and selects
        /// `0..select` of it. Returns the formatting: `.` plain, `b` bold,
        /// `i` italic, `B` both.
        fn lay_out(&self, control: HWND, effects: &[(isize, u32)], select: isize) -> String {
            self.clear(control);
            put_text(control, "日本語を話す", 0, 0);
            set_effects(control, 0, -1, 0);
            for &(at, effect) in effects {
                set_effects(control, at, at + 1, effect);
            }
            // SAFETY: a message to our own control.
            unsafe {
                SendMessageW(control, EM_EMPTYUNDOBUFFER, 0, 0);
            }
            let before = effects_of(control);
            // SAFETY: as above.
            unsafe {
                SendMessageW(control, EM_SETSEL, 0, select as LPARAM);
            }
            pump(Duration::from_millis(100));
            before
        }

        /// [`Probe::lay_out`], then a letter typed after the text that the
        /// control can undo (the history a reconversion must keep), and
        /// all of `日本語を話す` selected: two phrases, 日本語を | 話す.
        fn formatted(&self, control: HWND, effects: &[(isize, u32)]) -> String {
            self.lay_out(control, effects, 0);
            type_undoable(control, "x");
            let before = effects_of(control);
            // SAFETY: a message to our own control.
            unsafe {
                SendMessageW(control, EM_SETSEL, 0, 6);
            }
            pump(Duration::from_millis(100));
            before
        }

        /// After a reconversion of [`Probe::formatted`] text that left the
        /// text as it was: the reconversion added nothing to the control's
        /// undo history, and took nothing out. One undo takes back the
        /// letter typed before it and changes nothing else: the text and
        /// its formatting are as they were just before the undo, without
        /// the letter.
        fn check_undo_history(&mut self, name: &str, control: HWND) {
            let now = effects_of(control);
            let (undoable, text, effects) = undo_once(control);
            let ok = undoable && text == "日本語を話す" && now.get(..6) == Some(effects.as_str());
            self.check(
                name,
                ok,
                format!(
                    "the control could undo: {undoable}; one undo left {} formatted {effects} \
                     (before the undo: {now})",
                    code_points(&text)
                ),
            );
        }

        /// What a reconversion does to the formatting of the text it takes,
        /// and to the control's undo history: committed unchanged,
        /// cancelled (Escape back through the reading to the original),
        /// and committed with one phrase changed. The text is
        /// `日本語を話す` and a letter typed after it that the control can
        /// undo; the reconversion takes `日本語を話す`, whose first phrase is
        /// formatted in one of two ways.
        fn reconversion_formatting(&mut self, control: HWND) {
            self.focus(control);
            self.japanese();
            // The first character plain (本 bold, 語 italic, and 話 of the
            // second phrase bold), and bold (日 bold, 本 italic). Text
            // written over itself takes the format of its first character
            // in this control, so each layout shows a rewrite in its own
            // way.
            let layouts: [(&str, &[(isize, u32)]); 2] = [
                (
                    "first-plain",
                    &[(1, CFE_BOLD), (2, CFE_ITALIC), (4, CFE_BOLD)],
                ),
                ("first-bold", &[(0, CFE_BOLD), (1, CFE_ITALIC)]),
            ];
            for (layout, effects) in layouts {
                // Committed unchanged: nothing may have been written.
                let before = self.formatted(control, effects);
                let made = counter("reconversions");
                press(VK_CONVERT);
                let made = counter("reconversions") - made;
                let phase = self.phase();
                press(VK_RETURN);
                let back = wait_for(TEXT_TIMEOUT, || {
                    text_of(control) == "日本語を話すx" && self.phase() == "idle"
                });
                let after = effects_of(control);
                self.check(
                    &format!("richedit/reconvert-unchanged-keeps-formatting-{layout}"),
                    made == 1 && phase == "converting" && back && after == before,
                    format!(
                        "reconverted: {made}, the text service was `{phase}`; after Enter the \
                         text is as it was: {back}; formatting before {before}, after {after}"
                    ),
                );
                self.check_undo_history(
                    &format!("richedit/reconvert-unchanged-leaves-undo-history-{layout}"),
                    control,
                );

                // Cancelled: the reading is written over the text, and the
                // original over the reading.
                let before = self.formatted(control, effects);
                let made = counter("reconversions");
                press(VK_CONVERT);
                let made = counter("reconversions") - made;
                let (read, restored) =
                    self.escape_back(control, "にほんごをはなすx", "日本語を話すx");
                let after = effects_of(control);
                self.check(
                    &format!("richedit/reconvert-cancelled-keeps-formatting-{layout}"),
                    made == 1 && read && restored && after == before,
                    format!(
                        "reconverted: {made}; Escape showed the reading: {read}, then the \
                         original: {restored}; formatting before {before}, after {after}"
                    ),
                );
                self.check_undo_history(
                    &format!("richedit/reconvert-cancelled-leaves-undo-history-{layout}"),
                    control,
                );

                // Changed: another candidate for the second phrase. Only
                // that phrase is written; the first, which has the
                // formatting, and the letter after are not touched.
                let before = self.formatted(control, effects);
                let made = counter("reconversions");
                press(VK_CONVERT);
                let made = counter("reconversions") - made;
                press(VK_RIGHT);
                press(VK_DOWN);
                press(VK_RETURN);
                let settled = wait_for(TEXT_TIMEOUT, || {
                    self.phase() == "idle" && text_of(control) != "日本語を話すx"
                });
                let got = text_of(control);
                let after = effects_of(control);
                let kept = got.starts_with("日本語を")
                    && got.ends_with('x')
                    && after.get(..4) == before.get(..4)
                    && after.chars().last() == before.chars().last();
                self.check(
                    &format!("richedit/reconvert-changed-keeps-the-rest-{layout}"),
                    made == 1 && settled && kept,
                    format!(
                        "reconverted: {made}; after →, ↓ and Enter the control has {}, \
                         formatted {after} (before: {before})",
                        code_points(&got)
                    ),
                );
                // Undo: the control may record the change as one step that
                // brings the original back, or not record it at all; either
                // way the letter typed before must still be undoable, and
                // nothing may come back in parts.
                let (once, text_once, effects_once) = undo_once(control);
                let (twice, text_twice, effects_twice) = undo_once(control);
                let changed = got.strip_suffix('x').unwrap_or_default();
                let unrecorded = once && text_once == changed && !twice;
                let one_step =
                    once && text_once == "日本語を話すx" && twice && text_twice == "日本語を話す";
                self.check(
                    &format!("richedit/reconvert-changed-undo-{layout}"),
                    made == 1 && settled && (unrecorded || one_step),
                    format!(
                        "could undo: {once}, which left {} formatted {effects_once}; could undo \
                         again: {twice}, which left {} formatted {effects_twice} (before the \
                         reconversion: {} formatted {before}); {}",
                        code_points(&text_once),
                        code_points(&text_twice),
                        code_points("日本語を話すx"),
                        if one_step {
                            "the change was one undo step"
                        } else if unrecorded {
                            "the control did not record the change, and kept what it had"
                        } else {
                            "neither one step nor left out"
                        }
                    ),
                );
            }
            // A change that makes the text longer (F7 writes the second
            // phrase in katakana): whether the control records that as an
            // undo step. Reported.
            let before = self.formatted(control, layouts[0].1);
            press(VK_CONVERT);
            press(VK_RIGHT);
            press(VK_F7);
            press(VK_RETURN);
            let settled = wait_for(TEXT_TIMEOUT, || {
                self.phase() == "idle" && text_of(control) != "日本語を話すx"
            });
            let got = text_of(control);
            let after = effects_of(control);
            let (once, text_once, effects_once) = undo_once(control);
            let (twice, text_twice, effects_twice) = undo_once(control);
            self.note(
                "richedit/reconvert-changed-longer-undo",
                format!(
                    "settled: {settled}; the control has {} formatted {after} (before: {before}); \
                     could undo: {once}, which left {} formatted {effects_once}; could undo \
                     again: {twice}, which left {} formatted {effects_twice}",
                    code_points(&got),
                    code_points(&text_once),
                    code_points(&text_twice)
                ),
            );
            self.formatting_experiments(control);
            // Plain again, nothing to undo, for the checks that follow.
            set_effects(control, 0, -1, 0);
            // SAFETY: a message to our own control.
            unsafe {
                SendMessageW(control, EM_EMPTYUNDOBUFFER, 0, 0);
            }
            self.clear(control);
        }

        /// What this control does when a text service writes, outside any
        /// composition, through an edit session of the probe's own: the
        /// facts behind what a reconversion can keep. `日本語を話す` with
        /// `本` bold and `語` italic, `日本語` selected. Reported, not
        /// judged.
        fn formatting_experiments(&mut self, control: HWND) {
            use windows_sys::Win32::UI::TextServices::{TF_IE_CORRECTION, TF_ST_CORRECTION};
            let effects = [(1, CFE_BOLD), (2, CFE_ITALIC)];
            let Some(context) = self
                .framework
                .as_ref()
                .and_then(|framework| framework.focused_document())
            else {
                self.note(
                    "richedit/control-experiments",
                    "the framework would not say which document has the focus".to_string(),
                );
                return;
            };
            // The same text over itself, plainly and as a correction.
            for (name, flags) in [
                ("settext-same", 0),
                ("settext-same-correction", TF_ST_CORRECTION),
            ] {
                let before = self.lay_out(control, &effects, 3);
                let said = self
                    .framework
                    .as_ref()
                    .map_or_else(String::new, |framework| {
                        framework.experiment(&context, move |ec, range| {
                            let text: Vec<u16> = "日本語".encode_utf16().collect();
                            // SAFETY: the text is valid for its length.
                            let hr = unsafe {
                                range.SetText(ec, flags, text.as_ptr(), text.len() as i32)
                            };
                            format!("SetText: {}", hex(hr))
                        })
                    });
                pump(Duration::from_millis(100));
                // SAFETY: a message to our own control.
                let undoable = unsafe { SendMessageW(control, EM_CANUNDO, 0, 0) } != 0;
                self.note(
                    &format!("richedit/control-{name}"),
                    format!(
                        "{said}; the control has {}, formatted {} (before: {before}); it can \
                         undo: {undoable}",
                        code_points(&text_of(control)),
                        effects_of(control)
                    ),
                );
            }
            // The formatted text taken out as a data object, the reading
            // written over it, and the data object put back over the
            // reading: whether the formatting can be restored this way.
            {
                let before = self.lay_out(control, &effects, 3);
                let said = self
                    .framework
                    .as_ref()
                    .map_or_else(String::new, |framework| {
                        framework.experiment(&context, move |ec, range| {
                            let mut raw = null_mut();
                            // SAFETY: the out-pointer is valid; a data object
                            // comes with a reference for us.
                            let (got, data) = unsafe {
                                let got = range.GetFormattedText(ec, &mut raw);
                                (got, IUnknown::from_raw(raw))
                            };
                            let Some(data) = data.filter(|_| got >= 0) else {
                                return format!("GetFormattedText: {}, no data object", hex(got));
                            };
                            let reading: Vec<u16> = "にほんご".encode_utf16().collect();
                            // SAFETY: the text is valid for its length; the data
                            // object is live.
                            unsafe {
                                let set =
                                    range.SetText(ec, 0, reading.as_ptr(), reading.len() as i32);
                                let between = range_text(ec, range);
                                let inserted =
                                    range.InsertEmbedded(ec, TF_IE_CORRECTION, data.as_raw());
                                format!(
                                    "GetFormattedText: {}; the reading written: {}, the range \
                                 holds {between}; InsertEmbedded: {}, the range holds {}",
                                    hex(got),
                                    hex(set),
                                    hex(inserted),
                                    range_text(ec, range)
                                )
                            }
                        })
                    });
                pump(Duration::from_millis(100));
                // SAFETY: a message to our own control.
                let undoable = unsafe { SendMessageW(control, EM_CANUNDO, 0, 0) } != 0;
                self.note(
                    "richedit/control-embedded",
                    format!(
                        "{said}; the control has {}, formatted {} (before: {before}); it can \
                         undo: {undoable}",
                        code_points(&text_of(control)),
                        effects_of(control)
                    ),
                );
            }
            // Whether this control can undo a composition at all: a word
            // typed and converted as usual, then undone.
            self.lay_out(control, &[], 0);
            // SAFETY: a message to our own control.
            unsafe {
                SendMessageW(control, EM_SETSEL, 6, 6);
            }
            type_text("nihongo");
            press(VK_SPACE);
            press(VK_RETURN);
            let typed = wait_for(TEXT_TIMEOUT, || {
                text_of(control) == "日本語を話す日本語" && self.phase() == "idle"
            });
            let (undoable, undone, _) = undo_once(control);
            self.note(
                "richedit/control-undo-of-a-typed-word",
                format!(
                    "a word typed, converted and committed after the text: {typed}; the control \
                     can undo: {undoable}, and one undo leaves {}",
                    code_points(&undone)
                ),
            );
        }

        /// An application that is busy with its document when the keys
        /// arrive: the text service is not let in until it is done. The
        /// probe is that application here: it holds the document's lock
        /// (an edit session of its own) while it types.
        fn busy_document(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.japanese();
            for (name, write) in [("read", false), ("write", true)] {
                self.clear(control);
                let context = self
                    .framework
                    .as_ref()
                    .and_then(Framework::focused_document);
                let Some(context) = context else {
                    self.note(
                        &format!("{kind}/busy-document"),
                        "the framework would not say which document has the focus".into(),
                    );
                    return;
                };
                let refused = counter("edits_refused");
                let failures = counter("edit_failures");
                let sessions = counter("edit_sessions");
                let during = self.framework.as_ref().and_then(|framework| {
                    framework.while_locked(&context, write, type_while_locked)
                });
                let Some(during) = during else {
                    self.note(
                        &format!("{kind}/busy-document-{name}-lock"),
                        "the control did not grant the probe a lock of its own".into(),
                    );
                    continue;
                };
                // Everything typed under the lock arrives, in order, and
                // nothing was given up on. A control that implements the
                // framework itself makes the text service wait until the
                // lock is gone; the compatibility layer may let it in
                // under a write lock, which is its business.
                let arrived = wait_for(TEXT_TIMEOUT, || {
                    text_of(control) == "ねこ" && self.phase() == "idle"
                });
                let got = text_of(control);
                let after = counter("edit_sessions") - sessions;
                let refused = counter("edits_refused") - refused;
                let failures = counter("edit_failures") - failures;
                self.check(
                    &format!("{kind}/busy-document-{name}-lock"),
                    arrived
                        && (during == 0 || kind != "richedit")
                        && after >= 1
                        && refused == 0
                        && failures == 0,
                    format!(
                        "edit sessions while the document was locked: {during}, afterwards: \
                         {after}; refused: {refused}; failed: {failures}; the control has {}",
                        code_points(&got)
                    ),
                );
            }
        }

        /// An application that refuses what the text service does to its
        /// document: the probe with a text field of its own ([`field`]). A
        /// refusal now and then changes nothing for the user. An
        /// application that keeps refusing gets direct input, until the
        /// focus moves, and what was typed before that is not lost.
        fn refusals(&mut self, other: HWND) {
            let field = match self.framework.as_ref().map(|framework| {
                field::Field::open(&framework.manager, framework.client, self.frame)
            }) {
                Some(Ok(field)) => field,
                Some(Err(why)) => {
                    self.check("refusals/field", false, why);
                    return;
                }
                None => {
                    self.note("refusals/field", "the probe has no framework".into());
                    return;
                }
            };
            self.focus(field.window());
            self.japanese();

            // The field as such: shown while it is composed, then final.
            type_text("neko");
            let shown = wait_for(TEXT_TIMEOUT, || field.text() == "ねこ");
            let (composing, during) = (self.phase(), field.text());
            press(VK_RETURN);
            let ok = shown && composing == "composing" && self.field_is(&field, "ねこ", "normal");
            self.check(
                "refusals/field",
                ok,
                format!(
                    "typed `neko`: `{composing}` with {}; after Enter {}",
                    code_points(&during),
                    self.field_state(&field)
                ),
            );

            // Two compositions refused, one shown and committed, and that
            // three times: six refusals, never three in a row.
            self.empty(&field, other);
            let refused = field.refused().0;
            for _ in 0..3 {
                field.refuse_compositions(true);
                type_text("ne");
                field.refuse_compositions(false);
                type_text("ko");
                press(VK_RETURN);
            }
            let ok = self.field_is(&field, "ねこねこねこ", "normal") && field.refused().0 > refused;
            self.check(
                "refusals/composition-now-and-then",
                ok,
                format!(
                    "{} compositions refused, at two keys at a time: {}",
                    field.refused().0 - refused,
                    self.field_state(&field)
                ),
            );

            // Refused at every key: direct input from the third on. What
            // had been typed is there, and the next key types its letter.
            self.empty(&field, other);
            field.refuse_compositions(true);
            let mut seen = Vec::new();
            for key in ["n", "e", "k", "o"] {
                type_text(key);
                seen.push(code_points(&field.text()));
            }
            let direct = self.field_is(&field, "ねko", "disabled");
            let after = self.field_state(&field);
            press(VK_RETURN);
            pump(Duration::from_millis(200));
            self.check(
                "refusals/composition-always",
                direct,
                format!(
                    "typed `neko`, after each key the field has {}; then {after}; after Enter {}",
                    seen.join(", "),
                    self.field_state(&field)
                ),
            );

            // The application lets compositions start again: Japanese
            // input is back when the focus comes back.
            field.refuse_compositions(false);
            self.empty(&field, other);
            type_text("neko");
            let shown = wait_for(TEXT_TIMEOUT, || field.text() == "ねこ");
            let during = self.field_state(&field);
            press(VK_RETURN);
            let ok = shown && self.field_is(&field, "ねこ", "normal");
            self.check(
                "refusals/composition-again",
                ok,
                format!(
                    "typed `neko` after the focus came back: {during}; after Enter {}",
                    self.field_state(&field)
                ),
            );

            // One key and Enter at a time: the final text goes in, which
            // does not mean that compositions are shown.
            self.empty(&field, other);
            field.refuse_compositions(true);
            for key in ["a", "i"] {
                type_text(key);
                press(VK_RETURN);
            }
            type_text("u");
            let ok = self.field_is(&field, "あいう", "disabled");
            self.check(
                "refusals/composition-short-words",
                ok,
                format!(
                    "typed `a`, Enter, `i`, Enter, `u`: {}",
                    self.field_state(&field)
                ),
            );
            field.refuse_compositions(false);

            // With live conversion, as most people type: a display that
            // the host pushes during a pause is an edit too, and may be the
            // third that is refused. Whichever it is, no key is lost: what
            // was composed (one character of `ne`, converted or not, and
            // perhaps the `k`) and the letters typed after the switch.
            match live_settings().filter(|_| user_data().is_some_and(|status| status.available)) {
                Some(was) => {
                    let on = set_live(&vec![(LIVE, Some("on".to_string()))]);
                    self.empty(&field, other);
                    field.refuse_compositions(true);
                    type_text("ne");
                    pump(Duration::from_millis(1500));
                    let paused = self.field_state(&field);
                    type_text("koga");
                    let whole = || {
                        let text = field.text();
                        text.chars().count() == 5 && text.ends_with("koga")
                    };
                    let ok = wait_for(TEXT_TIMEOUT, whole)
                        && self.phase() == "idle"
                        && diagnostic("policy").as_deref() == Some("disabled");
                    let after = self.field_state(&field);
                    field.refuse_compositions(false);
                    let restored = set_live(&was);
                    self.empty(&field, other);
                    self.check(
                        "refusals/composition-live",
                        on && ok && restored,
                        format!(
                            "with live conversion ({on}), typed `ne`: after a pause {paused}; \
                             typed `koga`: {after}; the setting is back: {restored}"
                        ),
                    );
                }
                None => self.note(
                    "refusals/composition-live",
                    "skipped: this host keeps no settings".into(),
                ),
            }

            // No edit at all is let in, for as long as `keys` are typed.
            // One more key asks again: two or three refusals are made good
            // by it, and nothing is lost.
            for (name, keys, rest, expected) in [
                ("two", "ne", "ko", "ねこ"),
                ("three", "nek", "o", "ねこ"),
                ("word", "ne\n", "ko", "ねこ"),
            ] {
                self.empty(&field, other);
                let refused = field.refused().1;
                field.refuse_edits(true);
                for key in keys.chars() {
                    match key {
                        '\n' => press(VK_RETURN),
                        key => type_text(&key.to_string()),
                    }
                }
                let during = self.field_state(&field);
                field.refuse_edits(false);
                type_text(rest);
                let shown = wait_for(TEXT_TIMEOUT, || field.text() == expected);
                let after = self.field_state(&field);
                press(VK_RETURN);
                let ok = shown && self.field_is(&field, expected, "normal");
                self.check(
                    &format!("refusals/edits-{name}"),
                    ok && field.refused().1 > refused,
                    format!(
                        "{} locks refused: {during}; then {after}; after Enter {}",
                        field.refused().1 - refused,
                        self.field_state(&field)
                    ),
                );
            }

            // Refused at the next key too: direct input, and the key is
            // the application's. Back when the focus comes back.
            self.empty(&field, other);
            field.refuse_edits(true);
            type_text("neko");
            let direct = self.field_is(&field, "o", "disabled");
            let refusing = self.field_state(&field);
            field.refuse_edits(false);
            self.empty(&field, other);
            type_text("neko");
            let shown = wait_for(TEXT_TIMEOUT, || field.text() == "ねこ");
            press(VK_RETURN);
            let ok = direct && shown && self.field_is(&field, "ねこ", "normal");
            self.check(
                "refusals/edits-always",
                ok,
                format!(
                    "typed `neko` with every edit refused: {refusing}; after the focus came \
                     back {}",
                    self.field_state(&field)
                ),
            );

            self.focus(other);
        }

        /// Empties the probe's own field and gives it the keyboard as if it
        /// were new: the focus goes to `other` and comes back.
        fn empty(&self, field: &field::Field, other: HWND) {
            self.focus(other);
            field.clear();
            self.focus(field.window());
        }

        /// Whether the probe's own field comes to hold `text`, with nothing
        /// composed and `policy` as what the text service may do there.
        fn field_is(&self, field: &field::Field, text: &str, policy: &str) -> bool {
            wait_for(TEXT_TIMEOUT, || {
                field.text() == text
                    && self.phase() == "idle"
                    && diagnostic("policy").as_deref() == Some(policy)
            })
        }

        /// What the probe's own field holds, and the text service's view.
        fn field_state(&self, field: &field::Field) -> String {
            format!(
                "{} (`{}`, `{}`)",
                code_points(&field.text()),
                self.phase(),
                diagnostic("policy").unwrap_or_default()
            )
        }

        /// A control that takes no text (read-only): nothing is composed
        /// there and no key is taken from it.
        fn read_only(&mut self, control: HWND) {
            self.focus(control);
            self.japanese();
            self.clear(control);
            // SAFETY: a message with plain numbers to our own control.
            unsafe {
                SendMessageW(control, EM_SETREADONLY, 1, 0);
            }
            // The focus leaves and returns, as it does when a field
            // becomes read-only in an application: the text service looks
            // at a place when the focus arrives there.
            let other = self.control("EDIT", 0, 2);
            self.focus(other);
            self.focus(control);
            let eaten = counter("keys_eaten");
            type_text("neko");
            press(VK_SPACE);
            let eaten = counter("keys_eaten") - eaten;
            let policy = diagnostic("policy").unwrap_or_default();
            let phase = self.phase();
            let got = text_of(control);
            self.check(
                "read-only/nothing-composed",
                eaten == 0 && phase == "idle" && got.is_empty(),
                format!(
                    "keys taken: {eaten}; the text service saw the control as `{policy}` and \
                     is `{phase}`; the control has {}",
                    code_points(&got)
                ),
            );
            // SAFETY: as above; the other window is ours.
            unsafe {
                SendMessageW(control, EM_SETREADONLY, 0, 0);
                DestroyWindow(other);
            }
            self.focus(control);
        }

        /// A program from somebody else: Microsoft Edge with one text box
        /// on a page. The DLL is loaded into the browser, where the probe
        /// cannot ask it anything; what arrives in the text box is all
        /// there is to see (the page puts it into the window's title).
        /// A machine without the browser, or one where its window does
        /// not come up, is noted; once the page takes plain letters, the
        /// conversion must arrive.
        ///
        /// Plain letters arriving do not mean that the text service has
        /// the text box yet. Edge hands it the box only once the page has
        /// told the browser which element has the focus; until then the
        /// browser's own context has the focus, with the keyboard
        /// disabled, and keys reach the page as letters whatever input
        /// method is on. Where the browser starts slowly, that can come
        /// seconds after the first keys. So the word is typed again,
        /// [`EDGE_ATTEMPTS`] times in all, [`EDGE_RETRY_AFTER`] apart,
        /// without 半角/全角 (Japanese input stays on for the thread); the
        /// check fails only if no attempt is converted, and its line says
        /// which one was.
        fn browser(&mut self) {
            const NAME: &str = "browser/edge";
            let Some(edge) = edge() else {
                self.note(NAME, "Microsoft Edge is not installed here".into());
                return;
            };
            if let Err(error) = select_tsubame_for(TF_IPPMF_FORSESSION) {
                self.note(
                    NAME,
                    format!("tsubame could not be selected for the session: {error}"),
                );
                return;
            }
            let profile = match scratch_dir("tsubame-probe-edge") {
                Ok(profile) => profile,
                Err(error) => {
                    self.check(NAME, false, format!("a directory for its profile: {error}"));
                    let _ = select_tsubame();
                    return;
                }
            };
            let page = "data:text/html,<title>ready</title><textarea autofocus \
                        oninput=document.title=this.value></textarea>";
            let start = Instant::now();
            let started = std::process::Command::new(&edge)
                .arg(format!("--user-data-dir={}", profile.display()))
                .args([
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--disable-sync",
                    "--disable-extensions",
                    "--disable-background-networking",
                    "--disable-component-update",
                    "--window-position=40,440",
                    "--window-size=520,280",
                ])
                .arg(format!("--app={page}"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            let Ok(mut child) = started else {
                self.note(NAME, "Microsoft Edge could not be started".into());
                let _ = select_tsubame();
                return;
            };
            let mut window = None;
            wait_for(Duration::from_secs(30), || {
                window = find_window("Chrome_WidgetWin_1", "ready");
                window.is_some()
            });
            let window_after = start.elapsed().as_millis();
            match window {
                None => self.note(NAME, "its window did not appear within 30 s".into()),
                Some(window) => {
                    let foreground = take_foreground(window);
                    pump(Duration::from_millis(500));
                    // Direct input first: the page works and the keys
                    // arrive.
                    type_text("ab");
                    let direct =
                        wait_for(Duration::from_secs(5), || text_of(window).starts_with("ab"));
                    let first = text_of(window);
                    // Japanese input on, a word, converted and committed;
                    // again if it arrived as letters (see above).
                    press(VK_KANJI);
                    let mut titles = Vec::new();
                    let mut converted = None;
                    for attempt in 1..=EDGE_ATTEMPTS {
                        if attempt > 1 {
                            pump(EDGE_RETRY_AFTER);
                        }
                        type_text("nihongo");
                        press(VK_SPACE);
                        press(VK_RETURN);
                        let done = wait_for(Duration::from_secs(5), || {
                            text_of(window).contains("日本語")
                        });
                        titles.push(text_of(window));
                        if done {
                            converted = Some(attempt);
                            break;
                        }
                    }
                    // The page's text, without the browser's name after it.
                    let shown = |title: &str| {
                        let page = title.split(" - ").next().unwrap_or_default();
                        code_points(&page.chars().take(32).collect::<String>())
                    };
                    // SAFETY: a message with no pointers to a window of
                    // another program.
                    unsafe {
                        PostMessageW(window, WM_CLOSE, 0, 0);
                    }
                    let attempts = titles
                        .iter()
                        .map(|title| shown(title))
                        .collect::<Vec<_>>()
                        .join(" / ");
                    let verdict = match converted {
                        Some(1) => "converted at the first attempt".to_string(),
                        Some(n) => format!(
                            "converted at attempt {n}; the attempts before it arrived as \
                             letters, as when Edge has not yet handed the text service its \
                             text box"
                        ),
                        None => format!("not converted in {EDGE_ATTEMPTS} attempts"),
                    };
                    let outcome = format!(
                        "{verdict}; its window {window_after} ms after it was started, in the \
                         foreground: {foreground}; plain letters arrived: {direct} (title \
                         {}); after 半角/全角, `nihongo`, Space, Enter, the title after each \
                         attempt: {attempts}",
                        shown(&first)
                    );
                    if direct {
                        self.check(NAME, converted.is_some(), outcome);
                    } else {
                        // The page never had the keyboard: nothing was
                        // learned about the text service.
                        self.note(NAME, outcome);
                    }
                }
            }
            pump(Duration::from_millis(500));
            succeeds(
                "taskkill",
                std::process::Command::new("taskkill").args([
                    "/F",
                    "/T",
                    "/PID",
                    &child.id().to_string(),
                ]),
            );
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&profile);
            // Back to this process alone, and to its window.
            if let Err(error) = select_tsubame() {
                self.note(
                    NAME,
                    format!("tsubame could not be selected again: {error}"),
                );
            }
            take_foreground(self.frame);
        }

        /// The focus goes elsewhere in the middle of a composition: what
        /// was on screen stays in the control it was typed into, and the
        /// first key in the other control is not lost to direct input.
        fn focus_changes(&mut self, first: HWND, second: HWND) {
            self.focus(second);
            self.japanese();
            self.clear(second);
            self.focus(first);
            self.clear(first);
            type_text("neko");
            let unsure = counter("keys_before_policy");
            self.focus_now(second);
            type_text("inu");
            press(VK_RETURN);
            self.expect_text("focus/kana-stay-behind", first, "ねこ");
            self.expect_text("focus/first-key-after", second, "いぬ");
            self.note(
                "focus/first-key-after",
                format!(
                    "keys that arrived before the application let the text service look at \
                     the field: {}",
                    counter("keys_before_policy") - unsure
                ),
            );

            self.clear(second);
            self.focus(first);
            self.clear(first);
            type_text("nihongo");
            press(VK_SPACE);
            self.focus_now(second);
            type_text("neko");
            press(VK_RETURN);
            self.expect_text("focus/conversion-stays-behind", first, "日本語");
            self.expect_text("focus/typing-goes-on", second, "ねこ");
            let phase = self.phase();
            self.check(
                "focus/idle-afterwards",
                phase == "idle",
                format!("the text service is `{phase}`"),
            );
        }

        /// Choosing another candidate than the first teaches the host;
        /// taking the commit back at once with Ctrl+Z takes the lesson
        /// back.
        fn learning(&mut self, control: HWND) {
            if self.learning_was.is_none() {
                self.note(
                    "learning/undo",
                    "skipped: this host keeps nothing for the user (an elevated program's \
                     host does not)"
                        .into(),
                );
                return;
            }
            self.focus(control);
            self.japanese();
            self.clear(control);
            let on = set_learning(true);
            let before = user_data().map_or(u32::MAX, |status| status.lessons);
            type_text("sakana");
            press(VK_SPACE);
            press(VK_SPACE);
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || {
                !text_of(control).is_empty() && self.phase() == "idle"
            });
            let learned = user_data().map_or(0, |status| status.lessons);
            self.check(
                "learning/choice-teaches",
                on && committed && learned > before,
                format!(
                    "learning switched on: {on}; lessons before the second candidate was \
                     committed: {before}, after: {learned}"
                ),
            );
            let undone = counter("commits_undone");
            chord(VK_CONTROL, u16::from(b'Z'));
            pump(Duration::from_millis(300));
            let after = user_data().map_or(u32::MAX, |status| status.lessons);
            let undone = counter("commits_undone") - undone;
            self.check(
                "learning/undo",
                undone == 1 && after == before,
                format!(
                    "Ctrl+Z right after the commit: {undone} commit(s) taken back, lessons \
                     now: {after}"
                ),
            );
            set_learning(false);
        }

        /// The user's own words: a file as Google Japanese Input exports
        /// it is imported with the command-line tool of the package, a
        /// word from it is typed, and the words are removed again.
        fn user_dictionary(&mut self, control: HWND) {
            let name = "user-dictionary/import";
            let Some(before) = user_data().filter(|status| status.available) else {
                self.note(name, "skipped: this host keeps nothing for the user".into());
                return;
            };
            let Some(tool) = command_line_tool() else {
                self.note(name, "skipped: tsubame.exe is not next to the probe".into());
                return;
            };
            // Reading, word, part of speech, comment, separated by tabs: the
            // format of the export. The words are made up, so that no
            // dictionary has them.
            const READING: &str = "つばめてすと";
            const WORDS: [&str; 2] = ["燕試験語", "ツバメ試験"];
            let file =
                std::env::temp_dir().join(format!("tsubame-probe-{}.txt", std::process::id()));
            let export = format!(
                "# made by tsubame-tsf-probe\n{READING}\t{}\t名詞\tprobe\n{READING}\t{}\t名詞\t\n",
                WORDS[0], WORDS[1]
            );
            if std::fs::write(&file, export).is_err() {
                self.check(name, false, "could not write the file to import".into());
                return;
            }
            let run = |arguments: &[&std::ffi::OsStr]| {
                succeeds("tsubame", std::process::Command::new(&tool).args(arguments))
            };
            let entries = || user_data().map_or(u32::MAX, |status| status.entries);
            let dry = run(&[
                "userdict".as_ref(),
                "import".as_ref(),
                file.as_os_str(),
                "--dry-run".as_ref(),
            ]);
            let untouched = entries() == before.entries;
            let imported = run(&["userdict".as_ref(), "import".as_ref(), file.as_os_str()]);
            let now = entries();
            let _ = std::fs::remove_file(&file);
            self.check(
                name,
                dry && untouched && imported && now == before.entries + 2,
                format!(
                    "--dry-run succeeded: {dry} and changed nothing: {untouched}; the import \
                     succeeded: {imported}; entries before: {}, after: {now}",
                    before.entries
                ),
            );
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("tsubametesuto");
            press(VK_SPACE);
            press(VK_RETURN);
            let typed = wait_for(TEXT_TIMEOUT, || WORDS.contains(&text_of(control).as_str()));
            let got = text_of(control);
            self.check(
                "user-dictionary/typed",
                typed,
                format!(
                    "the imported word is the first candidate for its reading: the control \
                     has {}",
                    code_points(&got)
                ),
            );
            let removed = WORDS.iter().all(|word| {
                run(&[
                    "userdict".as_ref(),
                    "remove".as_ref(),
                    READING.as_ref(),
                    word.as_ref(),
                ])
            });
            let after = entries();
            self.check(
                "user-dictionary/remove",
                removed && after == before.entries,
                format!("removed: {removed}; entries now: {after}"),
            );
        }

        /// The host pushes a better answer after the first one. It may
        /// replace the first candidate while the user has not touched the
        /// conversion, and must not afterwards.
        fn updates(&mut self, kind: &str, control: HWND) {
            let Some(host) = self.host.clone() else {
                self.note(
                    &format!("{kind}/updates"),
                    "skipped: no --host given".into(),
                );
                return;
            };
            // When the language model answers a second time, and with
            // what, cannot be told beforehand, and it may not be there:
            // a host is started here with the stand-in it has for tests,
            // which answers again after a delay with the conversion that
            // starts like the second-best candidate.
            let (killed, _) = kill_host();
            pump(Duration::from_millis(300));
            let mut arguments: Vec<OsString> = vec![
                "serve".into(),
                "--dict".into(),
                host.with_file_name("tsubame.dic").into_os_string(),
                "--quiet".into(),
                "--stub-late-updates".into(),
                STUB_UPDATE_DELAY_MS.to_string().into(),
            ];
            arguments.extend(Endpoint::new().host_args());
            let spawned = spawn_host(&host, &arguments).is_ok();
            let up = wait_for(Duration::from_secs(60), || {
                pump(Duration::from_millis(250));
                self.host_status() == Some(true)
            });
            self.focus(control);
            self.japanese();
            self.clear(control);
            let ready = up && self.wait_for_engine(Duration::from_secs(60));
            self.check(
                &format!("{kind}/updates-host"),
                killed && spawned && ready,
                format!(
                    "the old host was stopped: {killed}; one that pushes updates was started: \
                     {spawned}, is ready: {up}, and the text service uses it: {ready}"
                ),
            );
            if ready {
                // Untouched: the update replaces what Space showed.
                let (applied, ticks) = (counter("updates_applied"), counter("ticks"));
                type_text("nihongo");
                press(VK_SPACE);
                let converted = text_of(control);
                let (engine, phase) = (diagnostic("engine").unwrap_or_default(), self.phase());
                let arrived = wait_for(Duration::from_secs(3), || {
                    counter("updates_applied") > applied
                });
                press(VK_RETURN);
                let committed = wait_for(TEXT_TIMEOUT, || {
                    !text_of(control).is_empty() && self.phase() == "idle"
                });
                let got = text_of(control);
                self.check(
                    &format!("{kind}/update-applied"),
                    arrived && committed && got != "日本語",
                    format!(
                        "Space showed {} (engine {engine}, {phase}); an update was applied to \
                         the untouched conversion: {arrived} (the timer looked {} time(s)); \
                         the control has {}",
                        code_points(&converted),
                        counter("ticks") - ticks,
                        code_points(&got)
                    ),
                );

                // Touched before the update arrives: the choice stands.
                self.clear(control);
                let applied = counter("updates_applied");
                type_text("nihongo");
                press(VK_SPACE);
                press(VK_DOWN);
                pump(Duration::from_millis(u64::from(STUB_UPDATE_DELAY_MS) + 800));
                let kept = counter("updates_applied") == applied;
                press(VK_RETURN);
                let committed = wait_for(TEXT_TIMEOUT, || {
                    !text_of(control).is_empty() && self.phase() == "idle"
                });
                let got = text_of(control);
                self.check(
                    &format!("{kind}/update-leaves-a-choice-alone"),
                    kept && committed,
                    format!(
                        "no update was applied after the selection moved: {kept}; the \
                         control has {}",
                        code_points(&got)
                    ),
                );
            }
            // Back to a host as the text service starts it. The text
            // service notices that its host is gone when it next needs it:
            // a key is typed for that, and thrown away afterwards.
            self.clear(control);
            kill_host();
            pump(Duration::from_millis(300));
            type_text("a");
            let until = Instant::now() + Duration::from_secs(60);
            let mut back = false;
            while Instant::now() < until {
                press(VK_SHIFT);
                pump(Duration::from_millis(250));
                if self.host_status() == Some(true) && self.engine_ready() {
                    back = true;
                    break;
                }
            }
            self.clear(control);
            self.check(
                &format!("{kind}/updates-host-replaced"),
                back,
                format!("the text service started an ordinary host again: {back}"),
            );
        }

        /// Live conversion, switched on for the test and back to what it
        /// was afterwards: what the host converts shows while typing, a
        /// pause converts through the text service's timer, and a
        /// candidate chosen by hand, or a reconversion, is not replaced by
        /// anything the host does afterwards. The text service reads the
        /// setting when the focus comes to a control: after each change the
        /// focus goes to `other` and back, as when the user comes back from
        /// the terminal.
        fn live(&mut self, kind: &str, control: HWND, other: HWND) {
            if !user_data().is_some_and(|status| status.available) {
                self.note(
                    &format!("{kind}/live-settings"),
                    "skipped: this host keeps nothing for the user, settings included".into(),
                );
                return;
            }
            let Some(was) = live_settings() else {
                self.check(
                    &format!("{kind}/live-settings"),
                    false,
                    "the host did not say what its live conversion settings are".into(),
                );
                return;
            };
            self.focus(control);
            self.japanese();
            let live = |policy: &str, enter: EnterMode| -> LiveSettings {
                vec![
                    (LIVE, Some("on".to_string())),
                    (LIVE_PRESET, None),
                    (LIVE_POLICY, Some(policy.to_string())),
                    (LIVE_ENTER, Some(enter.name().to_string())),
                ]
            };

            // Everything at once: the conversion is in the document before
            // Enter.
            let on = set_live(&live("eager,burst=off", EnterMode::Shown));
            self.focus(other);
            self.focus(control);
            self.japanese();
            let left = counter("left_live");
            self.clear(control);
            type_text("nihongo");
            let shown = wait_for(TEXT_TIMEOUT, || {
                text_of(control) == "日本語" && self.phase() == "composing"
            });
            let got = text_of(control);
            self.check(
                &format!("{kind}/live-shown-while-typing"),
                on && shown,
                format!(
                    "switched on: {on}; the composition shows {} before Enter",
                    code_points(&got)
                ),
            );
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/live-commit"), control, "日本語");
            self.check(
                &format!("{kind}/live-stayed-live"),
                counter("left_live") == left,
                format!(
                    "compositions that went on as ordinary ones: {}",
                    counter("left_live") - left
                ),
            );

            // The word at the caret stays kana until a pause, which the
            // host pushes and the timer picks up. (Not `nihongo`: with the
            // full dictionary `steady` shows it converted on its last key,
            // and nothing is left for a pause.)
            let steady = set_live(&live(
                "steady,burst=off,adapt=off,pause=400",
                EnterMode::Shown,
            ));
            self.focus(other);
            self.focus(control);
            self.japanese();
            let displays = counter("live_displays");
            self.clear(control);
            type_text("sakana");
            let kana = text_of(control);
            let converted = wait_for(Duration::from_secs(3), || text_of(control) == "魚");
            self.check(
                &format!("{kind}/live-pause"),
                steady && converted && counter("live_displays") > displays,
                format!(
                    "{} right after the keys, {} after the pause; displays taken by the \
                     timer: {}",
                    code_points(&kana),
                    code_points(&text_of(control)),
                    counter("live_displays") - displays
                ),
            );
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/live-pause-commit"), control, "魚");

            // A choice made by hand: the pause passes, the timer runs, and
            // the choice stands until it is committed.
            self.clear(control);
            type_text("nihongo");
            press(VK_SPACE);
            press(VK_DOWN);
            pump(Duration::from_millis(100));
            let chosen = text_of(control);
            pump(Duration::from_millis(1000));
            let after = text_of(control);
            let phase = self.phase();
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || self.phase() == "idle");
            let kept = text_of(control);
            self.check(
                &format!("{kind}/live-choice-kept"),
                chosen != "日本語"
                    && after == chosen
                    && phase == "converting"
                    && committed
                    && kept == chosen,
                format!(
                    "chosen {}, a second later {} ({phase}), committed {}",
                    code_points(&chosen),
                    code_points(&after),
                    code_points(&kept)
                ),
            );

            // A reconversion is a conversion asked for by hand, never a
            // live one: the timer takes nothing for it while the pause
            // passes, and a candidate chosen in it stands.
            self.clear(control);
            put_text(control, "日本語", 0, -1);
            let made = counter("reconversions");
            let displays = counter("live_displays");
            press(VK_CONVERT);
            let made = counter("reconversions") - made;
            pump(Duration::from_millis(1000));
            let waited = text_of(control);
            let phase = self.phase();
            press(VK_DOWN);
            pump(Duration::from_millis(100));
            let chosen = text_of(control);
            pump(Duration::from_millis(1000));
            let after = text_of(control);
            press(VK_RETURN);
            let committed = wait_for(TEXT_TIMEOUT, || self.phase() == "idle");
            let kept = text_of(control);
            let taken = counter("live_displays") - displays;
            self.check(
                &format!("{kind}/live-reconversion-kept"),
                made == 1
                    && waited == "日本語"
                    && phase == "converting"
                    && after == chosen
                    && committed
                    && kept == chosen
                    && taken == 0,
                format!(
                    "reconverted: {made}; a second later {} ({phase}); chosen {}, a second \
                     later {}, committed {}; displays taken by the timer: {taken}",
                    code_points(&waited),
                    code_points(&chosen),
                    code_points(&after),
                    code_points(&kept)
                ),
            );

            // Enter at its default, in both controls.
            self.live_enter_default(kind, control, other);
            self.live_enter_default("edit", other, control);

            self.clear(control);
            let restored = set_live(&was);
            self.focus(other);
            self.focus(control);
            let on = was
                .first()
                .and_then(|(_, value)| value.as_deref())
                .unwrap_or("off (the default)");
            self.check(
                &format!("{kind}/live-settings-restored"),
                restored && live_settings().as_ref() == Some(&was),
                format!("live conversion's settings back as they were (live: {on})"),
            );
        }

        /// Types `nihongo` into `control` at the probe's pace (about 50 ms a
        /// key), waits as a typist who stops would, and presses Enter
        /// without Space: what the control showed just before Enter, what
        /// Enter committed, and how many Enters that took (a second one
        /// only if the first left a composition, as Enter's default
        /// `twice` does when something was still kana). With live
        /// conversion that is `日本語`, without it `にほんご`. (A plain edit
        /// control takes the composition through IMM32 and shows it
        /// outside its text, so only what was committed tells there.)
        fn typed_live(&mut self, control: HWND) -> (String, String, u32) {
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("nihongo");
            // Long enough for a pause to convert the word at the caret,
            // and for the text service's timer to take the display.
            wait_for(Duration::from_secs(3), || {
                text_of(control) == "日本語" && self.phase() == "composing"
            });
            let shown = text_of(control);
            let enters = self.enter_until_committed(control);
            let committed = text_of(control);
            self.clear(control);
            (shown, committed, enters)
        }

        /// Presses Enter, and a second time if the first left a
        /// composition (Enter's `twice` converting what was still kana);
        /// waits for the commit. How many Enters were pressed.
        fn enter_until_committed(&self, control: HWND) -> u32 {
            press(VK_RETURN);
            let done = || self.phase() == "idle" && !text_of(control).is_empty();
            if wait_for(TEXT_TIMEOUT, done) {
                return 1;
            }
            press(VK_RETURN);
            wait_for(TEXT_TIMEOUT, done);
            2
        }

        /// Enter as a user who never chose it has it (`live.enter` at its
        /// default, `twice`), in `control`: with everything shown
        /// converted, one Enter commits; with the word at the caret still
        /// kana, the first Enter converts it and shows it, and the second
        /// commits, also where the word ends in an `ん` typed as one `n`. The
        /// policies are fixed (no bursts, no adapting, a pause nobody waits
        /// for) so that what is kana at Enter does not depend on timing. The
        /// plain edit control shows the composition outside its text: there
        /// the phase and what is committed tell.
        fn live_enter_default(&mut self, kind: &str, control: HWND, other: HWND) {
            let rich = kind == "richedit";
            let at_default = |policy: &str| -> LiveSettings {
                vec![
                    (LIVE, Some("on".to_string())),
                    (LIVE_PRESET, None),
                    (LIVE_POLICY, Some(policy.to_string())),
                    (LIVE_ENTER, None),
                ]
            };

            // Nothing left: `eager` converts everything on each key.
            let eager = set_live(&at_default("eager,burst=off"));
            let enter = user_setting(LIVE_ENTER);
            self.focus(other);
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("nihongo");
            if rich {
                wait_for(TEXT_TIMEOUT, || text_of(control) == "日本語");
            } else {
                pump(Duration::from_millis(300));
            }
            let before = text_of(control);
            press(VK_RETURN);
            let idle = wait_for(TEXT_TIMEOUT, || self.phase() == "idle");
            let committed = wait_for(TEXT_TIMEOUT, || text_of(control) == "日本語");
            let got = text_of(control);
            self.check(
                &format!("{kind}/live-enter-nothing-left"),
                eager
                    && enter == Some(("twice".to_string(), false))
                    && (!rich || before == "日本語")
                    && idle
                    && committed,
                format!(
                    "Enter at its default {enter:?} (value, set by the user); with everything \
                     shown converted (`eager`; the control showed {} before Enter) one Enter \
                     left the phase {} and the control with {}",
                    code_points(&before),
                    self.phase(),
                    code_points(&got)
                ),
            );

            // Something still kana: `steady` holds the word at the caret
            // until a pause, and this pause never comes.
            let steady = set_live(&at_default("steady,burst=off,adapt=off,pause=60000"));
            self.focus(other);
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("sakana");
            pump(Duration::from_millis(300));
            let kana = text_of(control);
            press(VK_RETURN);
            if rich {
                wait_for(TEXT_TIMEOUT, || text_of(control) == "魚");
            } else {
                pump(Duration::from_millis(300));
            }
            let first = text_of(control);
            let first_phase = self.phase();
            press(VK_RETURN);
            let idle = wait_for(TEXT_TIMEOUT, || self.phase() == "idle");
            let committed = wait_for(TEXT_TIMEOUT, || text_of(control) == "魚");
            let got = text_of(control);
            self.check(
                &format!("{kind}/live-enter-twice"),
                steady
                    && (if rich {
                        kana == "さかな" && first == "魚"
                    } else {
                        first.is_empty()
                    })
                    && first_phase == "composing"
                    && idle
                    && committed,
                format!(
                    "the word at the caret still kana (the control showed {} before Enter): \
                     the first Enter left the phase {first_phase} and the control with {}, \
                     the second the phase {} and the control with {}",
                    code_points(&kana),
                    code_points(&first),
                    self.phase(),
                    code_points(&got)
                ),
            );

            // A last `ん` typed as one `n`: Enter converts the word with it.
            // (`にほ` alone is another word, or none.)
            self.clear(control);
            type_text("nihon");
            pump(Duration::from_millis(300));
            let kana = text_of(control);
            press(VK_RETURN);
            if rich {
                wait_for(TEXT_TIMEOUT, || text_of(control) == "日本");
            } else {
                pump(Duration::from_millis(300));
            }
            let first = text_of(control);
            let first_phase = self.phase();
            press(VK_RETURN);
            let idle = wait_for(TEXT_TIMEOUT, || self.phase() == "idle");
            let committed = wait_for(TEXT_TIMEOUT, || text_of(control) == "日本");
            let got = text_of(control);
            self.check(
                &format!("{kind}/live-enter-one-n"),
                (if rich {
                    first == "日本"
                } else {
                    first.is_empty()
                }) && first_phase == "composing"
                    && idle
                    && committed,
                format!(
                    "`nihon` with one `n` at the end (the control showed {} before Enter): \
                     the first Enter left the phase {first_phase} and the control with {}, \
                     the second the phase {} and the control with {}",
                    code_points(&kana),
                    code_points(&first),
                    self.phase(),
                    code_points(&got)
                ),
            );

            // The same word left alone: a pause converts it, and one Enter
            // commits what is shown. (The pause is half as long again after
            // an `n`: 600 ms here.)
            let rests = set_live(&at_default("steady,burst=off,adapt=off,pause=400"));
            self.focus(other);
            self.focus(control);
            self.japanese();
            self.clear(control);
            type_text("nihon");
            let kana = text_of(control);
            if rich {
                wait_for(Duration::from_secs(3), || text_of(control) == "日本");
            } else {
                pump(Duration::from_millis(1500));
            }
            let shown = text_of(control);
            press(VK_RETURN);
            let idle = wait_for(TEXT_TIMEOUT, || self.phase() == "idle");
            let committed = wait_for(TEXT_TIMEOUT, || text_of(control) == "日本");
            let got = text_of(control);
            self.check(
                &format!("{kind}/live-pause-one-n"),
                rests && (!rich || shown == "日本") && idle && committed,
                format!(
                    "`nihon` with one `n` at the end: {} right after the keys, {} after a \
                     pause; one Enter left the phase {} and the control with {}",
                    code_points(&kana),
                    code_points(&shown),
                    self.phase(),
                    code_points(&got)
                ),
            );
            self.clear(control);
        }

        /// Live conversion's default, before anything else is typed. Where
        /// the host keeps the user's data, a user who never chose has it,
        /// in both controls; on CI the runner's user is new, and on a
        /// machine whose user chose, this is a note. Where it keeps none
        /// (an elevated program), it is off.
        ///
        /// Then, where the host keeps the user's data, live conversion is
        /// switched off as the user would (`tsubame live off`) for the
        /// checks that follow, which were written for it off;
        /// [`Probe::restore_live`] puts back what was there. Returns what
        /// was there.
        fn live_default(&mut self, rich: HWND, plain: HWND) -> Option<LiveSettings> {
            let keeps_data = user_data().is_some_and(|status| status.available);
            let switch = live_switch();
            if !keeps_data {
                let off = switch
                    .as_ref()
                    .is_some_and(|(value, set)| value == "off" && !set);
                self.check(
                    "live-default/no-user-data",
                    off,
                    format!(
                        "a host that keeps no user data says live conversion is {switch:?} \
                         (value, set by the user)"
                    ),
                );
                for (kind, control) in [("richedit", rich), ("edit", plain)] {
                    let (shown, committed, enters) = self.typed_live(control);
                    self.check(
                        &format!("{kind}/live-default-off"),
                        committed == "にほんご" && enters == 1,
                        format!(
                            "no live conversion where no user data is kept: Enter without \
                             Space committed {} (the control showed {} before it; Enters: \
                             {enters})",
                            code_points(&committed),
                            code_points(&shown)
                        ),
                    );
                }
                return None;
            }
            match &switch {
                Some((value, false)) => {
                    self.check(
                        "live-default/on",
                        value == "on",
                        format!("for a user who never chose, live conversion is `{value}`"),
                    );
                    let enter = user_setting(LIVE_ENTER);
                    self.check(
                        "live-default/enter",
                        enter == Some(("twice".to_string(), false)),
                        format!(
                            "for a user who never chose, Enter is {enter:?} (value, set by the \
                             user)"
                        ),
                    );
                    // After a pause everything shown is converted, and one
                    // Enter commits it.
                    for (kind, control) in [("richedit", rich), ("edit", plain)] {
                        let (shown, committed, enters) = self.typed_live(control);
                        self.check(
                            &format!("{kind}/live-default"),
                            committed == "日本語" && enters == 1,
                            format!(
                                "a user who never chose types live: after a pause, Enter \
                                 without Space committed {} (the control showed {} before \
                                 it; Enters: {enters})",
                                code_points(&committed),
                                code_points(&shown)
                            ),
                        );
                    }
                    self.first_sentence(rich);
                }
                Some((value, true)) => self.note(
                    "live-default/on",
                    format!("skipped: this user chose `{value}`"),
                ),
                None => self.check(
                    "live-default/on",
                    false,
                    "the host did not say whether live conversion is on".into(),
                ),
            }
            let was = live_settings();
            let off = was.is_some() && set_live(&vec![(LIVE, Some("off".to_string()))]);
            self.focus(plain);
            self.focus(rich);
            let now = live_switch();
            self.check(
                "setup/live-off",
                off && now == Some(("off".to_string(), true)),
                format!(
                    "live conversion switched off for the checks written for it off, as the \
                     user would: {now:?} (value, set by the user)"
                ),
            );
            was
        }

        /// What a first-time user sees when they type their first sentence:
        /// a short one typed at 120 ms a key, once with Enter one key later
        /// and once with Enter after a second's pause. Notes, not checks:
        /// what the text is depends on the dictionary and the policy, and is
        /// reported as it is.
        fn first_sentence(&mut self, control: HWND) {
            for (name, wait) in [
                (
                    "live-default/first-sentence-enter-at-once",
                    Duration::from_millis(120),
                ),
                (
                    "live-default/first-sentence-enter-after-a-pause",
                    Duration::from_millis(1000),
                ),
            ] {
                self.focus(control);
                self.japanese();
                self.clear(control);
                let mut seen = Vec::new();
                for c in "kyouhaiitenkidesune".chars() {
                    press(c.to_ascii_uppercase() as u16);
                    pump(Duration::from_millis(70));
                    let text = text_of(control);
                    if seen.last() != Some(&text) {
                        seen.push(text);
                    }
                }
                pump(wait.saturating_sub(Duration::from_millis(70)));
                let before = text_of(control);
                // Enter's default `twice`: a first Enter that converts what
                // was still kana shows it, and a second commits.
                press(VK_RETURN);
                let first = if wait_for(TEXT_TIMEOUT, || self.phase() == "idle") {
                    None
                } else {
                    let shown = text_of(control);
                    press(VK_RETURN);
                    wait_for(TEXT_TIMEOUT, || self.phase() == "idle");
                    Some(shown)
                };
                let committed = text_of(control);
                self.note(
                    name,
                    format!(
                        "shown while typing, in turn: {}; just before Enter {}; {}committed {}",
                        seen.iter()
                            .map(|text| code_points(text))
                            .collect::<Vec<_>>()
                            .join(" / "),
                        code_points(&before),
                        first.map_or_else(
                            || "one Enter ".to_string(),
                            |shown| format!(
                                "the first Enter converted and showed {}, the second ",
                                code_points(&shown)
                            )
                        ),
                        code_points(&committed)
                    ),
                );
                self.clear(control);
            }
        }

        /// The user's off survives the host: after `host-held` and
        /// `host-death` the host is one the text service or the probe
        /// started again, which read the setting from the user's data.
        fn live_off_kept(&mut self, control: HWND) {
            if self.host.is_none() || !user_data().is_some_and(|status| status.available) {
                self.note(
                    "live-off-kept",
                    "skipped: no host was replaced, or it keeps nothing for the user".into(),
                );
                return;
            }
            let switch = live_switch();
            let (shown, committed, _) = self.typed_live(control);
            self.check(
                "live-off-kept",
                switch == Some(("off".to_string(), true)) && committed == "にほんご",
                format!(
                    "the host started again has live conversion {switch:?} (value, set by the \
                     user); Enter without Space committed {} (the control showed {} before it)",
                    code_points(&committed),
                    code_points(&shown)
                ),
            );
        }

        /// Switches live conversion on or off for `timing`, as the user
        /// would, and lets the text service see it; what was there before.
        /// On, Enter is `convert`: each word is committed by the one Enter
        /// the timing pass presses (the default `twice` would leave a word
        /// still kana in the composition), with the round trip the
        /// default's first Enter makes.
        fn switch_live_for_timing(
            &mut self,
            on: bool,
            control: HWND,
            other: HWND,
        ) -> Option<LiveSettings> {
            let was = live_settings();
            let value = if on { "on" } else { "off" };
            let mut settings = vec![(LIVE, Some(value.to_string()))];
            if on {
                settings.push((LIVE_ENTER, Some(EnterMode::Convert.name().to_string())));
            }
            let switched = was.is_some() && set_live(&settings);
            self.focus(other);
            self.focus(control);
            let now = live_switch();
            self.check(
                "timing/live",
                switched && now.as_ref().is_some_and(|(now, _)| now == value),
                format!("live conversion switched {value} for the run: {now:?}"),
            );
            was
        }

        /// Puts back the live conversion settings [`Probe::live_default`]
        /// found.
        fn restore_live(&mut self, was: Option<LiveSettings>) {
            let Some(was) = was else {
                return;
            };
            // The host may be starting: one of the tests replaces it.
            let restored = wait_for(Duration::from_secs(20), || set_live(&was));
            self.check(
                "cleanup/live",
                restored && live_settings().as_ref() == Some(&was),
                format!("live conversion's settings as they were: {restored}"),
            );
        }

        /// Starts the installed host the way the text service does, but
        /// held: it listens and answers at once and loads its dictionary
        /// only once its standard input is closed.
        fn start_held_host(&self) -> Option<std::process::Child> {
            let host = self.host.as_ref()?;
            let mut arguments: Vec<OsString> = vec![
                "serve".into(),
                "--dict".into(),
                host.with_file_name("tsubame.dic").into_os_string(),
                "--quiet".into(),
                "--hold-warm-up".into(),
            ];
            arguments.extend(Endpoint::new().host_args());
            let mut command = std::process::Command::new(host);
            if let Some(dir) = host.parent() {
                command.current_dir(dir);
            }
            command
                .args(&arguments)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()
        }

        /// Counts of what happens to the window and its compositions behind
        /// a check's back.
        fn disturbances() -> (u64, u64) {
            (counter("focus_changes"), counter("compositions_terminated"))
        }

        /// The host dies in the middle of a composition and the next one
        /// takes long to load, as long as the probe wants: what is typed
        /// meanwhile, and Enter, wait for it, and become kana once it is
        /// there, without another key.
        fn host_held(&mut self, kind: &str, control: HWND) {
            let name = format!("{kind}/host-held");
            if self.host.is_none() {
                self.note(&name, "skipped: no --host given".into());
                return;
            }
            self.focus(control);
            self.japanese();
            self.clear(control);
            let before = Self::disturbances();
            let watch = ForegroundWatch::start(self.frame);
            type_text("ne");
            let (killed, kill_took) = kill_host();
            let gone = wait_for(Duration::from_secs(10), || host_listening().is_none());
            let starts = counter("host_starts");
            let mut held = self.start_held_host();
            let loading = held.is_some()
                && wait_for(Duration::from_secs(30), || {
                    host_listening() == Some(EngineState::Warming)
                });
            // The text service finds its connection dead and the new host
            // loading: the keys stay in the composition as typed, and so
            // does Enter.
            type_text("ko");
            let typed = text_of(control);
            press(VK_RETURN);
            pump(Duration::from_millis(300));
            let waiting = text_of(control);
            let waiting_phase = self.phase();
            let released = Instant::now();
            if let Some(child) = &mut held {
                drop(child.stdin.take());
            }
            let done = wait_for(Duration::from_secs(30), || {
                self.phase() == "idle" && text_of(control) == "ねこ"
            });
            let took = released.elapsed();
            let after = Self::disturbances();
            let seen = watch.stop();
            let got = text_of(control);
            let started_by_service = counter("host_starts") - starts;
            self.check(
                &name,
                killed
                    && gone
                    && loading
                    && typed == "ねko"
                    && waiting == "ねko"
                    && waiting_phase == "composing"
                    && done
                    && started_by_service == 0
                    && after == before,
                format!(
                    "killed={killed} in {} ms, gone={gone}, a held host was loading={loading}; \
                     while it loaded the control had {} and after Enter {} with the text \
                     service `{waiting_phase}`; {} ms after the host was let go it had {}; \
                     hosts the text service started: {started_by_service}; focus changes {}, \
                     compositions ended by the control {}; the foreground: {seen}",
                    kill_took.as_millis(),
                    code_points(&typed),
                    code_points(&waiting),
                    took.as_millis(),
                    code_points(&got),
                    after.0 - before.0,
                    after.1 - before.1,
                ),
            );
            // The held host is an ordinary one now; it serves on.
            drop(held);
        }

        /// The host dies in the middle of a composition and the text
        /// service starts the next one itself. The keys typed after it is
        /// gone and Enter come at whatever point of its start they come
        /// to; whichever it is, the word ends up in kana.
        fn host_death(&mut self, kind: &str, control: HWND) {
            let name = format!("{kind}/host-death");
            if self.host.is_none() {
                self.note(&name, "skipped: no --host given".into());
                return;
            }
            self.focus(control);
            self.japanese();
            self.clear(control);
            let before = Self::disturbances();
            let watch = ForegroundWatch::start(self.frame);
            let starts = counter("host_starts");
            type_text("ne");
            let (killed, kill_took) = kill_host();
            let gone = wait_for(Duration::from_secs(10), || host_listening().is_none());
            // The host is gone: this key cannot be converted now. It must
            // neither be lost nor hang the application.
            let typed = Instant::now();
            type_text("k");
            let stall = typed.elapsed();
            type_text("o");
            press(VK_RETURN);
            let done = wait_for(Duration::from_secs(30), || {
                self.phase() == "idle" && !text_of(control).is_empty()
            });
            let took = typed.elapsed();
            let after = Self::disturbances();
            let seen = watch.stop();
            let started = counter("host_starts") - starts;
            self.check(
                &format!("{kind}/host-restarted"),
                killed && gone && started == 1 && self.wait_for_engine(Duration::from_secs(30)),
                format!(
                    "killed={killed} in {} ms, gone={gone}, hosts the text service started: \
                     {started}, the key typed while it was gone took {} ms",
                    kill_took.as_millis(),
                    stall.as_millis(),
                ),
            );
            let got = text_of(control);
            self.check(
                &name,
                done && got == "ねこ" && after == before,
                format!(
                    "the control has {} {} ms after the first key without a host; focus \
                     changes {}, compositions ended by the control {}; the foreground: {seen}",
                    code_points(&got),
                    took.as_millis(),
                    after.0 - before.0,
                    after.1 - before.1,
                ),
            );
        }

        fn secrets(&mut self) {
            // A password edit control: the system keeps input methods away
            // from it; the text service must not interfere either.
            let password = self.control("EDIT", ES_PASSWORD, 2);
            self.focus(password);
            type_text("neko");
            self.expect_text("password-control/direct", password, "neko");
            // What is typed there is never read back for a reconversion.
            put_text(password, "neko", 0, -1);
            let asked = counter("reconversions_asked");
            press(VK_CONVERT);
            let asked = counter("reconversions_asked") - asked;
            let got = text_of(password);
            self.check(
                "password-control/no-reconversion",
                asked == 0 && got == "neko",
                format!(
                    "reconversions asked for: {asked}; the control has {}",
                    code_points(&got)
                ),
            );
            let policy = diagnostic("policy").unwrap_or_default();
            self.note(
                "password-control/policy",
                format!("the text service saw the control as `{policy}`"),
            );
            // SAFETY: the window is ours.
            unsafe {
                DestroyWindow(password);
            }

            // A field whose text must not be kept, as a private browser
            // window's: Japanese input works, and nothing is learned.
            let private = self.control("EDIT", 0, 2);
            match set_input_scope(private, IS_PRIVATE) {
                Ok(()) => {
                    self.focus(private);
                    self.japanese();
                    let policy = diagnostic("policy").unwrap_or_default();
                    if self.learning_was.is_some() {
                        set_learning(true);
                    }
                    let before = user_data().filter(|status| status.available);
                    let shown_before = counter("suggestions_shown");
                    // The second candidate: a choice an ordinary field
                    // would learn from.
                    type_text("sakana");
                    press(VK_SPACE);
                    press(VK_SPACE);
                    press(VK_RETURN);
                    let converted = wait_for(TEXT_TIMEOUT, || {
                        let text = text_of(private);
                        !text.is_empty() && !text.is_ascii() && self.phase() == "idle"
                    });
                    let got = text_of(private);
                    let suggested = counter("suggestions_shown") - shown_before;
                    let after = user_data().filter(|status| status.available);
                    if self.learning_was.is_some() {
                        set_learning(false);
                    }
                    let kept = match (&before, &after) {
                        (Some(before), Some(after)) => after.lessons == before.lessons,
                        _ => true,
                    };
                    self.check(
                        "private-scope/converts-and-keeps-nothing",
                        policy == "private" && converted && kept && suggested == 0,
                        format!(
                            "policy `{policy}`, the control has {}; suggestions shown: \
                             {suggested}; lessons before: {}, after: {}",
                            code_points(&got),
                            before
                                .map_or("not kept by this host".into(), |s| s.lessons.to_string()),
                            after.map_or("not kept by this host".into(), |s| s.lessons.to_string()),
                        ),
                    );
                }
                Err(reason) => self.note(
                    "private-scope/converts-and-keeps-nothing",
                    format!("skipped: {reason}"),
                ),
            }
            // SAFETY: the window is ours.
            unsafe {
                DestroyWindow(private);
            }

            // A field that only says "password" through its input scope,
            // as modern frameworks do.
            let scoped = self.control("EDIT", 0, 2);
            match set_input_scope(scoped, IS_PASSWORD) {
                Ok(()) => {
                    self.focus(scoped);
                    let policy = diagnostic("policy").unwrap_or_default();
                    type_text("neko");
                    press(VK_RETURN);
                    let ok = wait_for(TEXT_TIMEOUT, || text_of(scoped).starts_with("neko"));
                    let got = text_of(scoped);
                    self.check(
                        "password-scope/direct",
                        ok && policy == "disabled",
                        format!("policy `{policy}`, the control has {}", code_points(&got)),
                    );
                    put_text(scoped, "neko", 0, -1);
                    let asked = counter("reconversions_asked");
                    press(VK_CONVERT);
                    let asked = counter("reconversions_asked") - asked;
                    let got = text_of(scoped);
                    self.check(
                        "password-scope/no-reconversion",
                        asked == 0 && got == "neko",
                        format!(
                            "reconversions asked for: {asked}; the control has {}",
                            code_points(&got)
                        ),
                    );
                }
                Err(reason) => self.note("password-scope/direct", format!("skipped: {reason}")),
            }
            // SAFETY: the window is ours.
            unsafe {
                DestroyWindow(scoped);
            }
        }
    }

    /// `SetInputScope` from msctf.dll, which the bindings do not have.
    fn set_input_scope(window: HWND, scope: i32) -> Result<(), String> {
        type SetInputScope = unsafe extern "system" fn(HWND, i32) -> HRESULT;
        // SAFETY: the names are NUL-terminated; the function has the
        // signature documented in inputscope.h.
        unsafe {
            let module = LoadLibraryW(wide("msctf.dll").as_ptr());
            if module.is_null() {
                return Err("msctf.dll could not be loaded".into());
            }
            let Some(function) = GetProcAddress(module, c"SetInputScope".as_ptr().cast()) else {
                return Err("msctf.dll has no SetInputScope".into());
            };
            let function: SetInputScope = core::mem::transmute(function);
            let hr = function(window, scope);
            if hr < 0 {
                return Err(format!("SetInputScope failed: {}", hex(hr)));
            }
        }
        Ok(())
    }

    /// Saves a picture of the inside of `window` and of the candidate
    /// window, as an uncompressed BMP file. Only those two rectangles are
    /// copied from the screen; whatever else is on it (other programs'
    /// windows behind ours) stays out of the picture and is left white.
    fn screenshot(
        window: HWND,
        candidates: Option<RECT>,
        path: &std::path::Path,
    ) -> Result<(), String> {
        // SAFETY: plain GDI calls with objects created and released here;
        // the pixel buffer has the size the header announces.
        unsafe {
            let mut frame = RECT::default();
            GetWindowRect(window, &mut frame);
            let (left, top) = (frame.left.max(0), frame.top.max(0));
            let width = frame.right - left;
            let height = frame.bottom - top + 250;
            if width <= 0 || height <= 0 {
                return Err("the window has no size".into());
            }
            let screen = GetDC(null_mut());
            let memory = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let previous = SelectObject(memory, bitmap);
            PatBlt(memory, 0, 0, width, height, WHITENESS);
            let mut inside = RECT::default();
            GetClientRect(window, &mut inside);
            let mut origin = POINT::default();
            ClientToScreen(window, &mut origin);
            let inside = RECT {
                left: origin.x,
                top: origin.y,
                right: origin.x + inside.right,
                bottom: origin.y + inside.bottom,
            };
            for part in [Some(inside), candidates].into_iter().flatten() {
                BitBlt(
                    memory,
                    part.left - left,
                    part.top - top,
                    part.right - part.left,
                    part.bottom - part.top,
                    screen,
                    part.left,
                    part.top,
                    SRCCOPY,
                );
            }
            SelectObject(memory, previous);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: height,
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
                return Err("the screen could not be read".into());
            }
            let mut file = Vec::with_capacity(54 + pixels.len());
            file.extend_from_slice(b"BM");
            file.extend_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
            file.extend_from_slice(&0u32.to_le_bytes());
            file.extend_from_slice(&54u32.to_le_bytes());
            file.extend_from_slice(&40u32.to_le_bytes());
            file.extend_from_slice(&width.to_le_bytes());
            file.extend_from_slice(&height.to_le_bytes());
            file.extend_from_slice(&1u16.to_le_bytes());
            file.extend_from_slice(&24u16.to_le_bytes());
            file.extend_from_slice(&[0u8; 24]);
            file.extend_from_slice(&pixels);
            std::fs::write(path, file).map_err(|error| error.to_string())
        }
    }

    /// What the user has chosen for applications: `AppsUseLightTheme`, 0
    /// for dark; `None` if it was never set (light).
    fn apps_theme() -> Option<u32> {
        let key = wide(PERSONALIZE);
        let name = wide("AppsUseLightTheme");
        let mut value: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: NUL-terminated strings; the buffer holds a DWORD and its
        // size is given.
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
        (status == 0).then_some(value)
    }

    const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

    /// Sets (or, with `None`, removes) the user's choice of light or dark
    /// for applications, and tells every window, as the Settings app does.
    /// The message is sent from a thread of its own while this one pumps:
    /// the candidate window is one of this thread's.
    fn set_apps_theme(value: Option<u32>) -> bool {
        let key = wide(PERSONALIZE);
        let name = wide("AppsUseLightTheme");
        // SAFETY: NUL-terminated strings; the data is a DWORD of the size
        // given.
        let written = unsafe {
            match value {
                Some(value) => {
                    RegSetKeyValueW(
                        HKEY_CURRENT_USER,
                        key.as_ptr(),
                        name.as_ptr(),
                        REG_DWORD,
                        (&raw const value).cast(),
                        size_of::<u32>() as u32,
                    ) == 0
                }
                None => {
                    let status = RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
                    status == 0 || status == ERROR_FILE_NOT_FOUND
                }
            }
        };
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let area = wide("ImmersiveColorSet");
            // SAFETY: the string is NUL-terminated and outlives the call.
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    area.as_ptr() as LPARAM,
                    SMTO_ABORTIFHUNG,
                    5000,
                    null_mut(),
                );
            }
            let _ = send.send(());
        });
        let sent = wait_for(Duration::from_secs(60), || receive.try_recv().is_ok());
        written && sent
    }

    /// Switches high contrast on or off for the user, as the Settings app
    /// does, with the scheme Windows has as the default one. Windows tells
    /// every window and waits for each, so it is done on a thread of its
    /// own while this one pumps; given a minute.
    fn set_high_contrast(on: bool) -> bool {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut info = HIGHCONTRASTW {
                cbSize: size_of::<HIGHCONTRASTW>() as u32,
                ..Default::default()
            };
            // SAFETY: the structure is valid for reading and writing and
            // its size is given; the scheme name it gets points into
            // memory Windows keeps, and is handed back unchanged.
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
        let mut ok = false;
        wait_for(Duration::from_secs(60), || match receive.try_recv() {
            Ok(result) => {
                ok = result;
                true
            }
            Err(_) => false,
        });
        ok
    }

    /// The colours on screen of the candidate window, which lists the
    /// second candidate selected.
    #[derive(Debug)]
    struct Look {
        /// What the text service says it drew with.
        theme: String,
        /// The room inside the frame, the selected entry's fill and its
        /// mark, as COLORREFs.
        background: u32,
        selected: u32,
        mark: u32,
    }

    impl Look {
        /// Whether these are the colours of `theme`.
        fn matches(&self, theme: &str) -> bool {
            let Some((palette, mark)) = Look::palette(theme) else {
                return false;
            };
            self.theme == theme
                && self.background == palette.flyout.colorref()
                && self.selected == palette.list_selected.colorref()
                && (!mark || self.mark == palette.accent.colorref())
        }

        /// Whether the text service says it drew `theme` and the room
        /// inside the frame has its colour: for a list with no entry
        /// selected (the suggestions), where `matches` would look at a
        /// selection that is not there.
        fn fills_as(&self, theme: &str) -> bool {
            Look::palette(theme).is_some_and(|(palette, _)| {
                self.theme == theme && self.background == palette.flyout.colorref()
            })
        }

        /// The palette of `theme`, and whether its selected entry has a
        /// mark.
        fn palette(theme: &str) -> Option<(Palette, bool)> {
            // SAFETY: GetSysColor only reads.
            let sys = |index| Rgb::from_colorref(unsafe { GetSysColor(index) });
            Some(match theme {
                "light" => (Palette::light(), true),
                "dark" => (Palette::dark(), true),
                "high-contrast" => (
                    Palette::high_contrast(&SystemColors {
                        window: sys(COLOR_WINDOW),
                        window_text: sys(COLOR_WINDOWTEXT),
                        button: sys(COLOR_BTNFACE),
                        button_text: sys(COLOR_BTNTEXT),
                        highlight: sys(COLOR_HIGHLIGHT),
                        highlight_text: sys(COLOR_HIGHLIGHTTEXT),
                        gray_text: sys(COLOR_GRAYTEXT),
                    }),
                    false,
                ),
                _ => return None,
            })
        }
    }

    /// Reads the candidate window's colours off the screen, where its
    /// layout at its DPI puts them; `None` if it is not up.
    fn window_look() -> Option<Look> {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: plain window and GDI queries; the screen's device
        // context is released before returning.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            if window.is_null() || IsWindowVisible(window) == 0 {
                return None;
            }
            let mut frame = RECT::default();
            GetWindowRect(window, &mut frame);
            let laid_out = Layout::new(
                layout::metrics(GetDpiForWindow(window)),
                Measured {
                    rows: 9,
                    ..Measured::default()
                },
            );
            let fill = laid_out.fill(1);
            let mark = laid_out.mark(1);
            let middle = (fill[1] + fill[3]) / 2;
            let screen = GetDC(null_mut());
            let at = |x: i32, y: i32| GetPixel(screen, frame.left + x, frame.top + y);
            let look = Look {
                theme: diagnostic("theme").unwrap_or_default(),
                background: at(laid_out.metrics.frame + 1, (frame.bottom - frame.top) / 2),
                selected: at((mark[2] + laid_out.number_x()) / 2, middle),
                mark: at((mark[0] + mark[2]) / 2, middle),
            };
            ReleaseDC(null_mut(), screen);
            Some(look)
        }
    }

    /// The pixels of `area` of the screen, row after row, each as
    /// 0x00RRGGBB; `None` if the screen could not be read.
    fn screen_pixels(area: RECT) -> Option<Vec<u32>> {
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        if width <= 0 || height <= 0 {
            return None;
        }
        // SAFETY: plain GDI calls with objects created and released here;
        // the buffer has the size the header announces.
        unsafe {
            let screen = GetDC(null_mut());
            let memory = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let previous = SelectObject(memory, bitmap);
            BitBlt(
                memory, 0, 0, width, height, screen, area.left, area.top, SRCCOPY,
            );
            SelectObject(memory, previous);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // Negative: the first row is the top one.
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = vec![0u32; (width * height) as usize];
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
            (lines == height).then_some(pixels)
        }
    }

    /// Whether `pixel` (0x00RRGGBB) is `color`, give or take what smoothing
    /// and a screen's depth do to a colour.
    fn near(pixel: u32, color: Rgb) -> bool {
        let channel = |shift: u32, value: u8| {
            (((pixel >> shift) & 0xFF) as i32 - i32::from(value)).abs() <= 40
        };
        channel(16, color.0) && channel(8, color.1) && channel(0, color.2)
    }

    /// How many pixels inside `window` belong to a line in the colour of
    /// the one under what the language model changed
    /// (`tsubame_look::MODEL_LINE`): runs of four or more such pixels side
    /// by side. (The coloured edges ClearType gives black letters are
    /// never that long.) What the candidate window covers of `window` is
    /// left out.
    fn model_line_pixels(window: HWND) -> usize {
        let mut inside = RECT::default();
        let mut origin = POINT::default();
        // SAFETY: plain window queries; a window that has gone leaves the
        // rectangle empty.
        unsafe {
            GetClientRect(window, &mut inside);
            ClientToScreen(window, &mut origin);
        }
        let area = RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + inside.right,
            bottom: origin.y + inside.bottom,
        };
        let Some(pixels) = screen_pixels(area) else {
            return 0;
        };
        let list = if list_visible() {
            list_rect()
        } else {
            RECT::default()
        };
        let width = (area.right - area.left) as usize;
        let mut count = 0;
        for (y, row) in pixels.chunks(width).enumerate() {
            let y = area.top + y as i32;
            let mut run = 0;
            for (x, &pixel) in row.iter().enumerate() {
                let x = area.left + x as i32;
                let covered = x >= list.left && x < list.right && y >= list.top && y < list.bottom;
                if !covered && near(pixel, MODEL_LINE) {
                    run += 1;
                } else {
                    if run >= 4 {
                        count += run;
                    }
                    run = 0;
                }
            }
            if run >= 4 {
                count += run;
            }
        }
        count
    }

    /// Beside which entry the candidate window says it drew the language
    /// model's star, and how many pixels of the star's square there differ
    /// from the entry's own colour, read off the screen; with the same
    /// count for a neighbouring entry, which has no star. `None` if the
    /// window is not up or drew no star.
    fn star_on_screen() -> Option<(usize, usize, usize)> {
        let entry: usize = diagnostic("star")?.parse().ok()?;
        let class = wide(CANDIDATE_WINDOW_CLASS);
        let mut frame = RECT::default();
        // SAFETY: plain window queries.
        let dpi = unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            if window.is_null() || IsWindowVisible(window) == 0 {
                return None;
            }
            GetWindowRect(window, &mut frame);
            GetDpiForWindow(window)
        };
        let mut laid_out = Layout::new(
            layout::metrics(dpi),
            Measured {
                rows: 9,
                star: true,
                ..Measured::default()
            },
        );
        laid_out.width = frame.right - frame.left;
        let pixels = screen_pixels(frame)?;
        let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
        let differing = |index: usize| -> usize {
            let [left, top, right, bottom] = laid_out.star(index);
            if left < 3 || bottom > height {
                return 0;
            }
            let at = |x: i32, y: i32| pixels[(y * width + x) as usize];
            // The entry's own colour: in the room before the star.
            let own = at(left - 2, (top + bottom) / 2);
            let distance = |pixel: u32| {
                (0..3)
                    .map(|byte| {
                        let shift = byte * 8;
                        (((pixel >> shift) & 0xFF) as i32 - ((own >> shift) & 0xFF) as i32).abs()
                    })
                    .sum::<i32>()
            };
            (top..bottom)
                .flat_map(|y| (left..right).map(move |x| (x, y)))
                .filter(|&(x, y)| distance(at(x, y)) > 96)
                .count()
        };
        let neighbour = entry.checked_sub(1).unwrap_or(entry + 1);
        Some((entry, differing(entry), differing(neighbour)))
    }

    /// The candidate window's rectangle on screen and its layout at its
    /// DPI, for `rows` entries, with page buttons; `None` if it is not up.
    /// (Entries are where they are whatever the number; the buttons are
    /// under the last.)
    fn window_layout(rows: usize) -> Option<(RECT, Layout)> {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: plain window queries.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            if window.is_null() || IsWindowVisible(window) == 0 {
                return None;
            }
            let mut frame = RECT::default();
            GetWindowRect(window, &mut frame);
            let laid_out = Layout::new(
                layout::metrics(GetDpiForWindow(window)),
                Measured {
                    rows,
                    pages: true,
                    ..Measured::default()
                },
            );
            Some((frame, laid_out))
        }
    }

    /// A point on entry `index`, on screen: beside its number.
    fn entry_point(frame: &RECT, laid_out: &Layout, index: usize) -> (i32, i32) {
        let [_, top, _, bottom] = laid_out.slot(index);
        (
            frame.left + laid_out.number_x() + 2,
            frame.top + (top + bottom) / 2,
        )
    }

    /// The colour of a pixel of the screen.
    fn pixel(x: i32, y: i32) -> u32 {
        // SAFETY: the screen's device context is released at once.
        unsafe {
            let screen = GetDC(null_mut());
            let color = GetPixel(screen, x, y);
            ReleaseDC(null_mut(), screen);
            color
        }
    }

    /// A mouse event where the pointer is: a button, or the wheel by
    /// `data`.
    fn mouse_input(flags: MOUSE_EVENT_FLAGS, data: i32) {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: data as u32,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // SAFETY: the structure is fully initialized; its size is passed.
        unsafe {
            SendInput(1, &input, size_of::<INPUT>() as i32);
        }
        pump(Duration::from_millis(50));
    }

    /// Moves the pointer to `(x, y)` on the screen, as a hand does: the
    /// window under it hears of the move.
    fn point_at(x: i32, y: i32) {
        // SAFETY: plain call.
        unsafe {
            SetCursorPos(x, y);
        }
        mouse_input(MOUSEEVENTF_MOVE, 0);
        pump(Duration::from_millis(100));
    }

    /// A click of the left button at `(x, y)` on the screen.
    fn click_at(x: i32, y: i32) {
        point_at(x, y);
        mouse_input(MOUSEEVENTF_LEFTDOWN, 0);
        mouse_input(MOUSEEVENTF_LEFTUP, 0);
        pump(Duration::from_millis(200));
    }

    thread_local! {
        /// `EVENT_OBJECT_IME_SHOW`, `_HIDE` and `_CHANGE` seen for the
        /// candidate window, in that order.
        static IME_EVENTS: Cell<[u32; 3]> = const { Cell::new([0; 3]) };
    }

    /// The WinEvent hook of [`Probe::screens`]: counts the input method
    /// events of the candidate window.
    unsafe extern "system" fn ime_event(
        _hook: HWINEVENTHOOK,
        event: u32,
        window: HWND,
        object: i32,
        child: i32,
        _thread: u32,
        _time: u32,
    ) {
        let mut class = [0u16; 64];
        // SAFETY: the buffer is as long as announced.
        let len = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) }.max(0);
        if object != OBJID_CLIENT
            || child != CHILDID_SELF as i32
            || String::from_utf16_lossy(&class[..len as usize]) != CANDIDATE_WINDOW_CLASS
        {
            return;
        }
        let slot = match event {
            EVENT_OBJECT_IME_SHOW => 0,
            EVENT_OBJECT_IME_HIDE => 1,
            EVENT_OBJECT_IME_CHANGE => 2,
            _ => return,
        };
        IME_EVENTS.with(|counts| {
            let mut now = counts.get();
            now[slot] += 1;
            counts.set(now);
        });
    }

    /// The candidate window's owner (null if none or no window).
    fn candidate_owner() -> HWND {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: plain window queries.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            if window.is_null() {
                return null_mut();
            }
            GetWindow(window, GW_OWNER)
        }
    }

    /// Whether the candidate window was made in the DPI awareness
    /// `context`.
    fn candidate_awareness(context: DPI_AWARENESS_CONTEXT) -> bool {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: plain window queries.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            !window.is_null()
                && AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(window), context) != 0
        }
    }

    /// How often the probe's witness window was told that its DPI changed.
    static WITNESS_TOLD: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn witness_procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_DPICHANGED {
            WITNESS_TOLD.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: forwarding the message we were given.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// A tiny window in the top left corner of the screen, in the thread's
    /// awareness, owned by nothing, that counts `WM_DPICHANGED`: whether
    /// Windows tells a window at all when the display's scale changes.
    /// Null if it could not be made.
    fn dpi_witness() -> HWND {
        let class_name = wide("TsubameProbeDpiWitness");
        // SAFETY: the class name outlives the calls; the procedure is a
        // function of this program.
        unsafe {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(witness_procedure),
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            // Registered again if it already is: that fails, harmlessly.
            RegisterClassExW(&class);
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                class_name.as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                8,
                8,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            if !window.is_null() {
                ShowWindow(window, SW_SHOWNOACTIVATE);
            }
            window
        }
    }

    /// The candidate window, shown or not; null if there is none.
    fn candidate_window() -> HWND {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: the class name is NUL-terminated.
        unsafe { FindWindowW(class.as_ptr(), null()) }
    }

    /// The candidate window's DPI and its height in its own pixels (read
    /// in its awareness), if it is up.
    fn candidate_dpi_and_height() -> Option<(u32, i32)> {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: plain window queries; the thread's awareness is put back.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            if window.is_null() || IsWindowVisible(window) == 0 {
                return None;
            }
            let previous = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(window));
            let mut rect = RECT::default();
            GetWindowRect(window, &mut rect);
            SetThreadDpiAwarenessContext(previous);
            Some((GetDpiForWindow(window), rect.bottom - rect.top))
        }
    }

    /// The top of the first character of a rich edit control, on screen.
    fn text_top(control: HWND) -> Option<i32> {
        let mut point = POINTL::default();
        // SAFETY: the message writes the point; the conversion reads and
        // writes the point given.
        unsafe {
            SendMessageW(control, EM_POSFROMCHAR, (&raw mut point) as WPARAM, 0);
            let mut on_screen = POINT {
                x: point.x,
                y: point.y,
            };
            (ClientToScreen(control, &mut on_screen) != 0).then_some(on_screen.y)
        }
    }

    // -- The display scale (as the settings program's check does it) -------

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
    /// Microsoft; see the settings program's check, where this comes from.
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

    /// Which window has the foreground, for the log: the probe's own, or
    /// another's class and whether it is of this process.
    fn describe_foreground(ours: HWND) -> String {
        // SAFETY: plain window queries; the buffer is as long as announced.
        unsafe {
            let window = GetForegroundWindow();
            if window == ours {
                return "the probe's".into();
            }
            if window.is_null() {
                return "none".into();
            }
            let mut class = [0u16; 128];
            let len = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0);
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            format!(
                "`{}` of {}",
                String::from_utf16_lossy(&class[..len as usize]),
                if process == std::process::id() {
                    "this process"
                } else {
                    "another process"
                }
            )
        }
    }

    /// The window over the middle of the candidate window, if another is.
    fn covering() -> Option<String> {
        let class = wide(CANDIDATE_WINDOW_CLASS);
        // SAFETY: plain window queries.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            if window.is_null() {
                return None;
            }
            let mut frame = RECT::default();
            GetWindowRect(window, &mut frame);
            let middle = POINT {
                x: (frame.left + frame.right) / 2,
                y: (frame.top + frame.bottom) / 2,
            };
            let there = WindowFromPoint(middle);
            let top = if there.is_null() {
                there
            } else {
                GetAncestor(there, GA_ROOT)
            };
            (top != window).then(|| describe_window(top))
        }
    }

    fn describe_look() -> String {
        match window_look() {
            Some(look) => format!(
                "theme={} inside=#{:06X} selected=#{:06X} mark=#{:06X} (as COLORREF, BGR)",
                look.theme, look.background, look.selected, look.mark
            ),
            None => "no window".into(),
        }
    }

    /// Brings `window` to the foreground: synthesized keys go to the
    /// foreground window, like real ones.
    fn take_foreground(window: HWND) -> bool {
        // SAFETY: plain window management calls on our own window.
        unsafe {
            for _ in 0..20 {
                if GetForegroundWindow() == window {
                    return true;
                }
                // Windows lets a process take the foreground if it received
                // the last input event; an Alt press is one.
                key_event(VK_MENU, false);
                key_event(VK_MENU, true);
                let foreground = GetForegroundWindow();
                let other = if foreground.is_null() {
                    0
                } else {
                    GetWindowThreadProcessId(foreground, null_mut())
                };
                let this = GetCurrentThreadId();
                if other != 0 && other != this {
                    AttachThreadInput(other, this, 1);
                }
                BringWindowToTop(window);
                SetForegroundWindow(window);
                if other != 0 && other != this {
                    AttachThreadInput(other, this, 0);
                }
                pump(Duration::from_millis(200));
            }
            // What a person would do: click on it. The window is topmost,
            // so the click lands on it; the title bar is clicked, which
            // activates without doing anything else.
            let mut frame = RECT::default();
            GetWindowRect(window, &mut frame);
            SetCursorPos((frame.left + frame.right) / 2, frame.top + 12);
            for flags in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
                let input = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: 0,
                            dwFlags: flags,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                SendInput(1, &input, size_of::<INPUT>() as i32);
                pump(Duration::from_millis(50));
            }
            pump(Duration::from_millis(300));
            GetForegroundWindow() == window
        }
    }

    /// The integrity level of this process: 0x2000 is medium (an ordinary
    /// program), 0x3000 high (an elevated one), 0x1000 low.
    fn integrity_level() -> Option<u32> {
        // A label is a pointer, attributes and a SID of one sub-authority;
        // pointer-aligned room for much more than that.
        let mut buffer = [0usize; 16];
        // SAFETY: the buffer is writable for the size passed and aligned
        // for the structure; the SID read is the one the system wrote into
        // it, and its last sub-authority exists when the count is not zero.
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

    /// A primary token like this process's, at the integrity level whose
    /// SID is `level` (`S-1-16-8192` medium, `S-1-16-4096` low). The caller
    /// closes it.
    fn lowered_token(level: &str) -> Result<HANDLE, String> {
        // SAFETY: every pointer passed points to a live local of the right
        // type; handles are checked before use and closed exactly once on
        // every path that does not return them; the SID allocated by
        // ConvertStringSidToSidW is freed after its last use.
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
                &mut token,
            ) == 0
            {
                return Err("could not open the process token".into());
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
                return Err("could not duplicate the process token".into());
            }
            let mut sid: PSID = null_mut();
            if ConvertStringSidToSidW(wide(level).as_ptr(), &mut sid) == 0 {
                CloseHandle(copy);
                return Err(format!("not a SID: {level}"));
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
                CloseHandle(copy);
                return Err("could not lower the integrity level of the token".into());
            }
            Ok(copy)
        }
    }

    /// Starts this program again as `<subcommand> --integrity is-medium
    /// <arguments>`, as a process of medium integrity (what a program
    /// started from the Start menu is), lets it write to the same output,
    /// and returns its exit code.
    fn run_at_medium_integrity(subcommand: &str, arguments: &[String]) -> i32 {
        let Ok(exe) = std::env::current_exe() else {
            return 2;
        };
        let mut command = format!("\"{}\" {subcommand} --integrity is-medium", exe.display());
        for argument in arguments {
            // Paths may contain spaces; nothing here contains a quote.
            command.push_str(&format!(" \"{argument}\""));
        }
        let mut command = wide(&command);
        let copy = match lowered_token("S-1-16-8192") {
            Ok(token) => token,
            Err(reason) => {
                println!("probe: FAILED  {reason}");
                return 1;
            }
        };
        // SAFETY: every pointer passed points to a live local of the right
        // type; handles are closed exactly once.
        unsafe {
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut info = PROCESS_INFORMATION::default();
            // Handles are inherited so that the child writes where we do.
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
                    "probe: FAILED  could not start the probe at medium integrity: {}",
                    std::io::Error::last_os_error()
                );
                return 1;
            }
            println!("probe: running again at medium integrity, as an ordinary program would");
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 1u32;
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hThread);
            CloseHandle(info.hProcess);
            code as i32
        }
    }

    /// Runs `program` with `arguments` as an ordinary program of this user
    /// runs when the user is an administrator: what UAC gives a program
    /// that is not run as administrator, as near as a process can make it
    /// from its own token without any privilege (the Administrators group
    /// for deny only, every privilege but the one to traverse directories
    /// removed, medium integrity, the token its user's). It writes where the
    /// probe writes. Returns its exit code.
    fn run_as_ordinary_program(program: &str, arguments: &[String]) -> i32 {
        let mut command = format!("\"{program}\"");
        for argument in arguments {
            // Paths may contain spaces; nothing here contains a quote.
            command.push_str(&format!(" \"{argument}\""));
        }
        let mut command = wide(&command);
        // SAFETY: every pointer passed points to a live local of the right
        // type; handles are checked before use and closed exactly once; the
        // SIDs allocated by ConvertStringSidToSidW are freed after their
        // last use.
        unsafe {
            let mut token: HANDLE = null_mut();
            // The rights to the access list and the owner go over to the
            // token made from this one (see `make_token_the_users`).
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE
                    | TOKEN_QUERY
                    | TOKEN_ADJUST_DEFAULT
                    | TOKEN_ASSIGN_PRIMARY
                    | windows_sys::Win32::Storage::FileSystem::WRITE_DAC
                    | windows_sys::Win32::Storage::FileSystem::WRITE_OWNER,
                &mut token,
            ) == 0
            {
                println!("probe: FAILED  could not open the process token");
                return 1;
            }
            // Administrators, and NT AUTHORITY\Local account and member of
            // Administrators group: both for deny only, as UAC leaves them.
            let mut administrators: PSID = null_mut();
            ConvertStringSidToSidW(wide("S-1-5-32-544").as_ptr(), &mut administrators);
            let mut local_administrator: PSID = null_mut();
            ConvertStringSidToSidW(wide("S-1-5-114").as_ptr(), &mut local_administrator);
            let deny = [
                SID_AND_ATTRIBUTES {
                    Sid: administrators,
                    Attributes: 0,
                },
                SID_AND_ATTRIBUTES {
                    Sid: local_administrator,
                    Attributes: 0,
                },
            ];
            // Made from this process's own token directly, which Windows
            // lets a process start another with without any privilege, and
            // filtered the way UAC filters it (LUA_TOKEN).
            let mut ordinary: HANDLE = null_mut();
            let made = CreateRestrictedToken(
                token,
                DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
                deny.len() as u32,
                deny.as_ptr(),
                0,
                null(),
                0,
                null(),
                &mut ordinary,
            );
            LocalFree(administrators);
            LocalFree(local_administrator);
            CloseHandle(token);
            if made == 0 {
                println!(
                    "probe: FAILED  could not make the token of an ordinary program: {}",
                    std::io::Error::last_os_error()
                );
                return 1;
            }
            let mut medium: PSID = null_mut();
            ConvertStringSidToSidW(wide("S-1-16-8192").as_ptr(), &mut medium);
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES {
                    Sid: medium,
                    // SE_GROUP_INTEGRITY
                    Attributes: 0x20,
                },
            };
            let lowered = SetTokenInformation(
                ordinary,
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(medium),
            );
            LocalFree(medium);
            let mut elevation = TOKEN_ELEVATION::default();
            let mut used = 0;
            let read = GetTokenInformation(
                ordinary,
                TokenElevation,
                (&raw mut elevation).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut used,
            );
            let owned = make_token_the_users(ordinary);
            let problem = if lowered == 0 {
                Some("its integrity level could not be lowered")
            } else if let Err(problem) = &owned {
                println!("probe: (making the token its user's: {problem})");
                Some("it could not be made its user's")
            } else if read == 0 {
                Some("its elevation could not be read")
            } else if elevation.TokenIsElevated != 0 {
                Some("Windows counts it as elevated")
            } else {
                None
            };
            if let Some(problem) = problem {
                CloseHandle(ordinary);
                println!("probe: FAILED  the token is not that of an ordinary program: {problem}");
                return 1;
            }
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut info = PROCESS_INFORMATION::default();
            // Handles are inherited so that the program writes where we do.
            let created = CreateProcessAsUserW(
                ordinary,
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
            CloseHandle(ordinary);
            if created == 0 {
                println!(
                    "probe: FAILED  could not start {program} as an ordinary program: {}",
                    std::io::Error::last_os_error()
                );
                return 1;
            }
            println!(
                "probe: running {program} as an ordinary program (medium integrity, not \
                 elevated, Administrators for deny only, no privileges)"
            );
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 1u32;
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hThread);
            CloseHandle(info.hProcess);
            code as i32
        }
    }

    /// Makes the token `token` its user's, as the token of a program that
    /// UAC started is: the user owns it and may open it, and what the
    /// program creates is the user's (the default DACL). A token made from
    /// an elevated program's keeps that program's, which on the CI runner
    /// only Administrators (for deny only in the new token) and SYSTEM may
    /// open; Windows then cannot make an AppContainer process from it on the
    /// program's behalf, which an ordinary program can. `token` must be open
    /// with WRITE_DAC, WRITE_OWNER, TOKEN_QUERY and TOKEN_ADJUST_DEFAULT.
    ///
    /// # Safety
    ///
    /// `token` is a live token handle.
    unsafe fn make_token_the_users(token: HANDLE) -> Result<(), String> {
        use windows_sys::Win32::Security::Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        };
        use windows_sys::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, OWNER_SECURITY_INFORMATION,
            PSECURITY_DESCRIPTOR, SetKernelObjectSecurity, TOKEN_DEFAULT_DACL, TOKEN_USER,
            TokenDefaultDacl, TokenUser,
        };
        let text = |pointer: *mut u16| -> String {
            let mut length = 0;
            // SAFETY: the caller passes a NUL-terminated string.
            unsafe {
                while *pointer.add(length) != 0 {
                    length += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(pointer, length))
            }
        };
        let which = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        // SAFETY (the block): every pointer passed points to a live local
        // of the right type and size; what the system allocates is freed
        // once, after its last use.
        unsafe {
            let mut buffer = [0u64; 64];
            let mut used = 0u32;
            if GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer) as u32,
                &mut used,
            ) == 0
            {
                return Err(format!("its user: {}", std::io::Error::last_os_error()));
            }
            let user = (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            let mut string: *mut u16 = null_mut();
            if ConvertSidToStringSidW(user, &mut string) == 0 {
                return Err(format!("its user: {}", std::io::Error::last_os_error()));
            }
            let user = text(string);
            LocalFree(string.cast());

            let sddl = wide(&format!("O:{user}D:(A;;GA;;;{user})(A;;GA;;;SY)"));
            let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(format!(
                    "its new access list: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let mut present = 0;
            let mut defaulted = 0;
            let mut dacl: *mut ACL = null_mut();
            let found =
                GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) != 0;
            let default = TOKEN_DEFAULT_DACL { DefaultDacl: dacl };
            let made = found
                && SetTokenInformation(
                    token,
                    TokenDefaultDacl,
                    (&raw const default).cast(),
                    size_of::<TOKEN_DEFAULT_DACL>() as u32,
                ) != 0
                && SetKernelObjectSecurity(token, which, descriptor) != 0;
            let error = std::io::Error::last_os_error();
            LocalFree(descriptor);
            if !made {
                return Err(error.to_string());
            }
            Ok(())
        }
    }

    /// Selects tsubame as the input method of this process.
    fn select_tsubame() -> Result<(), String> {
        select_tsubame_for(TF_IPPMF_FORPROCESS)
    }

    /// Selects tsubame as the input method of this process
    /// (`TF_IPPMF_FORPROCESS`) or of every program of the session
    /// (`TF_IPPMF_FORSESSION`).
    fn select_tsubame_for(scope: u32) -> Result<(), String> {
        let profiles: ITfInputProcessorProfileMgr =
            create_instance(&CLSID_TF_InputProcessorProfiles)
                .map_err(|hr| format!("no profile manager: {}", hex(hr)))?;
        // SAFETY: the identifiers outlive the call.
        let hr = unsafe {
            profiles.ActivateProfile(
                TF_PROFILETYPE_INPUTPROCESSOR,
                LANGID_JAPANESE,
                &CLSID_TSUBAME,
                &PROFILE_TSUBAME,
                null_mut(),
                scope | TF_IPPMF_ENABLEPROFILE | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
            )
        };
        if hr < 0 {
            list_profiles(&profiles);
            return Err(format!("ActivateProfile failed: {}", hex(hr)));
        }
        pump(Duration::from_millis(300));
        let mut active = TF_INPUTPROCESSORPROFILE::default();
        // SAFETY: the out-pointer is valid.
        let hr = unsafe { profiles.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut active) };
        if hr < 0 || !same_guid(&active.clsid, &CLSID_TSUBAME) {
            list_profiles(&profiles);
            return Err(format!(
                "tsubame is not the active keyboard after ActivateProfile ({}, active class \
                 {:08x})",
                hex(hr),
                active.clsid.data1
            ));
        }
        Ok(())
    }

    /// Prints the Japanese input profiles Windows knows, for diagnosis.
    fn list_profiles(profiles: &ITfInputProcessorProfileMgr) {
        let mut raw = null_mut();
        // SAFETY: the out-pointers are valid; the enumerator comes with a
        // reference for us.
        unsafe {
            if profiles.EnumProfiles(LANGID_JAPANESE, &mut raw) < 0 {
                return;
            }
            let Some(enumerator) = IEnumTfInputProcessorProfiles::from_raw(raw) else {
                return;
            };
            loop {
                let mut profile = TF_INPUTPROCESSORPROFILE::default();
                let mut fetched = 0;
                if enumerator.Next(1, &mut profile, &mut fetched) != 0 || fetched == 0 {
                    break;
                }
                println!(
                    "probe: profile type={} class={:08x} flags={:#x}{}",
                    profile.dwProfileType,
                    profile.clsid.data1,
                    profile.dwFlags,
                    if same_guid(&profile.clsid, &CLSID_TSUBAME) {
                        " (tsubame)"
                    } else {
                        ""
                    }
                );
            }
        }
    }

    /// Initializes COM for this thread and opens the probe's window.
    fn new_probe(host: Option<PathBuf>, screenshot: Option<PathBuf>) -> Probe {
        // SAFETY: plain initialization and window creation; every pointer
        // passed is valid for the call.
        let frame = unsafe {
            CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
            // The rich edit control's class lives in this library.
            LoadLibraryW(wide("Msftedit.dll").as_ptr());
            let class_name = wide("TsubameProbe");
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_procedure),
                lpszClassName: class_name.as_ptr(),
                hbrBackground: (COLOR_WINDOW + 1) as usize as *mut c_void,
                ..Default::default()
            };
            RegisterClassExW(&class);
            let frame = CreateWindowExW(
                WS_EX_TOPMOST,
                class_name.as_ptr(),
                wide("tsubame probe").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                80,
                80,
                600,
                340,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!frame.is_null(), "could not create the probe window");
            ShowWindow(frame, SW_SHOW);
            UpdateWindow(frame);
            frame
        };
        Probe {
            frame,
            host,
            screenshot,
            framework: None,
            icons: Vec::new(),
            learning_was: None,
            failures: Vec::new(),
            notes: Vec::new(),
            counted: Vec::new(),
        }
    }

    fn run(host: Option<PathBuf>, screenshot: Option<PathBuf>, expect_medium: bool) -> i32 {
        let mut probe = new_probe(host, screenshot);
        let frame = probe.frame;
        let rich = probe.control("RICHEDIT50W", ES_MULTILINE, 0);
        // SAFETY: a message to our own control.
        unsafe {
            SendMessageW(rich, EM_SETEDITSTYLE, SES_USECTF as WPARAM, SES_USECTF);
        }
        let plain = probe.control("EDIT", 0, 1);
        pump(Duration::from_millis(200));

        let integrity = integrity_level();
        probe.check(
            "setup/integrity",
            !expect_medium || integrity == Some(0x2000),
            format!(
                "this process runs at integrity level {} (0x2000 medium, 0x3000 high)",
                integrity.map_or("unknown".into(), |level| format!("{level:#x}"))
            ),
        );
        let foreground = take_foreground(frame);
        probe.check(
            "setup/foreground",
            foreground,
            format!("the probe window is the foreground window: {foreground}"),
        );
        probe.focus(rich);
        match select_tsubame() {
            Ok(()) => probe.check(
                "setup/select",
                true,
                "tsubame is the active keyboard".into(),
            ),
            Err(reason) => probe.check("setup/select", false, reason),
        }
        probe.focus(plain);
        probe.focus(rich);
        let loaded = wait_for(Duration::from_secs(10), || counter("activations") > 0);
        probe.check(
            "setup/activated",
            loaded,
            format!(
                "the DLL is loaded into the probe and activated: {loaded} (activations: {})",
                counter("activations")
            ),
        );
        if !foreground || !loaded {
            return finish(probe);
        }

        // Nothing has started the host: the text service must, on its own.
        // In a job that keeps the programs it starts (the CI runner's may
        // be one), it does so only once a key is typed, and holds that key
        // until the host is there.
        let started = Instant::now();
        let keeps = children_stay_in_job();
        let first_key = keeps && !probe.wait_for_engine(Duration::from_secs(2));
        let mode_was = probe.mode();
        if first_key {
            probe.japanese();
            type_text("a");
        }
        let ready = probe.wait_for_engine(Duration::from_secs(90));
        probe.check(
            "setup/engine",
            ready,
            format!(
                "engine ready={ready} after {} ms; link `{}`, host starts by this process: {}; \
                 in a job that keeps what it starts: {keeps}, so started at the first key: \
                 {first_key}",
                started.elapsed().as_millis(),
                diagnostic("link").unwrap_or_default(),
                counter("host_starts")
            ),
        );
        if !ready {
            return finish(probe);
        }
        if first_key {
            let kept = wait_for(Duration::from_secs(5), || text_of(rich) == "\u{3042}");
            probe.check(
                "setup/first-key-kept",
                kept,
                format!(
                    "the key that started the host is in the composition: the control has {}",
                    code_points(&text_of(rich))
                ),
            );
            press(VK_ESCAPE);
            press(VK_ESCAPE);
            probe.clear(rich);
            // The mode as tsubame started in, for the check of it below.
            if mode_was == "direct" {
                probe.set_open(false);
                probe.mode_becomes("direct");
            }
        }
        match Framework::open() {
            Ok(framework) => probe.framework = Some(framework),
            Err(reason) => probe.check("setup/framework", false, reason),
        }
        // On a real machine the host is the user's own: what the probe
        // types must not be learned as if they had typed it.
        if let Some(status) = user_data().filter(|status| status.available) {
            let off = set_learning(false);
            probe.learning_was = Some(status.learning);
            probe.check(
                "setup/learning-off",
                off,
                format!(
                    "learning was {}; switched off while the probe types: {off}",
                    if status.learning { "on" } else { "off" }
                ),
            );
        }
        probe.confinement();
        probe.starting_mode();
        probe.indicator();
        let live_was = probe.live_default(rich, plain);

        probe.typing("richedit", rich);
        probe.candidates("richedit", rich);
        probe.themes("richedit", rich);
        probe.forms("richedit", rich);
        probe.mouse("richedit", rich);
        probe.screens("richedit", rich);
        probe.access("richedit", rich);
        probe.uiless("richedit", rich);
        probe.suggestions("richedit", rich);
        probe.deferred_list("richedit", rich, plain);
        probe.list_follows_layout("richedit", rich);
        probe.modes("richedit", rich);
        probe.mode_keys("richedit", rich);
        probe.input_modes("richedit", rich);
        probe.keys("richedit", rich);
        probe.editing("richedit", rich);
        probe.reconversion("richedit", rich);
        probe.reconversion_formatting(rich);
        probe.typing("edit", plain);
        probe.candidates("edit", plain);
        probe.suggestions("edit", plain);
        probe.deferred_list("edit", plain, rich);
        probe.modes("edit", plain);
        probe.keys("edit", plain);
        probe.editing("edit", plain);
        probe.reconversion("edit", plain);
        probe.busy_document("richedit", rich);
        probe.busy_document("edit", plain);
        probe.refusals(rich);
        probe.read_only(rich);
        probe.focus_changes(rich, plain);
        probe.focus_changes(plain, rich);
        probe.learning(rich);
        probe.user_dictionary(rich);
        probe.key_table(rich, plain);
        probe.kana_input(rich);
        probe.romaji_table(rich);
        probe.secrets();
        probe.live("richedit", rich, plain);
        // Before the tools, whose windows take the foreground: these two
        // require that it never moves while they run.
        probe.host_held("richedit", rich);
        probe.host_death("richedit", rich);
        probe.live_off_kept(rich);
        probe.private_mode(rich, expect_medium);
        if expect_medium {
            // In an elevated program the menu's item is greyed
            // (`tools/menu`).
            probe.presenting(rich);
        }
        probe.tools(rich, expect_medium);
        probe.updates("richedit", rich);
        if expect_medium {
            // Once is enough, and as an ordinary program.
            probe.browser();
        }
        probe.restore_live(live_was);
        finish(probe)
    }

    /// How many times `browser/edge` types its word before it gives up:
    /// enough for a browser that starts slowly.
    const EDGE_ATTEMPTS: u32 = 6;

    /// How long `browser/edge` waits before it types its word again.
    const EDGE_RETRY_AFTER: Duration = Duration::from_secs(3);

    /// What `timing` types: everyday words the system dictionary goes on
    /// from, so that most keys after the first kana show the list (the
    /// input history is off while the probe types, so it suggests nothing).
    const TIMING_WORDS: [&str; 12] = [
        "arigatou",
        "yoroshiku",
        "onegaishimasu",
        "konnichiha",
        "sumimasen",
        "ohayougozaimasu",
        "kakunin",
        "renraku",
        "shiryou",
        "mondai",
        "kentou",
        "taiou",
    ];

    /// One key of `timing`.
    struct Timed {
        /// The control's kind, and whether the key was part of a burst.
        kind: &'static str,
        burst: bool,
        /// Enter, which commits the word.
        enter: bool,
        consumed: bool,
        down: Duration,
        up: Duration,
        /// How long the thread was busy with messages after the key, until
        /// the next one: painting, and drawing the list.
        after: Duration,
        /// Whether the list was on screen when the key had been handled,
        /// and before the next key.
        listed_at_once: bool,
        listed: bool,
    }

    /// The value at `per_mille` of sorted microseconds (nearest rank).
    fn percentile(sorted: &[u64], per_mille: usize) -> u64 {
        if sorted.is_empty() {
            return 0;
        }
        let rank = (sorted.len() * per_mille).div_ceil(1000).max(1);
        sorted[rank - 1]
    }

    /// `timing`: how long a key takes, measured from outside the text
    /// service, for comparing two builds of the DLL on one machine.
    ///
    /// The probe types [`TIMING_WORDS`] into a rich edit and a plain edit
    /// control, `rounds` times each. In the rich edit control it hands
    /// every key to the framework as an application's message loop does
    /// ([`hand_key`]): the time of that call is what the application waits
    /// for before it can do anything else, whatever the DLL does inside
    /// it, and it is measured the same way for any build. The plain edit
    /// control takes its keys through IMM32, which does not take them that
    /// way; there each key goes through the input queue and the time is
    /// until its press and release have been handled, timers and painting
    /// left waiting ([`queue_keys`]). After each key it handles messages for
    /// `pause` (a fast typist's pace) and measures how long it was busy
    /// with them ([`pump_busy`]), which is where work moved out of the key
    /// shows up. Each word ends with Enter, which commits what was typed.
    /// Then each word is typed again as a burst, with no message between
    /// its keys.
    ///
    /// Every key is printed as a `timing: key` line (tab-separated) for
    /// `scripts/key-timing.py`, followed by a short summary and the DLL's
    /// own diagnostics. The first word in each control and round is typed
    /// once before, unrecorded, so that nothing is measured cold. Learning
    /// is switched off as in `run`, so that no round's history differs from
    /// another's. With `live`, live conversion is switched on or off for
    /// the run (and put back after), so that one build can be timed both
    /// ways; without it, the run types as the user's setting says.
    ///
    /// The engine host is there before the first key: the one that is
    /// running, or one started here. In a job that keeps the programs it
    /// starts (the CI runner's is one) the text service would start it at a
    /// key only, and an earlier step may have left none.
    fn timing(
        host: Option<PathBuf>,
        label: &str,
        rounds: u32,
        pause: Duration,
        live: Option<bool>,
    ) -> i32 {
        let hosted = running_host(host.as_deref()).is_some();
        let mut probe = new_probe(host, None);
        if !hosted {
            probe.check(
                "timing/setup",
                false,
                "no engine host is running, and none could be started".into(),
            );
            return finish(probe);
        }
        let frame = probe.frame;
        let rich = probe.control("RICHEDIT50W", ES_MULTILINE, 0);
        // SAFETY: a message to our own control.
        unsafe {
            SendMessageW(rich, EM_SETEDITSTYLE, SES_USECTF as WPARAM, SES_USECTF);
        }
        let plain = probe.control("EDIT", 0, 1);
        pump(Duration::from_millis(200));
        let foreground = take_foreground(frame);
        probe.focus(rich);
        let selected = select_tsubame();
        probe.focus(plain);
        probe.focus(rich);
        let loaded = wait_for(Duration::from_secs(10), || counter("activations") > 0);
        let ready = loaded && probe.wait_for_engine(Duration::from_secs(90));
        if !foreground || selected.is_err() || !ready {
            probe.check(
                "timing/setup",
                false,
                format!(
                    "foreground: {foreground}; tsubame selected: {selected:?}; loaded: \
                     {loaded}; engine ready: {ready}"
                ),
            );
            return finish(probe);
        }
        match Framework::open() {
            Ok(framework) => probe.framework = Some(framework),
            Err(reason) => {
                probe.check("timing/setup", false, reason);
                return finish(probe);
            }
        }
        if let Some(status) = user_data().filter(|status| status.available) {
            let off = set_learning(false);
            probe.learning_was = Some(status.learning);
            probe.check(
                "timing/learning-off",
                off,
                format!("learning switched off while the probe types: {off}"),
            );
        }
        let Some(direct) = Hand::for_kind("richedit", probe.keystrokes()) else {
            probe.check(
                "timing/setup",
                false,
                "the framework's keystroke manager is not available".into(),
            );
            return finish(probe);
        };
        let suggestions = suggestion_settings().map(|settings| settings.show);
        let live_was = live.map(|on| probe.switch_live_for_timing(on, rich, plain));
        let live = live_switch().map(|(value, _)| value);
        println!(
            "timing: setup label={label} rounds={rounds} pause_ms={} suggestions={suggestions:?} \
             live={live:?} arch={}",
            pause.as_millis(),
            std::env::consts::ARCH
        );

        let mut keys_timed = Vec::new();
        let us = |took: Duration| took.as_micros() as u64;
        for round in 0..rounds {
            for (kind, control, hand) in
                [("richedit", rich, &direct), ("edit", plain, &Hand::Queued)]
            {
                probe.focus(control);
                probe.japanese();
                probe.clear(control);
                // Unrecorded: the first composition in a control pays for
                // what is done once.
                for c in TIMING_WORDS[0].chars() {
                    hand.key(c.to_ascii_uppercase() as u16);
                    pump(pause);
                }
                hand.key(VK_RETURN);
                pump(pause);
                for burst in [false, true] {
                    for (index, word) in TIMING_WORDS.iter().enumerate() {
                        if index % 4 == 0 {
                            // SAFETY: an empty NUL-terminated string to our
                            // own control; nothing is being composed.
                            unsafe {
                                SetWindowTextW(control, wide("").as_ptr());
                            }
                            pump(pause);
                        }
                        let vks = word
                            .chars()
                            .map(|c| c.to_ascii_uppercase() as u16)
                            .chain([VK_RETURN]);
                        let count = word.len() + 1;
                        for (n, vk) in vks.enumerate() {
                            let enter = n + 1 == count;
                            let (consumed, down, up) = hand.key(vk);
                            let listed_at_once = list_visible();
                            // In a burst the letters follow each other at
                            // once; Enter comes after a pause.
                            let after = if burst && n + 2 < count {
                                Duration::ZERO
                            } else {
                                pump_busy(pause)
                            };
                            let listed = list_visible();
                            println!(
                                "timing: key\t{label}\t{kind}\t{}\t{round}\t{index}\t{n}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                                if burst { "burst" } else { "paced" },
                                if enter { "enter" } else { "letter" },
                                u8::from(consumed),
                                us(down),
                                us(up),
                                us(after),
                                u8::from(listed_at_once),
                                u8::from(listed)
                            );
                            keys_timed.push(Timed {
                                kind,
                                burst,
                                enter,
                                consumed,
                                down,
                                up,
                                after,
                                listed_at_once,
                                listed,
                            });
                        }
                    }
                }
            }
        }
        probe.clear(rich);
        probe.clear(plain);

        // A summary of this run; the comparison is made by the script from
        // the lines above.
        for kind in ["richedit", "edit"] {
            for (what, burst, listed) in [
                ("paced, list on screen after the key", false, true),
                ("paced, no list", false, false),
            ] {
                let picked: Vec<&Timed> = keys_timed
                    .iter()
                    .filter(|key| {
                        key.kind == kind && key.burst == burst && !key.enter && key.listed == listed
                    })
                    .collect();
                let mut down: Vec<u64> = picked.iter().map(|key| us(key.down)).collect();
                let mut after: Vec<u64> = picked.iter().map(|key| us(key.after)).collect();
                let mut up: Vec<u64> = picked.iter().map(|key| us(key.up)).collect();
                down.sort_unstable();
                after.sort_unstable();
                up.sort_unstable();
                let at_once = picked.iter().filter(|key| key.listed_at_once).count();
                println!(
                    "timing: summary {label} {kind}, {what}: {} keys; key down p50 {} us, p95 {} \
                     us; key up p50 {} us; busy after the key p50 {} us, p95 {} us; list on \
                     screen as soon as the key was handled: {at_once}",
                    picked.len(),
                    percentile(&down, 500),
                    percentile(&down, 950),
                    percentile(&up, 500),
                    percentile(&after, 500),
                    percentile(&after, 950)
                );
            }
        }
        let letters = keys_timed.iter().filter(|key| !key.enter).count();
        let consumed = keys_timed
            .iter()
            .filter(|key| !key.enter && key.consumed)
            .count();
        let listed = keys_timed
            .iter()
            .filter(|key| !key.enter && !key.burst && key.listed)
            .count();
        probe.check(
            "timing/keys",
            letters > 0 && consumed * 100 >= letters * 99 && listed > 0,
            format!(
                "{consumed} of {letters} letters consumed by the text service; {listed} paced \
                 letters left the list on screen"
            ),
        );
        if let Some(was) = live_was {
            probe.restore_live(was);
        }
        finish(probe)
    }

    /// What `marks` types, in order until the model is unsure of one:
    /// 「とてもきれいな字ですね」 and three like it, over which the model
    /// hesitates between きれい and 綺麗: by a margin of 0.6 or more, which
    /// is marked, and below 1.0, which would change the text. Several,
    /// because another processor may give slightly different margins.
    const MARKS_TEXTS: &[&str] = &[
        "totemokireinajidesune",
        "totemokireinatedesune",
        "totemokireinakeshikidesune",
        "totemokireinaumidesune",
    ];

    /// Whether the neural lane of the host of this process's kind is
    /// ready. Asking is what makes the host look for the model.
    fn neural_ready() -> bool {
        Client::connect(&Endpoint::new(), ClientOptions::default())
            .ok()
            .and_then(|client| client.neural_status().ok())
            .is_some_and(|status| status.state == NeuralState::Ready)
    }

    /// Writes a picture of `window` (and of the candidate window, if it is
    /// open) next to the probe's `--screenshot` file, named after it with
    /// `name` added.
    fn marks_picture(probe: &Probe, window: HWND, name: &str) {
        let Some(path) = probe.screenshot.clone() else {
            return;
        };
        let path = path.with_file_name(format!(
            "{}-{name}.bmp",
            path.file_stem().and_then(|s| s.to_str()).unwrap_or("marks")
        ));
        let list = list_visible().then(list_rect);
        match screenshot(window, list, &path) {
            Ok(()) => println!("probe: screenshot written to {}", path.display()),
            Err(error) => println!("probe: no screenshot: {error}"),
        }
    }

    /// Types `text` into the window of another program that has
    /// the keyboard, waits for the model, and photographs it; then Ctrl+.
    /// and another picture. Nothing can be read of that program's text
    /// service from here: the pictures are the result.
    fn marks_elsewhere(probe: &mut Probe, name: &str, window: HWND, text: &str) {
        // Below the probe's own window, which stays on top of everything:
        // where Edge is started, and where Notepad is put.
        // SAFETY: moves a top-level window of this desktop; a window that
        // has gone makes the call fail, nothing more.
        unsafe {
            SetWindowPos(window, null_mut(), 40, 440, 640, 280, SWP_NOZORDER);
        }
        let foreground = take_foreground(window);
        pump(Duration::from_millis(800));
        // Japanese input on in that program; then a key and Escape, so that
        // a program that hands its text box to the text service late has
        // done so before the sentence.
        press(VK_KANJI);
        type_text("a");
        pump(Duration::from_millis(500));
        press(VK_ESCAPE);
        pump(Duration::from_millis(300));
        type_text(text);
        // The model's answer, and the display it changes.
        pump(Duration::from_secs(8));
        marks_picture(probe, window, name);
        let line = model_line_pixels(window);
        chord(VK_CONTROL, VK_OEM_PERIOD);
        pump(Duration::from_secs(1));
        let listed = list_visible();
        marks_picture(probe, window, &format!("{name}-jump"));
        press(VK_ESCAPE);
        press(VK_ESCAPE);
        press(VK_ESCAPE);
        pump(Duration::from_millis(500));
        let without = model_line_pixels(window);
        probe.note(
            &format!("marks/{name}"),
            format!(
                "in the foreground: {foreground}; after Ctrl+. a candidate list is on \
                 screen: {listed}; {}; see the pictures",
                line_drawn(line, without)
            ),
        );
    }

    /// What `model_line_pixels` found with the composition on screen
    /// (`with`) and after it (`without`), and whether that says the program
    /// drew the colour of the line under what the model changed (crLine).
    fn line_drawn(with: usize, without: usize) -> String {
        let drawn = with >= without + 8;
        format!(
            "pixels in lines of the colour of the model's underline: {with} with the \
             composition, {without} after it; the program draws that colour: {drawn}"
        )
    }

    /// Types `text` into `control`, waits until a phrase the model changed
    /// is drawn with its line, converts (Space) and opens the list of one
    /// phrase after another (Space, then Right and Space) until the list
    /// has the model's candidate in it, with its star. Whether it got
    /// there; the list is left open.
    fn open_model_list(probe: &mut Probe, control: HWND, other: HWND, text: &str) -> bool {
        probe.focus(other);
        probe.focus(control);
        probe.japanese();
        probe.clear(control);
        let changed = counter("model_drawn");
        type_text(text);
        if !wait_for(Duration::from_secs(20), || counter("model_drawn") > changed) {
            return false;
        }
        pump(Duration::from_millis(300));
        let listed = counter("model_listed");
        press(VK_SPACE);
        for _ in 0..6 {
            press(VK_SPACE);
            if wait_for(Duration::from_secs(2), || {
                counter("model_listed") > listed && list_visible()
            }) {
                pump(Duration::from_millis(300));
                return true;
            }
            press(VK_RIGHT);
        }
        false
    }

    /// Whether `star_on_screen` found the star drawn: its square holds a
    /// few pixels unlike its entry, and the same square of the entry
    /// beside it far fewer.
    fn star_drawn(star: Option<(usize, usize, usize)>) -> bool {
        star.is_some_and(|(_, at, beside)| at >= 8 && beside * 2 < at)
    }

    /// The language model's candidate in the list, with its star, in the
    /// rich edit control: in the theme the runner has, in the other of
    /// light and dark (switched while the list is open, as the Settings
    /// app switches it) and in high contrast (switched as Windows does,
    /// with the list typed again if that ended the composition). Each is
    /// photographed; everything is put back.
    fn model_lists(probe: &mut Probe, control: HWND, other: HWND, text: &str) {
        let found = open_model_list(probe, control, other, text);
        let star = star_on_screen();
        probe.check(
            "marks/model-listed",
            found && star_drawn(star),
            format!(
                "the list of a phrase the model changed is open: {found}; the star (entry, \
                 pixels unlike the entry in its square, in the same square of the entry \
                 beside it): {star:?}"
            ),
        );
        let theme = diagnostic("theme").unwrap_or_default();
        marks_picture(probe, probe.frame, &format!("model-list-{theme}"));
        let leave = |probe: &mut Probe| {
            press(VK_ESCAPE);
            press(VK_ESCAPE);
            press(VK_ESCAPE);
            probe.clear(control);
        };
        if !found {
            return leave(probe);
        }
        if theme == "high-contrast" {
            probe.note(
                "marks/model-themes",
                "high contrast is on already; not switched".into(),
            );
            return leave(probe);
        }

        // The other of light and dark, while the list is open.
        let was = apps_theme();
        let (value, switched_to) = if theme == "dark" {
            (Some(1), "light")
        } else {
            (Some(0), "dark")
        };
        let set = set_apps_theme(value);
        let shown = set
            && wait_for(Duration::from_secs(5), || {
                window_look().is_some_and(|look| look.matches(switched_to))
            });
        pump(Duration::from_millis(300));
        let star = star_on_screen();
        probe.check(
            &format!("marks/model-listed-{switched_to}"),
            shown && star_drawn(star),
            format!(
                "switched: {set}; the window shows {}; the star: {star:?}",
                describe_look()
            ),
        );
        marks_picture(probe, probe.frame, &format!("model-list-{switched_to}"));
        let back = set_apps_theme(was);
        wait_for(Duration::from_secs(5), || {
            window_look().is_some_and(|look| look.matches(&theme))
        });

        // High contrast. Windows runs its accessibility helper for that,
        // which loads the text service (see `themes`).
        let on = set_high_contrast(true);
        wait_for(Duration::from_secs(15), || {
            window_look().is_some_and(|look| look.matches("high-contrast")) || !list_visible()
        });
        let mut how = "the list stayed open";
        if !list_visible() {
            how = "the switch ended the composition: typed again";
            let _ = take_foreground(probe.frame);
            if open_model_list(probe, control, other, text) {
                wait_for(Duration::from_secs(5), || {
                    window_look().is_some_and(|look| look.matches("high-contrast"))
                });
            }
        }
        pump(Duration::from_millis(300));
        let star = star_on_screen();
        let line = model_line_pixels(control);
        probe.check(
            "marks/model-listed-high-contrast",
            on && list_visible() && star_drawn(star),
            format!(
                "switched on: {on}; {how}; the window shows {}; the star: {star:?}; pixels in \
                 lines of the colour of the model's underline (none in high contrast): {line}",
                describe_look()
            ),
        );
        marks_picture(probe, probe.frame, "model-list-high-contrast");
        leave(probe);
        let off = set_high_contrast(false);
        probe.check(
            "cleanup/marks-theme",
            off && back,
            format!("high contrast off: {off}; AppsUseLightTheme back to {was:?}: {back}"),
        );
    }

    /// The reading `older` types: a word with candidates and suggestions.
    const OLDER_TEXT: &str = "nihongo";

    /// Opens the first list for what `older` typed: the suggestions if they
    /// come, else the candidates (Space until the list is up). Which, or
    /// `None` if no list came.
    fn open_first_list() -> Option<&'static str> {
        if wait_for(Duration::from_secs(3), list_visible) {
            return Some("suggestions");
        }
        for _ in 0..3 {
            press(VK_SPACE);
            if wait_for(Duration::from_secs(2), list_visible) {
                return Some("candidates");
            }
        }
        None
    }

    /// The help text of the candidate window as UI Automation reads it.
    fn list_help_text() -> Result<String, String> {
        let window = candidate_window() as usize;
        uia::pumping(&|| pump(Duration::from_millis(5)), move |automation| {
            uia::help_text(automation, window as HWND)
        })
    }

    /// See the module's documentation.
    fn older(host: Option<PathBuf>, screenshot: PathBuf, high_contrast: bool) -> i32 {
        let mut probe = new_probe(host, Some(screenshot));
        let frame = probe.frame;
        let rich = probe.control("RICHEDIT50W", ES_MULTILINE, 0);
        // SAFETY: a message to our own control.
        unsafe {
            SendMessageW(rich, EM_SETEDITSTYLE, SES_USECTF as WPARAM, SES_USECTF);
        }
        let plain = probe.control("EDIT", 0, 1);
        pump(Duration::from_millis(200));
        // Before the text service is loaded, so that the first list is
        // drawn in it.
        let contrast = high_contrast && set_high_contrast(true);
        if high_contrast {
            probe.check(
                "older/high-contrast-on",
                contrast,
                format!("high contrast switched on: {contrast}"),
            );
            // Windows starts its accessibility helper for the switch, which
            // can take the foreground for a moment (see `model_lists`).
            pump(Duration::from_secs(3));
        }
        let foreground = take_foreground(frame);
        probe.focus(rich);
        let selected = select_tsubame();
        probe.focus(plain);
        probe.focus(rich);
        let loaded = wait_for(Duration::from_secs(10), || counter("activations") > 0);
        let ready = loaded && probe.wait_for_engine(Duration::from_secs(90));
        let framework = Framework::open();
        if !foreground || selected.is_err() || !ready || framework.is_err() {
            probe.check(
                "older/setup",
                false,
                format!(
                    "foreground: {foreground}; tsubame selected: {selected:?}; loaded: \
                     {loaded}; engine ready: {ready}; framework: {:?}",
                    framework.as_ref().err()
                ),
            );
            return older_finish(probe, contrast);
        }
        probe.framework = framework.ok();
        if let Some(status) = user_data().filter(|status| status.available) {
            let off = set_learning(false);
            probe.learning_was = Some(status.learning);
            probe.check(
                "older/learning-off",
                off,
                format!("learning switched off while the probe types: {off}"),
            );
        }

        // This text service says it is older than the host.
        let own = diagnostic("version").unwrap_or_default();
        let host_version = Client::connect(&Endpoint::new(), ClientOptions::default())
            .and_then(|client| client.status())
            .map(|status| status.host_version)
            .unwrap_or_default();
        let state = diagnostic("note").unwrap_or_default();
        let older = is_later(&host_version, &own);
        probe.check(
            "older/versions",
            older && state == "unseen",
            format!(
                "the text service in this process is {own}, the host {host_version}: the \
                 host is later: {older}; the note: {state}"
            ),
        );
        if !older {
            return older_finish(probe, contrast);
        }

        let step = || pump(Duration::from_millis(5));
        let mut notices = match uia::Watcher::notices(&step) {
            Ok(notices) => Some(notices),
            Err(why) => {
                probe.check(
                    "older/narrator",
                    false,
                    format!("UI Automation's notifications could not be watched: {why}"),
                );
                None
            }
        };
        let note = Note::Older.text();
        let shown = counter("notes_shown");
        let announced = counter("notes_announced");
        // Typed again, once, if no list came and the note was not shown:
        // something else may have had the foreground (high contrast's
        // helper, above).
        let mut first = None;
        let mut typed = Vec::new();
        for attempt in 0..2 {
            if attempt > 0 {
                let _ = take_foreground(frame);
                pump(Duration::from_millis(500));
            }
            probe.focus(plain);
            probe.focus(rich);
            probe.japanese();
            probe.clear(rich);
            type_text(OLDER_TEXT);
            first = open_first_list();
            typed.push(format!(
                "{} ({})",
                code_points(&text_of(rich)),
                first.unwrap_or("no list")
            ));
            if first.is_some() || counter("notes_shown") > shown {
                break;
            }
        }
        let noted = wait_for(Duration::from_secs(3), || counter("notes_shown") > shown);
        pump(Duration::from_millis(300));
        let state = diagnostic("note").unwrap_or_default();
        probe.check(
            "older/note",
            first.is_some() && noted && counter("notes_shown") == shown + 1 && state == "shown",
            format!(
                "the first list ({}) has the note: {noted} (shown {} time(s)); the note: \
                 {state}; typed: {}",
                first.unwrap_or("none came"),
                counter("notes_shown") - shown,
                typed.join(", then ")
            ),
        );
        let help = list_help_text();
        let heard = notices.as_ref().is_some_and(|notices| {
            wait_for(Duration::from_secs(5), || {
                notices.seen().iter().any(|notice| notice.text == note)
            })
        });
        let seen = notices.as_ref().map(uia::Watcher::seen).unwrap_or_default();
        let told = counter("notes_announced") - announced;
        probe.check(
            "older/narrator",
            help.as_deref() == Ok(note.as_str()) && heard && told == 1,
            format!(
                "the list's help text: {}; a screen reader was told it: {heard} ({told} \
                 time(s) by the text service; notifications heard: {})",
                match &help {
                    Ok(text) if *text == note => "the note".to_string(),
                    Ok(text) => code_points(text),
                    Err(why) => why.clone(),
                },
                seen.iter()
                    .map(|notice| format!("{} [{}]", code_points(&notice.text), notice.activity))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        );
        let theme = diagnostic("theme").unwrap_or_default();
        if high_contrast {
            let look = window_look().is_some_and(|look| look.fills_as("high-contrast"));
            probe.check(
                "older/high-contrast",
                look,
                format!("the window shows {}", describe_look()),
            );
        }
        marks_picture(&probe, frame, &theme);

        // The other of light and dark, while the list is open: the note
        // stays.
        if !high_contrast && first.is_some() {
            let was = apps_theme();
            let (value, switched_to) = if theme == "dark" {
                (Some(1), "light")
            } else {
                (Some(0), "dark")
            };
            let set = set_apps_theme(value);
            let looks = set
                && wait_for(Duration::from_secs(5), || {
                    window_look().is_some_and(|look| look.fills_as(switched_to))
                });
            pump(Duration::from_millis(300));
            let state = diagnostic("note").unwrap_or_default();
            probe.check(
                &format!("older/note-{switched_to}"),
                looks && list_visible() && state == "shown",
                format!(
                    "switched: {set}; the window shows {}; the list is up: {}; the note: {state}",
                    describe_look(),
                    list_visible()
                ),
            );
            marks_picture(&probe, frame, switched_to);
            let back = set_apps_theme(was);
            wait_for(Duration::from_secs(5), || {
                window_look().is_some_and(|look| look.fills_as(&theme))
            });
            probe.check(
                "cleanup/older-theme",
                back,
                format!("AppsUseLightTheme back to {was:?}: {back}"),
            );
        }

        // Closed, the note is gone for this process: the next list has none.
        probe.clear(rich);
        let closed = wait_for(Duration::from_secs(3), || !list_visible());
        let state = diagnostic("note").unwrap_or_default();
        probe.check(
            "older/closed",
            closed && state == "done",
            format!("the list closed: {closed}; the note: {state}"),
        );
        let announced = counter("notes_announced");
        probe.focus(plain);
        probe.focus(rich);
        type_text(OLDER_TEXT);
        let next = open_first_list();
        pump(Duration::from_millis(300));
        let help = list_help_text();
        probe.check(
            "older/once",
            next.is_some()
                && counter("notes_shown") == shown + 1
                && counter("notes_announced") == announced
                && help.as_deref() == Ok(""),
            format!(
                "the next list ({}) has no note: shown {} time(s) in all, told {} more \
                 time(s); its help text: {help:?}",
                next.unwrap_or("none came"),
                counter("notes_shown") - shown,
                counter("notes_announced") - announced
            ),
        );
        if !high_contrast {
            marks_picture(&probe, frame, "after");
        }
        probe.clear(rich);
        if let Some(mut notices) = notices.take()
            && let Err(why) = notices.finish(&step)
        {
            probe.note("older/narrator-end", why);
        }
        older_finish(probe, contrast)
    }

    /// High contrast off again if `older` switched it on, then `finish`.
    fn older_finish(mut probe: Probe, contrast: bool) -> i32 {
        if contrast {
            let off = set_high_contrast(false);
            probe.check(
                "cleanup/older-high-contrast",
                off,
                format!("high contrast off: {off}"),
            );
        }
        finish(probe)
    }

    /// See the module's documentation.
    fn marks(host: Option<PathBuf>, screenshot: PathBuf) -> i32 {
        let mut probe = new_probe(host, Some(screenshot));
        let frame = probe.frame;
        let rich = probe.control("RICHEDIT50W", ES_MULTILINE, 0);
        // SAFETY: a message to our own control.
        unsafe {
            SendMessageW(rich, EM_SETEDITSTYLE, SES_USECTF as WPARAM, SES_USECTF);
        }
        let plain = probe.control("EDIT", 0, 1);
        pump(Duration::from_millis(200));
        let foreground = take_foreground(frame);
        probe.focus(rich);
        let selected = select_tsubame();
        probe.focus(plain);
        probe.focus(rich);
        let loaded = wait_for(Duration::from_secs(10), || counter("activations") > 0);
        let ready = loaded && probe.wait_for_engine(Duration::from_secs(90));
        if !foreground || selected.is_err() || !ready {
            probe.check(
                "marks/setup",
                false,
                format!(
                    "foreground: {foreground}; tsubame selected: {selected:?}; loaded: \
                     {loaded}; engine ready: {ready}"
                ),
            );
            return finish(probe);
        }
        match Framework::open() {
            Ok(framework) => probe.framework = Some(framework),
            Err(reason) => {
                probe.check("marks/setup", false, reason);
                return finish(probe);
            }
        }
        let Some(status) = user_data().filter(|status| status.available) else {
            probe.check(
                "marks/setup",
                false,
                "this host keeps nothing for the user, settings included".into(),
            );
            return finish(probe);
        };
        let off = set_learning(false);
        probe.learning_was = Some(status.learning);
        probe.check(
            "marks/learning-off",
            off,
            format!("learning switched off while the probe types: {off}"),
        );
        let lane = wait_for(Duration::from_secs(120), neural_ready);
        probe.check(
            "marks/model",
            lane,
            format!("the neural lane is ready: {lane}"),
        );
        let (Some(live_was), Some(unsure_was)) = (live_settings(), user_setting(LIVE_UNSURE))
        else {
            probe.check(
                "marks/settings",
                false,
                "the host did not say what its live conversion settings are".into(),
            );
            return finish(probe);
        };
        if !lane {
            return finish(probe);
        }
        // Live conversion that waits for the model before it converts, and
        // the marks at their default (on).
        let on = set_live(&vec![
            (LIVE, Some("on".to_string())),
            (LIVE_PRESET, None),
            (
                LIVE_POLICY,
                Some("steady,burst=off,adapt=off,patience=5000".to_string()),
            ),
            (LIVE_ENTER, Some(EnterMode::Shown.name().to_string())),
        ]) && set_live(&vec![(LIVE_UNSURE, None)]);
        probe.check(
            "marks/settings",
            on,
            format!("live conversion on, waiting for the model: {on}"),
        );

        // The first sentence the model is unsure of is the one typed
        // everywhere else.
        let mut chosen = None;
        for (kind, control, other) in [("richedit", rich, plain), ("edit", plain, rich)] {
            let texts: Vec<&str> = match chosen {
                Some(text) => vec![text],
                None => MARKS_TEXTS.to_vec(),
            };
            let mut marked = false;
            let mut changed = false;
            let mut seen = Vec::new();
            for text in texts {
                probe.focus(other);
                probe.focus(control);
                probe.japanese();
                probe.clear(control);
                let drawn = counter("unsure_drawn");
                let drawn_changed = counter("model_drawn");
                type_text(text);
                marked = wait_for(Duration::from_secs(20), || counter("unsure_drawn") > drawn);
                // What the model changed is marked in the same display as
                // the doubt, or before.
                changed = wait_for(Duration::from_secs(3), || {
                    counter("model_drawn") > drawn_changed
                });
                pump(Duration::from_millis(300));
                seen.push(format!(
                    "{text}: {} (drawn with the mark {} times, with the line under what the \
                     model changed {} times)",
                    code_points(&text_of(control)),
                    counter("unsure_drawn") - drawn,
                    counter("model_drawn") - drawn_changed
                ));
                if marked {
                    chosen = Some(text);
                    break;
                }
                press(VK_ESCAPE);
                probe.clear(control);
            }
            probe.check(
                &format!("marks/{kind}-marked"),
                marked,
                format!("the composition showed {}", seen.join("; ")),
            );
            probe.check(
                &format!("marks/{kind}-changed"),
                changed,
                format!("a phrase the model changed was drawn with its line: {changed}"),
            );
            marks_picture(&probe, frame, kind);
            let line = model_line_pixels(control);
            let jumps = counter("unsure_jumps");
            chord(VK_CONTROL, VK_OEM_PERIOD);
            let jumped = wait_for(Duration::from_secs(3), || {
                counter("unsure_jumps") > jumps && list_visible()
            });
            probe.check(
                &format!("marks/{kind}-jump"),
                !marked || jumped,
                format!("Ctrl+. opened the candidates of the marked phrase: {jumped}"),
            );
            marks_picture(&probe, frame, &format!("{kind}-jump"));
            probe.clear(control);
            pump(Duration::from_millis(300));
            let without = model_line_pixels(control);
            probe.note(&format!("marks/{kind}-line"), line_drawn(line, without));
        }

        // The model's candidate in the list, with its star, in each theme.
        if let Some(text) = chosen {
            model_lists(&mut probe, rich, plain, text);
        }

        // Other programs: the session's input method is tsubame while they
        // type.
        if let Err(error) = select_tsubame_for(TF_IPPMF_FORSESSION) {
            probe.note(
                "marks/elsewhere",
                format!("tsubame could not be selected for the session: {error}"),
            );
        } else {
            match (edge(), scratch_dir("tsubame-probe-marks")) {
                (Some(edge), Ok(profile)) => {
                    let page = "data:text/html,<title>ready</title><textarea autofocus \
                                style=font-size:24px;width:90%;height:80%></textarea>";
                    let started = std::process::Command::new(&edge)
                        .arg(format!("--user-data-dir={}", profile.display()))
                        .args([
                            "--no-first-run",
                            "--no-default-browser-check",
                            "--disable-sync",
                            "--disable-extensions",
                            "--disable-background-networking",
                            "--disable-component-update",
                            "--window-position=40,440",
                            "--window-size=640,280",
                        ])
                        .arg(format!("--app={page}"))
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                    if let Ok(mut child) = started {
                        let mut window = None;
                        wait_for(Duration::from_secs(30), || {
                            window = find_window("Chrome_WidgetWin_1", "ready");
                            window.is_some()
                        });
                        match window {
                            Some(window) => marks_elsewhere(
                                &mut probe,
                                "edge",
                                window,
                                chosen.unwrap_or(MARKS_TEXTS[0]),
                            ),
                            None => probe
                                .note("marks/edge", "its window did not appear within 30 s".into()),
                        }
                        succeeds(
                            "taskkill",
                            std::process::Command::new("taskkill").args([
                                "/F",
                                "/T",
                                "/PID",
                                &child.id().to_string(),
                            ]),
                        );
                        let _ = child.wait();
                    } else {
                        probe.note("marks/edge", "Microsoft Edge could not be started".into());
                    }
                    let _ = std::fs::remove_dir_all(&profile);
                }
                _ => probe.note("marks/edge", "Microsoft Edge is not installed here".into()),
            }
            match std::process::Command::new("notepad.exe").spawn() {
                Ok(mut child) => {
                    let mut window = None;
                    wait_for(Duration::from_secs(20), || {
                        window = find_window("Notepad", "");
                        window.is_some()
                    });
                    match window {
                        Some(window) => marks_elsewhere(
                            &mut probe,
                            "notepad",
                            window,
                            chosen.unwrap_or(MARKS_TEXTS[0]),
                        ),
                        None => probe.note(
                            "marks/notepad",
                            "its window did not appear within 20 s".into(),
                        ),
                    }
                    succeeds(
                        "taskkill",
                        std::process::Command::new("taskkill").args([
                            "/F",
                            "/T",
                            "/PID",
                            &child.id().to_string(),
                        ]),
                    );
                    let _ = child.wait();
                }
                Err(error) => probe.note("marks/notepad", format!("not started: {error}")),
            }
            if let Err(error) = select_tsubame() {
                probe.note(
                    "marks/elsewhere",
                    format!("tsubame could not be selected for this process again: {error}"),
                );
            }
        }

        probe.restore_live(Some(live_was));
        let unsure_back = set_live(&vec![(LIVE_UNSURE, unsure_was.1.then_some(unsure_was.0))]);
        probe.check(
            "cleanup/marks",
            unsure_back,
            format!("live.unsure is as it was: {unsure_back}"),
        );
        finish(probe)
    }

    fn finish(mut probe: Probe) -> i32 {
        if let Some(on) = probe.learning_was {
            // The host may be starting: one of the tests replaces it.
            let restored = wait_for(Duration::from_secs(20), || set_learning(on));
            probe.check(
                "cleanup/learning",
                restored,
                format!(
                    "learning is {} again, as it was: {restored}",
                    if on { "on" } else { "off" }
                ),
            );
        }
        let (took, program) = SLOWEST.with(Cell::get);
        probe.note(
            "probe/slowest-program",
            format!(
                "the program the probe waited longest for: `{program}`, {} ms",
                took.as_millis()
            ),
        );
        let report = diagnostics();
        if let Some(report) = &report {
            println!("probe: diagnostics of the text service in this process:");
            for line in report.lines() {
                println!("    {line}");
            }
        } else {
            println!("probe: the tsubame DLL is not loaded in this process");
        }
        for (name, bad) in [
            ("count.panics", "a panic was caught in the DLL"),
            ("count.wrong_thread", "a call arrived on the wrong thread"),
        ] {
            if let Some(value) = diagnostic(name)
                && value != "0"
            {
                probe.check(&format!("health/{name}"), false, format!("{bad}: {value}"));
            }
        }
        // SAFETY: the window and the icons are ours.
        unsafe {
            for icon in probe.icons.drain(..) {
                DestroyIcon(icon);
            }
            DestroyWindow(probe.frame);
        }
        probe.framework = None;
        pump(Duration::from_millis(100));
        if probe.failures.is_empty() {
            println!("probe: all checks passed");
            0
        } else {
            println!(
                "probe: {} check(s) FAILED: {}",
                probe.failures.len(),
                probe.failures.join(", ")
            );
            1
        }
    }

    /// Loads a DLL and checks that it exports what Windows will look for,
    /// under exactly these names.
    fn exports(path: &str) -> i32 {
        // SAFETY: the names are NUL-terminated.
        unsafe {
            let module = LoadLibraryW(wide(path).as_ptr());
            if module.is_null() {
                println!("probe: FAILED  could not load {path}");
                return 1;
            }
            let mut missing = 0;
            for name in [
                c"DllGetClassObject",
                c"DllCanUnloadNow",
                c"DllRegisterServer",
                c"DllUnregisterServer",
                c"TsubameDiagnostics",
            ] {
                let found = GetProcAddress(module, name.as_ptr().cast()).is_some();
                println!(
                    "probe: {}  export {}",
                    if found { "ok     " } else { "FAILED " },
                    name.to_string_lossy()
                );
                missing += i32::from(!found);
            }
            // The class factory must hand out a text service whose two
            // interfaces can be reached from each other.
            let mut code = missing;
            if let Some(function) = GetProcAddress(module, c"DllGetClassObject".as_ptr().cast()) {
                type GetClassObject = unsafe extern "system" fn(
                    *const GUID,
                    *const GUID,
                    *mut *mut c_void,
                ) -> HRESULT;
                let function: GetClassObject = core::mem::transmute(function);
                let mut raw = null_mut();
                let hr = function(
                    &CLSID_TSUBAME,
                    &tsubame_tsf::com::IClassFactory::IID,
                    &mut raw,
                );
                let created = tsubame_tsf::com::IClassFactory::from_raw(raw).and_then(|factory| {
                    let mut raw = null_mut();
                    let hr = factory.CreateInstance(
                        null_mut(),
                        &tsubame_tsf::com::ITfTextInputProcessorEx::IID,
                        &mut raw,
                    );
                    if hr < 0 {
                        return None;
                    }
                    tsubame_tsf::com::ITfTextInputProcessorEx::from_raw(raw)
                });
                let round_trip = created.as_ref().is_some_and(|service| {
                    service
                        .cast::<tsubame_tsf::com::ITfDisplayAttributeProvider>()
                        .and_then(|provider| {
                            provider.cast::<tsubame_tsf::com::ITfTextInputProcessorEx>()
                        })
                        .is_ok_and(|again| again.as_raw() == service.as_raw())
                });
                println!(
                    "probe: {}  class factory ({}), text service created: {}, interfaces \
                     reachable from each other: {round_trip}",
                    if round_trip { "ok     " } else { "FAILED " },
                    hex(hr),
                    created.is_some()
                );
                code += i32::from(!round_trip);
            }
            i32::from(code != 0)
        }
    }

    // -----------------------------------------------------------------
    // Sandboxed processes
    // -----------------------------------------------------------------

    /// The reading the orchestrator teaches a spelling for before the
    /// sandboxed process runs: one with several common conversions.
    const LESSON_READING: &str = "かんじ";
    /// A made-up word the orchestrator adds to the user dictionary for the
    /// sandboxed process to find.
    const SANDBOX_WORD_READING: &str = "つばめすなば";
    const SANDBOX_WORD: &str = "燕砂場試験語";

    /// UTF-8 bytes as hexadecimal, so that test text passes through a
    /// command line as ASCII.
    fn to_hex(text: &str) -> String {
        text.bytes().map(|byte| format!("{byte:02x}")).collect()
    }

    fn from_hex(text: &str) -> Option<String> {
        if !text.len().is_multiple_of(2) || !text.is_ascii() {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
            .collect();
        String::from_utf8(bytes?).ok()
    }

    /// Whether this process runs in an AppContainer.
    fn is_app_container() -> Option<bool> {
        // SAFETY: the token handle is checked and closed; `value` is valid
        // for the four bytes passed.
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut value = 0u32;
            let mut used = 0;
            let read = GetTokenInformation(
                token,
                TokenIsAppContainer,
                (&raw mut value).cast(),
                4,
                &mut used,
            );
            CloseHandle(token);
            (read != 0).then_some(value != 0)
        }
    }

    /// The candidates for `reading`, best first.
    fn conversions(client: &Client, reading: &str, n: u8) -> Vec<String> {
        let found = client
            .set_reading(reading, Want::top(n))
            .map(|composition| {
                composition
                    .candidates
                    .into_iter()
                    .map(|candidate| candidate.text)
                    .collect()
            })
            .unwrap_or_default();
        let _ = client.cancel();
        found
    }

    /// The whole list of the whole of `reading`, page by page (protocol 8),
    /// as the candidate window asks for it.
    fn list_pages(client: &Client, reading: &str) -> Result<Vec<String>, ClientError> {
        let fixed = [FixedPhrase {
            chars: reading.chars().count() as u16,
            text: None,
        }];
        client.set_reading(reading, Want::NONE)?;
        let mut texts = Vec::new();
        // The protocol's limit on a list, in pages of 64, and one more.
        for _ in 0..=tsubame_ipc::proto::MAX_LISTED / 64 {
            let page = client.phrase_page(&fixed, texts.len() as u16, 64)?;
            texts.extend(page.texts);
            if !page.more {
                break;
            }
        }
        let _ = client.cancel();
        Ok(texts)
    }

    /// The `userenv.dll` functions that make and remove AppContainer
    /// profiles, looked up when needed: the package's import check allows
    /// only a short list of system DLLs, and only this test tool needs them.
    struct Userenv {
        create: unsafe extern "system" fn(
            *const u16,
            *const u16,
            *const u16,
            *const SID_AND_ATTRIBUTES,
            u32,
            *mut PSID,
        ) -> HRESULT,
        derive: unsafe extern "system" fn(*const u16, *mut PSID) -> HRESULT,
        delete: unsafe extern "system" fn(*const u16) -> HRESULT,
    }

    impl Userenv {
        fn load() -> Option<Userenv> {
            // SAFETY: the names are NUL-terminated; the library is loaded
            // from System32 only and never unloaded; the functions have the
            // signatures documented for them.
            unsafe {
                let module = LoadLibraryExW(
                    wide("userenv.dll").as_ptr(),
                    null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                );
                if module.is_null() {
                    return None;
                }
                let create = GetProcAddress(module, c"CreateAppContainerProfile".as_ptr().cast())?;
                let derive = GetProcAddress(
                    module,
                    c"DeriveAppContainerSidFromAppContainerName".as_ptr().cast(),
                )?;
                let delete = GetProcAddress(module, c"DeleteAppContainerProfile".as_ptr().cast())?;
                Some(Userenv {
                    create: core::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(
                            *const u16,
                            *const u16,
                            *const u16,
                            *const SID_AND_ATTRIBUTES,
                            u32,
                            *mut PSID,
                        ) -> HRESULT,
                    >(create),
                    derive: core::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(*const u16, *mut PSID) -> HRESULT,
                    >(derive),
                    delete: core::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(*const u16) -> HRESULT,
                    >(delete),
                })
            }
        }
    }

    /// The AppContainer profile the sandboxed run uses.
    const APP_CONTAINER_NAME: &str = "tsubame.probe.sandboxed";

    /// Starts `command` (a full command line) as a sandboxed process of the
    /// kind `kind` (`low` or `appcontainer`), with this process's standard
    /// handles, and returns its exit code, or why it could not be run.
    fn run_sandboxed(kind: &str, command: &str) -> Result<u32, String> {
        let mut command = wide(command);
        let mut info = PROCESS_INFORMATION::default();
        let mut cleanup: Option<(Userenv, PSID)> = None;
        // SAFETY: every pointer passed points to a live local of the right
        // type that outlives the call; the attribute list lives in an
        // 8-byte aligned buffer of the size the system asked for, is
        // initialized before use and deleted after it; handles and SIDs
        // are released exactly once.
        let created = unsafe {
            match kind {
                "low" => {
                    let token = lowered_token("S-1-16-4096")?;
                    let startup = STARTUPINFOW {
                        cb: size_of::<STARTUPINFOW>() as u32,
                        ..Default::default()
                    };
                    let created = CreateProcessAsUserW(
                        token,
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
                    CloseHandle(token);
                    created
                }
                _ => {
                    let userenv =
                        Userenv::load().ok_or("the AppContainer functions are not available")?;
                    let name = wide(APP_CONTAINER_NAME);
                    let display = wide("tsubame probe (sandboxed)");
                    let mut sid: PSID = null_mut();
                    let hr = (userenv.create)(
                        name.as_ptr(),
                        display.as_ptr(),
                        display.as_ptr(),
                        null(),
                        0,
                        &mut sid,
                    );
                    // HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS): left over
                    // from an interrupted run.
                    if hr == 0x8007_00B7_u32 as i32 {
                        let hr = (userenv.derive)(name.as_ptr(), &mut sid);
                        if hr < 0 {
                            return Err(format!("the AppContainer's SID: {}", hex(hr)));
                        }
                    } else if hr < 0 {
                        return Err(format!("CreateAppContainerProfile: {}", hex(hr)));
                    }
                    let capabilities = SECURITY_CAPABILITIES {
                        AppContainerSid: sid,
                        Capabilities: null_mut(),
                        CapabilityCount: 0,
                        Reserved: 0,
                    };
                    let mut size = 0usize;
                    InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
                    let mut buffer = vec![0u64; size.div_ceil(8)];
                    let list: LPPROC_THREAD_ATTRIBUTE_LIST = buffer.as_mut_ptr().cast();
                    if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0
                        || UpdateProcThreadAttribute(
                            list,
                            0,
                            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                            (&raw const capabilities).cast(),
                            size_of::<SECURITY_CAPABILITIES>(),
                            null_mut(),
                            null(),
                        ) == 0
                    {
                        FreeSid(sid);
                        (userenv.delete)(name.as_ptr());
                        return Err(format!(
                            "the process attributes: {}",
                            std::io::Error::last_os_error()
                        ));
                    }
                    let startup = STARTUPINFOEXW {
                        StartupInfo: STARTUPINFOW {
                            cb: size_of::<STARTUPINFOEXW>() as u32,
                            ..Default::default()
                        },
                        lpAttributeList: list,
                    };
                    let created = CreateProcessW(
                        null(),
                        command.as_mut_ptr(),
                        null(),
                        null(),
                        1,
                        EXTENDED_STARTUPINFO_PRESENT,
                        null(),
                        null(),
                        &startup.StartupInfo,
                        &mut info,
                    );
                    DeleteProcThreadAttributeList(list);
                    cleanup = Some((userenv, sid));
                    created
                }
            }
        };
        let error = std::io::Error::last_os_error();
        // SAFETY: the process handles are live if the process was created;
        // the SID came from the profile functions and is freed once.
        unsafe {
            let result = if created == 0 {
                Err(format!("the process could not be started: {error}"))
            } else {
                let finished = WaitForSingleObject(info.hProcess, 300_000) == WAIT_OBJECT_0;
                if !finished {
                    TerminateProcess(info.hProcess, 1);
                    WaitForSingleObject(info.hProcess, 10_000);
                }
                let mut code = 1u32;
                GetExitCodeProcess(info.hProcess, &mut code);
                CloseHandle(info.hThread);
                CloseHandle(info.hProcess);
                if finished {
                    Ok(code)
                } else {
                    Err("the sandboxed process did not finish in five minutes".into())
                }
            };
            if let Some((userenv, sid)) = cleanup {
                FreeSid(sid);
                (userenv.delete)(wide(APP_CONTAINER_NAME).as_ptr());
            }
            result
        }
    }

    /// The engine host of this process's integrity level, ready to convert:
    /// the one that is running, or else `host`, started as the text service
    /// starts it. `None` if it is not ready in 90 seconds.
    fn running_host(host: Option<&std::path::Path>) -> Option<Client> {
        let connect = || Client::connect(&Endpoint::new(), ClientOptions::default());
        if connect().is_err()
            && let Some(host) = host
        {
            let mut arguments: Vec<OsString> = vec![
                "serve".into(),
                "--dict".into(),
                host.with_file_name("tsubame.dic").into_os_string(),
                "--quiet".into(),
            ];
            arguments.extend(Endpoint::new().host_args());
            let _ = spawn_host(host, &arguments);
        }
        let until = Instant::now() + Duration::from_secs(90);
        loop {
            if let Ok(client) = connect()
                && client
                    .status()
                    .is_ok_and(|status| status.state == EngineState::Ready)
            {
                return Some(client);
            }
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// The orchestrator of the sandboxed run, an ordinary process: prepares
    /// the user's host (a word in the user dictionary, one lesson), runs
    /// `sandboxed-child` in a sandbox of the kind `kind`, and checks that the
    /// sandboxed process taught and changed nothing. Takes back what it
    /// prepared.
    fn sandboxed(kind: &str, host: Option<PathBuf>, expect_medium: bool) -> i32 {
        let mut failures: Vec<String> = Vec::new();
        let mut check = |name: &str, ok: bool, detail: String| {
            let name = format!("sandboxed-{kind}/{name}");
            if ok {
                println!("probe: ok      {name}: {detail}");
            } else {
                println!("probe: FAILED  {name}: {detail}");
                failures.push(name);
            }
        };
        let integrity = integrity_level();
        check(
            "setup-integrity",
            !expect_medium || integrity == Some(0x2000),
            format!(
                "the orchestrator runs at integrity level {}",
                integrity.map_or("unknown".into(), |level| format!("{level:#x}"))
            ),
        );

        // The ordinary host. An earlier test may have ended it.
        let client = running_host(host.as_deref());
        check(
            "setup-host",
            client.is_some(),
            "the ordinary host is running and ready".into(),
        );
        let Some(client) = client else {
            return 1;
        };
        let Some(before) = client.user_data().ok().filter(|status| status.available) else {
            check(
                "setup-user-data",
                false,
                "the ordinary host keeps no user data".into(),
            );
            return 1;
        };
        let on = client.set_learning(true).is_ok();
        let entry = UserEntry {
            reading: SANDBOX_WORD_READING.to_string(),
            word: SANDBOX_WORD.to_string(),
            pos: "名詞".to_string(),
            comment: "tsubame-tsf-probe".to_string(),
        };
        let added = client.add_entry(&entry).is_ok();
        // One lesson: the second conversion of the reading, chosen.
        let offered = conversions(&client, LESSON_READING, 5);
        let taught = offered.get(1).cloned().unwrap_or_default();
        let committed = client
            .set_reading(LESSON_READING, Want::BEST)
            .and_then(|_| client.commit(&taught))
            .is_ok();
        let best = conversions(&client, LESSON_READING, 1);
        let prepared = on && added && committed && best.first() == Some(&taught);
        check(
            "setup-data",
            prepared,
            format!(
                "learning on: {on}; word added: {added}; the second conversion of the \
                 lesson's reading ({}) chosen: {committed}, and now first: {}",
                code_points(&taught),
                best.first() == Some(&taught)
            ),
        );
        let prepared_status = client.user_data().ok();
        // Live conversion on for the user, converting everything at once:
        // the sandboxed process must still type as with it off.
        let live_was = live_settings();
        let live_on = live_was.is_some()
            && set_live(&vec![
                (LIVE, Some("on".to_string())),
                (LIVE_PRESET, None),
                (LIVE_POLICY, Some("eager,burst=off".to_string())),
                (LIVE_ENTER, None),
            ]);
        check(
            "setup-live",
            live_on,
            format!("live conversion switched on for the user: {live_on}"),
        );

        // The input history's size: suggestions are never shown in a
        // sandbox, and its commits record nothing.
        let history = |client: &Client| client.suggestion_status().ok().map(|s| s.history);
        let prepared_history = history(&client);

        if prepared && let Ok(exe) = std::env::current_exe() {
            let command = format!(
                "\"{}\" sandboxed-child {kind} {} {} {} {}",
                exe.display(),
                to_hex(LESSON_READING),
                to_hex(&taught),
                to_hex(SANDBOX_WORD_READING),
                to_hex(SANDBOX_WORD)
            );
            println!("probe: starting the sandboxed process ({kind})");
            let result = run_sandboxed(kind, &command);
            check(
                "child",
                result == Ok(0),
                match &result {
                    Ok(code) => format!("the sandboxed process exited with {code}"),
                    Err(reason) => reason.clone(),
                },
            );
            // Nothing the sandboxed process did was learned or kept.
            let after = client.user_data().ok();
            let unchanged = matches!(
                (&prepared_status, &after),
                (Some(a), Some(b)) if a.lessons == b.lessons && a.entries == b.entries
                    && b.learning
            );
            let after_history = history(&client);
            let recorded_nothing = prepared_history.is_some() && after_history == prepared_history;
            let best = conversions(&client, LESSON_READING, 1);
            check(
                "nothing-taught",
                unchanged && recorded_nothing && best.first() == Some(&taught),
                format!(
                    "lessons and entries before the sandboxed process: {:?}, after: {:?}; \
                     input history entries before: {prepared_history:?}, after: \
                     {after_history:?}; the taught conversion is still first: {}",
                    prepared_status.as_ref().map(|s| (s.lessons, s.entries)),
                    after.as_ref().map(|s| (s.lessons, s.entries)),
                    best.first() == Some(&taught)
                ),
            );
        }

        // Back to how it was.
        let undone = committed && client.undo_commit().is_ok();
        let removed = client
            .remove_entry(SANDBOX_WORD_READING, SANDBOX_WORD)
            .is_ok();
        let restored = client.set_learning(before.learning).is_ok();
        let live_back = live_was.as_ref().is_some_and(set_live) && live_settings() == live_was;
        check(
            "cleanup-live",
            live_back,
            format!("live conversion's settings as they were: {live_back}"),
        );
        let now = client.user_data().ok();
        check(
            "cleanup",
            undone
                && removed
                && restored
                && now
                    .as_ref()
                    .is_some_and(|s| s.lessons == before.lessons && s.entries == before.entries),
            format!(
                "lesson taken back: {undone}; word removed: {removed}; learning as it was: \
                 {restored}; lessons and entries before: {:?}, now: {:?}",
                (before.lessons, before.entries),
                now.map(|s| (s.lessons, s.entries))
            ),
        );
        if failures.is_empty() {
            println!("probe: all checks passed");
            0
        } else {
            println!(
                "probe: {} check(s) FAILED: {}",
                failures.len(),
                failures.join(", ")
            );
            1
        }
    }

    /// What runs inside the sandbox: talks to the host the way the text
    /// service would, tries every request it must not make, and then types
    /// through the text service.
    fn sandboxed_child(arguments: &[String]) -> i32 {
        let kind = arguments[0].as_str();
        let (Some(lesson), Some(taught), Some(reading), Some(word)) = (
            from_hex(&arguments[1]),
            from_hex(&arguments[2]),
            from_hex(&arguments[3]),
            from_hex(&arguments[4]),
        ) else {
            return usage();
        };
        let mut probe = new_probe(None, None);
        let prefix = format!("sandboxed-{kind}");
        let integrity = integrity_level();
        let container = is_app_container();
        probe.check(
            &format!("{prefix}/sandbox"),
            integrity == Some(0x1000) && container == Some(kind == "appcontainer"),
            format!(
                "integrity level {}, AppContainer: {container:?}",
                integrity.map_or("unknown".into(), |level| format!("{level:#x}"))
            ),
        );
        let endpoint = Endpoint::new();
        let name = pipe_name(&endpoint).unwrap_or_default();
        probe.check(
            &format!("{prefix}/endpoint"),
            name.ends_with("-s"),
            "the plain endpoint is the sandboxed one in here".into(),
        );

        match Client::connect(&endpoint, ClientOptions::default()) {
            Err(e) => probe.check(&format!("{prefix}/connect"), false, e.to_string()),
            Ok(client) => {
                probe.check(&format!("{prefix}/connect"), true, "connected".into());
                let found = conversions(&client, &lesson, 5);
                probe.check(
                    &format!("{prefix}/lesson-applies"),
                    found.first() == Some(&taught),
                    format!(
                        "what the user taught elsewhere comes first here too: {}",
                        code_points(found.first().map_or("", String::as_str))
                    ),
                );
                let words = conversions(&client, &reading, 10);
                probe.check(
                    &format!("{prefix}/user-word"),
                    words.contains(&word),
                    "the user's own word is offered".into(),
                );
                // A correction, which must teach nothing (the orchestrator
                // checks the host's data afterwards).
                let other = found.iter().find(|text| **text != taught).cloned();
                let corrected = other.is_some_and(|other| {
                    client
                        .set_reading(&lesson, Want::BEST)
                        .and_then(|_| client.commit(&other))
                        .is_ok()
                });
                let still = conversions(&client, &lesson, 1);
                probe.check(
                    &format!("{prefix}/commit"),
                    corrected && still.first() == Some(&taught),
                    "a commit of another conversion is accepted and teaches nothing".into(),
                );
                let undone = client.undo_commit().is_ok();
                probe.check(
                    &format!("{prefix}/undo"),
                    undone,
                    "taking the commit back is allowed".into(),
                );

                // Reconversion of text in the application's own document
                // is allowed; a changed commit after it teaches nothing
                // either (the orchestrator checks the host's data).
                let length = taught.chars().count() as u16;
                let reconverted = client.reconvert(&taught, 0, length);
                let read_back: String = reconverted
                    .as_ref()
                    .map(|found| found.phrases.iter().map(|p| p.reading.as_str()).collect())
                    .unwrap_or_default();
                let other = found.iter().find(|text| **text != taught).cloned();
                let recommitted = reconverted.as_ref().is_ok_and(|found| found.found)
                    && other.is_some_and(|other| client.commit(&other).is_ok());
                let still = conversions(&client, &lesson, 1);
                probe.check(
                    &format!("{prefix}/reconvert"),
                    recommitted && read_back == lesson && still.first() == Some(&taught),
                    format!(
                        "the taught text reconverts to the lesson's reading: {}; a changed \
                         commit after it is accepted and teaches nothing: {}",
                        read_back == lesson,
                        recommitted && still.first() == Some(&taught)
                    ),
                );

                // The pages of a long list come through this endpoint
                // too, each text once, the first as the list in one piece.
                let pages = list_pages(&client, "こう");
                let first = client
                    .set_reading("こう", Want::NONE)
                    .and_then(|_| {
                        client.phrase_candidates(
                            &[FixedPhrase {
                                chars: 2,
                                text: None,
                            }],
                            64,
                        )
                    })
                    .map(|list| list.texts);
                let _ = client.cancel();
                let distinct = pages
                    .as_ref()
                    .is_ok_and(|texts| texts.iter().collect::<HashSet<_>>().len() == texts.len());
                let consistent = match (&pages, &first) {
                    (Ok(texts), Ok(first)) => texts.starts_with(first),
                    _ => false,
                };
                probe.check(
                    &format!("{prefix}/pages"),
                    pages.as_ref().is_ok_and(|texts| texts.len() > 64) && distinct && consistent,
                    match &pages {
                        Ok(texts) => format!(
                            "こう's list in pages of 64: {} candidates; each once: {distinct}; \
                             starting with the 64 in one piece: {consistent}",
                            texts.len()
                        ),
                        Err(error) => format!("refused: {error}"),
                    },
                );

                let entry = UserEntry {
                    reading: reading.clone(),
                    word: "X".to_string(),
                    pos: "名詞".to_string(),
                    comment: String::new(),
                };
                // The key table's settings and the input method can be
                // read, as the text service reads them; no setting can be
                // changed.
                let settings = |client: &Client| {
                    [KEYS_PRESET, KEYS_TABLE, INPUT_METHOD].map(|name| client.setting(name).ok())
                };
                let settings_before = settings(&client);
                let attempts: [(&str, Result<(), ClientError>); 21] = [
                    ("list-entries", client.list_entries(0).map(|_| ())),
                    ("user-data", client.user_data().map(|_| ())),
                    ("add-entry", client.add_entry(&entry).map(|_| ())),
                    (
                        "remove-entry",
                        client.remove_entry(&reading, &word).map(|_| ()),
                    ),
                    ("learning-off", client.set_learning(false)),
                    ("clear-learning", client.clear_learning()),
                    (
                        "romaji-table",
                        client.configure(Setting::RomajiTable(String::new())),
                    ),
                    ("neural-status", client.neural_status().map(|_| ())),
                    ("set-key-preset", client.set_setting(KEYS_PRESET, "atok")),
                    ("set-key-table", client.set_setting(KEYS_TABLE, "")),
                    // No live conversion in a sandbox, though the user has
                    // it on (the orchestrator switched it on).
                    ("live-status", client.live_status().map(|_| ())),
                    ("get-live", client.setting(LIVE).map(|_| ())),
                    ("set-live", client.set_setting(LIVE, "off")),
                    (
                        "live-edit",
                        client.edit(Edit::Insert("n".to_string())).map(|_| ()),
                    ),
                    ("live-converting", client.converting(true).map(|_| ())),
                    (
                        "live-decide",
                        client
                            .decide(&[FixedPhrase {
                                chars: 1,
                                text: Some(taught.clone()),
                            }])
                            .map(|_| ()),
                    ),
                    ("set-input-method", client.set_setting(INPUT_METHOD, "kana")),
                    // Suggestions would show the input history: what the
                    // user typed in other applications.
                    ("suggestions", client.set_suggestions(5)),
                    ("suggestion-status", client.suggestion_status().map(|_| ())),
                    (
                        "forget-suggestion",
                        client.forget_suggestion(&lesson, &taught).map(|_| ()),
                    ),
                    ("clear-history", client.clear_history()),
                ];
                for (name, result) in attempts {
                    let refused = matches!(result, Err(ClientError::Host(ErrorCode::NotPermitted)));
                    let usable = conversions(&client, &lesson, 1).first() == Some(&taught);
                    probe.check(
                        &format!("{prefix}/refused-{name}"),
                        refused && usable,
                        format!("refused: {refused}; the connection still converts: {usable}"),
                    );
                }
                let readable = settings_before.iter().all(Option::is_some);
                let unchanged = settings(&client) == settings_before;
                probe.check(
                    &format!("{prefix}/settings"),
                    readable && unchanged,
                    format!(
                        "the key table's settings and the input method are read: {readable}; \
                         and are as they were after the refused changes: {unchanged}"
                    ),
                );
                let status = client.status();
                probe.check(
                    &format!("{prefix}/status"),
                    status
                        .as_ref()
                        .is_ok_and(|s| s.connections == 0 && !s.late_updates_available),
                    "the status says nothing about other connections or late updates".into(),
                );
                let limited = matches!(
                    client.set_reading(&"あ".repeat(513), Want::BEST),
                    Err(ClientError::Host(ErrorCode::LimitExceeded))
                );
                probe.check(
                    &format!("{prefix}/reading-limit"),
                    limited,
                    "a reading of 513 kana is refused".into(),
                );
            }
        }

        // Typing through the text service, as in a Store application.
        let rich = probe.control("RICHEDIT50W", ES_MULTILINE, 0);
        // SAFETY: a message to our own control.
        unsafe {
            SendMessageW(rich, EM_SETEDITSTYLE, SES_USECTF as WPARAM, SES_USECTF);
        }
        pump(Duration::from_millis(200));
        let foreground = take_foreground(probe.frame);
        probe.check(
            &format!("{prefix}/foreground"),
            foreground,
            format!("the window is the foreground window: {foreground}"),
        );
        probe.focus(rich);
        let selected = select_tsubame();
        probe.check(
            &format!("{prefix}/select"),
            selected.is_ok(),
            selected
                .err()
                .unwrap_or_else(|| "tsubame is the active keyboard".into()),
        );
        probe.focus(rich);
        let loaded = wait_for(Duration::from_secs(10), || counter("activations") > 0);
        probe.check(
            &format!("{prefix}/activated"),
            loaded,
            format!("the text service is loaded and activated in the sandbox: {loaded}"),
        );
        if loaded {
            let ready = probe.wait_for_engine(Duration::from_secs(60));
            probe.check(
                &format!("{prefix}/engine"),
                ready,
                format!(
                    "the text service reached the host: {ready}; link `{}`",
                    diagnostic("link").unwrap_or_default()
                ),
            );
            if ready {
                probe.japanese();
                probe.clear(rich);
                type_text("nihongo");
                press(VK_SPACE);
                press(VK_RETURN);
                probe.expect_text(&format!("{prefix}/typed"), rich, "日本語");

                // Live conversion is on for the user, and not here: the
                // reading stays kana while nothing is pressed.
                probe.clear(rich);
                let displays = counter("live_displays");
                type_text("nihongo");
                let kana = wait_for(TEXT_TIMEOUT, || text_of(rich) == "にほんご");
                pump(Duration::from_millis(500));
                let shown = text_of(rich);
                probe.check(
                    &format!("{prefix}/not-live"),
                    kana && shown == "にほんご" && counter("live_displays") == displays,
                    format!(
                        "half a second after the keys the composition shows {}; live \
                         displays: {}",
                        code_points(&shown),
                        counter("live_displays") - displays
                    ),
                );
                press(VK_SPACE);
                press(VK_RETURN);
                probe.expect_text(&format!("{prefix}/not-live-commit"), rich, "日本語");

                // Paging through a long list, as outside a sandbox.
                probe.candidate_pages(&prefix, rich);
                // Whether the user's choice of light or dark can be read
                // from in here (a sandbox may not read the user's
                // registry); the window is light if not.
                probe.note(
                    &format!("{prefix}/theme"),
                    format!(
                        "the candidate window drew with theme={}; the user's choice of light \
                         or dark was {}",
                        diagnostic("theme").unwrap_or_default(),
                        diagnostic("theme_choice").unwrap_or_default()
                    ),
                );

                let shown = counter("suggestions_shown");
                probe.check(
                    &format!("{prefix}/no-suggestions"),
                    shown == 0,
                    format!("suggestion lists shown while typing in the sandbox: {shown}"),
                );
            }
            let starts = counter("host_starts");
            probe.check(
                &format!("{prefix}/no-host-start"),
                starts == 0,
                format!("host starts requested by the text service in the sandbox: {starts}"),
            );
        }
        finish(probe)
    }

    pub fn main() -> i32 {
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        match arguments.first().map(String::as_str) {
            Some("exports") if arguments.len() == 2 => exports(&arguments[1]),
            Some("run") => {
                let mut host = None;
                let mut screenshot = None;
                let mut medium = false;
                let mut expect_medium = false;
                // What a rerun at medium integrity is started with: the
                // same options without `--integrity`.
                let mut passed_on = Vec::new();
                for pair in arguments[1..].chunks(2) {
                    let [option, value] = pair else {
                        return usage();
                    };
                    match option.as_str() {
                        "--host" => host = Some(PathBuf::from(value)),
                        "--screenshot" => screenshot = Some(PathBuf::from(value)),
                        "--integrity" if value == "medium" => {
                            medium = true;
                            continue;
                        }
                        // How the rerun is told what it should find.
                        "--integrity" if value == "is-medium" => {
                            expect_medium = true;
                            continue;
                        }
                        _ => return usage(),
                    }
                    passed_on.extend([option.clone(), value.clone()]);
                }
                if medium {
                    return run_at_medium_integrity("run", &passed_on);
                }
                run(host, screenshot, expect_medium)
            }
            Some("sandboxed") => {
                let mut kind = None;
                let mut host = None;
                let mut medium = false;
                let mut expect_medium = false;
                let mut passed_on = Vec::new();
                for pair in arguments[1..].chunks(2) {
                    let [option, value] = pair else {
                        return usage();
                    };
                    match option.as_str() {
                        "--as" if value == "low" || value == "appcontainer" => {
                            kind = Some(value.clone());
                        }
                        "--host" => host = Some(PathBuf::from(value)),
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
                let Some(kind) = kind else {
                    return usage();
                };
                if medium {
                    return run_at_medium_integrity("sandboxed", &passed_on);
                }
                sandboxed(&kind, host, expect_medium)
            }
            Some("timing") => {
                let mut host = None;
                let mut label = "this".to_string();
                let mut rounds = 2;
                let mut pause = Duration::from_millis(40);
                let mut live = None;
                let mut medium = false;
                let mut passed_on = Vec::new();
                for pair in arguments[1..].chunks(2) {
                    let [option, value] = pair else {
                        return usage();
                    };
                    match option.as_str() {
                        "--host" => host = Some(PathBuf::from(value)),
                        "--label" if !value.is_empty() && !value.contains(char::is_whitespace) => {
                            label = value.clone();
                        }
                        "--rounds" => match value.parse() {
                            Ok(n) if n > 0 => rounds = n,
                            _ => return usage(),
                        },
                        "--pause-ms" => match value.parse() {
                            Ok(ms) => pause = Duration::from_millis(ms),
                            Err(_) => return usage(),
                        },
                        "--live" if value == "on" || value == "off" => {
                            live = Some(value == "on");
                        }
                        "--integrity" if value == "medium" => {
                            medium = true;
                            continue;
                        }
                        "--integrity" if value == "is-medium" => continue,
                        _ => return usage(),
                    }
                    passed_on.extend([option.clone(), value.clone()]);
                }
                if medium {
                    return run_at_medium_integrity("timing", &passed_on);
                }
                timing(host, &label, rounds, pause, live)
            }
            Some("marks") => {
                let mut host = None;
                let mut screenshot = None;
                let mut medium = false;
                let mut passed_on = Vec::new();
                for pair in arguments[1..].chunks(2) {
                    let [option, value] = pair else {
                        return usage();
                    };
                    match option.as_str() {
                        "--host" => host = Some(PathBuf::from(value)),
                        "--screenshot" => screenshot = Some(PathBuf::from(value)),
                        "--integrity" if value == "medium" => {
                            medium = true;
                            continue;
                        }
                        "--integrity" if value == "is-medium" => continue,
                        _ => return usage(),
                    }
                    passed_on.extend([option.clone(), value.clone()]);
                }
                let Some(screenshot) = screenshot else {
                    return usage();
                };
                if medium {
                    return run_at_medium_integrity("marks", &passed_on);
                }
                marks(host, screenshot)
            }
            Some("older") => {
                let mut host = None;
                let mut screenshot = None;
                let mut high_contrast = false;
                let mut medium = false;
                let mut passed_on = Vec::new();
                for pair in arguments[1..].chunks(2) {
                    let [option, value] = pair else {
                        return usage();
                    };
                    match option.as_str() {
                        "--host" => host = Some(PathBuf::from(value)),
                        "--screenshot" => screenshot = Some(PathBuf::from(value)),
                        "--high-contrast" if value == "on" => high_contrast = true,
                        "--integrity" if value == "medium" => {
                            medium = true;
                            continue;
                        }
                        "--integrity" if value == "is-medium" => continue,
                        _ => return usage(),
                    }
                    passed_on.extend([option.clone(), value.clone()]);
                }
                let Some(screenshot) = screenshot else {
                    return usage();
                };
                if medium {
                    return run_at_medium_integrity("older", &passed_on);
                }
                older(host, screenshot, high_contrast)
            }
            Some("sandboxed-child") if arguments.len() == 6 => sandboxed_child(&arguments[1..]),
            Some("strict") => {
                let mut controls = None;
                let mut medium = false;
                let mut expect_medium = false;
                let mut passed_on = Vec::new();
                for pair in arguments[1..].chunks(2) {
                    let [option, value] = pair else {
                        return usage();
                    };
                    match option.as_str() {
                        "--controls" => controls = Some(PathBuf::from(value)),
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
                if medium {
                    return run_at_medium_integrity("strict", &passed_on);
                }
                strict::strict(controls.as_deref(), expect_medium)
            }
            Some("strict-child")
                if arguments.len() == 3 && ["on", "off"].contains(&arguments[1].as_str()) =>
            {
                let controls = (arguments[2] != "-").then(|| PathBuf::from(&arguments[2]));
                strict::strict_child(arguments[1] == "on", controls.as_deref())
            }
            Some("strict-load")
                if arguments.len() == 3 && ["on", "off"].contains(&arguments[1].as_str()) =>
            {
                let controls = (arguments[2] != "-").then(|| PathBuf::from(&arguments[2]));
                strict::strict_load(arguments[1] == "on", controls.as_deref())
            }
            Some("ordinary") if arguments.len() >= 2 => {
                run_as_ordinary_program(&arguments[1], &arguments[2..])
            }
            _ => usage(),
        }
    }

    fn usage() -> i32 {
        eprintln!(
            "usage: tsubame-tsf-probe run [--host <tsubame-host.exe>] [--screenshot <file.bmp>] \
             [--integrity medium]\n       \
             tsubame-tsf-probe sandboxed --as <low|appcontainer> [--host <tsubame-host.exe>] \
             [--integrity medium]\n       \
             tsubame-tsf-probe timing [--host <tsubame-host.exe>] [--label <name>] \
             [--rounds <n>] [--pause-ms <ms>] [--live <on|off>] [--integrity medium]\n       \
             tsubame-tsf-probe marks --screenshot <file.bmp> [--host <tsubame-host.exe>] \
             [--integrity medium]\n       \
             tsubame-tsf-probe older --screenshot <file.bmp> [--high-contrast on] \
             [--host <tsubame-host.exe>] [--integrity medium]\n       \
             tsubame-tsf-probe strict [--controls <directory>] [--integrity medium]\n       \
             tsubame-tsf-probe exports <tsubame_tsf.dll>\n       \
             tsubame-tsf-probe ordinary <program> [<argument>...]"
        );
        2
    }
}
