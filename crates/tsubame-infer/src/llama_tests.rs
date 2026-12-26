//! Tests that run the real runtime. Those that need the model look for it
//! at `$TSUBAME_MODEL` or `data/models/` in the workspace, and are skipped
//! when it is not there — unless `TSUBAME_REQUIRE_MODEL` is set, as it is in
//! CI, where a missing model is a failure.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicI32;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::batches::BatchRule;
use crate::llama::{self, Context, Model};
use crate::{LlamaOptions, LlamaScorer};
use tsubame_neural::scorer::{CompleteRequest, ScoreError, ScoreRequest, Scorer};
use tsubame_neural::testutil::dictionary;
use tsubame_neural::{
    DEFAULT_MODEL, ModelError, ModelSpec, Status, Verifier, VerifyOptions, VerifyRequest,
};

fn spec() -> ModelSpec {
    ModelSpec::named(DEFAULT_MODEL).expect("the default model is in the lock file")
}

fn model_path() -> Option<PathBuf> {
    let path = match std::env::var_os("TSUBAME_MODEL") {
        Some(path) => PathBuf::from(path),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/models")
            .join(spec().file_name()),
    };
    if path.is_file() {
        return Some(path);
    }
    assert!(
        std::env::var_os("TSUBAME_REQUIRE_MODEL").is_none(),
        "TSUBAME_REQUIRE_MODEL is set but there is no model at {}",
        path.display()
    );
    eprintln!("skipped: no model at {}", path.display());
    None
}

/// The model, loaded once for all tests.
fn model() -> Option<Arc<Model>> {
    static MODEL: OnceLock<Option<Arc<Model>>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let path = model_path()?;
            Some(Arc::new(
                Model::load(&path, &spec(), 0).expect("the pinned model loads"),
            ))
        })
        .clone()
}

fn scorer(reuse_cache: bool) -> Option<LlamaScorer> {
    let options = LlamaOptions {
        threads: 2,
        reuse_cache,
        ..LlamaOptions::default()
    };
    Some(LlamaScorer::with_model(model()?, spec().format, options).expect("a context is created"))
}

fn request(reading: &str, draft: &str) -> ScoreRequest {
    ScoreRequest {
        left_context: String::new(),
        reading: reading.to_string(),
        draft: draft.to_string(),
    }
}

fn temp_file(name: &str, contents: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("tsubame-infer-{}-{name}", std::process::id()));
    std::fs::write(&path, contents).unwrap();
    path
}

#[test]
fn the_runtime_is_the_pinned_one() {
    let lock = include_str!("../llama.cpp.lock");
    assert!(lock.contains(&llama::llama_commit()), "{lock}");
    assert!(!llama::system_info().is_empty());
}

#[test]
fn a_file_that_is_not_the_pinned_model_is_refused() {
    // Refused on its hash, before the runtime's parser sees a byte of it.
    let path = temp_file("garbage.gguf", b"GGUF, or so it says");
    let error = Model::load(&path, &spec(), 0).unwrap_err();
    std::fs::remove_file(&path).unwrap();
    match error {
        ModelError::HashMismatch {
            model,
            expected,
            actual,
        } => {
            assert_eq!(model, DEFAULT_MODEL);
            assert_eq!(expected.len(), 64);
            assert_ne!(expected, actual);
        }
        other => panic!("expected a hash mismatch, got {other:?}"),
    }
}

#[test]
fn a_missing_file_is_reported() {
    let path = std::env::temp_dir().join("tsubame-infer-no-such-model.gguf");
    assert!(matches!(
        Model::load(&path, &spec(), 0),
        Err(ModelError::Open(_))
    ));
}

#[test]
fn the_right_file_under_the_wrong_hash_is_refused() {
    let Some(path) = model_path() else { return };
    let wrong = ModelSpec::custom("other", spec().format, &"00".repeat(32)).unwrap();
    assert!(matches!(
        Model::load(&path, &wrong, 0),
        Err(ModelError::HashMismatch { .. })
    ));
    // A matching hash with the wrong size is refused as well.
    let mut resized = spec();
    resized.size = Some(1);
    assert!(matches!(
        Model::load(&path, &resized, 0),
        Err(ModelError::HashMismatch { .. })
    ));
}

#[test]
fn text_survives_the_tokenizer() {
    let Some(model) = model() else { return };
    for text in [
        "今日はいい天気ですね",
        "カタカナとひらがな、漢字。",
        "ABC\u{3000}abc-123\u{3000}１２３",
        "\u{ee02}文脈\u{ee00}ヨミ\u{ee01}",
    ] {
        let tokens = model.tokenize(text);
        assert!(!tokens.is_empty());
        let bytes: Vec<u8> = tokens
            .iter()
            .flat_map(|&token| model.token_bytes(token))
            .collect();
        assert_eq!(String::from_utf8_lossy(&bytes), text);
    }
    // The verification loop relies on a token never spanning characters.
    let text = "今日はいい天気ですね";
    assert_eq!(model.tokenize(text).len(), text.chars().count());
    // The vocabulary has no ASCII space; the scorer shows the model a
    // full-width one instead (see `PromptFormat::model_char`).
    assert!(model.tokenize(" ").is_empty());
    assert_eq!(model.tokenize(&spec().format.model_text("a b")).len(), 3);
}

#[test]
fn offsets_stay_right_after_a_space() {
    let Some(mut scorer) = scorer(true) else {
        return;
    };
    let score = scorer
        .score(&request(
            "あい きょうはいいてんきですね",
            "愛 今日はいい転機ですね",
        ))
        .unwrap();
    let at = "愛 今日はいい".len();
    let found = score.disagreements.iter().find(|d| d.at == at);
    assert_eq!(found.map(|d| d.proposal.as_str()), Some("天"), "{score:?}");
}

#[test]
fn the_model_reads_a_draft_and_objects_where_it_differs() {
    let Some(mut scorer) = scorer(true) else {
        return;
    };
    let reading = "きょうはいいてんきですね";
    let good = scorer
        .score(&request(reading, "今日はいい天気ですね"))
        .unwrap();
    assert!(good.disagreements.is_empty(), "{good:?}");
    assert_eq!(good.usage.passes, 1);

    let bad = scorer
        .score(&request(reading, "今日はいい転機ですね"))
        .unwrap();
    let first = bad.disagreements.first().expect("the model objects");
    assert_eq!(first.at, "今日はいい".len());
    assert_eq!(first.proposal, "天");
    assert!(first.margin > 0.0);
    assert!(bad.log_prob < good.log_prob);
}

#[test]
fn cached_state_is_reused_and_changes_nothing() {
    let (Some(mut reusing), Some(mut fresh)) = (scorer(true), scorer(false)) else {
        return;
    };
    let reading = "きょうはいいてんきですね";
    let first = request(reading, "今日はいい転機ですね");
    let a = reusing.score(&first).unwrap();
    assert_eq!(a.usage.reused, 0);
    let evaluated = a.usage.evaluated;
    assert!(evaluated > 20);

    // The same request again costs nothing.
    let again = reusing.score(&first).unwrap();
    assert_eq!(again.usage.evaluated, 0);
    assert_eq!(again.disagreements, a.disagreements);

    // A draft that differs late re-evaluates only from the difference, or
    // as many tokens as a batch has at least.
    let second = request(reading, "今日はいい天気ですね");
    let b = reusing.score(&second).unwrap();
    assert!(b.usage.reused > 0);
    let rule = BatchRule::HERE;
    let changed = "天気ですね".chars().count() + 1;
    assert!((b.usage.evaluated as usize) < changed.max(rule.min) + rule.step);

    // One more character of reading keeps the prompt up to that point.
    let longer = request("きょうはいいてんきですねえ", "今日はいい天気ですねえ");
    let c = reusing.score(&longer).unwrap();
    assert!(c.usage.reused >= "きょうはいいてんきですね".chars().count() as u32);
    assert!(c.usage.evaluated < evaluated);

    // Without reuse every call evaluates everything, and says the same, to
    // the bit.
    for (request, with_cache) in [(&first, &a), (&second, &b), (&longer, &c)] {
        let plain = fresh.score(request).unwrap();
        assert_eq!(plain.usage.reused, 0);
        assert!(plain.usage.evaluated >= evaluated);
        assert_eq!(plain.disagreements, with_cache.disagreements);
        assert_eq!(plain.log_prob, with_cache.log_prob);
    }
}

/// A conversion of 38 characters of kana, with three words the model reads
/// otherwise: with its prompt, long enough that passes over it are of every
/// size.
const LONG_READING: &str =
    "きょうはいいてんきですねあしたはあめがふるそうですがかさをもっていきますか";
const LONG_DRAFT: &str = "今日はいい転機ですね明日は飴が降るそうですが傘を持って行き升か";

/// The same request gets the same answer, to the bit, whatever the scorer
/// was asked before it: nothing, the same reading a few keys earlier, another
/// draft for it, or something else.
#[test]
fn an_answer_does_not_depend_on_what_was_asked_before() {
    let (Some(mut scorer), Some(mut fresh)) = (scorer(true), scorer(false)) else {
        return;
    };
    let first = |text: &str, chars: usize| text.chars().take(chars).collect::<String>();
    let kana = LONG_READING.chars().count();
    let mut cases: Vec<(String, String)> = (2..=kana)
        .step_by(3)
        .chain([kana])
        .map(|length| {
            let draft = length * LONG_DRAFT.chars().count() / kana;
            (first(LONG_READING, length), first(LONG_DRAFT, draft))
        })
        .collect();
    // 駱 and 駝 are three tokens each. The model wants the second one, so
    // its answer takes a few more passes over single tokens.
    cases.push(("らくだのこぶ".to_string(), "駱だのこぶ".to_string()));
    cases.push(("らくだのこぶ".to_string(), "駱駝のこぶ".to_string()));
    let mut most_passes = 0;
    for (reading, draft) in &cases {
        let this = request(reading, draft);
        let expected = fresh.score(&this).unwrap();
        most_passes = most_passes.max(expected.usage.passes);
        let length = reading.chars().count();
        let before = [
            vec![request(
                &first(reading, length - 1),
                &first(draft, length / 2),
            )],
            vec![
                request(reading, &first(draft, 3)),
                request(reading, reading),
            ],
            vec![request(reading, &first(draft, length / 2 + 1))],
            vec![request(&format!("{reading}か"), &format!("{draft}か"))],
            vec![request("かさ", "傘"), request("き", "木")],
            vec![request(LONG_READING, LONG_DRAFT)],
            vec![request("らくだのこぶ", "駱だのこぶ")],
        ];
        for requests in &before {
            for request in requests {
                scorer.score(request).unwrap();
            }
            let score = scorer.score(&this).unwrap();
            assert_eq!(
                (score.disagreements, score.log_prob),
                (expected.disagreements.clone(), expected.log_prob),
                "{reading} / {draft} after {requests:?}"
            );
        }
    }
    assert!(most_passes > 1, "no character took more than one token");
}

/// The bits of the logits after every token of `tokens`, computed in
/// batches that end at `ends`.
fn logits_in_batches(context: &mut Context, tokens: &[i32], ends: &[usize]) -> Vec<u32> {
    let mut all = Vec::new();
    let mut begin = 0;
    for &end in ends {
        let logits = context.eval(begin, &tokens[begin..end], 0).unwrap();
        all.extend(logits.iter().map(|value| value.to_bits()));
        begin = end;
    }
    all
}

/// Batches of `size` tokens, and what is left over in batches the rule
/// allows.
fn ends_of(size: usize, tokens: usize) -> Vec<usize> {
    let rule = BatchRule::HERE;
    let mut ends: Vec<usize> = (1..)
        .map(|n| n * size)
        .take_while(|end| end + rule.min <= tokens)
        .collect();
    let last = ends.last().copied().unwrap_or(0);
    ends.extend(rule.pass(last, tokens - 1, tokens).ends);
    ends
}

/// A context of its own and the tokens of the long request.
fn context_and_tokens() -> Option<(Context, Vec<i32>)> {
    let model = model()?;
    let format = spec().format;
    let mut tokens = model.tokenize(&format.prompt("", LONG_READING));
    tokens.extend(model.tokenize(&format.model_text(LONG_DRAFT)));
    // Room for a batch that is too large and one that is not.
    let rule = BatchRule::HERE;
    if rule != BatchRule::ANY {
        while tokens.len() < 64 + 2 * rule.min.max(rule.step) + 1 {
            tokens.extend_from_within(1..20);
        }
    }
    let context = Context::new(model, 512, 2, Arc::new(AtomicI32::new(0))).unwrap();
    Some((context, tokens))
}

/// [`BatchRule::HERE`] against the llama.cpp this is built with: every
/// batch size it allows gives the same logits, to the bit, and so does
/// asking for only the last of them. If this fails after a move to another
/// llama.cpp, that version picks its kernels at other batch sizes, and the
/// rule has to be fitted to them.
#[test]
fn batches_within_the_rule_agree_to_the_bit() {
    let Some((mut context, tokens)) = context_and_tokens() else {
        return;
    };
    let rule = BatchRule::HERE;
    if rule == BatchRule::ANY {
        return;
    }
    let n = tokens.len();
    let expected = logits_in_batches(&mut context, &tokens, &rule.pass(0, 0, n).ends);
    for size in (rule.min.next_multiple_of(rule.step)..=rule.max).step_by(rule.step) {
        let ends = ends_of(size, n);
        assert!(
            logits_in_batches(&mut context, &tokens, &ends) == expected,
            "batches of {size} tokens ({ends:?})"
        );
    }
    let begin = rule.pass(n, n - 1, n).start;
    let from = begin - 2 * rule.step.max(rule.min);
    let ends = rule.pass(0, 0, from).ends;
    logits_in_batches(&mut context, &tokens[..from], &ends);
    let few = context.eval(from, &tokens[from..], begin - from).unwrap();
    let vocab = expected.len() / n;
    assert!(
        few.iter()
            .map(|value| value.to_bits())
            .eq(expected[begin * vocab..].iter().copied()),
        "the last {} rows only",
        n - begin
    );
}

/// The other side of the rule's limits: batches just outside them do not
/// give the same logits as those within. If this fails, the pinned llama.cpp
/// computes such batches the same way too, and the rule can be wider or go:
/// it costs a little time on most passes.
#[test]
fn batches_outside_the_rule_do_not() {
    let Some((mut context, tokens)) = context_and_tokens() else {
        return;
    };
    let rule = BatchRule::HERE;
    // The kernels that need batches of 8 are for processors with AVX.
    if rule == BatchRule::X86_64 && !llama::system_info().contains("AVX2 = 1") {
        return;
    }
    let outside: &[usize] = match rule {
        BatchRule::X86_64 => &[1, 7, 64],
        BatchRule::AARCH64 => &[1, 5, 64],
        _ => &[],
    };
    let n = tokens.len();
    let expected = logits_in_batches(&mut context, &tokens, &rule.pass(0, 0, n).ends);
    for &size in outside {
        let ends = ends_of(size, n);
        let differ = logits_in_batches(&mut context, &tokens, &ends)
            .iter()
            .zip(&expected)
            .filter(|(a, b)| a != b)
            .count();
        eprintln!(
            "batches of {size}: {differ} of {} logits differ",
            expected.len()
        );
        assert!(differ > 0, "batches of {size} tokens ({ends:?})");
    }
}

#[test]
fn a_cancelled_pass_stops_and_the_scorer_stays_usable() {
    let Some(mut scorer) = scorer(true) else {
        return;
    };
    let request = request("きょうはいいてんきですね", "今日はいい天気ですね");
    scorer.canceller().cancel();
    assert_eq!(scorer.score(&request), Err(ScoreError::Cancelled));
    scorer.canceller().reset();
    let score = scorer.score(&request).unwrap();
    assert!(score.disagreements.is_empty());
    assert_eq!(score.usage.reused, 0);
}

#[test]
fn a_stopped_pass_keeps_what_was_cached_before_it() {
    let (Some(mut scorer), Some(mut fresh)) = (scorer(true), scorer(false)) else {
        return;
    };
    let first = request("きょうはいいてんき", "今日はいい天気");
    let second = request("きょうはいいてんきですね", "今日はいい天気ですね");
    scorer.score(&first).unwrap();
    // The next key's pass is stopped (here before its first step).
    scorer.canceller().cancel();
    assert_eq!(scorer.score(&second), Err(ScoreError::Cancelled));
    scorer.canceller().reset();
    // The pass after it starts where the two prompts part, not from the
    // beginning, and answers as a scorer with nothing cached does.
    let score = scorer.score(&second).unwrap();
    assert!(score.usage.reused > 0, "{:?}", score.usage);
    let expected = fresh.score(&second).unwrap();
    assert_eq!(score.disagreements, expected.disagreements);
    assert_eq!(score.log_prob, expected.log_prob);
}

/// The case a wrong cache would hide: a pass stopped in the middle of its
/// computation, with some of its positions written. llama.cpp removes the
/// stopped batch's positions; the pass after it must answer exactly as one
/// that was never stopped, also after two stops in a row.
///
/// The reference is the same scorer's pass from the same cached prefix with
/// no stop, which is also what a scorer with nothing cached answers. The
/// long pair is there so that stops land in the middle of a pass, and
/// between its batches, on a fast machine too.
#[test]
fn a_pass_stopped_part_way_leaves_nothing_of_itself_in_the_cache() {
    let (Some(mut scorer), Some(mut fresh)) = (scorer(true), scorer(false)) else {
        return;
    };
    let pairs = [
        (
            request("きょうはいいてんき", "今日はいい天気"),
            request("きょうはいいてんきですね", "今日はいい天気ですね"),
        ),
        (
            request("きょうは", "今日は"),
            request(
                "きょうはいいてんきですねあしたはあめがふるそうですがかさをもっていきますか",
                "今日はいい天気ですね明日は雨が降るそうですが傘を持って行きますか",
            ),
        ),
    ];
    let canceller = scorer.canceller();
    let mut part_way = 0;
    for (first, second) in &pairs {
        // The pass over `second` after `first`, when nothing stops it: its
        // answer, the same every time, and how long it takes.
        let mut whole = Duration::MAX;
        let mut unstopped = None;
        for _ in 0..3 {
            scorer.clear_cache();
            scorer.score(first).unwrap();
            let began = Instant::now();
            let score = scorer.score(second).unwrap();
            whole = whole.min(began.elapsed());
            assert_eq!(unstopped.get_or_insert_with(|| score.clone()), &score);
        }
        let expected = unstopped.unwrap();
        let nothing_cached = fresh.score(second).unwrap();
        assert_eq!(nothing_cached.disagreements, expected.disagreements);
        assert_eq!(nothing_cached.log_prob, expected.log_prob);
        let same = |score: &tsubame_neural::scorer::Score, what: &str| {
            assert_eq!(score.disagreements, expected.disagreements, "{what}");
            assert_eq!(score.log_prob, expected.log_prob, "{what}");
        };
        for round in 0..3u32 {
            for tenths in 1..=9u32 {
                scorer.score(first).unwrap();
                // One stop, or two in a row, then a pass to the end.
                for stop in 0..1 + (round + tenths) % 2 {
                    let delay = whole * tenths / 10;
                    let began = Instant::now();
                    let stopper = {
                        let canceller = canceller.clone();
                        std::thread::spawn(move || {
                            // Spinning: a sleep may wake up far later than
                            // asked.
                            while began.elapsed() < delay {
                                std::hint::spin_loop();
                            }
                            canceller.cancel();
                        })
                    };
                    let result = scorer.score(second);
                    let took = began.elapsed();
                    stopper.join().unwrap();
                    canceller.reset();
                    match result {
                        // Still running when stopped, a fifth of a pass or
                        // more after it began: stopped part-way, not before
                        // its first step.
                        Err(ScoreError::Cancelled) => {
                            if tenths >= 2 && took >= delay {
                                part_way += 1;
                            }
                        }
                        Ok(score) => same(&score, &format!("ended before the stop at {tenths}/10")),
                        Err(error) => panic!("stop {stop} at {tenths}/10: {error:?}"),
                    }
                }
                let score = scorer.score(second).unwrap();
                assert!(score.usage.reused > 0, "{:?}", score.usage);
                same(&score, &format!("after a stop at {tenths}/10 of a pass"));
            }
        }
        eprintln!("a pass over {:?} takes {whole:?}", second.reading);
    }
    assert!(part_way > 0, "no pass was stopped part-way");
    eprintln!("{part_way} passes stopped part-way");
}

#[test]
fn the_thread_count_does_not_change_the_answer() {
    let Some(model) = model() else { return };
    let with = |threads: usize| {
        let options = LlamaOptions {
            threads,
            reuse_cache: false,
            ..LlamaOptions::default()
        };
        LlamaScorer::with_model(Arc::clone(&model), spec().format, options)
            .expect("a context is created")
    };
    let (mut one, mut two, mut four) = (with(1), with(2), with(4));
    for (reading, draft) in [
        ("きょうはいいてんきですね", "今日は良い天気ですね"),
        (
            "きしゃのきしゃがきしゃできしゃした",
            "記者の汽車が帰社で帰社した",
        ),
        ("にほんごをべんきょうする", "日本語を勉強する"),
    ] {
        let request = request(reading, draft);
        let expected = one.score(&request).unwrap();
        assert_eq!(two.score(&request).unwrap(), expected, "{reading}");
        assert_eq!(four.score(&request).unwrap(), expected, "{reading}");
    }
}

#[test]
fn calibration_times_every_thread_count_and_changes_no_answer() {
    let Some(model) = model() else { return };
    let options = LlamaOptions {
        threads: 2,
        adapt_threads: true,
        ..LlamaOptions::default()
    };
    let Some(mut plain) = scorer(true) else {
        return;
    };
    let mut adapting = LlamaScorer::with_model(Arc::clone(&model), spec().format, options)
        .expect("a context is created");
    let request = request("きょうはいいてんきですね", "今日は良い天気ですね");
    let took = adapting.calibrate(&request).unwrap();
    assert!(took > std::time::Duration::ZERO);
    assert!([1, 2].contains(&adapting.threads()));
    let (score, expected) = (
        adapting.score(&request).unwrap(),
        plain.score(&request).unwrap(),
    );
    assert_eq!(score.disagreements, expected.disagreements);
    assert_eq!(score.log_prob, expected.log_prob);
}

#[test]
fn the_model_completes_a_conversion() {
    let Some(mut scorer) = scorer(true) else {
        return;
    };
    let completion = scorer
        .complete(&CompleteRequest {
            left_context: String::new(),
            reading: "きょうはいいてんきですね".to_string(),
            prefix: "今日は".to_string(),
            max_chars: 32,
        })
        .unwrap();
    assert_eq!(completion.text, "いい天気ですね");
    assert!(completion.finished);

    let cut = scorer
        .complete(&CompleteRequest {
            left_context: String::new(),
            reading: "きょうはいいてんきですね".to_string(),
            prefix: String::new(),
            max_chars: 3,
        })
        .unwrap();
    assert_eq!(cut.text, "今日は");
    assert!(!cut.finished);
}

#[test]
fn a_request_too_long_for_the_context_is_an_error() {
    let Some(model) = model() else { return };
    let options = LlamaOptions {
        threads: 2,
        context_tokens: 16,
        ..LlamaOptions::default()
    };
    let mut scorer = LlamaScorer::with_model(model, spec().format, options).unwrap();
    let request = request("きょうはいいてんきですね", "今日はいい天気ですね");
    assert_eq!(scorer.score(&request), Err(ScoreError::TooLong));
    // ... and a short one still works afterwards.
    assert!(scorer.score(&self::request("てんき", "天気")).is_ok());
}

#[test]
fn the_loop_runs_on_the_real_model() {
    let Some(scorer) = scorer(true) else { return };
    let mut verifier = Verifier::new(dictionary(), scorer, VerifyOptions::default());
    let result = verifier.verify(&VerifyRequest {
        revision: 3,
        left_context: String::new(),
        reading: "きょうはいいてんき".to_string(),
        ..VerifyRequest::default()
    });
    assert_eq!(result.revision, 3);
    assert_eq!(result.text(), "今日はいい天気");
    assert_eq!(result.status, Status::Agreed);
    assert!(result.usage.evaluated > 0);
}
