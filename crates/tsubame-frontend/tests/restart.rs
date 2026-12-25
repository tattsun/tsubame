//! Typing while the engine host restarts: what is typed before and during
//! the restart ends up as kana in the composition, in order, whatever
//! point of the reconnection each key arrives at.
//!
//! The link of these machines asks for a host to be started when it finds
//! none, as the text service's does; the test starts it when it wants
//! (`Rig::restarting`). The points of a restart, in order:
//!
//! 1. the host is dead and nobody has noticed: the next request fails;
//! 2. the death is known, a start was asked for, nothing listens yet;
//! 3. a host listens and is still loading its dictionary (held by the
//!    test);
//! 4. the host can convert, and the machine has not asked it anything yet;
//! 5. the machine is caught up with it.

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Call, Rig};
use tsubame_frontend::{Key, KeyEvent, Phase, Policy};

const PATIENCE: Duration = Duration::from_secs(20);

#[test]
fn every_key_typed_while_the_host_restarts_ends_up_as_kana_in_order() {
    let mut rig = Rig::restarting();
    rig.type_keys("ne");
    assert_eq!(rig.preedit(), "ね");
    rig.kill_host();

    // 1. The key finds the connection dead; a new host is asked for, and
    //    the key stays in the composition.
    let out = rig.key(Key::Char('k'));
    assert!(out.eaten && out.commit.is_none());
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
    assert_eq!(rig.preedit(), "ねk");
    assert!(rig.machine.wants_poll());

    // 2. Nothing listens yet.
    rig.wait_for_retry();
    rig.key(Key::Char('o'));
    assert_eq!(rig.preedit(), "ねko");
    assert!(!rig.tick().changed);

    // 3. A host listens and is loading: it is connected to, and refuses.
    rig.start_host_held();
    rig.wait_for_retry();
    rig.key(Key::Char('g'));
    assert_eq!(rig.preedit(), "ねkog");
    for _ in 0..5 {
        assert!(!rig.tick().changed);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(rig.machine.wants_poll());

    // 4. It can convert. Without a key, the timer gives it what it missed
    //    and the composition shows kana.
    rig.release_host();
    rig.take_calls();
    assert!(rig.tick_until_done(PATIENCE));
    assert_eq!(rig.preedit(), "ねこg");
    assert_eq!(
        rig.take_calls(),
        [
            Call::SetReading("ね".to_string()),
            Call::Input("kog".to_string())
        ]
    );

    // 5. Typing goes on as usual.
    rig.key(Key::Char('a'));
    assert_eq!(rig.preedit(), "ねこが");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこが");
    // The host was asked for once: the second one was found listening.
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
    assert!(!rig.machine.wants_poll());
}

#[test]
fn where_the_host_waits_for_the_first_key_that_key_is_kept_and_starts_it() {
    // Loaded and focused, and focused again: the engine is asked about,
    // and no host is asked for.
    let mut rig = Rig::starting_on_first_key();
    for _ in 0..2 {
        rig.wait_for_retry();
        rig.machine.enter(Policy::Normal, &mut rig.engine);
        assert!(!rig.machine.engine_available());
    }
    assert_eq!(rig.starts.load(Ordering::SeqCst), 0);
    assert!(!rig.machine.wants_poll());

    // The first key is eaten and kept, and the host is asked for.
    let out = rig.key(Key::Char('n'));
    assert!(out.eaten && out.commit.is_none());
    assert_eq!(rig.preedit(), "n");
    rig.wait_for_retry();
    rig.tick();
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
    rig.key(Key::Char('e'));
    assert_eq!(rig.preedit(), "ne");

    // The host comes: what was typed becomes kana, and typing goes on.
    rig.start_host();
    assert!(rig.tick_until_done(PATIENCE));
    assert_eq!(rig.preedit(), "ね");
    rig.type_keys("ko");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこ");
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
}

#[test]
fn a_key_typed_with_nothing_composed_starts_a_composition_while_a_host_is_on_its_way() {
    let mut rig = Rig::restarting();
    rig.type_keys("neko");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこ");
    rig.kill_host();

    // The key that finds the host gone is not typed into the document as
    // it is; nor are the ones after it.
    let out = rig.key(Key::Char('g'));
    assert!(out.eaten && out.commit.is_none());
    assert_eq!(rig.preedit(), "g");
    rig.key(Key::Char('a'));
    assert_eq!(rig.preedit(), "ga");
    assert_eq!(rig.document, "ねこ");
    rig.key(Key::Enter);
    assert_eq!(rig.preedit(), "ga");

    rig.start_host();
    assert!(rig.tick_until_done(PATIENCE));
    assert_eq!(rig.document, "ねこが");
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
}

#[test]
fn enter_waits_for_a_host_on_its_way_and_commits_kana() {
    let mut rig = Rig::restarting();
    rig.type_keys("ne");
    rig.kill_host();
    rig.type_keys("ko");
    assert_eq!(rig.preedit(), "ねko");

    // Enter is taken; what is on screen stays, and is not committed as
    // typed.
    let out = rig.key(Key::Enter);
    assert!(out.eaten && out.commit.is_none());
    assert_eq!(rig.preedit(), "ねko");
    assert_eq!(rig.document, "");
    assert!(rig.machine.wants_poll());

    // Still waiting while the new host loads.
    rig.start_host_held();
    rig.wait_for_retry();
    for _ in 0..5 {
        assert!(rig.tick().commit.is_none());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(rig.document, "");

    // The host can convert: the commit is made, in kana, without a key,
    // and the host hears of it.
    rig.release_host();
    rig.take_calls();
    assert!(rig.tick_until_done(PATIENCE));
    assert_eq!(rig.document, "ねこ");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(
        rig.take_calls(),
        [
            Call::SetReading("ね".to_string()),
            Call::Input("ko".to_string()),
            Call::Commit("ねこ".to_string())
        ]
    );
    // And Ctrl+Backspace can take it back as usual.
    rig.press(tsubame_frontend::KeyEvent {
        ctrl: true,
        ..tsubame_frontend::KeyEvent::plain(Key::Backspace)
    });
    assert_eq!(rig.preedit(), "ねこ");
}

#[test]
fn a_key_after_a_waiting_enter_goes_on_with_the_composition_on_screen() {
    let mut rig = Rig::restarting();
    rig.type_keys("ne");
    rig.kill_host();
    rig.type_keys("ko");
    rig.key(Key::Enter);
    // The composition is still on screen, so that is what the next keys
    // act on: the commit that was asked for is dropped.
    rig.type_keys("ga");
    assert_eq!(rig.preedit(), "ねkoga");
    rig.start_host();
    assert!(rig.tick_until_done(PATIENCE));
    assert_eq!(rig.preedit(), "ねこが");
    assert_eq!(rig.document, "");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこが");
}

#[test]
fn a_composition_with_nothing_left_to_convert_is_committed_at_once() {
    let mut rig = Rig::restarting();
    rig.type_keys("neko");
    rig.kill_host();
    // Everything on screen is kana already: nothing to wait for.
    let out = rig.key(Key::Enter);
    assert_eq!(out.commit.as_deref(), Some("ねこ"));
    assert!(!rig.machine.wants_poll());
}

/// A host that is asked for and never comes: after the grace period
/// (three seconds from the first request) the commit is made as the
/// composition stands, and typing is direct input again, as without a host.
#[test]
fn a_host_that_does_not_come_leaves_what_was_typed_as_it_stands() {
    let mut rig = Rig::restarting();
    rig.type_keys("ne");
    rig.kill_host();
    rig.type_keys("ko");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "");
    std::thread::sleep(Duration::from_millis(3100));
    rig.wait_for_retry();
    let out = rig.tick();
    assert_eq!(out.commit.as_deref(), Some("ねko"));
    assert!(!rig.machine.wants_poll());
    assert!(!rig.key(Key::Char('a')).eaten);
    assert_eq!(rig.document, "ねkoa");
}

/// A key of a Japanese keyboard in kana input: the character it types
/// without kana input, and its kana.
fn kana(key: char, kana: char) -> KeyEvent {
    KeyEvent::kana(key, kana, false)
}

/// A machine in kana input whose link asks for a host when it finds none.
fn kana_rig() -> Rig {
    let mut rig = Rig::restarting();
    rig.machine.set_kana_input(true);
    rig
}

/// In kana input the keys typed while the host is away are kana: they are
/// kept as kana (and the keys pressed, for F9 and F10), shown with a sound
/// mark joined to the kana before it as the host joins them, the host's
/// own last kana included, and given to the host as kana when it is back.
#[test]
fn kana_typed_while_the_host_restarts_are_kept_and_shown_as_kana() {
    let mut rig = kana_rig();
    rig.press(kana('t', 'か'));
    assert_eq!(rig.preedit(), "か");
    rig.kill_host();

    // 1. The mark finds the connection dead; it joins the host's か, and
    //    nothing is left for a host to make kana of.
    let out = rig.press(kana('@', '゛'));
    assert!(out.eaten && out.commit.is_none());
    assert_eq!(rig.preedit(), "が");
    assert!(!rig.machine.wants_poll());

    // 2. Nothing listens yet. A mark joins a kana typed meanwhile; one
    //    after a kana that takes none stays as it is.
    rig.wait_for_retry();
    for (key, typed) in [
        ('f', 'は'),
        ('[', '゜'),
        ('4', 'う'),
        ('@', '゛'),
        ('@', '゛'),
    ] {
        rig.press(kana(key, typed));
    }
    assert_eq!(rig.preedit(), "がぱゔ゛");
    // Backspace takes the lone mark, then ゔ whole, as the host would.
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "がぱゔ");
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "がぱ");
    rig.press(kana('u', 'な'));

    // 3. A host listens and is loading.
    rig.start_host_held();
    rig.wait_for_retry();
    rig.press(kana('i', 'に'));
    assert_eq!(rig.preedit(), "がぱなに");
    assert!(rig.machine.wants_poll());
    assert!(!rig.tick().changed);

    // 4. It can convert: it is given the kana, not the keys (が joined
    //    already, since it joins no mark to a reading it is given), and
    //    shows what was on screen.
    rig.release_host();
    rig.take_calls();
    assert!(rig.tick_until_done(PATIENCE));
    assert_eq!(rig.preedit(), "がぱなに");
    assert_eq!(
        rig.take_calls(),
        [
            Call::SetReading("が".to_string()),
            Call::Input("は゜なに".to_string())
        ]
    );

    // 5. F10 writes the keys that were pressed, the marks' included;
    //    F6 puts the kana back.
    rig.key(Key::HalfAlphanumeric);
    assert_eq!(rig.preedit(), "[t@f[ui]");
    rig.key(Key::Hiragana);
    assert_eq!(rig.preedit(), "[がぱなに]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "がぱなに");
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
}

/// Enter in kana input while a host is on its way waits for it; if none
/// comes, the composition is committed as it stands, its marks joined.
#[test]
fn kana_typed_for_a_host_that_does_not_come_are_committed_joined() {
    let mut rig = kana_rig();
    rig.kill_host();
    for (key, typed) in [('t', 'か'), ('@', '゛'), ('-', 'ほ'), ('[', '゜')] {
        rig.press(kana(key, typed));
    }
    assert_eq!(rig.preedit(), "がぽ");
    let out = rig.key(Key::Enter);
    assert!(out.eaten && out.commit.is_none());
    std::thread::sleep(Duration::from_millis(3100));
    rig.wait_for_retry();
    let out = rig.tick();
    assert_eq!(out.commit.as_deref(), Some("がぽ"));
    assert!(!rig.machine.wants_poll());
}

/// A small deterministic generator; the tests must not depend on a crate
/// for randomness.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Where the host is, for the random test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    Gone,
    Loading,
    Ready,
}

/// Words typed one after another, each with Enter, while the host dies,
/// comes back loading and becomes ready at random points: between any two
/// keys, between Enter and its commit, with or without the timer ticking
/// in between. Every word ends up in the document in kana, in order.
#[test]
fn random_restarts_while_typing_lose_no_key() {
    const WORDS: &[(&str, &str)] = &[
        ("neko", "ねこ"),
        ("inu", "いぬ"),
        ("sakana", "さかな"),
        ("hon", "ほん"),
        ("kyou", "きょう"),
        ("gakkou", "がっこう"),
        ("nihongo", "にほんご"),
    ];
    for seed in 1..=12u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut rig = Rig::restarting();
        let mut host = Host::Ready;
        let mut expected = String::new();
        for round in 0..10 {
            let (keys, kana) = WORDS[rng.below(WORDS.len() as u64) as usize];
            let keys: Vec<char> = keys.chars().chain(['\n']).collect();
            for key in keys {
                // Something happens to the host, now and then.
                if rng.below(3) == 0 {
                    host = match (host, rng.below(3)) {
                        (Host::Ready | Host::Loading, 0) => {
                            rig.kill_host();
                            Host::Gone
                        }
                        (Host::Gone, 0) => {
                            rig.start_host_held();
                            Host::Loading
                        }
                        (Host::Gone, 1) => {
                            rig.start_host();
                            Host::Ready
                        }
                        (Host::Loading, 1) => {
                            rig.release_host();
                            Host::Ready
                        }
                        (host, _) => host,
                    };
                }
                if rng.below(2) == 0 {
                    rig.wait_for_retry();
                }
                if rng.below(3) == 0 {
                    rig.tick();
                }
                match key {
                    '\n' => rig.key(Key::Enter),
                    c => rig.key(Key::Char(c)),
                };
            }
            // The host comes back, if it is not there, and the commit
            // asked for is made.
            match host {
                Host::Gone => rig.start_host(),
                Host::Loading => rig.release_host(),
                Host::Ready => {}
            }
            host = Host::Ready;
            assert!(rig.tick_until_done(PATIENCE), "seed {seed} round {round}");
            expected.push_str(kana);
            assert_eq!(
                rig.document,
                expected,
                "seed {seed} round {round}: {} left composing",
                rig.preedit()
            );
            assert_eq!(rig.machine.phase(), Phase::Idle);
        }
    }
}

/// The random restarts of the test above, in kana input, with words whose
/// sound marks are typed as keys of their own: every word ends up in the
/// document in kana, its marks joined, in order.
#[test]
fn random_restarts_while_typing_kana_lose_no_key() {
    // Keys of a Japanese keyboard and their kana, with Shift or not
    // (Shift+Z is っ), and the word they type.
    type Keys = &'static [(char, char, bool)];
    const WORDS: &[(Keys, &str)] = &[
        (
            &[
                ('t', 'か', false),
                ('@', '゛', false),
                ('Z', 'っ', true),
                ('b', 'こ', false),
                ('4', 'う', false),
            ],
            "がっこう",
        ),
        (&[(',', 'ね', false), ('b', 'こ', false)], "ねこ"),
        (
            &[('f', 'は', false), ('[', '゜', false), ('y', 'ん', false)],
            "ぱん",
        ),
        (
            &[
                ('2', 'ふ', false),
                ('@', '゛', false),
                ('s', 'と', false),
                ('@', '゛', false),
                ('4', 'う', false),
            ],
            "ぶどう",
        ),
        (
            &[
                ('w', 'て', false),
                ('@', '゛', false),
                ('y', 'ん', false),
                ('0', 'わ', false),
            ],
            "でんわ",
        ),
    ];
    for seed in 1..=12u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut rig = kana_rig();
        let mut host = Host::Ready;
        let mut expected = String::new();
        for round in 0..8 {
            let (keys, word) = WORDS[rng.below(WORDS.len() as u64) as usize];
            for step in 0..=keys.len() {
                if rng.below(3) == 0 {
                    host = match (host, rng.below(3)) {
                        (Host::Ready | Host::Loading, 0) => {
                            rig.kill_host();
                            Host::Gone
                        }
                        (Host::Gone, 0) => {
                            rig.start_host_held();
                            Host::Loading
                        }
                        (Host::Gone, 1) => {
                            rig.start_host();
                            Host::Ready
                        }
                        (Host::Loading, 1) => {
                            rig.release_host();
                            Host::Ready
                        }
                        (host, _) => host,
                    };
                }
                if rng.below(2) == 0 {
                    rig.wait_for_retry();
                }
                if rng.below(3) == 0 {
                    rig.tick();
                }
                match keys.get(step) {
                    Some(&(key, typed, shift)) => {
                        rig.press(KeyEvent::kana(key, typed, shift));
                    }
                    None => {
                        rig.key(Key::Enter);
                    }
                }
            }
            match host {
                Host::Gone => rig.start_host(),
                Host::Loading => rig.release_host(),
                Host::Ready => {}
            }
            host = Host::Ready;
            assert!(rig.tick_until_done(PATIENCE), "seed {seed} round {round}");
            expected.push_str(word);
            assert_eq!(
                rig.document,
                expected,
                "seed {seed} round {round}: {} left composing",
                rig.preedit()
            );
            assert_eq!(rig.machine.phase(), Phase::Idle);
        }
    }
}
