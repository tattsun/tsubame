//! `tsubame userdict`, `tsubame learning`, `tsubame suggest` and `tsubame
//! live`: the user's dictionary, what was learned from their commits, the
//! suggestions while typing with the input history they come from, and the
//! live conversion settings.
//!
//! All are kept by the engine host, which holds them in memory and writes
//! them to disk; these commands talk to the running host instead of editing
//! its files under it. (With the host stopped the files can be edited or
//! deleted directly; `docs/user-data.md` says where they are.)

use std::fmt::Write as _;
use std::time::Duration;

use tsubame_core::user::dictionary::{
    MAX_ENTRIES, MAX_ENTRIES_PER_READING, MAX_FILE_BYTES, MAX_READING_CHARS, export_entry,
};
use tsubame_core::user::import::{self, Encoding, ImportFile, ReadError, Source};
use tsubame_core::{PosKind, UserEntry};
use tsubame_ipc::client::{Client, ClientError, ClientOptions};
use tsubame_ipc::proto::{self, ErrorCode};
use tsubame_ipc::settings;
use tsubame_ipc::transport::{Endpoint, TransportError};

use crate::args::{Args, Opt, flag, value};

const ENDPOINT: [Opt; 2] = [value("instance", None), value("runtime-dir", None)];

pub(crate) fn spec(extra: &[Opt]) -> Vec<Opt> {
    ENDPOINT.iter().chain(extra).copied().collect()
}

/// The endpoint of the host these commands talk to: the user's, or with
/// `--instance` and `--runtime-dir` a test or development host's socket.
///
/// On macOS the user's host answers on its socket with its status alone
/// (`docs/ipc-security.md`, "On macOS, also a Mach service"): the tool
/// asks the host's Mach service, as the settings app does, and the host
/// gives it a connection if it is signed as tsubame's command-line tool
/// (`packaging/macos/sign-cli.sh`). That is so for a development build's
/// host; a release's host gives no command-line tool one.
fn endpoint(args: &Args) -> Result<Endpoint, String> {
    let mut endpoint = Endpoint::new();
    if let Some(instance) = args.get("instance") {
        endpoint = endpoint
            .with_instance(instance)
            .map_err(|e| e.to_string())?;
    }
    if let Some(dir) = args.get("runtime-dir") {
        endpoint = endpoint.with_base_dir(dir);
    }
    #[cfg(target_os = "macos")]
    if endpoint == Endpoint::new() {
        endpoint = endpoint
            .with_service(tsubame_ipc::transport::signing::HOST_SERVICE)
            .map_err(|e| e.to_string())?;
    }
    Ok(endpoint)
}

pub(crate) fn connect(args: &Args) -> Result<Client, String> {
    let endpoint = endpoint(args)?;
    let options = ClientOptions {
        call_timeout: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(5),
        ..ClientOptions::default()
    };
    let client =
        Client::connect(&endpoint, options).map_err(|e| match (&e, endpoint.service()) {
            (ClientError::Connect(TransportError::NotRunning), Some(service)) => format!(
                "tsubame-host did not answer through its Mach service ({service}). \
             It is not installed, or this program is not signed as tsubame's command-line \
             tool: the host answers only tsubame's own programs there \
             (packaging/macos/sign-cli.sh signs it; a release's host accepts only programs \
             signed by its team)"
            ),
            _ => explain(e),
        })?;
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
        ClientError::Host(ErrorCode::NotPermitted) => {
            "tsubame-host refused this request on its socket. On macOS the user's host \
             answers its socket with its status alone, and the user's data through its \
             Mach service only (docs/ipc-security.md): leave out --instance and \
             --runtime-dir for the user's host"
                .to_string()
        }
        ClientError::Host(ErrorCode::DictionaryFull) => format!(
            "over the user dictionary's limits ({MAX_ENTRIES} entries, \
             {MAX_ENTRIES_PER_READING} under one reading, \
             {MAX_READING_CHARS} characters of readings)"
        ),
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

/// What a dictionary file contains, before any of it is added: the
/// encoding and program it came from, and what needs saying about its
/// entries. Counts and part-of-speech names only; the words are not
/// echoed.
pub fn render(file: &ImportFile, name: &str) -> String {
    let mut out = String::new();
    let from = match file.source {
        Some(Source::MicrosoftIme) => ", exported by Microsoft IME",
        Some(Source::MacTextReplacements) => ", macOS text replacements",
        _ => "",
    };
    let encoding = file.encoding.map(Encoding::name).unwrap_or("?");
    let _ = writeln!(
        out,
        "{name}: {} entries ({encoding}{from})",
        file.entries.len()
    );
    if file.beyond_limit > 0 {
        let _ = writeln!(
            out,
            "  {} more entries are left out: a user dictionary holds at most {MAX_ENTRIES}",
            file.beyond_limit
        );
    }
    if file.invalid_lines > 0 {
        let shown: Vec<String> = file
            .invalid_line_numbers
            .iter()
            .take(20)
            .map(usize::to_string)
            .collect();
        let more = if file.invalid_lines > shown.len() {
            ", …"
        } else {
            ""
        };
        let (what, at) = if file.source == Some(Source::MacTextReplacements) {
            ("items", "item")
        } else {
            ("lines", "line")
        };
        let _ = writeln!(
            out,
            "  {} {what} are not entries and are left out ({at} {}{more})",
            file.invalid_lines,
            shown.join(", ")
        );
    }
    if file.latin_readings > 0 {
        let _ = writeln!(
            out,
            "  {} text replacements have a reading of ASCII only (for typing in English) and are left out",
            file.latin_readings
        );
    }
    if !file.renamed.is_empty() {
        let total: usize = file.renamed.iter().map(|(_, _, n)| n).sum();
        let _ = writeln!(
            out,
            "  {total} entries have a part of speech that Microsoft IME names differently; \
             they get Google Japanese Input's name:"
        );
        for (from, to, count) in &file.renamed {
            let _ = writeln!(out, "    {count:>6}  {from} -> {to}");
        }
    }
    if file.unconjugated > 0 {
        let _ = writeln!(
            out,
            "  {} verbs and adjectives do not end as the dictionary form of their part of \
             speech does: registered in the form they are written in, without their other forms",
            file.unconjugated
        );
    }
    if file.suppressions > 0 {
        let _ = writeln!(
            out,
            "  {} entries of 抑制単語: the system dictionary's words with that reading \
             and spelling are no longer offered",
            file.suppressions
        );
    }
    if file.suggestion_only > 0 {
        let _ = writeln!(
            out,
            "  {} entries of サジェストのみ: offered as suggestions while typing, never as conversions",
            file.suggestion_only
        );
    }
    if !file.unmapped.is_empty() {
        let total: usize = file.unmapped.iter().map(|(_, n)| n).sum();
        let _ = writeln!(
            out,
            "  {total} entries with a part of speech tsubame does not know: \
             kept under that name, converted as nouns"
        );
        for (name, count) in &file.unmapped {
            let _ = writeln!(out, "    {count:>6}  {name}");
        }
    }
    out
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
        return Err(format!("{file}: {}", ReadError::TooLarge));
    }
    let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let contents = import::read(&bytes).map_err(|e| format!("{file}: {e}"))?;
    print!("{}", render(&contents, file));
    if args.flag("dry-run") {
        println!("nothing was changed (--dry-run)");
        return Ok(());
    }
    let entries = contents.entries;

    let client = connect(&args)?;
    let (mut added, mut duplicates, mut refused) = (0usize, 0usize, 0usize);
    let mut over_limit = 0usize;
    for entry in &entries {
        match client.add_entry(&to_proto(entry)) {
            Ok(true) => added += 1,
            Ok(false) => duplicates += 1,
            // At one of the dictionary's limits, which may be its reading's
            // alone: the next entry may still go in. A full dictionary
            // refuses each of the rest the same way.
            Err(ClientError::Host(ErrorCode::DictionaryFull)) => over_limit += 1,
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
    if over_limit > 0 {
        println!(
            "{over_limit} entries were not added: over the user dictionary's limits \
             ({MAX_ENTRIES} entries, {MAX_ENTRIES_PER_READING} under one reading, \
             {MAX_READING_CHARS} characters of readings)"
        );
        return Err(format!(
            "not every entry was added ({over_limit} over the limits)"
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
        PosKind::SuggestionOnly => {
            " (サジェストのみ: offered as a suggestion while typing, never as a conversion)"
        }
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
/// one Google Japanese Input and Mozc import ([`export_entry`]).
fn list(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(raw, &spec(&[]))?;
    let client = connect(&args)?;
    let mut out = String::new();
    for entry in client.entries().map_err(explain)? {
        let entry = UserEntry {
            reading: entry.reading,
            word: entry.word,
            pos: entry.pos,
            comment: entry.comment,
        };
        export_entry(&mut out, &entry);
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

/// The input history of a host that has one.
fn suggestions_of(client: &Client) -> Option<proto::SuggestionStatus> {
    if client.protocol_version() < 6 {
        return None;
    }
    client.suggestion_status().ok()
}

const SUGGEST_USAGE: &str = "usage: tsubame suggest status|on|off|clear\n       \
     tsubame suggest forget <READING> <TEXT>\n       \
     tsubame suggest hidden\n       \
     tsubame suggest restore <READING> <TEXT>\n\
     The other suggestion settings: tsubame settings set suggest.count <1-9> (and \
     suggest.min-chars, suggest.history, suggest.dictionary)";

/// `tsubame suggest`: the suggestions while typing, and the input history.
pub fn suggest(raw: &[String]) -> Result<(), String> {
    let command = raw.first().map(String::as_str);
    let args = Args::parse(raw.get(1..).unwrap_or(&[]), &spec(&[]))?;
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
            let client = client()?;
            for spec in settings::ALL
                .iter()
                .filter(|spec| spec.name.starts_with("suggest."))
            {
                match client.setting(spec.name) {
                    // A list, not a value: its size.
                    Ok(setting) if spec.name == settings::SUGGEST_HIDDEN => {
                        let hidden = settings::hidden_pairs(&setting.value).count();
                        println!("{:<20}{hidden}", "hidden words");
                    }
                    Ok(setting) => println!("{:<20}{}", spec.name, setting.value),
                    // A host older than the setting.
                    Err(ClientError::Host(ErrorCode::Unsupported)) => {}
                    Err(error) => return Err(explain(error)),
                }
            }
            let status = client.suggestion_status().map_err(explain)?;
            if status.stored {
                println!("{:<20}{}", "history entries", status.history);
                // In private mode nothing is recorded or suggested, as in a
                // password field.
                let private = client.setting(settings::PRIVATE).map_err(explain)?;
                if private.value == "on" {
                    println!(
                        "private mode is on: nothing is suggested or recorded until it is off"
                    );
                }
            } else {
                println!(
                    "the running tsubame-host keeps no user data: no input history, and the \
                     settings are their defaults"
                );
            }
            Ok(())
        }
        (Some(switch @ ("on" | "off")), 0) => {
            client()?
                .set_setting(settings::SUGGEST_SHOW, switch)
                .map_err(explain)?;
            println!("suggestions are {switch}");
            Ok(())
        }
        (Some("clear"), 0) => {
            let client = client()?;
            let before = client.suggestion_status().map_err(explain)?.history;
            client.clear_history().map_err(explain)?;
            println!("forgot {before} entries of the input history");
            Ok(())
        }
        (Some("forget"), 2) => {
            let removed = client()?
                .forget_suggestion(&args.positional[0], &args.positional[1])
                .map_err(explain)?;
            println!("removed {removed} entries from the suggestions");
            Ok(())
        }
        (Some("hidden"), 0) => {
            let list = client()?
                .setting(settings::SUGGEST_HIDDEN)
                .map_err(explain_hidden)?;
            print!("{}", list.value);
            Ok(())
        }
        (Some("restore"), 2) => {
            let client = client()?;
            let list = client
                .setting(settings::SUGGEST_HIDDEN)
                .map_err(explain_hidden)?;
            let (reading, text) = (&args.positional[0], &args.positional[1]);
            let (stay, back) =
                settings::without_hidden(&list.value, |r, t| r == reading && t == text);
            if back == 0 {
                return Err(format!(
                    "{reading} {text} is not among the words taken off the suggestions \
                     (`tsubame suggest hidden` lists them)"
                ));
            }
            client
                .set_setting(settings::SUGGEST_HIDDEN, &stay)
                .map_err(explain_hidden)?;
            println!("{text} is suggested again");
            Ok(())
        }
        _ => Err(SUGGEST_USAGE.to_string()),
    }
}

/// [`explain`], for the list of what was taken off the suggestions.
fn explain_hidden(error: ClientError) -> String {
    match error {
        ClientError::Host(ErrorCode::Unsupported) => {
            "the running tsubame-host is too old to take words of the dictionaries off the \
             suggestions"
                .to_string()
        }
        other => explain(other),
    }
}

const LIVE_USAGE: &str =
    "usage: tsubame live status|on|off|preset <NAME>|enter <twice|shown|convert>|policy <SPEC>";

/// `tsubame live`: the live conversion settings, which are settings of the
/// user's like the others (`tsubame settings`: `live`, `live.preset`,
/// `live.policy`, `live.enter`), and what the running host makes of them.
pub fn live(raw: &[String]) -> Result<(), String> {
    use tsubame_ipc::settings::{LIVE, LIVE_ENTER, LIVE_POLICY, LIVE_PRESET};

    let command = raw.first().map(String::as_str);
    let args = Args::parse(raw.get(1..).unwrap_or(&[]), &spec(&[]))?;
    let argument = || -> Result<&str, String> {
        match args.positional.as_slice() {
            [one] => Ok(one.as_str()),
            _ => Err(LIVE_USAGE.to_string()),
        }
    };
    let client = || -> Result<Client, String> {
        let client = connect(&args)?;
        if client.protocol_version() < 7 {
            return Err("the running tsubame-host is too old for live conversion".to_string());
        }
        Ok(client)
    };
    // Each change is one setting, set as `tsubame settings set` would.
    let set = |changes: &[(&str, &str)]| -> Result<(), String> {
        let client = client()?;
        for (name, value) in changes {
            client
                .set_setting(name, value)
                .map_err(|error| match error {
                    ClientError::Host(ErrorCode::InvalidSetting) => {
                        format!("the host refused `{value}` for {name}")
                    }
                    ClientError::Host(ErrorCode::UserDataUnavailable) => {
                        "the running tsubame-host keeps no user data, and so no settings"
                            .to_string()
                    }
                    other => explain(other),
                })?;
        }
        print_live(&client)
    };
    match command {
        Some("status") if args.positional.is_empty() => print_live(&client()?),
        Some(switch @ ("on" | "off")) if args.positional.is_empty() => set(&[(LIVE, switch)]),
        Some("preset") => {
            let name = argument()?;
            if !tsubame_core::live::PRESETS.contains(&name) {
                return Err(format!(
                    "unknown preset `{name}` (presets: {})",
                    tsubame_core::live::PRESETS.join(", ")
                ));
            }
            // A policy in full would hide the preset: it goes.
            set(&[(LIVE_PRESET, name), (LIVE_POLICY, "")])
        }
        Some("enter") => {
            let name = argument()?;
            if proto::EnterMode::from_name(name).is_none() {
                return Err(format!("`{name}`: expected shown, convert or twice"));
            }
            set(&[(LIVE_ENTER, name)])
        }
        Some("policy") => {
            let spec = argument()?;
            // Checked here first, so that the message says what is wrong.
            tsubame_core::live::Config::parse(spec)?;
            set(&[(LIVE_POLICY, spec)])
        }
        _ => Err(LIVE_USAGE.to_string()),
    }
}

fn print_live(client: &Client) -> Result<(), String> {
    use tsubame_ipc::settings::{LIVE, LIVE_ENTER};

    let status = client.live_status().map_err(explain)?;
    let live = client.setting(LIVE).map_err(explain)?;
    let enter = client.setting(LIVE_ENTER).map_err(explain)?.value;
    println!(
        "live conversion     {}{}",
        if status.enabled { "on" } else { "off" },
        live_origin(live.user_set, live.generation)
    );
    println!("enter               {enter}");
    println!("policy              {}", status.policy);
    if status.enabled {
        match status.patience_millis {
            0 => println!("waits for the model no: the host converts without one"),
            ms => println!(
                "waits for the model {ms} ms at most (from {} answers measured)",
                status.answers
            ),
        }
        println!(
            "a pause is          {} ms (from {} gaps between keys measured)",
            status.pause_millis, status.gaps
        );
    }
    Ok(())
}

/// Where the value of the setting `live` that `tsubame live status` shows
/// comes from.
fn live_origin(user_set: bool, generation: u32) -> &'static str {
    if generation == 0 {
        // The host of elevated programs on Windows, for one.
        " (this host keeps no user data, and has live conversion off)"
    } else if user_set {
        ""
    } else {
        " (the default)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_status_says_where_the_switch_comes_from() {
        assert_eq!(live_origin(false, 1), " (the default)");
        assert_eq!(live_origin(true, 3), "");
        assert!(live_origin(false, 0).contains("no user data"));
    }

    #[test]
    fn the_contents_of_an_export_are_summarized() {
        let text = "\
# a comment
つばめ\t燕\t名詞\t鳥
はしる\t走る\t動詞ラ行五段\t
あかい\t赤い\t形容詞\t
ぐぐる\tググる\t動詞ラ行五段
ぐぐり\tググり\t動詞ラ行五段
ねこ\t猫\t抑制単語\t
めーる\tfoo@example.com\tサジェストのみ\t
ほげ\tホゲ\t謎の品詞\t
ふが\tフガ\t謎の品詞\t
ぴよ\tピヨ\tNoun\t
this line has no tab

\tempty reading\t名詞\t
";
        let file = import::read(text.as_bytes()).unwrap();
        assert_eq!(file.entries.len(), 10);
        assert_eq!(file.invalid_line_numbers, [12, 14]);
        assert_eq!(file.suggestion_only, 1);
        assert_eq!(file.suppressions, 1);
        // `走る`, `赤い` and `ググる` conjugate; `ググり` does not end as a
        // dictionary form does.
        assert_eq!(file.unconjugated, 1);
        assert_eq!(
            file.unmapped,
            [("謎の品詞".to_string(), 2), ("Noun".to_string(), 1)]
        );
        let report = render(&file, "export.txt");
        assert!(
            report.starts_with("export.txt: 10 entries (UTF-8)\n"),
            "{report}"
        );
        assert!(report.contains("2 lines are not entries"), "{report}");
        assert!(report.contains("(line 12, 14)"), "{report}");
        assert!(
            report.contains("1 verbs and adjectives do not end"),
            "{report}"
        );
        assert!(report.contains("     2  謎の品詞\n"), "{report}");
        // The words themselves are not echoed.
        assert!(!report.contains('燕') && !report.contains("example.com"));

        let nothing = import::read(b"").unwrap();
        assert_eq!(render(&nothing, "empty"), "empty: 0 entries (UTF-8)\n");
    }

    #[test]
    fn a_microsoft_ime_export_says_where_it_came_from_and_what_was_renamed() {
        let text = "!Microsoft IME Dictionary Tool\r\n\
                    てすと\tテスト\tさ変名詞\r\n\
                    いみ\t意味\tさ変名詞\r\n\
                    しずか\t静か\t形容動詞\r\n";
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let file = import::read(&bytes).unwrap();
        let report = render(&file, "msime.txt");
        assert!(
            report.starts_with("msime.txt: 3 entries (UTF-16LE, exported by Microsoft IME)\n"),
            "{report}"
        );
        assert!(
            report.contains("3 entries have a part of speech that Microsoft IME names differently"),
            "{report}"
        );
        assert!(
            report.contains("     2  さ変名詞 -> 名詞サ変\n"),
            "{report}"
        );
        assert!(
            report.contains("     1  形容動詞 -> 名詞形動\n"),
            "{report}"
        );
    }
}
