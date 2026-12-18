//! Candidate lists longer than one request brings (protocol 8): the machine
//! asks for the next page of a phrase's list when the user moves past the
//! last candidate it has, with any key that moves through the window, and
//! never for a page it already has. The rig's dictionary has 150 single
//! kanji read `ねこ`, so its list is three pages of 64. Below what the host
//! sent comes the block of character forms (TSU-123), which stays at the
//! bottom as the pages come in above it.

mod common;

use std::collections::HashSet;

use common::{BLOCK, Call, KANJI, Rig, kanji, neko_forms};
use tsubame_frontend::{Key, Phase};
use tsubame_ipc::proto::EnterMode;

/// The list of `neko` from the first page: `(2, None)` pinned.
fn page_at(start: u16) -> Call {
    Call::PhrasePage(vec![(2, None)], start)
}

/// A rig converting `neko` with its candidate window open on the first
/// page of the list.
fn listing() -> Rig {
    let mut rig = Rig::with_kanji();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    let calls = rig.take_calls();
    assert_eq!(calls.last(), Some(&page_at(0)), "{calls:?}");
    rig
}

fn shown(rig: &Rig) -> String {
    let page = rig.page();
    page.items[page.selected].clone()
}

/// Every entry of the list in order, found by walking with Down from the
/// selection to the end of the whole list, round to the first and on to
/// where it started: the host's candidates and the block below them.
fn walk_all(rig: &mut Rig) -> Vec<String> {
    let start = rig.page().position;
    let mut all: Vec<Option<String>> = Vec::new();
    loop {
        let page = rig.page();
        all.resize(all.len().max(page.total), None);
        all[page.position - 1] = Some(shown(rig));
        rig.key(Key::Down);
        if rig.page().position == start {
            break;
        }
    }
    all.into_iter()
        .map(|text| text.expect("every candidate is shown"))
        .collect()
}

fn distinct(texts: &[String]) -> bool {
    texts.iter().collect::<HashSet<_>>().len() == texts.len()
}

/// The host's candidates of a whole list, and the block below them.
fn split(all: &[String]) -> (&[String], &[String]) {
    all.split_at(all.len() - BLOCK)
}

/// Down, one candidate at a time, from the first page to the end of the
/// list: each page is asked for once, when the selection goes past the
/// last candidate there is, and the walk ends with the host's whole list,
/// in its order, and the block below it.
#[test]
fn moving_past_the_last_candidate_brings_the_next_page() {
    let mut rig = listing();
    let first = rig.page();
    assert_eq!((first.position, first.total), (2, 64 + BLOCK));
    assert!(first.more);

    let mut walked = vec![first.items[0].clone()];
    let mut asked = Vec::new();
    loop {
        walked.push(shown(&rig));
        let before = rig.page();
        rig.key(Key::Down);
        let calls = rig.take_calls();
        let page = rig.page();
        let candidates = before.total - BLOCK;
        if before.position == before.total {
            // The end of the whole list: round to the first, asking
            // nothing.
            assert!(!before.more);
            assert_eq!(calls, []);
            assert_eq!(page.position, 1);
            break;
        }
        if before.position != candidates || !before.more {
            assert_eq!(calls, [], "asked within what there is");
            assert_eq!(page.position, before.position + 1);
            continue;
        }
        assert_eq!(calls, [page_at(candidates as u16)]);
        asked.push(candidates);
        // The selection goes on to the first new candidate; what was
        // there before keeps its place, and the block goes down.
        assert_eq!(page.position, candidates + 1);
        assert!(page.total > before.total);
        assert_eq!(page.items[0], before.items[0], "a window page moved");
    }
    assert_eq!(asked, [64, 128]);
    assert_eq!(rig.machine.stats().pages, 2);
    let (candidates, block) = split(&walked);
    assert!(distinct(candidates));
    assert_eq!(candidates, rig.host_list("ねこ"));
    assert_eq!(block, neko_forms());
    for kanji in kanji() {
        assert!(candidates.contains(&kanji), "{kanji}");
    }
    assert!(candidates.len() >= KANJI + 2);

    // The whole list is there now: around again, nothing is asked.
    for _ in 0..walked.len() + 1 {
        rig.key(Key::Space);
    }
    rig.key(Key::Up);
    rig.key(Key::Up);
    assert_eq!(rig.take_calls(), []);
}

/// Space moves through the window as Down does, and the candidate it
/// reaches on a later page is what the composition shows and what is
/// committed.
#[test]
fn space_brings_the_next_page_and_its_candidate_is_committed() {
    let mut rig = listing();
    while rig.page().position < 64 {
        rig.key(Key::Space);
    }
    rig.take_calls();
    rig.key(Key::Space);
    assert_eq!(rig.take_calls(), [page_at(64)]);
    let chosen = shown(&rig);
    assert_eq!(rig.page().position, 65);
    assert_eq!(rig.preedit(), format!("[{chosen}]"));
    assert!(kanji().contains(&chosen), "{chosen}");
    rig.key(Key::Enter);
    assert_eq!(rig.document, chosen);
    assert_eq!(rig.take_calls(), [Call::Commit(chosen)]);
}

/// PageDown on the last window page there is brings the next page of the
/// list; digits pick within the window page shown, wherever it is in the
/// list.
#[test]
fn page_down_past_the_last_window_page_brings_the_next() {
    let mut rig = listing();
    // Window pages of nine: the eighth starts at 64, the last there is.
    for _ in 0..6 {
        rig.key(Key::PageDown);
    }
    assert_eq!(rig.page().position, 55);
    assert_eq!(rig.take_calls(), []);
    rig.key(Key::PageDown);
    assert_eq!(rig.page().position, 64);
    let page = rig.page();
    assert_eq!(page.items.len(), 1 + BLOCK, "the last of the first page");
    assert_eq!(page.items[1..], neko_forms(), "and the block");
    assert_eq!(rig.take_calls(), []);
    rig.key(Key::PageDown);
    assert_eq!(rig.take_calls(), [page_at(64)]);
    let page = rig.page();
    assert_eq!(
        (page.position, page.selected, page.total),
        (73, 0, 128 + BLOCK)
    );
    assert_eq!(page.items.len(), 9);
    let host = rig.host_list("ねこ");
    assert_eq!(page.items[..], host[72..81]);

    // Back a page: the one with the last of the first page and the first
    // eight of the second, asking nothing.
    rig.key(Key::PageUp);
    assert_eq!(rig.page().position, 64);
    assert_eq!(rig.page().items[..], host[63..72]);
    assert_eq!(rig.take_calls(), []);

    // 3 picks the third of the window page shown: the 66th of the list.
    rig.key(Key::Char('3'));
    assert!(rig.machine.candidates().is_none());
    assert_eq!(rig.preedit(), format!("[{}]", host[65]));
    rig.key(Key::Enter);
    assert_eq!(rig.document, host[65]);
}

/// Up from the first candidate goes round to the end of the list, the
/// block's last entry, at once: going back never asks for a page.
#[test]
fn going_back_asks_for_nothing() {
    let mut rig = listing();
    rig.key(Key::Up);
    rig.key(Key::Up);
    let page = rig.page();
    assert_eq!(page.position, 64 + BLOCK);
    assert!(page.more);
    assert_eq!(page.label(page.selected), Some("すべて小文字"));
    rig.key(Key::PageUp);
    rig.key(Key::PageUp);
    assert_eq!(rig.page().position, 46);
    assert_eq!(rig.take_calls(), []);
    // Forward again to the last there is, and on: the next page.
    while rig.page().position < 64 {
        rig.key(Key::Down);
    }
    assert_eq!(rig.take_calls(), []);
    rig.key(Key::Down);
    assert_eq!(rig.take_calls(), [page_at(64)]);
    assert_eq!(rig.page().position, 65);
}

/// A host restarted while the list is open has no list for the new
/// connection: it answers the next page with its first, which brings
/// nothing new, and the machine asks on. What was shown keeps its place,
/// no text is there twice, and the list goes on to its end.
#[test]
fn a_restarted_host_starts_the_list_again_and_nothing_shown_moves() {
    let mut rig = listing();
    while rig.page().position < 64 {
        rig.key(Key::Down);
    }
    let before = rig.page();
    rig.kill_host();
    rig.start_host();
    rig.take_calls();
    rig.key(Key::Down);
    // The page asked for on the dead connection; on the new one, after
    // the reading, again (answered with the first page: nothing new), and
    // once more.
    assert_eq!(
        rig.take_calls(),
        [
            page_at(64),
            Call::SetReading("ねこ".to_string()),
            page_at(64),
            page_at(64)
        ]
    );
    let page = rig.page();
    assert_eq!(page.position, 65);
    assert_eq!(page.total, 128 + BLOCK);
    let all = walk_all(&mut rig);
    let (candidates, block) = split(&all);
    assert!(distinct(candidates));
    assert_eq!(candidates, rig.host_list("ねこ"));
    assert_eq!(block, neko_forms());
    assert_eq!(all[63], before.items[before.selected]);
    let chosen = shown(&rig);
    rig.key(Key::Enter);
    assert_eq!(rig.document, chosen);
}

/// A host of protocol 7 has no pages: the machine asks for the list as it
/// did, once, and goes round at its end, the block's (the block needs
/// nothing of the host).
#[test]
fn an_older_host_gives_one_list() {
    let mut rig = Rig::with_kanji();
    rig.engine.version_7 = true;
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert_eq!(
        rig.take_calls().last(),
        Some(&Call::PhraseCandidates(vec![(2, None)]))
    );
    let page = rig.page();
    assert!(!page.more);
    assert_eq!(page.total, 64 + BLOCK);
    rig.key(Key::Up);
    rig.key(Key::Up);
    assert_eq!(rig.page().position, 64 + BLOCK);
    rig.key(Key::Down);
    assert_eq!(rig.page().position, 1);
    assert_eq!(rig.take_calls(), []);
}

/// The list of a reconversion pages as any other.
#[test]
fn a_reconversion_pages() {
    let mut rig = Rig::with_kanji();
    rig.document = "猫".to_string();
    rig.selection = Some((0, 1));
    rig.key(Key::Convert);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    assert_eq!(rig.preedit(), "[猫]");
    assert!(rig.take_calls().contains(&page_at(0)));
    while rig.page().position < 64 {
        rig.key(Key::Down);
    }
    rig.key(Key::Down);
    assert_eq!(rig.take_calls(), [page_at(64)]);
    let chosen = shown(&rig);
    assert!(kanji().contains(&chosen), "{chosen}");
    rig.key(Key::Enter);
    assert_eq!(rig.whole(), format!("{chosen}^"));
}

/// With live conversion, the list opened on what is shown pages too.
#[test]
fn a_live_conversion_pages() {
    let mut rig = Rig::with_kanji();
    rig.live_on("eager,burst=off", EnterMode::Shown);
    rig.type_keys("neko");
    rig.take_calls();
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert!(rig.take_calls().contains(&page_at(0)));
    while rig.page().position < 64 {
        rig.key(Key::Down);
    }
    rig.key(Key::Down);
    assert_eq!(rig.take_calls(), [page_at(64)]);
    let chosen = shown(&rig);
    rig.key(Key::Enter);
    assert_eq!(rig.document, chosen);
}

/// An application in a sandbox pages as any other: the request is on its
/// endpoint's list.
#[cfg(unix)]
#[test]
fn a_sandboxed_application_pages() {
    let mut rig = Rig::sandboxed_with_kanji();
    rig.type_keys("neko");
    rig.key(Key::Space);
    rig.key(Key::Space);
    assert!(rig.page().more);
    let all = walk_all(&mut rig);
    let (candidates, block) = split(&all);
    assert_eq!(candidates, rig.host_list("ねこ"));
    assert_eq!(block, neko_forms());
    assert!(candidates.len() >= KANJI + 2);
}

/// A phrase of the conversion that is not the whole reading pages too:
/// its list has the phrases before it pinned.
#[test]
fn a_later_phrase_pages() {
    let mut rig = Rig::with_kanji();
    rig.type_keys("sakananeko");
    rig.key(Key::Space);
    let preedit = rig.preedit();
    assert!(preedit.ends_with("猫"), "{preedit}");
    rig.key(Key::End);
    rig.take_calls();
    rig.key(Key::Space);
    let calls = rig.take_calls();
    let Some(Call::PhrasePage(pins, 0)) = calls.last() else {
        panic!("{calls:?}");
    };
    let pins = pins.clone();
    assert_eq!(pins.last(), Some(&(2, None)));
    // To the last candidate, above the block.
    while rig.page().position < rig.page().total - BLOCK {
        rig.key(Key::Down);
    }
    assert!(rig.page().more);
    rig.key(Key::Down);
    assert_eq!(rig.take_calls(), [Call::PhrasePage(pins, 64)]);
    let chosen = shown(&rig);
    rig.key(Key::Enter);
    assert!(rig.document.ends_with(&chosen), "{}", rig.document);
}
