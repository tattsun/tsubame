//! Pending keys that are a kana alone: the `n` of `写真` typed `syasin`.
//!
//! [`Writer`] gives the policy what the engine host gives it, key by key, so
//! these are the events of real typing, with the clock in the test's hands.

use super::*;

/// 350 ms, and as long as that is while an `n` is pending.
const PAUSE: u64 = 350;
const N_PAUSE: u64 = 525;

fn dict() -> std::sync::Arc<crate::Dictionary> {
    dict_with(&[
        ("この", "この", 1000),
        ("しゃしん", "写真", 3000),
        ("しゃしんか", "写真家", 3400),
        ("しゃし", "斜視", 5000),
        ("しゃしな", "社品", 5000),
        ("ん", "ん", 6000),
        ("じかん", "時間", 3000),
        ("じか", "時価", 4500),
        ("ほん", "本", 3000),
    ])
}

/// A composition typed on a keyboard, as the engine host keeps it: the kana
/// before what the composer holds, the composer, and the text after the
/// caret.
struct Writer {
    desk: Desk,
    composer: Composer,
    base: String,
    after: String,
}

impl Writer {
    fn new(spec: &str) -> Writer {
        Writer::with(spec, false)
    }

    fn with(spec: &str, verification: bool) -> Writer {
        let mut desk = Desk::with(Config::parse(spec).unwrap(), verification);
        desk.session = Session::new(dict());
        Writer {
            desk,
            composer: Composer::new(),
            base: String::new(),
            after: String::new(),
        }
    }

    /// `keys` typed at the default settings, with no model.
    fn typed(keys: &str) -> Writer {
        let mut writer = Writer::new("steady");
        writer.keys(keys);
        writer
    }

    /// The reading as the host has it, without the pending keys.
    fn reading(&self) -> String {
        format!("{}{}{}", self.base, self.composer.kana(), self.after)
    }

    fn told(&mut self) -> Step {
        let reading = self.reading();
        let changed = self.desk.session.reading() != reading;
        if changed {
            self.desk.session.set_reading(&reading);
        }
        let live = &mut self.desk.live;
        let revision = live.revision() + u64::from(changed);
        live.set_caret(
            (!self.after.is_empty()).then(|| reading.chars().count() - self.after.chars().count()),
        );
        let pending = Pending {
            keys: self.composer.pending(),
            alone: self.composer.alone(),
        };
        let step = live.typed(self.desk.now, &mut self.desk.session, revision, pending);
        self.desk.revision = live.revision();
        step
    }

    /// Types `key` at once: the clock stands still.
    fn key(&mut self, key: char) -> Step {
        self.composer.push(key);
        self.told()
    }

    /// Types `keys` at the pace of the desk.
    fn keys(&mut self, keys: &str) -> Step {
        let mut step = Step::default();
        for key in keys.chars() {
            self.desk.now += self.desk.pace;
            step = self.key(key);
        }
        step
    }

    fn backspace(&mut self) -> Step {
        self.desk.now += self.desk.pace;
        if !self.composer.backspace() {
            self.base.pop();
        }
        self.told()
    }

    /// Moves the caret to character `at`, which makes what is pending kana.
    fn caret(&mut self, at: usize) {
        self.settle();
        let all = format!("{}{}", self.base, self.after);
        let at = all.char_indices().nth(at).map_or(all.len(), |(at, _)| at);
        self.after = all[at..].to_string();
        self.base = all[..at].to_string();
        self.desk.now += self.desk.pace;
        self.told();
    }

    fn settle(&mut self) {
        self.base.push_str(&self.composer.reading());
        self.composer.clear();
    }

    fn wait(&mut self, millis: u64) -> bool {
        self.desk.wait(ms(millis))
    }

    fn tick(&mut self) -> Step {
        self.desk.live.tick(self.desk.now, &mut self.desk.session)
    }

    /// Enter: everything is converted.
    fn flush(&mut self) -> Step {
        self.desk.live.flush(self.desk.now, &mut self.desk.session)
    }

    /// What is on screen, the pending keys as typed.
    fn shown(&self) -> String {
        let screen = self.desk.live.screen();
        let mut text = String::new();
        let mut placed = false;
        for piece in &screen.pieces {
            if !placed && screen.caret < piece.end && screen.caret >= piece.start {
                let split = screen.caret - piece.start;
                assert!(split == 0 || piece.state == State::Kana);
                text.extend(piece.text.chars().take(split));
                text.push_str(&screen.pending);
                text.extend(piece.text.chars().skip(split));
                placed = true;
            } else {
                text.push_str(&piece.text);
            }
        }
        if !placed {
            text.push_str(&screen.pending);
        }
        text
    }
}

#[test]
fn enter_converts_the_word_with_the_n_that_ends_it() {
    for (keys, whole) in [
        ("konosyasin", "この写真"),
        ("syasin", "写真"),
        ("kyounojikan", "今日の時間"),
    ] {
        let mut single = Writer::typed(keys);
        let mut double = Writer::typed(&format!("{keys}n"));
        single.flush();
        double.flush();
        assert_eq!(single.shown(), whole, "{keys}");
        assert_eq!(single.desk.live.planned_text(), whole, "{keys}");
        assert_eq!(double.shown(), whole, "{keys}n");
        assert_eq!(single.desk.live.pieces(), double.desk.live.pieces());
        assert_eq!(single.desk.live.screen(), double.desk.live.screen());
        assert_eq!(single.desk.session.reading(), double.reading());
    }
}

/// The word waits in kana for one and a half times as long as after another
/// key, and is then converted at once with the `ん` in it.
#[test]
fn a_rest_converts_the_word_with_the_n_that_ends_it() {
    let mut writer = Writer::typed("konosyasin");
    let last = writer.desk.now;
    let typing = "このしゃしn";
    assert_eq!(writer.shown(), typing);
    let wake = writer.tick().wake;
    assert_eq!(wake, Some(last + ms(N_PAUSE)));
    assert!(!writer.wait(N_PAUSE - 1), "{}", writer.shown());
    assert_eq!(writer.shown(), typing);
    assert_eq!(writer.desk.live.screen().pending, "n");
    assert!(writer.wait(1));
    assert_eq!(writer.shown(), "この写真");
    let screen = writer.desk.live.screen();
    assert_eq!(
        (
            screen.reading.as_str(),
            screen.caret,
            screen.pending.as_str()
        ),
        ("このしゃしん", 6, "")
    );
    assert!(!writer.wait(5000));

    // Keys that are no kana alone wait as they did.
    for keys in ["konosyasik", "konosyasiky", "konosyasis"] {
        let mut writer = Writer::typed(keys);
        assert!(!writer.wait(PAUSE - 1));
        assert!(writer.wait(1));
        let keys = keys.trim_start_matches("konosyasi");
        assert_eq!(writer.shown(), format!("この斜視{keys}"));
        assert_eq!(writer.desk.live.screen().pending, keys);
        writer.flush();
        assert_eq!(writer.shown(), format!("この斜視{keys}"));
    }
    // And a word with its `ん` typed out.
    let mut writer = Writer::typed("konosyasinn");
    assert!(!writer.wait(PAUSE - 1));
    assert!(writer.wait(1));
    assert_eq!(writer.shown(), "この写真");
}

/// Under every policy, including those that show every word at once.
#[test]
fn every_preset_converts_the_word_whole() {
    for spec in [
        "steady",
        "eager",
        "calm",
        "held",
        "held,hold=0",
        "steady,min=4",
    ] {
        for verification in [false, true] {
            for rest in [false, true] {
                let mut writer = Writer::with(spec, verification);
                writer.keys("konosyasin");
                if rest {
                    writer.wait(5000);
                } else {
                    writer.flush();
                }
                assert_eq!(writer.shown(), "この写真", "{spec} {verification} {rest}");
            }
        }
    }
}

#[test]
fn a_key_after_the_rest_takes_the_n_back_or_keeps_it() {
    let rested = || {
        let mut writer = Writer::typed("konosyasin");
        writer.wait(N_PAUSE);
        assert_eq!(writer.shown(), "この写真");
        writer
    };
    // Backspace takes the `n` away, not more.
    let mut writer = rested();
    writer.backspace();
    assert_eq!(writer.shown(), "このしゃし");
    assert_eq!(writer.desk.session.reading(), "このしゃし");
    writer.wait(PAUSE);
    assert_eq!(writer.shown(), "この斜視");

    // A vowel or a `y` makes another kana of it.
    let mut writer = rested();
    writer.keys("a");
    assert_eq!(writer.shown(), "このしゃしな");
    assert_eq!(writer.shown(), Writer::typed("konosyasina").shown());
    let mut writer = rested();
    writer.keys("y");
    assert_eq!(writer.shown(), "このしゃしny");
    writer.keys("a");
    assert_eq!(writer.shown(), Writer::typed("konosyasinya").shown());
    assert_eq!(writer.desk.session.reading(), "このしゃしにゃ");

    // Another `n` and an apostrophe say that it is `ん`: nothing changes.
    for key in ["n", "'"] {
        let mut writer = rested();
        let before = writer.desk.live.screen();
        let step = writer.keys(key);
        assert!(!step.changed, "{key}");
        assert_eq!(step.verify, None, "{key}");
        assert_eq!(writer.desk.live.screen(), before, "{key}");
        assert_eq!(writer.desk.session.reading(), "このしゃしん", "{key}");
        writer.keys("a");
        assert_eq!(writer.desk.session.reading(), "このしゃしんあ", "{key}");
    }

    // A consonant too, and is pending itself.
    let mut writer = rested();
    writer.keys("k");
    assert_eq!(writer.shown(), "この写真k");
    writer.keys("a");
    writer.flush();
    assert_eq!(writer.shown(), "この写真家");
}

/// Whatever the user types after a rest, or after Enter, the reading is the
/// one those keys make without it.
#[test]
fn resting_never_changes_what_the_keys_mean() {
    for keys in [
        "na", "nya", "nn", "nna", "n'a", "nka", "n.", "nn'", "nnn", "nyn", "n1",
    ] {
        let keys = format!("konosyasi{keys}");
        for at in 1..=keys.len() {
            for enter in [false, true] {
                let mut plain = Writer::typed(&keys);
                let mut rested = Writer::typed(&keys[..at]);
                if enter {
                    rested.flush();
                } else {
                    rested.wait(3000);
                }
                rested.keys(&keys[at..]);
                assert_eq!(rested.reading(), plain.reading());
                let context = format!("{keys} at {at}");
                for writer in [&mut plain, &mut rested] {
                    writer.wait(3000);
                }
                assert_eq!(
                    rested.desk.session.reading(),
                    plain.desk.session.reading(),
                    "{context}"
                );
                assert_eq!(
                    rested.desk.session.reading(),
                    plain.composer.reading(),
                    "{context}"
                );
            }
        }
    }
}

/// The timer and the next key at the same moment: whichever is first, the
/// display and the reading are the same.
#[test]
fn a_rest_and_a_key_at_the_same_moment() {
    for key in ['a', 'y', 'n', '\'', 'k', '.'] {
        let mut writers = Vec::new();
        for timer_first in [true, false] {
            let mut writer = Writer::typed("konosyasin");
            writer.desk.now += ms(N_PAUSE);
            if timer_first {
                assert!(writer.tick().changed);
            }
            writer.key(key);
            if !timer_first {
                // The timer that was set before the key.
                writer.tick();
            }
            writers.push(writer);
        }
        let readings: Vec<String> = writers.iter().map(|w| w.desk.session.reading()).collect();
        assert_eq!(readings[0], readings[1], "{key}");
        for writer in &mut writers {
            writer.wait(3000);
        }
        assert_eq!(writers[0].shown(), writers[1].shown(), "{key}");
    }
}

/// Space opens the candidates: the `ん` is a kana for good, and the next key
/// begins another.
#[test]
fn taking_the_text_in_hand_makes_the_n_a_kana() {
    let mut writer = Writer::typed("konosyasin");
    writer.wait(N_PAUSE);
    assert!(writer.desk.live.has_taken_up());
    let now = writer.desk.now;
    writer
        .desk
        .live
        .set_selecting(now, &mut writer.desk.session, true);
    assert!(!writer.desk.live.has_taken_up());
    assert_eq!(writer.desk.live.reading(), "このしゃしん");
    assert_eq!(writer.shown(), "この写真");
    writer
        .desk
        .live
        .set_selecting(now, &mut writer.desk.session, false);
    // As the host does then.
    writer.settle();
    writer.keys("a");
    assert_eq!(writer.desk.session.reading(), "このしゃしんあ");

    // Choosing how it is written, as well.
    let mut writer = Writer::typed("konosyasin");
    writer.wait(N_PAUSE);
    let decided = [
        Decided {
            chars: 2,
            text: "この",
        },
        Decided {
            chars: 4,
            text: "シャシン",
        },
    ];
    writer
        .desk
        .live
        .decide(now, &mut writer.desk.session, &decided);
    assert!(!writer.desk.live.has_taken_up());
    assert_eq!(writer.shown(), "このシャシン");
}

#[test]
fn an_n_in_the_middle_is_taken_up_where_the_caret_is() {
    // `この|は` with `syasin` typed at the caret.
    let mut writer = Writer::typed("konoha");
    writer.caret(2);
    writer.keys("syasin");
    assert_eq!(writer.shown(), "このしゃしnは");
    let mut entered = Writer::typed("konoha");
    entered.caret(2);
    entered.keys("syasin");
    writer.wait(N_PAUSE);
    entered.flush();
    for writer in [&mut writer, &mut entered] {
        assert_eq!(writer.shown(), "この写真は");
        let screen = writer.desk.live.screen();
        assert_eq!(
            (screen.reading.as_str(), screen.caret),
            ("このしゃしんは", 6)
        );
        assert_eq!(screen.pending, "");
    }
    writer.keys("a");
    assert_eq!(writer.desk.session.reading(), "このしゃしなは");
    // Backspace.
    entered.backspace();
    assert_eq!(entered.desk.session.reading(), "このしゃしは");
    assert_eq!(entered.desk.live.screen().caret, 5);

    // Inside a word: the caret has its place between two kana, and the key
    // is shown as typed.
    let mut writer = Writer::typed("jika");
    writer.caret(1);
    writer.keys("n");
    writer.wait(3000);
    assert_eq!(writer.desk.live.reading(), "じんか");
    assert_eq!(writer.desk.live.screen().caret, writer.desk.live.caret_at());
}

/// Where the word is still kana, the key is shown as typed and is pending:
/// the user sees that it is.
#[test]
fn an_n_in_a_word_that_stays_kana_is_shown_as_typed() {
    for (keys, shown, reading) in [("n", "n", ""), ("hon", "ほn", "ほ")] {
        let mut writer = Writer::new("steady,min=3");
        writer.keys(keys);
        assert!(!writer.wait(3000), "{keys}");
        assert_eq!(writer.shown(), shown);
        let screen = writer.desk.live.screen();
        assert_eq!(
            (screen.reading.as_str(), screen.pending.as_str()),
            (reading, "n")
        );
        assert_eq!(screen.caret, reading.chars().count());
        assert!(!writer.flush().changed);
        assert_eq!(writer.shown(), shown);
        // Though it is what the next Enter converts.
        assert!(writer.desk.live.planned_text().ends_with(['ん', '本']));
    }
    // The model has not answered: the words wait for it in kana, and so
    // does the `n`.
    let mut writer = Writer::with("raw,tail=kana", true);
    writer.keys("konosyasin");
    writer.wait(PAUSE * 4);
    assert_eq!(writer.shown(), "このしゃしn");
    writer.desk.revision = writer.desk.live.revision();
    writer.desk.verify(&["この/この", "しゃしん/写真"]);
    assert_eq!(writer.shown(), "この写真");
    assert_eq!(writer.desk.live.screen().pending, "");
}

/// The model is asked once, when the user rests or presses Enter, about the
/// reading with the `ん`; the `n` itself asks nothing, as before.
#[test]
fn the_model_reads_the_word_with_the_n_once() {
    for enter in [false, true] {
        let mut writer = Writer::with("steady", true);
        writer.keys("konosyasi");
        let typed = writer.desk.live.revision();
        assert_eq!(writer.keys("n").verify, None);
        assert_eq!(writer.desk.live.revision(), typed);
        let step = if enter {
            writer.flush()
        } else {
            writer.desk.now += ms(PAUSE);
            assert_eq!(writer.tick().verify, None);
            writer.desk.now += ms(N_PAUSE - PAUSE);
            writer.tick()
        };
        assert_eq!(step.verify.map(|order| order.revision), Some(typed + 1));
        assert_eq!(writer.desk.live.revision(), typed + 1);
        assert_eq!(writer.desk.session.reading(), "このしゃしん");
        assert_eq!(writer.tick().verify, None);
        assert_eq!(writer.flush().verify, None);
        // A late answer for the reading before does not undo it.
        writer
            .desk
            .verify_as(typed, &["この/この", "しゃし/斜視"], usize::MAX, true);
        assert_eq!(writer.shown(), "この写真", "{enter}");
        writer.desk.revision = typed + 1;
        writer.desk.verify(&["この/この", "しゃしん/写真"]);
        assert!(writer.desk.marked().ends_with("写真+"), "{enter}");
        // The answer is about the `ん`: a vowel after it asks again.
        let step = writer.keys("a");
        assert_eq!(step.verify.map(|order| order.revision), Some(typed + 2));
    }
}

/// A burst (a program typing) that ends in an `n`: one order, when the user
/// rests, for the whole reading.
#[test]
fn a_burst_that_ends_in_an_n() {
    let mut writer = Writer::with("held,burst=15", true);
    writer.desk.pace = ms(3);
    writer.keys("konosyasin");
    assert!(writer.desk.live.is_bursting());
    let step = writer.flush();
    assert!(step.verify.is_some());
    assert_eq!(writer.shown(), "この写真");
    assert_eq!(writer.flush().verify, None);

    let mut writer = Writer::with("held,burst=15", true);
    writer.desk.pace = ms(3);
    writer.keys("konosyasin");
    writer.wait(3000);
    assert_eq!(writer.shown(), "この写真");
}

/// A table whose `n` is nothing alone, and one where another key is a kana
/// alone.
#[test]
fn the_table_says_which_keys_are_a_kana_alone() {
    let alone = |composer: &mut Composer, keys: &str| {
        composer.push_str(keys);
        composer.alone().to_string()
    };
    for (keys, kana) in [
        ("n", "ん"),
        ("syasin", "ん"),
        ("k", ""),
        ("ny", ""),
        ("nn", ""),
        ("", ""),
        ("sya", ""),
    ] {
        assert_eq!(alone(&mut Composer::new(), keys), kana, "{keys}");
    }
}

/// Random typing, resting, deleting, moving and choosing: what is shown is
/// always the reading, and it never says more than the keys do.
#[test]
fn the_promises_hold_with_pending_keys() {
    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }
    const WORDS: [&str; 8] = [
        "konosyasin",
        "jikan",
        "kyouha",
        "watasino",
        "hon",
        "nana",
        "nya",
        "n'n",
    ];
    for (number, spec) in [
        "steady",
        "eager",
        "calm",
        "held",
        "steady,min=4",
        "raw,tail=kana",
    ]
    .iter()
    .enumerate()
    {
        for seed in 1..=20u64 {
            let mut rng = Rng(seed * 0x9e37_79b9 + number as u64);
            let mut writer = Writer::with(spec, seed % 2 == 0);
            for step in 0..300 {
                let context = format!("{spec}, seed {seed}, step {step}");
                if writer.reading().chars().count() > 40 {
                    // Committed.
                    writer = Writer::with(spec, seed % 2 == 0);
                }
                let before = writer.desk.live.pieces();
                let mut same_reading = false;
                match rng.below(14) {
                    0..=5 => {
                        let word = WORDS[rng.below(WORDS.len())];
                        writer.desk.pace = ms([3, 80, 120, 300, 600][rng.below(5)]);
                        writer.keys(&word[..1 + rng.below(word.len())]);
                    }
                    6 => {
                        writer.backspace();
                    }
                    7 => {
                        let n = writer.reading().chars().count();
                        writer.caret(rng.below(n + 2));
                    }
                    8..=9 => {
                        same_reading = true;
                        writer.wait(100 * rng.below(9) as u64);
                    }
                    10..=11 => {
                        same_reading = true;
                        writer.flush();
                    }
                    12 => {
                        // The model agrees with the dictionary.
                        same_reading = true;
                        let reading = writer.desk.live.reading();
                        if !reading.is_empty() {
                            let best = convert(&dict(), &Request::new(&reading)).swap_remove(0);
                            let result = Verification {
                                revision: writer.desk.live.revision(),
                                reading: &reading,
                                words: &best.segments,
                                confirmed: best.text.len(),
                                complete: true,
                                doubts: &[],
                                changes: &[],
                            };
                            let now = writer.desk.now;
                            writer
                                .desk
                                .live
                                .verified(now, &mut writer.desk.session, &result);
                        }
                    }
                    _ => {
                        let now = writer.desk.now;
                        let taken = writer.desk.live.has_taken_up();
                        for on in [true, false] {
                            writer
                                .desk
                                .live
                                .set_selecting(now, &mut writer.desk.session, on);
                        }
                        if taken {
                            writer.settle();
                        }
                    }
                }

                let live = &writer.desk.live;
                let reading = live.reading();
                assert_eq!(reading, writer.desk.session.reading(), "{context}");
                // The keys as the host has them make the same reading.
                let kana = format!("{}{}", writer.base, writer.composer.kana());
                let (alone, after) = (writer.composer.alone(), &writer.after);
                if live.has_taken_up() {
                    assert_eq!(reading, format!("{kana}{alone}{after}"), "{context}");
                } else {
                    assert_eq!(reading, format!("{kana}{after}"), "{context}");
                }
                // The screen is the reading, with the keys either in it or
                // pending at the caret.
                let screen = live.screen();
                let mut at = 0;
                let mut text = String::new();
                for piece in &screen.pieces {
                    assert_eq!(piece.start, at, "{context}");
                    assert!(piece.end > piece.start, "{context}");
                    assert_eq!(piece.reading.chars().count(), piece.end - piece.start);
                    at = piece.end;
                    text.push_str(&piece.reading);
                }
                assert_eq!(text, screen.reading, "{context}");
                assert!(screen.caret <= at, "{context}");
                if screen.pending.is_empty() {
                    assert_eq!(screen.reading, reading, "{context}");
                    assert!(
                        live.has_taken_up() || writer.composer.pending().is_empty(),
                        "{context}"
                    );
                } else {
                    assert_eq!(screen.pending, writer.composer.pending(), "{context}");
                    assert_eq!(screen.reading, format!("{kana}{after}"), "{context}");
                    assert_eq!(screen.caret, kana.chars().count(), "{context}");
                }
                writer.shown();
                // Converted text does not go back to kana by itself, also
                // when the `ん` comes in at the end.
                if same_reading && live.caret().is_none() {
                    let is: Vec<bool> = flags(&live.pieces(), |p| p.state != State::Kana);
                    let was: Vec<bool> = flags(&before, |p| p.text != p.reading);
                    for (was, is) in was.iter().zip(&is) {
                        assert!(!was || *is, "{context}");
                    }
                }
            }
        }
    }
}

/// What `is` says of the word each character of the reading is in.
fn flags(pieces: &[Piece], is: impl Fn(&Piece) -> bool) -> Vec<bool> {
    pieces
        .iter()
        .flat_map(|p| std::iter::repeat_n(is(p), p.end - p.start))
        .collect()
}
