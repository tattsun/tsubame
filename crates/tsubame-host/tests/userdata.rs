//! The user dictionary and learning through the host: what a frontend sees,
//! what reaches the disk, and what a damaged file does. Runs on every
//! platform.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_host::event::Event;
use tsubame_host::userdata::{
    DAMAGED_DICTIONARY_FILE, DAMAGED_HISTORY_FILE, DAMAGED_LEARNING_FILE, DICTIONARY_FILE,
    HISTORY_FILE, LEARNING_FILE, LEARNING_OFF_FILE, UNREPAIRED_DICTIONARY_FILE,
};
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::proto::{
    Chosen, ErrorCode, FixedPhrase, LessonKind, ListedLesson, UserEntry, Want,
};
use tsubame_ipc::settings::PRIVATE;

const WAIT: Duration = Duration::from_secs(20);

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

/// Options of a host that keeps user data in the fixture's directory and
/// saves it almost at once.
fn options(fixture: &Fixture) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = Duration::from_millis(20);
    options
}

fn host(fixture: &Fixture) -> Host {
    fixture.host_with(options(fixture))
}

/// The first candidate for `reading`.
fn best(client: &Client, reading: &str) -> String {
    let composition = client.set_reading(reading, Want::BEST).unwrap();
    composition.candidates[0].text.clone()
}

/// Types `reading` and commits `text` for it, chosen from the candidates
/// as a frontend marks it (a reading of one kana is learned only from a
/// choice).
fn commit(client: &Client, reading: &str, text: &str) {
    client.set_reading(reading, Want::BEST).unwrap();
    client.commit_chosen(text, Chosen::List).unwrap();
}

fn entry(reading: &str, word: &str, pos: &str) -> UserEntry {
    UserEntry {
        reading: reading.to_string(),
        word: word.to_string(),
        pos: pos.to_string(),
        comment: String::new(),
    }
}

fn file(fixture: &Fixture, name: &str) -> Option<String> {
    std::fs::read(user_dir(fixture).join(name))
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The entries of the saved user dictionary, without its comment lines.
fn saved_entries(fixture: &Fixture) -> Option<String> {
    let text = file(fixture, DICTIONARY_FILE)?;
    Some(
        text.lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| format!("{line}\n"))
            .collect(),
    )
}

fn exists(fixture: &Fixture, name: &str) -> bool {
    user_dir(fixture).join(name).exists()
}

#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[test]
fn a_committed_choice_comes_first_next_time_and_can_be_taken_back() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    assert_eq!(
        client.protocol_version(),
        tsubame_ipc::proto::PROTOCOL_VERSION
    );

    let status = client.user_data().unwrap();
    assert!(status.available && status.learning && !status.secure_input);
    assert_eq!((status.entries, status.lessons), (0, 0));

    assert_eq!(best(&client, "ねこ"), "猫");
    // Committing the first candidate teaches nothing.
    client.commit("猫").unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);

    commit(&client, "ねこ", "ネコ");
    assert!(client.user_data().unwrap().lessons > 0);
    assert_eq!(best(&client, "ねこ"), "ネコ");
    assert_eq!(best(&client, "ねこがさかなをたべる"), "ネコが魚を食べる");
    client.cancel().unwrap();

    // The user's other applications convert with what this one taught.
    let other = fixture.client();
    assert_eq!(best(&other, "ねこ"), "ネコ");
    other.cancel().unwrap();

    // Committed by mistake: deleted at once, and the lesson with it.
    commit(&client, "さかな", "肴");
    assert_eq!(best(&client, "さかな"), "肴");
    client.cancel().unwrap();
    commit(&client, "さかな", "肴");
    client.undo_commit().unwrap();
    // Only the last commit is taken back, and only once.
    client.undo_commit().unwrap();
    assert_eq!(best(&client, "さかな"), "肴");
    client.cancel().unwrap();
    commit(&client, "ご", "語");
    assert_eq!(best(&client, "ご"), "語");
    client.cancel().unwrap();
    commit(&client, "ご", "五");
    assert_eq!(best(&client, "ご"), "五");
    client.cancel().unwrap();
    commit(&client, "ご", "語");
    client.undo_commit().unwrap();
    assert_eq!(best(&client, "ご"), "五");

    drop(client);
    drop(other);
    host.shutdown();
}

/// Committing a candidate of the rewriting stage through the host does what
/// it does in one process (`docs/special-conversions.md`): a number form is
/// learned as a word, a symbol is remembered for its reading, the answer to
/// a calculation teaches nothing. After every commit the host's list is the
/// list of a session that was given the same commits.
#[test]
fn special_candidates_are_committed_and_learned_as_in_one_process() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    let user = tsubame_core::UserData::new(fixture.core_dictionary());
    let mut session = tsubame_core::Session::with_user_data(user);
    let want = Want::top(10);

    let mut step = |reading: &str, text: &str| -> Vec<String> {
        let composition = client.set_reading(reading, want).unwrap();
        session.set_reading(reading);
        let core: Vec<String> = session.candidates(10).into_iter().map(|c| c.text).collect();
        let got: Vec<String> = composition.candidates.into_iter().map(|c| c.text).collect();
        assert_eq!(got, core, "{reading} before committing {text}");
        assert!(core.iter().any(|c| c == text), "{reading}: no {text}");
        client.commit_chosen(text, Chosen::List).unwrap();
        session.commit_chosen(text, None);
        core
    };

    // `ご` is `五` in the fixture; `５` is one of its forms.
    assert_eq!(step("ご", "５")[0], "五");
    step("ご", "５");
    assert_eq!(
        step("ご", "５")[0],
        "５",
        "chosen twice, first from then on"
    );
    // A symbol moves up in the list of its reading and stays a symbol.
    let before = step("やじるし", "↑");
    let after = step("やじるし", "↑");
    let place = |list: &[String]| list.iter().position(|c| c == "↑").unwrap();
    assert!(place(&after) < place(&before), "{before:?} then {after:?}");
    // The answer to a calculation is not a lesson.
    let lessons = client.user_data().unwrap().lessons;
    step("1+1=", "2");
    assert_eq!(client.user_data().unwrap().lessons, lessons);
    step("1+1=", "2");
    // What was learned shows in a sentence too, the same on both sides.
    step("ねこがご", "猫が５");

    drop(client);
    host.shutdown();
}

/// The block of character forms at the bottom of a candidate list commits
/// the typed keys as letters, marked as chosen with a key as F9 and F10
/// are: no lesson, no learned word, no input history, and the reading
/// converts as before. Its katakana teaches what F7's does.
#[test]
fn letters_chosen_with_a_key_teach_nothing() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    let first = best(&client, "ねこ");
    let before = client.user_data().unwrap();
    let history = client.suggestion_status().unwrap().history;
    for letters in ["neko", "Neko", "ｎｅｋｏ"] {
        client.set_reading("ねこ", Want::BEST).unwrap();
        client.commit_chosen(letters, Chosen::Key).unwrap();
    }
    let after = client.user_data().unwrap();
    assert_eq!(after.lessons, before.lessons);
    assert_eq!(client.suggestion_status().unwrap().history, history);
    assert_eq!(best(&client, "ねこ"), first);

    client.set_reading("ねこ", Want::BEST).unwrap();
    client.commit_chosen("ネコ", Chosen::Key).unwrap();
    assert!(client.user_data().unwrap().lessons > before.lessons);
    drop(client);
    host.shutdown();
}

/// A frontend that speaks version 1 of the protocol (here the thread-free
/// client, held to it) needs none of version 2 to be learned from: its
/// commits teach like anyone's, and a composition it cancels (the way of
/// such a frontend to leave nothing behind) teaches nothing.
#[test]
fn a_version_1_frontend_is_learned_from_without_knowing() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let options = InlineOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(10),
    };
    let mut frontend = InlineClient::connect_up_to(&fixture.endpoint, options, 1).unwrap();
    assert_eq!(frontend.protocol_version(), 1);
    assert_eq!(frontend.status().unwrap().protocol_version, 1);

    let first = |frontend: &mut InlineClient, reading: &str| {
        let composition = frontend.set_reading(reading, Want::BEST).unwrap();
        composition.candidates[0].text.clone()
    };
    assert_eq!(first(&mut frontend, "ねこ"), "猫");
    frontend.commit("ネコ").unwrap();
    assert_eq!(first(&mut frontend, "ねこ"), "ネコ");
    frontend.cancel().unwrap();

    // Cancelled instead of committed: nothing to learn from.
    assert_eq!(first(&mut frontend, "さかな"), "魚");
    frontend.cancel().unwrap();
    assert_eq!(first(&mut frontend, "さかな"), "魚");
    frontend.cancel().unwrap();

    // A version 2 client sees what the version 1 frontend taught, and the
    // other way round.
    let client = fixture.client();
    assert_eq!(
        client.protocol_version(),
        tsubame_ipc::proto::PROTOCOL_VERSION
    );
    assert_eq!(best(&client, "ねこ"), "ネコ");
    assert!(client.user_data().unwrap().lessons > 0);
    commit(&client, "さかな", "肴");
    assert_eq!(first(&mut frontend, "さかな"), "肴");
    frontend.cancel().unwrap();

    drop(frontend);
    drop(client);
    host.shutdown();
}

#[test]
fn what_was_learned_is_saved_privately_and_survives_a_restart() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = fixture.client();
    commit(&client, "ねこ", "ネコ");
    client
        .add_entry(&entry("つばめ", "燕", "名詞"))
        .expect("the entry is added");

    // Nobody asked for a save; it happens by itself. The commit also goes
    // into the input history, which a save writes after the other two:
    // until it is there, the save may still be writing it.
    assert!(wait_for(WAIT, || exists(&fixture, LEARNING_FILE)
        && exists(&fixture, DICTIONARY_FILE)
        && exists(&fixture, HISTORY_FILE)));
    let learned = file(&fixture, LEARNING_FILE).unwrap();
    // Chosen once: the file counts the choice, in version 3.
    assert!(learned.starts_with("#tsubame-learning\t3\n"), "{learned}");
    assert!(learned.contains("ねこ\tネコ\t"), "{learned}");
    assert_eq!(saved_entries(&fixture).unwrap(), "つばめ\t燕\t名詞\t\n");
    #[cfg(unix)]
    {
        assert_eq!(mode(&user_dir(&fixture)), 0o700);
        assert_eq!(mode(&user_dir(&fixture).join(LEARNING_FILE)), 0o600);
        assert_eq!(mode(&user_dir(&fixture).join(DICTIONARY_FILE)), 0o600);
        assert_eq!(mode(&user_dir(&fixture).join(HISTORY_FILE)), 0o600);
    }
    // No temporary file is left next to them.
    let names: Vec<String> = std::fs::read_dir(user_dir(&fixture))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|name| !name.ends_with(".tmp")),
        "{names:?}"
    );

    // A change just before the host stops is written too.
    commit(&client, "さかな", "肴");
    drop(client);
    first.shutdown();
    assert!(
        file(&fixture, LEARNING_FILE)
            .unwrap()
            .contains("さかな\t肴\t")
    );

    let second = host(&fixture);
    assert!(fixture.events().iter().any(|event| matches!(
        event,
        Event::UserDataReady {
            entries: 1,
            lessons
        } if *lessons >= 2
    )));
    let client = fixture.client();
    assert_eq!(best(&client, "ねこ"), "ネコ");
    assert_eq!(best(&client, "さかな"), "肴");
    assert_eq!(best(&client, "つばめ"), "燕");
    assert_eq!(client.user_data().unwrap().entries, 1);
    drop(client);
    second.shutdown();
}

#[test]
fn learning_can_be_switched_off_and_cleared() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = fixture.client();
    commit(&client, "ねこ", "ネコ");
    let lessons = client.user_data().unwrap().lessons;
    assert!(lessons > 0);

    // Off: nothing learned is applied and nothing new is learned, but what
    // was learned is kept.
    client.set_learning(false).unwrap();
    assert!(!client.user_data().unwrap().learning);
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();
    commit(&client, "さかな", "肴");
    assert_eq!(best(&client, "さかな"), "魚");
    client.cancel().unwrap();
    assert_eq!(client.user_data().unwrap().lessons, lessons);
    assert!(wait_for(WAIT, || exists(&fixture, LEARNING_OFF_FILE)));

    // Off stays off across a restart.
    drop(client);
    first.shutdown();
    let second = host(&fixture);
    let client = fixture.client();
    let status = client.user_data().unwrap();
    assert!(!status.learning);
    assert_eq!(status.lessons, lessons);
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();

    client.set_learning(true).unwrap();
    assert_eq!(best(&client, "ねこ"), "ネコ");
    client.cancel().unwrap();
    assert!(wait_for(WAIT, || !exists(&fixture, LEARNING_OFF_FILE)));

    // Cleared: gone from memory and from the disk.
    assert!(exists(&fixture, LEARNING_FILE));
    client.clear_learning().unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    assert_eq!(best(&client, "ねこ"), "猫");
    assert!(wait_for(WAIT, || !exists(&fixture, LEARNING_FILE)));
    drop(client);
    second.shutdown();
}

/// A damaged learning or history file is set aside, and the copy holds
/// what was typed as much as the file did: clearing must delete the copy
/// too, or it would outlive "clear". A copy that is merely there stays
/// through saves until then.
#[test]
fn clearing_deletes_the_set_aside_copies_of_what_it_clears() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = fixture.client();
    commit(&client, "ねこ", "ネコ");
    assert!(wait_for(WAIT, || exists(&fixture, LEARNING_FILE)
        && exists(&fixture, HISTORY_FILE)));
    drop(client);
    first.shutdown();

    // Both files cut short: set aside at the next start.
    let damage = |name: &str| {
        let whole = std::fs::read(user_dir(&fixture).join(name)).unwrap();
        std::fs::write(user_dir(&fixture).join(name), &whole[..whole.len() / 2]).unwrap();
    };
    damage(LEARNING_FILE);
    damage(HISTORY_FILE);
    let second = host(&fixture);
    assert!(exists(&fixture, DAMAGED_LEARNING_FILE));
    assert!(exists(&fixture, DAMAGED_HISTORY_FILE));

    // Saves come and go: the copies stay.
    let client = fixture.client();
    commit(&client, "さかな", "肴");
    assert!(wait_for(WAIT, || exists(&fixture, LEARNING_FILE)
        && exists(&fixture, HISTORY_FILE)));
    std::thread::sleep(Duration::from_millis(200));
    assert!(exists(&fixture, DAMAGED_LEARNING_FILE));
    assert!(exists(&fixture, DAMAGED_HISTORY_FILE));

    // Clearing the history takes its copy, not learning's.
    client.clear_history().unwrap();
    assert!(wait_for(WAIT, || !exists(&fixture, DAMAGED_HISTORY_FILE)
        && !exists(&fixture, HISTORY_FILE)));
    assert!(exists(&fixture, DAMAGED_LEARNING_FILE));
    assert!(exists(&fixture, LEARNING_FILE));

    // Clearing learning takes the rest.
    client.clear_learning().unwrap();
    assert!(wait_for(WAIT, || !exists(&fixture, DAMAGED_LEARNING_FILE)
        && !exists(&fixture, LEARNING_FILE)));
    drop(client);
    second.shutdown();
}

#[test]
fn secure_input_learns_and_stores_nothing() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    let other = fixture.client();

    client.set_secure_input(true).unwrap();
    assert!(client.user_data().unwrap().secure_input);
    // It is this connection that is in a password field, not the user's
    // other applications.
    assert!(!other.user_data().unwrap().secure_input);

    client.set_left_context("ひみつ").unwrap();
    commit(&client, "ねこ", "ネコ");
    commit(&client, "さかな", "肴");
    assert_eq!(client.user_data().unwrap().lessons, 0);
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();
    // Taking back a commit that taught nothing is not an error.
    client.undo_commit().unwrap();

    // A user dictionary entry is something the user does on purpose, in a
    // dialog of its own; it is not what secure input is about.
    std::thread::sleep(Duration::from_millis(200));
    assert!(!exists(&fixture, LEARNING_FILE));

    // Leaving the field: learning again.
    client.set_secure_input(false).unwrap();
    commit(&client, "ねこ", "ネコ");
    assert_eq!(best(&client, "ねこ"), "ネコ");
    assert!(wait_for(WAIT, || exists(&fixture, LEARNING_FILE)));
    let learned = file(&fixture, LEARNING_FILE).unwrap();
    assert!(!learned.contains('肴') && !learned.contains("ひみつ"));

    drop(client);
    drop(other);
    host.shutdown();
}

/// Whether private mode is on, as the setting says.
fn private(client: &Client) -> bool {
    let setting = client.setting(PRIVATE).unwrap();
    assert_eq!(setting.user_set, setting.value != "off");
    setting.value == "on"
}

#[test]
fn private_mode_covers_every_connection_until_it_is_switched_off() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let settings = fixture.client();
    let other = fixture.client();
    // A frontend that knows nothing of private mode, with a session that
    // existed before it was switched on.
    let options = InlineOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(10),
    };
    let mut old = InlineClient::connect_up_to(&fixture.endpoint, options, 1).unwrap();
    old.set_reading("さかな", Want::BEST).unwrap();
    old.cancel().unwrap();

    assert!(!private(&settings));
    settings.set_setting(PRIVATE, "on").unwrap();
    assert!(private(&settings));
    assert!(private(&other));
    // It is not secure input: that stays the business of each connection.
    assert!(!other.user_data().unwrap().secure_input);

    other.set_left_context("ひみつ").unwrap();
    commit(&other, "ねこ", "ネコ");
    assert_eq!(best(&other, "ねこ"), "猫");
    other.cancel().unwrap();
    old.set_reading("さかな", Want::BEST).unwrap();
    old.commit("肴").unwrap();
    assert_eq!(settings.user_data().unwrap().lessons, 0);
    // A protocol 1 connection cannot ask, but is covered all the same.
    assert!(old.set_reading("さかな", Want::BEST).is_ok());
    old.cancel().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!exists(&fixture, LEARNING_FILE));

    // Not saved with the other settings.
    std::thread::sleep(Duration::from_millis(200));
    assert!(file(&fixture, "settings.tsv").is_none_or(|text| !text.contains("private")));

    // Off again: learning as before.
    settings.set_setting(PRIVATE, "off").unwrap();
    assert!(!private(&other));
    commit(&other, "ねこ", "ネコ");
    assert_eq!(best(&other, "ねこ"), "ネコ");
    other.cancel().unwrap();
    assert!(wait_for(WAIT, || exists(&fixture, LEARNING_FILE)));
    let learned = file(&fixture, LEARNING_FILE).unwrap();
    assert!(!learned.contains('肴') && !learned.contains("ひみつ"));

    // In memory only: a host that starts again starts with it off.
    settings.set_setting(PRIVATE, "on").unwrap();
    // The value is checked like any other.
    assert!(matches!(
        settings.set_setting(PRIVATE, "yes"),
        Err(ClientError::Host(ErrorCode::InvalidSetting))
    ));
    assert!(private(&settings));
    drop((settings, other, old));
    first.shutdown();
    let second = host(&fixture);
    let client = fixture.client();
    assert!(!private(&client));
    drop(client);
    second.shutdown();
}

#[test]
fn the_user_dictionary_is_edited_through_the_host() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();

    // An unknown reading comes back as it was typed.
    assert_eq!(best(&client, "つばめ"), "つばめ");
    client.cancel().unwrap();

    assert!(client.add_entry(&entry("つばめ", "燕", "名詞")).unwrap());
    // The same entry again is not added twice.
    assert!(!client.add_entry(&entry("つばめ", "燕", "名詞")).unwrap());
    assert!(
        client
            .add_entry(&entry("つばめ", "ツバメ", "名詞"))
            .unwrap()
    );
    let mut commented = entry("ねこ", "🐈", "記号");
    commented.comment = "絵文字".to_string();
    assert!(client.add_entry(&commented).unwrap());
    assert_eq!(client.user_data().unwrap().entries, 3);

    // In the next conversion, on every connection, without a restart.
    assert_eq!(best(&client, "つばめ"), "燕");
    assert_eq!(best(&client, "つばめがさかなをたべる"), "燕が魚を食べる");
    let list = client.candidates(Want::top(8), "").unwrap();
    client.cancel().unwrap();
    assert!(
        list.candidates
            .iter()
            .any(|c| c.text == "ツバメが魚を食べる")
    );
    client.set_reading("ねこ", Want::BEST).unwrap();
    let list = client.candidates(Want::top(8), "").unwrap();
    client.cancel().unwrap();
    assert_eq!(list.candidates[0].text, "猫");
    assert!(list.candidates.iter().any(|c| c.text == "🐈"));

    let entries = client.entries().unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries.contains(&commented));
    let page = client.list_entries(2).unwrap();
    assert_eq!((page.total, page.start, page.entries.len()), (3, 2, 1));
    let page = client.list_entries(99).unwrap();
    assert_eq!((page.total, page.start, page.entries.len()), (3, 3, 0));

    assert_eq!(client.remove_entry("つばめ", "燕").unwrap(), 1);
    assert_eq!(client.remove_entry("つばめ", "燕").unwrap(), 0);
    assert_eq!(best(&client, "つばめ"), "ツバメ");
    client.cancel().unwrap();
    assert!(wait_for(WAIT, || {
        saved_entries(&fixture)
            .is_some_and(|text| text == "つばめ\tツバメ\t名詞\t\nねこ\t🐈\t記号\t絵文字\n")
    }));

    // What cannot be an entry is refused, and the connection goes on.
    assert!(matches!(
        client.add_entry(&entry("　", "猫", "名詞")),
        Err(ClientError::Host(ErrorCode::InvalidSetting))
    ));
    assert_eq!(client.user_data().unwrap().entries, 2);

    drop(client);
    host.shutdown();
}

#[test]
fn phrases_are_resized_and_respelled_through_the_host() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    let reading = "ねこがさかなをたべる";
    client.set_reading(reading, Want::BEST).unwrap();

    let texts = |list: &tsubame_ipc::proto::PhraseList| -> Vec<(String, String)> {
        list.phrases
            .iter()
            .map(|p| (p.reading.clone(), p.text.clone()))
            .collect()
    };
    let pair = |reading: &str, text: &str| (reading.to_string(), text.to_string());

    let list = client.phrases(&[]).unwrap();
    assert!(list.found);
    assert_eq!(
        texts(&list),
        [
            pair("ねこが", "猫が"),
            pair("さかなを", "魚を"),
            pair("たべる", "食べる")
        ]
    );

    // The first phrase shrunk by one character; the rest is converted
    // again under that boundary.
    let fixed = [FixedPhrase {
        chars: 2,
        text: None,
    }];
    let list = client.phrases(&fixed).unwrap();
    assert!(list.found);
    let phrases = texts(&list);
    assert_eq!(
        phrases,
        [
            pair("ねこ", "猫"),
            pair("が", "が"),
            pair("さかなを", "魚を"),
            pair("たべる", "食べる")
        ]
    );
    assert_eq!(
        phrases.iter().map(|p| p.0.as_str()).collect::<String>(),
        reading
    );

    // What else the first phrase could be, and choosing one of them.
    let candidates = client.phrase_candidates(&fixed, 8).unwrap();
    assert_eq!(candidates.texts, ["猫", "ネコ", "ねこ"]);
    assert!(candidates.texts.contains(&"ネコ".to_string()));
    assert!(candidates.texts.contains(&"ねこ".to_string()));
    let fixed = [FixedPhrase {
        chars: 2,
        text: Some("ネコ".to_string()),
    }];
    let list = client.phrases(&fixed).unwrap();
    let text: String = list.phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(text, "ネコが魚を食べる");

    // A spelling the reading does not have.
    let impossible = [FixedPhrase {
        chars: 2,
        text: Some("犬".to_string()),
    }];
    let list = client.phrases(&impossible).unwrap();
    assert!(!list.found && list.phrases.is_empty());
    // Phrases longer than the reading.
    let too_long = [FixedPhrase {
        chars: 60,
        text: None,
    }];
    assert!(!client.phrases(&too_long).unwrap().found);
    assert!(
        client
            .phrase_candidates(&too_long, 8)
            .unwrap()
            .texts
            .is_empty()
    );

    // The result of the editing is what is committed, and what teaches.
    client.commit(&text).unwrap();
    assert_eq!(best(&client, "ねこ"), "ネコ");

    drop(client);
    host.shutdown();
}

#[test]
fn damaged_files_are_set_aside_and_the_host_converts_as_before() {
    let fixture = Fixture::new();

    // A learning file to damage.
    let first = host(&fixture);
    let client = fixture.client();
    commit(&client, "ねこ", "ネコ");
    commit(&client, "さかな", "肴");
    drop(client);
    first.shutdown();
    let whole = std::fs::read(user_dir(&fixture).join(LEARNING_FILE)).unwrap();

    // Half-written: the end is missing.
    std::fs::write(
        user_dir(&fixture).join(LEARNING_FILE),
        &whole[..whole.len() * 2 / 3],
    )
    .unwrap();
    // Not text at all.
    std::fs::write(
        user_dir(&fixture).join(DICTIONARY_FILE),
        [0xff, 0xfe, 0x00, 0xd8, 0x41],
    )
    .unwrap();

    let second = host(&fixture);
    let events = fixture.events();
    for name in [LEARNING_FILE, DICTIONARY_FILE] {
        assert!(
            events.iter().any(|event| matches!(
                event,
                Event::UserDataDamaged { file, set_aside: true } if *file == name
            )),
            "{name}: {events:?}"
        );
    }
    assert!(exists(&fixture, DAMAGED_LEARNING_FILE));
    assert!(exists(&fixture, DAMAGED_DICTIONARY_FILE));
    assert!(!exists(&fixture, LEARNING_FILE));

    // The system dictionary's behaviour, and user data that works again.
    let client = fixture.client();
    let status = client.user_data().unwrap();
    assert!(status.available);
    assert_eq!((status.entries, status.lessons), (0, 0));
    assert_eq!(best(&client, "ねこがさかなをたべる"), "猫が魚を食べる");
    client.cancel().unwrap();
    commit(&client, "ねこ", "ネコ");
    assert_eq!(best(&client, "ねこ"), "ネコ");
    drop(client);
    second.shutdown();

    // A dictionary with lines that are not entries: the entries are used,
    // and the file as it was is kept before it is written again.
    let mixed = "つばめ\t燕\t名詞\t\nthis is not an entry\n\u{0}\u{1}\tx\ty\nさかな\t鮭\t名詞\t\n";
    std::fs::write(user_dir(&fixture).join(DICTIONARY_FILE), mixed).unwrap();
    let third = host(&fixture);
    assert!(fixture.events().iter().any(|event| matches!(
        event,
        Event::UserDictionaryRepaired {
            skipped_lines: 2,
            original_kept: true
        }
    )));
    assert_eq!(file(&fixture, UNREPAIRED_DICTIONARY_FILE).unwrap(), mixed);
    let client = fixture.client();
    assert_eq!(client.user_data().unwrap().entries, 2);
    assert_eq!(best(&client, "つばめ"), "燕");
    drop(client);
    third.shutdown();
}

#[test]
fn a_file_of_garbage_of_any_shape_does_not_stop_the_host() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(user_dir(&fixture)).unwrap();
    let valid = "#tsubame-learning\t1\n#clock\t3\nねこ\tネコ\t-900\t3\t-\n";
    let shapes: [&[u8]; 7] = [
        b"",
        b"\n\n\n",
        b"#tsubame-learning\t1\n",
        valid.as_bytes(),
        b"#tsubame-learning\t1\n#clock\t99999999999999999999999\n#end\t0\t0\n",
        b"#tsubame-learning\t1\n#clock\t1\n\t\t\t\t\n#end\t1\t0000000000000000\n",
        &[0x80; 4096],
    ];
    for (i, shape) in shapes.iter().enumerate() {
        std::fs::write(user_dir(&fixture).join(LEARNING_FILE), shape).unwrap();
        std::fs::write(user_dir(&fixture).join(DICTIONARY_FILE), shape).unwrap();
        let host = host(&fixture);
        let client = fixture.client();
        assert_eq!(
            best(&client, "ねこがさかなをたべる"),
            "猫が魚を食べる",
            "shape {i}"
        );
        assert_eq!(client.user_data().unwrap().lessons, 0, "shape {i}");
        drop(client);
        host.shutdown();
    }
}

#[cfg(unix)]
#[test]
fn a_directory_that_is_not_private_is_narrowed_or_refused() {
    use std::os::unix::fs::PermissionsExt;

    // Readable by others: narrowed, files included.
    let fixture = Fixture::new();
    let dir = user_dir(&fixture);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join(DICTIONARY_FILE), "つばめ\t燕\t名詞\t\n").unwrap();
    std::fs::set_permissions(
        dir.join(DICTIONARY_FILE),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let running = host(&fixture);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(DICTIONARY_FILE)), 0o600);
    let client = fixture.client();
    assert_eq!(best(&client, "つばめ"), "燕");
    drop(client);
    running.shutdown();

    // A symbolic link where the directory should be: no user data, and the
    // host serves without it.
    let fixture = Fixture::new();
    let elsewhere = fixture.dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join(DICTIONARY_FILE), "つばめ\t燕\t名詞\t\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, user_dir(&fixture)).unwrap();
    let running = host(&fixture);
    assert!(
        fixture
            .events()
            .iter()
            .any(|event| matches!(event, Event::UserDataUnavailable { .. }))
    );
    let client = fixture.client();
    assert!(!client.user_data().unwrap().available);
    assert_eq!(best(&client, "つばめ"), "つばめ");
    client.cancel().unwrap();
    commit(&client, "ねこ", "ネコ");
    assert_eq!(best(&client, "ねこ"), "猫");
    drop(client);
    running.shutdown();
    assert!(!elsewhere.join(LEARNING_FILE).exists());
}

/// The pairs of a list of what was learned, as the settings program shows
/// them: reading, spelling, and whether it is the one used more.
fn shown(lessons: &[ListedLesson]) -> Vec<(&str, &str, bool)> {
    lessons
        .iter()
        .map(|lesson| {
            (
                lesson.reading.as_str(),
                lesson.surface.as_str(),
                lesson.weight < 0,
            )
        })
        .collect()
}

/// The settings program's lists (protocol 9): what was learned and what
/// was committed, read a page at a time, and one pair forgotten for good:
/// in conversions, on disk and after a restart. A damaged file's copy is
/// not touched by it (forgetting one pair is not clearing).
#[test]
fn what_was_learned_is_listed_and_one_pair_is_forgotten_for_good() {
    let fixture = Fixture::new();
    let first = host(&fixture);
    let client = fixture.client();
    commit(&client, "さかな", "肴");
    assert!(wait_for(WAIT, || exists(&fixture, LEARNING_FILE)));
    drop(client);
    first.shutdown();
    let whole = std::fs::read(user_dir(&fixture).join(LEARNING_FILE)).unwrap();
    std::fs::write(
        user_dir(&fixture).join(LEARNING_FILE),
        &whole[..whole.len() / 2],
    )
    .unwrap();

    let second = host(&fixture);
    assert!(exists(&fixture, DAMAGED_LEARNING_FILE));
    let client = fixture.client();
    commit(&client, "ねこ", "ネコ");
    commit(&client, "さかな", "肴");
    assert_eq!(best(&client, "ねこ"), "ネコ");
    client.cancel().unwrap();

    // Spellings, the last used first, and paged as asked.
    let all = client.lessons(LessonKind::Spellings, "").unwrap();
    let readings: Vec<&str> = all.iter().map(|lesson| lesson.reading.as_str()).collect();
    assert_eq!(
        readings,
        ["さかな", "さかな", "ねこ", "ねこ"],
        "{:?}",
        shown(&all)
    );
    assert!(shown(&all).contains(&("ねこ", "ネコ", true)));
    assert!(shown(&all).contains(&("ねこ", "猫", false)));
    let page = client
        .list_lessons(LessonKind::Spellings, "", 1, 2)
        .unwrap();
    assert_eq!((page.total, page.start), (4, 1));
    assert_eq!(page.lessons, all[1..3]);
    let counted = client
        .list_lessons(LessonKind::Spellings, "", 0, 0)
        .unwrap();
    assert_eq!((counted.total, counted.lessons.len()), (4, 0));
    // Searched by reading, in either kana, or by spelling.
    let found = client.lessons(LessonKind::Spellings, "ネコ").unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|lesson| lesson.reading == "ねこ"));
    assert_eq!(
        shown(&client.lessons(LessonKind::Spellings, "肴").unwrap()),
        [("さかな", "肴", true)]
    );
    // What was committed, the last first.
    let history = client.history_entries("").unwrap();
    let committed: Vec<(&str, &str)> = history
        .iter()
        .map(|entry| (entry.reading.as_str(), entry.text.as_str()))
        .collect();
    assert_eq!(committed[..2], [("さかな", "肴"), ("ねこ", "ネコ")]);
    assert_eq!(
        client.history_entries("さか").unwrap().len(),
        1,
        "searched as the lessons are"
    );

    // Forgotten: both pairs of ねこ, and the dictionary's choice is back.
    let before = client.user_data().unwrap().lessons;
    assert_eq!(client.forget_lesson("ねこ", "ネコ").unwrap(), 1);
    assert_eq!(client.forget_lesson("ねこ", "ネコ").unwrap(), 0, "once");
    assert_eq!(client.forget_lesson("ねこ", "猫").unwrap(), 1);
    assert_eq!(client.forget_lesson("いぬ", "犬").unwrap(), 0);
    assert_eq!(client.user_data().unwrap().lessons, before - 2);
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();
    assert_eq!(best(&client, "さかな"), "肴", "the rest is kept");
    client.cancel().unwrap();
    assert!(
        client
            .lessons(LessonKind::Spellings, "ねこ")
            .unwrap()
            .is_empty()
    );
    // An entry of the history is forgotten as a suggestion is.
    assert_eq!(client.forget_suggestion("さかな", "肴").unwrap(), 1);
    assert!(client.history_entries("さか").unwrap().is_empty());

    // On disk at once, and the copy of the damaged file is still there.
    assert!(wait_for(WAIT, || file(&fixture, LEARNING_FILE)
        .is_some_and(|text| !text.contains("ネコ"))));
    assert!(exists(&fixture, DAMAGED_LEARNING_FILE));
    drop(client);
    second.shutdown();

    let third = host(&fixture);
    let client = fixture.client();
    assert!(
        client
            .lessons(LessonKind::Spellings, "ねこ")
            .unwrap()
            .is_empty()
    );
    assert!(
        !client
            .lessons(LessonKind::Spellings, "さかな")
            .unwrap()
            .is_empty()
    );
    assert!(client.history_entries("さか").unwrap().is_empty());
    assert_eq!(best(&client, "ねこ"), "猫");
    client.cancel().unwrap();
    drop(client);
    third.shutdown();
}

/// What the 「安全のしくみ」 page says about private mode and password
/// fields, as the lists see it: what is typed there is in none of them.
#[test]
fn private_mode_and_password_fields_add_nothing_to_the_lists() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let settings = fixture.client();
    let typing = fixture.client();

    typing.set_secure_input(true).unwrap();
    commit(&typing, "ねこ", "ネコ");
    typing.set_secure_input(false).unwrap();
    settings.set_setting(PRIVATE, "on").unwrap();
    commit(&typing, "さかな", "肴");
    settings.set_setting(PRIVATE, "off").unwrap();

    assert_eq!(settings.user_data().unwrap().lessons, 0);
    for kind in [LessonKind::Spellings, LessonKind::Words] {
        assert_eq!(settings.list_lessons(kind, "", 0, 0).unwrap().total, 0);
    }
    assert_eq!(settings.list_history("", 0, 0).unwrap().total, 0);
    drop(typing);
    drop(settings);
    host.shutdown();
}

#[test]
fn a_host_without_user_data_says_so() {
    let fixture = Fixture::new();
    // The default of the library: no directory.
    let host = fixture.host();
    let client = fixture.client();

    let status = client.user_data().unwrap();
    assert!(!status.available && !status.learning);
    assert_eq!((status.entries, status.lessons), (0, 0));
    for result in [
        client.add_entry(&entry("つばめ", "燕", "名詞")).map(|_| ()),
        client.remove_entry("つばめ", "燕").map(|_| ()),
        client.list_entries(0).map(|_| ()),
        client.set_learning(true),
        client.clear_learning(),
        client
            .list_lessons(LessonKind::Spellings, "", 0, 1)
            .map(|_| ()),
        client.forget_lesson("ねこ", "ネコ").map(|_| ()),
        client.list_history("", 0, 1).map(|_| ()),
    ] {
        assert!(matches!(
            result,
            Err(ClientError::Host(ErrorCode::UserDataUnavailable))
        ));
    }

    // Commits, taking one back, phrases and secure input work as ever;
    // nothing is learned.
    commit(&client, "ねこ", "ネコ");
    client.undo_commit().unwrap();
    assert_eq!(best(&client, "ねこ"), "猫");
    assert!(client.phrases(&[]).unwrap().found);
    client.set_secure_input(true).unwrap();
    assert!(client.user_data().unwrap().secure_input);

    drop(client);
    host.shutdown();
    // And no file appeared anywhere near.
    let names: Vec<String> = std::fs::read_dir(&fixture.dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("learning") || name.contains("user"))
        .collect();
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn the_last_committed_word_is_context_for_the_next() {
    // What the session remembers at a commit is used through the host as
    // it is in the core: the same keys give the same candidates.
    use tsubame_core::{Request, Session, UserData};

    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    let mut session = Session::with_user_data(UserData::new(fixture.core_dictionary()));

    let mut differs = false;
    for (reading, text) in [("ねこ", "猫"), ("が", "が"), ("さかなを", "魚を")] {
        let composition = client.set_reading(reading, Want::top(4)).unwrap();
        // Without what the commits left behind, for comparison.
        let mut fresh = Session::new(fixture.core_dictionary());
        let plain = fresh.convert(&Request::new(reading).n_best(4));
        let context = session.left_context().to_string();
        let expected = session.convert(&Request::new(reading).n_best(4).left_context(&context));
        differs |= plain[0].cost != expected[0].cost;
        let got: Vec<(&str, i32)> = composition
            .candidates
            .iter()
            .map(|c| (c.text.as_str(), c.cost))
            .collect();
        let want: Vec<(&str, i32)> = expected.iter().map(|c| (c.text.as_str(), c.cost)).collect();
        assert_eq!(got, want, "{reading}");
        client.commit(text).unwrap();
        session.commit(text);
        assert!(session.knows_left_class());
    }
    // The test would pass trivially if the class changed nothing.
    assert!(differs);

    drop(client);
    host.shutdown();
}

/// A macOS release keeps the data in its app group's container and moves
/// it there from the folder of earlier versions as it starts
/// (`UserDataOptions::moved_from`, `src/moving.rs`): before it loads any
/// of it, so the first connection already converts with it. The same on
/// every system.
#[test]
fn the_host_moves_the_data_before_it_loads_it() {
    let fixture = Fixture::new();
    let old = fixture.dir.join("old");
    // What an earlier version saved there: a word, and learning off.
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join(DICTIONARY_FILE), "つばめ\t燕\t名詞\t\n").unwrap();
    std::fs::write(old.join(LEARNING_OFF_FILE), b"").unwrap();

    let mut options = options(&fixture);
    options.user_data.moved_from = Some(old.clone());
    let host = fixture.host_with(options);
    let client = fixture.client();
    assert_eq!(client.entries().unwrap(), [entry("つばめ", "燕", "名詞")]);
    assert_eq!(best(&client, "つばめ"), "燕");
    assert!(!client.user_data().unwrap().learning, "learning stays off");
    let events = fixture.events();
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::UserDataMoved {
                files: 2,
                left: 0,
                folder_removed: true
            }
        )),
        "{events:?}"
    );
    assert!(!old.exists(), "nothing is left in the old folder");
    assert!(user_dir(&fixture).join("moved-in.tsv").exists());
    drop(client);
    host.shutdown();

    // The next start moves nothing again, and says nothing about it.
    let mut options = self::options(&fixture);
    options.user_data.moved_from = Some(old.clone());
    let count = fixture.events().len();
    let host = fixture.host_with(options);
    let client = fixture.client();
    assert_eq!(client.entries().unwrap(), [entry("つばめ", "燕", "名詞")]);
    assert!(!fixture.events()[count..].iter().any(|event| matches!(
        event,
        Event::UserDataMoved { .. } | Event::FormerUserDataRemoved { .. }
    )));
    assert!(!old.exists());
    drop(client);
    host.shutdown();
}
