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
//!    whose reading begins with it and is longer, but for those the user
//!    took away (`抑制単語`).
//!
//! History first is what makes suggestions personal: a phrase the user types
//! every day comes before a word the dictionary thinks likely. A text
//! offered by two sources is offered once, and one the user took off the
//! list ([`crate::user::hidden`]) by none.
//!
//! Nothing comes from the history or the user's words in a private
//! session ([`Session::set_private`]) or with learning off; with
//! `private`, nothing comes at all (see [`Session::suggest`]).

use std::fmt;

use super::Session;

/// Kana typed before the system dictionary suggests: it guesses wildly from
/// one.
pub(crate) const DICTIONARY_MIN_CHARS: usize = 2;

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
    /// The system dictionary only from this many characters on.
    pub dictionary_min_chars: usize,
}

impl Default for SuggestOptions {
    /// Five, from the first character, from every source; the system
    /// dictionary from the second.
    fn default() -> Self {
        SuggestOptions {
            count: 5,
            min_chars: 1,
            history: true,
            dictionary: true,
            dictionary_min_chars: DICTIONARY_MIN_CHARS,
        }
    }
}

impl Session {
    /// Suggestions for `typed`: kana the user has typed since the
    /// composition began. `next`, if given, are the kana the keys still
    /// pending after them can become (the `k` of `か` to come); a
    /// suggestion must continue with one of them.
    ///
    /// Nothing in a session the caller has marked as private (password
    /// fields and, on Windows, private windows), so that nothing the user
    /// typed elsewhere appears there, and nothing there can be looked up.
    /// Without user data, or with learning off, only the system dictionary
    /// suggests.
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
        // What the user took off the list stays off, whatever else of the user
        // data is in use.
        let hidden = self.user.as_ref().map(|user| user.hidden());
        let hidden = hidden.as_deref().filter(|hidden| !hidden.is_empty());
        let shown = |text: &str| hidden.is_none_or(|hidden| !hidden.hides(typed, text));
        if options.history
            && let Some(user) = self.user.as_ref().filter(|user| user.learning_enabled())
        {
            for found in user.suggest_history(typed, next, options.count, shown) {
                offer(
                    &mut out,
                    found.reading,
                    found.text,
                    SuggestionSource::History,
                );
            }
            if out.len() < options.count {
                for (reading, word, _) in user.suggest_entries(typed, next, options.count, shown) {
                    offer(&mut out, reading, word, SuggestionSource::UserDictionary);
                }
            }
        }
        if options.dictionary && out.len() < options.count && chars >= options.dictionary_min_chars
        {
            // A few more than needed: some may repeat what is offered.
            let wanted = options.count - out.len() + 2;
            // What the user took away (`抑制単語`) is not suggested either,
            // whatever else of the user data is in use.
            let user = self.user.as_deref();
            let allowed = |reading: &str, surface: &str| {
                shown(surface) && user.is_none_or(|user| !user.suppresses(reading, surface))
            };
            for found in self.dict.predict_if(typed, next, wanted, allowed) {
                let text = self.dict.surface(found.id).to_string();
                offer(&mut out, found.reading, text, SuggestionSource::Dictionary);
            }
        }
        out
    }

    /// What a commit of `text` for the reading set now would put into the
    /// input history: (reading, text) pairs, the whole commit first and
    /// then its phrases, as a commit records them. Nothing is
    /// committed, learned or recorded; this is for measuring how often
    /// suggestions offer what a user goes on to type. Empty if the
    /// dictionaries cannot spell `text` for the reading.
    pub fn history_pairs_of(&mut self, text: &str) -> Vec<(String, String)> {
        self.refresh();
        match self.path_of(text) {
            Some((_, words)) => self.history_pairs(text, &words),
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::testutil::mini_dict;
    use crate::user::UserData;
    use crate::user::dictionary::UserEntry;

    fn texts(suggestions: &[Suggestion]) -> Vec<(&str, SuggestionSource)> {
        suggestions
            .iter()
            .map(|s| (s.text.as_str(), s.source))
            .collect()
    }

    fn commit(session: &mut Session, reading: &str, text: &str) {
        session.set_reading(reading);
        assert!(session.commit(text).recognized, "{text} spells {reading}");
    }

    /// The (reading, text) pairs the input history holds.
    fn history(user: &UserData) -> Vec<(String, String)> {
        user.history_file()
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| {
                let mut fields = line.split('\t');
                let reading = fields.next().unwrap().to_string();
                (reading, fields.next().unwrap().to_string())
            })
            .collect()
    }

    #[test]
    fn a_reconversion_records_only_what_the_user_changed() {
        let dict = mini_dict();
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        let options = SuggestOptions::default();

        // Text taken back from the document and committed as it was: it is
        // not the user's typing, and nothing is recorded.
        session.reconvert("京は良い天気です").unwrap();
        let report = session.commit_reconversion("京は良い天気です", "京は良い天気です");
        assert!(report.recognized);
        assert!(history(&user).is_empty());
        assert!(
            session
                .suggest("きょ", None, &options)
                .iter()
                .all(|s| s.source != SuggestionSource::History)
        );

        // Changed: the phrase the user changed is recorded, and neither the
        // whole text nor the phrases they left alone.
        session.reconvert("京は良い天気です").unwrap();
        session.commit_reconversion("京は良い転機です", "京は良い天気です");
        let recorded = history(&user);
        assert_eq!(
            recorded,
            [("てんきです".to_string(), "転機です".to_string())]
        );
        let found = session.suggest("てん", None, &options);
        assert_eq!(
            texts(&found[..1]),
            [("転機です", SuggestionSource::History)]
        );

        // Taking the commit back takes the recording back.
        assert!(session.undo_commit());
        assert!(history(&user).is_empty());

        // With learning off, or in secure input, nothing even when changed.
        user.set_learning(false);
        session.reconvert("京は良い天気です").unwrap();
        session.commit_reconversion("京は良い転機です", "京は良い天気です");
        assert!(history(&user).is_empty());
        user.set_learning(true);
        session.set_private(true);
        session.reconvert("京は良い天気です").unwrap();
        session.commit_reconversion("京は良い転機です", "京は良い天気です");
        assert!(history(&user).is_empty());
    }

    #[test]
    fn sources_come_in_order_and_each_text_once() {
        let dict = mini_dict();
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        let options = SuggestOptions::default();

        // Nothing typed, or one kana and nothing committed: nothing.
        assert!(session.suggest("", None, &options).is_empty());
        assert!(session.suggest("き", None, &options).is_empty());
        // From two kana, the system dictionary: longer readings only.
        let found = session.suggest("きょ", None, &options);
        assert!(!found.is_empty() && found.len() <= options.count);
        for suggestion in &found {
            assert_eq!(suggestion.source, SuggestionSource::Dictionary);
            assert!(suggestion.reading.starts_with("きょ") && suggestion.reading != "きょ");
        }
        assert!(texts(&found).contains(&("京都", SuggestionSource::Dictionary)));

        // What was committed comes first, from the first kana, and is not
        // offered again by the dictionary.
        commit(&mut session, "きょうと", "京都");
        let found = session.suggest("き", None, &options);
        assert_eq!(texts(&found), [("京都", SuggestionSource::History)]);
        let found = session.suggest("きょ", None, &options);
        assert_eq!(found[0].text, "京都");
        assert_eq!(found[0].source, SuggestionSource::History);
        assert_eq!(found.iter().filter(|s| s.text == "京都").count(), 1);

        // The user's own words come after the history.
        let entry = UserEntry::new("きょうかしょ", "教科書", "名詞").unwrap();
        assert_eq!(user.add_entry(entry), Ok(true));
        let found = session.suggest("きょう", None, &options);
        assert_eq!(
            texts(&found[..2]),
            [
                ("京都", SuggestionSource::History),
                ("教科書", SuggestionSource::UserDictionary)
            ]
        );

        // At most `count`; none at all below `min_chars`.
        let one = SuggestOptions {
            count: 1,
            ..options
        };
        assert_eq!(session.suggest("きょう", None, &one).len(), 1);
        let late = SuggestOptions {
            min_chars: 3,
            ..options
        };
        assert!(session.suggest("きょ", None, &late).is_empty());
        let none = SuggestOptions {
            history: false,
            dictionary: false,
            ..options
        };
        assert!(session.suggest("きょう", None, &none).is_empty());
    }

    #[test]
    fn a_suppressed_word_is_not_suggested_from_the_dictionary() {
        let dict = mini_dict();
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        let options = SuggestOptions {
            count: 2,
            ..SuggestOptions::default()
        };
        let before = session.suggest("とう", None, &options);
        assert_eq!(
            texts(&before),
            [
                ("東京", SuggestionSource::Dictionary),
                ("東京都", SuggestionSource::Dictionary)
            ]
        );
        let suppress = |reading: &str, word: &str| {
            let entry = UserEntry::new(reading, word, "抑制単語").unwrap();
            assert_eq!(user.add_entry(entry), Ok(true));
        };

        // The word goes, and the ones after it move up. A longer word that
        // begins with it, and the same spelling for another reading, are
        // other words.
        suppress("とうきょう", "東京");
        suppress("とうきょうと", "東京と");
        suppress("ひがしきょうと", "東京都");
        for learning in [true, false] {
            user.set_learning(learning);
            for history in [true, false] {
                let options = SuggestOptions { history, ..options };
                assert_eq!(
                    texts(&session.suggest("とうき", None, &options)),
                    [("東京都", SuggestionSource::Dictionary)],
                    "learning {learning}, history {history}"
                );
            }
        }
        user.set_learning(true);
        assert_eq!(session.suggest("きょ", None, &options).len(), 2);

        // However many go, what is left fills the list.
        for (reading, word) in [("とうきょうと", "東京都"), ("とり", "鳥"), ("とう", "十")]
        {
            suppress(reading, word);
        }
        let one = SuggestOptions {
            dictionary_min_chars: 1,
            ..options
        };
        assert_eq!(
            texts(&session.suggest("と", None, &one)),
            [
                ("塔", SuggestionSource::Dictionary),
                ("取り", SuggestionSource::Dictionary)
            ]
        );

        // What the user committed themselves is theirs, like a word of
        // theirs with the same reading and spelling.
        user.record_history(&[("とうきょう".to_string(), "東京".to_string())]);
        assert_eq!(
            texts(&session.suggest("とうき", None, &options)),
            [("東京", SuggestionSource::History)]
        );
        // Taken off the list of suppressed words, it is back.
        user.clear_history();
        assert!(user.remove_entry("とうきょう", "東京") > 0);
        assert_eq!(
            texts(&session.suggest("とうき", None, &options)),
            [("東京", SuggestionSource::Dictionary)]
        );
    }

    /// What is taken off the suggestions stays off, whichever source had it
    /// or has it next, until the user commits it again. Conversions do not
    /// change.
    #[test]
    fn a_word_taken_off_the_list_stays_off_until_it_is_committed_again() {
        let dict = mini_dict();
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        let options = SuggestOptions {
            count: 2,
            ..SuggestOptions::default()
        };
        use SuggestionSource::{Dictionary, History, UserDictionary};
        let capital = [("東京", Dictionary), ("東京都", Dictionary)];
        assert_eq!(texts(&session.suggest("とうき", None, &options)), capital);

        // A word of the system dictionary. The ones after it move up.
        assert!(user.forget_suggestion("とうきょう", "東京"));
        for learning in [true, false] {
            user.set_learning(learning);
            assert_eq!(
                texts(&session.suggest("とうき", None, &options)),
                [("東京都", Dictionary)],
                "learning {learning}"
            );
        }
        user.set_learning(true);
        // Again: it is off already.
        assert!(user.forget_suggestion("とうきょう", "東京"));
        assert_eq!(user.hidden().list(), "とうきょう\t東京\n");
        // Space converts to it as before.
        session.set_reading("とうきょう");
        assert_eq!(session.best().unwrap().text, "東京");

        // Committed by the user themselves: offered again, from the history
        // now, and from the dictionary if the history goes.
        commit(&mut session, "とうきょう", "東京");
        assert!(user.hidden().is_empty());
        assert_eq!(
            texts(&session.suggest("とうき", None, &options)),
            [("東京", History), ("東京都", Dictionary)]
        );
        // That commit taken back: off again, as it was.
        assert!(session.undo_commit());
        assert_eq!(user.hidden().list(), "とうきょう\t東京\n");
        assert_eq!(
            texts(&session.suggest("とうき", None, &options)),
            [("東京都", Dictionary)]
        );

        // A word that the history and the dictionary both have goes from
        // both at once.
        commit(&mut session, "とうきょう", "東京");
        assert!(user.forget_suggestion("とうきょう", "東京"));
        assert_eq!(user.history_count(), 0);
        assert_eq!(
            texts(&session.suggest("とうき", None, &options)),
            [("東京都", Dictionary)]
        );

        // A word the user registered: not offered, and still theirs.
        let entry = UserEntry::new("とうきょうえき", "東京駅", "名詞").unwrap();
        assert_eq!(user.add_entry(entry), Ok(true));
        assert_eq!(
            texts(&session.suggest("とうき", None, &options)),
            [("東京駅", UserDictionary), ("東京都", Dictionary)]
        );
        assert!(user.forget_suggestion("とうきょうえき", "東京駅"));
        assert_eq!(
            texts(&session.suggest("とうき", None, &options)),
            [("東京都", Dictionary)]
        );
        assert_eq!(user.entry_count(), 1);
        session.set_reading("とうきょうえき");
        assert_eq!(session.best().unwrap().text, "東京駅");
        // Unregistered, it is on no list any more: nothing would offer it.
        assert_eq!(user.remove_entry("とうきょうえき", "東京駅"), 1);
        assert_eq!(user.hidden().list(), "とうきょう\t東京\n");

        // Clearing the history, or what was learned, clears the list too.
        user.clear_history();
        assert_eq!(texts(&session.suggest("とうき", None, &options)), capital);
        assert!(user.forget_suggestion("とうきょう", "東京"));
        user.clear_learning();
        assert_eq!(texts(&session.suggest("とうき", None, &options)), capital);
    }

    /// The list holds what a dictionary would go on offering, and nothing of
    /// what only the history had: that is gone.
    #[test]
    fn only_what_a_dictionary_offers_is_put_on_the_list() {
        let dict = mini_dict();
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        commit(&mut session, "きょうはいいてんきです", "今日はいい天気です");
        for (reading, text) in history(&user) {
            assert!(user.forget_suggestion(&reading, &text), "{text}");
        }
        assert_eq!(user.history_count(), 0);
        assert!(user.hidden().is_empty(), "{:?}", user.hidden().list());

        for (reading, text) in [
            // Nothing offers these: made up, another reading's, too short a
            // reading for the dictionary (`にわ`), and a particle.
            ("ひみつ", "秘密"),
            ("きょう", "東京"),
            ("にわ", "庭"),
            ("は", "は"),
            ("", ""),
        ] {
            assert!(!user.forget_suggestion(reading, text), "{text}");
        }
        // Taken away from everywhere already.
        let suppress = UserEntry::new("とうきょう", "東京", "抑制単語").unwrap();
        assert_eq!(user.add_entry(suppress), Ok(true));
        assert!(!user.forget_suggestion("とうきょう", "東京"));
        assert!(user.hidden().is_empty());
        // Of a user's words, those suggested: on the way to the reading, or
        // on it for one marked so.
        let add = |reading: &str, word: &str, pos: &str| {
            let entry = UserEntry::new(reading, word, pos).unwrap();
            assert_eq!(user.add_entry(entry), Ok(true));
        };
        add("め", "メール", "名詞");
        add("じ", "自宅の住所", "サジェストのみ");
        assert!(!user.forget_suggestion("め", "メール"));
        assert!(user.forget_suggestion("じ", "自宅の住所"));
        let options = SuggestOptions::default();
        assert!(session.suggest("じ", None, &options).is_empty());
        assert_eq!(user.hidden().list(), "じ\t自宅の住所\n");
    }

    #[test]
    fn what_was_taken_off_is_put_back_by_a_shorter_list() {
        let user = UserData::new(mini_dict());
        for (reading, text) in [
            ("とうきょう", "東京"),
            ("きょうと", "京都"),
            ("にわとり", "鶏"),
        ] {
            assert!(user.forget_suggestion(reading, text), "{text}");
        }
        let list = user.hidden().list();
        assert_eq!(list, "にわとり\t鶏\nきょうと\t京都\nとうきょう\t東京\n");
        assert!(user.keep_hidden(&list));
        assert_eq!(user.hidden().list(), list);
        // Without `京都`, and with a word that nobody took off.
        assert!(user.keep_hidden("とうきょう\t東京\nにわとり\t鶏\nなまえ\t名前\n"));
        assert_eq!(user.hidden().list(), "にわとり\t鶏\nとうきょう\t東京\n");
        // Not a list: nothing changes.
        assert!(!user.keep_hidden("とうきょう\t東京\nにわとり\n"));
        assert_eq!(user.hidden().len(), 2);
        assert!(user.keep_hidden(""));
        assert!(user.hidden().is_empty());
        // Its file, and another user's data made from it.
        assert!(user.forget_suggestion("きょうと", "京都"));
        let revision = user.hidden_revision();
        let other = UserData::new(mini_dict());
        other.load_hidden(&user.hidden().file()).unwrap();
        assert_eq!(other.hidden().list(), "きょうと\t京都\n");
        assert!(other.load_hidden("きょうと\t京都\n").is_err());
        assert_eq!(other.hidden().len(), 1);
        assert_eq!(user.hidden_revision(), revision);
    }

    #[test]
    fn pending_keys_narrow_what_comes_next() {
        let dict = mini_dict();
        let mut session = Session::new(dict);
        let options = SuggestOptions::default();
        // `きょう` and a `t` still pending: only what goes on with た..と.
        let next = ['た', 'ち', 'つ', 'て', 'と', 'っ'];
        let found = session.suggest("きょう", Some(&next), &options);
        assert_eq!(texts(&found), [("京都", SuggestionSource::Dictionary)]);
        // Keys that no kana begins with leave nothing.
        assert!(session.suggest("きょう", Some(&[]), &options).is_empty());
    }

    #[test]
    fn nothing_personal_in_private_or_with_learning_off() {
        let dict = mini_dict();
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        let options = SuggestOptions::default();
        commit(&mut session, "きょうと", "京都");
        assert_eq!(user.history_count(), 1);

        // Private: nothing, not even the system dictionary's.
        session.set_private(true);
        assert!(session.suggest("きょ", None, &options).is_empty());
        // And nothing committed there is recorded.
        commit(&mut session, "なまえ", "名前");
        session.set_private(false);
        assert_eq!(user.history_count(), 1);
        assert!(session.suggest("な", None, &options).is_empty());

        // Learning off: the system dictionary only, and nothing recorded.
        user.set_learning(false);
        let found = session.suggest("きょ", None, &options);
        assert!(!found.is_empty());
        assert!(
            found
                .iter()
                .all(|s| s.source == SuggestionSource::Dictionary)
        );
        commit(&mut session, "なまえ", "名前");
        user.set_learning(true);
        assert_eq!(user.history_count(), 1);

        // Clearing what was learned clears the history.
        user.clear_learning();
        assert_eq!(user.history_count(), 0);
        assert!(session.suggest("き", None, &options).is_empty());
    }

    #[test]
    fn history_pairs_of_is_what_a_commit_records() {
        let dict = mini_dict();
        let user = UserData::new(Arc::clone(&dict));
        let mut session = Session::with_user_data(Arc::clone(&user));
        session.set_reading("きょうはいいてんきです");
        let pairs = session.history_pairs_of("今日はいい天気です");
        assert_eq!(user.history_count(), 0, "a dry run records nothing");
        assert_eq!(
            pairs[0],
            (
                "きょうはいいてんきです".to_string(),
                "今日はいい天気です".to_string()
            )
        );
        assert!(pairs.len() > 1, "and its phrases: {pairs:?}");
        assert!(session.history_pairs_of("ない言葉").is_empty());

        assert!(session.commit("今日はいい天気です").recognized);
        assert_eq!(user.history_count(), pairs.len());
        let options = SuggestOptions {
            count: 9,
            ..SuggestOptions::default()
        };
        for (reading, text) in &pairs {
            let first: String = reading.chars().take(1).collect();
            let found = session.suggest(&first, None, &options);
            assert!(
                found
                    .iter()
                    .any(|s| s.text == *text && s.reading == *reading),
                "{text} from {first}"
            );
        }
    }
}
