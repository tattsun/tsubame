//! An `n` that ends a word (`syasin`), as the host has it: pending while the
//! user types, the `ん` of the word once they rest or ask for the conversion,
//! and an `n` again for the next key. Without a model; runs on every
//! platform.

mod common;

use std::time::{Duration, Instant};

use common::{Fixture, wait_for};
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::proto::{Display, Edit, ErrorCode, FixedPhrase, MAX_READING_BYTES, PieceState};
use tsubame_ipc::settings::{PRIVATE, ROMAJI_TABLE};

const WAIT: Duration = Duration::from_secs(20);

/// The default preset with a pause no test waits for, and with one that is
/// soon over.
const NO_PAUSE: &str = "steady,burst=off,adapt=off,pause=60000";
const PAUSE: &str = "steady,burst=off,adapt=off,pause=100";

struct Desk {
    fixture: Fixture,
    _host: Host,
    client: Client,
}

/// A host with user data and a client that types live with `policy`. The
/// words are others, or none, without their `ん`.
fn desk(policy: &str) -> Desk {
    let fixture = Fixture::new();
    common::build_dictionary_with(
        &fixture.dictionary,
        "しゃしん\t1\t1\t3000\t写真\nしゃし\t1\t1\t5000\t斜視\n\
         しゃしな\t1\t1\t5000\t社品\nしゃしんか\t1\t1\t3400\t写真家\n",
    );
    let mut options: HostOptions = fixture.options();
    options.user_data.dir = Some(fixture.dir.join("user"));
    options.user_data.save_interval = Duration::from_millis(20);
    let host = fixture.host_with(options);
    let client = fixture.client();
    client.set_setting("live", "on").unwrap();
    client.set_setting("live.policy", policy).unwrap();
    client.set_suggestions(9).unwrap();
    Desk {
        fixture,
        _host: host,
        client,
    }
}

impl Desk {
    fn edit(&self, edit: Edit) -> Display {
        self.client.edit(edit).unwrap()
    }

    /// Types `keys` one by one; the last display.
    fn typed(&self, keys: &str) -> Display {
        let mut last = None;
        for key in keys.chars() {
            last = Some(self.edit(Edit::Insert(key.to_string())));
        }
        last.expect("at least one key")
    }

    /// Waits for a pushed display that shows `text`.
    fn pushed(&self, text: &str) -> Display {
        let mut found = None;
        assert!(
            wait_for(WAIT, || {
                found = self
                    .client
                    .take_display()
                    .filter(|display| display.text() == text);
                found.is_some()
            }),
            "{text} was not pushed"
        );
        found.unwrap()
    }

    /// The input history and what was learned.
    fn kept(&self) -> (u32, u32) {
        (
            self.client.suggestion_status().unwrap().history,
            self.client.user_data().unwrap().lessons,
        )
    }
}

/// Reading, caret, pending keys, text.
fn parts(display: &Display) -> (&str, u16, &str, String) {
    (
        &display.reading,
        display.caret,
        &display.pending,
        display.text(),
    )
}

#[test]
fn a_flush_converts_the_word_with_its_n() {
    let desk = desk(NO_PAUSE);
    let display = desk.typed("nekogasyasin");
    assert_eq!(
        parts(&display),
        ("ねこがしゃし", 6, "n", "猫がしゃし".into())
    );
    let revision = display.revision;
    let display = desk.edit(Edit::Flush);
    let whole = ("ねこがしゃしん", 7, "", "猫が写真".to_string());
    assert_eq!(parts(&display), whole);
    assert_ne!(display.revision, revision);
    assert!(display.changed);
    // The same as with two, and flushing again changes nothing.
    let again = desk.edit(Edit::Flush);
    assert_eq!(parts(&again), whole);
    assert!(!again.changed);
    desk.client.cancel().unwrap();
    desk.typed("nekogasyasinn");
    assert_eq!(parts(&desk.edit(Edit::Flush)), whole);
}

/// The commit of what a flush or a pause showed is remembered as the same
/// word with its `ん` typed out is, and teaches nothing.
#[test]
fn a_word_with_one_n_is_remembered_as_with_two() {
    let mut histories = Vec::new();
    for (policy, keys) in [
        (NO_PAUSE, "syasinn"),
        (NO_PAUSE, "syasin"),
        (PAUSE, "syasin"),
    ] {
        let desk = desk(policy);
        desk.typed(keys);
        let display = if policy == PAUSE {
            desk.pushed("写真")
        } else {
            desk.edit(Edit::Flush)
        };
        assert_eq!(display.text(), "写真");
        desk.client.commit("写真").unwrap();
        assert_eq!(desk.kept(), (1, 0), "{policy} {keys}");
        histories.push(desk.client.history_entries("").unwrap()[0].reading.clone());
        // It is offered for the start of the same word.
        let display = desk.typed("syasi");
        assert_eq!(display.suggestions[0].text, "写真");
    }
    assert_eq!(histories, ["しゃしん"; 3]);
}

/// The text committed as shown with the `n` still pending (`Enter` set to
/// `shown`, or the focus left): remembered if it is what the whole reading
/// is converted to, as with two `n`.
#[test]
fn a_pending_n_committed_as_shown_is_remembered_if_it_is_right() {
    for keys in ["nekogasyasi", "nekogasyasin"] {
        // `猫がしゃしん`: on screen, and not the conversion.
        let desk = desk(NO_PAUSE);
        desk.typed(&format!("{keys}n"));
        desk.client.commit("猫がしゃしん").unwrap();
        assert_eq!(desk.kept(), (0, 0), "{keys}n");
    }
    // A word written in kana is right as it is shown. The fixture has no
    // word for it: it is written as it is read.
    let mut kept = Vec::new();
    for keys in ["mazin", "mazinn"] {
        let desk = desk(NO_PAUSE);
        desk.typed(keys);
        desk.client.commit("まじん").unwrap();
        kept.push(desk.kept());
    }
    assert_eq!(kept[0], kept[1]);
    assert_eq!(kept[0].1, 0);
}

/// Private mode, and a connection in secure input: the same display, and
/// nothing kept.
#[test]
fn nothing_is_kept_where_nothing_should_be() {
    for secure in [false, true] {
        for rest in [false, true] {
            let desk = desk(if rest { PAUSE } else { NO_PAUSE });
            if secure {
                desk.client.set_secure_input(true).unwrap();
            } else {
                desk.client.set_setting(PRIVATE, "on").unwrap();
            }
            desk.typed("syasin");
            if rest {
                desk.pushed("写真");
            } else {
                assert_eq!(desk.edit(Edit::Flush).text(), "写真");
            }
            desk.client.commit("写真").unwrap();
            assert_eq!(desk.kept(), (0, 0), "{secure} {rest}");
        }
    }
}

/// What the pause shows is pushed for the revision the frontend has, and the
/// next key starts from the keys as they were typed.
#[test]
fn a_pause_makes_the_n_part_of_the_word_until_the_next_key() {
    let desk = desk(PAUSE);
    let whole = |display: &Display| {
        assert_eq!(parts(display), ("しゃしん", 4, "", "写真".to_string()));
        assert!(display.changed && !display.more);
    };
    let typed = desk.typed("syasin");
    assert!(typed.more, "the pause is still to come");
    let display = desk.pushed("写真");
    whole(&display);
    assert_eq!(display.revision, typed.revision);

    // A vowel; the pushes that follow are for it.
    let display = desk.typed("a");
    assert_eq!(
        (display.reading.as_str(), display.pending.as_str()),
        ("しゃしな", "")
    );
    desk.pushed("社品");
    // Backspace, a consonant, and the rest of the `n`.
    desk.edit(Edit::Backspace);
    desk.typed("n");
    whole(&desk.pushed("写真"));
    let display = desk.edit(Edit::Backspace);
    assert_eq!(
        (display.reading.as_str(), display.pending.as_str()),
        ("しゃし", "")
    );
    desk.typed("n");
    desk.pushed("写真");
    let display = desk.typed("y");
    assert_eq!(
        (display.reading.as_str(), display.pending.as_str()),
        ("しゃし", "ny")
    );
    desk.edit(Edit::Backspace);
    desk.pushed("写真");
    // (A frontend sends the apostrophe as it is shown.)
    for key in ["n", "’"] {
        let display = desk.typed(key);
        assert_eq!(parts(&display), ("しゃしん", 4, "", "写真".to_string()));
        assert!(!display.changed, "{key}");
        let display = desk.typed("n");
        assert_eq!(
            (display.reading.as_str(), display.pending.as_str()),
            ("しゃしん", "n")
        );
        // Back to the one `n` that is pending.
        desk.edit(Edit::Backspace);
        desk.edit(Edit::Backspace);
        desk.typed("n");
        desk.pushed("写真");
    }
}

/// Sent as fast as it goes at about the moment the pause ends: whichever the
/// host takes first, the key means what it says.
#[test]
fn a_key_at_the_end_of_the_pause() {
    let desk = desk(PAUSE);
    for off in 0..24u64 {
        let started = Instant::now();
        desk.typed("syasin");
        // An `n` waits for one and a half pauses.
        let end = started + Duration::from_millis(144 + off / 2);
        std::thread::sleep(end.saturating_duration_since(Instant::now()));
        let (key, reading, pending) =
            [("a", "しゃしな", ""), ("n", "しゃしん", "")][off as usize % 2];
        let display = desk.typed(key);
        assert_eq!(
            (display.reading.as_str(), display.pending.as_str()),
            (reading, pending),
            "{off}"
        );
        // No later push says otherwise.
        std::thread::sleep(Duration::from_millis(5));
        while let Some(pushed) = desk.client.take_display() {
            if pushed.revision == display.revision {
                assert_eq!(pushed.reading, reading, "{off}");
            }
        }
        assert_eq!(desk.edit(Edit::Flush).reading, reading, "{off}");
        desk.client.cancel().unwrap();
    }
}

#[test]
fn an_n_in_the_middle_of_the_text() {
    let desk = desk(NO_PAUSE);
    desk.typed("syasiganeko");
    desk.edit(Edit::Caret(3));
    let display = desk.typed("n");
    assert_eq!(parts(&display).0, "しゃしがねこ");
    assert_eq!((display.caret, display.pending.as_str()), (3, "n"));
    let display = desk.edit(Edit::Flush);
    assert_eq!(
        parts(&display),
        ("しゃしんがねこ", 4, "", "写真が猫".to_string())
    );
    let display = desk.typed("a");
    assert_eq!(
        (display.reading.as_str(), display.caret),
        ("しゃしながねこ", 4)
    );
    let display = desk.edit(Edit::Backspace);
    assert_eq!(
        (display.reading.as_str(), display.caret),
        ("しゃしがねこ", 3)
    );
    // The caret leaves: the `n` is `ん` for good.
    desk.typed("n");
    desk.edit(Edit::Flush);
    let display = desk.edit(Edit::Caret(0));
    assert_eq!(
        (display.reading.as_str(), display.caret),
        ("しゃしんがねこ", 0)
    );
    desk.edit(Edit::Caret(4));
    let display = desk.typed("a");
    assert_eq!(display.reading, "しゃしんあがねこ");
}

/// Space after a pause: the phrases are those on screen, and the `ん` is no
/// longer an `n` when the user comes back from the candidates.
#[test]
fn the_candidates_have_the_word_with_its_n() {
    let desk = desk(PAUSE);
    desk.typed("nekogasyasin");
    desk.pushed("猫が写真");
    desk.client.converting(true).unwrap();
    let phrases = desk.client.phrases(&[]).unwrap();
    let text: String = phrases.phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(text, "猫が写真");
    let last = phrases.phrases.last().unwrap();
    assert!(last.reading.ends_with("しゃしん"));
    desk.client.converting(false).unwrap();
    let display = desk.typed("a");
    assert_eq!(display.reading, "ねこがしゃしんあ");
    desk.client.cancel().unwrap();

    // Decided by hand.
    desk.typed("syasin");
    desk.pushed("写真");
    let decided = desk
        .client
        .decide(&[FixedPhrase {
            chars: 4,
            text: Some("シャシン".to_string()),
        }])
        .unwrap();
    assert_eq!(decided.text(), "シャシン");
    let display = desk.typed("a");
    assert_eq!(parts(&display).0, "しゃしんあ");
    assert!(display.text().starts_with("シャシン"));
}

/// A reading that has no room for the `ん` does not take the `n`.
#[test]
fn a_reading_with_no_room_for_the_n() {
    let desk = desk(NO_PAUSE);
    let reading = "あ".repeat(MAX_READING_BYTES / 3);
    desk.edit(Edit::SetReading {
        reading: reading.clone(),
        caret: 0,
    });
    let refused = desk.client.edit(Edit::Insert("n".to_string()));
    assert!(matches!(
        refused,
        Err(ClientError::Host(ErrorCode::LimitExceeded))
    ));
    desk.edit(Edit::Delete);
    desk.typed("n");
    let display = desk.edit(Edit::Flush);
    assert_eq!(display.reading.len(), reading.len());
    assert!(display.reading.starts_with('ん'));
}

/// The user's romaji table says what a key is alone: an `n` that is nothing
/// stays a key, and another key may be a kana.
#[test]
fn the_users_table_says_which_keys_are_a_kana_alone() {
    let desk = desk(PAUSE);
    let tool = desk.fixture.client();
    let table = "sya\tしゃ\nsi\tし\nna\tな\nq\tん\nqa\tくぁ\n";
    tool.set_setting(ROMAJI_TABLE, table).unwrap();
    // `n` is nothing here: the word is converted without it.
    desk.typed("syasin");
    let display = desk.edit(Edit::Flush);
    assert_eq!(parts(&display), ("しゃし", 3, "n", "斜視".to_string()));
    assert_eq!(desk.typed("a").reading, "しゃしな");
    desk.client.cancel().unwrap();
    let display = desk.typed("syasiq");
    assert_eq!(parts(&display), ("しゃし", 3, "q", "しゃし".to_string()));
    let display = desk.pushed("写真");
    assert_eq!(parts(&display).0, "しゃしん");
    assert_eq!(desk.typed("a").reading, "しゃしくぁ");
    desk.client.cancel().unwrap();
}

/// Typed keys that are no kana wait as they did: the word before them is
/// converted without them.
#[test]
fn other_pending_keys_stay_as_typed() {
    let desk = desk(NO_PAUSE);
    for key in ["k", "s", "ky", "ny"] {
        let typed = desk.typed(&format!("syasi{key}"));
        assert_eq!(typed.pieces[0].state, PieceState::Kana);
        let display = desk.edit(Edit::Flush);
        assert_eq!(parts(&display), ("しゃし", 3, key, "斜視".to_string()));
        desk.client.commit(&format!("斜視{key}")).unwrap();
        assert_eq!(desk.kept(), (0, 0), "{key}");
    }
}
