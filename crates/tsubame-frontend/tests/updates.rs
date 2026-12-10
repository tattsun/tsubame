//! Pushed updates in the "Space to convert" flow: a better answer may
//! replace a conversion the user has not worked on, and nothing else.

mod common;

use std::time::Duration;

use common::{Call, Rig};
use tsubame_frontend::{Key, KeyEvent, Phase};

/// A conversion of two phrases, untouched.
fn converted() -> Rig {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]|魚を");
    assert!(rig.machine.wants_poll());
    rig
}

const BETTER: &[(&str, &str)] = &[
    ("ねこ", "ネコ"),
    ("が", "が"),
    ("さかな", "肴"),
    ("を", "を"),
];

#[test]
fn an_untouched_conversion_takes_the_better_answer() {
    let mut rig = converted();
    rig.push_update(BETTER);
    let out = rig.machine.poll(&mut rig.engine);
    assert!(out.changed && !out.eaten && out.commit.is_none());
    // The phrases stay where the update has a word boundary too.
    assert_eq!(rig.preedit(), "[ネコが]|肴を");
    assert_eq!(rig.machine.stats().updates_applied, 1);
    assert!(!rig.machine.wants_poll(), "it was the last one");
    // What was shown before is the next candidate.
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]|肴を");
    let all = rig.all_candidates();
    assert_eq!(&all[..2], ["ネコが", "猫が"]);
    rig.key(Key::Up);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ネコが肴を");
}

#[test]
fn nothing_the_user_chose_is_replaced() {
    type Touch = fn(&mut Rig);
    let touches: [(&str, Touch); 7] = [
        ("next candidate", |rig| {
            rig.key(Key::Space);
        }),
        ("focus moved", |rig| {
            rig.key(Key::Right);
        }),
        ("focus key that moved nothing", |rig| {
            rig.key(Key::Home);
        }),
        ("resized", |rig| {
            rig.press(KeyEvent::shifted(Key::Left));
        }),
        ("resize that did nothing", |rig| {
            rig.key(Key::End);
            rig.press(KeyEvent::shifted(Key::Right));
        }),
        ("written out", |rig| {
            rig.key(Key::Katakana);
        }),
        ("list opened", |rig| {
            rig.key(Key::PageDown);
        }),
    ];
    for (name, touch) in touches {
        let mut rig = converted();
        touch(&mut rig);
        let shown = (rig.machine.preedit(), rig.machine.candidates());
        assert!(!rig.machine.wants_poll(), "{name}");
        rig.push_update(BETTER);
        rig.engine.polls = 0;
        let out = rig.machine.poll(&mut rig.engine);
        assert!(!out.changed, "{name}");
        assert_eq!(shown, (rig.machine.preedit(), rig.machine.candidates()));
        assert_eq!(rig.engine.polls, 0, "{name}: not even looked at");
        assert_eq!(rig.machine.stats().updates_applied, 0);
    }
}

#[test]
fn an_update_is_not_looked_at_while_typing() {
    let mut rig = Rig::new();
    rig.type_keys("nekoga");
    assert!(!rig.machine.wants_poll());
    rig.push_update(&[("ねこが", "ネコが")]);
    rig.engine.polls = 0;
    let out = rig.machine.poll(&mut rig.engine);
    assert!(!out.changed);
    assert_eq!(rig.engine.polls, 0);
    assert_eq!(rig.preedit(), "ねこが");
    // It is still there when Space asks for the conversion, and is what
    // the user sees first.
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[ネコが]");
    assert_eq!(rig.machine.stats().updates_applied, 1);
    // Nothing to poll for with nothing composed.
    rig.key(Key::Enter);
    assert!(!rig.machine.wants_poll());
    assert!(!rig.machine.poll(&mut rig.engine).changed);
}

#[test]
fn phrases_the_update_does_not_have_become_one() {
    // A word of the update runs across the boundary between two phrases.
    let mut rig = converted();
    rig.push_update(&[("ねこがさかな", "猫が魚"), ("を", "ヲ")]);
    assert!(rig.machine.poll(&mut rig.engine).changed);
    assert_eq!(rig.preedit(), "[猫が魚ヲ]");
    // It can still be taken apart by hand.
    rig.press(KeyEvent::shifted(Key::Left));
    assert_eq!(rig.preedit().matches('|').count(), 1);

    // An update without words: one phrase.
    let mut rig = converted();
    rig.push_update(&[]);
    rig.engine.pushed.as_mut().unwrap().candidates[0].text = "ネコが肴を".to_string();
    assert!(rig.machine.poll(&mut rig.engine).changed);
    assert_eq!(rig.preedit(), "[ネコが肴を]");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が魚を]", "what was shown is next");

    // Words that are not a split of the reading are not trusted.
    let mut rig = converted();
    rig.push_update(&[("ねこ", "ネコ"), ("さかなを", "肴を")]);
    assert!(rig.machine.poll(&mut rig.engine).changed);
    assert_eq!(rig.preedit(), "[ネコ肴を]");
}

#[test]
fn an_update_that_says_the_same_or_is_for_something_else_changes_nothing() {
    let mut rig = converted();
    rig.push_update(&[("ねこが", "猫が"), ("さかなを", "魚を")]);
    let out = rig.machine.poll(&mut rig.engine);
    assert!(!out.changed);
    assert_eq!(rig.preedit(), "[猫が]|魚を");
    assert_eq!(rig.machine.stats().updates_ignored, 1);
    assert!(!rig.machine.wants_poll());

    // For another state of the reading.
    let mut rig = converted();
    rig.push_update(BETTER);
    rig.engine.pushed.as_mut().unwrap().revision += 1;
    assert!(!rig.machine.poll(&mut rig.engine).changed);
    assert_eq!(rig.preedit(), "[猫が]|魚を");
    assert!(rig.machine.wants_poll(), "the right one may still come");

    // Empty.
    let mut rig = converted();
    rig.push_update(BETTER);
    rig.engine.pushed.as_mut().unwrap().candidates.clear();
    assert!(!rig.machine.poll(&mut rig.engine).changed);

    // After Escape and more typing the reading is another one.
    let mut rig = converted();
    rig.push_update(BETTER);
    rig.key(Key::Escape);
    rig.type_keys("ta");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]|魚を|た");
    assert_eq!(rig.machine.stats().updates_applied, 0);
}

#[test]
fn a_function_key_conversion_waits_for_nothing() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Katakana);
    assert!(!rig.machine.wants_poll());
    rig.push_update(&[("ねこ", "猫")]);
    assert!(!rig.machine.poll(&mut rig.engine).changed);
    assert_eq!(rig.preedit(), "[ネコ]");
}

#[test]
fn a_real_host_pushes_and_the_frontend_takes_it() {
    // The host's stand-in for the neural lane answers every reading a
    // second time, with its second-best conversion first.
    let mut rig = Rig::with_updates(Duration::from_millis(1));
    rig.type_keys("neko");
    rig.take_calls();
    rig.key(Key::Space);
    if rig.preedit() == "[猫]" {
        assert!(rig.machine.wants_poll());
        assert!(rig.poll_until_changed(Duration::from_secs(20)));
    }
    assert_eq!(rig.preedit(), "[ネコ]");
    assert_eq!(rig.machine.phase(), Phase::Converting);
    assert_eq!(rig.machine.stats().updates_applied, 1);
    assert!(!rig.machine.wants_poll());
    // Looking for it asked the host nothing.
    assert_eq!(rig.take_calls(), [Call::Phrases(vec![])]);
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫");
}

#[test]
fn a_real_update_that_comes_after_the_user_chose_is_dropped() {
    let mut rig = Rig::with_updates(Duration::from_millis(150));
    rig.type_keys("neko");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]", "the update is not there yet");
    rig.key(Key::Down);
    rig.key(Key::Down);
    let shown = rig.preedit();
    assert_ne!(shown, "[ネコ]");
    assert!(!rig.poll_until_changed(Duration::from_millis(400)));
    assert_eq!(rig.preedit(), shown);
    rig.key(Key::Enter);
    // The next composition is not disturbed by it either.
    rig.type_keys("sakana");
    rig.key(Key::Space);
    rig.key(Key::Right);
    assert!(!rig.poll_until_changed(Duration::from_millis(400)));
    assert_eq!(rig.preedit(), "[魚]");
}
