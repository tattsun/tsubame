//! The word registration window, also used to change an entry of the
//! dictionary tool.
//!
//! Registering keeps the window open with the fields emptied, for the next
//! word, as Microsoft IME's does.

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
    CBS_DROPDOWNLIST, DS_CENTER, DS_MODALFRAME, ES_AUTOHSCROLL, EndDialog, IDCANCEL, IDOK,
    SendMessageW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_CONTROLPARENT,
    WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use tsubame_core::UserEntry;
use tsubame_settings::host::HostError;
use tsubame_settings::text::{self, T};
use tsubame_settings::word::{
    DEFAULT_POS, FormError, POS_CHOICES, RegisterError, Registered, WordForm,
};

use super::dialog::{self, BUTTON, COMBOBOX, EDIT, Handler, STATIC, Template};
use super::{Ui, focus, item, set_text, text_of, wide};

const MARGIN: i16 = 7;
const FIELD: i16 = 190;
const BUTTON_HEIGHT: i16 = 14;
const MIN_BUTTON_WIDTH: i16 = 50;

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
        let labels = [T::WordLabel, T::ReadingLabel, T::PosLabel, T::CommentLabel];
        let label_width = labels.iter().map(|l| m.width(ui.t(*l))).max().unwrap_or(40);
        let x = MARGIN + label_width + 4;
        let field = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32;
        let mut y = MARGIN;
        // A label first, then its field: the label is the field's
        // accessible name, and its access key moves to the field.
        t.add(
            STATIC,
            ui.t(T::WordLabel),
            0,
            label_style(),
            MARGIN,
            y + 3,
            label_width,
            8,
        );
        t.add(EDIT, &self.form.word, ID_WORD, field, x, y, FIELD, 14);
        y += 14 + 4;
        t.add(
            STATIC,
            ui.t(T::ReadingLabel),
            0,
            label_style(),
            MARGIN,
            y + 3,
            label_width,
            8,
        );
        t.add(EDIT, &self.form.reading, ID_READING, field, x, y, FIELD, 14);
        y += 14 + 2;
        let hint = ui.t(T::ReadingHint);
        let h = m.height(hint, FIELD);
        t.add(STATIC, hint, 0, label_style() | SS_NOPREFIX, x, y, FIELD, h);
        y += h + 4;
        t.add(
            STATIC,
            ui.t(T::PosLabel),
            0,
            label_style(),
            MARGIN,
            y + 3,
            label_width,
            8,
        );
        t.add(
            COMBOBOX,
            "",
            ID_POS,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
            x,
            y,
            FIELD / 2 + 20,
            160,
        );
        y += 14 + 4;
        t.add(
            STATIC,
            ui.t(T::CommentLabel),
            0,
            label_style(),
            MARGIN,
            y + 3,
            label_width,
            8,
        );
        t.add(EDIT, &self.form.comment, ID_COMMENT, field, x, y, FIELD, 14);
        y += 14 + 4;
        // Room for the longest message the window gives.
        let messages = [
            ui.t(T::AlreadyRegistered),
            ui.t(T::PosUnknownNote),
            text::form_error(ui.lang, FormError::TooLong),
            text::form_error(ui.lang, FormError::ReadingCommentMarker),
            text::host_error(ui.lang, HostError::NotRunning),
            text::host_error(ui.lang, HostError::NoUserData),
        ];
        let h = messages
            .iter()
            .map(|s| m.height(s, FIELD))
            .max()
            .unwrap_or(16);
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
        y += h + 6;
        let right = x + FIELD;
        let ok_label = ui.t(ok);
        let cancel_label = ui.t(match self.purpose {
            Purpose::Register => T::Close,
            Purpose::Change => T::Cancel,
        });
        let cancel_width = m.width(cancel_label).max(MIN_BUTTON_WIDTH);
        let ok_width = m.width(ok_label).max(MIN_BUTTON_WIDTH);
        if matches!(self.purpose, Purpose::Register) {
            let label = ui.t(T::OpenDictionary);
            t.add(
                BUTTON,
                label,
                ID_DICTIONARY,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                MARGIN,
                y,
                m.width(label).max(MIN_BUTTON_WIDTH),
                BUTTON_HEIGHT,
            );
        }
        t.add(
            BUTTON,
            ok_label,
            IDOK as u16,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            right - cancel_width - 4 - ok_width,
            y,
            ok_width,
            BUTTON_HEIGHT,
        );
        t.add(
            BUTTON,
            cancel_label,
            IDCANCEL as u16,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            right - cancel_width,
            y,
            cancel_width,
            BUTTON_HEIGHT,
        );
        y += BUTTON_HEIGHT + MARGIN;
        t.cx = right + MARGIN;
        t.cy = y;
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
