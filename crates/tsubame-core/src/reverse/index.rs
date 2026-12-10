//! The `RVRS` section of a compiled dictionary: the entries listed by how
//! they are written, so that reverse lookup can find every word a written
//! text starts with.
//!
//! The section is a list of entry ids (little-endian `u32`), sorted by the
//! entry's surface (as UTF-8 bytes) and then by id. It lists only the
//! entries whose surface is *not* their reading written in kana: a word
//! written `ねこ` or `ネコ` with the reading `ねこ`, or a symbol that is its own
//! reading, is found through the reading trie instead, by looking up the
//! written text converted to hiragana. That keeps the section to the entries
//! that need it (about 70% of the Mozc dictionary's).

use crate::dict::Dictionary;
use crate::kana::char_to_hiragana;

/// Whether `surface` is the reading `key` (UTF-16) written in kana or as
/// itself: converting its katakana to hiragana gives the reading.
fn spells_reading(surface: &str, key: &[u16]) -> bool {
    let mut units = key.iter();
    let mut buf = [0u16; 2];
    for c in surface.chars() {
        for unit in char_to_hiragana(c).encode_utf16(&mut buf) {
            if units.next() != Some(unit) {
                return false;
            }
        }
    }
    units.next().is_none()
}

/// The `RVRS` section for entries given as (final id, reading in UTF-16,
/// surface). Empty if no entry needs it.
pub(crate) fn encode<'a>(entries: impl Iterator<Item = (u32, &'a [u16], &'a str)>) -> Vec<u8> {
    let mut listed: Vec<(&'a str, u32)> = entries
        .filter(|(_, key, surface)| !spells_reading(surface, key))
        .map(|(id, _, surface)| (surface, id))
        .collect();
    // `str` orders by its bytes.
    listed.sort_unstable();
    listed
        .into_iter()
        .flat_map(|(_, id)| id.to_le_bytes())
        .collect()
}

/// Checks the section of `dict`: every id names an entry, and the order is
/// the one [`encode`] writes. A dictionary that passes cannot make a lookup
/// panic; one that fails only on the order would give wrong readings. Does
/// not rely on the entries having been verified (it may run at the same
/// time): a damaged surface reads as empty here.
pub(crate) fn verify(dict: &Dictionary) -> Result<(), String> {
    let index = Index::new(dict);
    let mut previous: Option<(&[u8], u32)> = None;
    for at in 0..index.len {
        let id = index.id(at);
        if id >= dict.num_entries() {
            return Err(format!(
                "reverse index names entry {id}, which does not exist"
            ));
        }
        let surface = dict.surface_bytes(id);
        if let Some(before) = previous
            && before >= (surface, id)
        {
            return Err(format!("reverse index is out of order at {at}"));
        }
        previous = Some((surface, id));
    }
    Ok(())
}

/// The `RVRS` section of one dictionary, for searching.
pub(crate) struct Index<'a> {
    dict: &'a Dictionary,
    ids: &'a [u8],
    len: usize,
}

impl<'a> Index<'a> {
    pub(crate) fn new(dict: &'a Dictionary) -> Self {
        let ids = dict.reverse_index();
        Index {
            dict,
            ids,
            len: ids.len() / 4,
        }
    }

    #[inline]
    fn id(&self, at: usize) -> u32 {
        let b = &self.ids[at * 4..at * 4 + 4];
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    #[inline]
    fn surface(&self, at: usize) -> &'a [u8] {
        self.dict.surface_bytes(self.id(at))
    }

    /// The first position in `lo..hi` at which `before` is false. `before`
    /// must be true for a prefix of the range and false after it.
    fn partition(&self, lo: usize, hi: usize, before: impl Fn(&[u8]) -> bool) -> usize {
        let (mut lo, mut hi) = (lo, hi);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if before(self.surface(mid)) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// Calls `found(end, id)` for every listed entry whose surface is
    /// `text[..end]` for some character boundary `end`, shortest first.
    ///
    /// The entries that start with a given prefix are one stretch of the
    /// list, and the stretch for a longer prefix lies within the one for a
    /// shorter: each further character narrows the stretch with two binary
    /// searches, and the search stops as soon as it is empty.
    pub(crate) fn prefixes_of(&self, text: &str, mut found: impl FnMut(usize, u32)) {
        let bytes = text.as_bytes();
        let (mut lo, mut hi) = (0, self.len);
        for (at, ch) in text.char_indices() {
            if lo >= hi {
                return;
            }
            let end = at + ch.len_utf8();
            let prefix = &bytes[..end];
            // Within the stretch every surface starts with the previous
            // prefix; those that sort below this one come first, then those
            // that start with it, then the rest.
            lo = self.partition(lo, hi, |surface| surface < prefix);
            hi = self.partition(lo, hi, |surface| surface.starts_with(prefix));
            // A surface sorts before its own extensions: exact matches come
            // first.
            let mut at = lo;
            while at < hi && self.surface(at) == prefix {
                found(end, self.id(at));
                at += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn kana_and_self_read_surfaces_are_left_to_the_trie() {
        assert!(spells_reading("ねこ", &key("ねこ")));
        assert!(spells_reading("ネコ", &key("ねこ")));
        assert!(spells_reading("コーヒー", &key("こーひー")));
        assert!(spells_reading("、", &key("、")));
        assert!(!spells_reading("猫", &key("ねこ")));
        assert!(!spells_reading("ヶ", &key("か")));
        assert!(!spells_reading("ねこ", &key("ねこの")));
        assert!(!spells_reading("ねこの", &key("ねこ")));
        assert!(!spells_reading("Windows", &key("ういんどうず")));
    }

    #[test]
    fn sorted_by_surface_then_id() {
        let entries = [
            (0u32, key("かみ"), "紙"),
            (1, key("かみ"), "神"),
            (2, key("かみ"), "かみ"),
            (3, key("し"), "紙"),
            (4, key("かみさま"), "神様"),
        ];
        let bytes = encode(
            entries
                .iter()
                .map(|(id, key, surface)| (*id, key.as_slice(), *surface)),
        );
        let ids: Vec<u32> = bytes
            .chunks(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        // 神 (U+795E) < 神様 < 紙 (U+7D19); かみ is left out.
        assert_eq!(ids, vec![1, 4, 0, 3]);
    }
}
