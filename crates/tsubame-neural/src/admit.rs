//! Admitting a word the dictionary does not have.
//!
//! The verification loop can only pick among lattice paths. When the model
//! wants a character that no path offers, there are two possibilities: the
//! dictionary lacks a word, or the model is drifting away from what was
//! typed (the azooKey article's example is `おだのぶなり`, a figure skater,
//! which a model happily turns into the far more famous `織田信長`,
//! Oda Nobunaga). The two look the same from the model's side, so a proposed
//! word is admitted only when its reading can be *derived*, not when it is
//! merely plausible. One derivation is implemented here:
//!
//! * **Sequential voicing (rendaku).** `よがけ` may be written `夜駆け` because
//!   the dictionary has `駆け` for `かけ` and a non-initial word can be voiced.
//!
//! A second one used to be: **numerals**, `45` for `よんじゅうご`, because the
//! reading parses as that number. That is now the engine core's business
//! (`tsubame_core::rewrite`): a search for a text with digits in it is
//! offered the numbers the reading spells, so the verification loop finds
//! `45年` like any other conversion, without asking the model to write it
//! out first. [`Admission::numbers`] says whether it may.
//!
//! For voicing the model first writes out what it wants (a bounded greedy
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
    /// Arabic numerals whose value the reading spells. These need no
    /// admission: the verifier's session offers them to a search for digits
    /// (see the module documentation). Off, the session offers none.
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

    /// Whether nothing is admitted by asking the model to write it out.
    pub fn is_off(&self) -> bool {
        self.max_attempts == 0 || self.max_chars == 0 || !self.rendaku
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
/// a derivation is possible at all: the reading at that point starts with a
/// voiced sound whose unvoiced form begins a dictionary word and the model
/// proposed something other than kana.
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
    let (text_start, reading_start) = boundaries[boundaries.len() - 1];

    let reading: Vec<char> = request.reading.chars().collect();
    let rest = &reading[reading_start.min(reading.len())..];
    let dict = session.dictionary().clone();
    let try_voiced = options.rendaku
        && reading_start > 0
        && !is_hiragana(char_to_hiragana(proposed))
        && rest
            .first()
            .and_then(|&c| unvoiced(c))
            .is_some_and(|c| dict.child_char(tsubame_core::dict::TRIE_ROOT, c).is_some());
    if !try_voiced {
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

    let Some((length, surface, class)) = voiced_word(&dict, rest, &wanted) else {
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
