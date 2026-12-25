//! Accuracy with the neural lane on: the same report as the dictionary
//! lane's (so that `--dump` and `--baseline` compare the two item by item),
//! and what verification changed, what it cost, and what is left to fix.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

use super::accuracy::{ErrorKind, Options, Outcome, Report, classify, min_cer};
use super::latency::{Samples, format_ns};
use super::stats::sign_test;
use super::{Item, machine, unsure};
use tsubame_core::{Dictionary, Request, Session};
use tsubame_neural::{CompleteRequest, ScoreRequest, Scorer, Status, Verifier, VerifyRequest};

/// Why an item is still wrong after verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// No accepted output is a path through the lattice: the dictionary
    /// cannot write it, whatever the model wants.
    Coverage,
    /// An accepted output is in the lattice, but reading it the model itself
    /// would write something else.
    Model,
    /// An accepted output is in the lattice and the model agrees with it,
    /// yet the loop ended somewhere else.
    Search,
}

impl Cause {
    fn describe(self) -> &'static str {
        match self {
            Cause::Coverage => "not in the lattice",
            Cause::Model => "model prefers other",
            Cause::Search => "loop did not reach",
        }
    }
}

/// The accuracy benchmark run through the verification loop.
#[derive(Debug, Clone)]
pub struct Run {
    /// The verified results, as an ordinary accuracy report. Beyond the
    /// first candidate, the ranking is the dictionary's.
    pub verified: Report,
    /// The dictionary lane's drafts for the same requests.
    pub draft: Report,
    /// Per item: why it is still wrong.
    causes: Vec<Option<Cause>>,
    statuses: Vec<Status>,
    /// Per item: forward passes the verification used.
    item_passes: Vec<u32>,
    with_admitted_words: usize,
    /// Items in which an objection against a name of the dictionary was
    /// passed over ([`tsubame_neural::Verified::names_kept`]).
    with_names_kept: usize,
    passes: u64,
    tokens_evaluated: u64,
    tokens_reused: u64,
    times: Samples,
    /// Where the model hesitated, per item, if the verifier was asked to
    /// say ([`tsubame_neural::VerifyOptions::doubts`]).
    unsure: Option<Vec<unsure::Sentence>>,
}

/// True if some path through the lattice of the session's reading spells
/// exactly `text`.
///
/// Asks for the best paths that start with `text`; one that spells more than
/// `text` can rank above the exact one, so several are examined.
pub fn lattice_has(session: &mut Session, text: &str) -> bool {
    session
        .candidates_with_prefix(text, 10)
        .iter()
        .any(|c| c.text == text)
}

/// Runs every item through a fresh verification of the whole reading.
pub fn evaluate<S: Scorer>(
    dict: &Arc<Dictionary>,
    verifier: &mut Verifier<S>,
    items: &[Item],
    options: Options,
) -> Run {
    let mut session = Session::new(Arc::clone(dict));
    let n_best = options.n_best.max(1);
    let mut run = Run {
        verified: Report {
            n_best,
            outcomes: Vec::with_capacity(items.len()),
        },
        draft: Report {
            n_best,
            outcomes: Vec::with_capacity(items.len()),
        },
        causes: Vec::with_capacity(items.len()),
        statuses: Vec::with_capacity(items.len()),
        item_passes: Vec::with_capacity(items.len()),
        with_admitted_words: 0,
        with_names_kept: 0,
        passes: 0,
        tokens_evaluated: 0,
        tokens_reused: 0,
        times: Samples::default(),
        unsure: (!verifier.options().doubts.is_off()).then(Vec::new),
    };
    for (number, item) in items.iter().enumerate() {
        let context = if options.use_context {
            item.context.as_str()
        } else {
            ""
        };
        verifier.reset();
        let request = VerifyRequest {
            revision: number as u64,
            left_context: context.to_string(),
            reading: item.reading.clone(),
            doubts: true,
            ..VerifyRequest::default()
        };
        let started = Instant::now();
        let verified = verifier.verify(&request);
        run.times.add(started.elapsed());
        run.with_admitted_words += usize::from(!verified.admitted.is_empty());
        run.with_names_kept += usize::from(verified.names_kept > 0);
        run.passes += u64::from(verified.passes);
        run.tokens_evaluated += u64::from(verified.usage.evaluated);
        run.tokens_reused += u64::from(verified.usage.reused);

        // The dictionary lane's candidates for the same request.
        session.clear();
        let candidates = session.convert(
            &Request::new(&item.reading)
                .left_context(context)
                .n_best(n_best),
        );
        let accepted = |text: &String| item.expected.contains(text);
        let draft_rank = candidates
            .iter()
            .position(|c| accepted(&c.text))
            .map(|at| at + 1);
        let output = verified.text().to_string();
        // The verified result first, then the dictionary's other candidates.
        let mut ranked = vec![&output];
        ranked.extend(candidates.iter().map(|c| &c.text).filter(|t| **t != output));
        ranked.truncate(n_best);
        let rank = ranked.iter().position(|t| accepted(t)).map(|at| at + 1);
        let ranked: Vec<String> = ranked.into_iter().cloned().collect();

        let mut kind_of = |best: Option<&tsubame_core::Candidate>, rank: Option<usize>| match best {
            Some(best) if options.classify && rank != Some(1) => {
                let (kind, detail) = classify(&mut session, item, best);
                (Some(kind), detail)
            }
            None if options.classify => (Some(ErrorKind::Other), "no candidate".to_string()),
            _ => (None, String::new()),
        };
        let (draft_kind, draft_detail) = kind_of(candidates.first(), draft_rank);
        let (kind, detail) = if output == verified.draft {
            (draft_kind, draft_detail.clone())
        } else {
            kind_of(verified.candidate.as_ref(), rank)
        };

        let cause = if rank == Some(1) {
            None
        } else {
            let reachable: Vec<&String> = item
                .expected
                .iter()
                .filter(|e| lattice_has(&mut session, e))
                .collect();
            Some(if reachable.is_empty() {
                Cause::Coverage
            } else if reachable.iter().any(|expected| {
                verifier
                    .scorer_mut()
                    .score(&ScoreRequest {
                        left_context: context.to_string(),
                        reading: item.reading.clone(),
                        draft: (*expected).clone(),
                    })
                    .is_ok_and(|score| score.disagreements.is_empty())
            }) {
                Cause::Search
            } else {
                Cause::Model
            })
        };

        run.draft.outcomes.push(Outcome {
            rank: draft_rank,
            cer: min_cer(&item.expected, &verified.draft),
            output: verified.draft.clone(),
            ranked: candidates.iter().map(|c| c.text.clone()).collect(),
            kind: draft_kind,
            detail: draft_detail,
            spelling: None,
        });
        run.verified.outcomes.push(Outcome {
            rank,
            cer: min_cer(&item.expected, &output),
            output,
            ranked,
            kind,
            detail,
            spelling: None,
        });
        if let Some(unsure) = &mut run.unsure {
            unsure.push(unsure::record(&mut session, item, &verified));
        }
        run.causes.push(cause);
        run.statuses.push(verified.status);
        run.item_passes.push(verified.passes);
    }
    run
}

/// What the model thinks of one text: its log-probability and where it
/// would have written something else.
struct Opinion {
    log_prob: f32,
    /// Objections at least as strong as the loop's margin.
    strong: usize,
    /// The first objection, whatever its margin: `at|wrote|proposal|margin`,
    /// with `at` in characters and `wrote` the text's own next characters.
    first: String,
    /// The strongest objection's margin; 0 if there is none.
    max_margin: f32,
}

impl Opinion {
    fn of<S: Scorer>(
        scorer: &mut S,
        context: &str,
        reading: &str,
        text: &str,
        margin: f32,
    ) -> Option<Opinion> {
        let score = scorer
            .score(&ScoreRequest {
                left_context: context.to_string(),
                reading: reading.to_string(),
                draft: text.to_string(),
            })
            .ok()?;
        let first = score.disagreements.first().map_or(String::new(), |d| {
            let at = text[..d.at].chars().count();
            let wrote: String = text[d.at..]
                .chars()
                .take(d.proposal.chars().count().max(1))
                .collect();
            format!("{at}|{wrote}|{}|{:.2}", d.proposal, d.margin)
        });
        Some(Opinion {
            log_prob: score.log_prob,
            strong: score
                .disagreements
                .iter()
                .filter(|d| d.margin >= margin)
                .count(),
            first,
            max_margin: score
                .disagreements
                .iter()
                .map(|d| d.margin)
                .fold(0.0, f32::max),
        })
    }
}

/// The header of [`explain`]'s file; the columns are described in
/// docs/evaluation.md.
pub const EXPLAIN_HEADER: &str = "#index\tcluster\tcategory\tcorrect\tdraft_correct\tkind\tdraft_kind\t\
cause\tstatus\tpasses\tlp_output\tlp_draft\tlp_reference\treference_is_path\t\
reference_objections\treference_first\treference_max\toutput_first\toutput_max\t\
rerank_rank\trerank_right\trerank_pick\tcontext\treading\toutput\tdraft\texpected\n";

/// One line per item of a finished [`Run`], for reading the failures by
/// cause (`bench accuracy --neural --explain FILE`): what the model thinks of
/// the result, of the dictionary's draft and of the reference, its first
/// objection to the result and to the reference, and what choosing among the
/// dictionary's candidates by the model's probability of the whole text would
/// have given. Asks the model a dozen more questions per item, so it is for
/// analysis runs, not for every measurement.
pub fn explain<S: Scorer>(
    dict: &Arc<Dictionary>,
    verifier: &mut Verifier<S>,
    items: &[Item],
    run: &Run,
    options: Options,
) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let kind = |k: Option<ErrorKind>| k.map_or("", ErrorKind::name);
    let lp = |o: &Option<Opinion>| {
        o.as_ref()
            .map_or("nan".to_string(), |o| format!("{:.3}", o.log_prob))
    };
    let margin = verifier.options().min_margin;
    let mut session = Session::new(Arc::clone(dict));
    let mut out = String::from(EXPLAIN_HEADER);
    for (n, item) in items.iter().enumerate() {
        let context = if options.use_context {
            item.context.as_str()
        } else {
            ""
        };
        let (verified, draft) = (&run.verified.outcomes[n], &run.draft.outcomes[n]);
        let scorer = verifier.scorer_mut();
        let output = Opinion::of(scorer, context, &item.reading, &verified.output, margin);
        let drafted = Opinion::of(scorer, context, &item.reading, &draft.output, margin);
        // The reference the model likes best.
        session.clear();
        session.set_reading(&item.reading);
        let mut reference: Option<(Opinion, bool)> = None;
        for expected in &item.expected {
            if let Some(opinion) = Opinion::of(scorer, context, &item.reading, expected, margin)
                && reference
                    .as_ref()
                    .is_none_or(|(best, _)| opinion.log_prob > best.log_prob)
            {
                let path = lattice_has(&mut session, expected);
                reference = Some((opinion, path));
            }
        }
        // The result and the dictionary's candidates, ordered by the model's
        // probability of the whole text.
        let mut pool: Vec<(f32, &String)> = Vec::new();
        for text in std::iter::once(&verified.output).chain(&draft.ranked) {
            if pool.iter().any(|(_, t)| *t == text) {
                continue;
            }
            let log_prob = if *text == verified.output {
                output.as_ref().map(|o| o.log_prob)
            } else {
                Opinion::of(scorer, context, &item.reading, text, margin).map(|o| o.log_prob)
            };
            pool.push((log_prob.unwrap_or(f32::NEG_INFINITY), text));
        }
        pool.sort_by(|a, b| b.0.total_cmp(&a.0));
        let rerank_rank = pool
            .iter()
            .position(|(_, t)| item.expected.contains(t))
            .map_or(0, |at| at + 1);
        let pick = pool.first().map_or("", |(_, t)| t.as_str());
        let tail: String = {
            let chars: Vec<char> = context.chars().collect();
            chars[chars.len().saturating_sub(40)..].iter().collect()
        };
        let (reference, reference_path) = match reference {
            Some((opinion, path)) => (Some(opinion), path),
            None => (None, false),
        };
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            clean(&item.index),
            clean(&item.cluster),
            clean(&item.category),
            u8::from(verified.correct()),
            u8::from(draft.correct()),
            kind(verified.kind),
            kind(draft.kind),
            run.causes[n].map_or("", |c| match c {
                Cause::Coverage => "coverage",
                Cause::Model => "model",
                Cause::Search => "search",
            }),
            run.statuses[n],
            run.item_passes[n],
            lp(&output),
            lp(&drafted),
            lp(&reference),
            u8::from(reference_path),
            reference.as_ref().map_or(0, |o| o.strong),
            clean(reference.as_ref().map_or("", |o| o.first.as_str())),
            reference
                .as_ref()
                .map_or("0.00".to_string(), |o| format!("{:.2}", o.max_margin)),
            clean(output.as_ref().map_or("", |o| o.first.as_str())),
            output
                .as_ref()
                .map_or("0.00".to_string(), |o| format!("{:.2}", o.max_margin)),
            rerank_rank,
            u8::from(item.expected.iter().any(|e| e == pick)),
            clean(if pick == verified.output { "" } else { pick }),
            clean(&tail),
            clean(&item.reading),
            clean(&verified.output),
            clean(&draft.output),
            clean(&item.expected.join(" | ")),
        );
    }
    out
}

/// How a failure relates to the reference, in three groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    /// The dictionary cannot write the reference.
    Dictionary,
    /// Another word, or other word boundaries.
    Word,
    /// The same words written differently.
    Spelling,
}

impl Group {
    const ALL: [Group; 3] = [Group::Word, Group::Spelling, Group::Dictionary];

    fn of(kind: ErrorKind) -> Group {
        match kind {
            ErrorKind::Unreachable | ErrorKind::MissingWord => Group::Dictionary,
            ErrorKind::Segmentation | ErrorKind::Homophone => Group::Word,
            ErrorKind::KanjiExpected
            | ErrorKind::KanaExpected
            | ErrorKind::Numeral
            | ErrorKind::KanaScript
            | ErrorKind::Okurigana
            | ErrorKind::Other => Group::Spelling,
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Group::Dictionary => "word not in the dictionary",
            Group::Word => "another word or segmentation",
            Group::Spelling => "same words, other spelling",
        }
    }
}

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}

impl Run {
    fn causes(&self, cause: Cause) -> usize {
        self.causes.iter().filter(|c| **c == Some(cause)).count()
    }

    /// What verification changed and cost; printed after the verified
    /// results' own accuracy report.
    pub fn render(&mut self, timed: bool) -> String {
        let mut out = String::new();
        let n = self.verified.items();
        let _ = writeln!(out, "\nwhat verification changed");
        let _ = writeln!(
            out,
            "  top-1               {:.1}% -> {:.1}%  ({} -> {} of {n})",
            self.draft.top1_percent(),
            self.verified.top1_percent(),
            self.draft.top1(),
            self.verified.top1()
        );
        if let (Some(before), Some(after)) = (self.draft.spelling(), self.verified.spelling()) {
            let _ = writeln!(
                out,
                "  up to spelling      {:.1}% -> {:.1}%  ({before} -> {after} of {n})",
                percent(before, n),
                percent(after, n)
            );
        }
        let _ = writeln!(
            out,
            "  mean CER            {:.2}% -> {:.2}%",
            self.draft.mean_cer_percent(),
            self.verified.mean_cer_percent()
        );
        let (mut fixed, mut broken, mut moved) = (0usize, 0usize, 0usize);
        for (before, after) in self.draft.outcomes.iter().zip(&self.verified.outcomes) {
            match (before.correct(), after.correct()) {
                (false, true) => fixed += 1,
                (true, false) => broken += 1,
                (false, false) if before.output != after.output => moved += 1,
                _ => {}
            }
        }
        let _ = writeln!(
            out,
            "  item by item        {fixed} fixed, {broken} broken ({:+.2} points; exact sign test \
             p = {:.4}); {moved} wrong before and after, differently",
            percent(fixed, n) - percent(broken, n),
            sign_test(fixed, broken)
        );

        // Where the failures are, before and after: does the model move the
        // output towards the reference's words, and towards its spelling?
        let kinds = |report: &Report| -> Vec<ErrorKind> {
            report.outcomes.iter().filter_map(|o| o.kind).collect()
        };
        let (before, after) = (kinds(&self.draft), kinds(&self.verified));
        if !before.is_empty() || !after.is_empty() {
            let _ = writeln!(
                out,
                "  failures by kind    {:>28} {:>9}",
                "dictionary", "verified"
            );
            for group in Group::ALL {
                let count =
                    |kinds: &[ErrorKind]| kinds.iter().filter(|k| Group::of(**k) == group).count();
                let _ = writeln!(
                    out,
                    "    {:<38}{:>6} {:>9}",
                    group.describe(),
                    count(&before),
                    count(&after)
                );
                for kind in ErrorKind::ALL {
                    let count = |kinds: &[ErrorKind]| kinds.iter().filter(|k| **k == kind).count();
                    if Group::of(kind) == group && count(&before) + count(&after) > 0 {
                        let _ = writeln!(
                            out,
                            "      {:<36}{:>6} {:>9}",
                            kind.describe(),
                            count(&before),
                            count(&after)
                        );
                    }
                }
            }

            // The kinds above are "the first that applies", so an item whose
            // wrong word was fixed can reappear under spelling. Item by item:
            let mut fixed_by = [0usize; 3];
            let mut broken_by = [0usize; 3];
            for (before, after) in self.draft.outcomes.iter().zip(&self.verified.outcomes) {
                let slot = |kind: Option<ErrorKind>| {
                    kind.and_then(|k| Group::ALL.iter().position(|g| *g == Group::of(k)))
                };
                match (before.correct(), after.correct()) {
                    (false, true) => {
                        if let Some(n) = slot(before.kind) {
                            fixed_by[n] += 1;
                        }
                    }
                    (true, false) => {
                        if let Some(n) = slot(after.kind) {
                            broken_by[n] += 1;
                        }
                    }
                    _ => {}
                }
            }
            let _ = writeln!(
                out,
                "  fixed, by what was wrong: {} word, {} spelling, {} dictionary; \
                 broken, by what is wrong now: {} word, {} spelling, {} dictionary",
                fixed_by[0], fixed_by[1], fixed_by[2], broken_by[0], broken_by[1], broken_by[2]
            );
        }

        let status =
            |wanted: fn(&Status) -> bool| self.statuses.iter().filter(|s| wanted(s)).count();
        let _ = writeln!(
            out,
            "how the loop ended    {} model agrees, {} model wanted what the lattice lacks \
             (or a name was kept), {} out of passes, {} not verified",
            status(|s| *s == Status::Agreed),
            status(|s| *s == Status::Unresolved),
            status(|s| *s == Status::LimitReached),
            status(|s| matches!(s, Status::Skipped | Status::Cancelled | Status::Failed(_))),
        );
        if self.with_admitted_words > 0 {
            let _ = writeln!(
                out,
                "admitted words        in {} results",
                self.with_admitted_words
            );
        }
        if self.with_names_kept > 0 {
            let _ = writeln!(
                out,
                "names kept            in {} results (the model objected to a name of the dictionary by less than such a name's margin)",
                self.with_names_kept
            );
        }
        let wrong = n - self.verified.top1();
        let _ = writeln!(out, "still wrong           {wrong}");
        let _ = writeln!(
            out,
            "  not in the lattice  {}  (no accepted output is a path)",
            self.causes(Cause::Coverage)
        );
        let _ = writeln!(
            out,
            "  model prefers other {}  (an accepted output is a path; the model would not write it)",
            self.causes(Cause::Model)
        );
        let _ = writeln!(
            out,
            "  loop did not reach  {}  (an accepted output is a path and the model agrees with it; the loop kept a draft the model objects to by less than the margin, or ran out of passes)",
            self.causes(Cause::Search)
        );
        if n > 0 {
            let _ = writeln!(
                out,
                "forward passes        {:.2} per item; tokens evaluated {:.1}, reused {:.1} per item",
                self.passes as f64 / n as f64,
                self.tokens_evaluated as f64 / n as f64,
                self.tokens_reused as f64 / n as f64
            );
        }
        if let Some(sentences) = &self.unsure {
            out.push_str(&unsure::render(sentences));
        }
        if timed {
            let (p50, p95, max) = self.times.summary();
            let _ = writeln!(
                out,
                "time to the verified result, whole sentence at once\n  machine             {}\n  \
                 p50 {}   p95 {}   max {}",
                machine::describe(),
                format_ns(p50),
                format_ns(p95),
                format_ns(max)
            );
        }
        out
    }

    /// The failures, one block each, for reading.
    pub fn render_failures(&self, items: &[Item]) -> String {
        let mut out = String::new();
        for (n, item) in items.iter().enumerate() {
            let (outcome, draft) = (&self.verified.outcomes[n], &self.draft.outcomes[n]);
            let Some(cause) = self.causes[n] else {
                continue;
            };
            let _ = writeln!(
                out,
                "[{}] {}  ({}; {:?})",
                item.index,
                item.reading,
                cause.describe(),
                self.statuses[n]
            );
            let _ = writeln!(out, "  draft    {}", draft.output);
            let _ = writeln!(out, "  got      {}", outcome.output);
            let _ = writeln!(out, "  expected {}", item.expected[0]);
            if let Some(kind) = outcome.kind {
                let _ = writeln!(out, "  kind     {}: {}", kind.name(), outcome.detail);
            }
        }
        out
    }
}

/// The model writing each conversion by itself, with no dictionary: greedy
/// decoding from an empty start. Shows what the lattice adds and prevents.
/// Prints its summary and returns the outcomes (unclassified).
pub fn evaluate_model_alone<S: Scorer>(
    dict: &Arc<Dictionary>,
    scorer: &mut S,
    items: &[Item],
    options: Options,
) -> Report {
    let mut session = Session::new(Arc::clone(dict));
    let mut off_lattice = 0;
    let mut off_lattice_correct = 0;
    let mut times = Samples::default();
    let mut report = Report {
        n_best: 1,
        outcomes: Vec::with_capacity(items.len()),
    };
    for item in items {
        let context = if options.use_context {
            item.context.as_str()
        } else {
            ""
        };
        let started = Instant::now();
        let output = scorer
            .complete(&CompleteRequest {
                left_context: context.to_string(),
                reading: item.reading.clone(),
                prefix: String::new(),
                max_chars: item.reading.chars().count() + 8,
            })
            .map(|c| c.text)
            .unwrap_or_default();
        times.add(started.elapsed());
        let ok = item.expected.contains(&output);
        session.clear();
        session.set_reading(&item.reading);
        if !lattice_has(&mut session, &output) {
            off_lattice += 1;
            off_lattice_correct += usize::from(ok);
        }
        report.outcomes.push(Outcome {
            rank: ok.then_some(1),
            cer: min_cer(&item.expected, &output),
            ranked: vec![output.clone()],
            output,
            kind: None,
            detail: String::new(),
            spelling: None,
        });
    }
    report.judge_spelling(&mut session, items);
    print!("{}", report.render(items, false));
    println!(
        "not a lattice path    {off_lattice} outputs ({off_lattice_correct} of them accepted): \
         text the dictionary cannot derive from the reading"
    );
    let (p50, p95, max) = times.summary();
    println!(
        "time per sentence     p50 {}   p95 {}   max {}",
        format_ns(p50),
        format_ns(p95),
        format_ns(max)
    );
    report
}
