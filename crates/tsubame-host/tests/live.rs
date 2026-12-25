//! Live conversion through the host, without a model: the settings, the
//! composition kept by the host with its caret, the display policy run by
//! the host and its timer. The neural lane's part is in `tests/neural.rs`.
//! Runs on every platform.
//!
//! The dictionary is the 13-entry fixture: `ねこがさかなをたべる` converts
//! to `猫が魚を食べる`.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_host::settings::SETTINGS_FILE;
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::proto::{
    Display, Edit, ErrorCode, FixedPhrase, MAX_READING_BYTES, PROTOCOL_VERSION, PieceState,
    Setting, SuggestionSource, Want,
};
use tsubame_ipc::settings::{PRIVATE, ROMAJI_TABLE};

const WAIT: Duration = Duration::from_secs(20);

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

fn options_with_data(fixture: &Fixture) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = Duration::from_millis(20);
    options
}

/// Switches live conversion on with `policy`, as `tsubame live` does: in
/// the user's settings.
fn enable(client: &Client, policy: &str) {
    client.set_setting("live", "on").unwrap();
    client.set_setting("live.policy", policy).unwrap();
}

/// A host with user data: live conversion is a setting of the user's, and
/// a host without user data has the defaults.
fn host(fixture: &Fixture) -> Host {
    fixture.host_with(options_with_data(fixture))
}

/// Types `keys` one by one with `EDIT`; the last display.
fn typed(client: &Client, keys: &str) -> Display {
    let mut last = None;
    for key in keys.chars() {
        last = Some(client.edit(Edit::Insert(key.to_string())).unwrap());
    }
    last.expect("at least one key")
}

/// Types `keys` one by one, `gap` apart.
fn typed_slowly(client: &Client, keys: &str, gap: Duration) -> Display {
    let mut last = None;
    for key in keys.chars() {
        std::thread::sleep(gap);
        last = Some(client.edit(Edit::Insert(key.to_string())).unwrap());
    }
    last.expect("at least one key")
}

/// The display as `+text` for converted pieces and `-text` for kana ones.
fn marked(display: &Display) -> String {
    display
        .pieces
        .iter()
        .map(|piece| {
            let mark = if piece.state == PieceState::Kana {
                '-'
            } else {
                '+'
            };
            format!("{mark}{}", piece.text)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Waits for a pushed display that satisfies `wanted`.
fn pushed(client: &Client, wanted: impl Fn(&Display) -> bool) -> Display {
    let mut found = None;
    assert!(
        wait_for(WAIT, || {
            while let Some(display) = client.take_display() {
                if wanted(&display) {
                    found = Some(display);
                }
            }
            found.is_some()
        }),
        "no such display was pushed"
    );
    found.unwrap()
}

/// Switched off by the user (it is on for a user who never chose: see
/// `live_conversion_is_on_for_a_user_who_never_chose_and_an_off_is_kept`),
/// nothing is live.
#[test]
fn live_conversion_is_off_once_switched_off() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    client.set_setting("live", "off").unwrap();
    let status = client.live_status().unwrap();
    assert!(!status.enabled);
    assert_eq!(status.policy, "steady");
    assert_eq!((status.patience_millis, status.pause_millis), (0, 0));

    // Edited with the caret, but shown as typed.
    let display = typed(&client, "nekoga");
    assert!(!display.live);
    assert_eq!(display.reading, "ねこが");
    assert_eq!(display.caret, 3);
    assert_eq!(marked(&display), "-ねこが");
    assert!(!display.more);
    let display = client.edit(Edit::Insert("s".to_string())).unwrap();
    assert_eq!(
        (display.reading.as_str(), display.pending.as_str()),
        ("ねこが", "s")
    );
    std::thread::sleep(Duration::from_millis(500));
    assert!(client.take_display().is_none());

    // Conversion on request works all the same. Pending keys are not
    // part of the reading of an edited composition until they are settled
    // (here by putting the caret where it is).
    let phrases = client.phrases(&[]).unwrap();
    let texts: Vec<&str> = phrases.phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts.concat(), "猫が");
    let display = client.edit(Edit::Caret(3)).unwrap();
    assert_eq!(
        (display.reading.as_str(), display.pending.as_str()),
        ("ねこがs", "")
    );
    client.cancel().unwrap();
    let composition = client.input("neko", Want::BEST).unwrap();
    assert_eq!(composition.candidates[0].text, "猫");
}

#[test]
fn a_live_composition_converts_while_typing_and_when_the_user_pauses() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady,burst=off,pause=300");
    let status = client.live_status().unwrap();
    assert!(status.enabled);
    assert_eq!(status.policy, "steady,burst=off,pause=300");
    assert_eq!(status.pause_millis, 300);

    // The word being typed stays kana; the one before it converts.
    let display = typed(&client, "nekoga");
    assert!(display.live);
    assert_eq!(marked(&display), "+猫 -が");
    assert!(display.more, "the pause is still to come");
    // The pause: the host converts the rest by itself and pushes it.
    let display = pushed(&client, |display| {
        !display.text().contains('が') || display.pieces.iter().all(|p| p.state != PieceState::Kana)
    });
    assert_eq!(display.text(), "猫が");
    assert!(display.changed);
    assert!(!display.more);

    // Typing on: what was converted stays converted.
    let display = typed(&client, "sakanawo");
    assert!(display.text().starts_with("猫が魚"), "{}", marked(&display));
    // Enter, converting: everything is shown converted at once.
    let display = client.edit(Edit::Flush).unwrap();
    assert_eq!(display.text(), "猫が魚を");
    client.commit(&display.text()).unwrap();

    // The next composition starts empty.
    let display = typed(&client, "ne");
    assert_eq!(display.reading, "ね");
}

#[test]
fn keys_that_come_faster_than_anybody_types_are_converted_once_they_stop() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    // A test types in microseconds, and within half a second on a machine
    // that is busy: a burst.
    enable(&client, "steady,burst=500,pause=5000");
    let display = typed(&client, "nekogasakanawotaberu");
    assert!(
        display
            .pieces
            .iter()
            .all(|piece| piece.state == PieceState::Kana)
    );
    assert!(display.more);
    // Once the keys have stopped the burst is converted, all but the word
    // at the caret (no pause yet).
    let display = pushed(&client, |display| display.text().starts_with("猫"));
    assert_eq!(marked(&display), "+猫 +が +魚 +を -たべる");
}

#[test]
fn the_caret_moves_inside_the_composition_and_typing_goes_there() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady,burst=off,hold=0");
    let display = typed(&client, "nekowotaberu");
    assert_eq!(marked(&display), "+猫 +を +食べる");

    // Into a converted word: it is shown in kana around the caret.
    let display = client.edit(Edit::Caret(1)).unwrap();
    assert_eq!(display.caret, 1);
    assert_eq!(display.text(), "ねこを食べる");
    // Between two words: both stay converted.
    let display = client.edit(Edit::Caret(2)).unwrap();
    assert_eq!(display.text(), "猫を食べる");
    assert_eq!(display.split_reading(), ("ねこ", "をたべる"));

    // Typing there inserts there; the pending key is shown at the caret.
    let display = client.edit(Edit::Insert("g".to_string())).unwrap();
    assert_eq!((display.caret, display.pending.as_str()), (2, "g"));
    let display = client.edit(Edit::Insert("a".to_string())).unwrap();
    assert_eq!(display.reading, "ねこがをたべる");
    assert_eq!(display.caret, 3);
    // What follows the caret has not gone back to kana.
    assert!(display.text().ends_with("食べる"), "{}", marked(&display));

    // Delete takes the kana after the caret; a caret past the end stops
    // there.
    let display = client.edit(Edit::Delete).unwrap();
    assert_eq!(display.reading, "ねこがたべる");
    let display = client.edit(Edit::Caret(999)).unwrap();
    assert_eq!(display.caret, 6);
    // A pending key is settled where the caret leaves it.
    client.edit(Edit::Insert("n".to_string())).unwrap();
    let display = client.edit(Edit::Caret(0)).unwrap();
    assert_eq!(
        (display.reading.as_str(), display.pending.as_str()),
        ("ねこがたべるん", "")
    );
    let display = client.edit(Edit::Backspace).unwrap();
    assert_eq!(
        display.reading, "ねこがたべるん",
        "nothing before the caret"
    );

    // A reading set directly, with its caret.
    let display = client
        .edit(Edit::SetReading {
            reading: "さかなを".to_string(),
            caret: 3,
        })
        .unwrap();
    assert_eq!(display.split_reading(), ("さかな", "を"));
}

#[test]
fn what_the_user_decided_stays_as_they_left_it() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady,burst=off,hold=0");
    typed(&client, "nekoga");
    // The user picks ネコ for the first phrase.
    let display = client
        .decide(&[FixedPhrase {
            chars: 2,
            text: Some("ネコ".to_string()),
        }])
        .unwrap();
    assert_eq!(display.text(), "ネコが");
    assert_eq!(display.pieces[0].state, PieceState::Manual);
    assert!(display.pieces[0].settled);
    // Nothing automatic changes it: not typing on, not the timer.
    typed(&client, "sakanawotaberu");
    std::thread::sleep(Duration::from_millis(600));
    while client.take_display().is_some() {}
    let display = client.edit(Edit::Flush).unwrap();
    assert_eq!(display.text(), "ネコが魚を食べる");

    // While the candidate list is open nothing moves.
    let display = client.converting(true).unwrap();
    let before = display.text();
    std::thread::sleep(Duration::from_millis(500));
    assert!(client.take_display().is_none());
    let display = client.converting(false).unwrap();
    assert_eq!(display.text(), before);

    // Asking for phrases does not change a character: the decided phrase
    // comes back as it was decided, the rest as shown.
    let phrases = client.phrases(&[]).unwrap();
    assert!(phrases.found);
    let texts: Vec<&str> = phrases.phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts[0], "ネコ");
    assert_eq!(texts.concat(), "ネコが魚を食べる");
}

#[test]
fn a_reading_too_long_is_refused_and_leaves_the_composition_as_it_was() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady");
    let reading = "あ".repeat(MAX_READING_BYTES / 3);
    let display = client
        .edit(Edit::SetReading {
            reading: reading.clone(),
            caret: 0,
        })
        .unwrap();
    assert_eq!(display.caret, 0);
    let refused = client.edit(Edit::Insert("ka".to_string()));
    assert!(matches!(
        refused,
        Err(ClientError::Host(ErrorCode::LimitExceeded))
    ));
    let display = client.edit(Edit::Caret(0)).unwrap();
    assert_eq!(display.reading, reading);
}

#[test]
fn the_settings_are_kept_with_the_users_data_and_checked() {
    let fixture = Fixture::new();
    {
        let _host = host(&fixture);
        let client = fixture.client();
        // A policy the core cannot read is refused, and changes nothing.
        let refused = client.set_setting("live.policy", "steady,speed=9");
        assert!(matches!(
            refused,
            Err(ClientError::Host(ErrorCode::InvalidSetting))
        ));
        let refused = client.set_setting("live.enter", "sometimes");
        assert!(matches!(
            refused,
            Err(ClientError::Host(ErrorCode::InvalidSetting))
        ));
        // The user had switched it off.
        client.set_setting("live", "off").unwrap();
        let status = client.live_status().unwrap();
        assert!(!status.enabled);
        assert_eq!(status.policy, "steady");
        client.set_setting("live", "on").unwrap();
        client.set_setting("live.enter", "convert").unwrap();
        client.set_setting("live.preset", "calm").unwrap();
        assert_eq!(client.live_status().unwrap().policy, "calm");
        // A policy in full takes the preset's place.
        client.set_setting("live.policy", "calm,pause=500").unwrap();
        let path = user_dir(&fixture).join(SETTINGS_FILE);
        assert!(wait_for(WAIT, || std::fs::read_to_string(&path).is_ok_and(
            |text| text.contains("live.policy\tcalm,pause=500\n")
        )));
        let text = std::fs::read_to_string(&path).unwrap();
        for line in ["live.enter\tconvert\n", "live.preset\tcalm\n"] {
            assert!(text.contains(line), "{text}");
        }
        // On is the default: like any default, not written.
        assert!(!text.contains("live\t"), "{text}");
    }
    // A restarted host has them.
    {
        let _host = host(&fixture);
        let client = fixture.client();
        let status = client.live_status().unwrap();
        assert!(status.enabled);
        assert_eq!(status.policy, "calm,pause=500");
        assert_eq!(status.pause_millis, 500);
        assert_eq!(client.setting("live.enter").unwrap().value, "convert");
        // Back to the defaults: nothing kept.
        for name in ["live", "live.enter", "live.preset", "live.policy"] {
            client.set_setting(name, "").unwrap();
        }
        let path = user_dir(&fixture).join(SETTINGS_FILE);
        assert!(wait_for(WAIT, || !path.exists()));
    }
    // A host without user data has the defaults, live conversion off, and
    // keeps them.
    let _host: Host = fixture.host();
    let client = fixture.client();
    assert!(matches!(
        client.set_setting("live", "on"),
        Err(ClientError::Host(ErrorCode::UserDataUnavailable))
    ));
    assert!(!client.live_status().unwrap().enabled);
    assert!(!typed(&client, "neko").live);
}

/// A new installation, or a user who never chose: live conversion is on,
/// with `steady` and Enter converting what is still kana before a second
/// Enter commits (`twice`), and without a model (this host has no neural
/// lane, as an installation without the model) the dictionary converts.
/// Switched off, the choice is written and the next host (of this version
/// or a later one) has it.
#[test]
fn live_conversion_is_on_for_a_user_who_never_chose_and_an_off_is_kept() {
    let fixture = Fixture::new();
    let path = user_dir(&fixture).join(SETTINGS_FILE);
    {
        let _host = host(&fixture);
        let client = fixture.client();
        let live = client.setting("live").unwrap();
        assert_eq!((live.value.as_str(), live.user_set), ("on", false));
        let enter = client.setting("live.enter").unwrap();
        assert_eq!((enter.value.as_str(), enter.user_set), ("twice", false));
        let status = client.live_status().unwrap();
        assert!(status.enabled);
        assert_eq!(status.policy, "steady");
        // No model: the policy waits for nothing.
        assert_eq!(status.patience_millis, 0);

        // The word at the caret is kana until the next one begins or the
        // user pauses; then the dictionary's conversion shows.
        let display = typed_slowly(&client, "nekogasakana", Duration::from_millis(40));
        assert!(display.live);
        assert_eq!(marked(&display), "+猫 +が -さかな");
        let shown = pushed(&client, |display| display.text() == "猫が魚");
        assert!(shown.live);
        client.cancel().unwrap();

        client.set_setting("live", "off").unwrap();
        assert!(!client.live_status().unwrap().enabled);
        assert!(!typed(&client, "neko").live);
        client.cancel().unwrap();
        assert!(wait_for(WAIT, || std::fs::read_to_string(&path)
            .is_ok_and(|text| text.contains("live\toff\n"))));
    }
    {
        let _host = host(&fixture);
        let client = fixture.client();
        let live = client.setting("live").unwrap();
        assert_eq!((live.value.as_str(), live.user_set), ("off", true));
        assert!(!client.live_status().unwrap().enabled);
        assert!(!typed(&client, "neko").live);
        client.cancel().unwrap();
        // Back to the default: on, and nothing kept.
        client.set_setting("live", "").unwrap();
        assert!(client.live_status().unwrap().enabled);
        assert!(wait_for(WAIT, || !path.exists()));
    }
}

#[test]
fn a_frontend_without_threads_gets_the_pushed_display_by_polling() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady,burst=off,pause=200");
    let mut inline = InlineClient::connect(
        &fixture.endpoint,
        InlineOptions {
            call_timeout: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(20),
        },
    )
    .unwrap();
    assert_eq!(inline.protocol_version(), PROTOCOL_VERSION);
    let mut display = None;
    for key in "nekoga".chars() {
        display = Some(inline.edit(Edit::Insert(key.to_string())).unwrap());
    }
    assert_eq!(marked(&display.unwrap()), "+猫 -が");
    let mut found = None;
    assert!(wait_for(WAIT, || {
        found = inline.poll_display();
        found.is_some()
    }));
    assert_eq!(found.unwrap().text(), "猫が");
    // After a key, what is handed out is for the composition after it.
    let reply = inline.edit(Edit::Insert("s".to_string())).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    if let Some(display) = inline.poll_display() {
        assert_eq!(display.revision, reply.revision);
        assert_eq!(display.pending, "s");
    }
}

#[test]
fn a_frontend_that_mixes_requests_gets_a_composition_without_caret() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady,burst=off");
    typed(&client, "nekowo");
    client.edit(Edit::Caret(2)).unwrap();
    // A request of protocol 1: the caret goes to the end first.
    let composition = client.input("ga", Want::BEST).unwrap();
    assert_eq!(composition.reading, "ねこをが");
    // A typing slowly enough not to be a burst still converts live.
    client.cancel().unwrap();
    let display = typed_slowly(&client, "nekoga", Duration::from_millis(20));
    assert_eq!(marked(&display), "+猫 -が");
}

/// Reconversion (protocol 4) is a conversion the user asked for: what it
/// shows is theirs, and no display policy runs on it, even with live
/// conversion on and a live composition under way when it comes.
#[test]
fn a_reconversion_is_not_live_and_nothing_rewrites_it() {
    let fixture = Fixture::new();
    let host = fixture.host_with(options_with_data(&fixture));
    let client = fixture.client();
    enable(&client, "steady,burst=off,pause=200");
    let display = typed(&client, "nekoga");
    assert!(display.live);

    // 肴 is not what the host shows for さかな (that is 魚).
    let line = "猫が肴を食べる";
    let found = client.reconvert(line, 0, 7).unwrap();
    assert!(found.found);
    let texts = |phrases: &[tsubame_ipc::proto::Phrase]| -> Vec<String> {
        phrases.iter().map(|p| p.text.clone()).collect()
    };
    assert_eq!(texts(&found.phrases), ["猫が", "肴を", "食べる"]);

    // Well past the pause, nothing was pushed for it; what the live
    // composition before it had pushed is older.
    std::thread::sleep(Duration::from_millis(800));
    while let Some(display) = client.take_display() {
        assert!(display.revision < found.revision, "{display:?}");
    }
    let fixed: Vec<FixedPhrase> = found
        .phrases
        .iter()
        .map(|phrase| FixedPhrase {
            chars: phrase.reading.chars().count() as u16,
            text: Some(phrase.text.clone()),
        })
        .collect();
    let list = client.phrases(&fixed).unwrap();
    assert_eq!(list.revision, found.revision);
    assert_eq!(texts(&list.phrases), ["猫が", "肴を", "食べる"]);

    // Committed as it was, it is a reconversion that changed nothing, and
    // teaches nothing.
    client.commit(line).unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);

    // What is typed next is live again.
    let display = typed(&client, "nekoga");
    assert!(display.live);
    assert_eq!(display.reading, "ねこが");

    drop(client);
    host.shutdown();
}

/// A live composition types with the user's romaji table, as any other:
/// from the next word after it changed.
#[test]
fn a_live_composition_types_with_the_users_romaji_table() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady");
    assert_eq!(typed(&client, "ka").reading, "か");
    client.cancel().unwrap();

    let tool = fixture.client();
    // Changed in the middle of a word: that word ends with the old table.
    let display = typed(&client, "k");
    assert_eq!(display.pending, "k");
    tool.set_setting(ROMAJI_TABLE, "zq\tねこ\nka\tカ\n")
        .unwrap();
    assert_eq!(typed(&client, "a").reading, "か");
    client.cancel().unwrap();
    let display = typed(&client, "zqka");
    assert_eq!(display.reading, "ねこカ");
    client.cancel().unwrap();

    drop(tool);
    drop(client);
    host.shutdown();
}

/// The suggestions of a display, by text.
fn suggested(display: &Display) -> Vec<&str> {
    display
        .suggestions
        .iter()
        .map(|suggestion| suggestion.text.as_str())
        .collect()
}

/// Suggestions (protocol 6) come with a live composition's display as they
/// come with a composition, while the caret is at the end; a commit of one
/// is taken for its whole reading, learned and recorded, as outside live
/// conversion.
#[test]
fn a_live_composition_carries_suggestions_and_a_commit_of_one_is_recorded() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady,burst=off,pause=300");

    // A frontend that has not asked for suggestions gets none.
    let display = typed(&client, "niho");
    assert!(display.live);
    assert!(display.suggestions.is_empty());
    client.cancel().unwrap();

    client.set_suggestions(9).unwrap();
    let display = typed(&client, "niho");
    assert!(display.live);
    assert_eq!(suggested(&display), ["日本", "日本語"]);
    for suggestion in &display.suggestions {
        assert_eq!(suggestion.source, SuggestionSource::Dictionary);
        assert!(suggestion.reading.starts_with("にほ"));
    }
    // The caret inside the reading: none, a suggestion completes what is
    // typed. Back at the end, the same as before.
    let display = client.edit(Edit::Caret(1)).unwrap();
    assert!(display.suggestions.is_empty(), "{display:?}");
    let display = client.edit(Edit::Caret(2)).unwrap();
    assert_eq!(suggested(&display), ["日本", "日本語"]);
    // Keys that are not a kana yet narrow them, as outside live conversion.
    let display = typed(&client, "ng");
    assert_eq!(
        (display.reading.as_str(), display.pending.as_str()),
        ("にほん", "g")
    );
    assert_eq!(suggested(&display), ["日本語"]);
    // What the host pushes after the pause carries the same list.
    let display = typed(&client, "o");
    assert_eq!(display.reading, "にほんご");
    let listed = suggested(&display)
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    if display.more {
        let later = pushed(&client, |pushed| !pushed.more);
        assert_eq!(suggested(&later), listed);
    }
    client.cancel().unwrap();

    // Committed in a live composition, 日本語 typed as にほ is learned and
    // recorded for にほんご.
    let display = typed(&client, "niho");
    assert_eq!(display.reading, "にほ");
    assert!(suggested(&display).contains(&"日本語"));
    client.commit("日本語").unwrap();
    assert_eq!(client.suggestion_status().unwrap().history, 1);
    let display = typed(&client, "ni");
    assert_eq!(suggested(&display), ["日本語"]);
    assert_eq!(display.suggestions[0].source, SuggestionSource::History);
    assert_eq!(display.suggestions[0].reading, "にほんご");
    client.cancel().unwrap();

    // Private mode: none, as outside live conversion.
    client.set_setting(PRIVATE, "on").unwrap();
    assert!(typed(&client, "niho").suggestions.is_empty());
    client.cancel().unwrap();
    client.set_setting(PRIVATE, "off").unwrap();

    // The frontend's count limits the list.
    client.configure(Setting::Suggestions(1)).unwrap();
    assert_eq!(suggested(&typed(&client, "niho")), ["日本語"]);
    client.cancel().unwrap();

    drop(client);
    host.shutdown();
}

/// A frontend of protocol 4 has reconversion but not live conversion: the
/// requests of protocol 7 are refused and the connection stays usable. So
/// does one of protocol 6, which has suggestions.
#[test]
fn a_frontend_of_protocol_4_is_refused_live_conversion_and_keeps_its_connection() {
    let fixture = Fixture::new();
    let host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady");
    let options = InlineOptions {
        call_timeout: Duration::from_secs(20),
        connect_timeout: Duration::from_secs(20),
    };
    let mut older = InlineClient::connect_up_to(&fixture.endpoint, options, 4).unwrap();
    assert_eq!(older.protocol_version(), 4);
    assert!(matches!(
        older.edit(Edit::Insert("n".to_string())),
        Err(ClientError::Host(ErrorCode::Unsupported))
    ));
    let found = older.reconvert("猫が", 0, 2).unwrap();
    assert!(found.found);
    let composition = older.set_reading("ねこ", Want::BEST).unwrap();
    assert_eq!(composition.candidates[0].text, "猫");
    std::thread::sleep(Duration::from_millis(300));
    assert!(older.poll_display().is_none());

    let mut suggesting = InlineClient::connect_up_to(&fixture.endpoint, options, 6).unwrap();
    assert_eq!(suggesting.protocol_version(), 6);
    suggesting.configure(Setting::Suggestions(5)).unwrap();
    assert!(matches!(
        suggesting.edit(Edit::Insert("n".to_string())),
        Err(ClientError::Host(ErrorCode::Unsupported))
    ));
    let composition = suggesting.set_reading("にほ", Want::BEST).unwrap();
    assert!(!composition.suggestions.is_empty());
    std::thread::sleep(Duration::from_millis(300));
    assert!(suggesting.poll_display().is_none());

    drop(suggesting);
    drop(older);
    drop(client);
    host.shutdown();
}

/// A reading too short to convert stays kana, and Enter commits it so.
/// That is a commit of what was shown and must teach nothing: taken for a
/// correction, it would teach the converter to avoid 五 for ご, and then 語.
#[test]
fn a_reading_too_short_to_convert_committed_as_shown_teaches_nothing() {
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady,burst=off,pause=200");
    let display = typed(&client, "go");
    assert!(display.live);
    assert_eq!(display.text(), "ご");
    let display = client.edit(Edit::Flush).unwrap();
    assert_eq!(display.text(), "ご", "too short to convert");
    client.commit("ご").unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);

    // Chosen over a conversion that was shown, the kana is learned.
    let display = typed(&client, "gogo");
    let display = if display.text() == "ごご" {
        client.edit(Edit::Flush).unwrap()
    } else {
        display
    };
    assert_ne!(display.text(), "ごご");
    client.commit("ごご").unwrap();
    assert!(client.user_data().unwrap().lessons > 0);
}

/// Enter with a `n` still pending commits it as `ん`, which the reading the
/// host has does not include. That is a commit of what was shown all the
/// same: it teaches nothing and is not recorded, also when a suggestion that
/// was offered is spelled the same, and the next word goes on from it.
#[test]
fn a_pending_n_committed_as_shown_teaches_nothing() {
    let fixture = Fixture::new();
    common::build_dictionary_with(
        &fixture.dictionary,
        "みかん\t1\t1\t2500\t蜜柑\nみかん\t1\t1\t3000\tみかん\n\
         みか\t1\t1\t2500\t美香\n",
    );
    let _host = host(&fixture);
    let client = fixture.client();
    client.set_suggestions(9).unwrap();
    let nothing_kept = |what: &str| {
        assert_eq!(client.user_data().unwrap().lessons, 0, "{what}");
        assert_eq!(client.suggestion_status().unwrap().history, 0, "{what}");
    };

    // The word still in kana, then what is converted already, then as typed
    // with live conversion off.
    for (policy, shown) in [
        ("steady,burst=off,pause=5000", "みか"),
        ("steady,burst=off,hold=0", "美香"),
        ("off", "みか"),
    ] {
        if policy == "off" {
            client.set_setting("live", "off").unwrap();
        } else {
            enable(&client, policy);
        }
        let display = typed(&client, "mikan");
        assert_eq!(
            (display.text().as_str(), display.pending.as_str()),
            (shown, "n"),
            "{policy}"
        );
        assert_eq!(suggested(&display), ["蜜柑", "みかん"], "{policy}");
        client.commit(&format!("{shown}ん")).unwrap();
        nothing_kept(policy);
    }

    // With the caret inside the composition the `n` is there. The digits are
    // shown and committed full-width.
    enable(&client, "steady,burst=off,pause=5000");
    typed(&client, "3mikawotaberu");
    client.edit(Edit::Caret(3)).unwrap();
    let display = typed(&client, "n");
    assert_eq!(
        (display.reading.as_str(), display.caret),
        ("3みかをたべる", 3)
    );
    let at = display.text().find('を').expect("the particle is shown");
    let text = display.text();
    let committed = format!("{}ん{}", &text[..at], &text[at..]).replace('3', "３");
    client.commit(&committed).unwrap();
    nothing_kept(&committed);

    // Another suggestion is not what was shown: it was picked, and is
    // learned for its whole reading and recorded.
    typed(&client, "mikan");
    client.commit("蜜柑").unwrap();
    assert_eq!(client.suggestion_status().unwrap().history, 1);
}

/// Digits the user typed. A frontend shows them full-width and commits them
/// so, where the host has them as typed. Asking for phrases gives the
/// display's text whole, and the commit is one of what was shown: the host
/// must not take `３００円` for a correction of its own `300円`, which would
/// teach the words around the number.
#[test]
fn typed_digits_are_kept_by_phrases_and_teach_nothing_when_committed() {
    let fixture = Fixture::new();
    common::build_dictionary_with(
        &fixture.dictionary,
        "えん\t1\t1\t2500\t円\nえん\t1\t1\t3000\t縁\nにち\t1\t1\t2500\t日\n",
    );
    let _host = host(&fixture);
    let client = fixture.client();
    enable(&client, "steady,burst=off,hold=0");
    for committed in ["1日300円", "１日３００円"] {
        typed(&client, "1nichi300enn");
        let display = client.edit(Edit::Flush).unwrap();
        assert_eq!(display.text(), "1日300円");
        client.converting(true).unwrap();
        let phrases = client.phrases(&[]).unwrap();
        assert!(phrases.found);
        let shown: String = phrases.phrases.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(shown, "1日300円");
        client.commit(committed).unwrap();
        assert_eq!(client.user_data().unwrap().lessons, 0, "{committed}");
    }

    // Another word beside the number is a correction, in either width.
    typed(&client, "300enn");
    let display = client.edit(Edit::Flush).unwrap();
    assert_eq!(display.text(), "300円");
    client.commit("３００縁").unwrap();
    assert!(client.user_data().unwrap().lessons > 0);
}
