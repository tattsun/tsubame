//! Added names that sound like an everyday phrase.
//!
//! Some of the names from other lists ([`super::names`]) have, from end to
//! end, the reading of something people write every day, as a name read
//! `きょうはいい` would have that of `今日はいい`. Such a name costs about as
//! much as any other, less than the words of the phrase together, and so
//! would take the phrase's place wherever it is written. The neural lane
//! cannot put that right, because it leaves a person's full name in the
//! dictionary alone.
//!
//! So each added name is compared with the best conversion of its reading
//! without any added name. If that is a phrase of ordinary words
//! ([`is_phrase`]) and not much dearer than the name ([`WITHIN`]), the name
//! gets a cost that puts it behind the phrase ([`BEHIND`]). It can still be
//! chosen from the candidates, and learned. No cost is lowered, and no word
//! of the source is touched.
//!
//! The comparison is made while the dictionary is built, with the source's
//! words, so it follows them and the lists without a list of its own.

use std::sync::Arc;

use super::Dictionary;
use super::builder::{BuildError, compile};
use super::source::{RawEntry, SourceData};
use crate::convert::Session;

/// A name counts as in a phrase's way if the phrase costs less than this
/// more than the name on its own. A phrase that is dearer still is seldom
/// what was meant, and the name is.
const WITHIN: i32 = 3000;
/// How far behind the phrase the name is put, each on its own.
const BEHIND: i32 = 1000;

/// What a word of a class does to a phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    /// A particle or an auxiliary.
    Function,
    /// A verb or an adjective.
    Inflected,
    /// A proper noun, or what follows a person's name (`さん`).
    Name,
    Other,
}

/// The [`Part`] of each class of Mozc's `id.def`, in the order of the ids.
/// `num_classes` are there; a class that the file does not name is
/// [`Part::Other`].
pub(super) fn parts(id_def: &str, num_classes: usize) -> Vec<Part> {
    let mut parts = vec![Part::Other; num_classes];
    for line in id_def.lines() {
        let Some((id, name)) = line.split_once(' ') else {
            continue;
        };
        let part = match name.split(',').collect::<Vec<_>>()[..] {
            ["助詞" | "助動詞", ..] => Part::Function,
            ["動詞" | "形容詞", ..] => Part::Inflected,
            [_, "固有名詞", ..] | [_, "接尾", "人名", ..] => Part::Name,
            _ => Part::Other,
        };
        if let Some(place) = id.parse().ok().and_then(|id: usize| parts.get_mut(id)) {
            *place = part;
        }
    }
    parts
}

/// Whether the words of a conversion, by their classes (`None`: a word that
/// the dictionary does not have), are an everyday phrase: known words, none
/// of them a name; a particle, an auxiliary, a verb or an adjective among
/// them; and no particle or auxiliary at the beginning.
fn is_phrase(words: &[Option<u16>], parts: &[Part]) -> bool {
    let part = |word: &Option<u16>| word.map(|class| parts[usize::from(class)]);
    let mut found = false;
    for word in words {
        match part(word) {
            None | Some(Part::Name) => return false,
            Some(Part::Function | Part::Inflected) => found = true,
            Some(Part::Other) => {}
        }
    }
    found && part(&words[0]) != Some(Part::Function)
}

/// A name that [`raise`] made dearer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Raised {
    /// Its place among the names.
    pub index: usize,
    /// Its cost before.
    pub cost: i16,
    /// The phrase it sounds like.
    pub phrase: String,
}

/// The dictionary to compare the names with: of `source`, which has
/// everything but them.
pub(super) fn dictionary(source: SourceData) -> Result<Dictionary, BuildError> {
    let (bytes, _) = compile(source)?;
    Dictionary::from_bytes(bytes)
        .map_err(|e| BuildError::Parse(format!("the dictionary without the names: {e}")))
}

/// Raises the cost of those of `names` that sound like a phrase of
/// `dictionary`, the one without them. In the order of the names; the same
/// for the same input, however many threads there are.
pub(super) fn raise(names: &mut [RawEntry], dictionary: Dictionary, parts: &[Part]) -> Vec<Raised> {
    let dictionary = Arc::new(dictionary);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let size = names.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let threads: Vec<_> = names
            .chunks_mut(size)
            .enumerate()
            .map(|(chunk, names)| {
                let dictionary = Arc::clone(&dictionary);
                scope.spawn(move || {
                    let mut raised = raise_some(names, dictionary, parts);
                    for name in &mut raised {
                        name.index += chunk * size;
                    }
                    raised
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| match thread.join() {
                Ok(raised) => raised,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    })
}

fn raise_some(names: &mut [RawEntry], dictionary: Arc<Dictionary>, parts: &[Part]) -> Vec<Raised> {
    let mut session = Session::new(Arc::clone(&dictionary));
    let mut raised = Vec::new();
    // The reading converted last, and the cost of the phrase it is, if it
    // is one: names of one reading follow each other.
    let mut last: Option<(String, Option<i32>)> = None;
    for (index, name) in names.iter_mut().enumerate() {
        if last.as_ref().is_none_or(|(r, _)| *r != name.reading) {
            session.set_reading(&name.reading);
            let phrase = session
                .best_classes()
                .filter(|(_, words)| is_phrase(words, parts))
                .map(|(cost, _)| cost);
            last = Some((name.reading.clone(), phrase));
        }
        let Some((_, Some(phrase))) = last else {
            continue;
        };
        // What the name costs on its own, over its own cost.
        let around = dictionary.connection_cost(dictionary.bos_right_id(), name.left_id)
            + dictionary.connection_cost(name.right_id, dictionary.eos_left_id());
        if phrase >= around + i32::from(name.cost) + WITHIN {
            continue;
        }
        let behind = i16::try_from(phrase - around + BEHIND).unwrap_or(i16::MAX);
        if behind > name.cost {
            raised.push(Raised {
                index,
                cost: name.cost,
                phrase: session.best().map_or_else(String::new, |best| best.text),
            });
            name.cost = behind;
        }
    }
    raised
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{ADJECTIVE, AUXILIARY, NOUN, NUM_CLASSES, PARTICLE, VERB, mini_source};

    // Every name here was made up for these tests.

    const NAME: &str = "見本谷例仁";

    /// The classes of the test dictionary, as [`parts`] would tell them.
    fn mini_parts() -> Vec<Part> {
        let mut parts = vec![Part::Other; NUM_CLASSES];
        parts[usize::from(PARTICLE)] = Part::Function;
        parts[usize::from(AUXILIARY)] = Part::Function;
        parts[usize::from(VERB)] = Part::Inflected;
        parts[usize::from(ADJECTIVE)] = Part::Inflected;
        parts
    }

    fn name(reading: &str, cost: i16) -> RawEntry {
        RawEntry {
            reading: reading.to_string(),
            surface: NAME.to_string(),
            left_id: NOUN,
            right_id: NOUN,
            cost,
        }
    }

    fn raise_mini(names: &mut [RawEntry]) -> Vec<Raised> {
        raise(names, dictionary(mini_source()).unwrap(), &mini_parts())
    }

    /// The cost of `reading` as a name that costs `cost`, after [`raise`].
    fn raised(reading: &str, cost: i16) -> i16 {
        let mut names = [name(reading, cost)];
        let raised = raise_mini(&mut names);
        assert_eq!(raised.len(), usize::from(names[0].cost != cost));
        names[0].cost
    }

    /// What a dictionary with `name` makes of `reading`, best first.
    fn conversions(name: RawEntry, reading: &str) -> Vec<String> {
        let mut source = mini_source();
        source.entries.push(name);
        let mut session = Session::new(Arc::new(dictionary(source).unwrap()));
        session.set_reading(reading);
        let candidates = session.candidates(20);
        candidates.into_iter().map(|c| c.text).collect()
    }

    #[test]
    fn a_name_that_sounds_like_a_phrase_does_not_take_its_place() {
        // `今日はいい` costs 7600, and a name 1300 more than its own cost.
        let (reading, phrase) = ("きょうはいい", "今日はいい");
        let mut names = [name(reading, 4000)];
        assert_eq!(conversions(names[0].clone(), reading)[0], NAME);

        let raised = raise_mini(&mut names);
        assert_eq!(names[0].cost, 7600 - 1300 + 1000);
        assert_eq!(
            raised,
            [Raised {
                index: 0,
                cost: 4000,
                phrase: phrase.to_string(),
            }]
        );
        // Within a sentence as well, and the name can still be chosen.
        let [name] = names;
        let candidates = conversions(name.clone(), reading);
        assert_eq!(candidates[0], phrase);
        assert!(candidates.iter().any(|c| c == NAME), "{candidates:?}");
        assert_eq!(conversions(name, "きょうはいいてんき")[0], "今日はいい天気");
    }

    #[test]
    fn only_a_phrase_that_is_not_much_dearer_counts() {
        // On its own the name costs 4600, 3000 less than the phrase.
        assert_eq!(raised("きょうはいい", 3300), 3300);
        assert_eq!(raised("きょうはいい", 3301), 7300);
        // No cost is lowered.
        assert_eq!(raised("きょうはいい", 7299), 7300);
        assert_eq!(raised("きょうはいい", 7300), 7300);
        assert_eq!(raised("きょうはいい", 9000), 9000);
    }

    #[test]
    fn only_ordinary_words_with_grammar_are_a_phrase() {
        // One verb is one. Nouns alone are not, nor is a word that the
        // dictionary does not have, nor what begins with a particle.
        assert_eq!(raised("はしる", 4000), 5300 - 1300 + 1000);
        for reading in ["きょうと", "きょうてんき", "ぬぬはいい", "のはしる"] {
            assert_eq!(raised(reading, 6000), 6000, "{reading}");
        }

        let parts = [Part::Other, Part::Function, Part::Inflected, Part::Name];
        let [other, function, inflected, name] = [0, 1, 2, 3].map(Some);
        for (words, expected) in [
            (&[inflected][..], true),
            (&[other, function, other], true),
            (&[other, inflected], true),
            (&[other, other], false),
            (&[function, inflected], false),
            (&[name, function, inflected], false),
            (&[other, function, name], false),
            (&[other, function, None], false),
        ] {
            assert_eq!(is_phrase(words, &parts), expected, "{words:?}");
        }
    }

    #[test]
    fn the_parts_come_from_the_names_of_the_classes() {
        let id_def = "\
0 BOS/EOS,*,*,*,*,*,*
1 助詞,係助詞,*,*,*,*,は
2 助動詞,*,*,*,特殊・ダ,基本形,だ
3 動詞,自立,*,*,一段,基本形,*
4 形容詞,自立,*,*,形容詞・アウオ段,基本形,*
5 名詞,一般,*,*,*,*,*
6 名詞,固有名詞,人名,一般,*,*,*
7 名詞,接尾,人名,*,*,*,さん
8 名詞,接尾,一般,*,*,*,*
";
        assert_eq!(
            parts(id_def, 10),
            [
                Part::Other,
                Part::Function,
                Part::Function,
                Part::Inflected,
                Part::Inflected,
                Part::Other,
                Part::Name,
                Part::Name,
                Part::Other,
                Part::Other,
            ]
        );
    }

    #[test]
    fn each_name_is_judged_alone_and_in_order() {
        // More names than threads, readings repeated, and the same result
        // as one by one.
        let readings = ["きょうはいい", "きょうと", "はしる", "にわ"];
        let mut names: Vec<RawEntry> = (0..60)
            .map(|i| name(readings[i / 3 % 4], 3000 + 100 * i as i16))
            .collect();
        let alone: Vec<i16> = names.iter().map(|n| raised(&n.reading, n.cost)).collect();
        let before: Vec<i16> = names.iter().map(|n| n.cost).collect();
        let raised = raise_mini(&mut names);
        let after: Vec<i16> = names.iter().map(|n| n.cost).collect();
        assert_eq!(after, alone);
        let changed: Vec<(usize, i16)> = (0..60)
            .filter(|&i| before[i] != after[i])
            .map(|i| (i, before[i]))
            .collect();
        assert!(changed.len() > 8, "{changed:?}");
        let noted: Vec<(usize, i16)> = raised.iter().map(|r| (r.index, r.cost)).collect();
        assert_eq!(noted, changed);
        assert!(raise_mini(&mut []).is_empty());
    }
}
