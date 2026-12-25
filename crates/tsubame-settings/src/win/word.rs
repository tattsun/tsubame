//! The word registration window, also used to change an entry of the
//! dictionary tool.
//!
//! Registering keeps the window open with the fields emptied, for the next
//! word.

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, CBS_DROPDOWNLIST, DS_CENTER,
    DS_MODALFRAME, ES_AUTOHSCROLL, EndDialog, IDCANCEL, IDOK, SendMessageW, WS_CAPTION, WS_CHILD,
    WS_EX_APPWINDOW, WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};

use tsubame_core::UserEntry;
use tsubame_settings::host::HostError;
use tsubame_settings::text::{self, T};
use tsubame_settings::word::{
    DEFAULT_POS, FormError, POS_CHOICES, RegisterError, Registered, WordForm,
};

use super::dialog::{self, COMBOBOX, EDIT, Handler, Look, PADDING, STATIC, Template, add_footer};
use super::look::TextKind;
use super::{Ui, focus, item, set_text, text_of, wide};

/// The width of the fields, in pixels at 96 DPI.
const FIELD: i32 = 360;

const ID_WORD: u16 = 101;
const ID_READING: u16 = 102;
const ID_POS: u16 = 103;
const ID_COMMENT: u16 = 104;
const ID_STATUS: u16 = 105;
const ID_DICTIONARY: u16 = 106;

/// Registering a new word, or changing an entry (which the caller then
/// does).
#[derive(Debug)]
enum Purpose {
    Register,
    Change,
}

struct Window {
    purpose: Purpose,
    form: WordForm,
    choices: Vec<String>,
    /// The entry the user confirmed, for `Purpose::Change`.
    result: Option<UserEntry>,
}

/// Shows the registration window, filled in with `form`.
pub fn show(ui: &Ui, owner: HWND, form: WordForm) {
    let mut window = Window::new(Purpose::Register, form);
    let template = window.template(ui, owner.is_null());
    dialog::run(ui, &template, owner, &mut window);
}

/// Asks for the new version of `entry`; `None` if the user cancelled.
pub fn change(ui: &Ui, owner: HWND, entry: &UserEntry) -> Option<UserEntry> {
    let form = WordForm {
        word: entry.word.clone(),
        reading: entry.reading.clone(),
        pos: entry.pos.clone(),
        comment: entry.comment.clone(),
    };
    let mut window = Window::new(Purpose::Change, form);
    let template = window.template(ui, false);
    dialog::run(ui, &template, owner, &mut window);
    window.result
}

fn label_style() -> u32 {
    WS_CHILD | WS_VISIBLE | SS_LEFT
}

impl Window {
    fn new(purpose: Purpose, mut form: WordForm) -> Window {
        if form.pos.is_empty() {
            form.pos = DEFAULT_POS.to_string();
        }
        let mut choices: Vec<String> = POS_CHOICES.iter().map(|p| p.to_string()).collect();
        if !choices.contains(&form.pos) {
            // A name from an imported file that is not in the list.
            choices.push(form.pos.clone());
        }
        Window {
            purpose,
            form,
            choices,
            result: None,
        }
    }

    fn template(&self, ui: &Ui, own_window: bool) -> Template {
        let m = &ui.metrics;
        let (title, ok) = match self.purpose {
            Purpose::Register => (T::WordTitle, T::Register),
            Purpose::Change => (T::EditTitle, T::ChangeButton),
        };
        let mut t = Template::new(
            ui.t(title),
            WS_POPUP
                | WS_CAPTION
                | WS_SYSMENU
                | DS_MODALFRAME as u32
                | DS_CENTER as u32
                | if own_window { WS_MINIMIZEBOX } else { 0 },
            WS_EX_CONTROLPARENT | if own_window { WS_EX_APPWINDOW } else { 0 },
        );
        t.cx = FIELD + 2 * PADDING;
        let x = PADDING;
        let field = WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32;
        let height = m.control_height();
        let line = m.line(TextKind::Body);
        let mut y = PADDING;
        // Each label above its field, and before it: the label is the
        // field's accessible name, and its access key moves to the field.
        let header = |t: &mut Template, y: &mut i32, label: T| {
            t.add(STATIC, ui.t(label), 0, label_style(), x, *y, FIELD, line);
            *y += line + 8;
        };
        header(&mut t, &mut y, T::WordLabel);
        // The fields are filled in `init`, not here: what they hold may
        // come from another program or a file, and a template is no place
        // for text from outside (dialog.rs, `Template::build`).
        t.add(EDIT, "", ID_WORD, field, x, y, FIELD, height);
        y += height + 16;
        header(&mut t, &mut y, T::ReadingLabel);
        t.add(EDIT, "", ID_READING, field, x, y, FIELD, height);
        y += height + 4;
        let hint = ui.t(T::ReadingHint);
        let h = m.height(TextKind::Help, hint, FIELD);
        let at = t.add(STATIC, hint, 0, label_style() | SS_NOPREFIX, x, y, FIELD, h);
        t.controls[at].look = Look::Text(TextKind::Help);
        y += h + 16;
        header(&mut t, &mut y, T::PosLabel);
        let pos_width = self
            .choices
            .iter()
            .map(|c| m.width(TextKind::Body, c) + 11 + 32 + 4)
            .max()
            .unwrap_or(160)
            .clamp(200, FIELD);
        t.add(
            COMBOBOX,
            "",
            ID_POS,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
            x,
            y,
            pos_width,
            height,
        );
        y += height + 16;
        header(&mut t, &mut y, T::CommentLabel);
        t.add(EDIT, "", ID_COMMENT, field, x, y, FIELD, height);
        y += height + 12;
        // Room for the longest message the window gives.
        let messages = [
            ui.t(T::AlreadyRegistered),
            ui.t(T::PosUnknownNote),
            text::form_error(ui.lang, FormError::TooLong),
            text::form_error(ui.lang, FormError::ReadingCommentMarker),
            text::host_error(ui.lang, HostError::NotRunning),
            text::host_error(ui.lang, HostError::NoUserData),
            text::host_error(ui.lang, HostError::Installing),
        ];
        let h = messages
            .iter()
            .map(|s| m.height(TextKind::Body, s, FIELD))
            .max()
            .unwrap_or(40);
        t.add(
            STATIC,
            "",
            ID_STATUS,
            label_style() | SS_NOPREFIX,
            x,
            y,
            FIELD,
            h,
        );
        y += h + PADDING - 12;
        let ok_label = ui.t(ok);
        let cancel_label = ui.t(match self.purpose {
            Purpose::Register => T::Close,
            Purpose::Change => T::Cancel,
        });
        let open = ui.t(T::OpenDictionary);
        let left: &[_] = match self.purpose {
            Purpose::Register => &[(ID_DICTIONARY, open, false)],
            Purpose::Change => &[],
        };
        let right = [
            (IDOK as u16, ok_label, true),
            (IDCANCEL as u16, cancel_label, false),
        ];
        t.cy = add_footer(&mut t, m, y, left, &right);
        t
    }

    /// The form as the user has filled it in.
    fn read(&mut self, dialog: HWND) {
        self.form.word = text_of(dialog, ID_WORD);
        self.form.reading = text_of(dialog, ID_READING);
        self.form.comment = text_of(dialog, ID_COMMENT);
        // SAFETY: a combo box message.
        let index = unsafe { SendMessageW(item(dialog, ID_POS), CB_GETCURSEL, 0, 0) };
        if let Some(pos) = usize::try_from(index)
            .ok()
            .and_then(|i| self.choices.get(i))
        {
            self.form.pos = pos.clone();
        }
    }

    fn field_of(error: FormError) -> u16 {
        match error {
            FormError::NoWord | FormError::ControlCharacter | FormError::TooLong => ID_WORD,
            FormError::NoReading
            | FormError::ReadingNotTypable
            | FormError::ReadingCommentMarker => ID_READING,
        }
    }
}

impl Handler for Window {
    fn init(&mut self, _ui: &Ui, dialog: HWND) -> bool {
        set_text(dialog, ID_WORD, &self.form.word);
        set_text(dialog, ID_READING, &self.form.reading);
        set_text(dialog, ID_COMMENT, &self.form.comment);
        let combo = item(dialog, ID_POS);
        for choice in &self.choices {
            let text = wide(choice);
            // SAFETY: a combo box message with a NUL-terminated string,
            // which the control copies.
            unsafe { SendMessageW(combo, CB_ADDSTRING, 0, text.as_ptr() as isize) };
        }
        let selected = self
            .choices
            .iter()
            .position(|c| *c == self.form.pos)
            .unwrap_or(0);
        // SAFETY: a combo box message.
        unsafe { SendMessageW(combo, CB_SETCURSEL, selected, 0) };
        // With a word from the selection, the reading is what is missing.
        if !self.form.word.is_empty() && self.form.reading.is_empty() {
            focus(dialog, ID_READING);
        } else {
            focus(dialog, ID_WORD);
        }
        false
    }

    fn command(&mut self, ui: &Ui, dialog: HWND, id: u16, code: u16) -> bool {
        match (id, u32::from(code)) {
            (ID_POS, CBN_SELCHANGE) => {
                self.read(dialog);
                let note = if self.form.pos_is_known() {
                    ""
                } else {
                    ui.t(T::PosUnknownNote)
                };
                set_text(dialog, ID_STATUS, note);
                true
            }
            (ID_DICTIONARY, _) => {
                super::dictionary::show(ui, dialog);
                true
            }
            (id, _) if i32::from(id) == IDOK => {
                self.read(dialog);
                match self.purpose {
                    Purpose::Change => match self.form.entry() {
                        Ok(entry) => {
                            self.result = Some(entry);
                            // SAFETY: the dialog this handler serves.
                            unsafe { EndDialog(dialog, IDOK as isize) };
                        }
                        Err(error) => {
                            set_text(dialog, ID_STATUS, text::form_error(ui.lang, error));
                            focus(dialog, Self::field_of(error));
                        }
                    },
                    Purpose::Register => {
                        let result = match ui.host() {
                            Ok(host) => self.form.register(&*host),
                            Err(error) => Err(RegisterError::Host(error)),
                        };
                        match result {
                            Ok(Registered::Added) => {
                                set_text(dialog, ID_STATUS, ui.t(T::Registered));
                                for field in [ID_WORD, ID_READING, ID_COMMENT] {
                                    set_text(dialog, field, "");
                                }
                                focus(dialog, ID_WORD);
                            }
                            Ok(Registered::AlreadyThere) => {
                                set_text(dialog, ID_STATUS, ui.t(T::AlreadyRegistered));
                            }
                            Err(RegisterError::Form(error)) => {
                                set_text(dialog, ID_STATUS, text::form_error(ui.lang, error));
                                focus(dialog, Self::field_of(error));
                            }
                            Err(RegisterError::Host(error)) => {
                                ui.after(error);
                                set_text(dialog, ID_STATUS, text::host_error(ui.lang, error));
                            }
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }
}
