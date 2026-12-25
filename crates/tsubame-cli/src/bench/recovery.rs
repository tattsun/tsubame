//! Recovery from wrong commits, measured through the engine host.
//!
//! The learning benchmark ([`super::learning`], [`super::hosted::learning`])
//! plays authors who always commit what they meant. Real users also commit
//! what they did not mean, and change their minds. Here every sentence and
//! case is played by a user of its own, who types the sentence through a
//! real host with live conversion on, in real time, presses Enter once and
//! looks at what is displayed when nothing more changes:
//!
//! * **A choice, then a change of mind**, for the sentences displayed right
//!   with nothing learned. The user commits another spelling over the right
//!   display: the reading in hiragana (what F6 writes), or the dictionary's
//!   best candidate that is not right. Typed again, does the display follow
//!   the choice? If not, the user chooses it once more and types again.
//!   Then the user changes their mind: commits the right text over what is
//!   displayed, and types the sentence again, up to three times. Is it
//!   displayed right again?
//! * **A wrong display**, for the sentences displayed wrong with nothing
//!   learned: committed as it was shown (the user did not notice, or let it
//!   be), typed again, then corrected as above; against the same sentence
//!   corrected at once.
//!
//! Every commit goes through the host's own path, as a frontend's does: a
//! commit of what is displayed is a plain one; a choice and a correction
//! are marked as the user's choice ([`Chosen`]), by a conversion key for
//! the hiragana and from the candidates otherwise. Nothing here tells the
//! host which case it is in.

use std::fmt::Write as _;
use std::sync::Arc;

use super::Item;
use super::hosted::{Launch, Running, call};
use super::hosted_live::type_sentence;
use super::latency::Samples;
use super::live::{Pace, Script, Typist, actions};
use tsubame_core::RomajiTable;
use tsubame_ipc::client::Client;
use tsubame_ipc::proto::{Chosen, NeuralState, Want};
use tsubame_ipc::settings::LIVE;

/// What the user does wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// Chooses the reading in hiragana over a right display.
    Hiragana,
    /// Chooses the dictionary's best candidate that is not right.
    Candidate,
    /// Commits a wrong display as shown (and, as the control, the same
    /// sentence corrected at once).
    Accepted,
}

impl Case {
    pub const ALL: [Case; 3] = [Case::Hiragana, Case::Candidate, Case::Accepted];

    /// A comma-separated list of `hiragana`, `candidate` and `accepted`.
    pub fn parse_list(text: &str) -> Result<Vec<Case>, String> {
        let mut cases = Vec::new();
        for word in text.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            let case = match word {
                "hiragana" => Case::Hiragana,
                "candidate" => Case::Candidate,
                "accepted" => Case::Accepted,
                _ => {
                    return Err(format!(
                        "`{word}` is not a case: `hiragana`, `candidate` or `accepted`"
                    ));
                }
            };
            if !cases.contains(&case) {
                cases.push(case);
            }
        }
        if cases.is_empty() {
            return Err("no case to run".to_string());
        }
        Ok(cases)
    }
}

/// What [`recover`] runs.
#[derive(Debug, Clone)]
pub struct RecoverOptions {
    pub cases: Vec<Case>,
    pub pace: Pace,
    /// Corrections the user makes at most.
    pub corrections: usize,
    /// Hosts to run at a time, each with a share of the sentences.
    pub jobs: usize,
}

/// What became of one choice over a right display.
#[derive(Debug, Clone)]
struct Choice {
    chosen: String,
    /// After how many choices the display showed it; `None`: not after two.
    followed: Option<usize>,
    /// After how many corrections the display was right again; `None`: not
    /// after the last. Only where the choice was followed.
    back: Option<usize>,
    /// (reading, spelling) pairs remembered after the first choice.
    lessons: u32,
}

/// What became of a sentence corrected, after a wrong display was
/// committed as shown or at once.
#[derive(Debug, Clone)]
struct Corrected {
    /// After how many corrections the display was right; `None`: not after
    /// the last.
    after: Option<usize>,
    /// (reading, spelling) pairs remembered after the first commit.
    lessons: u32,
}

/// What came of playing a case: its result, or why there is none.
#[derive(Debug, Clone)]
enum Played<T> {
    Done(T),
    /// The case does not apply (no such candidate, or the reading in
    /// hiragana is right).
    NotApplicable,
    /// Typed again with nothing learned, the sentence was displayed
    /// otherwise than the first time (the lane answered differently), so
    /// the case did not start where it should.
    StartedElsewhere(String),
}

#[derive(Debug, Clone)]
enum Outcome {
    Right {
        hiragana: Option<Played<Choice>>,
        candidate: Option<Played<Choice>>,
    },
    Wrong {
        accepted: Option<Played<Corrected>>,
        at_once: Option<Played<Corrected>>,
    },
}

#[derive(Debug, Clone)]
struct Sentence {
    /// What was displayed the first time, with nothing learned.
    first: String,
    outcome: Outcome,
}

/// One host's connections and what they need to type.
struct Typer<'a> {
    client: Client,
    plain: Client,
    table: Arc<RomajiTable>,
    options: &'a RecoverOptions,
    keys: Samples,
}

impl Typer<'_> {
    fn fresh(&self) -> Result<(), String> {
        call("cancel", self.client.cancel())?;
        call("clear learning", self.client.clear_learning())
    }

    /// Types the sentence after its context as a new composition, presses
    /// Enter once and waits until nothing more comes. Returns what is then
    /// displayed; the composition is left open.
    fn show(&mut self, item: &Item, seed: u64) -> Result<String, String> {
        call("cancel", self.client.cancel())?;
        call("left context", self.client.set_left_context(&item.context))?;
        let script = Script::new(&self.table, &item.reading);
        let times = script.times(self.options.pace, seed);
        let (acts, _, _) = actions(
            &self.table,
            &script,
            &times,
            Typist::Exact,
            seed,
            &item.reading,
        );
        let sentence = type_sentence(
            &self.client,
            item,
            acts,
            self.options.pace.nominal(),
            None,
            &mut self.keys,
            true,
        )?;
        Ok(sentence
            .frames
            .last()
            .map(|frame| {
                frame
                    .pieces
                    .iter()
                    .map(|piece| piece.text.as_str())
                    .collect()
            })
            .unwrap_or_default())
    }

    /// A commit of what is displayed.
    fn commit(&self, text: &str) -> Result<(), String> {
        call("commit", self.client.commit(text))
    }

    /// A commit the user chose, `how`.
    fn choose(&self, text: &str, how: Chosen) -> Result<(), String> {
        call("commit", self.client.commit_chosen(text, how))
    }

    fn lessons(&self) -> Result<u32, String> {
        Ok(call("user data", self.client.user_data())?.lessons)
    }

    /// The dictionary's best candidate for the whole reading that is not
    /// right, with nothing learned.
    fn wrong_candidate(&self, item: &Item) -> Result<Option<String>, String> {
        call("left context", self.plain.set_left_context(&item.context))?;
        let composition = self.plain.set_reading(&item.reading, Want::top(8));
        call("cancel", self.plain.cancel())?;
        Ok(composition.ok().and_then(|composition| {
            composition
                .candidates
                .into_iter()
                .map(|candidate| candidate.text)
                .find(|text| !item.expected.contains(text))
        }))
    }

    /// The user corrects what is displayed (the composition is open) to the
    /// reference, typing the sentence again after each correction, until
    /// it is displayed right, `at_most` times. After how many corrections
    /// it was.
    fn correct(&mut self, item: &Item, seed: u64, at_most: usize) -> Result<Option<usize>, String> {
        for k in 1..=at_most {
            self.choose(&item.expected[0], Chosen::List)?;
            let shown = self.show(item, seed)?;
            if item.expected.contains(&shown) {
                return Ok(Some(k));
            }
        }
        Ok(None)
    }

    /// A choice of `chosen` over the right display, made `how`, then a
    /// change of mind. `open`: the composition is open and displayed right,
    /// with nothing learned (the first typing); otherwise it starts afresh.
    fn choice(
        &mut self,
        item: &Item,
        seed: u64,
        (chosen, how): (String, Chosen),
        open: bool,
    ) -> Result<Played<Choice>, String> {
        if !open {
            self.fresh()?;
            let shown = self.show(item, seed)?;
            if !item.expected.contains(&shown) {
                return Ok(Played::StartedElsewhere(shown));
            }
        }
        self.choose(&chosen, how)?;
        let lessons = self.lessons()?;
        let mut followed = None;
        for n in 1..=2 {
            let shown = self.show(item, seed)?;
            if shown == chosen {
                followed = Some(n);
                break;
            }
            if n == 1 {
                // The user insists.
                self.choose(&chosen, how)?;
            }
        }
        let back = match followed {
            Some(_) => self.correct(item, seed, self.options.corrections)?,
            None => None,
        };
        Ok(Played::Done(Choice {
            chosen,
            followed,
            back,
            lessons,
        }))
    }

    fn sentence(&mut self, item: &Item, seed: u64) -> Result<Sentence, String> {
        self.fresh()?;
        let first = self.show(item, seed)?;
        let cases = &self.options.cases;
        let outcome = if item.expected.contains(&first) {
            // The candidate is looked up with nothing learned, while the
            // first typing is still open.
            let candidate = if cases.contains(&Case::Candidate) {
                self.wrong_candidate(item)?
            } else {
                None
            };
            let mut open = true;
            let hiragana = if cases.contains(&Case::Hiragana) {
                Some(if item.expected.contains(&item.reading) {
                    Played::NotApplicable
                } else {
                    let chosen = (item.reading.clone(), Chosen::Key);
                    let played = self.choice(item, seed, chosen, open)?;
                    open = false;
                    played
                })
            } else {
                None
            };
            let candidate = if cases.contains(&Case::Candidate) {
                Some(match candidate {
                    None => Played::NotApplicable,
                    Some(chosen) => self.choice(item, seed, (chosen, Chosen::List), open)?,
                })
            } else {
                None
            };
            Outcome::Right {
                hiragana,
                candidate,
            }
        } else if cases.contains(&Case::Accepted) {
            // Committed as it was shown, then corrected.
            self.commit(&first)?;
            let lessons = self.lessons()?;
            let shown = self.show(item, seed)?;
            let after = if item.expected.contains(&shown) {
                Some(0)
            } else {
                self.correct(item, seed, self.options.corrections)?
            };
            let accepted = Played::Done(Corrected { after, lessons });
            // The control: corrected at once.
            self.fresh()?;
            let shown = self.show(item, seed)?;
            let at_once = if shown != first {
                Played::StartedElsewhere(shown)
            } else {
                self.choose(&item.expected[0], Chosen::List)?;
                let lessons = self.lessons()?;
                let shown = self.show(item, seed)?;
                let after = if item.expected.contains(&shown) {
                    Some(1)
                } else {
                    let more = self.options.corrections.saturating_sub(1);
                    self.correct(item, seed, more)?.map(|k| k + 1)
                };
                Played::Done(Corrected { after, lessons })
            };
            Outcome::Wrong {
                accepted: Some(accepted),
                at_once: Some(at_once),
            }
        } else {
            Outcome::Wrong {
                accepted: None,
                at_once: None,
            }
        };
        call("cancel", self.client.cancel())?;
        Ok(Sentence { first, outcome })
    }
}

/// Plays `mine` (indexes into `items`) on a host of its own.
fn work(
    launch: &Launch,
    items: &[Item],
    mine: &[usize],
    options: &RecoverOptions,
) -> Result<Vec<(usize, Sentence)>, String> {
    let running = Running::start(&Launch {
        lane: true,
        user_data: true,
        ignore_taught: false,
        seen_at_once: false,
        ..launch.clone()
    })?;
    let client = running.connect()?;
    call("learning switch", client.set_learning(true))?;
    call(
        "switching live conversion on",
        client.set_setting(LIVE, "on"),
    )?;
    let mut typer = Typer {
        client,
        plain: running.connect()?,
        table: Arc::new(RomajiTable::default_table()),
        options,
        keys: Samples::default(),
    };
    let mut out = Vec::with_capacity(mine.len());
    for &index in mine {
        let seed = 0x7265_636f ^ index as u64;
        out.push((index, typer.sentence(&items[index], seed)?));
    }
    let status = call("neural status", typer.client.neural_status())?;
    if status.faults > 0 || status.state != NeuralState::Ready {
        return Err(format!(
            "the inference process failed {} times; the lane is {}",
            status.faults,
            status.state.describe()
        ));
    }
    Ok(out)
}

/// The recovery benchmark: every item of `items`, `options.jobs` hosts at
/// a time.
pub fn recover(
    launch: &Launch,
    items: &[Item],
    options: &RecoverOptions,
) -> Result<Recovery, String> {
    let jobs = options.jobs.clamp(1, items.len().max(1));
    let shares: Vec<Vec<usize>> = (0..jobs)
        .map(|job| (job..items.len()).step_by(jobs).collect())
        .collect();
    let mut sentences: Vec<Option<Sentence>> = vec![None; items.len()];
    std::thread::scope(|scope| -> Result<(), String> {
        let handles: Vec<_> = shares
            .iter()
            .map(|mine| scope.spawn(move || work(launch, items, mine, options)))
            .collect();
        for handle in handles {
            let done = handle
                .join()
                .unwrap_or_else(|_| Err("a benchmark thread failed".to_string()))?;
            for (index, sentence) in done {
                sentences[index] = Some(sentence);
            }
        }
        Ok(())
    })?;
    Ok(Recovery {
        sentences: sentences
            .into_iter()
            .map(|sentence| sentence.expect("every item was played"))
            .collect(),
        corrections: options.corrections,
    })
}

/// Everything [`recover`] found.
pub struct Recovery {
    sentences: Vec<Sentence>,
    corrections: usize,
}

/// Counts over one case.
#[derive(Debug, Default)]
struct Tally {
    played: usize,
    /// By the number of corrections, from 0, or of choices, from 1; the last
    /// slot is "not".
    by: Vec<usize>,
    /// Of the played, the ones whose choice was followed, by corrections
    /// until right again; the last slot is "not".
    back: Vec<usize>,
    lessons: u64,
    elsewhere: usize,
    not_applicable: usize,
}

impl Tally {
    fn new(slots: usize) -> Tally {
        Tally {
            by: vec![0; slots + 1],
            back: Vec::new(),
            ..Tally::default()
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

impl Recovery {
    fn choices<'a>(&'a self, pick: impl Fn(&'a Outcome) -> Option<&'a Played<Choice>>) -> Tally {
        let mut tally = Tally::new(2);
        tally.back = vec![0; self.corrections + 1];
        for sentence in &self.sentences {
            match pick(&sentence.outcome) {
                None => {}
                Some(Played::NotApplicable) => tally.not_applicable += 1,
                Some(Played::StartedElsewhere(_)) => tally.elsewhere += 1,
                Some(Played::Done(choice)) => {
                    tally.played += 1;
                    tally.lessons += u64::from(choice.lessons);
                    match choice.followed {
                        Some(n) => {
                            tally.by[n - 1] += 1;
                            let slot = choice.back.map_or(self.corrections, |k| k - 1);
                            tally.back[slot] += 1;
                        }
                        None => tally.by[2] += 1,
                    }
                }
            }
        }
        tally
    }

    fn corrected<'a>(
        &'a self,
        pick: impl Fn(&'a Outcome) -> Option<&'a Played<Corrected>>,
    ) -> Tally {
        let mut tally = Tally::new(self.corrections + 1);
        for sentence in &self.sentences {
            match pick(&sentence.outcome) {
                None => {}
                Some(Played::NotApplicable) => tally.not_applicable += 1,
                Some(Played::StartedElsewhere(_)) => tally.elsewhere += 1,
                Some(Played::Done(corrected)) => {
                    tally.played += 1;
                    tally.lessons += u64::from(corrected.lessons);
                    let slot = corrected.after.unwrap_or(self.corrections + 1);
                    tally.by[slot.min(self.corrections + 1)] += 1;
                }
            }
        }
        tally
    }

    /// One line per sentence and case, then the tables.
    pub fn render(&self, items: &[Item]) -> String {
        let mut out = String::new();
        let n = self.corrections;
        let describe_choice = |played: &Played<Choice>| match played {
            Played::NotApplicable => "does not apply".to_string(),
            Played::StartedElsewhere(shown) => {
                format!("typed again, displayed 「{shown}」: not played")
            }
            Played::Done(choice) => {
                let followed = match choice.followed {
                    Some(k) => format!("followed after {k}"),
                    None => "not followed after 2".to_string(),
                };
                let back = match (choice.followed, choice.back) {
                    (None, _) => String::new(),
                    (Some(_), Some(k)) => format!(", right again after {k}"),
                    (Some(_), None) => format!(", NOT right again after {n}"),
                };
                format!(
                    "「{}」 {followed}{back} ({} lessons)",
                    choice.chosen, choice.lessons
                )
            }
        };
        let describe_corrected = |played: &Played<Corrected>| match played {
            Played::NotApplicable => "does not apply".to_string(),
            Played::StartedElsewhere(shown) => {
                format!("typed again, displayed 「{shown}」: not played")
            }
            Played::Done(corrected) => match corrected.after {
                Some(0) => format!("right at once ({} lessons)", corrected.lessons),
                Some(k) => format!("right after {k} ({} lessons)", corrected.lessons),
                None => format!("NOT right after {n} ({} lessons)", corrected.lessons),
            },
        };
        for (item, sentence) in items.iter().zip(&self.sentences) {
            let mut line = format!("{}\t{}\t「{}」", item.index, item.reading, sentence.first);
            match &sentence.outcome {
                Outcome::Right {
                    hiragana,
                    candidate,
                } => {
                    line.push_str(" right");
                    if let Some(played) = hiragana {
                        let _ = write!(line, "\thiragana: {}", describe_choice(played));
                    }
                    if let Some(played) = candidate {
                        let _ = write!(line, "\tcandidate: {}", describe_choice(played));
                    }
                }
                Outcome::Wrong { accepted, at_once } => {
                    line.push_str(" wrong");
                    if let Some(played) = accepted {
                        let _ = write!(
                            line,
                            "\tcommitted as shown, then corrected: {}",
                            describe_corrected(played)
                        );
                    }
                    if let Some(played) = at_once {
                        let _ = write!(line, "\tcorrected at once: {}", describe_corrected(played));
                    }
                }
            }
            let _ = writeln!(out, "{line}");
        }

        let right = self
            .sentences
            .iter()
            .filter(|sentence| matches!(sentence.outcome, Outcome::Right { .. }))
            .count();
        let _ = writeln!(
            out,
            "\ndisplayed right when typed with nothing learned: {right} of {}",
            self.sentences.len()
        );

        let hiragana = self.choices(|outcome| match outcome {
            Outcome::Right { hiragana, .. } => hiragana.as_ref(),
            Outcome::Wrong { .. } => None,
        });
        let candidate = self.choices(|outcome| match outcome {
            Outcome::Right { candidate, .. } => candidate.as_ref(),
            Outcome::Wrong { .. } => None,
        });
        let correction_columns: String = (1..=n).map(|k| format!("{k:>5}")).collect();
        let _ = writeln!(
            out,
            "\na choice over a right display, then a change of mind\n\
             {:<34}{:>9}  {:<27}   right again after corrections\n\
             {:<34}{:>9}  {:>9}{:>9}{:>9}   {correction_columns}{:>7}{:>9}",
            "",
            "",
            "    the choice followed after",
            "case",
            "played",
            "1",
            "2",
            "not",
            "not",
            "lessons",
        );
        for (label, tally) in [
            ("the reading in hiragana", &hiragana),
            ("the best wrong candidate", &candidate),
        ] {
            if tally.played + tally.elsewhere + tally.not_applicable == 0 {
                continue;
            }
            let backs: String = tally.back[..n].iter().map(|c| format!("{c:>5}")).collect();
            let _ = writeln!(
                out,
                "{label:<34}{:>9}  {:>9}{:>9}{:>9}   {backs}{:>7}{:>9.1}",
                tally.played,
                tally.by[0],
                tally.by[1],
                tally.by[2],
                tally.back[n],
                tally.lessons as f64 / tally.played.max(1) as f64,
            );
        }
        let _ = writeln!(
            out,
            "(played: sentences displayed right with nothing learned, also when typed again; \
             lessons: (reading, spelling) pairs remembered after the first choice, mean)"
        );
        for (label, tally) in [("hiragana", &hiragana), ("candidate", &candidate)] {
            if tally.played == 0 {
                continue;
            }
            let followed = tally.by[0] + tally.by[1];
            let total_back: usize = tally.back.iter().sum();
            let _ = writeln!(
                out,
                "{label}: the choice followed within two choices in {followed} of {} ({:.1}%); \
                 right again after one correction in {} of {followed} ({:.1}%), not after {n} in \
                 {} ({:.1}%)",
                tally.played,
                percent(followed, tally.played),
                tally.back[0],
                percent(tally.back[0], total_back),
                tally.back[n],
                percent(tally.back[n], total_back),
            );
            if tally.elsewhere > 0 || tally.not_applicable > 0 {
                let _ = writeln!(
                    out,
                    "{label}: not played: {} displayed otherwise when typed again, {} where the \
                     case does not apply",
                    tally.elsewhere, tally.not_applicable
                );
            }
        }

        let accepted = self.corrected(|outcome| match outcome {
            Outcome::Wrong { accepted, .. } => accepted.as_ref(),
            Outcome::Right { .. } => None,
        });
        let at_once = self.corrected(|outcome| match outcome {
            Outcome::Wrong { at_once, .. } => at_once.as_ref(),
            Outcome::Right { .. } => None,
        });
        if accepted.played + accepted.elsewhere + at_once.played + at_once.elsewhere > 0 {
            let columns: String = (0..=n).map(|k| format!("{k:>5}")).collect();
            let _ = writeln!(
                out,
                "\na wrong display\n\
                 {:<34}{:>9}  right after corrections\n\
                 {:<34}{:>9}  {columns}{:>7}{:>9}",
                "", "", "case", "played", "not", "lessons",
            );
            for (label, tally) in [
                ("committed as shown, then corrected", &accepted),
                ("corrected at once", &at_once),
            ] {
                let by: String = tally.by[..=n].iter().map(|c| format!("{c:>5}")).collect();
                let _ = writeln!(
                    out,
                    "{label:<34}{:>9}  {by}{:>7}{:>9.1}",
                    tally.played,
                    tally.by[n + 1],
                    tally.lessons as f64 / tally.played.max(1) as f64,
                );
            }
            let _ = writeln!(
                out,
                "(0: right when typed again after the wrong commit, before any correction; \
                 lessons: pairs remembered after the first commit, mean)"
            );
            for (label, tally) in [("committed as shown", &accepted), ("corrected", &at_once)] {
                if tally.played == 0 {
                    continue;
                }
                let within: usize = tally.by[..=1].iter().sum();
                let _ = writeln!(
                    out,
                    "{label}: right within one correction in {within} of {} ({:.1}%), not after \
                     {n} in {} ({:.1}%)",
                    tally.played,
                    percent(within, tally.played),
                    tally.by[n + 1],
                    percent(tally.by[n + 1], tally.played),
                );
                if tally.elsewhere > 0 {
                    let _ = writeln!(
                        out,
                        "{label}: not played: {} displayed otherwise when typed again",
                        tally.elsewhere
                    );
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(index: &str, reading: &str, expected: &str) -> Item {
        Item {
            index: index.to_string(),
            reading: reading.to_string(),
            context: String::new(),
            expected: vec![expected.to_string()],
            category: String::new(),
            cluster: String::new(),
        }
    }

    fn choice(followed: Option<usize>, back: Option<usize>) -> Option<Played<Choice>> {
        Some(Played::Done(Choice {
            chosen: "ちょいす".to_string(),
            followed,
            back,
            lessons: 4,
        }))
    }

    #[test]
    fn cases_are_read_from_a_list() {
        assert_eq!(
            Case::parse_list("accepted, hiragana,accepted").unwrap(),
            vec![Case::Accepted, Case::Hiragana]
        );
        assert!(Case::parse_list("").is_err());
        assert!(Case::parse_list("hiragana,typo").is_err());
    }

    #[test]
    fn the_tables_count_each_case_once() {
        let recovery = Recovery {
            corrections: 3,
            sentences: vec![
                Sentence {
                    first: "正".to_string(),
                    outcome: Outcome::Right {
                        hiragana: choice(Some(1), Some(1)),
                        candidate: choice(Some(2), None),
                    },
                },
                Sentence {
                    first: "正".to_string(),
                    outcome: Outcome::Right {
                        hiragana: choice(None, None),
                        candidate: Some(Played::NotApplicable),
                    },
                },
                Sentence {
                    first: "誤".to_string(),
                    outcome: Outcome::Wrong {
                        accepted: Some(Played::Done(Corrected {
                            after: None,
                            lessons: 3,
                        })),
                        at_once: Some(Played::Done(Corrected {
                            after: Some(1),
                            lessons: 2,
                        })),
                    },
                },
            ],
        };
        let hiragana = recovery.choices(|outcome| match outcome {
            Outcome::Right { hiragana, .. } => hiragana.as_ref(),
            Outcome::Wrong { .. } => None,
        });
        assert_eq!((hiragana.played, hiragana.by.clone()), (2, vec![1, 0, 1]));
        assert_eq!(hiragana.back, vec![1, 0, 0, 0]);
        let candidate = recovery.choices(|outcome| match outcome {
            Outcome::Right { candidate, .. } => candidate.as_ref(),
            Outcome::Wrong { .. } => None,
        });
        assert_eq!((candidate.played, candidate.not_applicable), (1, 1));
        assert_eq!(candidate.back, vec![0, 0, 0, 1]);
        let accepted = recovery.corrected(|outcome| match outcome {
            Outcome::Wrong { accepted, .. } => accepted.as_ref(),
            Outcome::Right { .. } => None,
        });
        assert_eq!(accepted.by, vec![0, 0, 0, 0, 1]);

        let items = [
            item("a", "せい", "正"),
            item("b", "せい", "正"),
            item("c", "ご", "語"),
        ];
        let text = recovery.render(&items);
        assert!(text.contains("displayed right when typed with nothing learned: 2 of 3"));
        assert!(text.contains(
            "hiragana: the choice followed within two choices in 1 of 2 (50.0%); right again \
             after one correction in 1 of 1 (100.0%), not after 3 in 0 (0.0%)"
        ));
        assert!(text.contains(
            "committed as shown: right within one correction in 0 of 1 (0.0%), not after 3 in 1 \
             (100.0%)"
        ));
        assert!(text.contains(
            "corrected: right within one correction in 1 of 1 (100.0%), not after 3 in 0 (0.0%)"
        ));
    }
}
