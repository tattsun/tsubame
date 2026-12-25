//! Reading the file macOS writes when a person exports the Japanese user
//! dictionary: `ユーザ辞書.plist` (`Text Substitutions.plist` when macOS
//! is in English).
//!
//! On macOS the Japanese input method's user dictionary is the list of
//! text replacements (the input menu's ユーザ辞書を編集, "Edit Text
//! Substitutions" in English): the reading is typed in hiragana as what
//! to replace, the word as what to replace it with. Exporting a selection
//! (Control-click, 書き出す) writes that file. This is from Apple's guide to
//! the Japanese input method
//! (<https://support.apple.com/guide/japanese-input-method/jpim10228/6.3/mac/26>).
//!
//! The file is an XML property list: an array with one dictionary per
//! entry, whose `shortcut` string is the reading and whose `phrase` string
//! is the word. That shape is from published excerpts of exported files
//! (<https://forum.keyboardmaestro.com/t/is-there-an-automated-way-to-import-apple-keyboard-text-replacement-shortcuts-into-km/19648>),
//! not from a specification by Apple, and has not been confirmed with a
//! complete exported file: the tests use files written to match this
//! description.
//!
//! Only the XML form is read. A binary property list is recognised and
//! refused. The reader knows only the few elements a property list has. It
//! is not a general XML parser: it keeps no tree, never recurses, and
//! refuses what it does not expect.

use super::dictionary::{EntryError, MAX_ENTRIES, UserEntry};
use super::import::{ImportFile, MAX_REPORTED_LINES};

/// The part of speech entries get: a text replacement has none.
pub(crate) const POS: &str = "名詞";

/// Whether the bytes are a binary property list.
pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(b"bplist")
}

/// Whether decoded text is an XML property list (by its start).
pub(crate) fn is_xml(text: &str) -> bool {
    let start = text.trim_start_matches('\u{feff}').trim_start();
    start.starts_with("<?xml")
        || start.starts_with("<!DOCTYPE plist")
        || start.starts_with("<plist")
}

/// The property list was not an export of text replacements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NotReplacements;

/// Reads an export of text replacements. The entries are numbered from 1
/// in the order of the file; an item that is not an entry is counted in
/// [`ImportFile::invalid_lines`] under its number.
pub(crate) fn parse(text: &str) -> Result<ImportFile, NotReplacements> {
    let mut file = ImportFile::default();
    let mut tokens = Tokens { rest: text };
    expect_open(&mut tokens, "plist")?;
    match tokens.next_content()? {
        Some(Token::Open("array")) => read_items(&mut tokens, &mut file)?,
        Some(Token::Empty("array")) => {}
        _ => return Err(NotReplacements),
    }
    match tokens.next_content()? {
        Some(Token::Close("plist")) => {}
        _ => return Err(NotReplacements),
    }
    match tokens.next_content()? {
        None => Ok(file),
        Some(_) => Err(NotReplacements),
    }
}

/// One item of the array: a reading and a word, if it had both.
#[derive(Default)]
struct Item {
    shortcut: Option<String>,
    phrase: Option<String>,
}

/// The items of the array, up to and including its end tag.
fn read_items(tokens: &mut Tokens<'_>, file: &mut ImportFile) -> Result<(), NotReplacements> {
    let mut number = 0;
    loop {
        let item = match tokens.next_content()? {
            Some(Token::Close("array")) => return Ok(()),
            Some(Token::Open("dict")) => read_dict(tokens)?,
            // An item of another kind (a string, a number, an empty
            // dictionary): not an entry.
            Some(Token::Open(name)) => {
                skip_element(tokens, name)?;
                Item::default()
            }
            Some(Token::Empty(_)) => Item::default(),
            _ => return Err(NotReplacements),
        };
        number += 1;
        add(file, number, item);
    }
}

fn add(file: &mut ImportFile, number: usize, item: Item) {
    let entry = match (&item.shortcut, &item.phrase) {
        // A reading of ASCII only (`omw` for `On my way!`) is for typing
        // in English: one typed in Japanese is kana.
        (Some(shortcut), Some(_)) if shortcut.trim().is_ascii() && !shortcut.trim().is_empty() => {
            file.latin_readings += 1;
            return;
        }
        (Some(shortcut), Some(phrase)) => UserEntry::new(shortcut, phrase, POS),
        _ => Err(EntryError::Empty),
    };
    match entry {
        Ok(_) if file.entries.len() >= MAX_ENTRIES => file.beyond_limit += 1,
        Ok(entry) => file.entries.push(entry),
        Err(_) => {
            file.invalid_lines += 1;
            if file.invalid_line_numbers.len() < MAX_REPORTED_LINES {
                file.invalid_line_numbers.push(number);
            }
        }
    }
}

/// A dictionary's keys and values, up to and including its end tag. Keys
/// other than `shortcut` and `phrase`, and values that are not strings,
/// are passed over.
fn read_dict(tokens: &mut Tokens<'_>) -> Result<Item, NotReplacements> {
    let mut item = Item::default();
    loop {
        let key = match tokens.next_content()? {
            Some(Token::Close("dict")) => return Ok(item),
            Some(Token::Open("key")) => read_text(tokens, "key")?,
            Some(Token::Empty("key")) => String::new(),
            _ => return Err(NotReplacements),
        };
        let value = match tokens.next_content()? {
            Some(Token::Open("string")) => Some(read_text(tokens, "string")?),
            Some(Token::Empty("string")) => Some(String::new()),
            Some(Token::Open(name)) => {
                skip_element(tokens, name)?;
                None
            }
            Some(Token::Empty(_)) => None,
            _ => return Err(NotReplacements),
        };
        match key.as_str() {
            "shortcut" => item.shortcut = value,
            "phrase" => item.phrase = value,
            _ => {}
        }
    }
}

/// The text of an element, up to and including its end tag.
fn read_text(tokens: &mut Tokens<'_>, name: &str) -> Result<String, NotReplacements> {
    let mut text = String::new();
    loop {
        match tokens.next()? {
            Some(Token::Text(raw)) => unescape(raw, &mut text)?,
            Some(Token::CData(raw)) => text.push_str(raw),
            Some(Token::Close(end)) if end == name => return Ok(text),
            _ => return Err(NotReplacements),
        }
    }
}

/// Passes over an element whose start tag was read, with whatever it
/// holds, by counting tags.
fn skip_element(tokens: &mut Tokens<'_>, name: &str) -> Result<(), NotReplacements> {
    let mut open = vec![name];
    while let Some(&inner) = open.last() {
        match tokens.next()? {
            Some(Token::Open(name)) => open.push(name),
            Some(Token::Close(name)) if name == inner => {
                open.pop();
            }
            Some(Token::Close(_)) | None => return Err(NotReplacements),
            Some(_) => {}
        }
    }
    Ok(())
}

fn expect_open(tokens: &mut Tokens<'_>, name: &str) -> Result<(), NotReplacements> {
    match tokens.next_content()? {
        Some(Token::Open(open)) if open == name => Ok(()),
        _ => Err(NotReplacements),
    }
}

/// Adds text with XML's character references decoded to `out`.
fn unescape(raw: &str, out: &mut String) -> Result<(), NotReplacements> {
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let end = after.find(';').ok_or(NotReplacements)?;
        let name = &after[..end];
        let c = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = if let Some(hex) = name.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(decimal) = name.strip_prefix('#') {
                    decimal.parse().ok()
                } else {
                    None
                };
                number.and_then(char::from_u32).ok_or(NotReplacements)?
            }
        };
        out.push(c);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    /// `<name …>`
    Open(&'a str),
    /// `</name>`
    Close(&'a str),
    /// `<name/>`
    Empty(&'a str),
    /// Text, with its references still in it.
    Text(&'a str),
    /// The inside of `<![CDATA[…]]>`.
    CData(&'a str),
}

/// The tags and texts of a document, one at a time. Declarations, the
/// document type and comments are passed over.
struct Tokens<'a> {
    rest: &'a str,
}

impl<'a> Tokens<'a> {
    fn next(&mut self) -> Result<Option<Token<'a>>, NotReplacements> {
        loop {
            let rest = self.rest;
            if rest.is_empty() {
                return Ok(None);
            }
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.rest = &rest[end..];
                return Ok(Some(Token::Text(&rest[..end])));
            }
            if let Some(after) = rest.strip_prefix("<?") {
                self.rest = skip_past(after, "?>")?;
            } else if let Some(after) = rest.strip_prefix("<!--") {
                self.rest = skip_past(after, "-->")?;
            } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
                let end = after.find("]]>").ok_or(NotReplacements)?;
                self.rest = &after[end + 3..];
                return Ok(Some(Token::CData(&after[..end])));
            } else if let Some(after) = rest.strip_prefix("<!") {
                // The document type. One with declarations of its own
                // (`[…]`) could define entities: not a property list.
                let end = after.find('>').ok_or(NotReplacements)?;
                if after[..end].contains('[') {
                    return Err(NotReplacements);
                }
                self.rest = &after[end + 1..];
            } else {
                let after = &rest[1..];
                let end = after.find('>').ok_or(NotReplacements)?;
                let tag = &after[..end];
                self.rest = &after[end + 1..];
                return Ok(Some(if let Some(name) = tag.strip_prefix('/') {
                    Token::Close(name.trim())
                } else if let Some(inside) = tag.strip_suffix('/') {
                    Token::Empty(name_of(inside)?)
                } else {
                    Token::Open(name_of(tag)?)
                }));
            }
        }
    }

    /// The next token that is not white space between elements.
    fn next_content(&mut self) -> Result<Option<Token<'a>>, NotReplacements> {
        loop {
            match self.next()? {
                Some(Token::Text(text)) if text.trim().is_empty() => {}
                other => return Ok(other),
            }
        }
    }
}

fn skip_past<'a>(text: &'a str, end: &str) -> Result<&'a str, NotReplacements> {
    let at = text.find(end).ok_or(NotReplacements)?;
    Ok(&text[at + end.len()..])
}

/// The name of a tag (`plist` of `plist version="1.0"`).
fn name_of(tag: &str) -> Result<&str, NotReplacements> {
    let name = tag.split_whitespace().next().ok_or(NotReplacements)?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An export as the module documentation describes it. The words are
    /// made up for the test.
    const EXPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
	<dict>
		<key>phrase</key>
		<string>燕</string>
		<key>shortcut</key>
		<string>つばめ</string>
	</dict>
	<dict>
		<key>phrase</key>
		<string>On my way!</string>
		<key>shortcut</key>
		<string>omw</string>
	</dict>
	<dict>
		<key>shortcut</key>
		<string>ヤマダ</string>
		<key>phrase</key>
		<string>山田 &amp; 田中 &lt;&#x8c37;&gt;</string>
	</dict>
	<dict>
		<key>phrase</key>
		<string>読みのない語</string>
	</dict>
</array>
</plist>
"#;

    #[test]
    fn an_export_gives_the_entries_in_order() {
        assert!(is_xml(EXPORT));
        let file = parse(EXPORT).unwrap();
        let entries: Vec<(&str, &str, &str)> = file
            .entries
            .iter()
            .map(|e| (e.reading.as_str(), e.word.as_str(), e.pos.as_str()))
            .collect();
        assert_eq!(
            entries,
            [
                ("つばめ", "燕", "名詞"),
                ("やまだ", "山田 & 田中 <谷>", "名詞")
            ]
        );
        assert_eq!(file.latin_readings, 1);
        assert_eq!(file.invalid_lines, 1);
        assert_eq!(file.invalid_line_numbers, [4]);
    }

    #[test]
    fn other_values_and_other_keys_are_passed_over() {
        let text = "<plist version=\"1.0\"><array>\
            <dict><key>shortcut</key><string>あ</string>\
            <key>date</key><date>2026-12-16T00:00:00Z</date>\
            <key>on</key><true/>\
            <key>nested</key><dict><key>x</key><array><string>y</string></array></dict>\
            <key>phrase</key><string><![CDATA[亜&]]></string></dict>\
            <string>not a dictionary</string>\
            <dict/>\
            <dict><key>shortcut</key><string/><key>phrase</key><string>空</string></dict>\
            </array></plist>";
        let file = parse(text).unwrap();
        assert_eq!(file.entries.len(), 1);
        assert_eq!(file.entries[0].word, "亜&");
        assert_eq!(file.invalid_line_numbers, [2, 3, 4]);
        // An empty list.
        let empty = parse("<plist><array/></plist>").unwrap();
        assert!(empty.entries.is_empty());
    }

    #[test]
    fn what_is_not_a_list_of_replacements_is_refused() {
        for text in [
            "<plist><dict><key>a</key><string>b</string></dict></plist>",
            "<plist><array><dict><key>shortcut</key></dict></array></plist>",
            "<plist><array><dict><string>x</string></dict></array></plist>",
            "<plist><array><dict><key>phrase</key><string>a</dict></array></plist>",
            "<plist><array><dict><key>phrase</key><string>&unknown;</string></dict></array></plist>",
            "<plist><array><dict><key>phrase</key><string>&#xd800;</string></dict></array></plist>",
            "<plist><array></plist>",
            "<plist><array></array></plist><plist/>",
            "<plist><array></array></plist>trailing",
            "<plist><array><string>open",
            "<!DOCTYPE plist [<!ENTITY a \"b\">]><plist><array/></plist>",
            "<?xml version=\"1.0\"",
            "<plist><array><!-- never closed",
            "<plist><array><dict><key>a</key><array><string>b</string></dict></array></plist>",
            "",
        ] {
            assert_eq!(parse(text).err(), Some(NotReplacements), "{text}");
        }
    }

    #[test]
    fn a_binary_list_is_recognised() {
        assert!(is_binary(b"bplist00\xd1\x01\x02"));
        assert!(!is_binary(b"<?xml"));
        assert!(!is_xml("つばめ\t燕\t名詞\n"));
        assert!(is_xml("\u{feff}  <?xml version=\"1.0\"?><plist/>"));
    }

    #[test]
    fn a_huge_export_is_bounded() {
        let mut text = String::from("<plist><array>");
        for i in 0..MAX_ENTRIES + 3 {
            text.push_str(&format!(
                "<dict><key>shortcut</key><string>よみ{i}</string>\
                 <key>phrase</key><string>語{i}</string></dict>"
            ));
        }
        for _ in 0..MAX_REPORTED_LINES + 2 {
            text.push_str("<dict/>");
        }
        text.push_str("</array></plist>");
        let file = parse(&text).unwrap();
        assert_eq!(file.entries.len(), MAX_ENTRIES);
        assert_eq!(file.beyond_limit, 3);
        assert_eq!(file.invalid_lines, MAX_REPORTED_LINES + 2);
        assert_eq!(file.invalid_line_numbers.len(), MAX_REPORTED_LINES);
    }

    #[test]
    fn deep_nesting_does_not_recurse() {
        let depth = 200_000;
        let mut text = String::from("<plist><array><dict><key>k</key>");
        text.push_str(&"<array>".repeat(depth));
        text.push_str(&"</array>".repeat(depth));
        text.push_str("</dict></array></plist>");
        let file = parse(&text).unwrap();
        assert_eq!(file.invalid_lines, 1);
    }
}
