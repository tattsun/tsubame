//! The host and the client together, in one process, over the real
//! transport: what a well-behaved frontend gets. Runs on every platform.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{Fixture, client_options, wait_for};
use tsubame_core::{Composer, Request, Session, VerifyPart};
use tsubame_host::event::Event;
use tsubame_host::late::StubLateSource;
use tsubame_host::{Host, HostError};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::codec::EncodeError;
use tsubame_ipc::proto::{EngineState, ErrorCode, MAX_CONTEXT_BYTES, Setting, UpdateSource, Want};
use tsubame_ipc::transport::TransportError;

/// The candidates of the rewriting stage (`tsubame_core::rewrite`: number
/// forms, symbols, a calculation) are made by the session, so a frontend
/// must get the list a session gives in one process: the same texts in the
/// same order, made of the same words. (No dates here: a host inside a test
/// is given no clock, and neither is this session.)
#[test]
fn special_candidates_through_the_host_match_the_core() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let client = fixture.client();
    let mut session = Session::new(fixture.core_dictionary());
    let want = Want::top(10).with_segments();
    let mut special = Vec::new();
    for (reading, expected) in [
        ("100えん", "１００えん"),
        // The fixture has `五` for `ご`: a number spelled in kana.
        ("ご", "5"),
        ("やじるし", "→"),
        ("1+1=", "2"),
        ("こめ", "※"),
        // Seven digits are a number; no dictionary here has postal codes.
        ("1000001", "1,000,001"),
        ("ねこ", "ネコ"),
    ] {
        session.set_reading(reading);
        let core = session.candidates(10);
        let core_texts: Vec<&str> = core.iter().map(|c| c.text.as_str()).collect();
        assert!(
            core_texts.contains(&expected),
            "{reading}: {core_texts:?} has no {expected}"
        );
        special.push((reading, expected));

        // In the answer to the reading itself, and when asked for again.
        let composition = client.set_reading(reading, want).unwrap();
        let list = client.candidates(want, "").unwrap();
        for candidates in [&composition.candidates, &list.candidates] {
            let texts: Vec<&str> = candidates.iter().map(|c| c.text.as_str()).collect();
            assert_eq!(texts, core_texts, "{reading}");
            for (got, want) in candidates.iter().zip(&core) {
                assert_eq!(got.cost, want.cost, "{reading}: {}", want.text);
                let words = |segments: &mut dyn Iterator<Item = (&str, &str, bool)>| {
                    segments
                        .map(|(reading, surface, known)| format!("{reading}/{surface}/{known}"))
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    words(&mut got.segments.iter().map(|s| (
                        s.reading.as_str(),
                        s.surface.as_str(),
                        s.known
                    ))),
                    words(&mut want.segments.iter().map(|s| (
                        s.reading.as_str(),
                        s.surface.as_str(),
                        s.known
                    ))),
                    "{reading}: {}",
                    want.text
                );
            }
        }
        // Under a prefix: the search the neural lane and the late updates
        // make.
        let prefix: String = expected.chars().take(1).collect();
        let list = client.candidates(Want::top(3), &prefix).unwrap();
        let texts: Vec<&str> = list.candidates.iter().map(|c| c.text.as_str()).collect();
        let core = session.candidates_with_prefix(&prefix, 3);
        let core_texts: Vec<&str> = core.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, core_texts, "{reading} under {prefix}");
        client.cancel().unwrap();
    }
    assert_eq!(special.len(), 7);

    // In a sentence the number's digits are not in the list (the rule is in
    // `docs/special-conversions.md`), but a search for them finds them: the
    // neural lane's way to `猫が5`.
    session.set_reading("ねこがご");
    client.set_reading("ねこがご", want).unwrap();
    assert!(session.candidates(10).iter().all(|c| c.text != "猫が5"));
    let list = client.candidates(Want::top(2), "猫が5").unwrap();
    let texts: Vec<&str> = list.candidates.iter().map(|c| c.text.as_str()).collect();
    let core = session.candidates_with_prefix("猫が5", 2);
    assert_eq!(core[0].text, "猫が5");
    assert_eq!(
        texts,
        core.iter().map(|c| c.text.as_str()).collect::<Vec<_>>()
    );

    drop(client);
    host.shutdown();
}

#[test]
fn typing_through_the_host_matches_the_core() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let client = fixture.client();
    assert_eq!(client.engine_state(), EngineState::Ready);

    let status = client.status().unwrap();
    assert_eq!(status.state, EngineState::Ready);
    assert_eq!(status.dictionary_entries, 13);
    assert_eq!(status.connections, 1);
    assert_eq!(status.host_version, env!("CARGO_PKG_VERSION"));
    assert!(!status.late_updates_available);

    // The same keys through the core directly.
    let mut composer = Composer::new();
    let mut session = Session::new(fixture.core_dictionary());
    let mut last_revision = None;
    for key in "nihongowobenkyousuru".chars() {
        let composition = client.input(&key.to_string(), Want::BEST).unwrap();
        composer.push(key);
        let expected = session.convert(&Request::new(&composer.reading()));
        assert_eq!(composition.kana, composer.kana());
        assert_eq!(composition.pending, composer.pending());
        assert_eq!(composition.reading, composer.reading());
        assert_eq!(composition.candidates.len(), 1);
        assert_eq!(composition.candidates[0].text, expected[0].text);
        assert_eq!(composition.candidates[0].cost, expected[0].cost);
        assert!(composition.candidates[0].segments.is_empty());
        assert!(!composition.truncated);
        assert_ne!(Some(composition.revision), last_revision);
        last_revision = Some(composition.revision);
    }

    // More candidates, with the words they are made of.
    let list = client.candidates(Want::top(3).with_segments(), "").unwrap();
    let expected = session.candidates(3);
    assert_eq!(list.revision, last_revision.unwrap());
    assert_eq!(list.candidates.len(), 3);
    for (got, want) in list.candidates.iter().zip(&expected) {
        assert_eq!(got.text, want.text);
        assert_eq!(got.segments.len(), want.segments.len());
        for (got, want) in got.segments.iter().zip(&want.segments) {
            assert_eq!(
                (&got.reading, &got.surface, got.known),
                (&want.reading, &want.surface, want.known)
            );
        }
    }
    assert_eq!(list.candidates[0].text, "日本語を勉強する");

    // Backspace walks back through the same states.
    while composer.backspace() {
        let composition = client.backspace(Want::BEST).unwrap();
        assert_eq!(composition.reading, composer.reading());
        let expected = session.convert(&Request::new(&composer.reading()));
        assert_eq!(
            composition.candidates.first().map(|c| &c.text),
            expected.first().map(|c| &c.text)
        );
    }
    // Backspace with nothing typed is not an error.
    let composition = client.backspace(Want::BEST).unwrap();
    assert!(composition.reading.is_empty() && composition.candidates.is_empty());

    // Several keys in one request, and no candidates when none are wanted.
    let composition = client.input("neko", Want::NONE).unwrap();
    assert_eq!(composition.kana, "ねこ");
    assert!(composition.candidates.is_empty());

    assert_eq!(host.stats().open, 1);
    assert_eq!(host.stats().accepted, 1);
    assert_eq!(host.stats().rejected, 0);
}

#[test]
fn readings_can_be_set_constrained_committed_and_cancelled() {
    let fixture = Fixture::new();
    let _host = fixture.host();
    let client = fixture.client();

    let composition = client
        .set_reading("ねこがさかなをたべる", Want::top(2))
        .unwrap();
    assert_eq!(composition.reading, "ねこがさかなをたべる");
    assert_eq!(composition.kana, "ねこがさかなをたべる");
    assert_eq!(composition.pending, "");
    assert_eq!(composition.candidates[0].text, "猫が魚を食べる");
    assert_eq!(composition.candidates.len(), 2);

    // The re-search the neural lane relies on: insist on another beginning.
    let list = client.candidates(Want::BEST, "ネコが肴").unwrap();
    assert_eq!(list.revision, composition.revision);
    assert_eq!(list.candidates[0].text, "ネコが肴を食べる");
    // A prefix the dictionary cannot produce yields nothing, not an error.
    let list = client.candidates(Want::BEST, "犬").unwrap();
    assert!(list.candidates.is_empty());

    // Typed keys continue after a reading that was set directly, and
    // backspace eats typed kana first, then the set reading.
    let composition = client.set_reading("ねこ", Want::BEST).unwrap();
    let revision = composition.revision;
    let composition = client.input("ga", Want::BEST).unwrap();
    assert_eq!(composition.reading, "ねこが");
    assert_eq!(composition.candidates[0].text, "猫が");
    assert_ne!(composition.revision, revision);
    assert_eq!(client.backspace(Want::BEST).unwrap().reading, "ねこ");
    assert_eq!(client.backspace(Want::BEST).unwrap().reading, "ね");

    // Commit and cancel end the composition.
    client.commit("猫").unwrap();
    let composition = client.input("ga", Want::BEST).unwrap();
    assert_eq!(composition.reading, "が", "the old reading is gone");
    client.cancel().unwrap();
    let composition = client.input("wo", Want::BEST).unwrap();
    assert_eq!(composition.reading, "を");

    // Left context is accepted up to the limit and refused beyond it before
    // anything is sent.
    client.set_left_context("昨日、").unwrap();
    client
        .set_left_context(&"あ".repeat(MAX_CONTEXT_BYTES / 3))
        .unwrap();
    assert!(matches!(
        client.set_left_context(&"あ".repeat(MAX_CONTEXT_BYTES / 3 + 1)),
        Err(ClientError::InvalidRequest(EncodeError::FieldTooLong(_)))
    ));
    // Commits keep appending to the context without it growing past the
    // limit (the reply would fail if the host choked on it).
    for _ in 0..20 {
        client.commit(&"漢".repeat(2000)).unwrap();
    }
    assert_eq!(
        client.input("neko", Want::BEST).unwrap().candidates[0].text,
        "猫"
    );
}

#[test]
fn settings_apply_to_one_connection_only() {
    let fixture = Fixture::new();
    let _host = fixture.host();
    let first = fixture.client();
    let second = fixture.client();

    // A romaji table of our own: `x` types a whole word.
    first.input("ne", Want::BEST).unwrap();
    first
        .configure(Setting::RomajiTable("x\tねこ\nq\tが\n".to_string()))
        .unwrap();
    let composition = first.input("xq", Want::BEST).unwrap();
    assert_eq!(
        composition.kana, "ねこが",
        "the table applies and the old composition is gone"
    );
    assert_eq!(composition.candidates[0].text, "猫が");
    // The other connection still has the built-in table.
    assert_eq!(second.input("ka", Want::BEST).unwrap().kana, "か");
    assert_eq!(first.input("ka", Want::BEST).unwrap().kana, "ねこがka");
    first.backspace(Want::BEST).unwrap();
    first.backspace(Want::BEST).unwrap();

    // A table that does not parse is refused and changes nothing.
    assert!(matches!(
        first.configure(Setting::RomajiTable("no tab on this line\n".to_string())),
        Err(ClientError::Host(ErrorCode::InvalidSetting))
    ));
    assert!(first.is_connected());
    assert_eq!(first.input("x", Want::BEST).unwrap().kana, "ねこがねこ");

    // An empty table restores the built-in one.
    first
        .configure(Setting::RomajiTable(String::new()))
        .unwrap();
    assert_eq!(first.input("ka", Want::BEST).unwrap().kana, "か");
}

#[test]
fn connections_do_not_see_each_other() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let a = fixture.client();
    let b = fixture.client();
    assert_eq!(a.status().unwrap().connections, 2);

    let composition_a = a.input("neko", Want::BEST).unwrap();
    let composition_b = b.input("sakana", Want::BEST).unwrap();
    assert_eq!(composition_a.reading, "ねこ");
    assert_eq!(composition_b.reading, "さかな");
    a.set_left_context("魚が").unwrap();
    a.commit("猫").unwrap();
    // B's composition is untouched by anything A did.
    let composition_b = b.input("wo", Want::BEST).unwrap();
    assert_eq!(composition_b.reading, "さかなを");
    assert_eq!(composition_b.candidates[0].text, "魚を");
    assert_eq!(a.candidates(Want::BEST, "").unwrap().candidates.len(), 0);

    drop(a);
    assert!(wait_for(Duration::from_secs(10), || host.stats().open == 1));
    assert_eq!(
        b.input("taberu", Want::BEST).unwrap().candidates[0].text,
        "魚を食べる"
    );
}

fn notifying_client(fixture: &Fixture) -> (Client, Arc<AtomicUsize>) {
    let notified = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&notified);
    let client = Client::connect(
        &fixture.endpoint,
        ClientOptions {
            on_update: Some(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
            ..client_options()
        },
    )
    .unwrap();
    (client, notified)
}

#[test]
fn late_updates_are_pushed_for_the_current_reading() {
    let fixture = Fixture::new();
    let mut options = fixture.options();
    options.late_source = Some(Arc::new(StubLateSource::new(Duration::from_millis(30))));
    let _host = fixture.host_with(options);
    let (client, notified) = notifying_client(&fixture);
    assert!(client.status().unwrap().late_updates_available);

    // Nothing is pushed unless the frontend asks for it.
    let composition = client.input("neko", Want::BEST).unwrap();
    assert_eq!(composition.candidates[0].text, "猫");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(notified.load(Ordering::SeqCst), 0);
    assert!(client.take_update().is_none());
    client.cancel().unwrap();

    client
        .configure(Setting::LateUpdates(Want::top(3).with_segments()))
        .unwrap();

    // Type a word key by key. Whatever arrives for the intermediate
    // readings, what the frontend can take once things settle is for the
    // final reading.
    let mut composition = None;
    for key in "neko".chars() {
        composition = Some(client.input(&key.to_string(), Want::BEST).unwrap());
    }
    let composition = composition.unwrap();
    assert_eq!(composition.candidates[0].text, "猫");
    let mut update = None;
    assert!(wait_for(Duration::from_secs(20), || {
        if let Some(taken) = client.take_update() {
            update = Some(taken);
        }
        update
            .as_ref()
            .is_some_and(|u| u.revision == composition.revision)
    }));
    let update = update.unwrap();
    assert_eq!(update.source, UpdateSource::Stub);
    assert!(update.last);
    // The stub promotes the dictionary lane's second-best candidate.
    assert_eq!(update.candidates[0].text, "ネコ");
    assert_eq!(
        update.candidates[0].segments.len(),
        1,
        "segments were asked for"
    );
    assert!(notified.load(Ordering::SeqCst) >= 1);

    // A composition that ends before the update is ready gets none.
    let before = notified.load(Ordering::SeqCst);
    client.input("sakana", Want::BEST).unwrap();
    client.cancel().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(client.take_update().is_none());
    assert_eq!(notified.load(Ordering::SeqCst), before);

    // Switching updates off again works.
    client.configure(Setting::LateUpdates(Want::NONE)).unwrap();
    client.input("neko", Want::BEST).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(client.take_update().is_none());
}

#[test]
fn a_missing_or_corrupt_dictionary_never_reaches_conversion() {
    // No file at all.
    let fixture = Fixture::new();
    let mut options = fixture.options();
    options.dictionary = fixture.dir.join("does-not-exist.dic");
    let host = Host::start(options).unwrap();
    assert_eq!(
        host.wait_until_warm(Duration::from_secs(30)),
        EngineState::Failed
    );
    let client = fixture.client();
    assert_eq!(client.engine_state(), EngineState::Failed);
    assert!(matches!(
        client.input("k", Want::BEST),
        Err(ClientError::Host(ErrorCode::EngineUnavailable))
    ));
    assert!(matches!(
        client.candidates(Want::BEST, ""),
        Err(ClientError::Host(ErrorCode::EngineUnavailable))
    ));
    // The host stays up and says what is wrong, so that frontends do not
    // restart it in a loop.
    assert!(client.is_connected());
    let status = client.status().unwrap();
    assert_eq!(status.state, EngineState::Failed);
    assert_eq!(status.dictionary_entries, 0);
    client.cancel().unwrap();
    client.set_left_context("あ").unwrap();
    drop(client);
    drop(host);

    // A file whose header is intact, so that `open` accepts it, but whose
    // body is damaged: exactly the case `open` alone would let through.
    let fixture = Fixture::new();
    let mut bytes = std::fs::read(&fixture.dictionary).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x55;
    std::fs::write(&fixture.dictionary, &bytes).unwrap();
    assert!(
        tsubame_core::Dictionary::open(&fixture.dictionary).is_ok(),
        "the damage must be invisible to the header check for this test to mean anything"
    );
    let host = Host::start(fixture.options()).unwrap();
    assert_eq!(
        host.wait_until_warm(Duration::from_secs(30)),
        EngineState::Failed
    );
    let client = fixture.client();
    assert!(matches!(
        client.set_reading("ねこ", Want::BEST),
        Err(ClientError::Host(ErrorCode::EngineUnavailable))
    ));
    let events = fixture.events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::DictionaryFailed { error } if error.contains("checksum"))),
        "{events:?}"
    );
}

/// The section `tag` of a dictionary file: its offset and length.
fn section(bytes: &[u8], tag: &[u8; 4]) -> (usize, usize) {
    let count = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    (0..count)
        .map(|i| 64 + i * 24)
        .find(|&at| &bytes[at..at + 4] == tag)
        .map(|at| {
            let word = |from: usize| u64::from_le_bytes(bytes[from..from + 8].try_into().unwrap());
            (word(at + 8) as usize, word(at + 16) as usize)
        })
        .expect("the section exists")
}

/// Gives the file the format's old checksum alone (FNV-1a 64 of everything
/// after the header; 0 where the newer one would be), so that only the other
/// checks can find what is wrong.
fn reseal(bytes: &mut [u8]) {
    bytes[56..64].fill(0);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in &bytes[64..] {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    bytes[24..32].copy_from_slice(&hash.to_le_bytes());
}

#[test]
fn the_host_waits_for_every_part_of_the_check_and_says_how_long_each_took() {
    let fixture = Fixture::new();
    let host = fixture.host();
    assert_eq!(
        host.wait_until_warm(Duration::from_secs(30)),
        EngineState::Ready
    );
    // The event follows the state.
    let ready = |e: &Event| matches!(e, Event::DictionaryReady { .. });
    assert!(wait_for(Duration::from_secs(10), || {
        fixture.events().iter().any(ready)
    }));
    let events = fixture.events();
    let Some(Event::DictionaryReady {
        verify_micros,
        parts,
        predictions_micros,
        ..
    }) = events.iter().find(|e| ready(e))
    else {
        panic!("{events:?}");
    };
    let named: Vec<VerifyPart> = parts.iter().map(|(part, _)| *part).collect();
    assert_eq!(named, VerifyPart::ALL);
    // The whole took at least as long as its longest part, and the index
    // of prediction was built within it.
    assert!(
        parts.iter().all(|(_, took)| took <= verify_micros),
        "{parts:?}"
    );
    assert!(predictions_micros <= verify_micros, "{events:?}");

    // A file whose checksum is right but whose structure is not: each lane
    // that is not the checksum's finds it, and conversion never starts.
    for (tag, problem) in [
        (b"CHLD", "child range"),
        (b"ESRF", "invalid surface"),
        (b"RVRS", "reverse index"),
    ] {
        let fixture = Fixture::new();
        let mut bytes = std::fs::read(&fixture.dictionary).unwrap();
        let (offset, len) = section(&bytes, tag);
        // The last word of the section: where the last node's children
        // end, the surface of the last entry, the last id of the reverse
        // index.
        bytes[offset + len - 4..offset + len].copy_from_slice(&u32::MAX.to_le_bytes());
        reseal(&mut bytes);
        std::fs::write(&fixture.dictionary, &bytes).unwrap();
        let host = Host::start(fixture.options()).unwrap();
        assert_eq!(
            host.wait_until_warm(Duration::from_secs(30)),
            EngineState::Failed,
            "{tag:?}"
        );
        let failed =
            |e: &Event| matches!(e, Event::DictionaryFailed { error } if error.contains(problem));
        assert!(
            wait_for(Duration::from_secs(10), || fixture
                .events()
                .iter()
                .any(failed)),
            "{tag:?}: {:?}",
            fixture.events()
        );
    }
}

/// While the dictionary is still being opened the host answers, and says
/// that it is not ready. A FIFO as the dictionary path keeps `open` blocked
/// for as long as the test wants.
#[cfg(unix)]
#[test]
fn a_warming_host_answers_and_refuses_to_convert() {
    let fixture = Fixture::new();
    let fifo = fixture.dir.join("slow.dic");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let mut options = fixture.options();
    options.dictionary = fifo.clone();
    let host = Host::start(options).unwrap();

    let client = fixture.client();
    assert_eq!(client.engine_state(), EngineState::Warming);
    assert_eq!(client.status().unwrap().state, EngineState::Warming);
    let error = client.input("k", Want::BEST).unwrap_err();
    assert!(
        matches!(error, ClientError::Host(ErrorCode::NotReady)),
        "{error:?}"
    );
    assert!(!error.is_fatal());
    assert_eq!(
        host.wait_until_warm(Duration::from_millis(50)),
        EngineState::Warming
    );

    // Let `open` proceed; a FIFO is not a dictionary, so warming ends in
    // failure, and the same connection sees the new state.
    drop(std::fs::OpenOptions::new().write(true).open(&fifo).unwrap());
    assert_eq!(
        host.wait_until_warm(Duration::from_secs(30)),
        EngineState::Failed
    );
    assert!(matches!(
        client.input("k", Want::BEST),
        Err(ClientError::Host(ErrorCode::EngineUnavailable))
    ));
}

#[test]
fn only_one_host_serves_an_endpoint() {
    let fixture = Fixture::new();
    let first = fixture.host();
    let client = fixture.client();

    let second = Host::start(fixture.options());
    assert!(
        matches!(
            second,
            Err(HostError::Endpoint(TransportError::AlreadyRunning))
        ),
        "{second:?}"
    );
    // The failed attempt did not disturb the running host or its clients.
    assert_eq!(
        client.input("neko", Want::BEST).unwrap().candidates[0].text,
        "猫"
    );

    // Shutting the host down disconnects its clients promptly ...
    first.shutdown();
    assert!(wait_for(Duration::from_secs(10), || !client.is_connected()));
    assert!(matches!(
        client.input("k", Want::BEST),
        Err(ClientError::Disconnected)
    ));
    assert!(matches!(
        Client::connect(&fixture.endpoint, client_options()),
        Err(ClientError::Connect(TransportError::NotRunning))
    ));

    // ... and frees the endpoint for the next one.
    let _third = fixture.host();
    let client = fixture.client();
    assert_eq!(
        client.input("neko", Want::BEST).unwrap().candidates[0].text,
        "猫"
    );
}

/// The host's socket is a file, and files get deleted: by a cleaner of
/// temporary directories, or by the user. A host nobody can find must not
/// keep the next one from starting.
#[cfg(unix)]
#[test]
fn a_host_whose_socket_was_deleted_makes_room_for_the_next() {
    let fixture = Fixture::new();
    let mut options = fixture.options();
    options.upkeep = Duration::from_millis(30);
    let first = fixture.host_with(options);
    let client = fixture.client();
    assert_eq!(
        client.input("neko", Want::BEST).unwrap().candidates[0].text,
        "猫"
    );

    let socket = tsubame_ipc::transport::socket_path(&fixture.endpoint).unwrap();
    std::fs::remove_file(&socket).unwrap();

    // The host notices, says so, lets go of its clients and stops.
    assert!(wait_for(Duration::from_secs(20), || {
        fixture
            .events()
            .iter()
            .any(|event| matches!(event, Event::EndpointLost))
    }));
    assert!(wait_for(Duration::from_secs(10), || !client.is_connected()));
    let (stopped, has_stopped) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        first.run();
        let _ = stopped.send(());
    });
    assert!(
        has_stopped.recv_timeout(Duration::from_secs(20)).is_ok(),
        "the host did not stop"
    );

    // The next host starts in its place and serves.
    let _second = fixture.host();
    let client = fixture.client();
    assert_eq!(
        client.input("neko", Want::BEST).unwrap().candidates[0].text,
        "猫"
    );
}

#[test]
fn the_connection_limit_is_enforced() {
    let fixture = Fixture::new();
    let mut options = fixture.options();
    options.max_connections = 2;
    let host = fixture.host_with(options);
    let a = fixture.client();
    let b = fixture.client();

    // The third is disconnected before its handshake is answered.
    let third = Client::connect(&fixture.endpoint, client_options());
    assert!(
        matches!(
            third,
            Err(ClientError::Disconnected | ClientError::Connect(_))
        ),
        "{third:?}"
    );
    assert!(fixture.events().contains(&Event::ConnectionLimit));
    assert_eq!(
        a.input("neko", Want::BEST).unwrap().candidates[0].text,
        "猫"
    );

    // A slot that frees up can be used again.
    drop(b);
    assert!(wait_for(Duration::from_secs(10), || host.stats().open == 1));
    let c = fixture.client();
    assert_eq!(
        c.input("neko", Want::BEST).unwrap().candidates[0].text,
        "猫"
    );
}

#[test]
fn nothing_typed_or_converted_appears_in_the_event_log() {
    let fixture = Fixture::new();
    let mut options = fixture.options();
    options.late_source = Some(Arc::new(StubLateSource::new(Duration::from_millis(5))));
    let host = fixture.host_with(options);
    let (client, notified) = notifying_client(&fixture);

    client
        .configure(Setting::LateUpdates(Want::top(3)))
        .unwrap();
    client.set_left_context("himitsu-context").unwrap();
    client
        .input("nekogasakanawotaberu", Want::top(5).with_segments())
        .unwrap();
    assert!(wait_for(Duration::from_secs(20), || notified
        .load(Ordering::SeqCst)
        > 0));
    client.candidates(Want::top(5), "ネコ").unwrap();
    client.commit("猫が魚を食べる").unwrap();
    client
        .set_reading("にほんごをべんきょうする", Want::BEST)
        .unwrap();
    client.cancel().unwrap();
    // Text of the document, reconverted (protocol 4): the selection at a
    // caret and as a range, cancelled and committed.
    assert!(client.reconvert("猫が魚を食べる", 3, 3).unwrap().found);
    client.cancel().unwrap();
    assert!(client.reconvert("猫が魚を食べる", 0, 7).unwrap().found);
    client.commit("ネコが魚を食べる").unwrap();
    let _ = client.configure(Setting::RomajiTable(
        "himitsu-table-without-tab".to_string(),
    ));
    drop(client);
    assert!(wait_for(Duration::from_secs(10), || host.stats().open == 0));
    drop(host);

    let events = fixture.events();
    assert!(events.len() >= 4, "{events:?}");
    let mut log = String::new();
    for event in &events {
        log.push_str(&format!("{event}\n{event:?}\n"));
    }
    for needle in [
        "neko",
        "sakana",
        "taberu",
        "himitsu",
        "ねこ",
        "さかな",
        "たべる",
        "にほんご",
        "猫",
        "魚",
        "食べる",
        "ネコ",
        "日本語",
    ] {
        assert!(
            !log.contains(needle),
            "`{needle}` leaked into the log:\n{log}"
        );
    }
    // The log does say what happened.
    assert!(log.contains("dictionary ready"), "{log}");
    assert!(log.contains("connection 1 opened"), "{log}");
    assert!(log.contains("closed by the frontend"), "{log}");
}
