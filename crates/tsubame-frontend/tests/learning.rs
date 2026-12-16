//! What the host learns from the frontend, and what it must not: commits
//! in private places, and commits the user takes back at once.

mod common;

use common::{Call, Rig};
use tsubame_frontend::{Engine, Key, KeyEvent, Policy};
use tsubame_ipc::proto::Chosen;

fn ctrl_z() -> KeyEvent {
    KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::Char('z'))
    }
}

/// Converts ねこ and commits its second candidate, which teaches the host.
fn commit_the_second_candidate(rig: &mut Rig) {
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[ネコ]");
    rig.key(Key::Enter);
}

#[test]
fn choosing_a_candidate_teaches_the_host() {
    let mut rig = Rig::new();
    assert_eq!(rig.lessons(), 0);
    commit_the_second_candidate(&mut rig);
    assert!(rig.lessons() > 0);
    // And it shows: the choice comes first now.
    rig.type_keys("neko");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[ネコ]");
}

#[test]
fn the_host_hears_which_commits_the_user_chose() {
    let mut rig = Rig::new();
    // From the list: another candidate than the engine's first.
    commit_the_second_candidate(&mut rig);
    assert_eq!(rig.engine.chosen, [("ネコ".to_string(), Chosen::List)]);
    // Accepted as converted (the choice comes first now): a plain commit.
    rig.type_keys("neko");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[ネコ]");
    rig.key(Key::Enter);
    // Written out by a conversion key, while typing or converting.
    rig.type_keys("neko");
    rig.key(Key::Katakana);
    rig.key(Key::Enter);
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[ねこ]");
    rig.key(Key::Enter);
    // Committed as typed: a plain commit.
    rig.type_keys("neko");
    rig.key(Key::Enter);
    assert_eq!(
        rig.engine.chosen,
        [
            ("ネコ".to_string(), Chosen::List),
            ("ネコ".to_string(), Chosen::Key),
            ("ねこ".to_string(), Chosen::Key),
        ]
    );
    assert_eq!(rig.document, "ネコネコネコねこねこ");
}

#[test]
fn a_choice_made_per_phrase_is_learned_per_phrase() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    rig.key(Key::Right);
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "猫が|[肴を]");
    rig.key(Key::Enter);
    assert!(rig.lessons() >= 1);
    // The phrase alone is written the way it was chosen in the sentence.
    rig.type_keys("sakanawo");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[肴を]");
}

#[test]
fn a_private_place_puts_the_connection_into_secure_input() {
    let mut rig = Rig::new();
    rig.machine.enter(Policy::Private, &mut rig.engine);
    rig.take_calls();
    commit_the_second_candidate(&mut rig);
    assert_eq!(rig.document, "ネコ");
    let calls = rig.take_calls();
    // Before anything else is sent.
    assert_eq!(calls.first(), Some(&Call::SetSecure(true)));
    assert_eq!(calls.last(), Some(&Call::Commit("ネコ".to_string())));
    let status = rig.user_data();
    assert!(status.secure_input);
    assert_eq!(status.lessons, 0, "nothing was kept");

    // Said once per connection, not once per key.
    commit_the_second_candidate(&mut rig);
    let calls = rig.take_calls();
    assert!(!calls.contains(&Call::SetSecure(true)), "{calls:?}");
    assert_eq!(rig.user_data().lessons, 0);

    // Somewhere ordinary again: out of secure input before the first key.
    rig.machine.enter(Policy::Normal, &mut rig.engine);
    rig.take_calls();
    commit_the_second_candidate(&mut rig);
    let calls = rig.take_calls();
    assert_eq!(calls.first(), Some(&Call::SetSecure(false)));
    let status = rig.user_data();
    assert!(!status.secure_input);
    assert!(status.lessons > 0);
}

#[test]
fn a_new_connection_is_put_into_secure_input_again() {
    let mut rig = Rig::new();
    rig.machine.enter(Policy::Private, &mut rig.engine);
    rig.type_keys("ne");
    rig.kill_host();
    rig.start_host();
    rig.take_calls();
    rig.type_keys("ko");
    let calls = rig.take_calls();
    // The request that found the connection dead, then the new one is
    // told what it is before it is told the composition.
    assert_eq!(
        calls,
        [
            Call::Input("k".to_string()),
            Call::SetSecure(true),
            Call::SetReading("ね".to_string()),
            Call::Input("k".to_string()),
            Call::Input("o".to_string()),
        ]
    );
    rig.key(Key::Space);
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert!(rig.user_data().secure_input);
    assert_eq!(rig.user_data().lessons, 0);
}

#[test]
fn a_host_without_secure_input_is_not_told_what_was_committed_in_private() {
    let mut rig = Rig::new();
    rig.engine.version_1 = true;
    rig.machine.enter(Policy::Private, &mut rig.engine);
    rig.take_calls();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫");
    let calls = rig.take_calls();
    assert_eq!(calls.first(), Some(&Call::SetSecure(true)));
    assert!(
        calls.iter().all(|call| !matches!(call, Call::Commit(_))),
        "{calls:?}"
    );
    assert_eq!(calls.last(), Some(&Call::Cancel));
    // Asked once; it will not learn the setting while it runs.
    rig.type_keys("neko");
    rig.key(Key::Enter);
    let calls = rig.take_calls();
    assert!(!calls.contains(&Call::SetSecure(true)), "{calls:?}");
    assert_eq!(calls.last(), Some(&Call::Cancel));
}

#[test]
fn a_host_that_returns_at_the_commit_is_told_it_is_secure_first() {
    let mut rig = Rig::new();
    rig.machine.enter(Policy::Private, &mut rig.engine);
    rig.type_keys("neko");
    rig.key(Key::Space);
    // The host goes away with the conversion on screen, which the next
    // key finds out, and is back for the commit: a connection that has
    // been told nothing yet.
    rig.kill_host();
    rig.key(Key::Space);
    assert!(!rig.machine.engine_available());
    rig.start_host();
    rig.wait_for_retry();
    rig.take_calls();
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこ");
    let calls = rig.take_calls();
    assert_eq!(
        calls,
        [
            Call::SetSecure(true),
            Call::SetReading("ねこ".to_string()),
            Call::Commit("ねこ".to_string()),
        ]
    );
    let status = rig.user_data();
    assert!(status.secure_input);
    assert_eq!(status.lessons, 0);

    // If it cannot be told, it is not told the commit either.
    let mut rig = Rig::new();
    rig.machine.enter(Policy::Private, &mut rig.engine);
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.kill_host();
    rig.key(Key::Space);
    rig.start_host();
    rig.wait_for_retry();
    rig.take_calls();
    rig.engine.fail_next = Some(tsubame_frontend::EngineError::Unavailable);
    rig.key(Key::Enter);
    let calls = rig.take_calls();
    assert!(
        calls.iter().all(|call| !matches!(call, Call::Commit(_))),
        "{calls:?}"
    );
    assert_eq!(rig.user_data().lessons, 0);
}

#[test]
fn ctrl_z_right_after_a_commit_takes_the_lesson_back() {
    let mut rig = Rig::new();
    commit_the_second_candidate(&mut rig);
    assert!(rig.lessons() > 0);
    rig.take_calls();
    // The key is the application's; the machine only watches it pass.
    assert!(!rig.press(ctrl_z()).eaten);
    assert_eq!(rig.take_calls(), [Call::UndoCommit]);
    assert_eq!(rig.lessons(), 0);
    assert_eq!(rig.machine.stats().commits_undone, 1);
    // Once: a second Ctrl+Z undoes something else.
    rig.press(ctrl_z());
    assert_eq!(rig.take_calls(), []);
    // The host converts as if it had never been taught.
    rig.type_keys("neko");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]");
}

#[test]
fn deleting_all_of_a_commit_at_once_takes_the_lesson_back() {
    let mut rig = Rig::new();
    commit_the_second_candidate(&mut rig);
    rig.take_calls();
    rig.key(Key::Backspace);
    assert_eq!(rig.take_calls(), [], "one character is still there");
    assert!(rig.lessons() > 0);
    rig.key(Key::Modifier); // Shift on its own is not a key
    rig.key(Key::Backspace);
    assert_eq!(rig.take_calls(), [Call::UndoCommit]);
    assert_eq!(rig.lessons(), 0);
    assert_eq!(rig.document, "");
    rig.key(Key::Backspace);
    assert_eq!(rig.take_calls(), []);
}

#[test]
fn anything_in_between_ends_the_chance() {
    // Another key that goes to the application.
    let mut rig = Rig::new();
    commit_the_second_candidate(&mut rig);
    rig.take_calls();
    rig.key(Key::Left);
    rig.press(ctrl_z());
    rig.key(Key::Backspace);
    rig.key(Key::Backspace);
    assert_eq!(rig.take_calls(), []);
    assert!(rig.lessons() > 0);

    // A key the machine takes.
    let mut rig = Rig::new();
    commit_the_second_candidate(&mut rig);
    rig.key(Key::Space);
    rig.take_calls();
    rig.press(ctrl_z());
    assert_eq!(rig.take_calls(), []);

    // Part of it deleted, then Ctrl+Z: that undoes the deleting.
    let mut rig = Rig::new();
    commit_the_second_candidate(&mut rig);
    rig.take_calls();
    rig.key(Key::Backspace);
    rig.press(ctrl_z());
    rig.key(Key::Backspace);
    assert_eq!(rig.take_calls(), []);

    // The focus moved.
    let mut rig = Rig::new();
    commit_the_second_candidate(&mut rig);
    rig.machine.enter(Policy::Normal, &mut rig.engine);
    rig.take_calls();
    rig.press(ctrl_z());
    assert_eq!(rig.take_calls(), []);
    assert!(rig.lessons() > 0);

    // Direct input was switched on.
    let mut rig = Rig::new();
    commit_the_second_candidate(&mut rig);
    rig.key(Key::ModeOff);
    rig.take_calls();
    rig.press(ctrl_z());
    assert_eq!(rig.take_calls(), []);
}

#[test]
fn only_a_commit_the_host_heard_on_this_connection_is_taken_back() {
    // The host was restarted in between: its last commit is not ours.
    let mut rig = Rig::new();
    commit_the_second_candidate(&mut rig);
    rig.kill_host();
    rig.start_host();
    // (Looking for an update is how an idle frontend notices that its
    // connection has ended.)
    assert!(rig.engine.inner.poll_update().is_none());
    rig.wait_for_retry();
    rig.take_calls();
    rig.press(ctrl_z());
    assert_eq!(rig.take_calls(), []);
    assert_eq!(rig.machine.stats().commits_undone, 0);

    // In a private place there is nothing to take back.
    let mut rig = Rig::new();
    rig.machine.enter(Policy::Private, &mut rig.engine);
    commit_the_second_candidate(&mut rig);
    rig.take_calls();
    rig.press(ctrl_z());
    assert_eq!(rig.take_calls(), []);

    // A composition the application ended: where the cursor is now is
    // unknown.
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    rig.machine.composition_terminated(&mut rig.engine);
    rig.take_calls();
    rig.press(ctrl_z());
    assert_eq!(rig.take_calls(), []);
}
