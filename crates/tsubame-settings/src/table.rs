//! The user's own tables: the romaji table (`romaji.table`) and the key
//! table (`keys.table`). What is in use; a file read and described before
//! it is used, as `tsubame romaji import --dry-run` and `tsubame keys
//! import --dry-run` describe it; using it; writing the table in use to a
//! file; and going back to the built-in table.
//!
//! A file is untrusted. It is read here only to say what it holds, with the
//! readers that will use it (the core's romaji table, which the host uses;
//! the frontend's key table, which the text service uses), so that what
//! the window says is what will happen. What is sent to the host is the
//! text, unchanged, and the host checks it again: its answer is what the
//! window shows.

use std::io::{self, Read};
use std::path::Path;

use tsubame_core::RomajiTable;
use tsubame_core::romaji::{MAX_USER_INPUT_CHARS, MAX_USER_OUTPUT_CHARS, MAX_USER_RULES};
use tsubame_core::user::dictionary::decode_text;
use tsubame_frontend::keymap::{Action, Keymap, Preset, Problem, Stage};
use tsubame_ipc::settings::{self as user_settings, Invalid, KEYS_PRESET, KEYS_TABLE, Kind};

use crate::host::{HostError, UserDataHost};

/// One of the user's tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// The romaji table, in Google Japanese Input's format, in the place
    /// of the built-in one.
    Romaji,
    /// The user's key bindings, in Google Japanese Input's keymap format,
    /// laid over the key preset.
    Keys,
}

impl Table {
    /// The name of the setting that holds it.
    pub fn setting(self) -> &'static str {
        match self {
            Table::Romaji => user_settings::ROMAJI_TABLE,
            Table::Keys => KEYS_TABLE,
        }
    }

    fn spec(self) -> &'static user_settings::Spec {
        user_settings::spec(self.setting()).expect("a setting of the registry")
    }

    /// The longest table the setting takes, in bytes.
    pub fn max_bytes(self) -> usize {
        match self.spec().kind {
            Kind::Table { max_bytes, .. } => max_bytes,
            Kind::Choice(_) | Kind::Line { .. } => 0,
        }
    }
}

/// Why a file cannot be read as a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// It could not be read at all.
    Io(io::ErrorKind),
    /// It is longer than the setting takes.
    TooLong,
    /// It is neither UTF-8 nor UTF-16 with a byte order mark.
    NotText,
    /// It has a control character other than a tab or a line end.
    ControlCharacter,
}

/// Reads a table from a file, as the command line does: UTF-8, or UTF-16
/// with a byte order mark; line ends made `\n`; no longer than the setting
/// takes. A file that cannot fit is not read to its end.
pub fn read(path: &Path, table: Table) -> Result<String, ReadError> {
    // A table that fits takes at most four bytes in the file for each byte
    // of the setting ("\n" is "\r\n" in UTF-16); one byte more tells.
    let most = 4 * table.max_bytes() as u64 + 4;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(most + 1).read_to_end(&mut bytes))
        .map_err(|e| ReadError::Io(e.kind()))?;
    if bytes.len() as u64 > most {
        return Err(ReadError::TooLong);
    }
    decode(&bytes, table)
}

/// [`read`], from the bytes of the file.
pub fn decode(bytes: &[u8], table: Table) -> Result<String, ReadError> {
    let text = decode_text(bytes).ok_or(ReadError::NotText)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let text = text.replace("\r\n", "\n");
    match table.spec().check(&text) {
        Ok(()) => Ok(text),
        Err(Invalid::TooLong) => Err(ReadError::TooLong),
        Err(_) => Err(ReadError::ControlCharacter),
    }
}

/// What is in use, as the host has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InUse {
    /// The built-in romaji table, with its number of rules.
    BuiltInRomaji { rules: usize },
    /// The user's romaji table, with its number of rules.
    OwnRomaji { rules: usize },
    /// The user's romaji table cannot be typed with (its file was edited
    /// by hand): the built-in one is used.
    UnusableRomaji,
    /// A key preset, and the number of lines of the user's own table laid
    /// over it (0: none).
    Keys { preset: Preset, lines: usize },
}

/// What is in use now.
pub fn in_use(host: &dyn UserDataHost, table: Table) -> Result<InUse, HostError> {
    let value = host.setting(table.setting())?;
    Ok(match table {
        Table::Romaji if value.is_empty() => InUse::BuiltInRomaji {
            rules: RomajiTable::default_table().len(),
        },
        Table::Romaji => match RomajiTable::from_user_tsv(&value) {
            Ok((rules, _)) => InUse::OwnRomaji { rules: rules.len() },
            Err(_) => InUse::UnusableRomaji,
        },
        Table::Keys => InUse::Keys {
            // The host keeps only names it knows; one it does not would be
            // a newer host's, and the text service uses the default then.
            preset: Preset::parse(&host.setting(KEYS_PRESET)?).unwrap_or_default(),
            lines: value.lines().count(),
        },
    })
}

/// A file read and described, before it is used.
#[derive(Debug, Clone)]
pub struct Preview {
    text: String,
    report: Report,
}

/// What a file holds and what using it would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    Romaji(RomajiReport),
    Keys(KeysReport),
}

/// A romaji table, as the host will read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RomajiReport {
    /// Its rules.
    pub rules: usize,
    /// Lines left out, as Google Japanese Input leaves them out: no tab,
    /// no input, or nothing to type.
    pub skipped: usize,
    /// Rules with a capital letter in their input. tsubame types a capital
    /// as the start of a Latin word, so such a rule is never used.
    pub capitals: usize,
    /// Why the table cannot be used, line by line (as many as the reader
    /// reports); empty if it can be.
    pub refused: Vec<Refusal>,
}

/// A line that makes a romaji table unusable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// 1-based; 0 for the table as a whole.
    pub line: usize,
    pub why: RomajiWhy,
}

/// Why a romaji table cannot be used: the reader's limits, which keep a
/// key from costing without bound whoever wrote the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RomajiWhy {
    /// It has no rules (Google Japanese Input refuses that too).
    NoRules,
    /// More than [`MAX_USER_RULES`] rules (Google Japanese Input's limit
    /// too).
    TooManyRules,
    /// An input longer than [`MAX_USER_INPUT_CHARS`] characters.
    InputTooLong,
    /// An output longer than [`MAX_USER_OUTPUT_CHARS`] characters.
    OutputTooLong,
    /// A next input (the third field) no shorter than the input: typing
    /// could go on for ever.
    NextInputTooLong,
    /// A reason this program does not know, in the reader's words.
    Other(String),
}

/// A key table, as the text service will read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeysReport {
    /// The bindings the file makes by itself.
    pub own: usize,
    /// What it is laid over: the preset in use, or [`Preset::None`] when it
    /// is used alone.
    pub over: Preset,
    /// Whether it is used alone (`tsubame keys import --complete`): the
    /// preset becomes `none`.
    pub alone: bool,
    /// The bindings in all, the preset's and the file's.
    pub all: usize,
    /// Lines left out, and why (as many as the reader reports).
    pub left_out: Vec<Problem>,
    /// No key turns Japanese input on (only the mode button of the
    /// taskbar does).
    pub no_ime_on: bool,
    /// No key commits what is typed.
    pub no_commit: bool,
    /// No key commits a conversion.
    pub no_commit_conversion: bool,
}

impl Preview {
    /// A romaji table: what `tsubame romaji import --dry-run` says of it.
    pub fn romaji(text: String) -> Preview {
        let report = match RomajiTable::from_user_tsv(&text) {
            Ok((table, skipped)) => RomajiReport {
                rules: table.len(),
                skipped,
                capitals: table
                    .rules()
                    .filter(|(input, _, _)| input.chars().any(|c| c.is_ascii_uppercase()))
                    .count(),
                refused: Vec::new(),
            },
            Err(problems) => RomajiReport {
                rules: 0,
                skipped: 0,
                capitals: 0,
                refused: problems
                    .iter()
                    .map(|problem| Refusal {
                        line: problem.line,
                        why: romaji_why(&text, problem.line, &problem.message),
                    })
                    .collect(),
            },
        };
        Preview {
            text,
            report: Report::Romaji(report),
        }
    }

    /// A key table laid over `preset`, or alone: what `tsubame keys import
    /// --dry-run [--complete]` says of it.
    pub fn keys(text: String, preset: Preset, alone: bool) -> Preview {
        let over = if alone { Preset::None } else { preset };
        let (own, left_out) = Keymap::default().overlaid(&text);
        let (keymap, _) = over.keymap().overlaid(&text);
        let has = |stage: Stage, wanted: &dyn Fn(Action) -> bool| {
            keymap.bindings().any(|(s, _, a)| s == stage && wanted(a))
        };
        let report = KeysReport {
            own: own.len(),
            over,
            alone,
            all: keymap.len(),
            left_out,
            no_ime_on: !has(Stage::Direct, &|a| {
                a == Action::ImeOn || a.name().starts_with("InputMode")
            }),
            no_commit: !has(Stage::Composing, &|a| a == Action::Commit),
            no_commit_conversion: !has(Stage::Converting, &|a| a == Action::Commit),
        };
        Preview {
            text,
            report: Report::Keys(report),
        }
    }

    pub fn table(&self) -> Table {
        match self.report {
            Report::Romaji(_) => Table::Romaji,
            Report::Keys(_) => Table::Keys,
        }
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    /// The text of the file, as it would be sent.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the table can be used. A romaji table that would be refused
    /// cannot; a key table always can (the lines left out are left out).
    pub fn usable(&self) -> bool {
        match &self.report {
            Report::Romaji(report) => report.refused.is_empty(),
            Report::Keys(_) => true,
        }
    }

    /// Uses the table: sends its text to the host, which checks it again.
    /// A key table used alone makes the preset `none` too.
    pub fn apply(&self, host: &dyn UserDataHost) -> Result<(), HostError> {
        if !self.usable() {
            return Err(HostError::Refused);
        }
        host.set_setting(self.table().setting(), &self.text)?;
        if let Report::Keys(report) = &self.report
            && report.alone
        {
            host.set_setting(KEYS_PRESET, Preset::None.name())?;
        }
        Ok(())
    }
}

/// Why the reader refused line `line` of `text`, which it said in
/// `message`. The reader's reasons are found again from the line itself,
/// in the order the reader looks for them (`RomajiTable::from_user_tsv`);
/// the tests check that each comes out as the reader says it.
///
/// This repeats the reader's checks because the core gives its reasons only
/// as English text. Once the core's `TableError` carries a typed reason, as
/// the key table's problems do (`tsubame_frontend::keymap::Why`), this
/// function and its tests should go and the window should use that reason.
fn romaji_why(text: &str, line: usize, message: &str) -> RomajiWhy {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if line == 0 {
        return RomajiWhy::NoRules;
    }
    let mut rows = 0usize;
    for (index, row) in text.split('\n').enumerate().take(line) {
        let row = row.trim_end_matches(['\r', '\n']);
        let mut fields = row.split('\t');
        let input = fields.next().unwrap_or("");
        let Some(output) = fields.next() else {
            continue;
        };
        let pending = fields.next().unwrap_or("");
        if input.is_empty() || (output.is_empty() && pending.is_empty()) {
            continue;
        }
        rows += 1;
        if index + 1 < line {
            continue;
        }
        let chars = |s: &str| s.chars().count();
        return if rows > MAX_USER_RULES {
            RomajiWhy::TooManyRules
        } else if chars(output) > MAX_USER_OUTPUT_CHARS {
            RomajiWhy::OutputTooLong
        } else if chars(input) > MAX_USER_INPUT_CHARS {
            RomajiWhy::InputTooLong
        } else if chars(pending) >= chars(input) {
            RomajiWhy::NextInputTooLong
        } else {
            RomajiWhy::Other(message.to_string())
        };
    }
    RomajiWhy::Other(message.to_string())
}

/// What writing a table to a file came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportError {
    Host(HostError),
    Io(io::ErrorKind),
    /// The user has no key table of their own: there is nothing to write.
    Nothing,
}

/// The table in use, as text in the format it is read in: the user's
/// romaji table, or the built-in one (`tsubame romaji export`); the user's
/// own key lines (`tsubame keys export`), [`ExportError::Nothing`] if there
/// are none.
pub fn export_text(host: &dyn UserDataHost, table: Table) -> Result<String, ExportError> {
    let mut value = host.setting(table.setting()).map_err(ExportError::Host)?;
    if value.is_empty() {
        match table {
            Table::Romaji => value = RomajiTable::default_table().to_user_tsv(),
            Table::Keys => return Err(ExportError::Nothing),
        }
    }
    if !value.ends_with('\n') {
        value.push('\n');
    }
    Ok(value)
}

/// Writes [`export_text`] to `path`, which the user chose: UTF-8, as
/// Google Japanese Input writes its tables. Returns the number of lines.
pub fn export(host: &dyn UserDataHost, table: Table, path: &Path) -> Result<usize, ExportError> {
    let text = export_text(host, table)?;
    std::fs::write(path, &text).map_err(|e| ExportError::Io(e.kind()))?;
    Ok(text.lines().count())
}

/// Back to the built-in table (`tsubame romaji reset`). For the key table,
/// as `tsubame keys reset`: the user's lines go and the preset is the
/// default again.
pub fn reset(host: &dyn UserDataHost, table: Table) -> Result<(), HostError> {
    host.set_setting(table.setting(), "")?;
    if table == Table::Keys {
        host.set_setting(KEYS_PRESET, "")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_as_the_command_line_reads_it() {
        assert_eq!(
            decode(b"a\t\xe3\x81\x82\r\n", Table::Romaji),
            Ok("a\tあ\n".to_string())
        );
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend("ka\tか\r\n".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode(&utf16, Table::Romaji), Ok("ka\tか\n".to_string()));
        assert_eq!(
            decode(b"\xef\xbb\xbfa\tb", Table::Keys),
            Ok("a\tb".to_string())
        );
        assert_eq!(decode(b"\x82\xa0", Table::Romaji), Err(ReadError::NotText));
        assert_eq!(
            decode(b"a\t\x07", Table::Romaji),
            Err(ReadError::ControlCharacter)
        );
        let long = "a\tb\n".repeat(Table::Keys.max_bytes() / 4 + 1);
        assert_eq!(
            decode(long.as_bytes(), Table::Keys),
            Err(ReadError::TooLong)
        );
        assert_eq!(Table::Keys.max_bytes(), 32 * 1024);
        assert_eq!(Table::Romaji.max_bytes(), 49_152);
    }

    #[test]
    fn a_romaji_table_is_described_before_it_is_used() {
        let preview =
            Preview::romaji("ka\tか\nKA\tカ\nno tab\n\tempty input\nnn\tん\n".to_string());
        assert!(preview.usable());
        assert_eq!(
            preview.report(),
            &Report::Romaji(RomajiReport {
                rules: 3,
                skipped: 2,
                capitals: 1,
                refused: Vec::new(),
            })
        );
    }

    #[test]
    fn each_reason_for_refusing_a_romaji_table_is_the_readers() {
        // Each refused table, the reason found here, and a piece of what the
        // reader itself says: if the reader changes its checks, this fails.
        let long_input = format!("{}\tx\n", "a".repeat(MAX_USER_INPUT_CHARS + 1));
        let long_output = format!("a\t{}\n", "あ".repeat(MAX_USER_OUTPUT_CHARS + 1));
        let mut many = String::new();
        for n in 0..=MAX_USER_RULES {
            many.push_str(&format!("x{n}\tあ\n"));
        }
        let cases: [(&str, String, usize, RomajiWhy, &str); 5] = [
            (
                "empty",
                "\n\n".to_string(),
                0,
                RomajiWhy::NoRules,
                "no rules",
            ),
            (
                "input",
                format!("ka\tか\n{long_input}"),
                2,
                RomajiWhy::InputTooLong,
                "input is longer",
            ),
            (
                "output",
                long_output,
                1,
                RomajiWhy::OutputTooLong,
                "output is longer",
            ),
            (
                "next input",
                "ka\tか\nn\tん\tnn\n".to_string(),
                2,
                RomajiWhy::NextInputTooLong,
                "must be shorter",
            ),
            (
                "rules",
                many,
                MAX_USER_RULES + 1,
                RomajiWhy::TooManyRules,
                "more than",
            ),
        ];
        for (name, text, line, why, said) in cases {
            let problems = RomajiTable::from_user_tsv(&text).unwrap_err();
            assert!(problems[0].message.contains(said), "{name}: {problems:?}");
            let preview = Preview::romaji(text);
            assert!(!preview.usable(), "{name}");
            let Report::Romaji(report) = preview.report() else {
                panic!("{name}");
            };
            assert_eq!(report.refused[0], Refusal { line, why }, "{name}");
        }
        // A byte order mark counts as nothing.
        let preview = Preview::romaji("\u{feff}n\tん\tnn\n".to_string());
        let Report::Romaji(report) = preview.report() else {
            panic!()
        };
        assert_eq!(report.refused[0].why, RomajiWhy::NextInputTooLong);
        assert_eq!(
            romaji_why("ka\tか\n", 1, "something new"),
            RomajiWhy::Other("something new".to_string())
        );
    }

    #[test]
    fn a_key_table_is_described_over_the_preset_or_alone() {
        let text = "status\tkey\tcommand\n\
                    Composition\tCtrl k\tCommit\n\
                    Composition\tCtrl j\tFlyAway\n";
        let over = Preview::keys(text.to_string(), Preset::MsIme, false);
        let Report::Keys(report) = over.report() else {
            panic!()
        };
        assert!(over.usable());
        assert_eq!(report.own, 1);
        assert_eq!(report.over, Preset::MsIme);
        assert!(report.all > 50, "{}", report.all);
        assert_eq!(report.left_out.len(), 1);
        assert_eq!(report.left_out[0].line, 3);
        assert!(!report.no_ime_on && !report.no_commit && !report.no_commit_conversion);

        let alone = Preview::keys(text.to_string(), Preset::Atok, true);
        let Report::Keys(report) = alone.report() else {
            panic!()
        };
        assert_eq!(
            (report.over, report.alone, report.all),
            (Preset::None, true, 1)
        );
        assert!(report.no_ime_on && !report.no_commit && report.no_commit_conversion);
    }
}
