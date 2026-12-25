//! `--across-update <dir>`: the settings program's windows while tsubame is
//! updated under them (docs/updater.md, "The windows stay open"): an update
//! that fails and is undone, one that goes through, the settings opened
//! again in the new version, both versions' windows side by side, and the
//! removal of tsubame.
//!
//! The script that runs the checker (scripts/ci-installer-checks.ps1, step
//! `stay-open`) does what only an administrator can, when it is asked
//! through `dir`: `request.txt` names it, and `<name>.done` is there once it
//! is done.

use super::*;
use tsubame_ipc::settings::SUGGEST_SHOW;

/// What the installed settings program says it is before the update: the
/// build with `TSUBAME_SETTINGS_TEST_VERSION` (windows.yml).
const BEFORE: &str = "0.1.0";
/// Why the settings window has no values, if it has none.
const SETTINGS_ERROR: i32 = 90;
const WORD_COMMENT: i32 = 104;
/// Typed before the first update, and still there after the second.
const NOTE: &str = "更新の前に書いたメモ";
/// The word typed in the registration window that the settings opened: one
/// of [`ADDED`].
const SECOND: (&str, &str) = ADDED[1];

const UPDATED: &str = "に更新しました";
const INSTALLING: &str = "をインストールしています…";

/// Asks the script for `what`, and waits until it is done, looking at
/// `page` meanwhile: every different text it had, in order.
fn done(dir: &Path, what: &str, page: impl Fn() -> String) -> (bool, Vec<String>) {
    let new = dir.join("request.new");
    let asked = std::fs::write(&new, what)
        .and_then(|()| std::fs::rename(&new, dir.join("request.txt")))
        .is_ok();
    let mut seen: Vec<String> = Vec::new();
    let mut look = || {
        let said = page();
        if seen.last() != Some(&said) {
            seen.push(said);
        }
    };
    let answer = dir.join(format!("{what}.done"));
    let done = asked
        && wait_for(Duration::from_secs(300), || {
            look();
            answer.exists()
        });
    // The page looks every second or two.
    wait_for(Duration::from_secs(5), || {
        look();
        false
    });
    (done, seen)
}

/// What is written in a word registration window.
fn written(window: HWND) -> [String; 3] {
    [WORD_WORD, WORD_READING, WORD_COMMENT].map(|field| text_of(item(window, field)))
}

fn is_registered(host: &dyn UserDataHost, (reading, word): (&str, &str)) -> bool {
    host.entries().is_ok_and(|entries| {
        entries
            .iter()
            .any(|entry| entry.reading == reading && entry.word == word)
    })
}

/// Presses 登録 until the engine, which may just have been started, has
/// taken the word.
fn register(window: HWND) -> bool {
    wait_every(Duration::from_secs(1), Duration::from_secs(60), || {
        click(window, IDOK);
        text_of(item(window, WORD_STATUS)) == t(T::Registered)
    })
}

fn lines(text: &str) -> String {
    text.replace('\n', " / ")
}

impl Check {
    pub(super) fn across_update(&mut self, dir: &Path) {
        let Some(mut settings) = self.open_updates_page("across", "light") else {
            return;
        };
        let Some(mut word) = self.open(
            "across-word",
            &["word", "--selection-from-stdin"],
            Some(SELECTED_WORD),
            t(T::WordTitle),
        ) else {
            return self.close(settings, "across");
        };
        let window = settings.window;
        let page = || text_of(item(window, SETTINGS_UPDATE_STATE)).replace('\r', "");
        let button = settings_item(window, Item::Action(Action::CheckForUpdates));
        let installed = |version: &str| format!("インストールされているバージョン: {version}");
        self.check(
            "across/before",
            page().contains(&installed(BEFORE)),
            format!("the settings of the version before: {}", lines(&page())),
        );
        set_text(item(word.window, WORD_READING), SELECTED_READING);
        set_text(item(word.window, WORD_COMMENT), NOTE);
        let typed = [SELECTED_WORD, SELECTED_READING, NOTE].map(str::to_string);
        let engine = || {
            wait_for(Duration::from_secs(60), || {
                text_of(item(window, SETTINGS_ERROR)).is_empty()
            })
        };

        // An update that fails: Windows Installer undoes it.
        let (answered, seen) = done(dir, "broken", page);
        let last = page();
        self.check(
            "across-failed/page",
            answered
                && seen.iter().any(|said| said.contains(INSTALLING))
                && !seen.iter().any(|said| said.contains(UPDATED))
                && last.contains("を入れられませんでした")
                && last.contains(&installed(BEFORE)),
            format!(
                "one after the other, never that it was updated: {}",
                lines(&seen.join(" => "))
            ),
        );
        let label = text_of(button);
        self.check(
            "across-failed/button",
            label == text::item_label(LANG, Item::Action(Action::CheckForUpdates)),
            format!("the button is still: {label}"),
        );
        self.still_open("across-failed", &mut settings, &mut word, &typed);
        let answers = engine();
        self.check(
            "across-failed/engine",
            answers,
            format!(
                "the settings have the engine's values again: {answers} ({})",
                text_of(item(window, SETTINGS_ERROR))
            ),
        );
        self.shoot(&settings, "across-failed");

        // One that goes through.
        let (answered, seen) = done(dir, "good", page);
        let last = page();
        self.check(
            "across-updated/page",
            answered
                && seen.iter().any(|said| said.contains(INSTALLING))
                && last.starts_with(&format!("{VERSION} {UPDATED}"))
                && last.contains(&installed(VERSION)),
            format!("one after the other: {}", lines(&seen.join(" => "))),
        );
        let label = text_of(button);
        self.check(
            "across-updated/button",
            label == t(T::ReopenSettings) && is_enabled(button),
            format!("the button is now: {label}"),
        );
        self.still_open("across-updated", &mut settings, &mut word, &typed);
        self.shoot(&settings, "across-updated");
        self.shoot(&word, "across-updated-word");
        let answers = engine();
        let registered = register(word.window);
        let host = self.host();
        let there = host
            .as_ref()
            .is_some_and(|host| is_registered(&**host, (SELECTED_READING, SELECTED_WORD)));
        self.check(
            "across-updated/register",
            answers && registered && there,
            format!(
                "what was typed before the updates is registered by the new engine: {there}; the \
                 window says: {}",
                text_of(item(word.window, WORD_STATUS))
            ),
        );

        if let Some(host) = host {
            self.side_by_side(&settings, &*host);
        } else {
            self.check("across-both", false, "no host");
        }
        self.open_again(settings, button);
        self.clean_up();

        // Uninstalling closes them all, also the window whose program an
        // update has set aside.
        let open = word.child.try_wait().is_ok_and(|status| status.is_none());
        let (answered, _) = done(dir, "uninstall", String::new);
        let gone = wait_for(Duration::from_secs(10), || {
            word.child.try_wait().is_ok_and(|status| status.is_some())
                && windows_titled(t(T::SettingsTitle)).is_empty()
        });
        self.check(
            "across-uninstall/closed",
            answered && open && gone,
            format!("the windows were open ({open}) and are closed by uninstalling ({gone})"),
        );
        if !gone {
            let _ = word.child.kill();
        }
        self.crash_note("across");
    }

    /// Both windows are there, with what was typed.
    fn still_open(
        &mut self,
        name: &str,
        settings: &mut Opened,
        word: &mut Opened,
        typed: &[String; 3],
    ) {
        let runs = |opened: &mut Opened| {
            opened.child.try_wait().is_ok_and(|status| status.is_none())
                // SAFETY: a query on a window handle.
                && unsafe { IsWindowVisible(opened.window) } != 0
        };
        let (settings, word_runs) = (runs(settings), runs(word));
        let now = written(word.window);
        self.check(
            &format!("{name}/open"),
            settings && word_runs && now == *typed,
            format!(
                "the settings are open: {settings}; word registration: {word_runs}, with what \
                 was typed: {}",
                now.join(", ")
            ),
        );
    }

    /// The window of the version before, with a dialog of its own open, and
    /// one of the new version: what is changed in either stays.
    fn side_by_side(&mut self, settings: &Opened, host: &dyn UserDataHost) {
        let window = settings.window;
        let pid = settings.child.id();
        let value = |name: &str| host.setting(name).ok();
        let before = (value(LIVE), value(SUGGEST_SHOW));
        let live = |window: HWND| settings_item(window, Item::Toggle(Toggle::LiveConversion));
        let suggest = |window: HWND| settings_item(window, Item::Toggle(Toggle::Suggest));

        // Changed in the old window, which then has word registration open.
        toggle(window, live(window));
        let from_old = value(LIVE);
        self.check(
            "across-both/old-changes",
            from_old.is_some() && from_old != before.0,
            format!(
                "live conversion, switched in the window of the version before: {:?}, then \
                 {from_old:?}",
                before.0
            ),
        );
        let add = settings_item(window, Item::Action(Action::AddWord));
        // SAFETY: a query and a posted message: the answer to one that is
        // sent would come only when that window is closed.
        unsafe {
            let id = GetDlgCtrlID(add) as u16 as usize;
            PostMessageW(window, WM_COMMAND, id, add as LPARAM);
        }
        let mut nested = None;
        wait_for(Duration::from_secs(10), || {
            nested = window_of(pid, t(T::WordTitle));
            nested.is_some()
        });
        let Some(nested) = nested else {
            return self.check("across-both/nested", false, "no word registration opened");
        };
        set_text(item(nested, WORD_READING), SECOND.0);
        set_text(item(nested, WORD_WORD), SECOND.1);
        set_text(item(nested, WORD_COMMENT), NOTE);
        let typed = written(nested);

        let title = t(T::SettingsTitle);
        let Some(new) = self.open("across-both", &["--theme", "light"], None, title) else {
            return;
        };
        show_updates(new.window);
        let said = text_of(item(new.window, SETTINGS_UPDATE_STATE)).replace('\r', "");
        let both = windows_titled(title).len();
        self.check(
            "across-both/new",
            both == 2
                && said.contains(&format!("インストールされているバージョン: {VERSION}"))
                && !said.contains("前のバージョンのままです"),
            format!(
                "{both} settings windows; the new one says: {}",
                lines(&said)
            ),
        );
        self.shoot(&new, "across-both");
        // It shows what the other changed, and changes another setting.
        let shown = is_checked(live(new.window));
        toggle(new.window, suggest(new.window));
        let from_new = value(SUGGEST_SHOW);
        let registered = register(nested);
        let there = is_registered(host, SECOND);
        let after = (value(LIVE), value(SUGGEST_SHOW));
        self.check(
            "across-both/nothing-lost",
            typed == [SECOND.1, SECOND.0, NOTE]
                && Some(shown) == from_old.as_ref().map(|value| value == "on")
                && from_new.is_some()
                && from_new != before.1
                && registered
                && there
                && after == (from_old.clone(), from_new.clone()),
            format!(
                "the new window shows live conversion as the other set it ({shown}) and changes \
                 the suggestions ({:?}, then {from_new:?}); the word typed in the old one is \
                 registered ({there}); at the end the host has {after:?}",
                before.1
            ),
        );

        // The new one closed first: the other stays, to open it again.
        self.close(new, "across-both");
        // SAFETY: a posted message.
        unsafe { PostMessageW(nested, WM_CLOSE, 0, 0) };
        sleep(Duration::from_secs(4));
        let stays = window_of(pid, title).is_some();
        self.check(
            "across-both/old-stays",
            stays,
            format!("without a new window, that of the version before stays: {stays}"),
        );
        for (name, value) in [(LIVE, before.0), (SUGGEST_SHOW, before.1)] {
            let put_back = host.set_setting(name, value.as_deref().unwrap_or(""));
            self.check(
                &format!("across-both/{name}"),
                put_back.is_ok(),
                format!("put back: {put_back:?}"),
            );
        }
    }

    /// 「設定を開き直す」: the new version's window opens, and this one
    /// closes.
    fn open_again(&mut self, mut settings: Opened, button: HWND) {
        let title = t(T::SettingsTitle);
        let old = settings.child.id();
        // SAFETY: a query on a window handle.
        let id = unsafe { GetDlgCtrlID(button) };
        let pressed = Instant::now();
        click(settings.window, id);
        let mut status = None;
        let closed = wait_for(Duration::from_secs(30), || {
            status = settings.child.try_wait().ok().flatten();
            status.is_some()
        });
        let took = pressed.elapsed();
        let windows = windows_titled(title);
        let new = windows.iter().find(|(_, pid)| *pid != old);
        let mut said = String::new();
        if let Some(&(window, _)) = new {
            show_updates(window);
            said = text_of(item(window, SETTINGS_UPDATE_STATE)).replace('\r', "");
            self.shoot_window(window, "across-reopened");
        }
        self.check(
            "across-reopened",
            closed
                && status.is_some_and(|status| status.success())
                && windows.len() == 1
                && said.contains(&format!("インストールされているバージョン: {VERSION}"))
                && !said.contains("前のバージョンのままです"),
            format!(
                "after {} ms the window of the version before was closed: {closed} ({status:?}); \
                 {} settings window(s), which say: {}",
                took.as_millis(),
                windows.len(),
                lines(&said)
            ),
        );
        if !closed {
            let _ = settings.child.kill();
        }
    }
}
