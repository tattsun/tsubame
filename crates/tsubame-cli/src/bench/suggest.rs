//! How often the suggestions offer what the user goes on to type.
//!
//! Plays users as `bench learning` does: one per author, through their
//! sentences in the order they wrote them. Before a sentence is committed,
//! its phrases (文節), as the input history would record them, are typed
//! one at a time, each as a composition of its own, kana by kana. After
//! every kana but the last the suggestions are looked up, and two things
//! are checked:
//!
//! * **the phrase**: one of them is the whole phrase, reading and text;
//! * **a beginning**: one of them is the phrase or a beginning of it,
//!   longer than what is typed (a word the user can take and type on from).
//!
//! Then the author's own text is committed, which puts it and its phrases
//! into the history. No phrase is ever looked for in a history that holds
//! its own sentence.
//!
//! Two arms, scored on the same phrases: the system dictionary alone (a
//! new user, or the history switched off) and every source (input history,
//! user dictionary, system dictionary) as the engine host offers them by
//! default.
//!
//! What this cannot tell: whether a user would look at the list and take
//! what is there; how people split what they type into compositions (here
//! every phrase is one, while many type several at once); and anything
//! about texts that are not blog posts by students, which is what the
//! KNB corpus holds.

use std::fmt::Write as _;
use std::sync::Arc;

use tsubame_core::{Dictionary, Session, SuggestOptions, Suggestion, SuggestionSource, UserData};

use super::Item;
use super::learning::{prior_commits, users};

/// Kana typed before the suggestions are checked: 1 to this many.
const MAX_TYPED: usize = 6;

/// Sentences committed before, in ranges: how fast the history helps.
const PRIOR: [(usize, usize, &str); 4] = [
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

/// What one arm offered.
#[derive(Debug, Clone, Default)]
pub struct Tally {
    /// Per kana typed (index 0 for one kana): phrases longer than that.
    pub phrases: [usize; MAX_TYPED],
    /// ... for which the whole phrase was offered.
    pub whole: [usize; MAX_TYPED],
    /// ... for which the phrase or a beginning of it was.
    pub beginning: [usize; MAX_TYPED],
    /// Phrases offered whole at some point before their last kana.
    pub ever: usize,
    /// Kana of all phrases, and those left to type when the phrase was
    /// first offered whole.
    pub kana: usize,
    pub kana_saved: usize,
    /// Where the whole phrase came from when it was first offered.
    pub from_history: usize,
    pub from_user_dictionary: usize,
    pub from_dictionary: usize,
    /// Per range of [`PRIOR`]: phrases, and phrases offered whole.
    pub by_prior: [(usize, usize); PRIOR.len()],
}

/// The whole comparison.
#[derive(Debug, Clone)]
pub struct Report {
    pub users: usize,
    pub sentences: usize,
    /// Sentences whose text the dictionaries could not spell for their
    /// reading: no phrases, and nothing recorded when committed.
    pub unspelled: usize,
    pub phrases: usize,
    pub count: usize,
    pub dictionary: Tally,
    pub personal: Tally,
}

impl Report {
    /// Phrases offered whole before their last kana with every source, in
    /// percent.
    pub fn ever_percent(&self) -> f64 {
        percent(self.personal.ever, self.phrases)
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{} users, {} sentences ({} the dictionaries cannot spell, skipped), {} phrases",
            self.users, self.sentences, self.unspelled, self.phrases
        );
        let _ = writeln!(
            out,
            "up to {} suggestions; each phrase typed kana by kana as a composition of its own",
            self.count
        );
        let _ = writeln!(
            out,
            "\noffered after n kana: the phrase / the phrase or a beginning of it (percent of \
             phrases longer than n kana)"
        );
        let _ = writeln!(
            out,
            "  {:<3} {:>8}   {:>22}   {:>22}",
            "n", "phrases", "system dictionary", "every source"
        );
        for n in 0..MAX_TYPED {
            let phrases = self.dictionary.phrases[n];
            if phrases == 0 {
                continue;
            }
            let _ = writeln!(
                out,
                "  {:<3} {:>8}   {:>9.1}% / {:>9.1}%   {:>9.1}% / {:>9.1}%",
                n + 1,
                phrases,
                percent(self.dictionary.whole[n], phrases),
                percent(self.dictionary.beginning[n], phrases),
                percent(self.personal.whole[n], phrases),
                percent(self.personal.beginning[n], phrases),
            );
        }
        let _ = writeln!(
            out,
            "\nthe whole phrase offered before its last kana: system dictionary {:.1}%, every \
             source {:.1}%",
            percent(self.dictionary.ever, self.phrases),
            self.ever_percent()
        );
        let _ = writeln!(
            out,
            "kana left untyped by taking it when first offered: {:.1}% / {:.1}% of {} kana",
            percent(self.dictionary.kana_saved, self.dictionary.kana),
            percent(self.personal.kana_saved, self.personal.kana),
            self.personal.kana
        );
        let first = self.personal.from_history
            + self.personal.from_user_dictionary
            + self.personal.from_dictionary;
        let _ = writeln!(
            out,
            "with every source, the phrase first came from: the history {:.1}%, the user \
             dictionary {:.1}%, the system dictionary {:.1}%",
            percent(self.personal.from_history, first),
            percent(self.personal.from_user_dictionary, first),
            percent(self.personal.from_dictionary, first)
        );
        let _ = writeln!(
            out,
            "\nthe whole phrase offered, by sentences the user committed before"
        );
        let _ = writeln!(
            out,
            "  {:<8} {:>8}   {:>17}   {:>12}",
            "before", "phrases", "system dictionary", "every source"
        );
        for (index, (_, _, label)) in PRIOR.iter().enumerate() {
            let (phrases, dictionary) = self.dictionary.by_prior[index];
            let (_, personal) = self.personal.by_prior[index];
            if phrases == 0 {
                continue;
            }
            let _ = writeln!(
                out,
                "  {label:<8} {phrases:>8}   {:>16.1}%   {:>11.1}%",
                percent(dictionary, phrases),
                percent(personal, phrases)
            );
        }
        out
    }
}

/// Whether `suggestion` is the phrase, or a beginning of it longer than
/// `typed`: `(whole, beginning)`.
fn matches(suggestion: &Suggestion, reading: &str, text: &str, typed: &str) -> (bool, bool) {
    let whole = suggestion.reading == reading && suggestion.text == text;
    let beginning = whole
        || (suggestion.reading.len() > typed.len()
            && reading.starts_with(&suggestion.reading)
            && text.starts_with(&suggestion.text));
    (whole, beginning)
}

/// Types one phrase into `session` kana by kana and counts what it offered.
fn type_phrase(
    session: &mut Session,
    options: &SuggestOptions,
    reading: &str,
    text: &str,
    prior: usize,
    tally: &mut Tally,
) {
    let chars: Vec<char> = reading.chars().collect();
    let range = PRIOR
        .iter()
        .position(|&(low, high, _)| (low..=high).contains(&prior))
        .unwrap_or(PRIOR.len() - 1);
    tally.kana += chars.len();
    tally.by_prior[range].0 += 1;
    let mut first: Option<(usize, SuggestionSource)> = None;
    for n in 1..chars.len() {
        let typed: String = chars[..n].iter().collect();
        let offered = session.suggest(&typed, None, options);
        let whole = offered.iter().find(|s| matches(s, reading, text, &typed).0);
        let beginning = offered.iter().any(|s| matches(s, reading, text, &typed).1);
        if n <= MAX_TYPED {
            tally.phrases[n - 1] += 1;
            tally.whole[n - 1] += usize::from(whole.is_some());
            tally.beginning[n - 1] += usize::from(beginning);
        }
        if first.is_none()
            && let Some(found) = whole
        {
            first = Some((n, found.source));
        }
    }
    if let Some((n, source)) = first {
        tally.ever += 1;
        tally.kana_saved += chars.len() - n;
        tally.by_prior[range].1 += 1;
        match source {
            SuggestionSource::History => tally.from_history += 1,
            SuggestionSource::UserDictionary => tally.from_user_dictionary += 1,
            SuggestionSource::Dictionary => tally.from_dictionary += 1,
        }
    }
}

/// Plays every user through their sentences.
pub fn run(dict: &Arc<Dictionary>, items: &[Item], count: usize, as_one_user: bool) -> Report {
    let users = users(items, as_one_user);
    let prior = prior_commits(items, &users);
    let options = SuggestOptions {
        count,
        ..SuggestOptions::default()
    };
    let mut report = Report {
        users: users.len(),
        sentences: items.len(),
        unspelled: 0,
        phrases: 0,
        count,
        dictionary: Tally::default(),
        personal: Tally::default(),
    };
    // Splits sentences into phrases the same way for every arm: with no
    // user data, so that nothing learned moves the boundaries.
    let mut splitter = Session::new(Arc::clone(dict));
    let mut plain = Session::new(Arc::clone(dict));
    for user in &users {
        // Each user starts with an empty history.
        let data = UserData::new(Arc::clone(dict));
        let mut personal = Session::with_user_data(Arc::clone(&data));
        for &index in user {
            let item = &items[index];
            // In the width of the reading, as `bench learning` commits.
            let Some(committed) = item.expected.last() else {
                continue;
            };
            splitter.set_reading(&item.reading);
            let mut pairs = splitter.history_pairs_of(committed);
            if pairs.is_empty() {
                report.unspelled += 1;
            }
            if pairs.len() > 1 && pairs[0].1 == *committed {
                // The sentence itself: few are typed in one go.
                pairs.remove(0);
            }
            for (reading, text) in &pairs {
                report.phrases += 1;
                let prior = prior[index];
                type_phrase(
                    &mut plain,
                    &SuggestOptions {
                        history: false,
                        ..options
                    },
                    reading,
                    text,
                    prior,
                    &mut report.dictionary,
                );
                type_phrase(
                    &mut personal,
                    &options,
                    reading,
                    text,
                    prior,
                    &mut report.personal,
                );
            }
            personal.set_reading(&item.reading);
            personal.commit(committed);
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suggestion(reading: &str, text: &str) -> Suggestion {
        Suggestion {
            reading: reading.to_string(),
            text: text.to_string(),
            source: SuggestionSource::Dictionary,
        }
    }

    #[test]
    fn a_beginning_must_be_longer_than_what_is_typed() {
        let phrase = ("きょうとに", "京都に");
        let check = |s: &Suggestion, typed| matches(s, phrase.0, phrase.1, typed);
        assert_eq!(
            check(&suggestion("きょうとに", "京都に"), "き"),
            (true, true)
        );
        assert_eq!(
            check(&suggestion("きょうと", "京都"), "きょ"),
            (false, true)
        );
        assert_eq!(
            check(&suggestion("きょうと", "京都"), "きょうと"),
            (false, false)
        );
        assert_eq!(
            check(&suggestion("きょうと", "今日と"), "きょ"),
            (false, false)
        );
        assert_eq!(
            check(&suggestion("きょうとふ", "京都府"), "きょ"),
            (false, false)
        );
    }
}
