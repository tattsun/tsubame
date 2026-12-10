//! Suggestions while typing: the list under the composition, its keys, and
//! what the host is told. Through a real host with the fixture dictionary.

mod common;

use common::{Call, Rig};
use tsubame_frontend::{Key, KeyEvent, Phase, Policy};

fn with(key: Key, ctrl: bool, shift: bool) -> KeyEvent {
    KeyEvent {
        ctrl,
        shift,
        ..KeyEvent::plain(key)
    }
}

/// The suggestions on screen, with the selected one in brackets.
fn listed(rig: &Rig) -> Vec<String> {
    let Some(list) = rig.machine.suggestions() else {
        return Vec::new();
    };
    list.items
        .iter()
        .enumerate()
        .map(|(at, item)| {
            if list.selected == Some(at) {
                format!("[{item}]")
            } else {
                item.clone()
            }
        })
        .collect()
}

#[test]
fn suggestions_are_listed_under_the_composition_and_picked_with_tab() {
    let mut rig = Rig::with_suggestions();
    rig.type_keys("niho");
    assert_eq!(rig.typing(), "にほ^");
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    // From the dictionary: nothing to remove.
    assert_eq!(rig.machine.suggestions().unwrap().removable, [false, false]);

    // Tab and Down enter at the top, and move down; Shift+Tab and Up move
    // up; all of them go round. The composition shows the selection.
    rig.key(Key::Tab);
    assert_eq!(listed(&rig), ["[日本]", "日本語"]);
    assert_eq!(rig.preedit(), "日本");
    rig.key(Key::Tab);
    assert_eq!(listed(&rig), ["日本", "[日本語]"]);
    rig.key(Key::Down);
    assert_eq!(listed(&rig), ["[日本]", "日本語"]);
    rig.press(with(Key::Tab, false, true));
    assert_eq!(listed(&rig), ["日本", "[日本語]"]);
    rig.key(Key::Up);
    assert_eq!(listed(&rig), ["[日本]", "日本語"]);
    rig.key(Key::Space);
    assert_eq!(listed(&rig), ["日本", "[日本語]"]);
    assert_eq!(rig.preedit(), "日本語");

    rig.take_calls();
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本語");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(rig.machine.suggestions().is_none());
    assert_eq!(rig.take_calls(), [Call::Commit("日本語".to_string())]);

    // What was committed is suggested from the first character on, and
    // can be removed.
    rig.type_keys("ni");
    assert_eq!(listed(&rig), ["日本語"]);
    assert_eq!(rig.machine.suggestions().unwrap().removable, [true]);
    // Shift+Tab enters at the bottom.
    rig.press(with(Key::Tab, false, true));
    assert_eq!(listed(&rig), ["[日本語]"]);
}

#[test]
fn the_list_is_left_with_escape_and_taken_by_typing_on() {
    let mut rig = Rig::with_suggestions();
    rig.type_keys("niho");
    rig.key(Key::Down);
    assert_eq!(rig.preedit(), "日本");
    // Escape leaves the list, with what was typed; a second one ends the
    // composition as usual.
    rig.key(Key::Escape);
    assert_eq!(rig.typing(), "にほ^");
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    rig.key(Key::Escape);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.document, "");

    // Backspace too leaves the list, and deletes nothing.
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Backspace);
    assert_eq!(rig.typing(), "にほ^");
    rig.key(Key::Backspace);
    assert_eq!(rig.typing(), "に^");
    rig.key(Key::Escape);

    // A digit takes that suggestion.
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Char('2'));
    assert_eq!(rig.document, "日本語");
    assert_eq!(rig.machine.phase(), Phase::Idle);

    // Typing on takes the selected one and starts the next composition.
    rig.document.clear();
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Tab);
    // (What was committed before comes first now.)
    assert_eq!(listed(&rig), ["日本語", "[日本]"]);
    rig.type_keys("wo");
    assert_eq!(rig.document, "日本");
    assert_eq!(rig.typing(), "を^");

    // Another key leaves the list and then does what it does: Left moves
    // the cursor, and with it away from the end there are no suggestions.
    rig.key(Key::Escape);
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Left);
    assert_eq!(rig.typing(), "に^ほ");
    assert!(rig.machine.suggestions().is_none());
    // Back at the end, the next key brings them again (日本 first: it was
    // committed last).
    rig.key(Key::End);
    rig.type_keys("n");
    assert_eq!(listed(&rig), ["日本", "日本語"]);
}

#[test]
fn ctrl_delete_forgets_what_was_typed_before_but_not_a_dictionary_word() {
    let mut rig = Rig::with_suggestions();
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Tab);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本語");

    rig.type_keys("niho");
    assert_eq!(listed(&rig), ["日本語", "日本"]);
    assert_eq!(rig.machine.suggestions().unwrap().removable, [true, false]);
    rig.key(Key::Tab);
    rig.take_calls();
    rig.press(with(Key::Delete, true, false));
    assert_eq!(
        rig.take_calls(),
        [Call::ForgetSuggestion(
            "にほんご".to_string(),
            "日本語".to_string()
        )]
    );
    // Gone from the list; the selection is on what took its place.
    assert_eq!(listed(&rig), ["[日本]"]);
    rig.press(with(Key::Delete, true, false));
    assert!(rig.take_calls().is_empty());
    assert_eq!(listed(&rig), ["[日本]"]);

    // And gone from the host.
    rig.key(Key::Escape);
    rig.key(Key::Escape);
    rig.type_keys("ni");
    assert!(rig.machine.suggestions().is_none());
}

#[test]
fn a_suggestion_taken_back_at_once_is_not_remembered() {
    let mut rig = Rig::with_suggestions();
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Tab);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本語");
    // Ctrl+Z as the next key: the host takes the commit back.
    rig.press(KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::Char('z'))
    });
    assert!(rig.take_calls().contains(&Call::UndoCommit));
    rig.document.clear();
    rig.type_keys("ni");
    assert!(rig.machine.suggestions().is_none());
    rig.key(Key::Escape);

    // Ctrl+Backspace puts the composition back as it was typed.
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本");
    rig.press(with(Key::Backspace, true, false));
    assert_eq!(rig.document, "");
    assert_eq!(rig.typing(), "にほ^");
    // The host forgot that commit too: what is suggested is the
    // dictionary's, in its order.
    rig.type_keys("n");
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    assert_eq!(rig.machine.suggestions().unwrap().removable, [false, false]);
}

#[test]
fn nothing_is_suggested_where_it_should_not_be() {
    // A frontend that did not ask.
    let mut rig = Rig::new();
    rig.type_keys("niho");
    assert!(rig.machine.suggestions().is_none());
    // Tab has nothing to pick from: it is swallowed.
    let out = rig.key(Key::Tab);
    assert!(out.eaten && !out.changed);
    drop(rig);

    // A private field: the host keeps and suggests nothing.
    let mut rig = Rig::with_suggestions();
    rig.machine.enter(Policy::Private, &mut rig.engine);
    rig.type_keys("niho");
    assert!(rig.machine.suggestions().is_none());
    rig.key(Key::Enter);
    assert_eq!(rig.document, "にほ");
    rig.machine.enter(Policy::Normal, &mut rig.engine);
    rig.type_keys("niho");
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    rig.key(Key::Escape);

    // A Latin run is not looked up.
    rig.type_keys("Niho");
    assert_eq!(rig.typing(), "Niho^");
    assert!(rig.machine.suggestions().is_none());
    rig.key(Key::Escape);

    // Without the engine the list goes: it would be for something else.
    rig.type_keys("niho");
    assert!(rig.machine.suggestions().is_some());
    rig.engine.down = true;
    rig.type_keys("n");
    assert!(rig.machine.suggestions().is_none());
}

#[test]
fn leaving_the_field_commits_the_suggestion_on_screen() {
    let mut rig = Rig::with_suggestions();
    rig.type_keys("niho");
    rig.key(Key::Tab);
    assert_eq!(rig.preedit(), "日本");
    let out = rig.machine.finish(&mut rig.engine);
    assert_eq!(out.commit.as_deref(), Some("日本"));
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(rig.take_calls().contains(&Call::Commit("日本".to_string())));

    // The application ending the composition keeps what it shows, and the
    // host hears of that text.
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Tab);
    rig.take_calls();
    rig.machine.composition_terminated(&mut rig.engine);
    assert!(
        rig.take_calls()
            .contains(&Call::Commit("日本語".to_string()))
    );
}
