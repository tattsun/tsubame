//! The input history encrypted on disk, through the host: what is in the
//! data folder, the move from the plain text of versions up to 0.5.2, a
//! history that this user cannot open, and what goes on while it cannot be
//! encrypted. On Windows with the cryptography that ships (DPAPI and CNG),
//! elsewhere with a stand-in, so that the host's side of it is tested on
//! every system.
//!
//! The steps of the move, each cut short, are tested in
//! `src/history_file.rs`, and a host that is killed during it in
//! `process.rs`.

mod common;
#[path = "../../tsubame-ipc/tests/common/sealing.rs"]
mod sealing;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Fixture, wait_for};
use sealing::{Fault, Faulty, StandIn, crypto, plain_history, text_of};
use tsubame_host::Host;
use tsubame_host::event::Event;
use tsubame_host::userdata::{
    DAMAGED_HIDDEN_FILE, DAMAGED_HISTORY_FILE, HIDDEN_FILE, HISTORY_FILE, HISTORY_UNSAVED_FILE,
    LEARNING_FILE,
};
use tsubame_ipc::client::Client;
use tsubame_ipc::proto::Want;
use tsubame_ipc::settings::SUGGEST_HIDDEN;
use tsubame_ipc::store::sealed::{self, Crypto};

const WAIT: Duration = Duration::from_secs(20);
const INTERVAL: Duration = Duration::from_millis(20);

const READING: &str = "ねこがさかなをたべる";
const TYPED: &str = "猫が魚を食べる";

fn user_dir(fixture: &Fixture) -> PathBuf {
    fixture.dir.join("user")
}

/// A host whose history is encrypted with `sealing`; `None` keeps it as
/// version 0.5.2 did.
fn host(fixture: &Fixture, sealing: Option<Arc<dyn Crypto>>) -> Host {
    host_saving_every(fixture, sealing, INTERVAL)
}

fn host_saving_every(
    fixture: &Fixture,
    sealing: Option<Arc<dyn Crypto>>,
    interval: Duration,
) -> Host {
    let mut options = fixture.options();
    options.user_data.dir = Some(user_dir(fixture));
    options.user_data.save_interval = interval;
    options.user_data.sealing = sealing;
    fixture.host_with(options)
}

fn type_text(client: &Client, reading: &str, text: &str) {
    client.set_reading(reading, Want::BEST).unwrap();
    client.commit(text).unwrap();
}

fn count(client: &Client) -> u32 {
    client.suggestion_status().unwrap().history
}

/// The history's files, whole or in the making, by name.
fn files(fixture: &Fixture) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(user_dir(fixture))
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            // One in the making may be gone by now.
            let bytes = std::fs::read(entry.path()).ok()?;
            name.contains("input-history").then_some((name, bytes))
        })
        .collect()
}

/// Checks that nothing of the history is on disk, in any form, whole or in
/// the making: of its files there is at most the one that says that it is
/// not saved. That one is empty. The host writes it again after each
/// failure, so the temporary file that takes its place may be next to it.
fn nothing_but_the_sign(fixture: &Fixture) {
    let in_the_making = format!(".{HISTORY_UNSAVED_FILE}.{}.tmp", std::process::id());
    for (name, bytes) in files(fixture) {
        assert!(
            name == HISTORY_UNSAVED_FILE || name == in_the_making,
            "{name} is there"
        );
        assert!(bytes.is_empty(), "{name} holds {} bytes", bytes.len());
    }
}

fn holds(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|window| window == needle)
}

/// The history's files in which something typed, or the form of the plain
/// file, can be read, as UTF-8 or as UTF-16.
fn readable(fixture: &Fixture) -> Vec<String> {
    let words = [
        "ねこ",
        "ねこが",
        "さかな",
        "猫が魚",
        "魚を",
        "食べる",
        "#tsubame",
        "#end\t",
    ];
    let utf8 = words.iter().map(|word| word.as_bytes().to_vec());
    let utf16 = words
        .iter()
        .map(|word| word.encode_utf16().flat_map(u16::to_le_bytes).collect());
    // Not two bytes, or four: those are in an encrypted file by chance, now
    // and then, and this is looked at hundreds of times.
    let needles: Vec<Vec<u8>> = utf8
        .chain(utf16)
        .filter(|n: &Vec<u8>| n.len() > 4)
        .collect();
    files(fixture)
        .into_iter()
        .filter(|(_, bytes)| needles.iter().any(|needle| holds(bytes, needle)))
        .map(|(name, _)| name)
        .collect()
}

/// The text of the history on disk.
fn saved(fixture: &Fixture) -> Option<String> {
    let bytes = files(fixture).remove(HISTORY_FILE)?;
    Some(String::from_utf8(text_of(&bytes).unwrap()).unwrap())
}

#[test]
fn nothing_typed_can_be_read_on_disk_and_it_is_back_at_the_next_start() {
    let fixture = Fixture::new();
    let first = host(&fixture, Some(crypto()));
    let client = fixture.client();
    type_text(&client, READING, TYPED);
    // Looked at all the while it is written, again and again: for half a
    // second at least, and on a busy machine until it has been written,
    // and written over twice. (Each time it is encrypted anew, so that no
    // two files are the same.)
    let started = Instant::now();
    let mut last = None;
    let mut written = 0;
    while written < 3 || started.elapsed() < Duration::from_millis(500) {
        assert!(started.elapsed() < WAIT, "written {written} times");
        type_text(&client, "ねこ", "猫");
        assert_eq!(readable(&fixture), [""; 0]);
        let now = files(&fixture).remove(HISTORY_FILE);
        if now.is_some() && now != last {
            written += 1;
            last = now;
        }
    }
    let typed = count(&client);
    assert!(typed > 0);
    drop(client);
    first.shutdown();

    assert_eq!(readable(&fixture), [""; 0]);
    let kept = files(&fixture);
    assert_eq!(kept.keys().collect::<Vec<_>>(), [HISTORY_FILE]);
    assert!(sealed::is_sealed(&kept[HISTORY_FILE]));
    assert!(saved(&fixture).unwrap().contains(TYPED));

    let second = host(&fixture, Some(crypto()));
    let client = fixture.client();
    assert_eq!(count(&client), typed);
    drop(client);
    second.shutdown();
}

/// The words taken off the suggestions are kept as the history is:
/// encrypted, back at the next start, and set aside if this user cannot open
/// them.
#[test]
fn the_words_taken_off_the_suggestions_are_encrypted_too() {
    let fixture = Fixture::new();
    let path = user_dir(&fixture).join(HIDDEN_FILE);
    let list = |client: &Client| client.setting(SUGGEST_HIDDEN).unwrap().value;
    let first = host(&fixture, Some(crypto()));
    let client = fixture.client();
    assert_eq!(client.forget_suggestion("さかな", "魚").unwrap(), 1);
    drop(client);
    first.shutdown();
    let whole = std::fs::read(&path).unwrap();
    assert!(sealed::is_sealed(&whole));
    assert!(!holds(&whole, "さかな".as_bytes()) && !holds(&whole, b"#tsubame"));
    let text = text_of(&whole).unwrap();
    assert!(holds(&text, "さかな\t魚\n".as_bytes()));

    let second = host(&fixture, Some(crypto()));
    let client = fixture.client();
    assert_eq!(list(&client), "さかな\t魚\n");
    drop(client);
    second.shutdown();

    let others = sealed::seal(&StandIn { user: 1 }, &text).unwrap();
    std::fs::write(&path, &others).unwrap();
    let third = host(&fixture, Some(crypto()));
    let damaged = Event::UserDataDamaged {
        file: HIDDEN_FILE,
        set_aside: true,
    };
    assert!(wait_for(WAIT, || fixture.events().contains(&damaged)));
    let set_aside = user_dir(&fixture).join(DAMAGED_HIDDEN_FILE);
    assert_eq!(std::fs::read(&set_aside).unwrap(), others);
    let client = fixture.client();
    assert_eq!(list(&client), "");
    client.clear_history().unwrap();
    assert!(wait_for(WAIT, || !set_aside.exists()));
    drop(client);
    third.shutdown();
}

/// From version 0.5.2: what it left is loaded, and encrypted without the
/// user typing anything; what else it left in plain text goes. And back.
#[test]
fn a_history_in_plain_text_is_taken_over_and_encrypted() {
    let fixture = Fixture::new();
    let old = host(&fixture, None);
    let client = fixture.client();
    type_text(&client, READING, TYPED);
    let typed = count(&client);
    assert!(typed > 0);
    drop(client);
    old.shutdown();
    let plain = files(&fixture).remove(HISTORY_FILE).unwrap();
    assert!(holds(&plain, TYPED.as_bytes()));
    // And what one that found a damaged file, or was killed, leaves.
    for name in [DAMAGED_HISTORY_FILE, ".input-history.tsv.17.tmp"] {
        std::fs::write(user_dir(&fixture).join(name), &plain).unwrap();
    }
    assert_eq!(readable(&fixture).len(), 3);

    let new = host(&fixture, Some(crypto()));
    let client = fixture.client();
    assert_eq!(count(&client), typed);
    assert!(wait_for(WAIT, || readable(&fixture).is_empty()));
    assert_eq!(saved(&fixture).unwrap().as_bytes(), plain);
    drop(client);
    new.shutdown();
    assert_eq!(files(&fixture).len(), 1);

    // Back in 0.5.2: a file it cannot read is set aside, and it starts
    // over.
    let encrypted = files(&fixture).remove(HISTORY_FILE).unwrap();
    let old = host(&fixture, None);
    let client = fixture.client();
    assert_eq!(count(&client), 0);
    assert_eq!(files(&fixture)[DAMAGED_HISTORY_FILE], encrypted);
    type_text(&client, "さかな", "魚");
    drop(client);
    old.shutdown();

    // And forward again: what was typed since is taken over, and the other
    // stays as it was.
    let new = host(&fixture, Some(crypto()));
    let client = fixture.client();
    assert_eq!(count(&client), 1);
    assert!(wait_for(WAIT, || readable(&fixture).is_empty()));
    assert_eq!(files(&fixture)[DAMAGED_HISTORY_FILE], encrypted);
    drop(client);
    new.shutdown();
}

/// A telephone number in groups that an earlier version kept is not
/// suggested, and is off the disk without anything typed, encrypted or not.
#[test]
fn a_long_number_an_earlier_version_kept_goes_at_the_start() {
    const NUMBER: &str = "090ー0000ー0000";
    for sealing in [None, Some(crypto())] {
        let fixture = Fixture::new();
        let old = plain_history([(NUMBER, NUMBER), ("0000", "0000"), ("ねこ", "猫")]);
        std::fs::create_dir_all(user_dir(&fixture)).unwrap();
        std::fs::write(user_dir(&fixture).join(HISTORY_FILE), &old).unwrap();
        let host = host(&fixture, sealing);
        let client = fixture.client();
        assert_eq!(count(&client), 1);
        let left = || saved(&fixture).filter(|text| !text.contains("0000"));
        assert!(wait_for(WAIT, || left().is_some()));
        assert!(left().unwrap().contains("ねこ\t猫\t"));
        drop(client);
        host.shutdown();
    }
}

/// After a password was reset, on another PC, or with a damaged file: the
/// host starts over, the rest of the user's data is as it was, and
/// clearing the history takes the one that was set aside with it.
#[test]
fn a_history_that_cannot_be_opened_is_set_aside_and_cleared_with_the_rest() {
    let fixture = Fixture::new();
    let first = host(&fixture, Some(crypto()));
    let client = fixture.client();
    type_text(&client, "ねこ", "ネコ");
    assert!(client.user_data().unwrap().lessons > 0);
    drop(client);
    first.shutdown();
    let whole = files(&fixture).remove(HISTORY_FILE).unwrap();
    let text = text_of(&whole).unwrap();

    let mut other_key = whole.clone();
    // In the wrapped key, which follows the 24 bytes of the head.
    other_key[24 + 20] ^= 1;
    let mut other_text = whole.clone();
    *other_text.last_mut().unwrap() ^= 1;
    for (what, bytes) in [
        (
            "another user's",
            sealed::seal(&StandIn { user: 1 }, &text).unwrap(),
        ),
        ("a changed key", other_key),
        ("a changed text", other_text),
        ("cut short", whole[..whole.len() / 2].to_vec()),
    ] {
        std::fs::write(user_dir(&fixture).join(HISTORY_FILE), &bytes).unwrap();
        fixture.events.lock().unwrap().clear();
        let second = host(&fixture, Some(crypto()));
        let damaged = Event::UserDataDamaged {
            file: HISTORY_FILE,
            set_aside: true,
        };
        // At once, or after a few tries if it may be the system's fault.
        assert!(
            wait_for(WAIT, || fixture.events().contains(&damaged)),
            "{what}"
        );
        assert_eq!(files(&fixture)[DAMAGED_HISTORY_FILE], bytes, "{what}");
        let client = fixture.client();
        assert_eq!(count(&client), 0, "{what}");
        assert!(client.user_data().unwrap().lessons > 0, "{what}");
        // A new one begins, next to it.
        type_text(&client, "さかな", "魚");
        assert!(wait_for(WAIT, || saved(&fixture).is_some()), "{what}");
        assert!(files(&fixture).contains_key(DAMAGED_HISTORY_FILE), "{what}");

        client.clear_history().unwrap();
        assert!(wait_for(WAIT, || files(&fixture).is_empty()), "{what}");
        assert!(user_dir(&fixture).join(LEARNING_FILE).exists(), "{what}");
        drop(client);
        second.shutdown();
        assert!(files(&fixture).is_empty(), "{what}");
    }
}

/// The system does not open the key when the host starts, and does a moment
/// later. Nobody waits for it; what is typed meanwhile goes on top of the
/// history, and nothing is set aside.
#[test]
fn a_history_that_opens_a_moment_later_is_not_lost() {
    // It is tried again for ten seconds, the first time after one: time for
    // this test on a busy machine.
    const SLOW: Duration = Duration::from_secs(8);
    let fixture = Fixture::new();
    let first = host(&fixture, Some(crypto()));
    let client = fixture.client();
    type_text(&client, READING, TYPED);
    let typed = count(&client);
    drop(client);
    first.shutdown();
    let whole = files(&fixture).remove(HISTORY_FILE).unwrap();

    let faulty = Faulty::new(Some(Fault::Unwrap));
    let second = host_saving_every(&fixture, Some(faulty.clone()), SLOW);
    let client = fixture.client();
    assert_eq!(count(&client), 0);
    type_text(&client, "ねこ", "ネコ");
    assert_eq!(count(&client), 1);
    assert_eq!(files(&fixture)[HISTORY_FILE], whole, "not written over");
    faulty.set(None);
    assert!(wait_for(WAIT, || count(&client) == typed + 1));
    assert!(wait_for(WAIT, || files(&fixture)[HISTORY_FILE] != whole));
    let text = saved(&fixture).unwrap();
    assert!(text.contains(TYPED) && text.contains("ネコ"), "{text}");
    drop(client);
    second.shutdown();
    assert_eq!(files(&fixture).keys().collect::<Vec<_>>(), [HISTORY_FILE]);

    // A host that stops before it opens leaves the file as it is.
    let whole = files(&fixture).remove(HISTORY_FILE).unwrap();
    faulty.set(Some(Fault::Unwrap));
    let third = host_saving_every(&fixture, Some(faulty.clone()), SLOW);
    third.shutdown();
    assert_eq!(files(&fixture).len(), 1);
    assert_eq!(files(&fixture)[HISTORY_FILE], whole);

    // Cleared while it does not open: gone at once, and it stays gone.
    let fourth = host_saving_every(&fixture, Some(faulty.clone()), SLOW);
    let client = fixture.client();
    client.clear_history().unwrap();
    assert!(wait_for(Duration::from_secs(5), || files(&fixture).is_empty()));
    faulty.set(None);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(count(&client), 0);
    drop(client);
    fourth.shutdown();
    assert!(files(&fixture).is_empty());
    assert!(
        !fixture
            .events()
            .iter()
            .any(|event| matches!(event, Event::UserDataDamaged { .. }))
    );
}

/// While the history cannot be encrypted, typing goes on as ever, the host
/// tries now and then, and a file tells the settings program; nothing is
/// written in plain text. Once it can be, everything typed meanwhile is
/// saved.
#[test]
fn a_history_that_cannot_be_encrypted_waits_and_typing_does_not() {
    let fixture = Fixture::new();
    let faulty = Faulty::new(Some(Fault::Wrap));
    let first = host(&fixture, Some(faulty.clone()));
    let client = fixture.client();
    let unsaved = || user_dir(&fixture).join(HISTORY_UNSAVED_FILE).exists();
    assert!(!unsaved());

    let started = Instant::now();
    let mut slowest = Duration::ZERO;
    let mut turns = 0;
    while started.elapsed() < Duration::from_secs(2) {
        let at = Instant::now();
        let composition = client.set_reading(READING, Want::BEST).unwrap();
        assert_eq!(composition.candidates[0].text, TYPED);
        client.commit(TYPED).unwrap();
        slowest = slowest.max(at.elapsed());
        turns += 1;
        // All the while, not only at the end.
        nothing_but_the_sign(&fixture);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(turns > 20, "{turns} commits, the slowest in {slowest:?}");
    // About a hundred turns of the saving thread, in which the waits grow
    // from one turn to 64.
    let tried = faulty.begun();
    assert!((3..=8).contains(&tried), "tried {tried} times");
    assert!(unsaved());
    nothing_but_the_sign(&fixture);
    // What else there is to save is saved, and it is logged once.
    type_text(&client, "ねこ", "ネコ");
    assert!(wait_for(WAIT, || {
        user_dir(&fixture).join(LEARNING_FILE).exists()
    }));
    let logged = fixture
        .events()
        .iter()
        .filter(|event| matches!(event, Event::UserDataSaveFailed { .. }))
        .count();
    assert_eq!(logged, 1);

    // It works again.
    faulty.set(None);
    assert!(wait_for(WAIT, || saved(&fixture).is_some() && !unsaved()));
    assert!(saved(&fixture).unwrap().contains(TYPED));
    assert_eq!(readable(&fixture), [""; 0]);

    // The host stops while it does not: at once, and what was saved stays.
    faulty.set(Some(Fault::Encrypt));
    let before = saved(&fixture);
    type_text(&client, "さかな", "魚");
    drop(client);
    let stopping = Instant::now();
    first.shutdown();
    assert!(stopping.elapsed() < Duration::from_secs(10));
    assert_eq!(saved(&fixture), before);
    assert_eq!(readable(&fixture), [""; 0]);
}
