//! The host's rules for sandboxed clients: what they may ask, what they
//! learn and teach, and how much of the host they get.
//!
//! These run on macOS and Linux, through the sandboxed endpoint's Unix
//! socket, where any process of the user can play a sandboxed client: the
//! rules are the host's and do not depend on the platform. On Windows the
//! test process is elevated on the CI runners, and an elevated host does
//! not serve sandboxed processes at all; there the same rules are checked
//! by the probe from a real AppContainer and a real low-integrity process
//! (`.github/workflows/windows.yml`), and the pipe's admission rules by
//! `tsubame-ipc`'s `access_windows` tests.
#![cfg(unix)]

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::{Fixture, client_options, wait_for};
use tsubame_host::event::{CloseReason, Event};
use tsubame_host::late::StubLateSource;
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::proto::{
    Candidate, Edit, ErrorCode, FixedPhrase, LessonKind, Segment, Setting, UserEntry, Want,
};
use tsubame_ipc::settings::{
    DEFAULT_KEYS_PRESET, INPUT_METHOD, KEYS_PRESET, KEYS_TABLE, LIVE, LIVE_ENTER, LIVE_POLICY,
    LIVE_PRESET, PRIVATE, ROMAJI_TABLE,
};
use tsubame_ipc::transport::Endpoint;

const WAIT: Duration = Duration::from_secs(20);

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

/// A host that keeps user data, saves at once and serves the sandboxed
/// endpoint.
fn options(fixture: &Fixture) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = Duration::from_millis(20);
    options.sandboxed_endpoint = true;
    options
}

fn host_with(fixture: &Fixture, options: HostOptions) -> Host {
    let host = fixture.host_with(options);
    assert!(
        wait_for(WAIT, || fixture
            .events()
            .contains(&Event::SandboxedListening)),
        "the sandboxed endpoint did not open: {:?}",
        fixture.events()
    );
    host
}

fn host(fixture: &Fixture) -> Host {
    host_with(fixture, options(fixture))
}

fn sandboxed_endpoint(fixture: &Fixture) -> Endpoint {
    fixture.endpoint.clone().sandboxed()
}

fn sandboxed(fixture: &Fixture) -> Client {
    Client::connect(&sandboxed_endpoint(fixture), client_options())
        .expect("the sandboxed client connects")
}

fn entry(reading: &str, word: &str) -> UserEntry {
    UserEntry {
        reading: reading.to_string(),
        word: word.to_string(),
        pos: "名詞".to_string(),
        comment: String::new(),
    }
}

fn candidates(client: &Client, reading: &str) -> Vec<String> {
    client
        .set_reading(reading, Want::top(10))
        .unwrap()
        .candidates
        .into_iter()
        .map(|candidate| candidate.text)
        .collect()
}

fn best(client: &Client, reading: &str) -> String {
    candidates(client, reading).swap_remove(0)
}

fn refused(result: Result<impl std::fmt::Debug, ClientError>) -> bool {
    matches!(result, Err(ClientError::Host(ErrorCode::NotPermitted)))
}

#[test]
fn the_sandboxed_endpoint_is_only_served_when_asked_for() {
    let fixture = Fixture::new();
    let _host = fixture.host_with(fixture.options());
    assert!(Client::connect(&sandboxed_endpoint(&fixture), client_options()).is_err());
    assert!(
        !fixture
            .events()
            .iter()
            .any(|event| matches!(event, Event::SandboxedListening))
    );
}

#[test]
fn a_sandboxed_client_converts_with_what_the_user_taught_and_teaches_nothing() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let ordinary = fixture.client();
    // The user's own word and one lesson, from an ordinary application.
    assert!(ordinary.add_entry(&entry("つばめ", "燕")).unwrap());
    assert_eq!(best(&ordinary, "ねこ"), "猫");
    ordinary.commit("ネコ").unwrap();
    let lessons = ordinary.user_data().unwrap().lessons;
    assert!(lessons > 0);

    // A sandboxed application gets the same conversions.
    let client = sandboxed(&fixture);
    assert_eq!(best(&client, "ねこ"), "ネコ");
    assert!(candidates(&client, "つばめ").contains(&"燕".to_string()));
    client.cancel().unwrap();

    // Its commits teach nothing: not a correction ...
    assert_eq!(best(&client, "ねこ"), "ネコ");
    client.commit("猫").unwrap();
    // ... and not a word the dictionaries do not have.
    client.set_reading("さかな", Want::BEST).unwrap();
    client.commit("サカナ").unwrap();
    // Taking a commit back is allowed, and changes nothing either.
    client.undo_commit().unwrap();

    // Give the saving thread time to write anything it was given.
    std::thread::sleep(Duration::from_millis(200));
    let status = ordinary.user_data().unwrap();
    assert_eq!(status.lessons, lessons);
    assert_eq!(status.entries, 1);
    assert_eq!(best(&ordinary, "ねこ"), "ネコ");
    ordinary.cancel().unwrap();
    assert_ne!(best(&ordinary, "さかな"), "サカナ");
    ordinary.cancel().unwrap();

    // Ordinary commits still teach while a sandboxed client is connected.
    assert_eq!(best(&ordinary, "ねこ"), "ネコ");
    ordinary.commit("猫").unwrap();
    assert_eq!(best(&ordinary, "ねこ"), "猫");
    ordinary.cancel().unwrap();

    assert!(fixture.events().iter().any(|event| matches!(
        event,
        Event::SandboxedConnectionOpened { pid: Some(pid), .. } if *pid == std::process::id()
    )));
    drop(client);
    drop(ordinary);
    host.shutdown();
}

/// What a sandboxed connection is told of a candidate at `place` in the
/// list for `reading`, whatever its source: its text, its place as its
/// cost, and one word that is the whole of it.
fn plain(text: &str, place: usize, reading: &str) -> Candidate {
    Candidate {
        text: text.to_string(),
        cost: place as i32,
        segments: vec![Segment {
            reading: reading.to_string(),
            surface: text.to_string(),
            known: true,
        }],
    }
}

/// Every candidate of `list`, for `reading`, is [`plain`].
fn assert_plain(list: &[Candidate], reading: &str) {
    assert!(!list.is_empty(), "{reading}");
    for (place, candidate) in list.iter().enumerate() {
        assert_eq!(
            candidate,
            &plain(&candidate.text, place, reading),
            "{reading}, place {place}: {}",
            candidate.text
        );
    }
}

fn texts(list: &[Candidate]) -> Vec<String> {
    list.iter()
        .map(|candidate| candidate.text.clone())
        .collect()
}

/// O1 of the first security review of 2026-12-12, as the owner decided
/// it: a sandboxed application converts with the user's words and what
/// was learned, as with Microsoft's input method and Google Japanese
/// Input, and so can find them by asking about readings; but it is told
/// nothing else that sets them apart from the system dictionary's words.
/// A registered word, a learned choice and a learned word come to it as
/// texts in an order, shaped as every other candidate is: no cost (each
/// candidate's cost is its place), no "known" flag that differs, no split
/// into words. The replies without candidates (phrases, the ways to write
/// a phrase, their pages, reconversion) carry texts and readings alone,
/// by their form, and are what an ordinary application gets.
#[test]
fn a_sandboxed_client_is_told_texts_in_their_order_and_nothing_else() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = sandboxed(&fixture);
    let want = Want::top(20).with_segments();
    let told = |client: &Client, reading: &str| -> Vec<Candidate> {
        let composition = client.set_reading(reading, want).unwrap();
        assert!(composition.suggestions.is_empty());
        let listed = client.candidates(want, "").unwrap().candidates;
        assert_eq!(listed, composition.candidates, "{reading}");
        composition.candidates
    };
    // A word of the dictionary with two spellings, twice: one gets a
    // lesson, the other a learned spelling; two words of the dictionary
    // in a row, which get a word of the user's.
    let readings = ["ねこ", "さかな", "ねこさかな"];
    let before: Vec<Vec<Candidate>> = readings
        .iter()
        .map(|reading| told(&client, reading))
        .collect();
    client.cancel().unwrap();

    // From an ordinary application: a word of the user's under the third
    // reading (one word, where the dictionary has two), a lesson (ネコ
    // over 猫), and a spelling the dictionary does not have (サカナ).
    let ordinary = fixture.client();
    assert!(ordinary.add_entry(&entry("ねこさかな", "猫魚丸")).unwrap());
    ordinary.set_reading("ねこ", Want::BEST).unwrap();
    ordinary.commit("ネコ").unwrap();
    ordinary.set_reading("さかな", Want::BEST).unwrap();
    ordinary.commit("サカナ").unwrap();
    assert!(ordinary.user_data().unwrap().lessons > 0);

    let after: Vec<Vec<Candidate>> = readings
        .iter()
        .map(|reading| told(&client, reading))
        .collect();
    client.cancel().unwrap();

    // The sandboxed application converts with all three ...
    assert_eq!(after[0][0].text, "ネコ");
    assert_eq!(after[1][0].text, "サカナ");
    assert!(texts(&after[2]).contains(&"猫魚丸".to_string()));
    assert!(!texts(&before[2]).contains(&"猫魚丸".to_string()));
    assert_ne!(before, after);
    // ... exactly as an ordinary application does, text for text ...
    let fresh = fixture.client();
    for (reading, list) in readings.iter().zip(&after) {
        let theirs = fresh.set_reading(reading, want).unwrap().candidates;
        assert_eq!(texts(&theirs), texts(list), "{reading}");
    }
    // ... which is told the costs, not places.
    let theirs = fresh.set_reading("ねこさかな", want).unwrap().candidates;
    assert!(
        theirs
            .iter()
            .enumerate()
            .any(|(place, candidate)| candidate.cost != place as i32)
    );
    fresh.cancel().unwrap();

    // Every candidate, before and after, of the dictionary or the user's
    // or learned, is its text and its place, and nothing else.
    for list in [&before, &after] {
        for (reading, candidates) in readings.iter().zip(list) {
            assert_plain(candidates, reading);
        }
    }
    // Without words asked for, no words; with a prefix, the places are
    // those of the shorter list.
    let composition = client.set_reading("ねこさかな", Want::top(20)).unwrap();
    for (place, candidate) in composition.candidates.iter().enumerate() {
        assert_eq!(candidate.cost, place as i32);
        assert!(candidate.segments.is_empty());
    }
    let prefixed = client.candidates(want, "猫魚").unwrap().candidates;
    assert!(texts(&prefixed).contains(&"猫魚丸".to_string()));
    assert_plain(&prefixed, "ねこさかな");

    // Phrases, the ways to write a phrase and their pages, and
    // reconversion: what an ordinary application gets.
    let fresh = fixture.client();
    let fixed = [FixedPhrase {
        chars: 5,
        text: None,
    }];
    let line = "猫魚丸を食べる";
    for side in [&client, &fresh] {
        side.set_reading("ねこさかなをたべる", Want::BEST).unwrap();
    }
    let both = |ask: &dyn Fn(&Client) -> String| (ask(&client), ask(&fresh));
    let pairs = [
        both(&|side| {
            let list = side.phrases(&[]).unwrap();
            format!("{} {:?}", list.found, phrases_of(&list.phrases))
        }),
        both(&|side| {
            let list = side.phrase_candidates(&fixed, 20).unwrap();
            format!("{} {:?}", list.truncated, list.texts)
        }),
        both(&|side| {
            let page = side.phrase_page(&fixed, 0, 20).unwrap();
            format!("{} {} {:?}", page.start, page.more, page.texts)
        }),
        both(&|side| {
            let found = side.reconvert(line, 0, 7).unwrap();
            format!(
                "{} {} {} {:?}",
                found.found,
                found.start,
                found.end,
                phrases_of(&found.phrases)
            )
        }),
    ];
    assert!(pairs[1].0.contains("猫魚丸"), "{}", pairs[1].0);
    assert!(pairs[3].0.contains("ねこさかな"), "{}", pairs[3].0);
    for (sandboxed, ordinary) in pairs {
        assert_eq!(sandboxed, ordinary);
    }
}

fn phrases_of(phrases: &[tsubame_ipc::proto::Phrase]) -> Vec<(String, String)> {
    phrases
        .iter()
        .map(|phrase| (phrase.reading.clone(), phrase.text.clone()))
        .collect()
}

#[test]
fn everything_but_typing_is_refused_and_the_connection_stays_usable() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let ordinary = fixture.client();
    assert!(ordinary.add_entry(&entry("つばめ", "燕")).unwrap());
    ordinary.set_reading("ねこ", Want::BEST).unwrap();
    ordinary.commit("ネコ").unwrap();
    let before = ordinary.user_data().unwrap();
    assert!(before.learning);

    let client = sandboxed(&fixture);
    let usable = |client: &Client| {
        assert_eq!(best(client, "ねこ"), "ネコ");
        client.cancel().unwrap();
    };
    usable(&client);

    // Reading the user's data as a list, or its state.
    assert!(refused(client.list_entries(0)));
    usable(&client);
    assert!(refused(client.entries()));
    usable(&client);
    assert!(refused(client.user_data()));
    usable(&client);
    // Changing the user dictionary.
    assert!(refused(client.add_entry(&entry("さかな", "魚魚"))));
    usable(&client);
    assert!(refused(client.remove_entry("つばめ", "燕")));
    usable(&client);
    // Switching learning off, or forgetting what was learned.
    assert!(refused(client.set_learning(false)));
    usable(&client);
    assert!(refused(client.clear_learning()));
    usable(&client);
    // The lists of the settings program (protocol 9): what was learned, as
    // pairs, and forgetting one of them. Refused at each page, so nothing
    // crosses, whatever the page asks for.
    for kind in [LessonKind::Spellings, LessonKind::Words] {
        assert!(refused(client.list_lessons(kind, "", 0, 1)));
        usable(&client);
        assert!(refused(client.list_lessons(kind, "ねこ", 0, 0)));
        usable(&client);
    }
    assert!(refused(client.lessons(LessonKind::Spellings, "")));
    usable(&client);
    assert!(refused(client.forget_lesson("ねこ", "ネコ")));
    usable(&client);
    // Settings that are not this connection's own typing.
    assert!(refused(
        client.configure(Setting::RomajiTable("a\tい\n".to_string()))
    ));
    usable(&client);
    assert_eq!(
        client.input("a", Want::BEST).unwrap().reading,
        "あ",
        "the default table is still in use"
    );
    client.cancel().unwrap();
    // The neural lane's state.
    assert!(refused(client.neural_status()));
    usable(&client);

    // Nothing changed.
    let after = ordinary.user_data().unwrap();
    assert_eq!(after.entries, before.entries);
    assert_eq!(after.lessons, before.lessons);
    assert!(after.learning);
    assert!(candidates(&ordinary, "つばめ").contains(&"燕".to_string()));
    ordinary.cancel().unwrap();
    // The refusals are no reason to close anything.
    assert!(!fixture.events().iter().any(|event| matches!(
        event,
        Event::ConnectionClosed {
            reason: CloseReason::Refused(_),
            ..
        }
    )));
}

/// Reconversion (protocol 4) is allowed: the text is the application's own,
/// and the answer is the inverse of a conversion. A commit after it teaches
/// nothing here, and its reading is held to the sandboxed limit.
#[test]
fn a_sandboxed_client_may_reconvert_and_teaches_nothing_by_it() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let ordinary = fixture.client();
    assert!(ordinary.add_entry(&entry("つばめ", "燕")).unwrap());
    let before = ordinary.user_data().unwrap();
    let client = sandboxed(&fixture);
    assert!(client.protocol_version() >= 4);
    let readings = |found: &tsubame_ipc::proto::Reconversion| -> Vec<(String, String)> {
        found
            .phrases
            .iter()
            .map(|p| (p.reading.clone(), p.text.clone()))
            .collect()
    };

    // The same answers as anywhere, the user's word included.
    let line = "猫が肴を食べる";
    let found = client.reconvert(line, 0, 7).unwrap();
    assert!(found.found);
    assert_eq!(
        readings(&found),
        readings(&ordinary.reconvert(line, 0, 7).unwrap())
    );
    ordinary.cancel().unwrap();
    let at_caret = client.reconvert(line, 5, 5).unwrap();
    assert_eq!((at_caret.start, at_caret.end), (4, 7));
    let word = client.reconvert("燕", 0, 1).unwrap();
    assert_eq!(readings(&word), [("つばめ".to_string(), "燕".to_string())]);
    client.cancel().unwrap();

    // Changing a phrase and committing teaches nothing here ...
    client.reconvert(line, 0, 7).unwrap();
    client.commit("ネコが肴を食べる").unwrap();
    client.undo_commit().unwrap();
    client.reconvert(line, 0, 7).unwrap();
    client.commit("ネコが肴を食べる").unwrap();
    client.reconvert(line, 0, 7).unwrap();
    client.cancel().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(ordinary.user_data().unwrap().lessons, before.lessons);
    assert_eq!(best(&ordinary, "ねこ"), "猫");
    ordinary.cancel().unwrap();
    // ... where the same steps on an ordinary connection do.
    ordinary.reconvert(line, 0, 7).unwrap();
    ordinary.commit("ネコが肴を食べる").unwrap();
    assert!(ordinary.user_data().unwrap().lessons > before.lessons);

    // A reading longer than a sandboxed one may be, made by reconverting:
    // 200 of 魚 (reverse lookup reads at most 256 characters) read back as
    // 600 kana, 1,800 bytes.
    let long = "魚".repeat(200);
    assert!(matches!(
        client.reconvert(&long, 0, 200),
        Err(ClientError::Host(ErrorCode::LimitExceeded))
    ));
    let found = ordinary.reconvert(&long, 0, 200).unwrap();
    assert!(found.found);
    let reading: usize = found.phrases.iter().map(|p| p.reading.len()).sum();
    assert!(reading > 1536, "{reading}");
    ordinary.cancel().unwrap();
    // The connection still converts.
    assert_eq!(client.input("neko", Want::BEST).unwrap().reading, "ねこ");
}

/// The key table's settings and the input method (protocol 5) can be
/// read, so that a sandboxed text service treats keys as it does
/// everywhere else. No setting can be changed: a change holds for every
/// application.
#[test]
fn a_sandboxed_client_reads_the_key_table_and_changes_no_setting() {
    const TABLE: &str = "# the user's own keys\nComposition\tCtrl k\tCommit\n";
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let tool = fixture.client();
    tool.set_setting(KEYS_PRESET, "atok").unwrap();
    tool.set_setting(KEYS_TABLE, TABLE).unwrap();
    tool.set_setting(INPUT_METHOD, "kana").unwrap();
    let before: Vec<_> = [KEYS_PRESET, KEYS_TABLE, INPUT_METHOD]
        .iter()
        .map(|name| tool.setting(name).unwrap())
        .collect();
    assert!(before.iter().all(|setting| setting.user_set));

    let client = sandboxed(&fixture);
    assert!(client.protocol_version() >= 5);
    // Read: what any other connection reads.
    for (name, expected) in [KEYS_PRESET, KEYS_TABLE, INPUT_METHOD].iter().zip(&before) {
        assert_eq!(&client.setting(name).unwrap(), expected, "{name}");
    }
    assert_eq!(client.setting(KEYS_TABLE).unwrap().value, TABLE);
    // A name that is no setting is refused like a write, not told apart.
    assert!(refused(client.setting("no.such.setting")));
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();

    // Write: refused, whatever the setting and the value, valid or not.
    for (name, value) in [
        (KEYS_PRESET, "ms-ime"),
        (KEYS_PRESET, ""),
        (KEYS_PRESET, "emacs"),
        (KEYS_TABLE, ""),
        (KEYS_TABLE, "Composition\tCtrl k\tCancel\n"),
        // What the text service tries when the user presses Alt+ImeOn.
        (INPUT_METHOD, "romaji"),
        (INPUT_METHOD, "kana"),
        ("no.such.setting", "x"),
    ] {
        assert!(refused(client.set_setting(name, value)), "{name} {value:?}");
        assert_eq!(best(&client, "ねこ"), "猫", "the connection stays usable");
        client.cancel().unwrap();
    }

    // Nothing changed, not even the count of changes.
    for (name, expected) in [KEYS_PRESET, KEYS_TABLE, INPUT_METHOD].iter().zip(&before) {
        assert_eq!(&tool.setting(name).unwrap(), expected, "{name}");
        assert_eq!(&client.setting(name).unwrap(), expected, "{name}");
    }
    // The ordinary connection still may.
    tool.set_setting(KEYS_PRESET, "").unwrap();
    assert_eq!(
        client.setting(KEYS_PRESET).unwrap().value,
        DEFAULT_KEYS_PRESET
    );
}

/// Private mode is not a setting a sandboxed client may read, and it cannot
/// tell it some other way either: not from how its own conversions come
/// out after it commits (private mode used to drop what a commit leaves
/// for the next conversion, in a sandboxed session too), nor from the
/// count of changes that comes with the settings it may read (which used
/// to count every change the user made). Found in the second security
/// review.
#[test]
fn a_sandboxed_client_cannot_tell_private_mode() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let tool = fixture.client();
    let client = sandboxed(&fixture);
    // What the client sees for ねこ right after it committed 猫.
    let probe = || {
        client.set_left_context("").unwrap();
        client.set_reading("ねこ", Want::BEST).unwrap();
        client.commit("猫").unwrap();
        client
            .set_reading("ねこ", Want::top(10))
            .unwrap()
            .candidates
            .into_iter()
            .map(|candidate| (candidate.text, candidate.cost))
            .collect::<Vec<_>>()
    };
    let generation = || client.setting(KEYS_PRESET).unwrap().generation;

    let (off, before) = (probe(), generation());
    tool.set_setting(PRIVATE, "on").unwrap();
    assert_eq!(probe(), off, "private mode shows in the conversions");
    assert_eq!(generation(), before, "private mode shows in the count");
    tool.set_setting(PRIVATE, "off").unwrap();
    assert_eq!(generation(), before);
    client.cancel().unwrap();

    // A change of what the client may read is still told, so that its
    // text service reads the keys again.
    tool.set_setting(KEYS_PRESET, "atok").unwrap();
    assert_ne!(generation(), before);
}

/// Live conversion (protocol 7) is refused to a sandboxed client, even
/// with the user's setting on: its requests, its status and its settings.
/// The client types as with live conversion off, nothing is pushed to it,
/// and nothing it does reaches what the host measures for the others.
#[test]
fn a_sandboxed_client_has_no_live_conversion() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let tool = fixture.client();
    tool.set_setting(LIVE, "on").unwrap();
    tool.set_setting(LIVE_POLICY, "eager,burst=off,pause=100")
        .unwrap();
    let before = tool.live_status().unwrap();
    assert!(before.enabled);

    let client = sandboxed(&fixture);
    assert!(client.protocol_version() >= 6);
    assert!(refused(client.live_status()));
    for name in [LIVE, LIVE_PRESET, LIVE_POLICY, LIVE_ENTER] {
        assert!(refused(client.setting(name)), "{name}");
        assert!(refused(client.set_setting(name, "")), "{name}");
    }
    for key in ["n", "e", "k", "o"] {
        assert!(refused(client.edit(Edit::Insert(key.to_string()))));
    }
    assert!(refused(client.edit(Edit::Flush)));
    assert!(refused(client.converting(true)));
    assert!(refused(client.decide(&[FixedPhrase {
        chars: 1,
        text: Some("猫".to_string()),
    }])));

    // Typing as with live conversion off: the reading, converted on
    // request, and nothing pushed however long the client waits.
    for key in ["n", "e", "k", "o"] {
        client.input(key, Want::NONE).unwrap();
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(client.take_display().is_none());
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();

    // The user's settings and what the host measured are as they were.
    let after = tool.live_status().unwrap();
    assert_eq!(after, before);
    assert_eq!(tool.setting(LIVE).unwrap().value, "on");
}

/// The user's romaji table is the host's to apply: a sandboxed connection
/// types with it like every other, from its next word, and can neither
/// read it nor set it.
#[test]
fn a_sandboxed_client_types_with_the_users_romaji_table() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let tool = fixture.client();
    let client = sandboxed(&fixture);
    assert_eq!(client.input("ka", Want::NONE).unwrap().reading, "か");
    client.cancel().unwrap();

    tool.set_setting(ROMAJI_TABLE, "zq\tねこ\nka\tカ\n")
        .unwrap();
    assert_eq!(client.input("zq", Want::NONE).unwrap().reading, "ねこ");
    assert_eq!(client.input("ka", Want::NONE).unwrap().reading, "ねこカ");
    client.cancel().unwrap();

    assert!(refused(client.setting(ROMAJI_TABLE)));
    for value in ["", "ka\tか\n"] {
        assert!(
            refused(client.set_setting(ROMAJI_TABLE, value)),
            "{value:?}"
        );
    }
    assert_eq!(
        tool.setting(ROMAJI_TABLE).unwrap().value,
        "zq\tねこ\nka\tカ\n"
    );
    assert_eq!(client.input("zq", Want::NONE).unwrap().reading, "ねこ");
}

#[test]
fn what_a_sandboxed_client_may_set_is_its_own() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = sandboxed(&fixture);
    client.set_secure_input(true).unwrap();
    client.set_secure_input(false).unwrap();
    client
        .configure(Setting::LateUpdates(Want::top(3)))
        .unwrap();
    client.set_left_context("今日は").unwrap();
    assert_eq!(best(&client, "ねこ"), "猫");
    let phrases = client.phrases(&[]).unwrap();
    assert!(phrases.found);
    client.cancel().unwrap();
}

#[test]
fn a_sandboxed_client_is_told_little_about_the_host() {
    let fixture = Fixture::new();
    let mut options = options(&fixture);
    options.late_source = Some(Arc::new(StubLateSource::new(Duration::from_millis(10))));
    // What a confined host would have said of itself (protocol 13).
    let protections = tsubame_ipc::proto::Protections {
        wanted: 0xff,
        held: 0xff,
        privileges: 1,
    };
    options.protections = protections;
    let _host = host_with(&fixture, options);
    let ordinary = fixture.client();
    let client = sandboxed(&fixture);

    let full = ordinary.status().unwrap();
    assert!(full.connections >= 2);
    assert!(full.late_updates_available);
    assert_eq!(full.protections, Some(protections));
    let reduced = client.status().unwrap();
    assert_eq!(reduced.connections, 0);
    assert!(!reduced.late_updates_available);
    assert_eq!(reduced.state, full.state);
    // Nor is it told what stands in its way.
    assert_eq!(reduced.protocol_version, full.protocol_version);
    assert_eq!(reduced.protections, None);

    // And no late updates reach it: nothing of a sandboxed connection goes
    // to another lane.
    client
        .configure(Setting::LateUpdates(Want::top(3)))
        .unwrap();
    ordinary
        .configure(Setting::LateUpdates(Want::top(3)))
        .unwrap();
    client.input("neko", Want::BEST).unwrap();
    ordinary.input("neko", Want::BEST).unwrap();
    assert!(wait_for(WAIT, || ordinary.take_update().is_some()));
    std::thread::sleep(Duration::from_millis(100));
    assert!(client.take_update().is_none());
}

#[test]
fn a_sandboxed_reading_is_shorter() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = sandboxed(&fixture);
    // 512 kana are allowed, 513 are not; the composition is unchanged.
    let allowed = "あ".repeat(512);
    let composition = client.set_reading(&allowed, Want::BEST).unwrap();
    assert_eq!(composition.reading, allowed);
    assert!(matches!(
        client.set_reading(&"あ".repeat(513), Want::BEST),
        Err(ClientError::Host(ErrorCode::LimitExceeded))
    ));
    assert!(matches!(
        client.input("a", Want::BEST),
        Err(ClientError::Host(ErrorCode::LimitExceeded))
    ));
    let composition = client.backspace(Want::BEST).unwrap();
    assert_eq!(composition.reading, "あ".repeat(511));
    client.cancel().unwrap();

    // An ordinary client keeps the protocol's limit.
    let ordinary = fixture.client();
    let longer = "あ".repeat(1000);
    assert_eq!(
        ordinary.set_reading(&longer, Want::BEST).unwrap().reading,
        longer
    );
}

#[test]
fn one_application_gets_a_few_connections_and_takes_no_ordinary_room() {
    let fixture = Fixture::new();
    let mut options = options(&fixture);
    options.max_connections = 2;
    let host = host_with(&fixture, options);

    // Ordinary room used up.
    let _ordinary = [fixture.client(), fixture.client()];
    // Sandboxed connections have room of their own, four per application;
    // all of this test's connections come from one process.
    let mut clients: Vec<Client> = (0..4).map(|_| sandboxed(&fixture)).collect();
    assert!(Client::connect(&sandboxed_endpoint(&fixture), client_options()).is_err());
    assert!(wait_for(WAIT, || fixture.events().iter().any(
        |event| matches!(
            event,
            Event::ConnectionClosed {
                reason: CloseReason::TooMany,
                ..
            }
        )
    )));
    assert!(fixture.events().iter().any(|event| matches!(
        event,
        Event::SandboxedLimit {
            limit: "connections of one sandboxed application"
        }
    )));
    // The ones it has keep working; when one goes, another may come.
    for client in &clients {
        assert_eq!(best(client, "ねこ"), "猫");
        client.cancel().unwrap();
    }
    drop(clients.pop());
    assert!(wait_for(WAIT, || host.stats().open == 2 + 3));
    clients.push(sandboxed(&fixture));
    assert_eq!(best(&clients[3], "ねこ"), "猫");
}

#[test]
fn many_sandboxed_connections_at_once_are_accepted_at_a_pace() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    // Thirty connections in a row: twenty are accepted at once, the other
    // ten at twenty per second. (Some may be turned away for having too
    // many open, if the host has not seen the earlier ones go yet; they
    // count all the same.)
    let started = std::time::Instant::now();
    for _ in 0..30 {
        let _ = Client::connect(&sandboxed_endpoint(&fixture), client_options());
    }
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(400), "{took:?}");
    // Nobody was refused for arriving fast, and the host goes on.
    assert!(wait_for(WAIT, || host.stats().open == 0));
    let client = sandboxed(&fixture);
    assert_eq!(best(&client, "ねこ"), "猫");
}

/// N4 of the second security review: all sandboxed connections together
/// get one processor's worth of the host's time, on top of each one's
/// quarter. Four connections each make 750 requests that take far less
/// than the millisecond every request is charged at least: 0.75 s each,
/// within each one's own second of burst, so that alone they would not
/// wait at all. Together it is 3 s, and the share of all of them saves up
/// one second and earns one a second: they cannot finish in less than two.
/// (With the share taken out, the same requests ended in well under a
/// tenth of a second, in a debug build.)
#[test]
fn sandboxed_connections_together_are_held_to_one_share() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let clients: Vec<Client> = (0..4).map(|_| sandboxed(&fixture)).collect();
    let started = std::time::Instant::now();
    std::thread::scope(|scope| {
        for client in &clients {
            scope.spawn(move || {
                for _ in 0..750 {
                    client.cancel().unwrap();
                }
            });
        }
    });
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(1900), "{took:?}");
    // And then they are served again, as soon as the share allows.
    assert_eq!(best(&clients[0], "ねこ"), "猫");
}

/// The suggestions a client is sent after typing `keys` as romaji, one key
/// at a time. The composition is then thrown away.
fn suggested(client: &Client, keys: &str) -> Vec<String> {
    let mut last = None;
    for key in keys.chars() {
        last = Some(client.input(&key.to_string(), Want::BEST).unwrap());
    }
    client.cancel().unwrap();
    last.expect("at least one key")
        .suggestions
        .into_iter()
        .map(|suggestion| suggestion.text)
        .collect()
}

fn history(client: &Client) -> u32 {
    client.suggestion_status().unwrap().history
}

/// Suggestions come from the input history: what the user wrote in other
/// applications. A sandboxed client is shown none, can neither read the
/// history's size nor change it, and its commits record nothing in it.
#[test]
fn a_sandboxed_client_is_shown_no_suggestions_and_records_nothing() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let ordinary = fixture.client();
    ordinary.set_reading("ねこ", Want::BEST).unwrap();
    ordinary.commit("猫").unwrap();
    let before = history(&ordinary);
    assert!(before > 0);
    ordinary.set_suggestions(5).unwrap();
    assert!(suggested(&ordinary, "ne").contains(&"猫".to_string()));

    let sandboxed = sandboxed(&fixture);
    assert!(refused(sandboxed.set_suggestions(5)));
    assert!(suggested(&sandboxed, "ne").is_empty());
    assert!(refused(sandboxed.suggestion_status()));
    assert!(refused(sandboxed.forget_suggestion("ねこ", "猫")));
    assert!(refused(sandboxed.clear_history()));
    // Nor read it as the settings program's list (protocol 9).
    assert!(refused(sandboxed.list_history("", 0, 1)));
    assert!(refused(sandboxed.list_history("ね", 0, 0)));
    assert!(refused(sandboxed.history_entries("")));
    // A commit the history would keep from an ordinary application.
    sandboxed.set_reading("さかな", Want::BEST).unwrap();
    sandboxed.commit("肴").unwrap();
    assert_eq!(
        best(&sandboxed, "ねこ"),
        "猫",
        "the connection still converts"
    );

    assert_eq!(history(&ordinary), before);
    assert!(suggested(&ordinary, "ne").contains(&"猫".to_string()));
    assert!(!suggested(&ordinary, "sa").contains(&"肴".to_string()));
    // The same commit from an ordinary application is recorded.
    ordinary.set_reading("さかな", Want::BEST).unwrap();
    ordinary.commit("肴").unwrap();
    assert!(history(&ordinary) > before);
    assert!(suggested(&ordinary, "sa").contains(&"肴".to_string()));
}

/// A frontend's link that asks every connection for suggestions still
/// connects through the sandboxed endpoint: the host refuses the setting,
/// and the link goes without it.
#[test]
fn a_link_that_asks_for_suggestions_connects_from_a_sandbox_without_them() {
    use std::time::Instant;
    use tsubame_ipc::client::LinkState;
    use tsubame_ipc::inline::{Link, LinkOptions};

    let fixture = Fixture::new();
    let _host = host(&fixture);
    let ordinary = fixture.client();
    ordinary.set_reading("ねこ", Want::BEST).unwrap();
    ordinary.commit("猫").unwrap();

    let mut options = LinkOptions::new(sandboxed_endpoint(&fixture));
    options.settings = vec![Setting::LateUpdates(Want::top(5)), Setting::Suggestions(5)];
    let mut link = Link::new(options);
    assert!(
        wait_for(WAIT, || link.poll(Instant::now()) == LinkState::Connected),
        "the link did not connect"
    );
    let typed = link
        .with(Instant::now(), |client| {
            client.input("n", Want::BEST)?;
            client.input("e", Want::BEST)
        })
        .unwrap();
    assert!(typed.suggestions.is_empty(), "{:?}", typed.suggestions);
}
