//! Prefix search: the dictionary's words whose reading begins with what was
//! typed, best first.
//!
//! The reading trie already groups those words: they are the entries of
//! the subtree under the node of the prefix. But a short prefix has a huge
//! subtree (`か` is the start of about fifty thousand readings), and the
//! best few must be found without looking at all of them. So each node
//! gets a number, computed once for the whole dictionary: the best score
//! of any word in its subtree. The search is then best-first: it expands
//! the node with the lowest such number and stops when the next word it
//! takes out is better than every node still waiting. A handful of
//! expansions per suggestion, whatever the size of the subtree.
//!
//! # The score of a word
//!
//! Its cost in the dictionary plus the cost of starting a sentence with it
//! (the connection from the beginning of a sentence). The second part is
//! what keeps a frequent word that cannot stand first (a particle, the
//! stem of a verb that is only ever written conjugated) from crowding out
//! the words a person starts to type. Words of classes that never start a
//! phrase (particles, auxiliaries, suffixes) are not offered at all.
//!
//! # Cost
//!
//! The numbers are two bytes per trie node (a few megabytes for a dictionary
//! with millions of nodes), built in one pass over the dictionary the first
//! time they are needed; the engine host builds them while it warms up.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::{Dictionary, TRIE_ROOT, class};

/// The best score in the subtree of every node.
#[derive(Debug)]
pub(crate) struct Index {
    bound: Vec<i16>,
}

/// A word found by [`Dictionary::predict`].
#[derive(Clone, PartialEq, Eq)]
pub struct Prediction {
    /// The entry.
    pub id: u32,
    /// Its whole reading.
    pub reading: String,
    /// Its score: lower is better.
    pub score: i32,
}

/// The reading is a word of the dictionary, but what was typed leads to
/// it: its size only.
impl std::fmt::Debug for Prediction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prediction")
            .field("id", &self.id)
            .field("reading_bytes", &self.reading.len())
            .field("score", &self.score)
            .finish()
    }
}

/// Most nodes a search expands before it gives up on finding more: a bound
/// on the time of one search, whatever the dictionary holds.
const MAX_EXPANSIONS: usize = 4096;

/// The number of a node with no word in its subtree that can be offered. No
/// score is stored as this ([`clamp`]).
const NOTHING: i16 = i16::MAX;

fn clamp(score: i32) -> i16 {
    // Below the range: still a lower bound. Above it: the subtree is out of
    // reach anyway.
    score.clamp(i32::from(i16::MIN), i32::from(NOTHING - 1)) as i16
}

impl Index {
    fn build(dict: &Dictionary) -> Index {
        let classes = dict.num_classes();
        let bos = dict.bos_right_id();
        // The cost of starting with a class, or `None` for a class that
        // cannot start a phrase.
        let start: Vec<Option<i32>> = (0..classes)
            .map(|class| {
                let class = class as u16;
                (dict.class_flags(class) & class::DEPENDENT == 0)
                    .then(|| dict.connection_cost(bos, class))
            })
            .collect();
        let nodes = dict.num_nodes() as usize;
        let mut bound = vec![NOTHING; nodes];
        // Breadth-first order: every child comes after its parent.
        for node in (0..nodes as u32).rev() {
            let mut best = i32::from(NOTHING);
            for id in dict.node_entries(node) {
                let entry = dict.entry(id);
                if let Some(Some(start)) = start.get(usize::from(entry.left_id)) {
                    best = best.min(i32::from(entry.cost) + start);
                }
            }
            for child in dict.children(node) {
                best = best.min(i32::from(bound[child as usize]));
            }
            bound[node as usize] = if best >= i32::from(NOTHING) {
                NOTHING
            } else {
                clamp(best)
            };
        }
        Index { bound }
    }
}

/// A node or a word waiting in the search.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Waiting {
    /// A word: the entry, and the path of the node whose reading it has.
    Word { id: u32, path: u32 },
    /// A node, and its index in the path arena.
    Node { node: u32, path: u32 },
}

impl Dictionary {
    fn predict_index(&self) -> &Index {
        self.predict.get_or_init(|| Index::build(self))
    }

    /// Builds what [`Dictionary::predict`] needs, if it has not been built
    /// yet. For a host that wants the first suggestion to be as fast as the
    /// rest: call it while warming up.
    pub fn prepare_predictions(&self) {
        self.predict_index();
    }

    /// Up to `n` words whose reading begins with `prefix` and is longer,
    /// best first. With `next`, the character after the prefix must be one
    /// of those (pending romaji keys narrow what can follow). Words of
    /// classes that never start a phrase are left out; the same reading and
    /// spelling is returned once.
    pub fn predict(&self, prefix: &str, next: Option<&[char]>, n: usize) -> Vec<Prediction> {
        self.predict_if(prefix, next, n, |_, _| true)
    }

    /// [`Dictionary::predict`], of the words that `wanted` takes: it is
    /// given the reading and the spelling. What it refuses does not count
    /// towards `n`; the next best word comes instead.
    pub fn predict_if(
        &self,
        prefix: &str,
        next: Option<&[char]>,
        n: usize,
        wanted: impl Fn(&str, &str) -> bool,
    ) -> Vec<Prediction> {
        if n == 0 || prefix.is_empty() {
            return Vec::new();
        }
        let Some(start) = self.find(prefix) else {
            return Vec::new();
        };
        let index = self.predict_index();
        let bos = self.bos_right_id();
        let score_of = |id: u32| -> Option<i32> {
            let entry = self.entry(id);
            (self.class_flags(entry.left_id) & class::DEPENDENT == 0)
                .then(|| i32::from(entry.cost) + self.connection_cost(bos, entry.left_id))
        };

        // Nodes reached, as (parent path, node), so that a word's reading
        // is rebuilt only when it is returned.
        let mut paths: Vec<(u32, u32)> = Vec::new();
        let mut heap: BinaryHeap<Reverse<(i32, Waiting)>> = BinaryHeap::new();
        let push_node = |heap: &mut BinaryHeap<_>, paths: &mut Vec<(u32, u32)>, parent, node| {
            let bound = index.bound[node as usize];
            if bound == NOTHING {
                return;
            }
            paths.push((parent, node));
            let path = (paths.len() - 1) as u32;
            heap.push(Reverse((i32::from(bound), Waiting::Node { node, path })));
        };
        // The prefix itself is no prediction: start from its children.
        paths.push((u32::MAX, start));
        match next {
            None => {
                for child in self.children(start) {
                    push_node(&mut heap, &mut paths, 0, child);
                }
            }
            Some(next) => {
                for &c in next {
                    let mut units = [0u16; 2];
                    let units = c.encode_utf16(&mut units);
                    let mut node = start;
                    let mut parent = 0u32;
                    let mut found = true;
                    for (at, &unit) in units.iter().enumerate() {
                        match self.child(node, unit) {
                            Some(child) => {
                                node = child;
                                if at + 1 < units.len() {
                                    // The first half of a surrogate pair
                                    // is a node with no words of its own.
                                    paths.push((parent, node));
                                    parent = (paths.len() - 1) as u32;
                                }
                            }
                            None => {
                                found = false;
                                break;
                            }
                        }
                    }
                    if found {
                        push_node(&mut heap, &mut paths, parent, node);
                    }
                }
            }
        }

        let mut out: Vec<Prediction> = Vec::new();
        let mut expansions = 0;
        while let Some(Reverse((score, waiting))) = heap.pop() {
            match waiting {
                Waiting::Word { id, path } => {
                    let reading = self.reading_of(&paths, path, prefix);
                    let surface = self.surface_bytes(id);
                    let seen = out
                        .iter()
                        .any(|p| p.reading == reading && self.surface_bytes(p.id) == surface);
                    if !seen && wanted(&reading, self.surface(id)) {
                        out.push(Prediction { id, reading, score });
                        if out.len() == n {
                            break;
                        }
                    }
                }
                Waiting::Node { node, path } => {
                    expansions += 1;
                    if expansions > MAX_EXPANSIONS {
                        break;
                    }
                    for id in self.node_entries(node) {
                        if let Some(score) = score_of(id) {
                            heap.push(Reverse((score, Waiting::Word { id, path })));
                        }
                    }
                    for child in self.children(node) {
                        push_node(&mut heap, &mut paths, path, child);
                    }
                }
            }
        }
        out
    }

    /// Whether [`Dictionary::predict`] offers `surface` for `reading` to
    /// someone who has typed the beginning of it.
    pub fn predicts(&self, reading: &str, surface: &str) -> bool {
        self.lookup(reading).any(|id| {
            self.surface_bytes(id) == surface.as_bytes()
                && self.class_flags(self.entry(id).left_id) & class::DEPENDENT == 0
        })
    }

    /// The reading of the node at `path`: `prefix` and the labels below it.
    fn reading_of(&self, paths: &[(u32, u32)], path: u32, prefix: &str) -> String {
        let mut units: Vec<u16> = Vec::new();
        let mut at = path;
        // Index 0 is the prefix's node.
        while at != 0 && (at as usize) < paths.len() {
            let (parent, node) = paths[at as usize];
            if node == TRIE_ROOT {
                break;
            }
            units.push(self.label(node));
            at = parent;
        }
        units.reverse();
        let mut reading = prefix.to_string();
        reading.push_str(&String::from_utf16_lossy(&units));
        reading
    }
}

#[cfg(test)]
mod tests {
    use crate::testutil::mini_dict;

    fn words(dict: &crate::Dictionary, prefix: &str, next: Option<&[char]>) -> Vec<String> {
        dict.predict(prefix, next, 100)
            .into_iter()
            .map(|p| format!("{}/{}", p.reading, dict.surface(p.id)))
            .collect()
    }

    #[test]
    fn completions_come_best_first() {
        let dict = mini_dict();
        // Cost plus the cost of starting a sentence with the word; the
        // prefix itself (と, 都) is not a completion of it.
        assert_eq!(
            words(&dict, "と", None),
            [
                "とうきょう/東京",
                "とうきょうと/東京都",
                "とり/鳥",
                // Equal scores: in the order of the dictionary.
                "とう/十",
                "とう/塔",
                "とり/取り"
            ]
        );
        let all = dict.predict("と", None, 100);
        for pair in all.windows(2) {
            assert!(pair[0].score <= pair[1].score, "best first");
        }
        assert_eq!(dict.predict("と", None, 2).len(), 2);
        assert_eq!(
            words(&dict, "きょう", None),
            ["きょうと/京都", "きょうは/教派"]
        );
        // A refused word leaves its place to the next one, and only that
        // spelling for that reading is refused.
        let found = dict.predict_if("と", None, 3, |reading, surface| {
            (reading, surface) != ("とり", "鳥")
        });
        let found: Vec<&str> = found.iter().map(|p| dict.surface(p.id)).collect();
        assert_eq!(found, ["東京", "東京都", "十"]);
        // Readings outside the Basic Multilingual Plane.
        assert_eq!(words(&dict, "\u{1b001}", None), ["\u{1b001}き/駅"]);
        assert!(dict.predict("", None, 3).is_empty());
        assert!(dict.predict("と", None, 0).is_empty());
        assert!(dict.predict("ゔ", None, 3).is_empty());
        // Auxiliaries never start a phrase: です is not offered for で.
        assert!(words(&dict, "で", None).is_empty(), "です is an auxiliary");
    }

    #[test]
    fn pending_keys_narrow_the_next_character() {
        let dict = mini_dict();
        assert_eq!(
            words(&dict, "に", Some(&['わ'])),
            ["にわ/庭", "にわとり/鶏", "にわ/二羽"]
        );
        assert!(words(&dict, "に", Some(&['か'])).is_empty());
        assert_eq!(words(&dict, "と", Some(&['り', 'う'])).len(), 6);
        assert_eq!(
            words(&dict, "", Some(&['と'])),
            Vec::<String>::new(),
            "nothing typed, nothing predicted"
        );
    }
}
