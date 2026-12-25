//! Private mode as a frontend shows and switches it, through a real host
//! that comes and goes: it is never dropped without a word.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::Rig;
use tsubame_frontend::keymap::Keymap;
use tsubame_frontend::private::{PrivateMode, Shown};
use tsubame_frontend::{HostEngine, Key, KeyEvent, Preset};
use tsubame_ipc::inline::LinkOptions;
use tsubame_ipc::logon::Logon;
use tsubame_ipc::settings::{KEYS_PRESET, PRIVATE, PRIVATE_ENDED};

const PATIENCE: Duration = Duration::from_secs(20);

const FIRST: Logon = Logon {
    id: 0x5_a3f1,
    started: 1_766_406_720,
};
const SECOND: Logon = Logon {
    id: 0x9_1111,
    ..FIRST
};

/// The file of the host's record (`tsubame_host::private`).
const RECORD: &str = tsubame_host::private::RECORD_FILE;

/// A rig whose hosts keep a record of private mode.
fn rig() -> Rig {
    let mut rig = Rig::restarting();
    rig.kill_host();
    rig.logon = Some(FIRST);
    rig.start_host();
    reconnect(&mut rig.engine.inner);
    rig.machine.set_private_mode_key(true);
    rig
}

/// Has the link find the host that is there now.
fn reconnect(engine: &mut HostEngine) {
    let deadline = Instant::now() + PATIENCE;
    while engine
        .link_mut()
        .with(Instant::now(), |client| client.status())
        .is_err()
    {
        assert!(Instant::now() < deadline, "the host is not found");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Another application of the user's, connected to the same host.
fn other_application(rig: &mut Rig) -> HostEngine {
    let endpoint = rig.engine.inner.link().endpoint().clone();
    let mut options = LinkOptions::new(endpoint);
    options.client.call_timeout = PATIENCE;
    options.client.connect_timeout = PATIENCE;
    options.probation_timeout = PATIENCE;
    options.retry_min = Duration::from_millis(1);
    options.retry_max = Duration::from_millis(4);
    let mut engine = HostEngine::new(options);
    reconnect(&mut engine);
    engine
}

/// Asks the host as the platform layer does when the settings may have
/// changed.
fn hear(private: &mut PrivateMode, engine: &mut HostEngine) {
    private.settings_changed();
    private.refresh(engine, Instant::now());
}

fn setting(rig: &mut Rig, name: &str) -> String {
    rig.engine
        .inner
        .link_mut()
        .with(Instant::now(), |client| client.setting(name))
        .unwrap()
        .value
}

fn key() -> KeyEvent {
    KeyEvent {
        ctrl: true,
        shift: true,
        ..KeyEvent::plain(Key::HalfAlphanumeric)
    }
}

#[test]
fn the_key_switches_it_with_nothing_typed_and_is_the_application_s_in_direct_input() {
    for preset in [Preset::MsIme, Preset::Atok, Preset::Kotoeri] {
        let mut rig = Rig::new();
        rig.machine.set_keymap(preset.keymap());
        // Nothing to switch here (yet): the application's.
        assert!(!rig.machine.would_eat(&key()), "{preset:?}");
        rig.machine.set_private_mode_key(true);
        assert!(rig.machine.would_eat(&key()));
        let out = rig.press(key());
        assert!(out.eaten && out.toggle_private_mode);
        assert!(!out.changed && !out.mode_changed && out.commit.is_none());

        // With something typed it does what it did, if anything: it does
        // not switch, and does not reach the application.
        rig.type_keys("neko");
        let out = rig.press(key());
        assert!(out.eaten && !out.toggle_private_mode);
        rig.key(Key::Space);
        let out = rig.press(key());
        assert!(!out.toggle_private_mode);
        rig.key(Key::Enter);

        rig.machine.set_open(false, &mut rig.engine);
        assert!(!rig.machine.would_eat(&key()));
    }
}

#[test]
fn the_user_s_table_can_move_the_key_or_take_it_away() {
    let base = Preset::MsIme.keymap();
    let (table, problems) = base.overlaid(
        "Precomposition\tCtrl Shift F10\tNone\nPrecomposition\tCtrl p\tTogglePrivateMode\n",
    );
    assert!(problems.is_empty(), "{problems:?}");
    let table: Arc<Keymap> = Arc::new(table);
    let mut rig = Rig::new();
    rig.machine.set_private_mode_key(true);
    rig.machine.set_keymap(table);
    assert!(!rig.machine.would_eat(&key()));
    let moved = KeyEvent {
        ctrl: true,
        ..KeyEvent::plain(Key::Char('p'))
    };
    assert!(rig.press(moved).toggle_private_mode);
}

/// The whole of it: switched on, the host dies while the user types, and
/// the next one is still loading when the user goes on. Private mode is
/// shown all the time, and nothing that was typed is learned.
#[test]
fn it_is_shown_and_kept_while_the_host_restarts_under_the_user_s_hands() {
    let mut rig = rig();
    let mut private = PrivateMode::new();
    assert_eq!(private.shown(), Shown::Off);
    assert!(private.switch(&mut rig.engine.inner, Instant::now(), true));
    assert_eq!(private.shown(), Shown::On);
    rig.type_keys("ne");
    rig.kill_host();

    // Nobody answers: it is shown as before, and cannot be switched.
    rig.type_keys("k");
    hear(&mut private, &mut rig.engine.inner);
    assert!(!private.switch(&mut rig.engine.inner, Instant::now(), false));
    assert_eq!(private.shown(), Shown::On);

    // A host that does not know yet says nothing about it.
    rig.start_host_held();
    rig.wait_for_retry();
    rig.type_keys("o");
    reconnect(&mut rig.engine.inner);
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::On);

    rig.release_host();
    assert!(rig.tick_until_done(PATIENCE));
    assert_eq!(rig.preedit(), "ねこ");
    rig.key(Key::Space);
    rig.key(Key::Space);
    rig.key(Key::Enter);
    assert_ne!(rig.document, "ねこ");
    private.refresh(&mut rig.engine.inner, Instant::now());
    assert_eq!(private.shown(), Shown::On);
    assert!(!private.wants_note());
    assert_eq!(rig.lessons(), 0);

    // And once more with nobody asking in between.
    rig.kill_host();
    rig.start_host();
    reconnect(&mut rig.engine.inner);
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::On);
    assert_eq!(setting(&mut rig, PRIVATE), "on");
}

/// The record is gone and the host starts without private mode. The host
/// cannot know; the application that had it on does, and says so
/// everywhere until the user has seen it.
#[test]
fn if_it_is_lost_every_application_says_so_until_the_user_has_seen_it() {
    let mut rig = rig();
    let mut private = PrivateMode::new();
    assert!(private.switch(&mut rig.engine.inner, Instant::now(), true));
    rig.kill_host();
    rig.remove_file(RECORD);
    rig.start_host();
    reconnect(&mut rig.engine.inner);
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::Ended);
    assert!(private.wants_note());

    let mut engine = other_application(&mut rig);
    let mut other = PrivateMode::new();
    hear(&mut other, &mut engine);
    assert_eq!(other.shown(), Shown::Ended);
    assert!(other.wants_note());
    // The note is shown once, wherever that is; the indicator stays.
    other.noted(&mut engine, Instant::now());
    assert!(!other.wants_note());
    hear(&mut private, &mut rig.engine.inner);
    assert!(!private.wants_note());
    assert_eq!(private.shown(), Shown::Ended);
    // Also when the host dies again.
    rig.kill_host();
    rig.start_host();
    reconnect(&mut rig.engine.inner);
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::Ended);
    assert!(!private.wants_note());
    // The menu was opened.
    private.seen(&mut rig.engine.inner, Instant::now());
    assert_eq!(private.shown(), Shown::Off);
    reconnect(&mut engine);
    hear(&mut other, &mut engine);
    assert_eq!(other.shown(), Shown::Off);
}

/// A host that keeps no user data (its folder cannot be used) does not take
/// the news: the application that knows shows it all the same.
#[test]
fn if_the_host_cannot_be_told_the_application_says_so_by_itself() {
    let mut rig = rig();
    let mut private = PrivateMode::new();
    assert!(private.switch(&mut rig.engine.inner, Instant::now(), true));
    rig.kill_host();
    rig.start_host_without_data();
    reconnect(&mut rig.engine.inner);
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::Ended);
    // Asked again, it is still not forgotten.
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::Ended);
    assert!(private.wants_note());
    private.noted(&mut rig.engine.inner, Instant::now());
    assert!(!private.wants_note());
    assert_eq!(private.shown(), Shown::Ended);
    private.seen(&mut rig.engine.inner, Instant::now());
    assert_eq!(private.shown(), Shown::Off);
}

#[test]
fn after_a_sign_out_there_is_one_note_and_the_indicator_is_as_ever() {
    let mut rig = rig();
    rig.set_setting(PRIVATE, "on");
    rig.kill_host();
    rig.logon = Some(SECOND);
    rig.start_host();
    reconnect(&mut rig.engine.inner);
    let mut private = PrivateMode::new();
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::Off);
    assert!(private.wants_note());
    // Opening the menu does not tell about it, so it is not told yet.
    private.seen(&mut rig.engine.inner, Instant::now());
    assert!(private.wants_note());
    private.noted(&mut rig.engine.inner, Instant::now());
    assert!(!private.wants_note());
    assert_eq!(setting(&mut rig, PRIVATE_ENDED), "signed-out-noted");

    let mut engine = other_application(&mut rig);
    let mut other = PrivateMode::new();
    hear(&mut other, &mut engine);
    assert!(!other.wants_note());
}

/// It was switched off in another application, and the host was replaced
/// before this one heard of it: nothing was lost, and nothing is said.
#[test]
fn switched_off_elsewhere_is_not_lost() {
    let mut rig = rig();
    let mut private = PrivateMode::new();
    assert!(private.switch(&mut rig.engine.inner, Instant::now(), true));
    rig.set_setting(PRIVATE, "off");
    rig.kill_host();
    rig.start_host();
    reconnect(&mut rig.engine.inner);
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::Off);
    assert!(!private.wants_note());
}

#[test]
fn the_host_is_asked_only_when_the_settings_may_have_changed() {
    let mut rig = rig();
    let mut private = PrivateMode::new();
    hear(&mut private, &mut rig.engine.inner);
    rig.set_setting(PRIVATE, "on");
    // Nobody said that anything changed.
    private.refresh(&mut rig.engine.inner, Instant::now());
    assert_eq!(private.shown(), Shown::Off);
    rig.set_setting(KEYS_PRESET, "atok");
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::On);
}

/// A sandboxed application is not told, and shows nothing.
// On Windows only a host that is not elevated serves the sandboxed endpoint,
// and the tests may run elevated (see `tests/sandboxed.rs` of the host).
#[cfg(unix)]
#[test]
fn a_sandboxed_application_shows_nothing() {
    let mut rig = Rig::sandboxed();
    rig.set_setting(PRIVATE, "on");
    let mut private = PrivateMode::new();
    hear(&mut private, &mut rig.engine.inner);
    assert_eq!(private.shown(), Shown::Off);
    assert!(!private.wants_note());
    assert!(!private.switch(&mut rig.engine.inner, Instant::now(), true));
}
