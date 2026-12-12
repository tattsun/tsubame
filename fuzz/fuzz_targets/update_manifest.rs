//! The update manifest (`tsubame_update::manifest`) and the strict JSON
//! reader under it (`tsubame_update::json`). The updater reads a manifest
//! only after its signature checks, but the reader should not depend on
//! that.
//!
//! Properties: reading never panics (the depth limit keeps deep nesting
//! from overflowing the stack); a manifest that reads is written back by
//! `render` to text that reads as the same manifest, and that text is
//! JSON.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_update::{json, manifest};

fuzz_target!(|bytes: &[u8]| {
    let value = json::parse(bytes);
    let read = manifest::parse(bytes);
    if read.is_ok() {
        assert!(value.is_ok(), "a manifest is JSON");
    }
    if let Ok(read) = read {
        let text = manifest::render(&read);
        assert!(json::parse(text.as_bytes()).is_ok());
        assert!(manifest::parse(text.as_bytes()).as_ref() == Ok(&read), "a manifest reads back");
    }
});
