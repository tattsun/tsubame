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
use std::sync::Arc;

const DEFAULT_TABLE: &str = include_str!("romaji_default.tsv");

/// An error in a romaji table definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableError {
    /// 1-based line number.
    pub line: usize,
    /// What is wrong with the line.
    pub message: String,
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "romaji table line {}: {}", self.line, self.message)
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
    pub fn insert(&mut self, input: &str, output: &str, pending: &str) -> Result<(), String> {
        if input.is_empty() {
            return Err("rule input is empty".to_string());
        }
        if pending.chars().count() >= input.chars().count() {
            return Err(format!(
                "pending `{pending}` must be shorter than input `{input}`"
            ));
        }
        for (at, _) in input.char_indices().skip(1) {
            self.prefixes.insert(input[..at].to_string());
        }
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

    /// The kana that keys not yet a kana can still become: the first
    /// character of every rule that begins with `pending` (`k` → か, き, く,
    /// け, こ, っ, …), sorted. Empty if no rule does, as for a Latin letter
    /// that no rule starts with.
    pub fn next_kana(&self, pending: &str) -> Vec<char> {
        let mut next: Vec<char> = self
            .rules()
            .filter(|(input, _, _)| input.starts_with(pending))
            .filter_map(|(_, output, _)| output.chars().next())
            .collect();
        next.sort_unstable();
        next.dedup();
        next
    }
}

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
}
