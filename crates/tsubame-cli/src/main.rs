//! `tsubame`: command-line front end to the tsubame core.
//!
//! Converts readings, builds dictionaries and runs the benchmarks.

#![forbid(unsafe_code)]

mod args;
mod bench;
mod json;

use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use args::{Args, Opt, flag, value};
use tsubame_core::{
    Composer, Dictionary, DictionarySource, MozcSource, Request, Session, build_to_file,
};

const USAGE: &str = "\
tsubame: Japanese input method core, command-line tools

USAGE:
    tsubame convert [OPTIONS] [TEXT]...
    tsubame dict build --mozc <DIR> --output <FILE>
    tsubame dict info <FILE> [--verify]
    tsubame bench accuracy --data <FILE> [OPTIONS]
    tsubame bench latency --data <FILE> [OPTIONS]
    tsubame bench ipc [OPTIONS]
    tsubame bench derive --knbc <DIR> --output <DIR>

COMMON OPTIONS:
    -d, --dict <FILE>     Compiled dictionary [default: $TSUBAME_DICT or data/tsubame.dic]

convert: convert readings given as arguments, or one per line on standard input
    -r, --romaji          TEXT is romaji keystrokes instead of kana
    -n, --count <N>       Number of candidates [default: 5]
    -p, --prefix <TEXT>   Only candidates that start with TEXT
    -c, --context <TEXT>  Text before the cursor
        --segments        Show how each candidate is split into words

dict build: compile dictionary sources into one binary file
        --mozc <DIR>      Directory with Mozc's dictionary_oss files
    -o, --output <FILE>   Where to write the compiled dictionary
        --note <K=V>      Extra metadata line to record (repeatable)

dict info: print the header of a compiled dictionary
        --verify          Also read the whole file and check it

bench accuracy: top-1 accuracy and character error rate, with 95% intervals
        --data <FILE>     AJIMEE-Bench evaluation_items.json, or a file written
                          by `bench derive`
    -n, --count <N>       Also report top-N accuracy [default: 10]
        --summary         Totals only: no breakdown, no failure kinds
        --no-context      Do not pass the items' left context to the converter
        --failures        List the items that were converted wrongly
        --dump <FILE>     Write one tab-separated line per item to FILE
        --baseline <FILE> Compare item by item with an earlier --dump
        --fail-under <P>  Exit with an error if top-1 accuracy is below P percent

bench latency: per-call latency percentiles and cold-start time
        --data <FILE>     AJIMEE-Bench evaluation_items.json (source of readings)
        --rounds <N>      Passes over the readings [default: 20]
        --spawn <N>       Process launches to time, 0 to skip [default: 20]
        --host <FILE>     Engine host to time keystrokes through
                          [default: tsubame-host next to this program]
        --no-ipc          Skip the part that goes through the engine host

bench ipc: only the part of `bench latency` that goes through the engine host
        --data <FILE>     AJIMEE-Bench evaluation_items.json [default: built-in readings]
        --rounds <N>      Passes over the readings [default: 20]
        --host <FILE>     Engine host [default: tsubame-host next to this program]

bench derive: build the dev and held-out evaluation sets from the KNB corpus
        --knbc <DIR>      The corpus1 directory of KNBC_v1.0_090925_utf8
    -o, --output <DIR>    Where to write knbc-dev.json and knbc-heldout.json
        --allow-mismatch  Write the files even if they are not the reference set
";

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    match run(&raw) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(raw: &[String]) -> Result<(), String> {
    let command = raw.first().map(String::as_str);
    let sub = raw.get(1).map(String::as_str);
    match (command, sub) {
        (Some("convert"), _) => convert(&raw[1..]),
        (Some("dict"), Some("build")) => dict_build(&raw[2..]),
        (Some("dict"), Some("info")) => dict_info(&raw[2..]),
        (Some("bench"), Some("accuracy")) => bench_accuracy(&raw[2..]),
        (Some("bench"), Some("latency")) => bench_latency(&raw[2..]),
        (Some("bench"), Some("ipc")) => bench_ipc(&raw[2..]),
        (Some("bench"), Some("derive")) => bench_derive(&raw[2..]),
        (Some("help" | "--help" | "-h"), _) | (None, _) => {
            print!("{USAGE}");
            Ok(())
        }
        (Some("--version" | "-V"), _) => {
            println!("tsubame {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => Err(format!(
            "unknown command `{}`; run `tsubame help` for usage",
            raw.join(" ")
        )),
    }
}

const DICT: Opt = value("dict", Some('d'));

fn dict_path(args: &Args) -> String {
    args.get("dict")
        .map(str::to_string)
        .or_else(|| std::env::var("TSUBAME_DICT").ok())
        .unwrap_or_else(|| "data/tsubame.dic".to_string())
}

fn open_dict(args: &Args) -> Result<(String, Arc<Dictionary>), String> {
    let path = dict_path(args);
    let dict = Dictionary::open(&path).map_err(|e| {
        format!("{path}: {e}\n(build one with `tsubame dict build`, see the README)")
    })?;
    Ok((path, Arc::new(dict)))
}

fn convert(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            DICT,
            Opt {
                long: "romaji",
                short: Some('r'),
                takes_value: false,
            },
            value("count", Some('n')),
            value("prefix", Some('p')),
            value("context", Some('c')),
            flag("segments"),
        ],
    )?;
    let (_, dict) = open_dict(&args)?;
    let count = args.number("count", 5)?;
    let prefix = args.get("prefix").unwrap_or("");
    let context = args.get("context").unwrap_or("");
    let mut session = Session::new(dict);
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    let mut convert_one = |text: &str| -> Result<(), String> {
        let reading = if args.flag("romaji") {
            let mut composer = Composer::new();
            composer.push_str(text);
            composer.reading()
        } else {
            tsubame_core::kana::to_hiragana(text)
        };
        let request = Request::new(&reading)
            .n_best(count)
            .prefix(prefix)
            .left_context(context);
        let candidates = session.convert(&request);
        let io = |e: std::io::Error| e.to_string();
        if args.flag("romaji") {
            writeln!(out, "# {reading}").map_err(io)?;
        }
        if candidates.is_empty() {
            writeln!(out, "(no candidates)").map_err(io)?;
        }
        for candidate in &candidates {
            if args.flag("segments") {
                let split: Vec<String> = candidate
                    .segments
                    .iter()
                    .map(|s| format!("{}({})", s.surface, s.reading))
                    .collect();
                writeln!(
                    out,
                    "{}\t{}\t{}",
                    candidate.text,
                    candidate.cost,
                    split.join(" ")
                )
                .map_err(io)?;
            } else {
                writeln!(out, "{}", candidate.text).map_err(io)?;
            }
        }
        Ok(())
    };

    if args.positional.is_empty() {
        let stdin = std::io::stdin();
        if stdin.is_terminal() {
            eprintln!("reading one reading per line from standard input (Ctrl-D to end)");
        }
        for line in stdin.lock().lines() {
            let line = line.map_err(|e| e.to_string())?;
            let line = line.trim();
            if !line.is_empty() {
                convert_one(line)?;
            }
        }
    } else {
        for text in &args.positional {
            convert_one(text)?;
        }
    }
    Ok(())
}

fn dict_build(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            value("mozc", None),
            value("output", Some('o')),
            value("note", None),
        ],
    )?;
    let Some(dir) = args.get("mozc") else {
        return Err("`dict build` needs a source: --mozc <DIR>".to_string());
    };
    let Some(output) = args.get("output") else {
        return Err("`dict build` needs --output <FILE>".to_string());
    };
    let mut source = MozcSource::new(dir);
    for note in args.all("note") {
        if !note.contains('=') || note.contains('\n') {
            return Err(format!("--note expects KEY=VALUE, got `{note}`"));
        }
        source.extra_description.push_str(note);
        source.extra_description.push('\n');
    }

    let started = Instant::now();
    let data = source.load().map_err(|e| e.to_string())?;
    let loaded = started.elapsed();
    let stats = build_to_file(data, std::path::Path::new(output)).map_err(|e| e.to_string())?;
    println!(
        "wrote {output}: {:.1} MiB",
        stats.bytes as f64 / (1024.0 * 1024.0)
    );
    println!(
        "  {} entries ({} in the source), {} readings, {} surfaces",
        stats.entries, stats.source_entries, stats.readings, stats.surfaces
    );
    println!(
        "  {} trie nodes, {} context classes",
        stats.nodes, stats.classes
    );
    println!(
        "  read sources in {:.1} s, compiled in {:.1} s",
        loaded.as_secs_f64(),
        (started.elapsed() - loaded).as_secs_f64()
    );
    Ok(())
}

fn dict_info(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(raw, &[flag("verify")])?;
    let Some(path) = args.positional.first() else {
        return Err("`dict info` needs a dictionary file".to_string());
    };
    let dict = Dictionary::open(path).map_err(|e| format!("{path}: {e}"))?;
    println!("{path}");
    println!(
        "  size            {:.1} MiB",
        dict.byte_len() as f64 / (1024.0 * 1024.0)
    );
    println!("  entries         {}", dict.num_entries());
    println!("  trie nodes      {}", dict.num_nodes());
    println!("  context classes {}", dict.num_classes());
    println!("  longest reading {} UTF-16 units", dict.max_key_units());
    println!("  checksum        {:016x}", dict.checksum());
    println!("  sections");
    for (name, bytes) in dict.section_sizes() {
        println!(
            "    {name:<20} {:>8.1} MiB",
            bytes as f64 / (1024.0 * 1024.0)
        );
    }
    println!("  metadata");
    for line in dict.metadata().lines() {
        println!("    {line}");
    }
    if args.flag("verify") {
        dict.verify().map_err(|e| format!("{path}: {e}"))?;
        println!("  verified: checksum and internal references are consistent");
    }
    Ok(())
}

fn bench_accuracy(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            DICT,
            value("data", None),
            value("count", Some('n')),
            flag("summary"),
            flag("no-context"),
            flag("failures"),
            value("dump", None),
            value("baseline", None),
            value("fail-under", None),
        ],
    )?;
    let Some(data) = args.get("data") else {
        return Err("`bench accuracy` needs --data <evaluation_items.json>".to_string());
    };
    let floor = match args.get("fail-under") {
        None => None,
        Some(text) => Some(
            text.parse::<f64>()
                .ok()
                .filter(|floor| floor.is_finite())
                .ok_or_else(|| format!("`--fail-under` expects a percentage, got `{text}`"))?,
        ),
    };
    let items = bench::load_items(data)?;
    // Read before the run, so that a wrong path fails at once and so that
    // --dump may overwrite the file --baseline names.
    let baseline = match args.get("baseline") {
        None => None,
        Some(path) => {
            Some(std::fs::read_to_string(path).map_err(|e| format!("reading {path}: {e}"))?)
        }
    };
    let (_, dict) = open_dict(&args)?;
    let summary = args.flag("summary");
    let options = bench::accuracy::Options {
        n_best: args.number("count", 10)?,
        use_context: !args.flag("no-context"),
        // Needed by everything except the bare totals.
        classify: !summary || args.flag("failures") || args.get("dump").is_some(),
    };
    let report = bench::accuracy::evaluate(&dict, &items, options);
    println!("tsubame accuracy benchmark: {data}, dictionary lane only");
    print!("{}", report.render(&items, !summary));
    if let Some(baseline) = baseline {
        print!("{}", bench::accuracy::compare(&report, &items, &baseline)?);
    }
    if args.flag("failures") {
        println!();
        print!("{}", report.render_failures(&items));
    }
    if let Some(path) = args.get("dump") {
        std::fs::write(path, report.render_dump(&items))
            .map_err(|e| format!("writing {path}: {e}"))?;
    }
    match floor {
        Some(floor) if report.top1_percent() < floor => Err(format!(
            "top-1 accuracy {:.1}% is below the required {floor:.1}%",
            report.top1_percent()
        )),
        _ => Ok(()),
    }
}

fn bench_derive(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            value("knbc", None),
            value("output", Some('o')),
            flag("allow-mismatch"),
        ],
    )?;
    let Some(corpus) = args.get("knbc") else {
        return Err("`bench derive` needs a source: --knbc <corpus1 directory>".to_string());
    };
    let Some(output) = args.get("output") else {
        return Err("`bench derive` needs --output <DIR>".to_string());
    };
    bench::knbc::run(corpus, output, args.flag("allow-mismatch"))
}

fn bench_latency(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            DICT,
            value("data", None),
            value("rounds", None),
            value("spawn", None),
            value("host", None),
            flag("no-ipc"),
        ],
    )?;
    let Some(data) = args.get("data") else {
        return Err("`bench latency` needs --data <evaluation_items.json>".to_string());
    };
    let items = bench::load_items(data)?;
    let rounds = args.number("rounds", 20)?;
    bench::latency::run(&dict_path(&args), &items, rounds, args.number("spawn", 20)?)?;
    if args.flag("no-ipc") {
        return Ok(());
    }
    match bench::ipc::find_host(args.get("host")) {
        Ok(host) => {
            let readings: Vec<String> = items.into_iter().map(|item| item.reading).collect();
            bench::ipc::run(&dict_path(&args), &readings, rounds, &host)
        }
        // Not asked for by name: say so and leave the rest of the report.
        Err(why) if args.get("host").is_none() => {
            println!("\nengine host over IPC: skipped ({why})");
            Ok(())
        }
        Err(why) => Err(why),
    }
}

fn bench_ipc(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            DICT,
            value("data", None),
            value("rounds", None),
            value("host", None),
        ],
    )?;
    let readings: Vec<String> = match args.get("data") {
        Some(data) => bench::load_items(data)?
            .into_iter()
            .map(|item| item.reading)
            .collect(),
        None => bench::ipc::sample_readings(),
    };
    let rounds = args.number("rounds", 20)?;
    let host = bench::ipc::find_host(args.get("host"))?;
    let dict = dict_path(&args);
    bench::ipc::print_preamble(&dict, &readings, rounds)?;
    bench::ipc::run(&dict, &readings, rounds, &host)
}
