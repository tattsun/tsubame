//! Kana input, typed through a real engine host: the keys type the kana
//! printed on them, which the platform layer finds with the keyboard
//! layout ([`tsubame_frontend::kana_input`]) and passes with each key.

mod common;

use common::Rig;
use tsubame_frontend::{InputMode, Key, KeyEvent};

/// A key of a Japanese keyboard in kana input: the character it types
/// without kana input, and its kana.
fn kana(key: char, kana: char) -> KeyEvent {
    KeyEvent::kana(key, kana, false)
}

fn shift_kana(key: char, kana: char) -> KeyEvent {
    KeyEvent::kana(key, kana, true)
}

fn rig() -> Rig {
    let mut rig = Rig::new();
    rig.machine.set_kana_input(true);
    assert!(rig.machine.wants_kana());
    rig
}

#[test]
fn keys_type_their_kana_and_the_sound_marks_join_them() {
    let mut rig = rig();
    // か ゛ is が, は ゜ is ぱ, う ゛ is ゔ.
    for (key, kana_typed) in [
        ('t', 'か'),
        ('@', '゛'),
        ('f', 'は'),
        ('[', '゜'),
        ('4', 'う'),
        ('@', '゛'),
        ('a', 'ち'),
        ('@', '゛'),
        ('u', 'な'),
    ] {
        rig.press(kana(key, kana_typed));
    }
    assert_eq!(rig.typing(), "がぱゔぢな^");
    // A mark with nothing to join stays as it is.
    rig.press(kana('@', '゛'));
    assert_eq!(rig.typing(), "がぱゔぢな゛^");
    rig.key(Key::Backspace);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "がぱゔぢな");
}

#[test]
fn the_ro_key_and_the_yen_key_type_different_kana() {
    // Both type `\` without kana input.
    let mut rig = rig();
    rig.press(kana('\\', 'ろ'));
    rig.press(kana('\\', 'ー'));
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ろー");
}

#[test]
fn shift_types_the_other_kana_of_a_key_and_never_starts_a_latin_word() {
    let mut rig = rig();
    for (key, kana_typed) in [
        ('#', 'ぁ'),
        ('A', 'ち'),
        ('Z', 'っ'),
        ('0', 'を'),
        ('<', '、'),
        ('>', '。'),
        ('?', '・'),
        ('{', '「'),
        ('}', '」'),
    ] {
        rig.press(shift_kana(key, kana_typed));
    }
    assert_eq!(rig.typing(), "ぁちっを、。・「」^");
}

#[test]
fn space_converts_what_was_typed_in_kana() {
    let mut rig = rig();
    // ね こ: the , key and the b key.
    rig.press(kana(',', 'ね'));
    rig.press(kana('b', 'こ'));
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫");
}

#[test]
fn f10_writes_the_keys_that_were_pressed() {
    let mut rig = rig();
    // が is two keys: t and @.
    rig.press(kana('t', 'か'));
    rig.press(kana('@', '゛'));
    rig.press(kana('a', 'ち'));
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[t@a]");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｔ＠ａ]");
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[がち]");
}

#[test]
fn katakana_modes_show_katakana() {
    let mut rig = rig();
    rig.key(Key::KatakanaKey);
    assert!(rig.machine.wants_kana());
    rig.press(kana('t', 'か'));
    rig.press(kana('@', '゛'));
    assert_eq!(rig.typing(), "ガ^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ガ");
}

#[test]
fn only_modes_that_type_kana_use_it() {
    let mut rig = rig();
    // Full-width alphanumeric types the key's character.
    let out = rig
        .machine
        .set_input_mode(InputMode::FullAlphanumeric, &mut rig.engine);
    assert!(out.mode_changed);
    assert!(!rig.machine.wants_kana());
    rig.press(kana('a', 'ち'));
    assert_eq!(rig.typing(), "ａ^");
    rig.key(Key::Enter);
    // So does direct input.
    rig.key(Key::ToggleMode);
    assert!(!rig.machine.wants_kana());
    rig.press(kana('a', 'ち'));
    assert_eq!(rig.document, "ａa");
}

#[test]
fn romaji_input_ignores_the_kana() {
    let mut rig = Rig::new();
    assert!(!rig.machine.kana_input() && !rig.machine.wants_kana());
    rig.press(kana('k', 'の'));
    rig.press(kana('a', 'ち'));
    assert_eq!(rig.typing(), "か^");
}

#[test]
fn switching_to_romaji_keeps_what_was_typed() {
    let mut rig = rig();
    rig.press(kana(',', 'ね'));
    let out = rig.press(KeyEvent {
        alt: true,
        ..KeyEvent::plain(Key::ModeOn)
    });
    assert!(out.kana_input_changed, "{out:?}");
    assert!(!rig.machine.wants_kana());
    rig.press(kana('k', 'の'));
    rig.press(kana('o', 'ら'));
    assert_eq!(rig.typing(), "ねこ^");
}

#[test]
fn digits_still_pick_candidates() {
    // The digit keys type kana in kana input (1 is ぬ), but with the
    // candidate list open they pick from it, by the digit on the key.
    let mut rig = rig();
    rig.press(kana(',', 'ね'));
    rig.press(kana('b', 'こ'));
    rig.key(Key::Space);
    rig.key(Key::Space);
    let second = rig.page().items[1].clone();
    rig.press(kana('2', 'ふ'));
    rig.key(Key::Enter);
    assert_eq!(rig.document, second);
}
