//! The block of character forms at the bottom of every candidate list: the
//! phrase in hiragana and katakana, and the keys typed for it full-width,
//! as typed, capitalised and in small letters, each with its label, always
//! in that order and always last. The forms that a conversion key also
//! writes (F6, F7, F9, F10) are the same as the key's.
//! `docs/candidate-list.md` has the rules these tests follow.

mod common;

use std::time::Duration;

use common::{BLOCK, NEKO_FORMS, Rig, neko_forms};
use tsubame_frontend::{Key, KeyEvent, Phase};
use tsubame_ipc::proto::{Chosen, EnterMode};

/// The texts and labels of the last `BLOCK` entries of the list, read by
/// walking it once around.
fn block_of(rig: &mut Rig) -> Vec<(String, Option<&'static str>)> {
    let start = rig.page();
    let mut all = vec![(String::new(), None); start.total];
    for _ in 0..start.total {
        let page = rig.page();
        all[page.position - 1] = (page.items[page.selected].clone(), page.label(page.selected));
        rig.key(Key::Down);
    }
    assert_eq!(rig.page(), start);
    all.split_off(all.len() - BLOCK.min(all.len()))
}

fn labelled(forms: &[(&str, &str)]) -> Vec<(String, Option<&'static str>)> {
    forms
        .iter()
        .map(|(text, label)| (text.to_string(), Some(label_of(label))))
        .collect()
}

/// The `'static` label with this text.
fn label_of(text: &str) -> &'static str {
    tsubame_frontend::kana::Form::ALL
        .into_iter()
        .map(|form| form.label())
        .find(|label| *label == text)
        .expect("a label of the block")
}

/// The block ends the list of a phrase, after every candidate, each form
/// with its label; the candidates above it have none.
#[test]
fn the_block_ends_the_list_with_its_labels() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    let page = rig.page();
    assert_eq!(page.labels.len(), page.items.len());
    let all = rig.all_candidates();
    let candidates = all.len() - BLOCK;
    assert_eq!(all[candidates..], neko_forms());
    assert_eq!(block_of(&mut rig), labelled(&NEKO_FORMS));
    // Nothing above the block has a label.
    rig.select(0);
    for _ in 0..candidates {
        let page = rig.page();
        assert_eq!(page.label(page.selected), None, "{}", page.position);
        rig.key(Key::Down);
    }
    let page = rig.page();
    assert_eq!(page.label(page.selected), Some("すべてひらがな"));
}

/// Up from the first candidate goes round to the end of the list: the
/// block's last entry at once, whether the window was open or not, and
/// on up through it. Down from there goes round to the first.
#[test]
fn up_from_the_first_candidate_reaches_the_block_at_once() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    // The first Space converts; the window is closed.
    rig.key(Key::Space);
    assert!(rig.machine.candidates().is_none());
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.position, page.total);
    assert_eq!(page.items[page.selected], "neko");
    assert_eq!(page.label(page.selected), Some("すべて小文字"));
    assert_eq!(rig.preedit(), "[neko]");
    rig.key(Key::Up);
    assert_eq!(rig.preedit(), "[Neko]");
    rig.key(Key::Up);
    assert_eq!(rig.preedit(), "[neko]");
    rig.key(Key::Up);
    assert_eq!(rig.preedit(), "[ｎｅｋｏ]");
    // Round again: Down from the end is the first candidate.
    rig.key(Key::Down);
    rig.key(Key::Down);
    rig.key(Key::Down);
    assert_eq!(rig.page().position, rig.page().total);
    rig.key(Key::Down);
    assert_eq!(rig.page().position, 1);

    // With the window open on the first candidate, the same.
    rig.key(Key::Up);
    assert_eq!(rig.page().position, rig.page().total);
    // Escape goes back to what the phrase had before the window opened.
    rig.key(Key::Escape);
    assert!(rig.machine.candidates().is_none());
    assert_eq!(rig.preedit(), "[猫]");

    // Shift+Space, the other way through the list, does the same.
    rig.press(KeyEvent::shifted(Key::Space));
    assert_eq!(rig.preedit(), "[neko]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "neko");
}

/// Each form is what its conversion key writes: F6 and F7, F9 and F10 at
/// their first press, F10's capitalised spelling at its third. For the
/// whole composition while typing, and for the focused phrase of a
/// conversion.
#[test]
fn the_block_and_the_conversion_keys_agree() {
    let keys = [
        (Key::Hiragana, 1, 0),
        (Key::Katakana, 1, 1),
        (Key::FullAlphanumeric, 1, 2),
        (Key::HalfAlphanumeric, 1, 3),
        (Key::HalfAlphanumeric, 3, 4),
    ];
    let mut rig = Rig::new();
    for (key, presses, form) in keys {
        // The whole composition, as typed.
        rig.type_keys("nekoga");
        for _ in 0..presses {
            rig.key(key);
        }
        let written = rig.preedit().replace(['[', ']'], "");
        rig.key(Key::Escape);
        rig.key(Key::Escape);
        assert_eq!(rig.machine.phase(), Phase::Idle);
        rig.type_keys("nekoga");
        rig.key(Key::Space);
        // One phrase of it all: the list of the whole composition.
        while rig.preedit().contains('|') {
            rig.press(KeyEvent::shifted(Key::Right));
        }
        rig.key(Key::Space);
        let block = block_of(&mut rig);
        assert_eq!(block[form].0, written, "{key:?} x{presses}");
        rig.key(Key::Escape);
        rig.key(Key::Escape);
        rig.key(Key::Escape);

        // The second phrase of a conversion.
        rig.type_keys("nekogasakanawo");
        rig.key(Key::Space);
        rig.key(Key::Right);
        for _ in 0..presses {
            rig.key(key);
        }
        let written = rig.preedit();
        let written = written.rsplit('|').next().unwrap().replace(['[', ']'], "");
        rig.key(Key::Escape);
        rig.key(Key::Escape);
        rig.type_keys("nekogasakanawo");
        rig.key(Key::Space);
        rig.key(Key::Right);
        rig.key(Key::Space);
        let block = block_of(&mut rig);
        assert_eq!(block[form].0, written, "{key:?} x{presses}, a phrase");
        rig.key(Key::Escape);
        rig.key(Key::Escape);
        rig.key(Key::Escape);
    }
}

/// The letters are the keys as typed (F10's), whatever the reading made
/// of them: the laughter of `kusawww` is full-width `ｗｗｗ` in the reading,
/// and `www` in the letters. A Latin run keeps its capitals as typed.
#[test]
fn the_letters_are_the_keys_typed() {
    let mut rig = Rig::new();
    rig.type_keys("kusawww");
    assert_eq!(rig.preedit(), "くさｗｗｗ");
    rig.key(Key::Space);
    while rig.preedit().contains('|') {
        rig.press(KeyEvent::shifted(Key::Right));
    }
    rig.key(Key::Space);
    let block: Vec<String> = block_of(&mut rig)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    assert_eq!(
        block,
        [
            "くさｗｗｗ",
            "クサｗｗｗ",
            "ｋｕｓａｗｗｗ",
            "kusawww",
            "Kusawww",
            "kusawww"
        ]
    );
    // From the first, three up: 半角英字.
    rig.select(0);
    rig.key(Key::Up);
    rig.key(Key::Up);
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.label(page.selected), Some("半角英字"));
    rig.key(Key::Enter);
    assert_eq!(rig.document, "kusawww");

    rig.document.clear();
    rig.type_keys("Tsubame");
    rig.key(Key::Space);
    rig.key(Key::Up);
    rig.key(Key::Up);
    rig.key(Key::Up);
    assert_eq!(rig.preedit(), "[Tsubame]", "as typed");
    rig.key(Key::Up);
    assert_eq!(rig.preedit(), "[Ｔｓｕｂａｍｅ]");
    rig.key(Key::Down);
    rig.key(Key::Down);
    rig.key(Key::Down);
    assert_eq!(rig.preedit(), "[tsubame]", "in small letters");
}

/// Live conversion keeps the keys too: the block, and F9 and F10, spell
/// what was typed, not the kana.
#[test]
fn with_live_conversion_the_letters_are_the_keys_typed() {
    let mut rig = Rig::new();
    rig.live_on("steady,burst=off,adapt=off,pause=60000", EnterMode::Twice);
    rig.type_keys("kusawww");
    assert!(rig.machine.is_live());
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[kusawww]");
    rig.key(Key::Escape);
    rig.key(Key::Escape);
    assert_eq!(rig.machine.phase(), Phase::Idle);

    rig.type_keys("nekoga");
    assert!(rig.machine.is_live());
    assert!(rig.poll_until_shown("猫が", Duration::from_secs(5)) || rig.preedit() == "ねこが");
    rig.key(Key::Space);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    while rig.preedit().contains('|') {
        rig.press(KeyEvent::shifted(Key::Right));
    }
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.items[page.selected], "nekoga");
    assert_eq!(page.label(page.selected), Some("すべて小文字"));
    rig.key(Key::Up);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "Nekoga");

    // Typed, deleted and typed again at the end: still known.
    rig.document.clear();
    rig.type_keys("nekp");
    rig.key(Key::Backspace);
    rig.type_keys("o");
    rig.key(Key::FullAlphanumeric);
    assert_eq!(rig.preedit(), "[ｎｅｋｏ]");
    rig.key(Key::Enter);
    // Edited elsewhere than at the end: the keys before are not known,
    // so F10 writes the kana there, as for an ordinary composition.
    rig.type_keys("nekoga");
    rig.key(Key::Left);
    rig.key(Key::Backspace);
    rig.key(Key::HalfAlphanumeric);
    let written = rig.preedit();
    assert!(!written.contains("neko"), "{written}");
    rig.key(Key::Escape);
    rig.key(Key::Escape);
}

/// In kana input the keys spell nothing: the block has the two kana forms
/// alone. So does the list of a reconversion, whose keys are not known.
#[test]
fn without_romaji_keys_the_block_is_the_kana() {
    let mut rig = Rig::new();
    rig.machine.set_kana_input(true);
    // ね is the , key, こ the B key.
    rig.press(KeyEvent::kana(',', 'ね', false));
    rig.press(KeyEvent::kana('b', 'こ', false));
    rig.key(Key::Space);
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.items[page.selected], "ネコ");
    assert_eq!(page.label(page.selected), Some("すべてカタカナ"));
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.items[page.selected], "ねこ");
    assert_eq!(page.label(page.selected), Some("すべてひらがな"));
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.label(page.selected), None, "above the block");
    rig.key(Key::Escape);
    rig.key(Key::Escape);
    rig.key(Key::Escape);
    rig.machine.set_kana_input(false);

    rig.document = "猫".to_string();
    rig.selection = Some((0, 1));
    rig.key(Key::Convert);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    rig.key(Key::Escape);
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.items[page.selected], "ネコ");
    assert_eq!(page.label(page.selected), Some("すべてカタカナ"));
}

/// A form can be among the candidates above as well (ネコ, ねこ): the
/// candidate keeps its place there and the block has it too, so that
/// neither moves.
#[test]
fn a_form_among_the_candidates_is_in_both_places() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[ネコ]", "the second candidate");
    let all = rig.all_candidates();
    assert_eq!(all[1], "ネコ");
    assert_eq!(all.iter().filter(|text| *text == "ネコ").count(), 2);
    assert_eq!(all[all.len() - BLOCK + 1], "ネコ");
}

/// A digit and a click pick from the block as from any page; what is
/// committed from it is a choice made with a conversion key, as F6 to F10
/// are, and teaches nothing odd: letters for a reading are no lesson.
#[test]
fn a_choice_from_the_block_is_a_choice_made_with_a_key() {
    let mut rig = Rig::new();
    let lessons = rig.lessons();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Up);
    // The block's last page: the digit of 先頭だけ大文字 on it.
    let page = rig.page();
    let digit = page.selected; // the one above the last, from 1
    rig.key(Key::Char(char::from_digit(digit as u32, 10).unwrap()));
    assert!(rig.machine.candidates().is_none());
    assert_eq!(rig.preedit(), "[Neko]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "Neko");
    assert_eq!(rig.engine.chosen, [("Neko".to_string(), Chosen::Key)]);
    assert_eq!(rig.lessons(), lessons, "letters are no lesson for ねこ");

    // In small letters, by a click on it.
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Up);
    let page = rig.page();
    rig.choose(page.selected);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "Nekoneko");
    assert_eq!(rig.lessons(), lessons);
    // The next conversion is as before: nothing was learned.
    rig.type_keys("neko");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫]");
    rig.key(Key::Escape);
    rig.key(Key::Escape);

    // Katakana from the block is what F7 is: a choice with a key, which
    // teaches the spelling as F7 does.
    let mut keyed = Rig::new();
    keyed.type_keys("neko");
    keyed.key(Key::Space);
    keyed.key(Key::Katakana);
    keyed.key(Key::Enter);
    let mut listed = Rig::new();
    listed.type_keys("neko");
    listed.key(Key::Space);
    for _ in 0..BLOCK - 1 {
        listed.key(Key::Up);
    }
    assert_eq!(listed.preedit(), "[ネコ]");
    listed.key(Key::Enter);
    assert_eq!(keyed.engine.chosen, listed.engine.chosen);
    assert_eq!(keyed.engine.chosen, [("ネコ".to_string(), Chosen::Key)]);
    assert_eq!(keyed.lessons(), listed.lessons());
}

/// The list of a phrase that has no candidates but itself (the host is
/// away) still ends with the block: it needs no host.
#[test]
fn the_block_needs_no_host() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.kill_host();
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.total, 1 + BLOCK);
    assert_eq!(page.items[page.selected], "neko");
    assert_eq!(page.items[1..], neko_forms());
}
