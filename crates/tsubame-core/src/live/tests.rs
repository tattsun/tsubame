//! The display policy, on the hand-written test dictionary. No model: the
//! verifications are written out by the tests.

// A change or a doubt is a range of words, and a verification has a list
// of them: `[0..1]` is a list of one range here, never a list of numbers.
#![allow(clippy::single_range_in_vec_init)]

mod pending;

use std::time::Duration;

use super::*;
use crate::convert::{Request, Segment, Session, convert};
use crate::romaji::Composer;
use crate::testutil::{NOUN, mini_dict};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

const NO_KEYS: Pending<'static> = Pending {
    keys: "",
    alone: "",
};
const K: Pending<'static> = Pending {
    keys: "k",
    alone: "",
};

/// A composition being typed: a session, a policy and a clock.
struct Desk {
    session: Session,
    live: Live,
    now: Duration,
    revision: u64,
    kana: String,
    /// Time between keys of `kana()`.
    pace: Duration,
}

impl Desk {
    fn new(spec: &str) -> Desk {
        Desk::with(Config::parse(spec).unwrap(), true)
    }

    fn with(config: Config, verification: bool) -> Desk {
        Desk {
            session: Session::new(mini_dict()),
            live: Live::new(config, verification),
            now: Duration::ZERO,
            revision: 0,
            kana: String::new(),
            pace: ms(100),
        }
    }

    /// Types kana, one character per key, `pace` apart.
    fn kana(&mut self, text: &str) -> Step {
        let mut step = Step::default();
        for ch in text.chars() {
            self.now += self.pace;
            self.kana.push(ch);
            step = self.set();
        }
        step
    }

    /// Types romaji keys through `composer`, `pace` apart, as the engine
    /// host does: the policy is given the kana and the keys still pending.
    fn romaji(&mut self, composer: &mut Composer, keys: &str) -> Step {
        let mut step = Step::default();
        for key in keys.chars() {
            self.now += self.pace;
            composer.push(key);
            self.kana = composer.kana().to_string();
            self.revision += 1;
            self.session.set_reading(&self.kana);
            step = self.live.typed(
                self.now,
                &mut self.session,
                self.revision,
                Pending {
                    keys: composer.pending(),
                    alone: composer.alone(),
                },
            );
        }
        step
    }

    /// What the frontend shows: the text, then the pending keys.
    fn shown(&self) -> String {
        format!("{}{}", self.live.text(), self.live.pending())
    }

    fn backspace(&mut self) -> Step {
        self.now += self.pace;
        self.kana.pop();
        self.set()
    }

    fn set(&mut self) -> Step {
        self.revision += 1;
        self.session.set_reading(&self.kana);
        self.live
            .typed(self.now, &mut self.session, self.revision, NO_KEYS)
    }

    /// Lets time pass, waking the policy whenever it asked to be woken.
    fn wait(&mut self, time: Duration) -> bool {
        let until = self.now + time;
        let mut changed = false;
        let mut wake = self.live.tick(self.now, &mut self.session).wake;
        let mut rounds = 0;
        while let Some(at) = wake.filter(|at| *at <= until) {
            assert!(at > self.now, "a wake-up must lie in the future");
            self.now = at;
            let step = self.live.tick(self.now, &mut self.session);
            changed |= step.changed;
            wake = step.wake;
            rounds += 1;
            assert!(rounds < 100, "the policy keeps waking itself");
        }
        self.now = until;
        changed
    }

    /// A verification of `reading` as `words` ("reading/surface" each), for
    /// the current revision, complete and fully confirmed.
    fn verify(&mut self, words: &[&str]) -> Step {
        self.verify_as(self.revision, words, usize::MAX, true)
    }

    fn verify_as(
        &mut self,
        revision: u64,
        words: &[&str],
        confirmed: usize,
        complete: bool,
    ) -> Step {
        let segments = segments(words);
        let reading: String = segments.iter().map(|s| s.reading.as_str()).collect();
        let text: usize = segments.iter().map(|s| s.surface.len()).sum();
        self.live.verified(
            self.now,
            &mut self.session,
            &Verification {
                revision,
                reading: &reading,
                words: &segments,
                confirmed: confirmed.min(text),
                complete,
                doubts: &[],
                changes: &[],
            },
        )
    }

    /// A verification of the current revision, as [`Desk::verify`], that
    /// was unsure of some of its words: (word indices, alternative).
    fn verify_doubting(
        &mut self,
        words: &[&str],
        doubts: &[(std::ops::Range<usize>, Option<&str>)],
    ) -> Step {
        self.verify_with(words, doubts, &[])
    }

    /// A verification of the current revision, as [`Desk::verify`], that
    /// changed some of the dictionary's words (word indices).
    fn verify_changing(&mut self, words: &[&str], changes: &[std::ops::Range<usize>]) -> Step {
        self.verify_with(words, &[], changes)
    }

    fn verify_with(
        &mut self,
        words: &[&str],
        doubts: &[(std::ops::Range<usize>, Option<&str>)],
        changes: &[std::ops::Range<usize>],
    ) -> Step {
        let segments = segments(words);
        let reading: String = segments.iter().map(|s| s.reading.as_str()).collect();
        let doubts: Vec<Doubt> = doubts
            .iter()
            .map(|(words, alternative)| Doubt {
                words: words.clone(),
                alternative: alternative.map(str::to_string),
            })
            .collect();
        self.live.verified(
            self.now,
            &mut self.session,
            &Verification {
                revision: self.revision,
                reading: &reading,
                words: &segments,
                confirmed: usize::MAX,
                complete: true,
                doubts: &doubts,
                changes,
            },
        )
    }

    fn text(&self) -> String {
        self.live.text()
    }

    /// The display with its words separated and marked: `-` kana, `?` draft,
    /// `+` verified, `!` manual, then `#` when settled, `~` when the model
    /// was unsure of it and `^` when the model changed it.
    fn marked(&self) -> String {
        self.live
            .pieces()
            .iter()
            .map(|piece| {
                let mark = match piece.state {
                    State::Kana => '-',
                    State::Draft => '?',
                    State::Verified => '+',
                    State::Manual => '!',
                };
                format!(
                    "{}{mark}{}{}{}",
                    piece.text,
                    if piece.settled { "#" } else { "" },
                    if piece.unsure { "~" } else { "" },
                    if piece.model_changed { "^" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn segments(words: &[&str]) -> Vec<Segment> {
    words
        .iter()
        .map(|word| {
            let (reading, surface) = word.split_once('/').expect("reading/surface");
            Segment {
                reading: reading.to_string(),
                surface: surface.to_string(),
                known: true,
            }
        })
        .collect()
}

/// The promises that hold for every configuration and every sequence of
/// events, checked after each one of a long random sequence.
#[test]
fn the_promises_hold_whatever_happens() {
    // A small generator of its own: the test must not depend on anything
    // but the seed.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }
    const WORDS: [&str; 12] = [
        "きょう",
        "は",
        "いい",
        "てんき",
        "です",
        "ね",
        "わたし",
        "の",
        "にわとり",
        "が",
        "とうきょうと",
        "はしる",
    ];
    let specs = [
        "steady",
        "eager",
        "calm",
        "held",
        "raw",
        "steady,settle=2,window=4,freeze-unverified=on",
        "calm,freeze-verified=on,patience=150,pause=120",
        "eager,tail=confident:1500,freeze-after=300,stale=drop,interrupt=on",
        "steady,min=3,window=0,budget=off",
        "held,keep-last=on,stale=salvage,hold=1",
    ];
    for (number, spec) in specs.iter().enumerate() {
        for seed in 1..=6u64 {
            let mut rng = Rng(seed * 0x9e37_79b9 + number as u64);
            let mut unsure = Rng(seed * 0x85eb_ca6b + number as u64);
            let mut desk = Desk::with(Config::parse(spec).unwrap(), seed % 3 != 0);
            // The readings that had a revision, for late verifications.
            let mut history: Vec<(u64, String)> = Vec::new();
            // What the user decided, as (characters, text).
            let mut decided: Vec<(usize, String)> = Vec::new();
            for step in 0..400 {
                let context = format!("{spec}, seed {seed}, step {step}");
                let before = desk.live.pieces();
                let before_text = desk.text();
                let locked_before = desk.live.locked_text();
                let selecting = desk.live.is_selecting();
                let mut reading_changed = false;
                let mut deleted = false;
                let mut redecided = false;
                match rng.below(20) {
                    0..=8 if !selecting => {
                        let word = WORDS[rng.below(WORDS.len())];
                        let count = 1 + rng.below(word.chars().count());
                        // Now and then a burst, faster than anybody types.
                        desk.pace = match rng.below(8) {
                            0 => ms(3),
                            _ => ms(40 + 60 * rng.below(5) as u64),
                        };
                        desk.kana(&word.chars().take(count).collect::<String>());
                        history.push((desk.revision, desk.kana.clone()));
                        reading_changed = true;
                    }
                    9..=10 if !selecting && !desk.kana.is_empty() => {
                        for _ in 0..1 + rng.below(3) {
                            if !desk.kana.is_empty() {
                                desk.backspace();
                            }
                        }
                        history.push((desk.revision, desk.kana.clone()));
                        let n = desk.kana.chars().count();
                        let mut at = 0;
                        decided.retain(|(chars, _)| {
                            at += chars;
                            at <= n
                        });
                        reading_changed = true;
                        deleted = true;
                    }
                    11..=12 => {
                        desk.wait(ms(50 * (1 + rng.below(12) as u64)));
                    }
                    13..=16 if !history.is_empty() => {
                        // A verification of the current reading or an older
                        // one: one of the dictionary's better candidates,
                        // read by the model to some point.
                        let pick = history.len() - 1 - rng.below(history.len().min(4));
                        let (revision, reading) = history[pick].clone();
                        if reading.is_empty() {
                            continue;
                        }
                        let mut candidates =
                            convert(&mini_dict(), &Request::new(&reading).n_best(4));
                        let candidate = candidates.swap_remove(rng.below(candidates.len()));
                        let confirmed = if rng.below(3) == 0 {
                            rng.below(candidate.text.len() + 1)
                        } else {
                            candidate.text.len()
                        };
                        // Now and then the model is unsure of a word or two
                        // (drawn apart, so the events stay as they were).
                        let words = candidate.segments.len();
                        let mut doubts = Vec::new();
                        if words > 0 && unsure.below(2) == 0 {
                            let first = unsure.below(words);
                            let end = first + 1 + unsure.below(words - first);
                            doubts.push(Doubt {
                                words: first..end,
                                alternative: (unsure.below(2) == 0).then(|| "別".to_string()),
                            });
                        }
                        // And has changed a word or two of the dictionary's.
                        let mut changes = Vec::new();
                        if words > 0 && unsure.below(2) == 0 {
                            let first = unsure.below(words);
                            changes.push(first..first + 1 + unsure.below(words - first));
                        }
                        let result = Verification {
                            revision,
                            reading: &reading,
                            words: &candidate.segments,
                            confirmed,
                            complete: confirmed == candidate.text.len() && rng.below(4) != 0,
                            doubts: &doubts,
                            changes: &changes,
                        };
                        let step = desk.live.verified(desk.now, &mut desk.session, &result);
                        if selecting {
                            assert!(!step.changed && step.verify.is_none(), "{context}");
                        }
                    }
                    17 if !before.is_empty() => {
                        // The user decides the first few words: as shown, or
                        // as something no dictionary has.
                        let count = 1 + rng.below(before.len().min(3));
                        decided = before[..count]
                            .iter()
                            .map(|piece| {
                                let text = match rng.below(3) {
                                    0 => "自作".to_string(),
                                    _ => piece.text.clone(),
                                };
                                (piece.end - piece.start, text)
                            })
                            .collect();
                        let phrases: Vec<Decided<'_>> = decided
                            .iter()
                            .map(|(chars, text)| Decided {
                                chars: *chars,
                                text,
                            })
                            .collect();
                        desk.live.decide(desk.now, &mut desk.session, &phrases);
                        redecided = true;
                    }
                    18 => {
                        let on = !selecting;
                        desk.live.set_selecting(desk.now, &mut desk.session, on);
                    }
                    19 => {
                        let planned = desk.live.planned_text();
                        desk.live.flush(desk.now, &mut desk.session);
                        if !selecting {
                            assert_eq!(desk.text(), planned, "{context}");
                        }
                    }
                    _ => {
                        desk.now += ms(10);
                        desk.live.tick(desk.now, &mut desk.session);
                    }
                }

                // The display covers the reading, word after word.
                let pieces = desk.live.pieces();
                let reading: Vec<char> = desk.kana.chars().collect();
                let mut at = 0;
                for piece in &pieces {
                    assert_eq!(piece.start, at, "{context}");
                    assert!(piece.end > piece.start, "{context}");
                    assert_eq!(
                        piece.reading,
                        reading[piece.start..piece.end].iter().collect::<String>(),
                        "{context}"
                    );
                    if piece.state == State::Kana {
                        assert_eq!(piece.text, piece.reading, "{context}");
                        assert!(!piece.settled, "{context}");
                    }
                    // A mark is on what the model read, never on kana or
                    // on what the user decided.
                    if piece.unsure || piece.model_changed {
                        assert_eq!(piece.state, State::Verified, "{context}");
                    }
                    at = piece.end;
                }
                assert_eq!(at, reading.len(), "{context}");
                let text = desk.text();
                assert_eq!(
                    text,
                    pieces.iter().map(|p| p.text.as_str()).collect::<String>()
                );

                // What the user decided is on screen, untouched.
                let manual: String = decided.iter().map(|(_, text)| text.as_str()).collect();
                assert!(text.starts_with(&manual), "{context}: {text} / {manual}");
                // What is locked is what is displayed, and stays locked for
                // as long as nothing is deleted or decided anew.
                let locked = desk.live.locked_text();
                assert!(text.starts_with(&locked), "{context}");
                if !deleted && !redecided {
                    assert!(locked.starts_with(&locked_before), "{context}");
                }
                // While the user is choosing, nothing moves but what they
                // choose.
                if selecting && desk.live.is_selecting() && !redecided {
                    assert_eq!(pieces, before, "{context}");
                }
                // Converted text never goes back to kana while its reading
                // stands.
                if !deleted && !redecided {
                    let was: Vec<bool> = before
                        .iter()
                        .flat_map(|p| std::iter::repeat_n(p.text != p.reading, p.end - p.start))
                        .collect();
                    let is: Vec<bool> = pieces
                        .iter()
                        .flat_map(|p| std::iter::repeat_n(p.state != State::Kana, p.end - p.start))
                        .collect();
                    for (index, was) in was.iter().enumerate() {
                        assert!(
                            !was || is[index],
                            "{context}: character {index} went back to kana \
                             ({before_text} -> {text})"
                        );
                    }
                }
                let _ = reading_changed;
            }
            // Left alone, the policy comes to rest.
            desk.live.set_selecting(desk.now, &mut desk.session, false);
            desk.wait(ms(5000));
            let rested = desk.live.pieces();
            assert!(!desk.wait(ms(5000)), "{spec}: still changing after 5 s");
            assert_eq!(desk.live.pieces(), rested);
        }
    }
}

// Most scenarios below name every setting they depend on, starting from
// `held` (everything shown at once, nothing frozen), so that they keep
// meaning the same when a preset's defaults are tuned. Those about a preset
// start from that preset.

#[test]
fn the_dictionary_alone_gives_a_live_conversion() {
    let mut desk = Desk::with(Config::parse("held").unwrap(), false);
    let step = desk.kana("きょうはいいてんき");
    assert_eq!(desk.marked(), "今日? は? いい? 天気?");
    // No model: nobody to ask, nothing to wait for.
    assert_eq!(step.verify, None);
    assert_eq!(step.wake, None);
    assert!(!desk.wait(ms(5000)));

    // `tail=kana` means "wait for the model"; without one nothing waits.
    let mut desk = Desk::with(Config::parse("held,tail=kana,patience=off").unwrap(), false);
    desk.kana("きょうは");
    assert_eq!(desk.marked(), "今日? は?");
}

#[test]
fn the_word_at_the_cursor_waits_for_the_next_word_or_a_pause() {
    let mut desk = Desk::with(Config::parse("held,hold=1,pause=350").unwrap(), false);
    desk.kana("きょう");
    assert_eq!(desk.marked(), "きょう-");
    // The next word starts: the one before it converts.
    let step = desk.kana("は");
    assert_eq!(desk.marked(), "今日? は-");
    assert_eq!(step.wake, Some(desk.now + ms(350)));
    desk.kana("にわ");
    assert_eq!(desk.marked(), "今日? は? にわ-");
    // Not a pause yet.
    assert!(!desk.wait(ms(349)));
    // A pause: everything converts.
    assert!(desk.wait(ms(1)));
    assert_eq!(desk.marked(), "今日? は? 庭?");
    // Typing on, what was shown converted is not taken back to kana: the
    // word that grows stays converted, as whatever it has become.
    desk.kana("と");
    let grown = desk.marked();
    assert!(!grown.contains("にわ"), "{grown}");
    desk.kana("り");
    assert_eq!(desk.marked(), "今日? は? 鶏?");
    desk.kana("が");
    assert_eq!(desk.marked(), "今日? は? 鶏? が-");
}

#[test]
fn more_than_one_word_can_be_held_back() {
    let mut desk = Desk::with(Config::parse("held,hold=2,pause=350").unwrap(), false);
    desk.kana("きょうは");
    assert_eq!(desk.marked(), "きょう- は-");
    desk.kana("にわ");
    assert_eq!(desk.marked(), "今日? は- にわ-");
    desk.wait(ms(350));
    assert_eq!(desk.marked(), "今日? は? 庭?");
}

#[test]
fn the_default_shows_a_word_once_as_the_model_read_it() {
    // A model that answers 20 ms after each key.
    let mut desk = Desk::new("steady");
    desk.kana("きょう");
    desk.now += ms(20);
    desk.verify(&["きょう/今日"]);
    // The word at the cursor is not shown converted, verified or not.
    assert_eq!(desk.marked(), "きょう-");
    desk.now -= ms(20);
    let step = desk.kana("は");
    // The next word has begun. The dictionary would write 今日 now; the
    // display waits for the model instead, for at most 150 ms.
    assert_eq!(desk.marked(), "きょう- は-");
    assert_eq!(step.wake, Some(desk.now + ms(150)));
    desk.now += ms(20);
    assert!(desk.verify(&["きょう/京", "は/は"]).changed);
    assert_eq!(desk.marked(), "京+ は-");

    // A model that takes 400 ms: the draft after 150 ms, corrected later.
    let mut desk = Desk::new("steady");
    desk.kana("きょうは");
    let revision = desk.revision;
    assert!(desk.wait(ms(150)));
    assert_eq!(desk.marked(), "今日? は-");
    desk.wait(ms(250));
    desk.verify_as(revision, &["きょう/京", "は/は"], usize::MAX, true);
    assert_eq!(desk.marked(), "京+ は+");

    // No model: the draft at once, one word behind the cursor.
    let mut desk = Desk::with(Config::steady(), false);
    desk.kana("きょうは");
    assert_eq!(desk.marked(), "今日? は-");
}

#[test]
fn enter_shows_what_was_held_back() {
    // Held back at the cursor.
    let mut desk = Desk::with(Config::parse("held,hold=1,pause=350").unwrap(), false);
    desk.kana("きょうはにわ");
    assert_eq!(desk.marked(), "今日? は? にわ-");
    assert_eq!(desk.live.planned_text(), "今日は庭");
    let step = desk.live.flush(desk.now, &mut desk.session);
    assert!(step.changed);
    assert_eq!(desk.marked(), "今日? は? 庭?");
    // Nothing new the second time: the frontend can commit.
    assert!(!desk.live.flush(desk.now, &mut desk.session).changed);
    // The next key is typing again.
    desk.kana("が");
    assert_eq!(desk.marked(), "今日? は? 庭? が-");

    // Waiting for the model.
    let mut desk = Desk::new("held,tail=kana,patience=off");
    desk.kana("きょうは");
    assert_eq!(desk.marked(), "きょう- は-");
    assert!(desk.live.flush(desk.now, &mut desk.session).changed);
    assert_eq!(desk.marked(), "今日? は?");
    // The verification still corrects it if it arrives before the commit.
    desk.verify(&["きょうは/教派"]);
    assert_eq!(desk.marked(), "教派+");

    // A single character is not converted by this either.
    let mut desk = Desk::with(Config::parse("held,min=2").unwrap(), false);
    desk.kana("は");
    assert!(!desk.live.flush(desk.now, &mut desk.session).changed);
    assert_eq!(desk.live.planned_text(), "は");
}

/// The planned text comes with the words it is made of, for whoever has to
/// cut it into phrases: the words held back in kana too.
#[test]
fn the_planned_text_is_the_planned_words() {
    let mut desk = Desk::with(Config::parse("held,hold=1,pause=350").unwrap(), false);
    assert!(desk.live.planned_words().is_empty());
    desk.kana("きょうはにわ");
    assert_eq!(desk.marked(), "今日? は? にわ-");
    let word = |chars: usize, text: &str| (chars, text.to_string());
    assert_eq!(
        desk.live.planned_words(),
        [word(3, "今日"), word(1, "は"), word(2, "庭")]
    );
    // A reading too short to convert is planned as it is.
    let mut desk = Desk::with(Config::parse("held,min=4").unwrap(), false);
    desk.kana("にわ");
    assert_eq!(desk.live.planned_words(), [word(2, "にわ")]);
}

/// Laughter typed in romaji, key by key as the engine host gives it to the
/// policy: the first `w` is pending, shown as typed; from the second on the
/// run is letters in the reading, which pass through the conversion, and
/// never a small tsu.
#[test]
fn laughter_is_shown_as_letters_while_it_is_typed() {
    let mut desk = Desk::with(Config::parse("held,hold=1,pause=350").unwrap(), false);
    let mut composer = Composer::new();
    let mut shown = Vec::new();
    for key in "kyouhawww".chars() {
        desk.romaji(&mut composer, &key.to_string());
        shown.push(desk.shown());
    }
    assert!(shown.iter().all(|s| !s.contains('っ')), "{shown:?}");
    assert_eq!(shown[6..], ["今日はw", "今日はｗｗ", "今日はｗｗｗ"]);
    // The held run is letters of the reading, with nothing pending.
    assert_eq!(desk.live.pending(), "");
    assert_eq!(desk.session.reading(), "きょうはｗｗｗ");
    // Enter: the policy converts what it holds, and the letters are
    // committed as they are shown.
    desk.live.flush(desk.now, &mut desk.session);
    assert_eq!(desk.shown(), "今日はｗｗｗ");
    assert_eq!(composer.reading(), "きょうはｗｗｗ");

    // Punctuation ends the run: the letters stay.
    desk.romaji(&mut composer, ".");
    assert_eq!(desk.live.pending(), "");
    assert_eq!(desk.session.reading(), "きょうはｗｗｗ。");
    desk.live.flush(desk.now, &mut desk.session);
    assert_eq!(desk.shown(), "今日はｗｗｗ。");

    // Laughter before a word: the last `w` begins it.
    let mut desk = Desk::with(Config::parse("eager").unwrap(), false);
    let mut composer = Composer::new();
    desk.romaji(&mut composer, "wwwwatasi");
    assert_eq!(desk.session.reading(), "ｗｗｗわたし");
    assert_eq!(desk.shown(), "ｗｗｗ私");
    // A doubled consonant before a kana is a small tsu.
    let mut desk = Desk::with(Config::parse("eager").unwrap(), false);
    let mut composer = Composer::new();
    desk.romaji(&mut composer, "kyouhawwatasi");
    assert_eq!(desk.session.reading(), "きょうはっわたし");
}

#[test]
fn a_draft_can_be_made_to_prove_itself_first() {
    let mut desk = Desk::with(Config::parse("held,settle=2,pause=350").unwrap(), false);
    // `き` and `ょ` are the draft of a half-typed word; neither lasts.
    desk.kana("きょ");
    assert_eq!(desk.marked(), "き- ょ-");
    desk.kana("う");
    assert_eq!(desk.marked(), "きょう-");
    desk.kana("は");
    assert_eq!(desk.marked(), "きょう- は-");
    // 今日 has now stayed the draft's choice for two more kana.
    desk.kana("い");
    assert_eq!(desk.marked(), "今日? は- い-");
    // A pause shows the rest as well.
    desk.wait(ms(350));
    assert_eq!(desk.marked(), "今日? は? 胃?");
}

#[test]
fn a_verified_word_has_to_prove_itself_as_well() {
    let mut desk = Desk::new("held,settle=2,pause=350");
    desk.kana("きょうは");
    desk.verify(&["きょう/今日", "は/は"]);
    // The model agrees, but きょう has only been a word for one more kana:
    // it could still be the start of a longer one.
    assert_eq!(desk.marked(), "きょう- は-");
    desk.kana("い");
    assert_eq!(desk.marked(), "今日+ は- い-");
    // A pause shows everything, as always.
    desk.wait(ms(350));
    assert_eq!(desk.marked(), "今日+ は? 胃?");
}

#[test]
fn a_single_character_is_left_alone() {
    let mut desk = Desk::with(Config::parse("held,min=2").unwrap(), false);
    desk.kana("は");
    desk.wait(ms(5000));
    assert_eq!(desk.marked(), "は-");
    // Not even a verification converts it.
    let mut desk = Desk::new("held,min=2");
    desk.kana("は");
    desk.verify(&["は/歯"]);
    assert_eq!(desk.marked(), "は-");
    desk.kana("し");
    assert_eq!(desk.marked(), "橋?");

    let mut desk = Desk::with(Config::parse("held,min=1").unwrap(), false);
    desk.kana("い");
    assert_eq!(desk.marked(), "胃?");
}

#[test]
fn every_change_of_the_reading_orders_a_verification() {
    let mut desk = Desk::new("held,interrupt=on,budget=120");
    let step = desk.kana("きょ");
    assert_eq!(
        step.verify,
        Some(Order {
            revision: 2,
            locked: String::new(),
            interrupt: true,
            budget: Some(ms(120)),
        })
    );
    // A key that only changes the pending romaji changes no reading.
    desk.now += ms(100);
    let step = desk
        .live
        .typed(desk.now, &mut desk.session, desk.revision, K);
    assert_eq!(step.verify, None);
    assert!(step.changed);
    assert_eq!(desk.live.pending(), "k");
    assert_eq!(desk.text(), "きょ");

    let mut desk = Desk::new("held,interrupt=off,budget=off");
    let order = desk.kana("き").verify.unwrap();
    assert!(!order.interrupt);
    assert_eq!(order.budget, None);
}

#[test]
fn drafts_keep_to_what_was_verified() {
    let mut desk = Desk::new("held,keep=on");
    desk.kana("きょうは");
    assert_eq!(desk.marked(), "今日? は?");
    // The model reads it as one word (the tests' model is told so).
    assert!(desk.verify(&["きょうは/教派"]).changed);
    assert_eq!(desk.marked(), "教派+");
    // The word at the end of a verification may still grow, so it is only
    // kept once another word has followed it and that was verified too.
    desk.kana("いい");
    desk.verify(&["きょうは/教派", "いい/良い"]);
    assert_eq!(desk.marked(), "教派+ 良い+");
    desk.kana("てんき");
    // 教派 stays; 良い touched the end of what was verified and is the
    // dictionary's again until the next verification.
    assert_eq!(desk.marked(), "教派+ いい天気?");

    // Without `keep` the dictionary's own draft comes back on every key.
    let mut desk = Desk::new("raw");
    desk.kana("きょうは");
    desk.verify(&["きょうは/教派"]);
    assert_eq!(desk.marked(), "教派+");
    desk.kana("い");
    assert_eq!(desk.marked(), "今日? は? 胃?");
}

#[test]
fn the_last_verified_word_is_kept_if_the_draft_still_ends_a_word_there() {
    let mut desk = Desk::new("held,keep-last=on");
    desk.kana("きょうは");
    desk.verify(&["きょう/京", "は/は"]);
    assert_eq!(desk.marked(), "京+ は+");
    // は could have grown into はし; it did not, the draft starts a new
    // word after it, so it stays as the model read it.
    desk.kana("い");
    assert_eq!(desk.marked(), "京+ は+ 胃?");
    // いい is one word to the draft: the verified い before it is gone.
    desk.verify(&["きょう/京", "は/は", "い/胃"]);
    assert_eq!(desk.marked(), "京+ は+ 胃+");
    desk.kana("い");
    assert_eq!(desk.marked(), "京+ は+ いい?");

    // The same for a verification that arrives one key late.
    let mut desk = Desk::new("held,keep-last=on,stale=salvage");
    desk.kana("きょうはいい");
    let revision = desk.revision;
    desk.kana("て");
    desk.verify_as(revision, &["きょうは/教派", "いい/良い"], usize::MAX, true);
    assert_eq!(desk.marked(), "教派+ 良い+ て?");

    // Off, the word at the end is the dictionary's again.
    let mut desk = Desk::new("held,keep-last=off");
    desk.kana("きょうはいい");
    desk.verify(&["きょうは/教派", "いい/良い"]);
    desk.kana("て");
    assert_eq!(desk.marked(), "教派+ いい? て?");
}

#[test]
fn a_late_verification_is_used_as_far_as_it_still_applies() {
    let late = |spec: &str| {
        let mut desk = Desk::new(spec);
        desk.kana("きょうはいい");
        let revision = desk.revision;
        // The user types on before the result for `きょうはいい` arrives.
        desk.kana("てんき");
        let step = desk.verify_as(revision, &["きょうは/教派", "いい/良い"], usize::MAX, true);
        (desk.marked(), step.changed)
    };
    // 教派 lies before the point where the reading changed; 良い touched it.
    assert_eq!(
        late("held,stale=salvage"),
        ("教派+ いい天気?".to_string(), true)
    );
    assert_eq!(
        late("held,stale=drop"),
        ("今日? は? いい? 天気?".to_string(), false)
    );

    // A result that is older than one already applied is ignored.
    let mut desk = Desk::new("held,stale=salvage");
    desk.kana("きょうは");
    let old = desk.revision;
    desk.kana("いい");
    desk.verify(&["きょう/今日", "は/は", "いい/良い"]);
    assert!(
        !desk
            .verify_as(old, &["きょうは/教派"], usize::MAX, true)
            .changed
    );
    assert_eq!(desk.marked(), "今日+ は+ 良い+");

    // After a backspace, only what lies before the deleted part counts.
    let mut desk = Desk::new("held,stale=salvage");
    desk.kana("きょうはいい");
    let revision = desk.revision;
    desk.backspace();
    desk.backspace();
    desk.verify_as(
        revision,
        &["きょう/京", "は/は", "いい/良い"],
        usize::MAX,
        true,
    );
    // は now touches the end and may grow into another word; only 京 lies
    // safely before it.
    assert_eq!(desk.marked(), "京+ は?");
}

#[test]
fn only_what_the_model_has_read_counts_as_verified() {
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    // Out of time after `教派良`: the rest of the text is unread.
    let step = desk.verify_as(
        desk.revision,
        &["きょうは/教派", "いい/良い", "てんき/転機"],
        "教派良".len(),
        false,
    );
    assert_eq!(desk.marked(), "教派+ いい天気?");
    // Ask again: the reading stands and the last request got somewhere.
    assert_eq!(
        step.verify.as_ref().map(|o| o.revision),
        Some(desk.revision)
    );
    // The same again: no further, so no further request.
    let step = desk.verify_as(
        desk.revision,
        &["きょうは/教派", "いい/良い", "てんき/転機"],
        "教派良".len(),
        false,
    );
    assert_eq!(step.verify, None);
    // Further: asked again.
    let step = desk.verify_as(
        desk.revision,
        &["きょうは/教派", "いい/良い", "てんき/転機"],
        "教派良い".len(),
        false,
    );
    assert!(step.verify.is_some());
    assert_eq!(desk.marked(), "教派+ 良い+ 天気?");
    // Done.
    let step = desk.verify(&["きょうは/教派", "いい/良い", "てんき/転機"]);
    assert_eq!(step.verify, None);
    assert_eq!(desk.marked(), "教派+ 良い+ 転機+");
}

#[test]
fn text_far_behind_the_cursor_is_frozen() {
    let mut desk = Desk::new("held,window=6,freeze-unverified=on");
    desk.kana("きょうはいい");
    assert_eq!(desk.live.locked_text(), "");
    let step = desk.kana("てんき");
    // 今日 ends six kana behind the cursor.
    assert_eq!(desk.marked(), "今日?# は? いい? 天気?");
    assert_eq!(desk.live.locked_text(), "今日");
    // The model is told, so that it does not argue with what cannot move.
    assert_eq!(step.verify.unwrap().locked, "今日");

    // A verification that wants it otherwise changes only what is free.
    desk.verify(&["きょう/京", "は/は", "いい/良い", "てんき/転機"]);
    assert_eq!(desk.marked(), "今日?# は+ 良い+ 転機+");
    // One whose words do not line up with the frozen text is not used.
    let mut other = Desk::new("held,window=6,freeze-unverified=on");
    other.kana("きょうはいいてんき");
    assert!(
        !other
            .verify(&["きょうは/教派", "いい/良い", "てんき/転機"])
            .changed
    );
    assert_eq!(other.marked(), "今日?# は? いい? 天気?");

    // Deleting back into frozen text releases it.
    for _ in 0..7 {
        desk.backspace();
    }
    assert_eq!(desk.kana, "きょ");
    assert_eq!(desk.live.locked_text(), "");

    // Unless told otherwise, only verified text freezes: a draft the model
    // has not read yet can still be corrected, however old.
    let mut desk = Desk::new("held,window=5,freeze-unverified=off");
    desk.kana("きょうはいいてんき");
    assert_eq!(desk.live.locked_text(), "");
    desk.verify(&["きょうは/教派", "いい/良い", "てんき/転機"]);
    assert_eq!(desk.marked(), "教派+# 良い+ 転機+");
}

#[test]
fn text_that_has_stood_long_enough_is_frozen() {
    let mut desk = Desk::new("held,freeze-after=500,freeze-unverified=on");
    desk.kana("きょうは");
    desk.wait(ms(499));
    assert_eq!(desk.live.locked_text(), "");
    // The policy does not ask to be woken for this: nothing on screen
    // changes. It freezes when the next event looks.
    desk.wait(ms(1));
    desk.verify(&["きょうは/教派"]);
    assert_eq!(desk.marked(), "今日?# は?#");
}

#[test]
fn verified_text_can_be_frozen_at_once() {
    let mut desk = Desk::new("held,freeze-verified=on");
    desk.kana("きょうは");
    desk.verify(&["きょうは/教派"]);
    // The last verified word may still grow.
    assert_eq!(desk.marked(), "教派+");
    desk.kana("いい");
    desk.verify(&["きょうは/教派", "いい/良い"]);
    assert_eq!(desk.marked(), "教派+# 良い+");
    // The model changes its mind with more context: too late.
    desk.kana("てんき");
    desk.verify(&["きょう/今日", "は/は", "いい/良い", "てんき/天気"]);
    assert_eq!(desk.marked(), "教派+# 良い+# 天気+");
}

#[test]
fn what_the_user_decided_is_never_overwritten() {
    let mut desk = Desk::new("held,stale=salvage");
    desk.kana("きょうはいいてんき");
    assert_eq!(desk.marked(), "今日? は? いい? 天気?");
    let before = desk.revision;
    // The user picks 京 for the first phrase.
    let step = desk.live.decide(
        desk.now,
        &mut desk.session,
        &[Decided {
            chars: 3,
            text: "京",
        }],
    );
    assert!(step.changed);
    assert_eq!(desk.marked(), "京!# は? いい? 天気?");
    // A new verification is ordered, and told what is decided.
    assert_eq!(step.verify.unwrap().locked, "京");

    // A verification that was on its way before the decision.
    desk.verify_as(
        before,
        &["きょう/今日", "は/は", "いい/良い", "てんき/転機"],
        usize::MAX,
        true,
    );
    assert_eq!(desk.marked(), "京!# は+ 良い+ 転機+");
    // One that reads the start as a single word: nothing of it is used.
    desk.verify(&["きょうは/教派", "いい/いい", "てんき/天気"]);
    assert_eq!(desk.marked(), "京!# は+ 良い+ 転機+");
    // Typing on and waiting do not touch it either.
    desk.kana("ですね");
    desk.wait(ms(5000));
    assert!(desk.text().starts_with("京は"));

    // Deleting into the decided word gives it up; deleting up to it does not.
    let mut desk = Desk::new("held");
    desk.kana("きょうは");
    desk.live.decide(
        desk.now,
        &mut desk.session,
        &[Decided {
            chars: 3,
            text: "京",
        }],
    );
    desk.backspace();
    assert_eq!(desk.marked(), "京!#");
    desk.backspace();
    assert_eq!(desk.marked(), "き? ょ?");
}

#[test]
fn a_decision_can_be_a_word_no_dictionary_has() {
    let mut desk = Desk::new("held");
    desk.kana("きょうはいい");
    desk.live.decide(
        desk.now,
        &mut desk.session,
        &[
            Decided {
                chars: 3,
                text: "KYO",
            },
            Decided {
                chars: 1,
                text: "は",
            },
        ],
    );
    // No path through the lattice starts with `KYO`: the rest is converted
    // on its own.
    assert_eq!(desk.marked(), "KYO!# は!# いい?");
    desk.kana("てんき");
    assert_eq!(desk.marked(), "KYO!# は!# いい天気?");
    desk.verify(&["きょう/今日", "は/は", "いい/良い", "てんき/天気"]);
    assert_eq!(desk.marked(), "KYO!# は!# 良い+ 天気+");

    // Phrases that do not fit the reading are ignored from the first that
    // does not.
    let mut desk = Desk::new("held");
    desk.kana("きょう");
    desk.live.decide(
        desk.now,
        &mut desk.session,
        &[
            Decided {
                chars: 2,
                text: "巨",
            },
            Decided {
                chars: 5,
                text: "x",
            },
        ],
    );
    assert_eq!(desk.marked(), "巨!# 鵜?");
}

#[test]
fn nothing_moves_while_the_user_is_choosing() {
    let mut desk = Desk::new("held,hold=1,pause=350");
    desk.kana("きょうは");
    assert_eq!(desk.marked(), "今日? は-");
    let step = desk.live.set_selecting(desk.now, &mut desk.session, true);
    assert_eq!(step.wake, None);
    // A verification arrives, and the pause passes.
    assert!(!desk.verify(&["きょうは/教派"]).changed);
    assert!(!desk.wait(ms(1000)));
    assert_eq!(desk.marked(), "今日? は-");
    // Closing the list without a choice: the discarded verification is
    // ordered again.
    let step = desk.live.set_selecting(desk.now, &mut desk.session, false);
    assert_eq!(step.verify.map(|order| order.revision), Some(desk.revision));
    assert_eq!(desk.marked(), "今日? は?");
}

#[test]
fn unverified_text_can_wait_in_kana_for_the_model() {
    let mut desk = Desk::new("held,tail=kana,patience=400");
    let step = desk.kana("きょうは");
    assert_eq!(desk.marked(), "きょう- は-");
    assert_eq!(step.wake, Some(desk.now - ms(100) + ms(400)));
    // The model answers: converted once, straight to the verified text.
    desk.verify(&["きょうは/教派"]);
    assert_eq!(desk.marked(), "教派+");

    // The model does not answer: the draft is shown when patience runs
    // out, word by word as each has waited its time.
    let mut desk = Desk::new("held,tail=kana,patience=400");
    desk.kana("きょうは");
    assert!(desk.wait(ms(300)));
    assert_eq!(desk.marked(), "今日? は-");
    desk.wait(ms(100));
    assert_eq!(desk.marked(), "今日? は?");
    // A verification that comes after all still corrects it.
    desk.verify(&["きょうは/教派"]);
    assert_eq!(desk.marked(), "教派+");

    // With no patience it waits for as long as it takes.
    let mut desk = Desk::new("held,tail=kana,patience=off");
    desk.kana("きょうは");
    assert!(!desk.wait(ms(60_000)));
    assert_eq!(desk.marked(), "きょう- は-");
}

#[test]
fn the_draft_can_be_shown_only_where_the_dictionary_is_sure() {
    // 私の名前は: nothing else comes close. 庭 for にわ has 二羽 and に+わ
    // next to it.
    let mut desk = Desk::new("held,tail=confident:2000,patience=off");
    desk.kana("わたしのなまえはにわ");
    assert_eq!(desk.marked(), "私? の? 名前? は? にわ-");
    // A margin of nothing shows every draft.
    let mut desk = Desk::new("held,tail=confident:0,patience=off");
    desk.kana("わたしのなまえはにわ");
    assert_eq!(desk.marked(), "私? の? 名前? は? 庭?");
}

#[test]
fn a_new_composition_starts_from_nothing() {
    let mut desk = Desk::new("held,window=2,freeze-unverified=on");
    desk.kana("きょうはいい");
    assert!(!desk.live.locked_text().is_empty());
    desk.live.reset();
    assert!(desk.live.pieces().is_empty());
    assert_eq!(desk.text(), "");
    assert_eq!(desk.live.locked_text(), "");
    desk.kana.clear();
    desk.session.clear();
    desk.kana("はし");
    assert_eq!(desk.marked(), "橋?");
}

#[test]
fn debug_output_has_sizes_not_text() {
    let mut desk = Desk::new("held");
    desk.kana("ひみつ");
    let printed = format!("{:?}", desk.live);
    assert!(
        !printed.contains("ひみつ") && !printed.contains("ひ"),
        "{printed}"
    );
    assert!(printed.contains("reading_chars: 3"), "{printed}");
}

#[test]
fn a_burst_of_keys_is_converted_once_it_is_over() {
    let mut desk = Desk::new("held,tail=kana,patience=off,burst=15");
    desk.pace = ms(3);
    let mut orders = Vec::new();
    for ch in "きょうはいいてんき".chars() {
        let step = desk.kana(&ch.to_string());
        orders.extend(step.verify);
    }
    // The first two keys could have been typed by a person; from the third
    // on nobody could have.
    assert_eq!(orders.len(), 2, "{orders:?}");
    assert!(desk.live.is_bursting());
    assert_eq!(desk.marked(), "きょう- は- いい- てんき-");
    // Quiet for three times the threshold: one order, for the whole.
    let step = desk.live.tick(desk.now + ms(44), &mut desk.session);
    assert_eq!(step.verify, None);
    assert_eq!(step.wake, Some(desk.now + ms(45)));
    desk.now += ms(45);
    let step = desk.live.tick(desk.now, &mut desk.session);
    assert_eq!(step.verify.map(|order| order.revision), Some(desk.revision));
    assert!(!desk.live.is_bursting());
    desk.verify(&["きょう/今日", "は/は", "いい/良い", "てんき/天気"]);
    assert_eq!(desk.marked(), "今日+ は+ 良い+ 天気+");

    // A key at a person's pace ends a burst as well, and orders what the
    // burst owed even if it only added a pending key.
    let mut desk = Desk::new("held,burst=15");
    desk.pace = ms(3);
    desk.kana("きょうは");
    assert!(desk.live.is_bursting());
    desk.now += ms(100);
    let step = desk
        .live
        .typed(desk.now, &mut desk.session, desk.revision, K);
    assert!(!desk.live.is_bursting());
    assert_eq!(step.verify.map(|order| order.revision), Some(desk.revision));

    // Enter in a burst shows everything and orders the verification.
    let mut desk = Desk::new("held,burst=15");
    desk.pace = ms(3);
    desk.kana("きょうは");
    let step = desk.live.flush(desk.now, &mut desk.session);
    assert!(step.verify.is_some());
    assert_eq!(desk.marked(), "今日? は?");

    // Two quick keys (one key rolled over the next) are not a burst.
    let mut desk = Desk::new("held,burst=15");
    desk.kana("きょ");
    desk.pace = ms(5);
    assert!(desk.kana("う").verify.is_some());
    assert!(!desk.live.is_bursting());
    // And with bursts off nothing is held back for them.
    let mut desk = Desk::new("held,burst=off");
    desk.pace = ms(1);
    assert!(desk.kana("きょうは").verify.is_some());
    assert_eq!(desk.marked(), "今日? は?");
}

#[test]
fn the_words_at_the_caret_are_the_ones_held_back() {
    let mut desk = Desk::with(Config::parse("held,hold=1,pause=350").unwrap(), false);
    desk.kana("わたしのにわ");
    assert_eq!(desk.marked(), "私? の? にわ-");
    // The caret goes back to after わたし: that word is the one at the
    // caret now (it stays converted: text never goes back to kana), and the
    // last word is not held any more.
    let step = desk.live.moved(desk.now, &mut desk.session, Some(3));
    assert!(step.changed);
    assert_eq!(desk.marked(), "私? の? 庭?");
    // Inside a converted word the caret needs kana around it.
    desk.live.moved(desk.now, &mut desk.session, Some(1));
    assert_eq!(desk.marked(), "わたし- の? 庭?");
    assert_eq!(desk.text(), "わたしの庭");
    desk.live.moved(desk.now, &mut desk.session, None);
    assert_eq!(desk.marked(), "私? の? 庭?");

    // Typing in the middle: the new word at the caret is held, and what
    // follows keeps looking converted.
    let mut desk = Desk::with(Config::parse("held,hold=1,pause=350").unwrap(), false);
    desk.kana("きょうはてんき");
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日? は? 天気?");
    desk.live.set_caret(Some(4));
    desk.kana = "きょうはいいてんき".to_string();
    desk.now += ms(100);
    desk.set();
    desk.now += ms(100);
    desk.kana = "きょうはいいてんき".to_string();
    desk.live.set_caret(Some(6));
    desk.set();
    let marked = desk.marked();
    assert!(marked.ends_with("天気?"), "{marked}");
    assert!(marked.contains("いい-"), "{marked}");
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日? は? いい? 天気?");

    // A word cut in two by the change is not converted any more.
    let mut desk = Desk::with(Config::parse("held,hold=0").unwrap(), false);
    desk.kana("てんき");
    assert_eq!(desk.marked(), "天気?");
    desk.live.set_caret(Some(2));
    desk.kana = "てんにき".to_string();
    desk.now += ms(100);
    desk.set();
    assert!(!desk.text().contains('天'), "{}", desk.marked());
}

#[test]
fn what_the_model_was_unsure_of_is_marked_while_it_stands() {
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    // The model reads 今日は良い天気 and would almost have written いい.
    let words = ["きょう/今日", "は/は", "いい/良い", "てんき/天気"];
    desk.verify_doubting(&words, &[(2..3, Some("いい"))]);
    // Marks wait for a pause: the model's margins move with every key.
    assert_eq!(desk.marked(), "今日+ は+ 良い+ 天気+");
    assert!(desk.live.unsure().is_empty());
    assert!(desk.wait(ms(400)));
    assert_eq!(desk.marked(), "今日+ は+ 良い+~ 天気+");
    assert_eq!(
        desk.live.unsure(),
        [Unsure {
            start: 4,
            end: 6,
            bytes: 9..15,
            alternative: Some("いい".to_string()),
        }]
    );
    assert_eq!(&desk.live.planned_text()[9..15], "良い");
    // Typing on leaves it where it is (the last word is drafted again
    // with what follows), and so does what the model says meanwhile; the
    // next pause decides.
    desk.kana("です");
    assert_eq!(desk.marked(), "今日+ は+ 良い+~ 天気? です?");
    desk.verify(&[
        "きょう/今日",
        "は/は",
        "いい/良い",
        "てんき/天気",
        "です/です",
    ]);
    assert_eq!(desk.marked(), "今日+ は+ 良い+~ 天気+ です+");
    assert!(desk.wait(ms(400)));
    assert_eq!(desk.marked(), "今日+ は+ 良い+ 天気+ です+");
    assert!(desk.live.unsure().is_empty());

    // What the model said about a reading that has changed since waits
    // for nothing: the next key drops it.
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    desk.verify_doubting(&words, &[(2..3, Some("いい"))]);
    desk.kana("で");
    desk.wait(ms(400));
    assert!(desk.live.unsure().is_empty(), "{}", desk.marked());
    // Enter shows the marks at once.
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    desk.verify_doubting(&words, &[(2..3, Some("いい"))]);
    assert!(desk.live.flush(desk.now, &mut desk.session).changed);
    assert_eq!(desk.marked(), "今日+ は+ 良い+~ 天気+");

    // A word the draft writes again, or the user decides, has no mark.
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    desk.verify_doubting(&words, &[(0..1, None), (3..4, Some("転機"))]);
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日+~ は+ 良い+ 天気+~");
    // (Deleting 天気 drafts the word before the change again.)
    for _ in 0..3 {
        desk.backspace();
    }
    assert_eq!(desk.marked(), "今日+~ は+ いい?");
    desk.live.decide(
        desk.now,
        &mut desk.session,
        &[Decided {
            chars: 3,
            text: "今日",
        }],
    );
    assert_eq!(desk.marked(), "今日!# は+ いい?");
    // Several words, one mark.
    desk.kana("てんき");
    desk.verify_doubting(&words, &[(1..3, Some("は良い"))]);
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日!# は+~ 良い+~ 天気+");
    assert_eq!(desk.live.unsure().len(), 1);
    // A doubt about the decided text is not taken.
    desk.verify_doubting(&words, &[(0..1, Some("京"))]);
    assert_eq!(desk.marked(), "今日!# は+ 良い+ 天気+");
}

#[test]
fn a_mark_stays_when_its_word_freezes_and_waits_with_it_in_kana() {
    // Frozen text keeps the mark it had: nothing flickers.
    let mut desk = Desk::new("held,freeze-verified=on");
    desk.kana("きょうはいい");
    desk.verify_doubting(
        &["きょう/今日", "は/は", "いい/良い"],
        &[(0..1, Some("京"))],
    );
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日+#~ は+# 良い+");
    desk.kana("てんき");
    desk.verify(&["きょう/今日", "は/は", "いい/良い", "てんき/天気"]);
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日+#~ は+# 良い+# 天気+");

    // Text that freezes while the user types keeps what the model last
    // said about it, and shows it at the next pause: the model does not
    // read locked text again.
    let mut desk = Desk::new("held,window=4");
    desk.kana("きょうはいい");
    desk.verify_doubting(
        &["きょう/今日", "は/は", "いい/良い"],
        &[(0..1, Some("京")), (2..3, Some("いい"))],
    );
    desk.kana("てんき");
    desk.verify(&["きょう/今日", "は/は", "いい/良い", "てんき/天気"]);
    assert!(desk.live.unsure().is_empty(), "{}", desk.marked());
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日+#~ は+# 良い+ 天気+");

    // A word still held back in kana shows no mark; once shown, it has it.
    let mut desk = Desk::new("steady");
    desk.kana("きょう");
    desk.verify_doubting(&["きょう/今日"], &[(0..1, Some("京"))]);
    assert_eq!(desk.marked(), "きょう-");
    desk.kana("は");
    desk.verify_doubting(&["きょう/今日", "は/は"], &[(0..1, Some("京"))]);
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日+~ は+");
}

#[test]
fn what_the_model_changed_is_marked_with_its_text() {
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    // Say the dictionary wrote いい転機 there, and the model 良い天気.
    let words = ["きょう/今日", "は/は", "いい/良い", "てんき/天気"];
    desk.verify_changing(&words, &[2..3, 3..4]);
    // At once: the text changes now, and its mark with it.
    assert_eq!(desk.marked(), "今日+ は+ 良い+^ 天気+^");
    // Typing on keeps the mark where the words stay as the model wrote
    // them (the word the next key touches is drafted again).
    desk.kana("です");
    assert_eq!(desk.marked(), "今日+ は+ 良い+^ 天気? です?");
    // The next verification says what is changed now.
    desk.verify_changing(
        &[
            "きょう/今日",
            "は/は",
            "いい/良い",
            "てんき/天気",
            "です/です",
        ],
        &[2..3, 3..4],
    );
    assert_eq!(desk.marked(), "今日+ は+ 良い+^ 天気+^ です+");
    // A change of several words is one mark: it stays while they all do.
    desk.verify_changing(
        &[
            "きょう/今日",
            "は/は",
            "いい/良い",
            "てんき/天気",
            "です/です",
        ],
        &[2..4],
    );
    assert_eq!(desk.marked(), "今日+ は+ 良い+^ 天気+^ です+");
    desk.kana("ね");
    assert_eq!(desk.marked(), "今日+ は+ 良い+^ 天気+^ です? ね?");
    desk.verify(&[
        "きょう/今日",
        "は/は",
        "いい/良い",
        "てんき/てんき",
        "です/です",
        "ね/ね",
    ]);
    assert_eq!(desk.marked(), "今日+ は+ 良い+ てんき+ です+ ね+");

    // Also unsure: both marks.
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    desk.verify_with(&words, &[(3..4, Some("転機"))], &[3..4]);
    desk.wait(ms(400));
    assert_eq!(desk.marked(), "今日+ は+ 良い+ 天気+~^");

    // What the user decides is theirs, and what they delete into goes.
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    desk.verify_changing(&words, &[0..1, 3..4]);
    assert_eq!(desk.marked(), "今日+^ は+ 良い+ 天気+^");
    for _ in 0..3 {
        desk.backspace();
    }
    let deleted = desk.marked();
    assert!(deleted.starts_with("今日+^ は+ "), "{deleted}");
    assert!(!deleted.ends_with('^'), "{deleted}");
    desk.live.decide(
        desk.now,
        &mut desk.session,
        &[Decided {
            chars: 3,
            text: "今日",
        }],
    );
    assert!(desk.marked().starts_with("今日!# "), "{}", desk.marked());
    // A change of the decided text is not taken.
    desk.kana("てんき");
    desk.verify_changing(&words, &[0..1]);
    assert!(!desk.marked().contains('^'), "{}", desk.marked());

    // A change beyond what the model read, or past the point where the
    // reading has changed since, is not marked.
    let mut desk = Desk::new("held");
    desk.kana("きょうはいいてんき");
    let read = "今日はいい".len();
    desk.live.verified(
        desk.now,
        &mut desk.session,
        &Verification {
            revision: desk.revision,
            reading: "きょうはいいてんき",
            words: &segments(&words),
            confirmed: read,
            complete: false,
            doubts: &[],
            changes: &[0..1, 3..4],
        },
    );
    let shown = desk.marked();
    assert!(shown.starts_with("今日+^ "), "{shown}");
    assert!(!shown.contains("天気+^"), "{shown}");
}

#[test]
fn a_change_stays_marked_when_its_word_freezes() {
    let mut desk = Desk::new("held,freeze-verified=on");
    desk.kana("きょうはいい");
    desk.verify_changing(&["きょう/今日", "は/は", "いい/良い"], &[0..1]);
    assert_eq!(desk.marked(), "今日+#^ は+# 良い+");
    desk.kana("てんき");
    // The model does not read locked text again.
    desk.verify(&["きょう/今日", "は/は", "いい/良い", "てんき/天気"]);
    assert_eq!(desk.marked(), "今日+#^ は+# 良い+# 天気+");
}

/// The hand-written dictionary with the words `にほんご` can be made of, at
/// the costs of the dictionary the frontends are tested with, and the words
/// that the tests below need.
fn nihongo() -> std::sync::Arc<crate::Dictionary> {
    dict_with(&[
        ("にほんご", "日本語", 2800),
        ("にほん", "日本", 2500),
        ("ご", "語", 4500),
        ("ご", "五", 4000),
        ("そうち", "装置", 3000),
        ("そうちゃく", "装着", 3000),
        ("こうえん", "公園", 3000),
        ("かい", "会", 3000),
        ("こうえんかい", "後援会", 6000),
    ])
}

/// The hand-written dictionary with more nouns: reading, surface, cost.
fn dict_with(nouns: &[(&str, &str, i16)]) -> std::sync::Arc<crate::Dictionary> {
    let mut source = crate::testutil::mini_source();
    source.entries.extend(
        nouns
            .iter()
            .map(|&(reading, surface, cost)| crate::RawEntry {
                reading: reading.to_string(),
                surface: surface.to_string(),
                left_id: NOUN,
                right_id: NOUN,
                cost,
            }),
    );
    let (bytes, _) = crate::dict::builder::compile(source).expect("the test dictionary compiles");
    std::sync::Arc::new(crate::Dictionary::from_bytes(bytes).expect("the test dictionary loads"))
}

/// Whatever moment an answer comes at, the words it had not seen are not
/// ruled out. When `nihongo` and Space or Enter are typed quickly, the last
/// answer to arrive may be the one for `にほ`, which can only be `に` and
/// `ほ`: keeping its `に` would make `日本語` impossible and give `にほん五`.
#[test]
fn an_answer_does_not_rule_out_a_word_it_had_not_seen() {
    let dict = nihongo();
    let answers: [(&str, &[&str]); 4] = [
        ("に", &["に/に"]),
        ("にほ", &["に/に", "ほ/ほ"]),
        ("にほん", &["にほん/日本"]),
        ("にほんご", &["にほんご/日本語"]),
    ];
    for spec in [
        "steady,burst=off",
        "eager,burst=off",
        "calm,burst=off",
        "held",
    ] {
        for (index, (reading, words)) in answers.into_iter().enumerate() {
            // After its own last kana, after the next one, ... and after
            // the last of all.
            for typed in index + 1..=4 {
                let mut desk = Desk::new(spec);
                desk.session = Session::new(dict.clone());
                let all: Vec<char> = "にほんご".chars().collect();
                desk.kana(&all[..typed].iter().collect::<String>());
                desk.verify_as(index as u64 + 1, words, usize::MAX, true);
                desk.kana(&all[typed..].iter().collect::<String>());
                let when = format!("{spec}: the answer for {reading} after {typed} kana");
                // Space takes the plan as it is, and Enter shows it.
                assert_eq!(desk.live.planned_text(), "日本語", "{when}");
                desk.live.flush(desk.now, &mut desk.session);
                assert_eq!(desk.text(), "日本語", "{when}");
            }
        }
    }
}

/// Only what leads into the word that has grown is given up. What the model
/// wrote before it stays, and so does a word the dictionary would cut
/// otherwise within what the model read.
#[test]
fn what_an_answer_did_decide_is_kept() {
    let mut desk = Desk::new("held");
    desk.session = Session::new(nihongo());
    desk.kana("ねこがにほ");
    // The dictionary writes 猫.
    desk.verify(&["ねこ/ネコ", "が/が", "に/に", "ほ/ほ"]);
    desk.kana("ん");
    assert_eq!(desk.marked(), "ネコ+ が+ 日本?");
    desk.kana("ご");
    assert_eq!(desk.marked(), "ネコ+ が+ 日本語?");

    // 教派 against the dictionary's 今日 and は: the model had both.
    let mut desk = Desk::new("held");
    desk.kana("きょうはいい");
    desk.verify(&["きょうは/教派", "いい/良い"]);
    desk.kana("てんき");
    assert_eq!(desk.marked(), "教派+ いい天気?");

    // A frozen or chosen word is not the model's to give up.
    let mut desk = Desk::new("held");
    desk.session = Session::new(nihongo());
    desk.kana("にほ");
    desk.live.decide(
        desk.now,
        &mut desk.session,
        &[Decided {
            chars: 1,
            text: "に",
        }],
    );
    desk.verify(&["に/に", "ほ/ほ"]);
    desk.kana("んご");
    assert!(desk.text().starts_with('に'), "{}", desk.text());
}

/// A word on screen is given up on a key only if the reading cannot well go
/// on after it. Of two words that the dictionary holds to be about equally
/// likely, the one on screen stays, and the model says which it is.
#[test]
fn a_word_on_screen_gives_way_only_where_it_cannot_stay() {
    let typed = |spec: &str, seen: &str, words: &[&str], rest: &str| {
        let mut desk = Desk::new(spec);
        desk.session = Session::new(nihongo());
        desk.kana(seen);
        desk.verify(words);
        let shown = desk.text();
        desk.kana(rest);
        (shown, desk.text(), desk.live.planned_text())
    };
    let text = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    // Nothing is left of `装置` but a stray `ゃく`.
    assert_eq!(
        typed("steady", "そうちゃ", &["そうち/装置", "ゃ/ゃ"], "く"),
        text("装置ゃ", "装着", "装着")
    );
    // `公園会` is nearly as likely as `後援会`.
    assert_eq!(
        typed("steady", "こうえんか", &["こうえん/公園", "か/か"], "い"),
        text("公園か", "公園かい", "公園会")
    );
    // Not on screen yet (two words are held back), it has nothing to keep.
    assert_eq!(
        typed("calm", "こうえんか", &["こうえん/公園", "か/か"], "い"),
        text("こうえんか", "こうえんかい", "後援会")
    );
}
