//! Suggestions while typing: the list under the composition, its keys, and
//! what the host is told. Through a real host with the fixture dictionary.

mod common;

use common::{Call, Rig};
use tsubame_frontend::{InputMode, Key, KeyEvent, Keymap, Phase, Policy, Preset};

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

/// In kana input the list works the same on the kana typed. With nothing
/// selected a digit key types its kana; with an entry selected it takes
/// that entry, as in the candidate list; any other key takes the selected
/// entry and types its kana.
#[test]
fn kana_input_types_into_the_list_and_on_from_it() {
    let kana = |key, kana| KeyEvent::kana(key, kana, false);
    let mut rig = Rig::with_suggestions();
    rig.machine.set_kana_input(true);
    rig.press(kana('i', 'に'));
    rig.press(kana('-', 'ほ'));
    assert_eq!(rig.typing(), "にほ^");
    assert_eq!(listed(&rig), ["日本", "日本語"]);

    rig.press(kana('2', 'ふ'));
    assert_eq!(rig.typing(), "にほふ^");
    rig.key(Key::Backspace);
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    rig.key(Key::Tab);
    rig.press(kana('2', 'ふ'));
    assert_eq!(rig.document, "日本語");
    assert_eq!(rig.machine.phase(), Phase::Idle);

    rig.press(kana('i', 'に'));
    rig.press(kana('-', 'ほ'));
    rig.key(Key::Tab);
    assert_eq!(listed(&rig), ["[日本語]", "日本"]);
    rig.press(kana('u', 'な'));
    assert_eq!(rig.document, "日本語日本語");
    assert_eq!(rig.typing(), "な^");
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

#[test]
fn atok_and_kotoeri_keys_work_the_list_as_google_japanese_input_binds_them() {
    for preset in [Preset::Atok, Preset::Kotoeri] {
        let name = preset.name();
        let mut rig = Rig::with_suggestions();
        rig.machine.set_keymap(preset.keymap());
        // Down and Tab enter the list; in it, Space and Tab move on.
        rig.type_keys("niho");
        rig.key(Key::Down);
        assert_eq!(listed(&rig), ["[日本]", "日本語"], "{name}");
        rig.key(Key::Space);
        assert_eq!(listed(&rig), ["日本", "[日本語]"], "{name}");
        rig.key(Key::Tab);
        assert_eq!(listed(&rig), ["[日本]", "日本語"], "{name}");
        // Escape is Cancel in both: back to what was typed.
        rig.key(Key::Escape);
        assert_eq!(rig.typing(), "にほ^", "{name}");
        rig.key(Key::Tab);
        assert_eq!(listed(&rig), ["[日本]", "日本語"], "{name}");
        rig.key(Key::Enter);
        assert_eq!(rig.document, "日本", "{name}");

        // Shift+Enter commits the first suggestion without entering the
        // list.
        rig.document.clear();
        rig.type_keys("niho");
        assert_eq!(listed(&rig), ["日本", "日本語"], "{name}");
        rig.press(with(Key::Enter, false, true));
        assert_eq!(rig.document, "日本", "{name}");
        assert_eq!(rig.machine.phase(), Phase::Idle, "{name}");

        // Ctrl+Delete in the list forgets an entry of the history.
        rig.type_keys("niho");
        rig.key(Key::Down);
        rig.take_calls();
        rig.press(with(Key::Delete, true, false));
        assert_eq!(
            rig.take_calls(),
            [Call::ForgetSuggestion(
                "にほん".to_string(),
                "日本".to_string()
            )],
            "{name}"
        );
        rig.key(Key::Escape);
        rig.key(Key::Escape);
    }

    // ATOK: Up and Down walk the list, Ctrl+Enter commits the first.
    let mut rig = Rig::with_suggestions();
    rig.machine.set_keymap(Preset::Atok.keymap());
    rig.type_keys("niho");
    rig.key(Key::Down);
    rig.key(Key::Down);
    assert_eq!(listed(&rig), ["日本", "[日本語]"]);
    rig.key(Key::Up);
    assert_eq!(listed(&rig), ["[日本]", "日本語"]);
    rig.key(Key::Escape);
    rig.press(with(Key::Enter, true, false));
    assert_eq!(rig.document, "日本");
    // Without suggestions, Down commits what was typed, as in ATOK.
    rig.document.clear();
    rig.machine.set_keymap(Preset::Atok.keymap());
    rig.type_keys("xyz");
    assert!(rig.machine.suggestions().is_none());
    rig.key(Key::Down);
    assert_eq!(rig.machine.phase(), Phase::Idle);

    // Kotoeri: Ctrl+N enters the list.
    let mut rig = Rig::with_suggestions();
    rig.machine.set_keymap(Preset::Kotoeri.keymap());
    rig.type_keys("niho");
    rig.press(with(Key::Char('n'), true, false));
    assert_eq!(listed(&rig), ["[日本]", "日本語"]);
}

#[test]
fn the_users_table_rebinds_the_suggestion_keys() {
    let mut rig = Rig::with_suggestions();
    let (keymap, problems) = Preset::MsIme.keymap().overlaid(
        "Suggestion\tShift Enter\tCommitFirstSuggestion\n\
         Composition\tTab\tNone\n\
         Composition\tShift Tab\tNone\n\
         Suggestion\tCtrl Down\tPredictAndConvert\n\
         Prediction\tCtrl Delete\tNone\n\
         Prediction\tDelete\tDeleteSelectedCandidate\n",
    );
    assert_eq!(problems, []);
    rig.machine.set_keymap(std::sync::Arc::new(keymap));
    rig.type_keys("niho");
    rig.press(with(Key::Enter, false, true));
    assert_eq!(rig.document, "日本");
    // Tab does nothing now; Ctrl+Down enters the list.
    rig.type_keys("niho");
    rig.key(Key::Tab);
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    rig.press(with(Key::Down, true, false));
    assert_eq!(listed(&rig), ["[日本]", "日本語"]);
    // Ctrl+Delete leaves the list (it is no list key any more) and then
    // deletes nothing at the end of the composition; Delete forgets.
    rig.take_calls();
    rig.press(with(Key::Delete, true, false));
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    assert!(rig.take_calls().is_empty());
    rig.key(Key::Down);
    rig.key(Key::Delete);
    assert_eq!(
        rig.take_calls(),
        [Call::ForgetSuggestion(
            "にほん".to_string(),
            "日本".to_string()
        )]
    );
    // An empty table: no key enters the list.
    let mut rig = Rig::with_suggestions();
    rig.machine
        .set_keymap(std::sync::Arc::new(Keymap::default()));
    rig.type_keys("niho");
    rig.key(Key::Tab);
    rig.key(Key::Down);
    assert_eq!(listed(&rig), ["日本", "日本語"]);
}

#[test]
fn the_list_is_only_for_hiragana() {
    let mut rig = Rig::with_suggestions();
    rig.type_keys("niho");
    rig.key(Key::Tab);
    assert_eq!(rig.preedit(), "日本");
    // A mode key mid-composition: the list goes, the reading stays.
    let out = rig.key(Key::KatakanaKey);
    assert!(out.mode_changed);
    assert_eq!(rig.machine.input_mode(), InputMode::FullKatakana);
    assert!(rig.machine.suggestions().is_none());
    assert_eq!(rig.typing(), "ニホ^");
    // Tab does nothing then.
    rig.key(Key::Tab);
    assert_eq!(rig.typing(), "ニホ^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ニホ");
}

#[test]
fn tab_while_converting_is_the_next_candidate_in_atok_and_kotoeri() {
    for preset in [Preset::Atok, Preset::Kotoeri] {
        let mut rig = Rig::with_suggestions();
        rig.machine.set_keymap(preset.keymap());
        rig.type_keys("nihon");
        rig.key(Key::Space);
        assert_eq!(rig.machine.phase(), Phase::Converting);
        let first = rig.preedit();
        rig.key(Key::Tab);
        assert_ne!(rig.preedit(), first, "{}", preset.name());
        rig.press(with(Key::Tab, false, true));
        assert_eq!(rig.preedit(), first, "{}", preset.name());
    }
}

/// While the host restarts, keys stay in the composition until it is back.
/// The list the old host gave was for another composition and is not shown
/// meanwhile; once the new host has caught up it lists again for what is
/// there, and its keys work as before.
#[test]
fn the_list_comes_back_with_a_restarted_host() {
    let patience = std::time::Duration::from_secs(20);
    let mut rig = Rig::restarting_with_suggestions();
    rig.type_keys("niho");
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    rig.kill_host();
    rig.key(Key::Char('n'));
    assert_eq!(rig.preedit(), "にほn");
    assert!(listed(&rig).is_empty());

    rig.wait_for_retry();
    rig.start_host();
    assert!(rig.tick_until_done(patience));
    assert_eq!(rig.preedit(), "にほn");
    let shown = listed(&rig);
    assert!(shown.contains(&"日本語".to_string()), "{shown:?}");
    rig.key(Key::Tab);
    assert!(
        listed(&rig)
            .first()
            .is_some_and(|item| item.starts_with('['))
    );
}

/// Enter pressed while the host is away waits for it (the keys are not yet
/// kana), and then commits what was typed: never a suggestion, even if the
/// host that is back has some for it.
#[test]
fn enter_while_the_host_restarts_commits_what_was_typed() {
    let patience = std::time::Duration::from_secs(20);
    let mut rig = Rig::restarting_with_suggestions();
    rig.type_keys("niho");
    assert!(!listed(&rig).is_empty());
    rig.kill_host();
    rig.key(Key::Char('n'));
    rig.key(Key::Enter);
    assert_eq!(rig.preedit(), "にほn", "the commit waits for the host");

    rig.wait_for_retry();
    rig.start_host();
    assert!(rig.tick_until_done(patience));
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert!(rig.document.starts_with("にほ"), "{}", rig.document);
    assert!(!rig.document.contains('日'), "{}", rig.document);
}

/// No list while a host that was started is still loading, however often
/// the timer asks: the first list after a restart comes from the host's
/// answer, for what is typed then.
#[test]
fn no_list_while_the_host_loads() {
    let patience = std::time::Duration::from_secs(20);
    let mut rig = Rig::restarting_with_suggestions();
    rig.type_keys("niho");
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    rig.kill_host();
    rig.key(Key::Char('n'));
    assert!(listed(&rig).is_empty());

    rig.start_host_held();
    rig.wait_for_retry();
    rig.key(Key::Char('g'));
    assert_eq!(rig.preedit(), "にほng");
    for _ in 0..5 {
        rig.tick();
        assert!(listed(&rig).is_empty());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    rig.key(Key::Tab);
    assert!(
        listed(&rig).is_empty(),
        "Tab enters no list from the old host"
    );

    rig.release_host();
    assert!(rig.tick_until_done(patience));
    assert_eq!(rig.preedit(), "にほんg");
    assert_eq!(listed(&rig), ["日本語"]);
}

/// A list key pressed after the host went away but before anything else
/// was typed works on the list that is shown: it was given for exactly the
/// text that is there, and committing an entry needs no host.
#[test]
fn the_list_shown_when_the_host_dies_still_commits() {
    let mut rig = Rig::restarting_with_suggestions();
    rig.type_keys("niho");
    assert_eq!(listed(&rig), ["日本", "日本語"]);
    rig.kill_host();
    rig.key(Key::Tab);
    assert_eq!(listed(&rig), ["[日本]", "日本語"]);
    rig.key(Key::Enter);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.document, "日本");
}
