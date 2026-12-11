//! Candidate rewriting: the stage after the lattice search that adds the
//! candidates a dictionary cannot hold.
//!
//! A dictionary lists words. It cannot list every number in every way of
//! writing it, today's date, or the answer to `1+1=`; and a symbol such as
//! `→` listed as a word for `やじるし` would compete with `矢印` on cost in
//! every sentence. This stage produces those candidates from the reading and
//! from what the search found, and decides where in the list they go.
//!
//! # What is offered
//!
//! | Kind | Trigger | Example |
//! | --- | --- | --- |
//! | [`Kind::Number`] | a candidate that writes a number | `100円` → `１００円`, `百円` |
//! | [`Kind::Calculation`] | an expression ending in `=` | `1+1=` → `2` |
//! | [`Kind::Postal`] | a postal code, with its hyphen or as seven digits | `100-0001` → `東京都千代田区千代田` |
//! | [`Kind::Date`] | a reading that stands for a date or time | `きょう` → `2026/12/10` |
//! | [`Kind::Era`] | a year, Western or by era | `へいせい20ねん` → `2008年` |
//! | [`Kind::Symbol`] | the reading of a symbol | `やじるし` → `→` |
//! | [`Kind::Emoticon`] | `かお`, `かおもじ`, or a reading from the data | `(^_^)` |
//! | [`Kind::Emoji`] | a reading from the data | `ねこ` → `🐱` |
//! | [`Kind::Kanji`] | a reading of a kanji in the data | `かん` → `汗`, `乾` |
//!
//! `docs/special-conversions.md` lists every trigger.
//!
//! # Where the candidates go
//!
//! The search's candidates are the *ordinary* ones. The rules, each of which
//! has a test in `convert/tests_rewrite.rs`:
//!
//! 1. **The first candidate is the search's first candidate.** Rewriting
//!    never changes what is shown without the user asking for a list.
//! 2. **Ordinary candidates keep their order.** A special candidate is put
//!    between two of them; none is removed, and none overtakes another.
//! 3. **A text is listed once**, at the earlier of the places it would have.
//! 4. **Number forms follow the candidate they are forms of.** They are
//!    made for the first of the top [`NUMBER_REACH`] ordinary candidates in
//!    which every phrase (文節) has a number: `100えん`, `3じ15ふん`,
//!    `2026ねん12がつ10にち`. The everyday forms (`１００円`, `百円`) come
//!    directly after that candidate and the others (`一〇〇円`, `壱百円`)
//!    after the first [`FLOOR`] ordinary candidates; several numbers are
//!    written alike. A longer conversion gets none: its candidates are
//!    whole sentences, of which a form of one number would push another
//!    reading of the sentence out of sight. There each phrase has its own
//!    list ([`Session::phrase_candidates`](crate::Session::phrase_candidates)),
//!    and the forms of its number are in it.
//! 5. **Everything else is triggered by the whole reading** (or the whole
//!    phrase), apart from the particles that end it: `きょうは` offers
//!    `2026/12/10は`, and `きょうはあめ` offers no date.
//! 6. **Such candidates come after the ordinary ones that are words for the
//!    same reading**, up to [`FLOOR`] of them: `きょう` gives `今日` and two
//!    more words before the first date, `やじるし` gives `矢印` and then
//!    `→`, because the next ordinary candidate there is no longer a word but
//!    a guess at a phrase. A calculation or a postal address comes directly
//!    after the first candidate; the address of seven digits without a
//!    hyphen (`1000001`) comes after the number's common forms instead. Emoji come after [`EMOJI_FLOOR`] ordinary
//!    candidates, because their readings are everyday words (`ねこ`).
//! 7. **At most [`PROMOTED`] candidates of one kind stand at the kind's
//!    place.** A reading with more (`きごう`, `かおもじ`, a postal code that
//!    covers many towns) has the others after the last ordinary candidate,
//!    where they can be reached and are in nobody's way.
//! 8. **The user's own data comes first.** A user-dictionary word is an
//!    ordinary candidate and ranks by cost (rule 10 moves it up when it is
//!    the whole of what was typed), and a word the user suppressed is not
//!    offered by this stage either. A form of a
//!    number that the user chose becomes a learned word, which the search
//!    then finds and ranks by itself. A symbol, 顔文字 or emoji that the
//!    user chose for a reading comes directly after the first candidate for
//!    that reading from then on (see [`Kind::lesson`]).
//! 9. **Single kanji come after the words.** The kanji of the reading
//!    that the list does not have yet follow the ordinary candidates that
//!    are words for the reading, and those within [`KANJI_MARGIN`] of the
//!    first candidate's cost; they go before the first ordinary candidate
//!    that is neither (a guess at a phrase far behind the first, `家ん` for
//!    `かん`). All of them stand there, in the order of the data, which
//!    puts the common kanji first; rule 7 does not limit them, since the
//!    whole list is what a user looks for there.
//! 10. **A registered word comes second.** An ordinary candidate that is one
//!     of the user's registered words, or a form of one, over the start of
//!     the reading, followed by nothing but particles and auxiliaries
//!     (`映え|ない`, `乞う|た`, `木多|に`), is put directly after the first
//!     candidate, as Mozc's `UserDictionaryRewriter` puts user-dictionary
//!     candidates; several keep their order. The first candidate stays the
//!     search's (rule 1), and a registered word inside a longer reading
//!     moves nothing (`えきにいった` is not about `逝っ`). The session also
//!     searches for such a candidate when the search's best few do not
//!     include it (`乞うた` for `こうた`; see
//!     [`Session::candidates`](crate::Session::candidates)).
//!
//! # Committing a special candidate
//!
//! A special candidate is not a path through the lattice, so a commit of its
//! text would not be recognised. For that, the stage turns the
//! reading into *special words*: lattice words that only a search for a given
//! text may use (`ExtraWord::special` in the lattice). The unconstrained
//! search never sees them, which is what keeps rule 1.
//!
//! What such a commit teaches depends on the kind: see [`Kind::lesson`].

pub mod calc;
pub mod date;
pub mod number;
pub mod symbol;

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use crate::dict::Dictionary;
use crate::user::UserData;
use date::Clock;
use number::{Number, Setting, Style};

/// What kind of special conversion a candidate or word is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Number,
    Calculation,
    Postal,
    Date,
    Era,
    Symbol,
    Emoticon,
    Emoji,
    /// A single kanji (or a kanji with its kana ending, `恵み`) read that
    /// way, from a table of the readings of kanji.
    Kanji,
}

/// What committing a special candidate teaches the converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lesson {
    /// The word: from then on the search finds it by itself, in any
    /// sentence, and ranks it by what the user's choices have taught.
    Word,
    /// That the user likes this candidate for this reading: it moves up in
    /// the list, and stays out of the search.
    Preference,
    /// Nothing.
    Nothing,
}

impl Kind {
    /// What choosing such a candidate teaches.
    ///
    /// A form of a number is learned as a word: somebody who writes `２０２６`
    /// wants it in every sentence. A symbol, a 顔文字 or an emoji is
    /// remembered as a preference for its reading only: as a word, `🐱`
    /// chosen once for `ねこ` would turn up in `猫がいる`. So is a single
    /// kanji: learned as a word, `田` chosen for `だ` in a name turned
    /// `スタートだ` into `スタート田` in the learning benchmark. A date, the answer
    /// to a calculation and an address teach nothing: the first two would be
    /// wrong tomorrow, and the last would write an address into the learning
    /// file.
    pub fn lesson(self) -> Lesson {
        match self {
            Kind::Number | Kind::Era => Lesson::Word,
            Kind::Symbol | Kind::Emoticon | Kind::Emoji | Kind::Kanji => Lesson::Preference,
            Kind::Calculation | Kind::Postal | Kind::Date => Lesson::Nothing,
        }
    }

    /// The kind stored under `code` in a dictionary's table of special
    /// entries.
    pub fn from_code(code: u8) -> Option<Kind> {
        Some(match code {
            1 => Kind::Symbol,
            2 => Kind::Emoticon,
            3 => Kind::Emoji,
            4 => Kind::Kanji,
            _ => return None,
        })
    }

    /// The code under which a dictionary stores entries of this kind, for
    /// the kinds that come from data.
    pub fn code(self) -> Option<u8> {
        match self {
            Kind::Symbol => Some(1),
            Kind::Emoticon => Some(2),
            Kind::Emoji => Some(3),
            Kind::Kanji => Some(4),
            _ => None,
        }
    }
}

/// Ordinary candidates that come before the first special one, at most
/// (rule 6), and before number forms in a sentence (rule 4).
pub const FLOOR: usize = 3;
/// Ordinary candidates that come before the first emoji, if there are that
/// many.
pub const EMOJI_FLOOR: usize = 6;
/// Number forms are made for a candidate among the first this many.
pub const NUMBER_REACH: usize = 3;
/// Ordinary candidates the rules look at; a list is built from at least
/// this many so that it does not depend on how many were asked for.
pub(crate) const LOOKAHEAD: usize = EMOJI_FLOOR + 1;
/// Special candidates of one kind that are put at the kind's place in the
/// list; the others follow the last ordinary candidate (rule 7).
pub const PROMOTED: usize = 8;
/// Special candidates of one kind offered for one reading, at most.
const MAX_PER_KIND: usize = 512;
/// Ordinary candidates whose cost is at most this much above the first
/// one's come before the single kanji, whether they are words or not
/// (`来た` for `きた`). 5,000 cost units are a factor of about 20,000 in
/// probability. Mozc drops candidates behind the first by more than about
/// 6,900 altogether.
pub const KANJI_MARGIN: i32 = 5000;
/// A number of more digits than this is not learned as a word: it is more
/// likely a telephone or account number than a number somebody writes twice.
pub const MAX_LEARNED_DIGITS: usize = 8;

/// 顔文字 that need no data file.
const EMOTICONS: &[&str] = &[
    "(^_^)",
    "(^o^)",
    "(^_^;)",
    "(T_T)",
    "(>_<)",
    "m(_ _)m",
    "(´・ω・｀)",
    "＼(^o^)／",
    "(*^_^*)",
    "(-_-)",
    "(@_@)",
    "orz",
];

static DEFAULT_CLOCK: OnceLock<Arc<dyn Clock>> = OnceLock::new();

/// Sets the clock that sessions use unless they are given one of their own.
/// A program that hosts the engine calls this once at start-up; the engine
/// itself has no way to tell the time. Returns false if a clock was already
/// set (the first one stays).
pub fn set_default_clock(clock: Arc<dyn Clock>) -> bool {
    DEFAULT_CLOCK.set(clock).is_ok()
}

/// The settings of the stage for one session.
#[derive(Debug, Clone, Default)]
pub struct Rewriter {
    /// The session's own clock, if it has one.
    clock: Option<Arc<dyn Clock>>,
    off: bool,
}

/// A candidate of the kinds that the whole reading triggers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Special {
    pub kind: Kind,
    pub text: String,
}

/// A word of an ordinary candidate, as far as the stage needs to know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Piece {
    /// The characters of the reading the word covers.
    pub start: usize,
    pub end: usize,
    pub surface: String,
    /// Its class is a number's (名詞,数).
    pub number: bool,
    /// A particle or an auxiliary.
    pub function: bool,
    /// A word of the system dictionary or of the user's.
    pub listed: bool,
    /// One of the user's registered words or a form of one (whichever
    /// dictionary the search took it from), not a learned word.
    pub registered: bool,
    /// A phrase (文節) starts with this word, the first one aside.
    pub starts_phrase: bool,
}

/// An ordinary candidate, as the stage sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    pub cost: i32,
    pub pieces: Vec<Piece>,
}

impl Draft {
    pub fn text(&self) -> String {
        self.pieces.iter().map(|p| p.surface.as_str()).collect()
    }
}

/// A candidate of the finished list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    pub text: String,
    pub cost: i32,
    /// The words of the candidate: (start, end, surface, known).
    pub words: Vec<(usize, usize, String, bool)>,
    /// `None` for an ordinary candidate.
    pub kind: Option<Kind>,
}

/// A word that spells a special candidate over a stretch of the reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpecialWord {
    pub start: usize,
    pub end: usize,
    pub surface: String,
    pub kind: Kind,
    /// What choosing it teaches.
    pub lesson: Lesson,
}

/// What the stage is given besides the candidates.
pub(crate) struct Scene<'a> {
    pub dict: &'a Dictionary,
    /// The whole reading.
    pub chars: &'a [char],
    /// The user's data, for the words they have suppressed.
    pub user: Option<&'a UserData>,
}

impl Scene<'_> {
    /// Whether the user has suppressed this spelling of this reading.
    fn suppressed(&self, reading: &str, surface: &str) -> bool {
        self.user
            .is_some_and(|user| user.suppresses(reading, surface))
    }

    /// The spellings of this reading that the user has chosen before, with
    /// how strongly (negative, the stronger the lower).
    fn preferred(&self, reading: &str) -> Vec<(String, i32)> {
        self.user
            .map_or_else(Vec::new, |user| user.preferred(reading))
    }
}

/// A number in an ordinary candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    /// The pieces the number replaces: `from..to`, and for a word that
    /// writes a number and its counter in one (`六年`) that word too.
    from: usize,
    to: usize,
    /// The characters of the reading that spell the number (and, for a
    /// native reading, its counter).
    start: usize,
    end: usize,
    number: Number,
    /// The counter of a native reading (`日` of `とおか`), which is part of
    /// the word.
    counter: &'static str,
    /// What is left of a word that writes a number and its counter in one:
    /// where its reading ends, and its text.
    rest: Option<(usize, String)>,
    typed: bool,
}

/// Whether `chars` reads as `number`: typed digits, or kana that spell it.
fn reads_as(chars: &[char], number: &Number) -> Option<bool> {
    if chars.is_empty() {
        return None;
    }
    if number::ascii_digit(chars[0]).is_some() {
        let runs = number::digit_runs(chars);
        let whole = runs.len() == 1 && runs[0].0 == 0 && runs[0].1 == chars.len();
        return (whole && runs[0].2 == *number).then_some(true);
    }
    number::spelled(chars).contains(number).then_some(false)
}

/// The leading characters of `text` that belong to a number, in bytes.
fn numeral_prefix(text: &str) -> usize {
    text.char_indices()
        .find(|&(_, c)| !number::is_numeral(c))
        .map_or(text.len(), |(at, _)| at)
}

impl Rewriter {
    /// A stage that offers nothing: lists are the search's own.
    pub fn off() -> Rewriter {
        Rewriter {
            clock: None,
            off: true,
        }
    }

    /// A stage that tells the time by `clock` instead of the default clock.
    pub fn with_clock(clock: Arc<dyn Clock>) -> Rewriter {
        Rewriter {
            clock: Some(clock),
            off: false,
        }
    }

    /// Whether the stage does anything.
    pub fn is_on(&self) -> bool {
        !self.off
    }

    fn now(&self) -> Option<date::DateTime> {
        self.clock
            .as_ref()
            .or_else(|| DEFAULT_CLOCK.get())
            .and_then(|clock| clock.now())
    }

    /// The candidates that `reading`, taken as a whole, triggers, in the
    /// order they are offered. Numbers are not among them: those come from
    /// candidates, not from the reading alone.
    pub fn specials(&self, dict: &Dictionary, reading: &str) -> Vec<Special> {
        self.specials_where(dict, reading, |_| true)
    }

    /// The candidates of [`Rewriter::specials`] whose text `keep` accepts,
    /// in the same order. What `keep` refuses is passed over before
    /// anything else is done with it, which matters for a reading with
    /// hundreds of kanji; so the limit of [`MAX_PER_KIND`] counts only what
    /// was kept, and with a `keep` that refuses some texts a kind with more
    /// than that many for one reading could yield one that
    /// [`Rewriter::specials`] would have cut. (No reading has that many in
    /// the default dictionary: at most about 450, the 顔文字 of `かおもじ`.)
    fn specials_where(
        &self,
        dict: &Dictionary,
        reading: &str,
        keep: impl Fn(&str) -> bool,
    ) -> Vec<Special> {
        let mut out: Vec<Special> = Vec::new();
        if self.off || reading.is_empty() {
            return out;
        }
        // The texts that are made here rather than read from a table.
        let mut made: Vec<(Kind, Vec<String>)> = Vec::new();
        if calc::looks_like_expression(reading)
            && let Some(value) = calc::evaluate(reading)
        {
            let expression = calc::normalized(reading);
            made.push((
                Kind::Calculation,
                vec![value.clone(), format!("{expression}{value}")],
            ));
        }
        if let Some(code) = postal_code(reading).or_else(|| bare_postal_code(reading)) {
            // The addresses, then each with its code in front.
            let addresses = dict.postal_addresses(code);
            let mut texts = addresses.clone();
            texts.extend(
                addresses.iter().map(|address| {
                    format!("〒{:03}-{:04} {address}", code / 10_000, code % 10_000)
                }),
            );
            made.push((Kind::Postal, texts));
        }
        if let Some(trigger) = date::trigger(reading)
            && let Some(now) = self.now()
        {
            made.push((Kind::Date, date::texts(trigger, now)));
        }
        made.push((Kind::Era, era_texts(reading)));

        let from_data = dict.special_entries_in_place(reading);
        let of_kind = |kind: Kind| {
            from_data
                .iter()
                .filter(move |(k, _)| *k == kind)
                .map(|(_, text)| *text)
        };
        let mut seen: HashSet<&str> = HashSet::new();
        for (kind, texts) in &made {
            let mut texts = texts.iter().map(String::as_str);
            add_specials(&mut out, &mut seen, reading, &keep, *kind, &mut texts);
        }
        let mut symbols = symbol::symbols(reading)
            .iter()
            .copied()
            .chain(of_kind(Kind::Symbol));
        add_specials(
            &mut out,
            &mut seen,
            reading,
            &keep,
            Kind::Symbol,
            &mut symbols,
        );
        let everyday: &[&str] = if matches!(reading, "かお" | "かおもじ") {
            EMOTICONS
        } else {
            &[]
        };
        let mut emoticons = of_kind(Kind::Emoticon).chain(everyday.iter().copied());
        add_specials(
            &mut out,
            &mut seen,
            reading,
            &keep,
            Kind::Emoticon,
            &mut emoticons,
        );
        for kind in [Kind::Emoji, Kind::Kanji] {
            add_specials(
                &mut out,
                &mut seen,
                reading,
                &keep,
                kind,
                &mut of_kind(kind),
            );
        }
        out
    }

    /// The numbers that `draft` writes, or `None` if it writes one in a way
    /// this stage cannot follow (the candidate is then left alone).
    fn runs(scene: &Scene<'_>, draft: &Draft) -> Option<Vec<Run>> {
        let pieces = &draft.pieces;
        // A dictionary lists some numbers as plain nouns too (`三百`), and
        // the search may have preferred that entry: a word that is numerals
        // from end to end and is read as the number it writes is a number
        // whatever its class.
        let spelled_out = |piece: &Piece| {
            numeral_prefix(&piece.surface) == piece.surface.len()
                && number::written(&piece.surface).is_some_and(|number| {
                    reads_as(&scene.chars[piece.start..piece.end], &number).is_some()
                })
        };
        let eligible = |piece: &Piece| {
            piece.surface.chars().next().is_some_and(|c| {
                number::ascii_digit(c).is_some()
                    || (number::is_numeral(c) && (piece.number || spelled_out(piece)))
            })
        };
        // A number typed with its separators (`1,234`, `3.14`) is one
        // number, though the search passes it through piece by piece.
        let typed = number::digit_runs(scene.chars);
        let passed = |piece: &Piece| {
            piece.surface.chars().all(|c| {
                number::ascii_digit(c).is_some()
                    || matches!(c, ',' | '、' | '，' | '.' | '。' | '．')
            })
        };
        let mut runs = Vec::new();
        let mut i = 0;
        while i < pieces.len() {
            let piece = &pieces[i];
            // A word that is a number and its counter, read the old way:
            // `二人` for `ふたり`, `十日` for `とおか`.
            if piece.listed
                && let Some((number, counter)) =
                    number::native(&scene.chars[piece.start..piece.end])
                && [Style::Kanji, Style::Half, Style::Full]
                    .iter()
                    .any(|&style| {
                        number
                            .write(style)
                            .is_some_and(|form| piece.surface == format!("{form}{counter}"))
                    })
            {
                runs.push(Run {
                    from: i,
                    to: i,
                    start: piece.start,
                    end: piece.end,
                    number,
                    counter,
                    rest: None,
                    typed: false,
                });
                i += 1;
                continue;
            }
            if !eligible(piece) {
                i += 1;
                continue;
            }
            if let Some((start, end, number)) = typed.iter().find(|run| run.0 == piece.start)
                && let Some(last) = (i..pieces.len()).find(|&j| pieces[j].end == *end)
                && pieces[i..=last].iter().all(passed)
            {
                runs.push(Run {
                    from: i,
                    to: last + 1,
                    start: *start,
                    end: *end,
                    number: number.clone(),
                    counter: "",
                    rest: None,
                    typed: true,
                });
                i = last + 1;
                continue;
            }
            // Whole words that are numerals, as far as they go.
            let mut text = String::new();
            let mut j = i;
            while j < pieces.len()
                && eligible(&pieces[j])
                && numeral_prefix(&pieces[j].surface) == pieces[j].surface.len()
            {
                text.push_str(&pieces[j].surface);
                j += 1;
            }
            let start = pieces[i].start;
            // A word that goes on after its numeral: `六年`, `12月`, `10日`.
            let fused = pieces.get(j).filter(|piece| eligible(piece));
            let Some(fused) = fused else {
                let end = pieces[j - 1].end;
                let number = number::written(&text)?;
                let typed = reads_as(&scene.chars[start..end], &number)?;
                runs.push(Run {
                    from: i,
                    to: j,
                    start,
                    end,
                    number,
                    counter: "",
                    rest: None,
                    typed,
                });
                i = j;
                continue;
            };
            let cut = numeral_prefix(&fused.surface);
            let (prefix, rest) = fused.surface.split_at(cut);
            text.push_str(prefix);
            let number = number::written(&text)?;
            // Where the reading of the numeral ends inside the word: the
            // reading up to there spells the number, and what follows is a
            // dictionary word for the rest of the text.
            let split = (fused.start + 1..fused.end).find(|&at| {
                reads_as(&scene.chars[start..at], &number).is_some() && {
                    let reading: String = scene.chars[at..fused.end].iter().collect();
                    scene
                        .dict
                        .lookup(&reading)
                        .any(|id| scene.dict.surface(id) == rest)
                }
            });
            if let Some(at) = split {
                let typed = reads_as(&scene.chars[start..at], &number)?;
                runs.push(Run {
                    from: i,
                    to: j,
                    start,
                    end: at,
                    number,
                    counter: "",
                    rest: Some((fused.end, rest.to_string())),
                    typed,
                });
            } else {
                // `10日` read `とおか`: the word is the number and its
                // counter, and only as a whole.
                let (native, counter) = number::native(&scene.chars[fused.start..fused.end])?;
                if j != i || native != number || counter != rest {
                    return None;
                }
                runs.push(Run {
                    from: i,
                    to: j,
                    start,
                    end: fused.end,
                    number,
                    counter,
                    rest: None,
                    typed: false,
                });
            }
            i = j + 1;
        }
        Some(runs)
    }

    /// The other forms of the numbers in `draft`, as candidates, in the
    /// order they are offered, each with whether it is an everyday form.
    ///
    /// Empty unless every phrase (文節) of the candidate has a number: a
    /// number passed through piece by piece (`1、234`) counts as one phrase.
    fn number_forms(scene: &Scene<'_>, draft: &Draft) -> Vec<(Offer, bool)> {
        let Some(runs) = Self::runs(scene, draft) else {
            return Vec::new();
        };
        let Some(first) = runs.first() else {
            return Vec::new();
        };
        let pieces = &draft.pieces;
        // The pieces a run stands for: its numerals, and the word that
        // holds its counter if it is part of one.
        let covers = |run: &Run, index: usize| {
            let fused = run.rest.is_some() || !run.counter.is_empty();
            (run.from..run.to + usize::from(fused)).contains(&index)
        };
        let mut numbered = false;
        for (index, piece) in pieces.iter().enumerate() {
            let inside = runs
                .iter()
                .any(|run| run.from < index && covers(run, index));
            if index > 0 && piece.starts_phrase && !inside {
                if !numbered {
                    return Vec::new();
                }
                numbered = false;
            }
            numbered |= runs.iter().any(|run| covers(run, index));
        }
        if !numbered {
            return Vec::new();
        }

        let text = draft.text();
        // What follows a number decides which forms make sense.
        let after = |run: &Run| -> String {
            match &run.rest {
                Some((_, rest)) => rest.clone(),
                None if !run.counter.is_empty() => run.counter.to_string(),
                None => pieces
                    .get(run.to)
                    .map_or(String::new(), |p| p.surface.clone()),
            }
        };
        let year = |run: &Run| after(run).starts_with('年');
        let setting = Setting {
            alone: runs.len() == 1
                && first.from == 0
                && first.rest.is_none()
                && first.counter.is_empty()
                && first.to == pieces.len(),
            year: year(first),
            money: after(first).starts_with('円'),
            typed: first.typed,
        };
        let styles: &[Style] = if runs.len() == 1 {
            setting.styles()
        } else {
            // Several numbers are written alike: all in digits of one
            // width, or all in kanji.
            &[Style::Half, Style::Full, Style::Kanji]
        };

        let mut offers: Vec<(Offer, bool)> = Vec::new();
        for &style in styles {
            let mut words = Vec::new();
            let mut written = true;
            let mut at = 0;
            for run in &runs {
                for piece in &pieces[at..run.from] {
                    words.push((piece.start, piece.end, piece.surface.clone(), piece.listed));
                }
                // Among several numbers, a year in kanji is `二〇二六`.
                let style = match style {
                    Style::Kanji if runs.len() > 1 && year(run) => Style::Positional,
                    style => style,
                };
                let Some(mut form) = run.number.write(style) else {
                    written = false;
                    break;
                };
                form.push_str(run.counter);
                if scene.suppressed(&collect(&scene.chars[run.start..run.end]), &form) {
                    written = false;
                    break;
                }
                words.push((run.start, run.end, form, true));
                at = run.to;
                if let Some((end, rest)) = &run.rest {
                    words.push((run.end, *end, rest.clone(), true));
                    at += 1;
                } else if !run.counter.is_empty() {
                    at += 1;
                }
            }
            if !written {
                continue;
            }
            for piece in &pieces[at..] {
                words.push((piece.start, piece.end, piece.surface.clone(), piece.listed));
            }
            let new: String = words.iter().map(|w| w.2.as_str()).collect();
            if new != text && offers.iter().all(|(o, _)| o.text != new) {
                let offer = Offer {
                    text: new,
                    cost: draft.cost,
                    words,
                    kind: Some(Kind::Number),
                };
                offers.push((offer, runs.len() > 1 || setting.is_common(style)));
            }
        }
        offers
    }

    /// The finished list for the stretch `start..end` of the reading: the
    /// ordinary candidates `drafts` (best first, distinct texts) with the
    /// special ones put in by the rules of this module, at most `n` long.
    pub(crate) fn list(
        &self,
        scene: &Scene<'_>,
        drafts: &[Draft],
        (start, end): (usize, usize),
        n: usize,
    ) -> Vec<Offer> {
        let ordinary = |draft: &Draft| Offer {
            text: draft.text(),
            cost: draft.cost,
            words: draft
                .pieces
                .iter()
                .map(|p| (p.start, p.end, p.surface.clone(), p.listed))
                .collect(),
            kind: None,
        };
        let Some(top) = drafts.first().filter(|_| !self.off) else {
            return drafts.iter().take(n).map(ordinary).collect();
        };

        // (position, candidates): the candidates go before the ordinary
        // candidate at that index. Listed in the order they are put in at
        // one position.
        let mut insertions: Vec<(usize, Vec<Offer>)> = Vec::new();

        // The trigger: the whole stretch, or the stretch without the
        // particles that end the best candidate.
        let reading = collect(&scene.chars[start..end]);
        let mut specials = self.specials(scene.dict, &reading);
        let mut trigger_end = end;
        let mut tail: &[Piece] = &[];
        if specials.is_empty() {
            let head = top
                .pieces
                .iter()
                .rposition(|piece| !piece.function)
                .map_or(0, |last| last + 1);
            if head > 0 && head < top.pieces.len() {
                trigger_end = top.pieces[head].start;
                tail = &top.pieces[head..];
                specials = self.specials(scene.dict, &collect(&scene.chars[start..trigger_end]));
            }
        }
        let trigger = collect(&scene.chars[start..trigger_end]);
        specials.retain(|special| !scene.suppressed(&trigger, &special.text));

        // Rule 6: after the ordinary candidates that are words for the
        // trigger, FLOOR of them at most.
        let lead = drafts
            .iter()
            .take(FLOOR)
            .take_while(|draft| {
                draft.pieces.first().is_some_and(|piece| {
                    piece.listed && piece.start == start && piece.end == trigger_end
                })
            })
            .count();
        let floor = lead.clamp(1, FLOOR).min(drafts.len());
        let tail_text: String = tail.iter().map(|p| p.surface.as_str()).collect();
        let special_offer = |special: &Special, cost: i32| {
            let mut words = vec![(start, trigger_end, special.text.clone(), true)];
            words.extend(
                tail.iter()
                    .map(|p| (p.start, p.end, p.surface.clone(), p.listed)),
            );
            Offer {
                text: format!("{}{tail_text}", special.text),
                cost,
                words,
                kind: Some(special.kind),
            }
        };
        // Rule 7: what is over goes after the last ordinary candidate.
        let mut over: Vec<Offer> = Vec::new();
        let last_cost = drafts[drafts.len() - 1].cost;
        let mut of_kinds = |kinds: &[Kind], position: usize| -> (usize, Vec<Offer>) {
            let cost = drafts[position - 1].cost;
            let mut offers = Vec::new();
            for &kind in kinds {
                let mut of_kind = specials.iter().filter(|s| s.kind == kind);
                offers.extend(
                    of_kind
                        .by_ref()
                        .take(PROMOTED)
                        .map(|s| special_offer(s, cost)),
                );
                over.extend(of_kind.map(|s| special_offer(s, last_cost)));
            }
            (position, offers)
        };
        // An address for seven bare digits waits for the number's forms.
        let bare_code = bare_postal_code(&trigger).is_some();
        let at_once: &[Kind] = if bare_code {
            &[Kind::Calculation]
        } else {
            &[Kind::Calculation, Kind::Postal]
        };
        insertions.push(of_kinds(at_once, 1));
        insertions.push((1, registered_words(scene.chars, drafts, start, end)));

        // Rule 8: what the user chose before for this reading, the one
        // chosen most first.
        let preferred = scene.preferred(&trigger);
        let mut remembered: Vec<(i32, &Special)> = specials
            .iter()
            .filter(|special| special.kind.lesson() == Lesson::Preference)
            .filter_map(|special| {
                let (_, weight) = preferred.iter().find(|(text, _)| *text == special.text)?;
                Some((*weight, special))
            })
            .collect();
        remembered.sort_by_key(|&(weight, _)| weight);
        insertions.push((
            1,
            remembered
                .into_iter()
                .map(|(_, special)| special_offer(special, drafts[0].cost))
                .collect(),
        ));

        // Rule 4: number forms. Not of the numbers of a calculation: its
        // answer is what is wanted.
        let calculation = specials.iter().any(|s| s.kind == Kind::Calculation);
        let base = drafts
            .iter()
            .take(if calculation { 0 } else { NUMBER_REACH })
            .enumerate()
            .find_map(|(index, draft)| {
                let forms = Self::number_forms(scene, draft);
                (!forms.is_empty()).then_some((index, forms))
            });
        if let Some((index, forms)) = base {
            let below = (index + 1).max(FLOOR.min(drafts.len()));
            let (near, far): (Vec<_>, Vec<_>) = forms.into_iter().partition(|(_, common)| *common);
            let placed = |position: usize, forms: Vec<(Offer, bool)>| {
                let cost = drafts[position - 1].cost;
                let forms = forms
                    .into_iter()
                    .map(|(form, _)| Offer { cost, ..form })
                    .collect();
                (position, forms)
            };
            insertions.push(placed(index + 1, near));
            if bare_code {
                // The address of seven digits: after the common forms, before
                // the rare ones (`壱百万壱`, `0xF4241`).
                insertions.push(of_kinds(&[Kind::Postal], below));
            }
            insertions.push(placed(below, far));
        } else if bare_code {
            insertions.push(of_kinds(&[Kind::Postal], floor));
        }

        insertions.push(of_kinds(
            &[Kind::Date, Kind::Era, Kind::Symbol, Kind::Emoticon],
            floor,
        ));
        insertions.push(of_kinds(
            &[Kind::Emoji],
            floor.max(EMOJI_FLOOR.min(drafts.len())),
        ));
        // Rule 9: single kanji after the words and the near guesses. A word
        // here is one word for the trigger followed by the particles that
        // end the first candidate (`感は` for `かんは`, not `感派`).
        let is_word = |draft: &Draft| {
            draft.pieces.split_first().is_some_and(|(piece, rest)| {
                piece.listed
                    && piece.start == start
                    && piece.end == trigger_end
                    && rest
                        .iter()
                        .map(|p| p.surface.as_str())
                        .eq(tail.iter().map(|p| p.surface.as_str()))
            })
        };
        let kanji_at = (1..drafts.len())
            .find(|&index| {
                let draft = &drafts[index];
                !is_word(draft) && draft.cost > top.cost.saturating_add(KANJI_MARGIN)
            })
            .unwrap_or(drafts.len());
        let kanji_cost = drafts[kanji_at - 1].cost;
        insertions.push((
            kanji_at,
            specials
                .iter()
                .filter(|special| special.kind == Kind::Kanji)
                .map(|special| special_offer(special, kanji_cost))
                .collect(),
        ));
        insertions.push((drafts.len(), over));

        let mut out: Vec<Offer> = Vec::new();
        let push = |out: &mut Vec<Offer>, offer: Offer| {
            // Rule 3: a text is listed once, where it comes first.
            if out.len() < n && out.iter().all(|o| o.text != offer.text) {
                out.push(offer);
            }
        };
        for index in 0..=drafts.len() {
            for (position, offers) in &insertions {
                if *position == index {
                    for offer in offers {
                        push(&mut out, offer.clone());
                    }
                }
            }
            if let Some(draft) = drafts.get(index) {
                push(&mut out, ordinary(draft));
            }
            if out.len() >= n {
                break;
            }
        }
        out
    }

    /// The special words of the reading that `wanted` could be spelled with:
    /// those whose text occurs in it, and with `prefix`, also the numbers in
    /// digits that it may end in the middle of.
    ///
    /// This is what makes a special candidate a conversion of the reading:
    /// with these words in the lattice, a search for its text finds a path.
    pub(crate) fn words(&self, scene: &Scene<'_>, wanted: &str, prefix: bool) -> Vec<SpecialWord> {
        let mut out: Vec<SpecialWord> = Vec::new();
        if self.off || wanted.is_empty() {
            return out;
        }
        let chars = scene.chars;
        let wants = |form: &str| {
            wanted.contains(form)
                || (prefix
                    && form
                        .char_indices()
                        .skip(1)
                        .any(|(cut, _)| wanted.ends_with(&form[..cut])))
        };
        let mut add = |start: usize, end: usize, surface: String, kind: Kind, lesson: Lesson| {
            let reading = collect(&chars[start..end]);
            if !scene.suppressed(&reading, &surface)
                && !out
                    .iter()
                    .any(|w| (w.start, w.end, w.surface.as_str()) == (start, end, &surface))
            {
                out.push(SpecialWord {
                    start,
                    end,
                    surface,
                    kind,
                    lesson,
                });
            }
        };

        // Numbers, wherever the reading spells or types one.
        let has_numeral = wanted.chars().any(|c| !c.is_ascii() || c.is_ascii_digit());
        if has_numeral {
            let digits_only = [Style::Half, Style::Full];
            let styles: &[Style] = if prefix {
                &digits_only
            } else {
                number::ALL_STYLES
            };
            let mut spans = number::digit_runs(chars);
            spans.extend(number::spelled_spans(chars));
            for (start, end, number) in spans {
                let lesson = if number.digits.len() <= MAX_LEARNED_DIGITS {
                    Lesson::Word
                } else {
                    Lesson::Nothing
                };
                for &style in styles {
                    if let Some(form) = number.write(style).filter(|form| wants(form)) {
                        add(start, end, form, Kind::Number, lesson);
                    }
                }
            }
            if !prefix {
                for start in 0..chars.len() {
                    let longest = (chars.len() - start).min(number::MAX_NATIVE_CHARS);
                    for length in 2..=longest {
                        let Some((number, counter)) = number::native(&chars[start..start + length])
                        else {
                            continue;
                        };
                        for &style in number::ALL_STYLES {
                            let form = number.write(style).map(|form| format!("{form}{counter}"));
                            if let Some(form) = form.filter(|form| wants(form)) {
                                add(start, start + length, form, Kind::Number, Lesson::Word);
                            }
                        }
                    }
                }
            }
        }
        if prefix {
            return out;
        }

        // Everything a stretch of the reading triggers as a whole.
        let longest = self.longest_trigger(scene.dict);
        for start in 0..chars.len() {
            let mut reading = String::new();
            for (length, &c) in chars[start..].iter().enumerate() {
                if length >= longest {
                    break;
                }
                reading.push(c);
                let wanted_here = |text: &str| wanted.contains(text);
                for special in self.specials_where(scene.dict, &reading, wanted_here) {
                    let lesson = special.kind.lesson();
                    add(
                        start,
                        start + length + 1,
                        special.text,
                        special.kind,
                        lesson,
                    );
                }
            }
        }
        out
    }

    /// The longest reading, in characters, that can trigger anything.
    fn longest_trigger(&self, dict: &Dictionary) -> usize {
        calc::MAX_CHARS
            .max(date::MAX_TRIGGER_CHARS)
            .max(symbol::MAX_READING_CHARS)
            .max(MAX_ERA_CHARS)
            .max(dict.max_special_reading_chars())
    }
}

/// Adds the texts of one kind that `keep` accepts to `out`, for
/// [`Rewriter::specials_where`]: at most [`MAX_PER_KIND`] of them, each
/// text once over all kinds, never the reading itself.
fn add_specials<'t>(
    out: &mut Vec<Special>,
    seen: &mut HashSet<&'t str>,
    reading: &str,
    keep: &impl Fn(&str) -> bool,
    kind: Kind,
    texts: &mut dyn Iterator<Item = &'t str>,
) {
    let mut count = 0;
    for text in texts {
        if count == MAX_PER_KIND {
            break;
        }
        if !text.is_empty() && text != reading && keep(text) && seen.insert(text) {
            count += 1;
            out.push(Special {
                kind,
                text: text.to_string(),
            });
        }
    }
}

/// Rule 10: the ordinary candidates after the first that are one registered
/// word (or form of one) at `start`, followed by nothing but particles and
/// auxiliaries up to `end`, in their order, to stand directly after the
/// first candidate. Rule 3 then drops each from the place it had.
fn registered_words(chars: &[char], drafts: &[Draft], start: usize, end: usize) -> Vec<Offer> {
    drafts
        .iter()
        .skip(1)
        .filter(|draft| is_registered_word(chars, draft, start, end))
        .map(|draft| Offer {
            text: draft.text(),
            cost: draft.cost,
            words: draft
                .pieces
                .iter()
                .map(|p| (p.start, p.end, p.surface.clone(), p.listed))
                .collect(),
            kind: None,
        })
        .collect()
}

/// Whether rule 10 applies to `draft` over `start..end` of `chars`: one
/// registered word at `start`, then particles and auxiliaries only, written
/// as they are typed (`映え|ない`, not `映え|無い`; `筑羽根|で`, not
/// `筑羽根|デ`).
pub(crate) fn is_registered_word(chars: &[char], draft: &Draft, start: usize, end: usize) -> bool {
    draft.pieces.split_first().is_some_and(|(word, rest)| {
        word.registered
            && word.start == start
            && rest.iter().all(|piece| {
                piece.function
                    && piece
                        .surface
                        .chars()
                        .eq(chars[piece.start..piece.end].iter().copied())
            })
            && draft.pieces.last().is_some_and(|last| last.end == end)
    })
}

fn collect(chars: &[char]) -> String {
    chars.iter().collect()
}

/// The postal code that `reading` is: three digits, a hyphen (or the `ー`
/// that the romaji table makes of one), four digits.
///
/// Seven digits without the hyphen are [`bare_postal_code`]: they offer the
/// address too, but further down the list, since they are usually a number.
pub fn postal_code(reading: &str) -> Option<u32> {
    let mut code: u32 = 0;
    let mut length = 0;
    for (index, c) in reading.chars().enumerate() {
        length = index + 1;
        match (index, number::ascii_digit(c)) {
            (0..=2 | 4..=7, Some(digit)) => code = code * 10 + (digit as u32 - '0' as u32),
            (3, None) if matches!(c, '-' | 'ー' | '－' | '−' | '‐') => {}
            _ => return None,
        }
    }
    (length == 8).then_some(code)
}

/// The postal code that `reading` may be: exactly seven digits, half-width
/// or full-width, without a hyphen (`1000001`).
///
/// One million is typed far more often than the code of 千代田区, so the
/// addresses of such a reading come after the number and its common forms
/// (rule 6), not directly after the first candidate as with the hyphen.
/// Mozc's postal entries have the hyphen in their reading, so Google
/// Japanese Input offers nothing here; the project's owner chose to offer
/// it, whatever Microsoft IME does (see `docs/special-conversions.md`).
pub fn bare_postal_code(reading: &str) -> Option<u32> {
    let mut code: u32 = 0;
    let mut length = 0;
    for c in reading.chars() {
        let digit = number::ascii_digit(c)?;
        code = code * 10 + (digit as u32 - '0' as u32);
        length += 1;
        if length > 7 {
            return None;
        }
    }
    (length == 7).then_some(code)
}

/// Longest reading that names a year: an era, a spelled-out number, `ねんど`.
const MAX_ERA_CHARS: usize = 40;

/// A number of years, typed or spelled out; `がん` is the first year.
fn count(chars: &[char]) -> Option<i32> {
    if chars.is_empty() {
        return None;
    }
    if chars == ['が', 'ん'] {
        return Some(1);
    }
    let digits: Option<String> = chars.iter().copied().map(number::ascii_digit).collect();
    let value = match digits {
        Some(digits) => Number::from_digits(&digits)?.value()?,
        None => number::spelled(chars).iter().find_map(Number::value)?,
    };
    i32::try_from(value).ok()
}

/// A year named the other way: `へいせい20ねん` is `2008年`, and `2008ねん`
/// is `平成20年`.
fn era_texts(reading: &str) -> Vec<String> {
    let chars: Vec<char> = reading.chars().collect();
    if chars.len() > MAX_ERA_CHARS {
        return Vec::new();
    }
    let (body, suffix) = if let Some(body) = chars.strip_suffix(&['ね', 'ん', 'ど']) {
        (body, "年度")
    } else if let Some(body) = chars.strip_suffix(&['ね', 'ん']) {
        (body, "年")
    } else {
        return Vec::new();
    };
    for era in &date::ERAS {
        let name: Vec<char> = era.reading.chars().collect();
        if let Some(rest) = body.strip_prefix(name.as_slice()) {
            return count(rest)
                .and_then(|year| date::western_year(era.reading, year))
                .map_or_else(Vec::new, |(_, western)| vec![format!("{western}{suffix}")]);
        }
    }
    let Some(year) = count(body).filter(|year| *year >= date::ERAS[4].start.year) else {
        return Vec::new();
    };
    // The newer name first in a year that has two.
    date::era_years(year)
        .into_iter()
        .rev()
        .map(|(era, n)| {
            let text = date::era_text(era, n);
            match suffix {
                "年度" => format!("{text}度"),
                _ => text,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::mini_dict;
    use date::{Date, DateTime, FixedClock};

    fn rewriter() -> Rewriter {
        Rewriter::with_clock(Arc::new(FixedClock(DateTime {
            date: Date::new(2026, 12, 10).unwrap(),
            hour: 13,
            minute: 5,
            second: 0,
        })))
    }

    fn texts(reading: &str) -> Vec<(Kind, String)> {
        rewriter()
            .specials(&mini_dict(), reading)
            .into_iter()
            .map(|s| (s.kind, s.text))
            .collect()
    }

    #[test]
    fn readings_trigger_their_kinds() {
        let today = texts("きょう");
        assert_eq!(today[0], (Kind::Date, "2026/12/10".to_string()));
        assert!(today.iter().all(|(kind, _)| *kind == Kind::Date));
        assert_eq!(texts("やじるし")[0], (Kind::Symbol, "→".to_string()));
        assert_eq!(
            texts("1+1="),
            [
                (Kind::Calculation, "2".to_string()),
                (Kind::Calculation, "1+1=2".to_string())
            ]
        );
        assert_eq!(texts("3ー1=")[1].1, "3-1=2");
        assert_eq!(texts("かお")[0], (Kind::Emoticon, "(^_^)".to_string()));
        assert!(texts("ねこ").is_empty());
        assert!(texts("").is_empty());
        // A reading can trigger two kinds: the era as a symbol.
        assert_eq!(texts("れいわ"), [(Kind::Symbol, "㋿".to_string())]);
    }

    #[test]
    fn without_a_clock_there_are_no_dates() {
        let stage = Rewriter::default();
        // No default clock is set in the tests of this crate.
        assert!(stage.specials(&mini_dict(), "きょう").is_empty());
        assert!(!stage.specials(&mini_dict(), "やじるし").is_empty());
        assert!(
            Rewriter::off()
                .specials(&mini_dict(), "やじるし")
                .is_empty()
        );
    }

    #[test]
    fn years_convert_both_ways() {
        let era = |reading: &str| era_texts(reading);
        assert_eq!(era("へいせい20ねん"), ["2008年"]);
        assert_eq!(era("へいせいにじゅうねん"), ["2008年"]);
        assert_eq!(era("れいわがんねん"), ["2019年"]);
        assert_eq!(era("しょうわ64ねん"), ["1989年"]);
        assert_eq!(era("しょうわ65ねん"), Vec::<String>::new());
        assert_eq!(era("れいわ8ねんど"), ["2026年度"]);
        assert_eq!(era("2008ねん"), ["平成20年"]);
        assert_eq!(era("２００８ねん"), ["平成20年"]);
        assert_eq!(era("にせんはちねん"), ["平成20年"]);
        assert_eq!(era("1989ねん"), ["平成元年", "昭和64年"]);
        assert_eq!(era("2026ねんど"), ["令和8年度"]);
        assert_eq!(era("1867ねん"), Vec::<String>::new());
        assert_eq!(era("3ねん"), Vec::<String>::new());
        assert_eq!(era("ねん"), Vec::<String>::new());
        assert_eq!(era("へいせい"), Vec::<String>::new());
    }

    #[test]
    fn postal_codes() {
        assert_eq!(postal_code("100-0001"), Some(1_000_001));
        assert_eq!(postal_code("100ー0001"), Some(1_000_001));
        assert_eq!(postal_code("１００－０００１"), Some(1_000_001));
        assert_eq!(postal_code("060-0000"), Some(600_000));
        // Without its hyphen it is a number.
        assert_eq!(postal_code("1000001"), None);
        assert_eq!(postal_code("0600000"), None);
        assert_eq!(postal_code("100-000"), None);
        assert_eq!(postal_code("100-00011"), None);
        assert_eq!(postal_code("-1000001"), None);
        assert_eq!(postal_code("10000011"), None);
        assert_eq!(postal_code("100000"), None);
        assert_eq!(postal_code("1000-001"), None);
        assert_eq!(postal_code("100-00-01"), None);
        assert_eq!(postal_code("きょう"), None);
        assert_eq!(postal_code(""), None);
        assert_eq!(bare_postal_code("1000001"), Some(1_000_001));
        assert_eq!(bare_postal_code("１０００００１"), Some(1_000_001));
        assert_eq!(bare_postal_code("0600000"), Some(600_000));
        assert_eq!(bare_postal_code("100０001"), Some(1_000_001));
        for not in [
            "100-0001",
            "100000",
            "10000011",
            "1000001は",
            "1,000,001",
            "１００万１",
            "",
            "ー1000001",
        ] {
            assert_eq!(bare_postal_code(not), None, "{not}");
        }
    }

    #[test]
    fn rule_10_takes_one_registered_word_and_kana_endings() {
        let chars: Vec<char> = "ばえない".chars().collect();
        let piece =
            |start: usize, end: usize, surface: &str, function: bool, registered: bool| Piece {
                start,
                end,
                surface: surface.to_string(),
                number: false,
                function,
                listed: true,
                registered,
                starts_phrase: false,
            };
        let draft = |pieces: Vec<Piece>| Draft { cost: 0, pieces };
        let yes = draft(vec![
            piece(0, 2, "映え", false, true),
            piece(2, 4, "ない", true, false),
        ]);
        assert!(is_registered_word(&chars, &yes, 0, 4));
        // The word alone, over the whole reading.
        let alone = draft(vec![piece(0, 4, "映えない", false, true)]);
        assert!(is_registered_word(&chars, &alone, 0, 4));
        // An ending written otherwise than typed.
        let kanji = draft(vec![
            piece(0, 2, "映え", false, true),
            piece(2, 4, "無い", true, false),
        ]);
        assert!(!is_registered_word(&chars, &kanji, 0, 4));
        // Something that is no particle or auxiliary after it.
        let word = draft(vec![
            piece(0, 2, "映え", false, true),
            piece(2, 4, "内", false, false),
        ]);
        assert!(!is_registered_word(&chars, &word, 0, 4));
        // Not registered, or not at the start.
        let other = draft(vec![
            piece(0, 2, "映え", false, false),
            piece(2, 4, "ない", true, false),
        ]);
        assert!(!is_registered_word(&chars, &other, 0, 4));
        let later = draft(vec![
            piece(0, 1, "ば", true, false),
            piece(1, 4, "えない", false, true),
        ]);
        assert!(!is_registered_word(&chars, &later, 0, 4));
    }

    #[test]
    fn kinds_have_stable_codes() {
        for kind in [Kind::Symbol, Kind::Emoticon, Kind::Emoji, Kind::Kanji] {
            assert_eq!(kind.code().and_then(Kind::from_code), Some(kind));
        }
        assert_eq!(Kind::Kanji.code(), Some(4));
        assert_eq!(Kind::from_code(5), None);
        assert_eq!(Kind::Number.code(), None);
        assert_eq!(Kind::from_code(0), None);
        assert_eq!(Kind::Number.lesson(), Lesson::Word);
        assert_eq!(Kind::Symbol.lesson(), Lesson::Preference);
        assert_eq!(Kind::Kanji.lesson(), Lesson::Preference);
        assert_eq!(Kind::Date.lesson(), Lesson::Nothing);
    }
}
