//! N-best path enumeration.
//!
//! Paths are enumerated from the end of the sentence backwards, best first.
//! The forward pass already knows, for every word, the cost of the best path
//! from the start of the sentence through it, so the priority of a partial
//! path (a suffix of the sentence) is exact: popping in priority order yields
//! complete paths in order of total cost, and the first one is the Viterbi
//! path.
//!
//! A position can have thousands of incoming words, so predecessors are not
//! pushed eagerly. For each (state, left id of the word on the right) the
//! incoming words are ranked lazily, and a heap item is a cursor into that
//! ranking: popping it yields the word at its rank and pushes at most two
//! items, the next rank and the first rank one word further left.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use super::lattice::BOS_WORD;
use super::tableau::Tableau;
use crate::dict::{Dictionary, row_cost};

const NO_PARENT: u32 = u32::MAX;

/// Incoming words of one state ranked for one left id, sorted lazily.
struct Ranking {
    /// (forward cost + connection cost, index into the state's incoming list).
    items: Vec<(i32, u32)>,
    /// `items[..sorted]` is in final order.
    sorted: usize,
}

impl Ranking {
    fn get(&mut self, rank: usize) -> Option<(i32, u32)> {
        if rank >= self.items.len() {
            return None;
        }
        if rank >= self.sorted {
            // Sort a geometrically growing head; most rankings are only ever
            // asked for their first few items.
            let target = (self.sorted * 4).max(8).max(rank + 1).min(self.items.len());
            let tail = &mut self.items[self.sorted..];
            let take = target - self.sorted;
            if take < tail.len() {
                tail.select_nth_unstable(take - 1);
            }
            tail[..take].sort_unstable();
            self.sorted = target;
        }
        Some(self.items[rank])
    }
}

/// A cursor into a ranking, plus the partial path to its right.
#[derive(PartialEq, Eq)]
struct Item {
    /// Exact cost of the best complete path through this item.
    total: i32,
    /// Insertion order, to make ties deterministic.
    sequence: u32,
    /// Cost of the partial path to the right, including the end of sentence.
    suffix: i32,
    /// Arena index of the word to the right, or `NO_PARENT`.
    parent: u32,
    state: u32,
    left_id: u16,
    rank: u32,
}

impl Ord for Item {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap is a max-heap; reverse to pop the cheapest first.
        (other.total, other.sequence).cmp(&(self.total, self.sequence))
    }
}

impl PartialOrd for Item {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Iterator over paths in order of increasing cost.
pub(crate) struct NBest<'a> {
    dict: &'a Dictionary,
    tableau: &'a Tableau,
    heap: BinaryHeap<Item>,
    /// Chosen words: (state, incoming index, parent).
    arena: Vec<(u32, u32, u32)>,
    rankings: HashMap<(u32, u16), Ranking>,
    sequence: u32,
}

impl<'a> NBest<'a> {
    /// Paths over the whole reading.
    pub fn new(dict: &'a Dictionary, tableau: &'a Tableau) -> Self {
        Self::ending_at(dict, tableau, tableau.final_state(), dict.eos_left_id())
    }

    /// Paths from the start of the reading to `state`, ranked as if a word
    /// with left id `next_left_id` followed.
    pub fn ending_at(
        dict: &'a Dictionary,
        tableau: &'a Tableau,
        state: Option<usize>,
        next_left_id: u16,
    ) -> Self {
        let mut search = NBest {
            dict,
            tableau,
            heap: BinaryHeap::new(),
            arena: Vec::new(),
            rankings: HashMap::new(),
            sequence: 0,
        };
        if let Some(state) = state {
            search.push(0, NO_PARENT, state as u32, next_left_id, 0);
        }
        search
    }

    fn ranked(&mut self, state: u32, left_id: u16, rank: u32) -> Option<(i32, u32)> {
        let (dict, tableau) = (self.dict, self.tableau);
        self.rankings
            .entry((state, left_id))
            .or_insert_with(|| {
                let row = dict.connection_row(left_id);
                let items = tableau.states[state as usize]
                    .incoming
                    .iter()
                    .enumerate()
                    .map(|(i, w)| (w.forward + row_cost(row, w.right_id), i as u32))
                    .collect();
                Ranking { items, sorted: 0 }
            })
            .get(rank as usize)
    }

    fn push(&mut self, suffix: i32, parent: u32, state: u32, left_id: u16, rank: u32) {
        if let Some((key, _)) = self.ranked(state, left_id, rank) {
            self.sequence += 1;
            self.heap.push(Item {
                total: suffix + key,
                sequence: self.sequence,
                suffix,
                parent,
                state,
                left_id,
                rank,
            });
        }
    }

    /// The next-best path: `(cost, words)` with words in reading order as
    /// `(state index, index into that state's incoming list)`.
    pub fn next_path(&mut self) -> Option<(i32, Vec<(u32, u32)>)> {
        while let Some(item) = self.heap.pop() {
            let (key, incoming_index) = self.ranked(item.state, item.left_id, item.rank)?;
            self.push(
                item.suffix,
                item.parent,
                item.state,
                item.left_id,
                item.rank + 1,
            );
            let incoming =
                self.tableau.states[item.state as usize].incoming[incoming_index as usize];
            if incoming.word == BOS_WORD {
                let mut words = Vec::new();
                let mut at = item.parent;
                while at != NO_PARENT {
                    let (state, index, parent) = self.arena[at as usize];
                    words.push((state, index));
                    at = parent;
                }
                return Some((item.total, words));
            }
            // `key - forward` is the connection cost to the word on the right,
            // and `forward` minus the best continuation to the left is the
            // word's own cost, so the new suffix needs no dictionary access.
            let Some((best_left, _)) = self.ranked(incoming.from, incoming.left_id, 0) else {
                continue;
            };
            let suffix = item.suffix + (key - incoming.forward) + (incoming.forward - best_left);
            let element = self.arena.len() as u32;
            self.arena.push((item.state, incoming_index, item.parent));
            self.push(suffix, element, incoming.from, incoming.left_id, 0);
        }
        None
    }
}
