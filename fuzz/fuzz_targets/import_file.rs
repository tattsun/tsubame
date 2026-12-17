//! A dictionary file someone brings from another input method (macOS's
//! property list too): what the import in the command-line tool and the
//! settings programs make of arbitrary bytes.
//!
//! Properties: reading never panics and never keeps more than a user
//! dictionary can hold (the fuzzer's memory limit catches runaway
//! allocation); whatever is read is a valid entry, and the entries written
//! out in tsubame's format read back to the same entries.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_core::user::dictionary::{MAX_ENTRIES, format_entries};
use tsubame_core::user::import::{MAX_REPORTED_LINES, read};
use tsubame_core::UserEntry;

fuzz_target!(|bytes: &[u8]| {
    let Ok(file) = read(bytes) else {
        return;
    };
    assert!(file.entries.len() <= MAX_ENTRIES);
    assert!(file.invalid_line_numbers.len() <= MAX_REPORTED_LINES);
    for entry in &file.entries {
        let again =
            UserEntry::with_comment(&entry.reading, &entry.word, &entry.pos, &entry.comment)
                .expect("every entry read is valid");
        assert!(again == *entry, "entries are read normalised");
    }
    let written = format_entries(file.entries.iter());
    let back = read(written.as_bytes()).expect("what tsubame writes, it reads");
    assert!(back.entries == file.entries);
    let _ = format!("{file:?}");
});
