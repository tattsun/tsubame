//! Suggestions while typing: what the user may be about to type, offered
//! before they ask for a conversion.
//!
//! Three sources, in this order, each only for what it adds:
//!
//! 1. **the input history** ([`crate::user::history`]): what this user
//!    committed before whose reading begins with what they have typed,
//!    heaviest (most used, most recently) first;
//! 2. **the user dictionary**: their own words that begin with it, among
//!    them the words marked to be suggested only (`サジェストのみ`);
//! 3. **the system dictionary** ([`crate::dict::predict`]): the best words
//!    whose reading begins with it and is longer.
//!
//! History first is what Mozc does, and what makes suggestions personal: a
//! phrase the user types every day comes before a word the dictionary
//! thinks likely. A text offered by two sources is offered once.
//!
//! Nothing comes from the history or the user's words in a private
//! session ([`Session::set_private`]) or with learning off; with
//! `private`, nothing comes at all (see [`Session::suggest`]).

use std::fmt;

use super::Session;

/// Where a suggestion comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionSource {
    /// What the user committed before.
    History,
    /// The user's own dictionary.
    UserDictionary,
    /// The system dictionary.
    Dictionary,
}

/// One suggestion.
#[derive(Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// The whole reading of what is suggested; it begins with what was
    /// typed.
    pub reading: String,
    /// The text to commit.
    pub text: String,
    /// Where it comes from.
    pub source: SuggestionSource,
}

/// What the user typed, or may: sizes only.
impl fmt::Debug for Suggestion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Suggestion")
            .field("reading_bytes", &self.reading.len())
            .field("text_bytes", &self.text.len())
            .field("source", &self.source)
            .finish()
    }
}

/// What to suggest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuggestOptions {
    /// At most this many.
    pub count: usize,
    /// Nothing until the typed reading has this many characters.
    pub min_chars: usize,
    /// Suggest from the input history and the user dictionary.
    pub history: bool,
    /// Suggest from the system dictionary.
    pub dictionary: bool,
    /// The system dictionary only from this many characters on (it guesses
    /// wildly from one).
    pub dictionary_min_chars: usize,
}

impl Default for SuggestOptions {
    /// Five, from the first character, from every source; the system
    /// dictionary from the second. (Microsoft IME shows five; Google
    /// Japanese Input three, with the system dictionary from the third.)
    fn default() -> Self {
        SuggestOptions {
            count: 5,
            min_chars: 1,
            history: true,
            dictionary: true,
            dictionary_min_chars: 2,
        }
    }
}

impl Session {
    /// Suggestions for `typed`: kana the user has typed since the
    /// composition began. `next`, if given, are the kana the keys still
    /// pending after them can become (the `k` of `か` to come); a
    /// suggestion must continue with one of them.
    ///
    /// Nothing in a private session: a password field or a private window
    /// shows no suggestions, so that nothing the user typed elsewhere
    /// appears there, and nothing there can be looked up. Without user
    /// data, or with learning off, only the system dictionary suggests.
    pub fn suggest(
        &mut self,
        typed: &str,
        next: Option<&[char]>,
        options: &SuggestOptions,
    ) -> Vec<Suggestion> {
        let chars = typed.chars().count();
        if self.private || options.count == 0 || typed.is_empty() || chars < options.min_chars {
            return Vec::new();
        }
        let mut out: Vec<Suggestion> = Vec::new();
        let offer = |out: &mut Vec<Suggestion>, reading: String, text: String, source| {
            if out.len() < options.count && !out.iter().any(|s| s.text == text) {
                out.push(Suggestion {
                    reading,
                    text,
                    source,
                });
            }
        };
        if options.history
            && let Some(user) = self.user.as_ref().filter(|user| user.learning_enabled())
        {
            for found in user.suggest_history(typed, next, options.count) {
                offer(
                    &mut out,
                    found.reading,
                    found.text,
                    SuggestionSource::History,
                );
            }
            if out.len() < options.count {
                for (reading, word, _) in user.suggest_entries(typed, next, options.count) {
                    offer(&mut out, reading, word, SuggestionSource::UserDictionary);
                }
            }
        }
        if options.dictionary && out.len() < options.count && chars >= options.dictionary_min_chars
        {
            // A few more than needed: some may repeat what is offered.
            let wanted = options.count - out.len() + 2;
            for found in self.dict.predict(typed, next, wanted) {
                let text = self.dict.surface(found.id).to_string();
                offer(&mut out, found.reading, text, SuggestionSource::Dictionary);
            }
        }
        out
    }
}
