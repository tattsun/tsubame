//! Reverse lookup measured: an evaluation set read backwards.
//!
//! Each item of an evaluation set is a reading and the text an author wrote
//! for it. Read backwards, the text is what reconversion is given and the
//! reading is what it should find. This reports how often reverse lookup
//! finds exactly that reading, its character error rate, and how long it
//! takes, alone and as a whole reconversion in a session (reading, lattice,
//! phrases).

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Instant;

use tsubame_core::reverse::{self, Source};
use tsubame_core::{Dictionary, Session};

use super::Item;
use super::accuracy::edit_distance;
use super::latency::{Samples, format_ns};
use super::stats::wilson;

/// Digits and Latin letters at one width: the sets do not judge width
/// (`docs/evaluation.md`), and reverse lookup passes them through as they
/// are written.
fn fold_width(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{ff10}'..='\u{ff19}' | '\u{ff21}'..='\u{ff3a}' | '\u{ff41}'..='\u{ff5a}' => {
                char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
            }
            _ => c,
        })
        .collect()
}

/// One item's result.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub index: String,
    pub text: String,
    pub expected: String,
    /// `None` if the text could not be read at all (too long, a line
    /// break).
    pub found: Option<String>,
    pub errors: usize,
}

#[derive(Debug, Default)]
pub struct Report {
    pub outcomes: Vec<Outcome>,
    pub exact: usize,
    pub errors: usize,
    pub reference_chars: usize,
    /// Characters of the texts that were passed through, by kind.
    pub passed_latin: usize,
    pub passed_other: usize,
    pub half_width: usize,
    /// Reconversions whose phrases could not be found by the converter
    /// (the text came back as one phrase).
    pub unphrased: usize,
    pub lookup: Samples,
    pub reconvert: Samples,
}

/// Reads every item's first accepted text back and compares it with the
/// item's reading.
pub fn run(dict: &Arc<Dictionary>, items: &[Item]) -> Report {
    let mut report = Report::default();
    let mut session = Session::new(Arc::clone(dict));
    for item in items {
        let text = &item.expected[0];
        let expected = fold_width(&item.reading);

        let started = Instant::now();
        let found = reverse::reading_of(dict, None, text);
        report.lookup.add(started.elapsed());

        let started = Instant::now();
        let reconverted = session.reconvert(text);
        report.reconvert.add(started.elapsed());
        if let Some(reconverted) = &reconverted
            && reconverted.phrases.len() == 1
            && reconverted.phrases[0].words.is_empty()
        {
            report.unphrased += 1;
        }

        let reading = found.as_ref().map(|found| fold_width(&found.reading));
        if let Some(found) = &found {
            for word in &found.words {
                let chars = word.surface.chars().count();
                match word.source {
                    Source::Passed
                        if word
                            .surface
                            .chars()
                            .all(|c| c.is_alphanumeric() && !is_cjk(c)) =>
                    {
                        report.passed_latin += chars;
                    }
                    Source::Passed => report.passed_other += chars,
                    Source::HalfWidth => report.half_width += chars,
                    _ => {}
                }
            }
        }
        let errors = match &reading {
            Some(reading) => edit_distance(&expected, reading),
            None => expected.chars().count(),
        };
        if errors == 0 {
            report.exact += 1;
        }
        report.errors += errors;
        report.reference_chars += expected.chars().count();
        report.outcomes.push(Outcome {
            index: item.index.clone(),
            text: text.clone(),
            expected,
            found: reading,
            errors,
        });
    }
    report
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}

impl Report {
    pub fn accuracy(&self) -> f64 {
        if self.outcomes.is_empty() {
            return 0.0;
        }
        self.exact as f64 / self.outcomes.len() as f64 * 100.0
    }

    pub fn render(&mut self) -> String {
        let n = self.outcomes.len();
        let mut out = String::new();
        let (lo, hi) = wilson(self.exact, n);
        let _ = writeln!(
            out,
            "  exact reading        {:5.1}% ({}/{})   95% interval {:.1}–{:.1}",
            self.accuracy(),
            self.exact,
            n,
            lo * 100.0,
            hi * 100.0
        );
        let cer = if self.reference_chars == 0 {
            0.0
        } else {
            self.errors as f64 / self.reference_chars as f64 * 100.0
        };
        let _ = writeln!(
            out,
            "  character errors     {cer:5.2}% ({} in {} characters of reading)",
            self.errors, self.reference_chars
        );
        let _ = writeln!(
            out,
            "  passed through       {} Latin letters and digits, {} other characters; {} half-width kana",
            self.passed_latin, self.passed_other, self.half_width
        );
        let _ = writeln!(
            out,
            "  reconversions without phrases: {} of {n}",
            self.unphrased
        );
        let _ = writeln!(
            out,
            "  time per item          p50        p95        p99        max"
        );
        for (label, samples) in [
            ("reverse lookup", &mut self.lookup),
            ("whole reconversion", &mut self.reconvert),
        ] {
            samples.sort();
            let _ = writeln!(
                out,
                "  {label:<20} {:>10} {:>10} {:>10} {:>10}",
                format_ns(samples.percentile(50.0)),
                format_ns(samples.percentile(95.0)),
                format_ns(samples.percentile(99.0)),
                format_ns(samples.percentile(100.0)),
            );
        }
        out
    }

    /// One line per item: index, errors, the text, the expected reading
    /// and what was found. For looking at failures locally.
    pub fn render_dump(&self) -> String {
        let mut out = String::new();
        for outcome in &self.outcomes {
            let _ = writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}",
                outcome.index,
                outcome.errors,
                outcome.text,
                outcome.expected,
                outcome.found.as_deref().unwrap_or("(none)")
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_digits_and_letters_only() {
        assert_eq!(fold_width("ＰＣ１２ａ！ア"), "PC12a！ア");
    }
}
