//! Encrypted files (`tsubame_ipc::store::sealed`): with Windows' own
//! cryptography on Windows, with a stand-in elsewhere (`common/sealing.rs`).

#[path = "common/sealing.rs"]
mod sealing;

use std::io::Write as _;
use std::time::{Duration, Instant};

use sealing::{Fault, Faulty, StandIn, crypto};
use tsubame_ipc::store::PrivateDir;
use tsubame_ipc::store::sealed::{
    MAGIC, MAX_OVERHEAD, MAX_WRAPPED_KEY_BYTES, NONCE_BYTES, SealError, TAG_BYTES, is_sealed,
    parse, seal, system, unseal,
};

const TEXT: &str = "#tsubame-history\t1\nおせわ\tお世話になっております himitsu\t1000\t1\n";
const MOST: usize = 1 << 20;

/// Whether `needle` is anywhere in `file`, as UTF-8 or UTF-16.
fn holds(file: &[u8], needle: &str) -> bool {
    let wide: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [needle.as_bytes(), &wide]
        .iter()
        .any(|needle| file.windows(needle.len()).any(|window| window == *needle))
}

#[test]
fn a_file_comes_back_and_shows_nothing_of_its_text() {
    let crypto = crypto();
    let file = seal(&*crypto, TEXT.as_bytes()).unwrap();
    assert!(is_sealed(&file));
    assert_eq!(unseal(&*crypto, &file, MOST).unwrap()[..], *TEXT.as_bytes());
    // Every piece of four bytes of the text, which is more than a character:
    // none of them is in the file. (One in four thousand million is there by
    // chance; there are a few hundred pieces and places.)
    for piece in TEXT.as_bytes().windows(4) {
        assert!(!file.windows(4).any(|window| window == piece));
    }
    for word in ["お世話", "himitsu", "tsubame", "history"] {
        assert!(!holds(&file, word), "{word}");
    }
    // An earlier version reads text only: it cannot take this for any.
    assert!(std::str::from_utf8(&file).is_err());
    assert!(std::str::from_utf8(&MAGIC).is_err());

    // As long as the text and what the form adds.
    let parts = parse(&file).unwrap();
    assert_eq!(parts.sealed.len(), TEXT.len());
    assert!(file.len() <= TEXT.len() + MAX_OVERHEAD);
    // Nothing to encrypt is no special case.
    let empty = seal(&*crypto, b"").unwrap();
    assert!(unseal(&*crypto, &empty, 0).unwrap().is_empty());
}

/// Every file has a key and a nonce of its own, so that no two messages
/// are encrypted with the same pair.
#[test]
fn no_key_and_no_nonce_is_used_twice() {
    let crypto = crypto();
    let mut keys = std::collections::HashSet::new();
    let mut nonces = std::collections::HashSet::new();
    let mut texts = std::collections::HashSet::new();
    for _ in 0..50 {
        let file = seal(&*crypto, TEXT.as_bytes()).unwrap();
        let parts = parse(&file).unwrap();
        assert!(keys.insert(crypto.unwrap(parts.wrapped_key).unwrap().to_vec()));
        assert!(nonces.insert(*parts.nonce));
        assert!(texts.insert(parts.sealed.to_vec()));
    }
}

/// A file cut short anywhere, lengthened, or with any one bit changed is
/// refused, whether the change is in the head, the wrapped key, the text or
/// the tag.
#[test]
fn a_file_cut_short_or_changed_by_one_bit_is_refused() {
    let crypto = crypto();
    let file = seal(&*crypto, TEXT.as_bytes()).unwrap();
    for len in 0..file.len() {
        assert!(
            unseal(&*crypto, &file[..len], MOST).is_err(),
            "cut to {len}"
        );
    }
    let mut longer = file.clone();
    longer.push(0);
    assert!(unseal(&*crypto, &longer, MOST).is_err());

    // On Windows every try with an intact head asks DPAPI for the key, a
    // fraction of a millisecond.
    let mut changed = file.clone();
    for at in 0..file.len() {
        for bit in 0..8 {
            changed[at] ^= 1 << bit;
            assert!(
                unseal(&*crypto, &changed, MOST).is_err(),
                "bit {bit} of byte {at}"
            );
            changed[at] ^= 1 << bit;
        }
    }
    assert!(unseal(&*crypto, &changed, MOST).is_ok(), "all put back");
}

/// The length of the text is held to the caller's limit before the key is
/// unwrapped or anything is decrypted.
#[test]
fn a_text_over_the_limit_is_refused_before_it_is_decrypted() {
    let crypto = crypto();
    let file = seal(&*crypto, &[b'a'; 1000]).unwrap();
    assert!(unseal(&*crypto, &file, 1000).is_ok());
    let no_key = Faulty::new(Some(Fault::Unwrap));
    assert_eq!(
        unseal(&*no_key, &file, 999).unwrap_err(),
        SealError::TooLarge
    );
    assert_eq!(unseal(&*no_key, &file, 1000).unwrap_err(), SealError::Key);
}

#[test]
fn the_head_is_read_strictly() {
    let head = |version: u16, key_len: u16| {
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&version.to_le_bytes());
        file.extend_from_slice(&key_len.to_le_bytes());
        file.extend_from_slice(&[7; NONCE_BYTES]);
        file
    };
    let mut file = head(1, 3);
    file.extend_from_slice(b"keytext");
    file.extend_from_slice(&[9; TAG_BYTES]);
    let parts = parse(&file).unwrap();
    assert_eq!(parts.nonce, &[7; NONCE_BYTES]);
    assert_eq!(parts.wrapped_key, b"key");
    assert_eq!(parts.sealed, b"text");
    assert_eq!(parts.tag, &[9; TAG_BYTES]);
    assert_eq!(parts.covered, &file[..file.len() - 4 - TAG_BYTES]);
    // What it prints has sizes only.
    assert_eq!(
        format!("{parts:?}"),
        "Parts { wrapped_key_bytes: 3, sealed_bytes: 4 }"
    );

    for version in [0, 2, 0x100, u16::MAX] {
        assert_eq!(
            parse(&[head(version, 3), vec![0; 64]].concat()),
            Err(SealError::UnknownVersion)
        );
    }
    // No key, one longer than any is, and one longer than the file.
    for key_len in [0, MAX_WRAPPED_KEY_BYTES as u16 + 1, u16::MAX, 65] {
        assert_eq!(
            parse(&[head(1, key_len), vec![0; 64 + TAG_BYTES]].concat()),
            Err(SealError::Malformed),
            "{key_len}"
        );
    }
    let most = [
        head(1, MAX_WRAPPED_KEY_BYTES as u16),
        vec![0; MAX_WRAPPED_KEY_BYTES + TAG_BYTES],
    ];
    assert_eq!(most.concat().len(), MAX_OVERHEAD);
    assert!(parse(&most.concat()).unwrap().sealed.is_empty());
    for other in [&b""[..], b"\x89", TEXT.as_bytes(), b"\x89PNG\r\n\x1a\n"] {
        assert_eq!(parse(other), Err(SealError::Malformed));
        assert!(!is_sealed(other));
    }
}

/// If the system gives no random numbers, does not wrap the key or does not
/// encrypt, there is no file: nothing weaker takes its place.
#[test]
fn a_failure_of_the_system_makes_no_file() {
    for (fault, expected) in [
        (Fault::Random, SealError::Random),
        (Fault::Wrap, SealError::Key),
        (Fault::Encrypt, SealError::Encrypt),
    ] {
        let faulty = Faulty::new(Some(fault));
        assert_eq!(seal(&*faulty, b"text").unwrap_err(), expected);
        faulty.set(None);
        assert!(seal(&*faulty, b"text").is_ok());
    }
}

#[test]
fn another_users_file_is_refused() {
    let file = seal(&StandIn { user: 1 }, TEXT.as_bytes()).unwrap();
    assert!(unseal(&StandIn { user: 1 }, &file, MOST).is_ok());
    assert_eq!(
        unseal(&StandIn { user: 2 }, &file, MOST).unwrap_err(),
        SealError::Key
    );
    // One whose key this system's user cannot unwrap (on Windows: a key that
    // DPAPI did not make).
    let foreign = seal(&StandIn { user: 1 }, TEXT.as_bytes()).unwrap();
    assert_eq!(
        unseal(&*crypto(), &foreign, MOST).unwrap_err(),
        SealError::Key
    );
}

/// Which systems have it, and that the wrapped key is far from the limit.
#[test]
fn windows_encrypts_and_the_others_do_not() {
    assert_eq!(system().is_some(), cfg!(windows));
    if let Some(system) = system() {
        let file = seal(&*system, b"").unwrap();
        let wrapped = parse(&file).unwrap().wrapped_key.len();
        assert!((100..1024).contains(&wrapped), "{wrapped} bytes");
    }
}

/// The store tells plain files from sealed ones, and deletes the plain
/// temporary copies of one file and nothing else.
#[test]
fn plain_leftovers_are_told_from_sealed_ones() {
    let root = std::env::temp_dir().join(format!("tsubame-sealed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = PrivateDir::open(&root).unwrap();
    let sealed = seal(&*crypto(), TEXT.as_bytes()).unwrap();

    for (bytes, plain) in [
        (TEXT.as_bytes(), true),
        (b"short", true),
        (b"", false),
        (&sealed[..], false),
        (&sealed[..20], false),
    ] {
        dir.write("file.tsv", bytes).unwrap();
        assert_eq!(dir.is_plain("file.tsv").unwrap(), plain);
    }
    assert!(!dir.is_plain("none.tsv").unwrap());
    assert!(dir.is_plain("../x").is_err());

    let plant = |name: &str, bytes: &[u8]| std::fs::write(root.join(name), bytes).unwrap();
    plant(".file.tsv.17.tmp", TEXT.as_bytes());
    plant(".file.tsv.18.tmp", &TEXT.as_bytes()[..8]);
    // Another host's, under way: sealed, or too short to tell.
    plant(".file.tsv.19.tmp", &sealed);
    plant(".file.tsv.20.tmp", b"");
    // Not this file's.
    plant(".other.tsv.21.tmp", TEXT.as_bytes());
    plant(".file.tsv.damaged.22.tmp", TEXT.as_bytes());
    plant("file.tsv.23.tmp", TEXT.as_bytes());
    dir.remove_plain_leftovers("file.tsv").unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            ".file.tsv.19.tmp",
            ".file.tsv.20.tmp",
            ".file.tsv.damaged.22.tmp",
            ".other.tsv.21.tmp",
            "file.tsv",
            "file.tsv.23.tmp",
        ]
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// What sealing costs, for the log of the test run (written past the test
/// harness, which would keep it): the history of a long-time user, and one
/// as large as it gets.
#[test]
fn what_it_costs() {
    fn median(mut run: impl FnMut()) -> Duration {
        let mut times: Vec<Duration> = (0..21)
            .map(|_| {
                let started = Instant::now();
                run();
                started.elapsed()
            })
            .collect();
        times.sort();
        times[times.len() / 2]
    }
    let Some(crypto) = system() else {
        return;
    };
    let mut said = String::new();
    for bytes in [0, 700_000, 4_000_000] {
        let text = vec![b'a'; bytes];
        let file = seal(&*crypto, &text).unwrap();
        let sealing = median(|| drop(std::hint::black_box(seal(&*crypto, &text).unwrap())));
        let opening = median(|| drop(unseal(&*crypto, &file, MOST * 8).unwrap()));
        said += &format!("sealing {bytes} bytes: {sealing:?}; opening: {opening:?}\n");
    }
    std::io::stdout().write_all(said.as_bytes()).unwrap();
}
