//! Live conversion through the state machine, against a real host: the host
//! says what to show, the machine shows it and sends the keys as edits.
//!
//! Live conversion is on unless the user switched it off. The other tests
//! of this crate run for a user who switched it off (`Rig::new`); the
//! default is checked here, with `Rig::fresh_user`.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Call, Change, Rig, insert};
use tsubame_frontend::user_keys::UserKeys;
use tsubame_frontend::{InputMode, Key, KeyEvent, Phase, Policy, Preset};
use tsubame_ipc::proto::{Display, EnterMode};

/// Converts everything at once, from the dictionary: what is shown after
/// each key does not depend on timing. No bursts: the tests type faster
/// than anyone.
const EAGER: &str = "eager,burst=off";

/// The default preset, with a pause no test waits for: the word at the
/// caret stays kana until the user asks.
const STEADY_NO_PAUSE: &str = "steady,burst=off,adapt=off,pause=60000";

fn live(policy: &str, enter: EnterMode) -> Rig {
    let mut rig = Rig::new();
    rig.live_on(policy, enter);
    rig
}

fn edits(keys: &str) -> Vec<Call> {
    keys.chars().map(|c| insert(&c.to_string())).collect()
}

fn no_edits(calls: &[Call]) -> bool {
    calls
        .iter()
        .all(|call| !matches!(call, Call::Edit(_) | Call::Converting(_)))
}

/// A user who never chose (a new installation) types live, with the
/// default `steady`: the keys go as edits, and the text converts once they
/// stop. (They come faster than anybody types: a burst, kana until it
/// ends.) Enter is the default `twice`: with everything shown converted it
/// commits at once; with part still kana it converts that and shows it,
/// and a second Enter commits.
#[test]
fn a_user_who_never_chose_types_live() {
    let mut rig = Rig::fresh_user();
    rig.type_keys("nekoga");
    assert!(rig.machine.is_live());
    assert!(rig.poll_until_shown("猫が", Duration::from_secs(5)));
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    let calls = rig.take_calls();
    assert!(calls.contains(&insert("n")), "{calls:?}");
    assert!(!calls.contains(&Call::Input("n".to_string())), "{calls:?}");
    // Asked once per composition, never while a key is pressed, as with
    // it switched off.
    assert_eq!(rig.engine.live_asked_on_key, 0);

    // Enter right after the last key, inside the burst: still kana.
    rig.type_keys("sakana");
    assert_eq!(rig.preedit(), "さかな");
    rig.key(Key::Enter);
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert_eq!(rig.preedit(), "魚");
    assert_eq!(rig.document, "猫が");
    rig.key(Key::Enter);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.document, "猫が魚");
}

#[test]
fn with_live_conversion_off_nothing_is_sent_as_an_edit() {
    let mut rig = Rig::new();
    rig.type_keys("nekoga");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が");
    let calls = rig.take_calls();
    assert!(
        calls
            .iter()
            .all(|call| !matches!(call, Call::Edit(_) | Call::Converting(_))),
        "{calls:?}"
    );
    assert!(calls.contains(&Call::Input("n".to_string())));
    // The setting is asked for once per composition, and never while a
    // key is pressed.
    assert_eq!(rig.engine.live_asked, 2);
    assert_eq!(rig.engine.live_asked_on_key, 0);
}

#[test]
fn the_setting_is_never_asked_for_while_a_key_is_pressed() {
    for on in [false, true] {
        let mut rig = Rig::new();
        if on {
            rig.live_on(EAGER, EnterMode::Shown);
        }
        // Enter, typing on after Space, Escape, and Backspace to nothing.
        rig.type_keys("nekoga");
        rig.key(Key::Enter);
        rig.type_keys("nihongo");
        rig.key(Key::Space);
        rig.type_keys("sakana");
        rig.key(Key::Space);
        rig.type_keys("wo");
        rig.key(Key::Escape);
        rig.type_keys("ne");
        rig.key(Key::Backspace);
        rig.key(Key::Backspace);
        rig.type_keys("ne");
        rig.key(Key::Enter);
        assert_eq!(rig.engine.live_asked_on_key, 0, "live: {on}");
        assert!(rig.engine.live_asked >= 3, "live: {on}");
    }
}

#[test]
fn typing_shows_what_the_host_converts() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekogasakanawo");
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert_eq!(rig.preedit(), "猫|が|魚|を");
    assert_eq!(rig.typing(), "猫が魚を^");
    let mut expected = vec![Call::SetLeftContext(String::new()), Call::Cancel];
    expected.extend(edits("nekogasakanawo"));
    assert_eq!(rig.take_calls(), expected);

    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚を");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.take_calls(), [Call::Commit("猫が魚を".to_string())]);
}

/// Laughter: repeated `w` is letters while it is typed and in what Enter
/// commits, whichever Enter the user chose.
#[test]
fn laughter_is_shown_and_committed_as_letters() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekogaw");
    assert_eq!(rig.typing(), "猫がw^");
    rig.type_keys("w");
    assert_eq!(rig.typing(), "猫がｗｗ^");
    rig.type_keys("w");
    assert_eq!(rig.typing(), "猫がｗｗｗ^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫がｗｗｗ");
    rig.type_keys("nekoww.");
    assert_eq!(rig.typing(), "猫ｗｗ。^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫がｗｗｗ猫ｗｗ。");

    for enter in [EnterMode::Convert, EnterMode::Twice] {
        let mut rig = live(STEADY_NO_PAUSE, enter);
        // While one `w` is pending, the word before it is at the caret.
        rig.type_keys("nekow");
        assert_eq!(rig.typing(), "ねこw^");
        // The letters of a run are in the reading: they are the word at
        // the caret now, and the word before them is done.
        rig.type_keys("w");
        assert_eq!(rig.typing(), "猫ｗｗ^");
        // Nothing is left to convert: the first Enter commits, in both.
        rig.key(Key::Enter);
        assert_eq!(rig.document, "猫ｗｗ", "{enter:?}");
    }
}

#[test]
fn a_pause_converts_the_word_at_the_caret() {
    let mut rig = live("steady,burst=off,adapt=off,pause=1000", EnterMode::Shown);
    rig.type_keys("nekogasakana");
    assert_eq!(rig.preedit(), "猫|がさかな");
    assert!(rig.machine.wants_poll(), "the host will push the pause");
    assert!(rig.poll_until_shown("猫が魚", Duration::from_secs(20)));
    assert_eq!(rig.preedit(), "猫|が|魚");
    assert!(rig.machine.stats().displays >= 1);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚");
}

#[test]
fn a_pushed_display_for_another_reading_is_not_shown() {
    let mut rig = live(STEADY_NO_PAUSE, EnterMode::Shown);
    rig.type_keys("nekogasakana");
    let shown = rig.preedit();
    let stale = Display {
        revision: rig.engine.revision.wrapping_sub(1),
        reading: "ねこ".to_string(),
        ..Display::default()
    };
    rig.engine.pushed_display = Some(stale);
    let out = rig.machine.poll(&mut rig.engine);
    assert!(!out.changed);
    assert_eq!(rig.preedit(), shown);
}

#[test]
fn enter_can_commit_what_is_shown() {
    let mut rig = live(STEADY_NO_PAUSE, EnterMode::Shown);
    rig.type_keys("nekogasakana");
    assert_eq!(rig.preedit(), "猫|がさかな");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫がさかな");
    let calls = rig.take_calls();
    assert_eq!(calls.last(), Some(&Call::Commit("猫がさかな".to_string())));
    assert!(!calls.contains(&Call::Edit(Change::Flush)));
}

#[test]
fn enter_can_convert_what_is_left_and_commit() {
    let mut rig = live(STEADY_NO_PAUSE, EnterMode::Convert);
    rig.type_keys("nekogasakana");
    rig.take_calls();
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚");
    assert_eq!(
        rig.take_calls(),
        [
            Call::Edit(Change::Flush),
            Call::Commit("猫が魚".to_string())
        ]
    );
}

#[test]
fn enter_can_convert_first_and_commit_second() {
    let mut rig = live(STEADY_NO_PAUSE, EnterMode::Twice);
    rig.type_keys("nekogasakana");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "");
    assert_eq!(rig.preedit(), "猫|が|魚");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚");

    // With nothing left to convert, the first Enter commits.
    rig.type_keys("nekoga");
    assert_eq!(rig.preedit(), "猫|が");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚猫が");

    // A key after the first Enter starts over.
    rig.type_keys("sakana");
    rig.key(Key::Enter);
    assert_eq!(rig.preedit(), "魚");
    rig.key(Key::Backspace);
    rig.type_keys("na");
    assert_eq!(rig.preedit(), "さかな");
    rig.key(Key::Enter);
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert_eq!(rig.preedit(), "魚");
    rig.key(Key::Enter);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.document, "猫が魚猫が魚");
}

#[test]
fn space_converts_what_is_displayed() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekogasakanawo");
    rig.take_calls();
    rig.key(Key::Space);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    assert_eq!(rig.preedit(), "[猫が]|魚を");
    assert_eq!(
        rig.take_calls(),
        [Call::Converting(true), Call::Phrases(Vec::new())]
    );
    // Nothing is pushed into a conversion.
    assert!(!rig.machine.wants_poll());
    rig.key(Key::Right);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚を");
}

/// Digits are shown full-width where the host has them as they were typed,
/// and Space changes neither the words nor the width.
#[test]
fn space_keeps_the_numbers_as_they_are_shown() {
    let mut rig = Rig::with_counters();
    rig.live_on(EAGER, EnterMode::Shown);
    for (keys, shown, phrases) in [
        ("1kinn100enn", "１斤１００円", "[１斤]|１００円"),
        ("1niti300enn", "１日３００円", "[１日]|３００円"),
        ("100", "１００", "[１００]"),
        ("nekoga5", "猫が５", "[猫が]|５"),
        // Typed separators, in the number.
        ("1,234enn", "１、２３４円", "[１、２３４円]"),
        // A word of the dictionary has its own digits, and keeps them.
        ("12gatu1niti", "12月１日", "[12月]|１日"),
        // Digits of a Latin word are as typed, before Space and after it.
        ("3DDga100enn", "3DDが１００円", "[3DD]|が|１００円"),
        // A number that was not typed in digits.
        ("hyakuenn", "百円", "[百円]"),
    ] {
        rig.document.clear();
        rig.type_keys(keys);
        let text = |rig: &Rig| rig.machine.preedit().unwrap().text();
        assert_eq!(text(&rig), shown);
        rig.key(Key::Space);
        assert_eq!(rig.machine.phase(), Phase::Converting);
        assert_eq!(text(&rig), shown);
        assert_eq!(rig.preedit(), phrases);
        // Moving between the phrases, and back to typing, changes nothing.
        rig.key(Key::Right);
        assert_eq!(text(&rig), shown);
        rig.key(Key::Escape);
        assert_eq!(rig.machine.phase(), Phase::Composing);
        assert_eq!(text(&rig), shown);
        rig.key(Key::Space);
        rig.key(Key::Enter);
        // What Enter commits without Space.
        assert_eq!(rig.document, shown);
        // The user accepted what was shown: nothing is learned from it.
        assert_eq!(rig.lessons(), 0, "{shown}");
        rig.type_keys(keys);
        rig.key(Key::Enter);
        assert_eq!(rig.document, format!("{shown}{shown}"));
        assert_eq!(rig.lessons(), 0, "{shown}");
    }
}

/// While the word at the caret is still kana, Space converts it, and the
/// digits around it stay as wide as they are.
#[test]
fn space_converts_what_is_kana_and_keeps_the_digits() {
    let mut rig = Rig::with_counters();
    rig.live_on(STEADY_NO_PAUSE, EnterMode::Shown);
    rig.type_keys("1kinn100enn");
    assert_eq!(rig.typing(), "１斤１００えん^");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[１斤]|１００円");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "１斤１００円");
    rig.type_keys("100");
    assert_eq!(rig.typing(), "１００^");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[１００]");
}

/// The candidates of a phrase with a typed number: each in the width on
/// screen, then as the host has it, so that changing the word keeps the
/// number as it is and the other width is one key away.
#[test]
fn the_candidates_of_a_number_keep_its_width_and_offer_the_other() {
    let mut rig = Rig::with_counters();
    rig.live_on(EAGER, EnterMode::Shown);
    rig.type_keys("2kaiga100enn");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[２回が]|１００円");
    rig.key(Key::Space);
    let items = rig.page().items;
    assert_eq!(
        items[..5],
        ["２回が", "2回が", "二回が", "２階が", "2階が"],
        "{items:?}"
    );
    assert_eq!(rig.preedit(), "[2回が]|１００円");
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[２階が]|１００円");
    // The next phrase, with that one as it is shown.
    rig.key(Key::Right);
    rig.take_calls();
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "２階が|[100円]");
    assert_eq!(
        rig.take_calls(),
        [Call::PhrasePage(
            vec![common::pin(4, "２階が"), (5, None)],
            0
        )]
    );
    assert_eq!(rig.page().items[..2], ["１００円", "100円"]);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "２階が100円");
}

/// Resizing converts the rest again; the digits stay as wide as they are.
#[test]
fn resizing_a_phrase_keeps_the_width_of_the_digits() {
    let mut rig = Rig::with_counters();
    rig.live_on(EAGER, EnterMode::Shown);
    rig.type_keys("1kinn100enn");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[１斤]|１００円");
    rig.press(KeyEvent::shifted(Key::Right));
    let text = rig.machine.preedit().unwrap().text();
    assert!(text.starts_with("１"), "{text}");
    assert!(!text.contains(|c: char| c.is_ascii_digit()), "{text}");
    rig.press(KeyEvent::shifted(Key::Left));
    assert_eq!(rig.preedit(), "[１斤]|１００円");
}

#[test]
fn space_settles_the_pending_keys_and_takes_the_whole_reading() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekogasakanan");
    rig.key(Key::Home);
    rig.take_calls();
    rig.key(Key::Space);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    let calls = rig.take_calls();
    assert_eq!(calls[0], Call::Edit(Change::Caret(u16::MAX)));
    assert_eq!(calls[1], Call::Converting(true));
    rig.key(Key::Enter);
    assert!(rig.document.ends_with('ん'), "{}", rig.document);
}

#[test]
fn a_candidate_the_user_chose_is_never_replaced() {
    let mut rig = live("steady,burst=off,adapt=off,pause=100", EnterMode::Shown);
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    // The second candidate of the first phrase.
    rig.key(Key::Space);
    let chosen = rig.page().items[rig.page().selected].clone();
    assert_ne!(chosen, "猫が");
    let shown = rig.preedit();
    // The pause passes; nothing may change what the user chose.
    std::thread::sleep(Duration::from_millis(300));
    assert!(!rig.machine.wants_poll());
    assert!(!rig.poll_until_changed(Duration::from_millis(200)));
    assert_eq!(rig.preedit(), shown);
    // Typing on commits the choice and starts the next composition.
    rig.type_keys("ha");
    assert_eq!(rig.document, format!("{chosen}魚を"));
    assert_eq!(rig.machine.phase(), Phase::Composing);
    std::thread::sleep(Duration::from_millis(300));
    rig.poll_until_changed(Duration::from_millis(200));
    assert_eq!(rig.document, format!("{chosen}魚を"));
}

#[test]
fn escape_goes_back_from_the_conversion_to_live_typing() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    rig.take_calls();
    rig.key(Key::Escape);
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert_eq!(rig.preedit(), "猫|が|魚|を");
    assert_eq!(rig.take_calls(), [Call::Converting(false)]);
    rig.type_keys("ne");
    assert_eq!(rig.take_calls(), edits("ne"));
    rig.key(Key::Enter);
    assert!(rig.document.starts_with("猫が魚を"), "{}", rig.document);

    // Escape in live typing abandons the composition.
    rig.type_keys("neko");
    rig.key(Key::Escape);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.take_calls().last(), Some(&Call::Cancel));
}

#[test]
fn the_caret_moves_and_edits_inside_the_reading() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekogasakana");
    rig.take_calls();
    rig.key(Key::Left);
    assert_eq!(rig.typing(), "猫がさか^な");
    for _ in 0..3 {
        rig.key(Key::Left);
    }
    assert_eq!(rig.typing(), "猫^が魚");
    rig.key(Key::Delete);
    assert_eq!(rig.typing(), "猫^魚");
    rig.key(Key::Backspace);
    assert_eq!(rig.typing(), "ね^魚");
    rig.key(Key::Home);
    assert_eq!(rig.typing(), "^ね魚");
    // Nothing in front of the caret: Backspace and Home do nothing.
    rig.key(Key::Backspace);
    rig.key(Key::Home);
    rig.key(Key::End);
    assert_eq!(rig.typing(), "ね魚^");
    // Nothing behind it: Delete and End do nothing.
    rig.key(Key::Delete);
    rig.key(Key::End);
    assert_eq!(
        rig.take_calls(),
        [
            Call::Edit(Change::Caret(5)),
            Call::Edit(Change::Caret(4)),
            Call::Edit(Change::Caret(3)),
            Call::Edit(Change::Caret(2)),
            Call::Edit(Change::Delete),
            Call::Edit(Change::Backspace),
            Call::Edit(Change::Caret(0)),
            Call::Edit(Change::Caret(4)),
        ]
    );
    // A pending key is settled where the caret leaves it.
    rig.type_keys("n");
    rig.key(Key::Left);
    assert_eq!(rig.typing(), "ね魚^ん");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ね魚ん");
}

#[test]
fn deleting_everything_ends_the_composition() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nek");
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "ね");
    rig.key(Key::Backspace);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.take_calls().last(), Some(&Call::Cancel));
    rig.type_keys("neko");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫");
}

#[test]
fn a_capital_letter_types_a_latin_word_into_the_reading() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekoga");
    rig.take_calls();
    rig.type_keys("Windows");
    assert_eq!(rig.typing(), "猫がWindows^");
    let calls = rig.take_calls();
    assert_eq!(
        calls[0],
        Call::Edit(Change::SetReading("ねこがW".to_string(), 4))
    );
    assert_eq!(
        calls.last(),
        Some(&Call::Edit(Change::SetReading(
            "ねこがWindows".to_string(),
            10
        )))
    );
    // After two capitals, a small letter is kana again.
    rig.type_keys("PCwo");
    assert_eq!(rig.typing(), "猫がWindowsPCを^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫がWindowsPCを");

    // A capital letter can start a composition too.
    rig.type_keys("OKdesu");
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert!(rig.typing().starts_with("OK"), "{}", rig.typing());
    let calls = rig.take_calls();
    assert!(calls.contains(&Call::Edit(Change::SetReading("O".to_string(), 1))));
}

#[test]
fn a_function_key_ends_live_conversion_for_the_composition() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekoga");
    rig.press(KeyEvent::plain(Key::Katakana));
    assert_eq!(rig.preedit(), "[ネコガ]");
    assert_eq!(rig.machine.stats().left_live, 1);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ネコガ");
    // The next composition is live again.
    rig.take_calls();
    rig.type_keys("ne");
    assert_eq!(rig.take_calls(), edits("ne"));
}

#[test]
fn ctrl_backspace_takes_a_live_commit_back_as_kana() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekoga");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が");
    let out = rig.press(KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::Backspace)
    });
    assert_eq!(out.retract.as_deref(), Some("猫が"));
    assert_eq!(rig.document, "");
    assert_eq!(rig.preedit(), "ねこが");
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が");
}

#[test]
fn a_host_that_dies_mid_composition_loses_no_key() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekoga");
    rig.kill_host();
    // The composition goes on as an ordinary one, kept by the machine.
    rig.type_keys("sa");
    assert_eq!(rig.machine.stats().left_live, 1);
    assert!(rig.typing().ends_with("sa^"), "{}", rig.typing());

    rig.start_host();
    rig.wait_for_retry();
    rig.type_keys("kana");
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚");
    // The restarted host has the setting: the next composition is live.
    rig.take_calls();
    rig.type_keys("ne");
    assert_eq!(rig.take_calls(), edits("ne"));
}

#[test]
fn a_host_without_live_conversion_is_asked_once() {
    let mut rig = Rig::new();
    rig.engine.version_1 = true;
    rig.engine.live_asked = 0;
    rig.machine.enter(Policy::Normal, &mut rig.engine);
    rig.type_keys("neko");
    rig.key(Key::Enter);
    rig.type_keys("neko");
    rig.key(Key::Enter);
    assert_eq!(rig.engine.live_asked, 1);
    assert_eq!(rig.document, "ねこねこ");
    assert!(rig.take_calls().contains(&Call::Input("n".to_string())));
}

/// A sandboxed process (a Store application, the Start menu) has no live
/// conversion, whatever the user's setting says: the host would refuse it
/// (`docs/ipc-security.md`), and the machine does not ask. It types as
/// with live conversion off.
///
/// Through the sandboxed endpoint's Unix socket, like the host's own tests
/// of sandboxed clients: on Windows the tests may run elevated, and an
/// elevated host does not serve sandboxed processes. There the probe checks
/// the same from a real AppContainer and a real low-integrity process
/// (`not-live`).
#[cfg(unix)]
#[test]
fn a_sandboxed_process_types_without_live_conversion() {
    use tsubame_frontend::Engine;

    let mut rig = Rig::sandboxed();
    assert!(rig.engine.sandboxed());
    rig.live_on(EAGER, EnterMode::Shown);
    rig.type_keys("nekoga");
    assert_eq!(rig.preedit(), "ねこが");
    assert!(!rig.machine.wants_poll());
    assert!(!rig.poll_until_shown("猫が", Duration::from_millis(300)));
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]");
    rig.key(Key::Enter);
    rig.type_keys("sakana");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫がさかな");
    let calls = rig.take_calls();
    assert!(no_edits(&calls), "{calls:?}");
    assert!(calls.contains(&Call::Input("n".to_string())));
    assert_eq!(rig.engine.live_asked, 0);
    assert_eq!(rig.machine.stats().displays, 0);

    // Next to it, an ordinary process of the same user converts as it types.
    let mut ordinary = Rig::new();
    ordinary.live_on(EAGER, EnterMode::Shown);
    ordinary.type_keys("nekoga");
    assert_eq!(ordinary.preedit(), "猫|が");
}

/// The same for a user who never chose, who has live conversion everywhere
/// else (the default): not in a sandbox.
#[cfg(unix)]
#[test]
fn a_sandboxed_process_of_a_user_who_never_chose_types_without_live_conversion() {
    let mut rig = Rig::sandboxed_fresh_user();
    rig.type_keys("nekoga");
    assert!(!rig.machine.is_live());
    assert_eq!(rig.preedit(), "ねこが");
    assert!(!rig.poll_until_shown("猫が", Duration::from_millis(300)));
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が");
    let calls = rig.take_calls();
    assert!(no_edits(&calls), "{calls:?}");
    assert_eq!(rig.engine.live_asked, 0);

    let mut ordinary = Rig::fresh_user();
    ordinary.type_keys("nekoga");
    assert!(ordinary.machine.is_live());
}

/// The host restarts with live conversion on. A live composition that loses
/// its host goes on as an ordinary one, which keeps the keys typed meanwhile
/// as they were typed and makes kana of them when a host answers; Enter
/// waits for that. A key with nothing composed while the host is still
/// loading starts such a composition too (not a live one: the host cannot be
/// asked). The composition after that, on the new connection, is live again.
#[test]
fn keys_typed_while_the_host_restarts_wait_and_live_conversion_comes_back() {
    let patience = Duration::from_secs(20);
    let mut rig = Rig::restarting();
    rig.live_on(EAGER, EnterMode::Shown);
    rig.type_keys("neko");
    assert_eq!(rig.preedit(), "猫");
    assert!(rig.machine.is_live());
    rig.kill_host();

    // The key finds the host gone: the composition goes on as an ordinary
    // one, shown as its reading, with the key in it.
    let out = rig.key(Key::Char('g'));
    assert!(out.eaten && out.commit.is_none());
    assert!(!rig.machine.is_live());
    assert_eq!(rig.preedit(), "ねこg");
    assert!(rig.machine.waits_for_engine());
    rig.key(Key::Char('a'));
    let out = rig.key(Key::Enter);
    assert!(out.eaten && out.commit.is_none());
    assert_eq!(rig.document, "");

    // A host listens and is still loading: nothing changes yet. Then it
    // can convert, and the timer commits the kana, without a key.
    rig.start_host_held();
    rig.wait_for_retry();
    for _ in 0..5 {
        assert!(!rig.tick().changed);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(rig.document, "");
    rig.release_host();
    assert!(rig.tick_until_done(patience));
    assert_eq!(rig.document, "ねこが");
    assert_eq!(rig.machine.phase(), Phase::Idle);

    // Again, with nothing composed: the host is killed and comes back
    // loading. The keys stay in a composition (an ordinary one), and are
    // kana once it can convert.
    rig.kill_host();
    rig.key(Key::Char('s'));
    rig.key(Key::Char('a'));
    assert_eq!(rig.preedit(), "sa");
    assert!(!rig.machine.is_live());
    rig.start_host_held();
    rig.wait_for_retry();
    rig.key(Key::Char('k'));
    assert_eq!(rig.preedit(), "sak");
    rig.release_host();
    assert!(rig.tick_until_done(patience));
    assert_eq!(rig.preedit(), "さk");
    rig.type_keys("ana");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[魚]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこが魚");

    // The next composition is live again: the setting is asked on the new
    // connection, which kept it (it is the user's, on disk).
    // (Not ねこが: committed as kana above, it was learned so.)
    rig.type_keys("sakanawo");
    assert!(rig.machine.is_live());
    assert_eq!(rig.preedit(), "魚|を");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこが魚魚を");
}

#[test]
fn the_setting_takes_effect_with_the_next_composition() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.set_live(EAGER, EnterMode::Shown);
    // This composition stays as it began.
    rig.type_keys("ga");
    assert_eq!(rig.preedit(), "ねこが");
    // The release of Enter asks again.
    rig.key(Key::Enter);
    rig.take_calls();
    rig.type_keys("ne");
    assert_eq!(rig.take_calls(), edits("ne"));
    rig.key(Key::Escape);

    // Off again: the composition after the next release is ordinary.
    rig.set_setting(tsubame_ipc::settings::LIVE, "off");
    // The release of Escape asked before the change: one more
    // composition is live, the one after it is not.
    rig.type_keys("ne");
    rig.key(Key::Escape);
    rig.take_calls();
    rig.type_keys("ne");
    assert_eq!(
        rig.take_calls(),
        [Call::Input("n".into()), Call::Input("e".into())]
    );
}

/// A change made elsewhere (`tsubame live on` typed in a terminal, the
/// settings window) reaches a program the way a changed key table does:
/// after a key release, at most once a second, the text service asks for
/// the user's keys, and when the settings' generation moved the machine
/// asks for the live conversion setting again. The next composition follows
/// the change, without a focus change and without a composition in between.
#[test]
fn a_changed_setting_is_used_without_a_focus_change() {
    use tsubame_ipc::settings::LIVE;

    let mut rig = Rig::new();
    let mut keys = UserKeys::new();
    let start = Instant::now();
    let at = |millis: u64| start + Duration::from_millis(millis);
    // What the text service does after every key release (`refresh_keys`).
    let released = |rig: &mut Rig, keys: &mut UserKeys, now: Instant| {
        if let Some(chosen) = keys.refresh(&mut rig.engine.inner, now) {
            rig.machine
                .settings_changed(chosen.generation, &mut rig.engine);
        }
    };
    // The first question on the connection: nothing changed since the
    // focus came here, and live conversion is not asked again.
    let asked = rig.engine.live_asked;
    released(&mut rig, &mut keys, at(0));
    assert_eq!(rig.engine.live_asked, asked);

    rig.set_live(EAGER, EnterMode::Shown);
    released(&mut rig, &mut keys, at(1000));
    assert_eq!(rig.engine.live_asked, asked + 1);
    rig.take_calls();
    rig.type_keys("ne");
    let calls = rig.take_calls();
    assert!(calls.ends_with(&edits("ne")), "{calls:?}");
    rig.key(Key::Escape);

    // Off: not seen within a second of the last question, seen after it.
    rig.set_setting(LIVE, "off");
    released(&mut rig, &mut keys, at(1500));
    released(&mut rig, &mut keys, at(2000));
    rig.take_calls();
    rig.type_keys("ne");
    let calls = rig.take_calls();
    assert!(
        no_edits(&calls) && calls.ends_with(&[Call::Input("n".into()), Call::Input("e".into())]),
        "{calls:?}"
    );

    // Seen in the middle of a composition: that one stays as it began,
    // and the next one follows the change.
    rig.set_live(EAGER, EnterMode::Shown);
    released(&mut rig, &mut keys, at(3000));
    rig.type_keys("ko");
    assert_eq!(rig.preedit(), "ねこ");
    rig.key(Key::Escape);
    rig.take_calls();
    rig.type_keys("ne");
    let calls = rig.take_calls();
    assert!(calls.ends_with(&edits("ne")), "{calls:?}");
    rig.key(Key::Escape);

    // Changed while Japanese input is off, as when the command is typed
    // in the terminal the user goes on typing in, and switched on within
    // the second: the release of the key that switches it on asks.
    rig.key(Key::ToggleMode);
    assert!(!rig.machine.is_open());
    rig.set_setting(LIVE, "off");
    rig.key(Key::ToggleMode);
    assert!(rig.machine.is_open());
    rig.take_calls();
    rig.type_keys("ne");
    let calls = rig.take_calls();
    assert!(
        no_edits(&calls) && calls.ends_with(&[Call::Input("n".into()), Call::Input("e".into())]),
        "{calls:?}"
    );
    assert_eq!(rig.engine.live_asked_on_key, 0);
}

#[test]
fn focus_leaving_commits_what_is_shown() {
    let mut rig = live(STEADY_NO_PAUSE, EnterMode::Convert);
    rig.type_keys("nekogasakana");
    let out = rig.machine.finish(&mut rig.engine);
    assert_eq!(out.commit.as_deref(), Some("猫がさかな"));
    assert_eq!(rig.machine.phase(), Phase::Idle);
}

/// A reconversion (再変換) is a conversion the user asked for by hand. With
/// live conversion on, nothing automatic rewrites it: no display is taken
/// for it, however long the user waits; its commit is a reconversion's
/// (unchanged, it teaches nothing); Escape goes back to its reading as an
/// ordinary composition, never a live one, and then puts the text back.
/// What is typed after it is live again.
#[test]
fn a_reconversion_is_never_live_and_nothing_rewrites_it() {
    // A pause that passes many times over while the test waits.
    let mut rig = live("steady,burst=off,adapt=off,pause=100", EnterMode::Shown);
    let lessons = rig.lessons();
    rig.document = "猫が肴を食べる".to_string();
    rig.selection = Some((0, 7));
    rig.key(Key::Convert);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    assert!(!rig.machine.is_live());
    // 肴 is not what the host shows for さかな (that is 魚).
    assert_eq!(rig.preedit(), "[猫が]|肴を|食べる");
    assert!(!rig.poll_until_changed(Duration::from_millis(600)));
    assert_eq!(rig.preedit(), "[猫が]|肴を|食べる");
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), "猫が肴を食べる^");
    assert_eq!(rig.lessons(), lessons);
    let calls = rig.take_calls();
    assert!(
        calls
            .iter()
            .all(|call| !matches!(call, Call::Edit(_) | Call::Converting(_))),
        "{calls:?}"
    );

    // Escape: the list closes, then the reading, as typed and not live.
    rig.selection = Some((2, 4));
    rig.key(Key::Convert);
    assert_eq!(rig.preedit(), "[肴を]");
    rig.key(Key::Escape);
    rig.key(Key::Escape);
    assert_eq!(rig.typing(), "さかなを^");
    assert!(!rig.machine.is_live());
    assert!(!rig.poll_until_changed(Duration::from_millis(300)));
    assert_eq!(rig.typing(), "さかなを^");
    let out = rig.key(Key::Escape);
    assert_eq!(out.commit.as_deref(), Some("肴を"));
    assert_eq!(rig.whole(), "猫が肴を^食べる");
    assert_eq!(rig.lessons(), lessons);
    let calls = rig.take_calls();
    assert!(
        calls
            .iter()
            .all(|call| !matches!(call, Call::Edit(_) | Call::Converting(_))),
        "{calls:?}"
    );

    // Typed now, it is live again.
    rig.document.clear();
    rig.after.clear();
    rig.selection = None;
    rig.type_keys("nekoga");
    assert!(rig.machine.is_live());
    assert!(rig.take_calls().contains(&insert("n")));
}

/// Live conversion is for hiragana. In another input mode the keys compose
/// as with it switched off; switching to one in the middle of a live
/// composition goes on with it as an ordinary composition, in that mode.
#[test]
fn live_conversion_is_for_hiragana_mode_only() {
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.key(Key::KatakanaKey);
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    rig.take_calls();
    rig.type_keys("neko");
    assert!(!rig.machine.is_live());
    assert_eq!(rig.typing(), "ネコ^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ネコ");
    assert!(no_edits(&rig.take_calls()));

    // Hiragana again: the next composition is live.
    rig.key(Key::HiraganaKey);
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    rig.document.clear();
    rig.type_keys("neko");
    assert!(rig.machine.is_live());
    // Katakana in the middle of it.
    rig.key(Key::KatakanaKey);
    assert!(!rig.machine.is_live());
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert_eq!(rig.typing(), "ネコ^");
    rig.take_calls();
    rig.type_keys("ga");
    assert_eq!(rig.typing(), "ネコガ^");
    assert!(no_edits(&rig.take_calls()));
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ネコガ");
    assert_eq!(rig.machine.stats().left_live, 1);
}

/// The keys of a live composition are the key table's, as in any
/// composition: the user's own lines are obeyed there too.
#[test]
fn live_keys_follow_the_key_table() {
    let mut rig = live(EAGER, EnterMode::Shown);
    let (keymap, problems) = Preset::default()
        .keymap()
        .overlaid("Composition\tCtrl k\tCommit\nComposition\tEnter\tNone\n");
    assert!(problems.is_empty(), "{problems:?}");
    rig.machine.set_keymap(Arc::new(keymap));
    rig.type_keys("nekoga");
    assert!(rig.machine.is_live());
    let shown = rig.typing();
    // Enter is unbound: it is swallowed, and nothing happens.
    assert!(rig.key(Key::Enter).eaten);
    assert!(rig.machine.is_live());
    assert_eq!(rig.typing(), shown);
    assert_eq!(rig.document, "");
    rig.press(KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::Char('k'))
    });
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(format!("{}^", rig.document), shown);
}

/// Enter with a `n` still pending commits it as `ん`: as it is shown, or
/// converted with the word it ends. Either way it is what was on screen: it
/// teaches nothing, though a suggestion on the list is spelled the same.
/// (`tests/live.rs` of the host has the same without a frontend; here the
/// text is the one the frontend makes.)
#[test]
fn enter_after_a_pending_n_teaches_nothing() {
    for enter in [EnterMode::Shown, EnterMode::Convert, EnterMode::Twice] {
        let mut rig = live_with_suggestions(EAGER, enter);
        rig.add_word("にほん", "にほん");
        rig.type_keys("nihon");
        assert_eq!(rig.typing(), "にほn^");
        assert_eq!(listed(&rig), ["にほん", "日本", "日本語"]);
        rig.key(Key::Enter);
        if rig.machine.is_live() {
            assert_eq!(enter, EnterMode::Twice);
            rig.key(Key::Enter);
        }
        let shown = enter == EnterMode::Shown;
        let committed = if shown { "にほん" } else { "日本" };
        assert_eq!(rig.document, committed, "{enter:?}");
        assert_eq!(rig.lessons(), 0, "{enter:?}");

        // The caret in the middle, behind a number.
        rig.document.clear();
        rig.type_keys("3nihowotaberu");
        for _ in 0..4 {
            rig.key(Key::Left);
        }
        rig.type_keys("n");
        let mut committed = rig.preedit().replace('|', "");
        assert!(
            committed.starts_with('３') && committed.contains('n'),
            "{committed}"
        );
        committed = committed.replace('n', "ん");
        if !shown {
            committed = "３日本を食べる".to_string();
        }
        rig.key(Key::Enter);
        if rig.machine.is_live() {
            rig.key(Key::Enter);
        }
        assert_eq!(rig.document, committed, "{enter:?}");
        assert_eq!(rig.lessons(), 0, "{enter:?}");
    }
}

/// The suggestions on screen, with the selected one in brackets.
fn listed(rig: &Rig) -> Vec<String> {
    let Some(list) = rig.machine.suggestions() else {
        return Vec::new();
    };
    list.items
        .iter()
        .enumerate()
        .map(|(at, item)| {
            if list.selected == Some(at) {
                format!("[{item}]")
            } else {
                item.clone()
            }
        })
        .collect()
}

fn live_with_suggestions(policy: &str, enter: EnterMode) -> Rig {
    let mut rig = Rig::with_suggestions();
    rig.live_on(policy, enter);
    rig
}

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(key)
    }
}

fn shift(key: Key) -> KeyEvent {
    KeyEvent {
        shift: true,
        ..KeyEvent::plain(key)
    }
}

/// While live conversion shows converted text, the list of suggestions
/// works as it does without it: the same list, the same keys, Escape back
/// to the live composition as it was, a commit learned for the
/// suggestion's whole reading.
#[test]
fn the_list_of_suggestions_works_in_a_live_composition() {
    let mut rig = live_with_suggestions(EAGER, EnterMode::Shown);
    rig.type_keys("niho");
    assert!(rig.machine.is_live());
    assert!(rig.take_calls().contains(&insert("o")));
    let shown = rig.preedit();
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    assert_eq!(rig.machine.suggestions().unwrap().removable, [true, true]);

    // Tab enters at the top and moves down; the composition shows the
    // selected entry.
    rig.key(Key::Tab);
    assert_eq!(listed(&rig), ["[日本]", "日本語"]);
    assert_eq!(rig.preedit(), "日本");
    rig.key(Key::Tab);
    assert_eq!(listed(&rig), ["日本", "[日本語]"]);
    // Escape: back to the live composition as it was, list and all.
    rig.key(Key::Escape);
    assert!(rig.machine.is_live());
    assert_eq!(rig.preedit(), shown);
    assert_eq!(listed(&rig), ["日本", "日本語"]);

    // Typing on is live, and narrows the list.
    rig.type_keys("ng");
    assert!(rig.machine.is_live());
    assert_eq!(listed(&rig), ["日本語"]);
    rig.key(Key::Down);
    assert_eq!(listed(&rig), ["[日本語]"]);
    rig.take_calls();
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本語");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(rig.machine.suggestions().is_none());
    assert_eq!(rig.take_calls(), [Call::Commit("日本語".to_string())]);

    // The host took it for にほんご: suggested first from に, from the
    // history, in the next live composition.
    rig.type_keys("ni");
    assert!(rig.machine.is_live());
    assert_eq!(listed(&rig), ["日本語"]);
    assert_eq!(rig.machine.suggestions().unwrap().removable, [true]);
    rig.key(Key::Escape);
    assert_eq!(rig.machine.phase(), Phase::Idle);

    // A digit takes that entry.
    rig.document.clear();
    rig.type_keys("niho");
    assert_eq!(listed(&rig), ["日本語", "日本"]);
    rig.key(Key::Tab);
    rig.key(Key::Char('1'));
    assert_eq!(rig.document, "日本語");
    assert_eq!(rig.machine.phase(), Phase::Idle);

    // Typing on takes the selected entry and starts the next composition,
    // live again.
    rig.document.clear();
    rig.type_keys("niho");
    assert_eq!(listed(&rig), ["日本語", "日本"]);
    rig.key(Key::Tab);
    rig.key(Key::Tab);
    assert_eq!(rig.preedit(), "日本");
    rig.type_keys("wo");
    assert_eq!(rig.document, "日本");
    assert!(rig.machine.is_live());
    assert_eq!(rig.typing(), "を^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本を");

    // Moving the cursor off the end leaves the list; there is none while
    // it is inside the reading.
    rig.document.clear();
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Left);
    assert!(rig.machine.is_live());
    assert!(rig.machine.suggestions().is_none());
    rig.key(Key::End);
    assert!(!listed(&rig).is_empty());
    rig.key(Key::Escape);

    // Ctrl+Delete takes an entry off; with nothing left the list goes, and
    // the live composition shows again.
    rig.document.clear();
    rig.type_keys("ni");
    assert_eq!(listed(&rig), ["日本語", "日本"]);
    rig.key(Key::Tab);
    rig.key(Key::Tab);
    rig.press(ctrl(Key::Delete));
    assert_eq!(listed(&rig), ["[日本語]"]);
    rig.take_calls();
    rig.press(ctrl(Key::Delete));
    assert_eq!(
        rig.take_calls(),
        [Call::ForgetSuggestion(
            "にほんご".to_string(),
            "日本語".to_string()
        )]
    );
    assert!(rig.machine.suggestions().is_none());
    assert!(rig.machine.is_live());
    assert_eq!(rig.typing(), "に^");
    rig.key(Key::Escape);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.document, "");
}

/// A dictionary's word is taken off the list in a live composition too: the
/// selection moves to what is left, and the next keys do not bring it back.
#[test]
fn a_dictionary_word_is_taken_off_in_a_live_composition() {
    let mut rig = live_with_suggestions(EAGER, EnterMode::Shown);
    rig.type_keys("niho");
    let shown = rig.preedit();
    rig.key(Key::Tab);
    rig.take_calls();
    let shift_delete = KeyEvent {
        shift: true,
        ..KeyEvent::plain(Key::Delete)
    };
    rig.press(shift_delete);
    assert_eq!(
        rig.take_calls(),
        [Call::ForgetSuggestion(
            "にほん".to_string(),
            "日本".to_string()
        )]
    );
    assert_eq!(listed(&rig), ["[日本語]"]);
    assert_eq!(rig.preedit(), "日本語");
    rig.press(shift_delete);
    assert!(rig.machine.suggestions().is_none());
    assert!(rig.machine.is_live());
    assert_eq!(rig.preedit(), shown);
    rig.key(Key::Escape);
    rig.type_keys("niho");
    assert!(rig.machine.suggestions().is_none());
}

/// A display the host pushes between keys leaves the list as the user has
/// it: the entry selected stays selected, and the composition shows it.
#[test]
fn a_pushed_display_leaves_the_list_as_it_is() {
    let mut rig = live_with_suggestions("steady,burst=off,adapt=off,pause=150", EnterMode::Shown);
    rig.type_keys("nihonn");
    assert_eq!(rig.preedit(), "にほん");
    rig.key(Key::Tab);
    assert_eq!(listed(&rig), ["[日本語]"]);
    // The pause converts the word at the caret: pushed, and taken (the
    // composition under the list changes, the list does not).
    wait_for_push(&mut rig);
    assert_eq!(listed(&rig), ["[日本語]"]);
    assert_eq!(rig.preedit(), "日本語");
    // Escape shows what the pause made of the reading.
    rig.key(Key::Escape);
    assert!(rig.machine.is_live());
    assert_eq!(listed(&rig), ["日本語"]);
    assert_eq!(rig.preedit(), "日本");
    rig.key(Key::Tab);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本語");

    // An entry forgotten stays gone, though the host's push repeats the
    // list of its reply.
    rig.type_keys("nihonn");
    assert_eq!(rig.machine.suggestions().unwrap().removable, [true]);
    rig.key(Key::Tab);
    rig.press(ctrl(Key::Delete));
    assert!(rig.machine.suggestions().is_none());
    wait_for_push(&mut rig);
    assert!(rig.machine.suggestions().is_none(), "{:?}", listed(&rig));
    assert_eq!(rig.preedit(), "日本");
}

/// Polls until the host has pushed a display and the machine took it.
fn wait_for_push(rig: &mut Rig) {
    let displays = rig.machine.stats().displays;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while rig.machine.stats().displays == displays {
        assert!(std::time::Instant::now() < deadline, "nothing was pushed");
        let out = rig.machine.poll(&mut rig.engine);
        rig.apply(&out);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// No list in a live composition where there is none in an ordinary one:
/// in a private field, in katakana, in a Latin word.
#[test]
fn a_live_composition_shows_no_list_where_an_ordinary_one_shows_none() {
    let mut rig = live_with_suggestions(EAGER, EnterMode::Shown);
    rig.type_keys("niho");
    assert!(!listed(&rig).is_empty());
    rig.key(Key::Escape);

    // A Latin word.
    rig.type_keys("Niho");
    assert!(rig.machine.is_live());
    assert!(rig.machine.suggestions().is_none());
    rig.key(Key::Escape);

    // A private field: no live conversion either (the host is in secure
    // input), and no list.
    let out = rig.machine.enter(Policy::Private, &mut rig.engine);
    rig.apply(&out);
    rig.type_keys("niho");
    assert!(rig.machine.suggestions().is_none());
    rig.key(Key::Escape);
}

/// Kana input with live conversion on: each key sends its kana as the
/// edit, a sound mark is joined by the host to the kana before it, and the
/// text converts while it is typed.
#[test]
fn kana_input_types_live() {
    let kana = |key, kana| KeyEvent::kana(key, kana, false);
    let mut rig = live(EAGER, EnterMode::Shown);
    rig.machine.set_kana_input(true);
    // ね こ か ゛: ねこが.
    for (key, typed) in [(',', 'ね'), ('b', 'こ'), ('t', 'か'), ('@', '゛')] {
        rig.press(kana(key, typed));
    }
    assert!(rig.machine.is_live());
    let edits: Vec<Call> = rig
        .take_calls()
        .into_iter()
        .filter(|call| matches!(call, Call::Edit(_)))
        .collect();
    assert_eq!(
        edits,
        [insert("ね"), insert("こ"), insert("か"), insert("゛")]
    );
    assert_eq!(rig.typing(), "猫が^");
    // Shift never starts a Latin word in kana input.
    rig.press(KeyEvent::kana('T', 'カ', true));
    assert_eq!(rig.take_calls(), [insert("カ")]);
    rig.key(Key::Backspace);
    rig.take_calls();
    // さ か な を: 魚を.
    for (key, typed) in [('x', 'さ'), ('t', 'か'), ('u', 'な')] {
        rig.press(kana(key, typed));
    }
    rig.press(KeyEvent::kana('0', 'を', true));
    assert_eq!(rig.typing(), "猫が魚を^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚を");
}

/// A phrase the model was unsure of is drawn in a style of its own, and
/// the jump key (Ctrl+. in the presets) goes to it with its candidates
/// open: what is shown selected, the model's choice next. Without a mark
/// the key does nothing. (Marks come from the model, which this host does
/// not have: the spy marks 魚 in what the host sends.)
#[test]
fn the_jump_key_opens_the_list_of_the_phrase_the_model_was_unsure_of() {
    use tsubame_frontend::SpanStyle;

    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekogasakana");
    assert_eq!(rig.preedit(), "猫|が|魚");
    // Nothing marked: the key leaves the composition as it is.
    let out = rig.press(ctrl(Key::Char('.')));
    assert!(out.eaten);
    assert!(rig.machine.is_live());
    assert_eq!(rig.preedit(), "猫|が|魚");
    rig.key(Key::Escape);

    rig.engine.unsure = Some("魚".to_string());
    rig.type_keys("nekogasakana");
    let styles: Vec<(String, SpanStyle)> = rig
        .machine
        .preedit()
        .unwrap()
        .spans
        .iter()
        .map(|span| (span.text.clone(), span.style))
        .collect();
    assert_eq!(
        styles,
        [
            ("猫".to_string(), SpanStyle::Converted),
            // (Text the same as its reading is drawn as input.)
            ("が".to_string(), SpanStyle::Input),
            ("魚".to_string(), SpanStyle::Unsure),
        ]
    );

    rig.press(ctrl(Key::Char('.')));
    assert_eq!(rig.machine.phase(), Phase::Converting);
    assert_eq!(rig.preedit(), "猫が|[魚]");
    let page = rig.machine.candidates().expect("the list is open");
    assert_eq!(page.items[page.selected], "魚");
    assert_eq!(page.items[page.selected + 1], "肴");
    assert_eq!(rig.machine.stats().unsure_jumps, 1);
    // Escape closes the list, and again goes back to typing; the key
    // goes there once more.
    rig.key(Key::Escape);
    assert!(rig.machine.candidates().is_none());
    rig.key(Key::Escape);
    assert!(rig.machine.is_live());
    rig.press(ctrl(Key::Char('.')));
    assert_eq!(rig.preedit(), "猫が|[魚]");
    // The model's choice is taken like any other.
    rig.key(Key::Down);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が肴");
}

/// A phrase the model changed is drawn with a mark of its own while the
/// user types and after Space, as long as it shows what the model wrote;
/// in its list the model's candidate is known, also while the user looks
/// at the others. (Changes come from the model, which this host does not
/// have: the spy marks 猫 in what the host sends.)
#[test]
fn what_the_model_changed_is_marked_in_the_text_and_in_the_list() {
    use tsubame_frontend::SpanStyle;

    let mut rig = live(EAGER, EnterMode::Shown);
    rig.type_keys("nekogasakana");
    assert_eq!(rig.machine.model_changed(), Some(vec![false, false, false]));
    rig.key(Key::Escape);

    rig.engine.model_changed = Some("猫".to_string());
    rig.type_keys("nekogasakana");
    assert_eq!(rig.preedit(), "猫|が|魚");
    assert_eq!(rig.machine.model_changed(), Some(vec![true, false, false]));
    // Its style is a converted phrase's.
    let styles: Vec<SpanStyle> = rig
        .machine
        .preedit()
        .unwrap()
        .spans
        .iter()
        .map(|span| span.style)
        .collect();
    assert_eq!(
        styles,
        [SpanStyle::Converted, SpanStyle::Input, SpanStyle::Converted]
    );

    // After Space: the phrase that holds it, focused or not.
    rig.key(Key::Space);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    assert_eq!(rig.preedit(), "[猫が]|魚");
    assert_eq!(rig.machine.model_changed(), Some(vec![true, false]));
    assert_eq!(rig.machine.model_candidate(), None, "no list is open");
    // Space again opens the list on the next candidate: the text is
    // another one now, and the list says which was the model's.
    rig.key(Key::Space);
    let page = rig.machine.candidates().expect("the list is open");
    let model = rig
        .machine
        .model_candidate()
        .expect("the model's is listed");
    assert_eq!(page.items[model], "猫が");
    assert_ne!(page.selected, model);
    assert_eq!(rig.machine.model_changed(), Some(vec![false, false]));
    // Back to it.
    rig.key(Key::Up);
    let page = rig.machine.candidates().unwrap();
    assert_eq!(page.selected, model);
    assert_eq!(rig.machine.model_changed(), Some(vec![true, false]));
    assert_eq!(rig.machine.model_candidate(), Some(model));
    // The next phrase, which the model did not change, has none.
    rig.key(Key::Escape);
    rig.key(Key::Right);
    assert_eq!(rig.preedit(), "猫が|[魚]");
    assert_eq!(rig.machine.model_changed(), Some(vec![true, false]));
    rig.key(Key::Space);
    assert!(rig.machine.candidates().is_some());
    assert_eq!(rig.machine.model_candidate(), None);
    rig.key(Key::Escape);
    // Edges of the pieces the model wrote keep its text; others do not.
    rig.key(Key::Left);
    rig.press(shift(Key::Left));
    assert_eq!(rig.preedit(), "[猫]|が|魚");
    assert_eq!(
        rig.machine.model_changed().map(|marks| marks[0]),
        Some(true)
    );
    rig.press(shift(Key::Right));
    rig.press(shift(Key::Right));
    assert_eq!(
        rig.machine.model_changed().map(|marks| marks[0]),
        Some(false)
    );
    rig.key(Key::Enter);
    assert!(rig.machine.model_changed().is_none());
}
