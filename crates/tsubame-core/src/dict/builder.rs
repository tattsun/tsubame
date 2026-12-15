//! Compiles dictionary source data into the binary format described in
//! [`crate::dict`].

use std::collections::HashMap;
use std::fmt;
use std::io::Write;
use std::path::Path;

use super::source::{ClassParts, SourceData};
use super::special::{Extras, encode_postal, encode_special};
use super::{
    ENTRY_RECORD_LEN, FORMAT_VERSION, HEADER_LEN, MAGIC, SECTION_ENTRY_LEN, TAG_CHILDREN,
    TAG_CLASS_FLAGS, TAG_CLASS_PARTS, TAG_CONNECTION, TAG_ENTRY_RECORDS, TAG_ENTRY_SURFACES,
    TAG_LABELS, TAG_META, TAG_NODE_ENTRIES, TAG_POSTAL, TAG_REVERSE, TAG_SPECIAL, TAG_SURFACES,
    fnv1a64,
};

/// Errors from reading dictionary sources or compiling them.
#[derive(Debug)]
pub enum BuildError {
    /// A source or output file could not be read or written.
    Io(String, std::io::Error),
    /// A source file is malformed.
    Parse(String),
    /// The data does not fit the binary format's limits.
    Limit(String),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BuildError::Io(what, e) => write!(f, "{what}: {e}"),
            BuildError::Parse(msg) => write!(f, "malformed dictionary source: {msg}"),
            BuildError::Limit(msg) => write!(f, "dictionary exceeds format limits: {msg}"),
        }
    }
}

impl std::error::Error for BuildError {}

/// Counts reported after a successful build.
#[derive(Debug, Clone, Default)]
pub struct BuildStats {
    /// Entries read from the source.
    pub source_entries: usize,
    /// Entries written (after dropping exact duplicates).
    pub entries: usize,
    /// Distinct readings.
    pub readings: usize,
    /// Trie nodes.
    pub nodes: usize,
    /// Distinct surfaces.
    pub surfaces: usize,
    /// Context classes.
    pub classes: usize,
    /// Size of the compiled dictionary in bytes.
    pub bytes: usize,
    /// Readings with special entries (symbols, 顔文字, emoji), and the size
    /// of their section in bytes.
    pub special_readings: usize,
    pub special_bytes: usize,
    /// Rows of the postal code table, and the size of its section in bytes.
    pub postal_rows: usize,
    pub postal_bytes: usize,
}

/// The `CLSP` section: one part number per class, then the names of the
/// parts, each followed by a line break. Empty if the source names none.
fn class_parts_section(parts: &ClassParts, num_classes: usize) -> Result<Vec<u8>, BuildError> {
    if parts.ids.is_empty() {
        return Ok(Vec::new());
    }
    let invalid = |what: String| Err(BuildError::Parse(what));
    if parts.ids.len() != num_classes {
        return invalid(format!(
            "{} class parts for {num_classes} classes",
            parts.ids.len()
        ));
    }
    if parts.names.len() > usize::from(u8::MAX) {
        return invalid(format!(
            "{} parts of speech (at most 255)",
            parts.names.len()
        ));
    }
    if let Some(name) = parts
        .names
        .iter()
        .find(|name| name.is_empty() || name.contains(['\n', '\r']))
    {
        return invalid(format!(
            "part of speech {name:?} is empty or has a line break"
        ));
    }
    if let Some(&id) = parts
        .ids
        .iter()
        .find(|&&id| usize::from(id) > parts.names.len())
    {
        return invalid(format!("class part {id} is not one of the names"));
    }
    let mut bytes = parts.ids.clone();
    for name in &parts.names {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(b'\n');
    }
    Ok(bytes)
}

struct Compiled {
    key: Vec<u16>,
    left_id: u16,
    right_id: u16,
    cost: i16,
    surface: String,
}

/// Compiles `source` into the bytes of a dictionary file.
pub fn compile(source: SourceData) -> Result<(Vec<u8>, BuildStats), BuildError> {
    compile_with(source, &Extras::default())
}

/// Compiles `source` into the bytes of a dictionary file that also holds
/// `extras`: the tables the candidate-rewriting stage looks things up in.
pub fn compile_with(
    source: SourceData,
    extras: &Extras,
) -> Result<(Vec<u8>, BuildStats), BuildError> {
    let SourceData {
        entries: raw_entries,
        num_classes,
        connection,
        bos_id,
        eos_id,
        unknown_id,
        description,
        class_flags,
        class_parts,
    } = source;

    if num_classes == 0 || num_classes > usize::from(u16::MAX) + 1 {
        return Err(BuildError::Limit(format!(
            "{num_classes} context classes (must be 1..=65536)"
        )));
    }
    if connection.len() != num_classes * num_classes {
        return Err(BuildError::Parse(format!(
            "connection matrix has {} cells, expected {}",
            connection.len(),
            num_classes * num_classes
        )));
    }
    if !class_flags.is_empty() && class_flags.len() != num_classes {
        return Err(BuildError::Parse(format!(
            "{} class kinds for {num_classes} classes",
            class_flags.len()
        )));
    }
    let parts_bytes = class_parts_section(&class_parts, num_classes)?;
    for (name, id) in [("BOS", bos_id), ("EOS", eos_id), ("unknown", unknown_id)] {
        if usize::from(id) >= num_classes {
            return Err(BuildError::Parse(format!(
                "{name} id {id} is not below the class count {num_classes}"
            )));
        }
    }

    let mut stats = BuildStats {
        source_entries: raw_entries.len(),
        classes: num_classes,
        ..BuildStats::default()
    };

    let mut entries = Vec::with_capacity(raw_entries.len());
    for raw in raw_entries {
        if raw.reading.is_empty() || raw.surface.is_empty() {
            return Err(BuildError::Parse(
                "entry with an empty reading or surface".to_string(),
            ));
        }
        if usize::from(raw.left_id) >= num_classes || usize::from(raw.right_id) >= num_classes {
            return Err(BuildError::Parse(format!(
                "entry {}/{} uses a class id outside 0..{num_classes}",
                raw.reading, raw.surface
            )));
        }
        if raw.surface.len() > usize::from(u16::MAX) {
            return Err(BuildError::Limit(format!(
                "surface of {} is longer than 65535 bytes",
                raw.reading
            )));
        }
        entries.push(Compiled {
            key: raw.reading.encode_utf16().collect(),
            left_id: raw.left_id,
            right_id: raw.right_id,
            cost: raw.cost,
            surface: raw.surface,
        });
    }

    // Sort by reading, then by left id so that each reading's entries are
    // grouped by left id (the converter relies on this), then by cost.
    entries.sort_unstable_by(|a, b| {
        (&a.key, a.left_id, a.cost, a.right_id, &a.surface)
            .cmp(&(&b.key, b.left_id, b.cost, b.right_id, &b.surface))
    });
    // Drop duplicates that differ only in cost, keeping the cheapest.
    let mut seen: std::collections::HashSet<(u16, u16, &str)> = std::collections::HashSet::new();
    let mut keep = vec![true; entries.len()];
    let mut group_start = 0;
    for i in 0..entries.len() {
        if entries[i].key != entries[group_start].key {
            seen.clear();
            group_start = i;
        }
        let e = &entries[i];
        if !seen.insert((e.left_id, e.right_id, e.surface.as_str())) {
            keep[i] = false;
        }
    }
    drop(seen);
    let mut keep_iter = keep.into_iter();
    entries.retain(|_| keep_iter.next().unwrap_or(false));
    if entries.len() >= 0x8000_0000 {
        return Err(BuildError::Limit("more than 2^31 entries".to_string()));
    }
    stats.entries = entries.len();

    // Distinct readings as ranges of `entries`.
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for i in 0..entries.len() {
        match groups.last_mut() {
            Some((start, end)) if entries[*start].key == entries[i].key => *end = i + 1,
            _ => groups.push((i, i + 1)),
        }
    }
    stats.readings = groups.len();
    let max_key_units = entries.iter().map(|e| e.key.len()).max().unwrap_or(0);

    // Build the trie breadth-first. Each queue item is a node together with
    // the range of readings that pass through it; because readings are sorted,
    // the children of a node are consecutive sub-ranges, and because nodes are
    // numbered in queue order, the children of a node get consecutive ids.
    struct Pending {
        label: u16,
        groups: std::ops::Range<usize>,
        depth: usize,
    }
    let mut queue: Vec<Pending> = vec![Pending {
        label: 0,
        groups: 0..groups.len(),
        depth: 0,
    }];
    let mut labels: Vec<u16> = Vec::new();
    let mut first_child: Vec<u32> = Vec::new();
    // For each node, the reading (index into `groups`) that ends there.
    let mut node_group: Vec<Option<usize>> = Vec::new();
    let mut head = 0;
    while head < queue.len() {
        let range = queue[head].groups.clone();
        let depth = queue[head].depth;
        labels.push(queue[head].label);
        head += 1;
        first_child.push(queue.len() as u32);
        let mut lo = range.start;
        // A reading that ends exactly here sorts first within the range.
        if lo < range.end && entries[groups[lo].0].key.len() == depth {
            node_group.push(Some(lo));
            lo += 1;
        } else {
            node_group.push(None);
        }
        while lo < range.end {
            let unit = entries[groups[lo].0].key[depth];
            let mut hi = lo + 1;
            while hi < range.end && entries[groups[hi].0].key[depth] == unit {
                hi += 1;
            }
            queue.push(Pending {
                label: unit,
                groups: lo..hi,
                depth: depth + 1,
            });
            lo = hi;
        }
    }
    let num_nodes = labels.len();
    if num_nodes > u32::MAX as usize - 1 {
        return Err(BuildError::Limit("too many trie nodes".to_string()));
    }
    first_child.push(num_nodes as u32);
    stats.nodes = num_nodes;

    // Lay entries out in node order.
    let mut node_entry_start: Vec<u32> = Vec::with_capacity(num_nodes + 1);
    let mut order: Vec<usize> = Vec::with_capacity(entries.len());
    for group in &node_group {
        node_entry_start.push(order.len() as u32);
        if let Some(g) = group {
            order.extend(groups[*g].0..groups[*g].1);
        }
    }
    node_entry_start.push(order.len() as u32);

    // Surface pool with deduplication.
    let mut pool: Vec<u8> = Vec::new();
    let mut pool_index: HashMap<&str, u32> = HashMap::new();
    let mut records: Vec<u8> = Vec::with_capacity(order.len() * ENTRY_RECORD_LEN);
    let mut surface_offsets: Vec<u8> = Vec::with_capacity(order.len() * 4);
    for &i in &order {
        let e = &entries[i];
        records.extend_from_slice(&e.left_id.to_le_bytes());
        records.extend_from_slice(&e.right_id.to_le_bytes());
        records.extend_from_slice(&e.cost.to_le_bytes());
        let offset = match pool_index.get(e.surface.as_str()) {
            Some(&offset) => offset,
            None => {
                let offset = u32::try_from(pool.len())
                    .map_err(|_| BuildError::Limit("surface pool exceeds 4 GiB".to_string()))?;
                let len = e.surface.len();
                if len < 0xff {
                    pool.push(len as u8);
                } else {
                    pool.push(0xff);
                    pool.extend_from_slice(&(len as u16).to_le_bytes());
                }
                pool.extend_from_slice(e.surface.as_bytes());
                pool_index.insert(e.surface.as_str(), offset);
                offset
            }
        };
        surface_offsets.extend_from_slice(&offset.to_le_bytes());
    }
    stats.surfaces = pool_index.len();
    drop(pool_index);

    // The source matrix is indexed [left word's right id][right word's left
    // id]. Store the transpose so that the converter's inner loop, which fixes
    // the right-hand word and scans candidates on the left, stays in one row.
    let mut matrix: Vec<u8> = vec![0; num_classes * num_classes * 2];
    for right_id in 0..num_classes {
        for left_id in 0..num_classes {
            let cost = connection[right_id * num_classes + left_id];
            let at = (left_id * num_classes + right_id) * 2;
            matrix[at..at + 2].copy_from_slice(&cost.to_le_bytes());
        }
    }
    drop(connection);

    let labels_bytes: Vec<u8> = labels.iter().flat_map(|v| v.to_le_bytes()).collect();
    let children_bytes: Vec<u8> = first_child.iter().flat_map(|v| v.to_le_bytes()).collect();
    let node_entries_bytes: Vec<u8> = node_entry_start
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let meta = format!(
        "format={FORMAT_VERSION}\n{description}{}",
        extras.description
    );
    let special_bytes = if extras.special.is_empty() {
        Vec::new()
    } else {
        encode_special(&extras.special)?
    };
    let postal_bytes = if extras.postal.is_empty() {
        Vec::new()
    } else {
        encode_postal(&extras.postal)?
    };
    stats.special_readings = super::special::SpecialTable::new(&special_bytes).len();
    stats.special_bytes = special_bytes.len();
    stats.postal_rows = super::special::PostalTable::new(&postal_bytes).len();
    stats.postal_bytes = postal_bytes.len();
    // The index of reverse lookup, in the entries' final order.
    let reverse = crate::reverse::index::encode(order.iter().enumerate().map(|(id, &i)| {
        let e = &entries[i];
        (id as u32, e.key.as_slice(), e.surface.as_str())
    }));

    let mut sections: Vec<([u8; 4], &[u8])> = vec![
        (TAG_LABELS, &labels_bytes),
        (TAG_CHILDREN, &children_bytes),
        (TAG_NODE_ENTRIES, &node_entries_bytes),
        (TAG_ENTRY_RECORDS, &records),
        (TAG_ENTRY_SURFACES, &surface_offsets),
        (TAG_SURFACES, &pool),
        (TAG_CONNECTION, &matrix),
        (TAG_META, meta.as_bytes()),
    ];
    // Optional: a source that does not know what its classes are leaves it
    // out, and readers treat every class as an ordinary word.
    if !class_flags.is_empty() {
        sections.push((TAG_CLASS_FLAGS, &class_flags));
    }
    if !parts_bytes.is_empty() {
        sections.push((TAG_CLASS_PARTS, &parts_bytes));
    }
    if !special_bytes.is_empty() {
        sections.push((TAG_SPECIAL, &special_bytes));
    }
    if !postal_bytes.is_empty() {
        sections.push((TAG_POSTAL, &postal_bytes));
    }
    if !reverse.is_empty() {
        sections.push((TAG_REVERSE, &reverse));
    }
    let section_count = sections.len();

    let table_end = HEADER_LEN + section_count * SECTION_ENTRY_LEN;
    let mut out: Vec<u8> = vec![0; table_end];
    let mut table: Vec<u8> = Vec::with_capacity(section_count * SECTION_ENTRY_LEN);
    for (tag, bytes) in sections {
        while !out.len().is_multiple_of(8) {
            out.push(0);
        }
        table.extend_from_slice(&tag);
        table.extend_from_slice(&0u32.to_le_bytes());
        table.extend_from_slice(&(out.len() as u64).to_le_bytes());
        table.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out[HEADER_LEN..table_end].copy_from_slice(&table);

    out[0..8].copy_from_slice(MAGIC);
    out[8..12].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    out[12..16].copy_from_slice(&(section_count as u32).to_le_bytes());
    let file_len = out.len() as u64;
    out[16..24].copy_from_slice(&file_len.to_le_bytes());
    out[32..36].copy_from_slice(&(num_classes as u32).to_le_bytes());
    out[36..40].copy_from_slice(&(order.len() as u32).to_le_bytes());
    out[40..44].copy_from_slice(&(num_nodes as u32).to_le_bytes());
    out[44..48].copy_from_slice(&(max_key_units as u32).to_le_bytes());
    out[48..50].copy_from_slice(&bos_id.to_le_bytes());
    out[50..52].copy_from_slice(&eos_id.to_le_bytes());
    out[52..54].copy_from_slice(&unknown_id.to_le_bytes());
    let checksum = fnv1a64(&out[HEADER_LEN..]);
    out[24..32].copy_from_slice(&checksum.to_le_bytes());

    stats.bytes = out.len();
    Ok((out, stats))
}

/// Compiles `source` and writes it to `path`.
///
/// The file is written under a temporary name and renamed into place, so a
/// reader never sees a half-written dictionary. On Unix-like systems an
/// engine that has the old file mapped keeps using it undisturbed; on Windows
/// a mapped file cannot be replaced, and the rename fails until it is closed.
pub fn build_to_file(source: SourceData, path: &Path) -> Result<BuildStats, BuildError> {
    build_to_file_with(source, &Extras::default(), path)
}

/// Like [`build_to_file`], with the tables of `extras` in the file.
pub fn build_to_file_with(
    source: SourceData,
    extras: &Extras,
    path: &Path,
) -> Result<BuildStats, BuildError> {
    let (bytes, stats) = compile_with(source, extras)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    let io = |e| BuildError::Io(format!("writing {}", path.display()), e);
    let mut file = std::fs::File::create(&tmp).map_err(io)?;
    file.write_all(&bytes).map_err(io)?;
    file.sync_all().map_err(io)?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(io)?;
    Ok(stats)
}
