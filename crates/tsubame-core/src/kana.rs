//! Hiragana/katakana helpers.

/// Converts one katakana character to hiragana; other characters are returned
/// unchanged.
#[inline]
pub fn char_to_hiragana(c: char) -> char {
    match c {
        // ァ..=ヶ map onto ぁ..=ゖ; ヽ and ヾ onto ゝ and ゞ.
        '\u{30a1}'..='\u{30f6}' | '\u{30fd}' | '\u{30fe}' => {
            char::from_u32(c as u32 - 0x60).unwrap_or(c)
        }
        _ => c,
    }
}

/// Converts one hiragana character to katakana; other characters are returned
/// unchanged.
#[inline]
pub fn char_to_katakana(c: char) -> char {
    match c {
        '\u{3041}'..='\u{3096}' | '\u{309d}' | '\u{309e}' => {
            char::from_u32(c as u32 + 0x60).unwrap_or(c)
        }
        _ => c,
    }
}

/// True for hiragana letters (not the prolonged sound mark).
#[inline]
pub fn is_hiragana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | '\u{309d}' | '\u{309e}')
}

/// True for the CJK ideographs (kanji), including the extensions up to G and
/// the compatibility block; not for the iteration mark `々`, which only
/// stands for one.
#[inline]
pub fn is_kanji(c: char) -> bool {
    matches!(c,
        '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{20000}'..='\u{3134f}')
}

/// Converts every katakana character in `s` to hiragana.
pub fn to_hiragana(s: &str) -> String {
    s.chars().map(char_to_hiragana).collect()
}

/// Converts every hiragana character in `s` to katakana.
pub fn to_katakana(s: &str) -> String {
    s.chars().map(char_to_katakana).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kanji() {
        assert!(is_kanji('赤') && is_kanji('㐂') && is_kanji('𠮷'));
        assert!(!is_kanji('々') && !is_kanji('あ') && !is_kanji('ア') && !is_kanji('a'));
    }

    #[test]
    fn round_trips() {
        assert_eq!(
            to_hiragana("カタカナ、ヴァイオリンー"),
            "かたかな、ゔぁいおりんー"
        );
        assert_eq!(
            to_katakana("ひらがな、ゔぁいおりんー"),
            "ヒラガナ、ヴァイオリンー"
        );
        assert_eq!(to_hiragana("漢字abcひらがな"), "漢字abcひらがな");
        assert_eq!(to_katakana("ゝゞ"), "ヽヾ");
        assert_eq!(to_hiragana("ヵヶ"), "ゕゖ");
    }

    #[test]
    fn classifies_hiragana() {
        assert!(is_hiragana('あ'));
        assert!(is_hiragana('ゔ'));
        assert!(!is_hiragana('ー'));
        assert!(!is_hiragana('ア'));
        assert!(!is_hiragana('a'));
    }
}
