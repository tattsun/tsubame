//! The classic flow, typed through a real engine host: kana while typing,
//! Space to convert, candidates, Enter to commit.

mod common;

use common::{Call, Rig};
use tsubame_frontend::{Key, KeyEvent, Phase, Policy};

#[test]
fn typing_shows_kana_and_pending_keys() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    assert_eq!(rig.preedit(), "ね");
    rig.type_keys("k");
    assert_eq!(rig.preedit(), "ねk");
    rig.type_keys("o");
    assert_eq!(rig.preedit(), "ねこ");
    assert_eq!(rig.machine.phase(), Phase::Composing);
    assert_eq!(rig.document, "");
    assert!(rig.machine.candidates().is_none());
}

#[test]
fn enter_commits_the_kana() {
    let mut rig = Rig::new();
    rig.type_keys("nihon");
    assert_eq!(rig.preedit(), "にほn");
    rig.key(Key::Enter);
    // A lone n at the end is ん, as in the reading that would be converted.
    assert_eq!(rig.document, "にほん");
    assert_eq!(rig.preedit(), "");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    let calls = rig.take_calls();
    assert_eq!(calls.last(), Some(&Call::Commit("にほん".to_string())));
}

#[test]
fn space_converts_and_enter_commits() {
    let mut rig = Rig::new();
    rig.type_keys("nihongo");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[日本語]");
    assert_eq!(rig.machine.phase(), Phase::Converting);
    // The window opens on the second Space, not the first.
    assert!(rig.machine.candidates().is_none());
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本語");
    assert_eq!(rig.preedit(), "");
}

#[test]
fn space_again_walks_the_candidates() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]");
    rig.key(Key::Space);
    let page = rig.page();
    assert_eq!(page.items[0], "猫");
    assert_eq!(page.items[1], "ネコ");
    // The reading itself is always on offer.
    assert!(page.items.contains(&"ねこ".to_string()));
    assert_eq!(page.selected, 1);
    assert_eq!((page.position, page.total), (2, page.items.len()));
    assert_eq!(rig.preedit(), "[ネコ]");

    // Up goes back, and past the first candidate to the last.
    rig.key(Key::Up);
    assert_eq!(rig.preedit(), "[猫]");
    rig.key(Key::Up);
    assert_eq!(rig.page().selected, page.total - 1);
    // Down and Space go forward, and wrap.
    rig.key(Key::Down);
    assert_eq!(rig.preedit(), "[猫]");
    rig.press(KeyEvent::shifted(Key::Space));
    assert_eq!(rig.page().selected, page.total - 1);
    rig.key(Key::Space);
    rig.key(Key::Convert);
    assert_eq!(rig.preedit(), "[ネコ]");

    rig.key(Key::Enter);
    assert_eq!(rig.document, "ネコ");
    assert!(rig.machine.candidates().is_none());
}

#[test]
fn a_sentence_is_split_into_segments_that_take_the_focus_in_turn() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawotaberu");
    assert_eq!(rig.preedit(), "ねこがさかなをたべる");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]|魚を|食べる");

    rig.key(Key::Right);
    assert_eq!(rig.preedit(), "猫が|[魚を]|食べる");
    assert!(rig.machine.candidates().is_none());
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "猫が|[肴を]|食べる");
    let all = rig.all_candidates();
    assert_eq!(&all[..2], ["魚を", "肴を"]);
    // The reading itself is always on offer, both ways.
    assert!(all.contains(&"さかなを".to_string()));
    assert!(all.contains(&"サカナヲ".to_string()));

    // Moving the focus closes the window and keeps the choice.
    rig.key(Key::Right);
    assert!(rig.machine.candidates().is_none());
    assert_eq!(rig.preedit(), "猫が|肴を|[食べる]");
    rig.key(Key::Right);
    assert_eq!(rig.preedit(), "猫が|肴を|[食べる]", "no wrapping");
    rig.key(Key::Home);
    assert_eq!(rig.preedit(), "[猫が]|肴を|食べる");
    rig.key(Key::Left);
    assert_eq!(rig.preedit(), "[猫が]|肴を|食べる");
    rig.key(Key::End);
    assert_eq!(rig.preedit(), "猫が|肴を|[食べる]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が肴を食べる");
}

#[test]
fn the_host_keeps_the_reading_while_candidates_are_looked_up() {
    let mut rig = Rig::new();
    rig.type_keys("nekoga");
    rig.take_calls();
    rig.key(Key::Space);
    assert_eq!(rig.take_calls(), [Call::Phrases(vec![])]);
    rig.key(Key::Space); // looks up the phrase's candidates
    assert_eq!(rig.take_calls(), [Call::PhrasePage(vec![(3, None)], 0)]);
    // Once per phrase: walking the list asks nothing.
    rig.key(Key::Space);
    rig.key(Key::Up);
    assert_eq!(rig.take_calls(), []);
    rig.key(Key::Enter);
    // The host still has the whole reading, and pairs the commit with it.
    assert_eq!(rig.take_calls(), [Call::Commit(rig.document.clone())]);
}

#[test]
fn digits_pick_from_the_open_window() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]|魚を");
    rig.key(Key::Space);
    let page = rig.page();
    let third = page.items[2].clone();
    rig.key(Key::Char('3'));
    // Picked, window closed, focus on the next segment.
    assert!(rig.machine.candidates().is_none());
    assert_eq!(rig.preedit(), format!("{third}|[魚を]"));
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_eq!(rig.document, format!("{third}肴を"));

    // A digit with no candidate behind it does nothing. (The dictionary
    // has one way to write xyz; the block of its forms comes after it.)
    rig.type_keys("xyz");
    rig.key(Key::Space);
    rig.key(Key::Space);
    let shown = rig.page().items.len();
    assert!(shown < 9, "the fixture has few ways to write this");
    let beyond = char::from_digit(shown as u32 + 1, 10).unwrap();
    let out = rig.key(Key::Char(beyond));
    assert!(out.eaten && !out.changed);
    assert!(rig.machine.candidates().is_some());
    // 0 picks nothing: it is typed, like any other character.
    rig.key(Key::Char('0'));
    assert_eq!(rig.preedit(), "０");
}

#[test]
fn a_digit_without_a_window_is_typed() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Char('2'));
    assert_eq!(rig.document, "猫");
    assert_eq!(rig.preedit(), "２");
    assert_eq!(rig.machine.phase(), Phase::Composing);
}

#[test]
fn pages() {
    let mut rig = Rig::new();
    rig.engine.padding = 20;
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    let total = rig.page().total;
    assert!(total > 20, "{total}");
    assert_eq!(rig.page().items.len(), 9);
    assert_eq!(rig.page().position, 2);

    rig.key(Key::PageDown);
    assert_eq!((rig.page().position, rig.page().selected), (10, 0));
    rig.key(Key::Char('2'));
    let chosen = rig.preedit();
    rig.key(Key::Space);
    // The eleventh candidate was picked; Space moves on to the twelfth.
    assert_eq!(rig.page().position, 12);
    assert_ne!(rig.preedit(), chosen);

    rig.key(Key::PageUp);
    assert_eq!(rig.page().position, 1);
    rig.key(Key::PageUp);
    assert_eq!(rig.page().position, 1, "there is no page before the first");
    for _ in 0..10 {
        rig.key(Key::PageDown);
    }
    let last_page_start = (total - 1) / 9 * 9 + 1;
    assert_eq!(rig.page().position, last_page_start);
    assert_eq!(rig.page().items.len(), total - last_page_start + 1);

    // PageDown opens the window too.
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::PageDown);
    assert_eq!(rig.page().position, 1);
}

#[test]
fn typing_on_commits_the_conversion_and_starts_the_next() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    let out = rig.key(Key::Char('g'));
    assert_eq!(out.commit.as_deref(), Some("猫"));
    assert_eq!(rig.preedit(), "g");
    rig.type_keys("a");
    assert_eq!(rig.preedit(), "が");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が");
}

#[test]
fn escape_and_backspace_leave_a_conversion() {
    for key in [Key::Escape, Key::Backspace] {
        let mut rig = Rig::new();
        rig.type_keys("neko");
        rig.key(Key::Space);
        rig.key(key);
        assert_eq!(rig.preedit(), "ねこ");
        assert_eq!(rig.machine.phase(), Phase::Composing);
        assert!(rig.machine.candidates().is_none());
        // Typing continues where it was.
        rig.type_keys("ga");
        assert_eq!(rig.preedit(), "ねこが");
        rig.key(Key::Space);
        assert_eq!(rig.preedit(), "[猫が]");
        rig.key(Key::Enter);
        assert_eq!(rig.document, "猫が");
    }
}

#[test]
fn backspace_while_typing() {
    let mut rig = Rig::new();
    rig.type_keys("nek");
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "ね");
    rig.type_keys("ko");
    assert_eq!(rig.preedit(), "ねこ");
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "ね");
    let out = rig.key(Key::Backspace);
    assert!(out.eaten && out.changed);
    assert_eq!(rig.preedit(), "");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    // With nothing composed, Backspace belongs to the application again.
    let out = rig.key(Key::Backspace);
    assert!(!out.eaten);
    assert_eq!(rig.document, "");
}

#[test]
fn escape_while_typing_drops_the_composition() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.take_calls();
    let out = rig.key(Key::Escape);
    assert!(out.eaten && out.changed && out.commit.is_none());
    assert_eq!(rig.preedit(), "");
    assert_eq!(rig.document, "");
    assert_eq!(rig.take_calls(), [Call::Cancel]);
    // The next composition starts clean.
    rig.type_keys("ga");
    assert_eq!(rig.preedit(), "が");
}

#[test]
fn function_keys_write_kana() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Katakana);
    assert_eq!(rig.preedit(), "[ネコ]");
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[ねこ]");
    rig.key(Key::NonConvert);
    assert_eq!(rig.preedit(), "[ネコ]");
    // Nothing was converted yet: Space still does that.
    assert!(rig.machine.candidates().is_none());
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]");
    assert!(rig.machine.candidates().is_none());
    rig.key(Key::Hiragana);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこ");

    // In a conversion they apply to the focused segment.
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    rig.key(Key::Right);
    rig.key(Key::Katakana);
    assert_eq!(rig.preedit(), "猫が|[サカナヲ]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫がサカナヲ");
}

#[test]
fn keys_the_composition_has_no_use_for() {
    let mut rig = Rig::new();
    // Nothing composed: everything but characters and Space passes.
    for key in [Key::Enter, Key::Left, Key::Tab, Key::Escape, Key::Delete] {
        assert!(!rig.key(key).eaten, "{key:?}");
    }
    assert!(!rig.key(Key::Modifier).eaten);
    assert!(!rig.key(Key::Other).eaten);
    // Shortcuts pass.
    let ctrl_c = KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::Char('c'))
    };
    let alt_f = KeyEvent {
        alt: true,
        ..KeyEvent::plain(Key::Char('f'))
    };
    assert!(!rig.press(ctrl_c).eaten);
    assert!(!rig.press(alt_f).eaten);
    assert_eq!(rig.document, "");

    // While composing, and while converting: swallowed without effect,
    // except bare modifiers, unknown keys and Alt combinations.
    rig.type_keys("neko");
    for round in 0..2 {
        // The cursor is at the end: nothing behind it to delete or to
        // move over.
        for key in [Key::Tab, Key::Delete, Key::Right, Key::End, Key::Up] {
            if round == 1 && key != Key::Delete {
                // In a conversion the arrows move the focus or walk the
                // candidates, as Tab does.
                continue;
            }
            let out = rig.key(key);
            assert!(out.eaten && !out.changed, "{key:?}");
        }
        if round == 0 {
            // The arrows with Shift or Ctrl mean nothing while typing.
            let out = rig.press(KeyEvent::shifted(Key::Left));
            assert!(out.eaten && !out.changed);
            let out = rig.press(KeyEvent {
                ctrl: true,
                ..KeyEvent::plain(Key::Left)
            });
            assert!(out.eaten && !out.changed);
        }
        let out = rig.press(ctrl_c);
        assert!(out.eaten && !out.changed);
        assert!(!rig.key(Key::Modifier).eaten);
        assert!(!rig.key(Key::Other).eaten);
        assert!(!rig.press(alt_f).eaten);
        rig.document.clear();
        rig.key(Key::Space);
    }
    assert_eq!(rig.machine.phase(), Phase::Converting);
}

#[test]
fn switching_between_japanese_and_direct_input() {
    let mut rig = Rig::new();
    let out = rig.key(Key::ToggleMode);
    assert!(out.eaten && out.mode_changed);
    assert!(!rig.machine.is_open());
    rig.type_keys("neko");
    assert_eq!(rig.document, "neko");
    assert_eq!(rig.preedit(), "");
    assert!(!rig.key(Key::Space).eaten);
    // Switching to the mode that is already on is eaten and does nothing.
    let out = rig.key(Key::ModeOff);
    assert!(out.eaten && !out.mode_changed);

    let out = rig.key(Key::ModeOn);
    assert!(out.eaten && out.mode_changed);
    rig.type_keys("neko");
    assert_eq!(rig.preedit(), "ねこ");

    // 変換 switches Japanese input on from direct input, and converts
    // otherwise; with nothing composed it reconverts what is in the
    // document (tests/reconversion.rs), here an application that does not
    // say what that is.
    rig.key(Key::Enter);
    rig.key(Key::ModeOff);
    assert!(!rig.machine.is_open());
    rig.readable = false;
    let out = rig.key(Key::Convert);
    assert!(out.eaten && out.mode_changed);
    assert!(rig.machine.is_open());
    let out = rig.key(Key::Convert);
    assert!(out.eaten && !out.changed && out.reconvert.is_some());
    assert_eq!(rig.preedit(), "");
    rig.readable = true;
    rig.document.clear();
    rig.document.push_str("neko ");
    rig.type_keys("neko");

    // Switching in the middle of a composition commits it first.
    let out = rig.key(Key::ToggleMode);
    assert!(out.mode_changed);
    assert_eq!(out.commit.as_deref(), Some("ねこ"));
    assert_eq!(rig.document, "neko ねこ");
    assert_eq!(rig.preedit(), "");

    // The same from outside (the system's mode indicator).
    let out = rig.machine.set_open(true, &mut rig.engine);
    assert!(out.mode_changed && !out.eaten);
    rig.type_keys("ga");
    rig.key(Key::Space);
    let out = rig.machine.set_open(false, &mut rig.engine);
    rig.apply(&out);
    assert!(out.mode_changed);
    assert_eq!(rig.document, "neko ねこが");
    let out = rig.machine.set_open(false, &mut rig.engine);
    assert!(!out.mode_changed && !out.changed);
}

#[test]
fn a_secure_field_gets_nothing_and_tells_nothing() {
    let mut rig = Rig::new();
    let out = rig.machine.enter(Policy::Disabled, &mut rig.engine);
    assert!(!out.changed);
    rig.engine.calls.clear();
    rig.engine.questions = 0;

    rig.type_keys("hunter2");
    for key in [
        Key::Space,
        Key::Enter,
        Key::Backspace,
        Key::ToggleMode,
        Key::ModeOn,
    ] {
        assert!(!rig.key(key).eaten, "{key:?}");
    }
    // (The rig's document does what an application does with Backspace.)
    assert_eq!(rig.document, "hunter2");
    assert_eq!(rig.preedit(), "");
    assert_eq!(rig.take_calls(), []);
    assert_eq!(rig.engine.questions, 0, "the engine was not even asked");

    // Back in an ordinary field it works again.
    rig.machine.enter(Policy::Normal, &mut rig.engine);
    rig.type_keys("neko");
    assert_eq!(rig.preedit(), "ねこ");
}

#[test]
fn a_new_place_resets_the_left_context_once() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Enter);
    let calls = rig.take_calls();
    assert_eq!(calls.first(), Some(&Call::SetLeftContext(String::new())));
    // Typing on in the same place keeps what the host has collected.
    rig.type_keys("ga");
    rig.key(Key::Enter);
    let calls = rig.take_calls();
    assert!(
        !calls
            .iter()
            .any(|call| matches!(call, Call::SetLeftContext(_))),
        "{calls:?}"
    );
    // Another document: the context the host has is not this one's.
    rig.machine.enter(Policy::Normal, &mut rig.engine);
    rig.type_keys("wo");
    let calls = rig.take_calls();
    assert_eq!(calls.first(), Some(&Call::SetLeftContext(String::new())));
}

#[test]
fn finishing_commits_what_is_displayed() {
    let mut rig = Rig::new();
    let out = rig.machine.finish(&mut rig.engine);
    assert!(!out.changed && out.commit.is_none());

    rig.type_keys("nihon");
    let out = rig.machine.finish(&mut rig.engine);
    assert_eq!(out.commit.as_deref(), Some("にほん"));
    assert_eq!(rig.machine.phase(), Phase::Idle);

    rig.type_keys("nekoga");
    rig.key(Key::Space);
    rig.key(Key::Space);
    let shown = rig.machine.preedit().unwrap().text();
    let out = rig.machine.finish(&mut rig.engine);
    assert_eq!(out.commit, Some(shown));
    assert!(rig.machine.candidates().is_none());
}

#[test]
fn a_composition_the_application_ended_is_forgotten_not_committed_again() {
    let mut rig = Rig::new();
    rig.type_keys("nek");
    rig.take_calls();
    let out = rig.machine.composition_terminated(&mut rig.engine);
    assert!(out.changed && out.commit.is_none() && !out.eaten);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    // The document kept what was on screen; the host hears that.
    assert_eq!(rig.take_calls(), [Call::Commit("ねk".to_string())]);

    rig.type_keys("nekoga");
    rig.key(Key::Space);
    rig.key(Key::Space);
    let shown = rig.machine.preedit().unwrap().text();
    rig.take_calls();
    let out = rig.machine.composition_terminated(&mut rig.engine);
    assert!(out.changed && out.commit.is_none());
    assert!(rig.machine.candidates().is_none());
    assert_eq!(rig.take_calls().last(), Some(&Call::Commit(shown)));

    // Nothing composed: nothing happens.
    let out = rig.machine.composition_terminated(&mut rig.engine);
    assert!(!out.changed);
    assert_eq!(rig.take_calls(), []);
}

#[test]
fn entering_a_new_place_drops_a_composition_that_was_left_behind() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    let out = rig.machine.enter(Policy::Normal, &mut rig.engine);
    assert!(out.changed && out.commit.is_none());
    assert_eq!(rig.machine.phase(), Phase::Idle);
    rig.type_keys("ga");
    assert_eq!(rig.preedit(), "が");
}

#[test]
fn digits_and_punctuation_go_through_the_composer() {
    let mut rig = Rig::new();
    rig.type_keys("a1,.");
    assert_eq!(rig.preedit(), "あ１、。");
    rig.key(Key::Enter);
    rig.type_keys("NEKO");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "あ１、。NEKO");
}
