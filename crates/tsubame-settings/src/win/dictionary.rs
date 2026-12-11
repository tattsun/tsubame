//! The dictionary tool: the user dictionary in a list, searched and sorted,
//! with buttons to add, change, delete, import and export.
//!
//! The list is a virtual list view: it asks for the text of the rows it
//! shows, so a dictionary of 100,000 entries costs no more than one of ten.
//! The window can be resized; its controls are laid out again, in pixels
//! at the dialog's DPI.

use core::ptr::null;

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::{
    HDF_SORTDOWN, HDF_SORTUP, HDI_FORMAT, HDITEMW, HDM_GETITEMW, HDM_SETITEMW, LVCF_SUBITEM,
    LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED, LVITEMW,
    LVM_ENSUREVISIBLE, LVM_GETCOLUMNWIDTH, LVM_GETHEADER, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW,
    LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMCOUNT, LVM_SETITEMSTATE,
    LVN_COLUMNCLICK, LVN_GETDISPINFOW, LVN_ITEMCHANGED, LVN_KEYDOWN, LVN_ODSTATECHANGED,
    LVNI_SELECTED, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_EX_LABELTIP, LVS_OWNERDATA,
    LVS_REPORT, LVS_SHOWSELALWAYS, NM_DBLCLK, NM_RETURN, NMHDR, NMLISTVIEW, NMLVDISPINFOW,
    NMLVKEYDOWN,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_DELETE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, DS_CENTER, DS_MODALFRAME, EN_CHANGE, ES_AUTOHSCROLL, GetClientRect, IDCANCEL,
    SendMessageW, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_CONTROLPARENT, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_THICKFRAME, WS_VISIBLE,
};

use tsubame_core::UserEntry;
use tsubame_settings::dictionary::{Column, DictionaryTool};
use tsubame_settings::host::HostError;
use tsubame_settings::text::{self, T};
use tsubame_settings::word::WordForm;

use super::dialog::{
    self, BUTTON, EDIT, Handler, LIST_VIEW, STATIC, Template, button_width, notification,
};
use super::look::{TextKind, scale};
use super::{Single, Ui, ask, enable, focus, item, save_file, set_text, text_of, wide};

// Pixels at 96 DPI.
const MARGIN: i32 = 20;
const GAP: i32 = 8;
/// The list's size when the window opens.
const LIST_WIDTH: i32 = 600;
const LIST_HEIGHT: i32 = 360;
/// Column widths when the window opens.
const COLUMN_WIDTHS: [i32; 4] = [140, 140, 100, 190];

const ID_SEARCH_LABEL: u16 = 100;
const ID_SEARCH: u16 = 101;
const ID_LIST_LABEL: u16 = 102;
const ID_LIST: u16 = 103;
const ID_ADD: u16 = 110;
const ID_EDIT: u16 = 111;
const ID_DELETE: u16 = 112;
const ID_IMPORT: u16 = 113;
const ID_EXPORT: u16 = 114;
const ID_STATUS: u16 = 120;
const ID_CLOSE: u16 = IDCANCEL as u16;

struct Window {
    tool: DictionaryTool,
    /// Sizes in pixels at 96 DPI, measured once.
    search_label_width: i32,
    button_width: i32,
    line: i32,
    status_height: i32,
    control_height: i32,
    /// The DPI the column widths were last set for.
    dpi: u32,
    /// Keeps the text of the last cell asked for alive while the list
    /// copies it.
    cell: Vec<u16>,
}

pub fn show(ui: &Ui, owner: HWND) {
    let Some(_single) = Single::claim("dictionary", ui.t(T::DictionaryTitle)) else {
        return;
    };
    let m = &ui.metrics;
    let buttons = [T::Add, T::Edit, T::Delete, T::Import, T::Export, T::Close];
    let button_width = buttons
        .iter()
        .map(|b| button_width(m, ui.t(*b)))
        .max()
        .unwrap_or(96);
    let line = m.line(TextKind::Body);
    let mut window = Window {
        tool: DictionaryTool::new(),
        search_label_width: m.width(TextKind::Body, ui.t(T::SearchLabel)),
        button_width,
        line,
        status_height: 2 * line + 4,
        control_height: m.control_height(),
        dpi: 0,
        cell: Vec::new(),
    };
    let template = window.template(ui, owner.is_null());
    dialog::run(ui, &template, owner, &mut window);
}

fn button(t: &mut Template, label: &str, id: u16) {
    // Placed by `Window::layout` once the window exists.
    t.add(
        BUTTON,
        label,
        id,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        0,
        0,
        96,
        32,
    );
}

impl Window {
    fn template(&self, ui: &Ui, own_window: bool) -> Template {
        let mut t = Template::new(
            ui.t(T::DictionaryTitle),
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
        t.add(STATIC, ui.t(T::ListLabel), ID_LIST_LABEL, label, 0, 0, 1, 1);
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
        for (id, label) in [
            (ID_ADD, T::Add),
            (ID_EDIT, T::Edit),
            (ID_DELETE, T::Delete),
            (ID_IMPORT, T::Import),
            (ID_EXPORT, T::Export),
            (ID_CLOSE, T::Close),
        ] {
            button(&mut t, ui.t(label), id);
        }
        t.add(STATIC, "", ID_STATUS, label | SS_NOPREFIX, 0, 0, 1, 1);
        t.cx = MARGIN + LIST_WIDTH + GAP + self.button_width + MARGIN;
        t.cy = MARGIN
            + self.control_height
            + 12
            + self.line
            + 8
            + LIST_HEIGHT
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
        let list_bottom = height - margin - status_height - gap;
        place(
            ID_LIST,
            margin,
            list_top,
            list_right - margin,
            list_bottom - list_top,
        );
        place(
            ID_STATUS,
            margin,
            list_bottom + gap,
            width - 2 * margin,
            status_height,
        );
        let x = width - margin - button_width;
        let mut y = list_top;
        for (i, id) in [ID_ADD, ID_EDIT, ID_DELETE, ID_IMPORT, ID_EXPORT]
            .iter()
            .enumerate()
        {
            if i == 3 {
                y += px(16);
            }
            place(*id, x, y, button_width, control_height);
            y += control_height + gap;
        }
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
    /// from the template's units, after a change of DPI in proportion.
    fn fit_columns(&mut self, dialog: HWND) {
        let list = item(dialog, ID_LIST);
        let dpi = dialog::dpi(dialog);
        if dpi == self.dpi {
            return;
        }
        for (column, width) in COLUMN_WIDTHS.iter().enumerate() {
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

    fn reload(&mut self, ui: &Ui, dialog: HWND) {
        let result = ui.host().and_then(|host| self.tool.load(&*host));
        match result {
            Ok(()) => {
                let note = if self.tool.total() == 0 {
                    ui.t(T::DictionaryEmpty)
                } else {
                    ""
                };
                set_text(dialog, ID_STATUS, note);
            }
            Err(error) => self.failed(ui, dialog, error),
        }
        self.show_rows(ui, dialog);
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
            SendMessageW(list, LVM_SETITEMCOUNT, self.tool.len(), 0);
            InvalidateRect(list, null(), 1);
        }
        set_text(
            dialog,
            ID_LIST_LABEL,
            &format!(
                "{} {}",
                ui.t(T::ListLabel),
                text::rows_shown(ui.lang, self.tool.len(), self.tool.total())
            ),
        );
        self.show_sorting(dialog);
        self.update_buttons(dialog);
    }

    /// The arrow in the header of the column the list is sorted by, which
    /// is also what a screen reader announces.
    fn show_sorting(&self, dialog: HWND) {
        // SAFETY: list view and header messages with structures valid for
        // the calls.
        unsafe {
            let header = SendMessageW(item(dialog, ID_LIST), LVM_GETHEADER, 0, 0) as HWND;
            if header.is_null() {
                return;
            }
            for (index, column) in Column::ALL.iter().enumerate() {
                let mut info = HDITEMW {
                    mask: HDI_FORMAT,
                    ..Default::default()
                };
                SendMessageW(header, HDM_GETITEMW, index, (&raw mut info) as isize);
                info.fmt &= !(HDF_SORTUP | HDF_SORTDOWN);
                if let Some((sorted, descending)) = self.tool.sorted_by()
                    && sorted == *column
                {
                    info.fmt |= if descending { HDF_SORTDOWN } else { HDF_SORTUP };
                }
                SendMessageW(header, HDM_SETITEMW, index, (&raw mut info) as isize);
            }
        }
    }

    fn selected_rows(&self, dialog: HWND) -> Vec<usize> {
        let list = item(dialog, ID_LIST);
        let mut rows = Vec::new();
        let mut at: isize = -1;
        loop {
            // SAFETY: a list view message.
            let next =
                unsafe { SendMessageW(list, LVM_GETNEXTITEM, at as usize, LVNI_SELECTED as isize) };
            if next < 0 || rows.len() >= self.tool.len() {
                break;
            }
            rows.push(next as usize);
            at = next;
        }
        rows
    }

    fn selected(&self, dialog: HWND) -> Vec<UserEntry> {
        self.selected_rows(dialog)
            .into_iter()
            .filter_map(|row| self.tool.row(row).cloned())
            .collect()
    }

    fn update_buttons(&self, dialog: HWND) {
        let n = self.selected_rows(dialog).len();
        enable(dialog, ID_EDIT, n == 1);
        enable(dialog, ID_DELETE, n >= 1);
    }

    /// Selects one row (none: clears the selection) and scrolls to it.
    fn select(&self, dialog: HWND, row: Option<usize>) {
        let list = item(dialog, ID_LIST);
        let mut none = LVITEMW {
            stateMask: LVIS_SELECTED | LVIS_FOCUSED,
            state: 0,
            ..Default::default()
        };
        // SAFETY: list view messages with a structure valid for the call;
        // -1 means every row.
        unsafe {
            SendMessageW(list, LVM_SETITEMSTATE, usize::MAX, (&raw mut none) as isize);
            if let Some(row) = row {
                let mut one = LVITEMW {
                    stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                    state: LVIS_SELECTED | LVIS_FOCUSED,
                    ..Default::default()
                };
                SendMessageW(list, LVM_SETITEMSTATE, row, (&raw mut one) as isize);
                SendMessageW(list, LVM_ENSUREVISIBLE, row, 0);
            }
        }
        self.update_buttons(dialog);
    }

    fn add(&mut self, ui: &Ui, dialog: HWND) {
        super::word::show(ui, dialog, WordForm::default());
        self.reload(ui, dialog);
    }

    fn change(&mut self, ui: &Ui, dialog: HWND) {
        let selected = self.selected(dialog);
        let [old] = selected.as_slice() else {
            return;
        };
        let Some(new) = super::word::change(ui, dialog, old) else {
            return;
        };
        let result = match ui.host() {
            Ok(host) => self.tool.edit(&*host, old, &new),
            Err(error) => Err(tsubame_settings::dictionary::EditError::Host(error)),
        };
        self.show_rows(ui, dialog);
        match result {
            Ok(()) => {
                set_text(dialog, ID_STATUS, ui.t(T::Changed));
                self.select(dialog, self.tool.find(&new));
            }
            Err(error) => {
                if let tsubame_settings::dictionary::EditError::Host(e)
                | tsubame_settings::dictionary::EditError::Lost(e) = error
                {
                    ui.after(e);
                }
                set_text(dialog, ID_STATUS, &text::edit_error(ui.lang, error));
            }
        }
    }

    fn delete(&mut self, ui: &Ui, dialog: HWND) {
        let doomed = self.selected(dialog);
        if doomed.is_empty() {
            return;
        }
        if !ask(
            ui,
            dialog,
            ui.t(T::DictionaryTitle),
            &text::delete_confirm(ui.lang, doomed.len()),
            ui.t(T::Yes),
            ui.t(T::No),
        ) {
            return;
        }
        let result = ui.host().and_then(|host| self.tool.delete(&*host, &doomed));
        self.select(dialog, None);
        self.show_rows(ui, dialog);
        match result {
            Ok(n) => set_text(dialog, ID_STATUS, &text::deleted(ui.lang, n)),
            Err(error) => self.failed(ui, dialog, error),
        }
    }

    fn export(&self, ui: &Ui, dialog: HWND) {
        let filter = [(ui.t(T::ExportFilter), "*.txt"), (ui.t(T::AllFiles), "*.*")];
        let Some(path) = save_file(
            dialog,
            ui.t(T::ExportFileTitle),
            &filter,
            ui.t(T::ExportDefaultName),
        ) else {
            return;
        };
        let message = match self.tool.export(&path) {
            Ok(n) => format!(
                "{} {}",
                text::exported(ui.lang, n),
                ui.t(T::ExportFormatNote)
            ),
            Err(_) => text::export_failed(ui.lang).to_string(),
        };
        set_text(dialog, ID_STATUS, &message);
    }
}

impl Handler for Window {
    fn init(&mut self, ui: &Ui, dialog: HWND) -> bool {
        let list = item(dialog, ID_LIST);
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
            for (index, column) in Column::ALL.iter().enumerate() {
                let mut title = wide(text::column(ui.lang, *column));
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
                + 6 * (self.control_height + GAP)
                + 16
                + self.status_height
                + MARGIN,
        ))
    }

    fn command(&mut self, ui: &Ui, dialog: HWND, id: u16, code: u16) -> bool {
        match id {
            ID_SEARCH if u32::from(code) == EN_CHANGE => {
                let query = text_of(dialog, ID_SEARCH);
                self.tool.set_query(&query);
                self.select(dialog, None);
                self.show_rows(ui, dialog);
                true
            }
            ID_ADD => {
                self.add(ui, dialog);
                true
            }
            ID_EDIT => {
                self.change(ui, dialog);
                true
            }
            ID_DELETE => {
                self.delete(ui, dialog);
                true
            }
            ID_IMPORT => {
                super::import::show(ui, dialog, None);
                self.reload(ui, dialog);
                true
            }
            ID_EXPORT => {
                self.export(ui, dialog);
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
                    let column = Column::ALL
                        .get(item.iSubItem.max(0) as usize)
                        .copied()
                        .unwrap_or(Column::Reading);
                    let row = item.iItem.max(0) as usize;
                    self.cell.clear();
                    self.cell.extend(self.tool.cell(row, column).encode_utf16());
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
            LVN_COLUMNCLICK => {
                // SAFETY: this notification carries an NMLISTVIEW.
                let info = unsafe { notification::<NMLISTVIEW>(lparam) };
                if let Some(column) = Column::ALL.get(info.iSubItem.max(0) as usize) {
                    self.tool.sort_by(*column);
                    self.select(dialog, None);
                    self.show_rows(ui, dialog);
                }
                Some(0)
            }
            NM_DBLCLK | NM_RETURN => {
                self.change(ui, dialog);
                Some(0)
            }
            LVN_KEYDOWN => {
                // SAFETY: this notification carries an NMLVKEYDOWN.
                let info = unsafe { notification::<NMLVKEYDOWN>(lparam) };
                if info.wVKey == VK_DELETE {
                    self.delete(ui, dialog);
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
