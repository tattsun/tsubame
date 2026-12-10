//! Conversion accuracy on AJIMEE-Bench.
//!
//! Follows the benchmark's own definitions: an item counts as correct when the
//! best candidate is exactly one of the accepted outputs, and the character
//! error rate of an item is the smallest edit distance to any accepted output
//! divided by that output's length.

use std::sync::Arc;

use super::Item;
use tsubame_core::{Dictionary, Request, Session};

/// Levenshtein distance between two strings, in characters.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, &ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let substitute = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// Smallest character error rate of `output` against any reference.
pub fn min_cer(references: &[String], output: &str) -> f64 {
    references
        .iter()
        .filter(|r| !r.is_empty())
        .map(|r| edit_distance(r, output) as f64 / r.chars().count() as f64)
        .fold(f64::INFINITY, f64::min)
}

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub items: usize,
    pub top1: usize,
    /// Items where any of the first `n_best` candidates is accepted.
    pub top_n: usize,
    pub n_best: usize,
    pub cer_sum: f64,
    pub with_context: (usize, usize),
    pub without_context: (usize, usize),
    pub failures: Vec<Failure>,
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub index: String,
    pub reading: String,
    pub output: String,
    pub expected: String,
}

/// Runs every item through a fresh conversion.
pub fn evaluate(dict: &Arc<Dictionary>, items: &[Item], n_best: usize) -> Report {
    let mut session = Session::new(Arc::clone(dict));
    let mut report = Report {
        items: items.len(),
        n_best,
        ..Report::default()
    };
    for item in items {
        session.clear();
        let request = Request::new(&item.reading)
            .left_context(&item.context)
            .n_best(n_best.max(1));
        let candidates = session.convert(&request);
        let output = candidates.first().map_or("", |c| c.text.as_str());
        let correct = item.expected.iter().any(|e| e == output);
        let bucket = if item.context.is_empty() {
            &mut report.without_context
        } else {
            &mut report.with_context
        };
        bucket.1 += 1;
        if correct {
            report.top1 += 1;
            bucket.0 += 1;
        } else {
            report.failures.push(Failure {
                index: item.index.clone(),
                reading: item.reading.clone(),
                output: output.to_string(),
                expected: item.expected[0].clone(),
            });
        }
        if candidates.iter().any(|c| item.expected.contains(&c.text)) {
            report.top_n += 1;
        }
        report.cer_sum += min_cer(&item.expected, output);
    }
    report
}

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}

impl Report {
    pub fn top1_percent(&self) -> f64 {
        percent(self.top1, self.items)
    }

    pub fn mean_cer_percent(&self) -> f64 {
        if self.items == 0 {
            0.0
        } else {
            100.0 * self.cer_sum / self.items as f64
        }
    }

    pub fn print(&self, show_failures: bool) {
        println!("items                 {}", self.items);
        println!(
            "top-1 accuracy        {:.1}%  ({}/{})",
            self.top1_percent(),
            self.top1,
            self.items
        );
        if self.n_best > 1 {
            println!(
                "top-{} accuracy       {:.1}%  ({}/{})",
                self.n_best,
                percent(self.top_n, self.items),
                self.top_n,
                self.items
            );
        }
        println!("mean CER (top-1)      {:.2}%", self.mean_cer_percent());
        println!(
            "  with left context   {:.1}%  ({}/{})",
            percent(self.with_context.0, self.with_context.1),
            self.with_context.0,
            self.with_context.1
        );
        println!(
            "  without context     {:.1}%  ({}/{})",
            percent(self.without_context.0, self.without_context.1),
            self.without_context.0,
            self.without_context.1
        );
        if show_failures {
            println!();
            for f in &self.failures {
                println!("[{}] {}", f.index, f.reading);
                println!("  got      {}", f.output);
                println!("  expected {}", f.expected);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distances() {
        assert_eq!(edit_distance("", ""), 0);
        assert_eq!(edit_distance("abc", "abc"), 0);
        assert_eq!(edit_distance("abc", ""), 3);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("家計を助ける", "火刑を助ける"), 2);
        assert_eq!(edit_distance("今日は", "今日わ"), 1);
    }

    #[test]
    fn cer_takes_the_closest_reference() {
        let refs = vec!["家計を助ける".to_string(), "家計をたすける".to_string()];
        assert_eq!(min_cer(&refs, "家計を助ける"), 0.0);
        assert!((min_cer(&refs, "家計を助けろ") - 1.0 / 6.0).abs() < 1e-9);
    }
}
