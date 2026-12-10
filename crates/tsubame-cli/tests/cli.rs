//! Runs the `tsubame` binary end to end on the hand-written fixture
//! dictionary: build, inspect, convert, both benchmarks, and the derivation
//! of an evaluation set from a (synthetic) corpus directory.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn tsubame(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tsubame"))
        .args(args)
        .env_remove("TSUBAME_DICT")
        .output()
        .expect("the tsubame binary runs")
}

fn stdout(output: &Output) -> String {
    assert!(
        output.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).expect("output is UTF-8")
}

struct Workspace {
    dir: PathBuf,
    dict: String,
    items: String,
}

impl Workspace {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tsubame-cli-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dict = dir.join("mini.dic").to_string_lossy().into_owned();
        let items = dir.join("items.json");
        std::fs::write(
            &items,
            r#"[
              {"index": "1", "context_text": "", "input": "ネコガサカナヲタベル",
               "expected_output": ["猫が魚を食べる"]},
              {"index": "2", "context_text": "昨日、", "input": "ニホンゴヲベンキョウスル",
               "expected_output": ["日本語を勉強した", "日本語を学習する"]}
            ]"#,
        )
        .unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini");
        let built = stdout(&tsubame(&[
            "dict",
            "build",
            "--mozc",
            &fixture.to_string_lossy(),
            "--output",
            &dict,
            "--note",
            "origin=cli-test",
        ]));
        assert!(built.contains("13 entries (13 in the source)"), "{built}");
        Workspace {
            dir,
            dict,
            items: items.to_string_lossy().into_owned(),
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn builds_inspects_and_converts() {
    let ws = Workspace::new("convert");

    let info = stdout(&tsubame(&["dict", "info", &ws.dict, "--verify"]));
    assert!(info.contains("entries         13"), "{info}");
    assert!(info.contains("origin=cli-test"), "{info}");
    assert!(info.contains("verified"), "{info}");

    let kana = stdout(&tsubame(&[
        "convert",
        "--dict",
        &ws.dict,
        "-n",
        "1",
        "ねこがさかなをたべる",
    ]));
    assert_eq!(kana.trim(), "猫が魚を食べる");

    // Katakana input is accepted as a reading too.
    let katakana = stdout(&tsubame(&["convert", "-d", &ws.dict, "-n", "1", "ネコガ"]));
    assert_eq!(katakana.trim(), "猫が");

    let romaji = stdout(&tsubame(&[
        "convert",
        "--dict",
        &ws.dict,
        "--romaji",
        "--count",
        "2",
        "--segments",
        "nihongowobenkyousuru",
    ]));
    let lines: Vec<&str> = romaji.lines().collect();
    assert_eq!(lines[0], "# にほんごをべんきょうする");
    assert!(lines[1].starts_with("日本語を勉強する\t"), "{romaji}");
    assert!(lines[1].ends_with("日本語(にほんご) を(を) 勉強(べんきょう) する(する)"));
    assert_eq!(lines.len(), 3);

    let constrained = stdout(&tsubame(&[
        "convert",
        "--dict",
        &ws.dict,
        "-n",
        "1",
        "--prefix",
        "ネコ",
        "ねこが",
    ]));
    assert_eq!(constrained.trim(), "ネコが");
    let impossible = stdout(&tsubame(&[
        "convert",
        "--dict",
        &ws.dict,
        "--prefix",
        "犬",
        "ねこが",
    ]));
    assert_eq!(impossible.trim(), "(no candidates)");
}

#[test]
fn runs_the_benchmarks() {
    let ws = Workspace::new("bench");

    let accuracy = stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--failures",
    ]));
    for expected in [
        // Two items say very little: the interval is nearly everything.
        "top-1 accuracy         50.0%  (1/2)        95% CI 9.5-90.5",
        "top-10 accuracy        50.0%  (1/2)",
        "mean CER (top-1)",
        "  with                  0.0%  (0/1)",
        "  without             100.0%  (1/1)",
        "by reading length (characters)",
        "  kana and kanji only  50.0%  (1/2)",
        "failures by kind",
        // Neither accepted output matches the reading, so no path spells it.
        "cannot be produced at all",
        "[2] にほんごをべんきょうする",
        "  got      日本語を勉強する",
        "  expected 日本語を勉強した",
        "  kind     unreachable: after `日本語を勉強` cannot write `した`",
    ] {
        assert!(
            accuracy.contains(expected),
            "missing {expected:?} in:\n{accuracy}"
        );
    }
    // AJIMEE-Bench names no categories or authors, so neither is reported.
    assert!(!accuracy.contains("by category"), "{accuracy}");
    assert!(!accuracy.contains("resampling"), "{accuracy}");

    // Totals only, then a per-item dump and a comparison against it.
    let dump = ws.dir.join("dump.tsv").to_string_lossy().into_owned();
    let summary = stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--summary",
        "--no-context",
        "--dump",
        &dump,
    ]));
    assert!(
        summary.contains("top-1 accuracy         50.0%"),
        "{summary}"
    );
    assert!(!summary.contains("by left context"), "{summary}");
    let lines: Vec<String> = std::fs::read_to_string(&dump)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].starts_with("#index\tcorrect\t"));
    assert!(
        lines[1].starts_with("1\t1\t1\t0.0000\t\t\t"),
        "{}",
        lines[1]
    );
    assert!(lines[2].starts_with("2\t0\t0\t"), "{}", lines[2]);
    let compared = stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--summary",
        "--baseline",
        &dump,
    ]));
    assert!(
        compared.contains("fixed 0, broken 0: +0.00 points; exact sign test p = 1.0000"),
        "{compared}"
    );

    // The regression guard used in CI.
    let guarded = |floor: &str| {
        tsubame(&[
            "bench",
            "accuracy",
            "--dict",
            &ws.dict,
            "--data",
            &ws.items,
            "--fail-under",
            floor,
        ])
    };
    assert!(guarded("50").status.success());
    let below = guarded("50.1");
    assert!(!below.status.success());
    assert!(String::from_utf8_lossy(&below.stderr).contains("below the required 50.1%"));
    assert!(!guarded("nan").status.success());

    let latency = stdout(&tsubame(&[
        "bench", "latency", "--dict", &ws.dict, "--data", &ws.items, "--rounds", "2", "--spawn",
        "2",
    ]));
    for expected in [
        "machine ",
        "cold start",
        "process launch to first result",
        "full conversion",
        "one keystroke",
        "10 candidates",
        "prefix constraint",
        "p95",
        "goal: p95 under 2.00 ms",
    ] {
        assert!(
            latency.contains(expected),
            "missing {expected:?} in:\n{latency}"
        );
    }
}

/// A two-article corpus in the KNB corpus's layout, written for this test.
fn write_corpus(root: &Path) {
    let word = |surface: &str, reading: &str| {
        format!("{surface} {reading} {surface} 名詞 6 普通名詞 1 * 0 * 0 NIL\n")
    };
    type Words<'a> = &'a [(&'a str, &'a str)];
    let sentences: [(&str, &str, Words); 3] = [
        (
            "KN002_Gourmet_1",
            "KN002_Gourmet_1-1-1-01",
            &[
                ("猫", "ねこ"),
                ("が", "が"),
                ("魚", "さかな"),
                ("を", "を"),
                ("食べる", "たべる"),
            ],
        ),
        (
            "KN002_Gourmet_1",
            "KN002_Gourmet_1-1-2-01",
            &[("３", "さん"), ("匹", "びき"), ("の", "の"), ("犬", "いぬ")],
        ),
        (
            "KN007_Kyoto_1",
            "KN007_Kyoto_1-1-1-01",
            &[
                ("日本語", "にほんご"),
                ("を", "を"),
                ("勉強", "べんきょう"),
                ("する", "する"),
            ],
        ),
    ];
    for (article, id, words) in sentences {
        let dir = root.join(article);
        std::fs::create_dir_all(&dir).unwrap();
        let mut text = format!("# S-ID:{id} KNP:2008/02/25\n* -1D\n+ -1D\n");
        for (surface, reading) in words {
            text.push_str(&word(surface, reading));
        }
        text.push_str("EOS\n");
        std::fs::write(dir.join(id), text).unwrap();
    }
}

#[test]
fn derives_an_evaluation_set_and_scores_it() {
    let ws = Workspace::new("derive");
    let corpus = ws.dir.join("corpus1");
    write_corpus(&corpus);
    let out = ws.dir.join("eval");
    let derive = |extra: &[&str]| {
        let mut args = vec![
            "bench",
            "derive",
            "--knbc",
            corpus.to_str().unwrap(),
            "--output",
            out.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        tsubame(&args)
    };

    // A corpus that is not the pinned release must not pass for it.
    let refused = derive(&[]);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("would not be the reference set"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
    // ... nor leave files behind under the reference set's names.
    assert!(!out.join("knbc-dev.json").exists());
    assert!(!out.join("knbc-heldout.json").exists());

    let derived = stdout(&derive(&["--allow-mismatch"]));
    assert!(derived.contains("2 articles, 3 annotated"), "{derived}");
    assert!(derived.contains("2 items by 1 authors"), "{derived}");
    assert!(derived.contains("1 items by 1 authors"), "{derived}");
    assert!(derived.contains("NOT the reference set"), "{derived}");

    let dev = std::fs::read_to_string(out.join("knbc-dev.json")).unwrap();
    assert!(
        dev.contains(
            "{\"index\": \"KN002_Gourmet_1-1-2-01\", \"context_text\": \"猫が魚を食べる\", \
             \"input\": \"3ビキノイヌ\", \"expected_output\": [\"３匹の犬\", \"3匹の犬\"], \
             \"category\": \"Gourmet\", \"cluster\": \"KN002\"}"
        ),
        "{dev}"
    );

    // The derived file is ordinary benchmark input.
    let accuracy = stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        out.join("knbc-dev.json").to_str().unwrap(),
    ]));
    assert!(accuracy.contains("items                 2"), "{accuracy}");
    assert!(accuracy.contains("by category\n  Gourmet"), "{accuracy}");
    let heldout = stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        out.join("knbc-heldout.json").to_str().unwrap(),
        "--summary",
    ]));
    assert!(
        heldout.contains("top-1 accuracy        100.0%  (1/1)"),
        "{heldout}"
    );
}

#[test]
fn reports_usage_errors() {
    let help = stdout(&tsubame(&["help"]));
    assert!(help.contains("USAGE"));
    assert!(stdout(&tsubame(&["--version"])).starts_with("tsubame "));

    for args in [
        &["frobnicate"][..],
        &["convert", "--dict", "/nonexistent/dictionary.dic", "あ"],
        &["convert", "--no-such-option"],
        &["dict", "build", "--output", "x.dic"],
        &["dict", "info"],
        &["bench", "accuracy"],
        &["bench", "derive"],
        &["bench", "derive", "--knbc", "/nonexistent/corpus1"],
        &[
            "bench",
            "derive",
            "--knbc",
            "/nonexistent/corpus1",
            "-o",
            "/nonexistent/out",
        ],
    ] {
        let output = tsubame(args);
        assert!(!output.status.success(), "{args:?} should fail");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.starts_with("error: "), "{args:?}: {stderr}");
    }
}

#[test]
fn times_keystrokes_through_the_engine_host() {
    // The host is another package's binary. A build of the whole workspace
    // (what CI does) puts it next to `tsubame`; a build of this package
    // alone does not.
    let host = Path::new(env!("CARGO_BIN_EXE_tsubame"))
        .with_file_name(format!("tsubame-host{}", std::env::consts::EXE_SUFFIX));
    if !host.is_file() {
        eprintln!("SKIPPED: tsubame-host is not built (run the tests of the whole workspace)");
        return;
    }
    let ws = Workspace::new("ipc");

    let report = stdout(&tsubame(&[
        "bench", "ipc", "--dict", &ws.dict, "--rounds", "2",
    ]));
    for expected in [
        "machine ",
        "launch until ready (dictionary verified)",
        "connect + handshake",
        "empty round trip",
        "one keystroke through the host",
        "in-process",
        "cost of the process boundary",
        "10 candidates",
        "goal: p95 under 2.00 ms",
    ] {
        assert!(
            report.contains(expected),
            "missing {expected:?} in:\n{report}"
        );
    }

    // `bench latency` ends with the same section, unless told not to.
    let latency = |extra: &[&str]| {
        let mut args = vec![
            "bench", "latency", "--dict", &ws.dict, "--data", &ws.items, "--rounds", "1",
            "--spawn", "0",
        ];
        args.extend_from_slice(extra);
        stdout(&tsubame(&args))
    };
    assert!(latency(&[]).contains("one keystroke through the host"));
    assert!(!latency(&["--no-ipc"]).contains("through the host"));

    // A host that cannot be started is an error when it was asked for.
    let missing = tsubame(&[
        "bench",
        "ipc",
        "--dict",
        &ws.dict,
        "--host",
        "/nonexistent/host",
    ]);
    assert!(!missing.status.success());
}
