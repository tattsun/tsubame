//! The user's readings as a trie that the lattice walks next to the system
//! dictionary's.
//!
//! The system dictionary is an immutable, memory-mapped file. What the user
//! adds to it changes while they type: a word is registered, a choice is
//! learned, a lesson is taken back. This index holds all of that in memory in
//! a form that can be changed one reading at a time, in place, without
//! rebuilding anything: a trie stored as a hash map from (node, character) to
//! node.
//!
//! Each node that ends a reading carries what the converter needs, already
//! resolved against the system dictionary:
//!
//! * `words`: words the system dictionary does not have (user-dictionary
//!   entries and the conjugated forms of their verbs and adjectives,
//!   learned words), with their class ids and costs;
//! * `adjusts`: cost changes of system-dictionary entries with that reading.
//!
//! The lattice copies both out when a reading matches, so a session never
//! holds a reference into the index and the index never needs to keep old
//! versions alive.

use std::collections::HashMap;
use std::sync::Arc;

use super::dictionary::UserEntry;
use super::learning::{Lesson, PairLesson};
use crate::convert::{PairContext, UserWord};

/// Id of the trie root.
pub(crate) const OVERLAY_ROOT: u32 = 0;

/// Everything known about one reading.
#[derive(Debug, Default)]
pub(crate) struct Node {
    /// The reading that ends here; empty for inner nodes that end none.
    pub reading: String,
    /// User-dictionary entries with this reading.
    pub entries: Vec<UserEntry>,
    /// Conjugated forms with this reading of user-dictionary verbs and
    /// adjectives (`走っ` of `走る`), with their classes: one per form of
    /// each entry, so that removing an entry removes exactly its own.
    pub inflected: Vec<(Arc<str>, u16)>,
    /// What was learned about words with this reading.
    pub lessons: Vec<Lesson>,
    /// What was learned about words with this reading directly after one
    /// word.
    pub pairs: Vec<PairLesson>,
    /// Derived from the above: see the module documentation.
    pub words: Vec<UserWord>,
    pub adjusts: Arc<[(u32, i32)]>,
    /// Lessons about pairs of words that end or start with this reading.
    pub context: Option<Arc<PairContext>>,
}

impl Node {
    /// Whether the node holds anything (a node is never removed from the
    /// trie, only emptied).
    pub fn is_live(&self) -> bool {
        !(self.entries.is_empty()
            && self.lessons.is_empty()
            && self.pairs.is_empty()
            && self.inflected.is_empty())
    }
}

#[derive(Debug)]
pub(crate) struct Overlay {
    edges: HashMap<(u32, char), u32>,
    pub nodes: Vec<Node>,
    /// Longest reading ever inserted, in characters.
    max_key_chars: usize,
    /// Number of nodes with derived data, so that an index with nothing to
    /// contribute costs the lattice nothing.
    active: usize,
}

impl Default for Overlay {
    fn default() -> Self {
        Overlay {
            edges: HashMap::new(),
            nodes: vec![Node::default()],
            max_key_chars: 0,
            active: 0,
        }
    }
}

impl Overlay {
    /// True if no reading has words or cost changes.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.active == 0
    }

    #[inline]
    pub fn max_key_chars(&self) -> usize {
        self.max_key_chars
    }

    #[inline]
    pub fn child(&self, node: u32, ch: char) -> Option<u32> {
        self.edges.get(&(node, ch)).copied()
    }

    #[inline]
    pub fn node(&self, id: u32) -> &Node {
        &self.nodes[id as usize]
    }

    /// The node of `reading`, if the trie has it.
    pub fn find(&self, reading: &str) -> Option<u32> {
        let mut node = OVERLAY_ROOT;
        for ch in reading.chars() {
            node = self.child(node, ch)?;
        }
        (node != OVERLAY_ROOT).then_some(node)
    }

    /// The node of `reading`, created if needed. `reading` must not be empty.
    pub fn insert(&mut self, reading: &str) -> u32 {
        let mut node = OVERLAY_ROOT;
        let mut chars = 0;
        for ch in reading.chars() {
            chars += 1;
            node = match self.edges.get(&(node, ch)) {
                Some(&next) => next,
                None => {
                    let next = self.nodes.len() as u32;
                    self.nodes.push(Node::default());
                    self.edges.insert((node, ch), next);
                    next
                }
            };
        }
        self.max_key_chars = self.max_key_chars.max(chars);
        let found = &mut self.nodes[node as usize];
        if found.reading.is_empty() {
            found.reading.push_str(reading);
        }
        node
    }

    /// Replaces the derived data of a node.
    pub fn set_derived(
        &mut self,
        id: u32,
        words: Vec<UserWord>,
        adjusts: Vec<(u32, i32)>,
        context: Option<PairContext>,
    ) {
        let node = &mut self.nodes[id as usize];
        let was = !(node.words.is_empty() && node.adjusts.is_empty() && node.context.is_none());
        let is = !(words.is_empty() && adjusts.is_empty() && context.is_none());
        node.words = words;
        node.adjusts = adjusts.into();
        node.context = context.map(Arc::new);
        match (was, is) {
            (false, true) => self.active += 1,
            (true, false) => self.active -= 1,
            _ => {}
        }
    }

    /// Number of nodes that hold entries or lessons.
    pub fn live_nodes(&self) -> usize {
        self.nodes.iter().filter(|node| node.is_live()).count()
    }
}
