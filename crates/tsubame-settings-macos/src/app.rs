//! The settings window as the Swift layer draws it: the Mac's pages
//! (`settings::MAC_PAGES`), each item with its label, its help and what
//! the engine host reports, as one JSON document ([`App::view`]), and the
//! changes the user makes ([`App::toggle`], [`App::choose`]).
//!
//! The document:
//!
//! ```json
//! {"title": "tsubame の設定", "connecting": false, "error": null,
//!  "message": null, "connectingText": "…", "retry": "もう一度接続する",
//!  "pages": [{"key": "general", "title": "全般", "groups": [
//!    {"title": "入力方式", "items": [
//!      {"id": "choice:input.method", "kind": "choice",
//!       "label": "ローマ字入力・かな入力", "help": "…", "enabled": true,
//!       "on": null, "choices": ["ローマ字入力", "かな入力"],
//!       "selected": 0, "text": ""}]}]}]}
//! ```
//!
//! The 更新 page's switch (`updates`) is the updater's preference, which
//! the Swift layer reads and writes itself and hands over with
//! [`App::set_updates`]; every other item is the host's.
//!
//! `kind` is `toggle` (a switch: `on`), `choice` (one of `choices`:
//! `selected`), `button`, `text` (a line or a few, under `label` if there
//! is one) or `card` (a titled box of lines). `connecting` is true until
//! the host has been asked; `error` says why nothing is known (every
//! switch, choice and button but the updater's switch is disabled then);
//! `message` is what the last change came to, if it failed. An item is
//! named by its `id` in the calls back.

use tsubame_ipc::client::Client;
use tsubame_ipc::clock::LocalTime;
use tsubame_ipc::transport::Endpoint;
use tsubame_settings::host::{self, HostError};
use tsubame_settings::learned::List;
use tsubame_settings::settings::{
    Action, Count, Item, LaneSummary, LastCheck, Safety, Settings, System, Updates, items_on, pages,
};
use tsubame_settings::text::{self, Lang, T};
use tsubame_settings::updating::seconds;

use crate::importing::Importing;
use crate::json::Object;
use crate::lists::{Dictionary, Learned};

/// The app's system and language.
pub(crate) const SYSTEM: System = System::MacOs;
pub(crate) const LANG: Lang = Lang::Ja;

/// The version of tsubame this app belongs to: it is built with the
/// bundle's other programs.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The settings window's state.
#[derive(Debug)]
pub struct App {
    /// How the host is reached; `None` if the app was not told (the
    /// service or the hash of the host's code in its Info.plist is
    /// malformed, or a development build has no hash): nothing is then
    /// asked.
    pub(crate) endpoint: Option<Endpoint>,
    pub(crate) client: Option<Client>,
    pub(crate) settings: Settings,
    /// Whether the host has been asked yet.
    asked: bool,
    /// What the last change came to, if it failed.
    message: Option<String>,
    /// The dictionary tool's window ([`crate::lists`]).
    pub(crate) dictionary: Dictionary,
    /// The window of a list of what was learned, while it is open.
    pub(crate) learned: Option<Learned>,
    /// The import window, while it is open ([`crate::importing`]).
    pub(crate) importing: Option<Importing>,
}

impl App {
    /// The window before anything is asked. `data_dir` is the folder of
    /// the user's data, as the 覚えたこと page names it: the app finds it
    /// itself (in App Sandbox the home directory it is told is its
    /// container's).
    pub fn new(endpoint: Option<Endpoint>, data_dir: Option<String>) -> App {
        let mut settings = Settings::new();
        settings.set_data_dir(data_dir);
        App {
            endpoint,
            client: None,
            settings,
            asked: false,
            message: None,
            dictionary: Dictionary::default(),
            learned: None,
            importing: None,
        }
    }

    /// Asks the host again; connects first if there is no connection.
    pub fn refresh(&mut self) {
        self.asked = true;
        self.message = None;
        let had = self.client.is_some();
        self.ask();
        // A connection made before that broke since (the host ended, and
        // launchd may have started it again): once more, on a new one.
        if had && self.client.is_none() {
            self.ask();
        }
    }

    fn ask(&mut self) {
        match connected(&mut self.client, self.endpoint.as_ref()) {
            Ok(client) => self.settings.refresh(client),
            Err(error) => self.settings.unreachable(error),
        }
        self.drop_broken(self.settings.error());
    }

    /// Switches the switch `id` on or off, then reads everything back.
    pub fn toggle(&mut self, id: &str, on: bool) {
        let result = match connected(&mut self.client, self.endpoint.as_ref()) {
            Err(error) => Err(error),
            Ok(client) => match item(id) {
                Some(Item::Toggle(toggle)) => self.settings.set(client, toggle, on),
                _ => Err(HostError::Refused),
            },
        };
        self.after(result);
    }

    /// Chooses value `index` of the choice `id`, then reads everything back.
    pub fn choose(&mut self, id: &str, index: usize) {
        let result = match connected(&mut self.client, self.endpoint.as_ref()) {
            Err(error) => Err(error),
            Ok(client) => match item(id) {
                Some(Item::Choice(choice)) => self.settings.choose(client, choice, index),
                _ => Err(HostError::Refused),
            },
        };
        self.after(result);
    }

    /// The updater's switch and what it last found, as the Swift layer read
    /// them from its preferences (docs/updater.md, "macOS"): `on`, the
    /// user's (absent: on) or the organisation's; `forced`, whether a
    /// configuration profile decides; `last`, the lines of `LastCheck`;
    /// `now`, the clock, in seconds since 1970, and `local`, which tells
    /// such a moment by the Mac's time zone.
    /// The updater is in every bundle, so it is always there to switch.
    pub fn set_updates(
        &mut self,
        on: bool,
        forced: bool,
        last: Option<&str>,
        now: u64,
        local: impl Fn(u64) -> Option<LocalTime>,
    ) {
        let last = last.and_then(LastCheck::parse).map(|last| LastCheck {
            local: seconds(&last.checked).and_then(local).map(|time| {
                format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}",
                    time.year, time.month, time.day, time.hour, time.minute
                )
            }),
            ..last
        });
        self.settings.set_updates(Updates {
            answer: Some(on),
            policy: forced.then_some(on),
            installed: true,
            last,
            older: Vec::new(),
            now: Some(now),
        });
    }

    /// What a change came to. The model read the host's values back after
    /// it; a host that could not be reached is said to be so.
    fn after(&mut self, result: Result<(), HostError>) {
        self.asked = true;
        if let Err(error) = result
            && self.client.is_none()
        {
            self.settings.unreachable(error);
        }
        self.message = result
            .err()
            .map(|error| text::host_error_on(LANG, SYSTEM, error).to_string());
        self.drop_broken(self.settings.error());
    }

    /// Forgets a connection that no longer answers: the next request
    /// connects again (a host that launchd started again, say).
    pub(crate) fn drop_broken(&mut self, error: Option<HostError>) {
        if matches!(error, Some(HostError::NotRunning | HostError::Lost)) {
            self.client = None;
        }
    }

    /// The whole window, as JSON (see the module's documentation).
    pub fn view(&self) -> String {
        let mut out = String::new();
        let mut root = Object::new(&mut out);
        root.string("title", T::SettingsTitle.get(LANG))
            .bool("connecting", !self.asked)
            .optional_string(
                "error",
                self.settings
                    .error()
                    .filter(|_| self.asked)
                    .map(|error| text::host_error_on(LANG, SYSTEM, error)),
            )
            .optional_string("message", self.message.as_deref())
            .string("connectingText", T::Connecting.get(LANG))
            .string("retry", T::Retry.get(LANG))
            .objects("pages", pages(SYSTEM), |page_json, page| {
                page_json
                    .string("key", page_key(page.title))
                    .string("title", page.title.get(LANG))
                    .objects("groups", page.groups, |group_json, group| {
                        group_json.string("title", group.title.get(LANG)).objects(
                            "items",
                            group.items,
                            |item_json, item| self.item(item_json, *item),
                        );
                    });
            });
        root.end();
        out
    }

    fn item(&self, json: &mut Object<'_>, item: Item) {
        let settings = &self.settings;
        let enabled = self.asked && settings.enabled(item);
        let mut kind = "text";
        let mut on = None;
        let mut choices: Vec<&'static str> = Vec::new();
        let mut selected = None;
        let mut said = String::new();
        let mut help = text::item_help_on(LANG, SYSTEM, item).map(str::to_string);
        match item {
            Item::Toggle(toggle) => {
                kind = "toggle";
                on = settings.toggle(toggle);
            }
            Item::Choice(choice) => {
                kind = "choice";
                choices = choice
                    .values()
                    .iter()
                    .map(|value| text::choice_value(LANG, choice, value))
                    .collect();
                selected = settings.choice(choice);
            }
            Item::Action(_) => kind = "button",
            // The updater's switch: its preferences, which the Swift layer
            // reads and writes (swift/Updater.swift), never the host's.
            Item::Updates => {
                kind = "toggle";
                on = settings.updates().map(Updates::on);
            }
            // Nothing while it is not known: the error says why.
            Item::Count(count) => {
                if let Some(value) = settings.count(count) {
                    said = text::count(LANG, count, Some(value));
                }
            }
            Item::NeuralLane => {
                said = text::neural_state_on(LANG, SYSTEM, settings.neural());
                if settings.lane() == LaneSummary::NoModel {
                    said.push('\n');
                    said.push_str(text::neural_how_to_get(LANG, SYSTEM));
                }
            }
            Item::UpdateStatus => said = text::mac_updates(LANG, VERSION, settings.updates()),
            Item::Learned => said = text::learned_sizes(LANG, settings),
            Item::Safety(safety) => {
                kind = "card";
                said = text::safety_on(LANG, SYSTEM, safety, settings);
            }
        }
        if help.as_deref() == Some("") {
            help = None;
        }
        json.string("id", &id(item))
            .string("kind", kind)
            .string("label", &text::item_label_on(LANG, SYSTEM, item))
            .optional_string("help", help.as_deref())
            .bool("enabled", enabled)
            .optional_bool("on", on)
            .strings("choices", &choices)
            .optional_number("selected", selected)
            .string("text", &said);
    }
}

/// The connection, made if there is none. A window waits for it, with the
/// deadlines of `tsubame_settings::host::connect`.
pub(crate) fn connected<'a>(
    slot: &'a mut Option<Client>,
    endpoint: Option<&Endpoint>,
) -> Result<&'a Client, HostError> {
    if slot.is_none() {
        let endpoint = endpoint.ok_or(HostError::NotRunning)?;
        *slot = Some(host::connect(endpoint)?);
    }
    slot.as_ref().ok_or(HostError::NotRunning)
}

/// An item's name in the JSON and in the calls back.
pub fn id(item: Item) -> String {
    match item {
        Item::Toggle(toggle) => format!("toggle:{}", toggle.setting().unwrap_or("learning")),
        Item::Choice(choice) => format!("choice:{}", choice.name()),
        Item::Action(action) => format!(
            "action:{}",
            match action {
                Action::ClearLearning => "clear-learning",
                Action::AddWord => "add-word",
                Action::OpenDictionary => "dictionary",
                Action::ImportDictionary => "import",
                Action::RomajiTable => "romaji-table",
                Action::KeyTable => "key-table",
                Action::ClearHistory => "clear-history",
                Action::CheckForUpdates => "check-for-updates",
                Action::ShowLearned(List::Spellings) => "show-spellings",
                Action::ShowLearned(List::Words) => "show-words",
                Action::ShowLearned(List::History) => "show-history",
                Action::ShowLearned(List::Hidden) => "show-hidden",
                Action::OpenDataFolder => "open-data-folder",
            }
        ),
        Item::Count(count) => format!(
            "count:{}",
            match count {
                Count::Entries => "entries",
                Count::Lessons => "lessons",
                Count::History => "history",
            }
        ),
        Item::NeuralLane => "neural".to_string(),
        Item::Updates => "updates".to_string(),
        Item::UpdateStatus => "update-status".to_string(),
        Item::Learned => "learned".to_string(),
        Item::Safety(safety) => format!(
            "safety:{}",
            match safety {
                Safety::Model => "model",
                Safety::Network => "network",
                Safety::Private => "private",
                Safety::Sandboxed => "sandboxed",
                Safety::Storage => "storage",
            }
        ),
    }
}

/// The item of the Mac's pages named `id`.
pub fn item(id: &str) -> Option<Item> {
    items_on(SYSTEM).find(|item| self::id(*item) == id)
}

/// A page's name for the Swift layer, which gives each page its symbol.
fn page_key(title: T) -> &'static str {
    match title {
        T::PageGeneral => "general",
        T::PageKeys => "keys",
        T::PageInput => "input",
        T::PageSuggest => "suggest",
        T::PageDictionary => "dictionary",
        T::PageLearned => "learned",
        T::PageSafety => "safety",
        T::PageNeural => "neural",
        T::PageUpdates => "updates",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsubame_settings::settings::{Choice, Toggle};

    #[test]
    fn every_item_has_its_own_name_and_every_page_its_key() {
        let all: Vec<Item> = items_on(SYSTEM).collect();
        for (index, one) in all.iter().enumerate() {
            assert_eq!(item(&id(*one)), Some(*one));
            for other in &all[..index] {
                assert_ne!(id(*one), id(*other));
            }
        }
        assert_eq!(item("toggle:nothing"), None);
        for page in pages(SYSTEM) {
            assert_ne!(page_key(page.title), "other", "{:?}", page.title);
        }
        assert_eq!(id(Item::Toggle(Toggle::Learning)), "toggle:learning");
        assert_eq!(id(Item::Choice(Choice::KeyPreset)), "choice:keys.preset");
    }

    #[test]
    fn before_anything_is_asked_nothing_is_said_to_be_wrong() {
        let app = App::new(None, None);
        let view = app.view();
        assert!(
            view.starts_with("{\"title\":\"tsubame の設定\",\"connecting\":true,\"error\":null,")
        );
        assert!(!view.contains("\"enabled\":true"), "{view}");
        for title in [
            "全般",
            "キー操作",
            "入力",
            "サジェスト",
            "辞書と学習",
            "覚えたこと",
            "安全のしくみ",
            "言語モデル",
            "更新",
        ] {
            assert!(view.contains(&format!("\"title\":\"{title}\"")), "{title}");
        }
    }

    #[test]
    fn without_a_way_to_the_host_the_window_says_it_cannot_connect() {
        let mut app = App::new(None, None);
        app.refresh();
        let view = app.view();
        assert!(view.contains("\"connecting\":false"));
        assert!(view.contains("に接続できません"), "{view}");
        app.toggle("toggle:live", false);
        assert!(
            app.view().contains("\"message\":\"tsubame のエンジン"),
            "{}",
            app.view()
        );
    }

    /// The 更新 page's switch is the updater's preference, as the Swift
    /// layer read it: on unless switched off, greyed out when a
    /// configuration profile decides, and what the updater last found.
    #[test]
    fn the_updates_page_has_the_updaters_switch_and_last_result() {
        let mut app = App::new(None, None);
        app.refresh();
        let item_of = |view: &str| {
            let start = view
                .find("\"id\":\"updates\"")
                .expect("the switch is on a page");
            let end = view[start..].find('}').unwrap() + start;
            view[start..end].to_string()
        };
        let last = "checked 2026-12-22T10:00:00Z\noutcome offered\nversion 0.6.0\nresult opened\n";
        // An hour after that check.
        let now = 1_797_937_200;
        // Nine hours ahead of UTC.
        let japan = |seconds| {
            assert_eq!(seconds, now - 60 * 60);
            Some(LocalTime {
                year: 2026,
                month: 12,
                day: 22,
                hour: 19,
                minute: 0,
                second: 0,
            })
        };
        app.set_updates(true, false, Some(last), now, japan);
        let view = app.view();
        let switch = item_of(&view);
        assert!(switch.contains("\"kind\":\"toggle\""), "{switch}");
        assert!(
            switch.contains("\"label\":\"更新を自動で確認する\""),
            "{switch}"
        );
        assert!(switch.contains("\"on\":true"), "{switch}");
        // Not the host's: there to switch also while the host is not.
        assert!(switch.contains("\"enabled\":true"), "{switch}");
        assert!(switch.contains("インストーラーで開きます"), "{switch}");
        assert!(
            view.contains("0.6.0 をダウンロードして確かめ、インストーラーで開きました。"),
            "{view}"
        );
        assert!(!view.contains("2 週間以上"), "{view}");
        // By the Mac's clock; as it was written where that is not known.
        assert!(
            view.contains("最後の確認: 2026-12-22 19:00\\n0.6.0"),
            "{view}"
        );
        app.set_updates(true, false, Some(last), now, |_| None);
        let view = app.view();
        assert!(
            view.contains("最後の確認: 2026-12-22 10:00 (UTC)\\n0.6.0"),
            "{view}"
        );
        // Two weeks without another check.
        app.set_updates(true, false, Some(last), now + 14 * 24 * 60 * 60, japan);
        let view = app.view();
        assert!(
            view.contains("2 週間以上、更新を確認できていません。"),
            "{view}"
        );
        // Switched off by the user, and by an organisation.
        app.set_updates(false, false, None, now, japan);
        let view = app.view();
        assert!(item_of(&view).contains("\"on\":false"));
        assert!(view.contains("最後の確認: まだありません"), "{view}");
        app.set_updates(false, true, None, now, japan);
        let view = app.view();
        assert!(item_of(&view).contains("\"enabled\":false"));
        assert!(view.contains("組織の設定でオフになっています。"), "{view}");
    }
}
