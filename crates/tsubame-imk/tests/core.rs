//! The input method's core, typed into as the Swift layer does: macOS key
//! codes in, replies out, applied to a stand-in for the client. Through a
//! real engine host running in the test process, on every platform.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use tsubame_core::{DictionarySource, MozcSource, build_to_file};
use tsubame_frontend::{HostEngine, SpanStyle};
use tsubame_host::{Host, HostOptions};
use tsubame_imk::core::Core;
use tsubame_imk::keys::{Keyboard, code, flags};
use tsubame_imk::modes;
use tsubame_imk::reply::Reply;
use tsubame_ipc::client::LinkState;
use tsubame_ipc::inline::LinkOptions;
use tsubame_ipc::proto::EngineState;
use tsubame_ipc::transport::Endpoint;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// Where the test's socket directory goes: a socket's path must be shorter
/// than 104 bytes on macOS, and its per-user temporary directory takes
/// half of that.
fn socket_base() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    }
}

/// A host, a core connected to it, and what the client shows.
struct Rig {
    dir: PathBuf,
    endpoint: Endpoint,
    _host: Option<Host>,
    core: Core,
    /// The reply to the activation the rig started with.
    activated: Reply,
    /// What the client holds: everything committed, and every character
    /// of a key that was not eaten.
    document: String,
    /// The marked text, as the client shows it; empty: none.
    marked: String,
    /// The mode the client was last told.
    mode: &'static str,
    /// Whether secure input is on, as the Swift layer asks for each key.
    secure: bool,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn new() -> Rig {
        Rig::with_host(true)
    }

    fn with_host(host: bool) -> Rig {
        Rig::made(host, false)
    }

    /// A core whose host is on its way: none listens yet, and the link
    /// counts one as coming, as the input method's does (looking its Mach
    /// service up has launchd start it). [`Rig::host_comes`] starts it.
    fn host_on_its_way() -> Rig {
        Rig::made(false, true)
    }

    /// Starts the host of [`Rig::host_on_its_way`].
    fn host_comes(&mut self) {
        self._host = Some(start_host(&self.dir, &self.endpoint));
    }

    fn made(host: bool, coming: bool) -> Rig {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let dir = socket_base().join(format!("tsk{pid}x{n}"));
        std::fs::create_dir_all(dir.join("user")).unwrap();
        // Live conversion off: what is shown waits for Space.
        std::fs::write(dir.join("user").join("settings.tsv"), "live\toff\n").unwrap();
        let endpoint = Endpoint::new()
            .with_instance(&format!("k{pid}x{n}"))
            .unwrap()
            .with_base_dir(&dir);
        // Built first: a host that comes later must not lose its time to it.
        build_dictionary(&dir.join("mini.dic"));
        let host = host.then(|| start_host(&dir, &endpoint));
        let mut options = LinkOptions::new(endpoint.clone());
        // As the input method asks (`ffi::link_options`).
        options.settings = vec![
            HostEngine::update_setting(),
            HostEngine::suggestion_setting(),
        ];
        if coming {
            options.start_host = Some(Box::new(|| true));
        }
        let mut rig = Rig {
            dir,
            endpoint,
            _host: host,
            core: Core::new(HostEngine::new(options)),
            activated: Reply::default(),
            document: String::new(),
            marked: String::new(),
            mode: modes::DIRECT,
            secure: false,
        };
        let reply = rig
            .core
            .activate(Some(modes::HIRAGANA), false, Instant::now());
        rig.apply(&reply, None);
        rig.activated = reply;
        rig
    }

    /// Does what the Swift layer does with a reply; `typed` is the
    /// character of the key, which the client types if it was not eaten.
    fn apply(&mut self, reply: &Reply, typed: Option<char>) {
        if let Some(commit) = &reply.commit {
            self.document.push_str(commit);
            self.marked.clear();
        }
        if reply.changed || reply.commit.is_some() {
            self.marked = reply
                .marked
                .as_ref()
                .map(|marked| marked.text.clone())
                .unwrap_or_default();
        }
        if !reply.eaten
            && let Some(c) = typed
        {
            self.document.push(c);
        }
        self.mode = reply.mode;
    }

    /// Presses a key, and lets the client have it.
    fn press(&mut self, code: u16, modifiers: u64, chars: &str) -> Reply {
        let now = Instant::now();
        let reply = self
            .core
            .key(code, modifiers, chars, Keyboard::Other, self.secure, now);
        let typed = if modifiers & flags::COMMAND == 0 {
            chars.chars().next().filter(|c| !c.is_control())
        } else {
            None
        };
        self.apply(&reply, typed);
        let after = self.core.after_key(now);
        self.apply(&after, None);
        reply
    }

    /// Types `text` (lower-case letters and `-`) key by key.
    fn type_keys(&mut self, text: &str) {
        for c in text.chars() {
            let code = letter_code(c);
            self.press(code, 0, &c.to_string());
        }
    }

    fn space(&mut self) -> Reply {
        self.press(code::SPACE, 0, " ")
    }

    fn enter(&mut self) -> Reply {
        self.press(code::RETURN, 0, "\r")
    }
}

/// The key code of a letter on an ANSI keyboard.
fn letter_code(c: char) -> u16 {
    let keys = "asdfhgzxcv\u{0}bqweryt";
    if let Some(at) = keys.find(c) {
        return at as u16;
    }
    match c {
        'o' => 0x1F,
        'u' => 0x20,
        'i' => 0x22,
        'p' => 0x23,
        'l' => 0x25,
        'j' => 0x26,
        'k' => 0x28,
        'n' => 0x2D,
        'm' => 0x2E,
        '-' => 0x1B,
        other => panic!("no key for {other:?}"),
    }
}

/// A host for `endpoint`, with the fixture dictionary in `dir`, once it
/// can convert.
fn start_host(dir: &Path, endpoint: &Endpoint) -> Host {
    let mut options = HostOptions::new(endpoint.clone(), dir.join("mini.dic"));
    options.events = None;
    options.user_data.dir = Some(dir.join("user"));
    let host = Host::start(options).expect("the host starts");
    assert_eq!(
        host.wait_until_warm(Duration::from_secs(30)),
        EngineState::Ready
    );
    host
}

fn build_dictionary(path: &Path) {
    let mini =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini");
    let data = MozcSource::new(mini).load().expect("the fixture loads");
    build_to_file(data, path).expect("the fixture compiles");
}

#[test]
fn typing_converting_and_committing() {
    let mut rig = Rig::new();
    assert_eq!(rig.mode, modes::HIRAGANA);
    rig.type_keys("nihongo");
    assert_eq!(rig.marked, "にほんご");
    assert_eq!(rig.document, "", "every key was eaten");

    let reply = rig.space();
    assert!(reply.eaten);
    assert_eq!(rig.marked, "日本語");
    let marked = reply.marked.expect("a composition");
    assert_eq!(marked.spans, vec![(0, 3, SpanStyle::Focused)]);
    assert_eq!(marked.focus, (0, 3));

    let reply = rig.enter();
    assert!(reply.eaten);
    assert_eq!(rig.document, "日本語");
    assert_eq!(rig.marked, "");
    assert!(reply.marked.is_none() && reply.candidates.is_none());
}

#[test]
fn space_again_opens_the_candidates_and_a_click_chooses_one() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.space();
    assert_eq!(rig.marked, "猫");
    let reply = rig.space();
    let page = reply.candidates.expect("the candidate window opens");
    assert_eq!(&page.items[..2], ["猫", "ネコ"]);
    assert_eq!(page.selected, 1);
    assert_eq!(rig.marked, "ネコ");

    let reply = rig.core.choose(0, Instant::now());
    rig.apply(&reply, None);
    assert_eq!(rig.marked, "猫");
    rig.enter();
    assert_eq!(rig.document, "猫");
}

#[test]
fn eisu_and_kana_choose_the_mode() {
    let mut rig = Rig::new();
    let reply = rig.press(code::JIS_EISU, 0, "");
    assert!(reply.eaten);
    assert_eq!(rig.mode, modes::DIRECT);
    rig.type_keys("ne");
    assert_eq!(rig.document, "ne", "direct input");
    assert_eq!(rig.marked, "");

    rig.press(code::JIS_KANA, 0, "");
    assert_eq!(rig.mode, modes::HIRAGANA);
    rig.type_keys("ne");
    assert_eq!(rig.marked, "ね");
}

#[test]
fn a_mode_chosen_in_the_menu_bar_is_used() {
    let mut rig = Rig::new();
    let reply = rig.core.select_mode(modes::KATAKANA, Instant::now());
    rig.apply(&reply, None);
    assert_eq!(rig.mode, modes::KATAKANA);
    rig.type_keys("ne");
    assert_eq!(rig.marked, "ネ");
    let reply = rig.core.select_mode(modes::DIRECT, Instant::now());
    rig.apply(&reply, None);
    assert_eq!(rig.document, "ネ", "switching to direct input commits");
    assert_eq!(rig.mode, modes::DIRECT);
}

#[test]
fn a_shortcut_commits_and_goes_to_the_application() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    let reply = rig.press(0x08, flags::COMMAND, "c");
    assert!(!reply.eaten);
    assert_eq!(rig.document, "ね");
    assert_eq!(rig.marked, "");
}

#[test]
fn leaving_the_client_commits_what_is_shown() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.space();
    let reply = rig.core.finish(Instant::now());
    rig.apply(&reply, None);
    assert_eq!(rig.document, "猫");

    // The next client starts with nothing composed.
    let reply = rig
        .core
        .activate(Some(modes::HIRAGANA), false, Instant::now());
    assert!(reply.marked.is_none());
    rig.type_keys("ne");
    rig.enter();
    assert_eq!(rig.document, "猫ね");
}

#[test]
fn with_secure_input_on_keys_go_to_the_client_as_they_are() {
    let mut rig = Rig::new();
    // A password field: secure input is on when it is entered.
    rig.secure = true;
    let reply = rig
        .core
        .activate(Some(modes::HIRAGANA), true, Instant::now());
    rig.apply(&reply, None);
    rig.type_keys("neko");
    let reply = rig.space();
    assert!(!reply.eaten);
    assert!(reply.marked.is_none() && reply.candidates.is_none());
    assert!(reply.suggestions.is_none());
    assert_eq!(rig.document, "neko ");
    assert_eq!(rig.marked, "");
    // Still in Japanese input, for when it is off again.
    assert_eq!(rig.mode, modes::HIRAGANA);

    // Off again (the password typed): the next key converts.
    rig.secure = false;
    rig.type_keys("neko");
    assert_eq!(rig.marked, "ねこ");
    rig.space();
    rig.enter();
    assert_eq!(rig.document, "neko 猫");
}

#[test]
fn secure_input_that_comes_on_while_composing_drops_the_composition() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    assert_eq!(rig.marked, "ね");
    // A terminal's password prompt: no new activation, only the next key
    // says that secure input is on.
    rig.secure = true;
    let reply = rig.press(letter_code('k'), 0, "k");
    assert!(!reply.eaten);
    assert!(reply.changed && reply.marked.is_none() && reply.commit.is_none());
    rig.type_keys("o");
    assert_eq!(rig.document, "ko");
    assert_eq!(rig.marked, "");

    rig.secure = false;
    rig.type_keys("ne");
    assert_eq!(rig.marked, "ね");
}

/// The suggestions in a reply.
fn suggested(reply: &Reply) -> Vec<String> {
    reply
        .suggestions
        .as_ref()
        .map(|list| list.items.clone())
        .unwrap_or_default()
}

/// Every application gets suggestions, and what is chosen in it is
/// learned, App Sandbox or not: the input method does not ask (the owner's
/// decision after the security review of 2026-12-16, M2;
/// docs/macos-frontend.md, "Applications in App Sandbox").
#[test]
fn suggestions_are_offered_and_what_is_chosen_is_learned() {
    let mut rig = Rig::new();
    rig.type_keys("nih");
    let reply = rig.press(letter_code('o'), 0, "o");
    assert_eq!(rig.marked, "にほ");
    assert!(!suggested(&reply).is_empty());
    rig.press(code::ESCAPE, 0, "\u{1b}");
    rig.press(code::ESCAPE, 0, "\u{1b}");
    assert_eq!(rig.marked, "");

    // The dictionary's first candidate, until ネコ is chosen.
    rig.type_keys("neko");
    rig.space();
    assert_eq!(rig.marked, "猫");
    rig.space();
    assert_eq!(rig.marked, "ネコ");
    rig.enter();
    assert_eq!(rig.document, "ネコ");
    rig.type_keys("neko");
    rig.space();
    assert_eq!(rig.marked, "ネコ", "what was chosen is learned");
}

#[test]
fn a_composition_the_client_ended_is_forgotten() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    let reply = rig.core.terminated(Instant::now());
    assert!(reply.changed && reply.marked.is_none() && reply.commit.is_none());
    rig.apply(&reply, None);
    rig.type_keys("ko");
    assert_eq!(rig.marked, "こ");
}

#[test]
fn without_a_host_keys_go_to_the_application() {
    let mut rig = Rig::with_host(false);
    rig.type_keys("ne");
    assert_eq!(rig.document, "ne");
    assert_eq!(rig.marked, "");
}

/// The host's Mach service can answer after the input method stopped
/// waiting, and the host closes a connection that has not greeted it
/// within two seconds (core.rs). With a host on its way and nothing typed,
/// the core asks to be polled, and the polls connect: the first key then
/// finds the host, however long after the answer it comes.
#[test]
fn a_host_on_its_way_is_connected_to_by_polling_with_nothing_typed() {
    let mut rig = Rig::host_on_its_way();
    assert_eq!(
        rig.activated.poll,
        Some(tsubame_imk::core::CONNECT_POLL_MS),
        "with a host on its way, the activation asks to be polled"
    );
    let reply = rig.core.poll(Instant::now());
    assert_eq!(reply.poll, Some(tsubame_imk::core::CONNECT_POLL_MS));
    assert!(!reply.changed && reply.commit.is_none());
    rig.host_comes();
    // As the Swift layer's timer calls it.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut reply = reply;
    while rig.core.engine_mut().link().state() != LinkState::Connected {
        assert!(
            reply.poll.is_some(),
            "polling stopped before it connected: {reply:?}"
        );
        assert!(Instant::now() < deadline, "the polls did not connect");
        std::thread::sleep(Duration::from_millis(
            u64::from(tsubame_imk::core::CONNECT_POLL_MS) / 4,
        ));
        reply = rig.core.poll(Instant::now());
    }
    // Connected, it stops by itself.
    let reply = rig.core.poll(Instant::now());
    assert_eq!(reply.poll, None);
    assert_eq!(rig.document, "");
    rig.type_keys("nihongo");
    assert_eq!(rig.document, "", "every key was eaten");
    assert_eq!(rig.marked, "にほんご");
}

#[test]
fn with_no_host_coming_nothing_is_polled() {
    let mut rig = Rig::with_host(false);
    assert_eq!(rig.activated.poll, None);
    let reply = rig.core.poll(Instant::now());
    assert_eq!(reply.poll, None);
}

#[test]
fn a_reply_says_when_to_look_again_and_polling_stops_by_itself() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    // A conversion the host may still improve is looked at for a while.
    let reply = rig.space();
    assert_eq!(reply.poll, Some(tsubame_imk::core::POLL_INTERVAL_MS));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let reply = rig.core.poll(Instant::now() + Duration::from_secs(2));
        if reply.poll.is_none() {
            break;
        }
        assert!(Instant::now() < deadline, "polling ends");
    }
    // Once committed there is nothing to look for.
    let reply = rig.enter();
    assert_eq!(reply.poll, None);
}

#[test]
fn the_json_of_a_conversion_reads_back() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.space();
    let reply = rig.space();
    let json = reply.to_json();
    assert!(json.starts_with("{\"eaten\":true,"), "{json}");
    assert!(
        json.contains("\"candidates\":{\"items\":[\"猫\",\"ネコ\""),
        "{json}"
    );
    assert!(
        json.contains("\"mode\":\"com.apple.inputmethod.Japanese\""),
        "{json}"
    );
}

/// Up from the first candidate goes round to the end of the list: the
/// block of character forms (TSU-123), whose labels the reply carries for
/// the window to show beside its entries.
#[test]
fn up_from_the_first_candidate_shows_the_block_with_its_labels() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.space();
    assert_eq!(rig.marked, "猫");
    let up = |rig: &mut Rig| rig.press(code::UP, flags::FUNCTION | flags::NUMERIC_PAD, "\u{F700}");
    let reply = up(&mut rig);
    assert!(reply.eaten);
    let page = reply
        .candidates
        .clone()
        .expect("the candidate window opens");
    assert_eq!(page.position, page.total);
    assert_eq!(page.items[page.selected], "neko");
    assert_eq!(page.label(page.selected), Some("すべて小文字"));
    assert_eq!(rig.marked, "neko");
    let json = reply.to_json();
    assert!(
        json.contains("\"全角英字\",\"半角英字\",\"先頭だけ大文字\",\"すべて小文字\"]}"),
        "{json}"
    );
    up(&mut rig);
    assert_eq!(rig.marked, "Neko");
    rig.enter();
    assert_eq!(rig.document, "Neko");

    // The candidates above the block have no label.
    rig.type_keys("neko");
    rig.space();
    let reply = rig.space();
    let json = reply.to_json();
    assert!(json.contains("\"labels\":[null,null"), "{json}");
}
