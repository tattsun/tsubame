//! Numbers that are kept out of the input history: those of more than eight
//! digits, more likely a telephone, card or account number than something to
//! suggest again. Also when they are written in groups (`090-1234-5678`).
//!
//! # What is one number
//!
//! Digits, of either width, with nothing between them but what people write
//! between the groups of such numbers ([`HYPHENS`], [`PARENTHESES`],
//! spaces). Anything else ends the number: a letter, a kana but the long
//! vowel mark that the hyphen key types, and
//!
//! * the comma, which groups an amount (`1,234,567,890`);
//! * the full stop, the slash and the colon, which write decimals,
//!   versions, dates and times (`2026/12/25 10:30`).
//!
//! Two things that are written with hyphens and are not such a number:
//!
//! * a **date** ([`is_date`]). It has eight digits at most, but may stand
//!   next to a time or another date (`2026-12-25 10:30`); it ends the
//!   number before it, and another may begin after it;
//! * the numbers of an **address** ([`is_address`]), `1-23-45-1203`.
//!
//! In doubt it is a number: two amounts of five digits with a hyphen between
//! them (`10000-20000`) are one. Not suggesting it costs the user a few
//! keys; keeping a card number costs them more.

use std::ops::Range;

use crate::rewrite::MAX_LEARNED_DIGITS;
use crate::rewrite::number::ascii_digit;

/// What is written as a hyphen between digits: the hyphens and dashes of
/// either width, the minus sign, the box-drawing line, and the long vowel
/// marks (the hyphen key types `ー`).
const HYPHENS: &[char] = &[
    '-', '－', '﹣', '‐', '‑', '‒', '–', '—', '―', '−', '─', 'ー', 'ｰ',
];
/// `(03)1234-5678`, `03（1234）5678`.
const PARENTHESES: &[char] = &['(', ')', '（', '）'];

/// A run of digits, and how it is joined to the one before it.
struct Group {
    /// Where it is in the text, in bytes.
    span: Range<usize>,
    /// The digits, as ASCII.
    digits: String,
    /// Exactly one hyphen is between it and the group before.
    hyphen: bool,
}

/// Where `text` has numbers of more than [`MAX_LEARNED_DIGITS`] digits, in
/// bytes, from the first digit to the last. See the module documentation.
pub(crate) fn long_numbers(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    // Characters since the last digit, and whether the last is a hyphen.
    let (mut apart, mut hyphen) = (0, false);
    for (at, c) in text.char_indices() {
        if let Some(digit) = ascii_digit(c) {
            let end = at + c.len_utf8();
            match groups.last_mut() {
                Some(group) if apart == 0 => {
                    group.span.end = end;
                    group.digits.push(digit);
                }
                _ => groups.push(Group {
                    span: at..end,
                    digits: digit.to_string(),
                    hyphen: apart == 1 && hyphen,
                }),
            }
            apart = 0;
        } else {
            hyphen = HYPHENS.contains(&c);
            if hyphen || c.is_whitespace() || PARENTHESES.contains(&c) {
                apart += 1;
            } else {
                without_dates(&groups, &mut found);
                groups.clear();
                apart = 0;
            }
        }
    }
    without_dates(&groups, &mut found);
    found
}

/// The long numbers among `groups`, which nothing but separators divides,
/// once the dates are taken out.
fn without_dates(mut groups: &[Group], found: &mut Vec<Range<usize>>) {
    while let Some(at) = groups.windows(3).position(is_date) {
        found.extend(long(&groups[..at]));
        groups = &groups[at + 3..];
    }
    found.extend(long(groups));
}

fn long(groups: &[Group]) -> Option<Range<usize>> {
    let digits: usize = groups.iter().map(|group| group.digits.len()).sum();
    (digits > MAX_LEARNED_DIGITS && !is_address(groups))
        .then(|| groups[0].span.start..groups[groups.len() - 1].span.end)
}

/// Year, month and day with hyphens: `2026-12-25`.
fn is_date(groups: &[Group]) -> bool {
    let [year, month, day] = groups else {
        return false;
    };
    let within = |group: &Group, most: usize, range: Range<u32>| {
        group.digits.len() <= most
            && group
                .digits
                .parse()
                .is_ok_and(|value| range.contains(&value))
    };
    month.hyphen
        && day.hyphen
        && within(year, 4, 1900..2100)
        && within(month, 2, 1..13)
        && within(day, 2, 1..32)
}

/// Block, lot, house and room with hyphens: `1-23-45-1203`. Two digits at
/// most but for the last, where a telephone number has a longer group.
fn is_address(groups: &[Group]) -> bool {
    let Some((room, rest)) = groups.split_last() else {
        return false;
    };
    rest.len() <= 3
        && room.digits.len() <= 4
        && rest.iter().all(|group| group.digits.len() <= 2)
        && groups[1..].iter().all(|group| group.hyphen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&str> {
        long_numbers(text)
            .into_iter()
            .map(|span| &text[span])
            .collect()
    }

    #[test]
    fn long_numbers_are_found_whatever_divides_them() {
        // Made-up numbers throughout.
        for number in [
            "09000000000",
            "０９０００００００００",
            "123456789",
            "090-0000-0000",
            "０９０－００００－００００",
            // As the hyphen key types them.
            "090ー0000ー0000",
            "０９０ー００００ー００００",
            "090ｰ0000ｰ0000",
            "03‐0000‐0000",
            "03–0000–0000",
            "03—0000—0000",
            "03―0000―0000",
            "03−0000−0000",
            "03─0000─0000",
            "0000 0000 0000 0000",
            "0000　0000　0000",
            "090 - 0000 - 0000",
            "03(0000)0000",
            "03（0000）0000",
            "0120-000-000",
            "81-3-0000-0000",
            // Branch and account; five groups of two.
            "000-0000000",
            "01 00 00 00 00",
            "12-34-56-78-90",
            // Not a date: a day has two digits, a month is at most 12.
            "2026-12-250000",
            "2026-13-25-00",
        ] {
            assert_eq!(found(number), [number]);
            let sentence = format!("でんわは{number}です、2にん");
            assert_eq!(found(&sentence), [number]);
        }
        // The parenthesis in front is not between digits.
        assert_eq!(found("(03)0000-0000"), ["03)0000-0000"]);
        assert_eq!(
            found("090-0000-0000、03-0000-0000"),
            ["090-0000-0000", "03-0000-0000"]
        );
        assert_eq!(found("2026-12-25 090-0000-0000"), ["090-0000-0000"]);
        assert_eq!(found("090-0000-0000 2026-12-25"), ["090-0000-0000"]);
    }

    #[test]
    fn dates_addresses_and_ordinary_text_are_not() {
        for text in [
            "",
            "ー",
            "12345678",
            "1234-5678",
            "150-0001",
            "2026-12-25",
            "２０２６ー１２ー２５",
            "2026-12-25 10:30",
            "2026ー12ー25　10じ30ぷん",
            "2026-12-25-2026-12-31",
            "2026-1-5 2026-12-31 12345678",
            "2026/12/25 10:30-11:30",
            "2025-2026ねんど",
            "1-23-45-1203",
            "１ー２３ー４５ー１２０３",
            "〒150-0001 とうきょうと1-23-45-1203",
            "1,234,567,890えん",
            "1、234、567、890えん",
            "3.1415 2.7182",
            "10.0.26100.4000",
            "100えんと200えんと300えん",
            "12じ30ぷんー13じ45ふん",
            "らーめん3つ、こーひー2つ",
        ] {
            assert_eq!(found(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn a_range_of_long_amounts_counts_as_one_number() {
        assert_eq!(found("1000-2000えん"), [""; 0]);
        assert_eq!(found("10000-20000えん"), ["10000-20000"]);
        assert_eq!(found("10,000-20,000えん"), [""; 0]);
    }
}
