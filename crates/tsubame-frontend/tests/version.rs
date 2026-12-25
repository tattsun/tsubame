//! The host's version, as the text service asks it to tell whether the
//! application runs an older version than the host
//! (`HostEngine::host_version`): asked on each connection, for sandboxed
//! processes too, and never without one.

mod common;

use std::time::Duration;

use common::Rig;
use tsubame_frontend::version::is_later;

const OWN: &str = env!("CARGO_PKG_VERSION");

#[test]
fn the_host_says_its_version_which_is_this_build_s() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    assert_eq!(rig.engine.inner.host_version(), Some(OWN));
    // Kept for the connection: the same answer again.
    assert_eq!(rig.engine.inner.host_version(), Some(OWN));
    assert!(!is_later(rig.engine.inner.host_version().unwrap(), OWN));
    assert!(is_later(rig.engine.inner.host_version().unwrap(), "0.0.1"));
    // Nothing was disturbed: typing goes on.
    rig.type_keys("ko");
    assert_eq!(rig.preedit(), "ねこ");
}

#[test]
fn without_a_connection_there_is_no_version_and_a_new_host_is_asked_again() {
    let mut rig = Rig::restarting();
    rig.type_keys("ne");
    assert_eq!(rig.engine.inner.host_version(), Some(OWN));
    rig.kill_host();
    // The engine has not noticed yet, or has: either way no version
    // comes from a host that is gone, and nothing connects.
    let _ = rig.key(tsubame_frontend::Key::Char('k'));
    assert_eq!(rig.engine.inner.host_version(), None);
    rig.start_host();
    rig.wait_for_retry();
    assert!(rig.tick_until_done(Duration::from_secs(20)));
    rig.type_keys("o");
    assert_eq!(rig.engine.inner.host_version(), Some(OWN));
}

#[test]
fn no_host_no_version() {
    let mut rig = Rig::without_host();
    assert_eq!(rig.engine.inner.host_version(), None);
}

// On Windows only a host that is not elevated serves the sandboxed endpoint,
// and the tests may run elevated (see `tests/sandboxed.rs` of the host).
#[cfg(unix)]
#[test]
fn a_sandboxed_process_is_told_the_version_too() {
    let mut rig = Rig::sandboxed();
    rig.type_keys("ne");
    assert_eq!(rig.engine.inner.host_version(), Some(OWN));
}
