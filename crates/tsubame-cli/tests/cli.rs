//! Runs the `tsubame` binary end to end on the hand-written fixture
//! dictionary: build, inspect, convert, the benchmarks, the derivation of an
//! evaluation set from a (synthetic) corpus directory, and the commands that
//! talk to a running engine host.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tsubame_ipc::settings::DEFAULT_KEYS_PRESET;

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
fn postal_codes_are_in_a_dictionary_built_from_fetched_data() {
    // The layout scripts/fetch-data.sh makes: mozc/ and postal/ side by
    // side. The rows and the edition are made up for this test.
    let root = std::env::temp_dir().join(format!("tsubame-cli-{}-postal", std::process::id()));
    let (mozc, postal) = (root.join("mozc"), root.join("postal"));
    std::fs::create_dir_all(&mozc).unwrap();
    std::fs::create_dir_all(&postal).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini");
    for entry in std::fs::read_dir(&fixture).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), mozc.join(entry.file_name())).unwrap();
    }
    let csv = postal.join("utf_ken_all.csv");
    std::fs::write(
        &csv,
        "99101,\"999  \",\"9990001\",\"ミホンケン\",\"ミホンシ\",\"ミホンチョウ\",\
         \"見本県\",\"見本市\",\"見本町\",0,0,0,0,0,0\r\n",
    )
    .unwrap();
    std::fs::write(postal.join("edition.txt"), "2026-01-31\n").unwrap();
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let dict = path(&root.join("with.dic"));

    // Found without being named, and its edition recorded.
    let built = stdout(&tsubame(&[
        "dict",
        "build",
        "--mozc",
        &path(&mozc),
        "-o",
        &dict,
    ]));
    assert!(built.contains("  1 postal code rows"), "{built}");
    let info = stdout(&tsubame(&["dict", "info", &dict, "--verify"]));
    assert!(info.contains("postal code rows 1"), "{info}");
    assert!(info.contains("postal_edition=2026-01-31"), "{info}");
    let list = stdout(&tsubame(&["convert", "-d", &dict, "-n", "3", "999-0001"]));
    assert_eq!(
        list.lines().collect::<Vec<_>>(),
        [
            "999-0001",
            "見本県見本市見本町",
            "〒999-0001 見本県見本市見本町"
        ]
    );
    // Without its hyphen the code is first a number, with the address after
    // the number's common forms.
    let list = stdout(&tsubame(&["convert", "-d", &dict, "-n", "9", "9990001"]));
    let lines: Vec<&str> = list.lines().collect();
    assert_eq!(lines[0], "9990001", "{list}");
    assert_eq!(
        lines[6..8],
        ["見本県見本市見本町", "〒999-0001 見本県見本市見本町"],
        "{list}"
    );

    // Left out on request; named explicitly; and a file that was named
    // must exist.
    let without = path(&root.join("without.dic"));
    let built = stdout(&tsubame(&[
        "dict",
        "build",
        "--mozc",
        &path(&mozc),
        "-o",
        &without,
        "--no-postal",
    ]));
    assert!(built.contains("  0 postal code rows"), "{built}");
    let built = stdout(&tsubame(&[
        "dict",
        "build",
        "--mozc",
        &path(&fixture),
        "-o",
        &without,
        "--postal",
        &path(&csv),
    ]));
    assert!(built.contains("  1 postal code rows"), "{built}");
    let mozc = path(&mozc);
    for bad in [
        &["--postal", "no-such-file.csv"][..],
        &["--postal", "x.csv", "--no-postal"][..],
    ] {
        let mut args = vec!["dict", "build", "--mozc", &mozc, "-o", "x.dic"];
        args.extend(bad);
        assert!(!tsubame(&args).status.success(), "{args:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn names_from_other_lists_are_in_a_dictionary_built_from_fetched_data() {
    // The layout scripts/fetch-data.sh makes: mozc/ and names/ side by side.
    // Every word and name is made up for this test.
    let root = std::env::temp_dir().join(format!("tsubame-cli-{}-names", std::process::id()));
    let (mozc, names) = (root.join("mozc"), root.join("names"));
    std::fs::create_dir_all(&mozc).unwrap();
    std::fs::create_dir_all(&names).unwrap();
    let write = |path: std::path::PathBuf, text: &str| std::fs::write(path, text).unwrap();
    let classes = [
        "BOS/EOS,*,*,*,*,*,*",
        "名詞,一般,*,*,*,*,*",
        "名詞,サ変接続,*,*,*,*,*",
        "名詞,固有名詞,人名,一般,*,*,*",
        "助詞,係助詞,*,*,*,*,は",
    ];
    let id_def: Vec<String> = classes
        .iter()
        .enumerate()
        .map(|(id, name)| format!("{id} {name}\n"))
        .collect();
    write(mozc.join("id.def"), &id_def.concat());
    write(
        mozc.join("connection_single_column.txt"),
        &format!("5\n{}", "0\n".repeat(25)),
    );
    write(
        mozc.join("dictionary00.txt"),
        "れいだい\t1\t1\t5000\t例題\nためしざわれい\t3\t3\t4000\t試沢例\n\
         やま\t1\t1\t2000\t山\nは\t4\t4\t100\tは\nきれい\t1\t1\t3000\tきれい\n",
    );
    write(
        names.join("wikidata.tsv"),
        "かくうざきれいこ\t架空崎零子\thuman\t2\nやまはきれい\t見本谷例仁\thuman\t0\n",
    );
    write(
        names.join("buimei-dict.txt"),
        "みほんだにさんぷる\t見本谷サンプル\t\n",
    );
    write(
        names.join("vtuber-dictionary.tsv"),
        "ためしざわれいじ\t試沢例仁\n",
    );
    write(
        names.join("otaku-game-ime-dict.txt"),
        "れいだい\t例題\t名詞\t\nれいだいしゅう\t例題集\t名詞\t\n",
    );
    write(names.join("versions.txt"), "wikidata=2026-01-31\n");
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let (mozc, names) = (path(&mozc), path(&names));
    let dict = path(&root.join("with.dic"));
    let report = path(&root.join("report.tsv"));

    // Found without being named; counted and recorded.
    let build = ["dict", "build", "--mozc", &mozc, "--no-postal", "-o", &dict];
    let built = stdout(&tsubame(
        &[&build[..], &["--names-report", &report]].concat(),
    ));
    assert!(built.contains("  10 entries"), "{built}");
    assert!(
        built.contains("  5 names added from other lists"),
        "{built}"
    );
    assert!(
        built.contains("otaku-game-ime-dict: 1 of 2 rows (not in-source 1)"),
        "{built}"
    );
    assert!(built.contains("  1 of them sound like"), "{built}");
    let info = stdout(&tsubame(&["dict", "info", &dict, "--verify"]));
    assert!(info.contains("names.buimei-dict=1"), "{info}");
    assert!(info.contains("names_like_phrases=1"), "{info}");
    assert!(info.contains("names_version.wikidata=2026-01-31"), "{info}");
    let convert = |reading: &str| {
        let converted = stdout(&tsubame(&["convert", "-d", &dict, "-n", "9", reading]));
        converted.lines().map(str::to_string).collect::<Vec<_>>()
    };
    assert_eq!(convert("かくうざきれいこ")[0], "架空崎零子");
    // A name that sounds like a phrase comes after it (5100 against 4500
    // for the name, before that was made dearer), but it does come.
    assert_eq!(convert("やまはきれい")[..2], ["山はきれい", "見本谷例仁"]);
    let report = std::fs::read_to_string(report).unwrap();
    assert_eq!(
        report,
        "dropped\tin-source\totaku-game-ime-dict\tれいだい\t例題\n\
         phrase\tやまはきれい\t見本谷例仁\t山はきれい\t4500\t6100\n"
    );

    // The same bytes again; none of them on request; and named explicitly.
    let again = path(&root.join("again.dic"));
    let build = [
        "dict",
        "build",
        "--mozc",
        &mozc,
        "--no-postal",
        "-o",
        &again,
    ];
    stdout(&tsubame(&[&build[..], &["--names", &names]].concat()));
    assert_eq!(
        std::fs::read(&dict).unwrap(),
        std::fs::read(&again).unwrap()
    );
    let built = stdout(&tsubame(&[&build[..], &["--no-names"]].concat()));
    assert!(built.contains("  5 entries"), "{built}");
    assert!(!built.contains("names added"), "{built}");

    // A directory that was named must exist, and every list be in it.
    for bad in [
        &["--names", "no-such-directory"][..],
        &["--names", &names, "--no-names"][..],
        &["--names-report", "x.tsv", "--no-names"][..],
    ] {
        assert!(
            !tsubame(&[&build[..], bad].concat()).status.success(),
            "{bad:?}"
        );
    }
    std::fs::remove_file(Path::new(&names).join("buimei-dict.txt")).unwrap();
    assert!(!tsubame(&build).status.success(), "a list is missing");
    let _ = std::fs::remove_dir_all(&root);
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
        // The second item has no path for its accepted output.
        "right up to spelling   50.0%  (1/2)",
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
    assert!(
        summary.contains("right up to spelling   50.0%"),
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

    // One line per item with the model's view of it, here a stand-in model
    // that prefers the accepted outputs. Item 2's reference is no path.
    let explain = ws.dir.join("explain.tsv").to_string_lossy().into_owned();
    stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--summary",
        "--oracle",
        "--explain",
        &explain,
    ]));
    let lines: Vec<Vec<String>> = std::fs::read_to_string(&explain)
        .unwrap()
        .lines()
        .map(|line| line.split('\t').map(str::to_string).collect())
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0][..4], ["#index", "cluster", "category", "correct"]);
    for line in &lines {
        assert_eq!(line.len(), lines[0].len(), "{line:?}");
    }
    let column = |name: &str| lines[0].iter().position(|c| c == name).unwrap();
    assert_eq!(lines[1][column("#index")], "1");
    assert_eq!(lines[1][column("correct")], "1");
    assert_eq!(lines[1][column("rerank_right")], "1");
    assert_eq!(lines[2][column("correct")], "0");
    assert_eq!(lines[2][column("cause")], "coverage");
    assert_eq!(lines[2][column("reference_is_path")], "0");
    assert_eq!(lines[2][column("rerank_rank")], "0");
    assert_eq!(
        lines[2][column("expected")],
        "日本語を勉強した | 日本語を学習する"
    );
    // Only with a model, in one process.
    let refused = tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--explain",
        &explain,
    ]);
    assert!(!refused.status.success());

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
        "with the user's data: 10000 user dictionary entries",
        "commit of a whole reading",
        "what the user's data costs",
        // The settings program's lists, with the store at its limit.
        "the settings program's lists, the store at its limit (20000 lessons)",
        "a page of 1024, the last used first",
        "the whole list, 20 pages",
        "forgetting one lesson",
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
fn asks_through_the_engine_host_as_the_candidate_window_does() {
    // Another package's binary, as for `bench ipc` below.
    let host = Path::new(env!("CARGO_BIN_EXE_tsubame"))
        .with_file_name(format!("tsubame-host{}", std::env::consts::EXE_SUFFIX));
    if !host.is_file() {
        eprintln!("SKIPPED: tsubame-host is not built (run the tests of the whole workspace)");
        return;
    }
    let ws = Workspace::new("window");
    let user = ws.dir.join("user.tsv").to_string_lossy().into_owned();
    std::fs::write(&user, "# made up\nさかな\t肴\t名詞\t\n").unwrap();
    let items = ws.dir.join("window.json").to_string_lossy().into_owned();
    std::fs::write(
        &items,
        r#"[
          {"index": "1", "context_text": "", "input": "サカナヲ", "expected_output": ["肴を"]},
          {"index": "2", "context_text": "", "input": "ネコガサカナヲタベル",
           "expected_output": ["猫が肴を食べる"]}
        ]"#,
    )
    .unwrap();
    let dump = ws.dir.join("window.tsv").to_string_lossy().into_owned();
    let report = stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        &items,
        "--user-dict",
        &user,
        "--window",
        "--dump",
        &dump,
    ]));
    for expected in [
        "as the candidate window asks, through the engine host, user dictionary",
        "(1 entry)",
        // `ねこが|さかなを|たべる`: the second phrase's list has it.
        "1 of 2 readings were converted into more than one phrase, \
         1 found in the list of a phrase after the first",
        "top-1 accuracy          0.0%  (0/2)",
        "top-10 accuracy       100.0%  (2/2)",
    ] {
        assert!(
            report.contains(expected),
            "missing {expected:?} in:\n{report}"
        );
    }
    let lines: Vec<String> = std::fs::read_to_string(&dump)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    // The phrase's own list: its reading in kana, not the whole reading's
    // partly katakana spellings that the whole-reading list has. The last
    // field: `魚を` for `肴を` is another word, not another spelling.
    assert!(
        lines[1].starts_with("1\t0\t2\t")
            && lines[1].ends_with("\t魚を | 肴を | さかなを | サカナヲ\t0"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].starts_with("2\t0\t2\t")
            && lines[2].contains("\t猫が魚を食べる | 猫が肴を食べる | "),
        "{}",
        lines[2]
    );

    // Not with what needs the engine in this process.
    for extra in ["--failures", "--neural", "--through-host"] {
        let output = tsubame(&[
            "bench", "accuracy", "--dict", &ws.dict, "--data", &items, "--window", extra,
        ]);
        assert!(!output.status.success(), "{extra}");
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
        "bench",
        "ipc",
        "--dict",
        &ws.dict,
        "--rounds",
        "2",
        "--starts",
        "2",
        "--start-limit",
        "1000",
    ]));
    for expected in [
        "machine ",
        "reference: one pass of FNV-1a over 64 MiB",
        "until converting",
        // What the host itself says each part of its start took.
        "host: ",
        "verified in",
        "checksum",
        "reverse",
        "limit 1000.00: within",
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

    // A start over the limit fails the run, after the whole report; the
    // fixture dictionary is tiny, but no start takes a millionth of the
    // reference.
    let over = tsubame(&[
        "bench",
        "ipc",
        "--dict",
        &ws.dict,
        "--rounds",
        "1",
        "--starts",
        "1",
        "--start-limit",
        "0.000001",
    ]);
    assert!(!over.status.success());
    assert!(String::from_utf8_lossy(&over.stdout).contains("goal: p95"));
    assert!(String::from_utf8_lossy(&over.stderr).contains("over the limit"));
    for bad in ["0", "-1", "fast"] {
        let output = tsubame(&["bench", "ipc", "--dict", &ws.dict, "--start-limit", bad]);
        assert!(!output.status.success(), "{bad}");
    }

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

#[test]
fn simulates_users_who_correct_the_converter() {
    let ws = Workspace::new("learning");
    // Two authors. The first writes ネコ, which the converter gets wrong
    // until it has been corrected once; the second writes 猫, and must not
    // be served the first one's habits.
    let items = ws.dir.join("authors.json");
    let item = |index: usize, author: &str, context: &str, reading: &str, expected: &str| {
        format!(
            "{{\"index\": \"{index}\", \"context_text\": \"{context}\", \"input\": \"{reading}\", \
             \"expected_output\": [\"{expected}\"], \"cluster\": \"{author}\"}}"
        )
    };
    let lines = [
        item(1, "a", "", "ネコガサカナヲタベル", "ネコが魚を食べる"),
        item(2, "b", "", "ネコガサカナヲタベル", "猫が魚を食べる"),
        item(3, "a", "ネコが魚を食べる", "ネコ", "ネコ"),
        item(4, "a", "ネコ", "ネコガサカナヲタベル", "ネコが魚を食べる"),
        item(5, "b", "猫が魚を食べる", "ネコ", "猫"),
    ];
    std::fs::write(&items, format!("[{}]", lines.join(",\n"))).unwrap();
    let items = items.to_string_lossy().into_owned();
    let dump = ws.dir.join("learning.tsv");

    let report = stdout(&tsubame(&[
        "bench",
        "learning",
        "--dict",
        &ws.dict,
        "--data",
        &items,
        "--dump",
        dump.to_str().unwrap(),
        "--fail-under-gain",
        "40",
    ]));
    assert!(
        report.contains("items 5, simulated users 2 (largest 3 sentences)"),
        "{report}"
    );
    let row = |name: &str| -> Vec<String> {
        report
            .lines()
            .find(|line| line.starts_with(name))
            .unwrap_or_else(|| panic!("no row {name}: {report}"))[name.len()..]
            .split_whitespace()
            .map(str::to_string)
            .collect()
    };
    assert_eq!(row("no learning (baseline)")[..2], ["40.0%", "(2/5)"]);
    assert_eq!(row("class of the committed word")[..2], ["40.0%", "(2/5)"]);
    // Fixed: the first author's second and third sentence. Broken: none.
    assert_eq!(
        row("learning + class")[..5],
        ["80.0%", "(4/5)", "2", "0", "+40.00"]
    );
    assert!(
        report.contains("commits: 5 of 5 are a conversion"),
        "{report}"
    );
    let dumped = std::fs::read_to_string(&dump).unwrap();
    assert!(dumped.contains("\n3\t1\t0\t1\tネコ\tネコ\n"), "{dumped}");
    assert!(dumped.contains("\n5\t1\t1\t1\t猫\t猫\n"), "{dumped}");

    // As one user, the two authors' habits fight each other.
    let report = stdout(&tsubame(&[
        "bench",
        "learning",
        "--dict",
        &ws.dict,
        "--data",
        &items,
        "--as-one-user",
    ]));
    assert!(
        report.contains("simulated users 1 (largest 5 sentences)"),
        "{report}"
    );

    // The floor is a floor.
    let output = tsubame(&[
        "bench",
        "learning",
        "--dict",
        &ws.dict,
        "--data",
        &items,
        "--fail-under-gain",
        "40.5",
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("below the required +40.50"));
    // Items that do not say who wrote them are not silently one user's.
    let output = tsubame(&["bench", "learning", "--dict", &ws.dict, "--data", &ws.items]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--as-one-user"));

    let report = stdout(&tsubame(&[
        "bench", "context", "--dict", &ws.dict, "--data", &items,
    ]));
    assert!(report.contains("tsubame context benchmark"), "{report}");
}

/// A host process that is killed when the test ends, however it ends.
struct HostProcess(std::process::Child);

impl Drop for HostProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A directory with a short path, removed when the test ends.
struct ShortDir(PathBuf);

impl ShortDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("tsc{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        ShortDir(dir)
    }
}

impl Drop for ShortDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn edits_the_user_dictionary_and_the_learning_of_a_running_host() {
    let host = Path::new(env!("CARGO_BIN_EXE_tsubame"))
        .with_file_name(format!("tsubame-host{}", std::env::consts::EXE_SUFFIX));
    if !host.is_file() {
        eprintln!("SKIPPED: tsubame-host is not built (run the tests of the whole workspace)");
        return;
    }
    let ws = Workspace::new("userdict");
    // The endpoint gets a directory of its own with a short name: the path
    // of a Unix socket is limited to about 100 bytes, and the temporary
    // directory of macOS already uses half of them.
    let runtime = ShortDir::new();
    let instance = format!("c{}", std::process::id());
    let runtime = runtime.0.to_string_lossy().into_owned();
    let user_dir = ws.dir.join("user");
    let endpoint = ["--instance", instance.as_str(), "--runtime-dir", &runtime];
    let run = |args: &[&str]| {
        let mut all = args.to_vec();
        all.extend_from_slice(&endpoint);
        tsubame(&all)
    };

    // An export as Google Japanese Input writes it, with what such files
    // have in practice: a comment, an empty line, a verb, a name tsubame
    // does not know, and a line that is not an entry.
    let export = ws.dir.join("export.txt");
    std::fs::write(
        &export,
        "# comment\n\
         つばめ\t燕\t名詞\t鳥\n\
         \n\
         ねこ\tネコ\t抑制単語\t\n\
         はしる\t走る\t動詞ラ行五段\t\n\
         ほげ\tホゲ\t謎の品詞\t\n\
         no tab here\n",
    )
    .unwrap();
    let export = export.to_string_lossy().into_owned();

    // Without a host: the file can be looked at, nothing else.
    let report = stdout(&run(&["userdict", "import", &export, "--dry-run"]));
    assert!(report.contains(": 4 entries"), "{report}");
    assert!(report.contains("1 lines are not entries"), "{report}");
    assert!(report.contains("(line 7)"), "{report}");
    // The verb conjugates: nothing to say about it.
    assert!(!report.contains("verbs and adjectives"), "{report}");
    assert!(report.contains("1  謎の品詞"), "{report}");
    assert!(report.contains("nothing was changed"), "{report}");
    let output = run(&["userdict", "import", &export]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not running"));

    let mut host = HostProcess(
        Command::new(&host)
            .arg("serve")
            .args(endpoint)
            .args(["--dict", &ws.dict, "--quiet", "--user-data-dir"])
            .arg(&user_dir)
            .env_remove("TSUBAME_DICT")
            .stdin(std::process::Stdio::null())
            .spawn()
            .expect("the host starts"),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let output = run(&["learning", "status"]);
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            assert!(text.contains("learning            on"), "{text}");
            assert!(text.contains("dictionary entries  0"), "{text}");
            break;
        }
        // A host that gave up has said why on its standard error.
        if let Some(status) = host.0.try_wait().unwrap() {
            panic!("the host stopped by itself: {status}");
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the host did not come up: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let report = stdout(&run(&["userdict", "import", &export]));
    assert!(report.contains("added 4, already there 0"), "{report}");
    // Importing the same file again changes nothing.
    let report = stdout(&run(&["userdict", "import", &export]));
    assert!(report.contains("added 0, already there 4"), "{report}");

    assert_eq!(
        stdout(&run(&["userdict", "add", "さかな", "鮭", "--comment", "x"])).trim(),
        "added"
    );
    assert_eq!(
        stdout(&run(&["userdict", "add", "サカナ", "鮭", "--comment=x"])).trim(),
        "already there"
    );
    assert_eq!(
        stdout(&run(&[
            "userdict",
            "add",
            "いく",
            "行く",
            "--pos",
            "動詞カ行促音便"
        ]))
        .trim(),
        "added"
    );
    // Under Google Japanese Input's name for the type, after a comment it
    // skips that gives tsubame's.
    let listed = stdout(&run(&["userdict", "list"]));
    assert_eq!(
        listed,
        "つばめ\t燕\t名詞\t鳥\n\
         ねこ\tネコ\t抑制単語\t\n\
         はしる\t走る\t動詞ラ行五段\t\n\
         ほげ\tホゲ\t謎の品詞\t\n\
         さかな\t鮭\t名詞\tx\n\
         #tsubame-pos\t動詞カ行促音便\n\
         いく\t行く\t動詞カ行五段\t\n"
    );
    assert_eq!(
        stdout(&run(&["userdict", "remove", "ほげ", "ホゲ"])).trim(),
        "removed 1"
    );
    assert!(
        !run(&["userdict", "remove", "ほげ", "ホゲ"])
            .status
            .success()
    );
    assert!(!run(&["userdict", "add", "よみだけ"]).status.success());
    assert!(!run(&["userdict", "frobnicate"]).status.success());

    // More words under one reading than it may hold, as an emoticon
    // collection has under かお, then words under other readings: those over
    // the limit are counted, and the import goes on with the rest.
    let per_reading = tsubame_core::user::dictionary::MAX_ENTRIES_PER_READING;
    let emoticons = ws.dir.join("emoticons.txt");
    let mut text = String::new();
    for i in 0..per_reading + 6 {
        text.push_str(&format!("かお\t顔{i}\t名詞\t\n"));
    }
    text.push_str("ほし\t星\t名詞\t\nうみ\t海\t名詞\t\n");
    std::fs::write(&emoticons, text).unwrap();
    let emoticons = emoticons.to_string_lossy().into_owned();
    let output = run(&["userdict", "import", &emoticons]);
    assert!(!output.status.success(), "not everything was added");
    let report = String::from_utf8_lossy(&output.stdout);
    let added = per_reading + 2;
    assert!(
        report.contains(&format!("added {added}, already there 0")),
        "{report}"
    );
    assert!(
        report.contains("6 entries were not added: over the user dictionary's limits"),
        "{report}"
    );
    let listed = stdout(&run(&["userdict", "list"]));
    assert!(
        listed.contains("ほし\t星\t名詞\t\nうみ\t海\t名詞\t\n"),
        "{listed}"
    );
    // One more under that reading, alone, is refused with the limits named.
    let output = run(&["userdict", "add", "かお", "顔その二"]);
    assert!(!output.status.success());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        said.contains(&format!("{per_reading} under one reading")),
        "{said}"
    );

    // The host saves by itself, into the directory it was given.
    let saved = user_dir.join("user-dictionary.tsv");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !std::fs::read_to_string(&saved)
        .is_ok_and(|text| text.contains("鮭") && !text.contains("ホゲ"))
    {
        assert!(std::time::Instant::now() < deadline, "nothing was saved");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // The host's own file keeps tsubame's name.
    let text = std::fs::read_to_string(&saved).unwrap();
    assert!(text.contains("いく\t行く\t動詞カ行促音便\t\n"), "{text}");

    assert!(stdout(&run(&["learning", "off"])).contains("learning is off"));
    assert!(stdout(&run(&["learning", "status"])).contains("learning            off"));
    assert!(stdout(&run(&["learning", "on"])).contains("learning is on"));
    assert!(stdout(&run(&["learning", "clear"])).contains("forgot 0 learned"));
    assert!(!run(&["learning"]).status.success());
    assert!(!run(&["learning", "status", "extra"]).status.success());

    // The settings, and the key table among them.
    let listed = stdout(&run(&["settings"]));
    assert!(
        listed.contains(&format!(
            "keys.preset = {DEFAULT_KEYS_PRESET} (the default)"
        )),
        "{listed}"
    );
    assert!(
        stdout(&run(&["settings", "set", "keys.preset", "ATOK"]))
            .contains("keys.preset is now atok")
    );
    assert_eq!(stdout(&run(&["settings", "get", "keys.preset"])), "atok\n");
    assert!(
        !run(&["settings", "set", "keys.preset", "foo"])
            .status
            .success()
    );
    assert!(!run(&["settings", "set", "nothing", "x"]).status.success());
    assert!(!run(&["settings", "get"]).status.success());
    // Private mode is one of them, and says that it is not saved.
    assert!(listed.contains("private = off (the default)"), "{listed}");
    assert!(listed.contains("not saved"), "{listed}");
    assert!(stdout(&run(&["settings", "set", "private", "on"])).contains("private is now on"));
    assert_eq!(stdout(&run(&["settings", "get", "private"])), "on\n");
    assert!(stdout(&run(&["settings", "reset", "private"])).contains("back to its default"));
    assert_eq!(stdout(&run(&["settings", "get", "private"])), "off\n");
    // A keymap as Google Japanese Input exports it, with a line tsubame
    // cannot use.
    let keymap = ws.dir.join("keymap.txt");
    std::fs::write(
        &keymap,
        "status\tkey\tcommand\r\n\
         Composition\tCtrl k\tCommit\r\n\
         ZeroQuerySuggestion\tTab\tCommitFirstSuggestion\r\n",
    )
    .unwrap();
    let keymap = keymap.to_string_lossy().into_owned();
    let output = run(&["keys", "import", &keymap]);
    assert!(output.status.success());
    let report = stdout(&output);
    assert!(
        report.contains("1 bindings, laid over the atok preset"),
        "{report}"
    );
    let problems = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        problems.contains("line 3: tsubame has no `ZeroQuerySuggestion` stage"),
        "{problems}"
    );
    assert_eq!(
        stdout(&run(&["keys", "export"])),
        "status\tkey\tcommand\nComposition\tCtrl k\tCommit\nZeroQuerySuggestion\tTab\tCommitFirstSuggestion\n"
    );
    let shown = stdout(&run(&["keys", "show"]));
    assert!(shown.contains("\nComposition\tCtrl k\tCommit\n"), "{shown}");
    assert!(
        shown.contains("\nComposition\tHenkan\tConvert\n"),
        "{shown}"
    );
    // A whole table says everything: nothing of a preset is left, and
    // the user is told what that costs.
    let output = run(&["keys", "import", &keymap, "--complete"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no key turns Japanese input on"));
    assert_eq!(
        stdout(&run(&["keys", "preset"])).lines().next(),
        Some("none")
    );
    assert_eq!(
        stdout(&run(&["keys", "show"])),
        "status\tkey\tcommand\nComposition\tCtrl k\tCommit\n"
    );
    // Saved by the host into files of the user's data.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !(std::fs::read_to_string(user_dir.join("keys.tsv"))
        .is_ok_and(|text| text.contains("Ctrl k"))
        && std::fs::read_to_string(user_dir.join("settings.tsv"))
            .is_ok_and(|text| text.contains("keys.preset\tnone")))
    {
        assert!(std::time::Instant::now() < deadline, "nothing was saved");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        stdout(&run(&["keys", "reset"]))
            .contains(&format!("back to the {DEFAULT_KEYS_PRESET} preset"))
    );
    assert_eq!(
        stdout(&run(&["settings", "get", "keys.preset"])),
        format!("{DEFAULT_KEYS_PRESET}\n")
    );
    assert_eq!(stdout(&run(&["keys", "export"])), "");
    assert!(!run(&["keys", "preset", "emacs"]).status.success());
    assert!(!run(&["keys"]).status.success());
    // The suggestion settings: settings like the others, shown and
    // changed, kept in the directory.
    let status = stdout(&run(&["suggest", "status"]));
    assert!(status.contains("suggest.show        on"), "{status}");
    assert!(status.contains("suggest.count       5"), "{status}");
    assert!(status.contains("history entries     0"), "{status}");
    assert!(stdout(&run(&["suggest", "off"])).contains("suggestions are off"));
    for (name, value) in [
        ("suggest.count", "3"),
        ("suggest.min-chars", "2"),
        ("suggest.dictionary", "off"),
    ] {
        assert!(run(&["settings", "set", name, value]).status.success());
    }
    let status = stdout(&run(&["suggest", "status"]));
    assert!(status.contains("suggest.show        off"), "{status}");
    assert!(status.contains("suggest.count       3"), "{status}");
    assert!(status.contains("suggest.dictionary  off"), "{status}");
    assert!(!status.contains("private mode"), "{status}");
    assert!(run(&["settings", "set", "private", "on"]).status.success());
    let status = stdout(&run(&["suggest", "status"]));
    assert!(status.contains("private mode is on"), "{status}");
    assert!(run(&["settings", "set", "private", "off"]).status.success());
    let listed = stdout(&run(&["settings"]));
    assert!(listed.contains("suggest.min-chars"), "{listed}");
    for bad in [
        &["settings", "set", "suggest.count", "10"][..],
        &["settings", "set", "suggest.count", "0"],
        &["settings", "set", "suggest.history", "maybe"],
        &["suggest", "set", "--count", "3"],
        &["suggest", "forget", "ひとつだけ"],
        &["suggest"],
    ] {
        assert!(!run(bad).status.success(), "{bad:?}");
    }
    assert!(stdout(&run(&["suggest", "forget", "つばめ", "鍔目"])).contains("removed 0"));
    // A word of the dictionary: off the suggestions, listed, and back.
    assert!(stdout(&run(&["suggest", "forget", "にほんご", "日本語"])).contains("removed 1"));
    assert_eq!(stdout(&run(&["suggest", "hidden"])), "にほんご\t日本語\n");
    let status = stdout(&run(&["suggest", "status"]));
    assert!(status.contains("hidden words        1"), "{status}");
    let listed = stdout(&run(&["settings"]));
    assert!(listed.contains("suggest.hidden = 1 words"), "{listed}");
    assert!(
        !run(&["settings", "set", "suggest.hidden", ""])
            .status
            .success()
    );
    assert!(
        !run(&["suggest", "restore", "にほんご", "二本後"])
            .status
            .success()
    );
    assert!(
        run(&["suggest", "restore", "にほんご", "日本語"])
            .status
            .success()
    );
    assert_eq!(stdout(&run(&["suggest", "hidden"])), "");
    assert!(stdout(&run(&["suggest", "clear"])).contains("forgot 0 entries"));
    // Live conversion: on for a user who never chose; switched off, it is
    // kept in the file like any other choice.
    let status = stdout(&run(&["live", "status"]));
    assert!(
        status.starts_with("live conversion     on (the default)\nenter               twice\npolicy              steady\n"),
        "{status}"
    );
    let status = stdout(&run(&["live", "off"]));
    assert!(status.starts_with("live conversion     off\n"), "{status}");
    let saved = user_dir.join("settings.tsv");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !std::fs::read_to_string(&saved).is_ok_and(|text| {
        text.contains("suggest.dictionary\toff")
            && text.contains("suggest.show\toff")
            && text.contains("live\toff")
    }) {
        assert!(
            std::time::Instant::now() < deadline,
            "the settings were not saved"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
