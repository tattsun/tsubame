//! What learning from commits recovers, measured by simulating users.
//!
//! The evaluation data names the author of every sentence and keeps each
//! author's sentences in the order they were written. That is enough to play
//! a user: for each author, take their sentences in order; convert the
//! sentence's reading, score the result, and then *commit the author's own
//! text* for it, as a user who corrects the converter would. What the
//! converter learned from the earlier sentences is all it has for the later
//! ones.
//!
//! Every sentence is scored before it is committed, so no sentence is ever
//! tested on itself, and the run without learning scores exactly the same
//! items: the two are compared item by item.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

use tsubame_core::{Dictionary, LearningParams, Session, UserData};

use super::Item;
use super::stats::sign_test;

/// How one simulated user's session behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arm {
    /// Commits teach, and what they taught is applied.
    pub learn: bool,
    /// The class of the last committed word is the left context of the next
    /// conversion, where the item's context says it follows that commit.
    pub class: bool,
}

/// What happened to one item in one arm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub correct: bool,
    pub output: String,
}

/// One arm's run over all items.
#[derive(Debug, Clone)]
pub struct Run {
    pub outcomes: Vec<Outcome>,
    /// Commits whose text the dictionaries could spell.
    pub recognized: usize,
    /// Commits that changed what is remembered.
    pub taught: usize,
    /// (reading, spelling) pairs remembered at the end, summed over users.
    pub lessons: usize,
    /// Time spent in `commit`, in seconds.
    pub commit_seconds: f64,
}

impl Run {
    pub fn correct(&self) -> usize {
        self.outcomes.iter().filter(|o| o.correct).count()
    }
}

/// The items of each simulated user, in order: one user per author, or one
/// user for everything.
pub fn users(items: &[Item], as_one_user: bool) -> Vec<Vec<usize>> {
    if as_one_user {
        return vec![(0..items.len()).collect()];
    }
    let mut order: Vec<&str> = Vec::new();
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        let group = groups.entry(item.cluster.as_str()).or_default();
        if group.is_empty() {
            order.push(item.cluster.as_str());
        }
        group.push(index);
    }
    order
        .into_iter()
        .map(|cluster| groups.remove(cluster).unwrap_or_default())
        .collect()
}

/// For each item, how many sentences its user had committed before it.
pub fn prior_commits(items: &[Item], users: &[Vec<usize>]) -> Vec<usize> {
    let mut prior = vec![0; items.len()];
    for user in users {
        for (position, &index) in user.iter().enumerate() {
            prior[index] = position;
        }
    }
    prior
}

/// Plays every user through their sentences.
pub fn simulate(
    dict: &Arc<Dictionary>,
    items: &[Item],
    users: &[Vec<usize>],
    arm: Arm,
    params: LearningParams,
) -> Run {
    let mut run = Run {
        outcomes: vec![
            Outcome {
                correct: false,
                output: String::new()
            };
            items.len()
        ],
        recognized: 0,
        taught: 0,
        lessons: 0,
        commit_seconds: 0.0,
    };
    for user in users {
        // Each user starts with nothing learned.
        let data = arm
            .learn
            .then(|| UserData::with_params(Arc::clone(dict), params));
        let mut session = match &data {
            Some(data) => Session::with_user_data(Arc::clone(data)),
            None => Session::new(Arc::clone(dict)),
        };
        for &index in user {
            let item = &items[index];
            // The class is kept only if the item's context ends with what
            // was just committed.
            session.set_left_context(if arm.class { &item.context } else { "" });
            session.set_reading(&item.reading);
            let output = session.best().map(|c| c.text).unwrap_or_default();
            let correct = item.expected.contains(&output);
            // A user accepts a right conversion as it is, and otherwise
            // corrects it to what they meant. Where the data lists the text
            // in two widths, the last is the one in the width of the
            // reading, which is the one a conversion can produce.
            let committed = if correct {
                output.clone()
            } else {
                item.expected[item.expected.len() - 1].clone()
            };
            run.outcomes[index] = Outcome { correct, output };
            if arm.learn || arm.class {
                let start = Instant::now();
                let report = session.commit(&committed);
                run.commit_seconds += start.elapsed().as_secs_f64();
                run.recognized += usize::from(report.recognized);
                run.taught += usize::from(report.learned > 0);
            }
        }
        run.lessons += data.as_ref().map_or(0, |data| data.lesson_count());
    }
    run
}

/// `(fixed, broken)`: items `run` gets right and `baseline` wrong, and the
/// reverse, among the items `keep` selects.
pub fn paired(baseline: &Run, run: &Run, keep: impl Fn(usize) -> bool) -> (usize, usize) {
    let mut fixed = 0;
    let mut broken = 0;
    for (index, (before, after)) in baseline.outcomes.iter().zip(&run.outcomes).enumerate() {
        if !keep(index) {
            continue;
        }
        match (before.correct, after.correct) {
            (false, true) => fixed += 1,
            (true, false) => broken += 1,
            _ => {}
        }
    }
    (fixed, broken)
}

/// Sentences committed before an item, in ranges: how fast learning helps.
const BUCKETS: [(usize, usize, &str); 4] = [
    (0, 9, "0-9"),
    (10, 49, "10-49"),
    (50, 199, "50-199"),
    (200, usize::MAX, "200+"),
];

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}

/// The whole comparison.
pub struct Report {
    pub baseline: Run,
    /// (name, arm, run), in the order shown.
    pub arms: Vec<(&'static str, Arm, Run)>,
    pub prior: Vec<usize>,
    pub users: Vec<Vec<usize>>,
}

/// Runs the baseline and the three arms.
pub fn run(
    dict: &Arc<Dictionary>,
    items: &[Item],
    params: LearningParams,
    as_one_user: bool,
) -> Report {
    let users = users(items, as_one_user);
    let off = Arm {
        learn: false,
        class: false,
    };
    let baseline = simulate(dict, items, &users, off, params);
    let arms = [
        (
            "class of the committed word",
            Arm {
                learn: false,
                class: true,
            },
        ),
        (
            "learning",
            Arm {
                learn: true,
                class: false,
            },
        ),
        (
            "learning + class",
            Arm {
                learn: true,
                class: true,
            },
        ),
    ]
    .into_iter()
    .map(|(name, arm)| (name, arm, simulate(dict, items, &users, arm, params)))
    .collect();
    Report {
        baseline,
        arms,
        prior: prior_commits(items, &users),
        users,
    }
}

impl Report {
    /// The run of the arm that is what the product does: both on.
    pub fn product(&self) -> &Run {
        &self.arms[self.arms.len() - 1].2
    }

    /// Net items fixed by the product arm, in points of top-1 accuracy.
    pub fn gain_points(&self) -> f64 {
        let (fixed, broken) = paired(&self.baseline, self.product(), |_| true);
        100.0 * (fixed as f64 - broken as f64) / self.prior.len().max(1) as f64
    }

    pub fn render(&self) -> String {
        let n = self.prior.len();
        let mut out = String::new();
        let _ = writeln!(
            out,
            "items {n}, simulated users {} (largest {} sentences)",
            self.users.len(),
            self.users.iter().map(Vec::len).max().unwrap_or(0)
        );
        let _ = writeln!(
            out,
            "\n{:<30}{:>20}  {:>6} {:>6} {:>8}  sign test",
            "", "top-1", "fixed", "broken", "points"
        );
        let base = self.baseline.correct();
        let _ = writeln!(
            out,
            "{:<30}{:>20}",
            "no learning (baseline)",
            format!("{:.1}% ({base}/{n})", percent(base, n))
        );
        for (name, _, run) in &self.arms {
            let (fixed, broken) = paired(&self.baseline, run, |_| true);
            let correct = run.correct();
            let _ = writeln!(
                out,
                "{name:<30}{:>20}  {fixed:>6} {broken:>6} {:>+8.2}  p = {:.4}",
                format!("{:.1}% ({correct}/{n})", percent(correct, n)),
                100.0 * (fixed as f64 - broken as f64) / n.max(1) as f64,
                sign_test(fixed, broken)
            );
        }

        let product = self.product();
        let _ = writeln!(
            out,
            "\nby the number of sentences the user had committed before (learning + class):"
        );
        let _ = writeln!(
            out,
            "  {:<8}{:>6} {:>6} {:>10} {:>10}  {:>6} {:>6} {:>8}  sign test",
            "before", "items", "users", "baseline", "learning", "fixed", "broken", "points"
        );
        for (lo, hi, label) in BUCKETS {
            let inside = |index: usize| (lo..=hi).contains(&self.prior[index]);
            let count = (0..n).filter(|&index| inside(index)).count();
            if count == 0 {
                continue;
            }
            let users = self.users.iter().filter(|user| user.len() > lo).count();
            let right = |run: &Run| {
                (0..n)
                    .filter(|&index| inside(index) && run.outcomes[index].correct)
                    .count()
            };
            let (fixed, broken) = paired(&self.baseline, product, inside);
            let _ = writeln!(
                out,
                "  {label:<8}{count:>6} {users:>6} {:>9.1}% {:>9.1}%  {fixed:>6} {broken:>6} {:>+8.2}  p = {:.4}",
                percent(right(&self.baseline), count),
                percent(right(product), count),
                100.0 * (fixed as f64 - broken as f64) / count as f64,
                sign_test(fixed, broken)
            );
        }
        let commits = n.max(1);
        let _ = writeln!(
            out,
            "\ncommits: {} of {n} are a conversion the dictionaries can spell; {} taught something",
            product.recognized, product.taught
        );
        let _ = writeln!(
            out,
            "remembered at the end: {} (reading, spelling) pairs over all users",
            product.lessons
        );
        let _ = writeln!(
            out,
            "mean time per commit with learning: {:.0} µs (this machine)",
            1e6 * product.commit_seconds / commits as f64
        );
        out
    }

    /// One line per item: index, sentences committed before, whether the
    /// baseline and the product arm were right, and the product's output.
    pub fn render_dump(&self, items: &[Item]) -> String {
        let mut out = String::from("#index\tbefore\tbaseline\tlearning\toutput\texpected\n");
        let product = self.product();
        for (index, item) in items.iter().enumerate() {
            let _ = writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}\t{}",
                item.index.replace(['\t', '\n'], " "),
                self.prior[index],
                u8::from(self.baseline.outcomes[index].correct),
                u8::from(product.outcomes[index].correct),
                product.outcomes[index].output.replace(['\t', '\n'], " "),
                item.expected[item.expected.len() - 1].replace(['\t', '\n'], " "),
            );
        }
        out
    }
}

// ----- the class of the committed word, inside a sentence -------------------

/// The result of [`split_sentences`].
pub struct SplitReport {
    /// Items whose text the dictionaries can spell and that have a place to
    /// split.
    pub items: usize,
    pub skipped: usize,
    /// Second halves converted correctly as if they began a sentence.
    pub without: usize,
    /// … and after committing the first half.
    pub with_class: usize,
    pub fixed: usize,
    pub broken: usize,
}

/// Measures the class of the committed word where it matters most: inside a
/// sentence.
///
/// Each item's reading is split at the word boundary nearest its middle (of
/// the path that spells the expected text). The first half is committed; the
/// second half is converted, once as if it began a sentence and once with
/// the class the commit left behind. Nothing is learned.
pub fn split_sentences(dict: &Arc<Dictionary>, items: &[Item]) -> SplitReport {
    let mut report = SplitReport {
        items: 0,
        skipped: 0,
        without: 0,
        with_class: 0,
        fixed: 0,
        broken: 0,
    };
    let mut session = Session::new(Arc::clone(dict));
    for item in items {
        session.clear();
        session.set_reading(&item.reading);
        let expected = &item.expected[item.expected.len() - 1];
        let path = session
            .candidates_with_prefix(expected, 1)
            .into_iter()
            .find(|candidate| candidate.text == *expected);
        let Some(path) = path.filter(|path| path.segments.len() >= 2) else {
            report.skipped += 1;
            continue;
        };
        let total = item.reading.chars().count();
        let mut best_cut = 1;
        let mut best_distance = usize::MAX;
        let mut chars = 0;
        for (index, segment) in path
            .segments
            .iter()
            .enumerate()
            .take(path.segments.len() - 1)
        {
            chars += segment.reading.chars().count();
            let distance = (2 * chars).abs_diff(total);
            if distance < best_distance {
                best_distance = distance;
                best_cut = index + 1;
            }
        }
        let join = |segments: &[tsubame_core::Segment], reading: bool| -> String {
            segments
                .iter()
                .map(|s| {
                    if reading {
                        s.reading.as_str()
                    } else {
                        s.surface.as_str()
                    }
                })
                .collect()
        };
        let (head, tail) = path.segments.split_at(best_cut);
        let (head_reading, head_text) = (join(head, true), join(head, false));
        let (tail_reading, tail_text) = (join(tail, true), join(tail, false));

        session.clear();
        session.set_reading(&tail_reading);
        let without = session.best().is_some_and(|c| c.text == tail_text);

        session.clear();
        session.set_reading(&head_reading);
        session.commit(&head_text);
        session.set_reading(&tail_reading);
        let with_class = session.best().is_some_and(|c| c.text == tail_text);

        report.items += 1;
        report.without += usize::from(without);
        report.with_class += usize::from(with_class);
        report.fixed += usize::from(!without && with_class);
        report.broken += usize::from(without && !with_class);
    }
    report
}

impl SplitReport {
    pub fn render(&self) -> String {
        let mut out = String::new();
        let n = self.items;
        let _ = writeln!(
            out,
            "sentences split in two at a word boundary; the second half is converted"
        );
        let _ = writeln!(
            out,
            "items {n} ({} left out: no path spells the expected text, or it is one word)",
            self.skipped
        );
        let _ = writeln!(
            out,
            "  as the beginning of a sentence     {:.1}% ({}/{n})",
            percent(self.without, n),
            self.without
        );
        let _ = writeln!(
            out,
            "  after committing the first half    {:.1}% ({}/{n})",
            percent(self.with_class, n),
            self.with_class
        );
        let _ = writeln!(
            out,
            "  fixed {}, broken {}: {:+.2} points; exact sign test p = {:.4}",
            self.fixed,
            self.broken,
            100.0 * (self.fixed as f64 - self.broken as f64) / n.max(1) as f64,
            sign_test(self.fixed, self.broken)
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(index: &str, cluster: &str) -> Item {
        Item {
            index: index.to_string(),
            reading: String::new(),
            context: String::new(),
            expected: vec![String::new()],
            category: String::new(),
            cluster: cluster.to_string(),
        }
    }

    fn outcomes(correct: &[bool]) -> Run {
        Run {
            outcomes: correct
                .iter()
                .map(|&correct| Outcome {
                    correct,
                    output: String::new(),
                })
                .collect(),
            recognized: 0,
            taught: 0,
            lessons: 0,
            commit_seconds: 0.0,
        }
    }

    #[test]
    fn users_are_the_authors_in_order_of_appearance() {
        let items = [
            item("1", "b"),
            item("2", "a"),
            item("3", "b"),
            item("4", "c"),
            item("5", "a"),
            item("6", "b"),
        ];
        let by_author = users(&items, false);
        assert_eq!(by_author, [vec![0, 2, 5], vec![1, 4], vec![3]]);
        assert_eq!(prior_commits(&items, &by_author), [0, 0, 1, 0, 1, 2]);

        let one = users(&items, true);
        assert_eq!(one, [vec![0, 1, 2, 3, 4, 5]]);
        assert_eq!(prior_commits(&items, &one), [0, 1, 2, 3, 4, 5]);
        assert!(users(&[], false).is_empty());
    }

    #[test]
    fn pairs_count_only_items_that_changed() {
        let before = outcomes(&[true, true, false, false, false]);
        let after = outcomes(&[true, false, true, true, false]);
        assert_eq!(paired(&before, &after, |_| true), (2, 1));
        assert_eq!(paired(&before, &after, |index| index < 2), (0, 1));
        assert_eq!(paired(&before, &before, |_| true), (0, 0));
    }

    #[test]
    fn the_report_scores_the_arm_with_both_on() {
        let items: Vec<Item> = (0..12).map(|i| item(&i.to_string(), "a")).collect();
        let users = users(&items, false);
        let mut right = vec![false; 12];
        let baseline = outcomes(&right);
        right[3] = true;
        let class = outcomes(&right);
        right[10] = true;
        right[11] = true;
        let both = outcomes(&right);
        let arm = Arm {
            learn: true,
            class: true,
        };
        let report = Report {
            baseline,
            arms: vec![("class", arm, class), ("learning + class", arm, both)],
            prior: prior_commits(&items, &users),
            users,
        };
        assert_eq!(report.gain_points(), 25.0);
        let text = report.render();
        assert!(text.contains("items 12, simulated users 1 (largest 12 sentences)"));
        assert!(text.contains("no learning (baseline)"), "{text}");
        // One of the first ten items, both of the two after them.
        let line = |start: &str| {
            text.lines()
                .find(|line| line.trim_start().starts_with(start))
                .unwrap_or_else(|| panic!("no line {start}: {text}"))
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(line("0-9")[1..7], ["10", "1", "0.0%", "10.0%", "1", "0"]);
        assert_eq!(line("10-49")[1..7], ["2", "1", "0.0%", "100.0%", "2", "0"]);
        assert!(!text.contains("50-199"), "{text}");

        let dump = report.render_dump(&items);
        assert_eq!(dump.lines().count(), 13);
        assert_eq!(dump.lines().nth(11).unwrap(), "10\t10\t0\t1\t\t");
    }
}
