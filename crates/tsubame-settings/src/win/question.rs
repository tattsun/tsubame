//! The questions and messages: a small window over the one they are about,
//! built and drawn like every other window of the program (`dialog`), in
//! its light, dark or high-contrast look.
//!
//! Windows' task dialog (`TaskDialogIndirect`) is not used. The first one
//! a process opens starts the common controls' DirectUI, all of it, once
//! per process, on the thread that asks. On a busy CI runner (Windows
//! Update's installer was at work) that start-up kept the list of what was
//! learned from answering after Delete for more than 40 s: it was still
//! going when the dump was written. In the dump, the window thread was at
//! the first instruction of
//! `comctl32!SmObjectT<DirectUI::PVLAnimationTriggers,...>::SmObjectT`,
//! called from `DirectUI::BehaviorEngine::Create`, `InitProcessWorker`,
//! `CCDuiInitProcess` and `CTaskDialog::Show`, and had used 0.7 s of
//! processor time in 46 s, which points to waiting for its code to be read
//! from the disk (TSU-81). This window needs nothing that the program's
//! other windows have not loaded already.

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DS_MODALFRAME, EndDialog, IDCANCEL, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_CONTROLPARENT,
    WS_POPUP, WS_SYSMENU, WS_VISIBLE,
};

use tsubame_settings::text::T;

use super::dialog::{self, FooterButton, Handler, PADDING, STATIC, Template, add_footer};
use super::look::TextKind;
use super::{Ui, focus, set_text};

/// The width of the text, in pixels at 96 DPI.
const WIDTH: i32 = 400;
/// The answer that is not `IDCANCEL` (Escape, the close box, the other
/// button).
pub const ID_YES: u16 = 100;
const ID_TEXT: u16 = 110;

/// Asks a question with two answers; true for `yes`. The other answer is
/// the default one, with the focus: Enter, Escape and the close box give
/// it.
pub fn ask(ui: &Ui, owner: HWND, title: &str, question: &str, yes: &str, no: &str) -> bool {
    let buttons = [(ID_YES, yes, false), (IDCANCEL as u16, no, true)];
    show(ui, owner, title, question, &buttons) == ID_YES as isize
}

/// Tells the user something, with a button to close.
pub fn tell(ui: &Ui, owner: HWND, title: &str, message: &str) {
    let buttons = [(IDCANCEL as u16, ui.t(T::Close), true)];
    show(ui, owner, title, message, &buttons);
}

fn show(ui: &Ui, owner: HWND, title: &str, text: &str, buttons: &[FooterButton<'_>]) -> isize {
    let t = template(ui, owner, title, text, buttons);
    let mut window = Window { text };
    dialog::run(ui, &t, owner, &mut window)
}

fn template(
    ui: &Ui,
    owner: HWND,
    title: &str,
    text: &str,
    buttons: &[FooterButton<'_>],
) -> Template {
    let m = &ui.metrics;
    let mut t = Template::new(
        title,
        WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME as u32,
        // In the taskbar only if there is no window it belongs to.
        WS_EX_CONTROLPARENT | if owner.is_null() { WS_EX_APPWINDOW } else { 0 },
    );
    t.over_owner = true;
    t.cx = WIDTH + 2 * PADDING;
    let y = PADDING;
    let h = m.height(TextKind::Body, text, WIDTH);
    // The text itself is set once the window exists: it may come from
    // outside the program (an error's), which a template cannot always
    // hold (`Template::build`).
    t.add(
        STATIC,
        "",
        ID_TEXT,
        WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX,
        PADDING,
        y,
        WIDTH,
        h,
    );
    t.cy = add_footer(&mut t, m, y + h + PADDING, &[], buttons);
    t
}

struct Window<'a> {
    text: &'a str,
}

impl Handler for Window<'_> {
    fn init(&mut self, _ui: &Ui, dialog: HWND) -> bool {
        set_text(dialog, ID_TEXT, self.text);
        // The default answer, `IDCANCEL` (`ask`, `tell`), has the focus.
        focus(dialog, IDCANCEL as u16);
        false
    }

    fn command(&mut self, _ui: &Ui, dialog: HWND, id: u16, _code: u16) -> bool {
        if id == ID_YES {
            // SAFETY: the modal dialog of this thread.
            unsafe { EndDialog(dialog, ID_YES as isize) };
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use core::ptr::{null, null_mut};
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_ESCAPE, VK_RETURN};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, EnumChildWindows, EnumThreadWindows, GetClassNameW,
        GetDlgCtrlID, GetDlgItem, GetWindowRect, GetWindowTextW, IDCANCEL, IsWindowVisible,
        KillTimer, PostMessageW, SendMessageW, SetTimer, WM_CLOSE, WM_COMMAND, WM_KEYDOWN,
        WM_KEYUP, WS_OVERLAPPEDWINDOW,
    };

    use super::super::{Ui, wide};
    use super::{ID_YES, ask, tell};

    /// What the timer does to the question once it is shown.
    #[derive(Clone, Copy)]
    enum Answer {
        Click(u16),
        Key(u16),
    }

    /// What the timer saw of the question.
    #[derive(Debug, Default)]
    struct Seen {
        classes: Vec<String>,
        focus: i32,
        /// The middle of its window.
        middle: (i32, i32),
        found: bool,
        /// The answer did not end it: it was closed after a few seconds.
        stuck: bool,
    }

    struct Plan {
        title: Vec<u16>,
        answer: Answer,
        answered: Option<Instant>,
        seen: Seen,
    }

    thread_local! {
        static PLAN: RefCell<Option<Plan>> = const { RefCell::new(None) };
    }

    fn middle(r: RECT) -> (i32, i32) {
        ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    }

    fn class_of(window: HWND) -> String {
        let mut name = [0u16; 64];
        // SAFETY: the buffer's length is given.
        let n = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
        String::from_utf16_lossy(&name[..n.max(0) as usize])
    }

    /// The shown top-level window of this thread titled `title`.
    fn shown(title: &[u16]) -> Option<HWND> {
        struct Find<'a> {
            title: &'a [u16],
            found: HWND,
        }
        unsafe extern "system" fn each(window: HWND, data: LPARAM) -> i32 {
            // SAFETY: `data` is the `Find` below, for the call.
            let find = unsafe { &mut *(data as *mut Find<'_>) };
            let mut text = [0u16; 128];
            // SAFETY: the buffer's length is given.
            let n = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
            let same = text[..n.max(0) as usize] == find.title[..find.title.len() - 1];
            // SAFETY: a query.
            if same && unsafe { IsWindowVisible(window) } != 0 {
                find.found = window;
                return 0;
            }
            1
        }
        let mut find = Find {
            title,
            found: null_mut(),
        };
        // SAFETY: the callback gets `find` for the duration of the call.
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), (&raw mut find) as LPARAM) };
        (!find.found.is_null()).then_some(find.found)
    }

    /// Every 50 ms while the question may be up: once it is shown, notes
    /// what it is and answers it; if it is still there 5 s later, closes
    /// it, so that the test fails rather than waits.
    unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
        let Some((title, answer, answered)) = PLAN.with_borrow(|plan| {
            plan.as_ref()
                .map(|plan| (plan.title.clone(), plan.answer, plan.answered))
        }) else {
            return;
        };
        let Some(question) = shown(&title) else {
            return;
        };
        if let Some(at) = answered {
            if at.elapsed() > Duration::from_secs(5) {
                PLAN.with_borrow_mut(|plan| {
                    if let Some(plan) = plan {
                        plan.seen.stuck = true;
                    }
                });
                // SAFETY: a posted message.
                unsafe { PostMessageW(question, WM_CLOSE, 0, 0) };
            }
            return;
        }
        let mut classes: Vec<String> = Vec::new();
        unsafe extern "system" fn child(window: HWND, data: LPARAM) -> i32 {
            // SAFETY: `data` is the list below, for the call.
            let classes = unsafe { &mut *(data as *mut Vec<String>) };
            classes.push(class_of(window));
            1
        }
        // SAFETY: the callback gets the list for the duration of the call.
        unsafe { EnumChildWindows(question, Some(child), (&raw mut classes) as LPARAM) };
        let mut rect = RECT::default();
        // SAFETY: queries on a window of this thread; the rectangle is
        // valid for writing.
        let (focus, focused) = unsafe {
            GetWindowRect(question, &mut rect);
            let focused = GetFocus();
            (GetDlgCtrlID(focused), focused)
        };
        PLAN.with_borrow_mut(|plan| {
            if let Some(plan) = plan {
                plan.answered = Some(Instant::now());
                plan.seen = Seen {
                    classes,
                    focus,
                    middle: middle(rect),
                    found: true,
                    stuck: false,
                };
            }
        });
        // SAFETY: messages to the question and its controls, on their own
        // thread.
        unsafe {
            match answer {
                // What a click on the button sends.
                Answer::Click(id) => {
                    let button = GetDlgItem(question, i32::from(id));
                    SendMessageW(question, WM_COMMAND, usize::from(id), button as LPARAM);
                }
                // A key pressed on the focused control: the dialog manager
                // reads it from the queue.
                Answer::Key(key) => {
                    let to = if focused.is_null() { question } else { focused };
                    PostMessageW(to, WM_KEYDOWN, usize::from(key), 0);
                    PostMessageW(to, WM_KEYUP, usize::from(key), 0);
                }
            }
        }
    }

    /// Shows a question over a window (not shown) of this thread, answers
    /// it as `answer` says once it is shown, and returns what `ask` said
    /// with what was seen of it, and the middle of the owner.
    fn answered(
        title: &str,
        answer: Answer,
        show: impl FnOnce(&Ui, HWND) -> bool,
    ) -> (bool, Seen, (i32, i32)) {
        let ui = Ui::new(Some(false));
        let class = wide("STATIC");
        let empty = wide("");
        // SAFETY: a plain window of this thread, destroyed below.
        let owner = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                empty.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                120,
                80,
                800,
                600,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!owner.is_null());
        let mut at = RECT::default();
        // SAFETY: the rectangle is valid for writing.
        unsafe { GetWindowRect(owner, &mut at) };
        PLAN.set(Some(Plan {
            title: wide(title),
            answer,
            answered: None,
            seen: Seen::default(),
        }));
        // SAFETY: a timer of this thread, run by the question's messages.
        let timer = unsafe { SetTimer(null_mut(), 0, 50, Some(tick)) };
        assert_ne!(timer, 0);
        let said = show(&ui, owner);
        // SAFETY: this thread's timer and window.
        unsafe {
            KillTimer(null_mut(), timer);
            DestroyWindow(owner);
        }
        let seen = PLAN.take().map(|plan| plan.seen).unwrap_or_default();
        (said, seen, middle(at))
    }

    fn asked(title: &str, answer: Answer) -> (bool, Seen, (i32, i32)) {
        answered(title, answer, |ui, owner| {
            ask(ui, owner, title, "よろしいですか。", "はい", "いいえ")
        })
    }

    /// The question is a window of this program's, not a task dialog (whose
    /// first one starts DirectUI, TSU-81), and over its owner.
    fn is_ours(seen: &Seen, owner: (i32, i32)) {
        assert!(seen.found && !seen.stuck, "{seen:?}");
        assert!(
            seen.classes
                .iter()
                .all(|class| class == "Static" || class == "Button"),
            "{:?}",
            seen.classes
        );
        assert_eq!(seen.classes.len(), 3, "{:?}", seen.classes);
        let (a, b) = (seen.middle, owner);
        assert!(
            (a.0 - b.0).abs() <= 2 && (a.1 - b.1).abs() <= 2,
            "the question's middle {a:?}, its owner's {b:?}"
        );
        // The safe answer has the focus.
        assert_eq!(seen.focus, IDCANCEL);
    }

    #[test]
    fn a_question_is_answered_with_its_buttons_and_keys() {
        let (yes, seen, owner) = asked("tsubame test: yes", Answer::Click(ID_YES));
        is_ours(&seen, owner);
        assert!(yes);
        let (yes, seen, owner) = asked("tsubame test: no", Answer::Click(IDCANCEL as u16));
        is_ours(&seen, owner);
        assert!(!yes);
        let (yes, seen, _) = asked("tsubame test: escape", Answer::Key(VK_ESCAPE));
        assert!(seen.found && !seen.stuck && !yes, "{seen:?}");
        let (yes, seen, _) = asked("tsubame test: enter", Answer::Key(VK_RETURN));
        assert!(seen.found && !seen.stuck && !yes, "{seen:?}");
    }

    #[test]
    fn a_message_is_closed_with_its_button() {
        let title = "tsubame test: message";
        let (_, seen, _) = answered(title, Answer::Click(IDCANCEL as u16), |ui, owner| {
            tell(ui, owner, title, "できませんでした。");
            true
        });
        assert!(seen.found && !seen.stuck, "{seen:?}");
        assert_eq!(seen.classes, ["Static", "Button"]);
        assert_eq!(seen.focus, IDCANCEL);
    }
}
