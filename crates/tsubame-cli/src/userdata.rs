//! `tsubame userdict`, `tsubame learning` and `tsubame suggest`: the user's
//! dictionary, what was learned from their commits, and the suggestions
//! while typing with the input history they come from.
//!
//! Both are kept by the engine host, which holds them in memory and writes
//! them to disk; these commands talk to the running host instead of editing
//! its files under it. (With the host stopped the files can be edited or
//! deleted directly; `docs/user-data.md` says where they are.)

use std::fmt::Write as _;
use std::time::Duration;

use tsubame_core::user::dictionary::{MAX_FILE_BYTES, decode_text, parse_entries};
use tsubame_core::{PosKind, UserEntry};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::{self, ErrorCode};
use tsubame_ipc::transport::{Endpoint, TransportError};

use crate::args::{Args, Opt, flag, value};

const ENDPOINT: [Opt; 2] = [value("instance", None), value("runtime-dir", None)];

pub(crate) fn spec(extra: &[Opt]) -> Vec<Opt> {
    ENDPOINT.iter().chain(extra).copied().collect()
}

pub(crate) fn connect(args: &Args) -> Result<Client, String> {
    let mut endpoint = Endpoint::new();
    if let Some(instance) = args.get("instance") {
        endpoint = endpoint
            .with_instance(instance)
            .map_err(|e| e.to_string())?;
    }
    if let Some(dir) = args.get("runtime-dir") {
        endpoint = endpoint.with_base_dir(dir);
    }
    let options = ClientOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(5),
        ..ClientOptions::default()
    };
    let client = Client::connect(&endpoint, options).map_err(explain)?;
    if client.protocol_version() < 2 {
        return Err("the running tsubame-host is too old to keep user data".to_string());
    }
    Ok(client)
}

pub(crate) fn explain(error: ClientError) -> String {
    match error {
        ClientError::Connect(TransportError::NotRunning) => "tsubame-host is not running. \
             The user dictionary, the learning data and the settings are kept by the host: \
             start it first"
            .to_string(),
        ClientError::Host(ErrorCode::UserDataUnavailable) => {
            "the running tsubame-host keeps no user data \
             (it was started without a data directory, or refused the one it has; see its log)"
                .to_string()
        }
        ClientError::Host(ErrorCode::NotReady) => {
            "tsubame-host is still loading its dictionary; try again in a moment".to_string()
        }
        other => format!("tsubame-host: {other}"),
    }
}

fn to_proto(entry: &UserEntry) -> proto::UserEntry {
    proto::UserEntry {
        reading: entry.reading.clone(),
        word: entry.word.clone(),
        pos: entry.pos.clone(),
        comment: entry.comment.clone(),
    }
}

/// What a file of entries contains, before any of it is added.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Contents {
    pub entries: usize,
    /// Numbers of the lines that are not entries.
    pub invalid_lines: Vec<usize>,
    /// `サジェストのみ`: kept, not used.
    pub suggestion_only: usize,
    /// `抑制単語`: hide system words.
    pub suppressions: usize,
    /// Verbs and adjectives: only the form written is registered.
    pub inflected: usize,
    /// Part-of-speech names that are not known, most frequent first.
    pub unknown_pos: Vec<(String, usize)>,
}

impl Contents {
    pub fn of(entries: &[UserEntry], invalid_lines: Vec<usize>) -> Contents {
        let mut contents = Contents {
            entries: entries.len(),
            invalid_lines,
            ..Contents::default()
        };
        for entry in entries {
            match entry.kind() {
                PosKind::SuggestionOnly => contents.suggestion_only += 1,
                PosKind::Suppress => contents.suppressions += 1,
                PosKind::Class(class) if class.starts_with("verb-") || class == "adjective" => {
                    contents.inflected += 1;
                }
                PosKind::Class(_) => {}
                PosKind::Unknown => {
                    match contents
                        .unknown_pos
                        .iter_mut()
                        .find(|(name, _)| *name == entry.pos)
                    {
                        Some((_, count)) => *count += 1,
                        None => contents.unknown_pos.push((entry.pos.clone(), 1)),
                    }
                }
            }
        }
        contents
            .unknown_pos
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        contents
    }

    pub fn render(&self, file: &str) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{file}: {} entries", self.entries);
        if !self.invalid_lines.is_empty() {
            let shown: Vec<String> = self
                .invalid_lines
                .iter()
                .take(20)
                .map(usize::to_string)
                .collect();
            let more = if self.invalid_lines.len() > shown.len() {
                ", …"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "  {} lines are not entries and are left out (line {}{more})",
                self.invalid_lines.len(),
                shown.join(", ")
            );
        }
        if self.inflected > 0 {
            let _ = writeln!(
                out,
                "  {} verbs and adjectives: registered in the form they are written in; \
                 their other forms are not generated",
                self.inflected
            );
        }
        if self.suppressions > 0 {
            let _ = writeln!(
                out,
                "  {} entries of 抑制単語: the system dictionary's words with that reading \
                 and spelling are no longer offered",
                self.suppressions
            );
        }
        if self.suggestion_only > 0 {
            let _ = writeln!(
                out,
                "  {} entries of サジェストのみ: kept, but not used (tsubame has no suggestions)",
                self.suggestion_only
            );
        }
        if !self.unknown_pos.is_empty() {
            let total: usize = self.unknown_pos.iter().map(|(_, n)| n).sum();
            let _ = writeln!(
                out,
                "  {total} entries with a part of speech tsubame does not know: \
                 kept under that name, converted as nouns"
            );
            for (name, count) in &self.unknown_pos {
                let _ = writeln!(out, "    {count:>6}  {name}");
            }
        }
        out
    }
}

pub fn userdict(raw: &[String]) -> Result<(), String> {
    match raw.first().map(String::as_str) {
        Some("import") => import(&raw[1..]),
        Some("add") => add(&raw[1..]),
        Some("remove") => remove(&raw[1..]),
        Some("list") => list(&raw[1..]),
        _ => Err("usage: tsubame userdict import|add|remove|list (see `tsubame help`)".to_string()),
    }
}

fn import(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(raw, &spec(&[flag("dry-run")]))?;
    let [file] = args.positional.as_slice() else {
        return Err("usage: tsubame userdict import <FILE> [--dry-run]".to_string());
    };
    let size = std::fs::metadata(file)
        .map_err(|e| format!("{file}: {e}"))?
        .len();
    if size > MAX_FILE_BYTES as u64 {
        return Err(format!("{file}: too large to be a user dictionary"));
    }
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let text = decode_text(&bytes).ok_or_else(|| {
        format!("{file}: not text (expected UTF-8, or UTF-16 with a byte order mark)")
    })?;
    let (entries, invalid_lines) = parse_entries(&text);
    let contents = Contents::of(&entries, invalid_lines);
    print!("{}", contents.render(file));
    if args.flag("dry-run") {
        println!("nothing was changed (--dry-run)");
        return Ok(());
    }

    let client = connect(&args)?;
    let (mut added, mut duplicates, mut refused) = (0usize, 0usize, 0usize);
    let mut full = false;
    for entry in &entries {
        match client.add_entry(&to_proto(entry)) {
            Ok(true) => added += 1,
            Ok(false) => duplicates += 1,
            Err(ClientError::Host(ErrorCode::DictionaryFull)) => {
                full = true;
                break;
            }
            Err(ClientError::Host(ErrorCode::InvalidSetting))
            | Err(ClientError::InvalidRequest(_)) => refused += 1,
            Err(e) => {
                return Err(format!("{} (after {added} entries were added)", explain(e)));
            }
        }
    }
    println!("added {added}, already there {duplicates}");
    if refused > 0 {
        println!("{refused} entries were refused by the host");
    }
    if full {
        let left = entries.len() - added - duplicates - refused;
        return Err(format!(
            "the user dictionary is full; {left} entries were not added"
        ));
    }
    Ok(())
}

fn add(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(raw, &spec(&[value("pos", None), value("comment", None)]))?;
    let [reading, word] = args.positional.as_slice() else {
        return Err(
            "usage: tsubame userdict add <READING> <WORD> [--pos <NAME>] [--comment <TEXT>]"
                .to_string(),
        );
    };
    let entry = UserEntry::with_comment(
        reading,
        word,
        args.get("pos").unwrap_or("名詞"),
        args.get("comment").unwrap_or(""),
    )
    .map_err(|e| e.to_string())?;
    let note = match entry.kind() {
        PosKind::Unknown => " (unknown part of speech: converted as a noun)",
        PosKind::SuggestionOnly => " (サジェストのみ: kept, not used)",
        _ => "",
    };
    let client = connect(&args)?;
    if client.add_entry(&to_proto(&entry)).map_err(explain)? {
        println!("added{note}");
    } else {
        println!("already there");
    }
    Ok(())
}

fn remove(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(raw, &spec(&[]))?;
    let [reading, word] = args.positional.as_slice() else {
        return Err("usage: tsubame userdict remove <READING> <WORD>".to_string());
    };
    let client = connect(&args)?;
    let removed = client.remove_entry(reading, word).map_err(explain)?;
    println!("removed {removed}");
    if removed == 0 {
        return Err("no such entry".to_string());
    }
    Ok(())
}

/// Prints the dictionary in the format `import` reads, which is also the
/// one Google Japanese Input and Mozc import.
fn list(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(raw, &spec(&[]))?;
    let client = connect(&args)?;
    let mut out = String::new();
    for entry in client.entries().map_err(explain)? {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}",
            entry.reading, entry.word, entry.pos, entry.comment
        );
    }
    print!("{out}");
    Ok(())
}

pub fn learning(raw: &[String]) -> Result<(), String> {
    let command = raw.first().map(String::as_str);
    let args = Args::parse(raw.get(1..).unwrap_or(&[]), &spec(&[]))?;
    if !args.positional.is_empty() {
        return Err("usage: tsubame learning status|on|off|clear".to_string());
    }
    match command {
        Some("status") => {
            let status = connect(&args)?.user_data().map_err(explain)?;
            if !status.available {
                println!("the running tsubame-host keeps no user data");
                return Ok(());
            }
            println!(
                "learning            {}",
                if status.learning { "on" } else { "off" }
            );
            println!(
                "learned             {} reading-spelling pairs",
                status.lessons
            );
            println!("dictionary entries  {}", status.entries);
            Ok(())
        }
        Some(switch @ ("on" | "off")) => {
            connect(&args)?
                .set_learning(switch == "on")
                .map_err(explain)?;
            println!("learning is {switch}");
            Ok(())
        }
        Some("clear") => {
            let client = connect(&args)?;
            let before = client.user_data().map_err(explain)?.lessons;
            let history = suggestions_of(&client).map_or(0, |status| status.history);
            client.clear_learning().map_err(explain)?;
            println!(
                "forgot {before} learned reading-spelling pairs and {history} entries of the input \
                 history"
            );
            Ok(())
        }
        _ => Err("usage: tsubame learning status|on|off|clear".to_string()),
    }
}

/// The suggestion settings of a host that has them.
fn suggestions_of(client: &Client) -> Option<proto::SuggestionStatus> {
    if client.protocol_version() < 6 {
        return None;
    }
    client.suggestion_settings().ok()
}

const SUGGEST_USAGE: &str = "usage: tsubame suggest status|on|off|clear\n       \
     tsubame suggest set [--count <N>] [--min-chars <N>] [--history on|off] \
     [--dictionary on|off]\n       tsubame suggest forget <READING> <TEXT>";

fn on_off(value: &str, name: &str) -> Result<bool, String> {
    match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("--{name} is `on` or `off`")),
    }
}

fn number(value: &str, name: &str, max: u8) -> Result<u8, String> {
    match value.parse::<u8>() {
        Ok(n) if (1..=max).contains(&n) => Ok(n),
        _ => Err(format!("--{name} is a number from 1 to {max}")),
    }
}

/// `tsubame suggest`: the suggestions while typing, and the input history.
pub fn suggest(raw: &[String]) -> Result<(), String> {
    let command = raw.first().map(String::as_str);
    let args = Args::parse(
        raw.get(1..).unwrap_or(&[]),
        &spec(&[
            value("count", None),
            value("min-chars", None),
            value("history", None),
            value("dictionary", None),
        ]),
    )?;
    let positional = args.positional.len();
    let client = || -> Result<Client, String> {
        let client = connect(&args)?;
        if client.protocol_version() < 6 {
            return Err("the running tsubame-host is too old to suggest while typing".to_string());
        }
        Ok(client)
    };
    match (command, positional) {
        (Some("status"), 0) => {
            let status = client()?.suggestion_settings().map_err(explain)?;
            let settings = status.settings;
            let on = |b: bool| if b { "on" } else { "off" };
            println!("suggestions         {}", on(settings.on));
            println!("at most             {}", settings.count);
            println!("from                {} characters", settings.min_chars);
            println!("input history       {}", on(settings.history));
            println!("system dictionary   {}", on(settings.dictionary));
            if status.stored {
                println!("history entries     {}", status.history);
            } else {
                println!(
                    "the running tsubame-host keeps no user data: no input history, and these \
                     settings last until it stops"
                );
            }
            Ok(())
        }
        (Some(switch @ ("on" | "off")), 0) => {
            let client = client()?;
            let mut settings = client.suggestion_settings().map_err(explain)?.settings;
            settings.on = switch == "on";
            client.set_suggestion_settings(settings).map_err(explain)?;
            println!("suggestions are {switch}");
            Ok(())
        }
        (Some("set"), 0) => {
            let client = client()?;
            let mut settings = client.suggestion_settings().map_err(explain)?.settings;
            if let Some(count) = args.get("count") {
                settings.count = number(count, "count", proto::SuggestionSettings::MAX_COUNT)?;
            }
            if let Some(chars) = args.get("min-chars") {
                settings.min_chars =
                    number(chars, "min-chars", proto::SuggestionSettings::MAX_MIN_CHARS)?;
            }
            if let Some(history) = args.get("history") {
                settings.history = on_off(history, "history")?;
            }
            if let Some(dictionary) = args.get("dictionary") {
                settings.dictionary = on_off(dictionary, "dictionary")?;
            }
            client.set_suggestion_settings(settings).map_err(explain)?;
            println!(
                "suggestions: at most {}, from {} characters, input history {}, system \
                 dictionary {}",
                settings.count,
                settings.min_chars,
                if settings.history { "on" } else { "off" },
                if settings.dictionary { "on" } else { "off" },
            );
            Ok(())
        }
        (Some("clear"), 0) => {
            let client = client()?;
            let before = client.suggestion_settings().map_err(explain)?.history;
            client.clear_history().map_err(explain)?;
            println!("forgot {before} entries of the input history");
            Ok(())
        }
        (Some("forget"), 2) => {
            let removed = client()?
                .forget_suggestion(&args.positional[0], &args.positional[1])
                .map_err(explain)?;
            println!("removed {removed} entries from the input history");
            Ok(())
        }
        _ => Err(SUGGEST_USAGE.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contents_of_an_export_are_summarized() {
        let text = "\
# a comment
つばめ\t燕\t名詞\t鳥
はしる\t走る\t動詞ラ行五段\t
あかい\t赤い\t形容詞\t
ぐぐる\tググる\t動詞ラ行五段
ねこ\t猫\t抑制単語\t
めーる\tfoo@example.com\tサジェストのみ\t
ほげ\tホゲ\t謎の品詞\t
ふが\tフガ\t謎の品詞\t
ぴよ\tピヨ\tNoun\t
this line has no tab

\tempty reading\t名詞\t
";
        let (entries, invalid) = parse_entries(text);
        let contents = Contents::of(&entries, invalid);
        assert_eq!(
            contents,
            Contents {
                entries: 9,
                invalid_lines: vec![11, 13],
                suggestion_only: 1,
                suppressions: 1,
                inflected: 3,
                unknown_pos: vec![("謎の品詞".to_string(), 2), ("Noun".to_string(), 1)],
            }
        );
        let report = contents.render("export.txt");
        assert!(report.starts_with("export.txt: 9 entries\n"), "{report}");
        assert!(report.contains("2 lines are not entries"), "{report}");
        assert!(report.contains("(line 11, 13)"), "{report}");
        assert!(report.contains("3 verbs and adjectives"), "{report}");
        assert!(report.contains("     2  謎の品詞\n"), "{report}");
        // The words themselves are not echoed.
        assert!(!report.contains('燕') && !report.contains("example.com"));

        let nothing = Contents::of(&[], Vec::new());
        assert_eq!(nothing.render("empty"), "empty: 0 entries\n");
    }
}
