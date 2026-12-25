//! Phrases (文節): the engine's split of a sentence, making a phrase
//! shorter or longer, and choosing how each one is written.

mod common;

use common::{Call, Rig, pin};
use tsubame_frontend::{Key, KeyEvent, Phase};

fn shrink(rig: &mut Rig) -> tsubame_frontend::Outcome {
    rig.press(KeyEvent::shifted(Key::Left))
}

fn grow(rig: &mut Rig) -> tsubame_frontend::Outcome {
    rig.press(KeyEvent::shifted(Key::Right))
}

#[test]
fn shift_with_an_arrow_resizes_the_focused_phrase() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawotaberu");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]|魚を|食べる");
    rig.take_calls();

    // Shorter: the engine converts what follows again.
    let out = shrink(&mut rig);
    assert!(out.eaten && out.changed);
    assert_eq!(rig.preedit(), "[猫]|が|魚を|食べる");
    assert_eq!(rig.take_calls(), [Call::Phrases(vec![(2, None)])]);
    // Longer, past where it was.
    grow(&mut rig);
    assert_eq!(rig.preedit(), "[猫が]|魚を|食べる");
    grow(&mut rig);
    assert_eq!(rig.preedit(), "[猫がさ]|かな|を|食べる");
    assert_eq!(rig.machine.stats().resizes, 3);

    // What is shown is what is committed.
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫がさかなを食べる");
}

#[test]
fn a_phrase_is_at_least_one_character_and_at_most_the_rest() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    shrink(&mut rig);
    assert_eq!(rig.preedit(), "[ね]|こ");
    rig.take_calls();
    let out = shrink(&mut rig);
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.take_calls(), [], "nothing to ask");
    grow(&mut rig);
    assert_eq!(rig.preedit(), "[猫]");
    rig.take_calls();
    let out = grow(&mut rig);
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.take_calls(), []);

    // The last phrase can only become shorter.
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    rig.key(Key::End);
    assert_eq!(rig.preedit(), "猫が|[魚を]");
    assert!(!grow(&mut rig).changed);
    shrink(&mut rig);
    assert_eq!(rig.preedit(), "猫が|[魚]|を");
}

#[test]
fn what_was_chosen_before_the_focus_stays_and_is_the_context() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    // Choose another spelling for the first phrase, then work on the
    // second.
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[ネコが]|魚を");
    rig.key(Key::Right);
    rig.take_calls();
    shrink(&mut rig);
    assert_eq!(rig.preedit(), "ネコが|[魚]|を");
    // The engine was told how the first phrase is written.
    assert_eq!(
        rig.take_calls(),
        [Call::Phrases(vec![pin(3, "ネコが"), (3, None)])]
    );
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "ネコが|[肴]|を");
    assert_eq!(
        rig.take_calls(),
        [Call::PhrasePage(vec![pin(3, "ネコが"), (3, None)], 0)]
    );
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ネコが肴を");
}

#[test]
fn a_spelling_the_engine_does_not_have_is_no_obstacle() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    // Half-width katakana: nothing the dictionary can produce.
    rig.key(Key::HalfKatakana);
    assert_eq!(rig.preedit(), "[ﾈｺｶﾞ]|魚を");
    rig.key(Key::Right);
    rig.take_calls();
    shrink(&mut rig);
    assert_eq!(rig.preedit(), "ﾈｺｶﾞ|[魚]|を");
    // Asked with the spelling, then with the length alone.
    assert_eq!(
        rig.take_calls(),
        [
            Call::Phrases(vec![pin(3, "ﾈｺｶﾞ"), (3, None)]),
            Call::Phrases(vec![(3, None), (3, None)]),
        ]
    );
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "ﾈｺｶﾞ|[肴]|を");
    assert_eq!(
        rig.take_calls(),
        [
            Call::PhrasePage(vec![pin(3, "ﾈｺｶﾞ"), (3, None)], 0),
            Call::PhrasePage(vec![(3, None), (3, None)], 0),
        ]
    );
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ﾈｺｶﾞ肴を");
}

#[test]
fn resizing_closes_the_list_and_drops_what_was_chosen_from_there_on() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawo");
    rig.key(Key::Space);
    rig.key(Key::Right);
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "猫が|[肴を]");
    assert!(rig.machine.candidates().is_some());
    rig.key(Key::Home);
    shrink(&mut rig);
    // The phrases after the resized one are the engine's again.
    assert_eq!(rig.preedit(), "[猫]|が|魚を");
    assert!(rig.machine.candidates().is_none());
    // The resized phrase has its own candidates.
    rig.key(Key::Space);
    let all = rig.all_candidates();
    assert_eq!(&all[..2], ["猫", "ネコ"]);
    assert!(all.contains(&"ねこ".to_string()));
}

#[test]
fn each_phrase_is_asked_for_once_and_keeps_its_choice() {
    let mut rig = Rig::new();
    rig.type_keys("nekogasakanawotaberu");
    rig.key(Key::Space);
    rig.take_calls();
    rig.key(Key::Tab);
    rig.key(Key::Right);
    rig.key(Key::Tab);
    assert_eq!(rig.preedit(), "ネコが|[肴を]|食べる");
    assert_eq!(
        rig.take_calls(),
        [
            Call::PhrasePage(vec![(3, None)], 0),
            Call::PhrasePage(vec![pin(3, "ネコが"), (4, None)], 0),
        ]
    );
    // Back and forth: nothing more to ask, nothing forgotten.
    rig.key(Key::Left);
    rig.press(KeyEvent::shifted(Key::Tab));
    assert_eq!(rig.preedit(), "[猫が]|肴を|食べる");
    rig.key(Key::Right);
    rig.key(Key::Down);
    rig.key(Key::Up);
    assert_eq!(rig.preedit(), "猫が|[肴を]|食べる");
    assert_eq!(rig.take_calls(), []);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が肴を食べる");
    assert_eq!(rig.machine.phase(), Phase::Idle);
}

#[test]
fn a_reading_the_engine_has_no_phrases_for_is_one_phrase() {
    let mut rig = Rig::new();
    rig.type_keys("xyz");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[xyz]");
    rig.key(Key::Space);
    // The reading as it is, and the block of its forms (in which the
    // kana forms are the letters too: there are no kana to write).
    assert_eq!(
        rig.all_candidates(),
        ["xyz", "xyz", "xyz", "ｘｙｚ", "xyz", "Xyz", "xyz"]
    );
    rig.key(Key::Enter);
    assert_eq!(rig.document, "xyz");
}

#[test]
fn a_host_of_protocol_version_1_converts_whole_readings() {
    let mut rig = Rig::new();
    rig.engine.version_1 = true;
    rig.type_keys("nekogasakanawo");
    rig.take_calls();
    rig.key(Key::Space);
    // No phrases there: the best conversion, as one.
    assert_eq!(rig.preedit(), "[猫が魚を]");
    assert_eq!(rig.take_calls(), [Call::Phrases(vec![]), Call::Candidates]);
    rig.key(Key::Space);
    assert_eq!(
        rig.take_calls(),
        [Call::PhraseCandidates(vec![(7, None)]), Call::Candidates]
    );
    let all = rig.all_candidates();
    assert!(all.len() > 3, "{all:?}");
    assert_eq!(all[0], "猫が魚を");
    assert!(all.contains(&"ねこがさかなを".to_string()));
    // Resizing needs phrases; the keys are swallowed.
    rig.take_calls();
    let out = shrink(&mut rig);
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.preedit().matches('|').count(), 0);
    rig.key(Key::Enter);
    assert!(rig.document.ends_with('を'));
    assert_eq!(
        rig.take_calls().last(),
        Some(&Call::Commit(rig.document.clone()))
    );
}
