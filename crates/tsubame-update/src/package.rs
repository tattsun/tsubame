//! Which package a macOS installer package is: the identifier and the
//! version of the one component in it, as its own `PackageInfo` says them
//! (docs/updater.md, "The checks before Installer opens a package").
//!
//! A package is a xar archive: a header of 28 bytes, a table of contents
//! (XML, compressed with zlib), then the files' bytes. tsubame's
//! (packaging/macos/build-pkg.sh) is a product archive with one component
//! package in it, a folder, whose `PackageInfo` (XML, compressed too)
//! begins
//!
//! ```text
//! <pkg-info ... identifier="io.github.tattsun.tsubame.pkg" ... version="0.6.0" ...>
//! ```
//!
//! which is what macOS installs it as. Only the header, the table and that
//! one small file are read, never the payload, each within [`MOST`], so
//! the time it takes has a limit too. Read only after the signature,
//! Gatekeeper and the manifest's SHA-256 vouched for the package's bytes;
//! still strict, and fuzzed (fuzz/fuzz_targets/update_package.rs). What is
//! not exactly as described is an error, never a guess: the caller then
//! opens nothing. Read here and not by one of macOS's programs, so that no
//! macOS release changes the answer, and the tests run anywhere.

#![forbid(unsafe_code)]

use std::io::{Read, Seek, SeekFrom};

/// The most the table of contents and `PackageInfo` may each have,
/// compressed and not. A release's have about 5 and 20 KB, and 1 KB.
pub const MOST: u64 = 1024 * 1024;

/// How deep elements may be in one another (a release's table: 8).
const DEEPEST: usize = 32;

/// What a package says it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub identifier: String,
    pub version: String,
}

type Result<T> = std::result::Result<T, &'static str>;

/// Reads which package `file` is.
pub fn identity(file: &mut (impl Read + Seek)) -> std::result::Result<Identity, String> {
    let mut header = [0; 28];
    file.seek(SeekFrom::Start(0))
        .and_then(|_| file.read_exact(&mut header))
        .map_err(|error| format!("the package's header: {error}"))?;
    let number = |from: usize, length: usize| {
        header[from..from + length]
            .iter()
            .fold(0u64, |number, byte| number << 8 | u64::from(*byte))
    };
    // The header: magic, its own length, version 1, the table's length
    // compressed and not, and the kind of checksum (not needed here: the
    // whole file's SHA-256 is the manifest's).
    let (length, compressed, plain) = (number(4, 2), number(8, 8), number(16, 8));
    if &header[..4] != b"xar!" || length != 28 || number(6, 2) != 1 {
        return Err("not an installer package".into());
    }
    let table = part(file, length, compressed, plain, true)
        .map_err(|why| format!("the package's table of contents: {why}"))?;
    let info = package_info(&table).map_err(|why| format!("the package's contents: {why}"))?;
    // `compressed` is at most MOST here, so only the file's offset is large.
    let info = info
        .offset
        .checked_add(length + compressed)
        .ok_or("too far in the package")
        .and_then(|at| part(file, at, info.length, info.size, info.compressed))
        .map_err(|why| format!("the package's PackageInfo: {why}"))?;
    read_package_info(&info).map_err(|why| format!("the package's PackageInfo: {why}"))
}

/// `length` bytes of the file from `at`, which are `size` bytes once
/// decompressed.
fn part(
    file: &mut (impl Read + Seek),
    at: u64,
    length: u64,
    size: u64,
    compressed: bool,
) -> Result<Vec<u8>> {
    if length > MOST || size > MOST {
        return Err("too long");
    }
    let mut bytes = vec![0; length as usize];
    file.seek(SeekFrom::Start(at))
        .and_then(|_| file.read_exact(&mut bytes))
        .map_err(|_| "cannot be read whole")?;
    if compressed {
        decompress(&bytes, size as usize)
    } else if length == size {
        Ok(bytes)
    } else {
        Err("its two lengths differ")
    }
}

/// Where `PackageInfo` is, from the end of the table of contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub offset: u64,
    /// Its bytes in the package.
    pub length: u64,
    /// Its bytes once decompressed.
    pub size: u64,
    pub compressed: bool,
}

/// Finds the one component's `PackageInfo` in the table of contents: in a
/// folder at the top, and the only file of that name in the package.
pub fn package_info(table: &[u8]) -> Result<Place> {
    fn count(files: &Element<'_>) -> Result<usize> {
        let mut found = 0;
        for file in files.all("file") {
            found += usize::from(file_name(file)? == "PackageInfo") + count(file)?;
        }
        Ok(found)
    }
    let document = parse(std::str::from_utf8(table).map_err(|_| "not text")?)?;
    let toc = document.one("xar")?.one("toc")?;
    if count(toc)? != 1 {
        return Err("not one component package");
    }
    let mut components = toc.all("file").flat_map(|folder| folder.all("file"));
    let info = components
        .find(|file| file_name(file) == Ok("PackageInfo"))
        .ok_or("not a product with a component package in it")?;
    let data = info.one("data")?;
    let number = |name| {
        let text = data.one(name)?.text;
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err("not a number");
        }
        text.parse().map_err(|_| "not a number")
    };
    Ok(Place {
        offset: number("offset")?,
        length: number("length")?,
        size: number("size")?,
        compressed: match data.one("encoding")?.attribute("style")? {
            // xar's name for it; the bytes are zlib's.
            "application/x-gzip" => true,
            "application/octet-stream" => false,
            _ => return Err("an encoding this version does not know"),
        },
    })
}

/// A file's name in the table: signing writes it again beside the first,
/// and all must be the same.
fn file_name<'a>(file: &Element<'a>) -> Result<&'a str> {
    let mut names = file.all("name").map(|name| name.text);
    let first = names.next().ok_or("a file without a name")?;
    if first.is_empty() || first.contains('&') || names.any(|name| name != first) {
        return Err("a file's name this version cannot read");
    }
    Ok(first)
}

/// The identifier and the version in a `PackageInfo`.
pub fn read_package_info(bytes: &[u8]) -> Result<Identity> {
    let document = parse(std::str::from_utf8(bytes).map_err(|_| "not text")?)?;
    let info = document.one("pkg-info")?;
    let value = |name| match info.attribute(name)? {
        "" => Err("an empty value"),
        value if value.contains('&') => Err("a value this version cannot read"),
        value => Ok(value.to_string()),
    };
    Ok(Identity {
        identifier: value("identifier")?,
        version: value("version")?,
    })
}

/// An element of the XML the two files are written in: names, attributes
/// and text, as written (an `&` in what is needed is an error, above).
#[derive(Debug, Default)]
struct Element<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
    /// Its own text, without the white space around it.
    text: &'a str,
    children: Vec<Element<'a>>,
}

impl<'a> Element<'a> {
    fn all(&self, name: &'static str) -> impl Iterator<Item = &Element<'a>> {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// The only child of this name.
    fn one(&self, name: &'static str) -> Result<&Element<'a>> {
        let mut found = self.all(name);
        match (found.next(), found.next()) {
            (Some(child), None) => Ok(child),
            _ => Err("an element missing, or there twice"),
        }
    }

    fn attribute(&self, name: &str) -> Result<&'a str> {
        let mut found = self.attributes.iter().filter(|(n, _)| *n == name);
        match (found.next(), found.next()) {
            (Some((_, value)), None) => Ok(value),
            _ => Err("an attribute missing, or there twice"),
        }
    }
}

/// Reads XML of the plain kind Apple's tools write: elements, attributes,
/// text, comments and `<?...?>`. No document type, no CDATA. Returns the
/// document: an element without a name around the outermost ones.
fn parse(text: &str) -> Result<Element<'_>> {
    const CUT: &str = "XML cut short";
    let mut open = vec![Element::default()];
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let (before, tag) = rest.split_at(at);
        add_text(&mut open, before)?;
        rest = if let Some(comment) = tag.strip_prefix("<!--") {
            comment.split_once("-->").ok_or(CUT)?.1
        } else if let Some(instruction) = tag.strip_prefix("<?") {
            instruction.split_once("?>").ok_or(CUT)?.1
        } else if tag.starts_with("<!") {
            return Err("XML with a declaration this version does not read");
        } else if let Some(end) = tag.strip_prefix("</") {
            let (name, after) = end.split_once('>').ok_or(CUT)?;
            let element = open.pop().ok_or(CUT)?;
            let parent = open.last_mut().ok_or("XML ends what it did not begin")?;
            if element.name != name.trim_end() {
                return Err("XML whose elements cross");
            }
            parent.children.push(element);
            after
        } else {
            let (element, ended, after) = start_tag(&tag[1..])?;
            if ended {
                open.last_mut().ok_or(CUT)?.children.push(element);
            } else if open.len() == DEEPEST {
                return Err("XML too deep");
            } else {
                open.push(element);
            }
            after
        };
    }
    add_text(&mut open, rest)?;
    match (open.pop(), open.pop()) {
        (Some(document), None) if document.text.is_empty() => Ok(document),
        _ => Err(CUT),
    }
}

fn add_text<'a>(open: &mut [Element<'a>], text: &'a str) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    match open.last_mut() {
        Some(element) if element.text.is_empty() => {
            element.text = text;
            Ok(())
        }
        _ => Err("XML with text in pieces"),
    }
}

/// The start of an element, after its `<`; whether it also ends there
/// (`/>`); and what follows.
fn start_tag(tag: &str) -> Result<(Element<'_>, bool, &str)> {
    const WRONG: &str = "XML with a tag this version cannot read";
    let name_end = |text: &str| {
        text.find(|c: char| c.is_whitespace() || matches!(c, '=' | '/' | '>' | '<' | '"' | '\''))
            .unwrap_or(text.len())
    };
    let (name, mut rest) = tag.split_at(name_end(tag));
    let mut element = Element {
        name,
        ..Element::default()
    };
    if name.is_empty() {
        return Err(WRONG);
    }
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("/>") {
            return Ok((element, true, after));
        }
        if let Some(after) = rest.strip_prefix('>') {
            return Ok((element, false, after));
        }
        let (name, after) = rest.split_at(name_end(rest));
        let value = after.trim_start().strip_prefix('=').ok_or(WRONG)?;
        let value = value.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
        let (value, after) = quote
            .and_then(|quote| value[1..].split_once(quote))
            .ok_or(WRONG)?;
        if name.is_empty() || value.contains('<') {
            return Err(WRONG);
        }
        element.attributes.push((name, value));
        rest = after;
    }
}

/// Decompresses a zlib stream (RFC 1950 and 1951) of exactly `size` bytes,
/// with nothing after it; never makes more than that.
pub fn decompress(bytes: &[u8], size: usize) -> Result<Vec<u8>> {
    let [method, flags, deflated @ .., a, b, c, d] = bytes else {
        return Err("cut short");
    };
    // Deflate, a window of at most 32 KB, no dictionary set beforehand.
    if method & 0x0f != 8
        || method >> 4 > 7
        || flags & 0x20 != 0
        || !(u16::from(*method) << 8 | u16::from(*flags)).is_multiple_of(31)
    {
        return Err("not zlib's");
    }
    let mut stream = Inflate {
        bytes: deflated,
        at: 0,
        out: Vec::with_capacity(size),
        size,
    };
    stream.run()?;
    if stream.at.div_ceil(8) != deflated.len() || stream.out.len() != size {
        return Err("another length than it says");
    }
    let (mut low, mut high) = (1u32, 0u32);
    for byte in &stream.out {
        low = (low + u32::from(*byte)) % 65_521;
        high = (high + low) % 65_521;
    }
    if (high << 16 | low) != u32::from_be_bytes([*a, *b, *c, *d]) {
        return Err("damaged (its checksum differs)");
    }
    Ok(stream.out)
}

struct Inflate<'a> {
    bytes: &'a [u8],
    /// The next bit.
    at: usize,
    out: Vec<u8>,
    /// The most `out` may have.
    size: usize,
}

/// A Huffman code: how many codes there are of each length (1 to 15), and
/// the symbols in the codes' order.
struct Code {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Code {
    /// From each symbol's length (0: not used). A code of more symbols
    /// than its lengths have room for is refused; one with room left is
    /// not (one distance alone is written so), and a bit pattern without a
    /// symbol is an error when it comes.
    fn new(lengths: &[u8]) -> Result<Code> {
        let mut counts = [0u16; 16];
        for length in lengths {
            counts[usize::from(*length)] += 1;
        }
        counts[0] = 0;
        let mut left = 1i32;
        for count in &counts[1..] {
            left = left * 2 - i32::from(*count);
            if left < 0 {
                return Err("a code that cannot be");
            }
        }
        let mut symbols = Vec::new();
        for length in 1..16 {
            for (symbol, l) in lengths.iter().enumerate() {
                if *l == length {
                    symbols.push(symbol as u16);
                }
            }
        }
        Ok(Code { counts, symbols })
    }
}

/// The lengths of matches from symbol 257 on, and of distances: the
/// smallest of each symbol, and how many bits follow to add to it.
const LENGTHS: [(u16, u8); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];
const DISTANCES: [(u16, u8); 30] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 1),
    (7, 1),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 4),
    (49, 4),
    (65, 5),
    (97, 5),
    (129, 6),
    (193, 6),
    (257, 7),
    (385, 7),
    (513, 8),
    (769, 8),
    (1025, 9),
    (1537, 9),
    (2049, 10),
    (3073, 10),
    (4097, 11),
    (6145, 11),
    (8193, 12),
    (12289, 12),
    (16385, 13),
    (24577, 13),
];
/// The order a block's table gives the lengths of its lengths' code in.
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

impl Inflate<'_> {
    /// The next `count` bits (at most 16), the first the lowest.
    fn bits(&mut self, count: u8) -> Result<usize> {
        let mut value = 0;
        for i in 0..count {
            let byte = self.bytes.get(self.at / 8).ok_or("cut short")?;
            value |= usize::from(byte >> (self.at % 8) & 1) << i;
            self.at += 1;
        }
        Ok(value)
    }

    /// The next symbol of `code`, whose bits come the highest first.
    fn symbol(&mut self, code: &Code) -> Result<usize> {
        let (mut value, mut first, mut index) = (0usize, 0usize, 0usize);
        for count in &code.counts[1..] {
            value |= self.bits(1)?;
            let count = usize::from(*count);
            if value < first + count {
                return Ok(usize::from(code.symbols[index + value - first]));
            }
            index += count;
            first = (first + count) << 1;
            value <<= 1;
        }
        Err("a code without a meaning")
    }

    fn push(&mut self, byte: u8) -> Result<()> {
        if self.out.len() == self.size {
            return Err("longer than it says");
        }
        self.out.push(byte);
        Ok(())
    }

    fn run(&mut self) -> Result<()> {
        loop {
            let last = self.bits(1)? == 1;
            match self.bits(2)? {
                0 => self.stored()?,
                1 => {
                    let mut lengths = [8u8; 288];
                    lengths[144..256].fill(9);
                    lengths[256..280].fill(7);
                    self.block(&Code::new(&lengths)?, &Code::new(&[5; 30])?)?;
                }
                2 => {
                    let (symbols, distances) = self.codes()?;
                    self.block(&symbols, &distances)?;
                }
                _ => return Err("a block this version does not know"),
            }
            if last {
                return Ok(());
            }
        }
    }

    /// A block of bytes as they are, from the next whole byte.
    fn stored(&mut self) -> Result<()> {
        self.at = self.at.next_multiple_of(8);
        let length = self.bits(16)?;
        if self.bits(16)? != length ^ 0xffff {
            return Err("damaged");
        }
        for _ in 0..length {
            let byte = self.bits(8)? as u8;
            self.push(byte)?;
        }
        Ok(())
    }

    /// The two codes a block brings itself.
    fn codes(&mut self) -> Result<(Code, Code)> {
        let symbols = self.bits(5)? + 257;
        let distances = self.bits(5)? + 1;
        let given = self.bits(4)? + 4;
        let mut lengths = [0u8; 19];
        for place in &ORDER[..given] {
            lengths[*place] = self.bits(3)? as u8;
        }
        let code = Code::new(&lengths)?;
        let mut lengths = Vec::with_capacity(symbols + distances);
        while lengths.len() < symbols + distances {
            let (value, times) = match self.symbol(&code)? {
                16 => (*lengths.last().ok_or("damaged")?, self.bits(2)? + 3),
                17 => (0, self.bits(3)? + 3),
                18 => (0, self.bits(7)? + 11),
                length => (length as u8, 1),
            };
            lengths.resize(lengths.len() + times, value);
        }
        if lengths.len() != symbols + distances || symbols > 286 || distances > 30 {
            return Err("damaged");
        }
        Ok((
            Code::new(&lengths[..symbols])?,
            Code::new(&lengths[symbols..])?,
        ))
    }

    fn block(&mut self, symbols: &Code, distances: &Code) -> Result<()> {
        loop {
            let symbol = self.symbol(symbols)?;
            match symbol {
                0..=255 => self.push(symbol as u8)?,
                256 => return Ok(()),
                _ => {
                    let (length, more) = *LENGTHS.get(symbol - 257).ok_or("damaged")?;
                    let length = usize::from(length) + self.bits(more)?;
                    let distance = self.symbol(distances)?;
                    let (distance, more) = *DISTANCES.get(distance).ok_or("damaged")?;
                    let distance = usize::from(distance) + self.bits(more)?;
                    let from = self.out.len().checked_sub(distance).ok_or("damaged")?;
                    for at in from..from + length {
                        self.push(self.out[at])?;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// An uninstaller package before it is signed, whole and small: made by
    /// hand in the form that Apple's pkgbuild and productbuild give one,
    /// with neutral values (times of 1970, the user root, a made-up build of
    /// macOS). The fuzz target update_package starts from the same file.
    const UNINSTALLER: &[u8] = include_bytes!("package/uninstaller-unsigned.pkg");

    /// `bytes` as zlib may write them, in blocks as they are.
    fn compress(bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        let mut blocks = bytes.chunks(0xffff).peekable();
        if blocks.peek().is_none() {
            out.extend([1, 0, 0, 0xff, 0xff]);
        }
        while let Some(block) = blocks.next() {
            out.push(u8::from(blocks.peek().is_none()));
            out.extend((block.len() as u16).to_le_bytes());
            out.extend((!(block.len() as u16)).to_le_bytes());
            out.extend(block);
        }
        let (mut low, mut high) = (1u32, 0u32);
        for byte in bytes {
            low = (low + u32::from(*byte)) % 65_521;
            high = (high + low) % 65_521;
        }
        out.extend((high << 16 | low).to_be_bytes());
        out
    }

    /// An archive with this table of contents and these bytes after it.
    fn archive(table: &str, heap: &[u8]) -> Vec<u8> {
        let compressed = compress(table.as_bytes());
        let mut out = b"xar!\0\x1c\0\x01".to_vec();
        out.extend((compressed.len() as u64).to_be_bytes());
        out.extend((table.len() as u64).to_be_bytes());
        out.extend(1u32.to_be_bytes());
        out.extend(compressed);
        out.extend(heap);
        out
    }

    const INFO: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<pkg-info overwrite-permissions=\"true\" identifier=\"@ID@\" version=\"@VERSION@\" format-version=\"2\" auth=\"root\">\n    <payload numberOfFiles=\"58\" installKBytes=\"1\"/>\n    <bundle id=\"x\" version=\"9\"/>\n</pkg-info>\n";
    const TABLE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xar>\n <toc>\n  <checksum style=\"sha1\"><offset>0</offset><size>20</size></checksum>\n  <file id=\"1\"><data><length>1</length><offset>20</offset><size>1</size><encoding style=\"application/octet-stream\"/></data><type>file</type><name>Distribution</name></file>\n  <file id=\"2\"><type>directory</type><name>tsubame.pkg</name><name>tsubame.pkg</name>\n   <file id=\"3\"><data><length>@LENGTH@</length><encoding style=\"application/x-gzip\"/><offset>21</offset><size>@SIZE@</size></data><type>file</type><name>PackageInfo</name><name>PackageInfo</name></file>\n  </file>\n </toc>\n</xar>\n";

    fn table_and_info(identifier: &str, version: &str) -> (String, Vec<u8>) {
        let info = INFO
            .replace("@ID@", identifier)
            .replace("@VERSION@", version);
        let compressed = compress(info.as_bytes());
        let table = TABLE
            .replace("@LENGTH@", &compressed.len().to_string())
            .replace("@SIZE@", &info.len().to_string());
        let mut heap = vec![0; 21];
        heap.extend(compressed);
        (table, heap)
    }

    /// A small product archive that says it is this.
    pub(crate) fn product(identifier: &str, version: &str) -> Vec<u8> {
        let (table, heap) = table_and_info(identifier, version);
        archive(&table, &heap)
    }

    fn read(bytes: &[u8]) -> std::result::Result<Identity, String> {
        identity(&mut Cursor::new(bytes))
    }

    fn is(identifier: &str, version: &str) -> std::result::Result<Identity, String> {
        Ok(Identity {
            identifier: identifier.into(),
            version: version.into(),
        })
    }

    #[test]
    fn reads_the_packages_apples_tools_make() {
        assert_eq!(
            read(UNINSTALLER),
            is("io.github.tattsun.tsubame.uninstall", "0.5.1")
        );
        assert_eq!(
            read(&product("io.github.tattsun.tsubame.pkg", "0.6.0")),
            is("io.github.tattsun.tsubame.pkg", "0.6.0")
        );
    }

    /// Cut anywhere, or with any byte of the parts it reads changed: never
    /// another answer than the package's own.
    #[test]
    fn a_damaged_package_is_never_read_as_another() {
        let whole = read(UNINSTALLER);
        let start = |i: usize| u64::from_be_bytes(UNINSTALLER[i..i + 8].try_into().unwrap());
        let heap = 28 + start(8) as usize;
        for cut in (0..UNINSTALLER.len()).step_by(3) {
            let said = read(&UNINSTALLER[..cut]);
            assert!(said.is_err() || said == whole, "cut at {cut}: {said:?}");
            assert!(said.is_err() || cut > heap, "cut at {cut}");
        }
        for at in 0..heap {
            let mut bytes = UNINSTALLER.to_vec();
            bytes[at] ^= 1 << (at % 8);
            let said = read(&bytes);
            assert!(said.is_err() || said == whole, "byte {at}: {said:?}");
        }
    }

    #[test]
    fn refuses_what_is_not_one_component_in_a_product() {
        let (table, heap) = table_and_info("io.github.tattsun.tsubame.pkg", "0.6.0");
        assert!(read(&archive(&table, &heap)).is_ok());
        let component = table.find("  <file id=\"2\">").unwrap();
        let end = table.find(" </toc>").unwrap();
        let twice = format!("{}{}", &table[..end], &table[component..]);
        let alone = table
            .replace(
                "<type>directory</type><name>tsubame.pkg</name><name>tsubame.pkg</name>\n   <file id=\"3\">",
                "",
            )
            .replacen("</file>\n  </file>", "</file>", 1);
        for (what, table) in [
            ("two components", twice),
            ("a component package alone", alone),
            ("none", table.replace(">PackageInfo<", ">Other<")),
            (
                "a name written in two ways",
                table.replacen(">PackageInfo<", ">Other<", 1),
            ),
            (
                "a name with an entity",
                table.replace(">tsubame.pkg<", ">tsubame&#46;pkg<"),
            ),
            (
                "another encoding",
                table.replace("application/x-gzip", "application/x-bzip2"),
            ),
            ("a negative offset", table.replace(">21<", ">-21<")),
            ("a signed offset", table.replace(">21<", ">+21<")),
            (
                "an offset past everything",
                table.replace(">21<", ">18446744073709551615<"),
            ),
            (
                "two offsets",
                table.replace(
                    "<offset>21</offset>",
                    "<offset>21</offset><offset>21</offset>",
                ),
            ),
            ("no end", table.replace("</xar>", "")),
            ("another end", table.replace("</xar>", "</toc>")),
            (
                "a declaration",
                table.replace("<xar>", "<!DOCTYPE xar><xar>"),
            ),
            ("text after it", format!("{table}more")),
        ] {
            let said = read(&archive(&table, &heap));
            assert!(said.is_err(), "{what}: {said:?}");
        }
        // A size that is not the file's, larger than it may be, or more
        // than there is.
        let size = table
            .find("</size></data><type>file</type><name>PackageInfo")
            .unwrap();
        for more in ["0", "00000000"] {
            let table = format!("{}{more}{}", &table[..size], &table[size..]);
            assert!(read(&archive(&table, &heap)).is_err());
        }
        assert!(read(b"").is_err() && read(b"PK\x03\x04 a zip file, say, of some length").is_err());
        let mut long = archive(&table, &heap);
        long[8..16].copy_from_slice(&(MOST + 1).to_be_bytes());
        assert!(read(&long).unwrap_err().contains("too long"));
    }

    #[test]
    fn reads_only_the_packages_own_identifier_and_version() {
        let good = INFO.replace("@ID@", "a.b").replace("@VERSION@", "1.2.3");
        assert_eq!(
            read_package_info(good.as_bytes()).map_err(str::to_string),
            is("a.b", "1.2.3")
        );
        for (what, text) in [
            ("no version", good.replace(" version=\"1.2.3\"", "")),
            (
                "two versions",
                good.replace(" version=\"1.2.3\"", " version=\"1.2.3\" version=\"1.2.4\""),
            ),
            ("an entity", good.replace("a.b", "a&#46;b")),
            ("an empty identifier", good.replace("a.b", "")),
            ("another element", good.replace("pkg-info", "pkg-ref")),
            ("cut short", good.replace("</pkg-info>", "")),
            ("no quotes", good.replace("\"a.b\"", "a.b")),
            ("too deep", format!("{}{good}", "<a>".repeat(40))),
        ] {
            assert!(read_package_info(text.as_bytes()).is_err(), "{what}");
        }
        assert!(read_package_info(b"\xff").is_err());
    }

    #[test]
    fn decompresses_what_zlib_writes() {
        // Python's zlib.compress: codes of the block's own, the fixed
        // codes, and matches that overlap themselves.
        let text: Vec<u8> = (0..300u32)
            .flat_map(|i| format!("line {} of it\n", i * i % 97).into_bytes())
            .collect();
        for (bytes, plain) in [
            (&include_bytes!("package/lines.zlib")[..], &text[..]),
            (
                b"\x78\x9c\x4b\x4c\x84\x01\x00\x14\xe1\x03\xcb",
                b"aaaaaaaaaa",
            ),
            (b"\x78\x9c\x03\x00\x00\x00\x00\x01", b""),
        ] {
            assert_eq!(decompress(bytes, plain.len()).as_deref(), Ok(plain));
            // Never more than the length given, nor less.
            assert!(decompress(bytes, plain.len() + 1).is_err());
            if !plain.is_empty() {
                assert!(decompress(bytes, plain.len() - 1).is_err());
            }
            for cut in 0..bytes.len() {
                assert!(decompress(&bytes[..cut], plain.len()).is_err(), "{cut}");
            }
        }
        assert_eq!(
            decompress(&compress(&text.repeat(20)), text.len() * 20).as_deref(),
            Ok(&text.repeat(20)[..])
        );
    }
}
