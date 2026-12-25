//! Paging through the candidate list of a phrase (protocol 8,
//! `PHRASE_PAGE`): what a frontend gets when the user moves past the end of
//! the first page, and what it gets when something changed in between.

mod common;

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_core::{DictionarySource, MozcSource, Session, build_to_file_with};
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::Client;
use tsubame_ipc::proto::{FixedPhrase, MAX_CANDIDATES, MAX_LISTED, Want};

/// Single kanji read `ねこ` in the fixture: more than a page holds.
const KANJI: usize = 150;

fn kanji() -> Vec<String> {
    (0..KANJI as u32)
        .map(|n| char::from_u32(0x4e00 + n).expect("a kanji").to_string())
        .collect()
}

/// The mini dictionary with a table of single kanji: `ねこ` has 150 of
/// them after its two words.
fn fixture() -> Fixture {
    let fixture = Fixture::new();
    let source = fixture.dir.join("mozc");
    std::fs::create_dir_all(&source).unwrap();
    let mini =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini");
    for entry in std::fs::read_dir(&mini).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, source.join(path.file_name().unwrap())).unwrap();
    }
    std::fs::write(
        source.join("single_kanji.tsv"),
        format!("ねこ\t{}\n", kanji().concat()),
    )
    .unwrap();
    let mozc = MozcSource::new(&source);
    let data = mozc.load().expect("the fixture loads");
    let extras = mozc.extras().expect("the kanji load");
    build_to_file_with(data, &extras, &fixture.dictionary).expect("the fixture compiles");
    fixture
}

/// A host that keeps user data, so that one connection can teach while
/// another pages.
fn options(fixture: &Fixture) -> HostOptions {
    let mut options = fixture.options();
    options.user_data.dir = Some(fixture.dir.join("user"));
    options.user_data.save_interval = Duration::from_millis(20);
    options
}

fn host(fixture: &Fixture) -> Host {
    fixture.host_with(options(fixture))
}

fn whole(chars: u16) -> Vec<FixedPhrase> {
    vec![FixedPhrase { chars, text: None }]
}

/// Every page of the list of `fixed`, from the first, as a frontend asks
/// for them.
fn every_page(client: &Client, fixed: &[FixedPhrase], count: u8) -> Vec<String> {
    let mut texts = Vec::new();
    let mut start = 0u16;
    for _ in 0..=MAX_LISTED {
        let page = client.phrase_page(fixed, start, count).unwrap();
        assert_eq!(page.start, start, "a list that started again");
        assert!(page.texts.len() <= usize::from(count));
        texts.extend(page.texts.iter().cloned());
        if !page.more {
            return texts;
        }
        start += page.texts.len() as u16;
    }
    panic!("the list did not end");
}

fn distinct(texts: &[String]) -> bool {
    texts.iter().collect::<HashSet<_>>().len() == texts.len()
}

#[test]
fn the_first_page_is_what_phrase_candidates_gives() {
    let fixture = fixture();
    let _host = host(&fixture);
    let client = fixture.client();
    for reading in ["ねこ", "さかな", "べんきょう", "ねこがさかなをたべる"] {
        client.set_reading(reading, Want::NONE).unwrap();
        let chars = reading.chars().count() as u16;
        for count in [1u8, 9, 64] {
            let page = client.phrase_page(&whole(chars), 0, count).unwrap();
            let list = client.phrase_candidates(&whole(chars), count).unwrap();
            assert_eq!(page.texts, list.texts, "{reading}, {count}");
            assert_eq!(page.start, 0);
            assert_eq!(page.more, list.texts.len() == usize::from(count));
        }
    }
}

/// The pages after the first are the rest of the whole list, in its order,
/// each text once: every kanji is reached, the first page is not repeated,
/// and nothing is skipped.
#[test]
fn pages_go_on_to_the_end_of_the_list() {
    let fixture = fixture();
    let _host = host(&fixture);
    let client = fixture.client();
    client.set_reading("ねこ", Want::NONE).unwrap();
    let paged = every_page(&client, &whole(2), MAX_CANDIDATES as u8);
    assert!(paged.len() > MAX_CANDIDATES + 64, "{}", paged.len());
    assert!(paged.len() <= MAX_LISTED);
    assert!(distinct(&paged));
    for kanji in kanji() {
        assert!(paged.contains(&kanji), "{kanji}");
    }

    // The same as one session gives: its first page, then the rest of its
    // whole list.
    let mut session = Session::new(fixture.core_dictionary());
    session.set_reading("ねこ");
    let fixed = [tsubame_core::FixedPhrase {
        chars: 2,
        text: None,
    }];
    let mut expected = session.phrase_candidates(&fixed, MAX_CANDIDATES);
    for text in session.phrase_list(&fixed, MAX_CANDIDATES, MAX_LISTED) {
        if !expected.contains(&text) {
            expected.push(text);
        }
    }
    assert_eq!(paged, expected);

    // In pages of nine, as a window shows them, the same texts.
    let nine = every_page(&client, &whole(2), 9);
    assert!(distinct(&nine));
    assert_eq!(
        nine.iter().collect::<HashSet<_>>(),
        paged.iter().collect::<HashSet<_>>()
    );
    assert_eq!(
        nine[..9],
        client.phrase_candidates(&whole(2), 9).unwrap().texts[..]
    );
}

/// A client that asks for pages forever gets empty pages once the list
/// has ended, and the host keeps one list for it, however it asks.
#[test]
fn asking_on_and_on_gets_nothing_more() {
    let fixture = fixture();
    let _host = host(&fixture);
    let client = fixture.client();
    client.set_reading("ねこ", Want::NONE).unwrap();
    let paged = every_page(&client, &whole(2), 64);
    for start in [paged.len(), paged.len() + 1, MAX_LISTED - 1] {
        let page = client.phrase_page(&whole(2), start as u16, 64).unwrap();
        assert_eq!(page.start, start as u16);
        assert!(page.texts.is_empty() && !page.more, "{start}: {page:?}");
    }
    // Far ahead before anything else: the rest is made once, and nothing
    // is there.
    client.phrase_page(&whole(2), 0, 64).unwrap();
    let far = client
        .phrase_page(&whole(2), (MAX_LISTED - 1) as u16, 64)
        .unwrap();
    assert!(far.texts.is_empty() && !far.more);
    for _ in 0..200 {
        let page = client.phrase_page(&whole(2), 64, 64).unwrap();
        assert_eq!(page.texts[..], paged[64..64 + page.texts.len()]);
    }
}

/// A page of another list than the one the host keeps, of a reading that
/// changed, or on a connection that never had one (a host that was
/// restarted) is the first page of a new list: it says so with start 0.
#[test]
fn another_list_starts_from_its_first_page() {
    let fixture = fixture();
    let _host = host(&fixture);
    let client = fixture.client();
    client
        .set_reading("ねこがさかなをたべる", Want::NONE)
        .unwrap();
    let first = client.phrase_page(&whole(2), 0, 64).unwrap();
    assert!(first.more);
    let fish = vec![
        FixedPhrase {
            chars: 3,
            text: Some("猫が".to_string()),
        },
        FixedPhrase {
            chars: 3,
            text: None,
        },
    ];
    let other = client.phrase_page(&fish, 64, 64).unwrap();
    assert_eq!(other.start, 0);
    assert_eq!(
        other.texts,
        client.phrase_candidates(&fish, 64).unwrap().texts
    );
    // The host now keeps the other list.
    let again = client.phrase_page(&whole(2), 64, 64).unwrap();
    assert_eq!((again.start, &again.texts), (0, &first.texts));

    // A new reading.
    client.set_reading("ねこ", Want::NONE).unwrap();
    let first = client.phrase_page(&whole(2), 0, 64).unwrap();
    client.input("a", Want::NONE).unwrap();
    client.backspace(Want::NONE).unwrap();
    let after = client.phrase_page(&whole(2), 64, 64).unwrap();
    assert_eq!((after.start, &after.texts), (0, &first.texts));

    // Another connection.
    let other = fixture.client();
    other.set_reading("ねこ", Want::NONE).unwrap();
    let fresh = other.phrase_page(&whole(2), 64, 64).unwrap();
    assert_eq!((fresh.start, &fresh.texts), (0, &first.texts));
}

/// What was sent stays as it was when the state behind the list changes
/// between two pages: here a kanji from far down the list is chosen on
/// another connection, which moves it up to the second place. The next
/// page has it once, and nothing of the first page again; a new list has
/// it in its new place.
#[test]
fn a_lesson_in_between_moves_nothing_that_was_sent() {
    let fixture = fixture();
    let _host = host(&fixture);
    let client = fixture.client();
    let teacher = fixture.client();
    client.set_reading("ねこ", Want::NONE).unwrap();
    let first = client.phrase_page(&whole(2), 0, 64).unwrap();
    let chosen = kanji()[KANJI - 1].clone();
    assert!(!first.texts.contains(&chosen));

    teacher.set_reading("ねこ", Want::NONE).unwrap();
    teacher.commit(&chosen).unwrap();
    assert!(wait_for(Duration::from_secs(20), || {
        teacher.user_data().unwrap().lessons > 0
    }));
    let now = fixture.client();
    now.set_reading("ねこ", Want::NONE).unwrap();
    let moved = now.phrase_page(&whole(2), 0, 64).unwrap();
    assert_eq!(moved.texts[1], chosen, "the lesson did not take");

    let mut seen = first.texts.clone();
    let mut start = first.texts.len() as u16;
    loop {
        let page = client.phrase_page(&whole(2), start, 64).unwrap();
        assert_eq!(page.start, start);
        seen.extend(page.texts.iter().cloned());
        if !page.more {
            break;
        }
        start += page.texts.len() as u16;
    }
    assert!(distinct(&seen));
    assert_eq!(seen.iter().filter(|text| **text == chosen).count(), 1);
    for kanji in kanji() {
        assert!(seen.contains(&kanji), "{kanji}");
    }
}

/// A sandboxed client pages too: the same list as an ordinary one.
#[cfg(unix)]
#[test]
fn a_sandboxed_client_pages_too() {
    use tsubame_host::event::Event;
    let fixture = fixture();
    let mut options = options(&fixture);
    options.sandboxed_endpoint = true;
    let _host = fixture.host_with(options);
    assert!(wait_for(Duration::from_secs(20), || fixture
        .events()
        .contains(&Event::SandboxedListening)));
    let sandboxed = Client::connect(
        &fixture.endpoint.clone().sandboxed(),
        common::client_options(),
    )
    .unwrap();
    let client = fixture.client();
    for client in [&sandboxed, &client] {
        client.set_reading("ねこ", Want::NONE).unwrap();
    }
    let ordinary = every_page(&client, &whole(2), 64);
    assert_eq!(every_page(&sandboxed, &whole(2), 64), ordinary);
    assert!(ordinary.len() > MAX_CANDIDATES);
}
