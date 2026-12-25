//! The words added to one reading stay within the limits of the lattice
//! ([`super::lattice::MAX_EXTRA_WORDS`], [`super::lattice::MAX_EXTRA_BYTES`]),
//! whatever adds them, and what is on screen is written the same at the limit
//! as below it.

use std::sync::Arc;

use super::lattice::{MAX_EXTRA_BYTES, MAX_EXTRA_WORDS};
use super::tests_rewrite::{dict, fixed, session, with_user};
use super::{MAX_READING_CHARS, Made, Phrase, Session};
use crate::dict::Entry;
use crate::user::UserData;

fn texts(phrases: &[Phrase]) -> Vec<&str> {
    phrases.iter().map(|phrase| phrase.text.as_str()).collect()
}

/// A noun of the dictionary, dearer or cheaper by `cost`.
fn noun(session: &Session, cost: i16) -> Entry {
    let dict = session.dictionary();
    let id = dict.pos_class("noun").unwrap_or(dict.unknown_id());
    Entry {
        left_id: id,
        right_id: id,
        cost,
    }
}

/// Fills the room for special words with words that no request needs again.
fn fill(session: &mut Session) {
    let reading = session.reading();
    let chars = reading.chars().count();
    for n in 0..MAX_EXTRA_WORDS / 2 {
        let text = format!("埋{n}");
        session
            .phrases_shown(&[], &[fixed(chars, Some(&text))])
            .expect("a text on screen has phrases");
    }
    session.lattice.check_extras();
}

#[test]
fn words_on_screen_stay_within_the_limit() {
    let dict = dict();
    let mut session = session(&dict);
    session.set_reading("ねこがいま");
    let mut most = 0;
    for n in 0..MAX_EXTRA_WORDS + 500 {
        let cat = format!("猫{n}");
        let shown = [
            fixed(2, Some(&cat)),
            fixed(1, Some("が")),
            fixed(2, Some("居間")),
        ];
        let phrases = session.phrases_shown(&[], &shown).expect("phrases");
        // The text is what is on screen, cut where its words end, at the
        // limit as before it.
        assert_eq!(texts(&phrases), [format!("{cat}が"), "居間".into()], "{n}");
        // The word is there for what the user does next with the phrases.
        let resized = [fixed(2, Some(&cat)), fixed(1, None)];
        let phrases = session.phrases(&resized).expect("phrases");
        assert_eq!(phrases[0].text, cat);
        let (words, _) = session.lattice.check_extras();
        most = most.max(words);
    }
    assert!(most <= MAX_EXTRA_WORDS, "{most} added words");
    // The best conversion of the reading does not know any of them.
    let fresh = {
        let mut fresh = super::tests_rewrite::session(&dict);
        fresh.set_reading("ねこがいま");
        fresh.best()
    };
    assert_eq!(session.best(), fresh);
    // And a new reading starts with none.
    session.set_reading("いま");
    assert_eq!(session.lattice.check_extras(), (0, 0));
}

#[test]
fn long_texts_on_screen_stay_within_the_limit_of_bytes() {
    let dict = dict();
    let mut session = session(&dict);
    session.set_reading("ねこが");
    let long = "猫".repeat(4000);
    for n in 0..100 {
        let cat = format!("{long}{n}");
        let shown = [fixed(2, Some(&cat)), fixed(1, Some("が"))];
        let phrases = session.phrases_shown(&[], &shown).expect("phrases");
        assert_eq!(texts(&phrases), [format!("{cat}が")]);
        let (_, bytes) = session.lattice.check_extras();
        assert!(bytes <= MAX_EXTRA_BYTES, "{bytes} bytes");
    }
    // A text that has no room at all is one phrase, and still itself.
    let huge = "猫".repeat(MAX_EXTRA_BYTES);
    let shown = [fixed(2, Some(&huge)), fixed(1, Some("が"))];
    let phrases = session.phrases_shown(&[], &shown).expect("phrases");
    assert_eq!(texts(&phrases), [format!("{huge}が")]);
    session.lattice.check_extras();
}

/// The phrases on screen are asked for again and again while the user goes
/// through the ways to write another one: their words are not the ones that
/// go.
#[test]
fn words_in_use_stay_when_others_make_room() {
    let dict = dict();
    let mut session = session(&dict);
    session.set_reading("ねこが100えん");
    let first = [
        fixed(2, Some("寝子")),
        fixed(1, Some("が")),
        fixed(5, Some("100円")),
    ];
    let phrases = session.phrases_shown(&[], &first).expect("phrases");
    assert_eq!(texts(&phrases), ["寝子が", "100円"]);
    for n in 0..MAX_EXTRA_WORDS {
        let other = format!("壱佰円{n}");
        let shown = [
            fixed(2, Some("寝子")),
            fixed(1, Some("が")),
            fixed(5, Some(&other)),
        ];
        // `寝子` was added once, by the first request; what comes after
        // finds it.
        session.phrases_shown(&[], &shown).expect("phrases");
        let found = session.phrases(&[fixed(2, Some("寝子"))]);
        assert_eq!(found.expect("phrases")[0].text, "寝子", "{n}");
    }
    // At the limit, a form of the number is found with it in front.
    let forms = [
        fixed(2, Some("寝子")),
        fixed(1, Some("が")),
        fixed(5, Some("１００円")),
    ];
    let phrases = session.phrases(&forms).expect("phrases");
    assert_eq!(phrases[0].text, "寝子");
    assert_eq!(phrases[2].text, "１００円");
    let (words, _) = session.lattice.check_extras();
    assert!(words > MAX_EXTRA_WORDS / 4 && words <= MAX_EXTRA_WORDS);
}

/// The other way to special words: texts with numbers in them, of which one
/// reading can have very many.
#[test]
fn forms_of_numbers_stay_within_the_limit() {
    let dict = dict();
    let mut session = session(&dict);
    let reading: String = "いちにさんよんごろくななはちきゅう"
        .chars()
        .cycle()
        .take(MAX_READING_CHARS)
        .collect();
    session.set_reading(&reading);
    let best = session.best();
    let digits = "123456789".repeat(5);
    let wide = "１２３４５６７８９".repeat(5);
    let kanji = "一二三四五六七八九".repeat(5);
    let mut most = 0;
    for text in [&digits, &wide, &kanji, &digits] {
        // Not a conversion of the reading, whatever is added.
        assert!(session.phrases(&[fixed(1, Some(text))]).is_none());
        let _ = session.candidates_with_prefix(text, 1);
        assert!(session.phrases_spelled(&[], text).is_none());
        let (words, _) = session.lattice.check_extras();
        most = most.max(words);
    }
    // It did reach the limit, where a quarter of the room is made at once.
    assert!(most >= MAX_EXTRA_WORDS / 2 / 4 * 3, "{most} added words");
    // What the reading can be written as is found all the same.
    assert_eq!(session.best(), best);
    let best = best.expect("a conversion").text;
    let phrases = session.phrases_spelled(&[], &best).expect("phrases");
    assert_eq!(texts(&phrases).concat(), best);
    let start = [fixed(2, Some("１")), fixed(1, Some("２"))];
    let phrases = session.phrases(&start).expect("phrases");
    assert_eq!(texts(&phrases)[..2], ["１", "２"]);
    session.lattice.check_extras();
}

/// Words that take part in every search ([`Session::add_word`]) have a room
/// of their own, and the search stays right when one of them goes.
#[test]
fn ordinary_added_words_stay_within_the_limit() {
    let dict = dict();
    let mut session = session(&dict);
    session.set_reading("ねこがいま");
    let shown = [
        fixed(2, Some("寝子")),
        fixed(1, Some("が")),
        fixed(2, Some("居間")),
    ];
    session.phrases_shown(&[], &shown).expect("phrases");
    let class = noun(&session, 100);
    for n in 0..MAX_EXTRA_WORDS {
        // Over either word, each one cheaper than nearly all before it.
        let start = if n % 2 == 0 { 0 } else { 3 };
        let cost = 3000 - i16::try_from(n % 3000).unwrap();
        let word = Entry { cost, ..class };
        assert!(session.add_word(start, start + 2, &format!("語{n}"), word));
        session.lattice.check_extras();
    }
    let added = session.added_words();
    assert!(added.len() > MAX_EXTRA_WORDS / 4 && added.len() <= MAX_EXTRA_WORDS / 2);
    // The newest are there, in the order they were added.
    let last = format!("語{}", MAX_EXTRA_WORDS - 1);
    assert_eq!(added.last().map(|word| word.surface.as_str()), Some(&*last));
    // Every search gives what a session gives that only ever had these.
    let mut fresh = super::tests_rewrite::session(&dict);
    fresh.set_reading("ねこがいま");
    for word in &added {
        assert!(fresh.add_word(word.start, word.end, &word.surface, word.class));
    }
    assert_eq!(session.best(), fresh.best());
    assert_eq!(session.candidates(20), fresh.candidates(20));
    // The words on screen did not make room for them.
    let phrases = session.phrases(&[fixed(2, Some("寝子"))]).expect("phrases");
    assert_eq!(phrases[0].text, "寝子");
    // A word longer than the room for all of them is not added.
    let huge = "語".repeat(MAX_EXTRA_BYTES);
    assert!(!session.add_word(0, 2, &huge, class));
    assert_eq!(session.added_words(), added);
}

/// A commit looks for what is committed and for what was shown, one after
/// the other, and learns from both: at the limit as below it.
#[test]
fn a_commit_at_the_limit_teaches_what_it_teaches_below_it() {
    let dict = dict();
    let taught = |full: bool| {
        let user = UserData::new(Arc::clone(&dict));
        let mut session = with_user(&user);
        let mut reports = Vec::new();
        for (reading, text, made) in [
            (
                "ねこが100えん",
                "猫が１００円",
                Made::Chosen(Some("寝子が百円")),
            ),
            (
                "ねこが100えん",
                "寝子が１００円",
                Made::Chosen(Some("猫が100円")),
            ),
            ("2026ねん", "二〇二六年", Made::Shown(None)),
            ("やじるし", "→", Made::Chosen(Some("矢印"))),
            ("ねこが100えん", "猫が１００円", Made::Verified(&[(0, 8)])),
        ] {
            session.set_reading(reading);
            if full {
                fill(&mut session);
            }
            reports.push(session.commit_written(text, text, made));
        }
        (reports, user.lesson_count(), {
            session.set_reading("ねこが100えん");
            session.candidates(10)
        })
    };
    assert_eq!(taught(true), taught(false));
}

/// A reading that changes and a user's data that changes keep the words
/// that still lie in the reading, and what is counted of them.
#[test]
fn added_words_are_counted_through_every_change_of_the_reading() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    session.set_reading("ねこがいま");
    let class = noun(&session, 3000);
    assert!(session.add_word(0, 2, "寝子", class));
    assert!(session.add_word(3, 5, "異間", class));
    let shown = [
        fixed(2, Some("禰子")),
        fixed(1, Some("が")),
        fixed(2, Some("居真")),
    ];
    session.phrases_shown(&[], &shown).expect("phrases");
    assert_eq!(session.lattice.check_extras().0, 4);
    // Cut in the last word, and typed on.
    for reading in ["ねこがい", "ねこがいまは", "ねこがいま"] {
        session.set_reading(reading);
        assert_eq!(session.lattice.check_extras().0, 2, "{reading}");
    }
    // The user's data changes: built again, with the words.
    let entry = crate::user::dictionary::UserEntry::new("いま", "伊万", "名詞").unwrap();
    assert!(user.add_entry(entry).unwrap());
    session.set_reading("ねこがいま");
    assert_eq!(session.lattice.check_extras().0, 2);
    let phrases = session.phrases(&[fixed(2, Some("禰子"))]).expect("phrases");
    assert_eq!(phrases[0].text, "禰子");
    assert_eq!(session.added_words().len(), 1);
    session.clear();
    assert_eq!(session.lattice.check_extras(), (0, 0));
}
