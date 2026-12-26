//! Types keys into the state machine at given times, against a running
//! engine host, and writes down what a window would show, and when. The
//! recordings on the official site are made with it
//! (`scripts/site-recording.py`, docs/site.md).
//!
//! ```text
//! record <INSTANCE> <RUNTIME_DIR> < keys > recording.jsonl
//! ```
//!
//! A line of `keys` is the milliseconds since the key before, a tab, and
//! the key: a character, `Space`, `Enter`, `Up`, `Down`, `Left`, `Right`
//! or `Escape`. `goto:<text>` presses the right arrow key until the phrase
//! being chosen has that text in it.
//!
//! The times are those of the Windows text service: it asks the host for
//! news on a timer, and draws new suggestions a moment after the key
//! (docs/windows-frontend.md). A line of the output is one picture: the
//! time in milliseconds, what caused it (`key`; `list`, the suggestions
//! drawn; `host`, news from the host; `end`), the text committed so far,
//! the phrases of the composition (text, style, whether the model changed
//! it), and the candidate window or the suggestions, if there are any.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use tsubame_frontend::{HostEngine, Key, KeyEvent, Machine, Policy, SpanStyle};
use tsubame_ipc::inline::{InlineOptions, LinkOptions};
use tsubame_ipc::transport::Endpoint;

/// The text service's timers and the time a key stays down.
const POLL: Duration = Duration::from_millis(25);
const DRAW: Duration = Duration::from_millis(16);
const HOLD: Duration = Duration::from_millis(55);
/// After this long without a change nothing more is expected.
const QUIET: Duration = Duration::from_millis(1500);
/// Between the arrow keys of `goto:`.
const STEP: Duration = Duration::from_millis(165);

fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn optional<T: ToString>(value: Option<T>) -> String {
    value.map_or("null".into(), |v| v.to_string())
}

/// One line: what is on screen now.
fn picture(at: Duration, why: &str, machine: &Machine, doc: &str, suggestions: bool) -> String {
    let ms = at.as_secs_f64() * 1000.0;
    let mut out = format!("{{\"t\":{ms:.1},\"why\":\"{why}\",\"doc\":{}", json(doc));
    if let Some(preedit) = machine.preedit() {
        let changed = machine.model_changed().unwrap_or_default();
        let spans: Vec<String> = preedit
            .spans
            .iter()
            .enumerate()
            .map(|(i, span)| {
                let model = u8::from(changed.get(i).copied().unwrap_or(false));
                format!("[{},\"{:?}\",{model}]", json(&span.text), span.style)
            })
            .collect();
        let _ = write!(out, ",\"spans\":[{}]", spans.join(","));
    }
    if let Some(list) = machine.candidates() {
        let items: Vec<String> = list
            .items
            .iter()
            .enumerate()
            .map(|(i, text)| format!("[{},{}]", json(text), optional(list.label(i).map(json))))
            .collect();
        let _ = write!(
            out,
            ",\"cands\":{{\"items\":[{}],\"selected\":{},\"position\":{},\"total\":{},\"more\":{},\"star\":{}}}",
            items.join(","),
            list.selected,
            list.position,
            list.total,
            list.more,
            optional(machine.model_candidate()),
        );
    }
    if let Some(list) = machine.suggestions().filter(|_| suggestions) {
        let items: Vec<String> = list.items.iter().map(|text| json(text)).collect();
        let _ = write!(out, ",\"sugg\":[{}]", items.join(","));
    }
    out.push('}');
    out
}

fn key(name: &str) -> Key {
    match name {
        "Space" => Key::Space,
        "Enter" => Key::Enter,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Escape" => Key::Escape,
        _ => {
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Char(c),
                _ => panic!("no such key: {name}"),
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [instance, runtime_dir] = &args[..] else {
        eprintln!("usage: record <INSTANCE> <RUNTIME_DIR> < keys > recording.jsonl");
        std::process::exit(2);
    };
    let keys = std::io::read_to_string(std::io::stdin()).expect("the keys");

    // As crates/tsubame-tsf/src/host.rs connects.
    let endpoint = Endpoint::new()
        .with_instance(instance)
        .expect("the instance's name")
        .with_base_dir(runtime_dir);
    let mut options = LinkOptions::new(endpoint);
    options.client = InlineOptions {
        call_timeout: Duration::from_millis(100),
        connect_timeout: Duration::from_millis(50),
    };
    options.settings = vec![
        HostEngine::update_setting(),
        HostEngine::suggestion_setting(),
    ];
    let mut engine = HostEngine::new(options);
    let mut machine = Machine::new(true);
    machine.enter(Policy::Normal, &mut engine);
    machine.key_up(&mut engine);

    let start = Instant::now();
    let mut due = start;
    let mut keys: VecDeque<(Instant, String)> = keys
        .lines()
        .map(|line| {
            let (delay, name) = line.split_once('\t').expect("a delay, a tab and a key");
            due += Duration::from_millis(delay.parse().expect("a delay in milliseconds"));
            (due, name.to_owned())
        })
        .collect();
    let (mut poll_at, mut draw_at, mut up_at) = (None::<Instant>, None::<Instant>, None::<Instant>);
    let mut last_change = start;
    let mut doc = String::new();
    let mut drawn = false; // the suggestions, since the last key
    loop {
        let timers = [keys.front().map(|k| k.0), poll_at, draw_at, up_at];
        let Some(next) = timers.into_iter().flatten().min() else {
            break;
        };
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        let now = Instant::now();
        let due = |at: Option<Instant>| at.is_some_and(|at| at <= now);
        if keys.front().is_some_and(|k| k.0 <= now) {
            let (at, mut name) = keys.pop_front().expect("a key");
            if let Some(text) = name.strip_prefix("goto:") {
                let there = machine.preedit().is_some_and(|p| {
                    p.spans
                        .iter()
                        .any(|s| s.style == SpanStyle::Focused && s.text.contains(text))
                });
                if there {
                    continue;
                }
                for later in &mut keys {
                    later.0 += STEP;
                }
                keys.push_front((at + STEP, name));
                name = "Right".into();
            }
            let event = KeyEvent::plain(key(&name));
            let eaten = machine.would_eat(&event);
            let out = machine.key_down(&event, &mut engine);
            doc.push_str(out.commit.as_deref().unwrap_or_default());
            if !eaten {
                // The application's own key.
                if name == "Enter" {
                    doc.push('\n');
                }
                machine.key_passed(&event, &mut engine);
            }
            drawn = false;
            println!("{}", picture(now - start, "key", &machine, &doc, false));
            last_change = now;
            up_at = Some(now + HOLD);
            draw_at = Some(now + DRAW);
            poll_at = machine.wants_poll().then(|| poll_at.unwrap_or(now + POLL));
        } else if due(up_at) {
            up_at = None;
            machine.key_up(&mut engine);
        } else if due(draw_at) {
            draw_at = None;
            drawn = true;
            println!("{}", picture(now - start, "list", &machine, &doc, true));
        } else if due(poll_at) {
            let out = machine.poll(&mut engine);
            doc.push_str(out.commit.as_deref().unwrap_or_default());
            if out.changed {
                println!("{}", picture(now - start, "host", &machine, &doc, drawn));
                last_change = now;
            }
            poll_at = (machine.wants_poll() && now - last_change < QUIET).then(|| now + POLL);
        }
    }
    println!("{}", picture(start.elapsed(), "end", &machine, &doc, true));
}
