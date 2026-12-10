//! Runs the `tsubame` binary end to end on the hand-written fixture
//! dictionary: build, inspect, convert, and both benchmarks.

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
    assert!(
        accuracy.contains("top-1 accuracy        50.0%  (1/2)"),
        "{accuracy}"
    );
    assert!(
        accuracy.contains("with left context   0.0%  (0/1)"),
        "{accuracy}"
    );
    assert!(accuracy.contains("got      日本語を勉強する"), "{accuracy}");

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
    ] {
        let output = tsubame(args);
        assert!(!output.status.success(), "{args:?} should fail");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.starts_with("error: "), "{args:?}: {stderr}");
    }
}
