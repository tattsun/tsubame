//! What one composition may hold of the host's memory is bounded, whatever
//! its client asks for: through the ordinary endpoint and through the
//! sandboxed one.
//!
//! The host runs in the test's own process, whose allocator counts. The
//! limits themselves are tested in `tsubame-core` (`convert/tests_added.rs`).

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use common::Fixture;
use tsubame_host::Host;
use tsubame_ipc::client::Client;
use tsubame_ipc::proto::{Edit, FixedPhrase, PhraseList, Want};

/// The system's allocator, counting the bytes in use.
struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system's allocator as it came; the default
// `realloc` and `alloc_zeroed` are made of the two below.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_USE.fetch_add(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's promises about `layout` are passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: `at` came from `alloc` above with this `layout`.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The tests of this file take turns: they share the count.
fn alone() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// More than the words added to a reading may take, with what else a
/// request leaves behind.
const ROOM: usize = 1 << 20;

/// Asserts that `requests` leave at most `room` bytes more in use than
/// there were.
fn bounded(what: &str, room: usize, requests: impl FnOnce()) {
    let before = IN_USE.load(Ordering::Relaxed);
    requests();
    let grown = IN_USE.load(Ordering::Relaxed).saturating_sub(before);
    assert!(grown <= room, "{what}: {grown} bytes more in use");
}

fn fixed(chars: u16, text: &str) -> FixedPhrase {
    FixedPhrase {
        chars,
        text: Some(text.to_string()),
    }
}

fn host(fixture: &Fixture) -> Host {
    let mut options = fixture.options();
    options.user_data.dir = Some(fixture.dir.join("user"));
    options.user_data.save_interval = Duration::from_millis(20);
    options.sandboxed_endpoint = cfg!(unix);
    fixture.host_with(options)
}

/// Texts with numbers in them, for a reading that spells very many.
fn numbers(client: &Client) {
    let reading: String = "いちにさんよんごろくななはちきゅう"
        .chars()
        .cycle()
        .take(500)
        .collect();
    let best = client.set_reading(&reading, Want::BEST).unwrap();
    let digits = "123456789".repeat(5);
    let wide = "１２３４５６７８９".repeat(5);
    let kanji = "一二三四五六七八九".repeat(5);
    bounded("texts with numbers", ROOM, || {
        for text in [&digits, &wide, &kanji] {
            // Not what one character can be written as; the connection
            // stays usable.
            assert!(!client.phrases(&[fixed(1, text)]).unwrap().found);
        }
    });
    // The reading converts as before, and a number in it can be fixed.
    let again = client.candidates(Want::BEST, "").unwrap();
    assert_eq!(again.candidates, best.candidates);
    let phrases = client.phrases(&[fixed(2, "１"), fixed(1, "２")]).unwrap();
    assert!(phrases.found);
    assert_eq!(phrases.phrases[0].text, "１");
    assert_eq!(phrases.phrases[1].text, "２");
}

#[test]
fn a_composition_stays_within_its_room() {
    let _turn = alone();
    let fixture = Fixture::new();
    let _host = host(&fixture);
    numbers(&fixture.client());
}

/// Live conversion, with phrases as the user writes them. The policy waits
/// so long before it converts the rest that nothing comes due here.
#[test]
fn a_live_composition_stays_within_its_room() {
    let _turn = alone();
    let fixture = Fixture::new();
    let _host = host(&fixture);
    let client = fixture.client();
    client.set_setting("live", "on").unwrap();
    client
        .set_setting("live.policy", "steady,burst=off,pause=3600000")
        .unwrap();
    client.edit(Edit::Insert("nekoga".to_string())).unwrap();
    let shown = |list: PhraseList| -> String {
        assert!(list.found);
        list.phrases.into_iter().map(|phrase| phrase.text).collect()
    };
    let long = "猫".repeat(1000);
    bounded("texts on screen", ROOM, || {
        for n in 0..1000 {
            let text = format!("{long}{n}");
            client.decide(&[fixed(2, &text)]).unwrap();
            // The phrases are those on screen, to the last character.
            let list = client.phrases(&[]).unwrap();
            assert!(shown(list) == format!("{text}が"), "{n}");
        }
    });
    client.decide(&[fixed(2, "ネコ")]).unwrap();
    assert_eq!(shown(client.phrases(&[]).unwrap()), "ネコが");
    // The same decision again and again leaves nothing to do later but
    // what the first one left.
    bounded("the same decision", 1 << 16, || {
        for _ in 0..4000 {
            client.decide(&[fixed(2, "ネコ")]).unwrap();
        }
    });
}

#[cfg(unix)]
#[test]
fn a_sandboxed_composition_stays_within_its_room() {
    use tsubame_host::event::Event;

    let _turn = alone();
    let fixture = Fixture::new();
    let _host = host(&fixture);
    assert!(common::wait_for(Duration::from_secs(20), || fixture
        .events()
        .contains(&Event::SandboxedListening)));
    let endpoint = fixture.endpoint.clone().sandboxed();
    let client = Client::connect(&endpoint, common::client_options()).expect("connects");
    numbers(&client);
}
