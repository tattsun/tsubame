//! A second score beside exact match: right up to spelling.
//!
//! A sentence's author writes `おいしい` where the engine writes `美味しい`,
//! `時` where it writes `とき`, `二` where it writes `2`. Against one reference
//! text these count as wrong although a reader would not call them mistakes.
//! This module decides, mechanically and conservatively, when an output
//! differs from an accepted output only in such ways. `docs/benchmarks.md`
//! ("Right up to spelling") gives the rule in words and says what it accepts
//! wrongly; the two must say the same.
//!
//! The rule works on words, not characters: both texts are written as paths
//! through the dictionary's lattice of the item's reading (the cheapest path
//! that spells each), and compared stretch by stretch where the two cut the
//! reading at the same places ([`chunks`]). So each stretch compared covers
//! the same part of the reading on both sides, and a stretch of kana stands
//! for the same sounds as the kanji it replaces. A text the lattice cannot
//! spell is never accepted this way.

use super::Item;
use super::accuracy::{chunks, differences, is_kanji, is_katakana, surface};
use tsubame_core::{Request, Segment, Session};

/// Whether `output` is one of `item`'s accepted outputs, or differs from one
/// only in spelling ([`same_words`]). Where the lattice is needed for that,
/// it leaves the session holding the item's reading, without context.
pub fn right_up_to_spelling(session: &mut Session, item: &Item, output: &str) -> bool {
    if item.expected.iter().any(|expected| expected == output) {
        return true;
    }
    if output.is_empty() {
        return false;
    }
    session.clear();
    session.convert(&Request::new(&item.reading).n_best(1));
    let Some(output) = path(session, output) else {
        return false;
    };
    item.expected.iter().any(|expected| {
        path(session, expected).is_some_and(|expected| same_words(&output, &expected))
    })
}

/// The cheapest path through the session's lattice that spells exactly
/// `text`. (Paths that spell more than `text` can rank above it, so several
/// are looked at, as in [`super::neural::lattice_has`].)
fn path(session: &mut Session, text: &str) -> Option<Vec<Segment>> {
    session
        .candidates_with_prefix(text, 10)
        .into_iter()
        .find(|candidate| candidate.text == text)
        .map(|candidate| candidate.segments)
}

/// Whether two paths over the same reading write the same words: every
/// stretch where they differ is accepted by [`same_word`].
pub fn same_words(output: &[Segment], expected: &[Segment]) -> bool {
    chunks(output, expected)
        .into_iter()
        .all(|(a, b)| same_word(a, b))
}

/// One stretch of the reading, written as the words `a` on one side and `b`
/// on the other. Accepted, in this order, if
///
/// 1. the two texts are the same, or the same once full-width Latin letters,
///    digits and symbols are made half-width and katakana hiragana
///    (`オススメ`/`おすすめ`, `２`/`2`);
/// 2. both are a number and nothing else, of the same value (`2`/`二`,
///    `2000`/`二千`);
/// 3. both are the same number followed by the same text, digits on at
///    least one side, and that text starts with a counter of [`COUNTERS`]
///    (`2時間`/`二時間`, `3回`/`三回`);
/// 4. one side writes in hiragana what the other writes with kanji
///    ([`in_kana`]): wholly (`おいしい`/`美味しい`) or in part, with kana
///    also written out or left out between the kanji the two share
///    (`子ども`/`子供`, `行なう`/`行う`, `取り扱い`/`取扱い`).
///
/// Never accepted: kanji against other kanji (`町`/`街` as much as
/// `感覚`/`間隔`), katakana against kanji (`イカ`/`以下`), hiragana for
/// several words written with kanji (`ほんの`/`本の`), digits inside a word
/// (`1緒`/`一緒`), anything with other symbols or letters.
fn same_word(a: &[Segment], b: &[Segment]) -> bool {
    let (text_a, text_b) = (surface(a), surface(b));
    if text_a == text_b || fold(&text_a) == fold(&text_b) {
        return true;
    }
    if let (Some(x), Some(y)) = (number(&text_a), number(&text_b)) {
        return x == y;
    }
    if counted(a, &text_a, b, &text_b) {
        return true;
    }
    let hiragana = |s: &str| s.chars().all(hiragana_or_mark);
    // Kanji, possibly with hiragana among them; nothing else.
    let written =
        |s: &str| s.chars().any(is_kanji) && s.chars().all(|c| is_kanji(c) || hiragana_or_mark(c));
    // Kanji and kana of either kind: katakana the two sides may share.
    let words = |s: &str| {
        s.chars()
            .all(|c| is_kanji(c) || hiragana_or_mark(c) || is_katakana(c))
    };
    let kanji = |s: &str| s.chars().any(is_kanji);
    // One side wholly in hiragana: it is the reading, so there is nothing
    // to line up character by character.
    if hiragana(&text_a) && kanji(&text_b) && words(&text_b) {
        return in_kana(b, a);
    }
    if hiragana(&text_b) && kanji(&text_a) && words(&text_a) {
        return in_kana(a, b);
    }
    if !(words(&text_a) && words(&text_b)) {
        return false;
    }
    // Both write kanji: line them up on what they share, and look at each
    // place where they differ.
    let (mut kanji_in_a, mut kanji_in_b) = (false, false);
    for (x, y) in differences(&text_a, &text_b) {
        match (x.is_empty(), y.is_empty()) {
            // Kana written out on one side, left out on the other.
            (true, false) if hiragana(&y) => {}
            (false, true) if hiragana(&x) => {}
            (false, false) if hiragana(&x) && written(&y) => kanji_in_b = true,
            (false, false) if written(&x) && hiragana(&y) => kanji_in_a = true,
            _ => return false,
        }
    }
    (!kanji_in_a || in_kana(a, b)) && (!kanji_in_b || in_kana(b, a))
}

/// Whether `other` may write `word`'s kanji in hiragana: `word` is a single
/// word of the dictionary, and each place where `other` passes from one
/// word to the next falls where `word` can be cut without splitting a run
/// of kanji (`お|せんべい` for `お煎餅`, `つぎ|に` for `次に`; not `しよ|う`
/// for `使用`, which is another word). Several words written with kanji are
/// never replaced by hiragana: `ほんの` is not `本の`, `まずは` not `まず歯`.
fn in_kana(word: &[Segment], other: &[Segment]) -> bool {
    let [word] = word else {
        return false;
    };
    let surface: Vec<char> = word.surface.chars().collect();
    let reading: Vec<char> = word.reading.chars().collect();
    // Letters spelled out one by one, where the dictionary has no word,
    // are not words: the places between them do not count.
    let spelled = |segment: &Segment| {
        !segment.known
            && segment
                .surface
                .chars()
                .all(|c| hiragana_or_mark(c) || is_katakana(c))
    };
    let mut at = 0;
    for (n, segment) in other.iter().enumerate().take(other.len().saturating_sub(1)) {
        at += segment.reading.chars().count();
        if at >= reading.len() {
            return false;
        }
        if spelled(segment) && spelled(&other[n + 1]) {
            continue;
        }
        let cut = (1..surface.len()).any(|c| {
            !(is_kanji(surface[c - 1]) && is_kanji(surface[c]))
                && spells(&surface[..c], &reading[..at])
                && spells(&surface[c..], &reading[at..])
        });
        if !cut {
            return false;
        }
    }
    true
}

/// Whether `text` can be read as `reading`: a run of kanji as at least one
/// kana for each kanji, anything else as itself (katakana as hiragana).
fn spells(text: &[char], reading: &[char]) -> bool {
    match text.first() {
        None => reading.is_empty(),
        Some(&c) if is_kanji(c) => {
            let run = text.iter().take_while(|c| is_kanji(**c)).count();
            (run..=reading.len()).any(|n| spells(&text[run..], &reading[n..]))
        }
        Some(&c) => {
            reading
                .first()
                .is_some_and(|&r| fold_char(c) == fold_char(r))
                && spells(&text[1..], &reading[1..])
        }
    }
}

/// What may follow a number written in digits on one side and in kanji on
/// the other. Not `時`, `番` or `杯` alone: `一時`, `一番` and `一杯` are
/// also other words. `分` only where it is read as minutes (`十分`, read
/// `じゅうぶん`, is another word).
const COUNTERS: [&str; 52] = [
    "年",
    "ヶ月",
    "か月",
    "カ月",
    "ケ月",
    "月",
    "週",
    "日",
    "時間",
    "分",
    "秒",
    "回",
    "度",
    "人",
    "名",
    "個",
    "つ",
    "本",
    "枚",
    "冊",
    "台",
    "匹",
    "頭",
    "件",
    "軒",
    "階",
    "号",
    "歳",
    "才",
    "円",
    "点",
    "割",
    "倍",
    "曲",
    "社",
    "試合",
    "勝",
    "敗",
    "箇所",
    "ヶ所",
    "か所",
    "カ所",
    "位",
    "着",
    "泊",
    "番目",
    "キロ",
    "メートル",
    "センチ",
    "グラム",
    "ページ",
    "パーセント",
];

/// Rule 3 of [`same_word`]: the same number, then the same counter and
/// whatever follows it.
fn counted(a: &[Segment], text_a: &str, b: &[Segment], text_b: &str) -> bool {
    let (Some((number_a, rest_a)), Some((number_b, rest_b))) =
        (split_number(text_a), split_number(text_b))
    else {
        return false;
    };
    let digits = |s: &str| {
        s.chars()
            .any(|c| c.is_ascii_digit() || ('０'..='９').contains(&c))
    };
    let digit_side = if digits(number_a) {
        (a, number_a)
    } else if digits(number_b) {
        (b, number_b)
    } else {
        return false;
    };
    if rest_a != rest_b || number(number_a).is_none() || number(number_a) != number(number_b) {
        return false;
    }
    if !COUNTERS.iter().any(|counter| rest_a.starts_with(counter)) {
        return false;
    }
    if rest_a.starts_with('分') {
        // On the digit side the digits are words of their own (no word of
        // the dictionary has digits): read the word after them.
        let (segments, number) = digit_side;
        let (mut chars, length) = (0, number.chars().count());
        let next = segments.iter().find(|segment| {
            let here = chars;
            chars += segment.surface.chars().count();
            here == length
        });
        return next.is_some_and(|word| {
            word.reading.starts_with("ふん") || word.reading.starts_with("ぷん")
        });
    }
    true
}

/// A text cut after its leading number: (`2`, `時間`) for `2時間`. `None`
/// if it does not start with a number or is nothing else.
fn split_number(text: &str) -> Option<(&str, &str)> {
    let numeral = |c: char| {
        c.is_ascii_digit()
            || ('０'..='９').contains(&c)
            || "〇一二三四五六七八九十百千万億兆".contains(c)
    };
    let end = text
        .char_indices()
        .find(|&(_, c)| !numeral(c))
        .map_or(text.len(), |(at, _)| at);
    (end > 0 && end < text.len()).then(|| text.split_at(end))
}

fn is_hiragana(c: char) -> bool {
    tsubame_core::kana::is_hiragana(c)
}

fn hiragana_or_mark(c: char) -> bool {
    is_hiragana(c) || c == 'ー'
}

fn fold_char(c: char) -> char {
    match c {
        'ヶ' | 'ヵ' => 'か',
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        c => tsubame_core::kana::char_to_hiragana(c),
    }
}

/// Full-width ASCII made half-width, katakana made hiragana, and the small
/// `ヶ` and `ヵ` of counters (`3ヶ月`) the `か` they are read as.
fn fold(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// The value of a text that is a number and nothing else: digits of either
/// width, kanji digits (`二〇二六`), or kanji numerals with units (`二千`,
/// `三万五千`, `2万`). `None` for anything else, or a value too large.
fn number(text: &str) -> Option<u128> {
    let digit = |c: char| match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        '０'..='９' => Some(c as u32 - '０' as u32),
        _ => "〇一二三四五六七八九"
            .chars()
            .position(|d| d == c)
            .map(|d| d as u32),
    };
    // Below 万, and the digits not yet given a unit.
    let (mut total, mut section, mut digits): (u128, u128, Option<u128>) = (0, 0, None);
    if text.is_empty() {
        return None;
    }
    for c in text.chars() {
        if let Some(d) = digit(c) {
            digits = Some(
                digits
                    .unwrap_or(0)
                    .checked_mul(10)?
                    .checked_add(u128::from(d))?,
            );
            continue;
        }
        let small = match c {
            '十' => Some(10),
            '百' => Some(100),
            '千' => Some(1000),
            _ => None,
        };
        if let Some(unit) = small {
            section = section.checked_add(digits.take().unwrap_or(1).checked_mul(unit)?)?;
            continue;
        }
        let large: u128 = match c {
            '万' => 10_000,
            '億' => 100_000_000,
            '兆' => 1_000_000_000_000,
            _ => return None,
        };
        let part = section.checked_add(digits.take().unwrap_or(0))?;
        total = total.checked_add(part.max(1).checked_mul(large)?)?;
        section = 0;
    }
    total.checked_add(section)?.checked_add(digits.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words as (reading, surface); `known` does not matter here.
    fn words(words: &[(&str, &str)]) -> Vec<Segment> {
        words
            .iter()
            .map(|(reading, surface)| Segment {
                reading: reading.to_string(),
                surface: surface.to_string(),
                known: true,
            })
            .collect()
    }

    fn same(a: &[(&str, &str)], b: &[(&str, &str)]) -> bool {
        let (a, b) = (words(a), words(b));
        let both = (same_words(&a, &b), same_words(&b, &a));
        assert_eq!(both.0, both.1, "the rule must not depend on the side");
        both.0
    }

    #[test]
    fn kana_for_the_kanji_of_one_word() {
        assert!(same(
            &[("おいしい", "美味しい")],
            &[("おいしい", "おいしい")]
        ));
        assert!(same(
            &[("とき", "時"), ("に", "に")],
            &[("とき", "とき"), ("に", "に")]
        ));
        assert!(same(&[("こども", "子供")], &[("こども", "子ども")]));
        assert!(same(&[("できる", "出来る")], &[("できる", "できる")]));
        assert!(same(
            &[("とれ", "取れ"), ("そう", "そう")],
            &[("とれ", "とれ"), ("そう", "そう")]
        ));
        // The single word may be the kanji side over several kana words.
        assert!(same(
            &[("すばらしいけしき", "素晴らしい景色")],
            &[("すばらしい", "すばらしい"), ("けしき", "景色")]
        ));
        // Kana written out or left out between the same kanji.
        assert!(same(&[("おこなう", "行なう")], &[("おこなう", "行う")]));
        assert!(same(
            &[("とり", "取り"), ("あつかい", "扱い")],
            &[("とりあつかい", "取扱い")]
        ));
        assert!(same(
            &[("ひきつけ", "引き付け")],
            &[("ひきつけ", "引きつけ")]
        ));
        // The kana are matched against the word as a whole, not character
        // by character (`も` occurs on both sides).
        assert!(same(&[("もっとも", "最も")], &[("もっとも", "もっとも")]));
        // Several words in kana for one word with kanji, cut where the word
        // can be cut.
        assert!(same(
            &[("おせんべい", "お煎餅")],
            &[("お", "お"), ("せんべい", "せんべい")]
        ));
        assert!(same(
            &[("つぎに", "次に")],
            &[("つぎ", "つぎ"), ("に", "に")]
        ));
        // Katakana the two share.
        assert!(same(
            &[("かつどん", "カツ丼")],
            &[("かつ", "カツ"), ("どん", "どん")]
        ));
        assert!(same(
            &[("けーきや", "ケーキ屋")],
            &[("けーき", "ケーキ"), ("や", "や")]
        ));
        // Letters spelled one by one are not words of their own.
        let mut spelled = words(&[("つ", "つ"), ("じ", "じ")]);
        spelled.iter_mut().for_each(|s| s.known = false);
        assert!(same_words(&words(&[("つじ", "辻")]), &spelled));
        assert!(!same_words(
            &words(&[("つじ", "辻")]),
            &words(&[("つ", "つ"), ("じ", "じ")])
        ));
    }

    #[test]
    fn kana_that_is_another_word() {
        // `しよ|う` would cut `使用` inside its kanji: another word.
        assert!(!same(
            &[("しよう", "使用")],
            &[("しよ", "しよ"), ("う", "う")]
        ));
        assert!(!same(
            &[("いちどか", "一度家")],
            &[("いちど", "一度"), ("か", "か")]
        ));
        // Hiragana for several words with kanji: `ほんの` is another word,
        // and so, by this rule, is `なんか` for `何か`.
        assert!(!same(
            &[("ほんの", "ほんの")],
            &[("ほん", "本"), ("の", "の")]
        ));
        assert!(!same(
            &[("なんか", "なんか")],
            &[("なん", "何"), ("か", "か")]
        ));
        assert!(!same(
            &[("しょうゆ", "しょう油")],
            &[("しょう", "しょう"), ("ゆ", "湯")]
        ));
        // A particle after a word, against a word with a kanji more.
        assert!(!same(
            &[("とうきょうと", "東京都")],
            &[("とうきょう", "東京"), ("と", "と")]
        ));
        assert!(!same(
            &[("したい", "死体")],
            &[("し", "し"), ("たい", "たい")]
        ));
        // The price: compounds whose part is in kana are not accepted.
        assert!(!same(
            &[("なべりょうり", "鍋料理")],
            &[("なべ", "なべ"), ("りょうり", "料理")]
        ));
    }

    #[test]
    fn script_and_width() {
        assert!(same(
            &[("おすすめすぽっと", "おすすめスポット")],
            &[("おすすめすぽっと", "オススメスポット")]
        ));
        assert!(same(&[("ぴーしー", "PC")], &[("ぴーしー", "ＰＣ")]));
        assert!(same(&[("しーえむ", "CM")], &[("しーえむ", "ＣＭ")]));
        assert!(same(&[("ゆり", "ユリ")], &[("ゆり", "ゆり")]));
        assert!(same(&[("に", "2")], &[("に", "２")]));
        assert!(same(&[("かげつ", "ヶ月")], &[("かげつ", "か月")]));
        assert!(!same(&[("かしょ", "ヶ所")], &[("かしょ", "箇所")]));
    }

    #[test]
    fn numbers_that_are_words_of_their_own() {
        assert!(same(
            &[("に", "2"), ("ねん", "年")],
            &[("に", "二"), ("ねん", "年")]
        ));
        assert!(same(&[("にせん", "2000")], &[("に", "二"), ("せん", "千")]));
        assert!(same(&[("じゅう", "10")], &[("じゅう", "十")]));
        assert!(same(
            &[("にせんにじゅうろく", "２０２６")],
            &[("にせんにじゅうろく", "二千二十六")]
        ));
        assert!(!same(&[("に", "2")], &[("に", "三")]));
        // Inside a word, a kanji numeral is not a number.
        assert!(!same(
            &[("いっ", "1"), ("しょ", "緒")],
            &[("いっしょ", "一緒")]
        ));
        assert!(!same(
            &[("じゅう", "10"), ("ぶん", "分")],
            &[("じゅうぶん", "十分")]
        ));
    }

    #[test]
    fn numbers_before_a_counter() {
        assert!(same(
            &[("に", "2"), ("じかん", "時間")],
            &[("にじかん", "二時間")]
        ));
        assert!(same(
            &[("いち", "1"), ("ねんかん", "年間")],
            &[("いちねんかん", "一年間")]
        ));
        assert!(same(
            &[("に", "2"), ("ど", "度"), ("め", "目")],
            &[("にどめ", "二度目")]
        ));
        assert!(same(
            &[("さん", "3"), ("かい", "回")],
            &[("さんかい", "三回")]
        ));
        // Minutes, not `十分` read `じゅうぶん`.
        assert!(same(
            &[("じゅっ", "10"), ("ぷん", "分")],
            &[("じゅっぷん", "十分")]
        ));
        // Not a counter of the list, or another counter.
        assert!(!same(
            &[("いち", "1"), ("ばん", "番")],
            &[("いちばん", "一番")]
        ));
        assert!(!same(&[("いち", "1"), ("じ", "時")], &[("いちじ", "一時")]));
        assert!(!same(
            &[("に", "2"), ("ねん", "年"), ("ばん", "版")],
            &[("にねんはん", "二年半")]
        ));
        assert!(!same(
            &[("さん", "3"), ("かい", "回")],
            &[("さんかい", "四回")]
        ));
    }

    #[test]
    fn other_words_are_not_spelling() {
        // Other kanji, even for the same word.
        assert!(!same(&[("かんかく", "感覚")], &[("かんかく", "間隔")]));
        assert!(!same(&[("まち", "町")], &[("まち", "街")]));
        assert!(!same(&[("きく", "聞く")], &[("きく", "聴く")]));
        // Katakana for kanji is another word as often as not.
        assert!(!same(&[("いか", "以下")], &[("いか", "イカ")]));
        assert!(!same(&[("だめ", "駄目")], &[("だめ", "ダメ")]));
        // Kana over a stretch the other side writes as several words.
        assert!(!same(
            &[("も", "も"), ("か", "蚊"), ("に", "に")],
            &[("もか", "もか"), ("に", "に")]
        ));
        assert!(!same(&[("ー", "ー")], &[("ー", "〜")]));
        // Different word boundaries with kanji on both sides.
        assert!(!same(
            &[("くるま", "車"), ("で", "で")],
            &[("くる", "来る"), ("まで", "まで")]
        ));
    }

    #[test]
    fn numbers() {
        assert_eq!(number("2"), Some(2));
        assert_eq!(number("２０２６"), Some(2026));
        assert_eq!(number("二〇二六"), Some(2026));
        assert_eq!(number("二千二十六"), Some(2026));
        assert_eq!(number("十"), Some(10));
        assert_eq!(number("百二十"), Some(120));
        assert_eq!(number("三万五千"), Some(35_000));
        assert_eq!(number("2万"), Some(20_000));
        assert_eq!(number("万"), Some(10_000));
        assert_eq!(number("一億二千万"), Some(120_000_000));
        assert_eq!(number(""), None);
        assert_eq!(number("2年"), None);
        assert_eq!(number("一緒"), None);
        assert_eq!(number(&"9".repeat(60)), None);
    }

    #[test]
    fn folds() {
        assert_eq!(fold("ＡＢＣ１２３！"), "ABC123!");
        assert_eq!(fold("オススメ"), "おすすめ");
        assert_eq!(fold("漢字"), "漢字");
    }
}
