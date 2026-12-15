//! A tiny hand-written dictionary for tests of this crate and of the crates
//! built on it. The words, classes and costs are made up; nothing is taken
//! from a real dictionary. Not part of the crate's interface.

use std::sync::Arc;

use tsubame_core::{ClassParts, Dictionary, RawEntry, SourceData, compile};

const BOS: u16 = 0;
const NOUN: u16 = 1;
const PARTICLE: u16 = 2;
const ADJECTIVE: u16 = 3;
const NUMBER: u16 = 4;
const UNKNOWN: u16 = 5;
const CLASSES: usize = 6;

/// Cost of a word with left id `right` following a word with right id `left`.
fn connection(left: u16, right: u16) -> i16 {
    match (left, right) {
        (BOS, NOUN) => 300,
        (BOS, NUMBER) => 500,
        (NOUN, PARTICLE) => 200,
        (PARTICLE, NOUN | ADJECTIVE) => 300,
        (ADJECTIVE, NOUN) => 300,
        (NUMBER, NUMBER) => 200,
        (NUMBER, NOUN) => 300,
        (_, BOS) => 300,
        _ => 1000,
    }
}

const WORDS: &[(&str, &str, u16, i16)] = &[
    ("きょう", "今日", NOUN, 3000),
    ("きょう", "教", NOUN, 6000),
    ("きょうは", "教派", NOUN, 7500),
    ("は", "は", PARTICLE, 500),
    ("は", "歯", NOUN, 4500),
    ("いい", "いい", ADJECTIVE, 2500),
    ("いい", "良い", ADJECTIVE, 2600),
    ("てんき", "天気", NOUN, 3000),
    ("てんき", "転機", NOUN, 4500),
    ("いち", "一", NUMBER, 3000),
    ("いち", "1", NUMBER, 3500),
    ("よん", "四", NUMBER, 3000),
    ("よん", "4", NUMBER, 3500),
    ("じゅう", "十", NUMBER, 3000),
    ("ご", "五", NUMBER, 3000),
    ("ご", "5", NUMBER, 3500),
    ("ご", "語", NOUN, 4000),
    ("ねん", "年", NOUN, 3000),
    ("よ", "夜", NOUN, 4000),
    ("よいち", "夜市", NOUN, 3000),
    ("ぜいこみ", "税込み", NOUN, 3000),
    ("ぜいこみ", "税込", NOUN, 3200),
    ("かけ", "駆け", NOUN, 4000),
    ("かけ", "掛け", NOUN, 4200),
    ("が", "が", PARTICLE, 400),
    ("け", "毛", NOUN, 4500),
    ("がけ", "崖", NOUN, 4300),
    ("おだ", "織田", NOUN, 3500),
    ("のぶなり", "信成", NOUN, 5000),
    ("のぶなが", "信長", NOUN, 3000),
];

pub fn dictionary() -> Arc<Dictionary> {
    let mut matrix = Vec::with_capacity(CLASSES * CLASSES);
    for left in 0..CLASSES as u16 {
        for right in 0..CLASSES as u16 {
            matrix.push(connection(left, right));
        }
    }
    let source = SourceData {
        entries: WORDS
            .iter()
            .map(|&(reading, surface, class, cost)| RawEntry {
                reading: reading.to_string(),
                surface: surface.to_string(),
                left_id: class,
                right_id: class,
                cost,
            })
            .collect(),
        num_classes: CLASSES,
        connection: matrix,
        bos_id: BOS,
        eos_id: BOS,
        unknown_id: UNKNOWN,
        description: "source=test\n".to_string(),
        // Nothing here depends on what kind of word a class is.
        class_flags: Vec::new(),
        class_parts: ClassParts::default(),
    };
    let (bytes, _) = compile(source).expect("the test dictionary compiles");
    Arc::new(Dictionary::from_bytes(bytes).expect("the test dictionary loads"))
}
