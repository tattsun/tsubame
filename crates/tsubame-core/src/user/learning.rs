//! What is learned from commits, and the file it is kept in.
//!
//! # The model
//!
//! **What is remembered** is a number per *(reading, spelling)* pair: a change
//! to the cost of every word with that reading and that spelling, whatever
//! its word class. Negative means preferred. `とき → とき: -900` and
//! `とき → 時: +900` together say "this user writes とき in kana". With each
//! pair go the commit count at its last use, how often the user chose it and,
//! for a learned word, its class. Nothing else is kept: no sentences, no
//! neighbouring words, no times of day.
//!
//! **When it changes.** A commit is compared with what was on screen, and
//! with what the converter would have put first for the same reading. The
//! text that was shown, unchanged, teaches nothing: accepting it says nothing
//! about the spellings it passed over. Nor does the converter's own first
//! choice, if nothing else was shown. Otherwise the words that only the
//! committed text has are made cheaper and the words that only the
//! converter's choice has are made dearer, by one step sized so that the
//! committed text now wins by [`LearningParams::margin`] (a
//! passive-aggressive update: the smallest change that would have made the
//! converter right). The step is repeated against the new best candidate, a
//! few times at most, until the committed text comes first.
//!
//! **A correction is a full one.** Before that step, a commit that differs
//! from what was on screen cancels the lessons that favoured what was on
//! screen over it, on the pairs where the two differ
//! ([`LearningParams::cancel_contrary`]): a spelling the user just wrote is
//! no longer marked as passed over, and the one they replaced no longer as
//! preferred. The step then makes the committed text win by the margin. One
//! correction therefore turns a lesson around however strong it was, and
//! does not leave it standing for the next sentence with that reading.
//!
//! A stretch of the committed text that the dictionary can only spell
//! character by character (a katakana word it lacks, say) is first added as a
//! **learned word**, so that the lesson is about that word and not about
//! single kana.
//!
//! **What carries no lesson.** Particles and auxiliaries written in kana
//! (`は`, `の`, `です`; the classes the dictionary marks as function words)
//! are left alone unless [`LearningParams::function_words`] is set: they are
//! in nearly every sentence, and one correction in which `は` lost to `歯`
//! must not make every later `は` dearer. The word chosen instead still
//! carries its half of the lesson. A character the dictionary can only pass
//! through (a digit, a symbol) carries none either.
//!
//! **Why per word, without context.** Most of what a converter gets "wrong"
//! is a consistent personal spelling of a common word, which recurs in
//! sentences that share nothing else; a lesson tied to the whole sentence or
//! to the neighbouring words would not carry over. The price is that a true
//! homophone pair (`行って`/`言って`) is learned as "whichever was corrected
//! last". `docs/learning.md` says more about this choice.
//!
//! **Decay.** Time is counted in commits, not on a clock. A lesson fades with
//! a half-life of [`LearningParams::half_life`] commits *since it was last
//! used*: committing a word renews the lesson about that spelling of its
//! reading, and only that one. The first `RENEW_AFTER` commits between two
//! uses do not count, so a preference in constant use does not fade; a
//! one-off choice does, and is dropped when it no longer matters.
//!
//! **Size.** At most [`MAX_LESSONS`] pairs. Beyond that the weakest (after
//! decay) are dropped.
//!
//! **Undo.** A commit's changes are returned as a list, and taking the list
//! back restores the numbers.

use std::fmt;

/// Most (reading, spelling) pairs kept.
pub const MAX_LESSONS: usize = 20_000;
/// Longest reading or spelling of a lesson, in bytes. Longer words are not
/// learned.
pub const MAX_LESSON_BYTES: usize = 192;
/// Largest learning file that is read, in bytes.
pub const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Slack above [`MAX_LESSONS`] before the weakest are dropped, so that
/// dropping is rare.
pub(crate) const LESSON_SLACK: usize = MAX_LESSONS / 16;

/// First line of a learning file of version 1: without word classes, without
/// the number of choices. [`write_file`] describes the versions.
const HEADER: &str = "#tsubame-learning\t1";
/// First line of version 2: with the classes of learned words.
const HEADER_2: &str = "#tsubame-learning\t2";
/// First line of version 3: with the number of choices behind each lesson
/// (and the classes of learned words, if any).
const HEADER_3: &str = "#tsubame-learning\t3";

/// Most explicit choices counted for one lesson: enough to say "more than
/// once".
pub const MAX_CHOICES: u8 = 3;
/// The choices a lesson from a file of version 1 or 2 counts as. Those
/// files do not say which commits were the user's own choices, and some of
/// their lessons may come from commits that only accepted what was shown:
/// such a lesson counts none, as one from a plain commit does. It re-ranks
/// the conversion and does not hold against the neural lane until the user
/// chooses it.
pub(crate) const CHOICES_OF_OLD_LESSONS: u8 = 0;

/// The numbers of the learning model. The defaults are the ones tsubame
/// ships with; the benchmark can vary them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LearningParams {
    /// By how much a committed text must win after a lesson, in cost units
    /// (500 units are a factor of *e* in probability).
    pub margin: i32,
    /// Whether the words of the rejected candidate are made dearer as well
    /// as the committed ones cheaper. Without it only the committed words
    /// change.
    pub penalize: bool,
    /// Whether words written exactly as they are read (`とき → とき`, and
    /// with them every particle) can carry a lesson. Without it only the
    /// other spellings do, and a preference for kana is learned as a penalty
    /// on the kanji.
    pub identity: bool,
    /// Whether particles and auxiliaries written in kana (`と`, `の`,
    /// `です`) can carry a lesson. They are in nearly every sentence, so a
    /// lesson about one of them changes conversions everywhere.
    pub function_words: bool,
    /// The explicit choices (a commit the frontend marked as chosen) after
    /// which a lesson for a spelling the user prefers also holds against
    /// the neural lane: the model's objection to it is passed over
    /// ([`UserData::taught`](super::UserData::taught)). Before that the
    /// lesson only re-ranks the converter's candidates. A word in the user
    /// dictionary holds from the start. 0: every such lesson holds.
    pub protect_after: u8,
    /// The explicit choices after which a lesson for a spelling the user
    /// replaced holds against the neural lane: the model may not bring it
    /// back. One by default: a correction of what the model wrote is
    /// what the user chose against, and the model is not to write it again
    /// in its place. 0: every such lesson holds.
    pub refuse_after: u8,
    /// Whether a commit that differs from what was on screen first cancels
    /// the lessons that favoured what was on screen over the commit, on the
    /// pairs where the two differ, before it takes its step. Without it a
    /// correction only takes the smallest step that puts the committed text
    /// first, and a strong lesson pointing the other way survives it, to
    /// show again in the next sentence with that reading.
    pub cancel_contrary: bool,
    /// Largest change to one pair in one step, for each time the word occurs.
    pub max_step: i32,
    /// Largest total change of one pair.
    pub max_weight: i32,
    /// Commits after which an unused lesson counts half.
    pub half_life: u32,
    /// A lesson that has faded below this is dropped.
    pub min_weight: i32,
    /// Steps taken per commit until the committed text comes first.
    pub max_steps: usize,
    /// Cost of a learned word before any lesson about it.
    pub learned_word_cost: i32,
    /// Cost of a user-dictionary word before any lesson about it.
    pub user_word_cost: i32,
    /// Cost of a user-dictionary verb or adjective that conjugates, and of
    /// each of its forms, before any lesson about it. Lower than
    /// `user_word_cost`: a form is a short reading with a common ending, and
    /// at that cost a split of the reading into dictionary pieces is often a
    /// little cheaper (`ば得ない` against `映えない`).
    pub user_verb_cost: i32,
}

impl Default for LearningParams {
    fn default() -> Self {
        LearningParams {
            margin: 500,
            penalize: true,
            identity: true,
            function_words: false,
            cancel_contrary: true,
            protect_after: 2,
            refuse_after: 1,
            max_step: 6000,
            max_weight: 8000,
            half_life: 20_000,
            min_weight: 40,
            max_steps: 4,
            learned_word_cost: 6000,
            user_word_cost: 5000,
            user_verb_cost: 4500,
        }
    }
}

/// What is known about one spelling of one reading.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Lesson {
    pub surface: String,
    /// Cost change; negative is preferred.
    pub weight: i32,
    /// The commit clock when the lesson was last taught or used.
    pub used: u32,
    /// A word the dictionaries lack, offered as a word of its own.
    pub word: bool,
    /// The class of a learned word, as (left id, right id): the one it had
    /// in the text that taught it. `None`: the class the converter gives a
    /// word it does not know (or a number's, for a number).
    pub class: Option<(u16, u16)>,
    /// How many commits marked as the user's choice taught the lesson in
    /// the direction it points now, at most [`MAX_CHOICES`]; see
    /// [`LearningParams::protect_after`].
    pub choices: u8,
}

impl fmt::Debug for Lesson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lesson")
            .field("surface_bytes", &self.surface.len())
            .field("weight", &self.weight)
            .field("used", &self.used)
            .field("word", &self.word)
            .field("class", &self.class)
            .field("choices", &self.choices)
            .finish()
    }
}

impl Lesson {
    /// The weight after fading for the commits since the lesson was last
    /// used.
    pub fn effective(&self, clock: u32, half_life: u32) -> i32 {
        let age = clock.saturating_sub(self.used);
        if age == 0 || half_life == 0 {
            return self.weight;
        }
        let factor = 0.5f64.powf(f64::from(age) / f64::from(half_life));
        (f64::from(self.weight) * factor).round() as i32
    }

    /// Whether the lesson has faded to nothing. A learned word is kept while
    /// its last use is at most four half-lives back.
    pub fn is_spent(&self, clock: u32, params: &LearningParams) -> bool {
        if self.word {
            let limit = u64::from(params.half_life) * 4;
            params.half_life > 0 && u64::from(clock.saturating_sub(self.used)) > limit
        } else {
            self.effective(clock, params.half_life).abs() < params.min_weight
        }
    }
}

/// One change made by a commit, kept so that the commit can be taken back.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub reading: String,
    pub surface: String,
    /// What was added to the pair's weight.
    pub delta: i32,
    /// Whether the change created a learned word.
    pub word: bool,
    /// The pair's count of choices before the change, if the change set
    /// it (or removed the lesson).
    pub choices: Option<u8>,
}

/// The size of one learning step: how much each differing word changes so
/// that a text which lost by `gap` wins by `margin`. `words` is the number of
/// word occurrences the step is spread over.
pub(crate) fn step_size(gap: i32, words: usize, params: &LearningParams) -> i32 {
    if words == 0 {
        return 0;
    }
    let needed = i64::from(gap.max(0)) + i64::from(params.margin);
    let words = words as i64;
    // Rounded up, so that the margin is reached and not just approached.
    let step = (needed + words - 1) / words;
    step.clamp(1, i64::from(params.max_step.max(1))) as i32
}

/// Why a learning file was not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearningFileError {
    /// Not a learning file of a version this build reads.
    NotALearningFile,
    /// The end marker is missing or does not match the contents: the file
    /// was cut short or altered.
    Damaged,
    /// A line does not have the form the format requires.
    InvalidLine,
    /// The file is larger than [`MAX_FILE_BYTES`].
    TooLarge,
}

impl fmt::Display for LearningFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LearningFileError::NotALearningFile => "not a tsubame learning file",
            LearningFileError::Damaged => "the learning file is incomplete or was altered",
            LearningFileError::InvalidLine => "the learning file has a malformed line",
            LearningFileError::TooLarge => "the learning file is too large",
        })
    }
}

impl std::error::Error for LearningFileError {}

/// The contents of a learning file.
pub(crate) struct Parsed {
    pub clock: u32,
    /// (reading, lesson), in file order.
    pub lessons: Vec<(String, Lesson)>,
}

/// Writes a learning file.
///
/// The format is text, one lesson per line, so that a user can read what the
/// input method remembers about them:
///
/// ```text
/// #tsubame-learning <TAB> 3
/// #clock <TAB> <commits seen>
/// #classes <TAB> <what identifies the dictionary's classes>
/// <reading> <TAB> <spelling> <TAB> <weight> <TAB> <clock at last use> <TAB> <w or -> <TAB> <class> <TAB> <choices>
/// …
/// #end <TAB> <number of lessons> <TAB> <FNV-1a 64 of everything before this line, hex>
/// ```
///
/// `<class>` is a learned word's class as `<left id>,<right id>`, or `-`.
/// Class ids mean something only with the dictionary they came from, which
/// the `#classes` line names ([`crate::dict::Dictionary::class_table`]).
/// `<choices>` is how many commits marked as the user's choice taught the
/// lesson ([`Lesson::choices`]), 0 to [`MAX_CHOICES`].
///
/// Three versions are read, and a file is written in the lowest that holds
/// what there is to keep:
///
/// * version 1 has no `#classes` line, no `<class>` and no `<choices>`;
/// * version 2 has the `#classes` line and `<class>`, and no `<choices>`;
/// * version 3 has every field, and the `#classes` line where some lesson
///   has a class.
///
/// A lesson read from version 1 or 2 counts [`CHOICES_OF_OLD_LESSONS`]
/// choices, so a file whose every lesson counts that many needs no
/// version 3.
///
/// The last line makes a file that was cut short, or edited by hand without
/// care, detectable: such a file is not used at all.
pub(crate) fn write_file<'a>(
    clock: u32,
    lessons: impl Iterator<Item = (&'a str, &'a Lesson)>,
    class_table: Option<&str>,
) -> String {
    use fmt::Write as _;
    let lessons: Vec<(&str, &Lesson)> = lessons.collect();
    let classes = class_table
        .filter(|table| text_field(table).is_ok())
        .filter(|_| lessons.iter().any(|(_, lesson)| lesson.class.is_some()));
    let choices = lessons
        .iter()
        .any(|(_, lesson)| lesson.choices != CHOICES_OF_OLD_LESSONS);
    let mut out = String::with_capacity(4096);
    let _ = writeln!(
        out,
        "{}",
        match (choices, classes) {
            (true, _) => HEADER_3,
            (false, Some(_)) => HEADER_2,
            (false, None) => HEADER,
        }
    );
    let _ = writeln!(out, "#clock\t{clock}");
    if let Some(table) = classes {
        let _ = writeln!(out, "#classes\t{table}");
    }
    for (reading, lesson) in &lessons {
        let _ = write!(
            out,
            "{reading}\t{}\t{}\t{}\t{}",
            lesson.surface,
            lesson.weight,
            lesson.used,
            if lesson.word { 'w' } else { '-' }
        );
        if classes.is_some() || choices {
            let _ = match lesson.class.filter(|_| classes.is_some()) {
                Some((left, right)) => write!(out, "\t{left},{right}"),
                None => write!(out, "\t-"),
            };
        }
        if choices {
            let _ = write!(out, "\t{}", lesson.choices);
        }
        out.push('\n');
    }
    let checksum = crate::dict::fnv1a64(out.as_bytes());
    let _ = writeln!(out, "#end\t{}\t{checksum:016x}", lessons.len());
    out
}

fn text_field(field: &str) -> Result<&str, LearningFileError> {
    if field.is_empty() || field.len() > MAX_LESSON_BYTES || field.chars().any(char::is_control) {
        return Err(LearningFileError::InvalidLine);
    }
    Ok(field)
}

/// The dictionary a learning file is read for, as far as the classes of
/// learned words go: what identifies its classes, and how many it has.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Classes<'a> {
    pub table: &'a str,
    pub count: usize,
}

/// Reads a learning file. Strict: a file is used whole or not at all.
///
/// A learned word's class is kept if the file names the same classes as
/// `classes` and the ids are among them; otherwise the word is read without
/// one (it then has the class of an unknown word).
pub(crate) fn parse_file(
    text: &str,
    params: &LearningParams,
    classes: Option<Classes<'_>>,
) -> Result<Parsed, LearningFileError> {
    if text.len() > MAX_FILE_BYTES {
        return Err(LearningFileError::TooLarge);
    }
    let version = if text.starts_with(HEADER) {
        1
    } else if text.starts_with(HEADER_2) {
        2
    } else if text.starts_with(HEADER_3) {
        3
    } else {
        return Err(LearningFileError::NotALearningFile);
    };
    // The headers have the same length.
    if !text[HEADER.len()..].starts_with('\n') {
        return Err(LearningFileError::NotALearningFile);
    }
    // The end marker is the last line, and covers everything before it.
    let body_end = match text.strip_suffix('\n').and_then(|t| t.rfind('\n')) {
        Some(at) => at + 1,
        None => return Err(LearningFileError::Damaged),
    };
    let (body, end_line) = text.split_at(body_end);
    let mut end = end_line.trim_end_matches('\n').split('\t');
    let (Some("#end"), Some(count), Some(checksum), None) =
        (end.next(), end.next(), end.next(), end.next())
    else {
        return Err(LearningFileError::Damaged);
    };
    let (Ok(count), Ok(checksum)) = (count.parse::<usize>(), u64::from_str_radix(checksum, 16))
    else {
        return Err(LearningFileError::Damaged);
    };
    if checksum != crate::dict::fnv1a64(body.as_bytes()) {
        return Err(LearningFileError::Damaged);
    }

    let mut lines = body[HEADER.len() + 1..].lines();
    let clock = match lines.next().and_then(|line| line.strip_prefix("#clock\t")) {
        Some(clock) => clock
            .parse::<u32>()
            .map_err(|_| LearningFileError::InvalidLine)?,
        None => return Err(LearningFileError::InvalidLine),
    };
    let mut lines = lines.peekable();
    let table = match version {
        2 => Some(
            lines
                .next()
                .and_then(|line| line.strip_prefix("#classes\t"))
                .ok_or(LearningFileError::InvalidLine)?,
        ),
        // Only where some lesson has a class.
        3 => match lines
            .peek()
            .and_then(|line| line.strip_prefix("#classes\t"))
        {
            Some(table) => {
                lines.next();
                Some(table)
            }
            None => None,
        },
        _ => None,
    };
    // How many classes the file's ids may name, if they are this
    // dictionary's.
    let usable = match table {
        Some(table) => {
            text_field(table)?;
            classes
                .filter(|classes| classes.table == table)
                .map(|classes| classes.count)
        }
        None => None,
    };
    let mut lessons = Vec::with_capacity(count.min(MAX_LESSONS + LESSON_SLACK));
    for line in lines {
        let mut fields = line.split('\t');
        let (Some(reading), Some(surface), Some(weight), Some(used), Some(word)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(LearningFileError::InvalidLine);
        };
        let class = if version >= 2 {
            fields.next().ok_or(LearningFileError::InvalidLine)?
        } else {
            "-"
        };
        let choices = if version >= 3 {
            match fields.next().map(str::parse::<u8>) {
                Some(Ok(choices)) if choices <= MAX_CHOICES => choices,
                _ => return Err(LearningFileError::InvalidLine),
            }
        } else {
            CHOICES_OF_OLD_LESSONS
        };
        if fields.next().is_some() {
            return Err(LearningFileError::InvalidLine);
        }
        let (Ok(weight), Ok(used)) = (weight.parse::<i32>(), used.parse::<u32>()) else {
            return Err(LearningFileError::InvalidLine);
        };
        let word = match word {
            "w" => true,
            "-" => false,
            _ => return Err(LearningFileError::InvalidLine),
        };
        if weight.checked_abs().is_none_or(|w| w > params.max_weight) || used > clock {
            return Err(LearningFileError::InvalidLine);
        }
        let class = match class {
            "-" => None,
            // Only a learned word has a class.
            _ if !word => return Err(LearningFileError::InvalidLine),
            ids => {
                let Some((Ok(left), Ok(right))) = ids
                    .split_once(',')
                    .map(|(left, right)| (left.parse::<u16>(), right.parse::<u16>()))
                else {
                    return Err(LearningFileError::InvalidLine);
                };
                usable
                    .filter(|&n| usize::from(left) < n && usize::from(right) < n)
                    .map(|_| (left, right))
            }
        };
        lessons.push((
            text_field(reading)?.to_string(),
            Lesson {
                surface: text_field(surface)?.to_string(),
                weight,
                used,
                word,
                class,
                choices,
            },
        ));
    }
    if lessons.len() != count {
        return Err(LearningFileError::Damaged);
    }
    Ok(Parsed { clock, lessons })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lesson(surface: &str, weight: i32, used: u32, word: bool) -> Lesson {
        Lesson {
            surface: surface.to_string(),
            weight,
            used,
            word,
            class: None,
            choices: CHOICES_OF_OLD_LESSONS,
        }
    }

    /// The classes of a dictionary whose `classes=` line is `table`.
    fn classes(table: &str) -> Option<Classes<'_>> {
        Some(Classes { table, count: 100 })
    }

    #[test]
    fn steps_reach_the_margin() {
        let params = LearningParams::default();
        // Lost by 300 over two words: each moves by (300 + 500) / 2.
        assert_eq!(step_size(300, 2, &params), 400);
        // Rounded up.
        assert_eq!(step_size(300, 3, &params), 267);
        // A text that was not behind still gets its margin.
        assert_eq!(step_size(-50, 1, &params), 500);
        assert_eq!(step_size(1_000_000, 1, &params), params.max_step);
        assert_eq!(step_size(i32::MAX, 1, &params), params.max_step);
        assert_eq!(step_size(100, 0, &params), 0);
    }

    #[test]
    fn lessons_fade_with_disuse() {
        let params = LearningParams::default();
        let h = params.half_life;
        let l = lesson("時", 1000, 100, false);
        assert_eq!(l.effective(100, h), 1000);
        assert_eq!(l.effective(50, h), 1000, "a clock behind the lesson");
        assert_eq!(l.effective(100 + h, h), 500);
        assert_eq!(l.effective(100 + 2 * h, h), 250);
        assert_eq!(lesson("時", -1000, 0, false).effective(h, h), -500);
        assert!(!l.is_spent(100 + 4 * h, &params));
        assert!(l.is_spent(100 + 5 * h, &params));
        // A learned word stays for four half-lives of disuse.
        let w = lesson("ツバメ", 0, 0, true);
        assert!(!w.is_spent(4 * h, &params));
        assert!(w.is_spent(4 * h + 1, &params));
        assert_eq!(
            l.effective(u32::MAX, 0),
            1000,
            "no fading without a half-life"
        );
    }

    #[test]
    fn files_round_trip() {
        let params = LearningParams::default();
        let lessons = [
            ("とき", lesson("とき", -450, 7, false)),
            ("とき", lesson("時", 450, 7, false)),
            ("つばめ", lesson("ツバメ", -1200, 9, true)),
        ];
        // No class to keep: version 1, whatever the dictionary.
        let text = write_file(12, lessons.iter().map(|(r, l)| (*r, l)), Some("ab12"));
        assert!(text.starts_with("#tsubame-learning\t1\n#clock\t12\nとき\tとき\t-450\t7\t-\n"));
        let parsed = parse_file(&text, &params, classes("ab12")).unwrap();
        assert_eq!(parsed.clock, 12);
        assert_eq!(parsed.lessons.len(), 3);
        for ((reading, lesson), (r, l)) in parsed.lessons.iter().zip(&lessons) {
            assert_eq!((reading.as_str(), lesson), (*r, l));
        }
        let empty = write_file(0, std::iter::empty(), None);
        assert!(
            parse_file(&empty, &params, None)
                .unwrap()
                .lessons
                .is_empty()
        );
    }

    #[test]
    fn learned_words_keep_their_class_with_the_same_dictionary() {
        let params = LearningParams::default();
        let mut word = lesson("川", -300, 9, true);
        word.class = Some((12, 13));
        let lessons = [
            ("がわ", word.clone()),
            ("つばめ", lesson("ツバメ", -1200, 9, true)),
            ("とき", lesson("時", 450, 7, false)),
        ];
        let text = write_file(12, lessons.iter().map(|(r, l)| (*r, l)), Some("ab12"));
        assert!(text.starts_with(
            "#tsubame-learning\t2\n#clock\t12\n#classes\tab12\n\
             がわ\t川\t-300\t9\tw\t12,13\nつばめ\tツバメ\t-1200\t9\tw\t-\n"
        ));
        let parsed = parse_file(&text, &params, classes("ab12")).unwrap();
        for ((reading, lesson), (r, l)) in parsed.lessons.iter().zip(&lessons) {
            assert_eq!((reading.as_str(), lesson), (*r, l));
        }

        // Another dictionary's classes, ids it does not have, a dictionary
        // that does not say: the words are kept, without their class.
        let without = |parsed: Parsed| parsed.lessons[0].1.class;
        assert_eq!(
            without(parse_file(&text, &params, classes("cd34")).unwrap()),
            None
        );
        let few = Some(Classes {
            table: "ab12",
            count: 13,
        });
        assert_eq!(without(parse_file(&text, &params, few).unwrap()), None);
        assert_eq!(without(parse_file(&text, &params, None).unwrap()), None);
        assert_eq!(
            parse_file(&text, &params, None).unwrap().lessons.len(),
            3,
            "nothing else is lost"
        );

        // A dictionary that cannot name its classes: version 1, and the
        // classes are not written.
        let text = write_file(12, lessons.iter().map(|(r, l)| (*r, l)), None);
        assert!(text.starts_with("#tsubame-learning\t1\n"));
        let parsed = parse_file(&text, &params, classes("ab12")).unwrap();
        assert_eq!(parsed.lessons[0].1.class, None);
    }

    #[test]
    fn damaged_files_are_refused_whole() {
        let params = LearningParams::default();
        let mut word = lesson("川", -300, 9, true);
        word.class = Some((12, 13));
        let lessons = [
            ("とき", lesson("とき", -450, 7, false)),
            ("とき", lesson("時", 450, 7, false)),
            ("がわ", word),
        ];
        for table in [None, Some("ab12")] {
            let text = write_file(12, lessons.iter().map(|(r, l)| (*r, l)), table);
            let classes = table.and_then(classes);
            assert!(parse_file(&text, &params, classes).is_ok());

            // Every way of cutting the file short.
            for cut in 0..text.len() {
                if !text.is_char_boundary(cut) {
                    continue;
                }
                assert!(
                    parse_file(&text[..cut], &params, classes).is_err(),
                    "cut at {cut}"
                );
            }
            // A changed byte anywhere.
            for at in 0..text.len() {
                let mut bytes = text.clone().into_bytes();
                bytes[at] ^= 0x01;
                if let Ok(changed) = String::from_utf8(bytes) {
                    assert!(parse_file(&changed, &params, classes).is_err(), "byte {at}");
                }
            }
        }
        assert_eq!(
            parse_file("", &params, None).err(),
            Some(LearningFileError::NotALearningFile)
        );
        assert_eq!(
            parse_file("#tsubame-learning\t4\n", &params, None).err(),
            Some(LearningFileError::NotALearningFile)
        );
        // Lines that are well-formed text but not lessons, under a valid end
        // marker.
        let with_body = |head: &str, body: &str| {
            let mut text = format!("{head}{body}");
            let checksum = crate::dict::fnv1a64(text.as_bytes());
            let count = body.lines().count();
            text.push_str(&format!("#end\t{count}\t{checksum:016x}\n"));
            text
        };
        let v1 = |body: &str| with_body(&format!("{HEADER}\n#clock\t5\n"), body);
        let v2 = |body: &str| with_body(&format!("{HEADER_2}\n#clock\t5\n#classes\tab12\n"), body);
        let parse = |text: &str| parse_file(text, &params, classes("ab12"));
        assert!(parse(&v1("とき\t時\t10\t5\t-\n")).is_ok());
        assert!(parse(&v2("とき\t時\t10\t5\t-\t-\nがわ\t川\t10\t5\tw\t1,2\n")).is_ok());
        for body in [
            "とき\t時\t10\t5\n",        // too few fields
            "とき\t時\t10\t5\t-\tx\n",  // too many
            "とき\t時\tten\t5\t-\n",    // not a number
            "とき\t時\t10\t6\t-\n",     // used after the clock
            "とき\t時\t10\t5\tW\n",     // unknown flag
            "\t時\t10\t5\t-\n",         // empty reading
            "とき\t時\t999999\t5\t-\n", // beyond the largest weight
            "とき\t時\t-2147483648\t5\t-\n",
        ] {
            assert_eq!(
                parse(&v1(body)).err(),
                Some(LearningFileError::InvalidLine),
                "{body:?}"
            );
        }
        for body in [
            "とき\t時\t10\t5\t-\n",          // no class field
            "とき\t時\t10\t5\t-\t-\tx\n",    // too many
            "とき\t時\t10\t5\t-\t1,2\n",     // a class on a lesson that is no word
            "がわ\t川\t10\t5\tw\t1\n",       // one id
            "がわ\t川\t10\t5\tw\t1,x\n",     // not a number
            "がわ\t川\t10\t5\tw\t1,70000\n", // not a class id at all
        ] {
            assert_eq!(
                parse(&v2(body)).err(),
                Some(LearningFileError::InvalidLine),
                "{body:?}"
            );
        }
        // Version 2 without the line naming the classes.
        let text = with_body(
            &format!("{HEADER_2}\n#clock\t5\n"),
            "とき\t時\t10\t5\t-\t-\n",
        );
        assert_eq!(parse(&text).err(), Some(LearningFileError::InvalidLine));
        let long = "あ".repeat(MAX_LESSON_BYTES / 3 + 1);
        assert!(parse(&v1(&format!("{long}\t時\t10\t5\t-\n"))).is_err());
    }
}
