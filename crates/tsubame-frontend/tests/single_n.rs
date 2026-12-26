//! Words that end in `ん`, typed with one `n` as most people do (`syasin`),
//! through the state machine and a real host: Enter, the other keys that end
//! a composition, and a pause make the same text of them as with two.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use common::{Call, Change, Rig};
use tsubame_frontend::{HostEngine, Key, Phase, Policy};
use tsubame_ipc::client::{Client, ClientOptions};
use tsubame_ipc::inline::LinkOptions;
use tsubame_ipc::proto::EnterMode;
use tsubame_ipc::settings::PRIVATE;
use tsubame_ipc::transport::{Connection, Endpoint, Listener};

const PATIENCE: Duration = Duration::from_secs(20);

/// The default preset, with a pause no test waits for.
const NO_PAUSE: &str = "steady,burst=off,adapt=off,pause=60000";

/// The default preset, with a pause that comes soon. (Between two keys of a
/// test it may come as well, where the machine is slow; what the keys make
/// is the same.)
const PAUSE: &str = "steady,burst=off,adapt=off,pause=100";

const ALL: [EnterMode; 3] = [EnterMode::Shown, EnterMode::Convert, EnterMode::Twice];

/// A user with words that are others, or none, without their `ん`.
fn live(policy: &str, enter: EnterMode) -> Rig {
    let mut rig = Rig::new();
    for (reading, word) in [
        ("しゃしん", "写真"),
        ("しゃし", "斜視"),
        ("しゃしな", "社品"),
        ("じかん", "時間"),
    ] {
        rig.add_word(reading, word);
    }
    rig.live_on(policy, enter);
    rig
}

/// `keys` typed and the pause waited for: `text` is shown.
fn rested(keys: &str, text: &str) -> Rig {
    let mut rig = live(PAUSE, EnterMode::Twice);
    rig.type_keys(keys);
    assert!(rig.poll_until_shown(text, PATIENCE), "{}", rig.typing());
    rig
}

fn client(rig: &Rig) -> Client {
    let options = ClientOptions {
        call_timeout: PATIENCE,
        connect_timeout: PATIENCE,
        ..ClientOptions::default()
    };
    Client::connect(rig.engine.inner.link().endpoint(), options).expect("the host is there")
}

/// The texts the host has in its input history: what was committed, and its
/// words.
fn history(rig: &Rig) -> Vec<String> {
    let mut texts: Vec<String> = client(rig)
        .history_entries("")
        .unwrap()
        .into_iter()
        .map(|entry| format!("{}/{}", entry.reading, entry.text))
        .collect();
    texts.sort();
    texts
}

/// The input history after `猫が写真` typed with two `n`.
const REMEMBERED: [&str; 3] = ["しゃしん/写真", "ねこが/猫が", "ねこがしゃしん/猫が写真"];

fn nothing_kept(rig: &mut Rig) {
    assert_eq!(history(rig), [""; 0], "{}", rig.document);
    assert_eq!(rig.lessons(), 0, "{}", rig.document);
}

/// Presses Enter until the text is committed; how often that was.
fn enter(rig: &mut Rig) -> usize {
    for times in 1..=2 {
        rig.key(Key::Enter);
        if rig.machine.phase() == Phase::Idle {
            return times;
        }
    }
    panic!("two Enters do not commit: {}", rig.typing());
}

/// Right after the last key. With `shown` the text on screen is committed,
/// as always; the others convert the whole word first.
#[test]
fn enter_converts_the_whole_word() {
    for (mode, committed, enters) in [
        (EnterMode::Shown, "猫がしゃしん", 1),
        (EnterMode::Convert, "猫が写真", 1),
        (EnterMode::Twice, "猫が写真", 2),
    ] {
        for keys in ["nekogasyasin", "nekogasyasinn"] {
            let mut rig = live(NO_PAUSE, mode);
            rig.type_keys(keys);
            assert_eq!(enter(&mut rig), enters, "{keys} {mode:?}");
            assert_eq!(rig.document, committed, "{keys} {mode:?}");
            // Accepted, which teaches nothing; remembered where it is what
            // the reading is converted to.
            assert_eq!(rig.lessons(), 0, "{keys} {mode:?}");
            let kept: &[&str] = match mode {
                EnterMode::Shown => &[],
                _ => &REMEMBERED,
            };
            assert_eq!(history(&rig), kept, "{keys} {mode:?}");
        }
    }
    // The first of the two Enters shows it.
    let mut rig = live(NO_PAUSE, EnterMode::Twice);
    rig.type_keys("nekogasyasin");
    assert_eq!(rig.typing(), "猫がしゃしn^");
    rig.key(Key::Enter);
    assert_eq!(rig.document, "");
    assert_eq!(rig.typing(), "猫が写真^");
}

/// Everything is converted at once, and Enter still finds the whole word.
#[test]
fn enter_converts_the_whole_word_when_all_is_converted_at_once() {
    for mode in [EnterMode::Convert, EnterMode::Twice] {
        let mut rig = live("eager,burst=off,adapt=off,pause=60000", mode);
        rig.type_keys("syasin");
        assert_eq!(rig.typing(), "斜視n^");
        enter(&mut rig);
        assert_eq!(rig.document, "写真", "{mode:?}");
        assert_eq!(history(&rig), ["しゃしん/写真"], "{mode:?}");
    }
    // `shown` takes what is on screen. It is not how the reading is
    // converted, and is not remembered.
    let mut rig = live("eager,burst=off,adapt=off,pause=60000", EnterMode::Shown);
    rig.type_keys("syasin");
    enter(&mut rig);
    assert_eq!(rig.document, "斜視ん");
    nothing_kept(&mut rig);
}

/// Keys pressed while the word still waits in kana, long before the pause.
#[test]
fn keys_while_the_word_waits_in_kana() {
    let waiting = || {
        let mut rig = live(NO_PAUSE, EnterMode::Twice);
        rig.type_keys("nekogasyasin");
        assert_eq!(rig.typing(), "猫がしゃしn^");
        rig
    };
    let mut rig = waiting();
    rig.key(Key::Space);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "猫が写真");

    for (key, mark) in [('.', '。'), (',', '、')] {
        let mut rig = waiting();
        rig.key(Key::Char(key));
        assert_eq!(rig.typing(), format!("猫が写真{mark}^"));
        enter(&mut rig);
        assert_eq!(rig.document, format!("猫が写真{mark}"));
        assert!(!history(&rig).is_empty());
    }

    for (key, text) in [
        (Key::Hiragana, "ねこがしゃしん"),
        (Key::Katakana, "ネコガシャシン"),
        (Key::HalfAlphanumeric, "nekogasyasin"),
    ] {
        let mut rig = waiting();
        rig.key(key);
        rig.key(Key::Enter);
        assert_eq!(rig.document, text, "{key:?}");
    }

    // The focus leaves: what is on screen, and nothing else.
    let mut rig = waiting();
    let out = rig.machine.finish(&mut rig.engine);
    assert_eq!(out.commit.as_deref(), Some("猫がしゃしん"));
    nothing_kept(&mut rig);
}

/// The pause showed the word converted, `ん` and all: what each key makes
/// of it.
#[test]
fn keys_after_the_pause() {
    for mode in ALL {
        let mut rig = live(PAUSE, mode);
        rig.type_keys("nekogasyasin");
        assert!(rig.poll_until_shown("猫が写真", PATIENCE));
        // Nothing is left to convert: the first Enter commits.
        assert_eq!(enter(&mut rig), 1, "{mode:?}");
        assert_eq!(rig.document, "猫が写真", "{mode:?}");
        assert_eq!(history(&rig), REMEMBERED, "{mode:?}");
        assert_eq!(rig.lessons(), 0, "{mode:?}");
    }
    let after = |keys: &[Key]| {
        let mut rig = rested("nekogasyasin", "猫が写真");
        for key in keys {
            rig.key(*key);
        }
        rig
    };
    let rest = |rig: &mut Rig, text: &str| {
        assert!(rig.poll_until_shown(text, PATIENCE), "{}", rig.typing());
    };

    // Backspace takes the `n` away, and only that.
    let mut rig = after(&[Key::Backspace]);
    rest(&mut rig, "猫が斜視");
    rig.key(Key::Backspace);
    rig.type_keys("si");
    rest(&mut rig, "猫が斜視");

    // A vowel or a `y` makes another kana of it.
    let mut rig = after(&[Key::Char('a')]);
    rest(&mut rig, "猫が社品");
    let mut rig = after(&[Key::Char('y'), Key::Char('a')]);
    rig.key(Key::Hiragana);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこがしゃしにゃ");

    // Another `n` or an apostrophe ends the `ん` that is there: it does not
    // become two, and the text stays as it is.
    for key in ['n', '\''] {
        let mut rig = after(&[Key::Char(key)]);
        assert_eq!(rig.typing(), "猫が写真^", "{key}");
        rig.type_keys("nekoga");
        rest(&mut rig, "猫が写真猫が");
        enter(&mut rig);
        assert_eq!(rig.document, "猫が写真猫が", "{key}");
    }

    let mut rig = after(&[Key::Char('.')]);
    assert_eq!(rig.typing(), "猫が写真。^");
    enter(&mut rig);
    assert_eq!(rig.document, "猫が写真。");

    let mut rig = after(&[Key::Space]);
    assert_eq!(rig.machine.phase(), Phase::Converting);
    // Back from the candidates, the next vowel is one of its own.
    rig.key(Key::Escape);
    rig.type_keys("a");
    rig.key(Key::Hiragana);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこがしゃしんあ");

    // The caret goes before the `ん`.
    let mut rig = after(&[Key::Left]);
    assert_eq!(rig.typing(), "猫がしゃし^ん");
    rig.type_keys("ne");
    rig.key(Key::Hiragana);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "ねこがしゃしねん");

    // The focus leaves: what is on screen.
    let mut rig = after(&[]);
    let out = rig.machine.finish(&mut rig.engine);
    assert_eq!(out.commit.as_deref(), Some("猫が写真"));
    assert_eq!(history(&rig), REMEMBERED);
}

/// F9 and F10 give the keys back as they were typed, whichever of them came
/// before the pause and which after.
#[test]
fn the_keys_are_remembered_across_the_pause() {
    for (keys, more, typed) in [
        ("nekogasyasin", "", "nekogasyasin"),
        ("nekogasyasin", "n", "nekogasyasinn"),
        ("nekogasyasin", "'", "nekogasyasin'"),
        ("nekogasyasin", "a", "nekogasyasina"),
        ("nekogasyasin", "ya", "nekogasyasinya"),
        ("nekogasyasin", "ka", "nekogasyasinka"),
        ("nekogasyasin", "nna", "nekogasyasinnna"),
    ] {
        let mut rig = rested(keys, "猫が写真");
        rig.type_keys(more);
        rig.key(Key::HalfAlphanumeric);
        rig.key(Key::Enter);
        assert_eq!(rig.document, typed);
    }
    // Deleted, it is gone.
    let mut rig = rested("nekogasyasin", "猫が写真");
    rig.key(Key::Backspace);
    rig.key(Key::HalfAlphanumeric);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "nekogasyasi");
}

/// The pause ends at the moment the next key comes: whichever the host
/// takes first, the reading is what the keys say.
#[test]
fn the_pause_and_the_next_key_at_once() {
    // An `n` waits half as long again as the pause.
    let pause = Duration::from_millis(150);
    for (key, reading) in [('a', "しゃしな"), ('n', "しゃしん"), ('k', "しゃしんk")] {
        for off in [-6i64, -3, -1, 0, 1, 3, 6] {
            let mut rig = live(PAUSE, EnterMode::Twice);
            rig.type_keys("syasin");
            let millis = u64::try_from(pause.as_millis() as i64 + off).unwrap();
            thread::sleep(Duration::from_millis(millis));
            // Now and then the machine looks for what was pushed, as the
            // platform's timer has it do.
            if off % 2 == 0 {
                rig.tick();
            }
            rig.key(Key::Char(key));
            for _ in 0..5 {
                rig.tick();
                thread::sleep(Duration::from_millis(1));
            }
            rig.key(Key::Hiragana);
            rig.key(Key::Enter);
            assert_eq!(rig.document, reading, "{key} {off}");
        }
    }
}

/// After the first of two Enters the user types on: the `n` is taken for
/// what the next key makes of it, and the next Enter is a first one again.
#[test]
fn typing_on_after_the_first_enter() {
    for (more, whole) in [
        ("a", "社品"),
        ("ganeko", "写真が猫"),
        ("nganeko", "写真が猫"),
    ] {
        let mut rig = live(NO_PAUSE, EnterMode::Twice);
        rig.type_keys("syasin");
        rig.key(Key::Enter);
        assert_eq!(rig.typing(), "写真^");
        rig.type_keys(more);
        assert_eq!(rig.document, "", "{more}");
        assert_eq!(enter(&mut rig), 2, "{more}");
        assert_eq!(rig.document, whole, "{more}");
    }
    // Backspace.
    let mut rig = live(NO_PAUSE, EnterMode::Twice);
    rig.type_keys("syasin");
    rig.key(Key::Enter);
    rig.key(Key::Backspace);
    assert_eq!(rig.typing(), "しゃし^");
}

/// The `n` typed with the caret in the middle of the text.
#[test]
fn an_n_typed_in_the_middle_of_the_text() {
    for (mode, committed) in [
        (EnterMode::Shown, "斜視んが猫"),
        (EnterMode::Convert, "写真が猫"),
        (EnterMode::Twice, "写真が猫"),
    ] {
        let mut rig = live(NO_PAUSE, mode);
        rig.type_keys("syasiganeko");
        for _ in 0..3 {
            rig.key(Key::Left);
        }
        rig.type_keys("n");
        assert_eq!(rig.typing(), "斜視n^が猫");
        if mode == EnterMode::Twice {
            rig.key(Key::Enter);
            // The caret stays where it was, after the `ん`.
            assert_eq!(rig.typing(), "写真^が猫");
        }
        enter(&mut rig);
        assert_eq!(rig.document, committed, "{mode:?}");
        assert_eq!(rig.lessons(), 0, "{mode:?}");
    }
    // After a pause, the next key goes on from there.
    let mut rig = live(PAUSE, EnterMode::Twice);
    rig.type_keys("syasiganeko");
    for _ in 0..3 {
        rig.key(Key::Left);
    }
    rig.type_keys("n");
    assert!(rig.poll_until_shown("写真が猫", PATIENCE));
    rig.type_keys("a");
    assert!(rig.poll_until_shown("社品が猫", PATIENCE));
    rig.key(Key::Backspace);
    rig.key(Key::Hiragana);
    rig.key(Key::Enter);
    assert_eq!(rig.document, "しゃしがねこ");
}

/// Private mode and fields that keep nothing: the same text, and no trace
/// of it. A password field composes nothing.
#[test]
fn nothing_is_kept_where_nothing_should_be() {
    for rest in [false, true] {
        for field in [false, true] {
            let mut rig = live(if rest { PAUSE } else { NO_PAUSE }, EnterMode::Twice);
            if field {
                rig.machine.enter(Policy::Private, &mut rig.engine);
            } else {
                rig.set_setting(PRIVATE, "on");
            }
            rig.type_keys("syasin");
            if rest {
                assert!(rig.poll_until_shown("写真", PATIENCE));
            }
            enter(&mut rig);
            assert_eq!(rig.document, "写真");
            nothing_kept(&mut rig);
        }
    }
    let mut rig = live(NO_PAUSE, EnterMode::Twice);
    rig.machine.enter(Policy::Disabled, &mut rig.engine);
    rig.take_calls();
    rig.type_keys("syasin");
    assert_eq!(rig.document, "syasin");
    assert_eq!(rig.take_calls(), []);
    nothing_kept(&mut rig);

    // Private mode switched on while the word waits.
    let mut rig = live(NO_PAUSE, EnterMode::Twice);
    rig.type_keys("syasin");
    rig.set_setting(PRIVATE, "on");
    enter(&mut rig);
    assert_eq!(rig.document, "写真");
    nothing_kept(&mut rig);
}

/// A long number is kept nowhere, also before a word like this.
#[test]
fn a_long_number_before_the_word_is_not_kept() {
    for keys in ["090123456syasin", "090123456syasinn"] {
        let mut rig = live(NO_PAUSE, EnterMode::Convert);
        rig.type_keys(keys);
        enter(&mut rig);
        assert_eq!(rig.document, "０９０１２３４５６写真");
        assert_eq!(history(&rig), ["しゃしん/写真"], "{keys}");
    }
}

/// The host is gone when Enter is pressed, before the pause or after it:
/// what is on screen is committed, and no answer is waited for.
#[test]
fn enter_without_a_host_commits_what_is_shown() {
    for mode in ALL {
        for (policy, shown) in [(NO_PAUSE, "しゃしん"), (PAUSE, "写真")] {
            for dies in [false, true] {
                let mut rig = live(policy, mode);
                rig.type_keys("syasin");
                if policy == PAUSE {
                    assert!(rig.poll_until_shown("写真", PATIENCE));
                }
                if dies {
                    rig.kill_host();
                } else {
                    rig.engine.down = true;
                }
                assert_eq!(enter(&mut rig), 1, "{mode:?}");
                assert_eq!(rig.engine.inner.link().stalls(), 0, "{mode:?}");
                assert_eq!(rig.document, shown, "{mode:?}");
            }
        }
    }
    // The next keys after the pause are typed on without it.
    let mut rig = rested("syasin", "写真");
    rig.kill_host();
    rig.type_keys("ga");
    enter(&mut rig);
    assert_eq!(rig.document, "しゃしんga");
}

/// Passes everything between a frontend and the host on, until it is told to
/// hold it back: the host is there and does not answer.
struct SlowHost {
    endpoint: Endpoint,
    held: Arc<AtomicBool>,
}

impl SlowHost {
    fn before(host: Endpoint) -> SlowHost {
        let name = format!("{}s", host.instance().expect("the rig's name"));
        let endpoint = host.clone().with_instance(&name).unwrap();
        let listener = Listener::bind(&endpoint).unwrap();
        let held = Arc::new(AtomicBool::new(false));
        let hold = Arc::clone(&held);
        thread::spawn(move || {
            while let Ok(frontend) = listener.accept() {
                let frontend = Arc::new(frontend);
                let host = Arc::new(Connection::connect(&host, PATIENCE).unwrap());
                let ways = [
                    (Arc::clone(&frontend), Arc::clone(&host)),
                    (Arc::clone(&host), Arc::clone(&frontend)),
                ];
                for (from, to) in ways {
                    let hold = Arc::clone(&hold);
                    thread::spawn(move || {
                        let mut buffer = [0u8; 4096];
                        while let Ok(read @ 1..) = from.read(&mut buffer, None) {
                            while hold.load(Ordering::SeqCst) {
                                thread::sleep(Duration::from_millis(5));
                            }
                            if to.write_all(&buffer[..read], PATIENCE).is_err() {
                                break;
                            }
                        }
                        from.shutdown();
                        to.shutdown();
                    });
                }
            }
        });
        SlowHost { endpoint, held }
    }
}

/// The host does not answer Enter in time: what is on screen is committed
/// after one wait, no second one, and nothing is learned from it when the
/// host gets to it later.
#[test]
fn enter_waits_for_a_slow_host_once() {
    for mode in [EnterMode::Convert, EnterMode::Twice] {
        let mut rig = live(NO_PAUSE, mode);
        let direct = client(&rig);
        let slow = SlowHost::before(rig.engine.inner.link().endpoint().clone());
        let mut options = LinkOptions::new(slow.endpoint.clone());
        options.client.call_timeout = PATIENCE;
        options.client.connect_timeout = PATIENCE;
        options.probation_timeout = PATIENCE;
        // As in an application, where the next try comes much later than
        // the next key: here, after the test.
        options.stall_min = PATIENCE * 60;
        options.stall_max = PATIENCE * 60;
        options.retry_min = Duration::from_millis(1);
        options.retry_max = Duration::from_millis(4);
        rig.engine.inner = HostEngine::new(options);
        rig.machine.enter(Policy::Normal, &mut rig.engine);
        rig.type_keys("syasin");
        assert_eq!(rig.typing(), "しゃしn^");
        assert!(rig.machine.is_live());

        // The link counts the waits that ran out. No clock is read: how long
        // each takes is the link's, and the runner's, affair.
        let waits = |rig: &Rig| rig.engine.inner.link().stalls();
        assert_eq!(waits(&rig), 0);
        slow.held.store(true, Ordering::SeqCst);
        let link = rig.engine.inner.link_mut();
        let connection = link.client().expect("connected");
        connection.set_call_timeout(Duration::from_millis(200));
        assert_eq!(enter(&mut rig), 1, "{mode:?}");
        assert_eq!(rig.document, "しゃしん", "{mode:?}");
        assert_eq!(waits(&rig), 1, "{mode:?}");

        // The keys after it are not lost, and wait for nothing.
        rig.type_keys("ga");
        assert_eq!(waits(&rig), 1, "{mode:?}");
        slow.held.store(false, Ordering::SeqCst);
        rig.key(Key::Enter);
        assert_eq!(rig.document, "しゃしんga", "{mode:?}");
        assert_eq!(direct.user_data().unwrap().lessons, 0, "{mode:?}");
    }
}

/// The frontend asks the host nothing it did not ask before: one flush for
/// an Enter, one edit for a key.
#[test]
fn enter_costs_one_question() {
    let mut rig = live(NO_PAUSE, EnterMode::Convert);
    rig.type_keys("syasin");
    rig.take_calls();
    rig.key(Key::Enter);
    assert_eq!(
        rig.take_calls(),
        [Call::Edit(Change::Flush), Call::Commit("写真".to_string())]
    );
}

/// Keys that are no kana are committed as they are shown, as ever.
#[test]
fn other_unfinished_keys_stay_as_typed() {
    for (keys, shown, whole) in [
        ("syasik", "しゃしk", "斜視k"),
        ("syasiky", "しゃしky", "斜視ky"),
        ("syasis", "しゃしs", "斜視s"),
        ("syasiny", "しゃしny", "斜視ny"),
    ] {
        for mode in ALL {
            let mut rig = live(NO_PAUSE, mode);
            rig.type_keys(keys);
            enter(&mut rig);
            let committed = if mode == EnterMode::Shown {
                shown
            } else {
                whole
            };
            assert_eq!(rig.document, committed, "{mode:?}");
            nothing_kept(&mut rig);
        }
    }
}
