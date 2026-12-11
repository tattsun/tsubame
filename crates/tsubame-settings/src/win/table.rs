//! The window of one of the user's tables (the romaji table, or the user's
//! own key table): what is in use; a file chosen and described before it
//! is used, as `--dry-run` describes it; using it; writing the table in
//! use to a file; going back to the built-in table.
//!
//! It is laid out as the import window is: the choice of a file, then what
//! it holds in a read-only field, then the button that uses it. The model
//! is `tsubame_settings::table`; the host checks the table again when it is
//! sent, and what the window says after is the host's answer.

use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::SystemServices::{SS_LEFT, SS_LEFTNOWORDWRAP, SS_NOPREFIX};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, DS_CENTER, DS_MODALFRAME, ES_AUTOVSCROLL,
    ES_MULTILINE, ES_READONLY, IDCANCEL, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW,
    WS_EX_CONTROLPARENT, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use tsubame_frontend::keymap::Preset;
use tsubame_settings::host::HostError;
use tsubame_settings::table::{self, InUse, Preview, Table};
use tsubame_settings::text::{self, T, of};

use super::dialog::{self, BUTTON, EDIT, Handler, STATIC, Template};
use super::{Ui, ask, checked, enable, focus, open_file, save_file, set_path, set_text};

const MARGIN: i16 = 7;
const WIDTH: i16 = 300;
const BUTTON_HEIGHT: i16 = 14;
const MIN_BUTTON_WIDTH: i16 = 50;
const REPORT_HEIGHT: i16 = 80;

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
        let paragraph = WS_CHILD | WS_VISIBLE | SS_LEFT | SS_NOPREFIX;
        let push = WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32;
        let mut y = MARGIN;
        for text in [
            self.t(T::RomajiIntro, T::KeyTableIntro),
            self.t(T::RomajiHowGoogle, T::KeyTableHowGoogle),
        ] {
            let text = ui.t(text);
            let h = m.height(text, WIDTH);
            t.add(STATIC, text, 0, paragraph, MARGIN, y, WIDTH, h);
            y += h + 5;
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
        .map(|text| m.height(text, WIDTH))
        .max()
        .unwrap_or(16);
        t.add(STATIC, "", ID_IN_USE, paragraph, MARGIN, y, WIDTH, longest);
        y += longest + 6;

        let choose = ui.t(T::TableChooseFile);
        let choose_width = m.width(choose).max(MIN_BUTTON_WIDTH);
        t.add(
            BUTTON,
            choose,
            ID_CHOOSE,
            push,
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
        // The field's label comes right before it: UI Automation names the
        // field by it.
        t.add(
            STATIC,
            ui.t(T::TableContents),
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
            ID_REPORT,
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
            REPORT_HEIGHT,
        );
        y += REPORT_HEIGHT + 6;
        if self.table == Table::Keys {
            let alone = ui.t(T::KeyTableAlone);
            t.add(
                BUTTON,
                alone,
                ID_ALONE,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                MARGIN,
                y,
                (m.width(alone) + 14).min(WIDTH),
                10,
            );
            y += 10 + 6;
        }
        // What the last action came to: room for the longest.
        let result_height = [
            ui.t(self.t(T::RomajiApplied, T::KeyTableApplied))
                .to_string(),
            text::table_exported(ui.lang, 10_000),
            text::table_host_error(ui.lang, HostError::NotRunning),
        ]
        .iter()
        .map(|text| m.height(text, WIDTH))
        .max()
        .unwrap_or(16);
        t.add(
            STATIC,
            "",
            ID_RESULT,
            paragraph,
            MARGIN,
            y,
            WIDTH,
            result_height,
        );
        y += result_height + 6;

        // The table in use, on the left; using the file and closing, on the
        // right. If they do not fit on one row, the left pair goes above.
        let export = ui.t(T::TableExport);
        let reset = ui.t(T::TableReset);
        let apply = ui.t(self.t(T::RomajiApply, T::KeyTableApply));
        let close = ui.t(T::Close);
        let export_width = m.width(export).max(MIN_BUTTON_WIDTH);
        let reset_width = m.width(reset).max(MIN_BUTTON_WIDTH);
        let apply_width = m.width(apply).max(MIN_BUTTON_WIDTH);
        let close_width = m.width(close).max(MIN_BUTTON_WIDTH);
        let right = MARGIN + WIDTH;
        if export_width + reset_width + apply_width + close_width + 3 * 4 + 8 > WIDTH {
            t.add(
                BUTTON,
                export,
                ID_EXPORT,
                push,
                MARGIN,
                y,
                export_width,
                BUTTON_HEIGHT,
            );
            t.add(
                BUTTON,
                reset,
                ID_RESET,
                push,
                MARGIN + export_width + 4,
                y,
                reset_width,
                BUTTON_HEIGHT,
            );
            y += BUTTON_HEIGHT + 6;
        }
        let apply_x = right - close_width - 4 - apply_width;
        t.add(
            BUTTON,
            apply,
            ID_APPLY,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            apply_x,
            y,
            apply_width,
            BUTTON_HEIGHT,
        );
        t.add(
            BUTTON,
            close,
            IDCANCEL as u16,
            push,
            right - close_width,
            y,
            close_width,
            BUTTON_HEIGHT,
        );
        if !t.controls.iter().any(|control| control.id == ID_EXPORT) {
            t.add(
                BUTTON,
                export,
                ID_EXPORT,
                push,
                MARGIN,
                y,
                export_width,
                BUTTON_HEIGHT,
            );
            t.add(
                BUTTON,
                reset,
                ID_RESET,
                push,
                MARGIN + export_width + 4,
                y,
                reset_width,
                BUTTON_HEIGHT,
            );
        }
        y += BUTTON_HEIGHT + MARGIN;
        t.cx = WIDTH + 2 * MARGIN;
        t.cy = y;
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
