//! A tiny hand-written dictionary for tests of this crate and of the crates
//! built on it. The words, classes and costs are made up; nothing is taken
//! from a real dictionary. Not part of the crate's interface.

use std::sync::Arc;

use tsubame_core::dict::class;
use tsubame_core::{Dictionary, RawEntry, SourceData, compile};

const BOS: u16 = 0;
const NOUN: u16 = 1;
const PARTICLE: u16 = 2;
const ADJECTIVE: u16 = 3;
const NUMBER: u16 = 4;
const UNKNOWN: u16 = 5;
/// A place name and a family name (`tsubame_core::dict::class`).
const NAME: u16 = 6;
const FAMILY: u16 = 7;
/// A number written with a counter, as Mozc has some compounds.
const COUNT: u16 = 8;
/// A person's full name, and a given name.
const FULL: u16 = 9;
const GIVEN: u16 = 10;
const CLASSES: usize = 11;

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
    // A made-up word over あさが, so that the draft of あさがけ has no word
    // boundary before the voiced が.
    ("あさ", "朝", NOUN, 4000),
    ("あさが", "アサガ", NOUN, 3000),
    // One kanji for two lengths of a reading, as Mozc has 隣 for とな (a
    // verb's stem) and for となり.
    ("みなみ", "南", NOUN, 4000),
    ("とな", "隣", NOUN, 6000),
    ("となり", "隣", NOUN, 4000),
    ("どなり", "怒鳴り", NOUN, 5000),
    // Kanji said twice, written in kana or with the kanji twice.
    ("あか", "赤", NOUN, 4000),
    ("あかあか", "あかあか", NOUN, 3000),
    ("しろ", "白", NOUN, 4000),
    ("しろしろ", "白白", ADJECTIVE, 6000),
    ("おだ", "織田", NOUN, 3500),
    ("のぶなる", "信鳴", NOUN, 5000),
    ("のぶなが", "信長", NOUN, 3000),
    // A place name, and the common words that sound like it.
    ("ぽんとちょう", "先斗町", NAME, 3000),
    ("ぽんと", "ポンと", NOUN, 3500),
    ("ちょう", "町", NOUN, 3500),
    ("ちょう", "朝", NOUN, 3600),
    // A spelling the dictionary has as a name and as a common word.
    ("だん", "団", NOUN, 4000),
    ("だん", "団", NAME, 3800),
    ("だん", "段", NOUN, 4200),
    // A family name that is also a place, and one that is mostly a family
    // name; and a place that is also a number with a counter (`百万遍`
    // means a million times, too).
    ("かもがわ", "鴨川", NAME, 4000),
    ("かもがわ", "鴨川", FAMILY, 4500),
    ("かもがわ", "加茂川", NAME, 4600),
    ("ひが", "比嘉", FAMILY, 4000),
    ("ひが", "比嘉", NAME, 5000),
    ("ひが", "日が", NOUN, 4500),
    ("ひゃくまんべん", "百万遍", COUNT, 3300),
    ("ひゃくまんべん", "百万遍", NAME, 5400),
    ("じゅうろく", "十六", NAME, 3400),
    // People who do not exist. A full name in the class for them, and its
    // family name with another given name of the same reading.
    ("まめぬまなるたろう", "豆沼鳴太郎", FULL, 4000),
    ("まめぬま", "豆沼", FAMILY, 3500),
    ("なるたろう", "成太郎", GIVEN, 3500),
    // A full name in the class of family names, and what its beginning is
    // read as while it is typed.
    ("かさざきとばり", "傘崎とばり", FAMILY, 4500),
    ("かさざき", "笠咲", NOUN, 3500),
    // Not full names that are kept: a family name and a given name on their
    // own, one of four kana, and one that is a bird as well.
    ("ささくれだに", "笹暮谷", FAMILY, 4000),
    ("つむぎのすけ", "つむぎ乃介", GIVEN, 4000),
    ("くつのあ", "沓野亜", FULL, 4000),
    ("よながどり", "夜長鳥", FULL, 4000),
    ("よながどり", "夜長鳥", NOUN, 5000),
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
        description: format!(
            "source=test\npos.person={FULL}\npos.family-name={FAMILY}\npos.given-name={GIVEN}\n"
        ),
        // Only names and the counted number are told apart: every other
        // class is an ordinary word, as in a dictionary that records
        // nothing about its classes.
        class_flags: (0..CLASSES as u16)
            .map(|id| match id {
                NAME => class::PROPER,
                FAMILY | FULL | GIVEN => class::PROPER | class::PERSON,
                COUNT => class::NUMBER,
                _ => 0,
            })
            .collect(),
    };
    let (bytes, _) = compile(source).expect("the test dictionary compiles");
    Arc::new(Dictionary::from_bytes(bytes).expect("the test dictionary loads"))
}
