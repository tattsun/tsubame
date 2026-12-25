//! Input modes: what typing produces while Japanese input is on.
//!
//! There are five, the same as in Microsoft IME, each with a character that
//! stands for it in the indicator: あ (hiragana), カ (katakana), ｶ
//! (half-width katakana), Ａ (full-width alphanumeric) and A (half-width
//! alphanumeric, which is Japanese input off).
//!
//! * In the three kana modes keys type romaji (or, in kana input, the kana
//!   on them: [`crate::kana_input`]) and the composition is shown, and
//!   committed by Enter, in that kind of kana. Conversion (Space) is the
//!   same in all three: it converts the reading.
//! * In full-width alphanumeric mode keys go into the composition as they
//!   are typed and are shown full-width; Enter commits them so.
//! * Half-width alphanumeric is direct input: keys reach the application as
//!   they are. Switching to it is switching Japanese input off, and
//!   switching on again comes back to the mode that was on before.
//!
//! A mode switched in the middle of a composition applies to all of it:
//! `kyou` and then the katakana key shows キョウ. Switching to half-width
//! alphanumeric commits the composition first, as switching off does.

use crate::kana::{to_full_width_ascii, to_half_width, to_katakana};

/// What typing produces while Japanese input is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InputMode {
    /// ひらがな: romaji typed as hiragana (あ).
    #[default]
    Hiragana,
    /// 全角カタカナ: romaji typed as katakana (カ).
    FullKatakana,
    /// 半角カタカナ: romaji typed as half-width katakana (ｶ).
    HalfKatakana,
    /// 全角英数: keys as typed, full-width (Ａ).
    FullAlphanumeric,
    /// 半角英数: direct input (A).
    HalfAlphanumeric,
}

impl InputMode {
    /// Every mode, in the order Microsoft IME lists them.
    pub const ALL: [InputMode; 5] = [
        InputMode::Hiragana,
        InputMode::FullKatakana,
        InputMode::HalfKatakana,
        InputMode::FullAlphanumeric,
        InputMode::HalfAlphanumeric,
    ];

    /// Whether typing composes kana in this mode.
    pub fn is_kana(self) -> bool {
        matches!(
            self,
            InputMode::Hiragana | InputMode::FullKatakana | InputMode::HalfKatakana
        )
    }

    /// The text of a composition as this mode shows it, and as Enter
    /// commits it.
    pub fn show(self, text: &str) -> String {
        match self {
            InputMode::Hiragana | InputMode::HalfAlphanumeric => text.to_string(),
            InputMode::FullKatakana => to_katakana(text),
            InputMode::HalfKatakana => to_half_width(text),
            InputMode::FullAlphanumeric => to_full_width_ascii(text),
        }
    }

    /// The next of the three kana modes, after this one (hiragana after a
    /// mode that is not one of them).
    pub fn next_kana(self) -> InputMode {
        match self {
            InputMode::Hiragana => InputMode::FullKatakana,
            InputMode::FullKatakana => InputMode::HalfKatakana,
            _ => InputMode::Hiragana,
        }
    }

    /// The mode's name in Japanese, as Microsoft IME's menu names it.
    pub fn label(self) -> &'static str {
        match self {
            InputMode::Hiragana => "ひらがな",
            InputMode::FullKatakana => "全角カタカナ",
            InputMode::HalfKatakana => "半角カタカナ",
            InputMode::FullAlphanumeric => "全角英数",
            InputMode::HalfAlphanumeric => "半角英数",
        }
    }

    /// The character the indicator shows for the mode.
    pub fn glyph(self) -> &'static str {
        match self {
            InputMode::Hiragana => "あ",
            InputMode::FullKatakana => "カ",
            InputMode::HalfKatakana => "ｶ",
            InputMode::FullAlphanumeric => "Ａ",
            InputMode::HalfAlphanumeric => "A",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_shows_a_composition_its_way() {
        let typed = "きょうは12がつ";
        assert_eq!(InputMode::Hiragana.show(typed), typed);
        assert_eq!(InputMode::FullKatakana.show(typed), "キョウハ12ガツ");
        assert_eq!(InputMode::HalfKatakana.show(typed), "ｷｮｳﾊ12ｶﾞﾂ");
        assert_eq!(InputMode::FullAlphanumeric.show("Win11?"), "Ｗｉｎ１１？");
        // The full-width digits of a kana composition become half-width
        // with the kana.
        assert_eq!(InputMode::HalfKatakana.show("１２"), "12");
    }

    #[test]
    fn the_kana_modes_go_round() {
        let mut mode = InputMode::FullAlphanumeric;
        let mut seen = Vec::new();
        for _ in 0..4 {
            mode = mode.next_kana();
            seen.push(mode);
        }
        assert_eq!(
            seen,
            [
                InputMode::Hiragana,
                InputMode::FullKatakana,
                InputMode::HalfKatakana,
                InputMode::Hiragana
            ]
        );
        assert!(InputMode::ALL.iter().filter(|m| m.is_kana()).count() == 3);
    }
}
