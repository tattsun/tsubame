//! What happens when the engine host is slow, absent or dies: keys never
//! wait, nothing typed is lost, and the two answers Windows gets about a
//! key always agree.

mod common;

use std::cell::RefCell;

use common::{Call, Rig};
use tsubame_frontend::machine::MAX_UNSENT_KEYS;
use tsubame_frontend::{EngineError, Failure, Key, KeyEvent, Machine, Phase, Policy};

#[test]
fn without_a_host_keys_pass_through() {
    let mut rig = Rig::without_host();
    rig.machine.enter(Policy::Normal, &mut rig.engine);
    assert!(!rig.machine.engine_available());
    rig.type_keys("neko");
    assert!(!rig.key(Key::Space).eaten);
    assert_eq!(rig.document, "neko ");
    assert_eq!(rig.preedit(), "");
    // Nothing was sent anywhere: there is nobody to send to.
    assert_eq!(rig.take_calls(), []);

    // The host appears; the next key release notices, and the key after
    // that is composed.
    rig.start_host();
    rig.wait_for_retry();
    rig.type_keys("n");
    rig.wait_for_retry();
    rig.type_keys("neko");
    assert!(rig.machine.engine_available());
    assert_eq!(rig.preedit(), "ねこ");
    assert!(rig.document.starts_with("neko n"));
}

#[test]
fn a_host_that_dies_between_compositions_costs_one_direct_key_at_most() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Enter);
    rig.kill_host();
    // The machine still believes in the engine, so the key is eaten; the
    // request fails, and the key is typed as direct input instead.
    let out = rig.key(Key::Char('g'));
    assert!(out.eaten);
    assert_eq!(out.commit.as_deref(), Some("g"));
    assert!(!rig.machine.engine_available());
    // From here keys are not eaten at all.
    assert!(!rig.key(Key::Char('a')).eaten);
    assert_eq!(rig.document, "ねこga");

    rig.start_host();
    rig.wait_for_retry();
    rig.key(Key::Modifier); // any key release asks again
    rig.type_keys("ga");
    assert_eq!(rig.preedit(), "が");
}

#[test]
fn a_host_restarted_while_the_user_paused_loses_nothing() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.key(Key::Enter);
    rig.kill_host();
    rig.start_host();
    // The connection is dead but the host is back: the first key finds
    // that out, reconnects and is composed.
    rig.type_keys("ga");
    assert_eq!(rig.preedit(), "が");
    assert_eq!(rig.document, "ねこ");
}

#[test]
fn a_host_that_dies_mid_composition_is_caught_up_when_it_returns() {
    let mut rig = Rig::new();
    rig.type_keys("ni");
    assert_eq!(rig.preedit(), "に");
    rig.kill_host();

    // Still eaten, still displayed, just not turned into kana.
    let out = rig.key(Key::Char('h'));
    assert!(out.eaten && out.changed);
    assert_eq!(rig.preedit(), "にh");
    rig.type_keys("on");
    assert_eq!(rig.preedit(), "にhon");
    assert!(!rig.machine.engine_available());
    assert_eq!(rig.machine.phase(), Phase::Composing);
    // Space cannot convert; nothing is lost by trying.
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "にhon");

    rig.start_host();
    rig.wait_for_retry();
    // The next key reaches the new host, which first gets what it missed.
    rig.take_calls();
    rig.type_keys("g");
    assert_eq!(rig.preedit(), "にほんg");
    let calls = rig.take_calls();
    assert_eq!(
        calls,
        [
            Call::SetReading("に".to_string()),
            Call::Input("hon".to_string()),
            Call::Input("g".to_string()),
        ]
    );
    rig.type_keys("o");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[日本語]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "日本語");
    assert!(rig.machine.engine_available());
}

#[test]
fn backspace_and_enter_work_without_the_host() {
    let mut rig = Rig::new();
    rig.type_keys("nek");
    rig.kill_host();
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "ね");
    rig.key(Key::Char('k'));
    rig.key(Key::Char('o'));
    assert_eq!(rig.preedit(), "ねko");
    rig.key(Key::Backspace);
    rig.key(Key::Backspace);
    assert_eq!(rig.preedit(), "ね");
    rig.key(Key::Char('n'));
    rig.key(Key::Enter);
    // A lone n at the end still counts as ん.
    assert_eq!(rig.document, "ねん");
    assert_eq!(rig.machine.phase(), Phase::Idle);

    // Deleting everything ends the composition.
    let mut rig = Rig::new();
    rig.type_keys("ne");
    rig.kill_host();
    let out = rig.key(Key::Backspace);
    assert!(out.eaten && out.changed);
    assert_eq!(rig.preedit(), "");
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.document, "");
}

#[test]
fn a_composition_that_waits_too_long_is_committed_as_it_stands() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    rig.kill_host();
    let mut typed = String::new();
    while rig.machine.phase() == Phase::Composing {
        rig.key(Key::Char('x'));
        typed.push('x');
        assert!(typed.len() <= MAX_UNSENT_KEYS + 1);
    }
    assert_eq!(typed.len(), MAX_UNSENT_KEYS + 1);
    assert_eq!(rig.document, format!("ね{typed}"));
    assert_eq!(rig.preedit(), "");
    // And then direct input.
    assert!(!rig.key(Key::Char('x')).eaten);
}

#[test]
fn a_host_that_dies_during_a_conversion() {
    let mut rig = Rig::new();
    rig.type_keys("nekoga");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]");
    rig.kill_host();
    // The list cannot be fetched; the conversion and the block of its
    // forms remain, which need no host.
    rig.key(Key::Space);
    let all = rig.all_candidates();
    assert_eq!(
        all,
        [
            "猫が",
            "ねこが",
            "ネコガ",
            "ｎｅｋｏｇａ",
            "nekoga",
            "Nekoga",
            "nekoga"
        ]
    );
    rig.key(Key::Up);
    assert_eq!(rig.preedit(), "[猫が]");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が");

    // Once the host is back, a list that could not be fetched is fetched.
    let mut rig = Rig::new();
    rig.type_keys("nekoga");
    rig.key(Key::Space);
    rig.kill_host();
    rig.key(Key::Space);
    assert_eq!(rig.page().total, 7);
    let page = rig.page();
    assert_eq!(page.items[page.selected], "ねこが");
    rig.start_host();
    rig.wait_for_retry();
    // The host's candidates come in above the block, and the selection
    // stays in it: it moves on from ねこが to the next form.
    rig.key(Key::Space);
    let page = rig.page();
    assert!(page.total > 7);
    assert_eq!(page.items[page.selected], "ネコガ");
    assert_eq!(page.label(page.selected), Some("すべてカタカナ"));
    assert_eq!(page.position, page.total - 4);
    // Escape closes the list, Escape again goes back to the kana, which
    // the new host has been told.
    rig.key(Key::Escape);
    rig.key(Key::Escape);
    rig.type_keys("sakana");
    rig.key(Key::Space);
    assert_eq!(rig.preedit(), "[猫が]|魚");
}

thread_local! {
    static FAILURES: RefCell<Vec<Failure>> = const { RefCell::new(Vec::new()) };
}

#[test]
fn every_failed_request_is_told_with_why() {
    let mut rig = Rig::new();
    rig.engine
        .inner
        .on_failure(|failure| FAILURES.with(|failures| failures.borrow_mut().push(failure)));
    let failures = || FAILURES.with(|failures| failures.take());
    rig.type_keys("nekoga");
    rig.key(Key::Space);
    assert_eq!(failures(), []);
    // The connection breaks under the request for the list; after that
    // there is none to send anything on until the link connects again.
    rig.kill_host();
    rig.key(Key::Space);
    rig.key(Key::Space);
    let seen = failures();
    assert_eq!(seen.first(), Some(&Failure::Disconnected), "{seen:?}");
    assert!(
        seen.iter()
            .all(|failure| matches!(failure, Failure::Disconnected | Failure::NotConnected)),
        "{seen:?}"
    );
    // The conversion is still there, with the list the machine had.
    assert_eq!(rig.machine.phase(), Phase::Converting);
}

#[test]
fn a_host_that_is_still_loading_its_dictionary() {
    let mut rig = Rig::new();
    // A host that warms up refuses every request that needs the engine.
    rig.engine.down = true;
    let out = rig.key(Key::Char('n'));
    assert!(out.eaten);
    assert_eq!(rig.document, "n", "typed as direct input");
    assert!(!rig.key(Key::Char('e')).eaten);
    // Ready a moment later: a key release finds out, and typing works.
    rig.engine.down = false;
    rig.key(Key::Modifier);
    rig.type_keys("neko");
    assert_eq!(rig.preedit(), "ねこ");
    assert_eq!(rig.document, "ne");
}

#[test]
fn one_failed_request_is_retried_on_the_spot() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    rig.take_calls();
    rig.engine.fail_next = Some(EngineError::Unavailable);
    rig.key(Key::Char('k'));
    assert_eq!(rig.preedit(), "ねk");
    assert!(rig.machine.engine_available());
    // The failed request, then the composition again and the key.
    assert_eq!(
        rig.take_calls(),
        [
            Call::Input("k".to_string()),
            Call::SetReading("ね".to_string()),
            Call::Input("k".to_string()),
        ]
    );
}

#[test]
fn a_request_the_host_refuses_changes_nothing() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    rig.engine.fail_next = Some(EngineError::Refused);
    let out = rig.key(Key::Char('k'));
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.preedit(), "ね");
    // Phrases refused: the best conversion as one phrase instead.
    rig.take_calls();
    rig.engine.fail_next = Some(EngineError::Refused);
    rig.key(Key::Space);
    assert_eq!(rig.take_calls(), [Call::Phrases(vec![]), Call::Candidates]);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    assert_eq!(rig.machine.preedit().unwrap().spans.len(), 1);
    rig.key(Key::Escape);
    // The very first key of a composition, refused: no composition.
    rig.key(Key::Escape);
    rig.take_calls();
    rig.engine.fail_next = Some(EngineError::Refused);
    let out = rig.key(Key::Char('k'));
    assert!(out.eaten && !out.changed);
    assert_eq!(rig.machine.phase(), Phase::Idle);
    assert_eq!(rig.document, "");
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

fn random_event(rng: &mut Rng) -> KeyEvent {
    const LETTERS: &[u8] = b"aiueoknstgbrmywhz,.-12390NXW?!(";
    const KEYS: &[Key] = &[
        Key::Space,
        Key::Space,
        Key::Enter,
        Key::Escape,
        Key::Backspace,
        Key::Backspace,
        Key::Tab,
        Key::Delete,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::PageUp,
        Key::PageDown,
        Key::Home,
        Key::End,
        Key::Convert,
        Key::NonConvert,
        Key::Hiragana,
        Key::Katakana,
        Key::HalfKatakana,
        Key::FullAlphanumeric,
        Key::HalfAlphanumeric,
        Key::ToggleMode,
        Key::ModeOn,
        Key::ModeOff,
        Key::Modifier,
        Key::Other,
    ];
    if rng.below(40) == 0 {
        // Often enough to follow an Enter now and then.
        return KeyEvent {
            ctrl: true,
            ..KeyEvent::plain(Key::Backspace)
        };
    }
    let key = if rng.below(10) < 6 {
        Key::Char(LETTERS[rng.below(LETTERS.len() as u64) as usize] as char)
    } else {
        KEYS[rng.below(KEYS.len() as u64) as usize]
    };
    // What a key would type in kana input, the sound marks included; the
    // machine uses it only when it is in kana input (Alt with ModeOn
    // switches that, now and then).
    const KANA: &[char] = &['か', 'は', 'う', 'ね', 'こ', 'ろ', 'ー', '゛', '゜', 'ぁ'];
    let kana = match key {
        Key::Char(_) if rng.below(3) == 0 => Some(KANA[rng.below(KANA.len() as u64) as usize]),
        _ => None,
    };
    KeyEvent {
        key,
        shift: rng.below(8) == 0,
        ctrl: rng.below(16) == 0,
        alt: rng.below(24) == 0,
        kana,
    }
}

/// Random keys, a host that comes and goes, focus changes, compositions
/// ended from outside and updates pushed at any moment. `Rig::press`
/// checks on every key that the test and the key agree, that a key that
/// was not eaten did nothing, and that the display is well formed; here,
/// that an update changes the display only where the machine said it was
/// waiting for one.
#[test]
fn random_typing_with_a_host_that_comes_and_goes() {
    for seed in 1..=16u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // Every fourth run against a host that pushes updates of its own,
        // every fifth against one that speaks version 1.
        let mut rig = if seed % 4 == 0 {
            Rig::with_updates(std::time::Duration::ZERO)
        } else {
            Rig::new()
        };
        rig.engine.version_1 = seed % 5 == 0;
        rig.engine.padding = (seed % 3) as usize * 7;
        for _ in 0..600 {
            match rng.below(100) {
                7..=9 => {
                    // An update for the reading as it is, with words that
                    // may or may not be a split of it.
                    let reading = "ねこがさかなをたべる";
                    let cut = rng.below(4) as usize * 3;
                    let (left, right) = reading.split_at(cut.min(reading.len()));
                    rig.push_update(&[(left, "更"), (right, "新")]);
                    if rng.below(3) == 0 {
                        rig.push_update(&[]);
                    }
                }
                10..=17 => {
                    let waiting = rig.machine.wants_poll();
                    let before = (rig.machine.preedit(), rig.machine.candidates());
                    let phase = rig.machine.phase();
                    let out = rig.machine.poll(&mut rig.engine);
                    assert!(!out.eaten && out.commit.is_none() && !out.mode_changed);
                    assert_eq!(rig.machine.phase(), phase);
                    if !waiting {
                        assert!(!out.changed, "an update nobody waited for was applied");
                    }
                    if !out.changed {
                        assert_eq!(before, (rig.machine.preedit(), rig.machine.candidates()));
                    }
                    rig.check_display();
                }
                0..=2 => rig.engine.down = !rig.engine.down,
                3 => {
                    rig.engine.fail_next = Some(if rng.below(2) == 0 {
                        EngineError::Unavailable
                    } else {
                        EngineError::Refused
                    });
                }
                4 => {
                    // The application ends the composition: what is on
                    // screen stays in the document.
                    let shown = rig.machine.preedit().map(|p| p.text()).unwrap_or_default();
                    let out = rig.machine.composition_terminated(&mut rig.engine);
                    assert_eq!(out.commit, None);
                    rig.document.push_str(&shown);
                    rig.check_display();
                    assert_eq!(rig.machine.phase(), Phase::Idle);
                }
                5 => {
                    let out = rig.machine.finish(&mut rig.engine);
                    rig.apply(&out);
                    let policy = match rng.below(4) {
                        0 => Policy::Disabled,
                        1 => Policy::Private,
                        _ => Policy::Normal,
                    };
                    let out = rig.machine.enter(policy, &mut rig.engine);
                    assert_eq!(out.commit, None);
                    rig.check_display();
                }
                6 => {
                    let open = rng.below(2) == 0;
                    let out = rig.machine.set_open(open, &mut rig.engine);
                    rig.apply(&out);
                    assert_eq!(rig.machine.is_open(), open);
                    rig.check_display();
                }
                _ => {
                    let event = random_event(&mut rng);
                    rig.press(event);
                }
            }
            // The composition does not grow without limit, whatever
            // happened.
            if let Some(preedit) = rig.machine.preedit() {
                assert!(preedit.text().chars().count() < 4096);
            }
        }
        let out = rig.machine.finish(&mut rig.engine);
        rig.apply(&out);
        assert_eq!(rig.machine.phase(), Phase::Idle);
        assert!(rig.machine.preedit().is_none() && rig.machine.candidates().is_none());
    }
}

/// In a secure field the machine must be inert whatever is thrown at it.
#[test]
fn random_typing_in_a_secure_field_reaches_nobody() {
    let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
    let mut rig = Rig::new();
    rig.machine.enter(Policy::Disabled, &mut rig.engine);
    rig.engine.calls.clear();
    rig.engine.questions = 0;
    for _ in 0..500 {
        let event = random_event(&mut rng);
        let out = rig.press(event);
        assert!(!out.eaten);
    }
    assert_eq!(rig.take_calls(), []);
    assert_eq!(rig.engine.questions, 0);
    assert!(rig.machine.preedit().is_none());
}

#[test]
fn a_machine_starts_without_assuming_an_engine() {
    let machine = Machine::new(true);
    assert!(!machine.engine_available());
    assert!(!machine.would_eat(&KeyEvent::plain(Key::Char('a'))));
    // The mode keys are its own from the start.
    assert!(machine.would_eat(&KeyEvent::plain(Key::ToggleMode)));
    assert!(Machine::new(false).would_eat(&KeyEvent::plain(Key::ModeOn)));
}
