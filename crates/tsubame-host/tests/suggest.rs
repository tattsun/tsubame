//! Suggestions while typing, through the host: what a frontend is sent with
//! each composition, what a commit of a suggestion teaches, what is kept on
//! disk and how it is forgotten. Runs on every platform.

mod common;
#[path = "../../tsubame-ipc/tests/common/sealing.rs"]
mod sealing;

use std::path::PathBuf;
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_host::event::Event;
use tsubame_host::settings::SETTINGS_FILE;
use tsubame_host::userdata::{
    DAMAGED_HIDDEN_FILE, DAMAGED_HISTORY_FILE, HIDDEN_FILE, HISTORY_FILE,
};
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::proto::{Composition, ErrorCode, Setting, SuggestionSource, UserEntry, Want};
use tsubame_ipc::settings::{
    PRIVATE, SUGGEST_COUNT, SUGGEST_DICTIONARY, SUGGEST_HIDDEN, SUGGEST_HISTORY, SUGGEST_MIN_CHARS,
    SUGGEST_SHOW, Suggest,
};

const WAIT: Duration = Duration::from_secs(20);

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

fn options(fixture: &Fixture) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = Duration::from_millis(20);
    options
}

fn host(fixture: &Fixture) -> Host {
    fixture.host_with(options(fixture))
}

fn file(fixture: &Fixture, name: &str) -> Option<String> {
    std::fs::read(user_dir(fixture).join(name))
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The text of the history on disk, which is encrypted on Windows.
fn history_text(fixture: &Fixture) -> Option<String> {
    let bytes = std::fs::read(user_dir(fixture).join(HISTORY_FILE)).ok()?;
    let text = sealing::text_of(&bytes).expect("the history can be read by its user");
    Some(String::from_utf8(text).expect("the history is text"))
}

fn exists(fixture: &Fixture, name: &str) -> bool {
    user_dir(fixture).join(name).exists()
}

/// A client that shows up to `count` suggestions.
fn suggesting(fixture: &Fixture, count: u8) -> Client {
    let client = fixture.client();
    client.set_suggestions(count).unwrap();
    client
}

/// Types `keys` one at a time, as a frontend sends them, and returns the
/// last composition.
fn type_keys(client: &Client, keys: &str) -> Composition {
    let mut last = None;
    for key in keys.chars() {
        last = Some(client.input(&key.to_string(), Want::BEST).unwrap());
    }
    last.expect("at least one key")
}

fn texts(composition: &Composition) -> Vec<&str> {
    composition
        .suggestions
        .iter()
        .map(|s| s.text.as_str())
        .collect()
}

#[test]
fn suggestions_come_with_the_composition_once_asked_for() {
    let fixture = Fixture::new();
    let host = host(&fixture);

    // A frontend that has not asked gets compositions without them.
    let plain = fixture.client();
    assert!(type_keys(&plain, "nihon").suggestions.is_empty());
    plain.cancel().unwrap();

    let client = suggesting(&fixture, 9);
    let composition = type_keys(&client, "niho");
    assert_eq!(composition.kana, "にほ");
    assert_eq!(texts(&composition), ["日本", "日本語"]);
    for suggestion in &composition.suggestions {
        assert_eq!(suggestion.source, SuggestionSource::Dictionary);
        assert!(suggestion.reading.starts_with("にほ"));
    }

    // Keys that are not a kana yet narrow the suggestions to what they can
    // still become: `g` is が, ぎ, ぐ, げ or ご, so 日本語 and not 日本.
    client.cancel().unwrap();
    let composition = type_keys(&client, "nihong");
    assert_eq!(
        (composition.kana.as_str(), composition.pending.as_str()),
        ("にほん", "g")
    );
    assert_eq!(texts(&composition), ["日本語"]);
    // A key no rule starts with leaves nothing to suggest.
    client.cancel().unwrap();
    let composition = type_keys(&client, "nihonq");
    assert!(composition.suggestions.is_empty(), "{composition:?}");

    // One character is too few for the system dictionary.
    client.cancel().unwrap();
    assert!(type_keys(&client, "ni").suggestions.is_empty());
    client.cancel().unwrap();

    // The frontend's count and the user's both limit the list.
    let one = suggesting(&fixture, 1);
    assert_eq!(texts(&type_keys(&one, "niho")), ["日本"]);
    one.cancel().unwrap();

    drop(one);
    drop(client);
    host.shutdown();
}

#[test]
fn a_frontend_of_version_5_is_refused_suggestions_and_keeps_its_connection() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let options = InlineOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(10),
    };
    // Version 5 has the user's settings but no suggestions.
    let mut frontend = InlineClient::connect_up_to(&fixture.endpoint, options, 5).unwrap();
    assert_eq!(frontend.protocol_version(), 5);
    for refused in [
        frontend.configure(Setting::Suggestions(5)),
        frontend.forget_suggestion("にほん", "日本").map(drop),
    ] {
        assert!(
            matches!(refused, Err(ClientError::Host(ErrorCode::Unsupported))),
            "{refused:?}"
        );
    }
    let composition = frontend.input("niho", Want::BEST).unwrap();
    assert_eq!(composition.kana, "にほ");
    assert!(composition.suggestions.is_empty());
    frontend.cancel().unwrap();
    drop(frontend);
    host.shutdown();
}

#[test]
fn a_reconversion_is_recorded_only_where_the_user_changed_it() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = suggesting(&fixture, 5);
    let history = |client: &Client| client.suggestion_status().unwrap().history;

    // Text taken back from the document and committed unchanged, or
    // cancelled, is not the user's typing: nothing is recorded.
    let line = "猫が肴を食べる";
    let found = client.reconvert(line, 0, 7).unwrap();
    assert!(found.found);
    client.commit(line).unwrap();
    client.reconvert(line, 0, 7).unwrap();
    client.cancel().unwrap();
    assert_eq!(history(&client), 0);

    // Changed: the phrase the user changed, nothing of the rest.
    client.reconvert(line, 0, 7).unwrap();
    client.commit("ネコが肴を食べる").unwrap();
    assert_eq!(history(&client), 1);
    let composition = type_keys(&client, "neko");
    assert_eq!(texts(&composition)[0], "ネコが");
    assert_eq!(composition.suggestions[0].source, SuggestionSource::History);
    client.cancel().unwrap();
    assert!(wait_for(WAIT, || exists(&fixture, HISTORY_FILE)));
    assert!(wait_for(WAIT, || history_text(&fixture)
        .unwrap()
        .contains("ネコが")));
    let saved = history_text(&fixture).unwrap();
    assert!(
        !saved.contains('肴') && !saved.contains("食べる"),
        "{saved}"
    );

    // Taken back with the commit.
    client.undo_commit().unwrap();
    assert_eq!(history(&client), 0);

    drop(client);
    host.shutdown();
}

#[test]
fn a_committed_suggestion_is_learned_and_suggested_first_next_time() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = suggesting(&fixture, 5);

    let composition = type_keys(&client, "niho");
    assert_eq!(texts(&composition), ["日本", "日本語"]);
    // The frontend commits the suggestion's text; the host takes it for
    // the conversion of にほんご, not of the にほ typed.
    client.commit("日本語").unwrap();
    let status = client.suggestion_status().unwrap();
    assert!(status.stored && !status.secure_input);
    assert_eq!(status.history, 1);

    // From the first character on, what was committed comes first.
    let composition = type_keys(&client, "ni");
    assert_eq!(texts(&composition), ["日本語"]);
    assert_eq!(composition.suggestions[0].source, SuggestionSource::History);
    assert_eq!(composition.suggestions[0].reading, "にほんご");
    client.cancel().unwrap();
    assert_eq!(texts(&type_keys(&client, "niho")), ["日本語", "日本"]);
    client.cancel().unwrap();

    // An ordinary conversion is remembered too.
    client.set_reading("べんきょう", Want::BEST).unwrap();
    client.commit("勉強").unwrap();
    assert_eq!(texts(&type_keys(&client, "be")), ["勉強"]);
    client.cancel().unwrap();

    // Taken back at once (deleted after committing): forgotten again.
    client.set_reading("さかな", Want::BEST).unwrap();
    client.commit("肴").unwrap();
    assert_eq!(texts(&type_keys(&client, "sa")), ["肴"]);
    client.cancel().unwrap();
    client.set_reading("さかな", Want::BEST).unwrap();
    client.commit("肴").unwrap();
    client.undo_commit().unwrap();
    // The first commit stands; the second is taken back.
    assert_eq!(texts(&type_keys(&client, "sa")), ["肴"]);
    client.cancel().unwrap();

    // The user's other applications are offered it too.
    let other = suggesting(&fixture, 5);
    assert_eq!(texts(&type_keys(&other, "be")), ["勉強"]);
    other.cancel().unwrap();

    // Forgetting one (Shift+Delete on it): gone from the list, and only it.
    assert_eq!(client.forget_suggestion("さかな", "肴").unwrap(), 1);
    // Off already, say from another application's list: 1 all the same.
    assert_eq!(client.forget_suggestion("さかな", "肴").unwrap(), 1);
    assert!(type_keys(&client, "sa").suggestions.is_empty());
    client.cancel().unwrap();
    assert_eq!(texts(&type_keys(&client, "ni")), ["日本語"]);
    client.cancel().unwrap();

    drop(other);
    drop(client);
    host.shutdown();
}

/// What was taken off the suggestions, as the settings program reads it.
fn hidden(client: &Client) -> String {
    client.setting(SUGGEST_HIDDEN).unwrap().value
}

/// The text of the file of what was taken off, which is encrypted on
/// Windows.
fn hidden_text(fixture: &Fixture) -> Option<String> {
    let bytes = std::fs::read(user_dir(fixture).join(HIDDEN_FILE)).ok()?;
    let text = sealing::text_of(&bytes).expect("the list can be read by its user");
    Some(String::from_utf8(text).expect("the list is text"))
}

/// Taking a dictionary's word off the suggestions: for every application,
/// across a restart, and until the user commits it again, puts it back in
/// the settings, or clears the history.
#[test]
fn a_word_of_the_dictionary_is_taken_off_and_put_back() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = suggesting(&fixture, 5);
    let other = suggesting(&fixture, 5);
    let offered = |client: &Client| {
        let composition = type_keys(client, "niho");
        client.cancel().unwrap();
        texts(&composition).join(" ")
    };
    assert_eq!(offered(&client), "日本 日本語");
    let before = client.setting(SUGGEST_HIDDEN).unwrap();
    assert!(before.value.is_empty() && !before.user_set);

    // From the dictionary alone.
    assert_eq!(client.forget_suggestion("にほん", "日本").unwrap(), 1);
    assert_eq!(
        (offered(&client), offered(&other)),
        ("日本語".into(), "日本語".into())
    );
    let after = client.setting(SUGGEST_HIDDEN).unwrap();
    assert_eq!(after.value, "にほん\t日本\n");
    assert!(after.user_set);
    // Nothing that types depends on it: the settings are as they were.
    assert_eq!(after.generation, before.generation);
    // Space still converts to it.
    let converted = client.set_reading("にほん", Want::BEST).unwrap();
    assert_eq!(converted.candidates[0].text, "日本");
    client.cancel().unwrap();

    // From the history and the dictionary: it does not come back as the
    // dictionary's.
    client.set_reading("にほんご", Want::BEST).unwrap();
    client.commit("日本語").unwrap();
    assert_eq!(client.forget_suggestion("にほんご", "日本語").unwrap(), 1);
    assert_eq!(client.suggestion_status().unwrap().history, 0);
    assert_eq!(offered(&client), "");
    // What only the history had is on no list, in memory or on disk.
    client
        .set_reading("さかなのべんきょう", Want::BEST)
        .unwrap();
    client.commit("魚の勉強").unwrap();
    let forget = || {
        client
            .forget_suggestion("さかなのべんきょう", "魚の勉強")
            .unwrap()
    };
    assert_eq!((forget(), forget()), (1, 0));
    let both = "にほんご\t日本語\nにほん\t日本\n";
    assert_eq!(hidden(&client), both);

    // It is kept as privately as the history, and survives a restart.
    assert!(wait_for(WAIT, || hidden_text(&fixture)
        .is_some_and(|text| text.contains("日本語"))));
    let saved = hidden_text(&fixture).unwrap();
    assert!(
        saved.starts_with("#tsubame-hidden\t1\nにほん\t日本\n"),
        "{saved}"
    );
    assert!(!saved.contains('魚'), "{saved}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = user_dir(&fixture).join(HIDDEN_FILE);
        let mode = std::fs::metadata(file).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o600);
    }
    drop(other);
    drop(client);
    first.shutdown();
    let second = host(&fixture);
    let client = suggesting(&fixture, 5);
    assert_eq!(hidden(&client), both);
    assert_eq!(offered(&client), "");

    // Committed again: offered again.
    client.set_reading("にほん", Want::BEST).unwrap();
    client.commit("日本").unwrap();
    assert_eq!(offered(&client), "日本");
    assert_eq!(hidden(&client), "にほんご\t日本語\n");
    // Taken back at once: it was a slip, and it is off again.
    client.undo_commit().unwrap();
    assert_eq!(offered(&client), "");
    assert_eq!(hidden(&client), "にほん\t日本\nにほんご\t日本語\n");

    // Put back in the settings: the list without it.
    client
        .set_setting(SUGGEST_HIDDEN, "にほん\t日本\n")
        .unwrap();
    assert_eq!(offered(&client), "日本語");
    // A list can only get shorter so, and only by a list.
    client
        .set_setting(SUGGEST_HIDDEN, "にほん\t日本\nさかな\t魚\n")
        .unwrap();
    assert_eq!(hidden(&client), "にほん\t日本\n");
    assert!(matches!(
        client.set_setting(SUGGEST_HIDDEN, "にほん"),
        Err(ClientError::Host(ErrorCode::InvalidSetting))
    ));
    assert_eq!(hidden(&client), "にほん\t日本\n");
    client.set_setting(SUGGEST_HIDDEN, "").unwrap();
    assert_eq!(offered(&client), "日本 日本語");
    // No list, no file.
    assert!(wait_for(WAIT, || !exists(&fixture, HIDDEN_FILE)));

    // Clearing the history, or what was learned, puts everything back.
    for clear in [Client::clear_history, Client::clear_learning] {
        assert_eq!(client.forget_suggestion("にほん", "日本").unwrap(), 1);
        assert!(wait_for(WAIT, || exists(&fixture, HIDDEN_FILE)));
        clear(&client).unwrap();
        assert_eq!(offered(&client), "日本 日本語");
        assert!(wait_for(WAIT, || !exists(&fixture, HIDDEN_FILE)));
    }
    drop(client);
    second.shutdown();
}

/// A word the user registered is only not suggested any more: it stays in
/// their dictionary, and converts.
#[test]
fn a_registered_word_taken_off_stays_registered() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = suggesting(&fixture, 5);
    let word = UserEntry {
        reading: "にほてる".to_string(),
        word: "鳰照る".to_string(),
        pos: "noun".to_string(),
        comment: String::new(),
    };
    assert!(client.add_entry(&word).unwrap());
    assert_eq!(texts(&type_keys(&client, "nihot")), ["鳰照る"]);
    client.cancel().unwrap();
    assert_eq!(client.forget_suggestion("にほてる", "鳰照る").unwrap(), 1);
    assert!(type_keys(&client, "nihot").suggestions.is_empty());
    client.cancel().unwrap();
    assert_eq!(client.user_data().unwrap().entries, 1);
    let converted = client.set_reading("にほてる", Want::BEST).unwrap();
    assert_eq!(converted.candidates[0].text, "鳰照る");
    client.cancel().unwrap();
    drop(client);
    host.shutdown();
}

/// In secure input and in private mode nothing new is kept: a suggestion of
/// the history can be deleted, and nothing goes on the list.
#[test]
fn nothing_is_put_on_the_list_while_nothing_is_kept() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = suggesting(&fixture, 5);
    let deleted = || client.forget_suggestion("にほん", "日本").unwrap();
    client.set_secure_input(true).unwrap();
    assert_eq!(deleted(), 0);
    client.set_secure_input(false).unwrap();
    client.set_setting(PRIVATE, "on").unwrap();
    assert_eq!(deleted(), 0);
    client.set_setting(PRIVATE, "off").unwrap();
    client.set_reading("にほん", Want::BEST).unwrap();
    client.commit("日本").unwrap();
    client.set_setting(PRIVATE, "on").unwrap();
    assert_eq!(deleted(), 1);
    assert_eq!(client.suggestion_status().unwrap().history, 0);
    client.set_setting(PRIVATE, "off").unwrap();
    assert_eq!(hidden(&client), "");
    drop(client);
    host.shutdown();
    assert!(!exists(&fixture, HIDDEN_FILE));
}

/// A list on disk that was altered is set aside and begun anew, and the
/// history next to it is not touched; clearing deletes what was set aside.
#[test]
fn a_damaged_list_is_set_aside() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = suggesting(&fixture, 5);
    client.set_reading("べんきょう", Want::BEST).unwrap();
    client.commit("勉強").unwrap();
    assert_eq!(client.forget_suggestion("にほん", "日本").unwrap(), 1);
    drop(client);
    first.shutdown();
    let file = user_dir(&fixture).join(HIDDEN_FILE);
    let mut bytes = std::fs::read(&file).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::write(&file, &bytes).unwrap();

    let second = host(&fixture);
    assert!(fixture.events().iter().any(|event| matches!(
        event,
        Event::UserDataDamaged {
            file: HIDDEN_FILE,
            set_aside: true
        }
    )));
    let client = suggesting(&fixture, 5);
    assert_eq!(hidden(&client), "");
    assert_eq!(client.suggestion_status().unwrap().history, 1);
    assert_eq!(texts(&type_keys(&client, "niho")), ["日本", "日本語"]);
    client.cancel().unwrap();
    assert!(exists(&fixture, DAMAGED_HIDDEN_FILE) && !exists(&fixture, HIDDEN_FILE));
    client.clear_history().unwrap();
    assert!(wait_for(WAIT, || !exists(&fixture, DAMAGED_HIDDEN_FILE)));
    drop(client);
    second.shutdown();
}

#[test]
fn secure_input_shows_and_keeps_nothing() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = suggesting(&fixture, 5);
    client.set_reading("べんきょう", Want::BEST).unwrap();
    client.commit("勉強").unwrap();

    client.set_secure_input(true).unwrap();
    assert!(client.suggestion_status().unwrap().secure_input);
    // Nothing is suggested, not even from the system dictionary.
    assert!(type_keys(&client, "be").suggestions.is_empty());
    client.cancel().unwrap();
    assert!(type_keys(&client, "niho").suggestions.is_empty());
    client.cancel().unwrap();
    // Nothing committed here is remembered.
    client.set_reading("さかな", Want::BEST).unwrap();
    client.commit("肴").unwrap();
    assert_eq!(client.suggestion_status().unwrap().history, 1);

    client.set_secure_input(false).unwrap();
    assert_eq!(texts(&type_keys(&client, "be")), ["勉強"]);
    client.cancel().unwrap();
    assert!(type_keys(&client, "sa").suggestions.is_empty());
    client.cancel().unwrap();
    assert!(wait_for(WAIT, || exists(&fixture, HISTORY_FILE)));
    assert!(!history_text(&fixture).unwrap().contains('肴'));

    drop(client);
    host.shutdown();
}

#[test]
fn the_history_is_kept_privately_and_cleared_with_learning() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = suggesting(&fixture, 5);
    client.set_reading("べんきょう", Want::BEST).unwrap();
    client.commit("勉強").unwrap();
    assert!(wait_for(WAIT, || exists(&fixture, HISTORY_FILE)));
    let saved = history_text(&fixture).unwrap();
    assert!(saved.starts_with("#tsubame-history\t1\n"), "{saved}");
    assert!(saved.contains("べんきょう\t勉強\t"), "{saved}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(user_dir(&fixture).join(HISTORY_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o600);
    }

    // It survives a restart.
    drop(client);
    first.shutdown();
    let second = host(&fixture);
    let client = suggesting(&fixture, 5);
    assert_eq!(client.suggestion_status().unwrap().history, 1);
    assert_eq!(texts(&type_keys(&client, "be")), ["勉強"]);
    client.cancel().unwrap();

    // Learning off: no history offered and nothing added, but it is kept.
    client.set_learning(false).unwrap();
    assert!(type_keys(&client, "be").suggestions.is_empty());
    client.cancel().unwrap();
    client.set_reading("にほんご", Want::BEST).unwrap();
    client.commit("日本語").unwrap();
    assert_eq!(client.suggestion_status().unwrap().history, 1);
    // The system dictionary still suggests: it holds nothing of the user's.
    assert_eq!(texts(&type_keys(&client, "niho")), ["日本", "日本語"]);
    client.cancel().unwrap();
    client.set_learning(true).unwrap();

    // Clearing what was learned clears the history, in memory and on disk.
    client.clear_learning().unwrap();
    assert_eq!(client.suggestion_status().unwrap().history, 0);
    assert!(type_keys(&client, "be").suggestions.is_empty());
    client.cancel().unwrap();
    assert!(wait_for(WAIT, || !exists(&fixture, HISTORY_FILE)));

    // So does clearing the history alone.
    client.set_reading("べんきょう", Want::BEST).unwrap();
    client.commit("勉強").unwrap();
    assert!(wait_for(WAIT, || exists(&fixture, HISTORY_FILE)));
    client.clear_history().unwrap();
    assert_eq!(client.suggestion_status().unwrap().history, 0);
    assert!(wait_for(WAIT, || !exists(&fixture, HISTORY_FILE)));

    drop(client);
    second.shutdown();
}

/// The suggestion settings as the host has them.
fn suggest_settings(client: &Client) -> Suggest {
    Suggest::read(|name| client.setting(name).ok().map(|setting| setting.value))
}

#[test]
fn the_settings_apply_to_every_connection_and_survive_a_restart() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = suggesting(&fixture, 9);
    let other = suggesting(&fixture, 9);
    assert_eq!(suggest_settings(&client), Suggest::default());
    assert!(!exists(&fixture, SETTINGS_FILE));

    // Off for the user: no connection gets any, from the next key on.
    client.set_setting(SUGGEST_SHOW, "off").unwrap();
    assert!(type_keys(&other, "niho").suggestions.is_empty());
    other.cancel().unwrap();
    assert!(wait_for(WAIT, || file(&fixture, SETTINGS_FILE)
        .is_some_and(|text| text.contains("suggest.show\toff\n"))));

    // One at most, from the third character, and none from the system
    // dictionary.
    client.set_setting(SUGGEST_SHOW, "on").unwrap();
    client.set_setting(SUGGEST_COUNT, "1").unwrap();
    client.set_setting(SUGGEST_MIN_CHARS, "3").unwrap();
    assert!(type_keys(&other, "niho").suggestions.is_empty());
    assert_eq!(texts(&type_keys(&other, "nn")), ["日本語"]);
    other.cancel().unwrap();
    client.set_setting(SUGGEST_DICTIONARY, "off").unwrap();
    assert!(type_keys(&other, "nihon").suggestions.is_empty());
    other.cancel().unwrap();
    // A value the setting does not take is refused, and changes nothing.
    assert!(matches!(
        client.set_setting(SUGGEST_COUNT, "10"),
        Err(ClientError::Host(ErrorCode::InvalidSetting))
    ));
    let narrow = Suggest {
        show: true,
        count: 1,
        min_chars: 3,
        history: true,
        dictionary: false,
    };
    assert_eq!(suggest_settings(&client), narrow);

    drop(other);
    drop(client);
    first.shutdown();
    let second = host(&fixture);
    let client = fixture.client();
    assert_eq!(suggest_settings(&client), narrow);
    drop(client);
    second.shutdown();
}

#[test]
fn a_damaged_history_is_set_aside() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(user_dir(&fixture)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(user_dir(&fixture), std::fs::Permissions::from_mode(0o700))
            .unwrap();
    }
    std::fs::write(
        user_dir(&fixture).join(HISTORY_FILE),
        "#tsubame-history\t1\nねこせ\t猫背\t1\t2\n",
    )
    .unwrap();
    std::fs::write(
        user_dir(&fixture).join(SETTINGS_FILE),
        "suggest.count\tx\nsuggest.min-chars\t2\n",
    )
    .unwrap();
    let host = host(&fixture);
    assert!(fixture.events().iter().any(|event| matches!(
        event,
        Event::UserDataDamaged {
            file: HISTORY_FILE,
            set_aside: true
        }
    )));
    assert!(exists(&fixture, DAMAGED_HISTORY_FILE));
    let client = suggesting(&fixture, 5);
    let status = client.suggestion_status().unwrap();
    assert_eq!(status.history, 0);
    // What the settings file gets right is taken; the rest is the default.
    assert_eq!(
        suggest_settings(&client),
        Suggest {
            min_chars: 2,
            ..Suggest::default()
        }
    );
    // Converting and suggesting from the dictionary go on as before.
    assert_eq!(texts(&type_keys(&client, "niho")), ["日本", "日本語"]);
    drop(client);
    host.shutdown();
}

#[test]
fn a_host_without_user_data_suggests_from_the_dictionary_only() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let client = suggesting(&fixture, 5);
    let status = client.suggestion_status().unwrap();
    assert!(!status.stored);
    assert_eq!(status.history, 0);

    client.set_reading("べんきょう", Want::BEST).unwrap();
    client.commit("勉強").unwrap();
    assert!(type_keys(&client, "be").suggestions.is_empty());
    client.cancel().unwrap();
    assert_eq!(texts(&type_keys(&client, "niho")), ["日本", "日本語"]);
    client.cancel().unwrap();

    let refused = |result: Result<_, ClientError>| {
        matches!(
            result,
            Err(ClientError::Host(ErrorCode::UserDataUnavailable))
        )
    };
    assert!(refused(
        client.forget_suggestion("べんきょう", "勉強").map(|_| ())
    ));
    assert!(refused(client.clear_history()));
    // The settings are the defaults, and cannot be changed.
    assert_eq!(suggest_settings(&client), Suggest::default());
    assert!(refused(client.set_setting(SUGGEST_COUNT, "1")));
    assert_eq!(hidden(&client), "");
    assert!(refused(client.set_setting(SUGGEST_HIDDEN, "")));
    drop(client);
    host.shutdown();
}

/// Private mode (the setting `private`, for the whole host) makes the
/// promise secure input makes: nothing of the history shown, not even the
/// system dictionary's suggestions, and nothing recorded. It covers every
/// connection, one that asked for suggestions before it was switched on
/// included, and ends when it is switched off.
#[test]
fn private_mode_shows_no_suggestions_and_records_none() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let typing = suggesting(&fixture, 5);
    let settings = fixture.client();
    typing.set_reading("ねこ", Want::BEST).unwrap();
    typing.commit("猫").unwrap();
    let before = typing.suggestion_status().unwrap().history;
    assert!(before > 0);
    // From the history after one kana, from the system dictionary after two.
    let composition = type_keys(&typing, "ne");
    assert!(texts(&composition).contains(&"猫"));
    typing.cancel().unwrap();
    assert!(!type_keys(&typing, "saka").suggestions.is_empty());
    typing.cancel().unwrap();

    settings.set_setting(PRIVATE, "on").unwrap();
    assert!(type_keys(&typing, "ne").suggestions.is_empty());
    typing.cancel().unwrap();
    assert!(type_keys(&typing, "saka").suggestions.is_empty());
    typing.cancel().unwrap();
    // Commits in private mode: of a reading, and of typed keys.
    typing.set_reading("さかな", Want::BEST).unwrap();
    typing.commit("肴").unwrap();
    type_keys(&typing, "nihongo");
    typing.commit("日本語").unwrap();
    let status = typing.suggestion_status().unwrap();
    assert_eq!(status.history, before);
    // It is not secure input, which stays each connection's own.
    assert!(!status.secure_input);

    settings.set_setting(PRIVATE, "off").unwrap();
    let composition = type_keys(&typing, "ne");
    assert!(texts(&composition).contains(&"猫"));
    typing.cancel().unwrap();
    for keys in ["sa", "ni"] {
        let composition = type_keys(&typing, keys);
        let offered = texts(&composition);
        assert!(
            !offered.contains(&"肴") && !offered.contains(&"日本語"),
            "{keys}: {offered:?}"
        );
        typing.cancel().unwrap();
    }
    // Nor on disk.
    assert!(wait_for(WAIT, || history_text(&fixture)
        .is_some_and(|text| text.contains('猫'))));
    std::thread::sleep(Duration::from_millis(200));
    let kept = history_text(&fixture).unwrap();
    assert!(!kept.contains('肴') && !kept.contains("日本語"), "{kept}");
}

/// 「発表中は履歴を出さない」 in the menus of Windows and macOS is the setting
/// `suggest.history` switched off: what the user wrote and the words they
/// registered are not in any list, from the next key on, in every
/// application, also after the host was started again, while the system
/// dictionary's suggestions stay as they are. Nothing is forgotten, and what
/// is committed meanwhile is learned and recorded as ever.
#[test]
fn no_history_while_presenting_and_the_dictionary_as_before() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = suggesting(&fixture, 9);
    let other = suggesting(&fixture, 9);
    let sources = |client: &Client, keys: &str| {
        let composition = type_keys(client, keys);
        client.cancel().unwrap();
        composition
            .suggestions
            .into_iter()
            .map(|s| (s.text, s.source))
            .collect::<Vec<_>>()
    };
    let entry = |text: &str, source| (text.to_string(), source);

    let dictionary = sources(&client, "niho");
    assert!(!dictionary.is_empty());
    assert!(
        dictionary
            .iter()
            .all(|(_, source)| *source == SuggestionSource::Dictionary)
    );
    client.set_reading("にほんのさかな", Want::BEST).unwrap();
    client.commit("日本の魚").unwrap();
    assert!(
        client
            .add_entry(&UserEntry {
                reading: "にほてる".to_string(),
                word: "鳰照る".to_string(),
                pos: "noun".to_string(),
                comment: String::new(),
            })
            .unwrap()
    );
    let phrase = entry("日本の魚", SuggestionSource::History);
    let word = entry("鳰照る", SuggestionSource::UserDictionary);
    for client in [&client, &other] {
        let offered = sources(client, "niho");
        assert!(
            offered.contains(&phrase) && offered.contains(&word),
            "{offered:?}"
        );
    }

    // On: from the next key in every application, in the middle of a word
    // too.
    let composition = type_keys(&other, "nih");
    assert!(texts(&composition).contains(&"日本の魚"));
    client.set_setting(SUGGEST_HISTORY, "off").unwrap();
    let composition = type_keys(&other, "o");
    let offered: Vec<_> = composition
        .suggestions
        .iter()
        .map(|s| (s.text.clone(), s.source))
        .collect();
    assert_eq!(offered, dictionary);
    other.cancel().unwrap();
    assert_eq!(sources(&client, "niho"), dictionary);
    assert!(
        sources(&client, "ni")
            .iter()
            .all(|(_, source)| { *source == SuggestionSource::Dictionary })
    );

    // It is not private mode: what is committed is recorded, and not shown.
    let before = client.suggestion_status().unwrap().history;
    client
        .set_reading("にほんごのべんきょう", Want::BEST)
        .unwrap();
    client.commit("日本語の勉強").unwrap();
    let recorded = client.suggestion_status().unwrap().history;
    assert!(recorded > before);
    assert_eq!(sources(&client, "niho"), dictionary);

    // The host is started again in the middle of the presentation.
    assert!(wait_for(WAIT, || file(&fixture, SETTINGS_FILE)
        .is_some_and(|text| text.contains("suggest.history\toff\n"))));
    drop((client, other));
    first.shutdown();
    let second = host(&fixture);
    let client = suggesting(&fixture, 9);
    assert_eq!(client.suggestion_status().unwrap().history, recorded);
    assert_eq!(sources(&client, "niho"), dictionary);

    // Off: everything is there again.
    client.set_setting(SUGGEST_HISTORY, "on").unwrap();
    let offered = sources(&client, "niho");
    let meanwhile = entry("日本語の勉強", SuggestionSource::History);
    for expected in [&phrase, &word, &meanwhile] {
        assert!(offered.contains(expected), "{offered:?}");
    }
    drop(client);
    second.shutdown();
}
