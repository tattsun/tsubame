//! A host whose socket answers only with its status
//! (`HostOptions::socket_status_only`): what `tsubame-host` does on macOS,
//! where any program of the user may connect to the socket and tsubame's
//! own programs come through the Mach service. A client of the socket may
//! say hello and ask for the status, and is refused everything that tells
//! or changes the user's data, and typing. The rule is the host's and does
//! not depend on the platform, so this runs on every system CI has; on
//! macOS the Mach service's side is in `launchd.rs`, and the installed
//! host's in `packaging/macos/ci-settings.sh`.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_host::event::Event;
use tsubame_host::userdata::{DICTIONARY_FILE, HISTORY_FILE, LEARNING_FILE};
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::proto::{Chosen, ErrorCode, LessonKind, UserEntry, Want};
use tsubame_ipc::settings::{KEYS_PRESET, PRIVATE, ROMAJI_TABLE};

const WAIT: Duration = Duration::from_secs(20);

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

fn options(fixture: &Fixture, status_only: bool) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = Duration::from_millis(20);
    options.socket_status_only = status_only;
    options
}

fn host(fixture: &Fixture, status_only: bool) -> Host {
    fixture.host_with(options(fixture, status_only))
}

fn refused<T: std::fmt::Debug>(what: &str, result: Result<T, ClientError>) {
    assert!(
        matches!(result, Err(ClientError::Host(ErrorCode::NotPermitted))),
        "{what}: {result:?}"
    );
}

/// The files of the user's data, as they are on disk.
fn files(fixture: &Fixture) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(user_dir(fixture))
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

#[test]
fn a_client_of_the_socket_gets_the_status_and_nothing_of_the_users() {
    let fixture = Fixture::new();
    // What the user has: a word, a lesson and the input history, kept by
    // an ordinary host (the one tsubame's own programs reach).
    {
        let ordinary = host(&fixture, false);
        let client = fixture.client();
        let word = UserEntry {
            reading: "つばめ".into(),
            word: "燕".into(),
            pos: "名詞".into(),
            comment: String::new(),
        };
        assert!(client.add_entry(&word).unwrap());
        client.set_reading("ねこ", Want::BEST).unwrap();
        client.commit_chosen("ネコ", Chosen::List).unwrap();
        assert!(wait_for(WAIT, || {
            [DICTIONARY_FILE, LEARNING_FILE, HISTORY_FILE]
                .iter()
                .all(|name| user_dir(&fixture).join(name).exists())
        }));
        drop(client);
        ordinary.shutdown();
    }
    let before = files(&fixture);

    let host = host(&fixture, true);
    let client = fixture.client();
    let status = client.status().unwrap();
    assert_eq!(status.connections, 0, "not told who else is connected");
    assert_eq!(status.protections, None);
    assert!(!status.late_updates_available);

    // The user's data, read.
    refused("the counts", client.user_data());
    refused("the user dictionary", client.list_entries(0));
    refused(
        "the lessons",
        client.list_lessons(LessonKind::Spellings, "", 0, 64),
    );
    refused("the input history", client.list_history("", 0, 64));
    refused("the history's size", client.suggestion_status());
    for name in [KEYS_PRESET, PRIVATE, ROMAJI_TABLE] {
        refused(name, client.setting(name));
    }
    refused("the neural lane", client.neural_status());
    // Typing: it converts with the user's words and lessons, and teaches.
    refused("a reading", client.set_reading("ねこ", Want::BEST));
    refused("keys", client.input("neko", Want::BEST));
    refused("suggestions", client.set_suggestions(5));
    refused("a commit", client.commit("ネコ"));
    // The user's data, changed.
    let word = UserEntry {
        reading: "すずめ".into(),
        word: "雀".into(),
        pos: "名詞".into(),
        comment: String::new(),
    };
    refused("adding a word", client.add_entry(&word));
    refused("removing a word", client.remove_entry("つばめ", "燕"));
    refused("learning off", client.set_learning(false));
    refused("clearing the learning", client.clear_learning());
    refused("clearing the history", client.clear_history());
    refused("forgetting a lesson", client.forget_lesson("ねこ", "ネコ"));
    refused(
        "forgetting a suggestion",
        client.forget_suggestion("ねこ", "ネコ"),
    );
    refused("a setting", client.set_setting(KEYS_PRESET, "atok"));
    refused("private mode", client.set_setting(PRIVATE, "on"));
    // Still connected, and still told the status.
    assert!(client.status().is_ok());
    assert!(fixture.events().iter().any(|event| matches!(
        event,
        Event::OutsideConnectionOpened { pid: Some(pid), .. } if *pid == std::process::id()
    )));
    drop(client);
    host.shutdown();
    assert_eq!(files(&fixture), before, "nothing on disk changed");
}

/// The connections of the socket count against the sandboxed connections'
/// room, not against the ordinary one, so that a program that opens many
/// cannot keep tsubame's own programs out.
#[test]
fn clients_of_the_socket_are_held_to_the_sandboxed_limits() {
    let fixture = Fixture::new();
    let _host = host(&fixture, true);
    // Four per process, as for a sandboxed application.
    let clients: Vec<Client> = (0..4).map(|_| fixture.client()).collect();
    for client in &clients {
        assert!(client.status().is_ok());
    }
    let fifth = Client::connect(&fixture.endpoint, common::client_options())
        .and_then(|client| client.status());
    assert!(fifth.is_err(), "{fifth:?}");
    assert!(
        wait_for(WAIT, || fixture
            .events()
            .iter()
            .any(|event| matches!(event, Event::SandboxedLimit { .. }))),
        "{:?}",
        fixture.events()
    );
}

/// The sandboxed endpoint's socket answers only with the status too: a
/// program that starts a host of its own (a macOS release's is signed by
/// the team, and may open the app group's container), with the user's
/// data and the sandboxed endpoint, gets no typing there either, which
/// would convert with the user's words and lessons. Unix: on Windows the
/// test process is elevated, and an elevated host serves no sandboxed
/// endpoint (as in `sandboxed.rs`).
#[cfg(unix)]
#[test]
fn the_sandboxed_endpoint_answers_only_the_status_too() {
    let fixture = Fixture::new();
    let mut options = options(&fixture, true);
    options.sandboxed_endpoint = true;
    let _host = fixture.host_with(options);
    assert!(
        wait_for(WAIT, || fixture
            .events()
            .contains(&Event::SandboxedListening)),
        "the sandboxed endpoint did not open: {:?}",
        fixture.events()
    );
    let client = Client::connect(
        &fixture.endpoint.clone().sandboxed(),
        common::client_options(),
    )
    .expect("the client connects");
    let status = client.status().unwrap();
    assert_eq!(status.connections, 0);
    refused("a reading", client.set_reading("ねこ", Want::BEST));
    refused("keys", client.input("neko", Want::BEST));
    refused("a commit", client.commit("ネコ"));
    refused("the counts", client.user_data());
    assert!(client.status().is_ok());
}
