//! Admitting a word the dictionary does not have.
//!
//! The verification loop can only pick among lattice paths. When the model
//! wants a character that no path offers, there are two possibilities: the
//! dictionary lacks a word, or the model is drifting away from what was
//! typed (the azooKey article's example is `おだのぶなり`, a figure skater,
//! which a model happily turns into the far more famous `織田信長`,
//! Oda Nobunaga). The two look the same from the model's side, so a proposed
//! word is admitted only when its reading can be *derived*, not when it is
//! merely plausible. Two derivations are implemented:
//!
//! * **Numerals.** `よんじゅうご` may be written `45` because the reading
//!   parses as that number. Mozc's dictionary has the digits but no numbers
//!   (Mozc rewrites those in a later step that tsubame does not have), while
//!   the model prefers numerals.
//! * **Sequential voicing (rendaku).** `よがけ` may be written `夜駆け` because
//!   the dictionary has `駆け` for `かけ` and a non-initial word can be voiced.
//!
//! In both cases the model first writes out what it wants (a bounded greedy
//! completion), and the word is then added to the lattice of this request
//! with [`Session::add_word`], so the rest of the sentence is still found by
//! the dictionary search and still judged by the model.
//!
//! Anything else the model wants outside the lattice is refused, including
//! `信長` for `のぶなり`: nothing derives that reading.

use tsubame_core::kana::{char_to_hiragana, is_hiragana};
use tsubame_core::{Candidate, Dictionary, Entry, Session};

use crate::scorer::{CompleteRequest, ScoreError, Scorer, Usage};
use crate::verify::{AdmittedWord, VerifyRequest};

/// Which words may be admitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    /// Arabic numerals whose value the reading spells.
    pub numbers: bool,
    /// Dictionary words read with a voiced first sound.
    pub rendaku: bool,
    /// How many characters the model may write to show what it wants. Each
    /// costs a forward pass over one token.
    pub max_chars: usize,
    /// Admissions tried per request, at most.
    pub max_attempts: usize,
}

impl Default for Admission {
    fn default() -> Self {
        Admission {
            numbers: true,
            rendaku: true,
            max_chars: 8,
            max_attempts: 2,
        }
    }
}

impl Admission {
    /// Admit nothing: every result is made of dictionary words.
    pub const OFF: Admission = Admission {
        numbers: false,
        rendaku: false,
        max_chars: 0,
        max_attempts: 0,
    };

    pub fn is_off(&self) -> bool {
        self.max_attempts == 0 || self.max_chars == 0 || !(self.numbers || self.rendaku)
    }
}

pub(crate) struct Admitted {
    pub candidate: Candidate,
    /// Bytes of the candidate's text that the model wrote itself.
    pub confirmed: usize,
    pub word: AdmittedWord,
}

/// What the model wanted and the lattice could not give: at byte `at` of
/// `draft`, text starting with `proposal`.
pub(crate) struct Objection<'a> {
    pub draft: &'a Candidate,
    pub at: usize,
    pub proposal: &'a str,
}

/// Tries to give the model the word it wants at byte `at` of `draft`, where
/// it proposed `proposal` and no lattice path could follow.
///
/// The model continues `draft.text[..at]` by itself; if what it writes there
/// starts with a word whose reading can be derived from the reading at that
/// point, the word is added to the session's lattice and the best path that
/// uses it is returned.
///
/// Asking the model costs forward passes, and most dead ends are simply the
/// end of a word that is still being typed, so the model is asked only when
/// a derivation is possible at all: the reading at that point spells a
/// number and the model proposed a digit, or it starts with a voiced sound
/// whose unvoiced form begins a dictionary word and the model proposed
/// something other than kana.
pub(crate) fn try_admit<S: Scorer>(
    options: &Admission,
    session: &mut Session,
    scorer: &mut S,
    request: &VerifyRequest,
    objection: Objection<'_>,
    usage: &mut Usage,
) -> Result<Option<Admitted>, ScoreError> {
    let Objection {
        draft,
        at,
        proposal,
    } = objection;
    if options.is_off() || !draft.text.is_char_boundary(at) {
        return Ok(None);
    }
    let Some(proposed) = proposal.chars().next() else {
        return Ok(None);
    };
    // The last word boundary of the draft at or before `at`: a new word can
    // start there. `boundaries[i]` is where segment `i` starts, as
    // (bytes of text, characters of reading).
    let mut boundaries = Vec::with_capacity(draft.segments.len());
    let (mut text_at, mut reading_at) = (0, 0);
    for segment in &draft.segments {
        if text_at > at {
            break;
        }
        boundaries.push((text_at, reading_at));
        text_at += segment.surface.len();
        reading_at += segment.reading.chars().count();
    }
    if text_at <= at || boundaries.is_empty() {
        return Ok(None);
    }
    let mut first = boundaries.len() - 1;
    // Digits the draft already has just before belong to the same numeral
    // (`2` + `005`), so a numeral may start at the first of them.
    let all_digits = |i: usize| {
        let surface = &draft.segments[i].surface;
        !surface.is_empty() && surface.chars().all(|c| ascii_digit(c).is_some())
    };
    if boundaries[first].0 == at || all_digits(first) {
        while first > 0 && all_digits(first - 1) {
            first -= 1;
        }
    }
    let (text_start, reading_start) = boundaries[first];

    let reading: Vec<char> = request.reading.chars().collect();
    let rest = &reading[reading_start.min(reading.len())..];
    let dict = session.dictionary().clone();
    let try_number = options.numbers
        && ascii_digit(proposed).is_some()
        && (1..=rest.len().min(8)).any(|n| !numerals_spelled(&rest[..n]).is_empty());
    let try_voiced = options.rendaku
        && reading_start > 0
        && !is_hiragana(char_to_hiragana(proposed))
        && rest
            .first()
            .and_then(|&c| unvoiced(c))
            .is_some_and(|c| dict.child_char(tsubame_core::dict::TRIE_ROOT, c).is_some());
    if !try_number && !try_voiced {
        return Ok(None);
    }

    let completion = scorer.complete(&CompleteRequest {
        left_context: request.left_context.clone(),
        reading: request.reading.clone(),
        prefix: draft.text[..at].to_string(),
        max_chars: options.max_chars,
    })?;
    usage.add(completion.usage);
    // What the model writes from the word boundary on.
    let mut wanted = draft.text[text_start..at].to_string();
    wanted.push_str(&completion.text);

    let found = try_number
        .then(|| numeral(&dict, rest, &wanted))
        .flatten()
        .or_else(|| {
            try_voiced
                .then(|| voiced_word(&dict, rest, &wanted))
                .flatten()
        });
    let Some((length, surface, class)) = found else {
        return Ok(None);
    };
    let (start, end) = (reading_start, reading_start + length);
    if !session.add_word(start, end, &surface, class) {
        return Ok(None);
    }
    let mut constraint = draft.text[..text_start].to_string();
    constraint.push_str(&surface);
    let Some(candidate) = session.candidates_with_prefix(&constraint, 1).pop() else {
        return Ok(None);
    };
    Ok(Some(Admitted {
        candidate,
        confirmed: constraint.len(),
        word: AdmittedWord {
            start,
            end,
            reading: reading[start..end].iter().collect(),
            surface,
            class,
        },
    }))
}

// --- Numerals ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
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

/// The numerals that `kana` spells, as strings of ASCII digits: its value as
/// a number (`にせんご` → `2005`) and, if it is a run of digits, the digits
/// (`ぜろさん` → `03`). Empty if it is not entirely a number.
pub fn numerals_spelled(kana: &[char]) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut at = 0;
    'outer: while at < kana.len() {
        for &(word, token) in NUMBER_WORDS {
            let length = word.chars().count();
            if at + length <= kana.len() && word.chars().eq(kana[at..at + length].iter().copied()) {
                tokens.push(token);
                at += length;
                continue 'outer;
            }
        }
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(value) = positional_value(&tokens) {
        out.push(value.to_string());
    }
    if tokens.len() >= 2 && tokens.iter().all(|t| matches!(t, Token::Digit(_))) {
        out.push(
            tokens
                .iter()
                .map(|t| match t {
                    Token::Digit(d) => char::from(b'0' + *d as u8),
                    _ => unreachable!("checked above"),
                })
                .collect(),
        );
    }
    out
}

/// Value of a number written the Japanese way: groups of up to four digits
/// (thousands, hundreds, tens, ones), each followed by its power of 10^4, in
/// descending order.
fn positional_value(tokens: &[Token]) -> Option<u64> {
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
                if digit.is_some() || d == 0 {
                    return None;
                }
                digit = Some(d);
            }
            Token::Unit(unit) => {
                if unit >= unit_bound {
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
                if group == 0 {
                    return None;
                }
                total = total.checked_add(group.checked_mul(myriad)?)?;
                group = 0;
                unit_bound = u64::MAX;
                myriad_bound = myriad;
            }
        }
    }
    total.checked_add(group + digit.unwrap_or(0))
}

fn ascii_digit(c: char) -> Option<char> {
    match c {
        '0'..='9' => Some(c),
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32),
        _ => None,
    }
}

/// If `wanted` starts with a numeral that the start of `reading` spells:
/// (length of that reading, the numeral as the model wrote it, a class).
fn numeral(dict: &Dictionary, reading: &[char], wanted: &str) -> Option<(usize, String, Entry)> {
    let surface: String = wanted
        .chars()
        .take_while(|&c| ascii_digit(c).is_some())
        .collect();
    let digits: String = surface.chars().filter_map(ascii_digit).collect();
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    // One style of digit only.
    let wide = surface.chars().filter(|c| !c.is_ascii()).count();
    if wide != 0 && wide != digits.len() {
        return None;
    }
    let class = numeral_class(dict)?;
    let longest = reading.len().min(40);
    (1..=longest)
        .rev()
        .find(|&length| numerals_spelled(&reading[..length]).contains(&digits))
        .map(|length| (length, surface, class))
}

/// The context ids and cost the dictionary gives a single written digit.
fn numeral_class(dict: &Dictionary) -> Option<Entry> {
    for reading in ["いち", "に", "さん", "ご", "ろく"] {
        for id in dict.lookup(reading) {
            let mut chars = dict.surface(id).chars();
            if let (Some(c), None) = (chars.next(), chars.next())
                && ascii_digit(c).is_some()
            {
                return Some(dict.entry(id));
            }
        }
    }
    None
}

// --- Sequential voicing -----------------------------------------------------

/// The unvoiced kana that `c` can be the voiced form of.
fn unvoiced(c: char) -> Option<char> {
    Some(match c {
        'が' => 'か',
        'ぎ' => 'き',
        'ぐ' => 'く',
        'げ' => 'け',
        'ご' => 'こ',
        'ざ' => 'さ',
        'じ' => 'し',
        'ず' => 'す',
        'ぜ' => 'せ',
        'ぞ' => 'そ',
        'だ' => 'た',
        'ぢ' => 'ち',
        'づ' => 'つ',
        'で' => 'て',
        'ど' => 'と',
        'ば' | 'ぱ' => 'は',
        'び' | 'ぴ' => 'ひ',
        'ぶ' | 'ぷ' => 'ふ',
        'べ' | 'ぺ' => 'へ',
        'ぼ' | 'ぽ' => 'ほ',
        _ => return None,
    })
}

/// Added to the cost of a word admitted in its voiced form, so that it does
/// not outrank words the dictionary lists outright.
const VOICED_PENALTY: i16 = 1500;

/// If `wanted` starts with a dictionary word for the start of `reading` with
/// its first sound unvoiced: (length of the reading, the word, its class).
/// The word must contain something other than kana, since plain kana is in
/// every lattice already.
fn voiced_word(
    dict: &Dictionary,
    reading: &[char],
    wanted: &str,
) -> Option<(usize, String, Entry)> {
    let first = unvoiced(*reading.first()?)?;
    let mut node = dict.child_char(tsubame_core::dict::TRIE_ROOT, first)?;
    let mut best: Option<(usize, String, Entry)> = None;
    let longest = reading.len().min(dict.max_key_units());
    for length in 1..=longest {
        if length > 1 {
            match dict.child_char(node, reading[length - 1]) {
                Some(next) => node = next,
                None => break,
            }
        }
        for id in dict.node_entries(node) {
            let surface = dict.surface(id);
            let has_non_kana = surface
                .chars()
                .any(|c| !is_hiragana(char_to_hiragana(c)) && c != 'ー');
            if has_non_kana
                && wanted.starts_with(surface)
                && best
                    .as_ref()
                    .is_none_or(|(_, s, _)| surface.len() > s.len())
            {
                let mut class = dict.entry(id);
                class.cost = class.cost.saturating_add(VOICED_PENALTY);
                best = Some((length, surface.to_string(), class));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spelled(kana: &str) -> Vec<String> {
        numerals_spelled(&kana.chars().collect::<Vec<_>>())
    }

    #[test]
    fn parses_numbers() {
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
            ("せんきゅうひゃくきゅうじゅうきゅう", "1999"),
            ("にせんご", "2005"),
            ("はっせん", "8000"),
            ("いちまん", "10000"),
            ("さんまんごせん", "35000"),
            ("いちおくにせんまん", "120000000"),
            ("いっちょう", "1000000000000"),
            ("じゅっ", "10"),
            ("にじゅうろく", "26"),
            ("く", "9"),
        ] {
            assert_eq!(
                spelled(kana).first().map(String::as_str),
                Some(value),
                "{kana}"
            );
        }
    }

    #[test]
    fn digit_runs_are_read_digit_by_digit() {
        assert_eq!(spelled("ぜろさん"), ["03"]);
        assert_eq!(spelled("にぜろぜろご"), ["2005"]);
        // Both a number and nothing else.
        assert_eq!(spelled("にじゅう"), ["20"]);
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
            assert!(spelled(kana).is_empty(), "{kana}: {:?}", spelled(kana));
        }
        // Two digits in a row are a digit run, never a value.
        assert_eq!(spelled("にさん"), ["23"]);
        assert_eq!(spelled("ごぜろ"), ["50"]);
    }

    #[test]
    fn voicing_table() {
        assert_eq!(unvoiced('が'), Some('か'));
        assert_eq!(unvoiced('じ'), Some('し'));
        assert_eq!(unvoiced('ぱ'), Some('は'));
        assert_eq!(unvoiced('か'), None);
        assert_eq!(unvoiced('ん'), None);
    }

    #[test]
    fn off_is_off() {
        assert!(Admission::OFF.is_off());
        assert!(!Admission::default().is_off());
    }
}
