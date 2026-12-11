//! The welcome, once per user: an offer to bring over the words registered
//! in the input method used until now.
//!
//! The text service starts `tsubame-settings first-run` the first time it
//! is used in an ordinary program while the user has not seen this. It
//! may be in the middle of typing, so the window does not take the focus:
//! it appears, flashes in the taskbar, and waits to be clicked.
//!
//! Nothing is offered to someone who has words in the dictionary already,
//! or whose engine host keeps no user data. Either way the offer is made
//! only once: the mark is set as soon as the host has said which it is,
//! before anything is shown. The text service starts the host and this
//! program at about the same time, so the host may still be starting: it
//! is waited for. If it does not answer at all, nothing is marked, and the
//! offer is made the next time the text service is first used in a
//! program.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND};
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, DS_CENTER, DS_MODALFRAME, IDCANCEL, WS_CAPTION, WS_CHILD,
    WS_EX_APPWINDOW, WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

use tsubame_settings::host::UserDataHost;
use tsubame_settings::text::T;

use super::dialog::{self, BUTTON, Handler, STATIC, Template};
use super::{Ui, mark_welcome_shown, welcome_shown, wide};

const MARGIN: i16 = 7;
const WIDTH: i16 = 260;
const BUTTON_HEIGHT: i16 = 14;
const MIN_BUTTON_WIDTH: i16 = 50;
const ID_IMPORT: u16 = 101;
/// How long to wait for an engine host that is still starting.
const HOST_WAIT: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Window {
    import: bool,
}

pub fn show(ui: &Ui) {
    // One welcome at a time, however many programs started one.
    let name = wide("Local\\tsubame-settings-welcome");
    // SAFETY: a named mutex with default security; the handle is kept
    // until the process ends.
    let already = unsafe {
        let mutex = CreateMutexW(core::ptr::null(), 0, name.as_ptr());
        mutex.is_null() || GetLastError() == ERROR_ALREADY_EXISTS
    };
    if already || welcome_shown() {
        return;
    }
    let deadline = Instant::now() + HOST_WAIT;
    let status = loop {
        match ui.host().and_then(|host| UserDataHost::status(&*host)) {
            Ok(status) => break status,
            Err(error) => {
                ui.after(error);
                if Instant::now() >= deadline {
                    return;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    };
    mark_welcome_shown();
    if !(status.available && status.entries == 0) {
        return;
    }
    let mut window = Window::default();
    dialog::run_modeless(ui, &template(ui), &mut window);
    if window.import {
        super::import::show(ui, core::ptr::null_mut(), None);
    }
}

fn template(ui: &Ui) -> Template {
    let m = &ui.metrics;
    let mut t = Template::new(
        ui.t(T::FirstRunTitle),
        WS_POPUP
            | WS_CAPTION
            | WS_SYSMENU
            | WS_MINIMIZEBOX
            | DS_MODALFRAME as u32
            | DS_CENTER as u32,
        WS_EX_APPWINDOW | WS_EX_CONTROLPARENT,
    );
    let mut y = MARGIN;
    let text = ui.t(T::FirstRunText);
    let h = m.height(text, WIDTH);
    t.add(
        STATIC,
        text,
        0,
        WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX,
        MARGIN,
        y,
        WIDTH,
        h,
    );
    y += h + 8;
    let import = ui.t(T::ImportStart);
    let later = ui.t(T::FirstRunLater);
    let import_width = m.width(import).max(MIN_BUTTON_WIDTH);
    let later_width = m.width(later).max(MIN_BUTTON_WIDTH);
    let right = MARGIN + WIDTH;
    t.add(
        BUTTON,
        import,
        ID_IMPORT,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        right - later_width - 4 - import_width,
        y,
        import_width,
        BUTTON_HEIGHT,
    );
    t.add(
        BUTTON,
        later,
        IDCANCEL as u16,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        right - later_width,
        y,
        later_width,
        BUTTON_HEIGHT,
    );
    y += BUTTON_HEIGHT + MARGIN;
    t.cx = WIDTH + 2 * MARGIN;
    t.cy = y;
    t
}

impl Handler for Window {
    /// No control gets the focus: giving one the focus activates the
    /// window, and the program that started this one (the one the user is
    /// typing in) may let it come to the front. The dialog manager focuses
    /// the default button when the user activates the window.
    fn init(&mut self, _ui: &Ui, _dialog: HWND) -> bool {
        false
    }

    fn command(&mut self, _ui: &Ui, dialog: HWND, id: u16, _code: u16) -> bool {
        if id == ID_IMPORT {
            self.import = true;
            dialog::close(dialog);
            return true;
        }
        false
    }
}
