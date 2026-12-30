//! `tsubame settings`, `tsubame keys` and `tsubame romaji`: the user's
//! settings, and the key table and the romaji table among them.
//!
//! The settings are kept by the engine host with the rest of the user's
//! data and read from it by the text service; these commands talk to the
//! running host, as `tsubame userdict` does. Their names, values and
//! defaults are listed in `docs/user-data.md` and come from
//! [`tsubame_ipc::settings`].

use std::io::Read as _;

use tsubame_core::RomajiTable;
use tsubame_core::romaji::TableError;
use tsubame_core::user::dictionary::decode_text;
use tsubame_frontend::keymap::{Action, Keymap, Preset, Problem, Stage};
use tsubame_ipc::client::{Client, ClientError};
use tsubame_ipc::proto::ErrorCode;
use tsubame_ipc::settings::{
    self, KEYS_PRESET, KEYS_TABLE, Kind, MAX_KEY_TABLE_BYTES, MAX_ROMAJI_TABLE_BYTES, ROMAJI_TABLE,
    SUGGEST_HIDDEN, Spec,
};

use crate::args::{Args, flag};
use crate::userdata::{connect, explain, spec};

const SETTINGS_USAGE: &str =
    "usage: tsubame settings [list] | get <NAME> | set <NAME> <VALUE> | reset <NAME>";
const KEYS_USAGE: &str = "usage: tsubame keys show | preset [NAME] | import <FILE> [--complete] [--dry-run] | export | reset";
const ROMAJI_USAGE: &str =
    "usage: tsubame romaji show | import <FILE> [--dry-run] | export | reset";

/// A connection to a host that keeps settings (protocol 5).
fn connect_settings(args: &Args) -> Result<Client, String> {
    let client = connect(args)?;
    if client.protocol_version() < 5 {
        return Err("the running tsubame-host is too old to keep settings; \
             update tsubame and start it again"
            .to_string());
    }
    Ok(client)
}

fn explain_setting(error: ClientError) -> String {
    match error {
        ClientError::Host(ErrorCode::InvalidSetting) => {
            "tsubame-host refused the value (see `tsubame settings list` for what it takes)"
                .to_string()
        }
        ClientError::Host(ErrorCode::Unsupported) => {
            "the running tsubame-host does not know this setting".to_string()
        }
        other => explain(other),
    }
}

fn find(name: &str) -> Result<&'static Spec, String> {
    settings::spec(name).ok_or_else(|| {
        let names: Vec<&str> = settings::ALL.iter().map(|s| s.name).collect();
        format!(
            "there is no setting `{name}`; the settings are {}",
            names.join(", ")
        )
    })
}

/// `tsubame settings ...`
pub fn settings(raw: &[String]) -> Result<(), String> {
    // `tsubame settings` alone, also with options, lists them.
    let (command, rest) = match raw.split_first() {
        Some((first, rest)) if !first.starts_with('-') => (Some(first.as_str()), rest),
        _ => (None, raw),
    };
    let args = Args::parse(rest, &spec(&[]))?;
    match (command, args.positional.as_slice()) {
        (None, []) | (Some("list"), []) => {
            let client = connect_settings(&args)?;
            for spec in settings::ALL {
                let setting = client.setting(spec.name).map_err(explain_setting)?;
                print!("{}", describe(spec, setting.user_set, &setting.value));
            }
            if client
                .setting(KEYS_PRESET)
                .map_err(explain_setting)?
                .generation
                == 0
            {
                println!(
                    "\n(the running tsubame-host keeps no user data: these are the defaults, \
                     with live conversion off, and they cannot be changed there)"
                );
            }
            Ok(())
        }
        (Some("get"), [name]) => {
            let spec = find(name)?;
            let setting = connect_settings(&args)?
                .setting(spec.name)
                .map_err(explain_setting)?;
            print!("{}", setting.value);
            if !setting.value.is_empty() && !setting.value.ends_with('\n') {
                println!();
            }
            Ok(())
        }
        (Some("set"), [name, value]) => {
            let spec = find(name)?;
            if spec.name == SUGGEST_HIDDEN {
                return Err(format!(
                    "{}: words are taken off the suggestions in their list, and `tsubame suggest \
                     restore` puts them back",
                    spec.name
                ));
            }
            let value = normalize(spec, value);
            spec.check(&value)
                .map_err(|why| format!("{}: `{value}` is {why}", spec.name))?;
            if spec.name == ROMAJI_TABLE && !value.is_empty() {
                romaji_table(&value).map_err(|problems| problems.join("\n"))?;
            }
            connect_settings(&args)?
                .set_setting(spec.name, &value)
                .map_err(explain_setting)?;
            println!("{} is now {}", spec.name, shown(spec, &value));
            Ok(())
        }
        (Some("reset"), [name]) => {
            let spec = find(name)?;
            connect_settings(&args)?
                .set_setting(spec.name, "")
                .map_err(explain_setting)?;
            println!("{} is back to its default", spec.name);
            Ok(())
        }
        _ => Err(SETTINGS_USAGE.to_string()),
    }
}

/// Choices are words in lower case; `ATOK` is taken for `atok`.
fn normalize(spec: &Spec, value: &str) -> String {
    match spec.kind {
        Kind::Choice(_) => value.trim().to_ascii_lowercase(),
        Kind::Line { .. } => value.trim().to_string(),
        Kind::Table { .. } => value.to_string(),
    }
}

/// A value as a line can show it: a table by its size.
fn shown(spec: &Spec, value: &str) -> String {
    match spec.kind {
        Kind::Choice(_) => value.to_string(),
        Kind::Line { .. } if value.is_empty() => "empty".to_string(),
        Kind::Line { .. } => value.to_string(),
        Kind::Table { .. } if value.is_empty() => "empty".to_string(),
        Kind::Table { .. } if spec.name == SUGGEST_HIDDEN => {
            format!("{} words", settings::hidden_pairs(value).count())
        }
        Kind::Table { .. } => format!(
            "a table of {} lines ({} bytes)",
            value.lines().count(),
            value.len()
        ),
    }
}

/// What `settings list` prints for one setting.
fn describe(spec: &Spec, user_set: bool, value: &str) -> String {
    let origin = if user_set {
        ""
    } else if value == spec.default {
        " (the default)"
    } else {
        // A host that keeps no user data has live conversion off.
        " (not set)"
    };
    let mut out = format!(
        "{} = {}{origin}\n    {}\n",
        spec.name,
        shown(spec, value),
        spec.summary
    );
    match spec.kind {
        Kind::Choice(words) => {
            out.push_str(&format!(
                "    one of: {} (default {})\n",
                words.join(", "),
                spec.default
            ));
            if !spec.saved {
                out.push_str("    not saved: back to the default whenever tsubame-host starts\n");
            }
        }
        Kind::Line { max_bytes } => {
            out.push_str(&format!(
                "    one line of at most {max_bytes} bytes (default empty)\n"
            ));
        }
        Kind::Table { max_bytes, file } => {
            let edits = match spec.name {
                ROMAJI_TABLE => "`tsubame romaji` edits it",
                SUGGEST_HIDDEN => "`tsubame suggest hidden` lists them",
                _ => "`tsubame keys` edits it",
            };
            out.push_str(&format!(
                "    at most {max_bytes} bytes, kept in {file}; {edits}\n"
            ));
        }
    }
    out
}

/// `tsubame keys ...`
pub fn keys(raw: &[String]) -> Result<(), String> {
    let command = raw.first().map(String::as_str);
    let rest = raw.get(1..).unwrap_or(&[]);
    match command {
        Some("show") => {
            let args = Args::parse(rest, &spec(&[]))?;
            if !args.positional.is_empty() {
                return Err(KEYS_USAGE.to_string());
            }
            let client = connect_settings(&args)?;
            let (preset, table) = current(&client)?;
            let (keymap, problems) = preset.keymap().overlaid(&table);
            eprintln!(
                "the {} preset{}",
                preset.name(),
                if table.is_empty() {
                    String::new()
                } else {
                    format!(
                        " with the user's table over it ({} lines)",
                        table.lines().count()
                    )
                }
            );
            report(&problems);
            print!("{}", keymap.to_table());
            Ok(())
        }
        Some("preset") => {
            let args = Args::parse(rest, &spec(&[]))?;
            let client = connect_settings(&args)?;
            match args.positional.as_slice() {
                [] => {
                    let (preset, table) = current(&client)?;
                    println!("{}", preset.name());
                    if !table.is_empty() {
                        println!(
                            "with the user's table over it ({} lines; `tsubame keys export` prints it)",
                            table.lines().count()
                        );
                    }
                    Ok(())
                }
                [name] => {
                    let preset = Preset::parse(name).ok_or_else(|| {
                        let names: Vec<&str> = Preset::ALL.iter().map(|p| p.name()).collect();
                        format!(
                            "there is no preset `{name}`; the presets are {}",
                            names.join(", ")
                        )
                    })?;
                    client
                        .set_setting(KEYS_PRESET, preset.name())
                        .map_err(explain_setting)?;
                    println!("the key table is now the {} preset", preset.name());
                    let table = client.setting(KEYS_TABLE).map_err(explain_setting)?.value;
                    warn(&preset.keymap().overlaid(&table).0);
                    Ok(())
                }
                _ => Err(KEYS_USAGE.to_string()),
            }
        }
        Some("import") => import(rest),
        Some("export") => {
            let args = Args::parse(rest, &spec(&[]))?;
            if !args.positional.is_empty() {
                return Err(KEYS_USAGE.to_string());
            }
            let table = connect_settings(&args)?
                .setting(KEYS_TABLE)
                .map_err(explain_setting)?
                .value;
            print!("{table}");
            if !table.is_empty() && !table.ends_with('\n') {
                println!();
            }
            Ok(())
        }
        Some("reset") => {
            let args = Args::parse(rest, &spec(&[]))?;
            if !args.positional.is_empty() {
                return Err(KEYS_USAGE.to_string());
            }
            let client = connect_settings(&args)?;
            client
                .set_setting(KEYS_TABLE, "")
                .map_err(explain_setting)?;
            client
                .set_setting(KEYS_PRESET, "")
                .map_err(explain_setting)?;
            println!(
                "the key table is back to the {} preset, with no lines of the user's",
                Preset::default().name()
            );
            Ok(())
        }
        _ => Err(KEYS_USAGE.to_string()),
    }
}

/// The preset and the user's table the host has.
fn current(client: &Client) -> Result<(Preset, String), String> {
    let preset = client.setting(KEYS_PRESET).map_err(explain_setting)?.value;
    let table = client.setting(KEYS_TABLE).map_err(explain_setting)?.value;
    // The host only keeps names it knows; an unknown one would be from a
    // newer host, and the text service falls back to the default too.
    Ok((Preset::parse(&preset).unwrap_or_default(), table))
}

fn import(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(raw, &spec(&[flag("dry-run"), flag("complete")]))?;
    let [file] = args.positional.as_slice() else {
        return Err(KEYS_USAGE.to_string());
    };
    let table = read_table(file)?;
    let complete = args.flag("complete");
    let dry_run = args.flag("dry-run");

    // What the table is laid over: nothing for a complete table, else the
    // preset the host has (the default if a dry run finds no host).
    let client = match connect_settings(&args) {
        Ok(client) => Some(client),
        Err(_) if dry_run => None,
        Err(e) => return Err(e),
    };
    let preset = if complete {
        Preset::None
    } else if let Some(client) = &client {
        current(client)?.0
    } else {
        eprintln!(
            "(tsubame-host is not running: assuming the {} preset)",
            Preset::default().name()
        );
        Preset::default()
    };
    let (own, problems) = Keymap::default().overlaid(&table);
    let (keymap, _) = preset.keymap().overlaid(&table);
    println!(
        "{file}: {} bindings, laid over the {} preset: {} bindings in all",
        own.len(),
        preset.name(),
        keymap.len()
    );
    report(&problems);
    warn(&keymap);
    if dry_run {
        println!("nothing was changed (--dry-run)");
        return Ok(());
    }
    let Some(client) = client else {
        unreachable!("connected unless this is a dry run")
    };
    client
        .set_setting(KEYS_TABLE, &table)
        .map_err(explain_setting)?;
    if complete {
        client
            .set_setting(KEYS_PRESET, Preset::None.name())
            .map_err(explain_setting)?;
    }
    println!(
        "the key table is now {file} over the {} preset; programs that are open pick it up \
         at the next key released in them or when they are next switched to",
        preset.name()
    );
    Ok(())
}

/// Reads a key table: text, UTF-8 or UTF-16 with a byte order mark, no
/// longer than the setting takes.
fn read_table(file: &str) -> Result<String, String> {
    read_text(file, KEYS_TABLE, MAX_KEY_TABLE_BYTES, "a key table")
}

/// Reads the text of a table setting from a file: UTF-8 or UTF-16 with a
/// byte order mark, line ends made `\n`, no longer than the setting takes.
fn read_text(file: &str, name: &str, max_bytes: usize, what: &str) -> Result<String, String> {
    let too_long = || format!("{file}: longer than {what} may be ({max_bytes} bytes)");
    // A table that fits takes at most four bytes in the file for each byte
    // of the setting: a line end, "\n", is "\r\n" in UTF-16. A longer file
    // cannot fit, and reading one byte more tells; a shorter one is read
    // whole, never cut.
    let most = 4 * max_bytes as u64 + 4;
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(most + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{file}: {e}"))?;
    if bytes.len() as u64 > most {
        return Err(too_long());
    }
    let text = decode_text(&bytes).ok_or_else(|| {
        format!("{file}: not text (expected UTF-8, or UTF-16 with a byte order mark)")
    })?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let table = text.replace("\r\n", "\n");
    let spec = settings::spec(name).expect("a setting of the registry");
    spec.check(&table).map_err(|why| match why {
        settings::Invalid::TooLong => too_long(),
        why => format!("{file}: {why}"),
    })?;
    Ok(table)
}

/// `tsubame romaji ...`
pub fn romaji(raw: &[String]) -> Result<(), String> {
    let command = raw.first().map(String::as_str);
    let rest = raw.get(1..).unwrap_or(&[]);
    match command {
        Some("show") | None => {
            let args = Args::parse(rest, &spec(&[]))?;
            if !args.positional.is_empty() {
                return Err(ROMAJI_USAGE.to_string());
            }
            let setting = connect_settings(&args)?
                .setting(ROMAJI_TABLE)
                .map_err(explain_setting)?;
            if !setting.user_set {
                println!(
                    "the built-in romaji table ({} rules); `tsubame romaji export` prints it",
                    RomajiTable::default_table().len()
                );
                return Ok(());
            }
            match romaji_table(&setting.value) {
                Ok((table, _)) => {
                    println!(
                        "the user's romaji table ({} rules); `tsubame romaji export` prints it",
                        table.len()
                    );
                    warn_romaji(&table);
                }
                Err(problems) => {
                    println!(
                        "the built-in romaji table: the user's cannot be typed with \
                         (`tsubame romaji import` a corrected one, or `tsubame romaji reset`)"
                    );
                    for problem in problems {
                        eprintln!("    {problem}");
                    }
                }
            }
            Ok(())
        }
        Some("import") => {
            let args = Args::parse(rest, &spec(&[flag("dry-run")]))?;
            let [file] = args.positional.as_slice() else {
                return Err(ROMAJI_USAGE.to_string());
            };
            let text = read_text(file, ROMAJI_TABLE, MAX_ROMAJI_TABLE_BYTES, "a romaji table")?;
            let (table, skipped) = romaji_table(&text).map_err(|problems| {
                format!(
                    "{file} cannot be used; nothing was changed:\n    {}",
                    problems.join("\n    ")
                )
            })?;
            println!(
                "{file}: {} rules{}",
                table.len(),
                if skipped == 0 {
                    String::new()
                } else {
                    format!(
                        "; {skipped} lines left out, as Google Japanese Input leaves them out \
                         (no tab, no input, or nothing to type)"
                    )
                }
            );
            warn_romaji(&table);
            if args.flag("dry-run") {
                println!("nothing was changed (--dry-run)");
                return Ok(());
            }
            connect_settings(&args)?
                .set_setting(ROMAJI_TABLE, &text)
                .map_err(explain_setting)?;
            println!(
                "the romaji table is now {file}; each program takes it at the next word \
                 typed in it"
            );
            Ok(())
        }
        Some("export") => {
            let args = Args::parse(rest, &spec(&[]))?;
            if !args.positional.is_empty() {
                return Err(ROMAJI_USAGE.to_string());
            }
            let setting = connect_settings(&args)?
                .setting(ROMAJI_TABLE)
                .map_err(explain_setting)?;
            if setting.user_set {
                print!("{}", setting.value);
                if !setting.value.ends_with('\n') {
                    println!();
                }
            } else {
                print!("{}", RomajiTable::default_table().to_user_tsv());
            }
            Ok(())
        }
        Some("reset") => {
            let args = Args::parse(rest, &spec(&[]))?;
            if !args.positional.is_empty() {
                return Err(ROMAJI_USAGE.to_string());
            }
            connect_settings(&args)?
                .set_setting(ROMAJI_TABLE, "")
                .map_err(explain_setting)?;
            println!("the romaji table is the built-in one again");
            Ok(())
        }
        _ => Err(ROMAJI_USAGE.to_string()),
    }
}

/// A romaji table read as the host reads it, or what is wrong with it.
fn romaji_table(text: &str) -> Result<(RomajiTable, usize), Vec<String>> {
    RomajiTable::from_user_tsv(text)
        .map_err(|problems| problems.iter().map(TableError::to_string).collect())
}

/// Says what a romaji table has that tsubame does not type with.
fn warn_romaji(table: &RomajiTable) {
    let capitals = table
        .rules()
        .filter(|(input, _, _)| input.chars().any(|c| c.is_ascii_uppercase()))
        .count();
    if capitals > 0 {
        let rules = if capitals == 1 {
            "1 rule has".to_string()
        } else {
            format!("{capitals} rules have")
        };
        eprintln!(
            "warning: {rules} capital letters in its input; tsubame types a capital as the \
             start of a Latin word, so such a rule is never used (Google Japanese Input gives \
             up its Shift switching for such a table)"
        );
    }
}

/// Lists the lines that are left out.
fn report(problems: &[Problem]) {
    if problems.is_empty() {
        return;
    }
    eprintln!("lines that are left out:");
    for problem in problems {
        eprintln!("    {problem}");
    }
}

/// Says what a table cannot do that a user would miss.
fn warn(keymap: &Keymap) {
    let has = |stage: Stage, wanted: &dyn Fn(Action) -> bool| {
        keymap.bindings().any(|(s, _, a)| s == stage && wanted(a))
    };
    if !has(Stage::Direct, &|a| {
        a == Action::ImeOn || a.name().starts_with("InputMode")
    }) {
        eprintln!(
            "warning: no key turns Japanese input on; only the mode button of the \
             taskbar does"
        );
    }
    if !has(Stage::Composing, &|a| a == Action::Commit) {
        eprintln!("warning: no key commits what is typed");
    }
    if !has(Stage::Converting, &|a| a == Action::Commit) {
        eprintln!("warning: no key commits a conversion");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_described_with_its_values() {
        let preset = settings::spec(KEYS_PRESET).unwrap();
        let default = settings::DEFAULT_KEYS_PRESET;
        let text = describe(preset, false, default);
        assert!(text.starts_with(&format!("keys.preset = {default} (the default)\n")));
        assert!(text.contains(&format!(
            "one of: ms-ime, atok, kotoeri, none (default {default})"
        )));
        let table = settings::spec(KEYS_TABLE).unwrap();
        assert!(
            describe(table, true, "a\tb\tc\nd\te\tf\n")
                .starts_with("keys.table = a table of 2 lines (12 bytes)\n")
        );
        // Live conversion in a host that keeps no user data.
        let live = settings::spec(settings::LIVE).unwrap();
        assert!(describe(live, false, "on").starts_with("live = on (the default)\n"));
        assert!(describe(live, false, "off").starts_with("live = off (not set)\n"));
        assert!(describe(live, true, "off").starts_with("live = off\n"));
        assert_eq!(normalize(preset, " ATOK "), "atok");
        assert_eq!(normalize(table, " x "), " x ");
    }

    #[test]
    fn a_table_file_is_read_whole_or_refused_as_too_long() {
        let path = std::env::temp_dir().join(format!("tsubame-cli-table-{}", std::process::id()));
        let file = path.to_str().unwrap();
        let read = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            read_text(file, ROMAJI_TABLE, MAX_ROMAJI_TABLE_BYTES, "a romaji table")
        };

        // UTF-16 with "\r\n" takes 2.5 times the bytes of the setting here,
        // more than twice the limit, and still fits: the last line is kept.
        let mut text = "a\tb\r\n".repeat(12_000);
        text.push_str("zz\tend\r\n");
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        assert!(utf16.len() > 2 * MAX_ROMAJI_TABLE_BYTES + 4);
        let table = read(&utf16).unwrap();
        assert!(table.len() <= MAX_ROMAJI_TABLE_BYTES);
        assert!(
            table.ends_with("b\nzz\tend\n"),
            "{:?}",
            &table[table.len() - 20..]
        );

        // Too long, whether it is cut in a character or not.
        for text in [
            "か".repeat(70_000),
            "か".repeat(17_000),
            "a".repeat(300_000),
        ] {
            let why = read(text.as_bytes()).unwrap_err();
            assert!(
                why.ends_with("longer than a romaji table may be (49152 bytes)"),
                "{why}"
            );
        }
        std::fs::remove_file(&path).unwrap();
    }
}
