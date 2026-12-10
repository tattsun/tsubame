//! The Viterbi forward pass over a [`Lattice`].
//!
//! A *state* is a position in the reading together with how much of an optional
//! prefix constraint has been produced so far. Without a constraint there is
//! exactly one state per position.
//!
//! For each state the tableau keeps
//!
//! * `incoming`: every word that can end there, with the cost of the best path
//!   from the beginning of the sentence through that word, and
//! * a summary of `incoming` with one slot per distinct right id: the cheapest
//!   such word. This is all that later words need, because the connection cost
//!   depends on the previous word only through its right id.
//!
//! A word starting at a state therefore costs one pass over that summary to
//! find its best predecessor, and words that share a left id share the result.
//! Since dictionary entries for a reading are stored grouped by left id, the
//! inner loop computes one minimum per (reading, left id) group and then
//! touches each entry once.
//!
//! States only depend on words that end at or before them, so appending
//! characters never invalidates existing states: this is what makes the
//! per-keystroke call incremental.

use super::lattice::{
    BOS_WORD, EXTRA_BASE, Lattice, UNKNOWN_BASE, UNKNOWN_IDENTITY_COST, UNKNOWN_KATAKANA,
    UNKNOWN_KATAKANA_COST,
};
use crate::dict::{Dictionary, decode_entry, row_cost};

/// `matched` value of a state whose constraint is fully satisfied.
pub(crate) const FREE: u32 = u32::MAX;
/// `from` value of the pseudo word at the beginning of the sentence.
pub(crate) const NO_STATE: u32 = u32::MAX;

/// A word arriving at a state.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Incoming {
    /// Cost of the best path from the start of the sentence through this word.
    pub forward: i32,
    /// State the word starts at.
    pub from: u32,
    /// Dictionary entry id, or an `UNKNOWN_*` / `BOS_WORD` id.
    pub word: u32,
    pub left_id: u16,
    pub right_id: u16,
}

#[derive(Debug)]
pub(crate) struct State {
    pub pos: u32,
    /// Bytes of the constraint produced on the way here, or [`FREE`].
    pub matched: u32,
    pub incoming: Vec<Incoming>,
    // Summary by right id, as parallel arrays for a tight scan.
    pub right_ids: Vec<u16>,
    pub costs: Vec<i32>,
    /// Index into `incoming` of the cheapest word with that right id.
    pub best: Vec<u32>,
}

impl State {
    fn new(pos: u32, matched: u32) -> Self {
        State {
            pos,
            matched,
            incoming: Vec::new(),
            right_ids: Vec::new(),
            costs: Vec::new(),
            best: Vec::new(),
        }
    }

    /// The cheapest way to continue from this state with a word whose left id
    /// selects `row` of the connection matrix: (cost, summary slot).
    #[inline]
    pub fn best_predecessor(&self, row: &[u8]) -> Option<(i32, usize)> {
        let mut best_cost = i32::MAX;
        let mut best_slot = usize::MAX;
        for (slot, (&right_id, &cost)) in self.right_ids.iter().zip(&self.costs).enumerate() {
            let total = cost + row_cost(row, right_id);
            if total < best_cost {
                best_cost = total;
                best_slot = slot;
            }
        }
        (best_slot != usize::MAX).then_some((best_cost, best_slot))
    }

    #[inline]
    fn add_linear(&mut self, incoming: Incoming) {
        let index = self.incoming.len() as u32;
        self.incoming.push(incoming);
        match self.right_ids.iter().position(|&r| r == incoming.right_id) {
            Some(slot) => {
                if incoming.forward < self.costs[slot] {
                    self.costs[slot] = incoming.forward;
                    self.best[slot] = index;
                }
            }
            None => {
                self.right_ids.push(incoming.right_id);
                self.costs.push(incoming.forward);
                self.best.push(index);
            }
        }
    }
}

/// Reusable lookup table from right id to summary slot, valid for one target
/// state at a time (tracked by a generation stamp so it never needs clearing).
#[derive(Debug)]
pub(crate) struct Scratch {
    stamp: Vec<u32>,
    slot: Vec<u32>,
    generation: u32,
}

impl Scratch {
    pub fn new(num_classes: usize) -> Self {
        Scratch {
            stamp: vec![0; num_classes],
            slot: vec![0; num_classes],
            generation: 0,
        }
    }

    fn next_generation(&mut self) -> u32 {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.stamp.fill(0);
            self.generation = 1;
        }
        self.generation
    }
}

#[derive(Debug)]
pub(crate) struct Tableau {
    pub states: Vec<State>,
    /// `first_state[p]` is the index of the first state at position `p`;
    /// states are stored in position order.
    first_state: Vec<u32>,
    /// UTF-8 bytes every result must start with (empty: no constraint).
    constraint: Vec<u8>,
}

impl Tableau {
    /// A tableau holding only the beginning-of-sentence state.
    pub fn new(start_right_id: u16, constraint: &[u8]) -> Self {
        let matched = if constraint.is_empty() { FREE } else { 0 };
        let mut start = State::new(0, matched);
        start.add_linear(Incoming {
            forward: 0,
            from: NO_STATE,
            word: BOS_WORD,
            left_id: start_right_id,
            right_id: start_right_id,
        });
        Tableau {
            states: vec![start],
            first_state: vec![0],
            constraint: constraint.to_vec(),
        }
    }

    /// Number of positions processed, not counting position 0.
    pub fn len(&self) -> usize {
        self.first_state.len() - 1
    }

    fn states_at(&self, pos: usize) -> std::ops::Range<usize> {
        let start = self.first_state[pos] as usize;
        let end = self
            .first_state
            .get(pos + 1)
            .map_or(self.states.len(), |&s| s as usize);
        start..end
    }

    /// Drops all states after position `len`.
    pub fn truncate(&mut self, len: usize) {
        if len >= self.len() {
            return;
        }
        self.states.truncate(self.first_state[len + 1] as usize);
        self.first_state.truncate(len + 1);
    }

    /// Processes the words ending at the next position (`self.len() + 1`).
    pub fn extend(&mut self, dict: &Dictionary, lattice: &Lattice, scratch: &mut Scratch) {
        let end = self.len() + 1;
        // States for the new position are built on the side, so that earlier
        // states can be read while these are written. The unconstrained state
        // always comes first.
        let mut new = vec![State::new(end as u32, FREE)];
        let generation = scratch.next_generation();

        let records = dict.entry_record_bytes();
        let unknown_id = dict.unknown_id();

        for span in &lattice.ends[end] {
            for source_index in self.states_at(span.start as usize) {
                let source = &self.states[source_index];
                if source.right_ids.is_empty() {
                    continue;
                }

                if span.first >= UNKNOWN_BASE {
                    let cost = if span.first == UNKNOWN_KATAKANA {
                        UNKNOWN_KATAKANA_COST
                    } else {
                        UNKNOWN_IDENTITY_COST
                    };
                    let mut buf = [0u8; 4];
                    let surface = lattice
                        .unknown_surface(span.first, end)
                        .encode_utf8(&mut buf)
                        .as_bytes();
                    let Some(matched) =
                        advance_constraint(&self.constraint, source.matched, surface)
                    else {
                        continue;
                    };
                    let Some((connect, _)) =
                        source.best_predecessor(dict.connection_row(unknown_id))
                    else {
                        continue;
                    };
                    let incoming = Incoming {
                        forward: connect + cost,
                        from: source_index as u32,
                        word: span.first,
                        left_id: unknown_id,
                        right_id: unknown_id,
                    };
                    add(&mut new, scratch, generation, end as u32, matched, incoming);
                    continue;
                }

                if span.first >= EXTRA_BASE {
                    // A word added to this lattice only.
                    let extra = &lattice.extra[(span.first - EXTRA_BASE) as usize];
                    let Some(matched) = advance_constraint(
                        &self.constraint,
                        source.matched,
                        extra.surface.as_bytes(),
                    ) else {
                        continue;
                    };
                    let Some((connect, _)) =
                        source.best_predecessor(dict.connection_row(extra.left_id))
                    else {
                        continue;
                    };
                    let incoming = Incoming {
                        forward: connect + extra.cost,
                        from: source_index as u32,
                        word: span.first,
                        left_id: extra.left_id,
                        right_id: extra.right_id,
                    };
                    add(&mut new, scratch, generation, end as u32, matched, incoming);
                    continue;
                }

                // Dictionary entries, grouped by left id.
                let mut group_left_id = u32::MAX;
                let mut connect = 0;
                if source.matched == FREE {
                    let target = &mut new[0];
                    for word in span.first..span.first + span.count {
                        let entry = decode_entry(records, word);
                        if u32::from(entry.left_id) != group_left_id {
                            group_left_id = u32::from(entry.left_id);
                            connect =
                                match source.best_predecessor(dict.connection_row(entry.left_id)) {
                                    Some((cost, _)) => cost,
                                    None => break,
                                };
                        }
                        let incoming = Incoming {
                            forward: connect + i32::from(entry.cost),
                            from: source_index as u32,
                            word,
                            left_id: entry.left_id,
                            right_id: entry.right_id,
                        };
                        add_stamped(target, scratch, generation, incoming);
                    }
                } else {
                    for word in span.first..span.first + span.count {
                        let Some(matched) = advance_constraint(
                            &self.constraint,
                            source.matched,
                            dict.surface_bytes(word),
                        ) else {
                            continue;
                        };
                        let entry = decode_entry(records, word);
                        if u32::from(entry.left_id) != group_left_id {
                            group_left_id = u32::from(entry.left_id);
                            connect =
                                match source.best_predecessor(dict.connection_row(entry.left_id)) {
                                    Some((cost, _)) => cost,
                                    None => break,
                                };
                        }
                        let incoming = Incoming {
                            forward: connect + i32::from(entry.cost),
                            from: source_index as u32,
                            word,
                            left_id: entry.left_id,
                            right_id: entry.right_id,
                        };
                        add(&mut new, scratch, generation, end as u32, matched, incoming);
                    }
                }
            }
        }
        self.first_state.push(self.states.len() as u32);
        self.states.append(&mut new);
    }

    /// The state at the end of the reading whose paths satisfy the constraint,
    /// if any path does.
    pub fn final_state(&self) -> Option<usize> {
        let index = self.first_state[self.len()] as usize;
        let state = &self.states[index];
        (state.matched == FREE && !state.right_ids.is_empty()).then_some(index)
    }

    /// The best path as `(total cost, words)`, where each word is
    /// `(state index, index into that state's incoming list)` in reading order.
    pub fn best_path(&self, dict: &Dictionary) -> Option<(i32, Vec<(u32, u32)>)> {
        let mut state_index = self.final_state()?;
        let mut left_id = dict.eos_left_id();
        let mut total = None;
        let mut path = Vec::new();
        loop {
            let state = &self.states[state_index];
            let (cost, slot) = state.best_predecessor(dict.connection_row(left_id))?;
            total.get_or_insert(cost);
            let incoming_index = state.best[slot];
            let incoming = state.incoming[incoming_index as usize];
            if incoming.word == BOS_WORD {
                break;
            }
            path.push((state_index as u32, incoming_index));
            left_id = incoming.left_id;
            state_index = incoming.from as usize;
        }
        path.reverse();
        Some((total?, path))
    }
}

/// Applies a word's surface to the constraint. Returns the new `matched`
/// value, or `None` if the word contradicts the constraint.
#[inline]
fn advance_constraint(constraint: &[u8], matched: u32, surface: &[u8]) -> Option<u32> {
    if matched == FREE {
        return Some(FREE);
    }
    let rest = &constraint[matched as usize..];
    let overlap = rest.len().min(surface.len());
    if rest[..overlap] != surface[..overlap] {
        return None;
    }
    if overlap == rest.len() {
        Some(FREE)
    } else {
        Some(matched + overlap as u32)
    }
}

/// Adds a word to the summary of the single state that `scratch` currently
/// indexes (the unconstrained state at the position being processed).
#[inline]
fn add_stamped(target: &mut State, scratch: &mut Scratch, generation: u32, incoming: Incoming) {
    let index = target.incoming.len() as u32;
    target.incoming.push(incoming);
    let right_id = usize::from(incoming.right_id);
    if scratch.stamp[right_id] == generation {
        let slot = scratch.slot[right_id] as usize;
        if incoming.forward < target.costs[slot] {
            target.costs[slot] = incoming.forward;
            target.best[slot] = index;
        }
    } else {
        scratch.stamp[right_id] = generation;
        scratch.slot[right_id] = target.right_ids.len() as u32;
        target.right_ids.push(incoming.right_id);
        target.costs.push(incoming.forward);
        target.best.push(index);
    }
}

/// Adds a word to the state `(pos, matched)` among the states being built,
/// creating it if needed. `new[0]` is the unconstrained state.
#[inline]
fn add(
    new: &mut Vec<State>,
    scratch: &mut Scratch,
    generation: u32,
    pos: u32,
    matched: u32,
    incoming: Incoming,
) {
    if matched == FREE {
        return add_stamped(&mut new[0], scratch, generation, incoming);
    }
    // States still inside the constraint are few and small: search linearly.
    let index = match new.iter().position(|s| s.matched == matched) {
        Some(index) => index,
        None => {
            new.push(State::new(pos, matched));
            new.len() - 1
        }
    };
    new[index].add_linear(incoming);
}
