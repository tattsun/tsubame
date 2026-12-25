//! The user's settings through the host (protocol 5): what a frontend
//! reads, what the command-line tool changes, what reaches the disk, and
//! what a host without user data answers. Runs on every platform.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_host::settings::SETTINGS_FILE;
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::ClientError;
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::proto::{ErrorCode, Setting, Want};
use tsubame_ipc::settings::{
    DEFAULT_KEYS_PRESET, KEYS_PRESET, KEYS_TABLE, MAX_KEY_TABLE_BYTES, ROMAJI_TABLE,
};

const WAIT: Duration = Duration::from_secs(20);

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

fn options(fixture: &Fixture) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = Duration::from_secs(60);
    options
}

fn host(fixture: &Fixture) -> Host {
    fixture.host_with(options(fixture))
}

fn file(fixture: &Fixture, name: &str) -> Option<String> {
    std::fs::read_to_string(user_dir(fixture).join(name)).ok()
}

fn inline(fixture: &Fixture) -> InlineClient {
    let options = InlineOptions {
        call_timeout: WAIT,
        connect_timeout: WAIT,
    };
    InlineClient::connect(&fixture.endpoint, options).unwrap()
}

/// A key table nobody would type by accident, to look for in the log.
const TABLE: &str = "# tsubame-settings-test-marker\nComposition\tCtrl k\tCommit\n";

#[test]
fn a_setting_is_read_changed_saved_and_read_again_after_a_restart() {
    let fixture = Fixture::new();
    let running = host(&fixture);
    let tool = fixture.client();
    let mut frontend = inline(&fixture);
    assert!(frontend.protocol_version() >= 5);

    let preset = frontend.setting(KEYS_PRESET).unwrap();
    assert_eq!(preset.value, DEFAULT_KEYS_PRESET);
    assert!(!preset.user_set);
    let first = preset.generation;
    assert!(first > 0, "a host with user data counts from 1");

    tool.set_setting(KEYS_PRESET, "atok").unwrap();
    tool.set_setting(KEYS_TABLE, TABLE).unwrap();
    // Every connection sees it at once, with a new generation.
    let preset = frontend.setting(KEYS_PRESET).unwrap();
    assert_eq!(preset.value, "atok");
    assert!(preset.user_set);
    assert!(preset.generation > first);
    let table = frontend.setting(KEYS_TABLE).unwrap();
    assert_eq!(table.value, TABLE);
    assert_eq!(table.generation, preset.generation);
    // Asking changes nothing.
    assert_eq!(
        frontend.setting(KEYS_PRESET).unwrap().generation,
        preset.generation
    );

    // On disk without waiting for the saving thread's turn (a minute
    // here).
    assert!(wait_for(WAIT, || {
        file(&fixture, SETTINGS_FILE).is_some_and(|text| text.contains("keys.preset\tatok"))
            && file(&fixture, "keys.tsv").as_deref() == Some(TABLE)
    }));
    drop(frontend);
    drop(tool);
    running.shutdown();

    let running = host(&fixture);
    let tool = fixture.client();
    assert_eq!(tool.setting(KEYS_PRESET).unwrap().value, "atok");
    assert_eq!(tool.setting(KEYS_TABLE).unwrap().value, TABLE);
    // The empty value goes back to the default, and the files go.
    tool.set_setting(KEYS_PRESET, "").unwrap();
    tool.set_setting(KEYS_TABLE, "").unwrap();
    let preset = tool.setting(KEYS_PRESET).unwrap();
    assert_eq!(
        (preset.value.as_str(), preset.user_set),
        (DEFAULT_KEYS_PRESET, false)
    );
    assert!(wait_for(WAIT, || {
        file(&fixture, SETTINGS_FILE).is_none() && file(&fixture, "keys.tsv").is_none()
    }));
    drop(tool);
    running.shutdown();

    // Nothing of the table was logged.
    for event in fixture.events() {
        let line = format!("{event} {event:?}");
        assert!(
            !line.contains("marker") && !line.contains("Ctrl k"),
            "{line}"
        );
    }
}

#[test]
fn what_is_not_a_setting_or_not_a_value_is_refused_and_the_connection_stays() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let tool = fixture.client();
    for (name, value, code) in [
        ("keys", "x", ErrorCode::Unsupported),
        (KEYS_PRESET, "emacs", ErrorCode::InvalidSetting),
        (
            KEYS_TABLE,
            "Composition\tCtrl k\tCommit\u{0}",
            ErrorCode::InvalidSetting,
        ),
    ] {
        let error = tool.set_setting(name, value).unwrap_err();
        assert!(
            matches!(error, ClientError::Host(got) if got == code),
            "{name}: {error:?}"
        );
    }
    let error = tool.setting("keys").unwrap_err();
    assert!(matches!(error, ClientError::Host(ErrorCode::Unsupported)));
    // A table over the limit does not even get through the encoder at the
    // protocol's own limit, and the host's is smaller still.
    let long = "#".repeat(MAX_KEY_TABLE_BYTES + 1);
    assert!(tool.set_setting(KEYS_TABLE, &long).is_err());
    // Nothing changed, and the connection works.
    let preset = tool.setting(KEYS_PRESET).unwrap();
    assert_eq!(preset.value, DEFAULT_KEYS_PRESET);
    assert!(!preset.user_set);
    assert!(tool.user_data().unwrap().available);
}

#[test]
fn a_host_without_user_data_has_the_defaults_and_changes_none() {
    let fixture = Fixture::new();
    // Like the elevated host on Windows: no directory.
    let _host = fixture.host();
    let tool = fixture.client();
    let preset = tool.setting(KEYS_PRESET).unwrap();
    assert_eq!(
        (preset.value.as_str(), preset.user_set, preset.generation),
        (DEFAULT_KEYS_PRESET, false, 0)
    );
    assert_eq!(tool.setting(KEYS_TABLE).unwrap().value, "");
    let error = tool.set_setting(KEYS_PRESET, "atok").unwrap_err();
    assert!(matches!(
        error,
        ClientError::Host(ErrorCode::UserDataUnavailable)
    ));
}

#[test]
fn a_frontend_of_an_older_version_is_refused_the_settings_and_stays_connected() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let options = InlineOptions {
        call_timeout: WAIT,
        connect_timeout: WAIT,
    };
    let mut old = InlineClient::connect_up_to(&fixture.endpoint, options, 4).unwrap();
    assert_eq!(old.protocol_version(), 4);
    let error = old.setting(KEYS_PRESET).unwrap_err();
    assert!(matches!(error, ClientError::Host(ErrorCode::Unsupported)));
    assert!(old.is_connected());
    assert!(old.user_data().is_ok());
}

/// A romaji table in Google Japanese Input's format, with a rule nobody
/// would type by accident, to look for in the log; and `;` for っ, as some
/// tables have it, which the text service sends as `；`.
const ROMAJI: &str = "ka\tか\nki\tき\nqx\tマーカー\n;\tっ\nt'i\tてぃ\n";

fn typed(frontend: &mut InlineClient, keys: &str) -> String {
    let composition = frontend.input(keys, Want::NONE).unwrap();
    format!("{}{}", composition.kana, composition.pending)
}

#[test]
fn the_users_romaji_table_is_typed_with_between_words_and_kept() {
    let fixture = Fixture::new();
    let running = host(&fixture);
    let tool = fixture.client();
    let mut frontend = inline(&fixture);
    let mut own = inline(&fixture);
    own.configure(Setting::RomajiTable("ka\tカ\n".to_string()))
        .unwrap();
    // The built-in table, with the keys as the text service sends them.
    assert_eq!(typed(&mut frontend, "ku"), "く");
    assert_eq!(typed(&mut frontend, "n’"), "くん");

    // In the middle of a word nothing changes...
    tool.set_setting(ROMAJI_TABLE, ROMAJI).unwrap();
    assert_eq!(typed(&mut frontend, "qx"), "くんqx");
    frontend.cancel().unwrap();
    // ...and the next word is typed with the user's table.
    assert_eq!(typed(&mut frontend, "qx"), "マーカー");
    assert_eq!(typed(&mut frontend, "ku"), "マーカーku");
    frontend.cancel().unwrap();
    assert_eq!(typed(&mut frontend, "t’i；"), "てぃっ");
    frontend.cancel().unwrap();
    // A connection with a table of its own keeps it.
    assert_eq!(typed(&mut own, "ka"), "カ");

    // A table that cannot be typed with is refused, and changes nothing.
    for bad in ["ka\tか\tka\n", "no tab here\n"] {
        let error = tool.set_setting(ROMAJI_TABLE, bad).unwrap_err();
        assert!(
            matches!(error, ClientError::Host(ErrorCode::InvalidSetting)),
            "{error:?}"
        );
    }
    assert_eq!(tool.setting(ROMAJI_TABLE).unwrap().value, ROMAJI);
    assert!(wait_for(WAIT, || {
        file(&fixture, "romaji.tsv").as_deref() == Some(ROMAJI)
    }));
    drop((frontend, own, tool));
    running.shutdown();

    // Loaded again with the user data.
    let running = host(&fixture);
    let mut frontend = inline(&fixture);
    assert_eq!(typed(&mut frontend, "qx"), "マーカー");
    frontend.cancel().unwrap();
    // Back to the built-in table.
    let tool = fixture.client();
    tool.set_setting(ROMAJI_TABLE, "").unwrap();
    assert_eq!(typed(&mut frontend, "ka"), "か");
    assert_eq!(typed(&mut frontend, "qx"), "かqx");
    assert!(wait_for(WAIT, || file(&fixture, "romaji.tsv").is_none()));
    drop((frontend, tool));
    running.shutdown();

    for event in fixture.events() {
        let line = format!("{event} {event:?}");
        assert!(!line.contains("マーカー") && !line.contains("qx"), "{line}");
    }
}

#[test]
fn a_romaji_table_file_that_cannot_be_used_leaves_the_built_in_one() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(user_dir(&fixture)).unwrap();
    // Edited by hand: the rule puts back as much as it takes.
    std::fs::write(
        user_dir(&fixture).join("romaji.tsv"),
        "ka\tか\tka\nqx\tマーカー\n",
    )
    .unwrap();
    let running = host(&fixture);
    let mut frontend = inline(&fixture);
    assert_eq!(typed(&mut frontend, "kaqx"), "かqx");
    drop(frontend);
    running.shutdown();
    let reported = fixture.events().iter().any(|event| {
        let line = format!("{event:?}");
        line.contains("romaji.tsv") && line.contains("not a romaji table")
    });
    assert!(reported);
}
