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
//!
//! The one exception is what the user taught about pairs of words: a lesson
//! that holds only directly after one word. A word that such a lesson holds
//! after carries a *tag* and has a summary slot of its own (right id and
//! tag), and a word with such lessons finds its own best predecessor, with
//! the lessons applied ([`State::best_predecessor_after`]).
//! Since dictionary entries for a reading are stored grouped by left id, the
//! inner loop computes one minimum per (reading, left id) group and then
//! touches each entry once.
//!
//! States only depend on words that end at or before them, so appending
//! characters never invalidates existing states: this is what makes the
//! per-keystroke call incremental.

use super::lattice::{
    BOS_WORD, EXTRA_BASE, Lattice, NO_TAG, Pair, SUPPRESS, UNKNOWN_BASE, UNKNOWN_IDENTITY_COST,
    UNKNOWN_KATAKANA, UNKNOWN_KATAKANA_COST, USER_BASE,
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
    /// What the user's lessons about pairs of words call this word, or
    /// [`NO_TAG`].
    pub tag: u32,
}

#[derive(Debug)]
pub(crate) struct State {
    pub pos: u32,
    /// Bytes of the constraint produced on the way here, or [`FREE`].
    pub matched: u32,
    pub incoming: Vec<Incoming>,
    // Summary by right id (and tag), as parallel arrays for a tight scan.
    pub right_ids: Vec<u16>,
    pub tags: Vec<u32>,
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
            tags: Vec::new(),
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

    /// Like [`State::best_predecessor`], for a word with lessons that hold
    /// only directly after some words: `after`, each with the tag of the
    /// word before and the change.
    pub fn best_predecessor_after(&self, row: &[u8], after: &[Pair]) -> Option<(i32, usize)> {
        let mut best_cost = i32::MAX;
        let mut best_slot = usize::MAX;
        for (slot, (&right_id, &cost)) in self.right_ids.iter().zip(&self.costs).enumerate() {
            let mut total = cost + row_cost(row, right_id);
            let tag = self.tags[slot];
            if tag != NO_TAG
                && let Some(pair) = after.iter().find(|p| p.after == tag)
            {
                total = total.saturating_add(pair.change);
            }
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
        match self
            .right_ids
            .iter()
            .zip(&self.tags)
            .position(|(&r, &t)| r == incoming.right_id && t == incoming.tag)
        {
            Some(slot) => {
                if incoming.forward < self.costs[slot] {
                    self.costs[slot] = incoming.forward;
                    self.best[slot] = index;
                }
            }
            None => {
                self.right_ids.push(incoming.right_id);
                self.tags.push(incoming.tag);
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
    /// If set, a result must be exactly the constraint, not merely start
    /// with it.
    exact: bool,
    /// Positions no word may straddle, in ascending order.
    barriers: Vec<u32>,
    /// `(position, bytes)`: a path must have produced exactly that many
    /// bytes of the constraint when it reaches the position. Past the last
    /// one the constraint is satisfied.
    checkpoints: Vec<(u32, u32)>,
    start_right_id: u16,
    /// The lessons about pairs of words of the entries met so far, sorted
    /// by entry and tag: the backward passes need them again.
    pairs: Vec<Pair>,
}

impl Tableau {
    /// A tableau holding only the beginning-of-sentence state. The sentence
    /// starts after a word with right id `start_right_id`: the dictionary's
    /// beginning-of-sentence class, or the class of the word before the
    /// cursor where that is known.
    pub fn new(start_right_id: u16, constraint: &[u8]) -> Self {
        Self::limited(start_right_id, constraint, false, Vec::new())
    }

    /// Like [`Tableau::new`], for a search that must spell exactly
    /// `constraint` (`exact`), or whose words must not straddle any of the
    /// positions in `barriers` (ascending).
    pub fn limited(
        start_right_id: u16,
        constraint: &[u8],
        exact: bool,
        barriers: Vec<u32>,
    ) -> Self {
        let matched = if constraint.is_empty() && !exact {
            FREE
        } else {
            0
        };
        let mut start = State::new(0, matched);
        start.add_linear(Incoming {
            forward: 0,
            from: NO_STATE,
            word: BOS_WORD,
            left_id: start_right_id,
            right_id: start_right_id,
            tag: NO_TAG,
        });
        Tableau {
            states: vec![start],
            first_state: vec![0],
            constraint: constraint.to_vec(),
            exact,
            barriers,
            checkpoints: Vec::new(),
            start_right_id,
            pairs: Vec::new(),
        }
    }

    /// A search for a conversion in phrases: no word straddles any of the
    /// positions in `ends` (ascending, the ends of the phrases), and the
    /// phrase ending at `ends[i]` is spelled exactly `texts[i]`, for as many
    /// texts as are given.
    pub fn phrased(start_right_id: u16, ends: Vec<u32>, texts: &[&str]) -> Self {
        debug_assert!(texts.len() <= ends.len());
        let mut constraint = Vec::new();
        let mut checkpoints = Vec::with_capacity(texts.len());
        for (text, &end) in texts.iter().zip(&ends) {
            constraint.extend_from_slice(text.as_bytes());
            checkpoints.push((end, constraint.len() as u32));
        }
        if !texts.is_empty() {
            // A byte no text contains: a word that says more than a phrase's
            // text contradicts the constraint instead of completing it.
            constraint.push(0xFF);
        }
        let mut tableau = Self::limited(start_right_id, &constraint, false, ends);
        tableau.checkpoints = checkpoints;
        tableau
    }

    /// The class the sentence starts after.
    pub fn start_right_id(&self) -> u16 {
        self.start_right_id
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
    ///
    /// Truncating to nothing also forgets the lessons about pairs met so
    /// far: that is how a search starts again with changed user data.
    pub fn truncate(&mut self, len: usize) {
        if len == 0 {
            self.pairs.clear();
        }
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
        let mut met: Vec<Pair> = Vec::new();

        let records = dict.entry_record_bytes();
        let unknown_id = dict.unknown_id();
        let (constraint, exact) = (&self.constraint[..], self.exact);
        // Words must start at or after the last barrier before `end`.
        let floor = self
            .barriers
            .iter()
            .rev()
            .find(|&&barrier| (barrier as usize) < end)
            .map_or(0, |&barrier| barrier);
        // What a path must have spelled when it arrives here, and whether
        // that is all it has to spell.
        let checkpoint = self
            .checkpoints
            .iter()
            .position(|&(pos, _)| pos as usize == end)
            .map(|at| (self.checkpoints[at].1, at + 1 == self.checkpoints.len()));
        let settle = |matched: u32| match checkpoint {
            None => Some(matched),
            Some((required, last)) => {
                (matched == required).then_some(if last { FREE } else { matched })
            }
        };

        for span in &lattice.ends[end] {
            if span.start < floor {
                continue;
            }
            for source_index in self.states_at(span.start as usize) {
                let source = &self.states[source_index];
                if source.right_ids.is_empty() {
                    continue;
                }
                if exact && source.matched == FREE {
                    // The text is complete; nothing may follow it.
                    continue;
                }

                if span.first >= USER_BASE {
                    // The user's own words: few, each with its own class.
                    for word in span.first..span.first + span.count {
                        let user = lattice.user_word(word);
                        let Some(matched) = advance_constraint(
                            constraint,
                            source.matched,
                            user.surface.as_bytes(),
                            exact,
                        )
                        .and_then(settle) else {
                            continue;
                        };
                        let Some((connect, _)) =
                            source.best_predecessor(dict.connection_row(user.left_id))
                        else {
                            continue;
                        };
                        let incoming = Incoming {
                            forward: connect + user.cost,
                            from: source_index as u32,
                            word,
                            left_id: user.left_id,
                            right_id: user.right_id,
                            tag: NO_TAG,
                        };
                        add(&mut new, scratch, generation, end as u32, matched, incoming);
                    }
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
                        advance_constraint(constraint, source.matched, surface, exact)
                            .and_then(settle)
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
                        tag: NO_TAG,
                    };
                    add(&mut new, scratch, generation, end as u32, matched, incoming);
                    continue;
                }

                if span.first >= EXTRA_BASE {
                    // A word added to this lattice only.
                    let extra = &lattice.extra[(span.first - EXTRA_BASE) as usize];
                    if extra.special && source.matched == FREE {
                        // Nobody asked for the text this word spells.
                        continue;
                    }
                    let Some(matched) = advance_constraint(
                        constraint,
                        source.matched,
                        extra.surface.as_bytes(),
                        exact,
                    )
                    .and_then(settle) else {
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
                        tag: NO_TAG,
                    };
                    add(&mut new, scratch, generation, end as u32, matched, incoming);
                    continue;
                }

                // Dictionary entries, grouped by left id. `adjusts` holds what
                // was learned about some of them; for nearly every span it is
                // empty.
                let adjusts = lattice.adjusts_of(span);
                let context = lattice.context_of(span);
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
                        let mut forward = connect + i32::from(entry.cost);
                        if !adjusts.is_empty() {
                            match adjust_of(adjusts, word) {
                                SUPPRESS => continue,
                                change => forward += change,
                            }
                        }
                        let mut tag = NO_TAG;
                        if let Some(context) = context {
                            tag = context.tag_of(word);
                            let after = context.pairs_of(word);
                            if !after.is_empty() {
                                let Some((own, _)) = source.best_predecessor_after(
                                    dict.connection_row(entry.left_id),
                                    after,
                                ) else {
                                    continue;
                                };
                                forward += own - connect;
                                met.extend_from_slice(after);
                            }
                        }
                        let incoming = Incoming {
                            forward,
                            from: source_index as u32,
                            word,
                            left_id: entry.left_id,
                            right_id: entry.right_id,
                            tag,
                        };
                        add_stamped(target, scratch, generation, incoming);
                    }
                } else {
                    for word in span.first..span.first + span.count {
                        let Some(matched) = advance_constraint(
                            constraint,
                            source.matched,
                            dict.surface_bytes(word),
                            exact,
                        )
                        .and_then(settle) else {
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
                        let mut forward = connect + i32::from(entry.cost);
                        if !adjusts.is_empty() {
                            match adjust_of(adjusts, word) {
                                SUPPRESS => continue,
                                change => forward += change,
                            }
                        }
                        let mut tag = NO_TAG;
                        if let Some(context) = context {
                            tag = context.tag_of(word);
                            let after = context.pairs_of(word);
                            if !after.is_empty() {
                                let Some((own, _)) = source.best_predecessor_after(
                                    dict.connection_row(entry.left_id),
                                    after,
                                ) else {
                                    continue;
                                };
                                forward += own - connect;
                                met.extend_from_slice(after);
                            }
                        }
                        let incoming = Incoming {
                            forward,
                            from: source_index as u32,
                            word,
                            left_id: entry.left_id,
                            right_id: entry.right_id,
                            tag,
                        };
                        add(&mut new, scratch, generation, end as u32, matched, incoming);
                    }
                }
            }
        }
        self.first_state.push(self.states.len() as u32);
        self.states.append(&mut new);
        if !met.is_empty() {
            self.pairs.append(&mut met);
            self.pairs.sort_unstable_by_key(|p| (p.entry, p.after));
            self.pairs.dedup_by_key(|p| (p.entry, p.after));
        }
    }

    /// The lessons of dictionary entry `word` that hold only directly after
    /// some words (see [`State::best_predecessor_after`]); usually none.
    pub fn pairs_of(&self, word: u32) -> &[Pair] {
        if self.pairs.is_empty() || word >= EXTRA_BASE {
            return &[];
        }
        let start = self.pairs.partition_point(|p| p.entry < word);
        let end = start + self.pairs[start..].partition_point(|p| p.entry == word);
        &self.pairs[start..end]
    }

    /// The state at the end of the reading whose paths satisfy the constraint,
    /// if any path does.
    pub fn final_state(&self) -> Option<usize> {
        let index = self.first_state[self.len()] as usize;
        let state = &self.states[index];
        (state.matched == FREE && !state.right_ids.is_empty()).then_some(index)
    }

    /// The state at position `pos` whose paths have satisfied the
    /// constraint, if any path has.
    pub fn free_state_at(&self, pos: usize) -> Option<usize> {
        let index = *self.first_state.get(pos)? as usize;
        let state = &self.states[index];
        (state.matched == FREE && !state.right_ids.is_empty()).then_some(index)
    }

    /// The best path as `(total cost, words)`, where each word is
    /// `(state index, index into that state's incoming list)` in reading order.
    pub fn best_path(&self, dict: &Dictionary) -> Option<(i32, Vec<(u32, u32)>)> {
        let mut state_index = self.final_state()?;
        let mut left_id = dict.eos_left_id();
        // The word to the right: its lessons may hold after some words only.
        let mut after: &[Pair] = &[];
        let mut total = None;
        let mut path = Vec::new();
        loop {
            let state = &self.states[state_index];
            let row = dict.connection_row(left_id);
            let (cost, slot) = if after.is_empty() {
                state.best_predecessor(row)?
            } else {
                state.best_predecessor_after(row, after)?
            };
            total.get_or_insert(cost);
            let incoming_index = state.best[slot];
            let incoming = state.incoming[incoming_index as usize];
            if incoming.word == BOS_WORD {
                break;
            }
            path.push((state_index as u32, incoming_index));
            left_id = incoming.left_id;
            after = self.pairs_of(incoming.word);
            state_index = incoming.from as usize;
        }
        path.reverse();
        Some((total?, path))
    }
}

/// The learned cost change of dictionary entry `word`, from a list sorted by
/// entry id. Lists are a handful of items long.
#[inline]
fn adjust_of(adjusts: &[(u32, i32)], word: u32) -> i32 {
    adjusts
        .iter()
        .find(|&&(entry, _)| entry == word)
        .map_or(0, |&(_, change)| change)
}

/// Applies a word's surface to the constraint. Returns the new `matched`
/// value, or `None` if the word contradicts the constraint. With `exact`, a
/// word may not reach beyond the end of the constraint either.
#[inline]
fn advance_constraint(constraint: &[u8], matched: u32, surface: &[u8], exact: bool) -> Option<u32> {
    if matched == FREE {
        return (!exact).then_some(FREE);
    }
    let rest = &constraint[matched as usize..];
    if exact && surface.len() > rest.len() {
        return None;
    }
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
    if incoming.tag != NO_TAG {
        // A word that a lesson holds after: a slot of its own, found by a
        // linear search (such words are few).
        return target.add_linear(incoming);
    }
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
        target.tags.push(NO_TAG);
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
