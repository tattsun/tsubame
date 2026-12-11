//! The settings window: the pages of `tsubame_settings::settings::PAGES`
//! under a row of tabs, their groups, one control per item, taking effect
//! as they are changed.
//!
//! All pages' controls are in the one dialog, in the same place; those of
//! the pages not chosen are hidden. The tab control is only the row of
//! tabs, above the pages, so nothing overlaps it: the controls lie on the
//! dialog's own background, in the light and the dark look alike.
//!
//! Ctrl+Tab and Ctrl+Shift+Tab (and Ctrl+PageDown and Ctrl+PageUp) change
//! the tab, as in Windows' property sheets. The dialog manager's own loop
//! runs a modal dialog, so the keys are seen through a message filter hook
//! of this thread (`WH_MSGFILTER`), which Windows calls for the messages
//! of that loop before the dialog manager handles them.

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Controls::{
    NMHDR, TCIF_TEXT, TCITEMW, TCM_GETCURSEL, TCM_GETITEMCOUNT, TCM_INSERTITEMW, TCM_SETCURFOCUS,
    TCN_SELCHANGE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_NEXT, VK_PRIOR, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_AUTOCHECKBOX, BS_GROUPBOX, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL,
    CBN_SELCHANGE, CBS_DROPDOWNLIST, CallNextHookEx, DS_CENTER, DS_MODALFRAME, ES_AUTOHSCROLL,
    ES_READONLY, GA_ROOT, GetAncestor, GetClassNameW, GetDlgItem, IDCANCEL, IsWindowVisible,
    KillTimer, MSG, MSGF_DIALOGBOX, SW_HIDE, SW_SHOW, SendMessageW, SetTimer, SetWindowsHookExW,
    ShowWindow, UnhookWindowsHookEx, WH_MSGFILTER, WM_KEYDOWN, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_CLIPSIBLINGS, WS_EX_APPWINDOW, WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use tsubame_settings::settings::{Action, Item, LaneSummary, PAGES, Settings};
use tsubame_settings::table::Table;
use tsubame_settings::text::{self, T};
use tsubame_settings::word::WordForm;

use super::dialog::{self, BUTTON, COMBOBOX, EDIT, Handler, STATIC, TAB, Template};
use super::{Single, Ui, ask, checked, enable, item, set_checked, set_text, tell, wide};

/// Width of the content, in dialog units.
const WIDTH: i16 = 300;
const MARGIN: i16 = 7;
/// Inside a group box: room for its title above, and the inner margin.
const GROUP_TOP: i16 = 12;
const GROUP_SIDE: i16 = 7;
const BUTTON_HEIGHT: i16 = 14;
const MIN_BUTTON_WIDTH: i16 = 50;

/// The row of tabs: the height of one line of text and room around it.
const TABS_HEIGHT: i16 = 15;

const ID_ERROR: u16 = 90;
const ID_NEURAL_STATE: u16 = 91;
const ID_FETCH_COMMAND: u16 = 92;
const ID_TABS: u16 = 93;
const FIRST_ITEM: u16 = 100;
/// Labels and group boxes get identifiers from here, so that a page can
/// show and hide them.
const FIRST_LABEL: u16 = 300;
const REFRESH_TIMER: usize = 1;

/// A control that shows an item.
#[derive(Debug, Clone, Copy)]
struct Shown {
    id: u16,
    item: Item,
}

struct Window {
    settings: Settings,
    shown: Vec<Shown>,
    /// The identifiers of each page's controls.
    pages: Vec<Vec<u16>>,
}

pub fn show(ui: &Ui) {
    let Some(_single) = Single::claim("main", ui.t(T::SettingsTitle)) else {
        return;
    };
    let mut window = Window {
        settings: Settings::new(),
        shown: Vec::new(),
        pages: Vec::new(),
    };
    window.refresh(ui);
    let how_to = matches!(window.settings.lane(), LaneSummary::NoModel)
        || window
            .settings
            .neural()
            .is_some_and(|n| n.state == tsubame_ipc::proto::NeuralState::WrongModel);
    let template = window.template(ui, how_to);
    // SAFETY: a hook of this thread only, removed before returning; the
    // procedure touches nothing but the message it is shown.
    let hook = unsafe {
        SetWindowsHookExW(
            WH_MSGFILTER,
            Some(next_tab_key),
            core::ptr::null_mut(),
            GetCurrentThreadId(),
        )
    };
    dialog::run(ui, &template, core::ptr::null_mut(), &mut window);
    if !hook.is_null() {
        // SAFETY: the hook set above, removed once.
        unsafe { UnhookWindowsHookEx(hook) };
    }
}

/// The message filter hook: Ctrl+Tab and its companions change the tab of
/// the settings window that has the keyboard. Any other message, and these
/// keys in any other dialog of this thread (word registration, a message
/// box), go on as usual.
unsafe extern "system" fn next_tab_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == MSGF_DIALOGBOX as i32 && lparam != 0 {
        // SAFETY: for WH_MSGFILTER, lparam points to the message, valid
        // for the call.
        let message = unsafe { &*(lparam as *const MSG) };
        // SAFETY: plain queries of this thread's keyboard state and
        // windows; messages to a control of this thread.
        if message.message == WM_KEYDOWN && unsafe { GetKeyState(i32::from(VK_CONTROL)) } < 0 {
            let back = match message.wParam as u16 {
                VK_TAB => Some(unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0),
                VK_NEXT => Some(false),
                VK_PRIOR => Some(true),
                _ => None,
            };
            if let Some(back) = back {
                let dialog = unsafe { GetAncestor(message.hwnd, GA_ROOT) };
                let tabs = unsafe { GetDlgItem(dialog, i32::from(ID_TABS)) };
                if is_tab_control(tabs) {
                    let count = unsafe { SendMessageW(tabs, TCM_GETITEMCOUNT, 0, 0) };
                    let current = unsafe { SendMessageW(tabs, TCM_GETCURSEL, 0, 0) };
                    if count > 0 && (0..count).contains(&current) {
                        let next = if back {
                            (current + count - 1) % count
                        } else {
                            (current + 1) % count
                        };
                        // Moving the focus to a tab chooses it; the tab
                        // control tells the dialog, which shows the page.
                        unsafe { SendMessageW(tabs, TCM_SETCURFOCUS, next as usize, 0) };
                        // The focus may have been on a control of the page
                        // that is hidden now.
                        let focus = unsafe { GetFocus() };
                        if focus.is_null() || unsafe { IsWindowVisible(focus) } == 0 {
                            unsafe { SetFocus(tabs) };
                        }
                        return 1;
                    }
                }
            }
        }
    }
    // SAFETY: passing the message on, as every hook must.
    unsafe { CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam) }
}

/// Whether `control` is a tab control: the settings window's row of tabs,
/// not a control of another dialog that has the same identifier.
fn is_tab_control(control: HWND) -> bool {
    if control.is_null() {
        return false;
    }
    let mut class = [0u16; 32];
    // SAFETY: the buffer is valid for its length.
    let len = unsafe { GetClassNameW(control, class.as_mut_ptr(), class.len() as i32) };
    let expected: Vec<u16> = "SysTabControl32".encode_utf16().collect();
    usize::try_from(len).is_ok_and(|len| class[..len.min(class.len())] == expected[..])
}

fn label_style() -> u32 {
    WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX
}

impl Window {
    fn template(&mut self, ui: &Ui, how_to: bool) -> Template {
        let m = &ui.metrics;
        let mut t = Template::new(
            ui.t(T::SettingsTitle),
            WS_POPUP
                | WS_CAPTION
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | DS_MODALFRAME as u32
                | DS_CENTER as u32,
            WS_EX_APPWINDOW | WS_EX_CONTROLPARENT,
        );
        let inner_x = MARGIN + GROUP_SIDE;
        let inner = WIDTH - 2 * GROUP_SIDE;
        let mut y = MARGIN;
        let tabs = PAGES.len() > 1;
        if tabs {
            // The tabs' names are added in `init`; the control's own text
            // is its accessible name.
            t.add(
                TAB,
                ui.t(T::Pages),
                ID_TABS,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPSIBLINGS,
                MARGIN,
                y,
                WIDTH,
                TABS_HEIGHT,
            );
            y += TABS_HEIGHT + 4;
        }
        let pages_top = y;
        let mut pages_bottom = y;
        let mut next_id = FIRST_ITEM;
        let mut next_label = FIRST_LABEL;
        for (index, page) in PAGES.iter().enumerate() {
            let first_control = t.controls.len();
            y = pages_top;
            for group in page.groups {
                let group_top = y;
                let boxed = t.add(
                    BUTTON,
                    ui.t(group.title),
                    0,
                    WS_CHILD | WS_VISIBLE | BS_GROUPBOX as u32,
                    MARGIN,
                    y,
                    WIDTH,
                    0,
                );
                y += GROUP_TOP;
                let mut row: Vec<(u16, &str, i16)> = Vec::new();
                let flush = |t: &mut Template, row: &mut Vec<(u16, &str, i16)>, y: &mut i16| {
                    if row.is_empty() {
                        return;
                    }
                    let mut x = inner_x;
                    for (id, label, width) in row.drain(..) {
                        if x > inner_x && x + width > inner_x + inner {
                            x = inner_x;
                            *y += BUTTON_HEIGHT + 4;
                        }
                        t.add(
                            BUTTON,
                            label,
                            id,
                            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                            x,
                            *y,
                            width,
                            BUTTON_HEIGHT,
                        );
                        x += width + 4;
                    }
                    *y += BUTTON_HEIGHT + 6;
                };
                for &item in group.items {
                    let id = next_id;
                    next_id += 1;
                    self.shown.push(Shown { id, item });
                    if !matches!(item, Item::Action(_)) {
                        flush(&mut t, &mut row, &mut y);
                    }
                    match item {
                        Item::Action(_) => {
                            let label = text::item_label(ui.lang, item);
                            row.push((id, label, m.width(label).max(MIN_BUTTON_WIDTH)));
                        }
                        Item::Count(_) => {
                            t.add(STATIC, "", id, label_style(), inner_x, y, inner, 8);
                            y += 8 + 5;
                        }
                        Item::Toggle(_) => {
                            let label = text::item_label(ui.lang, item);
                            t.add(
                                BUTTON,
                                label,
                                id,
                                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                                inner_x,
                                y,
                                (m.width(label) + 14).min(inner),
                                10,
                            );
                            y += 10 + 2;
                            if let Some(help) = text::item_help(ui.lang, item) {
                                let h = m.height(help, inner - 12);
                                t.add(
                                    STATIC,
                                    help,
                                    0,
                                    label_style(),
                                    inner_x + 12,
                                    y,
                                    inner - 12,
                                    h,
                                );
                                y += h + 6;
                            }
                        }
                        Item::Choice(_) => {
                            // The label first: it is the list's accessible
                            // name, and its access key moves to the list.
                            let label = text::item_label(ui.lang, item);
                            let label_width = m.width(label);
                            t.add(
                                STATIC,
                                label,
                                0,
                                WS_CHILD | WS_VISIBLE | SS_LEFT,
                                inner_x,
                                y + 3,
                                label_width,
                                8,
                            );
                            let x = inner_x + label_width + 4;
                            t.add(
                                COMBOBOX,
                                "",
                                id,
                                WS_CHILD
                                    | WS_VISIBLE
                                    | WS_TABSTOP
                                    | WS_VSCROLL
                                    | CBS_DROPDOWNLIST as u32,
                                x,
                                y,
                                (inner_x + inner - x).min(130),
                                80,
                            );
                            y += 14 + 3;
                            if let Some(help) = text::item_help(ui.lang, item) {
                                let h = m.height(help, inner);
                                t.add(STATIC, help, 0, label_style(), inner_x, y, inner, h);
                                y += h + 4;
                            }
                        }
                        Item::NeuralLane => {
                            let state = text::neural_state(ui.lang, self.settings.neural());
                            // Two lines: the longest state there is.
                            let h = m.height(&state, inner).max(16);
                            t.add(
                                STATIC,
                                &state,
                                ID_NEURAL_STATE,
                                label_style(),
                                inner_x,
                                y,
                                inner,
                                h,
                            );
                            y += h + 4;
                            if let Some(help) = text::item_help(ui.lang, item) {
                                let h = m.height(help, inner);
                                t.add(STATIC, help, 0, label_style(), inner_x, y, inner, h);
                                y += h + 4;
                            }
                            if how_to {
                                let help = ui.t(T::NeuralHowToGet);
                                let h = m.height(help, inner);
                                t.add(STATIC, help, 0, label_style(), inner_x, y, inner, h);
                                y += h + 3;
                                let dir = ui
                                    .install_dir
                                    .as_ref()
                                    .map(|d| d.display().to_string())
                                    .unwrap_or_else(|| "C:\\Program Files\\tsubame".to_string());
                                t.add(
                                    EDIT,
                                    &text::fetch_model_command(&dir),
                                    ID_FETCH_COMMAND,
                                    WS_CHILD
                                        | WS_VISIBLE
                                        | WS_TABSTOP
                                        | WS_BORDER
                                        | ES_READONLY as u32
                                        | ES_AUTOHSCROLL as u32,
                                    inner_x,
                                    y,
                                    inner,
                                    14,
                                );
                                y += 14 + 6;
                            }
                        }
                    }
                }
                flush(&mut t, &mut row, &mut y);
                y += 1;
                t.controls[boxed].cy = y - group_top;
                y += 6;
            }
            pages_bottom = pages_bottom.max(y);
            let mut ids = Vec::new();
            for control in &mut t.controls[first_control..] {
                if control.id == 0 {
                    control.id = next_label;
                    next_label += 1;
                }
                if index > 0 {
                    control.style &= !WS_VISIBLE;
                }
                ids.push(control.id);
            }
            self.pages.push(ids);
        }
        y = pages_bottom;
        // Why the values are missing, when they are: room for the longest
        // explanation there is.
        let longest = [
            tsubame_settings::host::HostError::NotRunning,
            tsubame_settings::host::HostError::NoUserData,
        ]
        .iter()
        .map(|e| m.height(text::host_error(ui.lang, *e), WIDTH))
        .max()
        .unwrap_or(16);
        t.add(
            STATIC,
            "",
            ID_ERROR,
            label_style(),
            MARGIN,
            y,
            WIDTH,
            longest,
        );
        y += longest + 4;
        let close = ui.t(T::Close);
        let width = m.width(close).max(MIN_BUTTON_WIDTH);
        t.add(
            BUTTON,
            close,
            IDCANCEL as u16,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            MARGIN + WIDTH - width,
            y,
            width,
            BUTTON_HEIGHT,
        );
        y += BUTTON_HEIGHT + MARGIN;
        t.cx = WIDTH + 2 * MARGIN;
        t.cy = y;
        t
    }

    fn refresh(&mut self, ui: &Ui) {
        match ui.host() {
            Ok(host) => {
                self.settings.refresh(&*host);
                if let Some(error) = self.settings.error() {
                    ui.after(error);
                }
            }
            Err(error) => {
                self.settings.unreachable(error);
                ui.after(error);
            }
        }
    }

    /// Makes the controls show the values.
    fn update(&self, ui: &Ui, dialog: HWND) {
        for shown in &self.shown {
            enable(dialog, shown.id, self.settings.enabled(shown.item));
            match shown.item {
                Item::Toggle(toggle) => {
                    set_checked(dialog, shown.id, self.settings.toggle(toggle) == Some(true));
                }
                Item::Choice(choice) => {
                    // -1: nothing shown, while the value is not known.
                    let index = self.settings.choice(choice).unwrap_or(usize::MAX);
                    // SAFETY: a combo box message.
                    unsafe { SendMessageW(item(dialog, shown.id), CB_SETCURSEL, index, 0) };
                }
                Item::Count(count) => {
                    set_text(
                        dialog,
                        shown.id,
                        &text::count(ui.lang, count, self.settings.count(count)),
                    );
                }
                Item::NeuralLane => {
                    set_text(
                        dialog,
                        ID_NEURAL_STATE,
                        &text::neural_state(ui.lang, self.settings.neural()),
                    );
                }
                Item::Action(_) => {}
            }
        }
        let error = self
            .settings
            .error()
            .map(|e| text::host_error(ui.lang, e))
            .unwrap_or("");
        set_text(dialog, ID_ERROR, error);
    }

    fn item(&self, id: u16) -> Option<Item> {
        self.shown.iter().find(|s| s.id == id).map(|s| s.item)
    }

    /// Shows the controls of one page and hides the others'.
    fn show_page(&self, dialog: HWND, chosen: usize) {
        for (index, ids) in self.pages.iter().enumerate() {
            let how = if index == chosen { SW_SHOW } else { SW_HIDE };
            for &id in ids {
                // SAFETY: a control of this dialog.
                unsafe { ShowWindow(item(dialog, id), how) };
            }
        }
    }
}

impl Handler for Window {
    fn init(&mut self, ui: &Ui, dialog: HWND) -> bool {
        if self.pages.len() > 1 {
            let tabs = item(dialog, ID_TABS);
            for (index, page) in PAGES.iter().enumerate() {
                let mut title = wide(ui.t(page.title));
                let tab = TCITEMW {
                    mask: TCIF_TEXT,
                    pszText: title.as_mut_ptr(),
                    ..Default::default()
                };
                // SAFETY: a tab control message with an item whose text
                // the control copies.
                unsafe { SendMessageW(tabs, TCM_INSERTITEMW, index, (&raw const tab) as isize) };
            }
        }
        for shown in &self.shown {
            let Item::Choice(choice) = shown.item else {
                continue;
            };
            let combo = item(dialog, shown.id);
            for value in choice.values() {
                let text = wide(text::choice_value(ui.lang, choice, value));
                // SAFETY: a combo box message with a NUL-terminated
                // string, which the control copies.
                unsafe { SendMessageW(combo, CB_ADDSTRING, 0, text.as_ptr() as isize) };
            }
        }
        self.update(ui, dialog);
        // SAFETY: a timer of this dialog, killed when it ends.
        unsafe { SetTimer(dialog, REFRESH_TIMER, 2000, None) };
        true
    }

    fn command(&mut self, ui: &Ui, dialog: HWND, id: u16, code: u16) -> bool {
        if i32::from(id) == IDCANCEL {
            // SAFETY: the timer set in `init`.
            unsafe { KillTimer(dialog, REFRESH_TIMER) };
            return false;
        }
        let Some(item) = self.item(id) else {
            return false;
        };
        match item {
            Item::Toggle(toggle) => {
                let on = checked(dialog, id);
                let result = match ui.host() {
                    Ok(host) => self.settings.set(&*host, toggle, on),
                    Err(error) => Err(error),
                };
                if let Err(error) = result {
                    ui.after(error);
                    self.refresh(ui);
                }
            }
            Item::Choice(choice) => {
                // A list tells of its focus and of opening too.
                if u32::from(code) != CBN_SELCHANGE {
                    return true;
                }
                // SAFETY: a combo box message.
                let index = unsafe { SendMessageW(super::item(dialog, id), CB_GETCURSEL, 0, 0) };
                if let Ok(index) = usize::try_from(index) {
                    let result = match ui.host() {
                        Ok(host) => self.settings.choose(&*host, choice, index),
                        Err(error) => Err(error),
                    };
                    if let Err(error) = result {
                        ui.after(error);
                        self.refresh(ui);
                    }
                }
            }
            Item::Action(action @ (Action::ClearLearning | Action::ClearHistory)) => {
                let question = Settings::confirmation(action)
                    .map(|t| ui.t(t))
                    .unwrap_or("");
                if ask(
                    ui,
                    dialog,
                    ui.t(T::SettingsTitle),
                    question,
                    ui.t(T::Yes),
                    ui.t(T::No),
                ) {
                    let result = match ui.host() {
                        Ok(host) => self.settings.run(&*host, action),
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(()) => tell(
                            ui,
                            dialog,
                            ui.t(T::SettingsTitle),
                            Settings::done(action).map(|t| ui.t(t)).unwrap_or(""),
                        ),
                        Err(error) => {
                            ui.after(error);
                            tell(
                                ui,
                                dialog,
                                ui.t(T::SettingsTitle),
                                text::host_error(ui.lang, error),
                            );
                        }
                    }
                }
            }
            Item::Action(Action::RomajiTable) => {
                super::table::show(ui, dialog, Table::Romaji, None);
                self.refresh(ui);
            }
            Item::Action(Action::KeyTable) => {
                super::table::show(ui, dialog, Table::Keys, None);
                self.refresh(ui);
            }
            Item::Action(Action::AddWord) => {
                super::word::show(ui, dialog, WordForm::default());
                self.refresh(ui);
            }
            Item::Action(Action::OpenDictionary) => {
                super::dictionary::show(ui, dialog);
                self.refresh(ui);
            }
            Item::Action(Action::ImportDictionary) => {
                super::import::show(ui, dialog, None);
                self.refresh(ui);
            }
            Item::Count(_) | Item::NeuralLane => {}
        }
        self.update(ui, dialog);
        true
    }

    fn notify(&mut self, _ui: &Ui, dialog: HWND, header: &NMHDR, _lparam: isize) -> Option<isize> {
        if header.idFrom != usize::from(ID_TABS) || header.code != TCN_SELCHANGE {
            return None;
        }
        // SAFETY: a tab control message.
        let chosen = unsafe { SendMessageW(header.hwndFrom, TCM_GETCURSEL, 0, 0) };
        if let Ok(chosen) = usize::try_from(chosen) {
            self.show_page(dialog, chosen);
        }
        Some(0)
    }

    fn timer(&mut self, ui: &Ui, dialog: HWND, id: usize) {
        if id == REFRESH_TIMER {
            self.refresh(ui);
            self.update(ui, dialog);
        }
    }

    fn activated(&mut self, ui: &Ui, dialog: HWND) {
        self.refresh(ui);
        self.update(ui, dialog);
    }
}
