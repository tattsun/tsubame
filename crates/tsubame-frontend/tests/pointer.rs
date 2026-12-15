//! What a pointer does to the lists on screen (a click on an entry, the
//! page controls and the wheel of the candidate window): the same as the
//! keys that do it, through a real host with the fixture dictionary. The
//! rig's dictionary has 150 single kanji read `ねこ`, so `neko` has
//! several pages.

mod common;

use common::Rig;
use tsubame_frontend::{Key, Phase};

/// A rig converting `neko`, its candidate window open on the first page
/// with the second candidate selected.
fn listing() -> Rig {
    let mut rig = Rig::with_kanji();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert_eq!(rig.page().selected, 1);
    rig
}

#[test]
fn a_click_on_a_candidate_does_what_its_digit_does() {
    for index in [0, 4, 8] {
        let mut clicked = listing();
        let mut typed = listing();
        let out = clicked.choose(index);
        typed.key(Key::Char(char::from_digit(index as u32 + 1, 10).unwrap()));
        assert!(out.changed);
        assert!(clicked.machine.candidates().is_none(), "the window closes");
        assert_eq!(clicked.preedit(), typed.preedit());
        assert_eq!(clicked.machine.phase(), Phase::Converting);
        // Nothing is committed: Enter does that, as after a digit.
        assert_eq!(clicked.document, "");
        clicked.key(Key::Enter);
        typed.key(Key::Enter);
        assert_eq!(clicked.document, typed.document);
    }
}

#[test]
fn a_click_below_the_last_candidate_does_nothing() {
    // The last page of the list has fewer than nine.
    let mut rig = listing();
    let before = rig.page();
    let out = rig.choose(9);
    assert!(!out.changed);
    assert_eq!(rig.page(), before);
    // Paged to the end of the list, a click past its last candidate does
    // nothing either.
    let mut position = 0;
    for _ in 0..40 {
        rig.turn(1);
        if rig.page().position == position {
            break;
        }
        position = rig.page().position;
    }
    let last = rig.page();
    assert!(!last.more, "{last:?}");
    assert_eq!(last.position + last.items.len() - 1, last.total, "{last:?}");
    if last.items.len() < 9 {
        let out = rig.choose(last.items.len());
        assert!(!out.changed);
        assert_eq!(rig.page(), last);
    }
}

#[test]
fn the_page_controls_turn_pages_as_page_down_and_page_up_do() {
    let mut pointed = listing();
    let mut keyed = listing();
    for by in [1, 1, -1, 1, 1, -1, -1, -1, -1] {
        let out = pointed.turn(by);
        keyed.key(if by > 0 { Key::PageDown } else { Key::PageUp });
        assert!(out.changed);
        assert_eq!(pointed.page(), keyed.page(), "after {by}");
        assert_eq!(pointed.preedit(), keyed.preedit());
    }
    // On the second page, a click picks from that page.
    pointed.turn(1);
    keyed.key(Key::PageDown);
    pointed.choose(2);
    keyed.key(Key::Char('3'));
    assert_eq!(pointed.preedit(), keyed.preedit());
}

#[test]
fn without_a_list_on_screen_pointing_does_nothing() {
    let mut rig = Rig::with_kanji();
    assert!(!rig.choose(0).changed);
    assert!(!rig.turn(1).changed);
    // Typing, with nothing suggested by this rig.
    rig.type_keys("neko");
    let before = rig.preedit();
    assert!(!rig.choose(0).changed);
    assert!(!rig.turn(1).changed);
    assert_eq!(rig.preedit(), before);
    // Converting, the window not open yet.
    rig.key(Key::Space);
    let before = rig.preedit();
    assert!(!rig.choose(0).changed);
    assert!(!rig.turn(1).changed);
    assert_eq!(rig.preedit(), before);
    assert!(rig.machine.candidates().is_none());
}

#[test]
fn a_click_on_a_suggestion_commits_it_entered_or_not() {
    // Not entered: the list is only shown.
    let mut rig = Rig::with_suggestions();
    rig.type_keys("niho");
    assert_eq!(rig.machine.suggestions().unwrap().items, ["日本", "日本語"]);
    let out = rig.choose(1);
    assert_eq!(out.commit.as_deref(), Some("日本語"));
    assert_eq!(rig.document, "日本語");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(rig.machine.suggestions().is_none());

    // Entered with Tab, another one clicked.
    rig.document.clear();
    rig.type_keys("niho");
    rig.key(Key::Tab);
    let first = rig.machine.suggestions().unwrap().items[0].clone();
    let other = rig.machine.suggestions().unwrap().items[1].clone();
    assert_eq!(rig.preedit(), first);
    rig.choose(1);
    assert_eq!(rig.document, other);

    // Past the last one: nothing.
    rig.document.clear();
    rig.type_keys("niho");
    let before = rig.typing();
    assert!(!rig.choose(5).changed);
    assert_eq!(rig.typing(), before);
}

#[test]
fn a_suggestion_taken_with_a_click_can_be_taken_back() {
    // As one taken with Enter: Ctrl+Backspace makes it the composition
    // that was typed again.
    let mut rig = Rig::with_suggestions();
    rig.type_keys("niho");
    rig.choose(1);
    assert_eq!(rig.document, "日本語");
    rig.press(tsubame_frontend::KeyEvent {
        ctrl: true,
        ..tsubame_frontend::KeyEvent::plain(Key::Backspace)
    });
    assert_eq!(rig.document, "");
    assert_eq!(rig.typing(), "にほ^");
}
