//! Kana input: the keys type the kana printed on a Japanese keyboard (the
//! JIS kana layout, JIS X 6002) instead of spelling kana in romaji.
//!
//! What a key types is the keyboard layout's to say. A Japanese layout
//! produces a key's kana, as half-width katakana, when the kana lock is on;
//! the text service asks it that way whatever the lock's real state, as
//! Google Japanese Input does (`win32/base/keyevent_handler.cc`), and
//! [`from_layout`] makes hiragana of the answer. That is how the ろ key and
//! the ¥ key are told apart: a Japanese layout gives them the same
//! character without the lock (`\`) and different kana with it (`ろ`, `ー`).
//!
//! A layout without kana (US English, for one) answers with its usual
//! character. Then the key's place on the keyboard decides
//! ([`at_position`], by scan code): the key where a Japanese keyboard has a
//! kana types it, so that a kana typist's fingers find the same kana. A
//! keyboard without the ろ and ¥ keys (a US keyboard has neither) cannot
//! type those two kana this way.
//!
//! The sound marks (`゛` `゜`) are typed as they are; the engine joins
//! them to the kana before them (`か` `゛` → `が`).

/// The kana a key types in kana input. `layout` is what the keyboard
/// layout produced for it with the kana lock on (and Ctrl and Alt up),
/// `scan` and `extended` say where the key is, `shift` whether Shift is
/// held. `None`: the key types no kana, and is what it is without kana
/// input (a digit on the number pad, for example).
pub fn typed(layout: Option<char>, scan: u32, extended: bool, shift: bool) -> Option<char> {
    if let Some(kana) = layout.and_then(from_layout) {
        return Some(kana);
    }
    if extended {
        // The number pad's `/` and Enter share scan codes with keys of the
        // main block; no kana is on them.
        return None;
    }
    at_position(scan, shift)
}

/// The full-width forms of the half-width katakana block, U+FF61 to
/// U+FF9F, in its order: what a Japanese layout produces with the kana
/// lock, and what kana input types for it.
const FULL: &str = "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノ\
                    ハヒフヘホマミムメモヤユヨラリルレロワン゛゜";

/// The hiragana (or the full-width punctuation mark or sound mark) for a
/// character a keyboard layout produced with the kana lock on. `None` for
/// anything that is not half-width katakana.
pub fn from_layout(c: char) -> Option<char> {
    if !('\u{FF61}'..='\u{FF9F}').contains(&c) {
        return None;
    }
    let index = (c as u32 - 0xFF61) as usize;
    let full = FULL.chars().nth(index)?;
    Some(match full {
        // The katakana and hiragana blocks are laid out alike, 0x60 apart.
        'ァ'..='ヶ' => char::from_u32(full as u32 - 0x60).unwrap_or(full),
        other => other,
    })
}

/// The JIS kana layout by scan code (scan code set 1, as Windows reports
/// it): the kana without Shift and with it. The keys without a Shift form
/// type the same kana either way.
const POSITIONS: [(u32, char, char); 48] = [
    // The digit row, then - ^ and the ¥ key.
    (0x02, 'ぬ', 'ぬ'),
    (0x03, 'ふ', 'ふ'),
    (0x04, 'あ', 'ぁ'),
    (0x05, 'う', 'ぅ'),
    (0x06, 'え', 'ぇ'),
    (0x07, 'お', 'ぉ'),
    (0x08, 'や', 'ゃ'),
    (0x09, 'ゆ', 'ゅ'),
    (0x0A, 'よ', 'ょ'),
    (0x0B, 'わ', 'を'),
    (0x0C, 'ほ', 'ほ'),
    (0x0D, 'へ', 'へ'),
    (0x7D, 'ー', 'ー'),
    // Q to P, then @ and [.
    (0x10, 'た', 'た'),
    (0x11, 'て', 'て'),
    (0x12, 'い', 'ぃ'),
    (0x13, 'す', 'す'),
    (0x14, 'か', 'か'),
    (0x15, 'ん', 'ん'),
    (0x16, 'な', 'な'),
    (0x17, 'に', 'に'),
    (0x18, 'ら', 'ら'),
    (0x19, 'せ', 'せ'),
    (0x1A, '゛', '゛'),
    (0x1B, '゜', '「'),
    // A to L, then ; : and ].
    (0x1E, 'ち', 'ち'),
    (0x1F, 'と', 'と'),
    (0x20, 'し', 'し'),
    (0x21, 'は', 'は'),
    (0x22, 'き', 'き'),
    (0x23, 'く', 'く'),
    (0x24, 'ま', 'ま'),
    (0x25, 'の', 'の'),
    (0x26, 'り', 'り'),
    (0x27, 'れ', 'れ'),
    (0x28, 'け', 'け'),
    (0x2B, 'む', '」'),
    // Z to M, then , . / and the ろ key.
    (0x2C, 'つ', 'っ'),
    (0x2D, 'さ', 'さ'),
    (0x2E, 'そ', 'そ'),
    (0x2F, 'ひ', 'ひ'),
    (0x30, 'こ', 'こ'),
    (0x31, 'み', 'み'),
    (0x32, 'も', 'も'),
    (0x33, 'ね', '、'),
    (0x34, 'る', '。'),
    (0x35, 'め', '・'),
    (0x73, 'ろ', 'ろ'),
];

/// The kana on the key with this scan code on a Japanese keyboard.
pub fn at_position(scan: u32, shift: bool) -> Option<char> {
    POSITIONS
        .iter()
        .find(|(code, _, _)| *code == scan)
        .map(|&(_, plain, shifted)| if shift { shifted } else { plain })
}

/// Every scan code [`at_position`] knows, for comparing the table with a
/// keyboard layout (the Windows test probe does).
pub fn positions() -> impl Iterator<Item = u32> {
    POSITIONS.iter().map(|(code, _, _)| *code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The half-width katakana block, in order.
    const HALF: &str = "｡｢｣､･ｦｧｨｩｪｫｬｭｮｯｰｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝﾞﾟ";

    #[test]
    fn the_layout_says_first() {
        // A Japanese layout with the kana lock: half-width katakana.
        assert_eq!(typed(Some('ｶ'), 0x14, false, false), Some('か'));
        assert_eq!(typed(Some('ﾛ'), 0x73, false, false), Some('ろ'));
        assert_eq!(typed(Some('ｰ'), 0x7D, false, false), Some('ー'));
        assert_eq!(typed(Some('ﾞ'), 0x1A, false, false), Some('゛'));
        assert_eq!(typed(Some('ﾟ'), 0x1B, false, false), Some('゜'));
        assert_eq!(typed(Some('｢'), 0x1B, false, true), Some('「'));
        assert_eq!(typed(Some('ｧ'), 0x04, false, true), Some('ぁ'));
        assert_eq!(typed(Some('ｦ'), 0x0B, false, true), Some('を'));
        assert_eq!(typed(Some('､'), 0x33, false, true), Some('、'));
        assert_eq!(typed(Some('･'), 0x35, false, true), Some('・'));
        // What the layout says wins over the position.
        assert_eq!(typed(Some('ﾀ'), 0x14, false, false), Some('た'));
    }

    #[test]
    fn a_layout_without_kana_goes_by_position() {
        // US English: the key labelled A types ち, as on a Japanese
        // keyboard.
        assert_eq!(typed(Some('a'), 0x1E, false, false), Some('ち'));
        assert_eq!(typed(Some('#'), 0x04, false, true), Some('ぁ'));
        // US `[` is where a Japanese keyboard has @: the voiced mark.
        assert_eq!(typed(Some('['), 0x1A, false, false), Some('゛'));
        // US `\` is where a Japanese keyboard has ]: む.
        assert_eq!(typed(Some('\\'), 0x2B, false, false), Some('む'));
        // A key with nothing produced still has its place.
        assert_eq!(typed(None, 0x73, false, false), Some('ろ'));
        // The number pad has no kana: its `/` is an extended key with the
        // scan code of the main block's `/`, and its digits have scan codes
        // of their own.
        assert_eq!(typed(Some('/'), 0x35, true, false), None);
        assert_eq!(typed(Some('1'), 0x4F, false, false), None);
        // Nor have the space bar and the keys around the letters.
        assert_eq!(typed(Some(' '), 0x39, false, false), None);
        assert_eq!(typed(Some('`'), 0x29, false, false), None);
    }

    #[test]
    fn the_half_width_block_is_complete() {
        assert_eq!(FULL.chars().count(), HALF.chars().count());
        for (offset, half) in HALF.chars().enumerate() {
            assert_eq!(half as u32, 0xFF61 + offset as u32, "{half}");
            let kana = from_layout(half).unwrap();
            assert!(!kana.is_ascii() && kana.len_utf16() == 1, "{half}");
            // Hiragana, or one of the marks that are neither.
            assert!(
                ('ぁ'..='ゖ').contains(&kana) || "。「」、・ー゛゜".contains(kana),
                "{half} gave {kana}"
            );
        }
        assert_eq!(from_layout('ｱ'), Some('あ'));
        assert_eq!(from_layout('ﾝ'), Some('ん'));
        assert_eq!(from_layout('a'), None);
        assert_eq!(from_layout('あ'), None);
        assert_eq!(from_layout('\u{FFA0}'), None);
    }

    #[test]
    fn the_positions_are_the_kana_layout() {
        let mut seen = std::collections::HashSet::new();
        for &(code, plain, shifted) in &POSITIONS {
            assert!(seen.insert(code), "{code:#x} twice");
            // Every kana of the layout is one the layout table above has a
            // half-width form for, so a Japanese layout can agree.
            for kana in [plain, shifted] {
                assert!(
                    HALF.chars().any(|half| from_layout(half) == Some(kana)),
                    "{kana}"
                );
            }
        }
        // Each of the 46 kana of the gojūon table and ー, ゛, ゜ is on a key
        // of its own (ゐ and ゑ are not on the layout).
        let plain: std::collections::HashSet<char> =
            POSITIONS.iter().map(|&(_, plain, _)| plain).collect();
        assert_eq!(plain.len(), POSITIONS.len());
        for kana in "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわん"
            .chars()
        {
            assert!(plain.contains(&kana), "{kana}");
        }
        assert_eq!(positions().count(), POSITIONS.len());
    }
}
