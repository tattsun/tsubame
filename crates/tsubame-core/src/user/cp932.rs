//! Shift_JIS as Windows reads and writes it: code page 932.
//!
//! Microsoft IME exports a user dictionary in this encoding unless its
//! "Unicode" box is ticked. Only decoding is needed, and only strictly: a
//! byte sequence that is not code page 932 makes the whole decode fail, so
//! that a file in another encoding is recognised as such instead of being
//! read as nonsense.
//!
//! The two-byte characters come from a table (`cp932.bin`, 22,560 bytes)
//! written by `scripts/gen-cp932-table.py`; its comments say how the table
//! is laid out and where it comes from. A test that runs on Windows
//! compares every two-byte sequence with what Windows makes of it.

/// The two-byte characters: for each lead byte in [`lead_index`] order and
/// each trail byte in [`trail_index`] order, a UTF-16 code unit
/// (little-endian), 0 where the pair is not a character.
static TABLE: &[u8; 60 * 188 * 2] = include_bytes!("cp932.bin");

/// Index of a lead byte of a two-byte character in the table.
fn lead_index(byte: u8) -> Option<usize> {
    match byte {
        0x81..=0x9f => Some(usize::from(byte - 0x81)),
        0xe0..=0xfc => Some(usize::from(byte - 0xe0) + 31),
        _ => None,
    }
}

/// Index of a trail byte in the table.
fn trail_index(byte: u8) -> Option<usize> {
    match byte {
        0x40..=0x7e => Some(usize::from(byte - 0x40)),
        0x80..=0xfc => Some(usize::from(byte - 0x80) + 63),
        _ => None,
    }
}

/// The character a two-byte sequence stands for, if any.
fn pair(lead: u8, trail: u8) -> Option<char> {
    let index = lead_index(lead)? * 188 + trail_index(trail)?;
    let unit = u16::from_le_bytes([TABLE[2 * index], TABLE[2 * index + 1]]);
    if unit == 0 {
        return None;
    }
    char::from_u32(u32::from(unit))
}

/// Decodes text in code page 932. `None` if any byte sequence is not a
/// character of it.
///
/// Single bytes: ASCII (0x5C is the backslash, whatever a Japanese font
/// draws for it), and half-width katakana at 0xA1–0xDF. Windows also maps
/// 0x80, 0xA0 and 0xFD–0xFF to code points of its own; no text a person
/// writes contains them, so they are refused here, which makes a file in
/// another encoding fail sooner.
pub fn decode(bytes: &[u8]) -> Option<String> {
    let mut out = String::with_capacity(bytes.len() + bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        match byte {
            0x00..=0x7f => {
                out.push(char::from(byte));
                i += 1;
            }
            0xa1..=0xdf => {
                // U+FF61 HALFWIDTH IDEOGRAPHIC FULL STOP onwards, in order.
                out.push(char::from_u32(0xff61 + u32::from(byte - 0xa1))?);
                i += 1;
            }
            _ => {
                let trail = *bytes.get(i + 1)?;
                out.push(pair(byte, trail)?);
                i += 2;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_what_a_japanese_windows_writes() {
        // つばめ, 燕, 名詞 and a tab, as code page 932 bytes.
        let bytes = [
            0x82, 0xc2, 0x82, 0xce, 0x82, 0xdf, b'\t', 0x89, 0x8d, b'\t', 0x96, 0xbc, 0x8e, 0x8c,
        ];
        assert_eq!(decode(&bytes).as_deref(), Some("つばめ\t燕\t名詞"));
        // Half-width katakana, single bytes.
        assert_eq!(decode(&[0xb6, 0xde, 0xd9]).as_deref(), Some("ｶﾞﾙ"));
        // Microsoft's choices where Shift_JIS standards differ.
        assert_eq!(decode(&[0x81, 0x5f]).as_deref(), Some("＼"));
        assert_eq!(decode(&[0x81, 0x60]).as_deref(), Some("～"));
        assert_eq!(decode(&[0x81, 0x7c]).as_deref(), Some("－"));
        assert_eq!(decode(b"\\").as_deref(), Some("\\"));
        // NEC special characters, the NEC-selected and the IBM extensions.
        assert_eq!(decode(&[0x87, 0x40]).as_deref(), Some("①"));
        assert_eq!(decode(&[0xed, 0x40]).as_deref(), Some("纊"));
        assert_eq!(decode(&[0xfa, 0x40]).as_deref(), Some("ⅰ"));
        assert_eq!(decode(&[0xee, 0xef]).as_deref(), Some("ⅰ"));
        assert_eq!(decode(&[0x88, 0x9f]).as_deref(), Some("亜"));
        assert_eq!(decode(&[0xea, 0xa4]).as_deref(), Some("熙"));
        // The user-defined area goes to the Private Use Area, as on Windows.
        assert_eq!(decode(&[0xf0, 0x40]).as_deref(), Some("\u{e000}"));
        assert_eq!(decode(&[0xf9, 0xfc]).as_deref(), Some("\u{e757}"));
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            &[0x82][..],         // a lead byte at the end
            &[0x82, 0x20],       // a trail byte out of range
            &[0x82, 0x7f],       // 0x7F is never a trail byte
            &[0x85, 0x40],       // an unassigned row
            &[0x80],             // single bytes Windows maps to its own code points
            &[0xa0],             //
            &[0xfd],             //
            &[0xe3, 0x81, 0x82], // あ in UTF-8: 0xE3 0x81 is 縺, 0x82 alone is not
        ] {
            assert_eq!(decode(bad), None, "{bad:x?}");
        }
        assert_eq!(decode(&[]).as_deref(), Some(""));
    }

    #[test]
    fn the_table_has_the_characters_it_should() {
        let defined = (0..TABLE.len() / 2)
            .filter(|i| TABLE[2 * i] != 0 || TABLE[2 * i + 1] != 0)
            .count();
        assert_eq!(defined, 9604);
    }

    /// Every two-byte sequence decodes as Windows decodes it.
    #[cfg(windows)]
    #[test]
    // A test only: it calls Windows' own decoder to compare with.
    #[allow(unsafe_code)]
    fn agrees_with_windows_on_every_sequence() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MultiByteToWideChar(
                code_page: u32,
                flags: u32,
                text: *const u8,
                bytes: i32,
                wide: *mut u16,
                units: i32,
            ) -> i32;
        }
        const MB_ERR_INVALID_CHARS: u32 = 0x8;
        let windows = |bytes: &[u8]| -> Option<String> {
            let mut wide = [0u16; 8];
            // SAFETY: the pointers and lengths describe the two live
            // buffers above; the function writes at most `wide.len()`
            // units.
            let units = unsafe {
                MultiByteToWideChar(
                    932,
                    MB_ERR_INVALID_CHARS,
                    bytes.as_ptr(),
                    bytes.len() as i32,
                    wide.as_mut_ptr(),
                    wide.len() as i32,
                )
            };
            if units <= 0 {
                return None;
            }
            String::from_utf16(&wide[..units as usize]).ok()
        };
        let mut compared = 0;
        for lead in (0x81..=0x9fu8).chain(0xe0..=0xfc) {
            for trail in 0..=0xffu8 {
                let bytes = [lead, trail];
                // Windows decodes an invalid trail byte that is itself a
                // character (ASCII, half-width katakana) as two characters
                // in some versions; compare only where it gives one.
                let theirs = windows(&bytes).filter(|s| s.chars().count() == 1);
                assert_eq!(decode(&bytes), theirs, "{lead:02x} {trail:02x}");
                compared += 1;
            }
        }
        for byte in (0x00..=0x7fu8).chain(0xa1..=0xdf) {
            assert_eq!(decode(&[byte]), windows(&[byte]), "{byte:02x}");
        }
        assert_eq!(compared, 60 * 256);
    }
}
