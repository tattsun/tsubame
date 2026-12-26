//! Romaji-to-kana composition as an incremental state machine.
//!
//! A [`Composer`] is fed one key at a time and keeps two pieces of state: the
//! kana produced so far and the pending keys that do not form a kana yet
//! (`k`, `ky`, a lone `n`, ...). All behaviour comes from a [`RomajiTable`]
//! of `input → output (+ pending)` rules, so layouts can be customised without
//! touching the state machine:
//!
//! * `ka → か`
//! * `kk → っ` with `k` put back as pending, which is how doubled consonants
//!   produce a small tsu
//! * `n → ん`, `nn → ん`, `na → な`: a rule that is also the prefix of a longer
//!   rule waits for the next key, and resolves on its own only when that key
//!   cannot continue it (`nk` → `ん` + pending `k`)
//!
//! Kana typed as they are (kana input, where a key types `か` and another
//! the voiced sound mark `゛`) need one rule of their own, which holds
//! whatever the table: a sound mark typed right after a kana that takes it
//! joins it (`か` `゛` → `が`, `は` `゜` → `ぱ`).
//!
//! # Runs of one key: laughter
//!
//! A doubling rule (`kk → っ` putting `k` back) makes a small tsu for every
//! key of a run but the last, so `www` would be `っっw` and `ww` at the
//! end `っw`. Japanese has neither: a small tsu doubles the consonant of
//! the kana after it. So for a key the table doubles, the composer decides
//! a run by the key after it:
//!
//! * if that key makes a kana with the run's last key (`wwa`, `kitte`), the
//!   run is what the table makes of it: `っわ`, `きって`, and `すっっごい`
//!   for `sugggoi`;
//! * otherwise (the reading ends, or punctuation, a digit or another
//!   consonant follows) the run is letters: `ｗｗｗ`, `ｗｗ。`, `kkk`.
//!
//! `w` is the letter of laughter (`草ｗｗｗ`). A run of it is held from its
//! second key: it is shown as letters in the kana, full-width, while the
//! next key may still take it back (`ww` then `a` is `っわ`). Three or more
//! are letters before a kana too, but for the last (`wwwa` → `ｗｗわ`).
//! Backspace takes one off, and a single `w` is a pending key again. For
//! any other key a pair is doubled at once as always (`kitt` shows `きっt`,
//! and Backspace leaves `きっ`), a third key takes the small tsu back, and
//! the run is pending and stays as typed: `kkk` shows and gives `kkk`. A
//! table's own rule for a longer run (`www`) comes first; the `w` it writes
//! is laughter too. `docs/romaji.md` has the cases.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, OnceLock};

const DEFAULT_TABLE: &str = include_str!("romaji_default.tsv");

/// An error in a romaji table definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableError {
    /// 1-based line number; 0 for the table as a whole.
    pub line: usize,
    /// What is wrong with the line.
    pub message: String,
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "romaji table: {}", self.message)
        } else {
            write!(f, "romaji table line {}: {}", self.line, self.message)
        }
    }
}

impl std::error::Error for TableError {}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    output: String,
    pending: String,
    /// Position in definition order; earlier rules are preferred when
    /// spelling kana back into romaji.
    order: usize,
}

/// A set of romaji rules.
#[derive(Debug, Clone, Default)]
pub struct RomajiTable {
    rules: HashMap<String, Rule>,
    /// Every proper prefix of every rule input.
    prefixes: HashSet<String>,
    next_order: usize,
    /// The rule inputs in order, each with the first character of its
    /// output: what [`RomajiTable::next_kana`] searches, so that its cost
    /// grows with the rules that match and not with the table (a user's
    /// may have 10,000). Made when first needed, or by
    /// [`RomajiTable::map_keys`], and again after a change.
    starts: OnceLock<Vec<(String, Option<char>)>>,
}

impl RomajiTable {
    /// An empty table. Every key passes through unchanged until rules are
    /// added.
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in table: Hepburn and kunrei spellings, small kana with
    /// `x`/`l`, doubled consonants, and basic punctuation.
    pub fn default_table() -> Self {
        Self::from_tsv(DEFAULT_TABLE).expect("the built-in romaji table is valid")
    }

    /// Parses a table from tab-separated text: `input<TAB>output[<TAB>pending]`
    /// per line. Empty lines and lines starting with `#` are ignored. A later
    /// rule for the same input replaces an earlier one.
    pub fn from_tsv(text: &str) -> Result<Self, TableError> {
        let mut table = Self::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split('\t');
            let input = fields.next().unwrap_or("");
            let Some(output) = fields.next() else {
                return Err(TableError {
                    line: n + 1,
                    message: "expected input<TAB>output[<TAB>pending]".to_string(),
                });
            };
            let pending = fields.next().unwrap_or("");
            table
                .insert(input, output, pending)
                .map_err(|message| TableError {
                    line: n + 1,
                    message,
                })?;
        }
        Ok(table)
    }

    /// Adds or replaces one rule.
    ///
    /// `pending` is put back into the input buffer after `output` is emitted;
    /// it must be shorter than `input` so that composition always terminates.
    /// `input` is at most [`MAX_USER_INPUT_CHARS`] long, in every table, so
    /// that what a key may cost is bounded whoever wrote the table.
    pub fn insert(&mut self, input: &str, output: &str, pending: &str) -> Result<(), String> {
        if input.is_empty() {
            return Err("rule input is empty".to_string());
        }
        if input.chars().count() > MAX_USER_INPUT_CHARS {
            return Err(format!(
                "the input is longer than {MAX_USER_INPUT_CHARS} characters"
            ));
        }
        if pending.chars().count() >= input.chars().count() {
            return Err(format!(
                "pending `{pending}` must be shorter than input `{input}`"
            ));
        }
        for (at, _) in input.char_indices().skip(1) {
            self.prefixes.insert(input[..at].to_string());
        }
        self.starts = OnceLock::new();
        let order = self.next_order;
        self.next_order += 1;
        self.rules.insert(
            input.to_string(),
            Rule {
                output: output.to_string(),
                pending: pending.to_string(),
                order,
            },
        );
        Ok(())
    }

    /// Number of rules.
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// True if the table has no rules.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Iterates over `(input, output, pending)` in unspecified order.
    pub fn rules(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.rules
            .iter()
            .map(|(input, rule)| (input.as_str(), rule.output.as_str(), rule.pending.as_str()))
    }

    /// The rules in the order they were defined, a later rule for the same
    /// input in the place of the earlier one.
    fn ordered(&self) -> Vec<(&str, &Rule)> {
        let mut rules: Vec<(&str, &Rule)> = self
            .rules
            .iter()
            .map(|(input, rule)| (input.as_str(), rule))
            .collect();
        rules.sort_by_key(|(_, rule)| rule.order);
        rules
    }

    /// Reads a user's table in Google Japanese Input's format: what its
    /// romaji table editor exports and imports. That is
    /// `input<TAB>output[<TAB>next input]` per line, UTF-8, with no header
    /// and no comments. As there, an empty line, a line without a tab, a
    /// field after the third and a rule with no input, or with neither an
    /// output nor a next input, are left out; the number of lines left out,
    /// empty ones not counted, is returned with the table.
    ///
    /// A user's table is untrusted input, so it is bounded: see
    /// [`MAX_USER_RULES`], [`MAX_USER_INPUT_CHARS`] and
    /// [`MAX_USER_OUTPUT_CHARS`]. The next input must be shorter than the
    /// input, as in every table here. A table with no rules is refused.
    /// Every problem found is returned, up to [`MAX_REPORTED_PROBLEMS`].
    pub fn from_user_tsv(text: &str) -> Result<(Self, usize), Vec<TableError>> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut table = Self::new();
        let mut skipped = 0;
        let mut problems = Vec::new();
        let mut problem = |line: usize, message: String| {
            if problems.len() < MAX_REPORTED_PROBLEMS {
                problems.push(TableError { line, message });
            }
        };
        let mut rows = 0usize;
        for (n, line) in text.split('\n').enumerate() {
            let line = line.trim_end_matches(['\r', '\n']);
            let mut fields = line.split('\t');
            let input = fields.next().unwrap_or("");
            let Some(output) = fields.next() else {
                if !line.is_empty() {
                    skipped += 1;
                }
                continue;
            };
            let pending = fields.next().unwrap_or("");
            if input.is_empty() || (output.is_empty() && pending.is_empty()) {
                skipped += 1;
                continue;
            }
            rows += 1;
            if rows > MAX_USER_RULES {
                problem(
                    n + 1,
                    format!("more than {MAX_USER_RULES} rules (Google Japanese Input's limit too)"),
                );
                break;
            }
            if output.chars().count() > MAX_USER_OUTPUT_CHARS {
                problem(
                    n + 1,
                    format!("the output is longer than {MAX_USER_OUTPUT_CHARS} characters"),
                );
                continue;
            }
            if let Err(message) = table.insert(input, output, pending) {
                problem(n + 1, message);
            }
        }
        if problems.is_empty() && table.is_empty() {
            problems.push(TableError {
                line: 0,
                message: "the table has no rules".to_string(),
            });
        }
        if problems.is_empty() {
            Ok((table, skipped))
        } else {
            Err(problems)
        }
    }

    /// The table in Google Japanese Input's format, the rules in the order
    /// they were defined: what [`RomajiTable::from_user_tsv`] reads back.
    pub fn to_user_tsv(&self) -> String {
        let mut text = String::new();
        for (input, rule) in self.ordered() {
            text.push_str(input);
            text.push('\t');
            text.push_str(&rule.output);
            if !rule.pending.is_empty() {
                text.push('\t');
                text.push_str(&rule.pending);
            }
            text.push('\n');
        }
        text
    }

    /// The same table with every key of its rules (each character of an
    /// input, and of what a rule puts back) as `key` makes it: how a table
    /// written with the keys a user presses is made to read the characters
    /// a frontend sends for them.
    pub fn map_keys(&self, key: impl Fn(char) -> char) -> Self {
        let mut mapped = Self::new();
        for (input, rule) in self.ordered() {
            let input: String = input.chars().map(&key).collect();
            let pending: String = rule.pending.chars().map(&key).collect();
            // Characters for characters: the rule stays as valid as it was.
            let _ = mapped.insert(&input, &rule.output, &pending);
        }
        // Made here rather than at the first key that needs it.
        mapped.starts();
        mapped
    }

    fn starts(&self) -> &[(String, Option<char>)] {
        self.starts.get_or_init(|| {
            let mut starts: Vec<(String, Option<char>)> = self
                .rules
                .iter()
                .map(|(input, rule)| (input.clone(), rule.output.chars().next()))
                .collect();
            starts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            starts
        })
    }

    /// The kana that keys not yet a kana can still become: the first
    /// character of every rule that begins with `pending` (`k` → か, き, く,
    /// け, こ, っ, …), sorted. Empty if no rule does, as for a Latin letter
    /// that no rule starts with.
    pub fn next_kana(&self, pending: &str) -> Vec<char> {
        // The inputs that begin with `pending` are next to each other in
        // order, from the first one that is not smaller than it.
        let starts = self.starts();
        let from = starts.partition_point(|(input, _)| input.as_str() < pending);
        let mut next: Vec<char> = starts[from..]
            .iter()
            .take_while(|(input, _)| input.starts_with(pending))
            .filter_map(|(_, first)| *first)
            .collect();
        next.sort_unstable();
        next.dedup();
        next
    }

    /// The small tsu the table makes of `key` typed twice, if it doubles
    /// the key: its rule for the pair is `っ` (or `ッ`) and puts the key
    /// back, as `kk → っ` + `k` does.
    fn doubling(&self, key: char) -> Option<&str> {
        let mut pair = String::with_capacity(2 * key.len_utf8());
        pair.push(key);
        pair.push(key);
        let rule = self.rules.get(&pair)?;
        let mut back = rule.pending.chars();
        let doubles = matches!(rule.output.as_str(), "っ" | "ッ")
            && back.next() == Some(key)
            && back.next().is_none();
        doubles.then_some(rule.output.as_str())
    }

    /// Whether `next` typed after `key` can make a kana with it: the pair
    /// is a rule or the start of one (`w` `a` → わ, `t` `s` → つ…).
    fn continues(&self, key: char, next: char) -> bool {
        let mut pair = String::with_capacity(key.len_utf8() + next.len_utf8());
        pair.push(key);
        pair.push(next);
        self.prefixes.contains(&pair) || self.rules.contains_key(&pair)
    }
}

/// The key of laughter (`草ｗｗｗ`), the one consonant that Japanese text
/// writes on its own: a run of it is held from its second key, and three
/// or more are letters even before a kana (module docs).
const LAUGHTER: char = 'w';

/// How laughter is written: the full-width form of [`LAUGHTER`], as
/// Japanese text writes it. Only the letters of a run are; a single `w`
/// and every other letter stay as typed.
const LAUGHTER_LETTER: char = 'ｗ';

/// Most keys of a run the composer holds: one fewer than a rule's input
/// may have, so that the pending keys stay as short as the table's. Keys
/// of a longer run are letters before the run is decided.
const MAX_HELD_RUN: usize = MAX_USER_INPUT_CHARS - 1;

/// The run of one character that `text` starts with: the character, how
/// many times it repeats, and what follows.
fn leading_run(text: &str) -> Option<(char, usize, &str)> {
    let first = text.chars().next()?;
    let end = text.find(|c| c != first).unwrap_or(text.len());
    Some((first, end / first.len_utf8(), &text[end..]))
}

/// Most rules a user's table may have: Google Japanese Input's limit.
pub const MAX_USER_RULES: usize = 10_000;
/// Longest input of a rule, in characters, in a user's table and in any
/// other. Each key typed may look up every part of what is pending, so
/// this bounds the work of a key press.
pub const MAX_USER_INPUT_CHARS: usize = 16;
/// Longest output of a rule in a user's table, in characters.
pub const MAX_USER_OUTPUT_CHARS: usize = 64;
/// Most problems [`RomajiTable::from_user_tsv`] reports.
pub const MAX_REPORTED_PROBLEMS: usize = 20;

/// Incremental romaji-to-kana state machine.
#[derive(Debug, Clone)]
pub struct Composer {
    table: Arc<RomajiTable>,
    kana: String,
    pending: String,
    /// The key the table has just doubled: the last kana is the small tsu
    /// its pair made, and the key is pending again (`kk` → `っ` + `k`). The
    /// same key once more takes the small tsu back: a run of three is held.
    doubled: Option<char>,
    /// How many of the last kana are a run of [`LAUGHTER`] the composer
    /// holds: they are shown as letters (`ｗｗ`), but the next key may still
    /// make kana of them (`っわ`). Nothing is pending while there is one.
    held: usize,
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

impl Composer {
    /// A composer using the built-in table.
    pub fn new() -> Self {
        Self::with_table(Arc::new(RomajiTable::default_table()))
    }

    /// A composer using a custom table. Tables are shared, so creating a
    /// composer per input context is cheap.
    pub fn with_table(table: Arc<RomajiTable>) -> Self {
        Composer {
            table,
            kana: String::new(),
            pending: String::new(),
            doubled: None,
            held: 0,
        }
    }

    /// Feeds one key.
    pub fn push(&mut self, key: char) {
        let doubled = self.doubled.take();
        if is_sound_mark(key)
            && self.pending.is_empty()
            && let Some(last) = self.kana.chars().next_back()
            && let Some(joined) = with_sound_mark(last, key)
        {
            self.kana.pop();
            self.kana.push(joined);
            return;
        }
        // (A held run ends in `ｗ`, which takes no sound mark.)
        self.take_back_run();
        if doubled == Some(key) {
            // The third key of a run: the pair before it is no doubled
            // consonant yet, and the run is held as typed with this key.
            self.kana.pop();
            self.pending.insert(0, key);
        }
        self.pending.push(key);
        self.compose();
    }

    /// Makes what it can of the pending keys.
    fn compose(&mut self) {
        let mut doubled = None;
        // Each pass either stops or strictly shortens `pending` (rules put
        // back less than they consume, a run ends in fewer keys than it
        // had), so this terminates.
        while !self.pending.is_empty() {
            let held = self.held_run();
            let laughter = held.is_some() && self.pending.starts_with(LAUGHTER);
            let waits = self.table.prefixes.contains(&self.pending);
            let rule = self.table.rules.get(&self.pending);
            if laughter && (waits || held == Some(2) || rule.is_none()) {
                // Laughter, unless the table has a rule for the run itself:
                // letters until the next key decides. (Its pair is not
                // doubled yet, and the table's longer rule may still come.)
                self.hold_run();
                break;
            }
            if waits {
                // A longer rule could still match; wait for the next key.
                break;
            }
            match (rule, held) {
                (Some(rule), _) => {
                    doubled = match leading_run(&self.pending) {
                        Some((key, 2, "")) if self.table.doubling(key).is_some() => Some(key),
                        _ => None,
                    };
                    if laughter && rule.output.chars().all(|c| c == LAUGHTER) {
                        // The table's own letters of laughter (`www → w`).
                        let letters = rule.output.chars().map(|_| LAUGHTER_LETTER);
                        self.kana.extend(letters);
                    } else {
                        self.kana.push_str(&rule.output);
                    }
                    self.pending.clear();
                    self.pending.push_str(&rule.pending);
                    continue;
                }
                (None, Some(n)) if n > MAX_HELD_RUN => {
                    // Too long to hold: the first key is a letter.
                    let first = self.pending.remove(0);
                    self.kana.push(first);
                    continue;
                }
                (None, Some(_)) => break,
                (None, None) => {}
            }
            doubled = None;
            if self.end_run() {
                continue;
            }
            // The newest key broke the sequence. Resolve the longest leading
            // part that is a complete rule, or pass one character through.
            let mut resolved = None;
            for (at, _) in self.pending.char_indices().skip(1) {
                if let Some(rule) = self.table.rules.get(&self.pending[..at]) {
                    resolved = Some((at, rule));
                }
            }
            match resolved {
                Some((at, rule)) => {
                    self.kana.push_str(&rule.output);
                    let rest = format!("{}{}", rule.pending, &self.pending[at..]);
                    self.pending = rest;
                }
                None => {
                    let first = self.pending.remove(0);
                    self.kana.push(first);
                }
            }
        }
        self.doubled = doubled.filter(|&key| self.pending.chars().eq([key]));
    }

    /// How many keys the run is if the pending keys are one the composer
    /// holds until the key after it: of a key the table doubles, two or
    /// more of [`LAUGHTER`] or three or more of another.
    fn held_run(&self) -> Option<usize> {
        let (key, n, rest) = leading_run(&self.pending)?;
        let least = if key == LAUGHTER { 2 } else { 3 };
        (rest.is_empty() && n >= least && self.table.doubling(key).is_some()).then_some(n)
    }

    /// Holds the pending run of [`LAUGHTER`] as letters in the kana. Of a
    /// run longer than [`MAX_HELD_RUN`] the first keys are letters for good.
    fn hold_run(&mut self) {
        let n = self.pending.chars().count();
        self.kana.extend(std::iter::repeat_n(LAUGHTER_LETTER, n));
        self.pending.clear();
        self.held = n.min(MAX_HELD_RUN);
    }

    /// Makes the held run keys again, pending, for the key after it.
    fn take_back_run(&mut self) {
        for _ in 0..std::mem::take(&mut self.held) {
            self.kana.pop();
            self.pending.push(LAUGHTER);
        }
    }

    /// Decides a run of two or more of one key the table doubles, at the
    /// start of the pending keys, now that another key follows it. Returns
    /// false if the pending keys do not start with one.
    fn end_run(&mut self) -> bool {
        let Some((key, n, rest)) = leading_run(&self.pending) else {
            return false;
        };
        let Some(next) = rest.chars().next() else {
            return false;
        };
        let Some(tsu) = self.table.doubling(key).filter(|_| n >= 2) else {
            return false;
        };
        let rest = rest.to_string();
        let letter = if key == LAUGHTER {
            LAUGHTER_LETTER
        } else {
            key
        };
        if !self.table.continues(key, next) {
            // Nothing that makes a kana with it: letters.
            self.kana.extend(std::iter::repeat_n(letter, n));
            self.pending = rest;
            return true;
        }
        if key == LAUGHTER && n >= 3 {
            // Laughter before a word (`wwwwakaru`): the last `w` begins it.
            self.kana.extend(std::iter::repeat_n(letter, n - 1));
        } else {
            // A doubled consonant, as the table has it: a small tsu for
            // each key but the last.
            for _ in 1..n {
                self.kana.push_str(tsu);
            }
        }
        self.pending = format!("{key}{rest}");
        true
    }

    /// Feeds several keys.
    pub fn push_str(&mut self, keys: &str) {
        for key in keys.chars() {
            self.push(key);
        }
    }

    /// Deletes the last pending key, or the last kana if nothing is pending.
    /// Returns false if there was nothing to delete.
    ///
    /// Of a held run of `w` (laughter, module docs) the last letter goes
    /// and the rest is still held, but a single `w` left is a pending key
    /// again, as it was before the second was typed.
    pub fn backspace(&mut self) -> bool {
        self.doubled = None;
        if self.held > 0 {
            self.kana.pop();
            self.held -= 1;
            if self.held == 1 {
                self.kana.pop();
                self.held = 0;
                self.pending.push(LAUGHTER);
            }
            return true;
        }
        self.pending.pop().is_some() || self.kana.pop().is_some()
    }

    /// Clears all state.
    pub fn clear(&mut self) {
        self.kana.clear();
        self.pending.clear();
        self.doubled = None;
        self.held = 0;
    }

    /// True if nothing has been typed (or everything was deleted).
    pub fn is_empty(&self) -> bool {
        self.kana.is_empty() && self.pending.is_empty()
    }

    /// Kana produced so far, without the pending keys. A run of `w` the
    /// composer holds is here as the letters it shows (`ｗｗ`), though the
    /// next key may still make kana of it (`っわ`).
    pub fn kana(&self) -> &str {
        &self.kana
    }

    /// Keys typed that do not form a kana yet.
    pub fn pending(&self) -> &str {
        &self.pending
    }

    /// The kana the pending keys are if nothing is typed after them: `ん` for
    /// an `n`, which the next key may still make another kana (`な`). Empty if
    /// the table makes no kana of them as they stand, and if nothing is
    /// pending.
    pub fn alone(&self) -> &str {
        self.table
            .rules
            .get(&self.pending)
            .filter(|rule| rule.pending.is_empty())
            .map_or("", |rule| rule.output.as_str())
    }

    /// What to display while typing: kana followed by the pending keys.
    pub fn preedit(&self) -> String {
        format!("{}{}", self.kana, self.pending)
    }

    /// The reading to convert: kana plus the pending keys resolved as far as
    /// they can be (a trailing `n` becomes `ん`). Pending keys that are not a
    /// complete rule are kept as typed, and so is a run that nothing
    /// followed: `kkk` is letters (and `ww` is `ｗｗ`, already in the kana).
    pub fn reading(&self) -> String {
        let mut reading = self.kana.clone();
        reading.push_str(match self.alone() {
            "" => &self.pending,
            kana => kana,
        });
        reading
    }
}

/// Kana that take the voiced sound mark (`゛`), and what they become with
/// it, in the same order; then the same for the semi-voiced mark (`゜`).
const UNVOICED: &str = "かきくけこさしすせそたちつてとはひふへほうゝ\
                        カキクケコサシスセソタチツテトハヒフヘホウヽ";
const VOICED: &str = "がぎぐげござじずぜぞだぢづでどばびぶべぼゔゞ\
                      ガギグゲゴザジズゼゾダヂヅデドバビブベボヴヾ";
const UNSEMI_VOICED: &str = "はひふへほハヒフヘホ";
const SEMI_VOICED: &str = "ぱぴぷぺぽパピプペポ";

/// Whether `c` is a sound mark (`゛` or `゜`, or their half-width forms).
fn is_sound_mark(c: char) -> bool {
    matches!(c, '゛' | '゜' | 'ﾞ' | 'ﾟ')
}

/// `kana` with the sound mark `mark` (`゛` or `゜`, or their half-width
/// forms), if it takes it.
fn with_sound_mark(kana: char, mark: char) -> Option<char> {
    let (from, to) = match mark {
        '゛' | 'ﾞ' => (UNVOICED, VOICED),
        '゜' | 'ﾟ' => (UNSEMI_VOICED, SEMI_VOICED),
        _ => return None,
    };
    let index = from.chars().position(|c| c == kana)?;
    to.chars().nth(index)
}

/// Spells a kana string in romaji using `table`, preferring the shortest
/// spelling of each kana and, among equally short ones, the rule defined
/// first. Characters with no rule are copied through.
///
/// This is the inverse of typing, used to simulate keystrokes in benchmarks
/// and tests: feeding the result to a [`Composer`] with the same table yields
/// the original kana for ordinary text.
pub fn kana_to_romaji(table: &RomajiTable, kana: &str) -> String {
    let mut inverse: HashMap<&str, (&str, usize)> = HashMap::new();
    let mut longest = 1;
    for (input, rule) in &table.rules {
        if !rule.pending.is_empty() || rule.output.is_empty() {
            continue;
        }
        longest = longest.max(rule.output.chars().count());
        let better = match inverse.get(rule.output.as_str()) {
            None => true,
            Some(&(current, order)) => (input.len(), rule.order) < (current.len(), order),
        };
        if better {
            inverse.insert(&rule.output, (input, rule.order));
        }
    }

    // Split the text into pieces: (kana, romaji if a rule spells it).
    let bounds: Vec<usize> = kana
        .char_indices()
        .map(|(at, _)| at)
        .chain([kana.len()])
        .collect();
    let mut pieces: Vec<(&str, Option<&str>)> = Vec::new();
    let mut i = 0;
    while i + 1 < bounds.len() {
        let remaining = bounds.len() - 1 - i;
        let mut len = longest.min(remaining);
        loop {
            let text = &kana[bounds[i]..bounds[i + len]];
            if let Some(&(input, _)) = inverse.get(text) {
                pieces.push((text, Some(input)));
                break;
            }
            if len == 1 {
                pieces.push((text, None));
                break;
            }
            len -= 1;
        }
        i += len;
    }

    let is_consonant = |c: char| c.is_ascii_lowercase() && !"aiueo".contains(c);
    let doubles = |c: char| {
        table
            .rules
            .get(&format!("{c}{c}"))
            .is_some_and(|rule| rule.output == "っ")
    };
    let mut out = String::new();
    for (index, &(text, romaji)) in pieces.iter().enumerate() {
        let Some(romaji) = romaji else {
            out.push_str(text);
            continue;
        };
        // First key of the next piece, if a rule spells it.
        let next_key = pieces
            .get(index + 1)
            .and_then(|&(_, next)| next)
            .and_then(|next| next.chars().next());
        match (text, next_key) {
            // Double the next consonant, as a person would type it.
            ("っ", Some(c)) if is_consonant(c) && c != 'n' && doubles(c) => out.push(c),
            // A single `n` is enough before a consonant that cannot continue it.
            ("ん", Some(c)) if romaji == "n" && is_consonant(c) && c != 'n' && c != 'y' => {
                out.push('n');
            }
            ("ん", _) if romaji == "n" && table.rules.contains_key("nn") => out.push_str("nn"),
            _ => out.push_str(romaji),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compose(keys: &str) -> (String, String) {
        let mut c = Composer::new();
        c.push_str(keys);
        (c.kana().to_string(), c.pending().to_string())
    }

    fn kana(keys: &str) -> String {
        let (kana, pending) = compose(keys);
        assert_eq!(pending, "", "unexpected pending keys for {keys}");
        kana
    }

    #[test]
    fn basic_syllables() {
        assert_eq!(kana("aiueo"), "あいうえお");
        assert_eq!(kana("kakikukeko"), "かきくけこ");
        assert_eq!(kana("shichitsufuji"), "しちつふじ");
        assert_eq!(kana("sitituhuzi"), "しちつふじ");
        assert_eq!(kana("kyoutoshi"), "きょうとし");
        assert_eq!(kana("jagyuuzyo"), "じゃぎゅうじょ");
    }

    #[test]
    fn next_kana_of_pending_keys() {
        let table = RomajiTable::default_table();
        let k = table.next_kana("k");
        for kana in ['か', 'き', 'く', 'け', 'こ'] {
            assert!(k.contains(&kana), "{kana} after k");
        }
        assert!(!k.contains(&'さ'));
        assert!(
            k.windows(2).all(|pair| pair[0] < pair[1]),
            "sorted, once each"
        );
        let ky = table.next_kana("ky");
        assert!(ky.contains(&'き') && !ky.contains(&'か'));
        assert!(table.next_kana("q!").is_empty());
    }

    /// `next_kana` without its index: every rule looked at.
    fn next_kana_by_scan(table: &RomajiTable, pending: &str) -> Vec<char> {
        let mut next: Vec<char> = table
            .rules()
            .filter(|(input, _, _)| input.starts_with(pending))
            .filter_map(|(_, output, _)| output.chars().next())
            .collect();
        next.sort_unstable();
        next.dedup();
        next
    }

    #[test]
    fn next_kana_finds_what_a_scan_of_every_rule_finds() {
        let mut table = RomajiTable::default_table();
        let check = |table: &RomajiTable| {
            let inputs: Vec<String> = table.rules().map(|(input, _, _)| input.into()).collect();
            for input in &inputs {
                for (end, _) in input.char_indices().skip(1).chain([(input.len(), ' ')]) {
                    let pending = &input[..end];
                    assert_eq!(
                        table.next_kana(pending),
                        next_kana_by_scan(table, pending),
                        "after {pending:?}"
                    );
                }
            }
            for pending in ["q!", "\u{10FFFF}", "zz", "~"] {
                assert_eq!(table.next_kana(pending), next_kana_by_scan(table, pending));
            }
        };
        check(&table);
        // A rule added after the index was made is found, and one replaced
        // is found with its new output.
        table.insert("kq", "ぽ", "").unwrap();
        table.insert("ka", "カ", "").unwrap();
        assert!(table.next_kana("k").contains(&'ぽ'));
        assert!(table.next_kana("ka").contains(&'カ'));
        assert!(!table.next_kana("ka").contains(&'か'));
        check(&table);
        // A rule with an empty output has no next kana.
        table.insert("vvv", "", "").unwrap();
        check(&table);
        // And the same for a table whose keys were mapped.
        let mapped = table.map_keys(|key| key.to_ascii_uppercase());
        assert!(mapped.next_kana("K").contains(&'ぽ'));
        assert!(mapped.next_kana("k").is_empty());
        check(&mapped);
    }

    #[test]
    fn pending_consonants_wait() {
        assert_eq!(compose("k"), ("".to_string(), "k".to_string()));
        assert_eq!(compose("ky"), ("".to_string(), "ky".to_string()));
        assert_eq!(compose("kak"), ("か".to_string(), "k".to_string()));
        assert_eq!(compose("sh"), ("".to_string(), "sh".to_string()));
    }

    #[test]
    fn moraic_nasal() {
        // A lone n stays pending: it could still become な.
        assert_eq!(compose("n"), ("".to_string(), "n".to_string()));
        assert_eq!(compose("kan"), ("か".to_string(), "n".to_string()));
        assert_eq!(kana("kana"), "かな");
        // As in other Japanese IMEs, `nn` is ん, so かんな needs three n's.
        assert_eq!(kana("kanna"), "かんあ");
        assert_eq!(kana("kannna"), "かんな");
        assert_eq!(kana("kann"), "かん");
        assert_eq!(kana("kan'i"), "かんい");
        assert_eq!(kana("kani"), "かに");
        // n followed by a consonant resolves by itself.
        assert_eq!(compose("kank"), ("かん".to_string(), "k".to_string()));
        assert_eq!(kana("kanji"), "かんじ");
        assert_eq!(compose("shinbun"), ("しんぶ".to_string(), "n".to_string()));
        assert_eq!(kana("konnyaku"), "こんやく");
        assert_eq!(kana("konnnyaku"), "こんにゃく");
        assert_eq!(kana("kinyuu"), "きにゅう");
    }

    #[test]
    fn sound_marks_join_the_kana_before_them() {
        // Kana input: the keys type kana and the marks themselves.
        assert_eq!(kana("か゛"), "が");
        assert_eq!(kana("は゜ん"), "ぱん");
        assert_eq!(kana("う゛"), "ゔ");
        assert_eq!(kana("ほ゛ほ゜"), "ぼぽ");
        assert_eq!(kana("カ゛"), "ガ");
        // Half-width marks, as a keyboard layout produces them.
        assert_eq!(kana("かﾞ"), "が");
        // A kana that does not take the mark keeps it beside it, and so
        // does a kana that has one already.
        assert_eq!(kana("あ゛"), "あ゛");
        assert_eq!(kana("か゜"), "か゜");
        assert_eq!(kana("か゛゛"), "が゛");
        assert_eq!(kana("゛"), "゛");
        // After a romaji spelling too: the kana is what counts.
        assert_eq!(kana("ka゛"), "が");
        // Not while keys are pending: `k` `゛` is not a kana with a mark.
        assert_eq!(compose("k゛"), ("k゛".to_string(), "".to_string()));
        // The joined kana is one character to delete.
        let mut c = Composer::new();
        c.push_str("か゛");
        assert!(c.backspace());
        assert!(c.is_empty());
    }

    #[test]
    fn trailing_n_resolves_in_reading() {
        let mut c = Composer::new();
        c.push_str("shinbun");
        assert_eq!(c.kana(), "しんぶ");
        assert_eq!(c.pending(), "n");
        assert_eq!(c.preedit(), "しんぶn");
        assert_eq!(c.reading(), "しんぶん");
        c.clear();
        c.push_str("kak");
        assert_eq!(c.reading(), "かk");
    }

    #[test]
    fn small_tsu() {
        assert_eq!(kana("kitte"), "きって");
        assert_eq!(compose("kitt"), ("きっ".to_string(), "t".to_string()));
        assert_eq!(kana("zasshi"), "ざっし");
        assert_eq!(kana("matcha"), "まっちゃ");
        assert_eq!(kana("maccha"), "まっちゃ");
        assert_eq!(kana("atta"), "あった");
        assert_eq!(kana("xtu"), "っ");
        assert_eq!(kana("ltsu"), "っ");
        // A run before a vowel is doubled as the table has it: emphasis.
        assert_eq!(kana("kappppa"), "かっっっぱ");
        assert_eq!(kana("sugggoi"), "すっっごい");
    }

    /// What is shown after each key, and what the reading is in the end.
    fn shown(keys: &str) -> (Vec<String>, String) {
        let mut c = Composer::new();
        let shown = keys
            .chars()
            .map(|key| {
                c.push(key);
                c.preedit()
            })
            .collect();
        (shown, c.reading())
    }

    #[test]
    fn laughter_is_letters() {
        // Shown and read as letters, full-width.
        for (keys, letters) in [
            ("www", "ｗｗｗ"),
            ("wwww", "ｗｗｗｗ"),
            ("ww", "ｗｗ"),
            ("wwwwww", "ｗｗｗｗｗｗ"),
        ] {
            assert_eq!(shown(keys).1, letters);
            assert_eq!(shown(keys).0.last().unwrap(), letters);
        }
        assert_eq!(shown("kusawww").1, "くさｗｗｗ");
        assert_eq!(kana("ww."), "ｗｗ。");
        assert_eq!(kana("kusawww."), "くさｗｗｗ。");
        // Letters from the second key: there is no `っw` on the way. The
        // first `w` is a pending key, as typed, like any other.
        let (steps, _) = shown("kusawww");
        assert_eq!(steps[4..], ["くさw", "くさｗｗ", "くさｗｗｗ"]);
        // A held run is in the kana, and nothing is pending.
        assert_eq!(compose("kusaww"), ("くさｗｗ".to_string(), String::new()));
        // A single `w` is no laughter: a letter as typed.
        assert_eq!(shown("kusaw").1, "くさw");
        assert_eq!(kana("kusaw."), "くさw。");
        // Before what cannot follow `w`: punctuation, a symbol as frontends
        // send it, a digit, a consonant, a space.
        assert_eq!(kana("ww,"), "ｗｗ、");
        assert_eq!(kana("www！"), "ｗｗｗ！");
        assert_eq!(kana("ww1"), "ｗｗ1");
        assert_eq!(kana("wwkusa"), "ｗｗくさ");
        assert_eq!(kana("www "), "ｗｗｗ ");
        assert_eq!(compose("wwwk"), ("ｗｗｗ".to_string(), "k".to_string()));
    }

    #[test]
    fn a_doubled_w_before_a_kana_is_still_a_small_tsu() {
        assert_eq!(kana("wwa"), "っわ");
        assert_eq!(kana("wawwa"), "わっわ");
        assert_eq!(kana("uwwa"), "うっわ");
        assert_eq!(kana("wwo"), "っを");
        // Three or more are laughter before a word: the last `w` begins it.
        assert_eq!(kana("wwwa"), "ｗｗわ");
        assert_eq!(kana("kusawwwwakaru"), "くさｗｗｗわかる");
        // While a pair is held it shows as letters, and becomes っ only
        // with the vowel.
        let (steps, reading) = shown("wawwa");
        assert_eq!(steps, ["w", "わ", "わw", "わｗｗ", "わっわ"]);
        assert_eq!(reading, "わっわ");
        let (steps, _) = shown("wwwwa");
        assert_eq!(steps, ["w", "ｗｗ", "ｗｗｗ", "ｗｗｗｗ", "ｗｗｗわ"]);
        // A key that can only begin a kana with `w` makes it a small tsu.
        assert_eq!(compose("wwy"), ("っ".to_string(), "wy".to_string()));
    }

    #[test]
    fn other_runs_are_letters_unless_a_kana_follows() {
        // A pair is doubled at once, as in other input methods.
        assert_eq!(shown("kitt").0.last().unwrap(), "きっt");
        // A third key takes the small tsu back.
        let (steps, reading) = shown("kkk");
        assert_eq!(steps, ["k", "っk", "kkk"]);
        assert_eq!(reading, "kkk");
        assert_eq!(
            shown("zzz"),
            (vec!["z".into(), "っz".into(), "zzz".into()], "zzz".into())
        );
        assert_eq!(shown("xxxsan").1, "xxxさん");
        assert_eq!(kana("kkk."), "kkk。");
        // Before a vowel the table decides.
        assert_eq!(shown("sugggo").0[3..], ["すっg", "すggg", "すっっご"]);
        assert_eq!(kana("ittta"), "いっった");
        // A pair at the end is left as the table makes it.
        assert_eq!(shown("hmm").1, "hっm");
        assert_eq!(kana("kk."), "っk。");
        // Doubled consonants of real words, through the run rule.
        assert_eq!(kana("matcha"), "まっちゃ");
        assert_eq!(kana("zasshi"), "ざっし");
        assert_eq!(kana("mittsu"), "みっつ");
        assert_eq!(kana("kyakka"), "きゃっか");
        // `nn` is ん, not a doubled consonant.
        assert_eq!(kana("konnnichiha"), "こんにちは");
    }

    /// The rule for runs changes nothing for a doubled consonant before a
    /// kana: for every one of the built-in table, and every kana it can
    /// begin, it is a small tsu, then that kana.
    #[test]
    fn every_doubled_consonant_before_a_kana_is_a_small_tsu() {
        let table = RomajiTable::default_table();
        let mut checked = 0;
        for (input, _, back) in table.rules() {
            let mut keys = input.chars();
            let (Some(key), Some(second)) = (keys.next(), keys.next()) else {
                continue;
            };
            if table.doubling(key).is_none() || second == key || !back.is_empty() {
                continue;
            }
            let mut alone = Composer::new();
            alone.push_str(input);
            let mut doubled = Composer::new();
            doubled.push(key);
            doubled.push_str(input);
            assert_eq!(
                doubled.preedit(),
                format!("っ{}", alone.preedit()),
                "{key}{input}"
            );
            checked += 1;
        }
        assert!(checked > 150, "only {checked} rules");
    }

    #[test]
    fn backspace_inside_a_run() {
        // The small tsu of a pair stays when its key is deleted, as in
        // other input methods: `att` and Backspace types あっ.
        let mut c = Composer::new();
        c.push_str("att");
        c.backspace();
        assert_eq!(
            (c.preedit(), c.reading()),
            ("あっ".to_string(), "あっ".to_string())
        );
        c.push_str("ta");
        assert_eq!(c.kana(), "あった");
        // A held run loses its last letter and stays held; what follows
        // decides.
        let mut c = Composer::new();
        c.push_str("www");
        assert!(c.backspace());
        assert_eq!(c.preedit(), "ｗｗ");
        assert_eq!(c.reading(), "ｗｗ");
        c.push('a');
        assert_eq!(c.kana(), "っわ");
        // A single `w` left is a pending key again, as after typing one.
        let mut c = Composer::new();
        c.push_str("kusaww");
        assert!(c.backspace());
        assert_eq!(
            compose("kusaw"),
            (c.kana().to_string(), c.pending().to_string())
        );
        c.push('a');
        assert_eq!(c.kana(), "くさわ");
        c.push_str("www");
        assert!(c.backspace() && c.backspace() && c.backspace());
        assert_eq!(c.preedit(), "くさわ");
        let mut c = Composer::new();
        c.push_str("kkk");
        c.backspace();
        assert_eq!(
            (c.preedit(), c.reading()),
            ("kk".to_string(), "kk".to_string())
        );
        c.push('.');
        assert_eq!(c.kana(), "kk。");
        c.clear();
        c.push_str("kkk");
        c.backspace();
        c.push('a');
        assert_eq!(c.kana(), "っか");
        // Deleting the pending key of a pair forgets the pair: the next two
        // keys are a pair of their own.
        let mut c = Composer::new();
        c.push_str("kk");
        c.backspace();
        c.push_str("kk");
        assert_eq!(c.preedit(), "っっk");
    }

    #[test]
    fn a_long_run_stays_within_the_bound() {
        let letters = "ｗ".repeat(40);
        let mut c = Composer::new();
        for _ in 0..40 {
            c.push('w');
            assert!(c.held <= MAX_HELD_RUN && c.pending().chars().count() <= 1);
        }
        assert_eq!(c.preedit(), letters);
        assert_eq!(c.reading(), letters);
        let mut before = c.clone();
        c.push('.');
        assert_eq!(c.kana(), format!("{letters}。"));
        // Before a kana: the held keys and this one are within a rule's
        // input, and the last `w` begins the kana.
        before.push('a');
        assert_eq!(before.kana(), format!("{}わ", "ｗ".repeat(39)));
        let mut c = Composer::new();
        c.push_str(&"k".repeat(40));
        assert!(c.pending().chars().count() <= MAX_HELD_RUN);
        assert_eq!(c.reading(), "k".repeat(40));
    }

    #[test]
    fn runs_with_a_users_table() {
        let typed = |table: &str, keys: &str| {
            let (table, _) = RomajiTable::from_user_tsv(table).unwrap();
            let mut c = Composer::with_table(Arc::new(table));
            c.push_str(keys);
            (c.preedit(), c.reading())
        };
        let pair = |s: &str| (s.to_string(), s.to_string());
        // A table that doubles `w` and `k` as the built-in one does.
        let doubles = "wa\tわ\nka\tか\na\tあ\nww\tっ\tw\nkk\tっ\tk\n.\t。\n";
        assert_eq!(typed(doubles, "www"), pair("ｗｗｗ"));
        assert_eq!(typed(doubles, "ww."), pair("ｗｗ。"));
        assert_eq!(typed(doubles, "wwa"), pair("っわ"));
        assert_eq!(typed(doubles, "kkk"), pair("kkk"));
        assert_eq!(typed(doubles, "kka"), pair("っか"));
        // A small tsu in katakana is a doubling too.
        assert_eq!(typed("ka\tカ\nkk\tッ\tk\n", "kkka"), pair("ッッカ"));
        assert_eq!(typed("ka\tカ\nkk\tッ\tk\n", "kkk"), pair("kkk"));
        // A table that does not double `w` is left as it is.
        assert_eq!(
            typed("wa\tわ\nww\tｗ\n", "www"),
            ("ｗw".into(), "ｗw".into())
        );
        assert_eq!(typed("wa\tわ\n", "www"), pair("www"));
        // A pair that puts nothing back is no doubling.
        assert_eq!(
            typed("ka\tか\nkk\tっ\n", "kkk"),
            ("っk".into(), "っk".into())
        );
        // The table's own rule for a longer run comes first: here `www → w`
        // putting back `ww`. The `w` it writes is laughter as well.
        let longer = "wa\tわ\nww\tっ\tw\nwww\tw\tww\n";
        assert_eq!(typed(longer, "www"), pair("ｗｗｗ"));
        assert_eq!(typed(longer, "wwwwa"), pair("ｗｗっわ"));
        // Its other letters are written as the table has them.
        let other = "wa\tわ\nww\tっ\tw\nwww\tW\tww\n";
        assert_eq!(typed(other, "www"), pair("Wｗｗ"));
    }

    #[test]
    fn small_kana_and_loanword_sounds() {
        assert_eq!(kana("fairu"), "ふぁいる");
        assert_eq!(kana("thi-"), "てぃー");
        assert_eq!(kana("vaiorinn"), "ゔぁいおりん");
        assert_eq!(kana("xaxixuxexo"), "ぁぃぅぇぉ");
        assert_eq!(kana("lyalyulyo"), "ゃゅょ");
        assert_eq!(kana("webu"), "うぇぶ");
    }

    #[test]
    fn punctuation_and_passthrough() {
        assert_eq!(kana("ra-men,."), "らーめん、。");
        assert_eq!(kana("[a]"), "「あ」");
        // Keys without a rule pass through unchanged.
        assert_eq!(kana("a1!A"), "あ1!A");
        // A consonant that cannot continue is passed through.
        assert_eq!(compose("kq"), ("k".to_string(), "q".to_string()));
    }

    #[test]
    fn backspace_removes_pending_then_kana() {
        let mut c = Composer::new();
        c.push_str("kaky");
        assert_eq!(c.preedit(), "かky");
        assert!(c.backspace());
        assert_eq!(c.preedit(), "かk");
        assert!(c.backspace());
        assert_eq!(c.preedit(), "か");
        assert!(c.backspace());
        assert_eq!(c.preedit(), "");
        assert!(c.is_empty());
        assert!(!c.backspace());
        // Typing continues normally after deleting.
        c.push_str("kyo");
        c.backspace();
        c.push_str("ka");
        assert_eq!(c.kana(), "きか");
    }

    #[test]
    fn backspace_after_small_tsu() {
        let mut c = Composer::new();
        c.push_str("kitt");
        assert_eq!(c.preedit(), "きっt");
        c.backspace();
        assert_eq!(c.preedit(), "きっ");
        c.backspace();
        assert_eq!(c.preedit(), "き");
    }

    #[test]
    fn custom_table() {
        let table =
            RomajiTable::from_tsv("# comment\n\na\tあ\nka\tか\nkk\tっ\tk\n;\tん\n").unwrap();
        let mut c = Composer::with_table(Arc::new(table));
        c.push_str("kakka;x");
        assert_eq!(c.kana(), "かっかんx");
    }

    #[test]
    fn overriding_a_default_rule() {
        let mut table = RomajiTable::default_table();
        table.insert("la", "ら", "").unwrap();
        let mut c = Composer::with_table(Arc::new(table));
        c.push_str("la");
        assert_eq!(c.kana(), "ら");
    }

    #[test]
    fn rejects_rules_that_could_loop() {
        assert!(RomajiTable::from_tsv("a\tあ\ta\n").is_err());
        assert!(RomajiTable::from_tsv("a\n").is_err());
        assert!(RomajiTable::from_tsv("\tあ\n").is_err());
    }

    #[test]
    fn default_table_is_consistent() {
        let table = RomajiTable::default_table();
        assert!(table.len() > 250);
        for (input, _, pending) in table.rules() {
            assert!(pending.len() < input.len());
        }
    }

    #[test]
    fn kana_to_romaji_round_trips() {
        let table = RomajiTable::default_table();
        for text in [
            "きょうはいいてんきですね",
            "がっこうにいった",
            "しんぶんをよんだ",
            "こんにゃくとかんい",
            "ほんやにいく",
            "らーめん、たべたい。",
            "ふぁいるをてぃーにゔぁいおりん",
            "まっちゃとざっし",
            "あんない",
            "ん",
            "っ",
            "あっ",
            "くさｗｗｗ。",
            "わっわ",
            "zzz",
        ] {
            let romaji = kana_to_romaji(&table, text);
            let mut c = Composer::with_table(Arc::new(table.clone()));
            c.push_str(&romaji);
            assert_eq!(c.reading(), text, "romaji was {romaji}");
        }
        assert_eq!(kana_to_romaji(&table, "がっこう"), "gakkou");
        assert_eq!(kana_to_romaji(&table, "しんぶん"), "sinbunn");
        assert_eq!(kana_to_romaji(&table, "こんにゃく"), "konnnyaku");
        assert_eq!(kana_to_romaji(&table, "まっちゃ、abc"), "mattya,abc");
    }

    fn user(text: &str) -> (RomajiTable, usize) {
        RomajiTable::from_user_tsv(text).expect("a valid table")
    }

    fn problems(text: &str) -> Vec<String> {
        RomajiTable::from_user_tsv(text)
            .expect_err("an invalid table")
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_users_table_is_read_as_google_japanese_input_reads_it() {
        // A byte order mark, CRLF, an empty line, a line without a tab, a
        // fourth field, a rule with no input and one with nothing to type:
        // what Google Japanese Input's editor leaves out, or ignores.
        let text = "\u{feff}ka\tか\r\n\nnote without a tab\r\nkk\tっ\tk\textra\n\tな\nq\t\t\n#\t＃\nnn\tん";
        let (table, skipped) = user(text);
        assert_eq!(skipped, 3);
        assert_eq!(table.len(), 4);
        let mut c = Composer::with_table(Arc::new(table.clone()));
        c.push_str("kka#q");
        assert_eq!(c.kana(), "っか＃q");
        // `#` is a key like any other: no comments in this format.
        assert_eq!(table.to_user_tsv(), "ka\tか\nkk\tっ\tk\n#\t＃\nnn\tん\n");
        // What it writes, it reads back.
        let (again, skipped) = user(&table.to_user_tsv());
        assert_eq!((again.to_user_tsv(), skipped), (table.to_user_tsv(), 0));
    }

    #[test]
    fn the_built_in_table_survives_the_users_format() {
        let builtin = RomajiTable::default_table();
        let (table, skipped) = user(&builtin.to_user_tsv());
        assert_eq!((table.len(), skipped), (builtin.len(), 0));
        for keys in ["kyouhatenkidesune", "shinnbunn", "mattya", "z/z.-"] {
            let mut a = Composer::with_table(Arc::new(builtin.clone()));
            let mut b = Composer::with_table(Arc::new(table.clone()));
            a.push_str(keys);
            b.push_str(keys);
            assert_eq!(a.preedit(), b.preedit(), "{keys}");
        }
    }

    #[test]
    fn a_users_table_is_bounded() {
        assert_eq!(problems(""), ["romaji table: the table has no rules"]);
        assert_eq!(
            problems("\n\nno tab\n\tx\n"),
            ["romaji table: the table has no rules"]
        );
        let long_input = format!("{}\tx\n", "a".repeat(MAX_USER_INPUT_CHARS + 1));
        assert_eq!(
            problems(&format!("ka\tか\n{long_input}")),
            ["romaji table line 2: the input is longer than 16 characters"]
        );
        let long_output = format!("a\t{}\n", "あ".repeat(MAX_USER_OUTPUT_CHARS + 1));
        assert_eq!(
            problems(&long_output),
            ["romaji table line 1: the output is longer than 64 characters"]
        );
        // What a rule puts back must be shorter than what it takes, or a
        // key could go round for ever.
        assert_eq!(
            problems("ab\tx\tab\nka\tか\nc\t\tc"),
            [
                "romaji table line 1: pending `ab` must be shorter than input `ab`",
                "romaji table line 3: pending `c` must be shorter than input `c`",
            ]
        );
        let many: String = (0..=MAX_USER_RULES).map(|i| format!("{i}\tx\n")).collect();
        assert_eq!(
            problems(&many),
            ["romaji table line 10001: more than 10000 rules (Google Japanese Input's limit too)"]
        );
        let reported: String = (0..50).map(|_| "aa\tx\taa\n").collect();
        assert_eq!(problems(&reported).len(), MAX_REPORTED_PROBLEMS);
        // As long as an input may be: fine.
        let longest = format!("{}\tx\n", "a".repeat(MAX_USER_INPUT_CHARS));
        assert_eq!(user(&longest).0.len(), 1);
    }

    #[test]
    fn every_table_bounds_its_inputs() {
        let long = format!("{}\tx\n", "a".repeat(MAX_USER_INPUT_CHARS + 1));
        let error = RomajiTable::from_tsv(&long).unwrap_err();
        assert_eq!(error.line, 1);
        assert!(error.message.contains("longer than 16"));
        assert!(RomajiTable::new().insert(&"a".repeat(16), "x", "").is_ok());
    }

    #[test]
    fn keys_can_be_mapped() {
        let (table, _) = user("t'i\tてぃ\nn'\tん\ntch\tっ\tch\nch\tち\na\tあ\n");
        let wide = |c: char| if c == '\'' { '’' } else { c };
        let mapped = table.map_keys(wide);
        assert_eq!(
            mapped.to_user_tsv(),
            "t’i\tてぃ\nn’\tん\ntch\tっ\tch\nch\tち\na\tあ\n"
        );
        let mut c = Composer::with_table(Arc::new(mapped));
        c.push_str("t’in’tcha");
        assert_eq!(c.kana(), "てぃんっちあ");
    }

    #[test]
    fn random_tables_never_hang_or_grow_without_bound() {
        // A small alphabet, so that rules overlap, wait for each other and
        // put keys back; tabs and line ends among the characters, so that
        // lines and fields come out every way.
        const ALPHABET: &[char] = &['a', 'b', 'c', '\t', '\n', 'か', '゛', '\r'];
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let mut usable = 0;
        for _ in 0..3000 {
            let len = next(200);
            let text: String = (0..len).map(|_| ALPHABET[next(ALPHABET.len())]).collect();
            let Ok((table, _)) = RomajiTable::from_user_tsv(&text) else {
                continue;
            };
            usable += 1;
            let mut composer = Composer::with_table(Arc::new(table));
            for _ in 0..64 {
                composer.push(['a', 'b', 'c', 'か', '゛'][next(5)]);
                assert!(composer.pending().chars().count() < MAX_USER_INPUT_CHARS);
            }
        }
        assert!(usable > 100, "only {usable} usable tables");
    }
}
