//! Symbols by reading: `やじるし` → `→`, `まる` → `○`, `こめ` → `※`.
//!
//! This table is part of the program, written for tsubame, and needs no data
//! file: the readings people commonly use for the symbols of JIS X 0208 and
//! JIS X 0213 and a few beyond. A dictionary built with a symbol file adds
//! to it (the dictionary's table of special entries).
//!
//! Each line is a reading and the symbols offered for it, in the order they
//! are listed, separated by spaces.

use std::collections::HashMap;
use std::sync::OnceLock;

const GREEK: &str = "α β γ δ ε ζ η θ ι κ λ μ ν ξ ο π ρ σ τ υ φ χ ψ ω \
                     Α Β Γ Δ Ε Ζ Η Θ Ι Κ Λ Μ Ν Ξ Ο Π Ρ Σ Τ Υ Φ Χ Ψ Ω";
const BOX: &str = "─ │ ┌ ┐ └ ┘ ├ ┤ ┬ ┴ ┼ ━ ┃ ┏ ┓ ┗ ┛ ┣ ┫ ┳ ┻ ╋ ┠ ┨ ┯ ┷ ┿ ┝ ┥ ┰ ┸ ╂";
const UNITS: &str = "㎜ ㎝ ㎞ ㎎ ㎏ ㏄ ㎡ ㎥ ℓ ℃ ％ ‰ Å ㍉ ㌢ ㍍ ㌔ ㌘ ㌧ ㍑ ㌶ ㌍ ㍗ ㌦ ㌣ ㌫ ㌻";
const BRACKETS: &str = "「」 『』 （） 【】 ［］ ｛｝ 〈〉 《》 〔〕 “” ‘’ ＜＞ ≪≫ () [] {} <> \
                        「 」 『 』 （ ） 【 】";
const ARROWS: &str = "→ ← ↑ ↓ ⇒ ⇔ ↔ ⇐ ⇑ ⇓ ↗ ↘ ↙ ↖ ⇄ ⇅ ➡ ⬅ ⬆ ⬇";
const GENERAL: &str = "〒 ※ ＃ ＆ ＠ § ¶ † ‡ ♪ ☆ ★ ○ ● ◎ ◇ ◆ □ ■ △ ▲ ▽ ▼ → ← ↑ ↓ \
                       〃 々 〆 ゝ ゞ … ‥ ♂ ♀ ℃ ￥ ＄ ％ ‰ ∞ ≒ ≠ ≦ ≧ ± × ÷ ♡ ♥ ♠ ♣ ♦ © ® ™";
const MATH: &str = "＋ − × ÷ ＝ ≠ ≒ ≡ ＜ ＞ ≦ ≧ ≪ ≫ ± ∓ ∞ √ ∝ ∽ ∠ ⊥ ⌒ ∂ ∇ ∫ ∬ ∮ ∑ ∏ \
                    ∈ ∋ ⊂ ⊃ ⊆ ⊇ ∪ ∩ ∅ ∧ ∨ ¬ ⇒ ⇔ ∀ ∃ ∴ ∵";
const ROMAN: &str = "Ⅰ Ⅱ Ⅲ Ⅳ Ⅴ Ⅵ Ⅶ Ⅷ Ⅸ Ⅹ Ⅺ Ⅻ ⅰ ⅱ ⅲ ⅳ ⅴ ⅵ ⅶ ⅷ ⅸ ⅹ ⅺ ⅻ";
const CIRCLED: &str = "① ② ③ ④ ⑤ ⑥ ⑦ ⑧ ⑨ ⑩ ⑪ ⑫ ⑬ ⑭ ⑮ ⑯ ⑰ ⑱ ⑲ ⑳";

/// Reading, symbols.
const SYMBOLS: &[(&str, &str)] = &[
    // Arrows.
    ("やじるし", ARROWS),
    ("みぎ", "→ ⇒ ➡"),
    ("ひだり", "← ⇐ ⬅"),
    ("うえ", "↑ ⇑ ⬆"),
    ("した", "↓ ⇓ ⬇"),
    ("みぎやじるし", "→ ⇒ ➡"),
    ("ひだりやじるし", "← ⇐ ⬅"),
    ("うえやじるし", "↑ ⇑ ⬆"),
    ("したやじるし", "↓ ⇓ ⬇"),
    ("さゆう", "↔ ⇔ ⇄"),
    ("じょうげ", "↕ ⇅"),
    // Shapes.
    ("まる", "○ ● ◎ ◯ 〇"),
    ("にじゅうまる", "◎"),
    ("くろまる", "●"),
    ("しろまる", "○"),
    ("さんかく", "△ ▲ ▽ ▼ ◁ ▷ ◀ ▶ ∴"),
    ("しかく", "□ ■ ◇ ◆ ▢ ▣"),
    ("ひしがた", "◇ ◆"),
    ("ほし", "☆ ★ ＊ ✩ ✪"),
    ("ほしじるし", "☆ ★ ＊"),
    ("こめ", "※ ＊"),
    ("こめじるし", "※"),
    ("ばつ", "× ✕ ✖"),
    ("ちぇっく", "✓ ✔ ☑"),
    ("はーと", "♡ ♥ ❤"),
    ("すぺーど", "♠ ♤"),
    ("だいや", "♦ ♢"),
    ("くらぶ", "♣ ♧"),
    ("とらんぷ", "♠ ♥ ♦ ♣ ♤ ♡ ♢ ♧"),
    ("さいころ", "⚀ ⚁ ⚂ ⚃ ⚄ ⚅"),
    ("ゆびさし", "☞ ☜ ☝ ☟"),
    // Marks.
    ("きごう", GENERAL),
    ("ゆうびん", "〒 〠 〶"),
    ("ゆうびんばんごう", "〒"),
    ("おんぷ", "♪ ♫ ♬ ♩ ♭ ♯"),
    ("おす", "♂"),
    ("めす", "♀"),
    ("おとこ", "♂"),
    ("おんな", "♀"),
    ("しめ", "〆"),
    ("おなじ", "〃 々 ゝ ゞ 仝"),
    ("どう", "〃 々 仝"),
    ("くりかえし", "々 ゝ ゞ ヽ ヾ 〃"),
    ("おんせん", "♨"),
    ("でんわ", "℡ ☎ ☏"),
    ("てんき", "☀ ☁ ☂ ☃"),
    ("はれ", "☀ ☼"),
    ("くもり", "☁"),
    ("あめ", "☂ ☔"),
    ("ゆき", "☃ ❄"),
    ("たいよう", "☀ ☼"),
    ("つき", "☽ ☾"),
    ("ちょさくけん", "©"),
    ("こぴーらいと", "©"),
    ("とうろくしょうひょう", "®"),
    ("とれーどまーく", "™"),
    ("だんらく", "¶"),
    ("せくしょん", "§"),
    ("だがー", "† ‡"),
    ("かぶ", "㈱ ㍿"),
    ("かぶしきがいしゃ", "㈱ ㍿"),
    ("ゆうげんがいしゃ", "㈲"),
    ("だいひょう", "㈹"),
    ("げんごう", "㋿ ㍻ ㍼ ㍽ ㍾"),
    ("れいわ", "㋿"),
    ("へいせい", "㍻"),
    ("しょうわ", "㍼"),
    ("たいしょう", "㍽"),
    ("めいじ", "㍾"),
    // Punctuation and brackets.
    ("から", "〜 ～"),
    ("なみ", "〜 ～ ∼"),
    ("なみせん", "〜 ～"),
    ("ちるだ", "〜 ~ ～"),
    ("てん", "、 。 ・ … ‥ ， ．"),
    ("てんてん", "… ‥ ・・・ ゛"),
    ("さんてん", "… ‥"),
    ("さんてんりーだー", "…"),
    ("なかぐろ", "・ ･"),
    ("なかてん", "・ ･"),
    ("かっこ", BRACKETS),
    ("かぎかっこ", "「」 『』 「 」"),
    ("にじゅうかぎかっこ", "『』 『 』"),
    ("まるかっこ", "（） () （ ）"),
    ("すみかっこ", "【】 【 】"),
    ("かくかっこ", "［］ [] ［ ］"),
    ("なみかっこ", "｛｝ {} ｛ ｝"),
    ("やまかっこ", "〈〉 《》 〈 〉"),
    ("きっこう", "〔〕 〔 〕"),
    ("いんようふ", "“” ‘’ \"\" ''"),
    ("あっと", "＠ @"),
    ("あっとまーく", "＠ @"),
    ("しゃーぷ", "＃ # ♯"),
    ("あんど", "＆ &"),
    ("あすたりすく", "＊ *"),
    ("すらっしゅ", "／ /"),
    ("ばっくすらっしゅ", "＼ \\"),
    ("あんだーばー", "＿ _"),
    ("ころん", "： :"),
    ("せみころん", "； ;"),
    ("はてな", "？ ?"),
    ("くえすちょん", "？ ?"),
    ("びっくり", "！ ! ‼ ⁉"),
    // Arithmetic and mathematics.
    ("たす", "＋ +"),
    ("ぷらす", "＋ +"),
    ("ひく", "− － -"),
    ("まいなす", "− － -"),
    ("かける", "×"),
    ("わる", "÷"),
    ("いこーる", "＝ = ≒ ≠ ≡"),
    ("ぷらすまいなす", "± ∓"),
    ("ふとうごう", "＜ ＞ ≦ ≧ ≠ ≪ ≫ < >"),
    ("だいなり", "＞ ≧ >"),
    ("しょうなり", "＜ ≦ <"),
    ("にありーいこーる", "≒ ≈"),
    ("やく", "≒"),
    ("むげんだい", "∞"),
    ("むげん", "∞"),
    ("るーと", "√"),
    ("ぱーせんと", "％ % ‰"),
    ("ぱーみる", "‰"),
    ("せきぶん", "∫ ∬ ∮"),
    ("なぶら", "∇"),
    ("ゆえに", "∴"),
    ("なぜならば", "∵"),
    ("かくど", "∠"),
    ("すいちょく", "⊥"),
    ("ごうどう", "≡ ≅"),
    ("そうじ", "∽ ∝"),
    ("ひれい", "∝"),
    ("しゅうごう", "∈ ∋ ⊂ ⊃ ⊆ ⊇ ∪ ∩ ∅"),
    ("すうがく", MATH),
    ("ぶんすう", "½ ⅓ ⅔ ¼ ¾ ⅕ ⅛"),
    ("にぶんのいち", "½"),
    ("さんぶんのいち", "⅓"),
    ("よんぶんのいち", "¼"),
    ("にじょう", "²"),
    ("さんじょう", "³"),
    ("ろーますうじ", ROMAN),
    ("まるすうじ", CIRCLED),
    // Units and money.
    ("たんい", UNITS),
    ("ど", "° ℃ ℉"),
    ("せっし", "℃"),
    ("かし", "℉"),
    ("みり", "㎜ ㍉ ㎎ ㎖"),
    ("せんち", "㎝ ㌢"),
    ("めーとる", "ｍ ㍍ ㎡ ㎥"),
    ("きろ", "㎞ ㎏ ㌔"),
    ("ぐらむ", "ｇ ㌘"),
    ("りっとる", "ℓ ㍑ Ｌ"),
    ("へいほうめーとる", "㎡"),
    ("へいべい", "㎡"),
    ("りっぽうめーとる", "㎥"),
    ("とん", "㌧"),
    ("へくたーる", "㌶ ㏊"),
    ("かろりー", "㌍ ㎈"),
    ("わっと", "㍗ Ｗ"),
    ("おんぐすとろーむ", "Å"),
    ("ぺーじ", "㌻"),
    ("えん", "￥ ¥"),
    ("どる", "＄ $ ㌦"),
    ("ゆーろ", "€"),
    ("ぽんど", "£ ￡"),
    ("せんと", "￠ ¢ ㌣"),
    ("うぉん", "₩"),
    // Greek letters.
    ("ぎりしゃ", GREEK),
    ("ぎりしゃもじ", GREEK),
    ("あるふぁ", "α Α"),
    ("べーた", "β Β"),
    ("がんま", "γ Γ"),
    ("でるた", "δ Δ"),
    ("いぷしろん", "ε Ε"),
    ("ぜーた", "ζ Ζ"),
    ("いーた", "η Η"),
    ("しーた", "θ Θ"),
    ("いおた", "ι Ι"),
    ("かっぱ", "κ Κ"),
    ("らむだ", "λ Λ"),
    ("みゅー", "μ Μ"),
    ("にゅー", "ν Ν"),
    ("くさい", "ξ Ξ"),
    ("ぐざい", "ξ Ξ"),
    ("おみくろん", "ο Ο"),
    ("ぱい", "π Π"),
    ("ろー", "ρ Ρ"),
    ("しぐま", "σ Σ ς ∑"),
    ("たう", "τ Τ"),
    ("うぷしろん", "υ Υ"),
    ("ふぁい", "φ Φ"),
    ("かい", "χ Χ"),
    ("ぷさい", "ψ Ψ"),
    ("おめが", "ω Ω"),
    // Box drawing.
    ("けいせん", BOX),
];

/// Longest reading in the table, in characters.
pub(crate) const MAX_READING_CHARS: usize = 10;

fn table() -> &'static HashMap<&'static str, Vec<&'static str>> {
    static TABLE: OnceLock<HashMap<&'static str, Vec<&'static str>>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map: HashMap<&'static str, Vec<&'static str>> = HashMap::new();
        for (reading, symbols) in SYMBOLS {
            let list = map.entry(reading).or_default();
            for symbol in symbols.split_whitespace() {
                if !list.contains(&symbol) {
                    list.push(symbol);
                }
            }
        }
        map
    })
}

/// The symbols read `reading`, in the order they are offered.
pub fn symbols(reading: &str) -> &'static [&'static str] {
    table().get(reading).map_or(&[], |list| list.as_slice())
}

/// Every reading in the table, for the documentation and the tests.
pub fn readings() -> impl Iterator<Item = &'static str> {
    SYMBOLS.iter().map(|(reading, _)| *reading)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kana::is_hiragana;

    #[test]
    fn finds_symbols() {
        assert_eq!(&symbols("やじるし")[..4], ["→", "←", "↑", "↓"]);
        assert_eq!(symbols("こめ")[0], "※");
        assert_eq!(symbols("から")[0], "〜");
        assert_eq!(symbols("まる")[0], "○");
        assert_eq!(symbols("さんかく")[0], "△");
        assert_eq!(symbols("かっこ")[0], "「」");
        assert_eq!(symbols("あるふぁ"), ["α", "Α"]);
        assert_eq!(symbols("ぎりしゃ").len(), 48);
        assert_eq!(symbols("けいせん").len(), 32);
        assert!(symbols("ねこ").is_empty());
        assert!(symbols("").is_empty());
    }

    #[test]
    fn the_table_is_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for (reading, list) in SYMBOLS {
            assert!(seen.insert(*reading), "{reading} is listed twice");
            assert!(
                reading.chars().all(|c| is_hiragana(c) || c == 'ー'),
                "{reading} is not a hiragana reading"
            );
            assert!(reading.chars().count() <= MAX_READING_CHARS, "{reading}");
            assert!(list.split_whitespace().count() > 0, "{reading} has nothing");
            for symbol in list.split_whitespace() {
                // A reading is never offered as its own symbol, and no
                // symbol is a control or private-use character.
                assert_ne!(symbol, *reading);
                assert!(
                    symbol
                        .chars()
                        .all(|c| !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c)),
                    "{reading}: {symbol:?}"
                );
            }
        }
        assert_eq!(readings().count(), SYMBOLS.len());
    }
}
