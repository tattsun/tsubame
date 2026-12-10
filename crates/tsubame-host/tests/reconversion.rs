//! Reconversion (再変換, protocol 4) through the host: text of the document
//! made a composition again, what a commit of it teaches, what a cancel
//! does, and what secure input and older frontends get. Runs on every
//! platform.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_host::HostOptions;
use tsubame_host::userdata::LEARNING_FILE;
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::proto::{ErrorCode, FixedPhrase, Reconversion, Want};

const WAIT: Duration = Duration::from_secs(20);

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

/// A host that keeps user data in the fixture's directory and saves it
/// almost at once.
fn options(fixture: &Fixture) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = Duration::from_millis(20);
    options
}

fn best(client: &Client, reading: &str) -> String {
    let composition = client.set_reading(reading, Want::BEST).unwrap();
    composition.candidates[0].text.clone()
}

fn phrases(found: &Reconversion) -> Vec<(&str, &str)> {
    found
        .phrases
        .iter()
        .map(|p| (p.reading.as_str(), p.text.as_str()))
        .collect()
}

fn text(found: &Reconversion) -> String {
    found.phrases.iter().map(|p| p.text.as_str()).collect()
}

#[test]
fn a_selection_becomes_a_composition_in_phrases() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();
    assert_eq!(
        client.protocol_version(),
        tsubame_ipc::proto::PROTOCOL_VERSION
    );

    let line = "猫が肴を食べる";
    let found = client.reconvert(line, 0, 7).unwrap();
    assert!(found.found);
    assert_eq!((found.start, found.end), (0, 7));
    assert_eq!(
        phrases(&found),
        [
            ("ねこが", "猫が"),
            ("さかなを", "肴を"),
            ("たべる", "食べる")
        ]
    );

    // From here it is a conversion like any other, with the text as it
    // was pinned: another spelling of the second phrase.
    let fixed = [
        FixedPhrase {
            chars: 3,
            text: Some("猫が".to_string()),
        },
        FixedPhrase {
            chars: 3,
            text: None,
        },
    ];
    let candidates = client.phrase_candidates(&fixed, 8).unwrap();
    assert_eq!(candidates.revision, found.revision);
    assert!(candidates.texts.contains(&"魚".to_string()));
    assert!(candidates.texts.contains(&"肴".to_string()));

    // A part of the line: the text before it is context, the rest is left
    // alone.
    let found = client.reconvert(line, 2, 3).unwrap();
    assert_eq!(phrases(&found), [("さかな", "肴")]);
    assert_eq!(client.candidates(Want::top(9), "").unwrap().revision, {
        found.revision
    });

    drop(client);
    host.shutdown();
}

#[test]
fn at_a_caret_the_host_chooses_the_phrase() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();

    let line = "猫が肴を食べる";
    // Inside 食べる.
    let found = client.reconvert(line, 5, 5).unwrap();
    assert_eq!((found.start, found.end), (4, 7));
    assert_eq!(text(&found), "食べる");
    // Between 肴を and 食べる: the one before the caret.
    let found = client.reconvert(line, 4, 4).unwrap();
    assert_eq!((found.start, found.end), (2, 4));
    assert_eq!(text(&found), "肴を");
    // At the start of the line.
    let found = client.reconvert(line, 0, 0).unwrap();
    assert_eq!((found.start, found.end), (0, 2));
    assert_eq!(text(&found), "猫が");

    drop(client);
    host.shutdown();
}

#[test]
fn a_reconversion_teaches_only_what_the_user_changed() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();

    // 肴 is not what the host puts first for さかな: committing a typed 肴
    // would teach it. Committing it unchanged after reconverting does not.
    let line = "猫が肴を食べる";
    let found = client.reconvert(line, 0, 7).unwrap();
    client.commit(&text(&found)).unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    assert_eq!(best(&client, "さかな"), "魚");
    client.cancel().unwrap();

    // Nor does a cancelled one, whatever was chosen in between.
    client.reconvert(line, 0, 7).unwrap();
    client
        .phrases(&[FixedPhrase {
            chars: 3,
            text: Some("ネコが".to_string()),
        }])
        .unwrap();
    client.cancel().unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);

    // A change teaches the change, and nothing about the rest.
    client.reconvert(line, 0, 7).unwrap();
    client.commit("ネコが肴を食べる").unwrap();
    assert!(client.user_data().unwrap().lessons > 0);
    assert_eq!(best(&client, "ねこ"), "ネコ");
    assert_eq!(best(&client, "さかな"), "魚");
    client.cancel().unwrap();
    assert!(wait_for(WAIT, || user_dir(&fixture)
        .join(LEARNING_FILE)
        .exists()));
    let learned = std::fs::read_to_string(user_dir(&fixture).join(LEARNING_FILE)).unwrap();
    assert!(learned.contains("ネコ"), "{learned}");
    assert!(
        !learned.contains('肴') && !learned.contains("食べる"),
        "{learned}"
    );

    // Taken back like any commit.
    client.reconvert("ネコ", 0, 2).unwrap();
    client.commit("猫").unwrap();
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();
    client.undo_commit().unwrap();
    assert_eq!(best(&client, "ねこ"), "ネコ");
    client.cancel().unwrap();

    // Once the user types into it, it is their composition: a commit
    // teaches as any commit does.
    client.reconvert("魚", 0, 1).unwrap();
    client.set_reading("さかな", Want::BEST).unwrap();
    client.commit("肴").unwrap();
    assert_eq!(best(&client, "さかな"), "肴");

    drop(client);
    host.shutdown();
}

#[test]
fn in_secure_input_a_reconversion_keeps_nothing() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();
    client.set_secure_input(true).unwrap();
    // A private window: the text can be converted again, as it can be
    // typed there, but nothing of it is learned or kept.
    let found = client.reconvert("猫が肴を食べる", 0, 7).unwrap();
    assert!(found.found);
    client.commit("ネコが魚を食べる").unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    client.reconvert("猫が肴を食べる", 2, 3).unwrap();
    client.cancel().unwrap();
    client.set_reading("ねこ", Want::BEST).unwrap();
    client.commit("ネコ").unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    // Taking back a commit that taught nothing is not an error.
    client.undo_commit().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!user_dir(&fixture).join(LEARNING_FILE).exists());

    drop(client);
    host.shutdown();
}

#[test]
fn what_cannot_be_reconverted_is_said_so() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let client = fixture.client();

    // Longer than the host reads back at once.
    let long = "猫".repeat(300);
    let found = client.reconvert(&long, 0, 300).unwrap();
    assert!(!found.found);
    // The composition there was is given up either way.
    client.set_reading("ねこ", Want::BEST).unwrap();
    let found = client.reconvert(&long, 0, 300).unwrap();
    let list = client.candidates(Want::top(5), "").unwrap();
    assert_eq!(list.revision, found.revision);
    assert!(list.candidates.is_empty());
    // The connection is fine.
    assert!(client.reconvert(&long, 10, 11).unwrap().found);

    // What the protocol does not allow is refused by the encoder already.
    assert!(matches!(
        client.reconvert("猫\n魚", 0, 1),
        Err(ClientError::InvalidRequest(_))
    ));
    assert!(matches!(
        client.reconvert("猫", 0, 2),
        Err(ClientError::InvalidRequest(_))
    ));

    drop(client);
    host.shutdown();
}

#[test]
fn an_older_frontend_is_refused_and_keeps_its_connection() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options(&fixture));
    let options = InlineOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(10),
    };
    let mut frontend = InlineClient::connect_up_to(&fixture.endpoint, options, 3).unwrap();
    assert_eq!(frontend.protocol_version(), 3);
    assert!(matches!(
        frontend.reconvert("猫", 0, 1),
        Err(ClientError::Host(ErrorCode::Unsupported))
    ));
    let composition = frontend.set_reading("ねこ", Want::BEST).unwrap();
    assert_eq!(composition.candidates[0].text, "猫");

    let mut current = InlineClient::connect(&fixture.endpoint, options).unwrap();
    assert_eq!(
        current.protocol_version(),
        tsubame_ipc::proto::PROTOCOL_VERSION
    );
    assert!(current.reconvert("猫", 0, 1).unwrap().found);

    drop(frontend);
    drop(current);
    host.shutdown();
}
