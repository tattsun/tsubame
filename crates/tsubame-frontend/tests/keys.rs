//! The everyday keys: what F6 to F10, Escape, Tab, Enter and the space bar
//! do at each stage. The table in `docs/windows-testing.md` is written
//! from these tests.

mod common;

use common::{Call, Rig};
use tsubame_frontend::{Key, KeyEvent, Phase, RawKey, translate};

#[test]
fn f6_to_f10_write_the_composition_out() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.take_calls();
    rig.key(Key::Katakana);
    assert_eq!(rig.preedit(), "[ネコ]");
    rig.key(Key::HalfKatakana);
    assert_eq!(rig.preedit(), "[ﾈｺ]");
    // F9: full-width letters, as typed, then capitals, then capitalised.
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｎｅｋｏ]");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ＮＥＫＯ]");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[Ｎｅｋｏ]");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｎｅｋｏ]");
    // F10: the same in ordinary letters.
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[neko]");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[NEKO]");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[Neko]");
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[ねこ]");
    // None of it needed the engine.
    assert_eq!(rig.take_calls(), []);
    assert!(rig.machine.candidates().is_none());
    rig.key(Key::HalfAlphanumeric);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "neko");
    assert_eq!(rig.take_calls(), [Call::Commit("neko".to_string())]);
}

#[test]
fn the_letters_are_the_keys_that_were_typed() {
    let mut rig = Rig::new();
    // し can be typed two ways, and a final n is ん.
    rig.type_keys("sinbun");
    assert_eq!(rig.preedit(), "しんぶn");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[sinbun]");
    rig.key(Key::Escape);
    assert_eq!(rig.preedit(), "しんぶn");
    rig.key(Key::Escape);

    rig.type_keys("shinbunn");
    assert_eq!(rig.preedit(), "しんぶん");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[shinbunn]");
    rig.key(Key::Escape);
    rig.key(Key::Escape);

    // Deleting takes the keys of what was deleted along.
    rig.type_keys("nekoga");
    rig.key(Key::Backspace);
    rig.type_keys("wo");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｎｅｋｏｗｏ]");
    rig.key(Key::Escape);
    rig.key(Key::Escape);

    // A capital starts a Latin run, which already shows the keys as
    // typed: the key steps on from there.
    rig.type_keys("Tokyo");
    assert_eq!(rig.preedit(), "Tokyo");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[TOKYO]");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[Tokyo]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "Tokyo");
}

/// Laughter (TSU-112): repeated `w` is letters as typed, the width every
/// letter has in a composition, shown so while typing and committed so.
/// F9 and F10 write the keys out as they do for any keys.
#[test]
fn laughter_is_letters_and_f9_f10_write_it_out() {
    let mut rig = Rig::new();
    // One `w` is a pending key as typed; the second makes the run, which
    // is full-width.
    rig.type_keys("nekow");
    assert_eq!(rig.preedit(), "ねこw");
    rig.type_keys("w");
    assert_eq!(rig.preedit(), "ねこｗｗ");
    rig.type_keys("w");
    assert_eq!(rig.preedit(), "ねこｗｗｗ");
    // F9 and F10 write the keys: full-width and half-width.
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｎｅｋｏｗｗｗ]");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[nekowww]");
    // F6 to F8 write the kana, and keep the letters (F8 in half-width).
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[ねこｗｗｗ]");
    rig.key(Key::Katakana);
    assert_eq!(rig.preedit(), "[ネコｗｗｗ]");
    rig.key(Key::HalfKatakana);
    assert_eq!(rig.preedit(), "[ﾈｺwww]");
    rig.key(Key::Escape);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこｗｗｗ");

    // The laughter alone, and before punctuation.
    rig.type_keys("ww");
    assert_eq!(rig.preedit(), "ｗｗ");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[ww]");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[WW]");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[Ww]");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｗｗ]");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ＷＷ]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこｗｗｗＷＷ");
    rig.type_keys("ww.");
    assert_eq!(rig.preedit(), "ｗｗ。");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこｗｗｗＷＷｗｗ。");

    // Converted: the letters stay as they are, the words convert.
    rig.document.clear();
    rig.type_keys("nekogawww");
    rig.key(Key::Space);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    let shown: String = rig.preedit().replace(['[', ']', '|'], "");
    assert_eq!(shown, "猫がｗｗｗ");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫がｗｗｗ");

    // A doubled consonant is a small tsu as ever, and a single `w` is a
    // letter as typed, like every other.
    rig.document.clear();
    rig.type_keys("wwa");
    assert_eq!(rig.preedit(), "っわ");
    rig.key(Key::Enter);
    rig.type_keys("kusaw");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "っわくさw");

    // Backspace takes one letter off; one `w` left is a pending key again.
    rig.document.clear();
    rig.type_keys("www");
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "ｗｗ");
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "w");
    rig.type_keys("a");
    assert_eq!(rig.preedit(), "わ");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "わ");
}

#[test]
fn keys_that_are_no_longer_known_fall_back_to_the_kana() {
    let mut rig = Rig::new();
    // Two kana from one syllable; one of them deleted.
    rig.type_keys("kya");
    assert_eq!(rig.preedit(), "きゃ");
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "き");
    rig.type_keys("ta");
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[きta]");
}

#[test]
fn in_a_conversion_the_function_keys_write_the_focused_phrase() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    rig.key(Key::Right);
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "猫が|[sakanawo]");
    rig.key(Key::Left);
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｎｅｋｏｇａ]|sakanawo");
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[ねこが]|sakanawo");
    // What they wrote is a candidate like the others afterwards.
    rig.key(Key::Space);
    let all = rig.all_candidates();
    assert!(all.contains(&"ｎｅｋｏｇａ".to_string()));
    rig.key(Key::Enter);
    assert!(rig.document.ends_with("sakanawo"));
}

#[test]
fn muhenkan_steps_through_the_kana() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    // What is typed is hiragana already, so the first press moves on.
    rig.key(Key::NonConvert);
    assert_eq!(rig.preedit(), "[ネコ]");
    rig.key(Key::NonConvert);
    assert_eq!(rig.preedit(), "[ﾈｺ]");
    rig.key(Key::NonConvert);
    assert_eq!(rig.preedit(), "[ねこ]");
    rig.key(Key::NonConvert);
    assert_eq!(rig.preedit(), "[ネコ]");
    // From a conversion: the kana first.
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]");
    rig.key(Key::NonConvert);
    assert_eq!(rig.preedit(), "[ねこ]");
}

#[test]
fn escape_goes_back_one_step_at_a_time() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    rig.key(Key::Right);
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert!(rig.machine.candidates().is_some());
    assert_ne!(rig.preedit(), "猫が|[魚を]");
    rig.take_calls();

    // 1: the list closes, and the phrase is as it was before it opened.
    let out = rig.key(Key::Escape);
    assert!(out.eaten && out.changed && out.commit.is_none());
    assert!(rig.machine.candidates().is_none());
    assert_eq!(rig.preedit(), "猫が|[魚を]");
    // 2: the conversion is given up; the kana are back.
    rig.key(Key::Escape);
    assert_eq!(rig.preedit(), "ねこがさかなを");
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert_eq!(rig.take_calls(), [], "the host is not involved so far");
    // 3: the composition is dropped.
    rig.key(Key::Escape);
    assert_eq!(rig.preedit(), "");
    assert_eq!(rig.take_calls(), [Call::Cancel]);
    // 4: and then Escape is the application's.
    assert!(!rig.key(Key::Escape).eaten);
    assert_eq!(rig.document, "");
}

#[test]
fn escape_keeps_a_choice_made_before_the_list_was_opened_again() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    rig.key(Key::Char('2'));
    assert_eq!(rig.preedit(), "[ネコ]");
    assert!(rig.machine.candidates().is_none());
    // Opened again and walked on, then Escape: back to the choice.
    rig.key(Key::Down);
    assert_ne!(rig.preedit(), "[ネコ]");
    rig.key(Key::Escape);
    assert_eq!(rig.preedit(), "[ネコ]");
}

#[test]
fn enter_commits_everything_that_is_displayed_at_every_stage() {
    // While typing: the kana.
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこ");

    // Converted, list closed.
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚を");

    // List open on a phrase in the middle: every phrase, not just that one.
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawotaberu");
    rig.key(Key::Space);
    rig.key(Key::Right);
    rig.key(Key::Space);
    assert!(rig.machine.candidates().is_some());
    let out = rig.key(Key::Enter);
    assert_eq!(out.commit.as_deref(), Some("猫が肴を食べる"));
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(rig.machine.candidates().is_none());
    // Nothing composed: Enter is the application's.
    assert!(!rig.key(Key::Enter).eaten);
}

#[test]
fn tab_and_the_arrows_walk_the_candidates() {
    let mut rig = Rig::new();
    rig.type_keys("nihongo");
    rig.key(Key::Space);
    rig.key(Key::Tab);
    let total = rig.page().total;
    assert!(total >= 5);
    assert_eq!(rig.page().position, 2);
    rig.key(Key::Tab);
    assert_eq!(rig.page().position, 3);
    rig.press(KeyEvent::shifted(Key::Tab));
    assert_eq!(rig.page().position, 2);
    rig.key(Key::Down);
    assert_eq!(rig.page().position, 3);
    rig.key(Key::Up);
    rig.key(Key::Up);
    assert_eq!(rig.page().position, 1);
    rig.key(Key::Up);
    assert_eq!(rig.page().position, total, "wraps");
    rig.key(Key::Space);
    assert_eq!(rig.page().position, 1);
    // While typing there is nothing for Tab to pick from.
    let mut rig = Rig::new();
    rig.type_keys("ne");
    let out = rig.key(Key::Tab);
    assert!(out.eaten && !out.changed);
}

#[test]
fn the_space_bar_types_a_full_width_space_in_japanese_input() {
    let mut rig = Rig::new();
    rig.take_calls();
    let out = rig.key(Key::Space);
    assert!(out.eaten);
    assert_eq!(out.commit.as_deref(), Some("\u{3000}"));
    assert_eq!(rig.machine.phase(), Phase::Idle);
    // The engine has no part in it.
    assert_eq!(rig.take_calls(), []);
    // Shift+Space is left to the application: the ordinary space.
    assert!(!rig.press(KeyEvent::shifted(Key::Space)).eaten);
    assert_eq!(rig.document, "\u{3000} ");
    // In direct input the space bar is not ours.
    rig.key(Key::ModeOff);
    assert!(!rig.key(Key::Space).eaten);
    rig.key(Key::ModeOn);
    // Without an engine the user is typing direct input, spaces included.
    rig.kill_host();
    rig.key(Key::Char('a'));
    assert!(!rig.machine.engine_available());
    assert!(!rig.key(Key::Space).eaten);
    assert_eq!(rig.document, "\u{3000}  a ");
}

#[test]
fn ctrl_shortcuts_stand_in_for_the_function_keys() {
    let ctrl = |letter: u8| {
        translate(RawKey {
            vk: u32::from(letter),
            shift: false,
            ctrl: true,
            alt: false,
            character: Some(char::from(letter).to_ascii_lowercase()),
            kana: None,
        })
    };
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.press(ctrl(b'I'));
    assert_eq!(rig.preedit(), "[ネコ]");
    rig.press(ctrl(b'O'));
    assert_eq!(rig.preedit(), "[ﾈｺ]");
    rig.press(ctrl(b'P'));
    assert_eq!(rig.preedit(), "[ｎｅｋｏ]");
    rig.press(ctrl(b'T'));
    assert_eq!(rig.preedit(), "[neko]");
    rig.press(ctrl(b'U'));
    assert_eq!(rig.preedit(), "[ねこ]");
    // Ctrl+H is Backspace, Ctrl+M is Enter.
    rig.press(ctrl(b'H'));
    assert_eq!(rig.preedit(), "ねこ");
    rig.press(ctrl(b'H'));
    assert_eq!(rig.preedit(), "ね");
    rig.press(ctrl(b'M'));
    assert_eq!(rig.document, "ね");
    // Other shortcuts do nothing to a composition and do not reach the
    // application while there is one.
    rig.type_keys("ne");
    let out = rig.press(ctrl(b'S'));
    assert!(out.eaten && !out.changed);
    rig.key(Key::Escape);
    // With nothing composed they are the application's, all of them.
    for letter in *b"HMUIOPTS" {
        assert!(!rig.press(ctrl(letter)).eaten);
    }
}
