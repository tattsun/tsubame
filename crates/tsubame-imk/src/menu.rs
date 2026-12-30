//! The input method's own items in the input menu, above 設定を開く…:
//! private mode, history suggestions off while presenting, direct input in
//! the application in front, and clearing the input history and what was
//! learned. See docs/macos-frontend.md, "The input menu".
//!
//! Each item is one of the host's settings or requests, made on the input
//! method's own connection (the Mach service), as the Windows settings
//! window makes them:
//!
//! * プライベート モード: the host's `private` setting, kept in its memory
//!   only, as on Windows (off again when the host restarts);
//! * 発表中は履歴を出さない: `suggest.history` off, until it is chosen
//!   again; the settings app's switch for suggestions from the input
//!   history and the user dictionary is the same setting;
//! * このアプリでは直接入力: the application's bundle identifier in
//!   `direct.apps`. In those applications the input method converts
//!   nothing and sends the host nothing that is typed
//!   ([`crate::core::Core::activate`]). The identifier is the one the
//!   application gives, and it can give any. That is enough here because
//!   the item only takes something away: an application that gives
//!   another's identifier loses conversion in itself, and nothing more. No
//!   rule that gives an application something may rest on it;
//! * 入力履歴を消去… and 学習した内容を消去…: the host's requests, after
//!   the question the Windows settings window asks (`Session.swift` asks
//!   it).
//!
//! The words are the Windows settings window's where it has the same
//! control, as a Mac writes them (no access keys, "…" for "..."); a test
//! holds them to it (`tests/menu_words.rs`).

use std::fmt::Write;

use tsubame_ipc::client::ClientError;
use tsubame_ipc::proto::ErrorCode;
use tsubame_ipc::settings::MAX_DIRECT_APPS_BYTES;

use crate::reply::string;

/// The item that switches private mode.
pub const PRIVATE: &str = "プライベート モード";
/// The item that hides the history's suggestions while presenting.
pub const PRESENTING: &str = "発表中は履歴を出さない";
/// The item that switches direct input in the application in front.
pub const DIRECT: &str = "このアプリでは直接入力";
/// The item that clears the input history.
pub const CLEAR_HISTORY: &str = "入力履歴を消去…";
/// The item that clears what was learned.
pub const CLEAR_LEARNING: &str = "学習した内容を消去…";
/// The item that opens the settings app (`SettingsApp.swift`).
pub const OPEN_SETTINGS: &str = "設定を開く…";

/// The question before the input history is cleared: the Windows settings
/// window's.
pub const CLEAR_HISTORY_QUESTION: &str = "入力履歴をすべて消去します。これまでに確定した語句は、辞書にあるものを除いて、サジェストに出なくなります。サジェストから消した候補は、また出るようになります。元に戻すことはできません。よろしいですか?";
/// The question before what was learned is cleared.
pub const CLEAR_LEARNING_QUESTION: &str = "学習した内容と入力履歴をすべて消去します。サジェストから消した候補は、また出るようになります。元に戻すことはできません。よろしいですか?";
/// What is said once the input history is cleared.
pub const HISTORY_CLEARED: &str = "入力履歴を消去しました。";
/// What is said once what was learned is cleared.
pub const LEARNING_CLEARED: &str = "学習した内容を消去しました。";
/// The button that answers a question yes, as the Mac's settings app names
/// the button of a question by what it does.
pub const CLEAR: &str = "消去";
/// The button that answers no.
pub const CANCEL: &str = "キャンセル";
/// The button under what is said.
pub const OK: &str = "OK";

/// What is said when the connection to the host failed: the settings
/// window's words.
pub const LOST: &str = "エンジンとの接続が切れました。もう一度お試しください。";
/// When the host is still loading its dictionary.
pub const STARTING: &str =
    "エンジンが辞書を読み込んでいます。少し待ってからもう一度お試しください。";
/// When the host keeps no user data.
pub const NO_USER_DATA: &str =
    "接続したエンジンは利用者のデータ(ユーザー辞書と学習)を扱っていません。";
/// When the host is older than the item.
pub const TOO_OLD: &str = "動いているエンジン(tsubame-host)が古く、この操作に対応していません。ログアウトしてログインし直すと、新しいエンジンが起動します。";
/// When the host failed otherwise.
pub const FAILED: &str = "エンジンでエラーが起きました。もう一度お試しください。";
/// When `direct.apps` would be longer than the host keeps.
pub const TOO_MANY_APPS: &str =
    "直接入力にするアプリが多すぎます。ほかのアプリを外してから、もう一度お試しください。";

/// What a failed request says to the user.
pub fn failure(error: &ClientError) -> &'static str {
    match error {
        ClientError::Host(ErrorCode::NotReady) => STARTING,
        ClientError::Host(ErrorCode::UserDataUnavailable) => NO_USER_DATA,
        ClientError::Host(ErrorCode::Unsupported) => TOO_OLD,
        ClientError::Connect(_)
        | ClientError::TimedOut
        | ClientError::Disconnected
        | ClientError::Protocol(_) => LOST,
        ClientError::Host(_) | ClientError::InvalidRequest(_) => FAILED,
    }
}

/// An item of the menu, by the name the Swift layer knows it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Private,
    Presenting,
    Direct,
    ClearHistory,
    ClearLearning,
    OpenSettings,
}

impl Item {
    /// Every item, in the menu's order.
    pub const ALL: [Item; 6] = [
        Item::Private,
        Item::Presenting,
        Item::Direct,
        Item::ClearHistory,
        Item::ClearLearning,
        Item::OpenSettings,
    ];

    /// Its name between the core and the Swift layer.
    pub fn id(self) -> &'static str {
        match self {
            Item::Private => "private",
            Item::Presenting => "presenting",
            Item::Direct => "direct",
            Item::ClearHistory => "clear-history",
            Item::ClearLearning => "clear-learning",
            Item::OpenSettings => "settings",
        }
    }

    /// The item of a name.
    pub fn parse(id: &str) -> Option<Item> {
        Item::ALL.into_iter().find(|item| item.id() == id)
    }

    /// What the menu shows.
    pub fn title(self) -> &'static str {
        match self {
            Item::Private => PRIVATE,
            Item::Presenting => PRESENTING,
            Item::Direct => DIRECT,
            Item::ClearHistory => CLEAR_HISTORY,
            Item::ClearLearning => CLEAR_LEARNING,
            Item::OpenSettings => OPEN_SETTINGS,
        }
    }

    /// The question asked before it is done, if one is.
    pub fn question(self) -> Option<&'static str> {
        match self {
            Item::ClearHistory => Some(CLEAR_HISTORY_QUESTION),
            Item::ClearLearning => Some(CLEAR_LEARNING_QUESTION),
            _ => None,
        }
    }
}

/// What the host said of the menu's settings when the menu opened; `None`:
/// not known (no connection, or a host that does not have it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    /// Whether private mode is on.
    pub private: Option<bool>,
    /// Whether suggestions come from the input history and the user
    /// dictionary (`suggest.history`).
    pub history: Option<bool>,
    /// Whether the application in front is one of `direct.apps`; `None`
    /// also when it gave no bundle identifier that can be one.
    pub direct: Option<bool>,
    /// Whether the input method is connected to the host: the requests
    /// that clear can be made.
    pub connected: bool,
}

/// One line of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The item; `None` for a separator.
    pub item: Option<Item>,
    /// Whether it has a check mark.
    pub checked: bool,
    /// Whether it can be chosen.
    pub enabled: bool,
}

/// The menu for `state`: the switches, the two that clear, then
/// 設定を開く…, with a separator between each group.
pub fn entries(state: State) -> Vec<Entry> {
    let switch = |item, on: Option<bool>| Entry {
        item: Some(item),
        checked: on == Some(true),
        enabled: on.is_some(),
    };
    let request = |item| Entry {
        item: Some(item),
        checked: false,
        enabled: state.connected,
    };
    let separator = Entry {
        item: None,
        checked: false,
        enabled: false,
    };
    vec![
        switch(Item::Private, state.private),
        switch(Item::Presenting, state.history.map(|on| !on)),
        switch(Item::Direct, state.direct),
        separator,
        request(Item::ClearHistory),
        request(Item::ClearLearning),
        separator,
        Entry {
            item: Some(Item::OpenSettings),
            checked: false,
            enabled: true,
        },
    ]
}

/// The menu as JSON, for the Swift layer, with the buttons of the window
/// that asks and tells:
///
/// ```json
/// {"entries": [{"id": "private", "title": "プライベート モード", "checked": false,
///               "enabled": true, "question": null}, {"id": "-"}, ...],
///  "buttons": {"yes": "消去", "no": "キャンセル", "ok": "OK"}}
/// ```
pub fn to_json(entries: &[Entry]) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("{\"entries\":[");
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let Some(item) = entry.item else {
            out.push_str("{\"id\":\"-\"}");
            continue;
        };
        let _ = write!(out, "{{\"id\":\"{}\",\"title\":", item.id());
        string(&mut out, item.title());
        let _ = write!(
            out,
            ",\"checked\":{},\"enabled\":{},\"question\":",
            entry.checked, entry.enabled
        );
        match item.question() {
            Some(question) => string(&mut out, question),
            None => out.push_str("null"),
        }
        out.push('}');
    }
    out.push_str("],\"buttons\":{\"yes\":");
    string(&mut out, CLEAR);
    out.push_str(",\"no\":");
    string(&mut out, CANCEL);
    out.push_str(",\"ok\":");
    string(&mut out, OK);
    out.push_str("}}");
    out
}

/// Whether `id` can be a bundle identifier: 1 to 255 letters, digits,
/// hyphens and periods (`CFBundleIdentifier`). What an application says
/// is checked by this before it is used or kept.
pub fn is_bundle_id(id: &str) -> bool {
    (1..=255).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && id.bytes().any(|b| b != b'.')
}

/// The applications of a `direct.apps` value: its words that can be bundle
/// identifiers, each once. A word that cannot be one (the value can be
/// set with the command-line tool) is left out.
pub fn apps(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in value.split_ascii_whitespace() {
        if is_bundle_id(word) && !listed(&out, word) {
            out.push(word.to_string());
        }
    }
    out
}

/// Whether `app` is in `apps`. Bundle identifiers are compared without
/// regard to case, as Launch Services compares them.
pub fn listed(apps: &[String], app: &str) -> bool {
    apps.iter().any(|listed| listed.eq_ignore_ascii_case(app))
}

/// `apps` with `app` in it (`on`) or not, as the value to set; `None` if
/// that would be longer than the host keeps.
pub fn with_app(apps: &[String], app: &str, on: bool) -> Option<(Vec<String>, String)> {
    let mut changed: Vec<String> = apps
        .iter()
        .filter(|listed| !listed.eq_ignore_ascii_case(app))
        .cloned()
        .collect();
    if on {
        changed.push(app.to_string());
    }
    let value = changed.join(" ");
    (value.len() <= MAX_DIRECT_APPS_BYTES).then_some((changed, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_identifiers_are_checked() {
        assert!(is_bundle_id("com.apple.Terminal"));
        assert!(is_bundle_id("io.github.tattsun.text-probe"));
        assert!(!is_bundle_id(""));
        assert!(!is_bundle_id("..."));
        assert!(!is_bundle_id("com.example app"));
        assert!(!is_bundle_id("com.example/../x"));
        assert!(!is_bundle_id("日本語"));
        assert!(!is_bundle_id(&"a".repeat(256)));
    }

    #[test]
    fn the_list_drops_what_cannot_be_an_application_and_repeats() {
        assert_eq!(
            apps(" com.apple.Terminal  x/y com.APPLE.terminal\tcom.example.game "),
            ["com.apple.Terminal", "com.example.game"]
        );
        assert!(apps("").is_empty());
    }

    #[test]
    fn an_application_goes_in_and_out_of_the_list() {
        let list = apps("com.apple.Terminal");
        let (added, value) = with_app(&list, "com.example.game", true).unwrap();
        assert_eq!(value, "com.apple.Terminal com.example.game");
        assert!(listed(&added, "COM.example.GAME"));
        let (removed, value) = with_app(&added, "com.apple.terminal", false).unwrap();
        assert_eq!(value, "com.example.game");
        assert!(!listed(&removed, "com.apple.Terminal"));
        // Added twice, kept once.
        let (_, value) = with_app(&added, "com.example.game", true).unwrap();
        assert_eq!(value, "com.apple.Terminal com.example.game");
    }

    #[test]
    fn a_list_longer_than_the_host_keeps_is_not_made() {
        let many: Vec<String> = (0..200).map(|n| format!("com.example.app{n:04}")).collect();
        assert!(with_app(&many, "com.example.one-more", true).is_none());
        assert!(with_app(&many[..10], "com.example.one-more", true).is_some());
    }

    #[test]
    fn what_is_not_known_cannot_be_chosen() {
        let unknown = entries(State::default());
        let enabled: Vec<&str> = unknown
            .iter()
            .filter(|entry| entry.enabled)
            .filter_map(|entry| entry.item.map(Item::id))
            .collect();
        assert_eq!(enabled, ["settings"]);
        let known = entries(State {
            private: Some(true),
            history: Some(false),
            direct: Some(false),
            connected: true,
        });
        let checked: Vec<&str> = known
            .iter()
            .filter(|entry| entry.checked)
            .filter_map(|entry| entry.item.map(Item::id))
            .collect();
        // History suggestions off: 発表中は履歴を出さない has the mark.
        assert_eq!(checked, ["private", "presenting"]);
        assert!(
            known
                .iter()
                .all(|entry| entry.item.is_none() || entry.enabled)
        );
    }

    #[test]
    fn the_menu_reads_as_json() {
        let json = to_json(&entries(State {
            private: Some(false),
            history: Some(true),
            direct: None,
            connected: true,
        }));
        assert!(json.starts_with(
            "{\"entries\":[{\"id\":\"private\",\"title\":\"プライベート モード\",\"checked\":false,\"enabled\":true,\"question\":null},"
        ));
        assert!(json.contains("{\"id\":\"direct\",\"title\":\"このアプリでは直接入力\",\"checked\":false,\"enabled\":false,\"question\":null},{\"id\":\"-\"}"));
        assert!(json.contains(&format!("\"question\":\"{CLEAR_HISTORY_QUESTION}\"")));
        assert!(json.ends_with(
            "{\"id\":\"settings\",\"title\":\"設定を開く…\",\"checked\":false,\"enabled\":true,\"question\":null}],\
             \"buttons\":{\"yes\":\"消去\",\"no\":\"キャンセル\",\"ok\":\"OK\"}}"
        ));
        for item in Item::ALL {
            assert_eq!(Item::parse(item.id()), Some(item));
        }
        assert_eq!(Item::parse("-"), None);
    }

    /// The Swift layer's tests decode the same menu (`swift-tests/main.swift`):
    /// private mode on, in an application with direct input.
    #[test]
    fn the_swift_tests_decode_the_menu_the_core_makes() {
        let json = to_json(&entries(State {
            private: Some(true),
            history: Some(false),
            direct: Some(true),
            connected: true,
        }));
        let fixture = include_str!("../swift-tests/menu.json");
        if json != fixture.trim_end() {
            panic!("swift-tests/menu.json is not what the core makes now; make it:\n{json}");
        }
    }
}
