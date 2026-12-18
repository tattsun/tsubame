//! Tests of conversion with a user's data: their dictionary, what commits
//! teach, taking a commit back, the remembered word class, and phrases.
//!
//! As in the plain converter tests, results are checked against a
//! brute-force enumeration. The enumeration is told about the user's data
//! through what [`UserData`] writes to its files, so it shares neither the
//! lattice nor the index with the code under test.

use std::sync::Arc;

use super::tests::{Model, READINGS, Rng, reference_with};
use super::{CommitReport, FixedPhrase, Request, Session};
use crate::dict::Dictionary;
use crate::kana::to_katakana;
use crate::testutil::{NOUN, UNKNOWN, VERB, mini_dict};
use crate::user::UserData;
use crate::user::dictionary::{PosKind, UserEntry};
use crate::user::learning::LearningParams;

/// Parameters under which nothing fades, so that the files say exactly what
/// the converter applies.
fn no_fading() -> LearningParams {
    LearningParams {
        half_life: 0,
        ..LearningParams::default()
    }
}

/// Parameters under which every lesson holds against another lane, as
/// before TSU-94, for tests that read lessons through
/// [`UserData::taught`].
fn every_lesson_holds() -> LearningParams {
    LearningParams {
        protect_after: 0,
        refuse_after: 0,
        ..LearningParams::default()
    }
}

/// The lessons of a learning file: (reading, surface, weight, is a word).
fn lessons(user: &UserData) -> Vec<(String, String, i32, bool)> {
    user.learning_file()
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            (
                fields[0].to_string(),
                fields[1].to_string(),
                fields[2].parse().unwrap(),
                fields[4] == "w",
            )
        })
        .collect()
}

/// The weight of a lesson, from the learning file; 0 if there is none.
fn weight(user: &UserData, reading: &str, surface: &str) -> i32 {
    lessons(user)
        .iter()
        .find(|l| l.0 == reading && l.1 == surface)
        .map_or(0, |l| l.2)
}

/// What `user` means for conversion, from its files alone.
fn model(dict: &Dictionary, user: &UserData) -> Model {
    let params = user.params();
    let mut model = Model::default();
    let lessons = if user.learning_enabled() {
        lessons(user)
    } else {
        Vec::new()
    };
    let weight = |reading: &str, surface: &str| {
        lessons
            .iter()
            .find(|l| l.0 == reading && l.1 == surface)
            .map_or(0, |l| l.2)
    };
    let entries = user.entries();
    for entry in &entries {
        let class = match entry.kind() {
            PosKind::Class("verb-godan") => VERB,
            PosKind::Class(_) | PosKind::Unknown => NOUN,
            PosKind::SuggestionOnly => continue,
            PosKind::Suppress => {
                model
                    .suppressed
                    .insert((entry.reading.clone(), entry.word.clone()));
                continue;
            }
        };
        model.words.push((
            entry.reading.clone(),
            entry.word.clone(),
            class,
            if entry.conjugation().is_some() {
                params.user_verb_cost
            } else {
                params.user_word_cost
            } + weight(&entry.reading, &entry.word),
        ));
    }
    for (reading, surface, weight, word) in &lessons {
        let in_system = dict
            .lookup(reading)
            .any(|id| dict.surface(id) == surface.as_str());
        let in_user = entries
            .iter()
            .any(|e| e.reading == *reading && e.word == *surface);
        if in_system {
            model
                .adjust
                .insert((reading.clone(), surface.clone()), *weight);
        }
        if *word && !in_system && !in_user {
            model.words.push((
                reading.clone(),
                surface.clone(),
                UNKNOWN,
                params.learned_word_cost + weight,
            ));
        }
    }
    model
}

fn assert_matches_model(dict: &Dictionary, user: &UserData, session: &mut Session, reading: &str) {
    let expected = reference_with(dict, &model(dict, user), reading);
    session.set_left_context("");
    session.set_reading(reading);
    let candidates = session.candidates(4);
    assert_eq!(candidates.len(), expected.len().min(4), "{reading}");
    for (candidate, (cost, _)) in candidates.iter().zip(&expected) {
        assert_eq!(candidate.cost, *cost, "cost order for {reading}");
        let own = expected.iter().find(|(_, text)| *text == candidate.text);
        assert_eq!(
            own.map(|(cost, _)| *cost),
            Some(candidate.cost),
            "{reading}"
        );
    }
    let best = session.best().map(|c| (c.cost, c.text));
    assert_eq!(
        best.map(|b| b.0),
        expected.first().map(|e| e.0),
        "{reading}"
    );
}

fn best(session: &mut Session, reading: &str) -> String {
    session.set_reading(reading);
    session.best().map(|c| c.text).unwrap_or_default()
}

fn entry(reading: &str, word: &str, pos: &str) -> UserEntry {
    UserEntry::new(reading, word, pos).unwrap()
}

#[test]
fn user_words_are_offered_and_can_be_removed() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert_eq!(best(&mut session, "つばめ"), "つばめ");

    assert_eq!(user.add_entry(entry("つばめ", "燕", "名詞")), Ok(true));
    assert_eq!(user.add_entry(entry("つばめ", "燕", "名詞")), Ok(false));
    assert_eq!(best(&mut session, "つばめ"), "燕");
    let candidate = session.best().unwrap();
    assert_eq!(candidate.segments.len(), 1);
    assert!(candidate.segments[0].known);
    // In a sentence, with the class its part of speech maps to.
    assert_eq!(best(&mut session, "つばめがいる"), "燕がいる");
    assert_matches_model(&dict, &user, &mut session, "つばめがいる");

    // A session that never heard of the change sees it at its next reading.
    let mut other = Session::with_user_data(Arc::clone(&user));
    assert_eq!(best(&mut other, "つばめ"), "燕");
    assert_eq!(user.remove_entry("つばめ", "燕"), 1);
    assert_eq!(user.remove_entry("つばめ", "燕"), 0);
    assert_eq!(best(&mut other, "つばめ"), "つばめ");
    assert_eq!(best(&mut session, "つばめ"), "つばめ");
    assert_eq!(user.entry_count(), 0);
}

#[test]
fn a_change_of_user_data_is_seen_without_retyping() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("つばめ");
    assert_eq!(session.best().unwrap().text, "つばめ");
    user.add_entry(entry("つばめ", "燕", "名詞")).unwrap();
    // Same reading again: nothing to reuse from before the change.
    session.set_reading("つばめ");
    assert_eq!(session.best().unwrap().text, "燕");
    session.set_reading("つばめが");
    assert_eq!(session.best().unwrap().text, "燕が");
}

#[test]
fn suppressed_words_are_not_offered() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert_eq!(best(&mut session, "きょう"), "今日");
    user.add_entry(entry("きょう", "今日", "抑制単語")).unwrap();
    session.set_reading("きょう");
    let texts: Vec<String> = session.candidates(20).into_iter().map(|c| c.text).collect();
    assert_eq!(texts[0], "京");
    assert!(!texts.contains(&"今日".to_string()));
    // Only that reading's entry: 今日 inside another word is another entry.
    assert_matches_model(&dict, &user, &mut session, "きょうは");
    user.remove_entry("きょう", "今日");
    assert_eq!(best(&mut session, "きょう"), "今日");
}

#[test]
fn entries_that_are_only_kept_change_nothing() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    user.add_entry(entry("つばめ", "燕", "サジェストのみ"))
        .unwrap();
    assert_eq!(best(&mut session, "つばめ"), "つばめ");
    // A name tsubame does not know is kept and used as a noun.
    user.add_entry(entry("つばめ", "乙鳥", "どうぶつ")).unwrap();
    assert_eq!(best(&mut session, "つばめ"), "乙鳥");
    assert_eq!(user.entries()[1].pos, "どうぶつ");
}

#[test]
fn committing_another_candidate_puts_it_first() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert_eq!(best(&mut session, "はしをわたる"), "橋を渡る");
    let report = session.commit("端を渡る");
    assert!(report.recognized);
    assert!(report.learned > 0);
    assert_eq!(session.reading(), "");
    session.clear();
    assert_eq!(best(&mut session, "はしをわたる"), "端を渡る");
    // What was learned is about the word, not the sentence.
    assert_eq!(best(&mut session, "はしがいい"), "端がいい");
    // Committing the first candidate teaches nothing.
    session.set_reading("てんき");
    assert_eq!(
        session.commit("天気"),
        CommitReport {
            recognized: true,
            learned: 0
        }
    );
}

#[test]
fn one_correction_turns_a_strong_lesson_around() {
    let dict = mini_dict();
    // A strong preference for 箸, with nothing against 橋, such as a
    // learning file from before TSU-94 can hold (one commit of what was
    // shown could teach a stretch of preferred kana that way): made here by
    // one commit under a wide margin that changes only the committed word.
    let wide = UserData::with_params(
        Arc::clone(&dict),
        LearningParams {
            margin: 6000,
            penalize: false,
            ..no_fading()
        },
    );
    let mut session = Session::with_user_data(Arc::clone(&wide));
    session.set_reading("はし");
    session.commit("箸");
    let file = wide.learning_file();
    let corrected = |params: LearningParams| {
        let user = UserData::with_params(Arc::clone(&dict), params);
        user.load_learning(&file).unwrap();
        assert!(user.taught("はし", "箸") < -2000);
        assert_eq!(user.taught("はし", "橋"), 0);
        let mut session = Session::with_user_data(Arc::clone(&user));
        assert_eq!(best(&mut session, "はし"), "箸");
        // The user corrects it once: 箸 was on screen, 橋 is committed.
        session.commit_shown("橋", Some("箸"));
        assert_eq!(best(&mut session, "はし"), "橋");
        (user.taught("はし", "箸"), user.taught("はし", "橋"))
    };
    // The lesson is turned around: 箸 is now the spelling passed over.
    let (chopsticks, bridge) = corrected(LearningParams {
        protect_after: 0,
        refuse_after: 0,
        ..no_fading()
    });
    assert!(chopsticks > 0 && bridge < 0, "{chopsticks} {bridge}");
    // Before TSU-94 the step only put 橋 first: 箸 was still marked as
    // preferred, to show again wherever はし meets other words.
    let (chopsticks, bridge) = corrected(LearningParams {
        cancel_contrary: false,
        protect_after: 0,
        refuse_after: 0,
        ..no_fading()
    });
    assert!(chopsticks < -2000 && bridge < 0, "{chopsticks} {bridge}");

    // A plain commit (the converter's first choice was on screen) cancels
    // the contrary lessons and needs no step after: the dictionary puts 橋
    // first by itself. Undoing it gives the strong lesson back.
    let user = UserData::with_params(
        Arc::clone(&dict),
        LearningParams {
            protect_after: 0,
            refuse_after: 0,
            ..no_fading()
        },
    );
    user.load_learning(&file).unwrap();
    let before = lessons(&user);
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("はし");
    session.commit("橋");
    assert_eq!(best(&mut session, "はし"), "橋");
    assert_eq!(user.taught("はし", "箸"), 0);
    assert_eq!(user.lesson_count(), 0);
    assert!(session.undo_commit());
    assert_eq!(lessons(&user), before);
    assert_eq!(best(&mut session, "はし"), "箸");
}

#[test]
fn a_commit_can_be_taken_back() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert!(!session.undo_commit());
    session.set_left_context("前の文。");
    session.set_reading("はし");
    session.commit("箸");
    assert_eq!(session.left_context(), "前の文。箸");
    assert_eq!(best(&mut session, "はし"), "箸");
    assert!(user.lesson_count() > 0);

    assert!(session.undo_commit());
    assert_eq!(user.lesson_count(), 0);
    assert_eq!(lessons(&user), []);
    assert_eq!(session.left_context(), "前の文。");
    assert_eq!(best(&mut session, "はし"), "橋");
    // Only the last commit, and only once.
    assert!(!session.undo_commit());

    // A second lesson on top of a first is taken back to the first.
    session.set_reading("はし");
    session.commit("箸");
    let after_first = lessons(&user);
    session.set_reading("はし");
    session.commit("端");
    assert_ne!(lessons(&user), after_first);
    assert!(session.undo_commit());
    assert_eq!(lessons(&user), after_first);
    session.clear();
    assert_eq!(best(&mut session, "はし"), "箸");
}

#[test]
fn words_the_dictionary_lacks_are_learned_as_words() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    // Katakana is the fallback's second choice for this reading.
    assert_eq!(best(&mut session, "つばめがいる"), "つばめがいる");
    assert_eq!(session.best().unwrap().segments.len(), 5);
    let report = session.commit("ツバメがいる");
    assert!(report.recognized && report.learned > 0);
    session.clear();
    assert_eq!(best(&mut session, "つばめ"), "ツバメ");
    let candidate = session.best().unwrap();
    assert_eq!(candidate.segments.len(), 1, "one word, not three kana");
    assert!(candidate.segments[0].known);
    assert_eq!(best(&mut session, "つばめのなまえ"), "ツバメの名前");
    assert!(lessons(&user).iter().any(|l| l.0 == "つばめ" && l.3));

    // Taking it back removes the word again.
    session.set_reading("すずめ");
    session.commit("スズメ");
    assert!(lessons(&user).iter().any(|l| l.0 == "すずめ"));
    assert!(session.undo_commit());
    assert!(!lessons(&user).iter().any(|l| l.0 == "すずめ"));
    session.clear();
    assert_eq!(best(&mut session, "すずめ"), "すずめ");
}

/// Laughter after a sentence (TSU-112: `www` typed is letters) teaches
/// what the sentence without it teaches; the letters, which the
/// conversion passes through, are no word to learn.
#[test]
fn laughter_teaches_what_the_words_before_it_teach() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    // The reading as typing `hasiwowataruwww` makes it.
    assert_eq!(best(&mut session, "はしをわたるｗｗｗ"), "橋を渡るｗｗｗ");
    let report = session.commit("端を渡るｗｗｗ");
    assert!(report.recognized && report.learned > 0);
    session.clear();
    assert_eq!(best(&mut session, "はしをわたる"), "端を渡る");
    assert_eq!(best(&mut session, "はしをわたるｗｗ"), "端を渡るｗｗ");
    let lessons = lessons(&user);
    assert!(lessons.iter().any(|l| l.1.contains('端')), "{lessons:?}");
    assert!(!lessons.iter().any(|l| l.0.contains('ｗ')), "{lessons:?}");
}

#[test]
fn text_that_is_no_conversion_teaches_nothing() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("きょう");
    let report = session.commit("kyou");
    assert_eq!(report, CommitReport::default());
    assert_eq!(user.lesson_count(), 0);
    assert!(!session.knows_left_class());
    assert_eq!(session.left_context(), "kyou");
    // Nothing typed: the same.
    assert_eq!(session.commit("貼り付け"), CommitReport::default());
    // A text that stops short of the reading, or goes beyond it.
    session.set_reading("きょうは");
    assert!(!session.commit("今日").recognized);
    session.set_reading("きょう");
    assert!(!session.commit("今日は").recognized);
    assert_eq!(user.lesson_count(), 0);
}

#[test]
fn learning_can_be_switched_off_and_cleared() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("はし");
    session.commit("箸");
    session.clear();
    assert_eq!(best(&mut session, "はし"), "箸");

    // Off: what was learned is not applied, and nothing more is learned.
    user.set_learning(false);
    assert_eq!(best(&mut session, "はし"), "橋");
    let before = user.learning_file();
    session.set_reading("てんき");
    assert_eq!(session.commit("転機").learned, 0);
    assert_eq!(user.learning_file(), before);
    session.clear();
    assert_eq!(best(&mut session, "てんき"), "天気");

    // On again: it is still there.
    user.set_learning(true);
    assert_eq!(best(&mut session, "はし"), "箸");

    user.clear_learning();
    assert_eq!(user.lesson_count(), 0);
    assert_eq!(lessons(&user), []);
    assert_eq!(best(&mut session, "はし"), "橋");
}

#[test]
fn a_private_session_learns_and_keeps_nothing() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_left_context("前の文。");
    session.set_private(true);
    assert!(session.is_private());
    let empty = user.learning_file();
    session.set_reading("はし");
    let report = session.commit("箸");
    assert!(report.recognized);
    assert_eq!(report.learned, 0);
    assert_eq!(user.learning_file(), empty);
    assert_eq!(user.learning_revision(), 0);
    assert_eq!(session.left_context(), "");
    assert!(!session.knows_left_class());
    assert!(!session.undo_commit());
    // A word no dictionary has is not picked up either.
    session.set_reading("つばめ");
    session.commit("ツバメ");
    assert_eq!(user.lesson_count(), 0);

    // Entering a private place drops the commit that could be taken back.
    session.set_private(false);
    session.set_reading("はし");
    session.commit("箸");
    session.set_private(true);
    assert!(!session.undo_commit());
}

#[test]
fn a_session_that_may_not_teach_uses_what_was_learned_and_changes_nothing() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut teacher = Session::with_user_data(Arc::clone(&user));
    teacher.set_reading("はし");
    teacher.commit("箸");
    let taught = user.learning_file();
    let revision = user.learning_revision();
    let lessons_before = user.lesson_count();

    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_teaching(false);
    session.set_left_context("前の文。");
    // What others taught applies ...
    assert_eq!(best(&mut session, "はし"), "箸");
    // ... but a correction teaches nothing, renews nothing ...
    session.set_reading("はし");
    let report = session.commit("橋");
    assert!(report.recognized);
    assert_eq!(report.learned, 0);
    // ... and neither does a word no dictionary has.
    session.set_reading("つばめ");
    session.commit("ツバメ");
    assert_eq!(user.learning_file(), taught);
    assert_eq!(user.learning_revision(), revision);
    assert_eq!(user.lesson_count(), lessons_before);
    assert_eq!(best(&mut teacher, "はし"), "箸");

    // Unlike a private session it keeps its place in the text.
    assert_eq!(session.left_context(), "前の文。橋ツバメ");
    assert!(session.undo_commit());
    assert_eq!(session.left_context(), "前の文。橋");
    assert_eq!(user.learning_file(), taught);
}

#[test]
fn another_session_can_be_put_where_one_stands() {
    let dict = mini_dict();
    let mut typing = Session::new(Arc::clone(&dict));
    let mut other = Session::new(Arc::clone(&dict));
    other.set_reading("わ");
    assert_eq!(other.best().unwrap().text, "輪");

    // The first commits a noun; the second, told where the first stands,
    // converts as after a noun without having committed anything.
    typing.set_reading("にわとり");
    assert!(typing.commit("鶏").recognized);
    let position = typing.position();
    assert_eq!(position.left_context(), "鶏");
    assert!(!format!("{position:?}").contains('鶏'));
    other.set_position(&position);
    assert!(other.knows_left_class());
    assert_eq!(other.left_context(), "鶏");
    // The reading it already had is converted again from that class.
    assert_eq!(other.best().unwrap().text, "わ");
    for reading in READINGS {
        typing.set_reading(reading);
        other.set_reading(reading);
        let (a, b) = (typing.candidates(3), other.candidates(3));
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            assert_eq!((&a.text, a.cost), (&b.text, b.cost), "{reading}");
        }
    }
    assert!(
        !other.undo_commit(),
        "nothing to take back was carried over"
    );

    // And back to the beginning of a sentence.
    typing.set_left_context("庭には二羽鶏。");
    other.set_position(&typing.position());
    assert!(!other.knows_left_class());
    assert_eq!(best(&mut other, "わ"), "輪");
    assert_eq!(other.position(), typing.position());
}

#[test]
fn the_class_of_the_committed_word_is_the_left_context() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    // At the beginning of a sentence わ is a noun; after a noun, a particle.
    assert_eq!(best(&mut session, "わ"), "輪");
    session.set_reading("にわとり");
    assert!(session.commit("鶏").recognized);
    assert!(session.knows_left_class());
    assert_eq!(best(&mut session, "わ"), "わ");
    assert_eq!(session.left_context(), "鶏");

    // Checked against the enumeration started from that class.
    let user = UserData::new(Arc::clone(&dict));
    let model = Model {
        start: Some(NOUN),
        ..model(&dict, &user)
    };
    for reading in READINGS {
        let expected = reference_with(&dict, &model, reading);
        session.set_reading(reading);
        let candidates = session.candidates(3);
        assert_eq!(candidates.len(), expected.len().min(3));
        for (candidate, (cost, _)) in candidates.iter().zip(&expected) {
            assert_eq!(candidate.cost, *cost, "{reading}");
        }
        let prefixed = session.candidates_with_prefix(&candidates[0].text, 1);
        assert_eq!(prefixed[0].cost, candidates[0].cost);
    }

    // The frontend reports the text before the cursor: still after the
    // commit, the class holds; elsewhere it does not.
    session.set_left_context("庭には二羽鶏");
    assert!(session.knows_left_class());
    assert_eq!(best(&mut session, "わ"), "わ");
    session.set_left_context("庭には二羽鶏。");
    assert!(!session.knows_left_class());
    assert_eq!(best(&mut session, "わ"), "輪");

    // A commit taken back after the cursor moved: the text there stands.
    session.clear();
    session.set_left_context("庭");
    session.set_reading("にわとり");
    session.commit("鶏");
    assert_eq!(session.left_context(), "庭鶏");
    session.set_left_context("東京都");
    assert!(session.undo_commit());
    assert_eq!(session.left_context(), "東京都");
    session.set_reading("にわとり");
    session.commit("鶏");
    assert!(session.undo_commit());
    assert_eq!(session.left_context(), "東京都");

    // Taking the commit back takes the class back.
    session.clear();
    session.set_reading("にわとり");
    session.commit("鶏");
    assert!(session.undo_commit());
    assert!(!session.knows_left_class());
    assert_eq!(best(&mut session, "わ"), "輪");

    // A stateless request names its context; an empty one is a new sentence.
    session.set_reading("にわとり");
    session.commit("鶏");
    let texts = session.convert(&Request::new("わ"));
    assert_eq!(texts[0].text, "輪");
}

#[test]
fn conversions_with_user_data_match_brute_force() {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), no_fading());
    let mut session = Session::with_user_data(Arc::clone(&user));
    // The search against the model: rule 10 of the rewriting stage puts a
    // registered word second whatever its cost, which is tested on its own.
    session.set_rewriter(crate::rewrite::Rewriter::off());
    let mut typist = Session::with_user_data(Arc::clone(&user));
    let mut whole = Session::with_user_data(Arc::clone(&user));
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let words = [
        ("きょう", "杏", "名詞"),
        ("きょうは", "京葉", "地名"),
        ("いい", "飯", "名詞"),
        ("てん", "天", "名詞"),
        ("はしる", "奔る", "動詞ラ行五段"),
        ("とり", "鳥", "名詞"),
        ("は", "葉", "抑制単語"),
        ("い", "胃", "抑制単語"),
        ("ね", "音", "サジェストのみ"),
        ("てんき", "天気", "人名"),
    ];
    let short: Vec<&str> = READINGS
        .iter()
        .copied()
        .filter(|r| r.chars().count() <= 8)
        .collect();
    for step in 0..400 {
        let reading = short[rng.next(short.len())];
        match rng.next(8) {
            0 => {
                let (r, w, pos) = words[rng.next(words.len())];
                user.add_entry(entry(r, w, pos)).unwrap();
            }
            1 => {
                let (r, w, _) = words[rng.next(words.len())];
                user.remove_entry(r, w);
            }
            2 => {
                session.undo_commit();
            }
            3 => {
                session.set_reading(reading);
                session.commit(&to_katakana(reading));
            }
            4 if step % 50 == 4 => user.set_learning(!user.learning_enabled()),
            _ => {
                session.set_reading(reading);
                let candidates = session.candidates(6);
                if !candidates.is_empty() {
                    let pick = &candidates[rng.next(candidates.len())];
                    session.commit(&pick.text);
                }
            }
        }
        let check = short[rng.next(short.len())];
        assert_matches_model(&dict, &user, &mut session, check);
        // A session typing key by key agrees with one given the whole
        // reading, both with the rewriting stage.
        typist.set_left_context("");
        let chars: Vec<char> = check.chars().collect();
        for end in 1..=chars.len() {
            let partial: String = chars[..end].iter().collect();
            typist.set_reading(&partial);
        }
        whole.set_left_context("");
        whole.set_reading(check);
        assert_eq!(typist.candidates(4), whole.candidates(4), "step {step}");
    }
    assert!(user.lesson_count() > 0);
}

#[test]
fn a_learned_choice_comes_first_where_words_can_carry_it() {
    let dict = mini_dict();
    for reading in READINGS {
        for pick in 1..6 {
            let user = UserData::new(Arc::clone(&dict));
            let mut session = Session::with_user_data(Arc::clone(&user));
            session.set_reading(reading);
            let candidates = session.candidates(6);
            let Some(chosen) = candidates.get(pick) else {
                continue;
            };
            // One number per (reading, spelling) cannot say "庭 here and
            // 二羽 there" within one sentence: a limit of the model.
            let reads_twice = chosen.segments.iter().enumerate().any(|(i, a)| {
                chosen.segments[..i]
                    .iter()
                    .any(|b| a.reading == b.reading && a.surface != b.surface)
            });
            // Nor is there a word to carry the lesson where the choice
            // leaves a single character unconverted (learning whole unknown
            // words is tested above).
            let unknown = chosen.segments.iter().any(|segment| !segment.known);
            if reads_twice || unknown {
                continue;
            }
            // Chosen, as from the candidates (a reading of one kana is
            // learned only from a choice).
            let report = session.commit_chosen(&chosen.text, None);
            assert!(report.recognized);
            session.set_left_context("");
            session.set_reading(reading);
            let now = session.candidates(6);
            assert_eq!(now[0].text, chosen.text, "{reading}: pick {pick}");
            // By the margin, where a single step was enough.
            assert!(now[1].cost - now[0].cost > 0);
            // And taking it back restores the old order exactly.
            assert!(session.undo_commit());
            session.set_reading(reading);
            assert_eq!(session.candidates(6), candidates, "{reading}: pick {pick}");
        }
    }
}

#[test]
fn unused_lessons_fade_and_used_ones_do_not() {
    let dict = mini_dict();
    let params = LearningParams {
        half_life: 100,
        ..LearningParams::default()
    };
    let user = UserData::with_params(Arc::clone(&dict), params);
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("はし");
    session.commit("箸");
    session.set_reading("てんき");
    session.commit("転機");
    session.clear();
    assert_eq!(best(&mut session, "はし"), "箸");
    assert_eq!(best(&mut session, "てんき"), "転機");
    // The user goes on writing 転機, and never types はし again.
    for _ in 0..2000 {
        session.set_reading("てんき");
        session.commit("転機");
        session.set_reading("わたしのなまえ");
        session.commit("私の名前");
    }
    session.clear();
    assert_eq!(best(&mut session, "はし"), "橋");
    assert_eq!(best(&mut session, "てんき"), "転機");
    assert!(!lessons(&user).iter().any(|l| l.0 == "はし"), "dropped");
    assert!(lessons(&user).iter().any(|l| l.0 == "てんき"));
}

fn fixed(chars: usize, text: Option<&str>) -> FixedPhrase<'_> {
    FixedPhrase { chars, text }
}

fn texts(phrases: &[super::Phrase]) -> Vec<&str> {
    phrases.iter().map(|p| p.text.as_str()).collect()
}

#[test]
fn a_conversion_is_split_into_phrases() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    assert_eq!(session.phrases(&[]), Some(Vec::new()));
    session.set_reading("きょうはいいてんきですね");
    let phrases = session.phrases(&[]).unwrap();
    assert_eq!(texts(&phrases), ["今日は", "いい", "天気ですね"]);
    assert_eq!(phrases[0].reading, "きょうは");
    assert_eq!(phrases[2].words.len(), 3);
    let joined: String = phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(joined, session.best().unwrap().text);
    let reading: String = phrases.iter().map(|p| p.reading.as_str()).collect();
    assert_eq!(reading, session.reading());
}

#[test]
fn phrases_can_be_resized_and_respelled() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    session.set_reading("きょうはいいてんきですね");
    // Shrink the first phrase to きょう: the rest is converted again.
    let phrases = session.phrases(&[fixed(3, None)]).unwrap();
    assert_eq!(texts(&phrases), ["今日", "は", "いい", "天気ですね"]);
    // Grow it to きょうはい: nothing may straddle the new boundary.
    let phrases = session.phrases(&[fixed(5, None)]).unwrap();
    assert_eq!(phrases[0].reading, "きょうはい");
    let rest: String = phrases[1..].iter().map(|p| p.reading.as_str()).collect();
    assert_eq!(rest, "いてんきですね");

    // Candidates for the phrase, with the reading in kana among them.
    let candidates = session.phrase_candidates(&[fixed(3, None)], 10);
    assert_eq!(candidates[0], "今日");
    for expected in ["京", "強", "教", "きょう", "キョウ"] {
        assert!(candidates.iter().any(|c| c == expected), "{expected}");
    }
    let mut unique = candidates.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), candidates.len());

    // Pick 京 for it; then the candidates of the third phrase, given the
    // first two.
    let phrases = session
        .phrases(&[fixed(3, Some("京")), fixed(1, None)])
        .unwrap();
    assert_eq!(texts(&phrases), ["京", "は", "いい", "天気ですね"]);
    let third = [fixed(3, Some("京")), fixed(1, Some("は")), fixed(2, None)];
    let candidates = session.phrase_candidates(&third, 10);
    assert_eq!(candidates[0], "いい");
    assert!(candidates.contains(&"良い".to_string()));
    let all = [
        fixed(3, Some("京")),
        fixed(1, Some("は")),
        fixed(2, Some("良い")),
        fixed(6, Some("転機ですね")),
    ];
    let phrases = session.phrases(&all).unwrap();
    assert_eq!(texts(&phrases), ["京", "は", "良い", "転機ですね"]);

    // What cannot be: too long, a spelling after an open phrase, a spelling
    // the reading does not have.
    assert_eq!(session.phrases(&[fixed(13, None)]), None);
    assert_eq!(session.phrases(&[fixed(0, None)]), None);
    assert_eq!(
        session.phrases(&[fixed(3, None), fixed(1, Some("は"))]),
        None
    );
    assert_eq!(session.phrases(&[fixed(3, Some("明日"))]), None);
    assert!(session.phrase_candidates(&[fixed(13, None)], 5).is_empty());
    assert!(session.phrase_candidates(&[], 5).is_empty());
}

#[test]
fn a_shown_text_is_split_into_phrases_as_it_stands() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    assert_eq!(session.phrases_spelled(&[], ""), Some(Vec::new()));
    session.set_reading("きょうはいいてんきですね");
    // Not the best conversion, but what a live conversion showed.
    let phrases = session.phrases_spelled(&[], "京は良い転機ですね").unwrap();
    assert_eq!(texts(&phrases), ["京は", "良い", "転機ですね"]);
    let reading: String = phrases.iter().map(|p| p.reading.as_str()).collect();
    assert_eq!(reading, session.reading());
    // The best one comes out as phrases() has it.
    let best = session.best().unwrap().text;
    assert_eq!(session.phrases_spelled(&[], &best), session.phrases(&[]));
    // With what the user decided kept as their phrases.
    let phrases = session
        .phrases_spelled(
            &[fixed(3, Some("京")), fixed(1, Some("は"))],
            "京は良い天気ですね",
        )
        .unwrap();
    assert_eq!(texts(&phrases), ["京", "は", "良い", "天気ですね"]);
    // What cannot be.
    assert_eq!(session.phrases_spelled(&[], "明日は良い天気ですね"), None);
    assert_eq!(
        session.phrases_spelled(&[fixed(3, None)], "京は良い天気ですね"),
        None
    );
    assert_eq!(
        session.phrases_spelled(&[fixed(3, Some("今日"))], "京は良い天気ですね"),
        None
    );
    assert_eq!(session.phrases_spelled(&[fixed(13, Some("x"))], "x"), None);
}

#[test]
fn a_phrase_is_spelled_exactly_as_asked() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    session.set_reading("にわ");
    let phrases = session
        .phrases(&[fixed(1, Some("二")), fixed(1, Some("羽"))])
        .unwrap();
    assert_eq!(texts(&phrases), ["二", "羽"]);
    // 二羽 starts with 二, but the phrase was asked to be 二 and no more.
    assert_eq!(session.phrases(&[fixed(2, Some("二"))]), None);
    assert_eq!(session.phrases(&[fixed(1, Some("二羽"))]), None);
    let phrases = session.phrases(&[fixed(2, Some("二羽"))]).unwrap();
    assert_eq!(texts(&phrases), ["二羽"]);
}

#[test]
fn editing_phrases_feeds_learning() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("はしをわたる");
    let candidates = session.phrase_candidates(&[fixed(3, None)], 10);
    assert_eq!(candidates[0], "橋を");
    assert!(candidates.contains(&"箸を".to_string()));
    let phrases = session.phrases(&[fixed(3, Some("箸を"))]).unwrap();
    let text: String = phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(text, "箸を渡る");
    assert!(session.commit(&text).learned > 0);
    session.clear();
    assert_eq!(best(&mut session, "はしをわたる"), "箸を渡る");
    assert_eq!(texts(&session.phrases(&[]).unwrap()), ["箸を", "渡る"]);
}

#[test]
fn nothing_typed_shows_in_debug_output() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    user.add_entry(entry("つばめ", "燕", "名詞")).unwrap();
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_left_context("秘密の文");
    session.set_reading("はし");
    session.commit("箸");
    session.set_reading("ひみつ");
    let shown = format!("{session:?} {user:?} {:?}", user.entries());
    for secret in ["秘密", "はし", "箸", "ひみつ", "つばめ", "燕"] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[test]
fn particles_in_kana_carry_no_lesson() {
    let dict = mini_dict();
    let pairs = |params: LearningParams| -> Vec<(String, String)> {
        let user = UserData::with_params(Arc::clone(&dict), params);
        let mut session = Session::with_user_data(Arc::clone(&user));
        assert_eq!(best(&mut session, "きょうは"), "今日は");
        // The user means the tooth, this once, and chooses it.
        let report = session.commit_chosen("今日歯", None);
        assert!(report.recognized && report.learned > 0);
        assert_eq!(best(&mut session, "きょうは"), "今日歯");
        lessons(&user)
            .into_iter()
            .map(|(reading, surface, _, _)| (reading, surface))
            .collect()
    };
    let pair = |reading: &str, surface: &str| (reading.to_string(), surface.to_string());

    // は the particle is in every other sentence: nothing is remembered
    // about it, only about the word chosen instead.
    assert_eq!(pairs(no_fading()), [pair("は", "歯")]);
    // With the switch for experiments, both sides of the choice are.
    let both = pairs(LearningParams {
        function_words: true,
        ..no_fading()
    });
    assert!(both.contains(&pair("は", "歯")) && both.contains(&pair("は", "は")));
}

#[test]
fn the_end_of_a_sentence_ends_the_context() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_reading("にわとり");
    session.commit("鶏");
    assert!(session.knows_left_class());

    // A commit that ends the sentence: what follows starts a new one,
    // whatever class the full stop was given.
    for end in ["。", "！", "?"] {
        session.set_reading(&format!("にわとり{end}"));
        assert!(session.commit(&format!("鶏{end}")).recognized);
        assert!(!session.knows_left_class(), "{end}");
        assert_eq!(best(&mut session, "わ"), "輪");
        assert!(session.left_context().ends_with(&format!("鶏{end}")));
        session.set_left_context("");
    }
}

/// A noun's class and cost, for a word added to one reading.
fn noun_class(cost: i16) -> crate::dict::Entry {
    crate::dict::Entry {
        left_id: NOUN,
        right_id: NOUN,
        cost,
    }
}

#[test]
fn a_word_added_to_a_reading_outlives_a_change_of_user_data() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("きょうはいいてんき");
    assert!(session.add_word(6, 9, "天機", noun_class(100)));
    let with_word = session.best().unwrap();
    assert!(with_word.text.ends_with("天機"), "{}", with_word.text);
    let word = with_word.segments.last().unwrap();
    assert_eq!((word.reading.as_str(), word.known), ("てんき", false));

    // The user's data changes under the reading (another application
    // committed something, or the user added a word): the lattice is built
    // again, and the added word is still in it.
    user.add_entry(entry("なまえ", "名まえ", "名詞")).unwrap();
    let again = session.candidates(1);
    assert_eq!(again[0].text, with_word.text);
    assert_eq!(again[0].cost, with_word.cost);
    session.set_reading("きょうはいいてんきです");
    assert!(session.best().unwrap().text.contains("天機"));
    // It is gone, as before, once the reading no longer covers it.
    user.add_entry(entry("なまえ", "な前", "名詞")).unwrap();
    session.set_reading("きょうはいい");
    session.set_reading("きょうはいいてんき");
    assert!(!session.best().unwrap().text.contains("天機"));
}

/// The class of the learned word `surface` of `reading`, as the converter
/// sees it.
fn learned_class(user: &UserData, reading: &str, surface: &str) -> Option<(u16, u16)> {
    let inner = user.read();
    let id = inner.overlay.find(reading)?;
    inner
        .overlay
        .node(id)
        .words
        .iter()
        .find(|word| &*word.surface == surface)
        .map(|word| (word.left_id, word.right_id))
}

#[test]
fn a_learned_word_keeps_its_class_with_the_same_dictionary() {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), no_fading());
    let mut session = Session::with_user_data(Arc::clone(&user));
    // Something proposes a word with a noun's class, and the user takes it.
    session.set_reading("てんき");
    assert!(session.add_word(0, 3, "天機", noun_class(9000)));
    session.commit("天機");
    assert_eq!(learned_class(&user, "てんき", "天機"), Some((NOUN, NOUN)));
    // A plain commit counts no choice, as a lesson of a file from before
    // choices were counted: the file keeps that format (version 2).
    let file = user.learning_file();
    assert!(
        file.starts_with("#tsubame-learning\t2\n") && file.contains("\n#classes\ttest-classes\n"),
        "{file}"
    );
    assert!(file.contains(&format!("\tw\t{NOUN},{NOUN}\n")), "{file}");

    // Read back for the same dictionary: the same class.
    let same = UserData::with_params(Arc::clone(&dict), no_fading());
    same.load_learning(&file).unwrap();
    assert_eq!(learned_class(&same, "てんき", "天機"), Some((NOUN, NOUN)));

    // For a dictionary whose classes are others, the ids would mean other
    // classes: the word is still learned, with an unknown word's class.
    let mut source = crate::testutil::mini_source();
    source.description = source
        .description
        .replace("classes=test-classes", "classes=other-classes");
    let (bytes, _) = crate::dict::builder::compile(source).unwrap();
    let other = Arc::new(Dictionary::from_bytes(bytes).unwrap());
    let elsewhere = UserData::with_params(other, no_fading());
    elsewhere.load_learning(&file).unwrap();
    assert_eq!(
        learned_class(&elsewhere, "てんき", "天機"),
        Some((UNKNOWN, UNKNOWN))
    );

    // A word spelled out in kana has no class of its own: nothing to keep,
    // and no classes named.
    let kana = UserData::with_params(Arc::clone(&dict), no_fading());
    let mut session = Session::with_user_data(Arc::clone(&kana));
    session.set_reading("つばめ");
    session.commit("ツバメ");
    assert_eq!(
        learned_class(&kana, "つばめ", "ツバメ"),
        Some((UNKNOWN, UNKNOWN))
    );
    let file = kana.learning_file();
    assert!(file.starts_with("#tsubame-learning\t1\n"), "{file}");
    assert!(!file.contains("#classes"), "{file}");
    let again = UserData::with_params(Arc::clone(&dict), no_fading());
    again.load_learning(&file).unwrap();
    assert_eq!(again.learning_file(), file);
}

#[test]
fn lessons_from_files_before_choices_were_counted_count_none() {
    // Files of versions 1 and 2, as builds before TSU-94 wrote them: every
    // lesson was taught by a commit nobody marked. They are read whole,
    // each lesson as no choice, as one of a plain commit: it re-ranks, and
    // holds against another lane only once the user chooses it.
    let dict = mini_dict();
    let wrote = UserData::with_params(
        Arc::clone(&dict),
        LearningParams {
            protect_after: 0,
            refuse_after: 0,
            ..no_fading()
        },
    );
    let mut session = Session::with_user_data(Arc::clone(&wrote));
    session.set_reading("はし");
    session.commit("箸");
    // Written in the old format already (no lesson has a choice); made
    // into version 1 from the lines.
    let new = wrote.learning_file();
    let mut old = String::from("#tsubame-learning\t1\n");
    for line in new.lines().skip(1) {
        if line.starts_with("#end") {
            break;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let fields = if line.starts_with('#') {
            &fields[..]
        } else {
            &fields[..5]
        };
        old.push_str(&fields.join("\t"));
        old.push('\n');
    }
    let checksum = crate::dict::fnv1a64(old.as_bytes());
    let count = old.lines().filter(|line| !line.starts_with('#')).count();
    old.push_str(&format!("#end\t{count}\t{checksum:016x}\n"));

    let user = UserData::new(Arc::clone(&dict));
    assert_eq!(user.load_learning(&old), Ok(2));
    // Unchanged, the file stays in the format it was in.
    assert_eq!(user.learning_file(), old);
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert_eq!(best(&mut session, "はし"), "箸");
    assert_eq!(user.taught("はし", "箸"), 0);
    assert_eq!(user.taught("はし", "橋"), 0);
    // Chosen once, over what another lane showed: the spelling replaced
    // holds (the other lane may not bring it back); the file says so in
    // version 3. Chosen twice, the spelling chosen holds too.
    session.set_reading("はし");
    session.commit_chosen("箸", Some("橋"));
    assert_eq!(user.taught("はし", "箸"), 0);
    assert!(user.taught("はし", "橋") > 0);
    assert!(user.learning_file().starts_with("#tsubame-learning\t3\n"));
    session.set_reading("はし");
    session.commit_chosen("箸", Some("橋"));
    assert!(user.taught("はし", "箸") < 0);
}

#[test]
fn a_committed_word_that_was_added_to_the_reading_is_learned() {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), no_fading());
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert_eq!(best(&mut session, "てんき"), "天気");

    // Something (the neural lane) proposes a word the dictionary lacks, and
    // the user takes it.
    assert!(session.add_word(0, 3, "天機", noun_class(9000)));
    assert_eq!(best(&mut session, "てんき"), "天気");
    let report = session.commit("天機");
    assert!(report.recognized && report.learned > 0);
    assert!(
        lessons(&user)
            .iter()
            .any(|(reading, surface, _, word)| reading == "てんき" && surface == "天機" && *word)
    );

    // Next time nothing has to propose it: it is the user's word, and their
    // choice for this reading.
    assert_eq!(best(&mut session, "てんき"), "天機");
    let segment = &session.best().unwrap().segments[0];
    assert!(segment.known);
    assert_eq!(best(&mut session, "きょうはてんき"), "今日は天機");
    // In a new session too, and from the file.
    let reloaded = UserData::with_params(Arc::clone(&dict), no_fading());
    reloaded.load_learning(&user.learning_file()).unwrap();
    let mut other = Session::with_user_data(reloaded);
    assert_eq!(best(&mut other, "てんき"), "天機");

    // Taking the commit back takes the word back.
    session.set_left_context("");
    session.set_reading("てんき");
    session.add_word(0, 3, "転帰", noun_class(9000));
    session.commit("転帰");
    assert_eq!(best(&mut session, "てんき"), "転帰");
    session.set_left_context("");
    session.set_reading("てんき");
    session.commit("転帰");
    assert!(session.undo_commit());
    assert_eq!(best(&mut session, "てんき"), "転帰");

    // A private session offers the added word like any other and learns
    // nothing from it.
    let fresh = UserData::new(Arc::clone(&dict));
    let mut private = Session::with_user_data(Arc::clone(&fresh));
    private.set_private(true);
    private.set_reading("てんき");
    assert!(private.add_word(0, 3, "天機", noun_class(100)));
    assert_eq!(private.best().unwrap().text, "天機");
    private.commit("天機");
    assert_eq!(fresh.lesson_count(), 0);
}

#[test]
fn phrase_candidates_keep_to_the_count_and_to_real_spellings() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_reading("てんきです");
    let all = session.phrase_candidates(&[fixed(3, None)], 64);
    assert_eq!(all[0], "天気");
    assert!(all.contains(&"てんき".to_string()) && all.contains(&"テンキ".to_string()));
    // No spelling with only some of its characters in katakana.
    for text in &all {
        let katakana = text.chars().filter(|c| ('ァ'..='ヶ').contains(c)).count();
        let hiragana = text.chars().filter(|c| ('ぁ'..='ゖ').contains(c)).count();
        assert!(katakana == 0 || hiragana == 0, "{text}");
    }
    for n in 0..=all.len() + 1 {
        let some = session.phrase_candidates(&[fixed(3, None)], n);
        assert_eq!(some.len(), n.min(all.len()), "{n}");
        if n >= 1 {
            assert_eq!(some[0], "天気");
        }
        if (3..all.len()).contains(&n) {
            // Room is kept for the reading as it is typed.
            assert!(some.contains(&"てんき".to_string()), "{n}: {some:?}");
            assert!(some.contains(&"テンキ".to_string()), "{n}: {some:?}");
        }
    }
}

#[test]
fn what_was_taught_about_a_spelling_can_be_asked() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert_eq!(user.taught("はし", "箸"), 0);
    session.set_reading("はし");
    session.commit("箸");
    // The chosen spelling became cheaper, the one it replaced dearer: the
    // converter puts it first. A commit the frontend did not mark as the
    // user's choice does not hold against another lane, though.
    assert_eq!(best(&mut session, "はし"), "箸");
    assert!(weight(&user, "はし", "箸") < 0 && weight(&user, "はし", "橋") > 0);
    assert_eq!(user.taught("はし", "箸"), 0);
    assert_eq!(user.taught("はし", "橋"), 0);
    assert!(session.undo_commit());

    // Chosen once, over what another lane showed: still only re-ranked.
    session.set_reading("はし");
    session.commit_chosen("箸", Some("橋"));
    assert_eq!(user.taught("はし", "箸"), 0);
    // Chosen again (the other lane still showed 橋): it holds.
    session.set_reading("はし");
    session.commit_chosen("箸", Some("橋"));
    assert!(user.taught("はし", "箸") < 0);
    assert!(user.taught("はし", "橋") > 0);
    assert_eq!(user.taught("はし", "端"), 0);
    assert_eq!(user.taught("てんき", "天気"), 0);
    // Taken back, the second choice goes with what it taught.
    assert!(session.undo_commit());
    assert_eq!(user.taught("はし", "箸"), 0);
    session.set_reading("はし");
    session.commit_chosen("箸", Some("橋"));
    assert!(user.taught("はし", "箸") < 0);
    // Nothing learned is applied while learning is off, so nothing is
    // reported either.
    user.set_learning(false);
    assert_eq!(user.taught("はし", "箸"), 0);
    user.set_learning(true);
    assert!(user.taught("はし", "箸") < 0);

    assert!(!user.has_entry("つばめ", "乙鳥"));
    user.add_entry(entry("つばめ", "乙鳥", "名詞")).unwrap();
    assert!(user.has_entry("つばめ", "乙鳥"));
    assert!(!user.has_entry("つばめ", "燕"));
}

#[test]
fn committing_what_was_shown_teaches_nothing() {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), every_lesson_holds());
    let mut session = Session::with_user_data(Arc::clone(&user));
    // The dictionary lane puts 橋 first. Another lane (or live conversion)
    // showed 箸, and the user committed it as it was: they accepted it,
    // which says nothing about 橋.
    assert_eq!(best(&mut session, "はし"), "橋");
    let report = session.commit_shown("箸", Some("箸"));
    assert!(report.recognized);
    assert_eq!(report.learned, 0);
    assert_eq!(user.lesson_count(), 0);
    assert_eq!(user.taught("はし", "橋"), 0);
    // It is still what the user wrote, for the suggestions.
    assert_eq!(user.history_count(), 1);
    // Nothing was learned, so there is nothing to take back but the
    // history.
    assert!(session.undo_commit());
    assert_eq!(user.history_count(), 0);

    // The same text committed while the session's own first choice was
    // shown is a choice, and is learned.
    session.set_reading("はし");
    assert!(session.commit("箸").learned > 0);
    assert!(user.taught("はし", "箸") < 0);
    assert!(user.taught("はし", "橋") > 0);

    // Accepted as shown later, the lessons stay as they are.
    let before = (user.taught("はし", "箸"), user.taught("はし", "橋"));
    session.set_reading("はし");
    assert_eq!(session.commit_shown("箸", Some("箸")).learned, 0);
    assert_eq!(
        (user.taught("はし", "箸"), user.taught("はし", "橋")),
        before
    );
}

#[test]
fn correcting_what_another_lane_showed_is_a_lesson() {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), every_lesson_holds());
    let mut session = Session::with_user_data(Arc::clone(&user));
    // The dictionary lane's first choice is what the user commits, so by
    // itself the commit teaches nothing...
    assert_eq!(best(&mut session, "はし"), "橋");
    assert_eq!(session.commit("橋").learned, 0);
    assert_eq!(user.taught("はし", "橋"), 0);
    // ...but the user was shown 箸 (by the other lane) and changed it back.
    session.set_reading("はし");
    let report = session.commit_shown("橋", Some("箸"));
    assert!(report.recognized);
    assert!(report.learned > 0);
    assert!(user.taught("はし", "橋") < 0);
    assert!(user.taught("はし", "箸") > 0);
    // It can be taken back like any other lesson.
    assert!(session.undo_commit());
    assert_eq!(user.taught("はし", "橋"), 0);
    assert_eq!(user.taught("はし", "箸"), 0);

    // Accepting what was shown, or being shown something that is not a
    // conversion of the reading, teaches nothing more than a plain commit.
    for shown in ["橋", "これは違う", ""] {
        session.set_reading("はし");
        assert_eq!(
            session.commit_shown("橋", Some(shown)).learned,
            0,
            "{shown}"
        );
    }
    assert_eq!(user.lesson_count(), 0);

    // A commit that differs from both is learned once from each side.
    session.set_reading("はし");
    session.commit_shown("端", Some("箸"));
    assert!(user.taught("はし", "端") < 0);
    assert!(user.taught("はし", "橋") > 0);
    assert!(user.taught("はし", "箸") > 0);
    session.clear();
    assert_eq!(best(&mut session, "はし"), "端");

    // In a private session (secure input) nothing is learned.
    let other = UserData::new(Arc::clone(&dict));
    let mut private = Session::with_user_data(Arc::clone(&other));
    private.set_private(true);
    private.set_reading("はし");
    assert_eq!(private.commit_shown("橋", Some("箸")).learned, 0);
    assert_eq!(other.lesson_count(), 0);
}

#[test]
fn a_reading_chosen_in_kana_holds_only_what_was_on_screen() {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), no_fading());
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert_eq!(best(&mut session, "にわとり"), "鶏");
    session.commit_chosen("にわとり", None);
    // No word of the dictionary is written にわ or とり in kana, so no lesson
    // makes the hiragana cheaper: the steps go on from one first choice to
    // the next and pass over each of them (a stretch of rows), and 鶏 is
    // still first.
    let mut rows: Vec<(String, String)> = lessons(&user)
        .into_iter()
        .map(|(reading, surface, _, _)| (reading, surface))
        .collect();
    rows.sort();
    let row = |reading: &str, surface: &str| (reading.to_string(), surface.to_string());
    assert_eq!(
        rows,
        [
            row("とり", "取り"),
            row("とり", "鳥"),
            row("に", "二"),
            row("にわ", "庭"),
            row("にわとり", "鶏")
        ]
    );
    assert_eq!(best(&mut session, "にわとり"), "鶏");
    // Only 鶏 was on screen, so only it counts the choice and is refused
    // to the neural lane. The others re-rank the dictionary's candidates
    // and fade unless the user passes them over again.
    assert!(user.taught("にわとり", "鶏") > 0);
    for (reading, surface) in &rows[..4] {
        assert_eq!(user.taught(reading, surface), 0, "{reading} {surface}");
    }
}

#[test]
fn a_reading_of_one_kana_is_learned_only_from_a_choice() {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), no_fading());
    let mut session = Session::with_user_data(Arc::clone(&user));
    // A plain commit of another spelling of わ, over 輪 on screen (an
    // older frontend, or Enter on what the user typed over): nothing.
    session.set_reading("わ");
    let report = session.commit_shown("羽", Some("輪"));
    assert!(report.recognized);
    assert_eq!(report.learned, 0);
    assert_eq!(user.lesson_count(), 0);
    // The same text chosen is learned.
    session.set_reading("わ");
    assert!(session.commit_chosen("羽", Some("輪")).learned > 0);
    assert!(weight(&user, "わ", "羽") < 0 && weight(&user, "わ", "輪") > 0);
    // A longer reading is learned from a plain commit too.
    session.set_reading("はし");
    assert!(session.commit_shown("箸", Some("橋")).learned > 0);
    assert!(weight(&user, "はし", "箸") < 0);
}

#[test]
fn a_lesson_in_use_does_not_fade_and_one_passed_over_does() {
    let dict = mini_dict();
    let params = LearningParams {
        half_life: 100,
        ..LearningParams::default()
    };
    let user = UserData::with_params(Arc::clone(&dict), params);
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_reading("はし");
    session.commit("箸");
    let learned = weight(&user, "はし", "箸");
    assert!(learned < 0 && weight(&user, "はし", "橋") > 0);
    // The user goes on writing 箸 as it is shown (and other things), for
    // twenty half-lives. Until TSU-94 every renewal kept what had faded
    // since the last one, and the lesson was gone. The lesson against 橋
    // is not renewed (it was, with every commit of はし, until TSU-94),
    // and fades away.
    for _ in 0..1000 {
        session.set_reading("はし");
        session.commit_shown("箸", Some("箸"));
        session.set_reading("わたしのなまえ");
        session.commit("私の名前");
    }
    // Nearly all of it is kept (a commit or so of fading before the first
    // renewal).
    let kept = weight(&user, "はし", "箸");
    assert!(kept.abs() * 10 >= learned.abs() * 9, "{kept} of {learned}");
    assert_eq!(weight(&user, "はし", "橋"), 0);
    assert_eq!(best(&mut session, "はし"), "箸");
}

/// Teaches `箸` for `はし` (the dictionary puts `橋` first): by a plain
/// commit for 0 `choices`, else chosen that many times over `橋` as another
/// lane showed it.
fn taught_hashi(choices: u8) -> (Arc<UserData>, Session) {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), no_fading());
    let mut session = Session::with_user_data(Arc::clone(&user));
    assert_eq!(best(&mut session, "はし"), "橋");
    session.set_reading("はし");
    if choices == 0 {
        session.commit("箸");
    }
    for _ in 0..choices {
        session.set_reading("はし");
        session.commit_chosen("箸", Some("橋"));
    }
    assert_eq!(best(&mut session, "はし"), "箸");
    (user, session)
}

fn sorted_lessons(user: &UserData) -> Vec<(String, String, i32, bool)> {
    let mut all = lessons(user);
    all.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    all
}

#[test]
fn a_commit_of_the_models_text_cancels_the_lessons_it_contradicts() {
    // A lesson from a plain commit: 箸 preferred, 橋 passed over. The model
    // writes 橋 over it, and the user commits that as it was shown.
    let (user, mut session) = taught_hashi(0);
    assert!(weight(&user, "はし", "箸") < 0 && weight(&user, "はし", "橋") > 0);
    session.set_reading("はし");
    session.commit_verified("橋", &[(0, 2)]);
    assert!(lessons(&user).is_empty(), "{:?}", lessons(&user));
    assert_eq!(best(&mut session, "はし"), "橋");
    // Nothing was taught: no lesson for 橋 either way.
    assert_eq!(weight(&user, "はし", "橋"), 0);
    // Undoing the commit puts the lessons back.
    let (user, mut session) = taught_hashi(0);
    let before = sorted_lessons(&user);
    session.set_reading("はし");
    session.commit_verified("橋", &[(0, 2)]);
    assert!(session.undo_commit());
    assert_eq!(sorted_lessons(&user), before);

    // A commit of the dictionary's own first choice has nothing to cancel.
    let (user, mut session) = taught_hashi(0);
    let before = lessons(&user);
    session.set_reading("はし");
    session.commit_verified("箸", &[(0, 2)]);
    assert_eq!(lessons(&user), before);
    // Nor has a commit outside what the model wrote: here it wrote を only.
    session.set_reading("はしをわたる");
    let first = session.best().unwrap().text;
    assert_eq!(first, "箸を渡る");
    session.commit_verified("橋を渡る", &[(2, 3)]);
    assert_eq!(lessons(&user), before);
    // Over the stretch of はし, the lessons go.
    session.set_reading("はしをわたる");
    session.commit_verified("橋を渡る", &[(0, 2)]);
    assert!(lessons(&user).is_empty(), "{:?}", lessons(&user));
}

#[test]
fn a_commit_of_the_models_text_leaves_the_users_choices() {
    // Chosen once: the spelling passed over (橋) holds against the model,
    // and stays; the spelling chosen (箸) does not hold yet, and goes.
    let (user, mut session) = taught_hashi(1);
    assert!(user.taught("はし", "橋") > 0 && user.taught("はし", "箸") == 0);
    session.set_reading("はし");
    session.commit_verified("橋", &[(0, 2)]);
    assert_eq!(weight(&user, "はし", "箸"), 0);
    assert!(weight(&user, "はし", "橋") > 0);

    // Chosen twice: both are the user's, and both stay.
    let (user, mut session) = taught_hashi(2);
    let before = lessons(&user);
    session.set_reading("はし");
    session.commit_verified("橋", &[(0, 2)]);
    assert_eq!(lessons(&user), before);
    assert_eq!(best(&mut session, "はし"), "箸");

    // A word the user registered stays, with its lesson.
    let (user, mut session) = taught_hashi(0);
    user.add_entry(entry("はし", "箸", "名詞")).unwrap();
    session.set_reading("はし");
    session.commit_verified("橋", &[(0, 2)]);
    assert!(weight(&user, "はし", "箸") < 0);
    // The lesson against 橋 was not the user's choice, and goes.
    assert_eq!(weight(&user, "はし", "橋"), 0);
}

/// What the block of character forms at the bottom of a candidate list
/// commits (TSU-123), as the frontend's conversion keys do: the keys typed
/// for the reading as letters (`neko`, `Neko`, `ｎｅｋｏ`), chosen. They are
/// no way to write the reading's words, so they teach nothing: no lesson,
/// no learned word, nothing for suggestions; the reading converts as
/// before. (The kana forms are spellings of the reading, and teach as a
/// choice in kana does: `a_reading_chosen_in_kana_holds_only_what_was_on_screen`.)
#[test]
fn letters_chosen_for_a_kana_reading_teach_nothing() {
    let dict = mini_dict();
    let user = UserData::with_params(Arc::clone(&dict), no_fading());
    let mut session = Session::with_user_data(Arc::clone(&user));
    let first = best(&mut session, "ねこ");
    for letters in ["neko", "Neko", "ｎｅｋｏ", "NEKO"] {
        session.set_reading("ねこ");
        let report = session.commit_chosen(letters, None);
        assert_eq!(report.learned, 0, "{letters}");
        assert!(!report.recognized, "{letters}");
    }
    assert_eq!(lessons(&user), []);
    assert_eq!(user.history_count(), 0);
    assert_eq!(best(&mut session, "ねこ"), first);

    // A Latin word typed as such (its reading is the letters) written in
    // small letters: no lesson either.
    session.set_reading("Neko");
    let report = session.commit_chosen("neko", None);
    assert_eq!(report.learned, 0);
    assert_eq!(lessons(&user), []);
}
