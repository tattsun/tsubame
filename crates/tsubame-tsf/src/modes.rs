//! The input mode as the system's mode compartments hold it.
//!
//! Windows keeps a thread's input mode in two compartments: whether the
//! input method is on (`GUID_COMPARTMENT_KEYBOARD_OPENCLOSE`) and what it
//! types when on (`GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION`, the
//! `TF_CONVERSIONMODE_*` bits, the same as `IME_CMODE_*`). Applications
//! and the system read and write them (a form field that wants
//! alphanumeric input, the mode menu of the taskbar), so tsubame keeps its
//! mode there in the bits Microsoft IME uses:
//!
//! | mode | bits | value |
//! |---|---|---|
//! | ひらがな | NATIVE, FULLSHAPE, ROMAN | 0x19 |
//! | 全角カタカナ | NATIVE, KATAKANA, FULLSHAPE, ROMAN | 0x1B |
//! | 半角カタカナ | NATIVE, KATAKANA, ROMAN | 0x13 |
//! | 全角英数 | FULLSHAPE, ROMAN | 0x18 |
//! | 半角英数 | ROMAN | 0x10 |
//!
//! `ROMAN` says that kana are typed in romaji: with kana input (the
//! `input.method` setting) it is cleared, as Google Japanese Input clears
//! it (`win32/base/conversion_mode_util.cc`). It is written, never read:
//! whether keys type romaji or kana is the user's setting, and an
//! application that sets the mode without the bit does not switch it, as
//! Google Japanese Input ignores the bit ("the same as MS-IME 98 or later",
//! its source says). Bits tsubame does not use (`CHARCODE`,
//! `SOFTKEYBOARD`, `NOCONVERSION`, …) are kept as they are.
//!
//! Half-width alphanumeric is direct input for tsubame: the compartments
//! saying "on, half-width alphanumeric" are taken as "off".

use tsubame_frontend::InputMode;

/// `TF_CONVERSIONMODE_NATIVE`: kana, not alphanumeric.
pub const NATIVE: u32 = 0x1;
/// `TF_CONVERSIONMODE_KATAKANA`.
pub const KATAKANA: u32 = 0x2;
/// `TF_CONVERSIONMODE_FULLSHAPE`: full-width.
pub const FULLSHAPE: u32 = 0x8;
/// `TF_CONVERSIONMODE_ROMAN`: kana are typed in romaji.
pub const ROMAN: u32 = 0x10;

/// The bits that say which mode it is.
const MODE_BITS: u32 = NATIVE | KATAKANA | FULLSHAPE | ROMAN;

/// The conversion-mode bits of a mode.
pub fn bits_of(mode: InputMode) -> u32 {
    match mode {
        InputMode::Hiragana => NATIVE | FULLSHAPE | ROMAN,
        InputMode::FullKatakana => NATIVE | KATAKANA | FULLSHAPE | ROMAN,
        InputMode::HalfKatakana => NATIVE | KATAKANA | ROMAN,
        InputMode::FullAlphanumeric => FULLSHAPE | ROMAN,
        InputMode::HalfAlphanumeric => ROMAN,
    }
}

/// The mode conversion-mode bits stand for. There is no half-width
/// hiragana: hiragana without FULLSHAPE is hiragana.
pub fn mode_of_bits(bits: u32) -> InputMode {
    match (
        bits & NATIVE != 0,
        bits & KATAKANA != 0,
        bits & FULLSHAPE != 0,
    ) {
        (true, false, _) => InputMode::Hiragana,
        (true, true, true) => InputMode::FullKatakana,
        (true, true, false) => InputMode::HalfKatakana,
        (false, _, true) => InputMode::FullAlphanumeric,
        (false, _, false) => InputMode::HalfAlphanumeric,
    }
}

/// `current` with the bits of `mode`, and `ROMAN` cleared for kana input;
/// the bits tsubame does not use stay.
pub fn with_mode(current: u32, mode: InputMode, kana_input: bool) -> u32 {
    let bits = if kana_input {
        bits_of(mode) & !ROMAN
    } else {
        bits_of(mode)
    };
    current & !MODE_BITS | bits
}

/// What the two compartments say: `Some(None)` for direct input,
/// `Some(Some(mode))` for Japanese input in a mode other than half-width
/// alphanumeric, `None` if the open compartment was never set. A
/// conversion compartment that was never set means hiragana.
pub fn from_compartments(open: Option<i32>, conversion: Option<i32>) -> Option<Option<InputMode>> {
    let open = open? != 0;
    let mode = conversion.map_or(InputMode::Hiragana, |bits| mode_of_bits(bits as u32));
    Some((open && mode != InputMode::HalfAlphanumeric).then_some(mode))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mode_reads_back() {
        let values: Vec<u32> = InputMode::ALL.into_iter().map(bits_of).collect();
        assert_eq!(values, [0x19, 0x1b, 0x13, 0x18, 0x10]);
        for mode in InputMode::ALL {
            assert_eq!(mode_of_bits(bits_of(mode)), mode);
            // Kana input (no ROMAN) and other bits do not change the mode.
            assert_eq!(mode_of_bits(bits_of(mode) & !ROMAN | 0x20 | 0x100), mode);
        }
        assert_eq!(mode_of_bits(NATIVE), InputMode::Hiragana);
        assert_eq!(mode_of_bits(0), InputMode::HalfAlphanumeric);
    }

    #[test]
    fn other_bits_are_kept() {
        // CHARCODE and NOCONVERSION, set by someone else.
        let other = 0x20 | 0x100;
        assert_eq!(
            with_mode(other | 0x19, InputMode::FullKatakana, false),
            other | 0x1b
        );
        assert_eq!(with_mode(0x1b, InputMode::HalfAlphanumeric, false), 0x10);
        // Kana input: the same without ROMAN.
        assert_eq!(
            with_mode(other | 0x19, InputMode::FullKatakana, true),
            other | 0x0b
        );
        assert_eq!(with_mode(0x1b, InputMode::Hiragana, true), 0x09);
    }

    #[test]
    fn the_compartments_say_on_or_off() {
        assert_eq!(from_compartments(None, Some(0x19)), None);
        assert_eq!(from_compartments(Some(0), Some(0x19)), Some(None));
        assert_eq!(
            from_compartments(Some(1), None),
            Some(Some(InputMode::Hiragana))
        );
        assert_eq!(
            from_compartments(Some(1), Some(0x1b)),
            Some(Some(InputMode::FullKatakana))
        );
        assert_eq!(
            from_compartments(Some(1), Some(0x18)),
            Some(Some(InputMode::FullAlphanumeric))
        );
        // On, but half-width alphanumeric: direct input.
        assert_eq!(from_compartments(Some(1), Some(0x10)), Some(None));
        assert_eq!(from_compartments(Some(1), Some(0)), Some(None));
    }
}
