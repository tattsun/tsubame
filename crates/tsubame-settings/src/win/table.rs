//! The window of one of the user's tables (the romaji table, or the user's
//! own key table): what is in use; a file chosen and described before it
//! is used, as `tsubame romaji import --dry-run` and `tsubame keys import
//! --dry-run` describe it; using it; writing the table in use to a file;
//! going back to the built-in table.
//!
//! It is laid out as the import window is: the choice of a file, then what
//! it holds in a read-only field, then the button that uses it. The model
//! is `tsubame_settings::table`; the host checks the table again when it is
//! sent, and what the window says after is the host's answer.

use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_LEFTNOWORDWRAP, SS_NOPREFIX};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_AUTOCHECKBOX, BS_PUSHBUTTON, DS_CENTER, DS_MODALFRAME, ES_AUTOVSCROLL, ES_MULTILINE,
    ES_READONLY, IDCANCEL, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_CONTROLPARENT,
    WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use tsubame_frontend::keymap::Preset;
use tsubame_settings::host::HostError;
use tsubame_settings::table::{self, InUse, Preview, Table};
use tsubame_settings::text::{self, T, of};

use super::dialog::{
    self, BUTTON, EDIT, Handler, PADDING, STATIC, Template, add_footer, button_width,
};
use super::look::{CHECK_SIZE, TextKind};
use super::{Ui, ask, checked, enable, focus, open_file, save_file, set_path, set_text};

/// The width of the content, and the height of what the file holds, in
/// pixels at 96 DPI.
const WIDTH: i32 = 520;
const REPORT_HEIGHT: i32 = 140;

// Also used by tsubame-settings-check (src/bin/check.rs).
const ID_IN_USE: u16 = 101;
const ID_CHOOSE: u16 = 102;
const ID_FILE: u16 = 103;
const ID_REPORT: u16 = 104;
const ID_ALONE: u16 = 105;
const ID_RESULT: u16 = 106;
const ID_APPLY: u16 = 107;
const ID_EXPORT: u16 = 108;
const ID_RESET: u16 = 109;

struct Window {
    table: Table,
    /// The file chosen, read and described; `None` before one is, or when
    /// it could not be read.
    preview: Option<Preview>,
    /// What is in use, as the host last said.
    in_use: Option<InUse>,
    /// The file chosen has been used: it is not offered again until
    /// another is chosen.
    applied: bool,
    first: Option<PathBuf>,
    /// The file chosen last, shown in full or shortened to its label.
    file: Option<PathBuf>,
}

/// Shows the window of `table`; `file` is read at once if given.
pub fn show(ui: &Ui, owner: HWND, table: Table, file: Option<&Path>) {
    let mut window = Window {
        table,
        preview: None,
        in_use: None,
        applied: false,
        first: file.map(Path::to_path_buf),
        file: None,
    };
    let template = window.template(ui, owner.is_null());
    dialog::run(ui, &template, owner, &mut window);
}

impl Window {
    fn t(&self, romaji: T, keys: T) -> T {
        of(self.table, romaji, keys)
    }

    fn template(&self, ui: &Ui, own_window: bool) -> Template {
        let m = &ui.metrics;
        let mut t = Template::new(
            ui.t(self.t(T::RomajiTitle, T::KeyTableTitle)),
            WS_POPUP
                | WS_CAPTION
                | WS_SYSMENU
                | DS_MODALFRAME as u32
                | DS_CENTER as u32
                | if own_window { WS_MINIMIZEBOX } else { 0 },
            WS_EX_CONTROLPARENT | if own_window { WS_EX_APPWINDOW } else { 0 },
        );
        t.cx = WIDTH + 2 * PADDING;
        let paragraph = WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX;
        let push = WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32;
        let x = PADDING;
        let height = m.control_height();
        let line = m.line(TextKind::Body);
        let mut y = PADDING;
        for text in [
            self.t(T::RomajiIntro, T::KeyTableIntro),
            self.t(T::RomajiHowGoogle, T::KeyTableHowGoogle),
        ] {
            let text = ui.t(text);
            let h = m.height(TextKind::Body, text, WIDTH);
            t.add(STATIC, text, 0, paragraph, x, y, WIDTH, h);
            y += h + 12;
        }
        // What is in use: room for the longest line there is.
        let longest = [
            text::table_in_use(ui.lang, &InUse::UnusableRomaji),
            text::table_in_use(
                ui.lang,
                &InUse::Keys {
                    preset: Preset::Kotoeri,
                    lines: 1024,
                },
            ),
            text::host_error(ui.lang, HostError::NotRunning).to_string(),
        ]
        .iter()
        .map(|text| m.height(TextKind::Body, text, WIDTH))
        .max()
        .unwrap_or(40);
        t.add(STATIC, "", ID_IN_USE, paragraph, x, y, WIDTH, longest);
        y += longest + 16;

        let choose = ui.t(T::TableChooseFile);
        let choose_width = button_width(m, choose);
        t.add(BUTTON, choose, ID_CHOOSE, push, x, y, choose_width, height);
        t.add(
            STATIC,
            "",
            ID_FILE,
            // One line, shortened by `set_path`: Windows' own path ellipsis
            // can leave a path that is a little too long whole, with its
            // end cut off.
            WS_CHILD | WS_VISIBLE | SS_LEFTNOWORDWRAP | SS_NOPREFIX,
            x + choose_width + 12,
            y + (height - line) / 2,
            WIDTH - choose_width - 12,
            line,
        );
        y += height + 16;
        // The field's label comes right before it: UI Automation names the
        // field by it.
        t.add(
            STATIC,
            ui.t(T::TableContents),
            0,
            WS_CHILD | WS_VISIBLE | SS_LEFT,
            x,
            y,
            WIDTH,
            line,
        );
        y += line + 8;
        t.add(
            EDIT,
            "",
            ID_REPORT,
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | ES_MULTILINE as u32
                | ES_READONLY as u32
                | ES_AUTOVSCROLL as u32,
            x,
            y,
            WIDTH,
            REPORT_HEIGHT,
        );
        y += REPORT_HEIGHT + 12;
        if self.table == Table::Keys {
            let alone = ui.t(T::KeyTableAlone);
            t.add(
                BUTTON,
                alone,
                ID_ALONE,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                x,
                y,
                (m.width(TextKind::Body, alone) + CHECK_SIZE + 8).min(WIDTH),
                height,
            );
            y += height + 8;
        }
        // What the last action came to: room for the longest.
        let result_height = [
            ui.t(self.t(T::RomajiApplied, T::KeyTableApplied))
                .to_string(),
            text::table_exported(ui.lang, 10_000),
            text::table_host_error(ui.lang, HostError::NotRunning),
        ]
        .iter()
        .map(|text| m.height(TextKind::Body, text, WIDTH))
        .max()
        .unwrap_or(40);
        t.add(STATIC, "", ID_RESULT, paragraph, x, y, WIDTH, result_height);
        y += result_height + PADDING - 8;

        // The table in use, on the left; using the file and closing, on the
        // right. If they do not fit in one row, the left pair goes above,
        // with the content.
        let export = ui.t(T::TableExport);
        let reset = ui.t(T::TableReset);
        let apply = ui.t(self.t(T::RomajiApply, T::KeyTableApply));
        let close = ui.t(T::Close);
        let widths: i32 = [export, reset, apply, close]
            .iter()
            .map(|text| button_width(m, text))
            .sum();
        let left = [(ID_EXPORT, export, false), (ID_RESET, reset, false)];
        let right = [(ID_APPLY, apply, true), (IDCANCEL as u16, close, false)];
        if widths + 3 * 8 + 16 > WIDTH {
            let mut x = PADDING;
            for (id, text, _) in left {
                let width = button_width(m, text);
                t.add(BUTTON, text, id, push, x, y - 8, width, height);
                x += width + 8;
            }
            y += height + 8;
            t.cy = add_footer(&mut t, m, y, &[], &right);
        } else {
            t.cy = add_footer(&mut t, m, y, &left, &right);
        }
        t
    }

    /// Asks the host what is in use, and shows it.
    fn show_in_use(&mut self, ui: &Ui, dialog: HWND) {
        let in_use = ui.host().and_then(|host| table::in_use(&*host, self.table));
        let line = match &in_use {
            Ok(in_use) => text::table_in_use(ui.lang, in_use),
            Err(error) => {
                ui.after(*error);
                text::host_error(ui.lang, *error).to_string()
            }
        };
        set_text(dialog, ID_IN_USE, &line);
        self.in_use = in_use.ok();
        let (export, reset) = match &self.in_use {
            None => (false, false),
            Some(InUse::BuiltInRomaji { .. }) => (true, false),
            Some(InUse::OwnRomaji { .. } | InUse::UnusableRomaji) => (true, true),
            Some(InUse::Keys { preset, lines }) => {
                (*lines > 0, *lines > 0 || *preset != Preset::default())
            }
        };
        enable(dialog, ID_EXPORT, export);
        enable(dialog, ID_RESET, reset);
        enable(dialog, ID_CHOOSE, self.in_use.is_some());
        self.show_preview(ui, dialog);
    }

    /// The preset a key table would be laid over: the one in use.
    fn preset(&self) -> Preset {
        match self.in_use {
            Some(InUse::Keys { preset, .. }) => preset,
            _ => Preset::default(),
        }
    }

    fn open(&mut self, ui: &Ui, dialog: HWND, path: &Path) {
        set_path(dialog, ID_FILE, path);
        self.file = Some(path.to_path_buf());
        set_text(dialog, ID_RESULT, "");
        self.applied = false;
        match table::read(path, self.table) {
            Ok(text) => {
                self.preview = Some(match self.table {
                    Table::Romaji => Preview::romaji(text),
                    Table::Keys => Preview::keys(text, self.preset(), checked(dialog, ID_ALONE)),
                });
                self.show_preview(ui, dialog);
                if self.preview.as_ref().is_some_and(Preview::usable) {
                    focus(dialog, ID_APPLY);
                }
            }
            Err(error) => {
                self.preview = None;
                set_text(
                    dialog,
                    ID_REPORT,
                    &text::table_read_error(ui.lang, self.table, error),
                );
                enable(dialog, ID_APPLY, false);
            }
        }
    }

    /// Describes the file again (laid over the preset in use, or alone),
    /// and shows that.
    fn show_preview(&mut self, ui: &Ui, dialog: HWND) {
        let Some(preview) = self.preview.take() else {
            return;
        };
        let preview = match self.table {
            Table::Romaji => preview,
            Table::Keys => Preview::keys(
                preview.text().to_string(),
                self.preset(),
                checked(dialog, ID_ALONE),
            ),
        };
        let lines = text::table_report(ui.lang, preview.report());
        set_text(dialog, ID_REPORT, &lines.join("\r\n"));
        enable(
            dialog,
            ID_APPLY,
            preview.usable() && self.in_use.is_some() && !self.applied,
        );
        self.preview = Some(preview);
    }

    fn apply(&mut self, ui: &Ui, dialog: HWND) {
        let Some(preview) = &self.preview else {
            return;
        };
        let result = ui.host().and_then(|host| preview.apply(&*host));
        let message = match result {
            Ok(()) => ui
                .t(self.t(T::RomajiApplied, T::KeyTableApplied))
                .to_string(),
            Err(error) => {
                ui.after(error);
                text::table_host_error(ui.lang, error)
            }
        };
        // Used: once is enough.
        self.applied = result.is_ok();
        self.show_in_use(ui, dialog);
        set_text(dialog, ID_RESULT, &message);
        if self.applied {
            focus(dialog, IDCANCEL as u16);
        }
    }

    fn export(&self, ui: &Ui, dialog: HWND) {
        let filter = [(ui.t(T::ImportFilter), "*.txt"), (ui.t(T::AllFiles), "*.*")];
        let Some(path) = save_file(
            dialog,
            ui.t(T::ExportFileTitle),
            &filter,
            ui.t(self.t(T::RomajiDefaultName, T::KeyTableDefaultName)),
        ) else {
            return;
        };
        let message = match ui
            .host()
            .map_err(table::ExportError::Host)
            .and_then(|host| table::export(&*host, self.table, &path))
        {
            Ok(lines) => text::table_exported(ui.lang, lines),
            Err(error) => {
                if let table::ExportError::Host(error) = error {
                    ui.after(error);
                }
                text::table_export_error(ui.lang, error)
            }
        };
        set_text(dialog, ID_RESULT, &message);
    }

    fn reset(&mut self, ui: &Ui, dialog: HWND) {
        if !ask(
            ui,
            dialog,
            ui.t(self.t(T::RomajiTitle, T::KeyTableTitle)),
            ui.t(self.t(T::RomajiResetConfirm, T::KeyTableResetConfirm)),
            ui.t(T::Yes),
            ui.t(T::No),
        ) {
            return;
        }
        let result = ui.host().and_then(|host| table::reset(&*host, self.table));
        let message = match result {
            Ok(()) => ui
                .t(self.t(T::RomajiResetDone, T::KeyTableResetDone))
                .to_string(),
            Err(error) => {
                ui.after(error);
                text::table_host_error(ui.lang, error)
            }
        };
        self.show_in_use(ui, dialog);
        set_text(dialog, ID_RESULT, &message);
    }
}

impl Handler for Window {
    fn init(&mut self, ui: &Ui, dialog: HWND) -> bool {
        enable(dialog, ID_APPLY, false);
        set_text(dialog, ID_REPORT, ui.t(T::TableNoFile));
        self.show_in_use(ui, dialog);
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
                if let Some(path) = open_file(dialog, ui.t(T::TableFileTitle), &filter) {
                    self.open(ui, dialog, &path);
                }
                true
            }
            ID_ALONE => {
                // Another way of using the file: offered again.
                self.applied = false;
                self.show_preview(ui, dialog);
                true
            }
            ID_APPLY => {
                self.apply(ui, dialog);
                true
            }
            ID_EXPORT => {
                self.export(ui, dialog);
                true
            }
            ID_RESET => {
                self.reset(ui, dialog);
                true
            }
            _ => false,
        }
    }

    fn activated(&mut self, ui: &Ui, dialog: HWND) {
        // The table may have been changed elsewhere (the command line)
        // meanwhile; a file chosen is described over what is in use now.
        self.show_in_use(ui, dialog);
    }
}
