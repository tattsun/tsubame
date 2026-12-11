//! Input modes, typed through a real engine host: the keys of Microsoft
//! IME's key template that switch them, and what each mode makes of what
//! is typed.

mod common;

use std::sync::Arc;

use common::{Call, Rig};
use tsubame_frontend::{InputMode, Key, KeyEvent, Keymap, Phase, Preset};

fn shifted(key: Key) -> KeyEvent {
    KeyEvent::shifted(key)
}

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(key)
    }
}

#[test]
fn katakana_mode_shows_and_commits_katakana_and_still_converts() {
    let mut rig = Rig::new();
    // Shift+カタカナ/ひらがな, which Windows reports as a key of its own.
    let out = rig.key(Key::KatakanaKey);
    assert!(out.eaten && out.mode_changed);
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    rig.type_keys("neko");
    assert_eq!(rig.typing(), "ネコ^");
    rig.take_calls();
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ネコ");
    // The mode spelled it, not the user: the host hears that the
    // composition is over and learns nothing from it.
    let calls = rig.take_calls();
    assert_eq!(calls.last(), Some(&Call::Cancel), "{calls:?}");
    assert!(!calls.iter().any(|call| matches!(call, Call::Commit(_))));

    // Space converts the reading, as in hiragana mode.
    rig.document.clear();
    rig.type_keys("neko");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫");
    // The mode stays until it is switched.
    rig.type_keys("ne");
    assert_eq!(rig.preedit(), "ネ");
    rig.key(Key::HiraganaKey);
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    assert_eq!(rig.preedit(), "ね");
}

#[test]
fn nonconvert_cycles_the_kana_modes_with_nothing_typed() {
    let mut rig = Rig::new();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let out = rig.key(Key::NonConvert);
        assert!(out.eaten && out.mode_changed);
        seen.push(rig.machine.input_mode());
    }
    assert_eq!(
        seen,
        [
            InputMode::FullKatakana,
            InputMode::HalfKatakana,
            InputMode::Hiragana
        ]
    );
    rig.key(Key::NonConvert);
    rig.key(Key::NonConvert);
    rig.type_keys("gakkou");
    // Half-width: the voiced mark is a character of its own, and the
    // cursor is counted in what is shown.
    assert_eq!(rig.typing(), "ｶﾞｯｺｳ^");
    rig.key(Key::Left);
    assert_eq!(rig.typing(), "ｶﾞｯｺ^ｳ");
    rig.key(Key::End);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ｶﾞｯｺｳ");
    // While typing, 無変換 still writes the composition in the next kind
    // of kana, as it always did.
    rig.key(Key::HiraganaKey);
    rig.type_keys("neko");
    rig.key(Key::NonConvert);
    assert_eq!(rig.preedit(), "[ネコ]");
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
}

#[test]
fn a_mode_switched_while_typing_applies_to_the_whole_composition() {
    let mut rig = Rig::new();
    rig.type_keys("kyou");
    assert_eq!(rig.preedit(), "きょう");
    let out = rig.key(Key::KatakanaKey);
    assert!(out.eaten && out.mode_changed && out.changed);
    assert_eq!(out.commit, None);
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert_eq!(rig.preedit(), "キョウ");
    rig.type_keys("ha");
    assert_eq!(rig.preedit(), "キョウハ");
    rig.key(Key::HiraganaKey);
    assert_eq!(rig.preedit(), "きょうは");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "きょうは");
}

#[test]
fn full_width_alphanumeric_types_the_keys_full_width() {
    let mut rig = Rig::new();
    // Shift+無変換: full-width alphanumeric, then half-width (direct
    // input), then full-width again.
    rig.press(shifted(Key::NonConvert));
    assert_eq!(rig.machine.input_mode(), InputMode::FullAlphanumeric);
    rig.type_keys("Win11?");
    assert_eq!(rig.typing(), "Ｗｉｎ１１？^");
    // Small letters after capitals stay letters: everything is a word.
    rig.type_keys("ok");
    assert_eq!(rig.preedit(), "Ｗｉｎ１１？ｏｋ");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "Ｗｉｎ１１？ｏｋ");
    rig.key(Key::Space);
    assert_eq!(rig.document, "Ｗｉｎ１１？ｏｋ\u{3000}");

    rig.document.clear();
    let out = rig.press(shifted(Key::NonConvert));
    assert!(out.mode_changed);
    assert!(
        !rig.machine.is_open(),
        "half-width alphanumeric is direct input"
    );
    rig.type_keys("ok");
    assert_eq!(rig.document, "ok");
    rig.press(shifted(Key::NonConvert));
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.input_mode(), InputMode::FullAlphanumeric);
}

#[test]
fn eisu_toggles_between_hiragana_and_direct_input() {
    let mut rig = Rig::new();
    rig.key(Key::KatakanaKey);
    rig.type_keys("neko");
    // Off: what was typed is committed first, as switching off does.
    let out = rig.key(Key::Eisu);
    assert!(out.eaten && out.mode_changed);
    assert_eq!(rig.document, "ネコ");
    assert!(!rig.machine.is_open());
    rig.type_keys("a");
    assert_eq!(rig.document, "ネコa");
    // On again: hiragana, whatever was on before.
    rig.key(Key::Eisu);
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    // From full-width alphanumeric it is hiragana too.
    rig.press(shifted(Key::NonConvert));
    rig.key(Key::Eisu);
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    assert!(rig.machine.is_open());
}

#[test]
fn switching_off_and_on_comes_back_to_the_mode_that_was_on() {
    let mut rig = Rig::new();
    rig.key(Key::KatakanaKey);
    rig.key(Key::ToggleMode);
    assert!(!rig.machine.is_open());
    rig.key(Key::ToggleMode);
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    // The mode keys switch Japanese input on from direct input.
    rig.key(Key::ToggleMode);
    let out = rig.key(Key::HiraganaKey);
    assert!(out.eaten && out.mode_changed);
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    rig.key(Key::ToggleMode);
    rig.key(Key::KatakanaKey);
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
}

#[test]
fn half_width_alphanumeric_set_from_outside_is_direct_input() {
    let mut rig = Rig::new();
    // An application asks for half-width alphanumeric input with Japanese
    // input on.
    let out = rig
        .machine
        .set_input_mode(InputMode::HalfAlphanumeric, &mut rig.engine);
    assert!(out.mode_changed && out.commit.is_none());
    assert!(rig.machine.is_open() && !rig.machine.typing_japanese());
    rig.type_keys("ok");
    assert_eq!(rig.document, "ok");
    // The ON key means typing Japanese.
    let out = rig.key(Key::ModeOn);
    assert!(out.eaten && out.mode_changed);
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    rig.type_keys("ne");
    assert_eq!(rig.preedit(), "ね");
    // Set from outside in the middle of a composition: it is committed.
    let out = rig
        .machine
        .set_input_mode(InputMode::HalfAlphanumeric, &mut rig.engine);
    rig.apply(&out);
    assert_eq!(rig.document, "okね");
    assert_eq!(rig.machine.phase(), Phase::Idle);
}

#[test]
fn caps_lock_is_the_systems_unless_ctrl_is_held() {
    let mut rig = Rig::new();
    assert!(!rig.key(Key::CapsLock).eaten);
    rig.type_keys("ne");
    assert!(!rig.key(Key::CapsLock).eaten, "not even while typing");
    assert!(!rig.press(shifted(Key::CapsLock)).eaten);
    assert_eq!(rig.preedit(), "ね");
    // Ctrl+Caps Lock is the ひらがな key of a keyboard without one.
    rig.key(Key::Enter);
    rig.key(Key::KatakanaKey);
    let out = rig.press(ctrl(Key::CapsLock));
    assert!(out.eaten && out.mode_changed);
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
}

#[test]
fn a_mode_key_made_with_a_modifier_counts_as_pressed_alone() {
    let mut rig = Rig::new();
    // Ctrl+英数 on a Japanese layout: the ひらがな key, Ctrl still held.
    rig.key(Key::KatakanaKey);
    let out = rig.press(ctrl(Key::HiraganaKey));
    assert!(out.eaten && out.mode_changed);
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    // Shift+ひらがな: the カタカナ key, Shift still held.
    let out = rig.press(shifted(Key::KatakanaKey));
    assert!(out.eaten && out.mode_changed);
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    // A table that names the modifier means the key.
    let (keys, problems) =
        Keymap::default().overlaid("Precomposition\tCtrl Hiragana\tInputModeHalfKatakana\n");
    assert_eq!(problems, []);
    rig.machine.set_keymap(Arc::new(keys));
    rig.key(Key::HiraganaKey);
    assert_eq!(rig.machine.input_mode(), InputMode::HalfKatakana);
}

#[test]
fn mode_keys_that_a_table_leaves_unbound_are_the_applications() {
    let mut rig = Rig::new();
    let (bare, problems) = Keymap::default().overlaid("Composition\tEnter\tCommit\n");
    assert_eq!(problems, []);
    rig.machine.set_keymap(Arc::new(bare));
    for key in [Key::HiraganaKey, Key::KatakanaKey, Key::Eisu, Key::CapsLock] {
        assert!(!rig.key(key).eaten, "{key:?} with nothing typed");
    }
    rig.type_keys("ne");
    for key in [Key::HiraganaKey, Key::KatakanaKey, Key::Eisu, Key::CapsLock] {
        assert!(!rig.key(key).eaten, "{key:?} while typing");
    }
    assert_eq!(rig.preedit(), "ね");
}

#[test]
fn cancel_and_ime_off_discards_what_was_typed() {
    let mut rig = Rig::new();
    let (keymap, problems) = Preset::MsIme
        .keymap()
        .overlaid("Composition\tHankaku/Zenkaku\tCancelAndIMEOff\n");
    assert_eq!(problems, []);
    rig.machine.set_keymap(Arc::new(keymap));
    rig.type_keys("neko");
    let out = rig.key(Key::ToggleMode);
    assert!(out.eaten && out.mode_changed && out.changed);
    assert_eq!(out.commit, None);
    assert_eq!(rig.document, "");
    assert!(!rig.machine.is_open());
    assert_eq!(rig.machine.phase(), Phase::Idle);
}

#[test]
fn a_mode_chosen_from_outside_switches_on_and_off() {
    let mut rig = Rig::new();
    rig.machine.set_open(false, &mut rig.engine);
    // The system's compartments say: on, in full-width katakana.
    let out = rig
        .machine
        .choose_mode(Some(InputMode::FullKatakana), &mut rig.engine);
    assert!(out.mode_changed);
    assert!(rig.machine.is_open() && rig.machine.typing_japanese());
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    rig.type_keys("neko");
    assert_eq!(rig.preedit(), "ネコ");
    // Then: off. What was typed is committed, as switching off commits.
    let out = rig.machine.choose_mode(None, &mut rig.engine);
    rig.apply(&out);
    assert!(out.mode_changed && !rig.machine.is_open());
    assert_eq!(rig.document, "ネコ");
    // Nothing new: nothing changes.
    assert_eq!(
        rig.machine.choose_mode(None, &mut rig.engine),
        tsubame_frontend::Outcome::default()
    );
}

#[test]
fn the_ime_on_and_off_keys_with_modifiers_follow_microsofts_template() {
    let alt = |key: Key| KeyEvent {
        alt: true,
        ..KeyEvent::plain(key)
    };
    let mut rig = Rig::new();
    // Shift+あ: full-width katakana, from direct input too.
    rig.key(Key::ModeOff);
    let out = rig.press(shifted(Key::ModeOn));
    assert!(out.eaten && out.mode_changed);
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    // あ alone: hiragana, from any mode.
    rig.key(Key::ModeOn);
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    // Ctrl+A with nothing typed: the kana modes in turn, as 無変換.
    rig.press(ctrl(Key::ModeOff));
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    rig.press(ctrl(Key::ModeOff));
    assert_eq!(rig.machine.input_mode(), InputMode::HalfKatakana);
    rig.key(Key::ModeOn);
    // While typing, Ctrl+A changes the kana type of what is typed, and
    // Shift+A writes it in full-width letters, as F9.
    rig.type_keys("neko");
    rig.press(ctrl(Key::ModeOff));
    assert_eq!(rig.preedit(), "[ネコ]");
    rig.key(Key::Escape);
    rig.press(shifted(Key::ModeOff));
    assert_eq!(rig.preedit(), "[ｎｅｋｏ]");
    rig.press(shifted(Key::ModeOff));
    assert_eq!(rig.preedit(), "[ＮＥＫＯ]");
    // Ctrl+あ while typing does nothing; the key stays ours.
    let before = rig.preedit();
    let out = rig.press(ctrl(Key::ModeOn));
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.preedit(), before);
    // A modifier combination no line names: the key alone.
    let out = rig.press(KeyEvent {
        ctrl: true,
        ..shifted(Key::ModeOff)
    });
    assert!(out.eaten && !rig.machine.is_open());
    assert_eq!(rig.document, "ＮＥＫＯ");
    // Alt+あ: kana input, and back.
    let out = rig.press(alt(Key::ModeOn));
    assert!(out.eaten && out.kana_input_changed && out.mode_changed);
    assert!(rig.machine.kana_input());
    assert!(!rig.machine.is_open(), "the mode is not changed");
    rig.press(alt(Key::ModeOn));
    assert!(!rig.machine.kana_input());
}

#[test]
fn a_table_that_names_no_modifier_with_the_on_and_off_keys_gets_the_keys_alone() {
    // Kotoeri's table from Google Japanese Input binds the keys alone.
    let mut rig = Rig::new();
    rig.machine.set_keymap(Preset::Kotoeri.keymap());
    rig.press(shifted(Key::ModeOff));
    assert!(!rig.machine.is_open());
    rig.press(ctrl(Key::ModeOn));
    assert!(rig.machine.is_open());
    // Nothing for Alt+あ either: no switch to kana input.
    rig.press(KeyEvent {
        alt: true,
        ..KeyEvent::plain(Key::ModeOn)
    });
    assert!(!rig.machine.kana_input());
}
