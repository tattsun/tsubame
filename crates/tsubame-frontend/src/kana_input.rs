//! Kana input: the keys type the kana printed on a Japanese keyboard (the
//! JIS kana layout, JIS X 6002) instead of spelling kana in romaji.
//!
//! On Windows, what a key types is the keyboard layout's to say. A Japanese
//! layout produces a key's kana, as half-width katakana, when the kana lock
//! is on; the text service asks it that way whatever the lock's real state,
//! and [`from_layout`] makes hiragana of the answer. That is how the ろ key
//! and the ¥ key are told apart: a Japanese layout gives them the same
//! character without the lock (`\`) and different kana with it (`ろ`, `ー`).
//! On macOS the key's place alone decides ([`Arrangement::kana`]).
//!
//! Windows' Japanese layout has two arrangements of the kana, one for each
//! kind of keyboard it can be set to ([`Arrangement`]): the JIS one for a
//! Japanese keyboard (106/109 keys) and one for a 101/102-key keyboard,
//! which has neither the ろ key nor the ¥ key. There ろ is on the key left
//! of `1`, ー is Shift+ほ, and 「 」 are Shift+゛ and Shift+゜. Both are
//! taken from Microsoft's sources of the two layouts
//! (`input/layout/fe_kbds/jpn/106/kbd106.c` and `101/kbd101.c` in the
//! [Windows driver samples](https://github.com/microsoft/Windows-driver-samples);
//! notice and licence in `THIRD_PARTY_NOTICES`, "Microsoft's Japanese
//! keyboard layouts"), and the probe of the Windows text service compares
//! the one in use with the layout itself.
//!
//! A layout without kana (US English, for one) answers with its usual
//! character. Then the key's place on the keyboard decides
//! ([`at_position`], by scan code), as the 101/102-key arrangement places
//! the kana, since such a layout is most likely on such a keyboard; and
//! the ろ and ¥ keys of a Japanese keyboard, if there are any, type ろ and
//! ー.
//!
//! The sound marks (`゛` `゜`) are typed as they are; the engine joins
//! them to the kana before them (`か` `゛` → `が`). While keys wait for an
//! engine that is not there, the state machine joins them the same way
//! for what it shows ([`with_sound_mark`]).

/// Kana that take the voiced sound mark (`゛`), and what they become with
/// it, in the same order; then the same for the semi-voiced mark (`゜`).
/// The engine's composer has the same lists (`tsubame-core`'s `romaji.rs`;
/// a test compares the two).
const UNVOICED: &str = "かきくけこさしすせそたちつてとはひふへほうゝ\
                        カキクケコサシスセソタチツテトハヒフヘホウヽ";
const VOICED: &str = "がぎぐげござじずぜぞだぢづでどばびぶべぼゔゞ\
                      ガギグゲゴザジズゼゾダヂヅデドバビブベボヴヾ";
const UNSEMI_VOICED: &str = "はひふへほハヒフヘホ";
const SEMI_VOICED: &str = "ぱぴぷぺぽパピプペポ";

/// Whether `c` is a sound mark (`゛` or `゜`, or their half-width forms).
pub fn is_sound_mark(c: char) -> bool {
    matches!(c, '゛' | '゜' | 'ﾞ' | 'ﾟ')
}

/// `kana` with the sound mark `mark` joined to it, as the engine joins
/// them (`か` `゛` → `が`), if it takes it.
pub fn with_sound_mark(kana: char, mark: char) -> Option<char> {
    let (from, to) = match mark {
        '゛' | 'ﾞ' => (UNVOICED, VOICED),
        '゜' | 'ﾟ' => (UNSEMI_VOICED, SEMI_VOICED),
        _ => return None,
    };
    let index = from.chars().position(|c| c == kana)?;
    to.chars().nth(index)
}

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

// The kana columns of the two tables below, `JIS` and `US`, are taken from
// Microsoft's Windows driver samples. That part of this file is under the
// Microsoft Public License (MS-PL), whose text is in THIRD_PARTY_NOTICES,
// "Microsoft's Japanese keyboard layouts".

/// An arrangement of the kana on the keys: by scan code (scan code set 1,
/// as Windows reports it), the kana without Shift and with it. A key
/// without a Shift form types the same kana either way.
type Keys = [(u32, char, char); 48];

/// The JIS kana layout, as Windows' Japanese layout has it for a Japanese
/// keyboard (`kbd106.c`).
const JIS: Keys = [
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

/// The kana as Windows' Japanese layout has them for a 101/102-key
/// keyboard (`kbd101.c`): the same places, but for the keys that keyboard
/// lacks or has elsewhere.
const US: Keys = [
    // The key left of 1, the digit row, then - and =.
    (0x29, 'ろ', 'ろ'),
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
    (0x0C, 'ほ', 'ー'),
    (0x0D, 'へ', 'へ'),
    // Q to P, then [ and ].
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
    (0x1A, '゛', '「'),
    (0x1B, '゜', '」'),
    // A to L, then ; ' and \.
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
    (0x2B, 'む', 'む'),
    // The key right of the left Shift on a 102-key keyboard, Z to M,
    // then , . and /.
    (0x56, 'む', 'む'),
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
];

/// An arrangement of the kana of Windows' Japanese layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrangement {
    /// For a Japanese keyboard (106/109 keys).
    Jis,
    /// For a 101/102-key keyboard.
    Us,
}

impl Arrangement {
    /// Every key of the arrangement: its scan code, and its kana without
    /// Shift and with it.
    pub fn keys(self) -> impl Iterator<Item = (u32, char, char)> {
        match self {
            Arrangement::Jis => JIS.iter(),
            Arrangement::Us => US.iter(),
        }
        .copied()
    }

    /// The kana on the key with this scan code.
    pub fn kana(self, scan: u32, shift: bool) -> Option<char> {
        self.keys()
            .find(|&(code, _, _)| code == scan)
            .map(|(_, plain, shifted)| if shift { shifted } else { plain })
    }
}

/// The kana a key types with a layout that has none: the 101/102-key
/// arrangement, and on the two keys only a Japanese keyboard has, their
/// kana.
pub fn at_position(scan: u32, shift: bool) -> Option<char> {
    Arrangement::Us
        .kana(scan, shift)
        .or_else(|| Arrangement::Jis.kana(scan, shift))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The state machine shows marks joined the way the engine's composer
    /// joins them: for every kana and mark, what one makes the other does.
    #[test]
    fn sound_marks_join_as_the_engine_joins_them() {
        let kana = (0x3041..=0x30ff).filter_map(char::from_u32);
        for base in kana {
            for mark in ['゛', '゜', 'ﾞ', 'ﾟ'] {
                let mut composer = tsubame_core::Composer::new();
                composer.push(base);
                composer.push(mark);
                let engine = composer.kana().to_string();
                let here = match with_sound_mark(base, mark) {
                    Some(joined) => joined.to_string(),
                    None => engine.clone(),
                };
                assert_eq!(here, engine, "{base} {mark}");
                assert_eq!(
                    with_sound_mark(base, mark).is_some(),
                    count_chars(&engine) == 1 && is_sound_mark(mark),
                    "{base} {mark}"
                );
            }
        }
    }

    fn count_chars(text: &str) -> usize {
        text.chars().count()
    }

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
        // Nor has the space bar.
        assert_eq!(typed(Some(' '), 0x39, false, false), None);
        // The keys a 101/102-key keyboard lacks or has elsewhere are as
        // Windows has them on one: ろ left of 1, ー on Shift+ほ, the
        // brackets on Shift+゛ and Shift+゜.
        assert_eq!(typed(Some('`'), 0x29, false, false), Some('ろ'));
        assert_eq!(typed(Some('_'), 0x0C, false, true), Some('ー'));
        assert_eq!(typed(Some('{'), 0x1A, false, true), Some('「'));
        assert_eq!(typed(Some('}'), 0x1B, false, true), Some('」'));
        assert_eq!(typed(Some('|'), 0x2B, false, true), Some('む'));
        assert_eq!(typed(Some('\\'), 0x56, false, false), Some('む'));
        // And the two keys only a Japanese keyboard has, as there.
        assert_eq!(typed(Some('\\'), 0x7D, false, false), Some('ー'));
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
    fn the_arrangements_are_the_kana_layout() {
        for arrangement in [Arrangement::Jis, Arrangement::Us] {
            let mut seen = std::collections::HashSet::new();
            for (code, plain, shifted) in arrangement.keys() {
                assert!(seen.insert(code), "{code:#x} twice");
                // Every kana of an arrangement is one the layout has a
                // half-width form for, so that the layout can agree.
                for kana in [plain, shifted] {
                    assert!(
                        HALF.chars().any(|half| from_layout(half) == Some(kana)),
                        "{kana}"
                    );
                }
            }
            // Each of the 46 kana of the gojūon table (ゐ and ゑ are not
            // on the layout) and the sound marks are on a key of their own.
            let plain: std::collections::HashSet<char> =
                arrangement.keys().map(|(_, plain, _)| plain).collect();
            for kana in "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわん゛゜"
                .chars()
            {
                assert!(plain.contains(&kana), "{arrangement:?} {kana}");
            }
            // ー and the brackets have a key, with Shift or without.
            for kana in "ー「」、。・".chars() {
                assert!(
                    arrangement.keys().any(|(_, p, s)| p == kana || s == kana),
                    "{arrangement:?} {kana}"
                );
            }
        }
        // Where the two differ: what a 101/102-key keyboard lacks or has
        // elsewhere.
        let differ: Vec<(u32, bool)> = (0..0x80)
            .flat_map(|code| [(code, false), (code, true)])
            .filter(|&(code, shift)| {
                Arrangement::Jis.kana(code, shift) != Arrangement::Us.kana(code, shift)
            })
            .collect();
        assert_eq!(
            differ,
            [
                (0x0C, true),
                (0x1A, true),
                (0x1B, true),
                (0x29, false),
                (0x29, true),
                (0x2B, true),
                (0x56, false),
                (0x56, true),
                (0x73, false),
                (0x73, true),
                (0x7D, false),
                (0x7D, true),
            ]
        );
    }
}
