//! The input modes as macOS names them: the keys of
//! `ComponentInputModeDict` in the input method's `Info.plist`, which the
//! system shows in the input menu and passes to `setValue:forTag:`. They
//! are the system's own identifiers for these modes (`TextServices.h`),
//! so that the menu bar shows them as it shows the built-in ones.

use tsubame_frontend::InputMode;

/// ひらがな.
pub const HIRAGANA: &str = "com.apple.inputmethod.Japanese";
/// 全角カタカナ.
pub const KATAKANA: &str = "com.apple.inputmethod.Japanese.Katakana";
/// 半角カタカナ.
pub const HALF_KATAKANA: &str = "com.apple.inputmethod.Japanese.HalfWidthKana";
/// 全角英字.
pub const FULL_ALPHANUMERIC: &str = "com.apple.inputmethod.Japanese.FullWidthRoman";
/// 英字: direct input.
pub const DIRECT: &str = "com.apple.inputmethod.Roman";

/// Every mode, in the order of the input menu.
pub const ALL: [&str; 5] = [HIRAGANA, KATAKANA, HALF_KATAKANA, FULL_ALPHANUMERIC, DIRECT];

/// The mode identifier for the machine's state: direct input when Japanese
/// input is off or in its half-width alphanumeric mode, which macOS does
/// not tell apart.
pub fn id(open: bool, mode: InputMode) -> &'static str {
    if !open {
        return DIRECT;
    }
    match mode {
        InputMode::Hiragana => HIRAGANA,
        InputMode::FullKatakana => KATAKANA,
        InputMode::HalfKatakana => HALF_KATAKANA,
        InputMode::FullAlphanumeric => FULL_ALPHANUMERIC,
        InputMode::HalfAlphanumeric => DIRECT,
    }
}

/// What a mode identifier chooses: Japanese input in a mode, or direct
/// input (`Some(None)`). `None` for an identifier that is not one of
/// these.
pub fn parse(id: &str) -> Option<Option<InputMode>> {
    Some(match id {
        HIRAGANA => Some(InputMode::Hiragana),
        KATAKANA => Some(InputMode::FullKatakana),
        HALF_KATAKANA => Some(InputMode::HalfKatakana),
        FULL_ALPHANUMERIC => Some(InputMode::FullAlphanumeric),
        DIRECT => None,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_is_read_back_as_itself() {
        for id in ALL {
            let chosen = parse(id).expect("a known mode");
            let back = match chosen {
                Some(mode) => super::id(true, mode),
                None => super::id(false, InputMode::Hiragana),
            };
            assert_eq!(back, id);
        }
        assert_eq!(parse("com.apple.inputmethod.Kotoeri"), None);
        assert_eq!(id(true, InputMode::HalfAlphanumeric), DIRECT);
    }
}
