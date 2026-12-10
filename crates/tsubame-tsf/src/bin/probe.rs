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
//! The only text it handles is its own test input, which it prints as code
//! points.
//!
//! ```text
//! tsubame-tsf-probe run [--host <tsubame-host.exe>] [--screenshot <file.bmp>]
//!                       [--integrity medium]
//! tsubame-tsf-probe exports <tsubame_tsf.dll>
//! ```
//!
//! `--integrity medium` makes an elevated probe start itself again the way
//! an ordinary program runs, and report that run's result. CI needs it: the
//! runner's account is elevated, and an elevated program uses a different
//! host and pipe than the programs people type in.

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
    use core::ffi::c_void;
    use core::ptr::{null, null_mut};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use tsubame_tsf::com::{
        GUID, HRESULT, HWND, IEnumTfInputProcessorProfiles, ITfInputProcessorProfileMgr, Interface,
        LPARAM, RECT, WPARAM, create_instance, same_guid, wide,
    };
    use tsubame_tsf::guids::{
        CANDIDATE_WINDOW_CLASS, CLSID_TSUBAME, DLL_NAME, LANGID_JAPANESE, PROFILE_TSUBAME,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Foundation::{LRESULT, POINT};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, COLOR_WINDOW, ClientToScreen,
        CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        GetDIBits, PatBlt, ReleaseDC, SRCCOPY, SelectObject, UpdateWindow, WHITENESS,
    };
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, GetLengthSid, GetSidSubAuthority, GetSidSubAuthorityCount,
        GetTokenInformation, PSID, SID_AND_ATTRIBUTES, SecurityImpersonation, SetTokenInformation,
        TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL,
        TOKEN_QUERY, TokenIntegrityLevel, TokenPrimary,
    };
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LoadLibraryW,
    };
    use windows_sys::Win32::System::Threading::{
        AttachThreadInput, CreateProcessAsUserW, GetCurrentProcess, GetCurrentThreadId,
        GetExitCodeProcess, INFINITE, OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW,
        WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, MapVirtualKeyW, SendInput, SetFocus,
    };
    use windows_sys::Win32::UI::TextServices::{
        CLSID_TF_InputProcessorProfiles, GUID_TFCAT_TIP_KEYBOARD, TF_INPUTPROCESSORPROFILE,
        TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_ENABLEPROFILE, TF_IPPMF_FORPROCESS,
        TF_PROFILETYPE_INPUTPROCESSOR,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        FindWindowW, GetClientRect, GetForegroundWindow, GetWindowRect, GetWindowTextLengthW,
        GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW,
        RegisterClassExW, SW_SHOW, SendMessageW, SetCursorPos, SetForegroundWindow, SetWindowTextW,
        ShowWindow, TranslateMessage, WNDCLASSEXW, WS_CHILD, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
        WS_VISIBLE,
    };

    // Virtual-key codes the tests press.
    const VK_BACK: u16 = 0x08;
    const VK_RETURN: u16 = 0x0D;
    const VK_SHIFT: u16 = 0x10;
    const VK_MENU: u16 = 0x12;
    const VK_KANJI: u16 = 0x19;
    const VK_ESCAPE: u16 = 0x1B;
    const VK_SPACE: u16 = 0x20;
    const VK_DOWN: u16 = 0x28;

    // Edit control styles and messages that are not in the bindings used.
    const ES_MULTILINE: u32 = 0x0004;
    const ES_PASSWORD: u32 = 0x0020;
    const WS_BORDER: u32 = 0x0080_0000;
    const EM_SETEDITSTYLE: u32 = 0x0400 + 204;
    /// Makes a rich edit control use the Text Services Framework.
    const SES_USECTF: isize = 0x0001_0000;
    /// The input scope of a password field.
    const IS_PASSWORD: i32 = 31;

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

    /// Handles the messages that are waiting, for at least `duration`.
    fn pump(duration: Duration) {
        let until = Instant::now() + duration;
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
            if Instant::now() >= until {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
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
        // SAFETY: the structure is fully initialized and its size passed.
        unsafe {
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) as u16,
                        dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            SendInput(1, &input, size_of::<INPUT>() as i32);
        }
    }

    /// Presses and releases a key, and lets it take effect.
    fn press(vk: u16) {
        key_event(vk, false);
        pump(Duration::from_millis(10));
        key_event(vk, true);
        pump(KEY_PAUSE);
    }

    /// Types lower-case letters and digits.
    fn type_text(text: &str) {
        for c in text.chars() {
            assert!(c.is_ascii_lowercase() || c.is_ascii_digit());
            press(c.to_ascii_uppercase() as u16);
        }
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

    unsafe extern "system" fn window_procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: forwarding the message as received.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    struct Probe {
        frame: HWND,
        host: Option<PathBuf>,
        screenshot: Option<PathBuf>,
        failures: Vec<String>,
        notes: Vec<String>,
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

        fn check(&mut self, name: &str, ok: bool, detail: String) {
            if ok {
                println!("probe: ok      {name}: {detail}");
            } else {
                println!("probe: FAILED  {name}: {detail}");
                self.failures.push(name.to_string());
            }
        }

        fn note(&mut self, name: &str, detail: String) {
            println!("probe: note    {name}: {detail}");
            self.notes.push(format!("{name}: {detail}"));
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
        /// no engine ask for one again, until the engine is there.
        fn wait_for_engine(&self, timeout: Duration) -> bool {
            let until = Instant::now() + timeout;
            while Instant::now() < until {
                if self.engine_ready() {
                    return true;
                }
                press(VK_SHIFT);
                pump(Duration::from_millis(200));
            }
            self.engine_ready()
        }

        fn host_status(&self) -> Option<bool> {
            let host = self.host.as_ref()?;
            std::process::Command::new(host)
                .arg("status")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .ok()
                .map(|status| status.success())
        }

        /// The typing tests that every kind of control must pass.
        fn typing(&mut self, kind: &str, control: HWND) {
            self.focus(control);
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
        }

        fn modes(&mut self, kind: &str, control: HWND) {
            self.focus(control);
            self.clear(control);
            press(VK_KANJI);
            pump(Duration::from_millis(100));
            let mode = diagnostic("mode").unwrap_or_default();
            type_text("neko");
            let direct = self.expect_text(&format!("{kind}/direct-input"), control, "neko");
            if !direct {
                self.note(
                    &format!("{kind}/direct-input"),
                    format!("mode was `{mode}`"),
                );
            }
            press(VK_KANJI);
            pump(Duration::from_millis(100));
            self.clear(control);
            type_text("neko");
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/japanese-again"), control, "ねこ");
        }

        /// A composition must survive the host being killed under it.
        fn host_death(&mut self, kind: &str, control: HWND) {
            if self.host.is_none() {
                self.note(
                    &format!("{kind}/host-death"),
                    "skipped: no --host given".into(),
                );
                return;
            }
            self.focus(control);
            self.clear(control);
            type_text("ne");
            let killed = std::process::Command::new("taskkill")
                .args(["/F", "/IM", "tsubame-host.exe"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            pump(Duration::from_millis(300));
            // The host is gone: this key cannot be converted now. It must
            // neither be lost nor hang the application.
            let before = Instant::now();
            type_text("k");
            let stall = before.elapsed();
            // The text service starts a new host; wait until that one is
            // ready. The Shift presses make the service look for it.
            let until = Instant::now() + Duration::from_secs(60);
            let mut back = false;
            while Instant::now() < until {
                press(VK_SHIFT);
                pump(Duration::from_millis(250));
                if self.host_status() == Some(true) {
                    back = true;
                    break;
                }
            }
            self.check(
                &format!("{kind}/host-restarted"),
                killed && back,
                format!(
                    "killed={killed}, a new host became ready={back}, the key typed while it \
                     was gone took {} ms, host starts by this process: {}",
                    stall.as_millis(),
                    counter("host_starts")
                ),
            );
            type_text("o");
            press(VK_RETURN);
            self.expect_text(&format!("{kind}/host-death"), control, "ねこ");
        }

        fn secrets(&mut self) {
            // A password edit control: the system keeps input methods away
            // from it; the text service must not interfere either.
            let password = self.control("EDIT", ES_PASSWORD, 2);
            self.focus(password);
            type_text("neko");
            self.expect_text("password-control/direct", password, "neko");
            let policy = diagnostic("policy").unwrap_or_default();
            self.note(
                "password-control/policy",
                format!("the text service saw the control as `{policy}`"),
            );
            // SAFETY: the window is ours.
            unsafe {
                DestroyWindow(password);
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

    /// Starts this program again with the same arguments, as a process of
    /// medium integrity (what a program started from the Start menu is),
    /// lets it write to the same output, and returns its exit code.
    fn run_at_medium_integrity(arguments: &[String]) -> i32 {
        let Ok(exe) = std::env::current_exe() else {
            return 2;
        };
        let mut command = format!("\"{}\" run --integrity is-medium", exe.display());
        for argument in arguments {
            // Paths may contain spaces; nothing here contains a quote.
            command.push_str(&format!(" \"{argument}\""));
        }
        let mut command = wide(&command);
        // SAFETY: every pointer passed points to a live local of the right
        // type; handles are checked before use and closed exactly once; the
        // SID allocated by ConvertStringSidToSidW is freed after its last
        // use.
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
                &mut token,
            ) == 0
            {
                println!("probe: FAILED  could not open the process token");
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
                println!("probe: FAILED  could not duplicate the process token");
                return 1;
            }
            let mut sid: PSID = null_mut();
            // The well-known SID of the medium integrity level.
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
                println!("probe: FAILED  could not lower the integrity level of the token");
                CloseHandle(copy);
                return 1;
            }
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

    /// Selects tsubame as the input method of this process.
    fn select_tsubame() -> Result<(), String> {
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
                TF_IPPMF_FORPROCESS
                    | TF_IPPMF_ENABLEPROFILE
                    | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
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

    fn run(host: Option<PathBuf>, screenshot: Option<PathBuf>, expect_medium: bool) -> i32 {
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
                280,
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
        let mut probe = Probe {
            frame,
            host,
            screenshot,
            failures: Vec::new(),
            notes: Vec::new(),
        };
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
        let started = Instant::now();
        let ready = probe.wait_for_engine(Duration::from_secs(90));
        probe.check(
            "setup/engine",
            ready,
            format!(
                "engine ready={ready} after {} ms; link `{}`, host starts by this process: {}",
                started.elapsed().as_millis(),
                diagnostic("link").unwrap_or_default(),
                counter("host_starts")
            ),
        );
        if !ready {
            return finish(probe);
        }
        let mode = diagnostic("mode").unwrap_or_default();
        probe.check(
            "setup/mode",
            mode == "japanese",
            format!("a newly selected tsubame is in `{mode}` input"),
        );

        probe.typing("richedit", rich);
        probe.candidates("richedit", rich);
        probe.modes("richedit", rich);
        probe.typing("edit", plain);
        probe.candidates("edit", plain);
        probe.modes("edit", plain);
        probe.secrets();
        probe.host_death("richedit", rich);
        finish(probe)
    }

    fn finish(mut probe: Probe) -> i32 {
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
        // SAFETY: the window is ours.
        unsafe {
            DestroyWindow(probe.frame);
        }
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
                    return run_at_medium_integrity(&passed_on);
                }
                run(host, screenshot, expect_medium)
            }
            _ => usage(),
        }
    }

    fn usage() -> i32 {
        eprintln!(
            "usage: tsubame-tsf-probe run [--host <tsubame-host.exe>] [--screenshot <file.bmp>] \
             [--integrity medium]\n       \
             tsubame-tsf-probe exports <tsubame_tsf.dll>"
        );
        2
    }
}
