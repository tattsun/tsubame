//! Admitting a word the dictionary does not have.
//!
//! The verification loop can only pick among lattice paths. When the model
//! wants a character that no path offers, there are two possibilities: the
//! dictionary lacks a word, or the model is drifting away from what was
//! typed (the azooKey article's example is `おだのぶなり`, a figure skater,
//! which a model happily turns into the far more famous `織田信長`,
//! Oda Nobunaga). The two look the same from the model's side, so a proposed
//! word is admitted only when its reading can be *derived*, not when it is
//! merely plausible. Two derivations are implemented here:
//!
//! * **Sequential voicing (rendaku).** `よがけ` may be written `夜駆け` because
//!   the dictionary has `駆け` for `かけ` and a non-initial word can be voiced.
//!   The voiced word may follow a dictionary word that the model wants in
//!   the same stretch of the draft: `夜` of `夜駆け` where the draft has
//!   `ヨガ` for `よが`, `ドコモ` of `ドコモ茸` where it has `ドコモダケ`.
//! * **The iteration mark.** `あかあか` may be written `赤々` because the
//!   dictionary has `赤` for `あか` and `々` repeats the kanji before it,
//!   with its reading.
//!
//! A second one used to be: **numerals**, `45` for `よんじゅうご`, because the
//! reading parses as that number. That is now the engine core's business
//! (`tsubame_core::rewrite`): a search for a text with digits in it is
//! offered the numbers the reading spells, so the verification loop finds
//! `45年` like any other conversion, without asking the model to write it
//! out first. [`Admission::numbers`] says whether it may.
//!
//! For either the model first writes out what it wants (a bounded greedy
//! completion), and the word is then added to the lattice of this request
//! with `Session::add_word`, so the rest of the sentence is still found by
//! the dictionary search and still judged by the model.
//!
//! Anything else the model wants outside the lattice is refused, including
//! `信長` for `のぶなり`: nothing derives that reading.

use tsubame_core::kana::{char_to_hiragana, is_hiragana, is_kanji};
use tsubame_core::{Candidate, Dictionary, Entry};

use crate::scorer::{CompleteRequest, ScoreError, Scorer, Usage};
use crate::verify::{AdmittedWord, Lattice, VerifyRequest};

/// Which words may be admitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    /// Arabic numerals whose value the reading spells. These need no
    /// admission: the verifier's session offers them to a search for digits
    /// (see the module documentation). Off, the session offers none.
    pub numbers: bool,
    /// Dictionary words read with a voiced first sound.
    pub rendaku: bool,
    /// A kanji of the dictionary followed by `々` for its reading said twice.
    pub repeats: bool,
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
            repeats: true,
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
        repeats: false,
        max_chars: 0,
        max_attempts: 0,
    };

    /// Whether nothing is admitted by asking the model to write it out.
    pub fn is_off(&self) -> bool {
        self.max_attempts == 0 || self.max_chars == 0 || !(self.rendaku || self.repeats)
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
/// point, the word is added to the lattice and the best path that
/// uses it is returned.
///
/// Asking the model costs forward passes, and most dead ends are simply the
/// end of a word that is still being typed, so the model is asked only when
/// the model proposed something other than kana and a derivation is possible
/// at all: from the boundary, or after a dictionary word that fits what the
/// model wants, the reading goes on with a voiced sound whose unvoiced form
/// begins a dictionary word, or with a kanji's reading said twice.
pub(crate) fn try_admit<L: Lattice + ?Sized, S: Scorer>(
    options: &Admission,
    lattice: &mut L,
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
    let (text_start, reading_start) = boundaries[boundaries.len() - 1];

    let reading: Vec<char> = request.reading.chars().collect();
    let rest = &reading[reading_start.min(reading.len())..];
    let dict = lattice.dictionary();
    // What the model is known to want from the boundary on.
    let mut known = draft.text[text_start..at].to_string();
    known.push_str(proposal);
    let rules = Rules {
        voicing: options.rendaku,
        voiced_start: reading_start > 0,
        repeats: options.repeats,
    };
    if is_hiragana(char_to_hiragana(proposed)) || !could_derive(&dict, rest, &rules, &known) {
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

    let Some(derived) = derive(&dict, rest, &rules, &wanted) else {
        return Ok(None);
    };
    let Derived {
        lead_chars,
        lead_bytes,
        length,
        surface,
        class,
    } = derived;
    let start = reading_start + lead_chars;
    let end = start + length;
    if !lattice.add_word(start, end, &surface, class) {
        return Ok(None);
    }
    let mut constraint = draft.text[..text_start].to_string();
    constraint.push_str(&wanted[..lead_bytes]);
    constraint.push_str(&surface);
    let Some(candidate) = lattice.constrained(&constraint) else {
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

/// Added to the cost of an admitted word, so that it does not outrank words
/// the dictionary lists outright.
const DERIVED_PENALTY: i16 = 1500;

/// Which derivations may be used.
struct Rules {
    voicing: bool,
    /// Whether a word right at the boundary may be voiced: not at the start
    /// of the reading, where no word comes before it.
    voiced_start: bool,
    repeats: bool,
}

/// A derived word, `surface` for `length` characters of the reading. It
/// comes after `lead_chars` characters that a dictionary word spells as the
/// first `lead_bytes` bytes of what the model wants (none: it starts at the
/// boundary).
struct Derived {
    lead_chars: usize,
    lead_bytes: usize,
    length: usize,
    surface: String,
    class: Entry,
}

/// The dictionary's readings that start `reading` and leave some of it:
/// (characters, entry ids).
fn leads(dict: &Dictionary, reading: &[char]) -> Vec<(usize, std::ops::Range<u32>)> {
    let mut out = Vec::new();
    let mut node = tsubame_core::dict::TRIE_ROOT;
    for (index, &c) in reading
        .iter()
        .enumerate()
        .take(dict.max_key_units().min(reading.len().saturating_sub(1)))
    {
        match dict.child_char(node, c) {
            Some(next) => node = next,
            None => break,
        }
        let entries = dict.node_entries(node);
        if !entries.is_empty() {
            out.push((index + 1, entries));
        }
    }
    out
}

/// Whether a derivation could give a text that starts with `known` (all
/// that is known of what the model wants before it is asked) for `reading`.
fn could_derive(dict: &Dictionary, reading: &[char], rules: &Rules, known: &str) -> bool {
    if could_start(dict, reading, rules, rules.voiced_start, known) {
        return true;
    }
    leads(dict, reading).into_iter().any(|(chars, ids)| {
        ids.into_iter().any(|id| {
            let surface = dict.surface(id);
            // The word and what is known agree as far as both go.
            let after = match known.strip_prefix(surface) {
                Some(after) => after,
                None if surface.starts_with(known) => "",
                None => return false,
            };
            !surface.is_empty() && could_start(dict, &reading[chars..], rules, true, after)
        })
    })
}

/// Whether a derived word could start `reading` and a text that starts with
/// `known` (possibly empty).
fn could_start(
    dict: &Dictionary,
    reading: &[char],
    rules: &Rules,
    voiced_ok: bool,
    known: &str,
) -> bool {
    let voiced = rules.voicing
        && voiced_ok
        && reading
            .first()
            .and_then(|&c| unvoiced(c))
            .is_some_and(|c| dict.child_char(tsubame_core::dict::TRIE_ROOT, c).is_some());
    let mut chars = known.chars();
    let (first, second) = (chars.next(), chars.next());
    let repeat = rules.repeats
        && first.is_none_or(is_kanji)
        && second.is_none_or(|c| c == '々')
        && repeated_kanji(dict, reading, first).is_some();
    voiced || repeat
}

/// The best derived word that `wanted` (what the model writes from the
/// boundary on) starts with, for the start of `reading`: right at the
/// boundary, or after a dictionary word that `wanted` starts with. The one
/// that spells the most of `wanted`, then the one that reads the most.
fn derive(dict: &Dictionary, reading: &[char], rules: &Rules, wanted: &str) -> Option<Derived> {
    let mut best: Option<Derived> = None;
    let mut consider = |derived: Derived| {
        let reach = |d: &Derived| (d.lead_bytes + d.surface.len(), d.lead_chars + d.length);
        if best.as_ref().is_none_or(|b| reach(&derived) > reach(b)) {
            best = Some(derived);
        }
    };
    if let Some((length, surface, class)) =
        derived_word(dict, reading, rules, rules.voiced_start, wanted)
    {
        consider(Derived {
            lead_chars: 0,
            lead_bytes: 0,
            length,
            surface,
            class,
        });
    }
    for (chars, ids) in leads(dict, reading) {
        for id in ids {
            let lead = dict.surface(id);
            let Some(after) = wanted.strip_prefix(lead).filter(|_| !lead.is_empty()) else {
                continue;
            };
            if let Some((length, surface, class)) =
                derived_word(dict, &reading[chars..], rules, true, after)
            {
                consider(Derived {
                    lead_chars: chars,
                    lead_bytes: lead.len(),
                    length,
                    surface,
                    class,
                });
            }
        }
    }
    best
}

/// A derived word that `wanted` starts with, for the start of `reading`:
/// (length of the reading, the word, its class).
fn derived_word(
    dict: &Dictionary,
    reading: &[char],
    rules: &Rules,
    voiced_ok: bool,
    wanted: &str,
) -> Option<(usize, String, Entry)> {
    let voiced = (rules.voicing && voiced_ok)
        .then(|| voiced_word(dict, reading, wanted))
        .flatten();
    let repeated = rules
        .repeats
        .then(|| repeated_word(dict, reading, wanted))
        .flatten();
    match (voiced, repeated) {
        (Some(v), Some(r)) => Some(if (r.1.len(), r.0) > (v.1.len(), v.0) {
            r
        } else {
            v
        }),
        (v, r) => v.or(r),
    }
}

/// If `wanted` starts with a dictionary word for the start of `reading` with
/// its first sound unvoiced: (length of the reading, the word, its class).
/// The word must contain something other than kana, since plain kana is in
/// every lattice already. The longest such word; of words of one length, the
/// one that reads the most (`隣` for `となり`, not for `とな`), then the
/// cheapest.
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
            let entry = dict.entry(id);
            let rank = (surface.len(), length, std::cmp::Reverse(entry.cost));
            if has_non_kana
                && wanted.starts_with(surface)
                && best
                    .as_ref()
                    .is_none_or(|(l, s, e)| rank > (s.len(), *l, std::cmp::Reverse(e.cost)))
            {
                best = Some((length, surface.to_string(), entry));
            }
        }
    }
    best.map(|(length, surface, mut class)| {
        class.cost = class.cost.saturating_add(DERIVED_PENALTY);
        (length, surface, class)
    })
}

// --- The iteration mark -----------------------------------------------------

/// The longest reading that `reading` starts with twice over and that the
/// dictionary has a one-kanji word for (`kanji`, if given): (characters of
/// the reading said once, the entry, cheapest first).
fn repeated_kanji(
    dict: &Dictionary,
    reading: &[char],
    kanji: Option<char>,
) -> Option<(usize, u32)> {
    let mut node = tsubame_core::dict::TRIE_ROOT;
    let mut best = None;
    for half in 1..=(reading.len() / 2).min(dict.max_key_units()) {
        match dict.child_char(node, reading[half - 1]) {
            Some(next) => node = next,
            None => break,
        }
        if reading[..half] != reading[half..2 * half] {
            continue;
        }
        let one_kanji = |id: &u32| {
            let mut chars = dict.surface(*id).chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => is_kanji(c) && kanji.is_none_or(|k| k == c),
                _ => false,
            }
        };
        if let Some(id) = dict
            .node_entries(node)
            .filter(one_kanji)
            .min_by_key(|&id| dict.entry(id).cost)
        {
            best = Some((half, id));
        }
    }
    best
}

/// If `wanted` starts with a kanji and `々`, and `reading` with a reading of
/// that kanji said twice: (length of the reading, the word, its class). The
/// class is that of the kanji written twice if the dictionary has it so
/// (`赤赤`), else that of the kanji.
fn repeated_word(
    dict: &Dictionary,
    reading: &[char],
    wanted: &str,
) -> Option<(usize, String, Entry)> {
    let mut chars = wanted.chars();
    let kanji = chars.next().filter(|&c| is_kanji(c))?;
    if chars.next() != Some('々') {
        return None;
    }
    let (half, id) = repeated_kanji(dict, reading, Some(kanji))?;
    let doubled: String = [kanji, kanji].iter().collect();
    let twice: String = reading[..2 * half].iter().collect();
    let mut class = dict
        .lookup(&twice)
        .filter(|&other| dict.surface(other) == doubled)
        .map(|other| dict.entry(other))
        .min_by_key(|entry| entry.cost)
        .unwrap_or_else(|| dict.entry(id));
    class.cost = class.cost.saturating_add(DERIVED_PENALTY);
    Some((2 * half, format!("{kanji}々"), class))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let repeats_only = Admission {
            rendaku: false,
            ..Admission::default()
        };
        assert!(!repeats_only.is_off());
        let neither = Admission {
            repeats: false,
            ..repeats_only
        };
        assert!(neither.is_off());
    }

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    const ALL: Rules = Rules {
        voicing: true,
        voiced_start: true,
        repeats: true,
    };

    #[test]
    fn derivations() {
        let dict = crate::testutil::dictionary();
        let at_start = Rules {
            voiced_start: false,
            ..ALL
        };
        let found = |reading: &str, rules: &Rules, wanted: &str| {
            derive(&dict, &chars(reading), rules, wanted)
                .map(|d| (d.lead_chars, d.lead_bytes, d.length, d.surface))
        };
        // After a dictionary word the model wants, even at the start.
        assert_eq!(
            found("あさがけ", &at_start, "朝駆け"),
            Some((2, "朝".len(), 2, "駆け".to_string()))
        );
        // Right at the boundary, only where something comes before it.
        assert_eq!(found("がけ", &at_start, "駆け"), None);
        assert_eq!(
            found("がけ", &ALL, "駆け"),
            Some((0, 0, 2, "駆け".to_string()))
        );
        // The longer reading of one spelling.
        assert_eq!(
            found("どなりは", &ALL, "隣は"),
            Some((0, 0, 3, "隣".to_string()))
        );
        // The iteration mark, and a reading not said twice.
        assert_eq!(
            found("あかあか", &at_start, "赤々"),
            Some((0, 0, 4, "赤々".to_string()))
        );
        assert_eq!(found("あかあさ", &ALL, "赤々"), None);
        assert_eq!(found("あかあか", &ALL, "赤赤"), None);
        // Nothing the model wants follows from the reading.
        assert_eq!(found("あさがけ", &ALL, "アサガ毛"), None);
    }

    #[test]
    fn the_model_is_asked_only_where_a_derivation_could_follow() {
        let dict = crate::testutil::dictionary();
        let could = |reading: &str, rules: &Rules, known: &str| {
            could_derive(&dict, &chars(reading), rules, known)
        };
        let at_start = Rules {
            voiced_start: false,
            ..ALL
        };
        assert!(could("あさがけ", &at_start, "朝"));
        assert!(!could("あさがけ", &at_start, "ア"));
        assert!(could("がけ", &ALL, "駆"));
        assert!(!could("がけ", &at_start, "駆"));
        assert!(could("あかあか", &at_start, "赤"));
        assert!(could("あかあか", &at_start, "赤々"));
        assert!(!could("あかあか", &at_start, "垢"));
        let no_repeats = Rules {
            repeats: false,
            ..ALL
        };
        assert!(!could("あかあか", &no_repeats, "赤"));
    }

    #[test]
    fn a_kanji_twice_gives_its_class_to_the_iteration_mark() {
        let dict = crate::testutil::dictionary();
        let doubled = dict
            .lookup("しろしろ")
            .find(|&id| dict.surface(id) == "白白")
            .map(|id| dict.entry(id))
            .unwrap();
        let (length, surface, class) = repeated_word(&dict, &chars("しろしろ"), "白々").unwrap();
        assert_eq!((length, surface.as_str()), (4, "白々"));
        assert_eq!(class.left_id, doubled.left_id);
        assert_eq!(class.cost, doubled.cost + DERIVED_PENALTY);
        // Without one, the kanji's own.
        let single = dict.entry(dict.lookup("あか").next().unwrap());
        let (_, _, class) = repeated_word(&dict, &chars("あかあか"), "赤々").unwrap();
        assert_eq!(class.left_id, single.left_id);
    }
}
