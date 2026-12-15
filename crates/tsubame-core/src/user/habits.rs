//! Writing habits: whether the user writes a kind of word in kana or in
//! kanji, derived from what they taught, and applied to the words of that
//! kind that they never corrected.
//!
//! # What a habit is
//!
//! A lesson ([`super::learning`]) is about one reading: `とき → とき: -900`,
//! `とき → 時: +900` says that this user writes `とき` in kana. It does nothing
//! for `ため`, `ほど` or `もの`, which the same user most likely also writes in
//! kana. A habit carries the choice over to them.
//!
//! * **The group.** Words are grouped by their part of speech, coarsely:
//!   formal nouns (`こと`, `とき`, `ため`), auxiliary verbs (`ください`,
//!   `しまう`), adverbs (`いろいろ`, `たくさん`), and so on ([`GROUPS`]). The
//!   dictionary records each class's part of speech
//!   ([`Dictionary::class_part`]).
//! * **The evidence** is the readings the user has taught where the group
//!   has a spelling in kana and one with kanji, both in the dictionary. Each
//!   such reading is one vote: for kana if its lessons prefer the kana
//!   spelling over the kanji one, for kanji in the other case. A reading
//!   votes once, in the group where its spellings are commonest (where the
//!   dictionary gives them the lowest cost): `こと` is a formal noun far more
//!   often than a general one.
//! * **The habit** of a group is a cost change, `weight * (kana - kanji) /
//!   (kana + kanji + prior)` in favour of the side with more votes: one
//!   vote is a weak habit, ten that agree a strong one, and a group whose
//!   votes are split has a weak one or none ([`LearningParams::habit_weight`],
//!   [`LearningParams::habit_prior`]).
//!
//! # Where it applies
//!
//! To a reading of the system dictionary that has a kana and a kanji
//! spelling in its commonest group, and **only if the user has said nothing
//! about that reading**: no lesson, no user-dictionary entry. There the kana
//! spellings of the group become cheaper and the kanji ones dearer (or the
//! reverse), by the group's habit, in every class they have. So a habit
//! never overrides what the user taught or registered: a reading with a
//! lesson is decided by the lesson alone.
//!
//! The neural lane asks the same question through
//! [`super::UserData::habit`] before it changes a spelling (see
//! `tsubame_neural::verify`).
//!
//! # What is stored
//!
//! Nothing. Habits are derived in memory from the lessons whenever a lesson
//! changes, so undoing a commit, deleting a lesson or clearing what was
//! learned changes or removes them with it, and with learning off there are
//! none.

use std::collections::HashMap;
use std::ops::Range;

use super::learning::LearningParams;
use crate::dict::{Dictionary, decode_entry};

/// A group of words that share how they tend to be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    /// The name the benchmark and the documentation use.
    pub name: &'static str,
    /// What the group is, in plain Japanese.
    pub label: &'static str,
    /// The parts of speech in it, as [`Dictionary::part_names`] names them.
    pub parts: &'static [&'static str],
}

/// The groups. Proper nouns, numbers, particles, auxiliaries and symbols are
/// in none: how a name or a particle is written is not a habit.
pub const GROUPS: &[Group] = &[
    Group {
        name: "formal-noun",
        label: "形式名詞（こと、とき、ため）",
        parts: &["名詞,非自立"],
    },
    Group {
        name: "auxiliary-verb",
        label: "補助動詞（ください、しまう）",
        parts: &["動詞,非自立"],
    },
    Group {
        name: "auxiliary-adjective",
        label: "補助形容詞（ない、ほしい）",
        parts: &["形容詞,非自立"],
    },
    Group {
        name: "adverb",
        label: "副詞（いろいろ、たくさん）",
        parts: &["副詞,一般", "副詞,助詞類接続"],
    },
    Group {
        name: "adnominal",
        label: "連体詞（この、あらゆる）",
        parts: &["連体詞,*"],
    },
    Group {
        name: "conjunction",
        label: "接続詞（また、および）",
        parts: &["接続詞,*"],
    },
    Group {
        name: "interjection",
        label: "感動詞（ありがとう、よろしく）",
        parts: &["感動詞,*", "フィラー,*"],
    },
    Group {
        name: "pronoun",
        label: "代名詞（わたし、ぼく）",
        parts: &["名詞,代名詞"],
    },
    Group {
        name: "adverbial-noun",
        label: "副詞的な名詞（すべて、いま）",
        parts: &["名詞,副詞可能"],
    },
    Group {
        name: "suffix",
        label: "接尾語（さん、ごろ）",
        parts: &["名詞,接尾", "動詞,接尾", "形容詞,接尾"],
    },
    Group {
        name: "prefix",
        label: "接頭語（お、ご）",
        parts: &[
            "接頭詞,名詞接続",
            "接頭詞,数接続",
            "接頭詞,動詞接続",
            "接頭詞,形容詞接続",
        ],
    },
    Group {
        name: "verb",
        label: "動詞（できる、わかる）",
        parts: &["動詞,自立"],
    },
    Group {
        name: "adjective",
        label: "形容詞（おいしい、よい）",
        parts: &["形容詞,自立"],
    },
    Group {
        name: "adjectival-noun",
        label: "形容動詞（きれい、だめ）",
        parts: &["名詞,形容動詞語幹", "名詞,ナイ形容詞語幹"],
    },
    Group {
        name: "noun",
        label: "名詞（うそ、あと）",
        parts: &["名詞,一般", "名詞,サ変接続"],
    },
];

/// Every group: the default of [`LearningParams::habit_groups`].
pub const ALL_GROUPS: u32 = (1 << GROUPS.len()) - 1;

/// A reading's lessons count as a vote only if they prefer one side by at
/// least this many cost units.
const VOTE_THRESHOLD: i32 = 100;

/// No group, in [`Habits::of_part`].
const NONE: u8 = u8::MAX;

/// How a spelling is written, as far as habits go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Script {
    /// Hiragana only (with `ー`).
    Kana,
    /// At least one kanji, and otherwise hiragana (`下さい`, `時`).
    Kanji,
    /// Anything else: katakana, Latin letters, digits, symbols.
    Other,
}

/// How `surface` is written.
pub(crate) fn script(surface: &str) -> Script {
    let (mut kana, mut kanji) = (false, false);
    for c in surface.chars() {
        match c {
            '\u{3041}'..='\u{309f}' => kana = true,
            'ー' => {}
            '々'
            | '〆'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{20000}'..='\u{3134f}' => kanji = true,
            _ => return Script::Other,
        }
    }
    match (kana, kanji) {
        (_, true) => Script::Kanji,
        (true, false) => Script::Kana,
        (false, false) => Script::Other,
    }
}

/// What the habits make of one reading of the system dictionary: its
/// commonest group with both a kana and a kanji spelling, and every entry of
/// the reading spelled one of those ways (in any class), with whether the
/// spelling is the kana one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Alternation {
    pub group: u8,
    pub entries: Box<[(u32, bool)]>,
}

/// The alternation of the reading whose entries are `entries`, if it has
/// one. `of_part` maps the dictionary's parts of speech to groups.
fn alternation(dict: &Dictionary, of_part: &[u8], entries: Range<u32>) -> Option<Alternation> {
    if of_part.is_empty() || entries.is_empty() {
        return None;
    }
    let records = dict.entry_record_bytes();
    // Per group: cheapest kana and kanji spelling.
    let mut cheapest: [(i32, i32); 32] = [(i32::MAX, i32::MAX); 32];
    let mut seen = 0u32;
    for id in entries.clone() {
        let entry = decode_entry(records, id);
        let group = of_part
            .get(usize::from(dict.class_part(entry.left_id)))
            .copied()
            .unwrap_or(NONE);
        if group == NONE {
            continue;
        }
        let slot = &mut cheapest[usize::from(group)];
        let cost = i32::from(entry.cost);
        match script(dict.surface(id)) {
            Script::Kana => slot.0 = slot.0.min(cost),
            Script::Kanji => slot.1 = slot.1.min(cost),
            Script::Other => continue,
        }
        seen |= 1 << group;
    }
    // The group with both spellings whose spellings are cheapest.
    let group = (0..GROUPS.len())
        .filter(|&g| seen & (1 << g) != 0)
        .filter(|&g| cheapest[g].0 != i32::MAX && cheapest[g].1 != i32::MAX)
        .min_by_key(|&g| (cheapest[g].0.min(cheapest[g].1), g))? as u8;
    // Its spellings, and then every entry spelled so.
    let mut kana: Vec<&[u8]> = Vec::new();
    let mut kanji: Vec<&[u8]> = Vec::new();
    for id in entries.clone() {
        let entry = decode_entry(records, id);
        if of_part
            .get(usize::from(dict.class_part(entry.left_id)))
            .copied()
            != Some(group)
        {
            continue;
        }
        let surface = dict.surface_bytes(id);
        let list = match script(dict.surface(id)) {
            Script::Kana => &mut kana,
            Script::Kanji => &mut kanji,
            Script::Other => continue,
        };
        if !list.contains(&surface) {
            list.push(surface);
        }
    }
    let marked: Vec<(u32, bool)> = entries
        .filter_map(|id| {
            let surface = dict.surface_bytes(id);
            if kana.contains(&surface) {
                Some((id, true))
            } else if kanji.contains(&surface) {
                Some((id, false))
            } else {
                None
            }
        })
        .collect();
    Some(Alternation {
        group,
        entries: marked.into(),
    })
}

/// One group's votes and the habit they make.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Tally {
    kana: u32,
    kanji: u32,
    /// The cost change of the group's kanji spellings (the kana ones get its
    /// opposite): positive when the user writes these words in kana.
    strength: i32,
}

/// The habits of one user, derived from their lessons.
#[derive(Debug, Default)]
pub(crate) struct Habits {
    /// The group of each of the dictionary's parts of speech (index: the
    /// part's number), or [`NONE`]. Empty if the dictionary names no parts,
    /// or habits are off: then there are never any.
    of_part: Vec<u8>,
    weight: i32,
    prior: u32,
    /// Whether the habits change the dictionary lane's costs
    /// ([`LearningParams::habit_costs`]).
    costs: bool,
    /// [`LearningParams::habit_penalty_only`].
    penalty_only: bool,
    /// The vote of each taught reading that has one: (group, +1 for kana or
    /// -1 for kanji).
    votes: HashMap<String, (u8, i8)>,
    tallies: [Tally; GROUPS.len()],
    /// Whether any group has a habit.
    active: bool,
}

impl Habits {
    /// No habits yet, for `dict` and the numbers of `params`.
    pub fn new(dict: &Dictionary, params: &LearningParams) -> Habits {
        let names: Vec<&str> = dict.part_names().collect();
        let of_part = if params.habits && !names.is_empty() {
            let mut of_part = vec![NONE; names.len() + 1];
            for (part, name) in names.iter().enumerate() {
                if let Some(group) = GROUPS.iter().position(|group| group.parts.contains(name))
                    && params.habit_groups & (1 << group) != 0
                {
                    of_part[part + 1] = group as u8;
                }
            }
            of_part
        } else {
            Vec::new()
        };
        Habits {
            of_part,
            weight: params.habit_weight.max(0),
            prior: params.habit_prior,
            costs: params.habit_costs,
            penalty_only: params.habit_penalty_only,
            ..Habits::default()
        }
    }

    /// Whether any group has a habit.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Whether any group has a habit that changes the dictionary lane's
    /// costs.
    #[inline]
    pub fn changes_costs(&self) -> bool {
        self.active && self.costs
    }

    /// Whether the habits are applied to the dictionary lane's costs at all
    /// ([`LearningParams::habit_costs`]): if not, a change of habit changes
    /// no conversion of that lane.
    #[inline]
    pub fn apply_to_costs(&self) -> bool {
        self.costs
    }

    /// The alternation of a reading of the system dictionary.
    pub fn alternation(&self, dict: &Dictionary, entries: Range<u32>) -> Option<Alternation> {
        alternation(dict, &self.of_part, entries)
    }

    /// The cost changes the habits make to the entries of an alternation,
    /// sorted by entry id; `None` if its group has no habit.
    pub fn adjusts(&self, alternation: &Alternation) -> Option<Vec<(u32, i32)>> {
        let strength = self.tallies[usize::from(alternation.group)].strength;
        if strength == 0 {
            return None;
        }
        Some(
            alternation
                .entries
                .iter()
                .map(|&(id, kana)| (id, self.cost_change(strength, kana)))
                .collect(),
        )
    }

    /// The cost change of a habit of `strength` (positive: kana) to a kana
    /// spelling (`kana`) or a kanji one.
    fn cost_change(&self, strength: i32, kana: bool) -> i32 {
        let change = if kana { -strength } else { strength };
        if self.penalty_only {
            (2 * change).max(0)
        } else {
            change
        }
    }

    /// How a habit sees spelling a reading of the system dictionary (whose
    /// entries are `entries`) as `surface`: `Some(change)` if a habit has a
    /// say about it, with `change` negative if the habit favours it and
    /// positive if it goes against it; `None` if no habit has a say.
    pub fn change(&self, dict: &Dictionary, entries: Range<u32>, surface: &str) -> Option<i32> {
        if !self.active {
            return None;
        }
        let alternation = self.alternation(dict, entries)?;
        let strength = self.tallies[usize::from(alternation.group)].strength;
        if strength == 0 {
            return None;
        }
        alternation
            .entries
            .iter()
            .find(|&&(id, _)| dict.surface(id) == surface)
            .map(|&(_, kana)| if kana { -strength } else { strength })
    }

    /// The vote of a taught reading: `entries` are its entries in the system
    /// dictionary, `weight_of` gives what was learned about a spelling of
    /// it. A reading votes only if the user chose between its two ways of
    /// being written: a kana spelling and a kanji one both carry a lesson,
    /// in opposite directions. A reading of one kana never votes: a choice
    /// there (`あ` over `亜`) is about which word, not how it is written.
    pub fn vote_of(
        &self,
        dict: &Dictionary,
        reading: &str,
        entries: Range<u32>,
        weight_of: impl Fn(&str) -> i32,
    ) -> Option<(u8, i8)> {
        // Two characters or more.
        reading.chars().nth(1)?;
        let alternation = self.alternation(dict, entries)?;
        // Each spelling once, though it may be the surface of several
        // entries.
        let mut counted: Vec<&str> = Vec::new();
        let (mut kana, mut kanji) = (0i64, 0i64);
        for &(id, is_kana) in alternation.entries.iter() {
            let surface = dict.surface(id);
            if counted.contains(&surface) {
                continue;
            }
            counted.push(surface);
            let weight = i64::from(weight_of(surface));
            if is_kana {
                kana += weight;
            } else {
                kanji += weight;
            }
        }
        // Negative weights are preferred spellings.
        let threshold = i64::from(VOTE_THRESHOLD);
        if kana < 0 && kanji > 0 && kanji - kana >= threshold {
            Some((alternation.group, 1))
        } else if kanji < 0 && kana > 0 && kana - kanji >= threshold {
            Some((alternation.group, -1))
        } else {
            None
        }
    }

    /// Records the vote of `reading` (none if `vote` is `None`). Returns
    /// whether a habit changed.
    pub fn set_vote(&mut self, reading: &str, vote: Option<(u8, i8)>) -> bool {
        let old = self.votes.get(reading).copied();
        if old == vote {
            return false;
        }
        let mut changed = false;
        if let Some(old) = old {
            self.votes.remove(reading);
            changed |= self.count(old, -1);
        }
        if let Some(new) = vote {
            self.votes.insert(reading.to_string(), new);
            changed |= self.count(new, 1);
        }
        changed
    }

    /// Adds (`by` 1) or removes (`by` -1) a vote, and works out the habit of
    /// its group again. Returns whether it changed.
    fn count(&mut self, (group, side): (u8, i8), by: i32) -> bool {
        let tally = &mut self.tallies[usize::from(group)];
        let votes = if side > 0 {
            &mut tally.kana
        } else {
            &mut tally.kanji
        };
        *votes = votes.saturating_add_signed(by);
        let net = i64::from(tally.kana) - i64::from(tally.kanji);
        let total = i64::from(tally.kana) + i64::from(tally.kanji) + i64::from(self.prior);
        let strength = if net == 0 || total == 0 {
            0
        } else {
            (i64::from(self.weight) * net / total) as i32
        };
        let changed = strength != tally.strength;
        tally.strength = strength;
        self.active = self.tallies.iter().any(|tally| tally.strength != 0);
        changed
    }

    /// Forgets every vote (they are counted again from the lessons).
    pub fn clear(&mut self) {
        self.votes.clear();
        self.tallies = [Tally::default(); GROUPS.len()];
        self.active = false;
    }

    /// The habits there are, strongest first.
    pub fn list(&self) -> Vec<Habit> {
        let mut habits: Vec<Habit> = self
            .tallies
            .iter()
            .enumerate()
            .filter(|(_, tally)| tally.strength != 0)
            .map(|(group, tally)| {
                let side = if tally.strength > 0 { 1 } else { -1 };
                let mut evidence: Vec<String> = self
                    .votes
                    .iter()
                    .filter(|(_, vote)| **vote == (group as u8, side))
                    .map(|(reading, _)| reading.clone())
                    .collect();
                evidence.sort();
                Habit {
                    group: &GROUPS[group],
                    kana: tally.strength > 0,
                    strength: tally.strength.abs(),
                    kana_votes: tally.kana,
                    kanji_votes: tally.kanji,
                    evidence,
                }
            })
            .collect();
        habits.sort_by(|a, b| {
            b.strength
                .cmp(&a.strength)
                .then(a.group.name.cmp(b.group.name))
        });
        habits
    }
}

/// One habit, as [`super::UserData::habits`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Habit {
    pub group: &'static Group,
    /// The user writes these words in kana (otherwise with kanji).
    pub kana: bool,
    /// The cost change it makes to each side, in cost units.
    pub strength: i32,
    /// The readings that voted each way.
    pub kana_votes: u32,
    pub kanji_votes: u32,
    /// The taught readings that voted for it, in order.
    pub evidence: Vec<String>,
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::Session;
    use crate::dict::builder::compile;
    use crate::dict::source::{ClassParts, RawEntry, SourceData};
    use crate::user::UserData;
    use crate::user::dictionary::UserEntry;

    const BOS: u16 = 0;
    const NOUN: u16 = 1;
    const FORMAL: u16 = 2;
    const PARTICLE: u16 = 3;
    const UNKNOWN: u16 = 4;
    const CLASSES: usize = 5;

    /// A made-up dictionary: formal nouns whose kanji spelling is a little
    /// cheaper than their kana one, a few general nouns, and particles.
    fn source(parts: bool) -> SourceData {
        let words: &[(&str, &str, u16, i16)] = &[
            ("とき", "時", FORMAL, 3000),
            ("とき", "とき", FORMAL, 3300),
            // Far cheaper with its kanji: one vote is not enough to write it
            // in kana, so the user corrects it too.
            ("こと", "事", FORMAL, 2500),
            ("こと", "こと", FORMAL, 3500),
            ("ため", "為", FORMAL, 3000),
            ("ため", "ため", FORMAL, 3300),
            // The same kanji as a general noun, cheaper still: the habit
            // makes it dearer as well.
            ("ため", "為", NOUN, 2900),
            ("もの", "物", FORMAL, 3000),
            ("もの", "もの", FORMAL, 3300),
            ("ほど", "程", FORMAL, 3000),
            ("ほど", "ほど", FORMAL, 3300),
            ("ねこ", "猫", NOUN, 3000),
            ("ねこ", "ねこ", NOUN, 3300),
            ("いぬ", "犬", NOUN, 3000),
            ("いぬ", "いぬ", NOUN, 3300),
            ("が", "が", PARTICLE, 300),
            ("の", "の", PARTICLE, 300),
        ];
        let connection = |left: u16, right: u16| -> i16 {
            match (left, right) {
                (_, PARTICLE) => 200,
                (PARTICLE, _) => 300,
                _ => 1000,
            }
        };
        SourceData {
            entries: words
                .iter()
                .map(|&(reading, surface, class, cost)| RawEntry {
                    reading: reading.to_string(),
                    surface: surface.to_string(),
                    left_id: class,
                    right_id: class,
                    cost,
                })
                .collect(),
            num_classes: CLASSES,
            connection: (0..CLASSES as u16)
                .flat_map(|left| (0..CLASSES as u16).map(move |right| connection(left, right)))
                .collect(),
            bos_id: BOS,
            eos_id: BOS,
            unknown_id: UNKNOWN,
            description: format!("source=test\npos.noun={NOUN}\n"),
            class_flags: Vec::new(),
            class_parts: if parts {
                ClassParts {
                    ids: vec![0, 1, 2, 3, 1],
                    names: vec![
                        "名詞,一般".to_string(),
                        "名詞,非自立".to_string(),
                        "助詞,格助詞".to_string(),
                    ],
                }
            } else {
                ClassParts::default()
            },
        }
    }

    fn dict(parts: bool) -> Arc<Dictionary> {
        let (bytes, _) = compile(source(parts)).expect("the test dictionary compiles");
        let dict = Dictionary::from_bytes(bytes).expect("the test dictionary loads");
        dict.verify().expect("the test dictionary verifies");
        Arc::new(dict)
    }

    fn best(session: &mut Session, reading: &str) -> String {
        session.set_reading(reading);
        session.best().map(|c| c.text).unwrap_or_default()
    }

    /// Commits `text` for `reading`, as a user who corrected the converter.
    fn write(session: &mut Session, reading: &str, text: &str) {
        session.set_reading(reading);
        session.commit(text);
    }

    fn groups(user: &UserData) -> Vec<(&'static str, bool, Vec<String>)> {
        user.habits()
            .into_iter()
            .map(|habit| (habit.group.name, habit.kana, habit.evidence))
            .collect()
    }

    #[test]
    fn a_choice_carries_over_to_words_never_corrected() {
        let dict = dict(true);
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        assert_eq!(best(&mut session, "ため"), "為");
        assert!(user.habits().is_empty());

        write(&mut session, "とき", "とき");
        write(&mut session, "こと", "こと");
        assert_eq!(
            groups(&user),
            [(
                "formal-noun",
                true,
                vec!["こと".to_string(), "とき".to_string()]
            )]
        );
        // Formal nouns the user never corrected are written in kana now...
        assert_eq!(best(&mut session, "ため"), "ため");
        assert_eq!(best(&mut session, "ものが"), "ものが");
        // ...and other kinds of word as before.
        assert_eq!(best(&mut session, "ねこ"), "猫");

        // What the neural lane is told.
        assert!(user.habit("ため", "ため", "為") > 0);
        assert!(user.habit("ため", "為", "ため") < 0);
        assert!(user.habit_change("ため", "ため") < 0);
        assert!(user.habit_change("ため", "為") > 0);
        assert_eq!(user.habit("ねこ", "猫", "ねこ"), 0);
        assert_eq!(
            user.habit("ため", "ため", "溜め"),
            0,
            "not a spelling of the group"
        );
        // A reading the user taught has no habit: the lesson says it all.
        assert_eq!(user.habit("とき", "とき", "時"), 0);
        assert_eq!(user.habit_change("とき", "時"), 0);
        assert_eq!(best(&mut session, "ときのもの"), "ときのもの");

        // Nothing of it is in the file: it is derived again on loading.
        let file = user.learning_file();
        let again = UserData::new(Arc::clone(&dict));
        again.load_learning(&file).unwrap();
        assert_eq!(groups(&again), groups(&user));
    }

    #[test]
    fn what_the_user_taught_or_registered_wins() {
        let dict = dict(true);
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        write(&mut session, "とき", "とき");
        write(&mut session, "こと", "こと");
        assert_eq!(best(&mut session, "もの"), "もの");
        // The user writes this one with its kanji: the lesson decides.
        write(&mut session, "もの", "物");
        assert_eq!(best(&mut session, "もの"), "物");
        assert_eq!(user.habit("もの", "物", "もの"), 0);
        // So does a word the user registered, whatever its cost.
        assert_eq!(best(&mut session, "ほど"), "ほど");
        user.add_entry(UserEntry::new("ほど", "程", "名詞").unwrap())
            .unwrap();
        assert_eq!(best(&mut session, "ほど"), "程");
        assert_eq!(user.habit("ほど", "程", "ほど"), 0);
    }

    #[test]
    fn habits_go_with_what_taught_them() {
        let dict = dict(true);
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        write(&mut session, "とき", "とき");
        let one = user.learning_file();
        write(&mut session, "こと", "こと");
        assert_eq!(groups(&user)[0].2.len(), 2);

        // Taking the commit back takes its vote back.
        assert!(session.undo_commit());
        assert_eq!(groups(&user)[0].2, ["とき"]);
        write(&mut session, "こと", "こと");

        // Lessons gone (here: a file without them is loaded, as when a
        // lesson is deleted): the habits are worked out again.
        user.load_learning(&one).unwrap();
        assert_eq!(groups(&user)[0].2, ["とき"]);
        write(&mut session, "こと", "こと");

        // Learning off: no habit is applied or told.
        user.set_learning(false);
        assert!(user.habits().is_empty());
        assert_eq!(user.habit("ため", "ため", "為"), 0);
        assert_eq!(best(&mut session, "ため"), "為");
        user.set_learning(true);
        assert_eq!(best(&mut session, "ため"), "ため");

        // Cleared: none.
        user.clear_learning();
        assert!(user.habits().is_empty());
        assert_eq!(best(&mut session, "ため"), "為");
    }

    #[test]
    fn split_votes_make_no_habit() {
        let dict = dict(true);
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        write(&mut session, "とき", "とき");
        assert_eq!(best(&mut session, "ため"), "ため");
        // This user writes 為 with its kanji, though.
        write(&mut session, "ため", "為");
        assert!(user.habits().is_empty());
        assert_eq!(best(&mut session, "もの"), "物");
    }

    #[test]
    fn what_teaches_nothing_makes_no_habit() {
        let dict = dict(true);
        let user = UserData::new(Arc::clone(&dict));
        // Secure input, private mode.
        let mut private = Session::with_user_data(Arc::clone(&user));
        private.set_private(true);
        write(&mut private, "とき", "とき");
        write(&mut private, "こと", "こと");
        assert!(user.habits().is_empty());
        // A sandboxed application.
        let mut sandboxed = Session::with_user_data(Arc::clone(&user));
        sandboxed.set_teaching(false);
        write(&mut sandboxed, "とき", "とき");
        write(&mut sandboxed, "こと", "こと");
        assert!(user.habits().is_empty());
        // It still converts with what the user taught elsewhere, habits
        // too.
        let mut session = Session::with_user_data(Arc::clone(&user));
        write(&mut session, "とき", "とき");
        write(&mut session, "こと", "こと");
        assert_eq!(best(&mut sandboxed, "ため"), "ため");
    }

    #[test]
    fn a_dictionary_that_names_no_parts_has_no_habits() {
        let dict = dict(false);
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        write(&mut session, "とき", "とき");
        write(&mut session, "こと", "こと");
        assert!(user.habits().is_empty());
        assert_eq!(best(&mut session, "ため"), "為");
        // Nor with habits switched off.
        let dict = super::tests::dict(true);
        let params = LearningParams {
            habits: false,
            ..LearningParams::default()
        };
        let user = UserData::with_params(Arc::clone(&dict), params);
        let mut session = Session::with_user_data(Arc::clone(&user));
        write(&mut session, "とき", "とき");
        write(&mut session, "こと", "こと");
        assert!(user.habits().is_empty());
        assert_eq!(best(&mut session, "ため"), "為");
    }

    #[test]
    fn habits_that_change_no_costs_are_still_told() {
        let dict = dict(true);
        let params = LearningParams {
            habit_costs: false,
            ..LearningParams::default()
        };
        let user = UserData::with_params(Arc::clone(&dict), params);
        let mut session = Session::with_user_data(Arc::clone(&user));
        write(&mut session, "とき", "とき");
        write(&mut session, "こと", "こと");
        assert_eq!(best(&mut session, "ため"), "為");
        assert!(user.habit("ため", "為", "ため") < 0);
        assert!(user.habit("ため", "ため", "為") > 0);
    }

    #[test]
    fn scripts() {
        assert_eq!(script("とき"), Script::Kana);
        assert_eq!(script("ちょーだい"), Script::Kana);
        assert_eq!(script("時"), Script::Kanji);
        assert_eq!(script("下さい"), Script::Kanji);
        assert_eq!(script("色々"), Script::Kanji);
        assert_eq!(script("トキ"), Script::Other);
        assert_eq!(script("ヶ月"), Script::Other);
        assert_eq!(script("100"), Script::Other);
        assert_eq!(script("ー"), Script::Other);
        assert_eq!(script(""), Script::Other);
    }

    #[test]
    fn the_group_table_is_well_formed() {
        assert!(GROUPS.len() <= 31);
        for (index, group) in GROUPS.iter().enumerate() {
            assert!(!group.parts.is_empty(), "{}", group.name);
            for other in &GROUPS[index + 1..] {
                assert_ne!(group.name, other.name);
                for part in group.parts {
                    assert!(!other.parts.contains(part), "{part} is in two groups");
                }
            }
        }
    }
}
