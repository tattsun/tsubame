//! The settings window, as Windows 11's Settings looks: the pages of
//! `tsubame_settings::settings::PAGES` in a list on the left; on the right
//! the page chosen, its title, its groups, and a card per item with the
//! item's control at its right. Changes take effect as they are made.
//!
//! All pages' controls are in the one dialog, in the same place; those of
//! the pages not chosen are hidden. The page scrolls when the display is
//! too small for it. The list of pages is a list box drawn here; a label
//! before it, of no size, gives it its accessible name.
//!
//! Ctrl+Tab and Ctrl+Shift+Tab (and Ctrl+PageDown and Ctrl+PageUp) choose
//! the next or the previous page, as they change the tab of Windows'
//! property sheets. The dialog manager's own loop runs a modal dialog, so
//! the keys are seen through a message filter hook of this thread
//! (`WH_MSGFILTER`), which Windows calls for the messages of that loop
//! before the dialog manager handles them.

use std::cell::Cell;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_NEXT, VK_PRIOR, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_AUTOCHECKBOX, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE,
    CBS_DROPDOWNLIST, CallNextHookEx, DS_CENTER, DS_MODALFRAME, ES_AUTOHSCROLL, ES_READONLY,
    EndDialog, GA_ROOT, GetAncestor, GetClassNameW, GetDlgItem, IDCANCEL, IsWindowVisible,
    KillTimer, LB_ADDSTRING, LB_GETCOUNT, LB_GETCURSEL, LB_SETCURSEL, LBN_SELCHANGE,
    LBS_HASSTRINGS, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LBS_OWNERDRAWFIXED, MSG, MSGF_DIALOGBOX,
    SW_HIDE, SW_SHOW, SendMessageW, SetTimer, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx,
    WH_MSGFILTER, WM_COMMAND, WM_KEYDOWN, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW,
    WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use tsubame_settings::learned::List;
use tsubame_settings::settings::{
    Action, Choice, Count, Item, LaneSummary, PAGES, Safety, Settings, Toggle,
};
use tsubame_settings::table::Table;
use tsubame_settings::text::{self, T};
use tsubame_settings::updating::Now;
use tsubame_settings::word::WordForm;

use super::dialog::{self, BUTTON, COMBOBOX, EDIT, Handler, LIST_BOX, Look, STATIC, Template};
use super::look::{CARD_ICON, CARD_PAD, NAV_ITEM, SWITCH_WIDTH, TextKind};
use super::replaced::{Own, VERSION};
use super::{Single, Ui, ask, checked, enable, item, set_checked, set_text, tell, wide};

/// The client area's width, and the list of pages', in pixels at 96 DPI.
const WIDTH: i32 = 880;
const NAV_WIDTH: i32 = 280;
const CONTENT_LEFT: i32 = NAV_WIDTH + 20;
const CONTENT_RIGHT: i32 = WIDTH - 28;
const TOP: i32 = 20;
const CARD_GAP: i32 = 4;
const BOTTOM: i32 = 24;

const ID_ERROR: u16 = 90;
const ID_NEURAL_STATE: u16 = 91;
const ID_FETCH_COMMAND: u16 = 92;
const ID_NAV: u16 = 93;
const ID_NAV_LABEL: u16 = 94;
const ID_UPDATE_STATE: u16 = 95;
const FIRST_ITEM: u16 = 100;
/// Labels get identifiers from here, so that a page can show and hide
/// them.
const FIRST_LABEL: u16 = 300;
const REFRESH_TIMER: usize = 1;
/// How often the values are read again, in milliseconds, and while the
/// updater runs.
const REFRESH: u32 = 2000;
const REFRESH_RUN: u32 = 1000;

/// One icon per page of `PAGES`, from Segoe Fluent Icons (Segoe MDL2
/// Assets on Windows 10, which has the same code points).
const PAGE_ICONS: &[char] = &[
    '\u{E713}', // Setting
    '\u{E765}', // KeyboardClassic
    '\u{E8D2}', // Font
    '\u{EA80}', // Lightbulb
    '\u{E82D}', // Dictionary
    '\u{E7BE}', // Education
    '\u{EA18}', // Shield
    '\u{E99A}', // Robot
    '\u{E895}', // Sync
];

fn item_icon(item: Item) -> char {
    match item {
        Item::Choice(Choice::InputMethod) => '\u{E8C1}', // Characters
        Item::Action(Action::RomajiTable | Action::KeyTable) => '\u{E8A5}', // Document
        Item::Toggle(Toggle::PrivateMode) => '\u{E727}', // InPrivate
        Item::Choice(Choice::KeyPreset) => '\u{E765}',   // KeyboardClassic
        Item::Toggle(Toggle::LiveConversion) => '\u{E945}', // LightningBolt
        Item::Choice(Choice::LivePreset) => '\u{E823}',  // Recent
        Item::Choice(Choice::LiveEnter) => '\u{E751}',   // ReturnKey
        Item::Toggle(Toggle::LiveUnsure) => '\u{E7C1}',  // Flag
        Item::Toggle(Toggle::Suggest) | Item::Choice(Choice::SuggestCount) => '\u{E8FD}', // BulletedList
        Item::Choice(Choice::SuggestMinChars) => '\u{E8D2}',                              // Font
        Item::Toggle(Toggle::SuggestHistory) | Item::Count(Count::History) => '\u{E81C}', // History
        Item::Toggle(Toggle::SuggestDictionary) | Item::Count(Count::Entries) => '\u{E82D}', // Dictionary
        Item::Action(Action::ClearHistory | Action::ClearLearning) => '\u{E74D}', // Delete
        Item::Action(Action::AddWord) => '\u{E710}',                              // Add
        Item::Action(Action::OpenDictionary) => '\u{E8F1}',                       // Library
        Item::Action(Action::ImportDictionary) => '\u{E8B5}',                     // Import
        Item::Toggle(Toggle::Learning) | Item::Count(Count::Lessons) => '\u{E7BE}', // Education
        Item::NeuralLane => '\u{E99A}',                                           // Robot
        Item::Updates => '\u{E895}',                                              // Sync
        Item::UpdateStatus => '\u{E946}',                                         // Info
        Item::Action(Action::CheckForUpdates) => '\u{E72C}',                      // Refresh
        Item::Learned => '\u{E7BE}',                                              // Education
        Item::Action(Action::ShowLearned(List::Spellings)) => '\u{E8FD}',         // BulletedList
        Item::Action(Action::ShowLearned(List::Words)) => '\u{E8C1}',             // Characters
        Item::Action(Action::ShowLearned(List::History)) => '\u{E81C}',           // History
        Item::Safety(Safety::Model) => '\u{E99A}',                                // Robot
        Item::Safety(Safety::Network) => '\u{E774}',                              // Globe
        Item::Safety(Safety::Private) => '\u{E727}',                              // InPrivate
        Item::Safety(Safety::Sandboxed) => '\u{E72E}',                            // Lock
        Item::Safety(Safety::Storage) | Item::Action(Action::OpenDataFolder) => '\u{E8B7}', // Folder
    }
}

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
    /// Whether Windows has started the check asked for.
    asked: Option<Receiver<Result<(), String>>>,
    /// How often the values are read: [`REFRESH`] or [`REFRESH_RUN`].
    pace: Cell<u32>,
    /// Whether the focus was taken from *Check now*, which waits, and is
    /// to be given back.
    focus_waits: Cell<bool>,
    /// This is the one settings window, until an update has replaced the
    /// program: then the next one opened is of the new version, and this
    /// one closes when that one is there.
    single: Option<Single>,
}

pub fn show(ui: &Ui) {
    let Some(single) = Single::claim("main", ui.t(T::SettingsTitle)) else {
        return;
    };
    let mut window = Window {
        settings: Settings::new(),
        shown: Vec::new(),
        pages: Vec::new(),
        asked: None,
        pace: Cell::new(REFRESH),
        focus_waits: Cell::new(false),
        single: Some(single),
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
            Some(next_page_key),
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

/// The message filter hook: Ctrl+Tab and its companions choose another
/// page of the settings window that has the keyboard. Any other message,
/// and these keys in any other dialog of this thread (word registration, a
/// message box), go on as usual.
unsafe extern "system" fn next_page_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
                let nav = unsafe { GetDlgItem(dialog, i32::from(ID_NAV)) };
                if is_list_box(nav) {
                    let count = unsafe { SendMessageW(nav, LB_GETCOUNT, 0, 0) };
                    let current = unsafe { SendMessageW(nav, LB_GETCURSEL, 0, 0) };
                    if count > 0 && (0..count).contains(&current) {
                        let next = if back {
                            (current + count - 1) % count
                        } else {
                            (current + 1) % count
                        };
                        // As a click on the page's name: chosen, and the
                        // dialog told.
                        unsafe {
                            SendMessageW(nav, LB_SETCURSEL, next as usize, 0);
                            SendMessageW(
                                dialog,
                                WM_COMMAND,
                                (usize::from(ID_NAV)) | ((LBN_SELCHANGE as usize) << 16),
                                nav as LPARAM,
                            );
                        }
                        // The focus may have been on a control of the page
                        // that is hidden now.
                        let focus = unsafe { GetFocus() };
                        if focus.is_null() || unsafe { IsWindowVisible(focus) } == 0 {
                            unsafe { SetFocus(nav) };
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

/// Whether `control` is a list box: the settings window's list of pages,
/// not a control of another dialog that has the same identifier.
fn is_list_box(control: HWND) -> bool {
    if control.is_null() {
        return false;
    }
    let mut class = [0u16; 32];
    // SAFETY: the buffer is valid for its length.
    let len = unsafe { GetClassNameW(control, class.as_mut_ptr(), class.len() as i32) };
    let expected: Vec<u16> = "ListBox".encode_utf16().collect();
    usize::try_from(len).is_ok_and(|len| class[..len.min(class.len())] == expected[..])
}

/// Opens the settings again, as this window was: the program that has this
/// one's name now.
fn open_again(ui: &Ui) -> std::io::Result<()> {
    let own = ui.own.as_ref().ok_or(std::io::ErrorKind::NotFound)?;
    std::process::Command::new(&own.path)
        .args(std::env::args_os().skip(1))
        .spawn()
        .map(drop)
}

/// Opens a folder in Explorer, the one of this Windows installation. It is
/// not waited for: it stays open after this window closes.
fn open_folder(dir: &str) -> Result<(), String> {
    let mut buffer = [0u16; 260];
    // SAFETY: the buffer is valid for its length.
    let len = unsafe { GetWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if len == 0 || len >= buffer.len() {
        return Err("GetWindowsDirectoryW".to_string());
    }
    let windows = std::path::PathBuf::from(String::from_utf16_lossy(&buffer[..len]));
    std::process::Command::new(windows.join("explorer.exe"))
        .arg(dir)
        .spawn()
        .map(drop)
        .map_err(|error| format!("explorer: {error}"))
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
        t.scrolls = true;

        // The list of pages, named by a label before it, as fields are.
        let label = t.add(
            STATIC,
            ui.t(T::Pages),
            ID_NAV_LABEL,
            label_style(),
            0,
            0,
            0,
            0,
        );
        t.controls[label].pinned = true;
        let nav_height = PAGES.len() as i32 * NAV_ITEM + 4;
        let nav = t.add(
            LIST_BOX,
            "",
            ID_NAV,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
            4,
            8,
            NAV_WIDTH - 8,
            nav_height,
        );
        t.controls[nav].look = Look::Nav(PAGE_ICONS);
        t.controls[nav].pinned = true;
        // Why the values are missing, when they are: under the list, room
        // for the longest explanation there is.
        let error_width = NAV_WIDTH - 32;
        let error_height = [
            tsubame_settings::host::HostError::NotRunning,
            tsubame_settings::host::HostError::NoUserData,
            tsubame_settings::host::HostError::Installing,
        ]
        .iter()
        .map(|e| m.height(TextKind::Body, text::host_error(ui.lang, *e), error_width))
        .max()
        .unwrap_or(40);
        let error_top = 8 + nav_height + 16;
        let error = t.add(
            STATIC,
            "",
            ID_ERROR,
            label_style(),
            16,
            error_top,
            error_width,
            error_height,
        );
        t.controls[error].pinned = true;

        let left = CONTENT_LEFT;
        let width = CONTENT_RIGHT - CONTENT_LEFT;
        let mut tallest = error_top + error_height + BOTTOM;
        let mut next_id = FIRST_ITEM;
        let mut next_label = FIRST_LABEL;
        for (index, page) in PAGES.iter().enumerate() {
            let first_control = t.controls.len();
            let mut y = TOP;
            let title = ui.t(page.title);
            let h = m.line(TextKind::Title);
            let at = t.add(STATIC, title, 0, label_style(), left, y, width, h);
            t.controls[at].look = Look::Text(TextKind::Title);
            y += h;
            for (number, group) in page.groups.iter().enumerate() {
                y += if number == 0 { 16 } else { 28 };
                let h = m.height(TextKind::Section, ui.t(group.title), width);
                let at = t.add(
                    STATIC,
                    ui.t(group.title),
                    0,
                    label_style(),
                    left + 2,
                    y,
                    width - 2,
                    h,
                );
                t.controls[at].look = Look::Text(TextKind::Section);
                y += h + 8;
                for &item in group.items {
                    let id = next_id;
                    next_id += 1;
                    self.shown.push(Shown { id, item });
                    let height = self.card(ui, &mut t, item, id, how_to, y);
                    y += height + CARD_GAP;
                }
            }
            tallest = tallest.max(y - CARD_GAP + BOTTOM);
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
        t.cx = WIDTH;
        t.cy = tallest;
        t
    }

    /// The card of one item, from `top`; returns its height.
    fn card(&self, ui: &Ui, t: &mut Template, item: Item, id: u16, how_to: bool, top: i32) -> i32 {
        let m = &ui.metrics;
        let left = CONTENT_LEFT;
        let width = CONTENT_RIGHT - CONTENT_LEFT;
        let right = left + width;
        let text_left = left + CARD_PAD + CARD_ICON + CARD_PAD;
        let control_height = m.control_height();
        let label = text::item_label(ui.lang, item);
        let help = text::item_help(ui.lang, item);
        let icon = item_icon(item);
        if let Item::Action(action) = item {
            // The whole card is the button.
            let height = 48.max(m.line(TextKind::Body) + 26);
            let at = t.add(
                BUTTON,
                label,
                id,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                left,
                top,
                width,
                height,
            );
            let chevron = !matches!(
                action,
                Action::ClearHistory | Action::ClearLearning | Action::CheckForUpdates
            );
            t.controls[at].look = Look::CardButton { icon, chevron };
            return height;
        }
        // The control at the right, and how wide it is.
        let control_width = match item {
            Item::Choice(choice) => {
                let widest = choice
                    .values()
                    .iter()
                    .map(|v| m.width(TextKind::Body, text::choice_value(ui.lang, choice, v)))
                    .max()
                    .unwrap_or(0);
                (widest + 11 + 32 + 4).clamp(160, width / 2)
            }
            Item::Toggle(_) | Item::Updates => {
                [T::SwitchOn, T::SwitchOff]
                    .iter()
                    .map(|t| m.width(TextKind::Body, ui.t(*t)))
                    .max()
                    .unwrap_or(24)
                    + 12
                    + SWITCH_WIDTH
            }
            _ => 0,
        };
        let text_right = if control_width > 0 {
            right - CARD_PAD - control_width - CARD_PAD
        } else {
            right - CARD_PAD
        };
        let text_width = (text_right - text_left).max(120);
        let card = t.add_card([left, top, width, 0], Some(icon));
        let first = t.controls.len();
        // The texts, top to bottom, and the control.
        let mut texts: Vec<(usize, i32)> = Vec::new();
        let mut field = None;
        let mut control = None;
        match item {
            Item::Choice(_) => {
                // The label first: it is the list's accessible name, and
                // its access key moves to the list.
                let h = m.height(TextKind::Body, label, text_width);
                let at = t.add(
                    STATIC,
                    label,
                    0,
                    WS_CHILD | WS_VISIBLE | SS_LEFT,
                    0,
                    0,
                    text_width,
                    h,
                );
                texts.push((at, h));
                let at = t.add(
                    COMBOBOX,
                    "",
                    id,
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                    0,
                    0,
                    control_width,
                    control_height,
                );
                control = Some(at);
            }
            Item::Toggle(_) | Item::Updates => {
                let shown = crate::draw::shown_label(label);
                let h = m.height(TextKind::Body, &shown, text_width);
                let at = t.add(STATIC, &shown, 0, label_style(), 0, 0, text_width, h);
                texts.push((at, h));
            }
            Item::Count(_) => {
                let h = m.line(TextKind::Body);
                let at = t.add(STATIC, "", id, label_style(), 0, 0, text_width, h);
                texts.push((at, h));
            }
            Item::Learned => {
                // The three sizes: one line, two when they are long.
                let sizes = text::learned_sizes(ui.lang, &self.settings);
                let h = m
                    .height(TextKind::Body, &sizes, text_width)
                    .max(m.line(TextKind::Body));
                let at = t.add(STATIC, &sizes, id, label_style(), 0, 0, text_width, h);
                texts.push((at, h));
            }
            Item::Safety(safety) => {
                // The title, then what holds now. That text changes with
                // the host's state, so there is room for the longest one.
                if !label.is_empty() {
                    let h = m.height(TextKind::Body, label, text_width);
                    let at = t.add(STATIC, label, 0, label_style(), 0, 0, text_width, h);
                    texts.push((at, h));
                }
                let said = text::safety(ui.lang, safety, &self.settings);
                let h = m
                    .height(TextKind::Help, &said, text_width)
                    .max(text::safety_lines(safety) as i32 * m.line(TextKind::Help));
                let at = t.add(STATIC, &said, id, label_style(), 0, 0, text_width, h);
                t.controls[at].look = Look::Text(TextKind::Help);
                texts.push((at, h));
            }
            Item::NeuralLane => {
                let state = text::neural_state(ui.lang, self.settings.neural());
                // Two lines at least: the state changes, and some are long.
                let h = m
                    .height(TextKind::Body, &state, text_width)
                    .max(2 * m.line(TextKind::Body));
                let at = t.add(
                    STATIC,
                    &state,
                    ID_NEURAL_STATE,
                    label_style(),
                    0,
                    0,
                    text_width,
                    h,
                );
                texts.push((at, h));
            }
            Item::UpdateStatus => {
                let state = self.update_state(ui, self.settings.watch().now());
                // The text changes while a run goes on: room for the
                // longest that is to be seen here, of an installation.
                let version = Some(VERSION.to_string());
                let longest = self.update_state(ui, &Now::Installing { version });
                let h = m.height(TextKind::State, &state, text_width).max(m.height(
                    TextKind::State,
                    &longest,
                    text_width,
                ));
                let at = t.add(
                    STATIC,
                    &state,
                    ID_UPDATE_STATE,
                    label_style(),
                    0,
                    0,
                    text_width,
                    h,
                );
                t.controls[at].look = Look::Text(TextKind::State);
                texts.push((at, h));
            }
            Item::Action(_) => {}
        }
        if let Some(help) = help {
            let h = m.height(TextKind::Help, help, text_width);
            let at = t.add(STATIC, help, 0, label_style(), 0, 0, text_width, h);
            t.controls[at].look = Look::Text(TextKind::Help);
            texts.push((at, h));
        }
        if item == Item::NeuralLane && how_to {
            let how = ui.t(T::NeuralHowToGet);
            let h = m.height(TextKind::Help, how, text_width);
            let at = t.add(STATIC, how, 0, label_style(), 0, 0, text_width, h);
            t.controls[at].look = Look::Text(TextKind::Help);
            texts.push((at, h));
            let dir = ui
                .install_dir
                .as_ref()
                .map(|d| d.display().to_string())
                .unwrap_or_else(|| "C:\\Program Files\\tsubame".to_string());
            let at = t.add(
                EDIT,
                &text::fetch_model_command(&dir),
                ID_FETCH_COMMAND,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_READONLY as u32 | ES_AUTOHSCROLL as u32,
                0,
                0,
                text_width,
                control_height,
            );
            field = Some(at);
        }
        if let Item::Toggle(_) | Item::Updates = item {
            // The switch: a check box, so that UI Automation, Space and
            // the access key work as for any check box; its text is the
            // item's label, with the access key.
            let at = t.add(
                BUTTON,
                label,
                id,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                0,
                0,
                control_width,
                control_height,
            );
            t.controls[at].look = Look::Switch;
            control = Some(at);
            // The name above shows the switch's access key.
            if let Some(&(name, _)) = texts.first() {
                t.controls[name].cue_of = Some(id);
            }
        }
        let gap = 2;
        let field_height = field.map_or(0, |_| 8 + control_height);
        let block: i32 = texts.iter().map(|(_, h)| h).sum::<i32>()
            + gap * (texts.len() as i32 - 1).max(0)
            + field_height;
        let least = if help.is_some() { 62 } else { 48 };
        let height = (block + 2 * 13).max(least).max(control_height + 2 * 8);
        let mut y = top + (height - block) / 2;
        for (at, h) in texts {
            t.controls[at].rect = [text_left, y, text_width, h];
            y += h + gap;
        }
        if let Some(at) = field {
            t.controls[at].rect = [text_left, y - gap + 8, text_width, control_height];
        }
        if let Some(at) = control {
            let x = right - CARD_PAD - control_width;
            let y = top + (height - control_height) / 2;
            t.controls[at].rect = [x, y, control_width, control_height];
        }
        for control in &mut t.controls[first..] {
            control.card = Some(card);
        }
        t.cards[card].rect[3] = height;
        height
    }

    /// What the 更新 page says of `now`.
    fn update_state(&self, ui: &Ui, now: &Now) -> String {
        text::updates_page(ui.lang, self.settings.updates(), now, VERSION)
    }

    fn refresh(&mut self, ui: &Ui) {
        // The machine's answer about updates, whether or not the host
        // answers. What a run is doing is read before what it came to: the
        // updater writes them the other way round.
        let dir = ui.install_dir.as_deref();
        let run = super::updates::run(dir);
        self.settings.set_updates(super::updates::read(dir));
        if let Some(Ok(Err(_))) = self.asked.as_ref().map(Receiver::try_recv) {
            self.settings.check_refused();
        }
        self.settings
            .set_replaced(ui.own.as_ref().and_then(Own::replaced));
        self.settings.set_run(run, VERSION, Instant::now());
        if self.settings.watch().replaced() {
            self.single = None;
        }
        // Where the host keeps the user's data, once it has made it.
        self.settings
            .look_at_data_dir(tsubame_ipc::store::PrivateDir::default_path().as_deref());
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
            let enabled = self.settings.enabled(shown.item);
            if shown.item == Item::Action(Action::CheckForUpdates) {
                self.keep_focus(dialog, shown.id, enabled);
                let label = if self.settings.watch().replaced() {
                    ui.t(T::ReopenSettings)
                } else {
                    text::item_label(ui.lang, shown.item)
                };
                set_text(dialog, shown.id, label);
            }
            enable(dialog, shown.id, enabled);
            match shown.item {
                Item::Toggle(toggle) => {
                    set_checked(dialog, shown.id, self.settings.toggle(toggle) == Some(true));
                }
                Item::Choice(choice) => {
                    // -1: nothing shown, while the value is not known.
                    let index = self.settings.choice(choice).unwrap_or(usize::MAX);
                    let combo = item(dialog, shown.id);
                    // SAFETY: combo box messages; one that changes nothing
                    // is not sent, so the list is not drawn again for it.
                    unsafe {
                        if SendMessageW(combo, CB_GETCURSEL, 0, 0) as usize != index {
                            SendMessageW(combo, CB_SETCURSEL, index, 0);
                        }
                    }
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
                Item::Updates => {
                    let on = self.settings.updates().is_some_and(|u| u.on());
                    set_checked(dialog, shown.id, on);
                }
                Item::UpdateStatus => {
                    let state = self.update_state(ui, self.settings.watch().now());
                    set_text(dialog, ID_UPDATE_STATE, &state);
                }
                Item::Learned => {
                    set_text(
                        dialog,
                        shown.id,
                        &text::learned_sizes(ui.lang, &self.settings),
                    );
                }
                Item::Safety(safety) => {
                    set_text(
                        dialog,
                        shown.id,
                        &text::safety(ui.lang, safety, &self.settings),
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
        // More often while there is something to see.
        let pace = if self.settings.watch().busy() {
            REFRESH_RUN
        } else {
            REFRESH
        };
        if self.pace.replace(pace) != pace {
            // SAFETY: the timer set in `init`, with another interval.
            unsafe { SetTimer(dialog, REFRESH_TIMER, pace, None) };
        }
    }

    /// A control that has the focus and is disabled leaves the keyboard
    /// nowhere: while *Check now* waits for the updater, the list of pages
    /// has the focus instead, and gives it back if it still has it.
    fn keep_focus(&self, dialog: HWND, button: u16, enabled: bool) {
        // SAFETY: a query of this thread's focus.
        let focused = unsafe { GetFocus() };
        let button = item(dialog, button);
        let nav = item(dialog, ID_NAV);
        if !enabled && focused == button {
            // SAFETY: a control of this dialog, on this thread.
            unsafe { SetFocus(nav) };
            self.focus_waits.set(true);
        } else if enabled && self.focus_waits.replace(false) && focused == nav {
            // SAFETY: as above; it is enabled first, to take the focus.
            unsafe {
                EnableWindow(button, 1);
                if IsWindowVisible(button) != 0 {
                    SetFocus(button);
                }
            }
        }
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
        dialog::content_changed(dialog);
    }
}

impl Handler for Window {
    fn init(&mut self, ui: &Ui, dialog: HWND) -> bool {
        let nav = item(dialog, ID_NAV);
        for page in PAGES {
            let title = wide(ui.t(page.title));
            // SAFETY: a list box message with a NUL-terminated string,
            // which the control copies.
            unsafe { SendMessageW(nav, LB_ADDSTRING, 0, title.as_ptr() as isize) };
        }
        // SAFETY: a list box message.
        unsafe { SendMessageW(nav, LB_SETCURSEL, 0, 0) };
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
        unsafe { SetTimer(dialog, REFRESH_TIMER, self.pace.get(), None) };
        true
    }

    fn command(&mut self, ui: &Ui, dialog: HWND, id: u16, code: u16) -> bool {
        if i32::from(id) == IDCANCEL {
            // SAFETY: the timer set in `init`.
            unsafe { KillTimer(dialog, REFRESH_TIMER) };
            return false;
        }
        if id == ID_NAV {
            if u32::from(code) == LBN_SELCHANGE {
                // SAFETY: a list box message.
                let chosen = unsafe { SendMessageW(item(dialog, ID_NAV), LB_GETCURSEL, 0, 0) };
                if let Ok(chosen) = usize::try_from(chosen) {
                    self.show_page(dialog, chosen);
                }
            }
            return true;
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
            Item::Updates => {
                if let Err(why) = super::updates::set_answer(checked(dialog, id)) {
                    tell(ui, dialog, ui.t(T::SettingsTitle), &why);
                }
                self.refresh(ui);
            }
            Item::Action(Action::CheckForUpdates) if self.settings.watch().replaced() => {
                // This window closes once the new one is there (`timer`).
                if open_again(ui).is_err() {
                    tell(ui, dialog, ui.t(T::SettingsTitle), ui.t(T::NotReopened));
                }
            }
            Item::Action(Action::CheckForUpdates) => {
                // The page says at once that it checks, and then what
                // comes of it. Windows is asked on a thread of its own:
                // starting `schtasks` can take a moment.
                self.settings.check_pressed(Instant::now());
                let (answer, asked) = channel();
                self.asked = Some(asked);
                let asking =
                    std::thread::Builder::new()
                        .name("check now".into())
                        .spawn(move || {
                            let _ = answer.send(super::updates::check_now());
                        });
                if asking.is_err() {
                    self.settings.check_refused();
                }
            }
            Item::Action(Action::ShowLearned(list)) => {
                super::learned::show(ui, dialog, list);
                self.refresh(ui);
            }
            Item::Action(Action::OpenDataFolder) => {
                if let Some(dir) = self.settings.data_dir()
                    && let Err(why) = open_folder(dir)
                {
                    tell(ui, dialog, ui.t(T::SettingsTitle), &why);
                }
            }
            Item::Count(_)
            | Item::NeuralLane
            | Item::UpdateStatus
            | Item::Learned
            | Item::Safety(_) => {}
        }
        self.update(ui, dialog);
        true
    }

    fn timer(&mut self, ui: &Ui, dialog: HWND, id: usize) {
        if id == REFRESH_TIMER {
            // Two settings windows would only be confusing. Nothing is lost
            // with this one: what is changed in it takes effect at once, and
            // a window opened from it, which may hold something, keeps this
            // from running until it is closed.
            if self.single.is_none() && super::newer_window() {
                // SAFETY: the timer set in `init`; the dialog this handler
                // serves.
                unsafe {
                    KillTimer(dialog, REFRESH_TIMER);
                    EndDialog(dialog, IDCANCEL as isize);
                }
                return;
            }
            self.refresh(ui);
            self.update(ui, dialog);
        }
    }

    fn activated(&mut self, ui: &Ui, dialog: HWND) {
        self.refresh(ui);
        self.update(ui, dialog);
    }
}
