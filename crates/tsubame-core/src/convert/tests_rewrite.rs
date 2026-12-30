//! Tests of the candidate-rewriting stage as a session shows it: every rule
//! of [`crate::rewrite`] about where a special candidate goes, commits of
//! such candidates, what they teach, and what the stage must leave alone.

use std::sync::Arc;

use super::tests::READINGS;
use super::{CommitReport, FixedPhrase, Request, Session};
use crate::dict::builder::compile_with;
use crate::dict::source::RawEntry;
use crate::dict::special::{Extras, PostalEntry, SpecialEntry};
use crate::dict::{Dictionary, class};
use crate::rewrite::date::{DateTime, FixedClock};
use crate::rewrite::{EMOJI_FLOOR, FLOOR, KANJI_MARGIN, Kind, PROMOTED, Rewriter};
use crate::testutil::{BOS, NOUN, NUM_CLASSES, PARTICLE, VERB, connection, mini_source};
use crate::user::UserData;
use crate::user::dictionary::UserEntry;

const NUMBER: u16 = NUM_CLASSES as u16;
const COUNTER: u16 = NUMBER + 1;
const CLASSES: usize = NUM_CLASSES + 2;

fn link(left: u16, right: u16) -> i16 {
    match (left, right) {
        (l, r) if l < NUMBER && r < NUMBER => connection(l, r),
        (NUMBER, NUMBER) | (NUMBER, COUNTER) => 100,
        (BOS, NUMBER) => 500,
        (PARTICLE, NUMBER) => 300,
        (_, NUMBER) => 1500,
        (_, COUNTER) => 3000,
        (NUMBER, BOS) => 800,
        (NUMBER | COUNTER, PARTICLE) => 200,
        (COUNTER, BOS) => 300,
        (COUNTER, NOUN) => 1500,
        (COUNTER, VERB) => 1800,
        _ => 2000,
    }
}

/// The test dictionary with what numbers need (digits, numerals, counters
/// and their classes) and a few more words; all made up for these tests.
fn source() -> crate::dict::source::SourceData {
    let mut source = mini_source();
    let mut add = |reading: &str, surface: &str, class: u16, cost: i16| {
        source.entries.push(RawEntry {
            reading: reading.to_string(),
            surface: surface.to_string(),
            left_id: class,
            right_id: class,
            cost,
        });
    };
    for digit in '0'..='9' {
        add(&digit.to_string(), &digit.to_string(), NUMBER, 2000);
    }
    for (reading, numeral) in [
        ("いち", "一"),
        ("に", "二"),
        ("さん", "三"),
        ("ろく", "六"),
        ("じゅう", "十"),
        ("ひゃく", "百"),
        ("せん", "千"),
        ("まん", "万"),
    ] {
        add(reading, numeral, NUMBER, 1500);
    }
    // As in real dictionaries, the commonest way to write "three o'clock".
    add("さん", "3", NUMBER, 1400);
    for (reading, counter) in [("えん", "円"), ("ねん", "年"), ("にん", "人"), ("じ", "時")]
    {
        add(reading, counter, COUNTER, 1000);
    }
    for (reading, word, class, cost) in [
        ("えん", "園", NOUN, 4000),
        ("えん", "縁", NOUN, 4500),
        ("えん", "宴", NOUN, 5000),
        ("やじるし", "矢印", NOUN, 3000),
        ("ねこ", "猫", NOUN, 3000),
        ("かお", "顔", NOUN, 3000),
        ("ほし", "星", NOUN, 3000),
        ("あした", "明日", NOUN, 3000),
        ("ことし", "今年", NOUN, 3000),
        ("ふたり", "二人", NOUN, 3000),
        // A number that the dictionary also lists as a plain noun.
        ("ろくせん", "六千", NOUN, 2500),
        ("さんじ", "惨事", NOUN, 5500),
        ("あう", "会う", VERB, 3000),
        ("で", "で", PARTICLE, 400),
        ("へいせい", "平成", NOUN, 3000),
        ("いま", "今", NOUN, 3000),
        ("いま", "居間", NOUN, 4500),
        // Two words and a kanji for a reading that has more kanji (rule 9).
        ("かん", "感", NOUN, 3000),
        ("かん", "間", NOUN, 3500),
        ("かん", "缶", NOUN, 9500),
        // A reading whose first candidate is two words (`来た`), with a
        // word behind it.
        ("き", "来", VERB, 2500),
        ("た", "た", PARTICLE, 300),
        ("きた", "北", NOUN, 6000),
    ] {
        add(reading, word, class, cost);
    }
    source.num_classes = CLASSES;
    source.connection = (0..CLASSES as u16)
        .flat_map(|left| (0..CLASSES as u16).map(move |right| link(left, right)))
        .collect();
    source.class_flags.resize(CLASSES, 0);
    source.class_flags[usize::from(NUMBER)] = class::NUMBER;
    source.class_flags[usize::from(COUNTER)] = class::DEPENDENT;
    source
        .description
        .push_str(&format!("pos.number={NUMBER}\npos.counter={COUNTER}\n"));
    source
}

const STARS: [&str; 11] = ["☆", "★", "✩", "✪", "✫", "✬", "✭", "✮", "✯", "✰", "✱"];
const KANJI: [&str; 11] = [
    "干", "汗", "缶", "看", "乾", "感", "漢", "管", "関", "観", "鑑",
];

fn extras() -> Extras {
    let mut extras = Extras::default();
    let mut add = |reading: &str, kind: Kind, text: &str| {
        extras.special.push(SpecialEntry {
            reading: reading.to_string(),
            kind,
            text: text.to_string(),
        });
    };
    add("ねこ", Kind::Emoji, "🐱");
    add("ねこ", Kind::Emoji, "🐈");
    add("ねこ", Kind::Emoticon, "(=^・^=)");
    add("やじるし", Kind::Symbol, "➡");
    for star in STARS {
        add("ほし", Kind::Symbol, star);
    }
    // In the order of the data; `感` and `缶` are words of the dictionary
    // too.
    for kanji in KANJI {
        add("かん", Kind::Kanji, kanji);
    }
    add("きた", Kind::Kanji, "北");
    add("きた", Kind::Kanji, "鍛");
    let mut town = |code: u32, municipality: &str, town: &str| {
        extras.postal.push(PostalEntry {
            code,
            municipality: municipality.to_string(),
            town: town.to_string(),
        });
    };
    town(1_000_001, "東京都千代田区", "千代田");
    for n in 0..10 {
        town(4_520_961, "愛知県清須市", &format!("春日{n}"));
    }
    extras
}

pub(super) fn dict() -> Arc<Dictionary> {
    let (bytes, _) = compile_with(source(), &extras()).expect("the test dictionary compiles");
    let dict = Dictionary::from_bytes(bytes).expect("the test dictionary loads");
    dict.verify().expect("the test dictionary verifies");
    Arc::new(dict)
}

/// Thursday 2026-12-10, 13:05.
fn clock() -> Rewriter {
    let now = DateTime::new(2026, 12, 10, 13, 5, 0).expect("a real moment");
    Rewriter::with_clock(Arc::new(FixedClock(now)))
}

pub(super) fn session(dict: &Arc<Dictionary>) -> Session {
    let mut session = Session::new(Arc::clone(dict));
    session.set_rewriter(clock());
    session
}

pub(super) fn with_user(user: &Arc<UserData>) -> Session {
    let mut session = Session::with_user_data(Arc::clone(user));
    session.set_rewriter(clock());
    session
}

fn list(session: &mut Session, reading: &str, n: usize) -> Vec<String> {
    session.set_reading(reading);
    session.candidates(n).into_iter().map(|c| c.text).collect()
}

/// The list without the stage.
fn plain(dict: &Arc<Dictionary>, reading: &str, n: usize) -> Vec<String> {
    let mut session = Session::new(Arc::clone(dict));
    session.set_rewriter(Rewriter::off());
    list(&mut session, reading, n)
}

fn position(list: &[String], text: &str) -> usize {
    list.iter()
        .position(|t| t == text)
        .unwrap_or_else(|| panic!("{text} is not in {list:?}"))
}

/// Readings that trigger something, and some that do not.
const SPECIAL_READINGS: &[&str] = &[
    "きょう",
    "きょうは",
    "きょうはいいてんきです",
    "あした",
    "ことし",
    "100えん",
    "ひゃくえん",
    "2026ねん",
    "にせんにじゅうろくねん",
    "さんじ",
    "さんじにあう",
    "さんにんで100えん",
    "ふたり",
    "やじるし",
    "やじるしを",
    "ねこ",
    "ほし",
    "かお",
    "1+2*3=",
    "1000001",
    "100-0001",
    "452-0961",
    "1,234",
    "3.14",
    "へいせい20ねん",
    "いま",
    "かん",
    "かんで",
    "きた",
];

fn strs(list: &[String]) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}

fn entry(reading: &str, word: &str, pos: &str) -> UserEntry {
    UserEntry::new(reading, word, pos).expect("a valid entry")
}

pub(super) fn fixed(chars: usize, text: Option<&str>) -> FixedPhrase<'_> {
    FixedPhrase { chars, text }
}

// ----- the rules, in the order of the module documentation ------------------

#[test]
fn rule_1_the_first_candidate_is_the_searchs() {
    let dict = dict();
    let mut session = session(&dict);
    for reading in READINGS.iter().chain(SPECIAL_READINGS) {
        let first = plain(&dict, reading, 1);
        for n in [1, 2, 5, 12] {
            let on = list(&mut session, reading, n);
            assert_eq!(on.first(), first.first(), "{reading}, n = {n}");
        }
        assert_eq!(session.best().map(|c| c.text), first.first().cloned());
        let converted = session.convert(&Request::new(reading).n_best(3));
        assert_eq!(converted.first().map(|c| &c.text), first.first());
    }
}

#[test]
fn rule_2_ordinary_candidates_keep_their_order() {
    let dict = dict();
    let mut session = session(&dict);
    for reading in READINGS.iter().chain(SPECIAL_READINGS) {
        let off = plain(&dict, reading, 300);
        // Room for them and for the special candidates.
        let on = list(&mut session, reading, 1000);
        // None is removed.
        for text in &off {
            assert!(on.contains(text), "{reading}: {text} is gone");
        }
        // And none overtakes another, unless it is also a special candidate
        // and stands where that one goes (rule 3; `三時` below).
        let kept: Vec<&String> = on.iter().filter(|text| off.contains(text)).collect();
        if !matches!(*reading, "さんじ" | "さんにんで100えん") {
            assert_eq!(kept, off.iter().collect::<Vec<_>>(), "{reading}");
        }
        assert_eq!(kept.len(), off.len(), "{reading}");
    }
}

#[test]
fn rule_3_a_text_is_listed_once_at_the_earlier_place() {
    let dict = dict();
    let mut session = session(&dict);
    for reading in READINGS.iter().chain(SPECIAL_READINGS) {
        let on = list(&mut session, reading, 600);
        let mut distinct = on.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), on.len(), "{reading}: {on:?}");
    }
    // `三時` is the second ordinary candidate and a form of the first one's
    // number: it is listed where the forms go, and not again.
    assert_eq!(strs(&plain(&dict, "さんじ", 3)), ["3時", "三時", "惨事"]);
    assert_eq!(
        strs(&list(&mut session, "さんじ", 4)),
        ["3時", "３時", "三時", "惨事"]
    );
    // A symbol that is a word of the user's is an ordinary candidate there.
    let user = UserData::new(Arc::clone(&dict));
    user.add_entry(entry("やじるし", "→", "記号")).unwrap();
    let mut session = with_user(&user);
    let on = list(&mut session, "やじるし", 12);
    assert_eq!(on.iter().filter(|text| *text == "→").count(), 1);
}

#[test]
fn rule_4_number_forms_follow_the_candidate_they_are_forms_of() {
    let dict = dict();
    let mut session = session(&dict);
    // Typed digits: the everyday forms directly after, the others after
    // FLOOR ordinary candidates.
    assert_eq!(
        strs(&list(&mut session, "100えん", 8)),
        [
            "100円",
            "１００円",
            "百円",
            "100園",
            "100縁",
            "一〇〇円",
            "壱百円",
            "100宴"
        ]
    );
    // Spelled out: the same forms the other way round.
    assert_eq!(
        strs(&list(&mut session, "ひゃくえん", 8)),
        [
            "百円",
            "100円",
            "１００円",
            "百園",
            "百縁",
            "一〇〇円",
            "壱百円",
            "百宴"
        ]
    );
    // A year is not grouped, and `二〇二六` is its everyday kanji form.
    let year = list(&mut session, "2026ねん", 12);
    assert_eq!(strs(&year[..3]), ["2026年", "２０２６年", "二〇二六年"]);
    assert!(!year.iter().any(|text| text.contains(',')));
    assert!(position(&year, "二千二十六年") > FLOOR);
    // A number and its counter in one word, read the old way.
    assert_eq!(
        strs(&list(&mut session, "ふたり", 4)),
        ["二人", "2人", "２人", "ふたり"]
    );
    // A number that the dictionary lists as a noun is still a number.
    assert_eq!(
        strs(&list(&mut session, "ろくせん", 3)),
        ["六千", "6000", "６０００"]
    );
    // Typed with separators.
    assert_eq!(
        strs(&list(&mut session, "1,234", 5)),
        ["1,234", "1234", "１２３４", "１，２３４", "千二百三十四"]
    );
    assert_eq!(strs(&list(&mut session, "3.14", 5)), ["3.14", "３．１４"]);
    // A number alone has every form.
    let alone = list(&mut session, "12", 20);
    for form in [
        "１２",
        "十二",
        "一二",
        "壱拾弐",
        "⑫",
        "Ⅻ",
        "ⅻ",
        "0xC",
        "014",
        "0b1100",
    ] {
        assert!(
            alone.contains(&form.to_string()),
            "{form} is not in {alone:?}"
        );
    }

    // Several numbers are written alike, and the conversion counts as one
    // expression as long as every phrase has a number.
    assert_eq!(
        strs(&list(&mut session, "さんにんで100えん", 4)),
        ["3人で100円", "３人で１００円", "三人で百円", "三人で100円"]
    );
    // A year among them is written the way years are.
    let date = list(&mut session, "2026ねん10にん", 3);
    assert_eq!(strs(&date[1..]), ["２０２６年１０人", "二〇二六年十人"]);
}

#[test]
fn rule_4_a_sentence_gets_no_number_forms() {
    let dict = dict();
    let mut session = session(&dict);
    // A phrase without a number: the candidates are whole sentences, and
    // all of them are the search's.
    for reading in ["さんじにあう", "きょうは100えん", "100えんのとり"] {
        assert_eq!(
            list(&mut session, reading, 600),
            plain(&dict, reading, 600),
            "{reading}"
        );
    }
    // The forms are in the list of the phrase that has the number.
    session.set_reading("さんじにあう");
    let ways = session.phrase_candidates(&[fixed(4, None)], 8);
    assert_eq!(strs(&ways[..4]), ["3時に", "３時に", "三時に", "惨事に"]);
}

#[test]
fn rule_4_only_a_candidate_near_the_top_gets_number_forms() {
    let dict = dict();
    let mut session = session(&dict);
    // `に` is the particle first; `二` comes further down, and nobody who
    // typed `に` is helped by `2`, `２`, `弐` among the first candidates.
    let plain = plain(&dict, "にわ", 20);
    let two = plain.iter().position(|text| text.starts_with('二'));
    assert!(two.is_some_and(|at| at >= 1), "{plain:?}");
    let on = list(&mut session, "きょうはいいてんきです", 600);
    assert!(
        !on.iter()
            .any(|text| text.chars().any(|c| c.is_ascii_digit()))
    );
}

#[test]
fn rule_5_other_kinds_are_triggered_by_the_whole_reading() {
    let dict = dict();
    let mut session = session(&dict);
    // The particles that end the reading are kept.
    let on = list(&mut session, "きょうは", 12);
    assert!(on.contains(&"2026/12/10は".to_string()), "{on:?}");
    let on = list(&mut session, "やじるしを", 12);
    assert!(on.contains(&"→を".to_string()), "{on:?}");
    // Inside a sentence nothing is triggered.
    for reading in [
        "きょうはいいてんきです",
        "きょうと",
        "ねこがいる",
        "やじるしをとり",
    ] {
        let on = list(&mut session, reading, 600);
        assert_eq!(on, plain(&dict, reading, 600), "{reading}");
    }
}

#[test]
fn rule_6_special_candidates_follow_the_words_for_the_reading() {
    let dict = dict();
    let mut session = session(&dict);
    // FLOOR words first; the fourth word comes after the dates.
    assert_eq!(
        strs(&list(&mut session, "きょう", 10)),
        [
            "今日",
            "京",
            "強",
            "2026/12/10",
            "2026-12-10",
            "2026年12月10日",
            "令和8年12月10日",
            "12月10日(木)",
            "木曜日",
            "教",
        ]
    );
    // One word for the reading: the symbols come before the guesses.
    assert_eq!(
        strs(&list(&mut session, "やじるし", 5)),
        ["矢印", "→", "←", "↑", "↓"]
    );
    assert_eq!(
        strs(&list(&mut session, "いま", 6)),
        ["今", "居間", "13:05", "13時05分", "午後1時5分", "胃ま"]
    );
    assert_eq!(
        strs(&list(&mut session, "ことし", 3)),
        ["今年", "2026年", "令和8年"]
    );
    assert_eq!(
        strs(&list(&mut session, "へいせい20ねん", 2)),
        ["平成20年", "2008年"]
    );
    // The answer to a calculation and an address come directly after the
    // first candidate.
    assert_eq!(
        strs(&list(&mut session, "1+2*3=", 5)),
        ["1+2*3=", "7", "1+2*3=7"]
    );
    assert_eq!(
        strs(&list(&mut session, "100-0001", 3)),
        [
            "100-0001",
            "東京都千代田区千代田",
            "〒100-0001 東京都千代田区千代田"
        ]
    );
    // Seven digits without the hyphen are usually a number: the address
    // comes after its common forms and before the rare ones.
    let million = list(&mut session, "1000001", 600);
    assert_eq!(million[0], "1000001");
    let address = position(&million, "東京都千代田区千代田");
    assert_eq!(million[address + 1], "〒100-0001 東京都千代田区千代田");
    for common in [
        "１０００００１",
        "1,000,001",
        "１，０００，００１",
        "百万一",
        "100万1",
    ] {
        assert!(
            position(&million, common) < address,
            "{common}: {million:?}"
        );
    }
    for rare in ["壱百万壱", "0xF4241"] {
        assert!(position(&million, rare) > address, "{rare}: {million:?}");
    }
    assert_eq!(
        list(&mut session, "１０００００１", 600)[address],
        million[address]
    );
    // Only seven digits that are a code in the table.
    for reading in ["1000002", "100000", "10000010", "4520961"] {
        let numbers = list(&mut session, reading, 600);
        let towns = numbers
            .iter()
            .filter(|text| text.contains('都') || text.contains('県'));
        assert_eq!(
            towns.count(),
            usize::from(reading == "4520961") * 20,
            "{reading}: {numbers:?}"
        );
    }
    // Emoji come after EMOJI_FLOOR ordinary candidates; a 顔文字 for the
    // same reading comes where symbols do.
    let cat = list(&mut session, "ねこ", 12);
    let ordinary = plain(&dict, "ねこ", 12);
    assert_eq!(cat[1], "(=^・^=)");
    assert_eq!(position(&cat, "🐱"), EMOJI_FLOOR + 1);
    assert_eq!(position(&cat, "🐈"), EMOJI_FLOOR + 2);
    assert_eq!(cat[EMOJI_FLOOR], ordinary[EMOJI_FLOOR - 1]);
}

#[test]
fn rule_7_a_kind_has_a_limited_number_of_promoted_candidates() {
    let dict = dict();
    let mut session = session(&dict);
    let ordinary = plain(&dict, "ほし", 600);
    let on = list(&mut session, "ほし", 600);
    // 星, then PROMOTED symbols, then the other ordinary candidates, then
    // the other symbols.
    assert_eq!(on[0], "星");
    assert_eq!(on[1 + PROMOTED..PROMOTED + ordinary.len()], ordinary[1..]);
    let over = &on[PROMOTED + ordinary.len()..];
    assert!(!over.is_empty());
    for star in STARS {
        assert!(on.contains(&star.to_string()), "{star}");
    }
    assert!(over.contains(&STARS[STARS.len() - 1].to_string()));
    // A code that covers ten towns.
    let towns = list(&mut session, "452-0961", 600);
    assert_eq!(towns[1], "愛知県清須市春日0");
    assert_eq!(towns[PROMOTED], "愛知県清須市春日7");
    // The reading has one ordinary candidate, so the rest follows at once.
    assert_eq!(towns[PROMOTED + 1], "愛知県清須市春日8");
    assert!(towns.contains(&"〒452-0961 愛知県清須市春日9".to_string()));
}

#[test]
fn rule_8_the_users_dictionary_comes_first() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    // A user word is an ordinary candidate: it can be the first one.
    user.add_entry(entry("きょう", "杏", "名詞")).unwrap();
    let on = list(&mut session, "きょう", 12);
    assert!(position(&on, "杏") < position(&on, "2026/12/10"), "{on:?}");
    // A suppressed spelling is not offered by the stage either: as a
    // symbol, as a form of a number, as a date.
    for (reading, word) in [
        ("やじるし", "←"),
        ("100", "１００"),
        ("ひゃく", "100"),
        ("きょう", "木曜日"),
    ] {
        session.set_reading(reading);
        let before = list(&mut session, reading, 600);
        assert!(
            before.iter().any(|text| text.starts_with(word)),
            "{reading}"
        );
        user.add_entry(entry(reading, word, "抑制単語")).unwrap();
        let after = list(&mut session, reading, 600);
        assert!(
            !after.iter().any(|text| text.starts_with(word)),
            "{after:?}"
        );
        // And cannot be committed as a conversion.
        session.set_reading(reading);
        assert!(!session.commit(word).recognized, "{reading}");
    }
    let on = list(&mut session, "100えん", 600);
    assert!(!on.contains(&"１００円".to_string()), "{on:?}");
    assert!(on.contains(&"百円".to_string()));
}

#[test]
fn rule_9_single_kanji_come_after_the_words() {
    let dict = dict();
    let mut session = session(&dict);
    // The words first (`缶` too, though far behind: it is a word), then the
    // kanji the list does not have yet, in the order of the data, then
    // the guesses far behind the first candidate.
    let words = plain(&dict, "かん", 4);
    assert_eq!(strs(&words), ["感", "間", "缶", "かん"]);
    let on = list(&mut session, "かん", 20);
    assert_eq!(
        strs(&on[..13]),
        [
            "感", "間", "缶", "干", "汗", "看", "乾", "漢", "管", "関", "観", "鑑", "かん"
        ]
    );
    // Each once.
    assert_eq!(on.iter().filter(|text| *text == "缶").count(), 1);
    // All of them, beyond PROMOTED (rule 7 does not apply).
    assert!(KANJI.len() > PROMOTED);
    for kanji in KANJI {
        assert!(on.contains(&kanji.to_string()), "{kanji}: {on:?}");
    }

    // A phrase: the kanji with the particle that ends it.
    let on = list(&mut session, "かんで", 20);
    assert_eq!(strs(&on[..4]), ["感で", "間で", "缶で", "干で"]);
    assert!(position(&on, "汗で") > position(&on, "間で"), "{on:?}");

    // A first candidate of two words: candidates near it in cost come
    // first, words or not; then the kanji that are missing.
    assert_eq!(strs(&plain(&dict, "きた", 3)), ["来た", "北", "きた"]);
    assert_eq!(
        strs(&list(&mut session, "きた", 4)),
        ["来た", "北", "鍛", "きた"]
    );
}

/// Where rule 9 puts the kanji, checked against the costs of the ordinary
/// candidates: after every word for the reading and every candidate within
/// the margin, before any other.
#[test]
fn rule_9_the_kanji_stand_before_the_first_far_guess() {
    let dict = dict();
    let mut session = session(&dict);
    let mut off = Session::new(Arc::clone(&dict));
    off.set_rewriter(Rewriter::off());
    for reading in ["かん", "きた"] {
        off.set_reading(reading);
        let ordinary = off.candidates(30);
        let top = ordinary[0].cost;
        let far = ordinary
            .iter()
            .skip(1)
            .find(|c| c.segments.len() > 1 && c.cost > top + KANJI_MARGIN)
            .map(|c| c.text.clone());
        let near: Vec<String> = ordinary
            .iter()
            .filter(|c| c.cost <= top + KANJI_MARGIN)
            .map(|c| c.text.clone())
            .collect();
        let on = list(&mut session, reading, 40);
        let first_kanji = on
            .iter()
            .position(|text| {
                dict.special_entries(reading)
                    .iter()
                    .any(|(kind, kanji)| *kind == Kind::Kanji && kanji == text)
                    && !ordinary.iter().any(|c| c.text == *text)
            })
            .unwrap_or_else(|| panic!("{reading}: no kanji in {on:?}"));
        for text in &near {
            assert!(position(&on, text) < first_kanji, "{reading}: {text}");
        }
        if let Some(far) = far {
            assert!(position(&on, &far) > first_kanji, "{reading}: {far}");
        }
    }
}

#[test]
fn rule_10_a_registered_word_comes_second() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    let mut off = Session::with_user_data(Arc::clone(&user));
    off.set_rewriter(Rewriter::off());
    user.add_entry(entry("はし", "嘴", "名詞")).unwrap();
    // By cost, after the system's three words for the reading.
    let by_cost = list(&mut off, "はしを", 8);
    assert!(position(&by_cost, "嘴を") > 2, "{by_cost:?}");
    // Directly after the first; the others keep their order.
    let on = list(&mut session, "はしを", 8);
    assert_eq!(on[0], by_cost[0]);
    assert_eq!(on[1], "嘴を", "{on:?}");
    let rest: Vec<&String> = by_cost[1..].iter().filter(|t| *t != "嘴を").collect();
    assert_eq!(on[2..].iter().collect::<Vec<_>>(), rest[..on.len() - 2]);
    // Inside a longer reading it moves nothing.
    assert_eq!(
        list(&mut session, "はしをわたる", 8),
        list(&mut off, "はしをわたる", 8)
    );
    // Removed, it is gone.
    user.remove_entry("はし", "嘴");
    assert!(!list(&mut session, "はしを", 8).contains(&"嘴を".to_string()));
}

#[test]
fn rule_10_a_registered_word_far_behind_is_searched_for() {
    // A reading with more words in the system dictionary than the stage
    // looks at, all cheaper than a user's word.
    let mut source = source();
    for (n, surface) in [
        "土師", "波止", "把詞", "巴氏", "馬歯", "覇氏", "播師", "芭氏",
    ]
    .into_iter()
    .enumerate()
    {
        source.entries.push(RawEntry {
            reading: "はし".to_string(),
            surface: surface.to_string(),
            left_id: NOUN,
            right_id: NOUN,
            cost: 4000 + 100 * n as i16,
        });
    }
    let (bytes, _) = compile_with(source, &extras()).expect("the test dictionary compiles");
    let dict = Arc::new(Dictionary::from_bytes(bytes).expect("the test dictionary loads"));
    let user = UserData::new(Arc::clone(&dict));
    user.add_entry(entry("はし", "嘴", "名詞")).unwrap();
    let mut off = Session::with_user_data(Arc::clone(&user));
    off.set_rewriter(Rewriter::off());
    let by_cost = list(&mut off, "はしを", 30);
    assert!(
        position(&by_cost, "嘴を") >= crate::rewrite::LOOKAHEAD,
        "{by_cost:?}"
    );
    let mut session = with_user(&user);
    for n in [2, 5, 30] {
        let on = list(&mut session, "はしを", n);
        assert_eq!(on[0], by_cost[0]);
        assert_eq!(on[1], "嘴を", "{n}: {on:?}");
        assert_eq!(on.iter().filter(|t| *t == "嘴を").count(), 1);
    }
    // It can be committed, as any conversion of the reading.
    session.set_reading("はしを");
    assert!(session.commit("嘴を").recognized);
}

#[test]
fn a_chosen_kanji_is_remembered_for_its_reading_only() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    assert_eq!(list(&mut session, "かん", 1), ["感"]);
    let before = list(&mut session, "かんで", 1);
    session.set_reading("かん");
    let report = session.commit("乾");
    assert!(report.recognized && report.learned > 0, "{report:?}");
    session.clear();
    // Directly after the first candidate for that reading, with the
    // particle that ends a phrase too.
    assert_eq!(strs(&list(&mut session, "かん", 3)), ["感", "乾", "間"]);
    assert_eq!(strs(&list(&mut session, "かんで", 2)), ["感で", "乾で"]);
    // Not a word: the search never finds it by itself.
    assert_eq!(list(&mut session, "かんで", 1), before);
    let file = user.learning_file();
    assert!(file.contains("かん\t乾\t"), "{file}");
    assert!(!file.contains("\tw\n"), "a learned word: {file}");
    // Taken back with the commit.
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    session.set_reading("かん");
    assert!(session.commit("汗").learned > 0);
    assert!(session.undo_commit());
    assert_eq!(user.lesson_count(), 0);
    // A session that may not teach learns nothing from it.
    session.set_teaching(false);
    session.set_reading("かん");
    assert_eq!(
        session.commit("汗"),
        CommitReport {
            recognized: true,
            learned: 0
        }
    );
    assert_eq!(user.lesson_count(), 0);
    // A suppressed kanji is not offered, and cannot be committed.
    user.add_entry(entry("かん", "汗", "抑制単語")).unwrap();
    let mut session = with_user(&user);
    assert!(!list(&mut session, "かん", 40).contains(&"汗".to_string()));
    session.set_reading("かん");
    assert!(!session.commit("汗").recognized);
}

// ----- the list as a whole ---------------------------------------------------

#[test]
fn the_list_does_not_depend_on_how_many_are_asked_for() {
    let dict = dict();
    let mut session = session(&dict);
    for reading in READINGS.iter().chain(SPECIAL_READINGS) {
        let all = list(&mut session, reading, 40);
        for n in 1..=24 {
            let some = list(&mut session, reading, n);
            assert_eq!(some[..], all[..n.min(all.len())], "{reading}, n = {n}");
        }
    }
}

/// A list paged through: the whole list ([`Session::phrase_list`]) goes on
/// from the first page ([`Session::phrase_candidates`]) as asked for, with
/// each text once, for a phrase alone and for a phrase after others. Only
/// the reading in hiragana and in katakana, which a first page makes room
/// for, may stand elsewhere.
#[test]
fn a_whole_list_goes_on_from_its_first_page() {
    let dict = dict();
    let mut session = session(&dict);
    for reading in READINGS.iter().chain(SPECIAL_READINGS) {
        session.set_reading(reading);
        let mut asked: Vec<Vec<(usize, Option<String>)>> =
            vec![vec![(reading.chars().count(), None)]];
        let phrases = session.phrases(&[]).unwrap_or_default();
        if let Some((last, earlier)) = phrases.split_last() {
            let mut pins: Vec<(usize, Option<String>)> = earlier
                .iter()
                .map(|p| (p.reading.chars().count(), Some(p.text.clone())))
                .collect();
            pins.push((last.reading.chars().count(), None));
            asked.push(pins);
        }
        for pins in &asked {
            let fixed: Vec<FixedPhrase<'_>> = pins
                .iter()
                .map(|(chars, text)| FixedPhrase {
                    chars: *chars,
                    text: text.as_deref(),
                })
                .collect();
            let chars: usize = pins.iter().map(|(chars, _)| chars).sum();
            let phrase: String = reading
                .chars()
                .skip(chars - pins[pins.len() - 1].0)
                .collect();
            let katakana = crate::kana::to_katakana(&phrase);
            let ordinary = |list: &[String]| -> Vec<String> {
                list.iter()
                    .filter(|text| **text != phrase && **text != katakana)
                    .cloned()
                    .collect()
            };
            for n in [1, 3, 9, 64] {
                let page = session.phrase_candidates(&fixed, n);
                let whole = session.phrase_list(&fixed, n, 1024);
                let distinct: std::collections::HashSet<&String> = whole.iter().collect();
                assert_eq!(distinct.len(), whole.len(), "{reading} {pins:?}");
                let (page_ordinary, whole_ordinary) = (ordinary(&page), ordinary(&whole));
                assert!(
                    whole_ordinary.starts_with(&page_ordinary),
                    "{reading} {pins:?}, n = {n}: {page:?} / {whole:?}"
                );
                for text in &page {
                    assert!(whole.contains(text), "{reading}: {text}");
                }
                assert!(session.phrase_list(&fixed, n, 5).len() <= 5.max(n));
            }
        }
    }
}

/// Rule 10 in a whole list: a registered word that the first page's search
/// finds is second on that page and in the whole list; one that only the
/// whole list's longer search reaches keeps its place by cost, after the
/// first page, so that the whole list still goes on from the first page
/// and has it once.
#[test]
fn a_whole_list_moves_only_the_registered_words_its_first_page_has() {
    // Eighty words for the reading, all cheaper than a user's word.
    let mut source = source();
    for n in 0..80u32 {
        source.entries.push(RawEntry {
            reading: "はし".to_string(),
            surface: format!("端{}", char::from_u32(0x4e00 + n).expect("a kanji")),
            left_id: NOUN,
            right_id: NOUN,
            cost: 3000 + n as i16,
        });
    }
    let (bytes, _) = compile_with(source, &extras()).expect("the test dictionary compiles");
    let dict = Arc::new(Dictionary::from_bytes(bytes).expect("the test dictionary loads"));
    let user = UserData::new(Arc::clone(&dict));
    user.add_entry(entry("はし", "嘴", "名詞")).unwrap();
    let whole_reading = [fixed(3, None)];
    let mut off = Session::with_user_data(Arc::clone(&user));
    off.set_rewriter(Rewriter::off());
    off.set_reading("はしを");
    let by_cost = off.phrase_candidates(&whole_reading, 200);
    let far = position(&by_cost, "嘴を");
    assert!(far > 64, "{far}: {by_cost:?}");

    let mut session = with_user(&user);
    session.set_reading("はしを");
    let page = session.phrase_candidates(&whole_reading, 64);
    assert!(!page.contains(&"嘴を".to_string()), "{page:?}");
    let whole = session.phrase_list(&whole_reading, 64, 1024);
    let plain = ["はしを".to_string(), "ハシヲ".to_string()];
    let ordinary = |list: &[String]| -> Vec<String> {
        list.iter()
            .filter(|text| !plain.contains(text))
            .cloned()
            .collect()
    };
    assert!(
        ordinary(&whole).starts_with(&ordinary(&page)),
        "{page:?} / {whole:?}"
    );
    assert_eq!(whole.iter().filter(|text| *text == "嘴を").count(), 1);
    assert!(position(&whole, "嘴を") >= 64, "{whole:?}");

    // A first page whose search reaches it has it second, and so does the
    // whole list that goes on from that page.
    let big = session.phrase_candidates(&whole_reading, 200);
    assert_eq!(big[1], "嘴を", "{big:?}");
    let whole = session.phrase_list(&whole_reading, 200, 1024);
    assert_eq!(whole[1], "嘴を", "{whole:?}");
    assert!(ordinary(&whole).starts_with(&ordinary(&big)));
}

/// Every single kanji of a reading is in its whole list, though a page has
/// room for few of them.
#[test]
fn a_whole_list_has_every_kanji() {
    let dict = dict();
    let mut session = session(&dict);
    session.set_reading("かん");
    let fixed = [fixed(2, None)];
    let page = session.phrase_candidates(&fixed, 4);
    assert!(KANJI.iter().any(|kanji| !page.contains(&kanji.to_string())));
    let whole = session.phrase_list(&fixed, 4, 1024);
    for kanji in KANJI {
        assert!(whole.contains(&kanji.to_string()), "{kanji}: {whole:?}");
    }
    assert_eq!(strs(&whole[..2]), strs(&page[..2]));
}

/// The search behind a whole list is bounded by the length of the phrase:
/// a long phrase gets the ordinary candidates of its first page, and the
/// reading in hiragana and katakana after them.
#[test]
fn a_long_phrase_gets_no_longer_search() {
    let dict = dict();
    let mut session = session(&dict);
    let reading = "かんで".repeat(100);
    session.set_reading(&reading);
    let fixed = [fixed(300, None)];
    const {
        assert!(
            crate::convert::LIST_WORK_CHARS / 300 < 64,
            "the test needs a phrase longer than the work allows"
        );
    }
    let page = session.phrase_candidates(&fixed, 64);
    let whole = session.phrase_list(&fixed, 64, 1024);
    assert!(whole.len() <= 64 + 2, "{}", whole.len());
    let plain = ["かんで".repeat(100), "カンデ".repeat(100)];
    let ordinary: Vec<&String> = page.iter().filter(|t| !plain.contains(t)).collect();
    assert!(!ordinary.is_empty());
    assert_eq!(
        whole.iter().take(ordinary.len()).collect::<Vec<_>>(),
        ordinary
    );
}

#[test]
fn candidates_are_made_of_words_over_the_whole_reading() {
    let dict = dict();
    let mut session = session(&dict);
    for reading in SPECIAL_READINGS {
        session.set_reading(reading);
        for candidate in session.candidates(40) {
            let text: String = candidate
                .segments
                .iter()
                .map(|s| s.surface.as_str())
                .collect();
            let read: String = candidate
                .segments
                .iter()
                .map(|s| s.reading.as_str())
                .collect();
            assert_eq!(text, candidate.text, "{reading}");
            assert_eq!(read, *reading, "{}", candidate.text);
        }
    }
    // A special candidate is one word, and a known one.
    session.set_reading("きょうは");
    let candidates = session.candidates(12);
    let date = candidates
        .iter()
        .find(|c| c.text == "2026/12/10は")
        .expect("offered");
    let words: Vec<(&str, &str, bool)> = date
        .segments
        .iter()
        .map(|s| (s.reading.as_str(), s.surface.as_str(), s.known))
        .collect();
    assert_eq!(words, [("きょう", "2026/12/10", true), ("は", "は", true)]);
}

#[test]
fn without_a_clock_there_are_no_dates() {
    let dict = dict();
    // No session of the tests sets the default clock.
    let mut session = Session::new(Arc::clone(&dict));
    for reading in ["きょう", "いま", "ことし", "あした"] {
        assert_eq!(list(&mut session, reading, 600), plain(&dict, reading, 600));
    }
    // Everything else is offered.
    assert_eq!(list(&mut session, "やじるし", 2)[1], "→");
    assert_eq!(list(&mut session, "100えん", 2)[1], "１００円");
    assert_eq!(list(&mut session, "へいせい20ねん", 2)[1], "2008年");
    session.set_reading("きょう");
    assert!(!session.commit("2026/12/10").recognized);
}

#[test]
fn switched_off_the_stage_offers_nothing() {
    let dict = dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_rewriter(Rewriter::off());
    assert!(!session.rewriter().is_on());
    for (reading, special) in [("やじるし", "→"), ("100えん", "１００円"), ("1+1=", "2")]
    {
        let off = list(&mut session, reading, 600);
        assert!(!off.contains(&special.to_string()));
        session.set_reading(reading);
        assert!(!session.commit(special).recognized);
    }
}

// ----- commits and learning --------------------------------------------------

#[test]
fn every_offered_candidate_can_be_committed() {
    let dict = dict();
    let mut session = session(&dict);
    for reading in SPECIAL_READINGS {
        for text in list(&mut session, reading, 40) {
            session.set_reading(reading);
            assert!(session.commit(&text).recognized, "{reading} as {text}");
            session.clear();
        }
    }
    // Also one that was never listed: the frontend may have got it from an
    // earlier list.
    session.set_reading("きょうは");
    assert!(session.commit("令和8年12月10日は").recognized);
    // But not a special candidate of another reading or another day.
    for (reading, text) in [
        ("きょう", "2026/12/11"),
        ("きょう", "→"),
        ("やじるし", "🐱"),
        ("100えん", "２００円"),
        ("1+1=", "3"),
        ("100-0001", "東京都千代田区丸の内"),
        ("1000002", "東京都千代田区千代田"),
    ] {
        session.set_reading(reading);
        assert!(!session.commit(text).recognized, "{reading} as {text}");
    }
}

#[test]
fn committing_changes_no_later_search() {
    let dict = dict();
    let mut session = session(&dict);
    for reading in SPECIAL_READINGS {
        let before = list(&mut session, reading, 40);
        // The special words that the commit and the prefix search add to
        // the lattice are not seen by the search for the best conversion.
        session.set_reading(reading);
        for text in &before {
            let _ = session.candidates_with_prefix(text, 3);
        }
        assert_eq!(session.best().map(|c| c.text).as_ref(), before.first());
        let again: Vec<String> = session.candidates(40).into_iter().map(|c| c.text).collect();
        assert_eq!(again, before, "{reading}");
    }
}

/// A session that searched for a text of the stage has special words in its
/// lattice. They are not words to hand to another session
/// ([`Session::added_words`], which the engine host does with the neural
/// lane's lattice): there they would be ordinary words, open to every
/// search, and the first candidate would change. The other session makes
/// its own when it is asked for the text.
#[test]
fn special_words_are_not_handed_to_another_session() {
    let dict = dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_reading("ひゃくえん");
    assert_eq!(
        session.candidates_with_prefix("1", 1)[0].text,
        "100円",
        "the search for a digit finds the number the reading spells"
    );
    assert!(session.added_words().is_empty());
    assert_eq!(session.best().unwrap().text, "百円", "rule 1 still holds");
    // A word that was added is reported, with the special ones beside it.
    let noun = crate::Entry {
        left_id: NOUN,
        right_id: NOUN,
        cost: 20_000,
    };
    assert!(session.add_word(0, 3, "飛躍", noun));
    let added = session.added_words();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].surface, "飛躍");

    let mut other = Session::new(Arc::clone(&dict));
    other.set_reading("ひゃくえん");
    for word in session.added_words() {
        other.add_word(word.start, word.end, &word.surface, word.class);
    }
    assert_eq!(other.best().unwrap().text, "百円");
    assert_eq!(other.candidates_with_prefix("100", 1)[0].text, "100円");
}

#[test]
fn a_chosen_number_form_is_learned_as_a_word() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    assert_eq!(list(&mut session, "2026ねん", 1), ["2026年"]);
    let report = session.commit("２０２６年");
    assert!(report.recognized && report.learned > 0, "{report:?}");
    session.set_reading("2026ねん");
    session.commit("２０２６年");
    session.clear();
    // Chosen twice: it is the first candidate now, in any sentence.
    assert_eq!(list(&mut session, "2026ねん", 2), ["２０２６年", "2026年"]);
    assert_eq!(
        list(&mut session, "2026ねんにあう", 1),
        ["２０２６年に会う"]
    );
    // Another number is written as before.
    assert_eq!(list(&mut session, "2025ねん", 1), ["2025年"]);
    // The lesson is one learned word, about the digits.
    let file = user.learning_file();
    assert!(file.contains("2026\t２０２６\t"), "{file}");
    assert!(!file.contains('年'), "{file}");

    // Taking the commit back takes the lesson back.
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    session.set_reading("ひゃくえん");
    assert!(session.commit("100円").learned > 0);
    assert!(session.undo_commit());
    assert_eq!(user.lesson_count(), 0);
    assert_eq!(list(&mut session, "ひゃくえん", 1), ["百円"]);

    // A long number is somebody's telephone or account: not kept.
    session.set_reading("123456789");
    let report = session.commit("１２３４５６７８９");
    assert_eq!(
        report,
        CommitReport {
            recognized: true,
            learned: 0
        }
    );
    assert_eq!(user.lesson_count(), 0);
}

/// The learned form of a number is a number to what follows it. As a word
/// of no particular class, `百` before `えん` would be followed by a noun
/// (`百園`) where the digits it replaces are followed by the counter.
#[test]
fn a_learned_number_form_is_followed_as_digits_are() {
    let dict = dict();
    for (number, chosen) in [("100", "百"), ("100", "１００"), ("1200", "1,200")] {
        let reading = format!("{number}えん");
        let user = UserData::new(Arc::clone(&dict));
        let mut session = with_user(&user);
        assert_eq!(list(&mut session, &reading, 1), [format!("{number}円")]);
        // Chosen for the number alone, with nothing after it.
        session.set_reading(number);
        let report = session.commit(chosen);
        assert!(
            report.recognized && report.learned > 0,
            "{chosen}: {report:?}"
        );
        session.clear();
        assert_eq!(list(&mut session, number, 1), [chosen]);
        assert_eq!(list(&mut session, &reading, 1), [format!("{chosen}円")]);
        assert_eq!(
            list(&mut session, &format!("{reading}で"), 1),
            [format!("{chosen}円で")]
        );
    }
}

/// One dictionary file carries this stage's two tables and the index of
/// reverse lookup, each optional and each checked by `verify`.
#[test]
fn one_dictionary_has_the_special_tables_and_the_reverse_index() {
    let dict = dict();
    dict.verify().expect("verified");
    let sizes = dict.section_sizes();
    for name in ["special entries", "postal codes", "reverse index"] {
        let size = sizes.iter().find(|(section, _)| *section == name);
        assert!(
            matches!(size, Some((_, bytes)) if *bytes > 0),
            "{name}: {sizes:?}"
        );
    }
    // And each is read: an address for a code, a reading for a text.
    let mut session = session(&dict);
    assert!(list(&mut session, "100-0001", 10).contains(&"東京都千代田区千代田".to_string()));
    assert_eq!(
        session.reconvert("猫").map(|found| found.reading),
        Some("ねこ".to_string())
    );
}

/// Text that is converted again gets the stage's candidates like text that
/// is being typed, without the stage changing how the text is read back or
/// split, and a form chosen there is learned as it is when typed.
#[test]
fn a_reconverted_number_is_offered_its_forms_and_teaches_the_one_chosen() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    let found = session.reconvert("100円").expect("read back");
    assert_eq!(found.reading, "100えん");
    let phrases: Vec<&str> = found.phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(phrases, ["100円"]);
    let offered = session.phrase_candidates(&[fixed(5, None)], 10);
    assert_eq!(offered[0], "100円", "{offered:?}");
    assert!(position(&offered, "１００円") < position(&offered, "百円"));

    // Without the stage: read back and split the same, and no forms.
    let mut plain = Session::with_user_data(Arc::clone(&user));
    plain.set_rewriter(Rewriter::off());
    assert_eq!(plain.reconvert("100円"), Some(found));
    let unhelped = plain.phrase_candidates(&[fixed(5, None)], 10);
    assert_eq!(unhelped[0], "100円");
    assert!(!unhelped.iter().any(|text| text == "百円"), "{unhelped:?}");

    // Only the number changed, so the number is what is learned, as when
    // `百` is chosen for `100` typed alone.
    let report = session.commit_reconversion("百円", "100円");
    assert!(report.recognized && report.learned > 0, "{report:?}");
    session.clear();
    assert_eq!(list(&mut session, "100えん", 1), ["百円"]);
    assert_eq!(list(&mut session, "100", 1), ["百"]);
    let file = user.learning_file();
    assert!(file.contains("100\t百\t"), "{file}");
    assert!(!file.contains('円'), "{file}");

    // Taking it back takes the lesson back.
    let mut session = with_user(&user);
    session.reconvert("100円").expect("read back");
    session.commit_reconversion("１００円", "100円");
    assert!(session.undo_commit());
    assert!(!user.learning_file().contains('１'));
}

#[test]
fn a_chosen_symbol_is_remembered_for_its_reading_only() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    assert_eq!(
        strs(&list(&mut session, "やじるし", 4)),
        ["矢印", "→", "←", "↑"]
    );
    let report = session.commit("↑");
    assert!(report.recognized && report.learned > 0, "{report:?}");
    // It comes directly after the first candidate from now on.
    assert_eq!(
        strs(&list(&mut session, "やじるし", 4)),
        ["矢印", "↑", "→", "←"]
    );
    // The one chosen most comes first of them.
    for _ in 0..2 {
        session.set_reading("やじるし");
        session.commit("↓");
    }
    assert_eq!(
        strs(&list(&mut session, "やじるし", 4)),
        ["矢印", "↓", "↑", "→"]
    );
    // The same with the particle that ends the reading.
    assert_eq!(
        strs(&list(&mut session, "やじるしを", 4)),
        ["矢印を", "↓を", "↑を", "矢印ヲ"]
    );
    // It is no word: the search finds what it found before, and the word
    // the converter had there has not become dearer.
    assert_eq!(session.best().unwrap().text, "矢印を");
    let file = user.learning_file();
    assert!(!file.contains("矢印"), "{file}");
    assert!(file.contains("やじるし\t↓\t"), "{file}");

    // An emoji and a 顔文字 likewise.
    session.set_reading("ねこ");
    assert!(session.commit("🐱").learned > 0);
    assert_eq!(strs(&list(&mut session, "ねこ", 2)), ["猫", "🐱"]);
    assert_eq!(list(&mut session, "ねこがいる", 1), ["猫がいる"]);
    let all = list(&mut session, "ねこがいる", 600);
    assert!(!all.iter().any(|text| text.contains('🐱')), "{all:?}");

    // Taken back, it is forgotten.
    session.set_reading("ほし");
    session.commit("★");
    assert_eq!(strs(&list(&mut session, "ほし", 3)), ["星", "★", "☆"]);
    session.set_reading("ほし");
    session.commit("✱");
    assert!(session.undo_commit());
    assert_eq!(strs(&list(&mut session, "ほし", 3)), ["星", "★", "☆"]);
    // With learning off, nothing is remembered or used.
    user.set_learning(false);
    assert_eq!(strs(&list(&mut session, "ほし", 3)), ["星", "☆", "★"]);
}

#[test]
fn dates_calculations_and_addresses_teach_nothing() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    for (reading, text) in [
        ("きょう", "2026/12/10"),
        ("きょうは", "12月10日(木)は"),
        ("いま", "13:05"),
        ("1+2*3=", "7"),
        ("100-0001", "東京都千代田区千代田"),
        ("100-0001", "〒100-0001 東京都千代田区千代田"),
    ] {
        for _ in 0..3 {
            session.set_reading(reading);
            let report = session.commit(text);
            assert_eq!(
                report,
                CommitReport {
                    recognized: true,
                    learned: 0
                },
                "{reading} as {text}"
            );
        }
    }
    assert_eq!(user.lesson_count(), 0, "{}", user.learning_file());
    // Nor are they kept for suggestions.
    assert_eq!(user.history_count(), 0, "{}", user.history_file());
    // In particular nothing against the word the converter had there.
    assert_eq!(list(&mut session, "きょう", 3), plain(&dict, "きょう", 3));
}

#[test]
fn number_forms_and_symbols_are_kept_for_suggestions() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    for (reading, text) in [("100えん", "１００円"), ("やじるし", "→")] {
        session.set_reading(reading);
        assert!(session.commit(text).recognized, "{reading} as {text}");
    }
    let history = user.history_file();
    assert!(history.contains("100えん\t１００円\t"), "{history}");
    assert!(history.contains("やじるし\t→\t"), "{history}");
}

#[test]
fn long_numbers_are_not_kept_for_suggestions() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    // A telephone or account number, as typed and as a number form, alone
    // and in a sentence, in one run and in groups: neither the whole nor
    // any of its groups.
    for (reading, text) in [
        ("09000000000", "09000000000"),
        ("09000000000", "０９０００００００００"),
        ("やじるし09000000000", "→09000000000"),
        ("090ー0000ー0000", "090ー0000ー0000"),
        ("090ー0000ー0000", "０９０ー００００ー００００"),
        ("090-0000-0000", "090-0000-0000"),
        ("やじるし090ー0000ー0000", "→０９０ー００００ー００００"),
    ] {
        session.set_reading(reading);
        assert!(session.commit(text).recognized, "{reading} as {text}");
    }
    assert_eq!(user.suggest_history("0", None, 9, |_| true), []);
    let history = user.history_file();
    assert!(!history.contains("00"), "{history}");
    assert!(!history.contains("００"), "{history}");
    // What else the sentence has is kept.
    assert!(history.contains("やじるし\t→\t"), "{history}");
    assert_eq!(user.history_count(), 1, "{history}");

    // Shorter ones, and a date, are.
    for (reading, text) in [
        ("0000ー0000", "0000ー0000"),
        ("2026ー12ー25ー2026ー12ー31", "2026ー12ー25ー2026ー12ー31"),
    ] {
        session.set_reading(reading);
        assert!(session.commit(text).recognized, "{reading} as {text}");
        let history = user.history_file();
        assert!(
            history.contains(&format!("{reading}\t{text}\t")),
            "{history}"
        );
    }
}

/// A number in groups on its way back from the document: the phrases the
/// user changed around it are recorded, its groups are not.
#[test]
fn a_reconversion_keeps_no_part_of_a_long_number() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    session.set_reading("ねこ090ー0000ー0000");
    session.commit_reconversion("猫０９０ー００００ー００００", "ねこ090ー0000ー0000");
    let history = user.history_file();
    assert!(history.contains("ねこ\t猫\t"), "{history}");
    assert_eq!(user.history_count(), 1, "{history}");
}

#[test]
fn a_private_session_is_offered_the_same_and_teaches_nothing() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    session.set_private(true);
    assert_eq!(list(&mut session, "やじるし", 2)[1], "→");
    for (reading, text) in [("やじるし", "↑"), ("2026ねん", "２０２６年")] {
        session.set_reading(reading);
        let report = session.commit(text);
        assert!(report.recognized && report.learned == 0, "{report:?}");
    }
    assert_eq!(user.lesson_count(), 0);
}

// ----- phrases and prefixes --------------------------------------------------

#[test]
fn a_phrase_has_its_own_special_candidates() {
    let dict = dict();
    let mut session = session(&dict);
    session.set_reading("きょうはいいてんきです");
    let first = session.phrases(&[]).expect("converts");
    assert_eq!(first[0].reading, "きょうは");
    let ways = session.phrase_candidates(&[fixed(4, None)], 12);
    assert_eq!(ways[0], "今日は");
    assert!(ways.contains(&"2026/12/10は".to_string()), "{ways:?}");
    // The phrase can be fixed as one of them, and the whole committed.
    let phrases = session
        .phrases(&[fixed(4, Some("2026/12/10は"))])
        .expect("a conversion with the date");
    let text: String = phrases.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(text, "2026/12/10はいい天気です");
    assert!(session.commit(&text).recognized);

    // A number in a later phrase.
    session.set_reading("きょうは100えん");
    let ways = session.phrase_candidates(&[fixed(4, Some("今日は")), fixed(5, None)], 6);
    assert_eq!(strs(&ways[..3]), ["100円", "１００円", "百円"]);
    let phrases = session
        .phrases(&[fixed(4, Some("今日は")), fixed(5, Some("百円"))])
        .expect("a conversion with the form");
    assert_eq!(phrases[1].text, "百円");
    // The stage off: only what the search finds.
    session.set_rewriter(Rewriter::off());
    session.set_reading("きょうは100えん");
    let ways = session.phrase_candidates(&[fixed(4, Some("今日は")), fixed(5, None)], 6);
    assert!(!ways.contains(&"百円".to_string()), "{ways:?}");
}

#[test]
fn a_prefix_in_digits_finds_a_number_that_is_spelled_out() {
    let dict = dict();
    let mut session = session(&dict);
    session.set_reading("ひゃくえん");
    let texts = |candidates: Vec<super::Candidate>| -> Vec<String> {
        candidates.into_iter().map(|c| c.text).collect()
    };
    // What the neural lane does: it wants the conversion to start with
    // what it read, digit by digit.
    for prefix in ["1", "10", "100", "100円"] {
        let found = texts(session.candidates_with_prefix(prefix, 1));
        assert_eq!(found, ["100円"], "{prefix}");
    }
    assert_eq!(
        texts(session.candidates_with_prefix("１０", 1)),
        ["１００円"]
    );
    // Only digits are offered this way: a prefix cannot ask for a symbol or
    // for a form nobody writes by default.
    assert!(session.candidates_with_prefix("壱", 1).is_empty());
    session.set_reading("やじるし");
    assert!(session.candidates_with_prefix("→", 1).is_empty());
    // And the search for the best conversion is as before.
    session.set_reading("ひゃくえん");
    let _ = session.candidates_with_prefix("100", 1);
    assert_eq!(session.best().unwrap().text, "百円");
}

/// A session that may not teach (a sandboxed application's) still gets the
/// rewriting stage's candidates, and committing one of them teaches nothing:
/// not a number form, not a symbol, not a number changed by reconversion.
#[test]
fn a_session_that_may_not_teach_learns_no_special_candidate() {
    let dict = dict();
    let user = UserData::new(Arc::clone(&dict));
    let mut session = with_user(&user);
    session.set_teaching(false);
    let untaught = CommitReport {
        recognized: true,
        learned: 0,
    };

    let forms = list(&mut session, "2026ねん", 10);
    assert_eq!(forms[0], "2026年");
    assert!(forms.iter().any(|text| text == "２０２６年"), "{forms:?}");
    assert_eq!(session.commit("２０２６年"), untaught);

    assert_eq!(
        strs(&list(&mut session, "やじるし", 4)),
        ["矢印", "→", "←", "↑"]
    );
    assert_eq!(session.commit("↑"), untaught);
    session.set_reading("ねこ");
    assert_eq!(session.commit("🐱"), untaught);

    session.reconvert("100円").expect("read back");
    assert_eq!(session.commit_reconversion("百円", "100円"), untaught);

    assert_eq!(user.lesson_count(), 0);
    assert_eq!(list(&mut session, "2026ねん", 1), ["2026年"]);
    assert_eq!(
        strs(&list(&mut session, "やじるし", 4)),
        ["矢印", "→", "←", "↑"]
    );
    assert_eq!(list(&mut session, "100えん", 1), ["100円"]);
    assert_eq!(list(&mut session, "ねこ", 1), ["猫"]);
}

/// The added words stay within their limits when the reading changes.
#[test]
fn added_words_stay_bounded_when_readings_alternate() {
    let dict = dict();
    let mut session = session(&dict);
    let first = "1a".repeat(200);
    let second = format!("1b{}", "1a".repeat(199));
    for _ in 0..30 {
        for reading in [&first, &second] {
            session.set_reading(reading);
            let _ = session.candidates_with_prefix("1１", 1);
            let (words, _) = session.lattice.check_extras();
            // Two forms of the digit of each run, and nothing of the
            // reading before.
            assert_eq!(words, 2 * 200);
        }
    }
    // The fixed phrases' search adds special words the same way.
    for _ in 0..30 {
        for reading in [&first, &second] {
            session.set_reading(reading);
            let _ = session.phrases(&[FixedPhrase {
                chars: 1,
                text: Some("１"),
            }]);
            session.lattice.check_extras();
        }
    }
    // And conversion still works on what is left.
    session.set_reading("1");
    assert_eq!(session.candidates_with_prefix("1", 1)[0].text, "1");
}

// ----- a text on screen, cut into phrases -----------------------------------

/// The test dictionary with the words of a few sentences around a number,
/// where the dictionary's own choice is not what a model would write.
fn sentences() -> Arc<Dictionary> {
    let mut source = source();
    for (reading, surface, class, cost) in [
        ("きん", "金", NOUN, 2500),
        ("きん", "斤", COUNTER, 4500),
        ("にち", "日", COUNTER, 1500),
        ("ど", "度", COUNTER, 2500),
        ("いか", "以下", NOUN, 3000),
        ("じゅうど", "重度", NOUN, 3000),
        ("がつ", "月", COUNTER, 1000),
        ("こ", "個", COUNTER, 1500),
        ("さんびゃく", "三百", NUMBER, 1500),
        ("だい", "第", NOUN, 3000),
        ("かい", "回", COUNTER, 1500),
    ] {
        source.entries.push(RawEntry {
            reading: reading.to_string(),
            surface: surface.to_string(),
            left_id: class,
            right_id: class,
            cost,
        });
    }
    let (bytes, _) = compile_with(source, &extras()).expect("the test dictionary compiles");
    Arc::new(Dictionary::from_bytes(bytes).expect("the test dictionary loads"))
}

fn cut(session: &mut Session, text: &str) -> Vec<String> {
    let phrases = session
        .phrases_spelled(&[], text)
        .unwrap_or_else(|| panic!("{text} is not cut"));
    let reading: String = phrases.iter().map(|p| p.reading.as_str()).collect();
    assert_eq!(reading, session.reading(), "{text}");
    let texts: Vec<String> = phrases.into_iter().map(|p| p.text).collect();
    assert_eq!(texts.concat(), text);
    texts
}

/// A number on screen may be in any form: the model writes `100円` for
/// `ひゃくえん`, and a frontend shows typed digits full-width. No
/// dictionary lists those, and the text is cut into the same phrases.
#[test]
fn a_shown_text_keeps_its_numbers_in_whatever_form() {
    let dict = sentences();
    // Each on a session of its own: none has seen the number before.
    for (reading, text, phrases) in [
        ("1きんひゃくえん", "1斤100円", &["1斤", "100円"][..]),
        ("1きんひゃくえん", "１斤100円", &["１斤", "100円"]),
        ("1きんひゃくえん", "一斤百円", &["一斤", "百円"]),
        ("1きん100えん", "1斤100円", &["1斤", "100円"]),
        ("1きん100えん", "１斤１００円", &["１斤", "１００円"]),
        ("1きん100えん", "一金百円", &["一", "金", "百円"]),
        ("1にちさんびゃくえん", "1日300円", &["1日", "300円"]),
        ("1にち300えん", "１日３００円", &["１日", "３００円"]),
        ("1にち300えん", "一日三百円", &["一日", "三百円"]),
        ("じゅうどいか", "10度以下", &["10度", "以下"]),
        ("じゅうどいか", "１０度以下", &["１０度", "以下"]),
        (
            "2024ねん12がつ",
            "２０２４年１２月",
            &["２０２４年", "１２月"],
        ),
        ("さんにんで5こ", "3人で５個", &["3人で", "５個"]),
        ("だい1かい", "第１回", &["第", "１回"]),
    ] {
        let mut session = session(&dict);
        session.set_reading(reading);
        assert_eq!(cut(&mut session, text), phrases, "{reading} as {text}");
        // The search for the best conversion does not have the number: the
        // dictionary still says what it said.
        assert_eq!(
            session.best(),
            {
                let mut fresh = Session::new(Arc::clone(&dict));
                fresh.set_reading(reading);
                fresh.best()
            },
            "{reading}"
        );
    }
    // By itself the dictionary writes these readings otherwise.
    let mut session = session(&dict);
    for (reading, best) in [
        ("1きんひゃくえん", "1金百円"),
        ("1にちさんびゃくえん", "1日三百円"),
        ("じゅうどいか", "重度以下"),
    ] {
        session.set_reading(reading);
        assert_eq!(session.best().unwrap().text, best);
    }
}

/// The phrases of such a text are phrases like any: with the ones before it
/// as they are shown, a number has its list, and the other forms are in it.
#[test]
fn a_number_in_a_shown_text_has_its_candidates() {
    let dict = sentences();
    let mut session = session(&dict);
    session.set_reading("1きんひゃくえん");
    assert_eq!(cut(&mut session, "１斤100円"), ["１斤", "100円"]);
    let second = [fixed(3, Some("１斤")), fixed(5, None)];
    let list = session.phrase_candidates(&second, 12);
    for form in ["100円", "１００円", "百円"] {
        position(&list, form);
    }
    let first = session.phrase_candidates(&[fixed(3, None)], 12);
    for text in ["1斤", "1金"] {
        position(&first, text);
    }
    // With a form chosen, and with another length.
    let chosen = [fixed(3, Some("１斤")), fixed(5, Some("百円"))];
    let texts = |phrases: Vec<super::Phrase>| -> Vec<String> {
        phrases.into_iter().map(|p| p.text).collect()
    };
    assert_eq!(texts(session.phrases(&chosen).unwrap()), ["１斤", "百円"]);
    let shorter = [fixed(3, Some("１斤")), fixed(3, None)];
    assert_eq!(
        texts(session.phrases(&shorter).unwrap())[..2],
        ["１斤", "百"]
    );
}

/// A text on screen is never given up. A word no dictionary has is taken as
/// it is and the rest is cut around it.
#[test]
fn a_shown_text_is_kept_where_no_dictionary_spells_it() {
    let dict = sentences();
    let mut session = session(&dict);
    session.set_reading("わたしの1きんひゃくえん");
    let words = [
        fixed(3, Some("ワタシ")),
        fixed(1, Some("の")),
        fixed(1, Some("1")),
        fixed(2, Some("觔")),
        fixed(3, Some("100")),
        fixed(2, Some("円")),
    ];
    assert_eq!(session.phrases_spelled(&[], "ワタシの1觔100円"), None);
    let shown = session.phrases_shown(&[], &words).unwrap();
    let texts: Vec<&str> = shown.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["ワタシの", "1", "觔", "100円"]);
    let readings: Vec<&str> = shown.iter().map(|p| p.reading.as_str()).collect();
    assert_eq!(readings, ["わたしの", "1", "きん", "ひゃくえん"]);
    // The best conversion does not have the word, and the phrases after it
    // have their lists.
    assert!(!session.best().unwrap().text.contains('觔'));
    let last = [
        fixed(4, Some("ワタシの")),
        fixed(1, Some("1")),
        fixed(2, Some("觔")),
        fixed(5, None),
    ];
    position(&session.phrase_candidates(&last, 12), "百円");

    // With what the user decided as their phrases, where that is possible.
    let decided = [fixed(4, Some("ワタシの")), fixed(3, Some("1觔"))];
    let shown = session.phrases_shown(&decided, &words).unwrap();
    let texts: Vec<&str> = shown.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["ワタシの", "1觔", "100円"]);
    // Where it is not, the text is what counts.
    let other = [fixed(4, Some("私の"))];
    let shown = session.phrases_shown(&other, &words).unwrap();
    let text: String = shown.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(text, "ワタシの1觔100円");

    // A text that can be spelled comes out as phrases_spelled has it.
    let plain = [
        fixed(4, Some("私の")),
        fixed(3, Some("1斤")),
        fixed(5, Some("百円")),
    ];
    let spelled = session.phrases_spelled(&[], "私の1斤百円");
    assert!(spelled.is_some());
    assert_eq!(session.phrases_shown(&[], &plain), spelled);

    // What does not cover the reading, or has no text, is not its text.
    assert_eq!(session.phrases_shown(&[], &words[..5]), None);
    assert_eq!(session.phrases_shown(&[], &[fixed(12, None)]), None);
    // A reading too long to convert: the text as one phrase.
    let long = "あ".repeat(crate::MAX_READING_CHARS + 5);
    session.set_reading(&long);
    let shown = session
        .phrases_shown(&[], &[fixed(crate::MAX_READING_CHARS + 5, Some("亜"))])
        .unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].reading.as_str(), shown[0].text.as_str()),
        (&*long, "亜")
    );
}

/// A word taken from the screen as it was is not learned with the commit.
#[test]
fn a_word_taken_from_the_screen_teaches_nothing() {
    let user = UserData::new(sentences());
    let mut session = with_user(&user);
    session.set_reading("1きんひゃくえん");
    let words = [
        fixed(1, Some("1")),
        fixed(2, Some("觔")),
        fixed(5, Some("百円")),
    ];
    assert!(session.phrases_shown(&[], &words).is_some());
    let report = session.commit_chosen("1觔百円", Some("1斤百円"));
    assert!(report.recognized);
    assert_eq!(report.learned, 0);
    session.set_reading("きん");
    assert_eq!(session.phrases_spelled(&[], "觔"), None);
}

/// A frontend shows, and commits, typed digits full-width. That is not a
/// choice: what the commit teaches is worked out from the text as the
/// session writes it, and what is kept of it is what was committed.
#[test]
fn a_commit_in_another_width_teaches_as_the_text_it_is() {
    use super::Made;
    let user = UserData::new(sentences());
    let mut session = with_user(&user);
    // What was shown, committed: nothing.
    session.set_reading("1きん100えん");
    let shown = "1斤100円";
    let report = session.commit_written("１斤１００円", shown, Made::Shown(Some(shown)));
    assert_eq!(
        report,
        CommitReport {
            recognized: true,
            learned: 0,
        }
    );
    assert_eq!(session.left_context(), "１斤１００円");
    assert!(session.knows_left_class());
    session.set_left_context("１斤１００円");
    assert!(session.knows_left_class());
    // The history has it as it was committed, whole and phrase by phrase.
    let suggested: Vec<String> = session
        .suggest("1きん", None, &crate::SuggestOptions::default())
        .into_iter()
        .map(|s| s.text)
        .collect();
    assert!(
        suggested.contains(&"１斤１００円".to_string()),
        "{suggested:?}"
    );
    assert!(
        suggested.iter().all(|text| !text.contains('1')),
        "{suggested:?}"
    );
    assert!(session.undo_commit());

    // A word chosen beside a number: the word, not the width.
    session.clear();
    session.set_reading("1きん100えん");
    let before = user.lesson_count();
    session.commit_written("１斤１００円", "1斤100円", Made::Chosen(Some("1金100円")));
    assert!(user.lesson_count() > before);
    for (reading, digits) in [("1", "１"), ("100", "１００")] {
        session.set_reading(reading);
        assert_eq!(
            session.best().unwrap().text,
            reading,
            "{digits} was learned"
        );
    }
    session.set_reading("1きん100えん");
    assert_eq!(session.best().unwrap().text, "1斤100円");

    // Nor is a digit as it was typed learned as a word, beside a number the
    // search does not have (the special words have the typed one too).
    user.clear_learning();
    session.clear();
    session.set_reading("2きんひゃくえん");
    session.commit_written("２金100円", "2金100円", Made::Chosen(Some("2斤100円")));
    let learned = user
        .lessons(crate::user::listing::LessonKind::Words, "", 0, 50)
        .items;
    assert!(learned.iter().all(|word| word.reading != "2"));
    assert!(learned.iter().any(|word| word.reading == "ひゃく"));
}
