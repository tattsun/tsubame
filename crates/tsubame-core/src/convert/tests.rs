//! Converter tests. Search results are checked against a brute-force
//! enumeration of every path through the lattice, which shares no code with
//! the real search.

use std::collections::HashMap;
use std::sync::Arc;

use super::lattice::{UNKNOWN_IDENTITY_COST, UNKNOWN_KATAKANA_COST};
use super::{Candidate, Request, Session, convert};
use crate::dict::Dictionary;
use crate::kana::char_to_katakana;
use crate::testutil::mini_dict;

/// What a user's data adds to the dictionary, spelled out for the
/// brute-force enumeration.
#[derive(Default)]
pub(super) struct Model {
    /// Words of their own: (reading, surface, class, cost).
    pub words: Vec<(String, String, u16, i32)>,
    /// Cost changes of dictionary entries, by (reading, surface).
    pub adjust: HashMap<(String, String), i32>,
    /// Dictionary entries that are hidden, by (reading, surface).
    pub suppressed: std::collections::HashSet<(String, String)>,
    /// The class the sentence starts after, if not the beginning of one.
    pub start: Option<u16>,
}

/// Every way to write `reading`, as (cost, text), by exhaustive recursion.
fn all_paths(dict: &Dictionary, reading: &str) -> Vec<(i32, String)> {
    all_paths_with(dict, &Model::default(), reading)
}

pub(super) fn all_paths_with(
    dict: &Dictionary,
    model: &Model,
    reading: &str,
) -> Vec<(i32, String)> {
    #[allow(clippy::too_many_arguments)]
    fn go(
        dict: &Dictionary,
        model: &Model,
        chars: &[char],
        pos: usize,
        previous_right_id: u16,
        cost: i32,
        text: &mut String,
        out: &mut Vec<(i32, String)>,
    ) {
        if pos == chars.len() {
            let total = cost + dict.connection_cost(previous_right_id, dict.eos_left_id());
            out.push((total, text.clone()));
            return;
        }
        let saved = text.len();
        for end in pos + 1..=chars.len() {
            let sub: String = chars[pos..end].iter().collect();
            for id in dict.lookup(&sub) {
                let entry = dict.entry(id);
                let key = (sub.clone(), dict.surface(id).to_string());
                if model.suppressed.contains(&key) {
                    continue;
                }
                let step = dict.connection_cost(previous_right_id, entry.left_id)
                    + i32::from(entry.cost)
                    + model.adjust.get(&key).copied().unwrap_or(0);
                text.push_str(dict.surface(id));
                go(
                    dict,
                    model,
                    chars,
                    end,
                    entry.right_id,
                    cost + step,
                    text,
                    out,
                );
                text.truncate(saved);
            }
            for (word_reading, surface, class, word_cost) in &model.words {
                if *word_reading != sub {
                    continue;
                }
                let step = dict.connection_cost(previous_right_id, *class) + word_cost;
                text.push_str(surface);
                go(dict, model, chars, end, *class, cost + step, text, out);
                text.truncate(saved);
            }
        }
        let unknown = dict.unknown_id();
        let connect = dict.connection_cost(previous_right_id, unknown);
        let ch = chars[pos];
        let mut fallbacks = vec![(ch, UNKNOWN_IDENTITY_COST)];
        if char_to_katakana(ch) != ch {
            fallbacks.push((char_to_katakana(ch), UNKNOWN_KATAKANA_COST));
        }
        for (surface, word_cost) in fallbacks {
            text.push(surface);
            go(
                dict,
                model,
                chars,
                pos + 1,
                unknown,
                cost + connect + word_cost,
                text,
                out,
            );
            text.truncate(saved);
        }
    }
    let chars: Vec<char> = reading.chars().collect();
    let mut out = Vec::new();
    if !chars.is_empty() {
        go(
            dict,
            model,
            &chars,
            0,
            model.start.unwrap_or(dict.bos_right_id()),
            0,
            &mut String::new(),
            &mut out,
        );
    }
    out
}

/// The cheapest cost of each distinct text under `model`, best first.
pub(super) fn reference_with(
    dict: &Dictionary,
    model: &Model,
    reading: &str,
) -> Vec<(i32, String)> {
    let mut best: HashMap<String, i32> = HashMap::new();
    for (cost, text) in all_paths_with(dict, model, reading) {
        let slot = best.entry(text).or_insert(cost);
        *slot = (*slot).min(cost);
    }
    let mut list: Vec<(i32, String)> = best.into_iter().map(|(text, cost)| (cost, text)).collect();
    list.sort();
    list
}

/// The cheapest cost of each distinct text, best first.
fn reference(dict: &Dictionary, reading: &str, prefix: &str) -> Vec<(i32, String)> {
    let mut best: HashMap<String, i32> = HashMap::new();
    for (cost, text) in all_paths(dict, reading) {
        if !text.starts_with(prefix) {
            continue;
        }
        let slot = best.entry(text).or_insert(cost);
        *slot = (*slot).min(cost);
    }
    let mut list: Vec<(i32, String)> = best.into_iter().map(|(text, cost)| (cost, text)).collect();
    list.sort();
    list
}

/// Checks `candidates` against the brute-force reference: same costs in the
/// same order, and each text really has the cost it claims.
fn assert_matches_reference(
    dict: &Dictionary,
    reading: &str,
    prefix: &str,
    n: usize,
    candidates: &[Candidate],
) {
    let expected = reference(dict, reading, prefix);
    let by_text: HashMap<&str, i32> = expected.iter().map(|(c, t)| (t.as_str(), *c)).collect();
    assert_eq!(
        candidates.len(),
        expected.len().min(n),
        "candidate count for {reading:?} with prefix {prefix:?}"
    );
    let mut seen = std::collections::HashSet::new();
    for (candidate, (cost, _)) in candidates.iter().zip(&expected) {
        assert_eq!(
            candidate.cost, *cost,
            "cost order for {reading:?} with prefix {prefix:?}"
        );
        assert_eq!(by_text.get(candidate.text.as_str()), Some(&candidate.cost));
        assert!(candidate.text.starts_with(prefix));
        assert!(seen.insert(candidate.text.as_str()), "duplicate text");
        let reading_of_segments: String = candidate
            .segments
            .iter()
            .map(|s| s.reading.as_str())
            .collect();
        let text_of_segments: String = candidate
            .segments
            .iter()
            .map(|s| s.surface.as_str())
            .collect();
        assert_eq!(reading_of_segments, reading);
        assert_eq!(text_of_segments, candidate.text);
    }
}

pub(super) const READINGS: &[&str] = &[
    "きょう",
    "きょうは",
    "きょうはいい",
    "いいてんき",
    "きょうと",
    "とうきょうと",
    "にわにわ",
    "にわとり",
    "はしをわたる",
    "わたしの",
    "は",
    "ねね",
    "いる",
    "ぬ",
    "ぬき",
    "aい",
    "いい、いい",
    "らーめん",
];

fn best_text(session: &mut Session, reading: &str) -> String {
    session.convert(&Request::new(reading))[0].text.clone()
}

#[test]
fn converts_simple_sentences() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    assert_eq!(best_text(&mut session, "きょうは"), "今日は");
    assert_eq!(best_text(&mut session, "わたしのなまえ"), "私の名前");
    assert_eq!(best_text(&mut session, "はしをわたる"), "橋を渡る");
    assert_eq!(best_text(&mut session, "とうきょうと"), "東京都");
    assert_eq!(best_text(&mut session, "にわとりがいる"), "鶏がいる");
    assert_eq!(best_text(&mut session, "らーめん"), "ラーメン");
}

#[test]
fn connection_costs_decide_between_segmentations() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    // As one compound, いい天気 is cheapest at the start of a sentence, but
    // its left id connects badly to any word before it.
    assert_eq!(best_text(&mut session, "いいてんき"), "いい天気");
    assert_eq!(
        best_text(&mut session, "きょうはいいてんきですね"),
        "今日はいい天気ですね"
    );
    let split = session.best().unwrap();
    let words: Vec<&str> = split.segments.iter().map(|s| s.surface.as_str()).collect();
    assert_eq!(words, ["今日", "は", "いい", "天気", "です", "ね"]);
}

#[test]
fn best_matches_brute_force() {
    let dict = mini_dict();
    for reading in READINGS {
        let got = convert(&dict, &Request::new(reading));
        assert_matches_reference(&dict, reading, "", 1, &got);
    }
}

#[test]
fn n_best_matches_brute_force() {
    let dict = mini_dict();
    for reading in READINGS {
        for n in [2, 5, 20] {
            let got = convert(&dict, &Request::new(reading).n_best(n));
            assert_matches_reference(&dict, reading, "", n, &got);
        }
    }
}

#[test]
fn best_agrees_with_first_of_n_best() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    for reading in READINGS {
        session.set_reading(reading);
        let best = session.best().unwrap();
        let list = session.candidates(5);
        assert_eq!(best.cost, list[0].cost, "{reading}");
    }
}

#[test]
fn prefix_constraint_matches_brute_force() {
    let dict = mini_dict();
    let cases = [
        ("きょうは", "京"),
        ("きょうは", "今日は"),
        ("きょうは", "教"),
        ("きょうは", "きょう"),
        ("きょうは", "キョ"),
        ("きょうはいいてんき", "今日は良い"),
        ("きょうはいいてんき", "今日歯"),
        ("とうきょうと", "東京"),
        ("とうきょうと", "東京と"),
        ("とうきょうと", "塔"),
        ("にわにわ", "二羽に"),
        ("にわにわ", "庭二"),
        ("はしをわたる", "箸を"),
        ("はしをわたる", "端をわ"),
        ("いいてんき", "いい天"),
        ("いいてんき", "良"),
    ];
    for (reading, prefix) in cases {
        for n in [1, 3, 10] {
            let request = Request::new(reading).prefix(prefix).n_best(n);
            let got = convert(&dict, &request);
            assert!(!got.is_empty(), "{reading} / {prefix}");
            assert_matches_reference(&dict, reading, prefix, n, &got);
        }
    }
}

#[test]
fn prefix_constraint_may_end_inside_a_word() {
    let dict = mini_dict();
    // 東 is only the first half of 東京 and 東京都.
    let got = convert(&dict, &Request::new("とうきょうと").prefix("東").n_best(10));
    let texts: Vec<&str> = got.iter().map(|c| c.text.as_str()).collect();
    assert!(texts.contains(&"東京都"));
    assert!(texts.contains(&"東京と"));
    assert!(texts.iter().all(|t| t.starts_with('東')));
}

#[test]
fn prefix_constraint_can_change_the_best_path() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    session.set_reading("きょうはいいてんきですね");
    assert_eq!(session.best().unwrap().text, "今日はいい天気ですね");
    let constrained = session.candidates_with_prefix("今日は良", 1);
    assert_eq!(constrained[0].text, "今日は良い天気ですね");
    // The unconstrained state of the session is untouched.
    assert_eq!(session.best().unwrap().text, "今日はいい天気ですね");
}

#[test]
fn unsatisfiable_prefix_returns_nothing() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    session.set_reading("きょうは");
    assert!(session.candidates_with_prefix("明日", 5).is_empty());
    // Longer than anything the reading can produce.
    assert!(
        session
            .candidates_with_prefix("今日はいい天気", 5)
            .is_empty()
    );
    // The whole output is allowed as a prefix.
    assert_eq!(session.candidates_with_prefix("今日は", 5).len(), 1);
}

#[test]
fn prefix_can_ask_for_kana_the_dictionary_lacks() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    session.set_reading("きょうと");
    let katakana = session.candidates_with_prefix("キョウト", 1);
    assert_eq!(katakana[0].text, "キョウト");
    assert!(katakana[0].segments.iter().all(|s| !s.known));
    let hiragana = session.candidates_with_prefix("きょうと", 1);
    assert_eq!(hiragana[0].text, "きょうと");
}

#[test]
fn unknown_characters_pass_through() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    assert_eq!(best_text(&mut session, "abc"), "abc");
    assert_eq!(best_text(&mut session, "ぬ"), "ぬ");
    assert_eq!(best_text(&mut session, "きょうはx"), "今日はx");
    let best = session.best().unwrap();
    assert!(!best.segments.last().unwrap().known);
    assert!(best.segments[0].known);
}

/// Laughter typed in romaji (TSU-112) is letters in the reading, `www`
/// and not `っっw`, and they convert as any other letters do: they pass
/// through, and the words around them convert as without them.
#[test]
fn typed_laughter_converts_as_letters() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    for (keys, reading, best) in [
        ("kyouhawww", "きょうはｗｗｗ", "今日はｗｗｗ"),
        ("kyouhaww", "きょうはｗｗ", "今日はｗｗ"),
        ("kyouhaww.", "きょうはｗｗ。", "今日はｗｗ。"),
        ("wwwkyouha", "ｗｗｗきょうは", "ｗｗｗ今日は"),
        (
            "kyouhawwwwwwtenki",
            "きょうはｗｗｗｗｗｗてんき",
            "今日はｗｗｗｗｗｗ天気",
        ),
        // A doubled consonant before a vowel is a small tsu as ever.
        ("kyouhawwa", "きょうはっわ", "今日はっわ"),
    ] {
        let mut composer = crate::Composer::new();
        composer.push_str(keys);
        assert_eq!(composer.reading(), reading, "{keys}");
        assert_eq!(best_text(&mut session, reading), best, "{keys}");
        let candidates = convert(&dict, &Request::new(reading).n_best(5));
        assert_matches_reference(&dict, reading, "", 5, &candidates);
    }
}

#[test]
fn readings_outside_the_bmp() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    assert_eq!(best_text(&mut session, "\u{1b001}き"), "駅");
    assert_eq!(best_text(&mut session, "\u{1b001}きは"), "駅は");
    assert_eq!(best_text(&mut session, "\u{1f600}"), "\u{1f600}");
}

#[test]
fn empty_reading_has_no_candidates() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    assert!(session.convert(&Request::new("")).is_empty());
    assert!(session.best().is_none());
    assert!(session.candidates(5).is_empty());
    assert!(session.candidates_with_prefix("今", 5).is_empty());
    assert!(
        session
            .convert(&Request::new("きょう").n_best(0))
            .is_empty()
    );
}

#[test]
fn requests_are_reflected_in_the_session() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    session.convert(&Request::new("きょう").left_context("それで、"));
    assert_eq!(session.reading(), "きょう");
    assert_eq!(session.left_context(), "それで、");
    session.clear();
    assert_eq!(session.reading(), "");
    assert_eq!(session.left_context(), "");
}

/// A tiny deterministic generator, so that the test needs no dependency and
/// fails reproducibly.
pub(super) struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

#[test]
fn incremental_updates_equal_fresh_conversions() {
    let dict = mini_dict();
    let alphabet: Vec<char> = "きょうはいてんですねわたしのなまえをるにとりがkx、ー"
        .chars()
        .collect();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut session = Session::new(Arc::clone(&dict));
    let mut reading: Vec<char> = Vec::new();
    for step in 0..3000 {
        match rng.next(10) {
            // Mostly type; sometimes delete, replace the tail, or start over.
            0..=5 => reading.push(alphabet[rng.next(alphabet.len())]),
            6 | 7 => {
                reading.pop();
            }
            8 => {
                let keep = rng.next(reading.len() + 1);
                reading.truncate(keep);
                reading.push(alphabet[rng.next(alphabet.len())]);
            }
            _ => {
                if rng.next(4) == 0 {
                    reading.clear();
                }
            }
        }
        if reading.len() > 14 {
            reading.drain(..7);
        }
        let text: String = reading.iter().collect();
        let n = 1 + rng.next(4);
        let incremental = session.convert(&Request::new(&text).n_best(n));
        let fresh = convert(&dict, &Request::new(&text).n_best(n));
        assert_eq!(incremental, fresh, "step {step}: {text}");
        assert_eq!(session.reading(), text);
    }
}

#[test]
fn incremental_typing_reuses_the_common_prefix() {
    let dict = mini_dict();
    let mut session = Session::new(dict);
    session.set_reading("きょうはい");
    assert_eq!(session.common_prefix_len("きょうはいい"), 5);
    assert_eq!(session.common_prefix_len("きょうわ"), 3);
    assert_eq!(session.common_prefix_len("と"), 0);
    // A pending romaji consonant is replaced by the kana it becomes.
    session.set_reading("きょうはいt");
    assert_eq!(best_text(&mut session, "きょうはいい"), "今日はいい");
}

#[test]
fn long_readings_stay_exact() {
    let dict = mini_dict();
    let unit = "きょうはいいてんきですね、";
    let reading = unit.repeat(40);
    let mut session = Session::new(dict);
    let best = &session.convert(&Request::new(&reading).n_best(3))[0];
    assert_eq!(best.text, "今日はいい天気ですね、".repeat(40));
    assert_eq!(session.candidates(3).len(), 3);
}

#[test]
fn readings_beyond_the_limit_pass_through() {
    let dict = mini_dict();
    let unit = "きょうは";
    let reading = unit.repeat(super::MAX_READING_CHARS / 4) + "きょうは、abc";
    let mut session = Session::new(dict);
    let best = &session.convert(&Request::new(&reading).n_best(2))[0];
    assert_eq!(
        best.text,
        "今日は".repeat(super::MAX_READING_CHARS / 4) + "きょうは、abc"
    );
    assert_eq!(session.reading(), reading);
    let last = best.segments.last().unwrap();
    assert_eq!(
        (last.reading.as_str(), last.known),
        ("きょうは、abc", false)
    );
    // Shrinking back under the limit converts everything again.
    assert_eq!(best_text(&mut session, "きょうは"), "今日は");
    assert_eq!(session.reading(), "きょうは");
}

#[test]
fn added_words_join_the_lattice() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_reading("きょうはいいてんきですね");
    assert_eq!(session.best().unwrap().text, "今日はいい天気ですね");
    assert!(
        session
            .candidates_with_prefix("今日は良い転帰", 1)
            .is_empty()
    );

    // Borrow the class of an existing noun reading.
    let noun = dict.entry(dict.lookup("てんき").start);
    let cheap = crate::Entry { cost: 100, ..noun };
    assert!(session.add_word(6, 9, "転帰", cheap));
    // Cheap enough to win, and reachable through a constraint.
    let best = session.best().unwrap();
    assert_eq!(best.text, "今日はいい転帰ですね");
    let word = best.segments.iter().find(|s| s.surface == "転帰").unwrap();
    assert_eq!((word.reading.as_str(), word.known), ("てんき", false));
    assert_eq!(
        session.candidates_with_prefix("今日は良い転帰", 1)[0].text,
        "今日は良い転帰ですね"
    );
    assert!(
        session
            .candidates(10)
            .iter()
            .any(|c| c.text == "今日はいい天気ですね")
    );
    // The result is still an exact search over the enlarged lattice.
    let expensive = crate::Entry {
        cost: 30000,
        ..noun
    };
    assert!(session.add_word(0, 3, "卿", expensive));
    assert_eq!(session.best().unwrap().text, "今日はいい転帰ですね");
    assert_eq!(
        session.candidates_with_prefix("卿", 1)[0].text,
        "卿はいい転帰ですね"
    );

    // Another session, given the words, finds what this one finds.
    let added = session.added_words();
    assert_eq!(added.len(), 2);
    assert_eq!((added[0].start, added[0].end), (6, 9));
    assert_eq!((added[0].surface.as_str(), added[0].class), ("転帰", cheap));
    assert!(!format!("{added:?}").contains("転帰"));
    let mut other = Session::new(Arc::clone(&dict));
    other.set_reading("きょうはいいてんきですねえ");
    assert!(other.added_words().is_empty());
    for word in &added {
        assert!(other.add_word(word.start, word.end, &word.surface, word.class));
    }
    assert_eq!(other.best().unwrap().text, "今日はいい転帰ですねえ");
    assert_eq!(other.added_words(), added);

    // Typing on keeps the word; changing the reading under it drops it.
    session.set_reading("きょうはいいてんきですねえ");
    assert!(session.best().unwrap().text.starts_with("今日はいい転帰"));
    assert_eq!(session.added_words(), added);
    session.set_reading("きょうはいいてんきですね");
    assert_eq!(session.best().unwrap().text, "今日はいい転帰ですね");
    session.set_reading("きょうはいいてん");
    session.set_reading("きょうはいいてんきですね");
    assert_eq!(session.best().unwrap().text, "今日はいい天気ですね");
    session.clear();
    session.set_reading("きょうは");
    assert!(session.candidates_with_prefix("卿", 1).is_empty());
}

#[test]
fn added_words_are_validated() {
    let dict = mini_dict();
    let mut session = Session::new(Arc::clone(&dict));
    session.set_reading("きょうは");
    let noun = dict.entry(dict.lookup("きょう").start);
    assert!(!session.add_word(2, 2, "x", noun));
    assert!(!session.add_word(3, 2, "x", noun));
    assert!(!session.add_word(0, 5, "x", noun));
    assert!(!session.add_word(0, 3, "", noun));
    let bad = crate::Entry {
        left_id: 999,
        ..noun
    };
    assert!(!session.add_word(0, 3, "x", bad));
    assert_eq!(session.best().unwrap().text, "今日は");
    // Adding the same word twice is one word.
    assert!(session.add_word(0, 3, "x", noun));
    assert!(session.add_word(0, 3, "x", noun));
    let texts: Vec<String> = session.candidates(50).into_iter().map(|c| c.text).collect();
    assert_eq!(texts.iter().filter(|t| *t == "xは").count(), 1);
}

#[test]
fn sessions_are_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Session>();
    assert_send::<Arc<Dictionary>>();
}
