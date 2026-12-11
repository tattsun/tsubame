//! Tests of reverse lookup and of reconversion in a session, on the
//! hand-written test dictionary.

use std::sync::Arc;

use super::{MAX_TEXT_CHARS, Source, reading_of};
use crate::convert::{FixedPhrase, Session};
use crate::dict::Dictionary;
use crate::dict::builder::compile;
use crate::testutil::{mini_dict, mini_source};
use crate::user::dictionary::UserEntry;
use crate::user::learning::LearningParams;
use crate::user::{Feature, UserData};

fn read(dict: &Dictionary, text: &str) -> String {
    reading_of(dict, None, text)
        .unwrap_or_else(|| panic!("{text} has a reading"))
        .reading
}

fn entry(reading: &str, word: &str, pos: &str) -> UserEntry {
    UserEntry::new(reading, word, pos).expect("a valid entry")
}

/// The lessons a user has, as (reading, surface) pairs.
fn learned(user: &UserData) -> Vec<(String, String)> {
    user.learning_file()
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            (fields[0].to_string(), fields[1].to_string())
        })
        .collect()
}

#[test]
fn every_entry_knows_its_reading() {
    let dict = mini_dict();
    let mut expected: Vec<(String, String)> = mini_source()
        .entries
        .iter()
        .map(|e| (e.reading.clone(), e.surface.clone()))
        .collect();
    let mut found: Vec<(String, String)> = (0..dict.num_entries())
        .map(|id| (dict.reading_of_entry(id), dict.surface(id).to_string()))
        .collect();
    expected.sort();
    expected.dedup();
    found.sort();
    found.dedup();
    assert_eq!(found, expected);
    assert_eq!(dict.reading_of_entry(dict.num_entries()), "");
}

#[test]
fn reads_a_sentence_with_the_converters_costs() {
    let dict = mini_dict();
    assert!(dict.has_reverse_index());
    assert_eq!(read(&dict, "今日は良い天気です"), "きょうはいいてんきです");
    assert_eq!(read(&dict, "東京都"), "とうきょうと");
    assert_eq!(read(&dict, "私の名前"), "わたしのなまえ");
    assert_eq!(read(&dict, "庭には鶏がいる"), "にわにはにわとりがいる");
    // Outside the Basic Multilingual Plane in the reading.
    assert_eq!(read(&dict, "駅"), "\u{1b001}き");
}

#[test]
fn kana_are_their_own_reading() {
    let dict = mini_dict();
    assert_eq!(read(&dict, "ラーメンを"), "らーめんを");
    // Not words of the dictionary: read character by character.
    assert_eq!(read(&dict, "ツバメ"), "つばめ");
    assert_eq!(read(&dict, "ヴァ"), "ゔぁ");
    let found = reading_of(&dict, None, "ツバメ").unwrap();
    assert!(found.words.iter().all(|w| w.source == Source::Kana));
}

#[test]
fn latin_and_unknown_characters_pass_through() {
    let dict = mini_dict();
    assert_eq!(read(&dict, "PCを"), "PCを");
    assert_eq!(read(&dict, "Windows11の"), "Windows11の");
    assert_eq!(read(&dict, "ＰＣの"), "ＰＣの");
    assert_eq!(read(&dict, "龘と"), "龘と");
    assert_eq!(read(&dict, "2024年"), "2024年");
    let found = reading_of(&dict, None, "龘").unwrap();
    assert_eq!(found.words[0].source, Source::Passed);
}

#[test]
fn half_width_katakana_read_as_full_width() {
    let dict = mini_dict();
    assert_eq!(read(&dict, "ﾗｰﾒﾝ"), "らーめん");
    assert_eq!(read(&dict, "ｶﾞｯﾂﾎﾟｰｽﾞ"), "がっつぽーず");
    assert_eq!(read(&dict, "ｳﾞ"), "ゔ");
    let found = reading_of(&dict, None, "ﾊﾟ").unwrap();
    assert_eq!(found.words.len(), 1);
    assert_eq!(found.words[0].source, Source::HalfWidth);
    assert_eq!(found.words[0].surface, "ﾊﾟ");
}

#[test]
fn refuses_what_is_not_one_line_of_text() {
    let dict = mini_dict();
    assert!(reading_of(&dict, None, "").is_none());
    assert!(reading_of(&dict, None, "今日\n天気").is_none());
    let long = "今".repeat(MAX_TEXT_CHARS + 1);
    assert!(reading_of(&dict, None, &long).is_none());
    let longest = "今".repeat(MAX_TEXT_CHARS);
    assert!(reading_of(&dict, None, &longest).is_some());
}

#[test]
fn words_cover_the_text() {
    let dict = mini_dict();
    for text in ["今日は良い天気です", "ﾗｰﾒﾝとPCと龘", "東京都の庭"] {
        let found = reading_of(&dict, None, text).unwrap();
        let surfaces: String = found.words.iter().map(|w| w.surface.as_str()).collect();
        let readings: String = found.words.iter().map(|w| w.reading.as_str()).collect();
        assert_eq!(surfaces, text);
        assert_eq!(readings, found.reading);
    }
}

#[test]
fn without_the_index_kanji_pass_through() {
    let (mut bytes, _) = compile(mini_source()).unwrap();
    // Rename the section in the table: readers ignore tags they do not know.
    let at = bytes
        .windows(4)
        .position(|w| w == b"RVRS")
        .expect("the section is there");
    bytes[at..at + 4].copy_from_slice(b"XXXX");
    let dict = Dictionary::from_bytes(bytes).unwrap();
    assert!(!dict.has_reverse_index());
    assert_eq!(read(&dict, "今日はラーメン"), "今日はらーめん");
}

#[test]
fn verify_rejects_a_damaged_index() {
    let (bytes, _) = compile(mini_source()).unwrap();
    // The section table comes before every section: the first `RVRS` in the
    // file is its entry there (tag, reserved, offset, length).
    let entry = bytes.windows(4).position(|w| w == b"RVRS").unwrap();
    let offset = u64::from_le_bytes(bytes[entry + 8..entry + 16].try_into().unwrap()) as usize;
    // Two entries swapped: out of order.
    let mut swapped = bytes.clone();
    let (a, b) = swapped[offset..offset + 8].split_at_mut(4);
    a.swap_with_slice(b);
    let damaged = Dictionary::from_bytes(swapped).unwrap();
    assert!(damaged.verify().is_err());
    // An id past the last entry.
    let mut wild = bytes;
    wild[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let damaged = Dictionary::from_bytes(wild).unwrap();
    assert!(damaged.verify().is_err());
}

#[test]
fn the_user_dictionary_and_suppressed_words_count() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    user.add_entry(entry("つばめ", "燕", "名詞")).unwrap();
    let found = reading_of(&dict, Some(&user), "燕が").unwrap();
    assert_eq!(found.reading, "つばめが");
    assert_eq!(found.words[0].source, Source::User);

    // 今日 is きょう, until the user takes that word away and gives it
    // another reading.
    user.add_entry(entry("こんにち", "今日", "名詞")).unwrap();
    assert_eq!(read_with(&dict, &user, "今日は"), "きょうは");
    user.add_entry(entry("きょう", "今日", "抑制単語")).unwrap();
    assert_eq!(read_with(&dict, &user, "今日は"), "こんにちは");
}

fn read_with(dict: &Dictionary, user: &UserData, text: &str) -> String {
    reading_of(dict, Some(user), text).unwrap().reading
}

#[test]
fn what_was_learned_counts_and_learning_off_does_not() {
    let dict = mini_dict();
    let user = UserData::new(Arc::clone(&dict));
    user.add_entry(entry("こんにち", "今日", "名詞")).unwrap();
    assert_eq!(read_with(&dict, &user, "今日"), "きょう");
    // A lesson that makes きょう → 今日 much dearer.
    let rejected = Feature {
        reading: "きょう".to_string(),
        surface: "今日".to_string(),
        sign: -1,
        before: None,
    };
    assert!(!user.teach(&[rejected], 20000).is_empty());
    assert_eq!(read_with(&dict, &user, "今日"), "こんにち");
    user.set_learning(false);
    assert_eq!(read_with(&dict, &user, "今日"), "きょう");
}

// ----- reconversion in a session -----------------------------------------

fn texts(phrases: &[crate::Phrase]) -> Vec<String> {
    phrases.iter().map(|p| p.text.clone()).collect()
}

#[test]
fn reconversion_shows_the_text_in_phrases() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_left_context("前の文");
    let found = session.reconvert("京は良い天気です").unwrap();
    assert_eq!(found.reading, "きょうはいいてんきです");
    assert_eq!(session.reading(), "きょうはいいてんきです");
    // What is before the text is the caller's to say.
    assert_eq!(session.left_context(), "前の文");
    assert_eq!(texts(&found.phrases), ["京は", "良い", "天気です"]);
    let readings: Vec<&str> = found.phrases.iter().map(|p| p.reading.as_str()).collect();
    assert_eq!(readings, ["きょうは", "いい", "てんきです"]);

    // From here it is a conversion like any other: the first phrase's
    // candidates, and the rest under the original spelling.
    let first = session.phrase_candidates(
        &[FixedPhrase {
            chars: 3,
            text: None,
        }],
        9,
    );
    assert!(first.contains(&"今日".to_string()) && first.contains(&"京".to_string()));
    let pinned = [
        FixedPhrase {
            chars: 4,
            text: Some("京は"),
        },
        FixedPhrase {
            chars: 2,
            text: Some("良い"),
        },
        FixedPhrase {
            chars: 5,
            text: None,
        },
    ];
    let last = session.phrase_candidates(&pinned, 9);
    assert!(last.contains(&"天気です".to_string()));
    assert!(last.contains(&"転機です".to_string()));
}

#[test]
fn reconversion_of_half_width_katakana_keeps_them_writable() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    let found = session.reconvert("ﾗｰﾒﾝを").unwrap();
    assert_eq!(found.reading, "らーめんを");
    assert_eq!(texts(&found.phrases), ["ﾗｰﾒﾝを"]);
    let candidates = session.phrase_candidates(
        &[FixedPhrase {
            chars: 4,
            text: None,
        }],
        9,
    );
    assert!(candidates.contains(&"ラーメン".to_string()));
    assert!(candidates.contains(&"ﾗｰﾒﾝ".to_string()));
}

#[test]
fn reconversion_refuses_what_it_cannot_read() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_reading("きょう");
    assert!(session.reconvert("").is_none());
    assert!(session.reconvert("一行\n二行").is_none());
    assert_eq!(session.reading(), "きょう");
}

/// The characters `reconvert_in` takes from `text` at `start..end`.
fn taken(session: &mut Session, text: &str, start: usize, end: usize) -> Option<String> {
    let (range, found) = session.reconvert_in(text, start, end)?;
    let part: String = text.chars().skip(range.start).take(range.len()).collect();
    assert_eq!(texts(&found.phrases).concat(), part);
    assert_eq!(
        session.left_context(),
        text.chars().take(range.start).collect::<String>()
    );
    Some(part)
}

#[test]
fn a_selection_is_reconverted_as_it_is() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    let text = "京は良い天気です";
    assert_eq!(taken(&mut session, text, 2, 6).unwrap(), "良い天気");
    assert_eq!(session.reading(), "いいてんき");
    assert_eq!(session.left_context(), "京は");
    assert_eq!(taken(&mut session, text, 0, 8).unwrap(), text);
    // Outside the text.
    assert!(session.reconvert_in(text, 3, 9).is_none());
    assert!(session.reconvert_in(text, 4, 3).is_none());
    assert_eq!(session.reading(), "きょうはいいてんきです");
}

#[test]
fn at_a_caret_the_phrase_there_is_reconverted() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    let text = "京は良い天気です";
    // 京は|良い|天気です: inside a phrase, that phrase.
    assert_eq!(taken(&mut session, text, 5, 5).unwrap(), "天気です");
    assert_eq!(taken(&mut session, text, 1, 1).unwrap(), "京は");
    // Between two, the one before; at the start, the first.
    assert_eq!(taken(&mut session, text, 4, 4).unwrap(), "良い");
    assert_eq!(taken(&mut session, text, 8, 8).unwrap(), "天気です");
    assert_eq!(taken(&mut session, text, 0, 0).unwrap(), "京は");
    // The rest of the line does not have to be readable as a whole: only
    // what is near the caret is read.
    let long = format!("{}{text}", "あ".repeat(300));
    assert_eq!(taken(&mut session, &long, 305, 305).unwrap(), "天気です");
}

#[test]
fn a_caret_after_punctuation_takes_the_phrase_after_it() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    let text = "京は。。天気";
    let found = session.reconvert(text).unwrap();
    assert_eq!(texts(&found.phrases), ["京は", "。。", "天気"]);
    assert_eq!(taken(&mut session, text, 4, 4).unwrap(), "天気");
    assert_eq!(taken(&mut session, text, 2, 2).unwrap(), "京は");
    let text = "「天気」です";
    let found = session.reconvert(text).unwrap();
    assert_eq!(texts(&found.phrases), ["「", "天気", "」", "です"]);
    assert_eq!(taken(&mut session, text, 1, 1).unwrap(), "天気");
    assert_eq!(taken(&mut session, text, 3, 3).unwrap(), "天気");
}

#[test]
fn a_caret_with_nothing_readable_around_it_reconverts_nothing() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_left_context("前");
    session.set_reading("きょう");
    assert!(session.reconvert_in("", 0, 0).is_none());
    assert_eq!(session.reading(), "きょう");
    assert_eq!(session.left_context(), "前");
}

fn learner(dict: &Arc<Dictionary>) -> Arc<UserData> {
    UserData::with_params(
        Arc::clone(dict),
        LearningParams {
            half_life: 0,
            ..LearningParams::default()
        },
    )
}

#[test]
fn an_unchanged_reconversion_teaches_nothing() {
    let dict = mini_dict();
    let user = learner(&dict);
    let mut session = Session::with_user_data(Arc::clone(&user));
    // 京 is not what the converter puts first for きょう.
    session.reconvert("京は良い天気です").unwrap();
    let report = session.commit_reconversion("京は良い天気です", "京は良い天気です");
    assert!(report.recognized);
    assert_eq!(report.learned, 0);
    assert!(learned(&user).is_empty());
    // An ordinary commit of the same text would have taught 京.
    session.set_reading("きょうはいいてんきです");
    let report = session.commit("京は良い天気です");
    assert!(report.learned > 0);
}

#[test]
fn a_changed_reconversion_teaches_only_the_change() {
    let dict = mini_dict();
    let user = learner(&dict);
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.reconvert("京は良い天気です").unwrap();
    // The user changes 天気 to 転機 and leaves 京 as it was.
    let report = session.commit_reconversion("京は良い転機です", "京は良い天気です");
    assert!(report.recognized);
    assert!(report.learned > 0);
    let lessons = learned(&user);
    assert!(lessons.iter().any(|(r, s)| r == "てんき" && s == "転機"));
    assert!(
        lessons.iter().all(|(r, _)| r != "きょう"),
        "nothing about the phrase the user left alone"
    );
    // Typing it now gives the change.
    session.set_reading("てんき");
    assert_eq!(session.best().unwrap().text, "転機");
    session.clear();

    // And taking the commit back unlearns it.
    session.reconvert("京は良い天気です").unwrap();
    session.commit_reconversion("京は良い転機です", "京は良い天気です");
    assert!(session.undo_commit());
    session.set_reading("てんき");
    let after_undo = session.best().unwrap().text;
    assert_eq!(after_undo, "転機", "the first lesson is still there");
}

#[test]
fn a_reconversion_in_secure_input_teaches_nothing() {
    let dict = mini_dict();
    let user = learner(&dict);
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_private(true);
    session.reconvert("京は良い天気です").unwrap();
    let report = session.commit_reconversion("京は良い転機です", "京は良い天気です");
    assert_eq!(report.learned, 0);
    assert!(learned(&user).is_empty());
    assert_eq!(session.left_context(), "");
    assert!(!session.undo_commit());
}

#[test]
fn a_reconversion_in_a_session_that_may_not_teach_teaches_nothing() {
    let dict = mini_dict();
    let user = learner(&dict);
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.set_teaching(false);
    session.reconvert("京は良い天気です").unwrap();
    // The change that teaches in an ordinary session (above).
    let report = session.commit_reconversion("京は良い転機です", "京は良い天気です");
    assert!(report.recognized);
    assert_eq!(report.learned, 0);
    assert!(learned(&user).is_empty());
    // It keeps its place in the text, and has nothing to take back.
    assert!(session.left_context().ends_with("京は良い転機です"));
    assert!(session.undo_commit());
    assert!(learned(&user).is_empty());
    session.set_reading("てんき");
    assert_eq!(session.best().unwrap().text, "天気");
}

#[test]
fn undoing_a_reconversion_takes_back_exactly_its_lessons() {
    let dict = mini_dict();
    let user = learner(&dict);
    let mut session = Session::with_user_data(Arc::clone(&user));
    session.reconvert("今日は良い天気です").unwrap();
    session.commit_reconversion("今日は良い転機です", "今日は良い天気です");
    assert!(!learned(&user).is_empty());
    assert!(session.undo_commit());
    let weights: Vec<i32> = user
        .learning_file()
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split('\t').nth(2).unwrap().parse().unwrap())
        .collect();
    assert!(weights.iter().all(|&w| w == 0), "{weights:?}");
}
