//! The lists on screen for an application that draws them itself
//! (Windows' UI-less mode, `ITfCandidateListUIElement`): the whole list of
//! candidates it reads, and what selecting, choosing and leaving do, in the
//! candidate window and in the list of suggestions, against the keys that
//! do the same. The kanji rig's dictionary has 150 single kanji read
//! `ねこ`, so `neko` has several pages.

mod common;

use common::Rig;
use tsubame_frontend::machine::PAGE_SIZE;
use tsubame_frontend::{Key, Phase};

/// A rig converting `neko`, its candidate window open with the second
/// candidate selected.
fn listing() -> Rig {
    let mut rig = Rig::with_kanji();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert_eq!(rig.page().selected, 1);
    rig
}

#[test]
fn the_whole_list_has_every_page_and_the_selection_in_it() {
    let mut rig = listing();
    let list = rig.machine.candidate_list().expect("the list is open");
    let page = rig.page();
    assert_eq!(list.selected, 1);
    assert_eq!(list.items.len(), page.total);
    assert_eq!(&list.items[..PAGE_SIZE], &page.items[..]);
    rig.key(Key::PageDown);
    let list = rig.machine.candidate_list().expect("still open");
    let page = rig.page();
    assert_eq!(list.selected, page.position - 1);
    assert_eq!(list.items[list.selected], page.items[page.selected]);
}

#[test]
fn there_is_no_whole_list_without_the_window() {
    let mut rig = Rig::with_kanji();
    rig.type_keys("neko");
    assert!(rig.machine.candidate_list().is_none(), "typing");
    rig.key(Key::Space);
    assert!(rig.machine.candidate_list().is_none(), "converted, no list");
    rig.key(Key::Space);
    assert!(rig.machine.candidate_list().is_some());
}

#[test]
fn selecting_moves_the_selection_as_the_keys_do() {
    let mut selected = listing();
    let mut keyed = listing();
    // Down to the twelfth candidate, on the second page.
    for _ in 0..10 {
        keyed.key(Key::Space);
    }
    let out = selected.select(11);
    assert!(out.changed);
    assert_eq!(selected.page(), keyed.page());
    assert_eq!(selected.preedit(), keyed.preedit());
    assert_eq!(selected.machine.phase(), Phase::Converting);
    // The same one again changes nothing, and past the end nothing either.
    assert!(!selected.select(11).changed);
    let total = selected.page().total;
    assert!(!selected.select(total).changed);
    assert_eq!(selected.page(), keyed.page());
}

#[test]
fn choosing_the_selected_one_is_its_digit() {
    let mut chosen = listing();
    let mut typed = listing();
    chosen.select(13);
    typed.select(13);
    let on_page = chosen.page().selected;
    chosen.choose(on_page);
    typed.key(Key::Char(char::from_digit(on_page as u32 + 1, 10).unwrap()));
    assert!(chosen.machine.candidates().is_none(), "the window closes");
    assert_eq!(chosen.preedit(), typed.preedit());
}

#[test]
fn leaving_the_candidate_window_is_escape() {
    let mut closed = listing();
    let mut escaped = listing();
    closed.select(5);
    escaped.select(5);
    let out = closed.close_list();
    escaped.key(Key::Escape);
    assert!(out.changed);
    assert!(closed.machine.candidates().is_none());
    assert_eq!(closed.preedit(), escaped.preedit());
    assert_eq!(closed.machine.phase(), escaped.machine.phase());
    // Closed already: nothing more.
    assert!(!closed.close_list().changed);
}

#[test]
fn selecting_a_suggestion_is_tab_and_leaving_is_escape() {
    let mut selected = Rig::with_suggestions();
    let mut keyed = Rig::with_suggestions();
    selected.type_keys("niho");
    keyed.type_keys("niho");
    assert_eq!(
        selected.machine.suggestions().unwrap().items,
        ["日本", "日本語"]
    );
    assert!(
        selected.machine.candidate_list().is_none(),
        "not candidates"
    );

    assert!(selected.select(1).changed);
    keyed.key(Key::Tab);
    keyed.key(Key::Tab);
    assert_eq!(selected.machine.suggestions(), keyed.machine.suggestions());
    assert_eq!(selected.preedit(), keyed.preedit());
    assert!(!selected.select(1).changed, "already selected");
    assert!(!selected.select(2).changed, "past the end");

    assert!(selected.close_list().changed);
    keyed.key(Key::Escape);
    assert_eq!(selected.machine.suggestions(), keyed.machine.suggestions());
    assert_eq!(selected.machine.suggestions().unwrap().selected, None);
    assert_eq!(selected.preedit(), keyed.preedit());
    assert!(!selected.close_list().changed, "out of the list already");

    // Chosen, as Finalize does after a selection: the one selected.
    selected.select(1);
    let on = selected.machine.suggestions().unwrap().selected.unwrap();
    let out = selected.choose(on);
    assert_eq!(out.commit.as_deref(), Some("日本語"));
}
