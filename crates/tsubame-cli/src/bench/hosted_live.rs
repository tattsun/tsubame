//! Live conversion measured through the engine host, in real time.
//!
//! The same typists as the simulation ([`super::live`]) type the same
//! sentences with the same actions, but against a real `tsubame-host` with
//! live conversion switched on, as a frontend does: every key is an edit,
//! and what to display comes back in the reply and, between keys, pushed by
//! the host. The host runs the display policy, its timer and (with the
//! lane) the model. The displays are measured as the simulation measures
//! its own, and the round trip of every key is timed against the same keys
//! with live conversion off.
//!
//! What this adds to the simulation: real time, the host's timer thread,
//! the lane's queue, the policy adapting to what the host measured, and
//! the keystroke path. What it lacks: a person.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::Item;
use super::hosted::{Launch, POLL, Running, call};
use super::latency::{Samples, format_ns};
use super::live::{
    AtEnter, Cause, Frame, Pace, Reference, Script, Totals, Typist, actions, choice, committed,
    marks_note, measure, print_header, print_legend, print_row, shows_choice,
};
use super::machine;
use tsubame_core::live::{Piece, State};
use tsubame_core::{Dictionary, RomajiTable, Session};
use tsubame_ipc::client::Client;
use tsubame_ipc::proto::{Display, Edit, FixedPhrase, LiveStatus, PieceState, Want};
use tsubame_ipc::settings::{LIVE, LIVE_POLICY};

/// How long after Enter the displays are still collected at most, while the
/// host says more may come.
const SETTLE: Duration = Duration::from_secs(5);

/// What [`typing`] runs.
#[derive(Debug, Clone)]
pub struct LiveOptions {
    /// Sentences typed per policy, typist and pace.
    pub items: usize,
    /// Display policies, as `tsubame live policy` takes them.
    pub policies: Vec<String>,
    pub typists: Vec<Typist>,
    pub paces: Vec<Pace>,
    /// An `ん` at the end of a sentence is typed with one `n`.
    pub one_n: bool,
}

impl LiveOptions {
    fn script(&self, table: &Arc<RomajiTable>, reading: &str) -> Script {
        let script = Script::new(table, reading);
        if self.one_n {
            script.ending_in_one_n()
        } else {
            script
        }
    }
}

/// The core's view of a display.
fn pieces_of(display: &Display) -> Vec<Piece> {
    let reading: Vec<char> = display.reading.chars().collect();
    let mut at = 0;
    display
        .pieces
        .iter()
        .map(|piece| {
            let start = at;
            at = (at + usize::from(piece.chars)).min(reading.len());
            Piece {
                start,
                end: at,
                reading: reading[start..at].iter().collect(),
                text: piece.text.clone(),
                state: match piece.state {
                    PieceState::Kana => State::Kana,
                    PieceState::Draft => State::Draft,
                    PieceState::Verified => State::Verified,
                    PieceState::Manual => State::Manual,
                },
                settled: piece.settled,
                unsure: piece.unsure,
                model_changed: piece.model_changed,
            }
        })
        .collect()
}

/// What Enter commits of a display when it takes what is shown.
fn on_screen(display: &Display) -> String {
    committed(&display.text(), &display.pending)
}

fn frame_of(display: &Display, at: Duration, cause: Cause) -> Frame {
    let caret = usize::from(display.caret);
    let caret = (caret < display.reading.chars().count()).then_some(caret);
    let mut frame = Frame::new(
        at,
        display.reading.clone(),
        pieces_of(display),
        caret,
        cause,
    );
    frame.pending.clone_from(&display.pending);
    frame
}

/// One sentence typed through the host.
pub(super) struct Sentence {
    pub(super) frames: Vec<Frame>,
    at_enter: AtEnter,
    enter_at: Duration,
    choices: usize,
    words_chosen: usize,
    overwritten: usize,
}

/// Types `actions` on `client` in real time and collects every display.
/// `keys` gets the round trip of every key. With `keep_open` the
/// composition is left as it was displayed last, for the caller to commit;
/// otherwise it is cancelled.
pub(super) fn type_sentence(
    client: &Client,
    item: &Item,
    mut actions: Vec<super::live::Action>,
    nominal: Duration,
    reference: Option<&Reference>,
    keys: &mut Samples,
    keep_open: bool,
) -> Result<Sentence, String> {
    call("cancel", client.cancel())?;
    while client.take_display().is_some() {}
    let mut sentence = Sentence {
        frames: Vec::new(),
        at_enter: AtEnter::default(),
        enter_at: actions.last().map_or(Duration::ZERO, |action| action.at) + nominal,
        choices: 0,
        words_chosen: 0,
        overwritten: 0,
    };
    let mut last: Option<Display> = None;
    let mut decided: Option<(String, String)> = None;
    let mut entered = false;
    let mut next = 0;
    let start = Instant::now();
    let record = |sentence: &mut Sentence,
                  last: &mut Option<Display>,
                  decided: &Option<(String, String)>,
                  display: Display,
                  cause: Cause| {
        let frame = frame_of(&display, start.elapsed(), cause);
        if let Some(decided) = decided
            && !shows_choice(&frame.pieces, &frame.reading, frame.caret, decided)
        {
            sentence.overwritten += 1;
        }
        sentence.frames.push(frame);
        *last = Some(display);
    };
    loop {
        while let Some(display) = client.take_display() {
            record(&mut sentence, &mut last, &decided, display, Cause::Between);
        }
        let now = start.elapsed();
        if next == actions.len() {
            if !entered && now >= sentence.enter_at {
                // Enter: what is displayed, and what converting the rest
                // would display.
                entered = true;
                let displayed = last.as_ref().map(on_screen).unwrap_or_default();
                let flushed = call("flush", client.edit(Edit::Flush))?;
                sentence.at_enter = AtEnter {
                    displayed,
                    planned: on_screen(&flushed),
                };
                record(&mut sentence, &mut last, &decided, flushed, Cause::User);
            }
            let quiet = last.as_ref().is_none_or(|display| !display.more);
            if entered && (quiet || now >= sentence.enter_at + SETTLE) {
                break;
            }
            std::thread::sleep(POLL);
            continue;
        }
        if now < actions[next].at {
            std::thread::sleep(POLL.min(actions[next].at - now));
            continue;
        }
        let act = actions[next].act.clone();
        next += 1;
        use super::live::Act;
        match act {
            Act::Key(_) | Act::Back => {
                let edit = match act {
                    Act::Key(key) => Edit::Insert(key.to_string()),
                    _ => Edit::Backspace,
                };
                let started = Instant::now();
                let display = client.edit(edit);
                keys.add(started.elapsed());
                let display = call("edit", display)?;
                record(&mut sentence, &mut last, &decided, display, Cause::Key);
            }
            Act::Caret(to) => {
                let to = u16::try_from(to).unwrap_or(u16::MAX);
                let display = call("caret", client.edit(Edit::Caret(to)))?;
                record(&mut sentence, &mut last, &decided, display, Cause::User);
            }
            Act::Look => {
                let Some(shown) = &last else { continue };
                let frame = frame_of(shown, now, Cause::User);
                let Some(words) = reference.and_then(|reference| {
                    choice(
                        &frame.pieces,
                        &frame.reading,
                        frame.caret,
                        reference,
                        &item.reading,
                    )
                }) else {
                    continue;
                };
                for later in &mut actions[next..] {
                    later.at += super::live::CHOOSE;
                }
                sentence.enter_at += super::live::CHOOSE;
                actions.insert(
                    next,
                    super::live::Action {
                        at: now + super::live::CHOOSE,
                        act: Act::Choose(words),
                    },
                );
                let display = call("open the candidates", client.converting(true))?;
                record(&mut sentence, &mut last, &decided, display, Cause::User);
            }
            Act::Choose(words) => {
                let fixed: Vec<FixedPhrase> = words
                    .iter()
                    .map(|(chars, text)| FixedPhrase {
                        chars: u16::try_from(*chars).unwrap_or(u16::MAX),
                        text: Some(text.clone()),
                    })
                    .collect();
                let display = call("decide", client.decide(&fixed))?;
                sentence.choices += 1;
                sentence.words_chosen += words.len();
                let chars: usize = words.iter().map(|(chars, _)| chars).sum();
                decided = Some((
                    display.reading.chars().take(chars).collect(),
                    words.iter().map(|(_, text)| text.as_str()).collect(),
                ));
                record(&mut sentence, &mut last, &decided, display, Cause::User);
                let display = call("close the candidates", client.converting(false))?;
                record(&mut sentence, &mut last, &decided, display, Cause::User);
            }
        }
    }
    if !keep_open {
        call("cancel", client.cancel())?;
    }
    Ok(sentence)
}

fn describe(status: &LiveStatus) -> String {
    let patience = match status.patience_millis {
        0 => "does not wait for a model".to_string(),
        ms => format!("patience {ms} ms"),
    };
    format!(
        "{patience}, pause {} ms (the host measured {} answers, {} key gaps)",
        status.pause_millis, status.answers, status.gaps
    )
}

/// Types `items` through a host started from `launch` under every policy,
/// typist and pace of `options`, and prints what the typist saw and what a
/// key cost.
pub fn typing(launch: &Launch, items: &[Item], options: &LiveOptions) -> Result<(), String> {
    let dict =
        Arc::new(Dictionary::open(&launch.dict).map_err(|e| format!("{}: {e}", launch.dict))?);
    println!("tsubame live conversion, typed through the engine host in real time");
    println!("machine     {}", machine::describe());
    println!(
        "build       tsubame {} {}",
        env!("CARGO_PKG_VERSION"),
        machine::build_profile()
    );
    // Live conversion is a setting, kept with the user data: the host gets a
    // directory of this run's own, and learns nothing from it.
    let launch = Launch {
        user_data: true,
        ..launch.clone()
    };
    let launch = &launch;
    let running = Running::start(launch)?;
    println!(
        "host        {}",
        if launch.lane {
            "with its neural lane (the model verifies what the dictionary converts)"
        } else {
            "without a model (the dictionary lane alone)"
        }
    );
    let items = &items[..options.items.min(items.len())];
    println!("typed       {} sentences per row", items.len());
    let client = running.connect()?;
    call("learning switch", client.set_learning(false))?;
    let table = Arc::new(RomajiTable::default_table());
    let mut scratch = Session::new(Arc::clone(&dict));
    let width = options
        .policies
        .iter()
        .map(|policy| policy.chars().count())
        .max()
        .unwrap_or(0)
        .max(6);
    let mut keystrokes: Vec<(String, Samples)> = Vec::new();
    let mut last_totals = None;
    let (mut reverted, mut overwritten) = (0, 0);

    for pace in &options.paces {
        // The keystroke path with live conversion off: the same keys, sent
        // as `INPUT`s.
        let mut off = Samples::default();
        for (index, item) in items.iter().enumerate() {
            let script = options.script(&table, &item.reading);
            let times = script.times(*pace, 0x7473_7562 ^ index as u64);
            call("cancel", client.cancel())?;
            let start = Instant::now();
            for (key, at) in script.keys_and_times(&times) {
                if let Some(wait) = at.checked_sub(start.elapsed()) {
                    std::thread::sleep(wait);
                }
                let started = Instant::now();
                let reply = client.input(&key.to_string(), Want::BEST);
                off.add(started.elapsed());
                call("input", reply)?;
            }
            call("cancel", client.cancel())?;
        }
        keystrokes.push((format!("live off, {}", pace.label()), off));

        for typist in &options.typists {
            println!("\nthrough the host, {}, {}", pace.label(), typist.label());
            print_header(width);
            let mut notes = Vec::new();
            for policy in &options.policies {
                call(
                    "switching live conversion on",
                    client.set_setting(LIVE, "on"),
                )?;
                call(
                    "choosing the policy",
                    client.set_setting(LIVE_POLICY, policy),
                )?;
                let mut totals = Totals::default();
                let mut keys = Samples::default();
                for (index, item) in items.iter().enumerate() {
                    let script = options.script(&table, &item.reading);
                    if script.keys.is_empty() {
                        continue;
                    }
                    let seed = 0x7473_7562 ^ index as u64;
                    let times = script.times(*pace, seed);
                    let (actions, quick, late) =
                        actions(&table, &script, &times, *typist, seed, &item.reading);
                    totals.quick_typos += quick;
                    totals.late_typos += late;
                    let intended = match typist {
                        Typist::Exact => None,
                        Typist::Editing => {
                            Reference::find(&mut scratch, &item.reading, &item.expected, "")
                        }
                    };
                    let sentence = type_sentence(
                        &client,
                        item,
                        actions,
                        pace.nominal(),
                        intended.as_ref(),
                        &mut keys,
                        false,
                    )?;
                    totals.choices += sentence.choices;
                    totals.words_chosen += sentence.words_chosen;
                    totals.overwritten += sentence.overwritten;
                    let settled: String = sentence
                        .frames
                        .last()
                        .map(Frame::committed)
                        .unwrap_or_default();
                    let reference =
                        Reference::find(&mut scratch, &item.reading, &item.expected, &settled);
                    measure(
                        &sentence.frames,
                        reference.as_ref(),
                        item,
                        sentence.enter_at,
                        &sentence.at_enter,
                        None,
                        &mut totals,
                    );
                }
                totals.keys = keys.len();
                print_row(policy, width, &totals);
                let status = call("live status", client.live_status())?;
                notes.push(format!("{policy}: {}", describe(&status)));
                notes.extend(marks_note(policy, &totals));
                if *typist == Typist::Editing {
                    notes.push(format!(
                        "{policy}: {} typos fixed at once, {} with the caret; chose from the \
                         candidates {} times ({} words); chosen text shown otherwise {} times",
                        totals.quick_typos,
                        totals.late_typos,
                        totals.choices,
                        totals.words_chosen,
                        totals.overwritten
                    ));
                }
                reverted += totals.reverted;
                overwritten += totals.overwritten;
                keystrokes.push((
                    format!("{policy}, {}, {}", pace.label(), typist.label()),
                    keys,
                ));
                last_totals = Some(totals);
            }
            for note in notes {
                println!("  {note}");
            }
        }
    }
    call(
        "putting live conversion back to its default",
        client.set_setting(LIVE, ""),
    )?;
    call("forgetting the policy", client.set_setting(LIVE_POLICY, ""))?;

    println!("\nthe keystroke path: one key through the host, until its reply");
    let label_width = keystrokes
        .iter()
        .map(|(label, _)| label.chars().count())
        .max()
        .unwrap_or(0);
    println!(
        "  {:<label_width$} {:>7} {:>10} {:>10} {:>10} {:>10}",
        "", "keys", "p50", "p95", "p99", "max"
    );
    for (label, samples) in &mut keystrokes {
        samples.sort();
        println!(
            "  {label:<label_width$} {:>7} {:>10} {:>10} {:>10} {:>10}",
            samples.len(),
            format_ns(samples.percentile(50.0)),
            format_ns(samples.percentile(95.0)),
            format_ns(samples.percentile(99.0)),
            format_ns(samples.percentile(100.0)),
        );
    }
    println!(
        "  (live off: the key and the best candidate; live on: the key and what to display, the \
         display policy run on the way)"
    );
    if let Some(totals) = &last_totals {
        println!();
        print_legend(totals);
        println!(
            "  through the host: \"enter\" is the display after Enter asked for the conversion \
             (EDIT Flush); \"whole\" and \"same\" are not measured here."
        );
        println!("  converted text went back to kana {reverted} times (the policy promises 0)");
        println!(
            "  what the editing typist chose was shown otherwise {overwritten} times (the policy \
             promises 0)"
        );
    }
    if reverted > 0 || overwritten > 0 {
        return Err("the display policy broke a promise through the host".to_string());
    }
    Ok(())
}
