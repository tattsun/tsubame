//! The addresses the updater follows: the `Location` of a redirect from
//! GitHub (`tsubame_update::url`), the only thing from the network it acts
//! on before the manifest's signature has been checked.
//!
//! Properties: reading never panics; an address it follows is `https` on
//! one of GitHub's two hosts, has a path from the root, is at most
//! `url::LONGEST` bytes written out, and reads back as itself.
#![no_main]

use libfuzzer_sys::fuzz_target;
use tsubame_update::url::{HOSTS, LONGEST, parse};

fuzz_target!(|bytes: &[u8]| {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    let base = parse(tsubame_update::MANIFEST_URL, None).expect("the manifest's address is followed");
    for followed in [parse(text, None), parse(text, Some(&base))].into_iter().flatten() {
        assert!(HOSTS.contains(&followed.host.as_str()));
        assert!(followed.path.starts_with('/'));
        let again = followed.text();
        assert!(!again.contains('#'), "a fragment is not sent");
        assert!(again.len() <= LONGEST, "an address followed is not too long");
        assert!(parse(&again, None).as_ref() == Ok(&followed), "an address reads back");
    }
});
