//! The little a frontend needs to know about kana without the engine.

/// Whether `c` is a hiragana letter (or the prolonged sound mark, which
/// readings contain).
pub fn is_hiragana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ' | 'ゝ' | 'ゞ' | 'ー')
}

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

/// What a string is made of, as far as grouping words into phrases cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Script {
    /// Only hiragana: most often a particle or an ending.
    Hiragana,
    /// Only punctuation and symbols.
    Punctuation,
    /// Anything else: kanji, katakana, letters, digits, or a mixture.
    Content,
}

pub(crate) fn script(text: &str) -> Script {
    if text.chars().all(is_hiragana) {
        Script::Hiragana
    } else if !text.chars().any(|c| c.is_alphanumeric()) {
        Script::Punctuation
    } else {
        Script::Content
    }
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
    fn scripts() {
        assert_eq!(script("です"), Script::Hiragana);
        assert_eq!(script("らーめん"), Script::Hiragana);
        assert_eq!(script("、"), Script::Punctuation);
        assert_eq!(script("「"), Script::Punctuation);
        assert_eq!(script("天気"), Script::Content);
        assert_eq!(script("食べ"), Script::Content);
        assert_eq!(script("ラーメン"), Script::Content);
        assert_eq!(script("A4"), Script::Content);
    }
}
