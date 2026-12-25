//! Character widths, Latin words inside Japanese text, editing inside the
//! composition, and taking a commit back: typed through a real engine
//! host.

mod common;

use common::{Call, Rig};
use tsubame_frontend::{Key, KeyEvent, Phase};

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(key)
    }
}

// -- Widths -------------------------------------------------------------------

#[test]
fn symbols_are_typed_full_width() {
    let mut rig = Rig::new();
    rig.type_keys("neko?!");
    assert_eq!(rig.preedit(), "ねこ？！");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこ？！");

    // Every symbol key of the keyboard. The seven the romaji table has
    // rules for keep them.
    rig.document.clear();
    rig.type_keys("!\"#$%&'()*+:;<=>?@\\^_`{|}");
    rig.key(Key::Enter);
    assert_eq!(
        rig.document,
        "！”＃＄％＆’（）＊＋：；＜＝＞？＠￥＾＿｀｛｜｝"
    );
    rig.document.clear();
    rig.type_keys("-,.[]/~");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ー、。「」・〜");
}

#[test]
fn a_symbol_ends_the_syllable_before_it_and_survives_conversion() {
    let mut rig = Rig::new();
    // The n becomes ん when the symbol arrives, as with any other key.
    rig.type_keys("nihon?");
    assert_eq!(rig.preedit(), "にほん？");
    rig.key(Key::Space);
    assert_eq!(rig.preedit().replace(['[', ']', '|'], ""), "日本？");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本？");
}

#[test]
fn the_alphanumeric_keys_write_the_symbol_that_was_typed() {
    let mut rig = Rig::new();
    rig.type_keys("neko?");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[neko?]");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｎｅｋｏ？]");
    // Half-width katakana, and the symbol with them.
    rig.key(Key::HalfKatakana);
    assert_eq!(rig.preedit(), "[ﾈｺ?]");
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[ねこ？]");
}

#[test]
fn digits_are_shown_full_width_and_converted_as_typed() {
    let mut rig = Rig::new();
    rig.type_keys("2024nihon");
    assert_eq!(rig.preedit(), "２０２４にほn");
    // The engine has the digits as they were typed, and what it converts
    // has them that way.
    rig.key(Key::Space);
    assert_eq!(rig.preedit().replace(['[', ']', '|'], ""), "2024日本");
    rig.key(Key::Escape);
    assert_eq!(rig.preedit(), "２０２４にほn");
    // Not converted: committed as shown.
    rig.key(Key::Enter);
    assert_eq!(rig.document, "２０２４にほん");
    let calls = rig.take_calls();
    assert_eq!(
        calls.last(),
        Some(&Call::Commit("２０２４にほん".to_string()))
    );
}

#[test]
fn digits_alone_offer_both_widths() {
    let mut rig = Rig::new();
    rig.type_keys("123");
    assert_eq!(rig.preedit(), "１２３");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[123]");
    rig.key(Key::Space);
    let all = rig.all_candidates();
    assert!(all.contains(&"123".to_string()));
    assert!(all.contains(&"１２３".to_string()));
    rig.key(Key::Escape);
    rig.key(Key::Escape);
    // The kana keys keep them as shown; the half-width keys narrow them.
    rig.key(Key::Katakana);
    assert_eq!(rig.preedit(), "[１２３]");
    rig.key(Key::HalfKatakana);
    assert_eq!(rig.preedit(), "[123]");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[１２３]");
}

#[test]
fn space_is_full_width_and_shift_space_is_the_applications() {
    let mut rig = Rig::new();
    let out = rig.key(Key::Space);
    assert!(out.eaten);
    assert_eq!(rig.document, "\u{3000}");
    let out = rig.press(KeyEvent::shifted(Key::Space));
    assert!(!out.eaten);
    assert_eq!(rig.document, "\u{3000} ");
}

// -- Latin words --------------------------------------------------------------

#[test]
fn a_capital_letter_starts_a_latin_word() {
    let mut rig = Rig::new();
    rig.type_keys("Windows");
    assert_eq!(rig.preedit(), "Windows");
    // Nothing was asked of the host for it.
    assert!(
        rig.take_calls()
            .iter()
            .all(|call| !matches!(call, Call::Input(_)))
    );
    rig.key(Key::Enter);
    assert_eq!(rig.document, "Windows");
    let calls = rig.take_calls();
    assert!(calls.contains(&Call::SetReading("Windows".to_string())));
    assert_eq!(calls.last(), Some(&Call::Commit("Windows".to_string())));
}

#[test]
fn a_latin_word_in_the_middle_of_a_sentence_is_converted_with_it() {
    let mut rig = Rig::new();
    rig.type_keys("nekoto");
    rig.type_keys("Windows11");
    // Digits, and symbols, are part of the word.
    assert_eq!(rig.preedit(), "ねことWindows11");
    rig.key(Key::Space);
    let text = rig.preedit().replace(['[', ']', '|'], "");
    assert!(text.ends_with("Windows11"), "{text}");
    assert!(text.starts_with("猫と"), "{text}");
    rig.key(Key::Enter);
    assert_eq!(rig.document, text);
}

#[test]
fn a_pending_key_is_settled_before_the_word() {
    let mut rig = Rig::new();
    rig.type_keys("hon");
    assert_eq!(rig.preedit(), "ほn");
    rig.type_keys("Wi-Fi");
    assert_eq!(rig.preedit(), "ほんWi-Fi");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ほんWi-Fi");
}

#[test]
fn after_an_abbreviation_small_letters_are_kana_again() {
    let mut rig = Rig::new();
    // Two capitals or more, then a small letter: `PCを`.
    rig.type_keys("PCwotaberu");
    assert_eq!(rig.preedit(), "PCをたべる");
    rig.key(Key::Space);
    assert_eq!(rig.preedit().replace(['[', ']', '|'], ""), "PCを食べる");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "PCを食べる");

    // One capital: the word goes on (`Word`), also over a second capital
    // further in (`JavaScript`).
    rig.document.clear();
    rig.type_keys("JavaScript");
    assert_eq!(rig.preedit(), "JavaScript");
    rig.key(Key::Enter);
    // The word ended with the composition.
    rig.type_keys("ka");
    assert_eq!(rig.preedit(), "か");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "JavaScriptか");
}

#[test]
fn backspace_in_a_latin_word_and_out_of_it() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.type_keys("Wo");
    assert_eq!(rig.preedit(), "ねこWo");
    rig.key(Key::Backspace);
    rig.type_keys("i");
    assert_eq!(rig.preedit(), "ねこWi");
    // Deleted to where it started: kana again.
    rig.key(Key::Backspace);
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "ねこ");
    rig.type_keys("wo");
    assert_eq!(rig.preedit(), "ねこを");
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "ねこ");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこ");

    // A word that is deleted whole leaves nothing behind, here or on the
    // host.
    rig.type_keys("W");
    rig.key(Key::Backspace);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    rig.type_keys("ka");
    assert_eq!(rig.preedit(), "か");
}

#[test]
fn the_alphanumeric_keys_know_the_keys_of_a_latin_word() {
    let mut rig = Rig::new();
    rig.type_keys("nekoWord");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｎｅｋｏＷｏｒｄ]");
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[ねこWord]");
}

// -- The cursor ---------------------------------------------------------------

#[test]
fn the_cursor_moves_and_keys_are_typed_where_it_is() {
    let mut rig = Rig::new();
    rig.type_keys("nekosakana");
    assert_eq!(rig.typing(), "ねこさかな^");
    for _ in 0..3 {
        rig.key(Key::Left);
    }
    assert_eq!(rig.typing(), "ねこ^さかな");
    rig.type_keys("ga");
    assert_eq!(rig.typing(), "ねこが^さかな");
    // A syllable is put together where the cursor is.
    rig.type_keys("k");
    assert_eq!(rig.typing(), "ねこがk^さかな");
    rig.type_keys("yo");
    assert_eq!(rig.typing(), "ねこがきょ^さかな");
    rig.key(Key::Home);
    assert_eq!(rig.typing(), "^ねこがきょさかな");
    rig.key(Key::Right);
    assert_eq!(rig.typing(), "ね^こがきょさかな");
    rig.key(Key::End);
    assert_eq!(rig.typing(), "ねこがきょさかな^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこがきょさかな");
    let calls = rig.take_calls();
    assert_eq!(
        calls.last(),
        Some(&Call::Commit("ねこがきょさかな".to_string()))
    );
}

#[test]
fn backspace_and_delete_work_on_either_side_of_the_cursor() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakana");
    for _ in 0..3 {
        rig.key(Key::Left);
    }
    rig.key(Key::Backspace);
    assert_eq!(rig.typing(), "ねこ^さかな");
    rig.key(Key::Delete);
    assert_eq!(rig.typing(), "ねこ^かな");
    // At the start Backspace has nothing to delete, at the end Delete.
    rig.key(Key::Home);
    let out = rig.key(Key::Backspace);
    assert!(out.eaten && !out.changed);
    rig.key(Key::End);
    let out = rig.key(Key::Delete);
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.typing(), "ねこかな^");

    // Deleting everything ends the composition, from either side.
    rig.key(Key::Home);
    for _ in 0..4 {
        assert_eq!(rig.machine.phase(), Phase::Composing);
        rig.key(Key::Delete);
    }
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.document, "");
    // The host starts the next composition from nothing.
    rig.type_keys("inu");
    assert_eq!(rig.typing(), "いぬ^");
}

#[test]
fn a_pending_key_is_settled_when_the_cursor_leaves_it() {
    let mut rig = Rig::new();
    rig.type_keys("hon");
    assert_eq!(rig.typing(), "ほn^");
    rig.key(Key::Left);
    assert_eq!(rig.typing(), "ほ^ん");
    rig.key(Key::End);
    rig.type_keys("ya");
    assert_eq!(rig.typing(), "ほんや^");
}

#[test]
fn what_is_behind_the_cursor_is_converted_too() {
    let mut rig = Rig::new();
    rig.type_keys("gasakana");
    rig.key(Key::Home);
    rig.type_keys("neko");
    assert_eq!(rig.typing(), "ねこ^がさかな");
    rig.key(Key::Space);
    assert_eq!(rig.preedit().replace(['[', ']', '|'], ""), "猫が魚");
    // Back from the conversion the cursor is at the end.
    rig.key(Key::Escape);
    assert_eq!(rig.typing(), "ねこがさかな^");
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚");
}

#[test]
fn the_function_keys_know_the_keys_on_both_sides_of_the_cursor() {
    let mut rig = Rig::new();
    rig.type_keys("kyosakana");
    rig.key(Key::Home);
    rig.key(Key::Right);
    // Between the two kana of one syllable: nothing is lost by being
    // there.
    assert_eq!(rig.typing(), "き^ょさかな");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[kyosakana]");
    rig.key(Key::Escape);
    // Typing there separates them; their keys are no longer known.
    rig.key(Key::Home);
    rig.key(Key::Right);
    rig.type_keys("ta");
    assert_eq!(rig.typing(), "きた^ょさかな");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[きtaょsakana]");
}

#[test]
fn moving_the_cursor_ends_a_latin_word() {
    let mut rig = Rig::new();
    rig.type_keys("Word");
    rig.key(Key::Left);
    rig.key(Key::Right);
    rig.type_keys("ka");
    assert_eq!(rig.typing(), "Wordか^");
    // And a word can be typed in the middle.
    rig.key(Key::Home);
    rig.type_keys("My");
    assert_eq!(rig.typing(), "My^Wordか");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "MyWordか");
}

#[test]
fn the_digits_keep_their_width_wherever_the_cursor_is() {
    let mut rig = Rig::new();
    rig.type_keys("Windows11");
    rig.key(Key::Left);
    assert_eq!(rig.typing(), "Windows1^1");
    rig.key(Key::Escape);
    rig.type_keys("2024");
    rig.key(Key::Left);
    rig.key(Key::Left);
    assert_eq!(rig.typing(), "２０^２４");
}

// -- Taking a commit back -----------------------------------------------------

#[test]
fn ctrl_backspace_makes_the_commit_a_conversion_again() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakana");
    rig.key(Key::Space);
    rig.key(Key::Right);
    rig.key(Key::Space);
    rig.key(Key::Space);
    let shown = rig.preedit();
    rig.key(Key::Enter);
    let committed = rig.document.clone();
    assert!(!committed.is_empty());
    assert_eq!(rig.machine.phase(), Phase::Idle);
    rig.take_calls();

    let out = rig.press(ctrl(Key::Backspace));
    assert!(out.eaten);
    assert_eq!(out.retract.as_deref(), Some(committed.as_str()));
    assert_eq!(rig.document, "");
    assert_eq!(rig.machine.phase(), Phase::Converting);
    assert_eq!(rig.preedit(), shown);
    // The host took it back as well.
    assert!(rig.take_calls().contains(&Call::UndoCommit));
    assert_eq!(rig.machine.stats().commits_undone, 1);
    assert_eq!(rig.machine.stats().retractions, 1);

    // It is a conversion like any other: another choice, then Enter.
    rig.key(Key::Left);
    rig.key(Key::Katakana);
    rig.key(Key::Enter);
    assert!(rig.document.starts_with("ネコガ"), "{}", rig.document);
    let calls = rig.take_calls();
    // The host was given the reading again before it heard of the commit.
    assert!(calls.contains(&Call::SetReading("ねこがさかな".to_string())));
    assert_eq!(calls.last(), Some(&Call::Commit(rig.document.clone())));
}

#[test]
fn ctrl_backspace_gives_back_what_was_typed() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこ");
    rig.press(ctrl(Key::Backspace));
    assert_eq!(rig.document, "");
    assert_eq!(rig.typing(), "ねこ^");
    rig.type_keys("ga");
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が");
}

#[test]
fn only_the_very_next_key_takes_a_commit_back() {
    let mut rig = Rig::new();
    // Nothing committed yet: the key is the application's.
    assert!(!rig.press(ctrl(Key::Backspace)).eaten);

    rig.type_keys("neko");
    rig.key(Key::Enter);
    // A key in between, whoever gets it.
    rig.key(Key::Left);
    assert!(!rig.press(ctrl(Key::Backspace)).eaten);

    rig.type_keys("neko");
    rig.key(Key::Enter);
    rig.key(Key::Space);
    assert!(!rig.press(ctrl(Key::Backspace)).eaten);

    // A modifier on its own is not a key in between.
    rig.type_keys("neko");
    rig.key(Key::Enter);
    rig.key(Key::Modifier);
    assert!(rig.press(ctrl(Key::Backspace)).eaten);
    rig.key(Key::Escape);

    // Twice in a row: the second is the application's.
    rig.type_keys("neko");
    rig.key(Key::Enter);
    assert!(rig.press(ctrl(Key::Backspace)).eaten);
    rig.key(Key::Enter);
    assert!(rig.press(ctrl(Key::Backspace)).eaten);
    rig.key(Key::Escape);
    assert!(!rig.press(ctrl(Key::Backspace)).eaten);
}

#[test]
fn a_document_that_has_changed_keeps_the_commit() {
    let mut rig = Rig::new();
    rig.type_keys("nekoga");
    rig.key(Key::Space);
    rig.key(Key::Enter);
    let committed = rig.document.clone();
    // Something else changed the text without a key (a paste with the
    // mouse, the application itself).
    rig.document.push('x');
    rig.take_calls();
    let out = rig.press(ctrl(Key::Backspace));
    assert!(out.eaten);
    assert_eq!(rig.document, format!("{committed}x"));
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.preedit(), "");
    // The host hears of the commit again: the text is in the document.
    let calls = rig.take_calls();
    assert_eq!(calls.last(), Some(&Call::Commit(committed)));
}
