//! Private mode across a restart of the host (`src/private.rs`): it goes
//! on as long as the user is signed in, it never ends without saying so,
//! and nothing typed is kept before the new host knows.
//!
//! A host that dies is imitated by copying the user-data directory as it is
//! at that moment, while the host still runs: what the next host finds is
//! what the one before had written by then. (`tests/process.rs` kills a real
//! one, on Windows.) The sign-in is made up, so that this runs everywhere.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Fixture, wait_for};
use tsubame_host::event::Event;
use tsubame_host::late::{LateJob, LateSource};
use tsubame_host::private::RECORD_FILE;
use tsubame_host::{Host, HostOptions};
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::logon::Logon;
use tsubame_ipc::proto::{Chosen, EngineState, ErrorCode, Setting, UpdateSource, Want};
use tsubame_ipc::settings::{KEYS_PRESET, PRIVATE, PRIVATE_ENDED};
use tsubame_ipc::store::PrivateDir;

const WAIT: Duration = Duration::from_secs(20);

/// A sign-in, and the one after it.
const FIRST: Logon = Logon {
    id: 0x5_a3f1,
    started: 1_766_406_720,
};
const SECOND: Logon = Logon {
    id: 0x9_1111,
    ..FIRST
};

/// One user's data, which hosts come and go over.
struct User {
    fixture: Fixture,
    dir: PathBuf,
}

impl User {
    fn new() -> User {
        let fixture = Fixture::new();
        let dir = fixture.dir.join("user");
        User { fixture, dir }
    }

    /// A host in the sign-in `logon` that saves almost at once.
    fn options(&self, logon: Option<Logon>) -> HostOptions {
        let mut options = self.fixture.options();
        options.user_data.dir = Some(self.dir.clone());
        options.user_data.save_interval = Duration::from_millis(20);
        options.logon = logon;
        options
    }

    fn host(&self, logon: Logon) -> Host {
        self.fixture.host_with(self.options(Some(logon)))
    }

    /// Ends `host` as if it had been killed when this was called: whatever
    /// it writes while it stops is not there afterwards.
    fn kill(&self, host: Host) {
        let kept = self.fixture.dir.join("kept");
        copy(&self.dir, &kept);
        host.shutdown();
        std::fs::remove_dir_all(&self.dir).unwrap();
        std::fs::rename(&kept, &self.dir).unwrap();
    }

    fn client(&self) -> Client {
        self.fixture.client()
    }

    fn file(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(name)).ok()
    }

    /// The record, whose form is `src/private.rs`'s.
    fn record(&self) -> Option<String> {
        self.file(RECORD_FILE)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    fn write_record(&self, bytes: &[u8]) {
        let dir = PrivateDir::open(&self.dir).unwrap();
        dir.write(RECORD_FILE, bytes).unwrap();
    }

    /// The names of the files that hold something typed.
    fn kept(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.contains("learning") || name.contains("history"))
            .collect();
        names.sort();
        names
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        // A file that is replaced meanwhile is there under its name again.
        let _ = std::fs::copy(entry.path(), to.join(entry.file_name()));
    }
}

fn is_on(client: &Client) -> bool {
    client.setting(PRIVATE).unwrap().value == "on"
}

fn ended(client: &Client) -> String {
    client.setting(PRIVATE_ENDED).unwrap().value
}

/// Types `reading` and chooses `text` for it.
fn choose(client: &Client, reading: &str, text: &str) {
    client.set_reading(reading, Want::BEST).unwrap();
    client.commit_chosen(text, Chosen::List).unwrap();
}

/// Types something that would be learned and recorded, and checks that it
/// was not.
fn assert_keeps_nothing(client: &Client) {
    choose(client, "ねこ", "ネコ");
    choose(client, "さかな", "肴");
    let best = client.set_reading("ねこ", Want::BEST).unwrap();
    assert_eq!(best.candidates[0].text, "猫");
    client.cancel().unwrap();
    assert_eq!(client.user_data().unwrap().lessons, 0);
    assert_eq!(client.suggestion_status().unwrap().history, 0);
}

/// Types something and checks that it is learned.
fn assert_learns(user: &User, client: &Client) {
    choose(client, "ねこ", "ネコ");
    assert!(client.user_data().unwrap().lessons > 0);
    assert!(client.suggestion_status().unwrap().history > 0);
    assert!(wait_for(WAIT, || user.kept().len() == 2));
}

#[test]
fn it_goes_on_when_the_host_dies_and_ends_with_the_sign_in() {
    let user = User::new();
    let mut host = user.host(FIRST);
    let client = user.client();
    assert!(!is_on(&client));
    assert_eq!(user.record(), None, "nothing is written until it is used");
    client.set_setting(PRIVATE, "on").unwrap();

    // Again and again, and at once: the record is there before the answer.
    for _ in 0..3 {
        user.kill(host);
        host = user.host(FIRST);
        let client = user.client();
        assert!(is_on(&client), "private mode ended with the host");
        assert_eq!(ended(&client), "no");
        assert_keeps_nothing(&client);
    }
    assert_eq!(
        user.record().unwrap(),
        "on 000000000005a3f1 0000000069493a40\n",
        "the sign-in and the start of the machine, and nothing else"
    );
    assert_eq!(user.kept(), [""; 0]);

    // The user signs out: it is over, and the next host says so.
    user.kill(host);
    let host = user.host(SECOND);
    let client = user.client();
    assert!(!is_on(&client));
    assert_eq!(ended(&client), "signed-out");
    assert_learns(&user, &client);
    // Not told yet, so the host after it says so as well.
    user.kill(host);
    let host = user.host(SECOND);
    let client = user.client();
    assert_eq!((is_on(&client), &*ended(&client)), (false, "signed-out"));
    // Told in a list: only the settings are still to say it, and the next
    // host knows.
    client
        .set_setting(PRIVATE_ENDED, "signed-out-noted")
        .unwrap();
    user.kill(host);
    let host = user.host(SECOND);
    let client = user.client();
    assert_eq!(ended(&client), "signed-out-noted");
    client.set_setting(PRIVATE_ENDED, "no").unwrap();
    user.kill(host);
    let host = user.host(SECOND);
    let client = user.client();
    assert_eq!((is_on(&client), &*ended(&client)), (false, "no"));
    host.shutdown();
}

#[test]
fn a_machine_that_restarted_is_a_sign_out_whatever_the_number() {
    let user = User::new();
    let host = user.host(FIRST);
    user.client().set_setting(PRIVATE, "on").unwrap();
    user.kill(host);
    let _host = user.host(Logon {
        started: FIRST.started + 86_400,
        ..FIRST
    });
    let client = user.client();
    assert_eq!((is_on(&client), &*ended(&client)), (false, "signed-out"));
}

#[test]
fn switched_off_it_stays_off_and_nothing_is_said() {
    let user = User::new();
    let host = user.host(FIRST);
    let client = user.client();
    client.set_setting(PRIVATE, "on").unwrap();
    client.set_setting(PRIVATE, "off").unwrap();
    user.kill(host);
    let host = user.host(FIRST);
    let client = user.client();
    assert_eq!((is_on(&client), &*ended(&client)), (false, "no"));
    // An application that still had it on is told better.
    client.set_setting(PRIVATE_ENDED, "lost").unwrap();
    assert_eq!(ended(&client), "no");
    assert_learns(&user, &client);
    user.kill(host);
    let _host = user.host(SECOND);
    let client = user.client();
    assert_eq!((is_on(&client), &*ended(&client)), (false, "no"));
    // A record of a sign-in that is over goes.
    assert!(wait_for(WAIT, || user.record().is_none()));
}

/// Records the text before the caret that comes with each conversion: what
/// a commit left behind for the next one, which a language model is given.
#[derive(Default)]
struct Contexts(Mutex<Vec<String>>);

impl LateSource for Contexts {
    fn kind(&self) -> UpdateSource {
        UpdateSource::Stub
    }

    fn refine(&self, job: &mut LateJob<'_>) {
        let context = job.left_context().to_string();
        self.0.lock().unwrap().push(context);
    }
}

/// The host answers before it has read anything. What is typed then, after
/// the host before died with private mode on, is kept no more than what is
/// typed later: not even in memory, where it would be used once private
/// mode is switched off.
#[test]
fn nothing_typed_before_the_new_host_knows_is_kept() {
    let user = User::new();
    let host = user.host(FIRST);
    user.client().set_setting(PRIVATE, "on").unwrap();
    user.kill(host);

    for (logon, kept) in [(Some(FIRST), ""), (None, "ひみつ")] {
        let held = Arc::new(AtomicBool::new(true));
        let contexts = Arc::new(Contexts::default());
        let mut options = user.options(logon);
        options.late_source = Some(Arc::clone(&contexts) as Arc<dyn LateSource>);
        let gate = Arc::clone(&held);
        options.warm_up_gate = Some(Arc::new(move || {
            while gate.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }));
        let host = Host::start(options).unwrap();
        let client = user.client();
        assert_eq!(client.status().unwrap().state, EngineState::Warming);
        // Nobody is told that it is off either.
        for name in [PRIVATE, PRIVATE_ENDED] {
            assert!(matches!(
                client.setting(name),
                Err(ClientError::Host(ErrorCode::NotReady))
            ));
        }
        client.commit("ひみつ").unwrap();
        held.store(false, Ordering::SeqCst);
        assert_eq!(host.wait_until_warm(WAIT), EngineState::Ready);
        // On another connection: what this one still has is looked at below.
        let other = user.client();
        assert_eq!(is_on(&other), logon.is_some());
        if logon.is_some() {
            assert_keeps_nothing(&other);
            assert_eq!(user.kept(), [""; 0]);
        }

        other.set_setting(PRIVATE, "off").unwrap();
        client
            .configure(Setting::LateUpdates(Want::top(3)))
            .unwrap();
        client.set_reading("ねこ", Want::BEST).unwrap();
        assert!(wait_for(WAIT, || !contexts.0.lock().unwrap().is_empty()));
        assert_eq!(*contexts.0.lock().unwrap(), [kept], "{logon:?}");
        drop((client, other));
        host.shutdown();
    }
}

#[test]
fn a_damaged_record_leaves_it_on_and_the_user_can_switch_it_off() {
    let whole = "off 000000000005a3f1 0000000069493a40\n";
    for damaged in [
        &b""[..],
        b"off 000000000005a3f1 000000",
        b"off 000000000005a3f1 0000000069493a40",
        &[0; 38],
        &[0xff; 4000],
        b"nonsense\n",
    ] {
        let user = User::new();
        user.write_record(damaged);
        let host = user.host(FIRST);
        let client = user.client();
        assert!(is_on(&client), "{damaged:?}");
        assert_eq!(ended(&client), "no");
        assert_keeps_nothing(&client);
        assert!(
            user.fixture
                .events()
                .iter()
                .any(|event| matches!(event, Event::PrivateRecordDamaged))
        );
        // A whole record again, without anybody doing anything.
        assert!(wait_for(WAIT, || user
            .record()
            .is_some_and(|record| { record == whole.replace("off", "on") })));

        // Switched off as from the menu, it is off, also for the next host.
        client.set_setting(PRIVATE, "off").unwrap();
        assert!(!is_on(&client));
        assert_eq!(user.record().unwrap(), whole);
        assert_learns(&user, &client);
        user.kill(host);
        let host = user.host(FIRST);
        let client = user.client();
        assert_eq!((is_on(&client), &*ended(&client)), (false, "no"));
        // And from then on it works as if nothing had happened.
        client.set_setting(PRIVATE, "on").unwrap();
        user.kill(host);
        let _host = user.host(FIRST);
        assert!(is_on(&user.client()));
    }
}

/// The record cannot be written: private mode is on all the same, the host
/// goes on trying, and until it succeeds the next host says that private
/// mode is on or, told by an application, that it was lost.
#[test]
fn a_record_that_cannot_be_written_is_tried_again() {
    let user = User::new();
    let host = user.host(FIRST);
    let client = user.client();
    // Nothing can be written over a folder.
    let in_the_way = user.dir.join(RECORD_FILE);
    std::fs::create_dir(&in_the_way).unwrap();
    client.set_setting(PRIVATE, "on").unwrap();
    assert!(is_on(&client));
    assert_keeps_nothing(&client);
    let failed = || {
        user.fixture
            .events()
            .iter()
            .filter(|event| matches!(event, Event::UserDataSaveFailed { .. }))
            .count()
    };
    assert!(wait_for(WAIT, || failed() == 1));
    std::fs::remove_dir(&in_the_way).unwrap();
    assert!(wait_for(WAIT, || user.record().is_some()));
    user.kill(host);
    let host = user.host(FIRST);
    assert!(is_on(&user.client()));

    // The record is gone altogether: the host cannot know, but whoever had
    // private mode on does, and every application then says so.
    user.kill(host);
    std::fs::remove_file(user.dir.join(RECORD_FILE)).unwrap();
    let host = user.host(FIRST);
    let (told, other) = (user.client(), user.client());
    assert_eq!((is_on(&told), &*ended(&told)), (false, "no"));
    let before = other.setting(PRIVATE).unwrap().generation;
    told.set_setting(PRIVATE_ENDED, "lost").unwrap();
    assert_eq!(ended(&other), "lost");
    assert_ne!(other.setting(PRIVATE).unwrap().generation, before);
    // It stays until the user has seen it, whatever becomes of the host.
    user.kill(host);
    let host = user.host(FIRST);
    let client = user.client();
    assert_eq!(ended(&client), "lost");
    client.set_setting(PRIVATE_ENDED, "lost-noted").unwrap();
    user.kill(host);
    let _host = user.host(FIRST);
    let client = user.client();
    assert_eq!(ended(&client), "lost-noted");
    client.set_setting(PRIVATE, "on").unwrap();
    assert_eq!((is_on(&client), &*ended(&client)), (true, "no"));
}

/// The host answers once the record is written, not once the disk has it.
/// A host that dies in between leaves private mode on all the same.
#[test]
fn a_host_that_dies_right_after_its_answer_leaves_it_on() {
    let user = User::new();
    let mut options = user.options(Some(FIRST));
    // The thread that has the disk hold it does not come to it.
    options.user_data.save_interval = Duration::from_secs(3600);
    let host = user.fixture.host_with(options);
    let client = user.client();
    assert!(wait_for(WAIT, || client.setting(PRIVATE).is_ok()));
    client.set_setting(PRIVATE, "on").unwrap();
    user.kill(host);
    let _host = user.host(FIRST);
    let client = user.client();
    assert_eq!((is_on(&client), &*ended(&client)), (true, "no"));
    assert_keeps_nothing(&client);
}

/// Switched again and again, by two applications at once and while the
/// saving thread writes too: the record says what was asked last, and the
/// next host has it so.
#[test]
fn however_often_it_is_switched_the_record_has_the_last_word() {
    let user = User::new();
    let mut host = Some(user.host(FIRST));
    for (words, last) in [(["on", "off", "on"], true), (["off", "on", "off"], false)] {
        let client = user.client();
        for word in words {
            client.set_setting(PRIVATE, word).unwrap();
            let record = user.record().unwrap();
            assert_eq!(record.split(' ').next(), Some(word));
        }
        user.kill(host.take().unwrap());
        host = Some(user.host(FIRST));
        let client = user.client();
        assert_eq!((is_on(&client), &*ended(&client)), (last, "no"));
    }

    let switching = |rounds: usize| {
        let client = user.client();
        move || {
            for round in 0..rounds {
                let word = if round % 2 == 0 { "on" } else { "off" };
                client.set_setting(PRIVATE, word).unwrap();
            }
        }
    };
    let both = [switching(60), switching(61)].map(std::thread::spawn);
    for thread in both {
        thread.join().unwrap();
    }
    let on = is_on(&user.client());
    let word = if on { "on" } else { "off" };
    let same = || {
        user.record()
            .is_some_and(|record| record.split(' ').next() == Some(word))
    };
    assert!(same());
    // Nor does the saving thread put back what it had begun to write.
    std::thread::sleep(Duration::from_millis(200));
    assert!(same());
    user.kill(host.take().unwrap());
    let _host = user.host(FIRST);
    assert_eq!(is_on(&user.client()), on);
}

/// It was switched off before in this sign-in, and that is what the file
/// says. Then it is switched on, the file cannot be written, and the host
/// dies. The next host must not take "off" for the last word: it says that
/// it knows nothing, and believes the application that had private mode on.
#[test]
fn a_record_that_cannot_be_written_leaves_no_old_one_behind() {
    let user = User::new();
    let host = user.host(FIRST);
    let client = user.client();
    client.set_setting(PRIVATE, "on").unwrap();
    client.set_setting(PRIVATE, "off").unwrap();
    assert!(
        user.record()
            .is_some_and(|record| record.starts_with("off "))
    );
    // Folders where the new contents are written first, so that nothing
    // can be, as on a full disk.
    let pid = std::process::id();
    for name in [
        format!(".{RECORD_FILE}.{pid}.tmp"),
        format!(".{RECORD_FILE}.next.{pid}.tmp"),
    ] {
        let path = user.dir.join(name);
        assert!(wait_for(WAIT, || std::fs::create_dir(&path).is_ok()));
    }
    client.set_setting(PRIVATE, "on").unwrap();
    assert!(is_on(&client));
    user.kill(host);

    let _host = user.host(FIRST);
    let client = user.client();
    assert_eq!((is_on(&client), &*ended(&client)), (false, "no"));
    client.set_setting(PRIVATE_ENDED, "lost").unwrap();
    assert_eq!(ended(&client), "lost");
}

/// The record has the sign-in in it and nothing else, whatever is typed
/// and set, and no other file names private mode.
#[test]
fn the_record_says_nothing_of_the_user() {
    let user = User::new();
    let host = user.host(FIRST);
    let client = user.client();
    client.set_setting(KEYS_PRESET, "atok").unwrap();
    client.set_setting(PRIVATE, "on").unwrap();
    client.set_left_context("ひみつ").unwrap();
    choose(&client, "ねこ", "ネコ");
    client.set_setting(KEYS_PRESET, "kotoeri").unwrap();
    drop(client);
    host.shutdown();
    for entry in std::fs::read_dir(&user.dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let text = String::from_utf8(user.file(&name).unwrap()).unwrap();
        if name == RECORD_FILE {
            assert_eq!(text, "on 000000000005a3f1 0000000069493a40\n");
        } else {
            assert_eq!(name, "settings.tsv");
            assert!(!text.contains("private"), "{text}");
        }
    }
}

/// A host that is not told its sign-in (macOS, Linux) keeps no record.
#[test]
fn without_a_sign_in_it_is_in_memory_only() {
    let user = User::new();
    let host = user.fixture.host_with(user.options(None));
    let client = user.client();
    client.set_setting(PRIVATE, "on").unwrap();
    assert!(is_on(&client));
    assert_keeps_nothing(&client);
    drop(client);
    host.shutdown();
    assert_eq!(user.record(), None);
    let _host = user.fixture.host_with(user.options(None));
    let client = user.client();
    assert_eq!((is_on(&client), &*ended(&client)), (false, "no"));
}
