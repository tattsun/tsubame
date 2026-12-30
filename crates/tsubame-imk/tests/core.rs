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
use tsubame_imk::menu;
use tsubame_imk::modes;
use tsubame_imk::reply::Reply;
use tsubame_ipc::client::{Client, ClientOptions, LinkState};
use tsubame_ipc::inline::{InlineOptions, LinkOptions};
use tsubame_ipc::proto::EngineState;
use tsubame_ipc::settings::{DIRECT_APPS, PRIVATE, SUGGEST_HISTORY};
use tsubame_ipc::transport::{Endpoint, Listener};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// How long the tests wait for the host's answers. The input method itself
/// gives up after a small part of this (`ffi::link_options`), and then lets
/// keys through as they are for a second or more. That is right for a user,
/// but these tests check what is composed, not how fast, and on a busy
/// machine the host can be slower than that.
const PATIENCE: Duration = Duration::from_secs(20);

/// What is at the endpoint when the core is activated.
#[derive(Clone, Copy, PartialEq)]
enum At {
    /// A host that can convert.
    Host,
    /// Nothing, and nothing will come.
    Nothing,
    /// Nothing yet: a host is on its way.
    HostComing,
    /// Something that takes connections and never answers.
    Silence,
}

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
    /// What never answers, with [`At::Silence`].
    _silence: Option<Listener>,
    core: Core,
    /// The reply to the activation the rig started with.
    activated: Reply,
    /// When that was.
    activated_at: Instant,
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
        if std::thread::panicking() {
            // A key that went to the application because the host did not
            // answer looks, in the marked text alone, like a lost one.
            let link = self.core.engine_mut().link();
            eprintln!(
                "when the test failed: document {:?}, marked text {:?}, mode {:?}; link {:?}, \
                 {} connections, {} times no answer in time, last error {:?}",
                self.document,
                self.marked,
                self.mode,
                link.state(),
                link.generation(),
                link.stalls(),
                link.last_error(),
            );
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn new() -> Rig {
        Rig::made(At::Host)
    }

    fn without_host() -> Rig {
        Rig::made(At::Nothing)
    }

    /// A core whose host is on its way: none listens yet, and the link
    /// counts one as coming, as the input method's does (looking its Mach
    /// service up has launchd start it). [`Rig::host_comes`] starts it.
    fn host_on_its_way() -> Rig {
        Rig::made(At::HostComing)
    }

    /// Starts the host of [`Rig::host_on_its_way`].
    fn host_comes(&mut self) {
        self._host = Some(start_host(&self.dir, &self.endpoint));
    }

    fn made(at: At) -> Rig {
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
        let host = (at == At::Host).then(|| start_host(&dir, &endpoint));
        let silence =
            (at == At::Silence).then(|| Listener::bind(&endpoint).expect("the endpoint is free"));
        let mut options = LinkOptions::new(endpoint.clone());
        // What never answers is waited for as briefly as the input method
        // does; there is nothing to be patient for.
        let deadline = match at {
            At::Silence => Duration::from_millis(50),
            _ => PATIENCE,
        };
        options.client = InlineOptions {
            call_timeout: deadline,
            connect_timeout: deadline,
        };
        options.probation_timeout = deadline;
        // As the input method asks (`ffi::link_options`).
        options.settings = vec![
            HostEngine::update_setting(),
            HostEngine::suggestion_setting(),
        ];
        if at == At::HostComing {
            options.start_host = Some(Box::new(|| true));
        }
        let mut rig = Rig {
            dir,
            endpoint,
            _host: host,
            _silence: silence,
            core: Core::new(HostEngine::new(options)),
            activated: Reply::default(),
            activated_at: Instant::now(),
            document: String::new(),
            marked: String::new(),
            mode: modes::DIRECT,
            secure: false,
        };
        let reply = rig
            .core
            .activate(false, Some(modes::HIRAGANA), false, None, rig.activated_at);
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
        .activate(false, Some(modes::HIRAGANA), false, None, Instant::now());
    assert!(reply.marked.is_none());
    rig.type_keys("ne");
    rig.enter();
    assert_eq!(rig.document, "猫ね");
}

/// Activates the client typed into once more, as macOS can without having
/// left it, and lets the client have the reply.
fn activated_again(rig: &mut Rig, mode: &str) -> Reply {
    let secure = rig.secure;
    let reply = rig
        .core
        .activate(true, Some(mode), secure, None, Instant::now());
    rig.apply(&reply, None);
    reply
}

#[test]
fn a_second_activation_of_the_same_client_keeps_what_is_composed() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    let reply = activated_again(&mut rig, modes::HIRAGANA);
    assert!(!reply.changed && reply.commit.is_none());
    assert_eq!(
        reply.marked.map(|marked| marked.text).as_deref(),
        Some("ね")
    );
    rig.type_keys("ko");
    assert_eq!(rig.marked, "ねこ");
    // Space converts it, and is no space.
    rig.space();
    assert_eq!(rig.marked, "猫");
    // So does a conversion on the screen go on.
    activated_again(&mut rig, modes::HIRAGANA);
    rig.space();
    assert_eq!(rig.marked, "ネコ");
    rig.enter();
    assert_eq!(rig.document, "ネコ");

    // With nothing composed it is an activation as any other.
    let reply = activated_again(&mut rig, modes::HIRAGANA);
    assert!(reply.marked.is_none() && reply.commit.is_none());
    rig.type_keys("ne");
    assert_eq!(rig.marked, "ね");
}

#[test]
fn a_second_activation_in_direct_input_commits_what_is_composed() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    let reply = activated_again(&mut rig, modes::DIRECT);
    assert_eq!(reply.commit.as_deref(), Some("ね"));
    assert_eq!(rig.document, "ね");
    assert_eq!(rig.marked, "");
}

#[test]
fn a_second_activation_with_secure_input_on_drops_what_is_composed() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    rig.secure = true;
    let reply = activated_again(&mut rig, modes::HIRAGANA);
    assert!(reply.changed && reply.marked.is_none() && reply.commit.is_none());
    assert_eq!(rig.marked, "");
    assert_eq!(rig.document, "");
}

#[test]
fn another_client_never_gets_what_was_composed_before() {
    let mut rig = Rig::new();
    rig.type_keys("ne");
    let reply = rig
        .core
        .activate(false, Some(modes::HIRAGANA), false, None, Instant::now());
    assert!(reply.marked.is_none() && reply.commit.is_none());
    let reply = rig.core.finish(Instant::now());
    assert!(reply.commit.is_none());
}

#[test]
fn with_secure_input_on_keys_go_to_the_client_as_they_are() {
    let mut rig = Rig::new();
    // A password field: secure input is on when it is entered.
    rig.secure = true;
    let reply = rig
        .core
        .activate(false, Some(modes::HIRAGANA), true, None, Instant::now());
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
/// learned, whether or not the application is in App Sandbox: the input
/// method does not ask (docs/macos-frontend.md, "Applications in App
/// Sandbox").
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

/// The delete key of a Mac with Shift takes the selected suggestion off for
/// good, and so does the one that deletes forwards (Fn with it on a
/// notebook); with nothing selected neither does. The line under the list
/// says the keys as a Mac has them.
#[test]
fn shift_delete_takes_a_suggestion_off_and_the_list_says_so() {
    let mut rig = Rig::new();
    let line = |reply: &Reply| {
        let list = reply.suggestions.as_ref().expect("suggestions are shown");
        list.hint().map(str::to_string)
    };
    rig.type_keys("nih");
    let reply = rig.press(letter_code('o'), 0, "o");
    assert_eq!(suggested(&reply), ["日本", "日本語"]);
    assert_eq!(line(&reply).as_deref(), Some("tab 選択"));

    let reply = rig.press(code::TAB, 0, "\t");
    assert_eq!(rig.marked, "日本");
    assert_eq!(line(&reply).as_deref(), Some("⇧delete 削除"));
    let reply = rig.press(code::DELETE, flags::SHIFT, "\u{7f}");
    assert!(reply.eaten && reply.changed && reply.commit.is_none());
    assert_eq!(suggested(&reply), ["日本語"]);
    assert_eq!(rig.marked, "日本語");
    // The other one, with the flag macOS sets for Fn.
    let reply = rig.press(
        code::FORWARD_DELETE,
        flags::SHIFT | flags::FUNCTION,
        "\u{f728}",
    );
    assert!(reply.suggestions.is_none());
    assert_eq!(rig.marked, "にほ");

    // Neither is suggested again, and Space still converts to them.
    rig.press(code::ESCAPE, 0, "\u{1b}");
    rig.type_keys("nih");
    let reply = rig.press(letter_code('o'), 0, "o");
    assert!(reply.suggestions.is_none());
    rig.type_keys("nn");
    rig.space();
    assert_eq!(rig.marked, "日本");
    assert_eq!(rig.document, "");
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
    let mut rig = Rig::without_host();
    rig.type_keys("ne");
    assert_eq!(rig.document, "ne");
    assert_eq!(rig.marked, "");
}

/// A host that is there and does not answer in time costs the user the
/// conversion, never what they typed: every key goes to the application as
/// it is.
#[test]
fn with_a_host_that_does_not_answer_keys_go_to_the_application() {
    let mut rig = Rig::made(At::Silence);
    rig.type_keys("neko");
    let reply = rig.space();
    assert!(!reply.eaten);
    assert_eq!(rig.document, "neko ");
    assert_eq!(rig.marked, "");
    assert!(rig.core.engine_mut().link().stalls() > 0, "it was asked");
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
    // The core is told a time of the test's own, which goes on by the
    // timer's interval from poll to poll: a host counts as coming for three
    // seconds, and a busy machine can take longer to start this one. The
    // link goes by the real time, and pauses between two attempts.
    let mut now = rig.activated_at;
    let mut reply = rig.core.poll(now);
    assert_eq!(reply.poll, Some(tsubame_imk::core::CONNECT_POLL_MS));
    assert!(!reply.changed && reply.commit.is_none());
    rig.host_comes();
    // As the Swift layer's timer calls it.
    let deadline = now + Duration::from_secs(2);
    while rig.core.engine_mut().link().state() != LinkState::Connected {
        assert!(
            reply.poll.is_some(),
            "polling stopped before it connected: {reply:?}"
        );
        assert!(now < deadline, "the polls did not connect");
        let interval = Duration::from_millis(u64::from(tsubame_imk::core::CONNECT_POLL_MS));
        std::thread::sleep(interval / 4);
        now += interval;
        reply = rig.core.poll(now);
    }
    // Connected, it stops by itself.
    let reply = rig.core.poll(now);
    assert_eq!(reply.poll, None);
    assert_eq!(rig.document, "");
    rig.type_keys("nihongo");
    assert_eq!(rig.document, "", "every key was eaten");
    assert_eq!(rig.marked, "にほんご");
}

/// What the input method's log says of the host (Session.swift, the line
/// about the first key after an activation).
#[test]
fn the_host_state_says_whether_keys_are_composed() {
    use tsubame_imk::core::HostState;
    let mut rig = Rig::new();
    rig.type_keys("a");
    assert_eq!(rig.core.host(Instant::now()), HostState::Connected);
    let rig = Rig::without_host();
    assert_eq!(rig.core.host(Instant::now()), HostState::NotReached);
    let rig = Rig::host_on_its_way();
    assert_eq!(rig.core.host(rig.activated_at), HostState::OnItsWay);
    assert_eq!(HostState::Connected.words().to_str(), Ok("connected"));
}

#[test]
fn with_no_host_coming_nothing_is_polled() {
    let mut rig = Rig::without_host();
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
/// block of character forms, whose labels the reply carries for the window
/// to show beside its entries.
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

/// What the input menu shows of an item: whether it can be chosen, and
/// whether it has the check mark.
fn item(core: &mut Core, id: &str, app: Option<&str>) -> (bool, bool) {
    item_at(core, id, app, Instant::now())
}

/// [`item`], with the menu opened at `now`.
fn item_at(core: &mut Core, id: &str, app: Option<&str>, now: Instant) -> (bool, bool) {
    let entry = core
        .menu(app, now)
        .into_iter()
        .find(|entry| entry.item.map(menu::Item::id) == Some(id))
        .expect("the item is in the menu");
    (entry.enabled, entry.checked)
}

/// The host, asked on a connection of its own.
fn ask_host(rig: &Rig) -> Client {
    let options = ClientOptions {
        call_timeout: PATIENCE,
        connect_timeout: PATIENCE,
        ..ClientOptions::default()
    };
    Client::connect(&rig.endpoint, options).expect("the host answers")
}

#[test]
fn the_menus_switches_change_the_hosts_settings() {
    let mut rig = Rig::new();
    let host = ask_host(&rig);
    assert_eq!(item(&mut rig.core, "private", None), (true, false));
    let reply = rig.core.menu_choose("private", None, Instant::now());
    assert_eq!(reply.said, None);
    assert_eq!(host.setting(PRIVATE).unwrap().value, "on");
    assert_eq!(item(&mut rig.core, "private", None), (true, true));
    rig.core.menu_choose("private", None, Instant::now());
    assert_eq!(host.setting(PRIVATE).unwrap().value, "off");

    // 発表中は履歴を出さない: the history's suggestions off, until it is
    // chosen again.
    assert_eq!(item(&mut rig.core, "presenting", None), (true, false));
    rig.core.menu_choose("presenting", None, Instant::now());
    assert_eq!(host.setting(SUGGEST_HISTORY).unwrap().value, "off");
    assert_eq!(item(&mut rig.core, "presenting", None), (true, true));
    rig.core.menu_choose("presenting", None, Instant::now());
    assert_eq!(host.setting(SUGGEST_HISTORY).unwrap().value, "on");

    // A change made elsewhere (the settings app, the command-line tool)
    // shows once the host is asked again: at most once a second, as
    // InputMethodKit asks for the menu after every change of the marked
    // text.
    let read = Instant::now();
    let mut private_at = |now| item_at(&mut rig.core, "private", None, now);
    assert_eq!(private_at(read), (true, false));
    host.set_setting(PRIVATE, "on").unwrap();
    assert_eq!(private_at(read + Duration::from_millis(900)), (true, false));
    assert_eq!(private_at(read + Duration::from_millis(1100)), (true, true));
}

#[test]
fn direct_input_converts_nothing_in_that_application_only() {
    let mut rig = Rig::new();
    let game = Some("com.example.game");
    let reply = rig
        .core
        .activate(false, Some(modes::HIRAGANA), false, game, Instant::now());
    rig.apply(&reply, None);
    rig.type_keys("ne");
    assert_eq!(rig.marked, "ね");
    assert_eq!(item(&mut rig.core, "direct", game), (true, false));

    // Chosen while something is composed: it is committed first.
    let reply = rig.core.menu_choose("direct", game, Instant::now());
    rig.apply(&reply, None);
    assert!(reply.direct);
    assert_eq!(rig.document, "ね");
    assert_eq!(rig.marked, "");
    assert_eq!(
        ask_host(&rig).setting(DIRECT_APPS).unwrap().value,
        "com.example.game"
    );
    assert_eq!(item(&mut rig.core, "direct", game), (true, true));
    rig.type_keys("neko");
    let reply = rig.space();
    assert!(!reply.eaten && reply.direct);
    assert_eq!(rig.document, "ねneko ");
    // The mode stays, for the other applications.
    assert_eq!(rig.mode, modes::HIRAGANA);

    // Another application converts.
    let other = Some("com.example.Notes");
    let reply = rig
        .core
        .activate(false, Some(modes::HIRAGANA), false, other, Instant::now());
    rig.apply(&reply, None);
    assert!(!reply.direct);
    assert_eq!(item(&mut rig.core, "direct", other), (true, false));
    rig.type_keys("neko");
    rig.space();
    rig.enter();
    assert_eq!(rig.document, "ねneko 猫");

    // Back in the game, whatever case its identifier is given in: still
    // direct input, until it is chosen again.
    let reply = rig.core.activate(
        false,
        Some(modes::HIRAGANA),
        false,
        Some("COM.example.GAME"),
        Instant::now(),
    );
    assert!(reply.direct);
    let reply = rig.core.menu_choose("direct", game, Instant::now());
    assert!(!reply.direct);
    assert_eq!(ask_host(&rig).setting(DIRECT_APPS).unwrap().value, "");
    rig.type_keys("ne");
    assert_eq!(rig.marked, "ね");
}

#[test]
fn direct_input_set_elsewhere_applies_at_the_next_activation() {
    let mut rig = Rig::new();
    ask_host(&rig)
        .set_setting(DIRECT_APPS, "x/y com.example.game")
        .unwrap();
    // The list is read once the settings have changed, at most once a
    // second (as the user's keys are).
    std::thread::sleep(Duration::from_millis(1100));
    let reply = rig.core.activate(
        false,
        Some(modes::HIRAGANA),
        false,
        Some("com.example.game"),
        Instant::now(),
    );
    assert!(reply.direct);
    // An application that gives no identifier, or one that cannot be,
    // converts, and the item cannot be chosen for it.
    for app in [None, Some("x/y"), Some("")] {
        let reply = rig
            .core
            .activate(false, Some(modes::HIRAGANA), false, app, Instant::now());
        assert!(!reply.direct);
        assert_eq!(item(&mut rig.core, "direct", app), (false, false));
    }
}

#[test]
fn clearing_says_what_was_done() {
    let mut rig = Rig::new();
    rig.type_keys("neko");
    rig.space();
    rig.space();
    rig.enter();
    rig.type_keys("nihongo");
    rig.space();
    rig.enter();
    let host = ask_host(&rig);
    assert!(host.suggestion_status().unwrap().history > 0);

    let reply = rig.core.menu_choose("clear-history", None, Instant::now());
    assert_eq!(reply.said, Some(menu::HISTORY_CLEARED));
    assert_eq!(host.suggestion_status().unwrap().history, 0);
    let reply = rig.core.menu_choose("clear-learning", None, Instant::now());
    assert_eq!(reply.said, Some(menu::LEARNING_CLEARED));
    assert_eq!(host.user_data().unwrap().lessons, 0);
    // 設定を開く… is the Swift layer's; an unknown name does nothing.
    for id in ["settings", "nothing"] {
        let reply = rig.core.menu_choose(id, None, Instant::now());
        assert_eq!(reply.said, None);
    }
}

#[test]
fn without_a_host_only_the_settings_can_be_opened() {
    let mut rig = Rig::without_host();
    let entries = rig.core.menu(Some("com.example.game"), Instant::now());
    let enabled: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.enabled)
        .filter_map(|entry| entry.item.map(menu::Item::id))
        .collect();
    assert_eq!(enabled, ["settings"]);
    let reply = rig.core.menu_choose("clear-history", None, Instant::now());
    assert_eq!(reply.said, Some(menu::LOST));
    let reply = rig
        .core
        .menu_choose("direct", Some("com.example.game"), Instant::now());
    assert_eq!(reply.said, Some(menu::LOST));
    assert!(!reply.direct);
}
