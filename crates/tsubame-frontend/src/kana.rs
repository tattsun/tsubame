//! The little a frontend needs to know about kana and character widths
//! without the engine: what the function keys F6 to F10 write.

/// Writes the hiragana in `text` as katakana; everything else is kept.
pub fn to_katakana(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            // The two blocks are laid out identically, 0x60 apart.
            'ぁ'..='ゖ' | 'ゝ' | 'ゞ' => char::from_u32(c as u32 + 0x60).unwrap_or(c),
            other => other,
        })
        .collect()
}

/// Full-width katakana and punctuation that have a half-width form of one
/// character, in the same order as [`HALF`].
const FULL: &str = "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン\
                    ァィゥェォャュョッー、。「」・゛゜";
const HALF: &str = "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜｦﾝ\
                    ｧｨｩｪｫｬｭｮｯｰ､｡｢｣･ﾞﾟ";

/// Katakana with a voiced sound mark, and what they are without it, in the
/// same order.
const VOICED: &str = "ガギグゲゴザジズゼゾダヂヅデドバビブベボヴ";
const UNVOICED: &str = "カキクケコサシスセソタチツテトハヒフヘホウ";
const SEMI_VOICED: &str = "パピプペポ";
const UNSEMI_VOICED: &str = "ハヒフヘホ";

fn pair(from: &str, to: &str, c: char) -> Option<char> {
    from.chars()
        .position(|candidate| candidate == c)
        .and_then(|index| to.chars().nth(index))
}

/// Writes kana and full-width characters in `text` in their half-width
/// forms (half-width katakana for kana of either kind); what has no
/// half-width form is kept.
pub fn to_half_width(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in to_katakana(text).chars() {
        if let Some(half) = pair(FULL, HALF, c) {
            out.push(half);
        } else if let Some(base) = pair(VOICED, UNVOICED, c) {
            out.extend(pair(FULL, HALF, base));
            out.push('ﾞ');
        } else if let Some(base) = pair(SEMI_VOICED, UNSEMI_VOICED, c) {
            out.extend(pair(FULL, HALF, base));
            out.push('ﾟ');
        } else {
            out.push(match c {
                // Full-width ASCII is the ASCII block moved by 0xFEE0.
                '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
                '\u{3000}' => ' ',
                other => other,
            });
        }
    }
    out
}

/// Writes the ASCII characters in `text` in their full-width forms;
/// everything else is kept.
pub fn to_full_width_ascii(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '!'..='~' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
            ' ' => '\u{3000}',
            other => other,
        })
        .collect()
}

/// The spellings the alphanumeric keys (F9, F10) step through for typed
/// keys: as typed, all capitals, first letter capital. Spellings that
/// would repeat an earlier one are left out, so keys without letters have
/// one spelling.
pub fn letter_cases(keys: &str) -> Vec<String> {
    let mut capitalized = String::with_capacity(keys.len());
    let mut first = true;
    for c in keys.chars() {
        if first && c.is_ascii_alphabetic() {
            capitalized.push(c.to_ascii_uppercase());
            first = false;
        } else {
            capitalized.push(c.to_ascii_lowercase());
        }
    }
    let mut cases = vec![keys.to_string()];
    for case in [keys.to_ascii_uppercase(), capitalized] {
        if !cases.contains(&case) {
            cases.push(case);
        }
    }
    cases
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn katakana() {
        assert_eq!(to_katakana("にほんご"), "ニホンゴ");
        assert_eq!(to_katakana("らーめん、たべる!"), "ラーメン、タベル!");
        assert_eq!(to_katakana("ゔぁゞ"), "ヴァヾ");
        assert_eq!(to_katakana("漢字abc"), "漢字abc");
    }

    #[test]
    fn the_width_tables_line_up() {
        assert_eq!(FULL.chars().count(), HALF.chars().count());
        assert_eq!(VOICED.chars().count(), UNVOICED.chars().count());
        assert_eq!(SEMI_VOICED.chars().count(), UNSEMI_VOICED.chars().count());
        // Every base of a voiced kana has a half-width form.
        for c in UNVOICED.chars().chain(UNSEMI_VOICED.chars()) {
            assert!(pair(FULL, HALF, c).is_some(), "{c}");
        }
        // A half-width form is the full-width one moved into the half-width
        // block; spot-check both ends and the middle.
        assert_eq!(pair(FULL, HALF, 'ア'), Some('ｱ'));
        assert_eq!(pair(FULL, HALF, 'ン'), Some('ﾝ'));
        assert_eq!(pair(FULL, HALF, 'ッ'), Some('ｯ'));
        assert_eq!(pair(FULL, HALF, '゜'), Some('ﾟ'));
    }

    #[test]
    fn half_width() {
        assert_eq!(to_half_width("ねこ"), "ﾈｺ");
        assert_eq!(to_half_width("がっこう、ぱーてぃー。"), "ｶﾞｯｺｳ､ﾊﾟｰﾃｨｰ｡");
        assert_eq!(to_half_width("ヴァイオリン"), "ｳﾞｧｲｵﾘﾝ");
        assert_eq!(to_half_width("ＡＢＣ　１２３！"), "ABC 123!");
        // Nothing to narrow: kept.
        assert_eq!(to_half_width("漢字abcｱ"), "漢字abcｱ");
    }

    #[test]
    fn full_width_ascii() {
        assert_eq!(to_full_width_ascii("neko 1!~"), "ｎｅｋｏ\u{3000}１！～");
        assert_eq!(to_full_width_ascii("ねこ"), "ねこ");
        assert_eq!(to_half_width(&to_full_width_ascii("Neko-1")), "Neko-1");
    }

    #[test]
    fn cases() {
        assert_eq!(letter_cases("neko"), ["neko", "NEKO", "Neko"]);
        assert_eq!(letter_cases("Neko"), ["Neko", "NEKO"]);
        assert_eq!(letter_cases("NEKO"), ["NEKO", "Neko"]);
        assert_eq!(letter_cases("1ne"), ["1ne", "1NE", "1Ne"]);
        assert_eq!(letter_cases("123"), ["123"]);
        assert_eq!(letter_cases(""), [""]);
    }
}
