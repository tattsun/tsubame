//! The import window of 辞書と学習: how to export from macOS's 日本語入力,
//! Google Japanese Input and Microsoft IME, the file the user chose, what
//! it holds, then adding it in steps, with progress and a stop button. The
//! Windows program's [`Import`] does the work and its texts say it.
//!
//! The file is the one the user chose in the open panel. App Sandbox lets
//! the app read that file, and no other, while the Swift side holds the
//! panel's grant (`com.apple.security.files.user-selected.read-only`). The
//! core reads the whole file when it is chosen ([`App::import_open`]) and
//! keeps the entries, not the file.
//!
//! The document:
//!
//! ```json
//! {"title": "辞書の取り込み", "intro": "…", "how": ["…", "…", "…"],
//!  "choose": "ファイルを選ぶ…", "contents": "ファイルの内容",
//!  "progressLabel": "進行状況", "file": null, "summary": ["…"],
//!  "unreadable": false, "status": [], "failed": false, "total": 0, "done": 0,
//!  "running": false, "canStart": false,
//!  "start": "取り込む", "stop": "中止", "close": "閉じる"}
//! ```
//!
//! `summary` is what the file holds, or why it could not be read
//! (`unreadable`); `status` is the progress while it runs, then what it
//! came to (`failed` if it ended early). Only the window that is open has
//! a state: a step or a stop after it closed changes nothing.

use std::path::Path;

use tsubame_core::UserEntry;
use tsubame_settings::host::{HostError, Neural, Status, UserDataHost};
use tsubame_settings::import::Import;
use tsubame_settings::text::{self, T};

use crate::app::{App, LANG, connected};
use crate::json::Object;
use crate::lists::{label, title};

/// Entries added per call: small enough that the window answers at once,
/// large enough that 100,000 entries take seconds, not minutes (the
/// Windows program's step).
pub const STEP: usize = 200;

/// The import window's state, kept by [`App`] while the window is open.
#[derive(Debug, Default)]
pub(crate) struct Importing {
    import: Option<Import>,
    /// The name of the file chosen last.
    file: Option<String>,
    /// What the file holds, or why it could not be read.
    summary: Vec<String>,
    unreadable: bool,
    status: Vec<String>,
    failed: bool,
    running: bool,
}

impl Importing {
    fn view(&self) -> String {
        let importing = self;
        let mut out = String::new();
        let mut json = Object::new(&mut out);
        let how = [T::ImportHowMac, T::ImportHowGoogle, T::ImportHowMicrosoft];
        let summary = if importing.summary.is_empty() && importing.file.is_none() {
            vec![T::ImportNoFile.get(LANG).to_string()]
        } else {
            importing.summary.clone()
        };
        let (total, done) = importing
            .import
            .as_ref()
            .map_or((0, 0), |import| (import.total(), import.done()));
        let can_start = !importing.running
            && importing
                .import
                .as_ref()
                .is_some_and(|import| !import.finished());
        json.string("title", title(T::ImportTitle))
            .string("intro", T::ImportIntroMac.get(LANG))
            .strings("how", &how.map(|t| t.get(LANG)))
            .string("choose", &label(T::ImportChooseFile))
            .string("contents", &label(T::ImportContents))
            .string("progressLabel", &label(T::ImportProgress))
            .optional_string("file", importing.file.as_deref())
            .strings("summary", &summary)
            .bool("unreadable", importing.unreadable)
            .strings("status", &importing.status)
            .bool("failed", importing.failed)
            .optional_number("total", Some(total))
            .optional_number("done", Some(done))
            .bool("running", importing.running)
            .bool("canStart", can_start)
            .string("start", &label(T::ImportStart))
            .string("stop", &label(T::ImportStop))
            .string("close", &label(T::Close));
        json.end();
        out
    }
}

impl App {
    /// The import window as it is (opened if it was not).
    pub fn import_view(&mut self) -> String {
        self.importing.get_or_insert_with(Importing::default).view()
    }

    /// The window as it is, if it is open; as it would open otherwise.
    fn import_now(&self) -> String {
        match &self.importing {
            Some(importing) => importing.view(),
            None => Importing::default().view(),
        }
    }

    /// Reads the file at `path`, which the user chose; `name` is what the
    /// window calls it. Refused while an import runs.
    pub fn import_open(&mut self, path: &Path, name: &str) -> String {
        let importing = self.importing.get_or_insert_with(Importing::default);
        if !importing.running {
            importing.file = Some(name.to_string());
            importing.status.clear();
            importing.failed = false;
            importing.unreadable = false;
            match Import::open(path) {
                Ok(import) => {
                    importing.summary = text::import_summary(LANG, import.file());
                    if import.total() == 0 {
                        importing.status = vec![T::ImportNothing.get(LANG).to_string()];
                    }
                    importing.import = Some(import);
                }
                Err(error) => {
                    importing.summary = vec![text::open_error(LANG, error).to_string()];
                    importing.unreadable = true;
                    importing.import = None;
                }
            }
        }
        self.import_view()
    }

    /// Starts adding the file's entries; [`App::import_step`] goes on.
    pub fn import_start(&mut self) -> String {
        if let Some(importing) = self.importing.as_mut()
            && importing
                .import
                .as_ref()
                .is_some_and(|import| !import.finished())
        {
            importing.running = true;
        }
        self.import_now()
    }

    /// Adds up to [`STEP`] more entries, while the import runs. When it
    /// has ended, the pages' counts are read again.
    pub fn import_step(&mut self) -> String {
        let Some(importing) = self.importing.as_mut() else {
            return self.import_now();
        };
        if !importing.running {
            return self.import_now();
        }
        let Some(import) = importing.import.as_mut() else {
            return self.import_now();
        };
        let finished = match connected(&mut self.client, self.endpoint.as_ref()) {
            Ok(client) => import.step(client, STEP),
            Err(error) => import.step(&Unreachable(error), STEP),
        };
        if !finished {
            importing.status = vec![text::import_progress(LANG, import.done(), import.total())];
            return self.import_now();
        }
        let failed = import.outcome().failed;
        importing.status = text::import_outcome(LANG, import.outcome(), import.left());
        importing.failed = failed.is_some();
        importing.running = false;
        self.drop_broken(failed);
        self.after_import();
        self.import_now()
    }

    /// Stops the import before its next entry; what was added stays.
    pub fn import_stop(&mut self) -> String {
        if let Some(import) = self
            .importing
            .as_mut()
            .filter(|importing| importing.running)
            .and_then(|importing| importing.import.as_mut())
        {
            import.stop();
        }
        // The step after a stop adds nothing and says what it came to.
        self.import_step()
    }

    /// The window closed: an import that runs stops, and the file's
    /// entries are forgotten.
    pub fn close_import(&mut self) {
        if self
            .importing
            .take()
            .is_some_and(|importing| importing.running)
        {
            self.after_import();
        }
    }

    /// The pages' counts, read again (the window reads the dictionary
    /// tool again if it is open).
    fn after_import(&mut self) {
        if let Ok(client) = connected(&mut self.client, self.endpoint.as_ref()) {
            self.settings.refresh(client);
        }
    }
}

/// The host while it cannot be reached: every request fails as connecting
/// did, so that the import ends and says why, as on Windows.
struct Unreachable(HostError);

impl UserDataHost for Unreachable {
    fn status(&self) -> Result<Status, HostError> {
        Err(self.0)
    }
    fn set_learning(&self, _: bool) -> Result<(), HostError> {
        Err(self.0)
    }
    fn clear_learning(&self) -> Result<(), HostError> {
        Err(self.0)
    }
    fn add(&self, _: &UserEntry) -> Result<bool, HostError> {
        Err(self.0)
    }
    fn remove(&self, _: &str, _: &str) -> Result<u32, HostError> {
        Err(self.0)
    }
    fn entries(&self) -> Result<Vec<UserEntry>, HostError> {
        Err(self.0)
    }
    fn neural(&self) -> Result<Neural, HostError> {
        Err(self.0)
    }
    fn setting(&self, _: &str) -> Result<String, HostError> {
        Err(self.0)
    }
    fn set_setting(&self, _: &str, _: &str) -> Result<(), HostError> {
        Err(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_and_summed_up_without_a_host() {
        let dir = std::env::temp_dir().join(format!("tsubame-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ユーザ辞書.plist");
        std::fs::write(
            &path,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><array>\
             <dict><key>phrase</key><string>燕</string>\
             <key>shortcut</key><string>つばめ</string></dict></array></plist>\n",
        )
        .unwrap();
        let mut app = App::new(None, None);
        let view = app.import_view();
        assert!(view.contains("\"file\":null"), "{view}");
        assert!(view.contains(T::ImportNoFile.get(LANG)), "{view}");
        assert!(view.contains("\"canStart\":false"), "{view}");

        let view = app.import_open(&path, "ユーザ辞書.plist");
        assert!(view.contains("\"file\":\"ユーザ辞書.plist\""), "{view}");
        assert!(view.contains("macOS のユーザ辞書の形式"), "{view}");
        assert!(view.contains("\"total\":1"), "{view}");
        assert!(view.contains("\"canStart\":true"), "{view}");
        // The words are not in the window: counts only.
        assert!(!view.contains("燕"), "{view}");

        // No host: the import ends at once and says why.
        app.import_start();
        let view = app.import_step();
        assert!(view.contains("\"running\":false"), "{view}");
        assert!(view.contains("\"failed\":true"), "{view}");
        assert!(view.contains("途中で止まりました"), "{view}");
        assert!(view.contains("\"canStart\":false"), "{view}");

        let view = app.import_open(&dir.join("missing.txt"), "missing.txt");
        assert!(view.contains("ファイルを開けませんでした。"), "{view}");
        assert!(view.contains("\"unreadable\":true"), "{view}");
        assert!(view.contains("\"failed\":false"), "{view}");

        app.close_import();
        assert!(app.importing.is_none());
        // A step after the window closed opens nothing.
        assert!(app.import_step().contains("\"running\":false"));
        assert!(app.importing.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
