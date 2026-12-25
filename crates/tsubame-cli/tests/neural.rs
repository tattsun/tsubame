//! The neural lane from the command line. Everything here runs without a
//! model except the last test, which needs the `neural` feature and the
//! pinned model (at `$TSUBAME_MODEL` or `data/models/`); it is skipped when
//! the model is absent, unless `TSUBAME_REQUIRE_MODEL` is set.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn tsubame(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tsubame"))
        .args(args)
        .env_remove("TSUBAME_DICT")
        .env_remove("TSUBAME_MODEL")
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

fn stderr(output: &Output) -> String {
    assert!(!output.status.success(), "the command should fail");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A dictionary built from the hand-written fixture, and two items: one the
/// lattice can write but the dictionary lane ranks second, one it cannot.
struct Workspace {
    dir: PathBuf,
    dict: String,
    items: String,
}

impl Workspace {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("tsubame-neural-cli-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dict = dir.join("mini.dic").to_string_lossy().into_owned();
        let items = dir.join("items.json");
        std::fs::write(
            &items,
            r#"[
              {"index": "1", "context_text": "", "input": "ネコガサカナヲタベル",
               "expected_output": ["ネコが肴を食べる"]},
              {"index": "2", "context_text": "昨日、", "input": "ニホンゴヲベンキョウスル",
               "expected_output": ["日本語を勉強した"]}
            ]"#,
        )
        .unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../tsubame-core/tests/fixtures/mozc-mini");
        stdout(&tsubame(&[
            "dict",
            "build",
            "--mozc",
            &fixture.to_string_lossy(),
            "--output",
            &dict,
        ]));
        Workspace {
            dir,
            dict,
            items: items.to_string_lossy().into_owned(),
        }
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn an_oracle_shows_what_the_lattice_allows() {
    let ws = Workspace::new("oracle");
    let before = ws.path("before.tsv");
    let dictionary = stdout(&tsubame(&[
        "bench", "accuracy", "--dict", &ws.dict, "--data", &ws.items, "--dump", &before,
    ]));
    assert!(
        dictionary.contains("top-1 accuracy          0.0%  (0/2)"),
        "{dictionary}"
    );

    let after = ws.path("after.tsv");
    let oracle = stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--oracle",
        "--failures",
        "--baseline",
        &before,
        "--dump",
        &after,
    ]));
    for expected in [
        "verification by an oracle",
        // The ordinary report, for the verified results.
        "top-1 accuracy         50.0%  (1/2)",
        "what verification changed",
        "0.0% -> 50.0%  (0 -> 1 of 2)",
        "1 fixed, 0 broken",
        "still wrong           1",
        "not in the lattice  1",
        "loop did not reach  0",
        // The paired comparison with the dictionary lane's dump.
        "fixed 1, broken 0",
        // The failure that is left, with the draft it started from.
        "[2] にほんごをべんきょうする  (not in the lattice;",
        "  draft    日本語を勉強する",
    ] {
        assert!(
            oracle.contains(expected),
            "missing {expected:?} in:\n{oracle}"
        );
    }
    let dump = std::fs::read_to_string(&after).unwrap();
    assert!(dump.contains("\tネコが肴を食べる\t"), "{dump}");

    // With one forward pass the loop cannot finish the first item.
    let limited = stdout(&tsubame(&[
        "bench",
        "accuracy",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--oracle",
        "--neural",
        "--inference-limit",
        "1",
    ]));
    assert!(limited.contains("1 out of passes"), "{limited}");
}

#[test]
fn the_display_policies_are_simulated_without_a_model() {
    let ws = Workspace::new("display");
    // The dictionary lane alone: every preset, one pace.
    let alone = stdout(&tsubame(&[
        "bench", "typing", "--dict", &ws.dict, "--data", &ws.items,
    ]));
    for expected in [
        "display simulation",
        "dictionary lane only",
        "120 ms per key, no model",
        "\n  steady ",
        "\n  eager ",
        "\n  calm ",
        "\n  held ",
        "\n  raw ",
        "rewrites per 100 kana",
        "went back to kana 0 times",
    ] {
        assert!(
            alone.contains(expected),
            "missing {expected:?} in:\n{alone}"
        );
    }
    // The model's own timings need the model.
    assert!(!alone.contains("tsubame typing benchmark"), "{alone}");

    // A stand-in model at two speeds, two paces, chosen policies, and the
    // displays of the first sentence one by one.
    let oracle = stdout(&tsubame(&[
        "bench",
        "typing",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--oracle",
        "--policy",
        "steady",
        "--policy",
        "eager,hold=1,window=off",
        "--pace",
        "60,bursty",
        "--model-speed",
        "1,10,none",
        "--trace",
        "0",
    ]));
    for expected in [
        "a stand-in model that knows the reference",
        "model cost  x1 = 11.8 ms per forward pass + 0.98 ms per token evaluated",
        "60 ms per key, model cost x1\n",
        "60 ms per key, model cost x10\n",
        "60 ms per key, no model",
        "bursts and pauses, model cost x10",
        "\n  eager,hold=1,window=off ",
        "went back to kana 0 times",
        "sentence 0, display by display",
    ] {
        assert!(
            oracle.contains(expected),
            "missing {expected:?} in:\n{oracle}"
        );
    }
    assert!(!oracle.contains("\n  calm "), "{oracle}");
}

#[test]
fn neural_options_are_checked() {
    let ws = Workspace::new("options");
    let missing = ws.path("no-such-model.gguf");
    for (args, expected) in [
        (
            &[
                "bench",
                "typing",
                "--dict",
                &ws.dict,
                "--data",
                &ws.items,
                "--model-speed",
                "2",
            ][..],
            "`--model-speed` needs a model",
        ),
        (
            &[
                "bench", "typing", "--dict", &ws.dict, "--data", &ws.items, "--policy", "fast",
            ],
            "unknown preset `fast`",
        ),
        (
            &[
                "bench",
                "typing",
                "--dict",
                &ws.dict,
                "--data",
                &ws.items,
                "--policy",
                "steady,hold=many",
            ],
            "`hold=many`",
        ),
        (
            &[
                "bench", "typing", "--dict", &ws.dict, "--data", &ws.items, "--pace", "0",
            ],
            "not a pace",
        ),
        (
            &["convert", "--dict", &ws.dict, "--model", &missing, "ねこ"],
            "`--model` needs `--neural`",
        ),
        (
            &[
                "convert",
                "--dict",
                &ws.dict,
                "--neural",
                "--model",
                &missing,
                "--proper-margin",
                "always",
                "ねこ",
            ],
            "`--proper-margin` expects a number >= 0, `never` or `off`",
        ),
        (
            &[
                "convert",
                "--dict",
                &ws.dict,
                "--neural",
                "--model",
                &missing,
                "--full-name-margin",
                "-1",
                "ねこ",
            ],
            "`--full-name-margin` expects a number >= 0, `never` or `off`",
        ),
        (
            &[
                "convert", "--dict", &ws.dict, "--neural", "--prefix", "猫", "ねこ",
            ],
            // Either the lane is not compiled in, or there is no model, or
            // the two options are refused together: never a conversion.
            "",
        ),
        (
            &[
                "convert",
                "--dict",
                &ws.dict,
                "--neural",
                "--model",
                &missing,
                "--model-name",
                "no-such-model",
                "ねこ",
            ],
            "no-such-model",
        ),
        (
            &[
                "convert", "--dict", &ws.dict, "--neural", "--model", &missing, "ねこ",
            ],
            if cfg!(feature = "neural") {
                "no-such-model.gguf"
            } else {
                "built without the neural lane"
            },
        ),
    ] {
        let message = stderr(&tsubame(args));
        assert!(message.starts_with("error: "), "{args:?}: {message}");
        assert!(message.contains(expected), "{args:?}: {message}");
    }
}

#[cfg(feature = "neural")]
fn model() -> Option<String> {
    let path = match std::env::var_os("TSUBAME_MODEL") {
        Some(path) => PathBuf::from(path),
        None => {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/models/zenz-v3.2-small.gguf")
        }
    };
    if path.is_file() {
        return Some(path.to_string_lossy().into_owned());
    }
    assert!(
        std::env::var_os("TSUBAME_REQUIRE_MODEL").is_none(),
        "TSUBAME_REQUIRE_MODEL is set but there is no model at {}",
        path.display()
    );
    eprintln!("skipped: no model at {}", path.display());
    None
}

#[cfg(feature = "neural")]
#[test]
fn the_model_verifies_conversions() {
    let Some(model) = model() else { return };
    let ws = Workspace::new("model");

    let converted = stdout(&tsubame(&[
        "convert",
        "--dict",
        &ws.dict,
        "--neural",
        "--model",
        &model,
        "-n",
        "2",
        "ねこがさかなをたべる",
    ]));
    let lines: Vec<&str> = converted.lines().collect();
    assert!(lines[0].starts_with("# neural: "), "{converted}");
    assert!(lines[0].contains("forward pass"), "{converted}");
    assert_eq!(lines[1], "猫が魚を食べる", "{converted}");
    assert_eq!(lines.len(), 3, "{converted}");

    // A file that is not the pinned model is refused, whatever it is called.
    let fake = ws.path("zenz-v3.2-small.gguf");
    std::fs::write(&fake, b"GGUF").unwrap();
    let refused = stderr(&tsubame(&[
        "convert", "--dict", &ws.dict, "--neural", "--model", &fake, "ねこ",
    ]));
    assert!(refused.contains("SHA-256"), "{refused}");

    let accuracy = stdout(&tsubame(&[
        "bench", "accuracy", "--dict", &ws.dict, "--data", &ws.items, "--neural", "--model", &model,
    ]));
    for expected in [
        "dictionary lane + neural verification",
        "model                 zenz-v3.2-small (zenz-v3)",
        "backend               llama.cpp ",
        "what verification changed",
        "forward passes",
        "time to the verified result",
    ] {
        assert!(
            accuracy.contains(expected),
            "missing {expected:?} in:\n{accuracy}"
        );
    }

    let typing = stdout(&tsubame(&[
        "bench",
        "typing",
        "--dict",
        &ws.dict,
        "--data",
        &ws.items,
        "--neural",
        "--model",
        &model,
        "--cache-items",
        "1",
        "--paced-items",
        "1",
        "--key-interval",
        "20",
    ]));
    for expected in [
        "tsubame typing benchmark",
        "per key: ",
        "key-value cache reuse",
        "after the last key: ",
        "display simulation",
        "went back to kana 0 times",
        "typing against the clock",
    ] {
        assert!(
            typing.contains(expected),
            "missing {expected:?} in:\n{typing}"
        );
    }
}
