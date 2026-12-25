//! The little a frontend needs to know about kana and character widths
//! without the engine: what the function keys F6 to F10 write, and the
//! block of the same forms at the bottom of every candidate list
//! ([`Form`]).

use std::ops::Range;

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

/// What a symbol key types in Japanese input: the full-width form of the
/// symbol. `None` for everything that is left to the romaji table:
/// letters, digits, and the keys every table has its own rule for
/// (`-` `,` `.` `[` `]` `/` `~`, which become `ー` `、` `。` `「` `」` `・`
/// `〜`). It is what the engine is sent: [`tsubame_ipc::proto::input_symbol`].
pub fn full_width_symbol(key: char) -> Option<char> {
    tsubame_ipc::proto::input_symbol(key)
}

/// A half-width digit in its full-width form; anything else as it is.
pub fn to_full_width_digit(c: char) -> char {
    match c {
        '0'..='9' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
        other => other,
    }
}

/// The runs of half-width digits in `chars`.
pub fn digit_runs(chars: &[char]) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (at, _) in chars.iter().enumerate().filter(|(_, c)| c.is_ascii_digit()) {
        match runs.last_mut() {
            Some(run) if run.end == at => run.end += 1,
            _ => runs.push(at..at + 1),
        }
    }
    runs
}

/// Typed text as it is shown, and committed if it is not converted:
/// digits in their full-width forms. A digit that is part of a Latin word
/// (`Windows11`, `A4`, `mp3`) stays as it is: a stretch of ASCII that has a
/// letter in it is left alone.
pub fn widen_digits(text: &str) -> String {
    fn flush(run: &mut String, out: &mut String) {
        if run.chars().any(|c| c.is_ascii_alphabetic()) {
            out.push_str(run);
        } else {
            out.extend(run.chars().map(to_full_width_digit));
        }
        run.clear();
    }
    let mut out = String::with_capacity(text.len() + 8);
    let mut run = String::new();
    for c in text.chars() {
        if c.is_ascii_graphic() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// `keys` with their first letter a capital and every other letter
/// small (`Tsubame`), as F10 writes them the third time.
pub fn capitalized(keys: &str) -> String {
    let mut out = String::with_capacity(keys.len());
    let mut first = true;
    for c in keys.chars() {
        if first && c.is_ascii_alphabetic() {
            out.push(c.to_ascii_uppercase());
            first = false;
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// The spellings the alphanumeric keys (F9, F10) step through for typed
/// keys: as typed, all capitals, first letter capital. Spellings that
/// would repeat an earlier one are left out, so keys without letters have
/// one spelling.
pub fn letter_cases(keys: &str) -> Vec<String> {
    let mut cases = vec![keys.to_string()];
    for case in [keys.to_ascii_uppercase(), capitalized(keys)] {
        if !cases.contains(&case) {
            cases.push(case);
        }
    }
    cases
}

/// One entry of the block of character forms at the bottom of every
/// candidate list, in the block's order. Each is written by the same
/// function as the conversion key that writes it (F6, F7, F9 and F10 at
/// their first press, F10's capitalised spelling), so that the list and
/// the keys never disagree: `docs/candidate-list.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// The reading in hiragana, digits as they were shown while typing
    /// (`２０２４ねん`): F6.
    Hiragana,
    /// The same in katakana: F7.
    Katakana,
    /// The keys as typed, full-width (`ｔｓｕｂａｍｅ`): F9.
    FullLetters,
    /// The keys as typed (`tsubame`): F10.
    HalfLetters,
    /// The keys with the first letter a capital and every other letter
    /// small (`Tsubame`): F10's capitalised spelling.
    Capitalized,
    /// The keys with every letter small (`tsubame`).
    Lowercase,
}

impl Form {
    /// Every form, in the block's order.
    pub const ALL: [Form; 6] = [
        Form::Hiragana,
        Form::Katakana,
        Form::FullLetters,
        Form::HalfLetters,
        Form::Capitalized,
        Form::Lowercase,
    ];

    /// What the list shows beside the entry.
    pub fn label(self) -> &'static str {
        match self {
            Form::Hiragana => "すべてひらがな",
            Form::Katakana => "すべてカタカナ",
            Form::FullLetters => "全角英字",
            Form::HalfLetters => "半角英字",
            Form::Capitalized => "先頭だけ大文字",
            Form::Lowercase => "すべて小文字",
        }
    }

    /// Whether the form spells the typed keys rather than the reading:
    /// it means nothing for keys that were not romaji.
    pub fn spells_keys(self) -> bool {
        !matches!(self, Form::Hiragana | Form::Katakana)
    }

    /// The form of a phrase whose kana are `reading` and whose typed keys
    /// are `keys`.
    pub fn write(self, reading: &str, keys: &str) -> String {
        match self {
            Form::Hiragana => widen_digits(reading),
            Form::Katakana => to_katakana(&widen_digits(reading)),
            Form::FullLetters => to_full_width_ascii(keys),
            Form::HalfLetters => keys.to_string(),
            Form::Capitalized => capitalized(keys),
            Form::Lowercase => keys.to_ascii_lowercase(),
        }
    }
}

/// The block of a phrase whose kana are `reading`: every form, in order.
/// `keys` are the keys typed for it if they spell something, typed in
/// romaji and all known; without them (kana input, a reconversion, keys
/// no longer known) the forms that spell keys are left out. Two forms can
/// have the same text (`tsubame` as typed and in small letters): both
/// stay, so that each form keeps its place.
pub fn forms(reading: &str, keys: Option<&str>) -> Vec<(Form, String)> {
    Form::ALL
        .into_iter()
        .filter(|form| keys.is_some() || !form.spells_keys())
        .map(|form| (form, form.write(reading, keys.unwrap_or_default())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols() {
        assert_eq!(full_width_symbol('?'), Some('？'));
        assert_eq!(full_width_symbol('('), Some('（'));
        assert_eq!(full_width_symbol('\\'), Some('￥'));
        assert_eq!(full_width_symbol('\''), Some('’'));
        assert_eq!(full_width_symbol('"'), Some('”'));
        // Left to the romaji table, like letters and digits.
        for key in "-,.[]/~aZ09 あ".chars() {
            assert_eq!(full_width_symbol(key), None, "{key}");
        }
        // Every other symbol key has a full-width form of one character.
        for key in ('!'..='~').filter(char::is_ascii_punctuation) {
            if let Some(wide) = full_width_symbol(key) {
                assert!(!wide.is_ascii() && wide.len_utf16() == 1, "{key}");
            }
        }
    }

    #[test]
    fn digits() {
        assert_eq!(widen_digits("2024ねん"), "２０２４ねん");
        assert_eq!(widen_digits("だい1かい"), "だい１かい");
        assert_eq!(widen_digits("3"), "３");
        // Part of a Latin word, wherever the letter is.
        assert_eq!(widen_digits("Windows11をつかう"), "Windows11をつかう");
        assert_eq!(widen_digits("mp3と3"), "mp3と３");
        assert_eq!(widen_digits("A4"), "A4");
        assert_eq!(widen_digits("3D"), "3D");
        // Symbols next to digits are neither changed nor letters.
        assert_eq!(widen_digits("1+1"), "１+１");
        assert_eq!(widen_digits(""), "");
        assert_eq!(widen_digits("１２"), "１２");
    }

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
    fn the_block_of_forms() {
        let text = |forms: Vec<(Form, String)>| -> Vec<String> {
            forms.into_iter().map(|(_, text)| text).collect()
        };
        assert_eq!(
            text(forms("つばめ", Some("tsubame"))),
            [
                "つばめ",
                "ツバメ",
                "ｔｓｕｂａｍｅ",
                "tsubame",
                "Tsubame",
                "tsubame"
            ]
        );
        // The keys as typed, whatever the reading made of them: laughter is
        // full-width letters in the reading, its keys are not.
        assert_eq!(
            text(forms("くさｗｗｗ", Some("kusawww"))),
            [
                "くさｗｗｗ",
                "クサｗｗｗ",
                "ｋｕｓａｗｗｗ",
                "kusawww",
                "Kusawww",
                "kusawww"
            ]
        );
        // A Latin run keeps its capitals as typed, the other forms not.
        assert_eq!(
            text(forms("Windowsを", Some("Windowswo"))),
            [
                "Windowsを",
                "Windowsヲ",
                "Ｗｉｎｄｏｗｓｗｏ",
                "Windowswo",
                "Windowswo",
                "windowswo"
            ]
        );
        // Digits are full-width in the kana, as typed in the letters.
        assert_eq!(
            text(forms("2024ねん", Some("2024nen"))),
            [
                "２０２４ねん",
                "２０２４ネン",
                "２０２４ｎｅｎ",
                "2024nen",
                "2024Nen",
                "2024nen"
            ]
        );
        // Without keys: the kana alone.
        let kana = forms("ねこ", None);
        assert_eq!(text(kana.clone()), ["ねこ", "ネコ"]);
        assert_eq!(
            kana.iter().map(|(form, _)| *form).collect::<Vec<_>>(),
            [Form::Hiragana, Form::Katakana]
        );
        // Every label is short, and no two are the same.
        for (index, form) in Form::ALL.into_iter().enumerate() {
            assert!(form.label().chars().count() <= 8, "{form:?}");
            assert!(
                Form::ALL[..index]
                    .iter()
                    .all(|other| other.label() != form.label())
            );
        }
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
