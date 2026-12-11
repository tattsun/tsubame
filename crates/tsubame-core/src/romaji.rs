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
    /// output nor a next input, are left out; the number of lines left out
    /// is returned with the table.
    ///
    /// A user's table is untrusted input, so it is bounded where Google
    /// Japanese Input's is not: see [`MAX_USER_RULES`],
    /// [`MAX_USER_INPUT_CHARS`] and [`MAX_USER_OUTPUT_CHARS`]. The next
    /// input must be shorter than the input, as in every table here. A
    /// table with no rules is refused, as Google Japanese Input refuses it.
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
        }
    }

    /// Feeds one key.
    pub fn push(&mut self, key: char) {
        if is_sound_mark(key)
            && self.pending.is_empty()
            && let Some(last) = self.kana.chars().next_back()
            && let Some(joined) = with_sound_mark(last, key)
        {
            self.kana.pop();
            self.kana.push(joined);
            return;
        }
        self.pending.push(key);
        // Each pass either stops or strictly shortens `pending` (rules put
        // back less than they consume), so this terminates.
        while !self.pending.is_empty() {
            if self.table.prefixes.contains(&self.pending) {
                // A longer rule could still match; wait for the next key.
                return;
            }
            if let Some(rule) = self.table.rules.get(&self.pending) {
                self.kana.push_str(&rule.output);
                self.pending.clear();
                self.pending.push_str(&rule.pending);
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
    }

    /// Feeds several keys.
    pub fn push_str(&mut self, keys: &str) {
        for key in keys.chars() {
            self.push(key);
        }
    }

    /// Deletes the last pending key, or the last kana if nothing is pending.
    /// Returns false if there was nothing to delete.
    pub fn backspace(&mut self) -> bool {
        self.pending.pop().is_some() || self.kana.pop().is_some()
    }

    /// Clears all state.
    pub fn clear(&mut self) {
        self.kana.clear();
        self.pending.clear();
    }

    /// True if nothing has been typed (or everything was deleted).
    pub fn is_empty(&self) -> bool {
        self.kana.is_empty() && self.pending.is_empty()
    }

    /// Kana produced so far, without the pending keys.
    pub fn kana(&self) -> &str {
        &self.kana
    }

    /// Keys typed that do not form a kana yet.
    pub fn pending(&self) -> &str {
        &self.pending
    }

    /// What to display while typing: kana followed by the pending keys.
    pub fn preedit(&self) -> String {
        format!("{}{}", self.kana, self.pending)
    }

    /// The reading to convert: kana plus the pending keys resolved as far as
    /// they can be (a trailing `n` becomes `ん`). Pending keys that are not a
    /// complete rule are kept as typed.
    pub fn reading(&self) -> String {
        let mut reading = self.kana.clone();
        match self.table.rules.get(&self.pending) {
            Some(rule) if rule.pending.is_empty() => reading.push_str(&rule.output),
            _ => reading.push_str(&self.pending),
        }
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

    /// What `next_kana` was before it had an index: every rule looked at.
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
        assert_eq!(kana("kappppa"), "かっっっぱ");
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
