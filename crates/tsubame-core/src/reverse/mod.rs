//! Reverse lookup: from a written text back to its reading.
//!
//! Reconversion (再変換) starts from text that is already in a document,
//! `今日は晴れ`, and needs what the user would have typed for it,
//! `きょうははれ`, so that it can be converted again. [`reading_of`] finds
//! it the way the converter finds a spelling, with the roles swapped: a
//! lattice over the *written* text, in which every word of the system
//! dictionary, the user dictionary and the learned words that is written
//! like a stretch of the text is an edge carrying that word's reading, and
//! the cheapest path under the converter's own costs (word costs, what was
//! learned, connection costs between word classes) is taken. The reading of
//! `行って` therefore depends on what follows it, as its spelling does when
//! converting.
//!
//! What is not looked up:
//!
//! * **Kana** are their own reading (`ネコ` is read `ねこ`), whatever words
//!   they form; the words are still found, for their classes, so that they
//!   help to read the kanji next to them. Half-width katakana are read as
//!   the full-width ones.
//! * **Latin letters and digits**, half- or full-width, are passed through
//!   as they are: `Windows` stays `Windows` in the reading, as it would be
//!   typed in a Latin run, and not `ういんどうず`. A dictionary word that
//!   contains one is not used.
//! * Anything no dictionary writes (a rare kanji, a symbol, an emoji) is
//!   passed through as itself, and converts back to itself.
//!
//! The index that makes the lookup fast is a section of the compiled
//! dictionary (`reverse::index`). A dictionary built before it existed has no such
//! section; reverse lookup then knows only kana, symbols that are their own
//! reading, and the user's words, and passes every kanji through.

pub(crate) mod index;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use crate::convert::SUPPRESS;
use crate::dict::{Dictionary, TRIE_ROOT};
use crate::kana::{char_to_hiragana, is_hiragana};
use crate::user::UserData;
use index::Index;

/// Longest text, in characters, that [`reading_of`] reads. Reconversion
/// works on a phrase or a sentence; the bound keeps time and memory small
/// whatever an application selects.
pub const MAX_TEXT_CHARS: usize = 256;

/// Cost of a kana character read as itself, outside any word. Above the
/// cost of any dictionary word, as for the converter's unknown characters.
const KANA_COST: i32 = 15000;
/// Cost of a character passed through because no word writes it.
const PASSED_COST: i32 = 20000;

/// Where the reading of a word came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A word of the system dictionary.
    System,
    /// A word of the user dictionary, or a word learned from commits.
    User,
    /// Kana outside any word, read as themselves.
    Kana,
    /// Half-width katakana, read as the full-width ones. The converter does
    /// not write half-width katakana, so it cannot spell this word from its
    /// reading by itself.
    HalfWidth,
    /// Passed through unchanged: Latin letters, digits, and anything no
    /// dictionary writes.
    Passed,
}

/// One word of a text, as reverse lookup read it.
#[derive(Clone, PartialEq, Eq)]
pub struct Word {
    /// Its reading, in hiragana (or the text itself where it is passed
    /// through).
    pub reading: String,
    /// How it is written in the text.
    pub surface: String,
    pub source: Source,
    /// The word's classes, as in [`crate::Entry`]; the class of unknown
    /// words where it is not a dictionary word.
    pub left_id: u16,
    pub right_id: u16,
}

/// Lengths only: what is selected in an application is as private as what
/// is typed.
impl std::fmt::Debug for Word {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Word")
            .field("reading_bytes", &self.reading.len())
            .field("surface_bytes", &self.surface.len())
            .field("source", &self.source)
            .finish()
    }
}

/// The reading of a text, word by word.
#[derive(Clone, PartialEq, Eq)]
pub struct Reading {
    /// The whole reading: the words' readings in order.
    pub reading: String,
    /// The words; their surfaces in order are the text.
    pub words: Vec<Word>,
}

impl std::fmt::Debug for Reading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reading")
            .field("reading_bytes", &self.reading.len())
            .field("words", &self.words)
            .finish()
    }
}

/// An edge of the lattice over the text: characters `start..end` read as
/// `reading`.
struct Edge {
    start: usize,
    end: usize,
    left_id: u16,
    right_id: u16,
    cost: i32,
    reading: String,
    source: Source,
}

/// Latin letters and digits, half- and full-width: passed through, never
/// read.
fn is_latin(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '\u{ff10}'..='\u{ff19}' | '\u{ff21}'..='\u{ff3a}' | '\u{ff41}'..='\u{ff5a}')
}

/// Kana read as themselves, and the marks that go with them.
fn is_kana(c: char) -> bool {
    is_hiragana(char_to_hiragana(c)) || c == 'ー'
}

/// The full-width katakana for a half-width one, with a following voiced
/// or semi-voiced mark folded in. Returns the hiragana and how many
/// characters of `chars` it used.
fn half_width_kana(chars: &[char]) -> Option<(String, usize)> {
    // U+FF66..=U+FF9D in order: ｦ ｧ ｨ ｩ ｪ ｫ ｬ ｭ ｮ ｯ ｰ ｱ ... ﾝ
    const TABLE: &str = "をぁぃぅぇぉゃゅょっーあいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわん";
    let first = *chars.first()?;
    let index = (first as u32).checked_sub(0xff66)? as usize;
    let base = TABLE.chars().nth(index)?;
    let mark = chars.get(1).copied();
    let combined = match mark {
        // ﾞ: か → が, う → ゔ
        Some('\u{ff9e}') if base == 'う' => Some('ゔ'),
        Some('\u{ff9e}') if "かきくけこさしすせそたちつてとはひふへほ".contains(base) => {
            char::from_u32(base as u32 + 1)
        }
        // ﾟ: は → ぱ
        Some('\u{ff9f}') if "はひふへほ".contains(base) => char::from_u32(base as u32 + 2),
        _ => None,
    };
    Some(match combined {
        Some(c) => (c.to_string(), 2),
        None => (base.to_string(), 1),
    })
}

/// The user's words that are written somewhere in `text`, and the learned
/// cost changes of system-dictionary entries, from `user`'s index.
struct UserView {
    /// (byte start, byte end, reading, left id, right id, cost)
    words: Vec<(usize, usize, String, u16, u16, i32)>,
    adjusts: HashMap<u32, i32>,
}

impl UserView {
    fn new(user: Option<&UserData>, text: &str) -> Self {
        let mut view = UserView {
            words: Vec::new(),
            adjusts: HashMap::new(),
        };
        let Some(user) = user else {
            return view;
        };
        let inner = user.read();
        for node in &inner.overlay.nodes {
            for &(id, change) in node.adjusts.iter() {
                view.adjusts.insert(id, change);
            }
            for word in &node.words {
                if word.surface.is_empty() || word.surface.chars().any(is_latin) {
                    continue;
                }
                for (start, found) in text.match_indices(&*word.surface) {
                    view.words.push((
                        start,
                        start + found.len(),
                        node.reading.clone(),
                        word.left_id,
                        word.right_id,
                        word.cost,
                    ));
                }
            }
        }
        view
    }
}

/// Reads `text` back: the reading the user would type for it, word by
/// word.
///
/// `user` adds the user dictionary and what was learned; with learning
/// switched off only the user dictionary counts, as when converting. `None`
/// for an empty text, one longer than [`MAX_TEXT_CHARS`], or one with a
/// control character (a line break: reconversion is of one line).
pub fn reading_of(dict: &Dictionary, user: Option<&UserData>, text: &str) -> Option<Reading> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || chars.len() > MAX_TEXT_CHARS || chars.iter().any(|c| c.is_control()) {
        return None;
    }
    let n = chars.len();
    // Byte offset of every character, and of the end.
    let mut offsets: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    offsets.push(text.len());
    let char_at = |byte: usize| offsets.binary_search(&byte).ok();

    let user_view = UserView::new(user, text);
    let unknown = dict.unknown_id();
    let number = dict.pos_class("number");
    let mut edges: Vec<Edge> = Vec::new();
    let mut readings: HashMap<u32, String> = HashMap::new();
    let mut system =
        |edges: &mut Vec<Edge>, start: usize, end: usize, id: u32, reading: Option<&str>| {
            let change = user_view.adjusts.get(&id).copied().unwrap_or(0);
            if change == SUPPRESS {
                return;
            }
            let reading = match reading {
                Some(reading) => reading.to_string(),
                None => readings
                    .entry(id)
                    .or_insert_with(|| dict.reading_of_entry(id))
                    .clone(),
            };
            if reading.is_empty() {
                return;
            }
            let entry = dict.entry(id);
            edges.push(Edge {
                start,
                end,
                left_id: entry.left_id,
                right_id: entry.right_id,
                cost: i32::from(entry.cost).saturating_add(change),
                reading,
                source: Source::System,
            });
        };

    let index = Index::new(dict);
    for start in 0..n {
        let rest = &text[offsets[start]..];
        // Words written with kanji and the like, from the index.
        index.prefixes_of(rest, |end_byte, id| {
            let surface = &rest[..end_byte];
            if surface.chars().any(is_latin) {
                return;
            }
            if let Some(end) = char_at(offsets[start] + end_byte) {
                system(&mut edges, start, end, id, None);
            }
        });
        // Words that are their reading in kana (and symbols that are their
        // own reading), through the reading trie.
        let mut node = TRIE_ROOT;
        let mut reading = String::new();
        for end in start + 1..=n {
            let c = char_to_hiragana(chars[end - 1]);
            let Some(next) = dict.child_char(node, c) else {
                break;
            };
            node = next;
            reading.push(c);
            let surface = &text[offsets[start]..offsets[end]];
            if surface.chars().any(is_latin) {
                break;
            }
            for id in dict.node_entries(node) {
                if dict.surface_bytes(id) == surface.as_bytes() {
                    system(&mut edges, start, end, id, Some(&reading));
                }
            }
        }
        // One character on its own.
        let c = chars[start];
        if half_width_kana(&chars[start..]).is_some() {
            // A run of half-width katakana is one word: the converter cannot
            // write it, and it is one stretch of foreign text.
            let (mut reading, mut used) = (String::new(), 0);
            while let Some((kana, len)) = half_width_kana(&chars[start + used..]) {
                reading.push_str(&kana);
                used += len;
            }
            edges.push(Edge {
                start,
                end: start + used,
                left_id: unknown,
                right_id: unknown,
                cost: KANA_COST,
                reading,
                source: Source::HalfWidth,
            });
        } else if c.is_ascii_digit() || ('\u{ff10}'..='\u{ff19}').contains(&c) {
            // A number, as one word of the dictionary's class for numbers:
            // what follows it is read as a counter (`8月` is `8がつ`).
            let used = chars[start..]
                .iter()
                .take_while(|c| c.is_ascii_digit() || ('\u{ff10}'..='\u{ff19}').contains(*c))
                .count();
            let class = number.unwrap_or(unknown);
            edges.push(Edge {
                start,
                end: start + used,
                left_id: class,
                right_id: class,
                cost: PASSED_COST,
                reading: chars[start..start + used].iter().collect(),
                source: Source::Passed,
            });
        } else if is_kana(c) {
            edges.push(Edge {
                start,
                end: start + 1,
                left_id: unknown,
                right_id: unknown,
                cost: KANA_COST,
                reading: char_to_hiragana(c).to_string(),
                source: Source::Kana,
            });
        } else {
            edges.push(Edge {
                start,
                end: start + 1,
                left_id: unknown,
                right_id: unknown,
                cost: PASSED_COST,
                reading: c.to_string(),
                source: Source::Passed,
            });
        }
    }
    for (start, end, reading, left_id, right_id, cost) in user_view.words {
        if let (Some(start), Some(end)) = (char_at(start), char_at(end)) {
            edges.push(Edge {
                start,
                end,
                left_id,
                right_id,
                cost,
                reading,
                source: Source::User,
            });
        }
    }

    best_path(dict, &chars, &edges)
}

/// The cheapest path through the lattice, as words.
fn best_path(dict: &Dictionary, chars: &[char], edges: &[Edge]) -> Option<Reading> {
    let n = chars.len();
    let mut ending: Vec<Vec<usize>> = vec![Vec::new(); n + 1];
    for (at, edge) in edges.iter().enumerate() {
        ending[edge.end].push(at);
    }
    // Per edge: the cheapest cost of a path from the start through it, and
    // the edge before it on that path.
    let mut best: Vec<Option<(i64, Option<usize>)>> = vec![None; edges.len()];
    // Edges in order of their end, so that every predecessor is done first.
    for end in 1..=n {
        for &at in &ending[end] {
            let edge = &edges[at];
            let entry = i64::from(edge.cost);
            let found = if edge.start == 0 {
                Some((
                    entry + i64::from(dict.connection_cost(dict.bos_right_id(), edge.left_id)),
                    None,
                ))
            } else {
                ending[edge.start]
                    .iter()
                    .filter_map(|&before| {
                        let (cost, _) = best[before]?;
                        let link = dict.connection_cost(edges[before].right_id, edge.left_id);
                        Some((cost + i64::from(link) + entry, Some(before)))
                    })
                    .min_by_key(|&(cost, _)| cost)
            };
            best[at] = found;
        }
    }
    let (_, last) = ending[n]
        .iter()
        .filter_map(|&at| {
            let (cost, _) = best[at]?;
            let link = dict.connection_cost(edges[at].right_id, dict.eos_left_id());
            Some((cost + i64::from(link), at))
        })
        .min_by_key(|&(cost, _)| cost)?;

    let mut path = vec![last];
    while let Some((_, Some(before))) = best[*path.last()?] {
        path.push(before);
    }
    path.reverse();
    let words: Vec<Word> = path
        .into_iter()
        .map(|at| {
            let edge = &edges[at];
            Word {
                reading: edge.reading.clone(),
                surface: chars[edge.start..edge.end].iter().collect(),
                source: edge.source,
                left_id: edge.left_id,
                right_id: edge.right_id,
            }
        })
        .collect();
    Some(Reading {
        reading: words.iter().map(|w| w.reading.as_str()).collect(),
        words,
    })
}
