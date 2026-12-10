//! Numbers: reading them from kana and from typed digits, and writing them in
//! the forms people choose between (`1200`, `１２００`, `1,200`, `千二百`,
//! `一二〇〇`, `壱千弐百`, ...).
//!
//! Three things are recognised as a number:
//!
//! * a **reading that spells one** (`せんにひゃく`, `ひゃくまん`,
//!   `にせんにじゅうろく`), by the grammar of [`spelled`];
//! * **typed digits** (`1200`, `１２００`, `1,200`, `3.14`), including the
//!   `、` and `。` that the romaji table makes of `,` and `.` between digits;
//! * a few **native readings with their counter** (`ふたり` is `2人`, `とおか`
//!   is `10日`), from a fixed table, because the dictionary writes those with
//!   digits and nothing in the reading spells the digit.
//!
//! Nothing here looks at a dictionary or decides where a candidate goes; see
//! [`super`] for that.

/// A non-negative number, as its digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Number {
    /// ASCII digits of the integer part. Never empty; may start with zeros
    /// (`03`), in which case the number has no value, only digits.
    pub digits: String,
    /// ASCII digits after the decimal point; empty if there is none.
    pub fraction: String,
}

/// The largest value written with 兆 as its highest unit, plus one.
const VALUE_LIMIT: u64 = 10_000_000_000_000_000;
/// Longest integer part, in digits, that is treated as a number at all.
pub(crate) const MAX_DIGITS: usize = 40;

impl Number {
    /// The number `value`.
    pub fn from_value(value: u64) -> Number {
        Number {
            digits: value.to_string(),
            fraction: String::new(),
        }
    }

    /// A number from its integer digits, if they are ASCII digits.
    pub fn from_digits(digits: &str) -> Option<Number> {
        let valid = !digits.is_empty()
            && digits.len() <= MAX_DIGITS
            && digits.bytes().all(|b| b.is_ascii_digit());
        valid.then(|| Number {
            digits: digits.to_string(),
            fraction: String::new(),
        })
    }

    /// The value, for an integer written without leading zeros and small
    /// enough to be written with 兆 as the highest unit.
    pub fn value(&self) -> Option<u64> {
        if !self.fraction.is_empty() || (self.digits.len() > 1 && self.digits.starts_with('0')) {
            return None;
        }
        let value: u64 = self.digits.parse().ok()?;
        (value < VALUE_LIMIT).then_some(value)
    }

    /// The number written in `style`, or `None` if that style cannot write
    /// it (a fraction in kanji, a circled 51, grouping for three digits).
    pub fn write(&self, style: Style) -> Option<String> {
        let plain = || {
            let mut text = self.digits.clone();
            if !self.fraction.is_empty() {
                text.push('.');
                text.push_str(&self.fraction);
            }
            text
        };
        let grouped = || {
            let groupable = self.digits.len() >= 4 && !self.digits.starts_with('0');
            groupable.then(|| {
                let mut text = String::new();
                for (i, digit) in self.digits.chars().enumerate() {
                    if i > 0 && (self.digits.len() - i).is_multiple_of(3) {
                        text.push(',');
                    }
                    text.push(digit);
                }
                if !self.fraction.is_empty() {
                    text.push('.');
                    text.push_str(&self.fraction);
                }
                text
            })
        };
        let value = self.value();
        match style {
            Style::Half => Some(plain()),
            Style::Full => Some(to_full_width(&plain())),
            Style::GroupedHalf => grouped(),
            Style::GroupedFull => grouped().map(|text| to_full_width(&text)),
            Style::Kanji => value.map(|value| kanji(value, false)),
            Style::Daiji => value.filter(|&value| value > 0).map(|v| kanji(v, true)),
            Style::Mixed => value.filter(|&value| value >= 10_000).map(mixed),
            Style::Positional => self.fraction.is_empty().then(|| {
                self.digits
                    .bytes()
                    .map(|b| KANJI_DIGITS[usize::from(b - b'0')])
                    .collect()
            }),
            Style::Circled => {
                let code = match value? {
                    0 => 0x24EA,
                    v @ 1..=20 => 0x2460 + v - 1,
                    v @ 21..=35 => 0x3251 + v - 21,
                    v @ 36..=50 => 0x32B1 + v - 36,
                    _ => return None,
                };
                char::from_u32(code as u32).map(String::from)
            }
            Style::RomanUpper | Style::RomanLower => {
                let base = if style == Style::RomanUpper {
                    0x2160
                } else {
                    0x2170
                };
                let value = value.filter(|v| (1..=12).contains(v))?;
                char::from_u32(base + value as u32 - 1).map(String::from)
            }
            Style::Hex => value.filter(|&v| v > 0).map(|v| format!("0x{v:X}")),
            Style::Octal => value.filter(|&v| v > 0).map(|v| format!("0{v:o}")),
            Style::Binary => value.filter(|&v| v > 0).map(|v| format!("0b{v:b}")),
        }
    }
}

/// A way to write a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    /// `1200`
    Half,
    /// `１２００`
    Full,
    /// `1,200`
    GroupedHalf,
    /// `１，２００`
    GroupedFull,
    /// `千二百`
    Kanji,
    /// `1万2000`: digits with 万, 億 and 兆.
    Mixed,
    /// `一二〇〇`: one kanji per digit.
    Positional,
    /// `壱千弐百`: the forms used on cheques and deeds (大字).
    Daiji,
    /// `⑫`
    Circled,
    /// `Ⅻ`
    RomanUpper,
    /// `ⅻ`
    RomanLower,
    /// `0x4B0`
    Hex,
    /// `02260`
    Octal,
    /// `0b10010110000`
    Binary,
}

/// What stands around a number, as far as it decides which forms make sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Setting {
    /// The number is the whole text.
    pub alone: bool,
    /// A year follows (`年`, `年度`): no digit grouping, and `二〇二六`
    /// before `二千二十六`.
    pub year: bool,
    /// `円` follows.
    pub money: bool,
    /// The number was typed as digits, not spelled out.
    pub typed: bool,
}

impl Setting {
    /// Whether `style` is one of the everyday ways to write a number in
    /// this setting, as opposed to one that is wanted now and then (`壱百`,
    /// `一〇〇`, `0x64`).
    pub fn is_common(self, style: Style) -> bool {
        use Style::*;
        match style {
            Half | Full => true,
            GroupedHalf | GroupedFull | Kanji | Mixed => !self.year,
            Positional => self.year,
            Daiji | Circled | RomanUpper | RomanLower | Hex | Octal | Binary => false,
        }
    }

    /// The styles offered in this setting, in the order they are listed.
    pub fn styles(self) -> &'static [Style] {
        use Style::*;
        const YEAR: &[Style] = &[Half, Full, Positional, Kanji];
        const PLAIN: &[Style] = &[
            Half,
            Full,
            GroupedHalf,
            GroupedFull,
            Kanji,
            Mixed,
            Positional,
        ];
        const MONEY: &[Style] = &[
            Half,
            Full,
            GroupedHalf,
            GroupedFull,
            Kanji,
            Mixed,
            Positional,
            Daiji,
        ];
        const ALONE: &[Style] = &[
            Half,
            Full,
            GroupedHalf,
            GroupedFull,
            Kanji,
            Mixed,
            Positional,
            Daiji,
            Circled,
            RomanUpper,
            RomanLower,
        ];
        const ALONE_TYPED: &[Style] = &[
            Half,
            Full,
            GroupedHalf,
            GroupedFull,
            Kanji,
            Mixed,
            Positional,
            Daiji,
            Circled,
            RomanUpper,
            RomanLower,
            Hex,
            Octal,
            Binary,
        ];
        match self {
            Setting { year: true, .. } => YEAR,
            Setting {
                alone: true,
                typed: true,
                ..
            } => ALONE_TYPED,
            Setting { alone: true, .. } => ALONE,
            Setting { money: true, .. } => MONEY,
            _ => PLAIN,
        }
    }
}

/// Every style, for recognising a form whatever setting it was offered in.
pub(crate) const ALL_STYLES: &[Style] = &[
    Style::Half,
    Style::Full,
    Style::GroupedHalf,
    Style::GroupedFull,
    Style::Kanji,
    Style::Mixed,
    Style::Positional,
    Style::Daiji,
    Style::Circled,
    Style::RomanUpper,
    Style::RomanLower,
    Style::Hex,
    Style::Octal,
    Style::Binary,
];

const KANJI_DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
const DAIJI_DIGITS: [char; 10] = ['零', '壱', '弐', '参', '四', '五', '六', '七', '八', '九'];
const MYRIADS: [&str; 4] = ["", "万", "億", "兆"];

/// `value` in kanji: `千二百`, or with `daiji` the cheque forms `壱千弐百`.
fn kanji(value: u64, daiji: bool) -> String {
    if value == 0 {
        return if daiji { "零" } else { "〇" }.to_string();
    }
    let digits = if daiji { DAIJI_DIGITS } else { KANJI_DIGITS };
    let mut text = String::new();
    for (index, unit) in MYRIADS.iter().enumerate().rev() {
        let group = (value / 10_000u64.pow(index as u32)) % 10_000;
        if group == 0 {
            continue;
        }
        let ten = if daiji { '拾' } else { '十' };
        for (place, name) in [(1000, '千'), (100, '百'), (10, ten)] {
            let digit = (group / place % 10) as usize;
            if digit == 0 {
                continue;
            }
            // 千, 百 and 十 stand for one of themselves, except on a cheque
            // and in 一千万.
            if digit > 1 || daiji || (place == 1000 && index > 0) {
                text.push(digits[digit]);
            }
            text.push(name);
        }
        if !group.is_multiple_of(10) {
            text.push(digits[(group % 10) as usize]);
        }
        text.push_str(unit);
    }
    text
}

/// `value` in digits with 万, 億 and 兆: `1万2000`.
fn mixed(value: u64) -> String {
    let mut text = String::new();
    for (index, unit) in MYRIADS.iter().enumerate().rev() {
        let group = (value / 10_000u64.pow(index as u32)) % 10_000;
        if group != 0 {
            text.push_str(&group.to_string());
            text.push_str(unit);
        }
    }
    text
}

/// ASCII digits, `.` and `,` in their full-width forms.
fn to_full_width(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '0'..='9' => char::from_u32(c as u32 - '0' as u32 + '０' as u32).unwrap_or(c),
            '.' => '．',
            ',' => '，',
            _ => c,
        })
        .collect()
}

/// The ASCII digit that `c` is, half-width or full-width.
pub fn ascii_digit(c: char) -> Option<char> {
    match c {
        '0'..='9' => Some(c),
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32),
        _ => None,
    }
}

// --- Numbers as they are written ----------------------------------------------

/// What a character means inside a written number.
fn written_token(c: char) -> Option<Token> {
    if let Some(digit) = ascii_digit(c) {
        return Some(Token::Digit(u64::from(digit as u8 - b'0')));
    }
    Some(match c {
        '〇' | '零' => Token::Digit(0),
        '一' | '壱' => Token::Digit(1),
        '二' | '弐' => Token::Digit(2),
        '三' | '参' => Token::Digit(3),
        '四' => Token::Digit(4),
        '五' => Token::Digit(5),
        '六' => Token::Digit(6),
        '七' => Token::Digit(7),
        '八' => Token::Digit(8),
        '九' => Token::Digit(9),
        '十' | '拾' => Token::Unit(10),
        '百' => Token::Unit(100),
        '千' => Token::Unit(1000),
        '万' => Token::Myriad(10_000),
        '億' => Token::Myriad(100_000_000),
        '兆' => Token::Myriad(1_000_000_000_000),
        _ => return None,
    })
}

/// Whether `c` can be part of a number as [`written`] reads it.
pub fn is_numeral(c: char) -> bool {
    written_token(c).is_some()
}

/// The number that `text` writes: digits of either width (`2026`), kanji
/// (`二千二十六`), one kanji per digit (`二〇二六`) or a mixture (`2千`,
/// `120万`). `None` if `text` is not entirely a number.
pub fn written(text: &str) -> Option<Number> {
    let tokens: Vec<Token> = text.chars().map(written_token).collect::<Option<_>>()?;
    if tokens.is_empty() {
        return None;
    }
    if tokens.iter().all(|t| matches!(t, Token::Digit(_))) {
        // Digits one after another, in whichever script.
        let digits: String = tokens
            .iter()
            .map(|t| match t {
                Token::Digit(d) => char::from(b'0' + *d as u8),
                _ => unreachable!("checked above"),
            })
            .collect();
        return Number::from_digits(&digits);
    }
    // Units are involved: runs of digits are multiplicands (`120万`).
    let mut merged: Vec<Token> = Vec::with_capacity(tokens.len());
    for token in tokens {
        match (merged.last_mut(), token) {
            (Some(Token::Digit(run)), Token::Digit(d)) => {
                *run = run.checked_mul(10)?.checked_add(d)?;
            }
            _ => merged.push(token),
        }
    }
    positional_value(&merged, true).map(Number::from_value)
}

// --- Numbers as they are read ---------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    /// A digit; in a written number also a run of digits (`120` in `120万`).
    Digit(u64),
    /// 10, 100, 1000.
    Unit(u64),
    /// 10^4, 10^8, 10^12.
    Myriad(u64),
}

/// Readings of the parts of a number, longest first where one is a prefix of
/// another. The forms ending in a small っ are what the digit becomes before
/// some units and counters (`いっせん`, `ろっぴゃく`, `じゅっぷん`).
const NUMBER_WORDS: &[(&str, Token)] = &[
    ("きゅう", Token::Digit(9)),
    ("じゅう", Token::Unit(10)),
    ("じゅっ", Token::Unit(10)),
    ("ひゃく", Token::Unit(100)),
    ("びゃく", Token::Unit(100)),
    ("ぴゃく", Token::Unit(100)),
    ("ちょう", Token::Myriad(1_000_000_000_000)),
    ("いち", Token::Digit(1)),
    ("いっ", Token::Digit(1)),
    ("さん", Token::Digit(3)),
    ("よん", Token::Digit(4)),
    ("ろく", Token::Digit(6)),
    ("ろっ", Token::Digit(6)),
    ("なな", Token::Digit(7)),
    ("しち", Token::Digit(7)),
    ("はち", Token::Digit(8)),
    ("はっ", Token::Digit(8)),
    ("ぜろ", Token::Digit(0)),
    ("れい", Token::Digit(0)),
    ("じっ", Token::Unit(10)),
    ("せん", Token::Unit(1000)),
    ("ぜん", Token::Unit(1000)),
    ("まん", Token::Myriad(10_000)),
    ("おく", Token::Myriad(100_000_000)),
    ("に", Token::Digit(2)),
    ("よ", Token::Digit(4)),
    ("し", Token::Digit(4)),
    ("ご", Token::Digit(5)),
    ("く", Token::Digit(9)),
];

/// The number word that `kana` starts with: its token and length in
/// characters.
fn number_word(kana: &[char]) -> Option<(Token, usize)> {
    NUMBER_WORDS.iter().find_map(|&(word, token)| {
        let length = word.chars().count();
        (length <= kana.len() && word.chars().eq(kana[..length].iter().copied()))
            .then_some((token, length))
    })
}

/// The numbers a sequence of number words can mean: its value (`に せん ご`
/// is 2005) and, if it is two or more digits said one by one, those digits
/// (`ぜろ さん` is `03`).
fn numbers_of(tokens: &[Token]) -> Vec<Number> {
    let mut out = Vec::new();
    if let Some(value) = positional_value(tokens, false) {
        out.push(Number::from_value(value));
    }
    if tokens.len() >= 2 && tokens.iter().all(|t| matches!(t, Token::Digit(_))) {
        let digits: String = tokens
            .iter()
            .map(|t| match t {
                Token::Digit(d) => char::from(b'0' + *d as u8),
                _ => unreachable!("checked above"),
            })
            .collect();
        out.extend(Number::from_digits(&digits));
    }
    out
}

/// The numbers that `kana` spells. Empty if it is not entirely a number.
pub fn spelled(kana: &[char]) -> Vec<Number> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < kana.len() {
        let Some((token, length)) = number_word(&kana[at..]) else {
            return Vec::new();
        };
        tokens.push(token);
        at += length;
    }
    numbers_of(&tokens)
}

/// Number words in a row, at most; nobody says a longer number.
const MAX_WORDS: usize = 24;

/// Every stretch of `chars` that spells a number, as (start, end, number).
/// Stretches overlap: `にせんご` yields 2, 2000 and 2005 from its start and
/// 1000, 1005 and 5 further in.
pub fn spelled_spans(chars: &[char]) -> Vec<(usize, usize, Number)> {
    let mut out = Vec::new();
    for start in 0..chars.len() {
        let mut tokens = Vec::new();
        let mut at = start;
        while tokens.len() < MAX_WORDS {
            let Some((token, length)) = number_word(&chars[at..]) else {
                break;
            };
            tokens.push(token);
            at += length;
            for number in numbers_of(&tokens) {
                out.push((start, at, number));
            }
        }
    }
    out
}

/// Value of a number written or said the Japanese way: groups of up to four
/// digits (thousands, hundreds, tens, ones), each followed by its power of
/// 10^4, in descending order. With `runs`, a digit token may be a run of
/// digits (`120` in `120万`, `2000` in `1万2000`).
fn positional_value(tokens: &[Token], runs: bool) -> Option<u64> {
    if tokens.is_empty() {
        return None;
    }
    if tokens == [Token::Digit(0)] {
        return Some(0);
    }
    let mut total: u64 = 0;
    let mut group: u64 = 0;
    let mut digit: Option<u64> = None;
    // The next unit and myriad must be smaller than these.
    let mut unit_bound = u64::MAX;
    let mut myriad_bound = u64::MAX;
    for &token in tokens {
        match token {
            Token::Digit(d) => {
                if digit.is_some() || d == 0 || (d > 9 && !runs) {
                    return None;
                }
                // A run of digits is a whole group or what is left of one.
                if d > 9 && (d >= unit_bound || d >= 10_000) {
                    return None;
                }
                digit = Some(d);
            }
            Token::Unit(unit) => {
                if unit >= unit_bound || digit.is_some_and(|d| d > 9) {
                    return None;
                }
                group += digit.take().unwrap_or(1) * unit;
                unit_bound = unit;
            }
            Token::Myriad(myriad) => {
                if myriad >= myriad_bound {
                    return None;
                }
                group += digit.take().unwrap_or(0);
                if group == 0 || group >= 10_000 {
                    return None;
                }
                total = total.checked_add(group.checked_mul(myriad)?)?;
                group = 0;
                unit_bound = u64::MAX;
                myriad_bound = myriad;
            }
        }
    }
    let value = total.checked_add(group + digit.unwrap_or(0))?;
    (value < VALUE_LIMIT).then_some(value)
}

// --- Typed digits -----------------------------------------------------------------

/// Whether `c` separates thousands between typed digits: a comma, or the
/// `、` the romaji table makes of one.
fn is_group_separator(c: char) -> bool {
    matches!(c, ',' | '，' | '、')
}

/// Whether `c` is a decimal point between typed digits: a full stop, or the
/// `。` the romaji table makes of one.
fn is_decimal_point(c: char) -> bool {
    matches!(c, '.' | '．' | '。')
}

/// Every maximal run of typed digits in `chars`, as (start, end, number).
///
/// A run may contain thousands separators in the right places (`1,000`) and
/// one decimal point (`3.14`); a separator anywhere else ends the run.
pub fn digit_runs(chars: &[char]) -> Vec<(usize, usize, Number)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if ascii_digit(chars[at]).is_none() {
            at += 1;
            continue;
        }
        let start = at;
        let mut digits = String::new();
        while at < chars.len()
            && let Some(digit) = ascii_digit(chars[at])
        {
            digits.push(digit);
            at += 1;
        }
        // `1,000,000`: groups of exactly three digits after one to three.
        if digits.len() <= 3 && !digits.starts_with('0') {
            loop {
                let group: Option<String> = (chars.len() >= at + 4
                    && is_group_separator(chars[at])
                    && chars.get(at + 4).is_none_or(|&c| ascii_digit(c).is_none()))
                .then(|| {
                    chars[at + 1..at + 4]
                        .iter()
                        .copied()
                        .map(ascii_digit)
                        .collect()
                })
                .flatten();
                let Some(group) = group else { break };
                digits.push_str(&group);
                at += 4;
            }
        }
        let mut fraction = String::new();
        // In `1.2.3` neither `1.2` nor `2.3` is a number with a fraction.
        let after_point = start >= 2
            && is_decimal_point(chars[start - 1])
            && ascii_digit(chars[start - 2]).is_some();
        if !after_point && at + 1 < chars.len() && is_decimal_point(chars[at]) {
            let mut end = at + 1;
            while end < chars.len()
                && let Some(digit) = ascii_digit(chars[end])
            {
                fraction.push(digit);
                end += 1;
            }
            let more = chars.get(end).is_some_and(|&c| is_decimal_point(c))
                && chars
                    .get(end + 1)
                    .is_some_and(|&c| ascii_digit(c).is_some());
            if fraction.is_empty() || more {
                fraction.clear();
            } else {
                at = end;
            }
        }
        if digits.len() <= MAX_DIGITS && fraction.len() <= MAX_DIGITS {
            out.push((start, at, Number { digits, fraction }));
        }
    }
    out
}

// --- Native readings ----------------------------------------------------------------

/// Native Japanese readings of a number together with its counter. The
/// dictionary writes these with digits (`ふたり` is `2人`), and nothing in
/// the reading spells the digit.
const NATIVE: &[(&str, u64, &str)] = &[
    ("ひとつ", 1, "つ"),
    ("ふたつ", 2, "つ"),
    ("みっつ", 3, "つ"),
    ("よっつ", 4, "つ"),
    ("いつつ", 5, "つ"),
    ("むっつ", 6, "つ"),
    ("ななつ", 7, "つ"),
    ("やっつ", 8, "つ"),
    ("ここのつ", 9, "つ"),
    ("ひとり", 1, "人"),
    ("ふたり", 2, "人"),
    ("ついたち", 1, "日"),
    ("ふつか", 2, "日"),
    ("みっか", 3, "日"),
    ("よっか", 4, "日"),
    ("いつか", 5, "日"),
    ("むいか", 6, "日"),
    ("なのか", 7, "日"),
    ("ようか", 8, "日"),
    ("ここのか", 9, "日"),
    ("とおか", 10, "日"),
    ("はつか", 20, "日"),
    ("はたち", 20, "歳"),
];

/// Longest reading in [`NATIVE`], in characters.
pub(crate) const MAX_NATIVE_CHARS: usize = 4;

/// The number and counter that `kana` is the native reading of.
pub fn native(kana: &[char]) -> Option<(Number, &'static str)> {
    if kana.len() > MAX_NATIVE_CHARS {
        return None;
    }
    NATIVE
        .iter()
        .find(|(reading, _, _)| reading.chars().eq(kana.iter().copied()))
        .map(|&(_, value, counter)| (Number::from_value(value), counter))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    fn spelled_digits(kana: &str) -> Vec<String> {
        spelled(&chars(kana))
            .into_iter()
            .map(|n| n.digits)
            .collect()
    }

    #[test]
    fn parses_spelled_numbers() {
        for (kana, value) in [
            ("ぜろ", "0"),
            ("いち", "1"),
            ("じゅう", "10"),
            ("じゅうご", "15"),
            ("よんじゅうご", "45"),
            ("ごじゅう", "50"),
            ("ひゃく", "100"),
            ("さんびゃく", "300"),
            ("ろっぴゃくよんじゅう", "640"),
            ("せんにひゃく", "1200"),
            ("せんきゅうひゃくきゅうじゅうきゅう", "1999"),
            ("にせんご", "2005"),
            ("にせんにじゅうろく", "2026"),
            ("はっせん", "8000"),
            ("いちまん", "10000"),
            ("さんまんごせん", "35000"),
            ("ひゃくまん", "1000000"),
            ("いちおくにせんまん", "120000000"),
            ("いっちょう", "1000000000000"),
            ("じゅっ", "10"),
            ("にじゅうろく", "26"),
            ("く", "9"),
        ] {
            assert_eq!(
                spelled_digits(kana).first().map(String::as_str),
                Some(value),
                "{kana}"
            );
        }
    }

    #[test]
    fn digits_said_one_by_one_are_digits() {
        assert_eq!(spelled_digits("ぜろさん"), ["03"]);
        assert_eq!(spelled_digits("にぜろぜろご"), ["2005"]);
        // Both a number and nothing else.
        assert_eq!(spelled_digits("にじゅう"), ["20"]);
        // Two digits in a row are a digit run, never a value.
        assert_eq!(spelled_digits("にさん"), ["23"]);
        assert_eq!(spelled_digits("ごぜろ"), ["50"]);
    }

    #[test]
    fn rejects_what_is_not_a_number() {
        for kana in [
            "",
            "ねこ",
            "いちねこ",
            "じゅうひゃく",
            "ひゃくせん",
            "まん",
            "いちまんいちおく",
            "ごじゅうひゃく",
            "じゅうじゅう",
        ] {
            assert!(spelled_digits(kana).is_empty(), "{kana}");
        }
    }

    #[test]
    fn finds_every_spelled_stretch() {
        let spans = spelled_spans(&chars("にせんごねん"));
        let found = |start: usize, end: usize, digits: &str| {
            spans
                .iter()
                .any(|(s, e, n)| (*s, *e, n.digits.as_str()) == (start, end, digits))
        };
        assert!(found(0, 1, "2"));
        assert!(found(0, 3, "2000"));
        assert!(found(0, 4, "2005"));
        assert!(found(1, 3, "1000"));
        assert!(found(1, 4, "1005"));
        assert!(found(3, 4, "5"));
        // ね and ん start nothing.
        assert!(spans.iter().all(|(start, _, _)| *start < 4));
        assert!(spelled_spans(&chars("ねこ")).is_empty());
    }

    #[test]
    fn reads_written_numbers() {
        for (text, digits) in [
            ("2026", "2026"),
            ("２０２６", "2026"),
            ("03", "03"),
            ("二〇二六", "2026"),
            ("二千二十六", "2026"),
            ("千二百", "1200"),
            ("百万", "1000000"),
            ("一億二千万", "120000000"),
            ("2千", "2000"),
            ("120万", "1200000"),
            ("1万2000", "12000"),
            ("十", "10"),
            ("壱千弐百", "1200"),
            ("壱拾", "10"),
            ("〇", "0"),
            ("三", "3"),
        ] {
            assert_eq!(
                written(text).map(|n| n.digits).as_deref(),
                Some(digits),
                "{text}"
            );
        }
        for text in ["", "一緒", "2a", "十百", "万", "1万20000", "12千"] {
            assert_eq!(written(text), None, "{text}");
        }
    }

    #[test]
    fn writes_every_style() {
        let n = Number::from_value(1200);
        let all: Vec<(Style, Option<&str>)> = vec![
            (Style::Half, Some("1200")),
            (Style::Full, Some("１２００")),
            (Style::GroupedHalf, Some("1,200")),
            (Style::GroupedFull, Some("１，２００")),
            (Style::Kanji, Some("千二百")),
            (Style::Mixed, None),
            (Style::Positional, Some("一二〇〇")),
            (Style::Daiji, Some("壱千弐百")),
            (Style::Circled, None),
            (Style::RomanUpper, None),
            (Style::Hex, Some("0x4B0")),
            (Style::Octal, Some("02260")),
            (Style::Binary, Some("0b10010110000")),
        ];
        for (style, text) in all {
            assert_eq!(n.write(style).as_deref(), text, "{style:?}");
        }
    }

    #[test]
    fn kanji_forms() {
        let kanji = |value: u64| Number::from_value(value).write(Style::Kanji).unwrap();
        assert_eq!(kanji(0), "〇");
        assert_eq!(kanji(10), "十");
        assert_eq!(kanji(11), "十一");
        assert_eq!(kanji(100), "百");
        assert_eq!(kanji(110), "百十");
        assert_eq!(kanji(2026), "二千二十六");
        assert_eq!(kanji(10_000), "一万");
        assert_eq!(kanji(11_000), "一万千");
        assert_eq!(kanji(1_000_000), "百万");
        assert_eq!(kanji(10_000_000), "一千万");
        assert_eq!(kanji(120_000_000), "一億二千万");
        assert_eq!(kanji(1_000_000_000_000), "一兆");
        let daiji = |value: u64| Number::from_value(value).write(Style::Daiji).unwrap();
        assert_eq!(daiji(10), "壱拾");
        assert_eq!(daiji(123), "壱百弐拾参");
        assert_eq!(daiji(10_000), "壱万");
        let mixed = |value: u64| Number::from_value(value).write(Style::Mixed).unwrap();
        assert_eq!(mixed(12_000), "1万2000");
        assert_eq!(mixed(120_000_000), "1億2000万");
        assert_eq!(mixed(10_000), "1万");
    }

    #[test]
    fn every_kanji_form_reads_back() {
        for value in (0..3000).chain([9999, 10_000, 10_001, 12_345_678, 9_999_999_999_999_999]) {
            let n = Number::from_value(value);
            for style in [
                Style::Half,
                Style::Full,
                Style::Kanji,
                Style::Positional,
                Style::Daiji,
                Style::Mixed,
            ] {
                if let Some(text) = n.write(style) {
                    assert_eq!(written(&text), Some(n.clone()), "{value} as {text}");
                }
            }
        }
    }

    #[test]
    fn small_number_forms() {
        let write = |value: u64, style| Number::from_value(value).write(style);
        assert_eq!(write(1, Style::Circled).as_deref(), Some("①"));
        assert_eq!(write(20, Style::Circled).as_deref(), Some("⑳"));
        assert_eq!(write(21, Style::Circled).as_deref(), Some("㉑"));
        assert_eq!(write(50, Style::Circled).as_deref(), Some("㊿"));
        assert_eq!(write(0, Style::Circled).as_deref(), Some("⓪"));
        assert_eq!(write(51, Style::Circled), None);
        assert_eq!(write(1, Style::RomanUpper).as_deref(), Some("Ⅰ"));
        assert_eq!(write(12, Style::RomanUpper).as_deref(), Some("Ⅻ"));
        assert_eq!(write(3, Style::RomanLower).as_deref(), Some("ⅲ"));
        assert_eq!(write(13, Style::RomanUpper), None);
        assert_eq!(write(0, Style::Hex), None);
    }

    #[test]
    fn digits_without_a_value_keep_their_zeros() {
        let n = Number::from_digits("03").unwrap();
        assert_eq!(n.value(), None);
        assert_eq!(n.write(Style::Half).as_deref(), Some("03"));
        assert_eq!(n.write(Style::Full).as_deref(), Some("０３"));
        assert_eq!(n.write(Style::Positional).as_deref(), Some("〇三"));
        assert_eq!(n.write(Style::Kanji), None);
        assert_eq!(n.write(Style::GroupedHalf), None);
        // Too large for 兆: digits only.
        let big = Number::from_digits("12345678901234567").unwrap();
        assert_eq!(big.value(), None);
        assert_eq!(big.write(Style::Kanji), None);
        assert_eq!(
            big.write(Style::GroupedHalf).as_deref(),
            Some("12,345,678,901,234,567")
        );
    }

    #[test]
    fn finds_typed_digits() {
        let runs = |text: &str| -> Vec<(usize, usize, String, String)> {
            digit_runs(&chars(text))
                .into_iter()
                .map(|(s, e, n)| (s, e, n.digits, n.fraction))
                .collect()
        };
        let run = |s: usize, e: usize, d: &str, f: &str| (s, e, d.to_string(), f.to_string());
        assert_eq!(runs("100えん"), [run(0, 3, "100", "")]);
        assert_eq!(runs("１００えん"), [run(0, 3, "100", "")]);
        assert_eq!(
            runs("12がつ10か"),
            [run(0, 2, "12", ""), run(4, 6, "10", "")]
        );
        assert_eq!(runs("1,000えん"), [run(0, 5, "1000", "")]);
        assert_eq!(runs("1、234、567"), [run(0, 9, "1234567", "")]);
        assert_eq!(runs("3.14"), [run(0, 4, "3", "14")]);
        assert_eq!(runs("3。14です"), [run(0, 4, "3", "14")]);
        assert_eq!(runs("1,234.5"), [run(0, 7, "1234", "5")]);
        // Separators in the wrong place end the number.
        assert_eq!(runs("1,00"), [run(0, 1, "1", ""), run(2, 4, "00", "")]);
        assert_eq!(runs("1,0000"), [run(0, 1, "1", ""), run(2, 6, "0000", "")]);
        assert_eq!(
            runs("1.2.3"),
            [run(0, 1, "1", ""), run(2, 3, "2", ""), run(4, 5, "3", "")]
        );
        assert_eq!(runs("5。"), [run(0, 1, "5", "")]);
        assert_eq!(runs("ねこ"), []);
    }

    #[test]
    fn fractions_are_written_in_digits_only() {
        let n = Number {
            digits: "1234".to_string(),
            fraction: "5".to_string(),
        };
        assert_eq!(n.write(Style::Half).as_deref(), Some("1234.5"));
        assert_eq!(n.write(Style::Full).as_deref(), Some("１２３４．５"));
        assert_eq!(n.write(Style::GroupedHalf).as_deref(), Some("1,234.5"));
        assert_eq!(n.write(Style::Kanji), None);
        assert_eq!(n.write(Style::Positional), None);
    }

    #[test]
    fn native_readings() {
        let (number, counter) = native(&chars("とおか")).unwrap();
        assert_eq!((number.digits.as_str(), counter), ("10", "日"));
        let (number, counter) = native(&chars("ふたり")).unwrap();
        assert_eq!((number.digits.as_str(), counter), ("2", "人"));
        assert!(native(&chars("とお")).is_none());
        assert!(
            NATIVE
                .iter()
                .all(|(reading, _, _)| reading.chars().count() <= MAX_NATIVE_CHARS)
        );
    }

    #[test]
    fn settings_choose_styles() {
        let year = Setting {
            year: true,
            ..Setting::default()
        };
        assert!(!year.styles().contains(&Style::GroupedHalf));
        assert!(!Setting::default().styles().contains(&Style::Circled));
        let alone = Setting {
            alone: true,
            ..Setting::default()
        };
        assert!(alone.styles().contains(&Style::Circled));
        assert!(!alone.styles().contains(&Style::Hex));
        for setting in [year, alone, Setting::default()] {
            assert!(setting.styles().iter().all(|s| ALL_STYLES.contains(s)));
        }
    }
}
