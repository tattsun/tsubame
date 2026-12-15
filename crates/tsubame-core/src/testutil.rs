//! A tiny hand-written dictionary for unit tests.
//!
//! The words, classes and costs are made up for testing; they are not taken
//! from any real dictionary.

use std::sync::Arc;

use crate::dict::Dictionary;
use crate::dict::builder::compile;
use crate::dict::source::{RawEntry, SourceData};

pub(crate) const BOS: u16 = 0;
pub(crate) const NOUN: u16 = 1;
pub(crate) const PARTICLE: u16 = 2;
pub(crate) const VERB: u16 = 3;
pub(crate) const ADJECTIVE: u16 = 4;
pub(crate) const AUXILIARY: u16 = 5;
pub(crate) const UNKNOWN: u16 = 6;
/// A word whose left and right ids differ.
pub(crate) const COMPOUND_LEFT: u16 = 7;
pub(crate) const NUM_CLASSES: usize = 8;

/// Connection cost from a word with right id `left` to a word with left id
/// `right`. Deliberately asymmetric.
pub(crate) fn connection(left: u16, right: u16) -> i16 {
    match (left, right) {
        (BOS, NOUN) => 500,
        (BOS, PARTICLE) => 3000,
        (BOS, VERB) => 1500,
        (BOS, ADJECTIVE) => 1000,
        (BOS, AUXILIARY) => 3500,
        (BOS, UNKNOWN) => 2000,
        (BOS, BOS) => 4000,
        (BOS, COMPOUND_LEFT) => 300,
        (NOUN, PARTICLE) => 200,
        (NOUN, NOUN) => 1500,
        (NOUN, VERB) => 1800,
        (NOUN, ADJECTIVE) => 1500,
        (NOUN, AUXILIARY) => 600,
        (NOUN, BOS) => 800,
        (PARTICLE, NOUN) => 300,
        (PARTICLE, VERB) => 400,
        (PARTICLE, ADJECTIVE) => 400,
        (PARTICLE, PARTICLE) => 2500,
        (PARTICLE, AUXILIARY) => 3000,
        (PARTICLE, BOS) => 2000,
        (VERB, BOS) => 300,
        (VERB, NOUN) => 900,
        (VERB, PARTICLE) => 800,
        (VERB, AUXILIARY) => 1200,
        (ADJECTIVE, NOUN) => 300,
        (ADJECTIVE, BOS) => 500,
        (ADJECTIVE, AUXILIARY) => 400,
        (ADJECTIVE, PARTICLE) => 1200,
        (AUXILIARY, BOS) => 200,
        (AUXILIARY, PARTICLE) => 300,
        (AUXILIARY, NOUN) => 1500,
        (UNKNOWN, PARTICLE) => 700,
        (UNKNOWN, BOS) => 1300,
        (UNKNOWN, UNKNOWN) => 1000,
        (_, COMPOUND_LEFT) => 2600,
        _ => 2000,
    }
}

const WORDS: &[(&str, &str, u16, u16, i16)] = &[
    ("きょう", "今日", NOUN, NOUN, 3000),
    ("きょう", "京", NOUN, NOUN, 5000),
    ("きょう", "強", NOUN, NOUN, 6000),
    ("きょう", "教", NOUN, NOUN, 6500),
    ("きょうは", "教派", NOUN, NOUN, 7000),
    ("きょうと", "京都", NOUN, NOUN, 3000),
    ("は", "は", PARTICLE, PARTICLE, 500),
    ("は", "歯", NOUN, NOUN, 4500),
    ("は", "葉", NOUN, NOUN, 4600),
    ("いい", "いい", ADJECTIVE, ADJECTIVE, 2500),
    ("いい", "良い", ADJECTIVE, ADJECTIVE, 2600),
    ("てんき", "天気", NOUN, NOUN, 3000),
    ("てんき", "転機", NOUN, NOUN, 4500),
    ("てんき", "転記", NOUN, NOUN, 5200),
    ("いいてんき", "いい天気", COMPOUND_LEFT, NOUN, 4000),
    ("です", "です", AUXILIARY, AUXILIARY, 300),
    ("ね", "ね", PARTICLE, PARTICLE, 1000),
    ("ね", "根", NOUN, NOUN, 4800),
    ("わたし", "私", NOUN, NOUN, 2500),
    ("わたし", "渡し", NOUN, NOUN, 5000),
    ("の", "の", PARTICLE, PARTICLE, 300),
    ("の", "野", NOUN, NOUN, 5200),
    ("なまえ", "名前", NOUN, NOUN, 3000),
    ("はし", "橋", NOUN, NOUN, 4000),
    ("はし", "箸", NOUN, NOUN, 4300),
    ("はし", "端", NOUN, NOUN, 4500),
    ("はしる", "走る", VERB, VERB, 3500),
    ("を", "を", PARTICLE, PARTICLE, 300),
    ("わたる", "渡る", VERB, VERB, 3600),
    ("に", "に", PARTICLE, PARTICLE, 400),
    ("に", "二", NOUN, NOUN, 4000),
    ("にわ", "庭", NOUN, NOUN, 3500),
    ("にわ", "二羽", NOUN, NOUN, 5000),
    ("わ", "わ", PARTICLE, PARTICLE, 1500),
    ("わ", "羽", NOUN, NOUN, 5000),
    ("わ", "輪", NOUN, NOUN, 4800),
    ("にわとり", "鶏", NOUN, NOUN, 3800),
    ("とり", "鳥", NOUN, NOUN, 3600),
    ("とり", "取り", VERB, VERB, 4000),
    ("が", "が", PARTICLE, PARTICLE, 300),
    ("いる", "いる", VERB, VERB, 2500),
    ("いる", "居る", VERB, VERB, 3000),
    ("いる", "要る", VERB, VERB, 3300),
    ("とうきょう", "東京", NOUN, NOUN, 2800),
    ("とうきょうと", "東京都", NOUN, NOUN, 3200),
    ("とう", "塔", NOUN, NOUN, 4500),
    ("とう", "十", NOUN, NOUN, 4500),
    ("と", "と", PARTICLE, PARTICLE, 400),
    ("と", "都", NOUN, NOUN, 4900),
    ("う", "鵜", NOUN, NOUN, 6000),
    ("い", "胃", NOUN, NOUN, 5000),
    ("い", "い", NOUN, NOUN, 7000),
    ("らーめん", "ラーメン", NOUN, NOUN, 3300),
    ("、", "、", PARTICLE, PARTICLE, 100),
    // A reading outside the Basic Multilingual Plane (hentaigana).
    ("\u{1b001}", "え", NOUN, NOUN, 5000),
    ("\u{1b001}き", "駅", NOUN, NOUN, 3000),
];

pub(crate) fn mini_source() -> SourceData {
    let mut matrix = Vec::with_capacity(NUM_CLASSES * NUM_CLASSES);
    for left in 0..NUM_CLASSES as u16 {
        for right in 0..NUM_CLASSES as u16 {
            matrix.push(connection(left, right));
        }
    }
    SourceData {
        entries: WORDS
            .iter()
            .map(|&(reading, surface, left_id, right_id, cost)| RawEntry {
                reading: reading.to_string(),
                surface: surface.to_string(),
                left_id,
                right_id,
                cost,
            })
            .collect(),
        num_classes: NUM_CLASSES,
        connection: matrix,
        bos_id: BOS,
        eos_id: BOS,
        unknown_id: UNKNOWN,
        description: format!(
            "source=test\nclasses=test-classes\npos.noun={NOUN}\npos.verb-godan={VERB}\n"
        ),
        class_flags: {
            let mut flags = vec![0u8; NUM_CLASSES];
            let function = crate::dict::class::DEPENDENT | crate::dict::class::FUNCTION;
            flags[usize::from(PARTICLE)] = function;
            flags[usize::from(AUXILIARY)] = function;
            flags
        },
        // No parts of speech, and so no writing habits: the tests of
        // learning here are about lessons alone (`user::habits` has its own
        // dictionary).
        class_parts: crate::dict::source::ClassParts::default(),
    }
}

pub(crate) fn mini_dict() -> Arc<Dictionary> {
    let (bytes, _) = compile(mini_source()).expect("the test dictionary compiles");
    let dict = Dictionary::from_bytes(bytes).expect("the test dictionary loads");
    dict.verify().expect("the test dictionary verifies");
    Arc::new(dict)
}
