//! The compiled dictionary: a single little-endian binary file that the engine
//! memory-maps and reads in place.
//!
//! Nothing is parsed or copied at start-up. [`Dictionary::open`] maps the file,
//! reads a fixed-size header and a small section table, checks that every
//! section lies inside the file, and returns. All lookups afterwards read
//! straight out of the mapping.
//!
//! # File layout (format version 1)
//!
//! All integers are little-endian. Sections start on 8-byte boundaries.
//!
//! ```text
//! header (64 bytes)
//!   0  magic            "TSUBAME\0"
//!   8  version          u32
//!  12  section count    u32
//!  16  file length      u64
//!  24  checksum         u64   FNV-1a 64 of every byte after the header
//!  32  class count      u32   number of left/right context ids
//!  36  entry count      u32
//!  40  trie node count  u32
//!  44  max key length   u32   longest reading, in UTF-16 code units
//!  48  BOS right id     u16
//!  50  EOS left id      u16
//!  52  unknown-word id  u16
//!  54  reserved         [u8; 10]
//! section table (24 bytes per section)
//!   tag [u8; 4], reserved u32, offset u64, length u64
//! sections
//!   LABL  u16 × nodes        label (UTF-16 code unit) on the edge into a node
//!   CHLD  u32 × (nodes + 1)  first child of a node; children are contiguous
//!   ENTS  u32 × (nodes + 1)  first lexicon entry of a node
//!   EREC  6 bytes × entries  left id u16, right id u16, word cost i16
//!   ESRF  u32 × entries      offset of the entry's surface in SURF
//!   SURF  bytes              length-prefixed UTF-8 surfaces, deduplicated
//!   CONN  i16 × classes²     connection cost, row = right word's left id,
//!                            column = left word's right id
//!   META  UTF-8              free-form `key=value` lines describing the source
//!   CLSF  u8 × classes       optional: what kind of word each class is
//!                            (see [`class`]); absent in older files
//!   CLSP  u8 × classes, then optional: the part of speech of each class,
//!         names              coarsely (0 for none, n for the n-th name),
//!                            then the names, each ending in a line break
//!                            (see [`Dictionary::class_part`]); absent in
//!                            older files
//!   SPCL                     optional: symbols, 顔文字 and emoji by reading
//!   ZIPC                     optional: postal codes and their addresses
//!                            (both described in [`special`])
//!   RVRS  u32 × n            optional: the entries whose surface is not
//!                            simply their reading, sorted by surface; the
//!                            index of reverse lookup (see
//!                            [`crate::reverse`]); absent in older files
//! ```
//!
//! A reader ignores sections it does not know, so optional sections can be
//! added without a new format version. `META` lines of the form
//! `pos.<name>=<class id>` name the classes that user-dictionary parts of
//! speech map to (see [`Dictionary::pos_class`]).
//!
//! The reading trie is stored in breadth-first order, so the children of a node
//! occupy one contiguous id range and are sorted by label. Lexicon entries are
//! sorted by the id of their reading's node, and within one reading by left id,
//! so each reading's entries are one contiguous run grouped by left id.

pub mod builder;
pub mod predict;
pub mod source;
pub mod special;
pub mod special_source;
#[cfg(test)]
mod tests;

use std::fmt;
use std::fs::File;
use std::ops::Range;
use std::path::Path;
use std::sync::OnceLock;

/// Magic bytes at the start of a compiled dictionary.
pub const MAGIC: &[u8; 8] = b"TSUBAME\0";
/// Format version written by this crate.
pub const FORMAT_VERSION: u32 = 1;

pub(crate) const HEADER_LEN: usize = 64;
pub(crate) const SECTION_ENTRY_LEN: usize = 24;
pub(crate) const ENTRY_RECORD_LEN: usize = 6;

pub(crate) const TAG_LABELS: [u8; 4] = *b"LABL";
pub(crate) const TAG_CHILDREN: [u8; 4] = *b"CHLD";
pub(crate) const TAG_NODE_ENTRIES: [u8; 4] = *b"ENTS";
pub(crate) const TAG_ENTRY_RECORDS: [u8; 4] = *b"EREC";
pub(crate) const TAG_ENTRY_SURFACES: [u8; 4] = *b"ESRF";
pub(crate) const TAG_SURFACES: [u8; 4] = *b"SURF";
pub(crate) const TAG_CONNECTION: [u8; 4] = *b"CONN";
pub(crate) const TAG_META: [u8; 4] = *b"META";
pub(crate) const TAG_CLASS_FLAGS: [u8; 4] = *b"CLSF";
pub(crate) const TAG_CLASS_PARTS: [u8; 4] = *b"CLSP";
pub(crate) const TAG_SPECIAL: [u8; 4] = *b"SPCL";
pub(crate) const TAG_POSTAL: [u8; 4] = *b"ZIPC";
pub(crate) const TAG_REVERSE: [u8; 4] = *b"RVRS";

/// What kind of word a context class is, as far as phrase segmentation needs
/// to know. Bits of [`Dictionary::class_flags`].
pub mod class {
    /// A word that attaches to the word before it and never starts a phrase
    /// (文節): particles, auxiliaries, suffixes, closing punctuation.
    pub const DEPENDENT: u8 = 0x01;
    /// A word that the next word attaches to: prefixes, opening brackets.
    pub const PREFIX: u8 = 0x02;
    /// A numeral; numerals in a row form one phrase.
    pub const NUMBER: u8 = 0x04;
    /// A word of grammar rather than of content: particles and auxiliaries.
    /// (Always [`DEPENDENT`] too.)
    pub const FUNCTION: u8 = 0x08;
}

/// Id of the trie root.
pub const TRIE_ROOT: u32 = 0;

/// Errors from opening or verifying a compiled dictionary.
#[derive(Debug)]
pub enum DictError {
    /// The file could not be read or mapped.
    Io(std::io::Error),
    /// The file is not a tsubame dictionary, or is damaged.
    Invalid(String),
}

impl fmt::Display for DictError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DictError::Io(e) => write!(f, "dictionary I/O error: {e}"),
            DictError::Invalid(msg) => write!(f, "invalid dictionary: {msg}"),
        }
    }
}

impl std::error::Error for DictError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DictError::Io(e) => Some(e),
            DictError::Invalid(_) => None,
        }
    }
}

impl From<std::io::Error> for DictError {
    fn from(e: std::io::Error) -> Self {
        DictError::Io(e)
    }
}

fn invalid<T>(msg: impl Into<String>) -> Result<T, DictError> {
    Err(DictError::Invalid(msg.into()))
}

enum Backing {
    Mapped(memmap2::Mmap),
    Owned(Vec<u8>),
}

impl Backing {
    #[inline]
    fn bytes(&self) -> &[u8] {
        match self {
            Backing::Mapped(m) => m,
            Backing::Owned(v) => v,
        }
    }
}

/// One lexicon entry: a way to write a reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Context id used when this word is on the right of a connection.
    pub left_id: u16,
    /// Context id used when this word is on the left of a connection.
    pub right_id: u16,
    /// Word cost; lower is more likely.
    pub cost: i16,
}

/// One form of a conjugation type ([`Dictionary::conjugation`]): what
/// replaces the dictionary form's ending in the written word and in the
/// reading, and the class of the form (`走る` → `走っ` with `っ`, `っ` and
/// the class of `連用タ接続`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    pub value: Box<str>,
    pub key: Box<str>,
    pub class: u16,
}

/// A compiled dictionary, memory-mapped or held in memory.
pub struct Dictionary {
    backing: Backing,
    labels: Range<usize>,
    children: Range<usize>,
    node_entries: Range<usize>,
    entry_records: Range<usize>,
    entry_surfaces: Range<usize>,
    surfaces: Range<usize>,
    connection: Range<usize>,
    meta: Range<usize>,
    /// Empty if the file has no `CLSF` section.
    class_flags: Range<usize>,
    /// The part numbers of [`TAG_CLASS_PARTS`], one per class, and the
    /// names after them.
    class_parts: Range<usize>,
    part_names: Range<usize>,
    /// Empty if the file has no `SPCL` section.
    special: Range<usize>,
    /// Empty if the file has no `ZIPC` section.
    postal: Range<usize>,
    /// Empty if the file has no `RVRS` section.
    reverse: Range<usize>,
    num_classes: usize,
    num_entries: u32,
    num_nodes: u32,
    max_key_units: u32,
    bos_right_id: u16,
    eos_left_id: u16,
    unknown_id: u16,
    checksum: u64,
    /// For prefix search; built on first use (see [`predict`]).
    predict: OnceLock<predict::Index>,
}

impl fmt::Debug for Dictionary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dictionary")
            .field("bytes", &self.backing.bytes().len())
            .field("classes", &self.num_classes)
            .field("entries", &self.num_entries)
            .field("nodes", &self.num_nodes)
            .finish_non_exhaustive()
    }
}

#[inline]
fn read_u16(bytes: &[u8], index: usize) -> u16 {
    let b = &bytes[index * 2..index * 2 + 2];
    u16::from_le_bytes([b[0], b[1]])
}

#[inline]
fn read_u32(bytes: &[u8], index: usize) -> u32 {
    let b = &bytes[index * 4..index * 4 + 4];
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn header_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn header_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

/// FNV-1a 64-bit hash, used as a corruption check (not a security feature).
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// A part of [`Dictionary::verify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyPart {
    /// The checksum of every byte after the header.
    Checksum,
    /// The reading trie: child and entry ranges, the order of labels.
    Trie,
    /// Every entry's class ids and surface.
    Entries,
    /// Metadata, symbols and emoji, postal codes.
    Tables,
    /// The index of reverse lookup.
    Reverse,
}

impl VerifyPart {
    /// Every part, in the order they are checked.
    pub const ALL: [VerifyPart; 5] = [
        VerifyPart::Checksum,
        VerifyPart::Trie,
        VerifyPart::Entries,
        VerifyPart::Tables,
        VerifyPart::Reverse,
    ];

    /// A short name, for reports.
    pub fn name(self) -> &'static str {
        match self {
            VerifyPart::Checksum => "checksum",
            VerifyPart::Trie => "trie",
            VerifyPart::Entries => "entries",
            VerifyPart::Tables => "tables",
            VerifyPart::Reverse => "reverse",
        }
    }
}

impl Dictionary {
    /// Memory-maps a compiled dictionary.
    ///
    /// Only the header and section table are read; the cost does not depend on
    /// the dictionary size.
    ///
    /// The file must not be modified while it is mapped. Replace dictionaries
    /// by writing a new file and renaming it over the old one, which is what
    /// the builder does.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DictError> {
        let file = File::open(path)?;
        // SAFETY: the mapping is read-only and private to this process. As with
        // any mapped file, the contents could change if another process
        // truncates or rewrites the file in place; the documented contract is
        // that dictionary files are replaced atomically, never edited in place.
        // All reads go through bounds-checked slices, so a changed file can
        // produce wrong results but not out-of-bounds access within the map.
        #[allow(unsafe_code)]
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Self::from_backing(Backing::Mapped(map))
    }

    /// Uses a compiled dictionary held in memory (tests, embedding).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, DictError> {
        Self::from_backing(Backing::Owned(bytes))
    }

    fn from_backing(backing: Backing) -> Result<Self, DictError> {
        let bytes = backing.bytes();
        if bytes.len() < HEADER_LEN {
            return invalid("file is shorter than the header");
        }
        if &bytes[0..8] != MAGIC {
            return invalid("bad magic (not a tsubame dictionary)");
        }
        let version = header_u32(bytes, 8);
        if version != FORMAT_VERSION {
            return invalid(format!(
                "unsupported format version {version} (this build reads version {FORMAT_VERSION})"
            ));
        }
        let section_count = header_u32(bytes, 12) as usize;
        let file_len = header_u64(bytes, 16);
        if file_len != bytes.len() as u64 {
            return invalid(format!(
                "header says {file_len} bytes but the file has {}",
                bytes.len()
            ));
        }
        let checksum = header_u64(bytes, 24);
        let num_classes = header_u32(bytes, 32) as usize;
        let num_entries = header_u32(bytes, 36);
        let num_nodes = header_u32(bytes, 40);
        let max_key_units = header_u32(bytes, 44);
        let bos_right_id = u16::from_le_bytes([bytes[48], bytes[49]]);
        let eos_left_id = u16::from_le_bytes([bytes[50], bytes[51]]);
        let unknown_id = u16::from_le_bytes([bytes[52], bytes[53]]);

        let table_end = section_count
            .checked_mul(SECTION_ENTRY_LEN)
            .and_then(|n| n.checked_add(HEADER_LEN));
        let table_end = match table_end {
            Some(end) if end <= bytes.len() && section_count <= 64 => end,
            _ => return invalid("section table does not fit in the file"),
        };

        // `Ok(None)` if the file has no section with this tag.
        let find_optional =
            |tag: [u8; 4], expected_len: Option<u64>| -> Result<Option<Range<usize>>, DictError> {
                let name = String::from_utf8_lossy(&tag).into_owned();
                for i in 0..section_count {
                    let at = HEADER_LEN + i * SECTION_ENTRY_LEN;
                    if bytes[at..at + 4] != tag {
                        continue;
                    }
                    let offset = header_u64(bytes, at + 8);
                    let len = header_u64(bytes, at + 16);
                    let end = offset.checked_add(len);
                    match end {
                        Some(end) if offset >= table_end as u64 && end <= bytes.len() as u64 => {}
                        _ => return invalid(format!("section {name} lies outside the file")),
                    }
                    if let Some(expected) = expected_len
                        && len != expected
                    {
                        return invalid(format!(
                            "section {name} has {len} bytes, expected {expected}"
                        ));
                    }
                    return Ok(Some(offset as usize..(offset + len) as usize));
                }
                Ok(None)
            };
        let find = |tag: [u8; 4], expected_len: Option<u64>| -> Result<Range<usize>, DictError> {
            match find_optional(tag, expected_len)? {
                Some(range) => Ok(range),
                None => invalid(format!(
                    "section {} is missing",
                    String::from_utf8_lossy(&tag)
                )),
            }
        };

        if num_nodes == 0 {
            return invalid("trie has no root node");
        }
        if num_classes == 0 || num_classes > usize::from(u16::MAX) + 1 {
            return invalid("class count out of range");
        }
        let nodes = u64::from(num_nodes);
        let entries = u64::from(num_entries);
        let classes = num_classes as u64;

        let labels = find(TAG_LABELS, Some(nodes * 2))?;
        let children = find(TAG_CHILDREN, Some((nodes + 1) * 4))?;
        let node_entries = find(TAG_NODE_ENTRIES, Some((nodes + 1) * 4))?;
        let entry_records = find(TAG_ENTRY_RECORDS, Some(entries * ENTRY_RECORD_LEN as u64))?;
        let entry_surfaces = find(TAG_ENTRY_SURFACES, Some(entries * 4))?;
        let surfaces = find(TAG_SURFACES, None)?;
        let connection = find(TAG_CONNECTION, Some(classes * classes * 2))?;
        let meta = find(TAG_META, None)?;
        let class_flags = find_optional(TAG_CLASS_FLAGS, Some(classes))?.unwrap_or(0..0);
        let (class_parts, part_names) = match find_optional(TAG_CLASS_PARTS, None)? {
            None => (0..0, 0..0),
            Some(range) => {
                let classes = num_classes;
                if range.len() < classes {
                    return invalid("section CLSP is shorter than one byte per class");
                }
                let (ids, names) = (
                    range.start..range.start + classes,
                    range.start + classes..range.end,
                );
                let Ok(text) = std::str::from_utf8(&bytes[names.clone()]) else {
                    return invalid("section CLSP names no parts in UTF-8");
                };
                if !(text.is_empty() || text.ends_with('\n'))
                    || text.split_terminator('\n').any(str::is_empty)
                {
                    return invalid("section CLSP has an empty or unterminated name");
                }
                let count = text.split_terminator('\n').count();
                if bytes[ids.clone()].iter().any(|&id| usize::from(id) > count) {
                    return invalid("section CLSP has a part that it does not name");
                }
                (ids, names)
            }
        };
        let special = find_optional(TAG_SPECIAL, None)?.unwrap_or(0..0);
        let postal = find_optional(TAG_POSTAL, None)?.unwrap_or(0..0);
        let reverse = find_optional(TAG_REVERSE, None)?.unwrap_or(0..0);
        if !reverse.len().is_multiple_of(4) {
            return invalid("section RVRS is not a list of entry ids");
        }

        for (name, id) in [
            ("BOS", bos_right_id),
            ("EOS", eos_left_id),
            ("unknown-word", unknown_id),
        ] {
            if usize::from(id) >= num_classes {
                return invalid(format!("{name} id {id} is not a valid class id"));
            }
        }

        Ok(Dictionary {
            backing,
            labels,
            children,
            node_entries,
            entry_records,
            entry_surfaces,
            surfaces,
            connection,
            meta,
            class_flags,
            class_parts,
            part_names,
            special,
            postal,
            reverse,
            num_classes,
            num_entries,
            num_nodes,
            max_key_units,
            bos_right_id,
            eos_left_id,
            unknown_id,
            checksum,
            predict: OnceLock::new(),
        })
    }

    /// Reads the whole dictionary and checks the checksum and every internal
    /// reference.
    ///
    /// [`Dictionary::open`] deliberately skips this (it would page in the whole
    /// file). Run it once after building or installing a dictionary; a
    /// dictionary that passes cannot make lookups panic.
    pub fn verify(&self) -> Result<(), DictError> {
        self.verify_by_part(|_| {})
    }

    /// [`Dictionary::verify`], calling `done` after each part that passed,
    /// in the order of [`VerifyPart::ALL`]; for timing them.
    pub fn verify_by_part(&self, mut done: impl FnMut(VerifyPart)) -> Result<(), DictError> {
        for part in VerifyPart::ALL {
            self.verify_part(part)?;
            done(part);
        }
        Ok(())
    }

    /// One part of [`Dictionary::verify`]. The parts do not depend on each
    /// other: each one reads only through bounds-checked slices and returns
    /// an error, without panicking, whatever the others would find, so they
    /// can run in any order or at the same time. The dictionary is sound
    /// once every one of them has passed; if several fail, the first in
    /// [`VerifyPart::ALL`] is the one to report, as [`Dictionary::verify`]
    /// does.
    pub fn verify_part(&self, part: VerifyPart) -> Result<(), DictError> {
        match part {
            VerifyPart::Checksum => self.verify_checksum(),
            VerifyPart::Trie => self.verify_trie(),
            VerifyPart::Entries => self.verify_entries(),
            VerifyPart::Tables => self.verify_tables(),
            VerifyPart::Reverse => crate::reverse::index::verify(self).map_err(DictError::Invalid),
        }
    }

    fn verify_checksum(&self) -> Result<(), DictError> {
        let actual = fnv1a64(&self.backing.bytes()[HEADER_LEN..]);
        if actual != self.checksum {
            return invalid(format!(
                "checksum mismatch: header {:016x}, contents {:016x}",
                self.checksum, actual
            ));
        }
        Ok(())
    }

    fn verify_trie(&self) -> Result<(), DictError> {
        let bytes = self.backing.bytes();
        let nodes = self.num_nodes as usize;
        let children = &bytes[self.children.clone()];
        let node_entries = &bytes[self.node_entries.clone()];
        let labels = &bytes[self.labels.clone()];
        if read_u32(children, 0) != 1 && nodes > 1 {
            return invalid("root's first child must be node 1");
        }
        if read_u32(node_entries, 0) != 0 {
            return invalid("first entry offset must be 0");
        }
        for i in 0..nodes {
            let (a, b) = (read_u32(children, i), read_u32(children, i + 1));
            if a > b || b as usize > nodes {
                return invalid(format!("child range of node {i} is out of order"));
            }
            if a != b && a as usize <= i {
                return invalid(format!("node {i} has a child that is not after it"));
            }
            for c in a + 1..b {
                if read_u16(labels, c as usize - 1) >= read_u16(labels, c as usize) {
                    return invalid(format!("children of node {i} are not sorted"));
                }
            }
            let (a, b) = (read_u32(node_entries, i), read_u32(node_entries, i + 1));
            if a > b || b > self.num_entries {
                return invalid(format!("entry range of node {i} is out of order"));
            }
        }
        if read_u32(children, nodes) as usize != nodes
            || read_u32(node_entries, nodes) != self.num_entries
        {
            return invalid("trie tables do not cover all nodes and entries");
        }
        Ok(())
    }

    fn verify_entries(&self) -> Result<(), DictError> {
        let bytes = self.backing.bytes();
        let pool = &bytes[self.surfaces.clone()];
        let offsets = &bytes[self.entry_surfaces.clone()];
        for e in 0..self.num_entries {
            let entry = self.entry(e);
            if usize::from(entry.left_id) >= self.num_classes
                || usize::from(entry.right_id) >= self.num_classes
            {
                return invalid(format!("entry {e} has an out-of-range class id"));
            }
            let offset = read_u32(offsets, e as usize) as usize;
            match surface_at(pool, offset) {
                Some(s) if std::str::from_utf8(s).is_ok() => {}
                _ => return invalid(format!("entry {e} has an invalid surface")),
            }
        }
        Ok(())
    }

    fn verify_tables(&self) -> Result<(), DictError> {
        let bytes = self.backing.bytes();
        if std::str::from_utf8(&bytes[self.meta.clone()]).is_err() {
            return invalid("metadata is not UTF-8");
        }
        if let Err(problem) = special::SpecialTable::new(&bytes[self.special.clone()]).verify() {
            return invalid(problem);
        }
        if let Err(problem) = special::PostalTable::new(&bytes[self.postal.clone()]).verify() {
            return invalid(problem);
        }
        Ok(())
    }

    /// Number of left/right context classes.
    #[inline]
    pub fn num_classes(&self) -> usize {
        self.num_classes
    }

    /// Number of lexicon entries.
    #[inline]
    pub fn num_entries(&self) -> u32 {
        self.num_entries
    }

    /// Number of nodes in the reading trie.
    #[inline]
    pub fn num_nodes(&self) -> u32 {
        self.num_nodes
    }

    /// Length of the longest reading, in UTF-16 code units.
    #[inline]
    pub fn max_key_units(&self) -> usize {
        self.max_key_units as usize
    }

    /// Right id of the beginning-of-sentence pseudo word.
    #[inline]
    pub fn bos_right_id(&self) -> u16 {
        self.bos_right_id
    }

    /// Left id of the end-of-sentence pseudo word.
    #[inline]
    pub fn eos_left_id(&self) -> u16 {
        self.eos_left_id
    }

    /// Class id given to words that are not in the dictionary.
    #[inline]
    pub fn unknown_id(&self) -> u16 {
        self.unknown_id
    }

    /// Checksum recorded in the header.
    pub fn checksum(&self) -> u64 {
        self.checksum
    }

    /// Size of the dictionary in bytes.
    pub fn byte_len(&self) -> usize {
        self.backing.bytes().len()
    }

    /// Free-form description of where the dictionary came from.
    pub fn metadata(&self) -> &str {
        std::str::from_utf8(&self.backing.bytes()[self.meta.clone()]).unwrap_or("")
    }

    /// What kind of word class `id` is: bits of [`class`]. Zero (an ordinary
    /// independent word) for every class if the dictionary does not say.
    #[inline]
    pub fn class_flags(&self, id: u16) -> u8 {
        self.section(&self.class_flags)
            .get(usize::from(id))
            .copied()
            .unwrap_or(0)
    }

    /// Whether the dictionary records what kind of word each class is.
    pub fn has_class_flags(&self) -> bool {
        !self.class_flags.is_empty()
    }

    /// The part of speech of class `id`, coarsely (for Mozc's dictionary the
    /// first two fields of the class's name: `名詞,非自立`): a number that
    /// [`Dictionary::part_names`] names, or 0 if the dictionary does not say
    /// (older files say nothing about any class).
    #[inline]
    pub fn class_part(&self, id: u16) -> u8 {
        self.section(&self.class_parts)
            .get(usize::from(id))
            .copied()
            .unwrap_or(0)
    }

    /// The names of the parts of speech of [`Dictionary::class_part`]:
    /// part `n` is the `n`-th, counting from 1.
    pub fn part_names(&self) -> impl Iterator<Item = &str> {
        std::str::from_utf8(self.section(&self.part_names))
            .unwrap_or("")
            .split_terminator('\n')
    }

    /// What identifies this dictionary's word classes (the metadata line
    /// `classes=`; see [`source::class_table_id`]), if it records it: a
    /// class id means the same in two dictionaries with the same value.
    pub fn class_table(&self) -> Option<&str> {
        self.metadata()
            .lines()
            .find_map(|line| line.strip_prefix("classes="))
            .filter(|value| !value.is_empty())
    }

    /// The class a user-dictionary part of speech maps to: the value of the
    /// metadata line `pos.<name>=<id>`, if the dictionary has one and the id
    /// is valid.
    pub fn pos_class(&self, name: &str) -> Option<u16> {
        self.metadata().lines().find_map(|line| {
            let (key, value) = line.strip_prefix("pos.")?.split_once('=')?;
            if key != name {
                return None;
            }
            let id: u16 = value.parse().ok()?;
            (usize::from(id) < self.num_classes).then_some(id)
        })
    }

    /// The endings of a conjugation type of user-dictionary verbs and
    /// adjectives (`godan-ra`, `adjective`, …; see
    /// [`source::MOZC_CONJUGATIONS`]), the dictionary form first: the value
    /// of the metadata line `conj.<name>=`. `None` if the dictionary has no
    /// such line (it was built without Mozc's `cforms.def`, or before
    /// tsubame read it) or the line is not well formed.
    pub fn conjugation(&self, name: &str) -> Option<Vec<Ending>> {
        let value = self.metadata().lines().find_map(|line| {
            let (key, value) = line.strip_prefix("conj.")?.split_once('=')?;
            (key == name).then_some(value)
        })?;
        let endings = value
            .split(' ')
            .map(|ending| {
                let mut fields = ending.split(',');
                let (Some(value), Some(key), Some(class), None) =
                    (fields.next(), fields.next(), fields.next(), fields.next())
                else {
                    return None;
                };
                let class: u16 = class.parse().ok()?;
                (usize::from(class) < self.num_classes).then(|| Ending {
                    value: value.into(),
                    key: key.into(),
                    class,
                })
            })
            .collect::<Option<Vec<Ending>>>()?;
        (!endings.is_empty()).then_some(endings)
    }

    /// Sizes of the sections, for `dict info`.
    pub fn section_sizes(&self) -> Vec<(&'static str, usize)> {
        vec![
            ("trie labels", self.labels.len()),
            ("trie children", self.children.len()),
            ("trie entry index", self.node_entries.len()),
            ("entry records", self.entry_records.len()),
            ("entry surface index", self.entry_surfaces.len()),
            ("surfaces", self.surfaces.len()),
            ("connection matrix", self.connection.len()),
            ("metadata", self.meta.len()),
            ("class kinds", self.class_flags.len()),
            (
                "class parts",
                self.class_parts.len() + self.part_names.len(),
            ),
            ("special entries", self.special.len()),
            ("postal codes", self.postal.len()),
            ("reverse index", self.reverse.len()),
        ]
    }

    /// The symbols, 顔文字 and emoji the dictionary lists for `reading`, in
    /// the order they are to be offered. Empty if the dictionary was built
    /// without such data.
    pub fn special_entries(&self, reading: &str) -> Vec<(crate::rewrite::Kind, String)> {
        special::SpecialTable::new(self.section(&self.special))
            .lookup(reading)
            .into_iter()
            .map(|(kind, text)| (kind, text.to_string()))
            .collect()
    }

    /// Like [`Dictionary::special_entries`], without copying the texts out
    /// of the file.
    pub(crate) fn special_entries_in_place(
        &self,
        reading: &str,
    ) -> Vec<(crate::rewrite::Kind, &str)> {
        special::SpecialTable::new(self.section(&self.special)).lookup(reading)
    }

    /// Number of readings that have special entries.
    pub fn special_reading_count(&self) -> usize {
        special::SpecialTable::new(self.section(&self.special)).len()
    }

    /// Longest reading that has special entries, in characters.
    pub fn max_special_reading_chars(&self) -> usize {
        special::SpecialTable::new(self.section(&self.special)).max_reading_chars()
    }

    /// The addresses of the postal code `code` (its seven digits as a
    /// number). Empty if the code is unknown or the dictionary was built
    /// without postal data.
    pub fn postal_addresses(&self, code: u32) -> Vec<String> {
        special::PostalTable::new(self.section(&self.postal)).lookup(code)
    }

    /// Number of rows in the postal code table.
    pub fn postal_row_count(&self) -> usize {
        special::PostalTable::new(self.section(&self.postal)).len()
    }

    #[inline]
    fn section(&self, range: &Range<usize>) -> &[u8] {
        &self.backing.bytes()[range.clone()]
    }

    /// Follows the edge labelled `label` from `node`.
    #[inline]
    pub fn child(&self, node: u32, label: u16) -> Option<u32> {
        let children = self.section(&self.children);
        let labels = self.section(&self.labels);
        let mut lo = read_u32(children, node as usize) as usize;
        let mut hi = read_u32(children, node as usize + 1) as usize;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let l = read_u16(labels, mid);
            if l < label {
                lo = mid + 1;
            } else if l > label {
                hi = mid;
            } else {
                return Some(mid as u32);
            }
        }
        None
    }

    /// The children of `node`: a contiguous range of node ids, sorted by
    /// label.
    #[inline]
    pub(crate) fn children(&self, node: u32) -> Range<u32> {
        let children = self.section(&self.children);
        read_u32(children, node as usize)..read_u32(children, node as usize + 1)
    }

    /// The label (UTF-16 code unit) on the edge into `node`.
    #[inline]
    pub(crate) fn label(&self, node: u32) -> u16 {
        read_u16(self.section(&self.labels), node as usize)
    }

    /// Follows the edges for one character (two edges for characters outside
    /// the Basic Multilingual Plane).
    #[inline]
    pub fn child_char(&self, node: u32, ch: char) -> Option<u32> {
        let mut buf = [0u16; 2];
        let mut node = node;
        for &unit in ch.encode_utf16(&mut buf).iter() {
            node = self.child(node, unit)?;
        }
        Some(node)
    }

    /// Entry ids of the reading that ends at `node` (empty if none does).
    #[inline]
    pub fn node_entries(&self, node: u32) -> Range<u32> {
        let table = self.section(&self.node_entries);
        read_u32(table, node as usize)..read_u32(table, node as usize + 1)
    }

    /// Finds the node for a complete reading.
    pub fn find(&self, reading: &str) -> Option<u32> {
        let mut node = TRIE_ROOT;
        for ch in reading.chars() {
            node = self.child_char(node, ch)?;
        }
        Some(node)
    }

    /// Entry ids for an exact reading.
    pub fn lookup(&self, reading: &str) -> Range<u32> {
        match self.find(reading) {
            Some(node) => self.node_entries(node),
            None => 0..0,
        }
    }

    /// Raw `EREC` bytes: 6 bytes per entry (left id, right id, cost).
    #[inline]
    pub(crate) fn entry_record_bytes(&self) -> &[u8] {
        self.section(&self.entry_records)
    }

    /// Reads one entry.
    #[inline]
    pub fn entry(&self, id: u32) -> Entry {
        decode_entry(self.entry_record_bytes(), id)
    }

    /// Surface (written form) of an entry, as UTF-8 bytes.
    #[inline]
    pub fn surface_bytes(&self, id: u32) -> &[u8] {
        let offset = read_u32(self.section(&self.entry_surfaces), id as usize) as usize;
        surface_at(self.section(&self.surfaces), offset).unwrap_or(&[])
    }

    /// Surface (written form) of an entry.
    #[inline]
    pub fn surface(&self, id: u32) -> &str {
        std::str::from_utf8(self.surface_bytes(id)).unwrap_or("")
    }

    /// The connection-matrix row for a right-hand word with left id `left_id`,
    /// as raw little-endian `i16`s indexed by the left-hand word's right id.
    #[inline]
    pub(crate) fn connection_row(&self, left_id: u16) -> &[u8] {
        let row_len = self.num_classes * 2;
        let start = usize::from(left_id) * row_len;
        &self.section(&self.connection)[start..start + row_len]
    }

    /// Cost of placing a word with left id `right_word_left_id` directly after
    /// a word with right id `left_word_right_id`.
    #[inline]
    pub fn connection_cost(&self, left_word_right_id: u16, right_word_left_id: u16) -> i32 {
        row_cost(self.connection_row(right_word_left_id), left_word_right_id)
    }

    /// The raw `RVRS` section: entry ids, little-endian `u32`s, sorted by
    /// surface. Empty if the file has none.
    #[inline]
    pub(crate) fn reverse_index(&self) -> &[u8] {
        self.section(&self.reverse)
    }

    /// Whether the file has the index of reverse lookup.
    pub fn has_reverse_index(&self) -> bool {
        !self.reverse.is_empty()
    }

    /// The trie node whose reading entry `id` belongs to.
    fn node_of_entry(&self, id: u32) -> u32 {
        // `ENTS` is non-decreasing; the node is the last one whose first
        // entry is at most `id`.
        let table = self.section(&self.node_entries);
        let (mut lo, mut hi) = (0usize, self.num_nodes as usize + 1);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if read_u32(table, mid) <= id {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo.saturating_sub(1) as u32
    }

    /// The parent of a node other than the root.
    fn parent(&self, node: u32) -> u32 {
        // Children of one node are contiguous and in the order of their
        // parents (breadth-first numbering): the parent is the last node
        // whose first child is at most `node`.
        let table = self.section(&self.children);
        let (mut lo, mut hi) = (0usize, self.num_nodes as usize + 1);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if read_u32(table, mid) <= node {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo.saturating_sub(1) as u32
    }

    /// The reading of entry `id`, found by walking the trie up from its
    /// node. Empty if the entry does not exist.
    pub fn reading_of_entry(&self, id: u32) -> String {
        if id >= self.num_entries {
            return String::new();
        }
        let labels = self.section(&self.labels);
        let mut units = Vec::new();
        let mut node = self.node_of_entry(id);
        // A well-formed trie reaches the root in at most `max_key_units`
        // steps; the bound keeps a damaged one from looping.
        while node != TRIE_ROOT && units.len() <= self.max_key_units() {
            units.push(read_u16(labels, node as usize));
            let parent = self.parent(node);
            if parent >= node {
                return String::new();
            }
            node = parent;
        }
        if node != TRIE_ROOT {
            return String::new();
        }
        units.reverse();
        String::from_utf16(&units).unwrap_or_default()
    }
}

#[inline]
pub(crate) fn decode_entry(records: &[u8], id: u32) -> Entry {
    let at = id as usize * ENTRY_RECORD_LEN;
    let b = &records[at..at + ENTRY_RECORD_LEN];
    Entry {
        left_id: u16::from_le_bytes([b[0], b[1]]),
        right_id: u16::from_le_bytes([b[2], b[3]]),
        cost: i16::from_le_bytes([b[4], b[5]]),
    }
}

/// Reads one cost out of a row returned by [`Dictionary::connection_row`].
#[inline]
pub(crate) fn row_cost(row: &[u8], right_id: u16) -> i32 {
    let at = usize::from(right_id) * 2;
    i32::from(i16::from_le_bytes([row[at], row[at + 1]]))
}

/// Decodes the length-prefixed string at `offset` in the surface pool.
#[inline]
fn surface_at(pool: &[u8], offset: usize) -> Option<&[u8]> {
    let first = usize::from(*pool.get(offset)?);
    let (start, len) = if first < 0xff {
        (offset + 1, first)
    } else {
        let lo = usize::from(*pool.get(offset + 1)?);
        let hi = usize::from(*pool.get(offset + 2)?);
        (offset + 3, lo | (hi << 8))
    };
    pool.get(start..start + len)
}
