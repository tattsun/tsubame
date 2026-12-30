//! `tsubame`: command-line front end to the tsubame core.
//!
//! Converts readings, builds dictionaries, runs the benchmarks, and edits
//! the user dictionary, the learning data and the suggestion settings of the
//! running engine host.

#![forbid(unsafe_code)]

// Everything in the Windows package must run on a freshly installed Windows,
// which has no Visual C++ runtime DLLs: see `.cargo/config.toml`. (rustdoc
// is not given the compiler's flags, so it is left out.)
#[cfg(all(
    windows,
    target_env = "msvc",
    not(target_feature = "crt-static"),
    not(doc),
    not(doctest)
))]
compile_error!(
    "tsubame's Windows binaries are linked with the static C runtime. It is switched on in \
     .cargo/config.toml; RUSTFLAGS in the environment replaces that setting, so add \
     `-C target-feature=+crt-static` to it."
);

mod args;
mod bench;
mod json;
mod neural;
mod settings;
mod userdata;

use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use args::{Args, Opt, flag, value};
use tsubame_core::dict::names::{NameLists, NamesReport};
use tsubame_core::{
    Clock, Composer, DateTime, Dictionary, DictionarySource, Extras, FixedClock, MozcSource,
    Request, Rewriter, Session, build_to_file_with,
};

const USAGE: &str = "\
tsubame: Japanese input method core, command-line tools

USAGE:
    tsubame convert [OPTIONS] [TEXT]...
    tsubame dict build --mozc <DIR> --output <FILE>
    tsubame dict info <FILE> [--verify]
    tsubame userdict import <FILE> [--dry-run]
    tsubame userdict add <READING> <WORD> [--pos <NAME>] [--comment <TEXT>]
    tsubame userdict remove <READING> <WORD>
    tsubame userdict list
    tsubame learning status|on|off|clear
    tsubame settings [list] | get <NAME> | set <NAME> <VALUE> | reset <NAME>
    tsubame keys show | preset [NAME] | import <FILE> [--complete] [--dry-run]
    tsubame keys export | reset
    tsubame romaji show | import <FILE> [--dry-run] | export | reset
    tsubame suggest status|on|off|clear
    tsubame suggest forget <READING> <TEXT>
    tsubame suggest hidden | restore <READING> <TEXT>
    tsubame live status|on|off|preset <NAME>|enter <MODE>|policy <SPEC>
    tsubame bench accuracy --data <FILE> [OPTIONS]
    tsubame bench learning --data <FILE> [OPTIONS]
    tsubame bench context --data <FILE>
    tsubame bench reverse --data <FILE> [OPTIONS]
    tsubame bench suggest --data <FILE> [OPTIONS]
    tsubame bench latency --data <FILE> [OPTIONS]
    tsubame bench ipc [OPTIONS]
    tsubame bench derive --knbc <DIR> --output <DIR>
    tsubame bench typing --data <FILE> [--neural | --oracle] [OPTIONS]

COMMON OPTIONS:
    -d, --dict <FILE>     Compiled dictionary [default: $TSUBAME_DICT or data/tsubame.dic]

convert: convert readings given as arguments, or one per line on standard input
    -r, --romaji          TEXT is romaji keystrokes instead of kana
    -n, --count <N>       Number of candidates [default: 5]
    -p, --prefix <TEXT>   Only candidates that start with TEXT
        --now <WHEN>      The date and time for きょう, いま, ...: YYYY-MM-DD or
                          YYYY-MM-DDTHH:MM[:SS] [default: this machine's clock]
        --no-rewrite      Only what the dictionary search finds (no number
                          forms, dates, symbols, ...; see docs/special-conversions.md)
    -c, --context <TEXT>  Text before the cursor
        --segments        Show how each candidate is split into words
        --user-dict <FILE>  Also convert with this user dictionary (the
                          format `userdict import` reads)
        --suggest         Show what would be suggested while typing TEXT, from
                          the system dictionary (the history is the host's)
        --neural          Put the model-verified conversion first (see below)

dict build: compile dictionary sources into one binary file
        --mozc <DIR>      Directory with Mozc's dictionary_oss files, and
                          optionally its symbol.tsv, emoticon.tsv,
                          emoji_data.tsv and single_kanji.tsv (symbols,
                          顔文字, emoji and single kanji)
        --no-special      Leave symbols, 顔文字, emoji and single kanji out
        --postal <FILE>   Japan Post's utf_ken_all.csv: postal codes convert
                          to addresses (about 2.5 MiB)
                          [default: postal/utf_ken_all.csv next to the Mozc
                          directory, where scripts/fetch-data.sh puts it; a
                          dictionary is built without postal codes if that
                          file is not there]. The edition is recorded if an
                          edition.txt is beside the file
        --no-postal       Leave postal codes out
        --names <DIR>     Directory with the lists of names to add to Mozc's
                          words: recent people, VTubers, places (docs/names.md)
                          [default: names/ next to the Mozc directory, where
                          scripts/fetch-data.sh puts it; a dictionary is built
                          without them if it is not there]
        --no-names        Add no names
        --names-report <FILE>  Write every row of the lists that was dropped,
                          and why, and every name that two sources read
                          differently: to look at when a list is updated
    -o, --output <FILE>   Where to write the compiled dictionary
        --note <K=V>      Extra metadata line to record (repeatable)

dict info: print the header of a compiled dictionary
        --verify          Also read the whole file and check it

userdict, learning, suggest, live: the user's own words, what commits have
    taught, the suggestions while typing, and live conversion.
    All are kept by the running engine host (tsubame-host); these commands
    talk to it. docs/user-data.md says where the files are.
  userdict import     Add the entries of a file exported by Microsoft IME,
                      Google Japanese Input or Mozc (tab-separated: reading,
                      word, part of speech, comment; UTF-8, UTF-16 or
                      Shift_JIS) and report what was done with them
        --dry-run     Only report what the file contains
  userdict add        Add one word
        --pos <NAME>      Part of speech, as those programs name it [default: 名詞]
        --comment <TEXT>  A note kept with the entry
  userdict remove     Remove the entries with this reading and this word
  userdict list       Print every entry, in the format `import` reads
  learning status     Whether learning is on, and how much was learned
  learning on|off     Off: nothing is learned and nothing learned is applied;
                      what was learned is kept
  learning clear      Forget everything that was learned, and the input
                      history suggestions come from
  suggest status      The suggestion settings, and the size of the input history
  suggest on|off      Show suggestions while typing, or not (the setting
                      suggest.show; the others are suggest.count,
                      suggest.min-chars, suggest.history and
                      suggest.dictionary: see `tsubame settings`)
  suggest clear       Forget the input history, and suggest again what was
                      taken off
  suggest forget      Take one suggestion off, as Shift+Delete on it does:
                      out of the input history, and no longer suggested if a
                      dictionary has it too
  suggest hidden      List the words of the dictionaries taken off that way:
                      a reading, a tab and the word a line
  suggest restore     Suggest one of them again
  live status         Whether text converts while it is typed, and how
                      (docs/live-conversion.md); what the host has measured
  live on|off         Switch live conversion on or off [default: on]. On
                      Windows it is always off in programs run as
                      administrator and in sandboxed applications (Store
                      applications, the Start menu)
  live preset <NAME>  steady (the default), eager, calm; or held, raw
  live enter <MODE>   What Enter does while part of the text is still kana:
                      twice (convert it; a second Enter commits; the
                      default), shown (commit what is on screen), convert
                      (convert it, then commit)
  live policy <SPEC>  A preset with settings changed, e.g. calm,pause=500
        --instance <NAME>     The host's endpoint, if it is not the default one
        --runtime-dir <DIR>   Unix: directory of the host's socket directory
                              (macOS: without either, the tool asks the
                              host's Mach service, where a development
                              build's host answers it if it is signed as
                              tsubame's, packaging/macos/sign-cli.sh, and a
                              release's host does not. With one, it asks the
                              socket, which gives more than the host's status
                              only if a development build's host was started
                              with --instance and without --mach-service)

settings, keys, romaji: the user's settings, also kept by the host and read
    from it by the text service. docs/user-data.md lists them, with their
    values.
  settings list       Every setting, its value, and the values it takes
  settings get        Print a setting's value
  settings set        Change a setting
  settings reset      Put a setting back to its default
  keys show           Print the key table in use: the preset with the user's
                      own lines laid over it
  keys preset         Print the preset, or choose one: ms-ime, atok, kotoeri,
                      none (no keys). The default: kotoeri on macOS, ms-ime
                      elsewhere
  keys import         Use a key table, in the format Google Japanese Input
                      exports (status, key, command), laid over the preset;
                      report the lines that are left out
        --complete    The file says every key: lay it over no preset
        --dry-run     Only report what the file does
  keys export         Print the user's own lines, in the format `import` reads
  keys reset          Back to the default preset with no lines of the user's
  romaji show         Say which romaji table is in use: the user's or the
                      built-in one
  romaji import       Use a romaji table, in the format Google Japanese Input
                      exports (input, output, next input), in the place of
                      the built-in one; report what is wrong with it
        --dry-run     Only report what the file does
  romaji export       Print the table in use, in the format `import` reads
  romaji reset        Back to the built-in table
        --instance, --runtime-dir as above

bench accuracy: top-1 accuracy, right up to spelling (docs/benchmarks.md) and
                character error rate, with 95% intervals
        --data <FILE>     AJIMEE-Bench evaluation_items.json, or a file written
                          by `bench derive`
    -n, --count <N>       Also report top-N accuracy [default: 10]
        --summary         Totals only: no breakdown, no failure kinds
        --no-context      Do not pass the items' left context to the converter
        --failures        List the items that were converted wrongly
        --dump <FILE>     Write one tab-separated line per item to FILE
        --explain <FILE>  With --neural or --oracle: one tab-separated line per
                          item with what the model thinks of the result, the
                          draft and the reference, and a rerank of the
                          candidates by the model (docs/evaluation.md)
        --baseline <FILE> Compare item by item with an earlier --dump
        --fail-under <P>  Exit with an error if top-1 accuracy is below P percent
        --now <WHEN>      Convert as if it were this date and time (as for
                          `convert`), so that きょう offers a date; without
                          it the benchmark has no clock and offers none
        --user-dict <FILE>  Convert with this user dictionary (the format
                          `userdict import` reads), dictionary lane only
        --window          Ask the way the candidate window does: through an
                          engine host (--host), the reading's phrases, then
                          the first page of each phrase's list in turn, with
                          the other phrases as shown
        --neural          Verify every draft with the model and report what is left
        --model-alone     With --neural: the model's own conversion, no dictionary
        --oracle          Verify with a stand-in model that prefers the accepted
                          outputs: what the lattice allows at best (needs no model)
        --through-host    Verify the way a frontend gets it: through the engine
                          host and its inference process (see below)

bench learning: what learning from commits recovers. Each author's items are
    converted in order; after each one the author's own text is committed, as
    a user would. Scored against the same run without learning, item by item.
        --data <FILE>     A file written by `bench derive` (it says who wrote
                          each item)
        --as-one-user     Treat all items as one user's, in file order
        --dump <FILE>     Write one tab-separated line per item to FILE (with
                          --through-host: each arm's result, and the draft and
                          verified text of verification + learning)
        --fail-under-gain <P>
                          Exit with an error if learning gains fewer than P
                          points of top-1 accuracy
        --margin <N>, --max-steps <N>, --max-step <N>, --max-weight <N>,
        --half-life <N>, --learned-word-cost <N>, --no-penalize,
        --no-identity, --function-words, --keep-contrary
                          Parameters of the model, for experiments
                          (docs/learning.md)
        --through-host    Learning and neural verification together, through
                          the engine host: the same users, with the lane off
                          and on, and with and without the rule that the model
                          does not undo what the user taught (see below)
        --jobs <N>        With --through-host: hosts to run at a time [default: 1]
        --recover         With --through-host: recovery from wrong commits
                          instead. A user of its own for every sentence and
                          case types it with live conversion on, in real time,
                          and commits something wrong once: another spelling
                          chosen over a right display, then changed back; or a
                          wrong display committed as shown, then corrected
                          (docs/learning.md, wrong commits). Needs no
                          authors in --data
        --cases <LIST>    With --recover: hiragana (the reading chosen over a
                          right display), candidate (the dictionary's best
                          wrong candidate chosen), accepted (a wrong display
                          committed as shown) [default: all three]
        --items <N>       With --recover: the first N items [default: all]
        --pace <MS>       With --recover: milliseconds per key [default: 120]
        --corrections <N> With --recover: corrections made at most [default: 3]

bench context: what remembering the class of the last committed word does.
    Each item is cut in two at a word boundary; the first part is committed
    and the second converted, with and without the remembered class.
        --data <FILE>     Evaluation items

bench reverse: reverse lookup (for reconversion), measured by reading each
    item's text back and comparing with its reading
        --data <FILE>     Evaluation items
        --dump <FILE>     Write each item's result (index, errors, text,
                          expected reading, reading found), tab-separated
        --fail-under <PCT>  Exit with an error if fewer readings than this
                          are exactly right

bench suggest: how often the suggestions offer what the user goes on to type.
    Each author's sentences in order: their phrases are typed kana by kana
    and the suggestions checked, then the author's text is committed, which
    puts it into the input history. The system dictionary alone, and every
    source, on the same phrases.
        --data <FILE>     A file written by `bench derive` (dev set only)
        --as-one-user     Treat all items as one user's, in file order
        --count <N>       Suggestions shown at a time [default: 5]
        --fail-under <P>  Exit with an error if fewer than P percent of the
                          phrases are offered whole, with every source, before
                          their last kana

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
        --starts <N>      Times to start the host; the fastest is judged [default: 3]
        --start-limit <X> Exit with an error if the fastest start, until the host
                          converts, took more than X times the reference: one
                          pass of FNV-1a over 64 MiB of memory on each of three
                          threads at once, as many as the host verifies the
                          dictionary on, timed in this process just before each
                          start (the fastest of those)
        --start-load <N>  Keep N threads busy beside the references and the
                          starts, as other programs would [default: 0]

bench derive: build the dev and held-out evaluation sets from the KNB corpus
        --knbc <DIR>      The corpus1 directory of KNBC_v1.0_090925_utf8
    -o, --output <DIR>    Where to write knbc-dev.json and knbc-heldout.json
        --allow-mismatch  Write the files even if they are not the reference set

bench typing: type the sentences key by key and measure what a typist would see
              under each display policy (docs/live-conversion.md). With --neural
              also: time to the verified result, cache reuse, keystroke latency
              under load
        --data <FILE>     Evaluation items, as for `bench accuracy`
        --items <N>       Sentences to type [default: all]
        --every <K>       Take every K-th sentence of the file [default: 1]
        --by-phrase       Type every phrase of a sentence as a composition of
                          its own, after the text before it; --items and
                          --every then count phrases
        --policy <SPEC>   A display policy: a preset (steady, eager, calm, held,
                          raw), settings, or both, as in `steady,hold=2`
                          (repeatable) [default: every preset]
        --pace <LIST>     Typing paces: milliseconds per key, `bursty`, or
                          `uneven400` for gaps spread around 400 ms
                          [default: 120]
        --one-n           Type an `ん` that ends a sentence with one `n`, as
                          most people do before Enter (only --typist exact)
        --typist <LIST>   exact (types every reading right), editing (typos
                          fixed with Backspace or the caret, candidates
                          chosen for words shown wrong) [default: exact]
        --model-speed <LIST>  What the model costs, as a factor on the reference
                          cost (1, 4, ...), `instant`, or `none` for no model
                          [default: 1 with a model, none without]
        --model-pass-ms <MS>, --model-token-ms <MS>
                          The reference cost: per forward pass and per token
                          evaluated [default: 11.8 and 0.98]
        --oracle          A stand-in model that knows the references
        --score-cache <FILE>  Keep the model's answers in FILE between runs
        --trace <LIST>    Print every display of these sentences (numbered from 0)
        --no-timings      With --neural: only the display simulation
        --cache-items <N> Sentences typed again without cache reuse [default: 20]
        --paced-items <N> Sentences typed against the clock [default: 8]
        --key-interval <MS>  Time between keys in that run [default: 120]
        --through-host    Type into the engine host instead (no --neural): its
                          start-up, the memory of both processes, key to verified
                          result, and the keystroke path while the model is busy
        --loads <N,N,..>  With --through-host: repeat the paced run with this
                          many busy threads beside it [default: 0]
        --starts <N>      With --through-host: times to start the host [default: 3]
        --start-beside <N>  With --through-host: at the end, start the host
                          again beside N busy threads, stop them once the lane
                          has started, and type the paced sentences: how soon
                          the lane works after a busy start
        --live            With --through-host: type with live conversion on, in
                          real time, under each --policy [default: the steady
                          preset without and with adapting and bursts] and
                          --typist [default: exact,editing]; the displays are
                          measured as in the simulation, and every key's round
                          trip against the same keys with live conversion off.
                          --paced-items sentences per row, --pace as above
        --no-lane         With --live: a host without the model

THROUGH THE ENGINE HOST (--through-host of bench accuracy, learning, typing):
    Starts tsubame-host, which starts tsubame-infer with reduced rights, and
    talks to the host as a frontend does. Needs no `neural` feature in this
    program; the model is loaded by tsubame-infer.
        --host <FILE>     Engine host [default: tsubame-host next to this program]
        --infer <FILE>    Inference program [default: tsubame-infer next to the
                          host; for the host of a macOS application bundle,
                          its own, the bundle's XPC service]
    -m, --model <FILE>    Model file [default: $TSUBAME_MODEL or data/models/<name>.gguf]
        --threads <N>     Inference threads [default: the host's: half the
                          processors, at most 4]
        --budget-ms <MS>  Time one verification may take, 0 for no limit
                          [default: 0 for accuracy and learning, so that the
                          results do not depend on the machine's speed; the
                          host's own (500) for typing]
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
        (Some("userdict"), _) => userdata::userdict(&raw[1..]),
        (Some("learning"), _) => userdata::learning(&raw[1..]),
        (Some("settings"), _) => settings::settings(&raw[1..]),
        (Some("keys"), _) => settings::keys(&raw[1..]),
        (Some("romaji"), _) => settings::romaji(&raw[1..]),
        (Some("live"), _) => userdata::live(&raw[1..]),
        (Some("suggest"), _) => userdata::suggest(&raw[1..]),
        (Some("bench"), Some("accuracy")) => bench_accuracy(&raw[2..]),
        (Some("bench"), Some("learning")) => bench_learning(&raw[2..]),
        (Some("bench"), Some("context")) => bench_context(&raw[2..]),
        (Some("bench"), Some("reverse")) => bench_reverse(&raw[2..]),
        (Some("bench"), Some("suggest")) => bench_suggest(&raw[2..]),
        (Some("bench"), Some("latency")) => bench_latency(&raw[2..]),
        (Some("bench"), Some("ipc")) => bench_ipc(&raw[2..]),
        (Some("bench"), Some("derive")) => bench_derive(&raw[2..]),
        (Some("bench"), Some("typing")) => bench_typing(&raw[2..]),
        (Some("help" | "--help" | "-h"), _) | (None, _) => {
            print!("{USAGE}\n{}", neural::USAGE);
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
        format!("{path}: {e}\n(build one with `tsubame dict build`, see docs/development.md)")
    })?;
    Ok((path, Arc::new(dict)))
}

/// The local date and time of this machine, for `きょう` and the like.
#[derive(Debug)]
struct LocalClock;

impl Clock for LocalClock {
    fn now(&self) -> Option<DateTime> {
        let now = tsubame_ipc::clock::local_now()?;
        DateTime::new(
            now.year, now.month, now.day, now.hour, now.minute, now.second,
        )
    }
}

/// `2026-12-10` or `2026-12-10T09:30[:00]`.
fn parse_moment(text: &str) -> Result<DateTime, String> {
    DateTime::parse(text)
        .ok_or_else(|| format!("`--now` takes YYYY-MM-DD or YYYY-MM-DDTHH:MM[:SS], not `{text}`"))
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
            value("now", None),
            flag("no-rewrite"),
            flag("segments"),
            flag("suggest"),
            value("user-dict", None),
        ]
        .into_iter()
        .chain(neural::OPTIONS)
        .collect::<Vec<_>>(),
    )?;
    let (_, dict) = open_dict(&args)?;
    let mut verifier = match neural::Config::from_args(&args)? {
        Some(config) => Some(neural::open(&config, &dict)?),
        None => None,
    };
    if verifier.is_some() && args.get("prefix").is_some() {
        return Err("`--prefix` and `--neural` cannot be combined".to_string());
    }
    let count = args.number("count", 5)?;
    let prefix = args.get("prefix").unwrap_or("");
    let context = args.get("context").unwrap_or("");
    let mut session = match args.get("user-dict") {
        Some(path) => Session::with_user_data(load_user_dict(&dict, path)?),
        None => Session::new(dict),
    };
    session.set_rewriter(if args.flag("no-rewrite") {
        Rewriter::off()
    } else {
        match args.get("now") {
            Some(text) => Rewriter::with_clock(Arc::new(FixedClock(parse_moment(text)?))),
            None => Rewriter::with_clock(Arc::new(LocalClock)),
        }
    });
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
        let mut candidates = session.convert(&request);
        let io = |e: std::io::Error| e.to_string();
        if args.flag("romaji") {
            writeln!(out, "# {reading}").map_err(io)?;
        }
        if args.flag("suggest") {
            let started = Instant::now();
            let options = tsubame_core::SuggestOptions {
                count,
                ..tsubame_core::SuggestOptions::default()
            };
            let suggestions = session.suggest(&reading, None, &options);
            let texts: Vec<String> = suggestions
                .iter()
                .map(|s| format!("{} ({})", s.text, s.reading))
                .collect();
            writeln!(
                out,
                "# suggestions in {:.3} ms: {}",
                started.elapsed().as_secs_f64() * 1000.0,
                if texts.is_empty() {
                    "(none)".to_string()
                } else {
                    texts.join(", ")
                }
            )
            .map_err(io)?;
        }
        if let Some(verifier) = &mut verifier {
            // Each line is its own composition.
            verifier.reset();
            let started = Instant::now();
            let verified = verifier.verify(&tsubame_neural::VerifyRequest {
                revision: 0,
                left_context: context.to_string(),
                reading: reading.clone(),
                ..tsubame_neural::VerifyRequest::default()
            });
            let elapsed = started.elapsed();
            let outcome = match &verified.status {
                tsubame_neural::Status::Agreed => "the model agrees".to_string(),
                tsubame_neural::Status::Unresolved => {
                    "the model wanted a word the dictionary cannot write".to_string()
                }
                tsubame_neural::Status::LimitReached => "out of forward passes".to_string(),
                tsubame_neural::Status::Skipped => "not verified (too long)".to_string(),
                tsubame_neural::Status::Cancelled => "cancelled".to_string(),
                tsubame_neural::Status::TimedOut => "not verified (timed out)".to_string(),
                tsubame_neural::Status::Failed(message) => format!("failed: {message}"),
            };
            writeln!(
                out,
                "# neural: {outcome}; {} forward pass{}, {:.0} ms; {}",
                verified.passes,
                if verified.passes == 1 { "" } else { "es" },
                elapsed.as_secs_f64() * 1000.0,
                if verified.changed() {
                    format!("draft was {}", verified.draft)
                } else {
                    "draft kept".to_string()
                }
            )
            .map_err(io)?;
            for word in &verified.admitted {
                writeln!(
                    out,
                    "# neural: admitted {} for {} (not a dictionary word)",
                    word.surface, word.reading
                )
                .map_err(io)?;
            }
            if let Some(best) = verified.candidate {
                candidates.retain(|c| c.text != best.text);
                candidates.insert(0, best);
                candidates.truncate(count.max(1));
            }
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
            value("postal", None),
            flag("no-postal"),
            flag("no-special"),
            value("names", None),
            flag("no-names"),
            value("names-report", None),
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
    let (data, names) = match names_dir(&args, source.dir())? {
        Some(dir) => {
            let lists = NameLists::read(&dir).map_err(|e| e.to_string())?;
            let (data, report) = source.load_with_names(&lists).map_err(|e| e.to_string())?;
            // Before the check, so that it is there to say why that failed.
            if let Some(path) = args.get("names-report") {
                std::fs::write(path, report.details.join("\n") + "\n")
                    .map_err(|e| format!("writing {path}: {e}"))?;
            }
            report.check().map_err(|e| e.to_string())?;
            (data, Some(report))
        }
        None => (source.load().map_err(|e| e.to_string())?, None),
    };
    let conjugations = data
        .description
        .lines()
        .filter(|line| line.starts_with("conj."))
        .count();
    let iteration_marks = data
        .description
        .lines()
        .find_map(|line| line.strip_prefix("iteration_marks="))
        .unwrap_or("0")
        .to_string();
    // Symbols, 顔文字 and emoji, if their files are next to the dictionary's.
    let mut extras = if args.flag("no-special") {
        Extras::default()
    } else {
        source.extras().map_err(|e| e.to_string())?
    };
    // Postal codes: the file that was named, or the one the fetch script
    // puts next to the Mozc directory. A file that was named must exist.
    let postal = match (args.get("postal"), args.flag("no-postal")) {
        (Some(_), true) => {
            return Err("--postal and --no-postal cannot be given together".to_string());
        }
        (_, true) => None,
        (Some(path), false) => Some(std::path::PathBuf::from(path)),
        (None, false) => {
            let default = source
                .dir()
                .parent()
                .unwrap_or(std::path::Path::new(""))
                .join("postal")
                .join("utf_ken_all.csv");
            if default.is_file() {
                Some(default)
            } else {
                eprintln!(
                    "note: no postal codes: {} is not there (scripts/fetch-data.sh fetches it; \
                     --no-postal silences this)",
                    default.display()
                );
                None
            }
        }
    };
    if let Some(postal) = &postal {
        tsubame_core::dict::special_source::load_japan_post(postal, &mut extras)
            .map_err(|e| e.to_string())?;
        // Which monthly edition this is, if the fetch script said so.
        let named = source.extra_description.contains("postal_edition=");
        if let Some(edition) = postal_edition(postal).filter(|_| !named) {
            extras
                .description
                .push_str(&format!("postal_edition={edition}\n"));
        }
    }
    let loaded = started.elapsed();
    let stats = build_to_file_with(data, &extras, std::path::Path::new(output))
        .map_err(|e| e.to_string())?;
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
        "  {} readings of symbols, emoticons, emoji and single kanji ({:.1} KiB)",
        stats.special_readings,
        stats.special_bytes as f64 / 1024.0
    );
    println!(
        "  {} postal code rows ({:.1} MiB)",
        stats.postal_rows,
        stats.postal_bytes as f64 / (1024.0 * 1024.0)
    );
    println!("  {iteration_marks} entries spelled with 々 where the source writes a kanji twice");
    if let Some(names) = &names {
        print_names(names);
    }
    if conjugations > 0 {
        println!(
            "  {conjugations} conjugation types for the user dictionary's verbs and adjectives"
        );
    } else {
        println!(
            "  no conjugation types ({} is not there): the user dictionary's verbs and \
             adjectives will convert in the form written only",
            source
                .dir()
                .join(tsubame_core::dict::source::MOZC_CONJUGATION_FILE)
                .display()
        );
    }
    println!(
        "  read sources in {:.1} s, compiled in {:.1} s",
        loaded.as_secs_f64(),
        (started.elapsed() - loaded).as_secs_f64()
    );
    Ok(())
}

/// The directory of the lists of names: the one that was named, or the one
/// the fetch script puts next to the Mozc directory, if it is there.
fn names_dir(args: &Args, mozc: &std::path::Path) -> Result<Option<std::path::PathBuf>, String> {
    match (args.get("names"), args.flag("no-names")) {
        (Some(_), true) => Err("--names and --no-names cannot be given together".to_string()),
        (None, true) if args.get("names-report").is_some() => {
            Err("--names-report and --no-names cannot be given together".to_string())
        }
        (_, true) => Ok(None),
        (Some(path), false) => Ok(Some(path.into())),
        (None, false) => {
            let default = mozc
                .parent()
                .unwrap_or(std::path::Path::new(""))
                .join("names");
            if default.is_dir() {
                return Ok(Some(default));
            }
            if args.get("names-report").is_some() {
                return Err(format!(
                    "--names-report: {} is not there",
                    default.display()
                ));
            }
            eprintln!(
                "note: no added names: {} is not there (scripts/fetch-data.sh fetches it; \
                 --no-names silences this)",
                default.display()
            );
            Ok(None)
        }
    }
}

/// What `dict build` says about the lists of names.
fn print_names(names: &NamesReport) {
    let added: usize = names.lists.iter().map(|list| list.added).sum();
    println!("  {added} names added from other lists:");
    for list in &names.lists {
        let dropped: Vec<String> = list
            .dropped
            .iter()
            .map(|(reason, rows)| format!("{} {rows}", reason.name()))
            .collect();
        println!(
            "    {}: {} of {} rows (not {})",
            list.list.name(),
            list.added,
            list.rows,
            dropped.join(", ")
        );
        if list.compared > 0 {
            println!(
                "      {:.1}% of the {} names that another source has too are read as there",
                list.agreement(),
                list.compared
            );
        }
    }
    println!(
        "    {} of them sound like an everyday phrase and cost more than it",
        names.like_phrases
    );
    for correction in &names.unused_corrections {
        println!("    note: the correction of `{correction}` matches no row any more");
    }
}

/// The edition of the postal code file at `csv`, from the `edition.txt`
/// that `scripts/fetch-data.sh` writes beside it: a date such as
/// `2026-11-30`. `None` if there is no such file or it holds anything else.
fn postal_edition(csv: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(csv.with_file_name("edition.txt")).ok()?;
    let edition = text.trim();
    let plain = !edition.is_empty()
        && edition.len() <= 32
        && edition
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    plain.then(|| edition.to_string())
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
    println!("  special readings {}", dict.special_reading_count());
    println!("  postal code rows {}", dict.postal_row_count());
    println!(
        "  checksum        {:016x}{}",
        dict.checksum(),
        if dict.has_old_checksum_only() {
            " (the slower FNV-1a one: the file has no other)"
        } else {
            ""
        }
    );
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
        let started = Instant::now();
        let mut last = started;
        let mut parts = Vec::new();
        dict.verify_by_part(|part| {
            let now = Instant::now();
            parts.push(format!("{} {}", part.name(), format_ms(now - last)));
            last = now;
        })
        .map_err(|e| format!("{path}: {e}"))?;
        println!("  verified: checksum and internal references are consistent");
        println!(
            "  verified in     {} ({})",
            format_ms(started.elapsed()),
            parts.join(", ")
        );
    }
    Ok(())
}

/// A duration in milliseconds with one decimal.
fn format_ms(duration: std::time::Duration) -> String {
    format!("{:.1} ms", duration.as_secs_f64() * 1000.0)
}

/// Options of the commands that can run through the engine host.
const HOSTED: [Opt; 4] = [
    flag("through-host"),
    value("host", None),
    value("infer", None),
    value("budget-ms", None),
];

/// What `--through-host` starts. `budget_ms` is the default for the time a
/// verification may take.
fn hosted_launch(args: &Args, budget_ms: Option<u64>) -> Result<bench::hosted::Launch, String> {
    let host = bench::ipc::find_host(args.get("host"))?;
    let infer = bench::hosted::find_infer(args.get("infer"), &host)?;
    let model = args
        .get("model")
        .map(str::to_string)
        .or_else(|| std::env::var("TSUBAME_MODEL").ok())
        .unwrap_or_else(|| {
            let name = tsubame_neural::DEFAULT_MODEL;
            let file = tsubame_neural::ModelSpec::named(name)
                .map_or_else(|| format!("{name}.gguf"), |spec| spec.file_name());
            format!("data/models/{file}")
        });
    if !std::path::Path::new(&model).is_file() {
        return Err(format!(
            "{model}: no such file\n(download the model with scripts/fetch-model.sh, see docs/development.md)"
        ));
    }
    let threads = match args.get("threads") {
        None => None,
        Some(_) => Some(args.number("threads", 1)?.max(1)),
    };
    let budget_ms = match args.get("budget-ms") {
        None => budget_ms,
        Some(_) => Some(args.number("budget-ms", 0)? as u64),
    };
    Ok(bench::hosted::Launch {
        host,
        infer,
        model: model.into(),
        dict: dict_path(args),
        threads,
        budget_ms,
        lane: true,
        user_data: false,
        ignore_taught: false,
        seen_at_once: false,
        now: None,
    })
}

fn bench_accuracy(raw: &[String]) -> Result<(), String> {
    let mut spec = vec![
        DICT,
        value("data", None),
        value("count", Some('n')),
        flag("summary"),
        flag("no-context"),
        flag("failures"),
        value("dump", None),
        value("explain", None),
        value("baseline", None),
        value("fail-under", None),
        value("now", None),
        flag("oracle"),
        flag("model-alone"),
        value("user-dict", None),
        flag("window"),
    ];
    spec.extend(neural::OPTIONS);
    spec.extend(HOSTED);
    let args = Args::parse(raw, &spec)?;
    let Some(data) = args.get("data") else {
        return Err("`bench accuracy` needs --data <evaluation_items.json>".to_string());
    };
    let user_dict = args.get("user-dict");
    if user_dict.is_some()
        && (args.flag("through-host")
            || args.flag("neural")
            || args.flag("oracle")
            || args.flag("model-alone"))
    {
        return Err("`--user-dict` goes with the dictionary lane only".to_string());
    }
    // One moment for every session of this run, and for the host's if the
    // run goes through one.
    if let Some(now) = args.get("now") {
        tsubame_core::rewrite::set_default_clock(Arc::new(FixedClock(parse_moment(now)?)));
    }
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
    let (dict_path, dict) = open_dict(&args)?;
    let summary = args.flag("summary");
    let options = bench::accuracy::Options {
        n_best: args.number("count", 10)?,
        use_context: !args.flag("no-context"),
        // Needed by everything except the bare totals.
        classify: !summary
            || args.flag("failures")
            || args.get("dump").is_some()
            || args.get("explain").is_some(),
    };
    let through_host = args.flag("through-host");
    let window = args.flag("window");
    let explain = args.get("explain");
    if explain.is_some()
        && (through_host
            || window
            || args.flag("model-alone")
            || !(args.flag("neural") || args.flag("oracle")))
    {
        return Err("`--explain` goes with `--neural` or `--oracle`, in one process".to_string());
    }
    if window
        && (through_host
            || args.flag("neural")
            || args.flag("oracle")
            || args.flag("model-alone")
            || args.flag("failures"))
    {
        return Err(
            "`--window` goes with the dictionary lane only, and without `--failures`".to_string(),
        );
    }
    let config = if through_host || window {
        if args.flag("neural") || args.flag("oracle") || args.flag("failures") {
            return Err(
                "`--through-host` goes with neither `--neural`, `--oracle` nor `--failures`"
                    .to_string(),
            );
        }
        None
    } else {
        neural::Config::from_args(&args)?
    };
    let user = match user_dict {
        None => None,
        Some(path) => Some(load_user_dict(&dict, path)?),
    };
    // Judges results up to spelling on the lattice they were made from.
    let judge = |report: &mut bench::accuracy::Report| {
        let mut session = match &user {
            Some(user) => tsubame_core::Session::with_user_data(Arc::clone(user)),
            None => tsubame_core::Session::new(Arc::clone(&dict)),
        };
        report.judge_spelling(&mut session, &items);
    };
    let mut failures = String::new();
    let report = if window {
        let host = bench::ipc::find_host(args.get("host"))?;
        let (mut report, run) = bench::ipc::window(
            &dict_path,
            &host,
            user_dict,
            args.get("now"),
            &items,
            options,
        )?;
        match user_dict {
            None => println!(
                "tsubame accuracy benchmark: {data}, as the candidate window asks, \
                 through the engine host"
            ),
            Some(path) => println!(
                "tsubame accuracy benchmark: {data}, as the candidate window asks, \
                 through the engine host, user dictionary {path} ({} {})",
                run.entries,
                if run.entries == 1 { "entry" } else { "entries" }
            ),
        }
        println!(
            "(the first page of a phrase's list; {} of {} readings were converted into \
             more than one phrase, {} found in the list of a phrase after the first)",
            run.cut,
            items.len(),
            run.later
        );
        judge(&mut report);
        print!("{}", report.render(&items, !summary));
        report
    } else if through_host {
        // No time limit unless one is asked for: the result must not depend
        // on how fast this machine is.
        let mut launch = hosted_launch(&args, Some(0))?;
        launch.now = args.get("now").map(str::to_string);
        println!(
            "tsubame accuracy benchmark: {data}, dictionary lane + neural verification, \
             through the engine host"
        );
        let mut run = bench::hosted::accuracy(&launch, &items, options)?;
        judge(&mut run.verified);
        print!("{}", run.verified.render(&items, false));
        print!("{}", run.render());
        run.verified
    } else if args.flag("oracle") {
        // A stand-in model that prefers the accepted outputs: what the loop
        // reaches if the model is never wrong.
        let mut oracle = tsubame_neural::OracleScorer::new();
        for item in &items {
            oracle.prefer(&item.reading, item.expected.iter().cloned());
        }
        let mut verify = config.map(|c| c.verify).unwrap_or_default();
        verify.inference_limit = args.number("inference-limit", usize::MAX)?.max(1);
        let mut verifier = tsubame_neural::Verifier::new(Arc::clone(&dict), oracle, verify);
        let mut run = bench::neural::evaluate(&dict, &mut verifier, &items, options);
        judge(&mut run.draft);
        judge(&mut run.verified);
        println!("tsubame accuracy benchmark: {data}, verification by an oracle");
        println!(
            "(the \"model\" always prefers an accepted output: what the lattice allows at best)"
        );
        print!("{}", run.verified.render(&items, !summary));
        print!("{}", run.render(false));
        if args.flag("failures") {
            failures = run.render_failures(&items);
        }
        if let Some(path) = explain {
            let lines = bench::neural::explain(&dict, &mut verifier, &items, &run, options);
            std::fs::write(path, lines).map_err(|e| format!("writing {path}: {e}"))?;
        }
        run.verified
    } else if let Some(mut config) = config {
        // Every hesitation of the model, with its margin: the report of
        // unsure phrases chooses among them (bench/unsure.rs).
        config.verify.doubts = tsubame_neural::DoubtOptions::ALL;
        let mut verifier = neural::open(&config, &dict)?;
        if args.flag("model-alone") {
            println!("tsubame accuracy benchmark: {data}, the model alone (greedy, no dictionary)");
            println!("model                 {}", config.describe());
            let report =
                bench::neural::evaluate_model_alone(&dict, verifier.scorer_mut(), &items, options);
            if args.flag("failures") {
                failures = report.render_failures(&items);
            }
            report
        } else {
            let mut run = bench::neural::evaluate(&dict, &mut verifier, &items, options);
            judge(&mut run.draft);
            judge(&mut run.verified);
            println!("tsubame accuracy benchmark: {data}, dictionary lane + neural verification");
            println!("model                 {}", config.describe());
            println!("backend               {}", neural::describe_backend());
            print!("{}", run.verified.render(&items, !summary));
            print!("{}", run.render(true));
            if args.flag("failures") {
                failures = run.render_failures(&items);
            }
            if let Some(path) = explain {
                let lines = bench::neural::explain(&dict, &mut verifier, &items, &run, options);
                std::fs::write(path, lines).map_err(|e| format!("writing {path}: {e}"))?;
            }
            run.verified
        }
    } else {
        let mut report = bench::accuracy::evaluate(&dict, user.as_ref(), &items, options);
        judge(&mut report);
        match user_dict {
            None => println!("tsubame accuracy benchmark: {data}, dictionary lane only"),
            Some(path) => println!(
                "tsubame accuracy benchmark: {data}, dictionary lane only, user dictionary {path}"
            ),
        }
        print!("{}", report.render(&items, !summary));
        if args.flag("failures") {
            failures = report.render_failures(&items);
        }
        report
    };
    if let Some(baseline) = baseline {
        print!("{}", bench::accuracy::compare(&report, &items, &baseline)?);
    }
    if args.flag("failures") {
        println!();
        print!("{failures}");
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

/// User data with the entries of a user-dictionary file (in the format
/// `tsubame userdict import` reads) and nothing learned. Every line must be
/// an entry: a benchmark's dictionary has no reason for a bad line.
fn load_user_dict(
    dict: &Arc<Dictionary>,
    path: &str,
) -> Result<Arc<tsubame_core::UserData>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("reading {path}: {e}"))?;
    let user = tsubame_core::UserData::new(Arc::clone(dict));
    let report = user.import_entries(&text);
    if report.invalid_lines > 0 || report.over_limit > 0 {
        return Err(format!(
            "{path}: {} lines are not entries, {} entries over the limit",
            report.invalid_lines, report.over_limit
        ));
    }
    Ok(user)
}

fn learning_params(args: &Args) -> Result<tsubame_core::LearningParams, String> {
    let mut params = tsubame_core::LearningParams::default();
    let number = |name: &str, default: i32| -> Result<i32, String> {
        Ok(args.number(name, default as usize)? as i32)
    };
    params.margin = number("margin", params.margin)?;
    params.max_steps = args.number("max-steps", params.max_steps)?;
    params.half_life = args.number("half-life", params.half_life as usize)? as u32;
    params.max_weight = number("max-weight", params.max_weight)?;
    params.max_step = number("max-step", params.max_step)?;
    params.learned_word_cost = number("learned-word-cost", params.learned_word_cost)?;
    if args.flag("no-penalize") {
        params.penalize = false;
    }
    if args.flag("no-identity") {
        params.identity = false;
    }
    if args.flag("function-words") {
        params.function_words = true;
    }
    if args.flag("keep-contrary") {
        params.cancel_contrary = false;
    }
    Ok(params)
}

fn bench_learning(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            DICT,
            value("data", None),
            flag("as-one-user"),
            value("dump", None),
            value("fail-under-gain", None),
            value("margin", None),
            value("max-steps", None),
            value("half-life", None),
            value("max-weight", None),
            value("max-step", None),
            value("learned-word-cost", None),
            flag("no-penalize"),
            flag("no-identity"),
            flag("function-words"),
            flag("keep-contrary"),
            flag("through-host"),
            value("host", None),
            value("infer", None),
            value("budget-ms", None),
            value("model", Some('m')),
            value("threads", None),
            value("jobs", None),
            flag("recover"),
            value("cases", None),
            value("items", None),
            value("pace", None),
            value("corrections", None),
        ],
    )?;
    let Some(data) = args.get("data") else {
        return Err("`bench learning` needs --data <file written by `bench derive`>".to_string());
    };
    if args.flag("recover") {
        return bench_recover(&args, data);
    }
    for only in ["cases", "items", "pace", "corrections"] {
        if args.get(only).is_some() {
            return Err(format!("`--{only}` is an option of `--recover`"));
        }
    }
    let floor = match args.get("fail-under-gain") {
        None => None,
        Some(text) => Some(
            text.parse::<f64>()
                .ok()
                .filter(|floor| floor.is_finite())
                .ok_or_else(|| format!("`--fail-under-gain` expects points, got `{text}`"))?,
        ),
    };
    let items = bench::load_items(data)?;
    if items.iter().all(|item| item.cluster.is_empty()) && !args.flag("as-one-user") {
        return Err(format!(
            "{data} does not say who wrote each item; use --as-one-user to treat it as one user's"
        ));
    }
    let params = learning_params(&args)?;
    let (_, dict) = open_dict(&args)?;
    if args.flag("through-host") {
        if params != tsubame_core::LearningParams::default() {
            return Err(
                "`--through-host` measures the host as it is: no learning parameters".to_string(),
            );
        }
        let launch = hosted_launch(&args, Some(0))?;
        println!("tsubame learning benchmark: {data}, through the engine host");
        println!(
            "each user's sentences in order: convert, wait for the verified conversion where \
             the lane is on,"
        );
        println!("score what is then shown, commit the user's own text");
        let report = bench::hosted::learning(
            &launch,
            &dict,
            &items,
            args.flag("as-one-user"),
            args.number("jobs", 1)?,
        )?;
        print!("{}", report.render(&items));
        if let Some(path) = args.get("dump") {
            std::fs::write(path, report.render_dump(&items))
                .map_err(|e| format!("writing {path}: {e}"))?;
        }
        return match floor {
            Some(floor) if report.learning_gain_points() < floor => Err(format!(
                "with verification on, learning gains {:+.2} points of top-1 accuracy, below \
                 the required {floor:+.2}",
                report.learning_gain_points()
            )),
            _ => Ok(()),
        };
    }
    let report = bench::learning::run(&dict, &items, params, args.flag("as-one-user"));
    println!("tsubame learning benchmark: {data}, dictionary lane only");
    println!("each user's sentences in order: convert, score, then commit the user's own text");
    print!("{}", report.render(&items));
    if let Some(path) = args.get("dump") {
        std::fs::write(path, report.render_dump(&items))
            .map_err(|e| format!("writing {path}: {e}"))?;
    }
    match floor {
        Some(floor) if report.gain_points() < floor => Err(format!(
            "learning gains {:+.2} points of top-1 accuracy, below the required {floor:+.2}",
            report.gain_points()
        )),
        _ => Ok(()),
    }
}

/// `bench learning --recover`.
fn bench_recover(args: &Args, data: &str) -> Result<(), String> {
    if !args.flag("through-host") {
        return Err(
            "`--recover` is measured through the engine host: add --through-host".to_string(),
        );
    }
    let params = learning_params(args)?;
    if params != tsubame_core::LearningParams::default()
        || args.get("dump").is_some()
        || args.get("fail-under-gain").is_some()
        || args.flag("as-one-user")
    {
        return Err(
            "`--recover` measures the host as it is: no learning parameters, --dump, \
             --fail-under-gain or --as-one-user"
                .to_string(),
        );
    }
    let cases = match args.get("cases") {
        Some(text) => bench::recovery::Case::parse_list(text)?,
        None => bench::recovery::Case::ALL.to_vec(),
    };
    let pace = match args.get("pace") {
        Some(text) => match bench::live::Pace::parse(text)? {
            pace @ bench::live::Pace::Even(_) => pace,
            bench::live::Pace::Uneven(_) | bench::live::Pace::Bursty => {
                return Err("`--pace` with --recover: milliseconds per key".to_string());
            }
        },
        None => bench::live::Pace::Even(std::time::Duration::from_millis(120)),
    };
    let corrections = args.number("corrections", 3)?;
    if corrections == 0 {
        return Err("`--corrections` must be at least 1".to_string());
    }
    let mut items = bench::load_items(data)?;
    items.retain(|item| !item.expected.is_empty() && !item.reading.is_empty());
    items.truncate(args.number("items", items.len())?);
    // Every verification runs to its end unless --budget-ms says otherwise:
    // the question is what the model does with what was learned, not how
    // fast this machine is.
    let launch = hosted_launch(args, Some(0))?;
    println!(
        "tsubame learning benchmark: recovery from wrong commits, {data}, through the engine host"
    );
    println!(
        "{} sentences, live conversion typed in real time ({}, an exact typist), Enter once, \
         then what is displayed when nothing more changes",
        items.len(),
        pace.label()
    );
    println!(
        "a user of its own for every sentence and case; machine {}",
        bench::machine::describe()
    );
    let options = bench::recovery::RecoverOptions {
        cases,
        pace,
        corrections,
        jobs: args.number("jobs", 1)?,
    };
    let report = bench::recovery::recover(&launch, &items, &options)?;
    print!("{}", report.render(&items));
    Ok(())
}

fn bench_context(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(raw, &[DICT, value("data", None)])?;
    let Some(data) = args.get("data") else {
        return Err("`bench context` needs --data <evaluation items>".to_string());
    };
    let items = bench::load_items(data)?;
    let (_, dict) = open_dict(&args)?;
    println!("tsubame context benchmark: {data}, dictionary lane only");
    print!(
        "{}",
        bench::learning::split_sentences(&dict, &items).render()
    );
    Ok(())
}

fn bench_reverse(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            DICT,
            value("data", None),
            value("dump", None),
            value("fail-under", None),
        ],
    )?;
    let Some(data) = args.get("data") else {
        return Err("`bench reverse` needs --data <evaluation items>".to_string());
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
    let (_, dict) = open_dict(&args)?;
    if !dict.has_reverse_index() {
        return Err(
            "the dictionary has no reverse index; build it again with `tsubame dict build`"
                .to_string(),
        );
    }
    let mut report = bench::reverse::run(&dict, &items);
    println!("tsubame reverse lookup benchmark: {data}, each text read back to its reading");
    println!("machine     {}", bench::machine::describe());
    print!("{}", report.render());
    if let Some(path) = args.get("dump") {
        std::fs::write(path, report.render_dump()).map_err(|e| format!("writing {path}: {e}"))?;
    }
    match floor {
        Some(floor) if report.accuracy() < floor => Err(format!(
            "{:.1}% of readings are exactly right, below the required {floor:.1}%",
            report.accuracy()
        )),
        _ => Ok(()),
    }
}

fn bench_suggest(raw: &[String]) -> Result<(), String> {
    let args = Args::parse(
        raw,
        &[
            DICT,
            value("data", None),
            flag("as-one-user"),
            value("count", None),
            value("fail-under", None),
        ],
    )?;
    let Some(data) = args.get("data") else {
        return Err("`bench suggest` needs --data <file written by `bench derive`>".to_string());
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
    let count = args.number("count", 5)?;
    if count == 0 {
        return Err("`--count` must be at least 1".to_string());
    }
    let items = bench::load_items(data)?;
    if items.iter().all(|item| item.cluster.is_empty()) && !args.flag("as-one-user") {
        return Err(format!(
            "{data} does not say who wrote each item; use --as-one-user to treat it as one user's"
        ));
    }
    let (_, dict) = open_dict(&args)?;
    dict.prepare_predictions();
    let report = bench::suggest::run(&dict, &items, count, args.flag("as-one-user"));
    println!("tsubame suggestion benchmark: {data}");
    print!("{}", report.render());
    match floor {
        Some(floor) if report.ever_percent() < floor => Err(format!(
            "{:.1}% of the phrases are offered before their last kana, below the required \
             {floor:.1}%",
            report.ever_percent()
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
            bench::ipc::run(
                &dict_path(&args),
                &readings,
                rounds,
                &host,
                bench::ipc::StartUp::default(),
            )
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
            value("starts", None),
            value("start-limit", None),
            value("start-load", None),
        ],
    )?;
    let start_limit = match args.get("start-limit") {
        Some(text) => Some(
            text.parse::<f64>()
                .ok()
                .filter(|limit| *limit > 0.0)
                .ok_or_else(|| format!("--start-limit takes a positive number, not `{text}`"))?,
        ),
        None => None,
    };
    let start_up = bench::ipc::StartUp {
        starts: args.number("starts", 3)?,
        limit: start_limit,
        load: args.number("start-load", 0)?,
    };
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
    bench::ipc::run(&dict, &readings, rounds, &host, start_up)
}

fn bench_typing(raw: &[String]) -> Result<(), String> {
    use bench::live::{Model, Pace, Plan, Speed, Typist};
    use bench::simmodel::{Cost, SimScorer, VirtualTime};
    use tsubame_core::live::{Config as LiveConfig, PRESETS};

    let mut spec = vec![
        DICT,
        value("data", None),
        value("items", None),
        value("every", None),
        flag("by-phrase"),
        value("cache-items", None),
        value("paced-items", None),
        value("key-interval", None),
        value("loads", None),
        value("starts", None),
        value("start-beside", None),
        flag("oracle"),
        flag("no-timings"),
        flag("live"),
        flag("no-lane"),
        value("policy", None),
        value("pace", None),
        value("typist", None),
        flag("one-n"),
        value("model-speed", None),
        value("model-pass-ms", None),
        value("model-token-ms", None),
        value("score-cache", None),
        value("trace", None),
    ];
    spec.extend(neural::OPTIONS);
    spec.extend(HOSTED);
    let args = Args::parse(raw, &spec)?;
    let Some(data) = args.get("data") else {
        return Err("`bench typing` needs --data <evaluation_items.json>".to_string());
    };
    if args.flag("through-host") {
        if args.flag("neural") {
            return Err("`--through-host` goes without `--neural`".to_string());
        }
        let items = bench::load_items(data)?;
        if args.flag("live") {
            return bench_live_through_host(&args, &items);
        }
        let loads = args
            .get("loads")
            .unwrap_or("0")
            .split(',')
            .map(|n| n.trim().parse::<usize>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "`--loads` expects numbers separated by commas".to_string())?;
        let options = bench::hosted::TypingOptions {
            items: args.number("items", usize::MAX)?,
            paced_items: args.number("paced-items", 8)?,
            key_interval: std::time::Duration::from_millis(args.number("key-interval", 120)? as u64),
            loads,
            starts: args.number("starts", 3)?,
            start_beside: args
                .get("start-beside")
                .map(|n| {
                    n.parse::<usize>()
                        .map_err(|_| "`--start-beside` expects a number".to_string())
                })
                .transpose()?,
        };
        // The host's own time limit: this is the product as it runs.
        return bench::hosted::typing(&hosted_launch(&args, None)?, &items, &options);
    }
    let config = neural::Config::from_args(&args)?;
    let oracle = args.flag("oracle");
    let items = bench::load_items(data)?;
    let (_, dict) = open_dict(&args)?;
    let options = bench::typing::Options {
        items: args.number("items", usize::MAX)?,
        cache_items: args.number("cache-items", 20)?,
        paced_items: args.number("paced-items", 8)?,
        key_interval: std::time::Duration::from_millis(args.number("key-interval", 120)? as u64),
    };
    // A sample that spans the whole set: every `--every`-th sentence.
    let every = args.number("every", 1)?.max(1);
    let items = if args.flag("by-phrase") {
        bench::live::by_phrase(&dict, &items)
    } else {
        items
    };
    let items: Vec<bench::Item> = items.into_iter().step_by(every).collect();
    let items = &items[..options.items.min(items.len())];
    if items.is_empty() {
        return Err("no sentences to type".to_string());
    }

    // What to simulate.
    let mut policies = Vec::new();
    for policy in args.all("policy") {
        policies.push((
            policy.clone(),
            LiveConfig::parse(policy).map_err(|e| format!("`--policy`: {e}"))?,
        ));
    }
    if policies.is_empty() {
        for name in PRESETS {
            policies.push((
                name.to_string(),
                LiveConfig::preset(name).expect("a preset"),
            ));
        }
    }
    let list = |name: &str, default: &str| -> Vec<String> {
        args.get(name)
            .unwrap_or(default)
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect()
    };
    let has_model = oracle || config.is_some();
    let paces = list("pace", "120")
        .iter()
        .map(|text| Pace::parse(text))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("`--pace`: {e}"))?;
    let typists = list("typist", "exact")
        .iter()
        .map(|text| Typist::parse(text))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("`--typist`: {e}"))?;
    let one_n = one_n(&args, &typists)?;
    let speeds = list("model-speed", if has_model { "1" } else { "none" })
        .iter()
        .map(|text| Speed::parse(text))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("`--model-speed`: {e}"))?;
    if !has_model && speeds.iter().any(|speed| *speed != Speed::NoModel) {
        return Err(
            "`--model-speed` needs a model: add `--neural`, or `--oracle` for a stand-in"
                .to_string(),
        );
    }
    let trace = list("trace", "")
        .iter()
        .map(|text| {
            text.parse::<usize>()
                .map_err(|_| format!("`--trace` expects sentence numbers, got `{text}`"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let millis = |name: &str, default: f64| -> Result<std::time::Duration, String> {
        match args.get(name) {
            None => Ok(std::time::Duration::from_secs_f64(default / 1e3)),
            Some(text) => text
                .parse::<f64>()
                .ok()
                .filter(|ms| ms.is_finite() && *ms >= 0.0)
                .map(|ms| std::time::Duration::from_secs_f64(ms / 1e3))
                .ok_or_else(|| format!("`--{name}` expects milliseconds, got `{text}`")),
        }
    };
    let reference = Cost {
        pass: millis("model-pass-ms", bench::live::REFERENCE_PASS_MS)?,
        token: millis("model-token-ms", bench::live::REFERENCE_TOKEN_MS)?,
    };
    let plan = Plan {
        policies,
        paces,
        speeds,
        typists,
        one_n,
        trace,
    };
    let describe_cost = |cost: Cost| {
        format!(
            "{:.1} ms per forward pass + {:.2} ms per token evaluated",
            cost.pass.as_secs_f64() * 1e3,
            cost.token.as_secs_f64() * 1e3
        )
    };
    let announce = |model: &str| {
        println!("\ndisplay simulation: what a typist sees under each policy ({model})");
        println!(
            "typed       {} sentences from {data}, on a virtual clock",
            items.len()
        );
        if has_model {
            println!("model cost  x1 = {}", describe_cost(reference));
        }
    };
    let verify = config
        .as_ref()
        .map(|config| config.verify.clone())
        .unwrap_or_default();

    if oracle {
        let time = VirtualTime::default();
        let scorer = SimScorer::new(bench::live::incremental_oracle(&dict, items), time.clone());
        let verifier = tsubame_neural::Verifier::new(Arc::clone(&dict), scorer, verify)
            .with_clock(time.clock());
        let mut model = Model::new(verifier, time, reference);
        announce("a stand-in model that knows the reference");
        return promise_kept(bench::live::study(&dict, items, Some(&mut model), &plan));
    }
    let Some(config) = config else {
        announce("dictionary lane only");
        return promise_kept(bench::live::study::<tsubame_neural::OracleScorer>(
            &dict, items, None, &plan,
        ));
    };

    let time = VirtualTime::default();
    let inner: neural::AnyScorer = Box::new(neural::load_scorer(&config)?);
    let mut scorer = SimScorer::new(inner, time.clone());
    if let Some(path) = args.get("score-cache") {
        let loaded = scorer.load(path)?;
        eprintln!("score cache: {loaded} answers read from {path}");
    }
    let mut verifier =
        tsubame_neural::Verifier::new(Arc::clone(&dict), scorer, verify).with_clock(time.clock());
    let timings = !args.flag("no-timings");
    if timings {
        bench::typing::timings(
            &mut verifier,
            items,
            &options,
            &config.describe(),
            &neural::describe_backend(),
        )?;
    }
    let measured = verifier.scorer().measured_cost();
    let mut model = Model::new(verifier, time, reference);
    announce(&config.describe());
    if let Some((cost, calls)) = measured {
        println!(
            "            this machine, for comparison: {} (fitted to {calls} calls)",
            describe_cost(cost)
        );
    }
    let promises = bench::live::study(&dict, items, Some(&mut model), &plan);
    let mut verifier = model.verifier;
    if let Some(path) = args.get("score-cache") {
        let saved = verifier.scorer_mut().save(path)?;
        eprintln!("score cache: {saved} new answers written to {path}");
    }
    verifier.scorer_mut().set_cost(None);
    if timings {
        bench::typing::paced(&dict, verifier, items, &options)?;
    }
    promise_kept(promises)
}

/// `--one-n` of `bench typing`.
fn one_n(args: &Args, typists: &[bench::live::Typist]) -> Result<bool, String> {
    let one_n = args.flag("one-n");
    if one_n && typists.contains(&bench::live::Typist::Editing) {
        return Err("`--one-n` goes with `--typist exact` only".to_string());
    }
    Ok(one_n)
}

/// `bench typing --through-host --live`.
fn bench_live_through_host(args: &Args, items: &[bench::Item]) -> Result<(), String> {
    use bench::live::{Pace, Typist};
    let list = |name: &str, default: &str| -> Vec<String> {
        args.get(name)
            .unwrap_or(default)
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect()
    };
    let mut policies: Vec<String> = args.all("policy").to_vec();
    if policies.is_empty() {
        policies = vec![
            "steady,adapt=off,burst=off".to_string(),
            "steady".to_string(),
        ];
    }
    for policy in &policies {
        tsubame_core::live::Config::parse(policy).map_err(|e| format!("`--policy`: {e}"))?;
    }
    let paces = list("pace", "120")
        .iter()
        .map(|text| Pace::parse(text))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("`--pace`: {e}"))?;
    let typists = list("typist", "exact,editing")
        .iter()
        .map(|text| Typist::parse(text))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("`--typist`: {e}"))?;
    let one_n = one_n(args, &typists)?;
    let no_lane = args.flag("no-lane");
    let launch = if no_lane {
        let host = bench::ipc::find_host(args.get("host"))?;
        bench::hosted::Launch {
            infer: None,
            model: std::path::PathBuf::new(),
            host,
            dict: dict_path(args),
            threads: None,
            budget_ms: None,
            lane: false,
            user_data: false,
            ignore_taught: false,
            seen_at_once: false,
            now: None,
        }
    } else {
        hosted_launch(args, None)?
    };
    let options = bench::hosted_live::LiveOptions {
        items: args.number("paced-items", 8)?,
        policies,
        typists,
        paces,
        one_n,
    };
    bench::hosted_live::typing(&launch, items, &options)
}

/// Fails the command if the display simulation saw converted text go back to
/// kana, or text chosen by hand shown otherwise: the policy promises that
/// neither happens.
fn promise_kept((reverted, overwritten): (usize, usize)) -> Result<(), String> {
    if reverted > 0 {
        return Err(format!(
            "converted text went back to kana {reverted} times; the display policy must never do that"
        ));
    }
    if overwritten > 0 {
        return Err(format!(
            "text chosen by hand was shown otherwise {overwritten} times; the display policy must never do that"
        ));
    }
    Ok(())
}
