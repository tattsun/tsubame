//! The import window: how to export from Microsoft IME and Google Japanese
//! Input, the choice of a file, what it contains, then the import itself
//! with a progress bar and a stop button.
//!
//! The file is read and checked before anything is added
//! (`tsubame_settings::import`); the import then runs in small steps on a
//! timer, so the window stays responsive and can be stopped.

use std::path::Path;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_LEFTNOWORDWRAP, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::{PBM_SETPOS, PBM_SETRANGE32};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, DS_CENTER, DS_MODALFRAME, ES_AUTOVSCROLL, ES_MULTILINE,
    ES_READONLY, IDCANCEL, KillTimer, SendMessageW, SetTimer, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_EX_APPWINDOW, WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};

use tsubame_core::UserEntry;
use tsubame_settings::host::{HostError, Neural, Status, UserDataHost};
use tsubame_settings::import::Import;
use tsubame_settings::text::{self, T};

use super::dialog::{self, BUTTON, EDIT, Handler, PROGRESS, STATIC, Template};
use super::{Ui, enable, focus, item, open_file, set_path, set_text};

const MARGIN: i16 = 7;
const WIDTH: i16 = 300;
const BUTTON_HEIGHT: i16 = 14;
const MIN_BUTTON_WIDTH: i16 = 50;
const SUMMARY_HEIGHT: i16 = 72;

const ID_CHOOSE: u16 = 101;
const ID_FILE: u16 = 102;
const ID_SUMMARY: u16 = 103;
const ID_PROGRESS: u16 = 104;
const ID_STATUS: u16 = 105;
const ID_START: u16 = 106;
const STEP_TIMER: usize = 1;
/// Entries added per timer tick: small enough that the window answers at
/// once, large enough that 100,000 entries take seconds, not minutes.
const STEP: usize = 200;

struct Window {
    import: Option<Import>,
    running: bool,
    first: Option<std::path::PathBuf>,
    /// The file chosen last, shown in full or shortened to its label.
    file: Option<std::path::PathBuf>,
}

/// Shows the import window; `file` is opened at once if given.
pub fn show(ui: &Ui, owner: HWND, file: Option<&Path>) {
    let mut window = Window {
        import: None,
        running: false,
        first: file.map(Path::to_path_buf),
        file: None,
    };
    let template = window.template(ui, owner.is_null());
    dialog::run(ui, &template, owner, &mut window);
}

/// What the import is told when there is no host to talk to: every
/// request fails with the reason.
struct Unreachable(HostError);

impl UserDataHost for Unreachable {
    fn status(&self) -> Result<Status, HostError> {
        Err(self.0)
    }
    fn set_learning(&self, _on: bool) -> Result<(), HostError> {
        Err(self.0)
    }
    fn clear_learning(&self) -> Result<(), HostError> {
        Err(self.0)
    }
    fn add(&self, _entry: &UserEntry) -> Result<bool, HostError> {
        Err(self.0)
    }
    fn remove(&self, _reading: &str, _word: &str) -> Result<u32, HostError> {
        Err(self.0)
    }
    fn entries(&self) -> Result<Vec<UserEntry>, HostError> {
        Err(self.0)
    }
    fn neural(&self) -> Result<Neural, HostError> {
        Err(self.0)
    }
    fn setting(&self, _name: &str) -> Result<String, HostError> {
        Err(self.0)
    }
    fn set_setting(&self, _name: &str, _value: &str) -> Result<(), HostError> {
        Err(self.0)
    }
}

fn set_progress(dialog: HWND, done: usize, total: usize) {
    let position = (done * 1000).checked_div(total).unwrap_or(0);
    // SAFETY: a progress bar message.
    unsafe { SendMessageW(item(dialog, ID_PROGRESS), PBM_SETPOS, position, 0) };
}

impl Window {
    fn template(&self, ui: &Ui, own_window: bool) -> Template {
        let m = &ui.metrics;
        let mut t = Template::new(
            ui.t(T::ImportTitle),
            WS_POPUP
                | WS_CAPTION
                | WS_SYSMENU
                | DS_MODALFRAME as u32
                | DS_CENTER as u32
                | if own_window { WS_MINIMIZEBOX } else { 0 },
            WS_EX_CONTROLPARENT | if own_window { WS_EX_APPWINDOW } else { 0 },
        );
        let paragraph = WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX;
        let mut y = MARGIN;
        for text in [T::ImportIntro, T::ImportHowMicrosoft, T::ImportHowGoogle] {
            let text = ui.t(text);
            let h = m.height(text, WIDTH);
            t.add(STATIC, text, 0, paragraph, MARGIN, y, WIDTH, h);
            y += h + 5;
        }
        let choose = ui.t(T::ImportChooseFile);
        let choose_width = m.width(choose).max(MIN_BUTTON_WIDTH);
        t.add(
            BUTTON,
            choose,
            ID_CHOOSE,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            MARGIN,
            y,
            choose_width,
            BUTTON_HEIGHT,
        );
        t.add(
            STATIC,
            "",
            ID_FILE,
            // One line, shortened by `set_path`: Windows' own path
            // ellipsis left a path a little too long whole, its end cut off.
            WS_CHILD | WS_VISIBLE | SS_LEFTNOWORDWRAP | SS_NOPREFIX,
            MARGIN + choose_width + 6,
            y + 3,
            WIDTH - choose_width - 6,
            8,
        );
        y += BUTTON_HEIGHT + 6;
        t.add(
            STATIC,
            ui.t(T::ImportContents),
            0,
            WS_CHILD | WS_VISIBLE | SS_LEFT,
            MARGIN,
            y,
            WIDTH,
            8,
        );
        y += 8 + 2;
        t.add(
            EDIT,
            "",
            ID_SUMMARY,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_BORDER
                | WS_VSCROLL
                | ES_MULTILINE as u32
                | ES_READONLY as u32
                | ES_AUTOVSCROLL as u32,
            MARGIN,
            y,
            WIDTH,
            SUMMARY_HEIGHT,
        );
        y += SUMMARY_HEIGHT + 6;
        // The bar's label comes right before it, so that UI Automation
        // names the bar by it; the bar carries the same text as well,
        // which is not drawn, for clients that read the window text.
        let progress = ui.t(T::ImportProgress);
        let progress_width = m.width(progress);
        t.add(
            STATIC,
            progress,
            0,
            WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX,
            MARGIN,
            y + 1,
            progress_width,
            8,
        );
        t.add(
            PROGRESS,
            progress,
            ID_PROGRESS,
            WS_CHILD | WS_VISIBLE,
            MARGIN + progress_width + 4,
            y,
            WIDTH - progress_width - 4,
            10,
        );
        y += 10 + 4;
        let status_height = 32;
        t.add(
            STATIC,
            "",
            ID_STATUS,
            paragraph,
            MARGIN,
            y,
            WIDTH,
            status_height,
        );
        y += status_height + 4;
        let start = ui.t(T::ImportStart);
        let stop = ui.t(T::ImportStop);
        let close = ui.t(T::Close);
        let start_width = m.width(start).max(m.width(stop)).max(MIN_BUTTON_WIDTH);
        let close_width = m.width(close).max(MIN_BUTTON_WIDTH);
        let right = MARGIN + WIDTH;
        t.add(
            BUTTON,
            start,
            ID_START,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            right - close_width - 4 - start_width,
            y,
            start_width,
            BUTTON_HEIGHT,
        );
        t.add(
            BUTTON,
            close,
            IDCANCEL as u16,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            right - close_width,
            y,
            close_width,
            BUTTON_HEIGHT,
        );
        y += BUTTON_HEIGHT + MARGIN;
        t.cx = WIDTH + 2 * MARGIN;
        t.cy = y;
        t
    }

    fn open(&mut self, ui: &Ui, dialog: HWND, path: &Path) {
        set_path(dialog, ID_FILE, path);
        self.file = Some(path.to_path_buf());
        set_text(dialog, ID_STATUS, "");
        set_progress(dialog, 0, 1);
        match Import::open(path) {
            Ok(import) => {
                let lines = text::import_summary(ui.lang, import.file());
                set_text(dialog, ID_SUMMARY, &lines.join("\r\n"));
                let any = import.total() > 0;
                if !any {
                    set_text(dialog, ID_STATUS, ui.t(T::ImportNothing));
                }
                enable(dialog, ID_START, any);
                self.import = Some(import);
                if any {
                    focus(dialog, ID_START);
                }
            }
            Err(error) => {
                set_text(dialog, ID_SUMMARY, text::open_error(ui.lang, error));
                enable(dialog, ID_START, false);
                self.import = None;
            }
        }
    }

    fn start(&mut self, ui: &Ui, dialog: HWND) {
        if self.import.as_ref().is_none_or(|i| i.finished()) {
            return;
        }
        self.running = true;
        set_text(dialog, ID_START, ui.t(T::ImportStop));
        enable(dialog, ID_CHOOSE, false);
        // SAFETY: a timer of this dialog, killed when the import ends.
        unsafe { SetTimer(dialog, STEP_TIMER, 10, None) };
    }

    fn step(&mut self, ui: &Ui, dialog: HWND) {
        let Some(import) = self.import.as_mut() else {
            return;
        };
        match ui.host() {
            Ok(host) => import.step(&*host, STEP),
            Err(error) => {
                ui.after(error);
                import.step(&Unreachable(error), STEP)
            }
        };
        let (done, total) = (import.done(), import.total());
        set_progress(dialog, done, total);
        if !import.finished() {
            set_text(
                dialog,
                ID_STATUS,
                &text::import_progress(ui.lang, done, total),
            );
            return;
        }
        if let Some(error) = import.outcome().failed {
            ui.after(error);
        }
        let lines = text::import_outcome(ui.lang, import.outcome(), import.left());
        set_text(dialog, ID_STATUS, &lines.join("\n"));
        self.finish(ui, dialog);
    }

    fn finish(&mut self, ui: &Ui, dialog: HWND) {
        // SAFETY: the timer set in `start`.
        unsafe { KillTimer(dialog, STEP_TIMER) };
        self.running = false;
        set_text(dialog, ID_START, ui.t(T::ImportStart));
        enable(dialog, ID_START, false);
        enable(dialog, ID_CHOOSE, true);
        focus(dialog, IDCANCEL as u16);
    }
}

impl Handler for Window {
    fn init(&mut self, ui: &Ui, dialog: HWND) -> bool {
        // SAFETY: progress bar message.
        unsafe { SendMessageW(item(dialog, ID_PROGRESS), PBM_SETRANGE32, 0, 1000) };
        enable(dialog, ID_START, false);
        set_text(dialog, ID_SUMMARY, ui.t(T::ImportNoFile));
        if let Some(path) = self.first.take() {
            self.open(ui, dialog, &path);
            return false;
        }
        focus(dialog, ID_CHOOSE);
        false
    }

    fn resized(&mut self, _ui: &Ui, dialog: HWND) {
        // Rescaled for another display: the label and its font changed.
        if let Some(path) = &self.file {
            set_path(dialog, ID_FILE, path);
        }
    }

    fn command(&mut self, ui: &Ui, dialog: HWND, id: u16, _code: u16) -> bool {
        match id {
            ID_CHOOSE => {
                let filter = [(ui.t(T::ImportFilter), "*.txt"), (ui.t(T::AllFiles), "*.*")];
                if let Some(path) = open_file(dialog, ui.t(T::ImportFileTitle), &filter) {
                    self.open(ui, dialog, &path);
                }
                true
            }
            ID_START => {
                if self.running {
                    if let Some(import) = self.import.as_mut() {
                        import.stop();
                    }
                    self.step(ui, dialog);
                } else {
                    self.start(ui, dialog);
                }
                true
            }
            id if i32::from(id) == IDCANCEL => {
                // Closing stops an import that is running; what was added
                // stays.
                if self.running {
                    if let Some(import) = self.import.as_mut() {
                        import.stop();
                    }
                    // SAFETY: the timer set in `start`.
                    unsafe { KillTimer(dialog, STEP_TIMER) };
                    self.running = false;
                }
                false
            }
            _ => false,
        }
    }

    fn timer(&mut self, ui: &Ui, dialog: HWND, id: usize) {
        if id == STEP_TIMER && self.running {
            self.step(ui, dialog);
        }
    }
}
