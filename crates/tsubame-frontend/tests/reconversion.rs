//! Reconversion (再変換): text that is already in the document made a
//! conversion again with 変換, typed through a real engine host. The rig's
//! document stands in for the application's, and the rig does what the
//! platform layer does: reads the selection when asked, and makes the part
//! the machine took the composition.

mod common;

use common::{Call, Rig};
use std::sync::Arc;

use tsubame_frontend::{Key, KeyEvent, Missed, Phase, Policy, Preset, Surrounding};

/// A rig whose document holds `text`, with `start..end` selected.
fn rig_with(text: &str, start: usize, end: usize) -> Rig {
    let mut rig = Rig::new();
    rig.document = text.to_string();
    rig.selection = Some((start, end));
    rig
}

fn reconverts(calls: &[Call]) -> Vec<(String, u16, u16)> {
    calls
        .iter()
        .filter_map(|call| match call {
            Call::Reconvert(text, start, end) => Some((text.clone(), *start, *end)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_selection_becomes_a_conversion_with_its_candidates_open() {
    let mut rig = rig_with("猫が肴を食べる", 2, 4);
    let out = rig.key(Key::Convert);
    assert!(out.eaten);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    // Shown as it is written, the list of the first phrase open on it.
    assert_eq!(rig.preedit(), "[肴を]");
    assert_eq!(rig.whole(), "猫が^食べる");
    let page = rig.page();
    assert_eq!(page.items[page.selected], "肴を");
    assert!(page.items.contains(&"魚を".to_string()));
    let calls = rig.take_calls();
    assert_eq!(reconverts(&calls), [("猫が肴を食べる".to_string(), 2, 4)]);
    assert!(calls.contains(&Call::PhrasePage(vec![(4, None)], 0)));

    // Choosing another spelling and committing it: the document has it.
    while rig.page().items[rig.page().selected] != "魚を" {
        rig.key(Key::Down);
    }
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), "猫が魚を^食べる");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(rig.take_calls().contains(&Call::Commit("魚を".to_string())));
    assert_eq!(rig.machine.stats().reconversions, 1);
}

#[test]
fn a_reconversion_is_edited_like_any_conversion() {
    let mut rig = rig_with("猫が肴を食べる", 0, 7);
    rig.key(Key::Convert);
    assert_eq!(rig.preedit(), "[猫が]|肴を|食べる");
    // Moving on to the next phrase and making it shorter.
    rig.key(Key::Escape);
    rig.key(Key::Right);
    assert_eq!(rig.preedit(), "猫が|[肴を]|食べる");
    // What follows the focus is converted again, as in any conversion.
    rig.press(KeyEvent::shifted(Key::Left));
    assert_eq!(rig.preedit(), "猫が|[魚]|を|食べる");
    // The phrases before the focus are pinned as written.
    let calls = rig.take_calls();
    assert!(
        calls
            .iter()
            .any(|call| matches!(call, Call::Phrases(pins) if pins.first() == Some(&common::pin(3, "猫が")))),
        "{calls:?}"
    );
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), "猫が魚を食べる^");
}

#[test]
fn escape_closes_the_list_then_shows_the_reading_then_puts_the_text_back() {
    let mut rig = rig_with("猫が肴を食べる", 2, 4);
    let lessons = rig.lessons();
    rig.key(Key::Convert);
    rig.key(Key::Down);
    assert_ne!(rig.preedit(), "[肴を]");
    // The list closes, and the phrase is what it was.
    rig.key(Key::Escape);
    assert_eq!(rig.preedit(), "[肴を]");
    assert!(rig.machine.candidates().is_none());
    // The reading, as if it had been typed.
    rig.key(Key::Escape);
    assert_eq!(rig.typing(), "さかなを^");
    // And the text as it was, where it was.
    rig.take_calls();
    let out = rig.key(Key::Escape);
    assert_eq!(out.commit.as_deref(), Some("肴を"));
    assert_eq!(rig.whole(), "猫が肴を^食べる");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    // The host hears that the composition is over, nothing more.
    assert_eq!(rig.take_calls(), [Call::Cancel]);
    assert_eq!(rig.lessons(), lessons);
    // Putting the text back is not a commit that Ctrl+Backspace takes
    // back.
    let out = rig.press(KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::Backspace)
    });
    assert!(!out.eaten);
}

#[test]
fn at_a_caret_the_phrase_there_is_reconverted() {
    // At the end of what was written: the phrase before the caret.
    let mut rig = Rig::new();
    rig.document = "猫が肴を食べる".to_string();
    rig.key(Key::Convert);
    assert_eq!(rig.preedit(), "[食べる]");
    assert_eq!(rig.whole(), "猫が肴を^");
    assert_eq!(
        reconverts(&rig.take_calls()),
        [("猫が肴を食べる".to_string(), 7, 7)]
    );
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), "猫が肴を食べる^");

    // In the middle of a phrase: that phrase.
    let mut rig = Rig::new();
    rig.document = "猫が肴".to_string();
    rig.after = "を食べる".to_string();
    rig.key(Key::Convert);
    assert_eq!(rig.preedit(), "[肴を]");
    assert_eq!(rig.whole(), "猫が^食べる");
}

#[test]
fn an_unchanged_or_cancelled_reconversion_teaches_nothing() {
    let mut rig = rig_with("猫が肴を食べる", 0, 7);
    let lessons = rig.lessons();
    rig.key(Key::Convert);
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), "猫が肴を食べる^");
    assert_eq!(rig.lessons(), lessons);

    // A spelling chosen and then given up.
    rig.selection = Some((2, 4));
    rig.key(Key::Convert);
    rig.key(Key::Down);
    for _ in 0..3 {
        rig.key(Key::Escape);
    }
    assert_eq!(rig.whole(), "猫が肴を^食べる");
    assert_eq!(rig.lessons(), lessons);

    // 肴 typed and chosen would have taught it: the rig can learn.
    rig.document.clear();
    rig.after.clear();
    rig.type_keys("sakana");
    rig.key(Key::Space);
    while rig.preedit() != "[肴]" {
        rig.key(Key::Down);
    }
    rig.key(Key::Enter);
    assert!(rig.lessons() > lessons);
}

#[test]
fn a_changed_reconversion_teaches_the_change() {
    let mut rig = rig_with("猫が食べる", 0, 1);
    let lessons = rig.lessons();
    rig.key(Key::Convert);
    assert_eq!(rig.preedit(), "[猫]");
    while rig.preedit() != "[ネコ]" {
        rig.key(Key::Down);
    }
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), "ネコ^が食べる");
    assert!(rig.lessons() > lessons);
    // Typed now, it is what was chosen.
    rig.after.clear();
    rig.type_keys("neko");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[ネコ]");
}

#[test]
fn a_reconversion_whose_host_was_lost_teaches_nothing() {
    let mut rig = rig_with("猫が食べる", 0, 5);
    let lessons = rig.lessons();
    rig.key(Key::Convert);
    while rig.preedit() != "[ネコが]|食べる" {
        rig.key(Key::Down);
    }
    // The host is restarted while the conversion is on screen. The next
    // request that needs it gives the new one the reading as if it had
    // been typed, so it must not hear of a commit: it would learn the
    // document's text.
    rig.kill_host();
    rig.start_host();
    rig.key(Key::Right);
    rig.key(Key::Down);
    rig.take_calls();
    rig.key(Key::Enter);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(rig.whole().starts_with("ネコが"), "{}", rig.whole());
    let calls = rig.take_calls();
    assert_eq!(calls, [Call::Cancel]);
    assert_eq!(rig.lessons(), lessons);

    // Lost before the commit itself: the commit reaches no host.
    let mut rig = rig_with("猫が食べる", 0, 1);
    rig.key(Key::Convert);
    rig.key(Key::Down);
    rig.kill_host();
    rig.start_host();
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), "ネコ^が食べる");
    rig.wait_for_retry();
    assert_eq!(rig.lessons(), lessons);
}

#[test]
fn in_direct_input_convert_switches_on_and_reconverts_only_a_selection() {
    let mut rig = Rig::new();
    rig.key(Key::ToggleMode);
    assert!(!rig.machine.is_open());
    rig.document = "猫が食べる".to_string();
    rig.take_calls();
    // A caret only: Japanese input on, nothing else.
    let out = rig.key(Key::Convert);
    assert!(out.eaten && out.mode_changed);
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(reconverts(&rig.take_calls()).is_empty());

    // A selection: on, and reconverted.
    rig.key(Key::ToggleMode);
    rig.selection = Some((0, 1));
    rig.key(Key::Convert);
    assert!(rig.machine.is_open());
    assert_eq!(rig.preedit(), "[猫]");
}

#[test]
fn ctrl_with_the_ime_on_key_reconverts() {
    let ctrl = |key: Key| KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(key)
    };
    // Ctrl+ImeOn reconverts, as in Microsoft IME's documented key template.
    let mut rig = rig_with("猫が食べる", 0, 1);
    let out = rig.press(ctrl(Key::ModeOn));
    assert!(out.eaten);
    assert_eq!(rig.preedit(), "[猫]");
    // While converting it does nothing.
    let out = rig.press(ctrl(Key::ModeOn));
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.preedit(), "[猫]");
    // ImeOff alone is off, committing the conversion.
    let out = rig.press(KeyEvent::plain(Key::ModeOff));
    assert!(out.eaten && out.mode_changed);
    assert!(!rig.machine.is_open());
    // A table that names no modifier with the key (Kotoeri's): the key
    // alone, Japanese input on.
    let mut rig = rig_with("猫が食べる", 0, 1);
    rig.machine.set_keymap(Preset::Kotoeri.keymap());
    rig.key(Key::ModeOff);
    let out = rig.press(ctrl(Key::ModeOn));
    assert!(out.eaten && out.mode_changed);
    assert!(rig.machine.is_open());
    assert_eq!(rig.machine.phase(), Phase::Idle);
}

#[test]
fn the_reconvert_command_works_in_either_mode() {
    // A key of its own for the command, as Kotoeri's table has it.
    let mut rig = Rig::new();
    let (keys, problems) = Preset::MsIme.keymap().overlaid(
        "DirectInput\tCtrl Shift r\tReconvert\n\
         Precomposition\tCtrl Shift r\tReconvert\n",
    );
    assert_eq!(problems, []);
    rig.machine.set_keymap(Arc::new(keys));
    let reconvert = KeyEvent {
        ctrl: true,
        ..KeyEvent::shifted(Key::Char('R'))
    };
    rig.key(Key::ToggleMode);
    rig.document = "猫が食べる".to_string();
    // From direct input, at a caret: on, and the phrase there.
    let out = rig.press(reconvert);
    assert!(out.eaten && out.mode_changed);
    assert_eq!(rig.preedit(), "[食べる]");
    // In a composition it does nothing.
    rig.key(Key::Escape);
    rig.key(Key::Escape);
    let before = rig.preedit();
    let out = rig.press(reconvert);
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.preedit(), before);
}

#[test]
fn nothing_happens_where_nothing_can_be_reconverted() {
    // A host too old to know reconversion.
    let mut rig = rig_with("猫が食べる", 0, 1);
    rig.engine.version_1 = true;
    let out = rig.key(Key::Convert);
    assert!(out.eaten);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.whole(), "猫が食べる^");
    let out = rig.reconvert(&Surrounding {
        text: "猫".to_string(),
        start: 0,
        end: 1,
    });
    assert_eq!(out.missed, Some(Missed::HostRefused));

    // An application whose text cannot be read.
    let mut rig = rig_with("猫が食べる", 0, 1);
    rig.readable = false;
    rig.key(Key::Convert);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(reconverts(&rig.take_calls()).is_empty());

    // A selection over a line break, or past the text, is not sent.
    let mut rig = Rig::new();
    for (start, end) in [(0, 3), (2, 9)] {
        let out = rig.reconvert(&Surrounding {
            text: "猫\n肴を".to_string(),
            start,
            end,
        });
        assert_eq!(out.missed, Some(Missed::NoText));
    }
    assert!(reconverts(&rig.take_calls()).is_empty());

    // An object embedded in the document (U+FFFC), a broken surrogate read
    // as U+FFFD and the Unicode separators end the text like a line break:
    // writing them back would destroy the object or the surrogate.
    for mark in ['\u{fffc}', '\u{fffd}', '\u{2028}', '\u{2029}'] {
        let text = format!("猫{mark}肴を");
        let out = rig.reconvert(&Surrounding {
            text: text.clone(),
            start: 0,
            end: 3,
        });
        assert_eq!(out.missed, Some(Missed::NoText));
        assert!(reconverts(&rig.take_calls()).is_empty());
        let out = rig.reconvert(&Surrounding {
            text,
            start: 2,
            end: 3,
        });
        assert_eq!(out.reconverted, Some(2..3));
        let sent = reconverts(&rig.take_calls());
        assert_eq!(sent, [("肴を".to_string(), 0, 1)]);
        rig.key(Key::Escape);
        rig.key(Key::Escape);
        rig.key(Key::Escape);
        assert_eq!(rig.machine.phase(), Phase::Idle);
        rig.take_calls();
    }

    // Text the host cannot read back (too long to read at once).
    let long = "猫".repeat(300);
    let out = rig.reconvert(&Surrounding {
        text: long,
        start: 0,
        end: 300,
    });
    assert!(out.reconverted.is_none());
    assert_eq!(reconverts(&rig.take_calls()).len(), 1);

    // No host: nothing is sent, and the reason says so.
    rig.kill_host();
    let out = rig.reconvert(&Surrounding {
        text: "猫".to_string(),
        start: 0,
        end: 1,
    });
    assert_eq!(out.missed, Some(Missed::HostAway));
    rig.start_host();

    // A password field: the key is not even taken.
    let mut rig = rig_with("猫が食べる", 0, 1);
    rig.machine.enter(Policy::Disabled, &mut rig.engine);
    rig.take_calls();
    let out = rig.key(Key::Convert);
    assert!(!out.eaten);
    let out = rig.reconvert(&Surrounding {
        text: "猫".to_string(),
        start: 0,
        end: 1,
    });
    assert_eq!(out.missed, Some(Missed::NotIdle));
    assert!(rig.take_calls().is_empty());
}

#[test]
fn only_the_line_and_some_of_it_reaches_the_host() {
    let mut rig = Rig::new();
    let before = format!("前の行\n{}", "あ".repeat(100));
    let out = rig.reconvert(&Surrounding {
        text: format!("{before}猫が食べる\n次の行"),
        start: before.chars().count(),
        end: before.chars().count() + 1,
    });
    assert_eq!(rig.preedit(), "[猫]");
    let range = out.reconverted.unwrap();
    assert_eq!(range, before.chars().count()..before.chars().count() + 1);
    let sent = reconverts(&rig.take_calls());
    let (text, start, end) = &sent[0];
    assert_eq!(*text, format!("{}猫が食べる", "あ".repeat(64)));
    assert_eq!((*start, *end), (64, 65));
}

#[test]
fn in_a_private_window_a_reconversion_works_and_teaches_nothing() {
    let mut rig = rig_with("猫が食べる", 0, 1);
    rig.machine.enter(Policy::Private, &mut rig.engine);
    let lessons = rig.lessons();
    rig.key(Key::Convert);
    assert_eq!(rig.preedit(), "[猫]");
    // The host was told before it saw the text.
    let calls = rig.take_calls();
    let secure = calls.iter().position(|c| *c == Call::SetSecure(true));
    let sent = calls.iter().position(|c| matches!(c, Call::Reconvert(..)));
    assert!(secure.is_some() && secure < sent, "{calls:?}");
    while rig.preedit() != "[ネコ]" {
        rig.key(Key::Down);
    }
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), "ネコ^が食べる");
    assert_eq!(rig.lessons(), lessons);
}

#[test]
fn the_selection_never_shows_in_debug_output() {
    let surrounding = Surrounding {
        text: "ひみつの文章".to_string(),
        start: 0,
        end: 3,
    };
    let printed = format!("{surrounding:?}{surrounding:#?}");
    assert!(
        !printed.contains("ひみつ") && !printed.contains("文章"),
        "{printed}"
    );
    let mut rig = rig_with("ひみつ猫", 3, 4);
    let out = rig.key(Key::Convert);
    let printed = format!("{out:?}{:?}", rig.machine);
    assert!(
        !printed.contains('猫') && !printed.contains("ひみつ"),
        "{printed}"
    );
}

#[test]
fn utf16_positions_are_translated_both_ways() {
    let units: Vec<u16> = "a😀猫が".encode_utf16().collect();
    assert_eq!(units.len(), 5);
    // The selection after the emoji, in units and in characters.
    let surrounding = Surrounding::from_utf16(&units, 3, 4).unwrap();
    assert_eq!(surrounding.text, "a😀猫が");
    assert_eq!((surrounding.start, surrounding.end), (2, 3));
    assert_eq!(surrounding.utf16_range(2..3), Some(3..4));
    assert_eq!(surrounding.utf16_range(0..4), Some(0..5));
    assert_eq!(surrounding.utf16_range(4..4), Some(5..5));
    assert_eq!(surrounding.utf16_range(3..5), None);
    #[allow(clippy::reversed_empty_ranges)]
    let backwards = surrounding.utf16_range(3..2);
    assert_eq!(backwards, None);
    // A caret at the very end, and an empty document.
    let at_end = Surrounding::from_utf16(&units, 5, 5).unwrap();
    assert_eq!((at_end.start, at_end.end), (4, 4));
    let empty = Surrounding::from_utf16(&[], 0, 0).unwrap();
    assert_eq!((empty.text.as_str(), empty.start, empty.end), ("", 0, 0));
    // A selection that cuts the emoji in two, or lies outside the text.
    assert!(Surrounding::from_utf16(&units, 2, 4).is_none());
    assert!(Surrounding::from_utf16(&units, 1, 2).is_none());
    assert!(Surrounding::from_utf16(&units, 4, 6).is_none());
    assert!(Surrounding::from_utf16(&units, 4, 3).is_none());
    // A broken surrogate is one character, which no reconversion takes.
    let broken = [0x732b, 0xd83d, 0x732b];
    let surrounding = Surrounding::from_utf16(&broken, 2, 3).unwrap();
    assert_eq!(surrounding.text, "猫\u{fffd}猫");
    assert_eq!((surrounding.start, surrounding.end), (2, 3));
    assert_eq!(surrounding.utf16_range(2..3), Some(2..3));
    let mut rig = Rig::new();
    let whole = Surrounding::from_utf16(&broken, 0, 3).unwrap();
    assert!(rig.reconvert(&whole).reconverted.is_none());
    assert_eq!(rig.reconvert(&surrounding).reconverted, Some(2..3));
}
