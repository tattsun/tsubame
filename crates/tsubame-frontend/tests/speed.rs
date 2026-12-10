//! How long the state machine itself takes per key, without the host.
//!
//! Not a test of behaviour: it is ignored by default and run by hand, in
//! release mode, to compare the keystroke path before and after a change:
//!
//! ```text
//! cargo test -p tsubame-frontend --release --test speed -- --ignored --nocapture
//! ```
//!
//! The engine is an in-process stand-in that composes romaji with the
//! core's composer and answers every conversion with the reading as one
//! phrase, so what is measured is the machine's own work for a key (both
//! questions Windows asks, and the key itself), not the round trip to a
//! host, which costs far more and is measured in CI on Windows.

use std::time::{Duration, Instant};

use tsubame_core::Composer;
use tsubame_frontend::{Engine, EngineError, Key, KeyEvent, Machine};
use tsubame_ipc::proto::{
    CandidateList, Composition, FixedPhrase, Phrase, PhraseList, Reconversion, Update, Want,
};

/// A host that lives in the test: no I/O at all.
struct Local {
    composer: Composer,
    revision: u32,
}

impl Local {
    fn composition(&mut self) -> Composition {
        self.revision = self.revision.wrapping_add(1);
        Composition {
            revision: self.revision,
            kana: self.composer.kana().to_string(),
            pending: self.composer.pending().to_string(),
            reading: self.composer.reading(),
            candidates: Vec::new(),
            truncated: false,
            suggestions: Vec::new(),
        }
    }
}

impl Engine for Local {
    fn connection(&mut self) -> Option<u64> {
        Some(1)
    }
    fn ready(&mut self) -> bool {
        true
    }
    fn input(&mut self, keys: &str, _want: Want) -> Result<Composition, EngineError> {
        self.composer.push_str(keys);
        Ok(self.composition())
    }
    fn backspace(&mut self, _want: Want) -> Result<Composition, EngineError> {
        self.composer.backspace();
        Ok(self.composition())
    }
    fn set_reading(&mut self, reading: &str, _want: Want) -> Result<Composition, EngineError> {
        self.composer.clear();
        self.composer.push_str(reading);
        Ok(self.composition())
    }
    fn candidates(&mut self, _want: Want, _prefix: &str) -> Result<CandidateList, EngineError> {
        Ok(CandidateList {
            revision: self.revision,
            candidates: Vec::new(),
            truncated: false,
        })
    }
    fn commit(&mut self, _text: &str) -> Result<(), EngineError> {
        self.composer.clear();
        Ok(())
    }
    fn cancel(&mut self) -> Result<(), EngineError> {
        self.composer.clear();
        Ok(())
    }
    fn set_left_context(&mut self, _text: &str) -> Result<(), EngineError> {
        Ok(())
    }
    fn phrases(&mut self, _fixed: &[FixedPhrase]) -> Result<PhraseList, EngineError> {
        let reading = self.composer.reading();
        Ok(PhraseList {
            revision: self.revision,
            found: true,
            phrases: vec![Phrase {
                text: reading.clone(),
                reading,
            }],
        })
    }
    fn phrase_candidates(
        &mut self,
        _fixed: &[FixedPhrase],
        _count: u8,
    ) -> Result<Vec<String>, EngineError> {
        Ok(vec!["候補".to_string(), "こうほ".to_string()])
    }
    fn undo_commit(&mut self) -> Result<(), EngineError> {
        Ok(())
    }
    fn set_secure(&mut self, _on: bool) -> Result<(), EngineError> {
        Ok(())
    }
    fn reconvert(
        &mut self,
        _text: &str,
        _start: u16,
        _end: u16,
    ) -> Result<Reconversion, EngineError> {
        Err(EngineError::Unsupported)
    }
    fn poll_update(&mut self) -> Option<(u64, Update)> {
        None
    }
}

/// One sentence's worth of keys: typing, converting, walking the list,
/// a function key, stepping back, committing.
fn script() -> Vec<KeyEvent> {
    let mut keys: Vec<KeyEvent> = "kyouhaiitenkidesune"
        .chars()
        .map(|c| KeyEvent::plain(Key::Char(c)))
        .collect();
    keys.extend(
        [
            Key::Left,
            Key::Left,
            Key::Right,
            Key::Right,
            Key::Space,
            Key::Space,
            Key::Down,
            Key::Down,
            Key::Up,
            Key::Escape,
            Key::Escape,
            Key::Katakana,
            Key::Hiragana,
            Key::Enter,
            Key::Space,
        ]
        .map(KeyEvent::plain),
    );
    keys.extend("nekoga".chars().map(|c| KeyEvent::plain(Key::Char(c))));
    keys.extend([Key::Backspace, Key::Backspace, Key::Escape].map(KeyEvent::plain));
    keys
}

#[test]
#[ignore = "a measurement, run by hand in release mode"]
fn time_per_key() {
    let script = script();
    let mut engine = Local {
        composer: Composer::new(),
        revision: 0,
    };
    let mut machine = Machine::new(true);
    let _ = machine.enter(tsubame_frontend::Policy::Normal, &mut engine);
    let mut samples: Vec<Duration> = Vec::new();
    // The same, by key, to see which keys a change costs time on.
    let mut by_key: Vec<(String, Vec<Duration>)> = Vec::new();
    // Warm up, then measure rounds of the script.
    for round in 0..2200 {
        for event in &script {
            let started = Instant::now();
            let asked = machine.would_eat(event);
            let again = machine.would_eat(event);
            let out = machine.key_down(event, &mut engine);
            machine.key_up(&mut engine);
            let took = started.elapsed();
            assert_eq!(asked, again);
            assert_eq!(asked, out.eaten);
            if round >= 200 {
                samples.push(took);
                let name = format!("{:?}", event.key);
                match by_key.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, times)) => times.push(took),
                    None => by_key.push((name, vec![took])),
                }
            }
        }
    }
    samples.sort_unstable();
    let total: Duration = samples.iter().sum();
    let at = |q: f64| samples[((samples.len() - 1) as f64 * q) as usize];
    println!(
        "keys {} mean {:?} median {:?} p90 {:?} p99 {:?} max {:?}",
        samples.len(),
        total / samples.len() as u32,
        at(0.5),
        at(0.9),
        at(0.99),
        at(1.0),
    );
    for (name, mut times) in by_key {
        times.sort_unstable();
        println!("  {name:<20} median {:?}", times[times.len() / 2]);
    }
}
