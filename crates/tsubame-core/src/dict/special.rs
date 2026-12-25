//! Two optional sections of the dictionary file that are not words: a table
//! of special entries by reading (symbols, 顔文字, emoji, single kanji), and
//! a table of postal codes with their addresses.
//!
//! Neither takes part in the lattice search. They are looked up by the
//! candidate-rewriting stage ([`crate::rewrite`]), which decides whether and
//! where to offer what they hold. A dictionary without them is complete; a
//! reader that does not know them ignores them.
//!
//! # `SPCL`: special entries by reading
//!
//! ```text
//! u32 count               readings
//! u32 max reading length  in characters
//! u32 × (count + 1)       offset of each reading's record in the blob;
//!                         records are sorted by the bytes of the reading
//! blob, a record being:
//!   u8 length, reading (UTF-8)
//!   u16 entries, then per entry: u8 kind, u16 length, text (UTF-8)
//! ```
//!
//! # `ZIPC`: postal codes
//!
//! ```text
//! u32 count               rows (a code with several addresses has several)
//! u32 municipality count
//! u32 × count             the codes, ascending
//! u16 × count             the municipality of each row
//! (padding to 4 bytes)
//! u32 × (count + 1)       offset of each row's town in the town blob
//! u32 × (municipalities + 1)  offset of each municipality's name in its blob
//! u32 length of the municipality blob, then the blob (UTF-8)
//! town blob (UTF-8), to the end of the section
//! ```
//!
//! An address is its municipality (prefecture and city, `東京都千代田区`)
//! followed by its town (`千代田`, possibly empty). Storing the two apart
//! halves the table: 120,000 rows share fewer than 2,000 municipalities.
//!
//! Readers never trust the bytes: every access is bounds-checked, and a
//! damaged section yields no entries rather than a panic.

use super::builder::BuildError;
use crate::rewrite::Kind;

/// An entry of the table of special entries, as read from a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecialEntry {
    /// The reading, in hiragana, or what is typed for a symbol (`->`).
    pub reading: String,
    /// What it is: a symbol, a 顔文字, an emoji or a kanji.
    pub kind: Kind,
    /// The text offered.
    pub text: String,
}

/// A row of the postal code table, as read from a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostalEntry {
    /// The seven digits, as a number.
    pub code: u32,
    /// Prefecture and municipality: `東京都千代田区`.
    pub municipality: String,
    /// The rest of the address the code stands for; may be empty.
    pub town: String,
}

/// What a dictionary can hold besides its words.
#[derive(Debug, Clone, Default)]
pub struct Extras {
    /// Special entries, in the order they are to be offered within a
    /// reading.
    pub special: Vec<SpecialEntry>,
    /// Postal codes, in any order.
    pub postal: Vec<PostalEntry>,
    /// `key=value` lines describing where these came from, stored in the
    /// dictionary's metadata.
    pub description: String,
}

impl Extras {
    pub fn is_empty(&self) -> bool {
        self.special.is_empty() && self.postal.is_empty()
    }
}

/// The largest postal code.
pub const MAX_POSTAL_CODE: u32 = 9_999_999;

fn limit(message: impl Into<String>) -> BuildError {
    BuildError::Limit(message.into())
}

/// Compiles special entries into the bytes of an `SPCL` section.
pub(crate) fn encode_special(entries: &[SpecialEntry]) -> Result<Vec<u8>, BuildError> {
    // Group by reading, keeping the order of the entries within one.
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by(|&a, &b| {
        entries[a]
            .reading
            .as_bytes()
            .cmp(entries[b].reading.as_bytes())
            .then(a.cmp(&b))
    });
    let mut offsets: Vec<u32> = Vec::new();
    let mut blob: Vec<u8> = Vec::new();
    let mut max_chars = 0usize;
    let mut at = 0;
    while at < order.len() {
        let reading = &entries[order[at]].reading;
        let group = order[at..]
            .iter()
            .take_while(|&&i| entries[i].reading == *reading)
            .count();
        let length = u8::try_from(reading.len())
            .ok()
            .filter(|&l| l > 0)
            .ok_or_else(|| limit(format!("special reading of {} bytes", reading.len())))?;
        offsets.push(blob.len() as u32);
        blob.push(length);
        blob.extend_from_slice(reading.as_bytes());
        // The same text twice under one reading is listed once, as the
        // kind it had first.
        let mut texts: Vec<&SpecialEntry> = Vec::new();
        for &i in &order[at..at + group] {
            if texts.iter().all(|e| e.text != entries[i].text) {
                texts.push(&entries[i]);
            }
        }
        let count = u16::try_from(texts.len())
            .map_err(|_| limit(format!("{} special entries for one reading", texts.len())))?;
        blob.extend_from_slice(&count.to_le_bytes());
        for entry in texts {
            let kind = entry
                .kind
                .code()
                .ok_or_else(|| BuildError::Parse(format!("{:?} is not stored", entry.kind)))?;
            let length = u16::try_from(entry.text.len())
                .ok()
                .filter(|&l| l > 0)
                .ok_or_else(|| limit(format!("special text of {} bytes", entry.text.len())))?;
            blob.push(kind);
            blob.extend_from_slice(&length.to_le_bytes());
            blob.extend_from_slice(entry.text.as_bytes());
        }
        max_chars = max_chars.max(reading.chars().count());
        at += group;
    }
    if blob.len() > u32::MAX as usize {
        return Err(limit("special entries exceed 4 GiB"));
    }
    offsets.push(blob.len() as u32);

    let mut out = Vec::with_capacity(8 + offsets.len() * 4 + blob.len());
    out.extend_from_slice(&((offsets.len() - 1) as u32).to_le_bytes());
    out.extend_from_slice(&(max_chars as u32).to_le_bytes());
    for offset in offsets {
        out.extend_from_slice(&offset.to_le_bytes());
    }
    out.extend_from_slice(&blob);
    Ok(out)
}

/// Compiles postal rows into the bytes of a `ZIPC` section.
pub(crate) fn encode_postal(entries: &[PostalEntry]) -> Result<Vec<u8>, BuildError> {
    let mut rows: Vec<&PostalEntry> = entries.iter().collect();
    rows.sort_by_key(|row| row.code);
    rows.dedup_by(|b, a| a == b);
    if let Some(bad) = rows.iter().find(|row| row.code > MAX_POSTAL_CODE) {
        return Err(BuildError::Parse(format!(
            "{} is not a postal code",
            bad.code
        )));
    }

    let mut municipalities: Vec<&str> = Vec::new();
    let mut index_of: std::collections::HashMap<&str, u16> = std::collections::HashMap::new();
    let mut codes: Vec<u8> = Vec::with_capacity(rows.len() * 4);
    let mut indexes: Vec<u8> = Vec::with_capacity(rows.len() * 2);
    let mut town_offsets: Vec<u8> = Vec::with_capacity(rows.len() * 4 + 4);
    let mut towns: Vec<u8> = Vec::new();
    for row in &rows {
        let index = match index_of.get(row.municipality.as_str()) {
            Some(&index) => index,
            None => {
                let index = u16::try_from(municipalities.len())
                    .map_err(|_| limit("more than 65536 municipalities"))?;
                municipalities.push(&row.municipality);
                index_of.insert(&row.municipality, index);
                index
            }
        };
        codes.extend_from_slice(&row.code.to_le_bytes());
        indexes.extend_from_slice(&index.to_le_bytes());
        town_offsets.extend_from_slice(&(towns.len() as u32).to_le_bytes());
        towns.extend_from_slice(row.town.as_bytes());
    }
    if towns.len() > u32::MAX as usize {
        return Err(limit("postal towns exceed 4 GiB"));
    }
    town_offsets.extend_from_slice(&(towns.len() as u32).to_le_bytes());
    let mut names: Vec<u8> = Vec::new();
    let mut name_offsets: Vec<u8> = Vec::new();
    for name in &municipalities {
        name_offsets.extend_from_slice(&(names.len() as u32).to_le_bytes());
        names.extend_from_slice(name.as_bytes());
    }
    name_offsets.extend_from_slice(&(names.len() as u32).to_le_bytes());

    let mut out = Vec::new();
    out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    out.extend_from_slice(&(municipalities.len() as u32).to_le_bytes());
    out.extend_from_slice(&codes);
    out.extend_from_slice(&indexes);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
    out.extend_from_slice(&town_offsets);
    out.extend_from_slice(&name_offsets);
    out.extend_from_slice(&(names.len() as u32).to_le_bytes());
    out.extend_from_slice(&names);
    out.extend_from_slice(&towns);
    Ok(out)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let b = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

/// An `SPCL` section, read in place.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SpecialTable<'a> {
    bytes: &'a [u8],
}

impl<'a> SpecialTable<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        SpecialTable { bytes }
    }

    /// Number of readings.
    pub fn len(&self) -> usize {
        u32_at(self.bytes, 0).unwrap_or(0) as usize
    }

    /// Longest reading, in characters.
    pub fn max_reading_chars(&self) -> usize {
        u32_at(self.bytes, 4).unwrap_or(0) as usize
    }

    /// The record of reading `index`: its reading and what follows it.
    fn record(&self, index: usize) -> Option<(&'a [u8], &'a [u8])> {
        let blob = 8 + (self.len().checked_add(1)?).checked_mul(4)?;
        let start = blob.checked_add(u32_at(self.bytes, 8 + index * 4)? as usize)?;
        let end = blob.checked_add(u32_at(self.bytes, 8 + (index + 1) * 4)? as usize)?;
        let record = self.bytes.get(start..end)?;
        let (&length, rest) = record.split_first()?;
        (rest.len() >= usize::from(length)).then(|| rest.split_at(usize::from(length)))
    }

    /// The entries of one record.
    fn entries(mut rest: &'a [u8]) -> Option<Vec<(Kind, &'a str)>> {
        let count = u16_at(rest, 0)?;
        rest = rest.get(2..)?;
        let mut out = Vec::with_capacity(usize::from(count).min(16));
        for _ in 0..count {
            let kind = *rest.first()?;
            let length = usize::from(u16_at(rest, 1)?);
            let text = std::str::from_utf8(rest.get(3..3 + length)?).ok()?;
            rest = rest.get(3 + length..)?;
            // An entry of a kind this build does not know is skipped.
            if let Some(kind) = Kind::from_code(kind) {
                out.push((kind, text));
            }
        }
        Some(out)
    }

    /// The entries for `reading`, in the order they were given.
    pub fn lookup(&self, reading: &str) -> Vec<(Kind, &'a str)> {
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let middle = low + (high - low) / 2;
            let Some((key, rest)) = self.record(middle) else {
                return Vec::new();
            };
            match key.cmp(reading.as_bytes()) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Self::entries(rest).unwrap_or_default(),
            }
        }
        Vec::new()
    }

    /// Reads every record: `Err` with what is wrong, if anything is.
    pub fn verify(&self) -> Result<(), String> {
        let mut previous: Option<&[u8]> = None;
        let mut longest = 0;
        for index in 0..self.len() {
            let (key, rest) = self
                .record(index)
                .ok_or_else(|| format!("special record {index} lies outside the section"))?;
            let reading = std::str::from_utf8(key)
                .map_err(|_| format!("special reading {index} is not UTF-8"))?;
            if previous.is_some_and(|p| p >= key) {
                return Err(format!("special readings are not sorted at {index}"));
            }
            Self::entries(rest).ok_or_else(|| format!("special record {index} is malformed"))?;
            longest = longest.max(reading.chars().count());
            previous = Some(key);
        }
        if longest > self.max_reading_chars() {
            return Err("a special reading is longer than the header says".to_string());
        }
        Ok(())
    }
}

/// A `ZIPC` section, read in place.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PostalTable<'a> {
    bytes: &'a [u8],
}

impl<'a> PostalTable<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        PostalTable { bytes }
    }

    /// Number of rows.
    pub fn len(&self) -> usize {
        u32_at(self.bytes, 0).unwrap_or(0) as usize
    }

    fn municipalities(&self) -> usize {
        u32_at(self.bytes, 4).unwrap_or(0) as usize
    }

    /// Where the parts start: codes, municipality indexes, town offsets,
    /// name offsets, names, towns.
    fn layout(&self) -> Option<[usize; 6]> {
        let rows = self.len();
        let codes = 8usize;
        let indexes = codes.checked_add(rows.checked_mul(4)?)?;
        let town_offsets = indexes.checked_add(rows.checked_mul(2)?)?.checked_add(3)? & !3;
        let name_offsets = town_offsets.checked_add(rows.checked_add(1)?.checked_mul(4)?)?;
        let names_length =
            name_offsets.checked_add(self.municipalities().checked_add(1)?.checked_mul(4)?)?;
        let names = names_length.checked_add(4)?;
        let towns = names.checked_add(u32_at(self.bytes, names_length)? as usize)?;
        (towns <= self.bytes.len()).then_some([
            codes,
            indexes,
            town_offsets,
            name_offsets,
            names,
            towns,
        ])
    }

    fn code(&self, layout: &[usize; 6], row: usize) -> Option<u32> {
        u32_at(self.bytes, layout[0] + row * 4)
    }

    /// The bytes of the name of municipality `index`.
    fn name(&self, layout: &[usize; 6], index: usize) -> Option<&'a [u8]> {
        let [_, _, _, name_offsets, names, towns] = *layout;
        let start = u32_at(self.bytes, name_offsets + index * 4)? as usize;
        let end = u32_at(self.bytes, name_offsets + (index + 1) * 4)? as usize;
        let name = self
            .bytes
            .get(names.checked_add(start)?..names.checked_add(end)?)?;
        // Names end where towns begin.
        (names + end <= towns).then_some(name)
    }

    /// The two parts of the address in `row`: the municipality and the town.
    fn address_parts(&self, layout: &[usize; 6], row: usize) -> Option<(&'a str, &'a str)> {
        let [_, indexes, town_offsets, _, _, towns] = *layout;
        let index = usize::from(u16_at(self.bytes, indexes + row * 2)?);
        if index >= self.municipalities() {
            return None;
        }
        let name = self.name(layout, index)?;
        let town_start = u32_at(self.bytes, town_offsets + row * 4)? as usize;
        let town_end = u32_at(self.bytes, town_offsets + (row + 1) * 4)? as usize;
        let town = self
            .bytes
            .get(towns.checked_add(town_start)?..towns.checked_add(town_end)?)?;
        Some((
            std::str::from_utf8(name).ok()?,
            std::str::from_utf8(town).ok()?,
        ))
    }

    fn address(&self, layout: &[usize; 6], row: usize) -> Option<String> {
        let (name, town) = self.address_parts(layout, row)?;
        let mut address = String::with_capacity(name.len() + town.len());
        address.push_str(name);
        address.push_str(town);
        Some(address)
    }

    /// The addresses of `code`, in the order of the source.
    pub fn lookup(&self, code: u32) -> Vec<String> {
        let Some(layout) = self.layout() else {
            return Vec::new();
        };
        // The first row with a code not below the one asked for.
        let (mut low, mut high) = (0, self.len());
        while low < high {
            let middle = low + (high - low) / 2;
            match self.code(&layout, middle) {
                Some(found) if found < code => low = middle + 1,
                Some(_) => high = middle,
                None => return Vec::new(),
            }
        }
        let mut out = Vec::new();
        let mut row = low;
        while row < self.len() && self.code(&layout, row) == Some(code) {
            if let Some(address) = self.address(&layout, row)
                && !out.contains(&address)
            {
                out.push(address);
            }
            row += 1;
        }
        out
    }

    /// Reads every row: `Err` with what is wrong, if anything is.
    ///
    /// The engine host runs this over the whole table each time it starts,
    /// so the text is not read row by row: each municipality's name is
    /// checked once and the towns are checked as one text, after which a row
    /// is right if its offsets are in order and fall between characters.
    /// What passes has an address in every row.
    pub fn verify(&self) -> Result<(), String> {
        let rows = self.len();
        if rows == 0 {
            return Ok(());
        }
        let layout = self
            .layout()
            .ok_or("the postal table does not fit its section")?;
        let [_, indexes, town_offsets, _, _, towns] = layout;
        let municipalities = self.municipalities();
        for index in 0..municipalities {
            self.name(&layout, index)
                .and_then(|name| std::str::from_utf8(name).ok())
                .ok_or_else(|| format!("postal municipality {index} has a bad name"))?;
        }
        let town_offset =
            |row: usize| u32_at(self.bytes, town_offsets + row * 4).map(|offset| offset as usize);
        let bad_towns = "the towns of the postal table are not text";
        let first = town_offset(0).ok_or(bad_towns)?;
        let last = town_offset(rows).ok_or(bad_towns)?;
        let text = towns
            .checked_add(first)
            .zip(towns.checked_add(last))
            .and_then(|(start, end)| self.bytes.get(start..end))
            .and_then(|text| std::str::from_utf8(text).ok())
            .ok_or(bad_towns)?;
        let mut previous = 0;
        let mut town_start = first;
        for row in 0..rows {
            let code = self
                .code(&layout, row)
                .filter(|&code| code >= previous && code <= MAX_POSTAL_CODE)
                .ok_or_else(|| format!("postal row {row} has a bad code"))?;
            let town_end = u16_at(self.bytes, indexes + row * 2)
                .filter(|&index| usize::from(index) < municipalities)
                .and_then(|_| town_offset(row + 1))
                .filter(|&end| {
                    town_start <= end && end <= last && text.is_char_boundary(end - first)
                })
                .ok_or_else(|| format!("postal row {row} has a bad address"))?;
            previous = code;
            town_start = town_end;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn special(reading: &str, kind: Kind, text: &str) -> SpecialEntry {
        SpecialEntry {
            reading: reading.to_string(),
            kind,
            text: text.to_string(),
        }
    }

    fn postal(code: u32, municipality: &str, town: &str) -> PostalEntry {
        PostalEntry {
            code,
            municipality: municipality.to_string(),
            town: town.to_string(),
        }
    }

    #[test]
    fn special_entries_round_trip() {
        let entries = vec![
            special("ねこ", Kind::Emoji, "🐱"),
            special("やじるし", Kind::Symbol, "⇨"),
            special("ねこ", Kind::Emoji, "🐈"),
            special("ねこ", Kind::Emoticon, "(=^・^=)"),
            special("あ", Kind::Symbol, "ア"),
            // Listed once.
            special("ねこ", Kind::Symbol, "🐱"),
        ];
        let bytes = encode_special(&entries).unwrap();
        let table = SpecialTable::new(&bytes);
        table.verify().unwrap();
        assert_eq!(table.len(), 3);
        assert_eq!(table.max_reading_chars(), 4);
        assert_eq!(
            table.lookup("ねこ"),
            [
                (Kind::Emoji, "🐱"),
                (Kind::Emoji, "🐈"),
                (Kind::Emoticon, "(=^・^=)")
            ]
        );
        assert_eq!(table.lookup("やじるし"), [(Kind::Symbol, "⇨")]);
        assert_eq!(table.lookup("あ"), [(Kind::Symbol, "ア")]);
        assert!(table.lookup("ね").is_empty());
        assert!(table.lookup("ねこの").is_empty());
        assert!(table.lookup("").is_empty());
    }

    #[test]
    fn an_empty_special_table_is_valid() {
        let bytes = encode_special(&[]).unwrap();
        let table = SpecialTable::new(&bytes);
        table.verify().unwrap();
        assert_eq!(table.len(), 0);
        assert!(table.lookup("ねこ").is_empty());
        assert!(SpecialTable::new(&[]).lookup("ねこ").is_empty());
    }

    #[test]
    fn special_entries_have_limits() {
        assert!(encode_special(&[special("", Kind::Symbol, "x")]).is_err());
        assert!(encode_special(&[special("あ", Kind::Symbol, "")]).is_err());
        assert!(encode_special(&[special(&"あ".repeat(100), Kind::Symbol, "x")]).is_err());
        assert!(encode_special(&[special("あ", Kind::Date, "x")]).is_err());
    }

    #[test]
    fn postal_rows_round_trip() {
        let rows = vec![
            postal(1_000_001, "東京都千代田区", "千代田"),
            postal(600_000, "北海道札幌市中央区", ""),
            postal(1_000_002, "東京都千代田区", "皇居外苑"),
            // One code, two towns; and a repeated row.
            postal(4_980_000, "愛知県弥富市", ""),
            postal(4_980_000, "三重県桑名郡木曽岬町", ""),
            postal(1_000_001, "東京都千代田区", "千代田"),
        ];
        let bytes = encode_postal(&rows).unwrap();
        let table = PostalTable::new(&bytes);
        table.verify().unwrap();
        assert_eq!(table.len(), 5);
        assert_eq!(table.lookup(1_000_001), ["東京都千代田区千代田"]);
        assert_eq!(table.lookup(1_000_002), ["東京都千代田区皇居外苑"]);
        assert_eq!(table.lookup(600_000), ["北海道札幌市中央区"]);
        assert_eq!(
            table.lookup(4_980_000),
            ["愛知県弥富市", "三重県桑名郡木曽岬町"]
        );
        assert!(table.lookup(1_000_003).is_empty());
        assert!(table.lookup(0).is_empty());
        assert!(table.lookup(MAX_POSTAL_CODE).is_empty());
        assert!(encode_postal(&[postal(10_000_000, "x", "y")]).is_err());
    }

    #[test]
    fn an_empty_postal_table_is_valid() {
        let bytes = encode_postal(&[]).unwrap();
        let table = PostalTable::new(&bytes);
        table.verify().unwrap();
        assert!(table.lookup(1_000_001).is_empty());
        assert!(PostalTable::new(&[]).lookup(1_000_001).is_empty());
    }

    /// The rows one by one, as lookups read them: what `verify` promises.
    fn every_row_reads(table: &PostalTable) -> bool {
        let Some(layout) = table.layout() else {
            return table.len() == 0;
        };
        let mut previous = 0;
        (0..table.len()).all(|row| {
            let code = table.code(&layout, row);
            let in_order = code.is_some_and(|code| code >= previous && code <= MAX_POSTAL_CODE);
            previous = code.unwrap_or(0);
            in_order && table.address(&layout, row).is_some()
        })
    }

    /// `verify` reads the text once and the rows by their offsets. Whatever
    /// it lets through must be a table of which every row can be read, and
    /// it must not refuse a table for anything a row does not show.
    #[test]
    fn a_verified_postal_table_has_an_address_in_every_row() {
        let bytes = encode_postal(&[
            postal(600_000, "北海道札幌市中央区", "旭ケ丘"),
            postal(600_000, "北海道札幌市中央区", ""),
            postal(1_000_001, "東京都千代田区", "千代田"),
            postal(1_000_002, "東京都千代田区", "一ツ橋（1丁目）"),
            postal(9_071_801, "沖縄県八重山郡与那国町", "与那国"),
        ])
        .unwrap();
        let table = PostalTable::new(&bytes);
        table.verify().unwrap();
        assert!(every_row_reads(&table));

        let (mut passed, mut refused) = (0, 0);
        let mut check = |bytes: &[u8]| {
            let table = PostalTable::new(bytes);
            let verified = table.verify().is_ok();
            assert_eq!(verified, every_row_reads(&table), "{bytes:?}");
            if verified {
                passed += 1;
            } else {
                refused += 1;
            }
        };
        for cut in 0..bytes.len() {
            check(&bytes[..cut]);
        }
        for at in 0..bytes.len() {
            for value in [0u8, 1, 0x7f, 0x80, 0xe3, 0xff] {
                if bytes[at] != value {
                    let mut damaged = bytes.clone();
                    damaged[at] = value;
                    check(&damaged);
                }
            }
            for bit in 0..8 {
                let mut damaged = bytes.clone();
                damaged[at] ^= 1 << bit;
                check(&damaged);
            }
        }
        // Both happen: a changed letter is still a table, a changed offset is not.
        assert!(
            passed > 100 && refused > 100,
            "{passed} passed, {refused} refused"
        );
    }

    /// Every way of cutting or corrupting a section must be survived.
    #[test]
    fn damaged_sections_do_not_panic() {
        let special_bytes = encode_special(&[
            special("ねこ", Kind::Emoji, "🐱"),
            special("やじるし", Kind::Symbol, "⇨"),
        ])
        .unwrap();
        let postal_bytes = encode_postal(&[
            postal(1_000_001, "東京都千代田区", "千代田"),
            postal(600_000, "北海道札幌市中央区", "旭ケ丘"),
        ])
        .unwrap();
        for cut in 0..special_bytes.len() {
            let table = SpecialTable::new(&special_bytes[..cut]);
            let _ = table.lookup("ねこ");
            let _ = table.lookup("やじるし");
            let _ = table.verify();
        }
        for cut in 0..postal_bytes.len() {
            let table = PostalTable::new(&postal_bytes[..cut]);
            let _ = table.lookup(1_000_001);
            let _ = table.lookup(600_000);
            let _ = table.verify();
        }
        for at in 0..special_bytes.len() {
            for value in [0u8, 0x7f, 0xff] {
                let mut bytes = special_bytes.clone();
                bytes[at] = value;
                let table = SpecialTable::new(&bytes);
                let _ = table.lookup("ねこ");
                let _ = table.lookup("やじるし");
                let _ = table.verify();
            }
        }
        for at in 0..postal_bytes.len() {
            for value in [0u8, 0x7f, 0xff] {
                let mut bytes = postal_bytes.clone();
                bytes[at] = value;
                let table = PostalTable::new(&bytes);
                let _ = table.lookup(1_000_001);
                let _ = table.lookup(600_000);
                let _ = table.verify();
            }
        }
    }
}
