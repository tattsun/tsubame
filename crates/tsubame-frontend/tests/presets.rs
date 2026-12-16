//! The key tables other than Microsoft IME's, typed through a real engine
//! host: where ATOK's and Kotoeri's keys differ from Microsoft IME's. The
//! other tests use Microsoft IME's ([`Rig`]); the default is Kotoeri's on
//! macOS and Microsoft IME's elsewhere.

mod common;

use std::time::{Duration, Instant};

use common::Rig;
use tsubame_frontend::user_keys::UserKeys;
use tsubame_frontend::{Engine, InputMode, Key, KeyEvent, Phase, Preset};
#[cfg(unix)]
use tsubame_ipc::client::ClientError;
#[cfg(unix)]
use tsubame_ipc::proto::ErrorCode;
use tsubame_ipc::settings::{INPUT_METHOD, KEYS_PRESET, KEYS_TABLE};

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

#[test]
fn the_key_table_the_user_set_in_the_host_is_used() {
    let mut rig = Rig::new();
    let mut keys = UserKeys::new();
    let start = Instant::now();
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    // Nothing set: the default preset and romaji input.
    let chosen = keys
        .refresh(&mut rig.engine.inner, at(0))
        .expect("a new connection is asked");
    assert_eq!(*chosen.keymap, *Preset::default().keymap());
    assert!(!chosen.kana_input);
    assert!(keys.refresh(&mut rig.engine.inner, at(10)).is_none());

    // The user chooses ATOK's keys and adds a line of their own, and one
    // that is wrong (what `tsubame keys import` stores), and kana input.
    rig.set_setting(KEYS_PRESET, "atok");
    rig.set_setting(KEYS_TABLE, "Composition\tCtrl k\tCommit\nbogus\n");
    rig.set_setting(INPUT_METHOD, "kana");
    // Not seen within a second of the last question; seen at the next
    // moment after that, a key release or a change of focus alike.
    assert!(keys.refresh(&mut rig.engine.inner, at(10)).is_none());
    let chosen = keys
        .refresh(&mut rig.engine.inner, at(11))
        .expect("changed");
    assert!(keys.refresh(&mut rig.engine.inner, at(11)).is_none());
    let (expected, problems) = Preset::Atok
        .keymap()
        .overlaid("Composition\tCtrl k\tCommit\nbogus\n");
    assert_eq!(problems.len(), 1);
    assert_eq!(*chosen.keymap, expected);
    assert!(chosen.kana_input);
    rig.machine.set_keymap(chosen.keymap);
    rig.type_keys("neko");
    rig.press(ctrl('k'));
    assert_eq!(rig.document, "ねこ");
    // Asked again, nothing changed: the keys stay.
    assert!(keys.refresh(&mut rig.engine.inner, at(30)).is_none());

    // A host that starts again is asked on the new connection; it still
    // has what the user set.
    rig.kill_host();
    rig.start_host();
    // A key press finds the old connection gone and a later one connects
    // again; the new connection may find the host still reading the
    // user's data, and then the next moment, a second later, asks again.
    rig.type_keys("ne");
    let mut chosen = None;
    for second in 31..60 {
        rig.wait_for_retry();
        rig.engine.connection();
        chosen = keys.refresh(&mut rig.engine.inner, at(second));
        if chosen.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let chosen = chosen.expect("a new connection is asked");
    assert_eq!(*chosen.keymap, expected);
    assert!(chosen.kana_input);

    // Back to the defaults.
    rig.set_setting(KEYS_PRESET, "");
    rig.set_setting(KEYS_TABLE, "");
    rig.set_setting(INPUT_METHOD, "");
    let chosen = keys
        .refresh(&mut rig.engine.inner, at(70))
        .expect("changed");
    assert_eq!(*chosen.keymap, *Preset::default().keymap());
    assert!(!chosen.kana_input);
}

/// In a sandboxed application (a Store app, the Start menu's search) the
/// text service reaches the host through the endpoint for sandboxed
/// processes. There it reads the user's keys and input method as anywhere
/// else; the setting Alt+ImeOn writes is refused, and the connection goes
/// on typing.
///
/// On macOS and Linux only, as the host's own sandbox tests: on Windows
/// the test process is elevated on the CI runners, and an elevated host
/// serves no sandboxed endpoint. There the probe reads these settings
/// from a real AppContainer (`.github/workflows/windows.yml`).
#[cfg(unix)]
#[test]
fn a_sandboxed_frontend_reads_the_users_keys_and_input_method() {
    let mut rig = Rig::sandboxed();
    rig.set_setting(KEYS_PRESET, "atok");
    rig.set_setting(INPUT_METHOD, "kana");
    let mut keys = UserKeys::new();
    let now = Instant::now();
    let chosen = keys
        .refresh(&mut rig.engine.inner, now)
        .expect("a new connection is asked");
    assert_eq!(*chosen.keymap, *Preset::Atok.keymap());
    assert!(chosen.kana_input);

    let written = rig
        .engine
        .inner
        .link_mut()
        .with(now, |client| client.set_setting(INPUT_METHOD, "romaji"));
    assert!(
        matches!(written, Err(ClientError::Host(ErrorCode::NotPermitted))),
        "{written:?}"
    );
    rig.type_keys("neko");
    assert_eq!(rig.preedit(), "ねこ");
    // Nothing changed, so nothing new is chosen: a switch made in this
    // program stays until the user's settings change.
    assert!(
        keys.refresh(&mut rig.engine.inner, now + Duration::from_secs(5))
            .is_none()
    );
}

#[test]
fn without_a_host_nothing_is_asked() {
    let mut rig = Rig::without_host();
    let mut keys = UserKeys::new();
    let now = Instant::now();
    assert!(keys.refresh(&mut rig.engine.inner, now).is_none());
    assert!(
        keys.refresh(&mut rig.engine.inner, now + Duration::from_secs(5))
            .is_none()
    );
}
