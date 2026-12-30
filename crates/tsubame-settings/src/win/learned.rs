//! The window of one list of what was learned (`tsubame_settings::learned`):
//! the pairs in a list, searched, with a button that forgets the rows
//! chosen, after asking (or puts them back among the suggestions, which
//! asks nothing). Opened from the settings page 「覚えたこと」; the
//! list is read from the host when the window opens and is gone when it
//! closes, so nothing typed shows until the user asks to see it.
//!
//! The list is a virtual list view, as the dictionary tool's: it asks for
//! the text of the rows it shows. The window can be resized.

use core::ptr::null;

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::{
    LVCF_SUBITEM, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED,
    LVITEMW, LVM_GETCOLUMNWIDTH, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_SETCOLUMNWIDTH,
    LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMCOUNT, LVM_SETITEMSTATE, LVN_GETDISPINFOW,
    LVN_ITEMCHANGED, LVN_KEYDOWN, LVN_ODSTATECHANGED, LVNI_SELECTED, LVS_EX_DOUBLEBUFFER,
    LVS_EX_FULLROWSELECT, LVS_EX_LABELTIP, LVS_OWNERDATA, LVS_REPORT, LVS_SHOWSELALWAYS, NMHDR,
    NMLVDISPINFOW, NMLVKEYDOWN,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_DELETE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, DS_CENTER, DS_MODALFRAME, EN_CHANGE, ES_AUTOHSCROLL, GetClientRect, IDCANCEL,
    SendMessageW, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_CONTROLPARENT, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME, WS_VISIBLE,
};

use tsubame_settings::host::HostError;
use tsubame_settings::learned::{Column, LearnedList, List};
use tsubame_settings::text::{self, T};

use super::dialog::{
    self, BUTTON, EDIT, Handler, LIST_VIEW, Look, STATIC, Template, button_width, notification,
};
use super::look::{TextKind, scale};
use super::{Single, Ui, ask, enable, focus, item, set_text, text_of, wide};

// Pixels at 96 DPI.
const MARGIN: i32 = 20;
const GAP: i32 = 8;
/// The list's size when the window opens.
const LIST_WIDTH: i32 = 560;
const LIST_HEIGHT: i32 = 340;

const ID_SEARCH_LABEL: u16 = 100;
const ID_SEARCH: u16 = 101;
const ID_LIST_LABEL: u16 = 102;
const ID_LIST: u16 = 103;
const ID_DELETE: u16 = 110;
const ID_NOTE: u16 = 119;
const ID_STATUS: u16 = 120;
const ID_CLOSE: u16 = IDCANCEL as u16;

/// Column widths when the window opens, by the list's columns.
fn column_widths(list: List) -> &'static [i32] {
    match list {
        List::Spellings => &[170, 250, 100],
        List::Words | List::History | List::Hidden => &[200, 320],
    }
}

/// The name of each list's window, for [`Single`]: one window per list.
fn single_name(list: List) -> &'static str {
    match list {
        List::Spellings => "learned-spellings",
        List::Words => "learned-words",
        List::History => "learned-history",
        List::Hidden => "learned-hidden",
    }
}

struct Window {
    rows: LearnedList,
    /// Sizes in pixels at 96 DPI, measured once.
    search_label_width: i32,
    button_width: i32,
    line: i32,
    note_height: i32,
    status_height: i32,
    control_height: i32,
    /// The DPI the column widths were last set for.
    dpi: u32,
    /// Keeps the text of the last cell asked for alive while the list
    /// copies it.
    cell: Vec<u16>,
}

/// Opens the window of `list`, owned by `owner` (the settings window), and
/// returns when it closes.
pub fn show(ui: &Ui, owner: HWND, list: List) {
    let title = text::list_title(ui.lang, list);
    let Some(_single) = Single::claim(single_name(list), title) else {
        return;
    };
    let m = &ui.metrics;
    let button_width = [text::list_button(list), T::Close]
        .iter()
        .map(|b| button_width(m, ui.t(*b)))
        .max()
        .unwrap_or(96);
    let line = m.line(TextKind::Body);
    let note = text::list_note(ui.lang, list);
    let mut window = Window {
        rows: LearnedList::new(list),
        search_label_width: m.width(TextKind::Body, ui.t(T::SearchLabel)),
        button_width,
        line,
        note_height: m
            .height(TextKind::Help, note, LIST_WIDTH)
            .max(2 * m.line(TextKind::Help)),
        status_height: 2 * line + 4,
        control_height: m.control_height(),
        dpi: 0,
        cell: Vec::new(),
    };
    let template = window.template(ui, owner.is_null());
    dialog::run(ui, &template, owner, &mut window);
}

impl Window {
    fn template(&self, ui: &Ui, own_window: bool) -> Template {
        let list = self.rows.list();
        let mut t = Template::new(
            text::list_title(ui.lang, list),
            WS_POPUP
                | WS_CAPTION
                | WS_SYSMENU
                | WS_THICKFRAME
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | DS_MODALFRAME as u32
                | DS_CENTER as u32,
            WS_EX_CONTROLPARENT | if own_window { WS_EX_APPWINDOW } else { 0 },
        );
        let label = WS_CHILD | WS_VISIBLE | SS_LEFT;
        // In the order Tab goes through them; each label just before the
        // control it names. Placed by `layout` once the window exists.
        t.add(
            STATIC,
            ui.t(T::SearchLabel),
            ID_SEARCH_LABEL,
            label,
            0,
            0,
            1,
            1,
        );
        t.add(
            EDIT,
            "",
            ID_SEARCH,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            1,
            1,
        );
        t.add(
            STATIC,
            ui.t(T::LearnedListLabel),
            ID_LIST_LABEL,
            label,
            0,
            0,
            1,
            1,
        );
        t.add(
            LIST_VIEW,
            "",
            ID_LIST,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS,
            0,
            0,
            1,
            1,
        );
        for (id, label) in [(ID_DELETE, text::list_button(list)), (ID_CLOSE, T::Close)] {
            t.add(
                BUTTON,
                ui.t(label),
                id,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
                0,
                0,
                96,
                32,
            );
        }
        let note = t.add(
            STATIC,
            text::list_note(ui.lang, list),
            ID_NOTE,
            label | SS_NOPREFIX,
            0,
            0,
            1,
            1,
        );
        t.controls[note].look = Look::Text(TextKind::Help);
        t.add(STATIC, "", ID_STATUS, label | SS_NOPREFIX, 0, 0, 1, 1);
        t.cx = MARGIN + LIST_WIDTH + GAP + self.button_width + MARGIN;
        t.cy = MARGIN
            + self.control_height
            + 12
            + self.line
            + 8
            + LIST_HEIGHT
            + GAP
            + self.note_height
            + GAP
            + self.status_height
            + MARGIN;
        t
    }

    /// Places the controls for the dialog's current size.
    fn layout(&self, dialog: HWND) {
        let dpi = dialog::dpi(dialog);
        let px = |value: i32| scale(value, dpi);
        let mut client = RECT::default();
        // SAFETY: the rectangle is valid for writing.
        unsafe { GetClientRect(dialog, &mut client) };
        let (width, height) = (client.right, client.bottom);
        let (margin, gap) = (px(MARGIN), px(GAP));
        let control_height = dialog::control_height(dialog);
        let button_width = px(self.button_width);
        let line = px(self.line);
        let note_height = px(self.note_height);
        let status_height = px(self.status_height);
        let place = |id: u16, x: i32, y: i32, w: i32, h: i32| {
            let frame = RECT {
                left: x,
                top: y,
                right: x + w.max(1),
                bottom: y + h.max(1),
            };
            dialog::place(dialog, id, frame);
        };
        let list_right = width - margin - gap - button_width;
        let mut y = margin;
        let search_label_width = px(self.search_label_width);
        place(
            ID_SEARCH_LABEL,
            margin,
            y + (control_height - line) / 2,
            search_label_width,
            line,
        );
        let search_x = margin + search_label_width + gap;
        place(
            ID_SEARCH,
            search_x,
            y,
            list_right - search_x,
            control_height,
        );
        y += control_height + px(12);
        place(ID_LIST_LABEL, margin, y, list_right - margin, line);
        y += line + px(8);
        let list_top = y;
        let list_bottom = height - margin - status_height - gap - note_height - gap;
        place(
            ID_LIST,
            margin,
            list_top,
            list_right - margin,
            list_bottom - list_top,
        );
        place(
            ID_NOTE,
            margin,
            list_bottom + gap,
            list_right - margin,
            note_height,
        );
        place(
            ID_STATUS,
            margin,
            list_bottom + gap + note_height + gap,
            width - 2 * margin,
            status_height,
        );
        let x = width - margin - button_width;
        place(ID_DELETE, x, list_top, button_width, control_height);
        place(
            ID_CLOSE,
            x,
            list_bottom - control_height,
            button_width,
            control_height,
        );
        // SAFETY: repaint the whole dialog once.
        unsafe { InvalidateRect(dialog, null(), 1) };
    }

    /// Sets the columns' widths for the current DPI: on the first layout
    /// from [`column_widths`], after a change of DPI in proportion.
    fn fit_columns(&mut self, dialog: HWND) {
        let list = item(dialog, ID_LIST);
        let dpi = dialog::dpi(dialog);
        if dpi == self.dpi {
            return;
        }
        for (column, width) in column_widths(self.rows.list()).iter().enumerate() {
            let width = if self.dpi == 0 {
                scale(*width, dpi)
            } else {
                // SAFETY: a list view message.
                let now = unsafe { SendMessageW(list, LVM_GETCOLUMNWIDTH, column, 0) } as i32;
                now * dpi as i32 / self.dpi as i32
            };
            // SAFETY: a list view message.
            unsafe { SendMessageW(list, LVM_SETCOLUMNWIDTH, column, width as isize) };
        }
        self.dpi = dpi;
    }

    /// Reads the list again (with the search as it is) and shows it.
    fn reload(&mut self, ui: &Ui, dialog: HWND) {
        let search = text_of(dialog, ID_SEARCH);
        let result = ui
            .host()
            .and_then(|host| self.rows.set_search(&*host, &search));
        match result {
            Ok(()) => self.say_empty(ui, dialog),
            Err(error) => self.failed(ui, dialog, error),
        }
        self.show_rows(ui, dialog);
    }

    /// What the status line says when nothing went wrong.
    fn say_empty(&self, ui: &Ui, dialog: HWND) {
        let note = if self.rows.total() == 0 {
            text::list_empty(ui.lang, self.rows.list())
        } else {
            ""
        };
        set_text(dialog, ID_STATUS, note);
    }

    fn failed(&self, ui: &Ui, dialog: HWND, error: HostError) {
        ui.after(error);
        set_text(dialog, ID_STATUS, text::host_error(ui.lang, error));
    }

    /// Tells the list how many rows there are now, and redraws it.
    fn show_rows(&self, ui: &Ui, dialog: HWND) {
        let list = item(dialog, ID_LIST);
        // SAFETY: list view messages; the list asks for the texts itself.
        unsafe {
            SendMessageW(list, LVM_SETITEMCOUNT, self.rows.len(), 0);
            InvalidateRect(list, null(), 1);
        }
        set_text(
            dialog,
            ID_LIST_LABEL,
            &format!(
                "{} {}",
                ui.t(T::LearnedListLabel),
                text::list_rows(ui.lang, self.rows.len(), self.rows.total())
            ),
        );
        self.update_buttons(dialog);
    }

    fn selected_rows(&self, dialog: HWND) -> Vec<usize> {
        let list = item(dialog, ID_LIST);
        let mut rows = Vec::new();
        let mut at: isize = -1;
        loop {
            // SAFETY: a list view message.
            let next =
                unsafe { SendMessageW(list, LVM_GETNEXTITEM, at as usize, LVNI_SELECTED as isize) };
            if next < 0 || rows.len() >= self.rows.len() {
                break;
            }
            rows.push(next as usize);
            at = next;
        }
        rows
    }

    fn update_buttons(&self, dialog: HWND) {
        enable(dialog, ID_DELETE, !self.selected_rows(dialog).is_empty());
    }

    /// Clears the selection.
    fn select_none(&self, dialog: HWND) {
        let mut none = LVITEMW {
            stateMask: LVIS_SELECTED | LVIS_FOCUSED,
            state: 0,
            ..Default::default()
        };
        // SAFETY: a list view message with a structure valid for the call;
        // -1 means every row.
        unsafe {
            SendMessageW(
                item(dialog, ID_LIST),
                LVM_SETITEMSTATE,
                usize::MAX,
                (&raw mut none) as isize,
            );
        }
        self.update_buttons(dialog);
    }

    fn forget(&mut self, ui: &Ui, dialog: HWND) {
        let doomed = self.selected_rows(dialog);
        if doomed.is_empty() {
            return;
        }
        let list = self.rows.list();
        if list.is_final()
            && !ask(
                ui,
                dialog,
                text::list_title(ui.lang, list),
                &text::forget_confirm(ui.lang, doomed.len()),
                ui.t(T::Yes),
                ui.t(T::No),
            )
        {
            return;
        }
        let result = ui.host().and_then(|host| self.rows.forget(&*host, &doomed));
        self.select_none(dialog);
        self.show_rows(ui, dialog);
        match result {
            Ok(n) => set_text(dialog, ID_STATUS, &text::forgotten(ui.lang, list, n)),
            Err(error) => self.failed(ui, dialog, error),
        }
    }

    /// The text of a cell: the row's, or for a mark the name of it.
    fn cell_text(&self, ui: &Ui, row: usize, column: Column) -> &str {
        match column {
            Column::Mark => self
                .rows
                .row(row)
                .and_then(|row| row.mark)
                .map_or("", |mark| text::mark(ui.lang, mark)),
            _ => self.rows.cell(row, column),
        }
    }
}

impl Handler for Window {
    fn init(&mut self, ui: &Ui, dialog: HWND) -> bool {
        let list = item(dialog, ID_LIST);
        let kind = self.rows.list();
        // SAFETY: list view messages with structures and strings that
        // outlive each call (the list copies column titles).
        unsafe {
            let extended = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP;
            SendMessageW(
                list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                extended as usize,
                extended as isize,
            );
            for (index, column) in Column::of(kind).iter().enumerate() {
                let mut title = wide(text::list_column(ui.lang, kind, *column));
                let info = LVCOLUMNW {
                    mask: LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM,
                    cx: 100,
                    pszText: title.as_mut_ptr(),
                    iSubItem: index as i32,
                    ..Default::default()
                };
                SendMessageW(list, LVM_INSERTCOLUMNW, index, (&raw const info) as isize);
            }
        }
        self.layout(dialog);
        self.fit_columns(dialog);
        self.reload(ui, dialog);
        focus(dialog, ID_LIST);
        false
    }

    fn resized(&mut self, _ui: &Ui, dialog: HWND) {
        self.layout(dialog);
        self.fit_columns(dialog);
    }

    fn min_size(&self) -> Option<(i32, i32)> {
        Some((
            MARGIN + 280 + GAP + self.button_width + MARGIN,
            MARGIN
                + self.control_height
                + 12
                + self.line
                + 8
                + 3 * (self.control_height + GAP)
                + self.note_height
                + GAP
                + self.status_height
                + MARGIN,
        ))
    }

    fn command(&mut self, ui: &Ui, dialog: HWND, id: u16, code: u16) -> bool {
        match id {
            ID_SEARCH if u32::from(code) == EN_CHANGE => {
                self.select_none(dialog);
                self.reload(ui, dialog);
                true
            }
            ID_DELETE => {
                self.forget(ui, dialog);
                true
            }
            _ => false,
        }
    }

    fn notify(&mut self, ui: &Ui, dialog: HWND, header: &NMHDR, lparam: LPARAM) -> Option<isize> {
        if header.idFrom != usize::from(ID_LIST) {
            return None;
        }
        match header.code {
            LVN_GETDISPINFOW => {
                // SAFETY: this notification carries an NMLVDISPINFOW.
                let info = unsafe { notification::<NMLVDISPINFOW>(lparam) };
                let item = &mut info.item;
                if item.mask & LVIF_TEXT != 0 && !item.pszText.is_null() && item.cchTextMax > 0 {
                    let column = Column::of(self.rows.list())
                        .get(item.iSubItem.max(0) as usize)
                        .copied()
                        .unwrap_or(Column::Reading);
                    let row = item.iItem.max(0) as usize;
                    let shown: Vec<u16> = self.cell_text(ui, row, column).encode_utf16().collect();
                    self.cell = shown;
                    let room = (item.cchTextMax as usize).saturating_sub(1);
                    let len = self.cell.len().min(room);
                    // SAFETY: the list gives a buffer of cchTextMax units;
                    // at most cchTextMax - 1 are written, then a zero.
                    unsafe {
                        core::ptr::copy_nonoverlapping(self.cell.as_ptr(), item.pszText, len);
                        *item.pszText.add(len) = 0;
                    }
                }
                Some(0)
            }
            LVN_KEYDOWN => {
                // SAFETY: this notification carries an NMLVKEYDOWN.
                let info = unsafe { notification::<NMLVKEYDOWN>(lparam) };
                if info.wVKey == VK_DELETE {
                    self.forget(ui, dialog);
                }
                Some(0)
            }
            LVN_ITEMCHANGED | LVN_ODSTATECHANGED => {
                self.update_buttons(dialog);
                Some(0)
            }
            _ => None,
        }
    }
}
