//! Minimal command-line argument parsing.

use std::collections::HashMap;

/// Parsed arguments of one subcommand.
#[derive(Debug, Default)]
pub struct Args {
    values: HashMap<&'static str, Vec<String>>,
    flags: Vec<&'static str>,
    pub positional: Vec<String>,
}

/// Describes one option: its names and whether it takes a value.
#[derive(Debug, Clone, Copy)]
pub struct Opt {
    pub long: &'static str,
    pub short: Option<char>,
    pub takes_value: bool,
}

pub const fn value(long: &'static str, short: Option<char>) -> Opt {
    Opt {
        long,
        short,
        takes_value: true,
    }
}

pub const fn flag(long: &'static str) -> Opt {
    Opt {
        long,
        short: None,
        takes_value: false,
    }
}

impl Args {
    /// Parses `raw` against `spec`. `--name value`, `--name=value`, `-n value`
    /// and a literal `--` (end of options) are understood.
    pub fn parse(raw: &[String], spec: &[Opt]) -> Result<Args, String> {
        let mut args = Args::default();
        let mut iter = raw.iter();
        let mut options_done = false;
        while let Some(arg) = iter.next() {
            if options_done || arg == "-" || !arg.starts_with('-') {
                args.positional.push(arg.clone());
                continue;
            }
            if arg == "--" {
                options_done = true;
                continue;
            }
            let (name, inline) = match arg.strip_prefix("--") {
                Some(long) => match long.split_once('=') {
                    Some((name, value)) => (name.to_string(), Some(value.to_string())),
                    None => (long.to_string(), None),
                },
                None => (arg[1..].to_string(), None),
            };
            let is_long = arg.starts_with("--");
            let opt = spec.iter().find(|o| {
                if is_long {
                    o.long == name
                } else {
                    o.short.is_some_and(|c| c.to_string() == name)
                }
            });
            let Some(opt) = opt else {
                return Err(format!("unknown option `{arg}`"));
            };
            if opt.takes_value {
                let value = match inline {
                    Some(value) => value,
                    None => iter
                        .next()
                        .cloned()
                        .ok_or_else(|| format!("option `{arg}` needs a value"))?,
                };
                args.values.entry(opt.long).or_default().push(value);
            } else {
                if inline.is_some() {
                    return Err(format!("option `--{}` does not take a value", opt.long));
                }
                args.flags.push(opt.long);
            }
        }
        Ok(args)
    }

    pub fn flag(&self, long: &str) -> bool {
        self.flags.contains(&long)
    }

    /// The last value given for an option.
    pub fn get(&self, long: &str) -> Option<&str> {
        self.values
            .get(long)
            .and_then(|v| v.last())
            .map(String::as_str)
    }

    /// Every value given for a repeatable option.
    pub fn all(&self, long: &str) -> &[String] {
        self.values.get(long).map_or(&[], Vec::as_slice)
    }

    /// A numeric option with a default.
    pub fn number(&self, long: &str, default: usize) -> Result<usize, String> {
        match self.get(long) {
            None => Ok(default),
            Some(text) => text
                .parse()
                .map_err(|_| format!("`--{long}` expects a number, got `{text}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    const SPEC: &[Opt] = &[
        value("dict", Some('d')),
        value("count", Some('n')),
        flag("romaji"),
    ];

    #[test]
    fn parses_options_and_positionals() {
        let args = Args::parse(
            &strings(&["--dict", "a.dic", "-n", "5", "--romaji", "kyou", "--", "-x"]),
            SPEC,
        )
        .unwrap();
        assert_eq!(args.get("dict"), Some("a.dic"));
        assert_eq!(args.number("count", 1), Ok(5));
        assert!(args.flag("romaji"));
        assert_eq!(args.positional, strings(&["kyou", "-x"]));
    }

    #[test]
    fn supports_equals_and_defaults() {
        let args = Args::parse(&strings(&["--count=3"]), SPEC).unwrap();
        assert_eq!(args.number("count", 1), Ok(3));
        assert_eq!(args.get("dict"), None);
        assert!(!args.flag("romaji"));
    }

    #[test]
    fn reports_errors() {
        assert!(Args::parse(&strings(&["--nope"]), SPEC).is_err());
        assert!(Args::parse(&strings(&["--dict"]), SPEC).is_err());
        assert!(Args::parse(&strings(&["--romaji=1"]), SPEC).is_err());
        let args = Args::parse(&strings(&["--count", "x"]), SPEC).unwrap();
        assert!(args.number("count", 1).is_err());
    }
}
