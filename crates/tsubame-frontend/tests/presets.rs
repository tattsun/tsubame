//! The key tables other than the default, typed through a real engine
//! host: where ATOK's and Kotoeri's keys differ from Microsoft IME's.

mod common;

use common::Rig;
use tsubame_frontend::{InputMode, Key, KeyEvent, Phase, Preset};

fn with(preset: Preset) -> Rig {
    let mut rig = Rig::new();
    rig.machine.set_keymap(preset.keymap());
    rig
}

fn shifted(key: Key) -> KeyEvent {
    KeyEvent::shifted(key)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::Char(c))
    }
}

#[test]
fn atok_switches_with_henkan_and_muhenkan() {
    let mut rig = with(Preset::Atok);
    // 変換 with nothing typed: off; in direct input: on.
    let out = rig.key(Key::Convert);
    assert!(out.eaten && out.mode_changed);
    assert!(!rig.machine.is_open());
    rig.key(Key::Convert);
    assert!(rig.machine.is_open());
    // 無変換 the same.
    rig.key(Key::NonConvert);
    assert!(!rig.machine.is_open());
    rig.key(Key::NonConvert);
    assert!(rig.machine.is_open());
    // While typing, 変換 converts.
    rig.type_keys("neko");
    rig.key(Key::Convert);
    assert_eq!(rig.preedit(), "[猫]");
}

#[test]
fn atok_mode_keys_follow_microsofts_atok_template() {
    let mut rig = with(Preset::Atok);
    // Ctrl+無変換 cycles the kana modes; Shift+無変換 goes hiragana,
    // full-width, half-width (direct input).
    rig.press(KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::NonConvert)
    });
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    rig.press(shifted(Key::NonConvert));
    assert_eq!(rig.machine.input_mode(), InputMode::FullAlphanumeric);
    rig.press(shifted(Key::NonConvert));
    assert!(!rig.machine.is_open());
    rig.press(shifted(Key::NonConvert));
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.input_mode(), InputMode::Hiragana);
    // ひらがな toggles between hiragana and direct input.
    rig.key(Key::HiraganaKey);
    assert!(!rig.machine.is_open());
    rig.key(Key::HiraganaKey);
    assert!(rig.machine.is_open());
}

#[test]
fn atok_editing_keys() {
    let mut rig = with(Preset::Atok);
    rig.type_keys("nihongo");
    // Ctrl+K and Ctrl+L move the cursor, Ctrl+G deletes after it.
    rig.press(ctrl('k'));
    rig.press(ctrl('k'));
    assert_eq!(rig.typing(), "にほ^んご");
    rig.press(ctrl('g'));
    assert_eq!(rig.typing(), "にほ^ご");
    rig.press(ctrl('l'));
    assert_eq!(rig.typing(), "にほご^");
    // Down commits what was typed.
    rig.key(Key::Down);
    assert_eq!(rig.document, "にほご");
    assert_eq!(rig.machine.phase(), Phase::Idle);
}

#[test]
fn atok_converting_keys() {
    let mut rig = with(Preset::Atok);
    rig.type_keys("nekogasakanawotaberu");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]|魚を|食べる");
    // Left and Right resize; with Shift they move the focus.
    rig.key(Key::Left);
    assert_eq!(rig.preedit(), "[猫]|が|魚を|食べる");
    rig.press(shifted(Key::Right));
    assert_eq!(rig.preedit(), "猫|[が]|魚を|食べる");
    // Escape goes back to what was typed at once.
    rig.key(Key::Escape);
    assert_eq!(rig.machine.phase(), Phase::Composing);
    // 半角/全角 while typing discards it and switches off.
    let out = rig.key(Key::ToggleMode);
    assert_eq!(out.commit, None);
    assert_eq!(rig.document, "");
    assert!(!rig.machine.is_open());
}

#[test]
fn kotoeri_uses_emacs_keys() {
    let mut rig = with(Preset::Kotoeri);
    rig.type_keys("nihongo");
    rig.press(ctrl('a'));
    assert_eq!(rig.typing(), "^にほんご");
    rig.press(ctrl('f'));
    assert_eq!(rig.typing(), "に^ほんご");
    rig.press(ctrl('e'));
    assert_eq!(rig.typing(), "にほんご^");
    rig.press(ctrl('b'));
    rig.press(ctrl('h'));
    assert_eq!(rig.typing(), "にほ^ご");
    rig.press(ctrl('d'));
    assert_eq!(rig.typing(), "にほ^");
    // Ctrl+K writes it in katakana, Ctrl+J in hiragana again.
    rig.press(ctrl('k'));
    assert_eq!(rig.preedit(), "[ニホ]");
    rig.press(ctrl('j'));
    assert_eq!(rig.preedit(), "[にほ]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "にほ");
}

#[test]
fn kotoeri_converting_keys() {
    let mut rig = with(Preset::Kotoeri);
    rig.type_keys("nekogasakanawotaberu");
    rig.key(Key::Space);
    // Left and Right move the focus; with Shift they resize.
    rig.key(Key::Right);
    assert_eq!(rig.preedit(), "猫が|[魚を]|食べる");
    rig.press(shifted(Key::Left));
    assert_eq!(rig.preedit(), "猫が|[魚]|を|食べる");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が魚を食べる");
}

#[test]
fn no_preset_binds_nothing() {
    let mut rig = with(Preset::None);
    // Typing still types: characters are not bindings.
    rig.type_keys("ne");
    assert_eq!(rig.preedit(), "ね");
    // Every other key is swallowed while there is a composition, and does
    // nothing: this preset is a base for a complete table, not a table.
    assert!(rig.key(Key::Enter).eaten);
    assert!(rig.key(Key::ToggleMode).eaten);
    assert_eq!(rig.document, "");
    assert_eq!(rig.preedit(), "ね");
    assert!(rig.machine.is_open());
}
