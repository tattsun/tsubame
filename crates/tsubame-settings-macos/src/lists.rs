//! The windows the pages open: the dictionary tool of 辞書と学習, with the
//! form that adds or changes a word, and the lists of 覚えたこと. Each is
//! one JSON document, as the pages are ([`App::view`]), read from the host
//! when its window opens and again after every change. The models are the
//! Windows program's ([`DictionaryTool`], [`WordForm`], [`LearnedList`]).
//!
//! The dictionary tool's document:
//!
//! ```json
//! {"title": "辞書ツール", "search": "検索", "query": "",
//!  "columns": ["読み", "単語", "品詞", "コメント"],
//!  "rows": [{"reading": "つばめ", "word": "燕", "pos": "名詞", "comment": ""}],
//!  "count": "1 語", "empty": "", "message": null, "failed": false,
//!  "add": "追加…", "edit": "変更…", "delete": "削除",
//!  "importLabel": "取り込み…", "close": "閉じる",
//!  "cancel": "キャンセル", "form": {…}}
//! ```
//!
//! A list's is the same with `reading`, `text` and `mark` in each row and a
//! `note` about the list, and without `query` and what adds or changes a
//! word; `asks` says whether to ask before `delete` ([`question`]), which
//! is 「戻す」 on the list of what was taken off the suggestions. A row is named by its place in `rows` in the calls back: the core
//! keeps the rows it last gave, and the calls come one at a time, in order.
//! `message` is what the last change came to; `failed` says whether it
//! failed (the form then stays open).
//!
//! What a list holds is the user's typing. It is read only while its
//! window is open ([`App::close_learned`] forgets it), and nothing here
//! logs it.

use tsubame_settings::dictionary::{Column, DictionaryTool};
use tsubame_settings::learned::{Column as ListColumn, LearnedList, List};
use tsubame_settings::text::{self, T};
use tsubame_settings::word::{DEFAULT_POS, POS_CHOICES, RegisterError, Registered, WordForm};

use crate::app::{App, LANG, SYSTEM, connected};
use crate::json::Object;

/// What the last change in a window came to.
#[derive(Debug, Default)]
pub(crate) struct Said {
    text: Option<String>,
    failed: bool,
}

impl Said {
    fn done(text: impl Into<String>) -> Said {
        Said {
            text: Some(text.into()),
            failed: false,
        }
    }

    fn failed(text: impl Into<String>) -> Said {
        Said {
            text: Some(text.into()),
            failed: true,
        }
    }

    fn write(&self, json: &mut Object<'_>) {
        json.optional_string("message", self.text.as_deref())
            .bool("failed", self.failed);
    }
}

/// The lists, by their number in the calls (0 to 3).
pub fn list(number: u32) -> Option<List> {
    List::ALL.get(number as usize).copied()
}

/// A Windows window's title as a Mac window has it: without " - tsubame".
pub(crate) fn title(text: T) -> &'static str {
    let title = text.get(LANG);
    title.strip_suffix(" - tsubame").unwrap_or(title)
}

pub(crate) fn label(text: T) -> String {
    text::mac_label(text.get(LANG))
}

/// The dictionary tool's state, kept by [`App`].
#[derive(Debug)]
pub(crate) struct Dictionary {
    tool: DictionaryTool,
    said: Said,
}

impl Default for Dictionary {
    fn default() -> Self {
        Dictionary {
            tool: DictionaryTool::new(),
            said: Said::default(),
        }
    }
}

/// The list window's state, kept by [`App`] while the window is open.
#[derive(Debug)]
pub(crate) struct Learned {
    list: LearnedList,
    said: Said,
}

impl App {
    /// The dictionary tool, searched for `query` if one is given; read from
    /// the host first with `reload`.
    pub fn dictionary(&mut self, query: Option<&str>, reload: bool) -> String {
        if let Some(query) = query {
            self.dictionary.tool.set_query(query);
        }
        if reload {
            self.dictionary.said = Said::default();
            let result = match connected(&mut self.client, self.endpoint.as_ref()) {
                Ok(client) => self.dictionary.tool.load(client),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                self.dictionary.said = Said::failed(text::host_error_on(LANG, SYSTEM, error));
            }
            self.drop_broken(result.err());
        }
        self.dictionary_view()
    }

    /// Adds the word of `form`, then reads the dictionary and the pages'
    /// counts again. A form that is not filled in is refused before the
    /// host is asked.
    pub fn add_word(&mut self, form: &WordForm) -> String {
        if let Err(error) = form.entry() {
            self.dictionary.said = Said::failed(text::form_error(LANG, error));
            return self.dictionary_view();
        }
        let result = match connected(&mut self.client, self.endpoint.as_ref()) {
            Err(error) => Err(RegisterError::Host(error)),
            Ok(client) => {
                let result = form.register(client);
                if !matches!(result, Err(RegisterError::Form(_))) {
                    let _ = self.dictionary.tool.load(client);
                    self.settings.refresh(client);
                }
                result
            }
        };
        self.dictionary.said = match result {
            Ok(Registered::Added) => Said::done(T::Registered.get(LANG)),
            Ok(Registered::AlreadyThere) => Said::done(T::AlreadyRegistered.get(LANG)),
            Err(RegisterError::Form(error)) => Said::failed(text::form_error(LANG, error)),
            Err(RegisterError::Host(error)) => {
                self.drop_broken(Some(error));
                Said::failed(text::host_error_on(LANG, SYSTEM, error))
            }
        };
        self.dictionary_view()
    }

    /// Changes the word in row `row` to the one of `form`.
    pub fn edit_word(&mut self, row: usize, form: &WordForm) -> String {
        let Some(old) = self.dictionary.tool.row(row).cloned() else {
            self.dictionary.said = Said::failed(text::edit_error_on(
                LANG,
                SYSTEM,
                tsubame_settings::dictionary::EditError::Gone,
            ));
            return self.dictionary_view();
        };
        let new = match form.entry() {
            Ok(entry) => entry,
            Err(error) => {
                self.dictionary.said = Said::failed(text::form_error(LANG, error));
                return self.dictionary_view();
            }
        };
        let result = match connected(&mut self.client, self.endpoint.as_ref()) {
            Err(error) => Err(tsubame_settings::dictionary::EditError::Host(error)),
            Ok(client) => {
                let result = self.dictionary.tool.edit(client, &old, &new);
                self.settings.refresh(client);
                result
            }
        };
        self.dictionary.said = match result {
            Ok(()) => Said::done(T::Changed.get(LANG)),
            Err(error) => {
                use tsubame_settings::dictionary::EditError;
                if let EditError::Host(host) | EditError::Lost(host) = error {
                    self.drop_broken(Some(host));
                }
                Said::failed(text::edit_error_on(LANG, SYSTEM, error))
            }
        };
        self.dictionary_view()
    }

    /// Deletes the words in `rows`.
    pub fn delete_words(&mut self, rows: &[usize]) -> String {
        let doomed: Vec<_> = rows
            .iter()
            .filter_map(|&row| self.dictionary.tool.row(row).cloned())
            .collect();
        if doomed.is_empty() {
            return self.dictionary_view();
        }
        let result = match connected(&mut self.client, self.endpoint.as_ref()) {
            Err(error) => Err(error),
            Ok(client) => {
                let result = self.dictionary.tool.delete(client, &doomed);
                self.settings.refresh(client);
                result
            }
        };
        self.dictionary.said = match result {
            Ok(n) => Said::done(text::deleted(LANG, n)),
            Err(error) => {
                self.drop_broken(Some(error));
                Said::failed(text::host_error_on(LANG, SYSTEM, error))
            }
        };
        self.dictionary_view()
    }

    fn dictionary_view(&self) -> String {
        let tool = &self.dictionary.tool;
        let mut out = String::new();
        let mut root = Object::new(&mut out);
        root.string("title", title(T::DictionaryTitle))
            .string("search", &label(T::SearchLabel))
            .string("query", tool.query())
            .strings(
                "columns",
                &Column::ALL.map(|column| text::column(LANG, column)),
            )
            .objects(
                "rows",
                (0..tool.len()).filter_map(|i| tool.row(i)),
                |row, entry| {
                    row.string("reading", &entry.reading)
                        .string("word", &entry.word)
                        .string("pos", &entry.pos)
                        .string("comment", &entry.comment);
                },
            )
            .string("count", &text::rows_shown(LANG, tool.len(), tool.total()))
            .string(
                "empty",
                if tool.total() == 0 {
                    T::DictionaryEmptyMac.get(LANG)
                } else {
                    ""
                },
            );
        self.dictionary.said.write(&mut root);
        root.string("add", &label(T::Add))
            .string("edit", &label(T::Edit))
            .string("delete", &label(T::Delete))
            .string("importLabel", &label(T::Import))
            .string("close", T::Close.get(LANG))
            .string("cancel", T::Cancel.get(LANG))
            .object("form", |form| {
                form.string("addTitle", title(T::WordTitle))
                    .string("editTitle", title(T::EditTitle))
                    .string("word", &label(T::WordLabel))
                    .string("reading", &label(T::ReadingLabel))
                    .string("pos", &label(T::PosLabel))
                    .string("comment", &label(T::CommentLabel))
                    .string("readingHint", T::ReadingHint.get(LANG))
                    .string("register", &label(T::Register))
                    .string("change", &label(T::ChangeButton))
                    .strings("posChoices", POS_CHOICES)
                    .string("defaultPos", DEFAULT_POS);
            });
        root.end();
        out
    }

    /// The list `list`, searched for `search` if one is given; read from
    /// the host first with `reload`, or when another list was open.
    pub fn learned(&mut self, list: List, search: Option<&str>, reload: bool) -> String {
        let open = self.learned.as_ref().map(|learned| learned.list.list());
        let reload = reload || open != Some(list);
        if open != Some(list) {
            self.learned = Some(Learned {
                list: LearnedList::new(list),
                said: Said::default(),
            });
        }
        let Some(learned) = self.learned.as_mut() else {
            return String::new();
        };
        if reload || search.is_some() {
            learned.said = Said::default();
            let result = match connected(&mut self.client, self.endpoint.as_ref()) {
                Err(error) => Err(error),
                Ok(client) => match search {
                    Some(search) => learned.list.set_search(client, search),
                    None => learned.list.load(client),
                },
            };
            if let Err(error) = result {
                learned.said = Said::failed(text::host_error_on(LANG, SYSTEM, error));
            }
            self.drop_broken(result.err());
        }
        self.learned_view()
    }

    /// Takes the rows `rows` off the list `list` (the one open): forgets
    /// them, or puts them back among the suggestions. Then reads it and the
    /// pages' counts again.
    pub fn forget(&mut self, list: List, rows: &[usize]) -> String {
        let Some(learned) = self.learned.as_mut().filter(|l| l.list.list() == list) else {
            return self.learned(list, None, true);
        };
        let result = match connected(&mut self.client, self.endpoint.as_ref()) {
            Err(error) => Err(error),
            Ok(client) => {
                let result = learned.list.forget(client, rows);
                self.settings.refresh(client);
                result
            }
        };
        learned.said = match result {
            Ok(n) => Said::done(text::forgotten(LANG, list, n)),
            Err(error) => Said::failed(text::host_error_on(LANG, SYSTEM, error)),
        };
        self.drop_broken(result.err());
        self.learned_view()
    }

    /// The list's window closed: what it held is not kept.
    pub fn close_learned(&mut self) {
        self.learned = None;
    }

    fn learned_view(&self) -> String {
        let Some(learned) = self.learned.as_ref() else {
            return String::new();
        };
        let list = &learned.list;
        let kind = list.list();
        let mut out = String::new();
        let mut root = Object::new(&mut out);
        root.string("title", title(list_title(kind)))
            .string("note", text::list_note(LANG, kind))
            .string("search", &label(T::SearchLabel))
            .strings(
                "columns",
                &ListColumn::of(kind)
                    .iter()
                    .map(|&column| text::list_column(LANG, kind, column))
                    .collect::<Vec<_>>(),
            )
            .objects(
                "rows",
                (0..list.len()).filter_map(|i| list.row(i)),
                |json, row| {
                    json.string("reading", &row.reading)
                        .string("text", &row.text)
                        .string(
                            "mark",
                            row.mark.map(|mark| text::mark(LANG, mark)).unwrap_or(""),
                        );
                },
            )
            .string("count", &text::list_rows(LANG, list.len(), list.total()))
            .string(
                "empty",
                if list.total() == 0 {
                    text::list_empty(LANG, kind)
                } else {
                    ""
                },
            );
        learned.said.write(&mut root);
        root.string("delete", &label(text::list_button(kind)))
            .bool("asks", kind.is_final())
            .string("close", T::Close.get(LANG))
            .string("cancel", T::Cancel.get(LANG));
        root.end();
        out
    }
}

/// The title of a list's window, as a `T`.
fn list_title(list: List) -> T {
    match list {
        List::Spellings => T::SpellingsTitle,
        List::Words => T::WordsTitle,
        List::History => T::HistoryTitle,
        List::Hidden => T::HiddenTitle,
    }
}

/// The question before deleting `n` words (`what` 0) or forgetting `n`
/// pairs of a list (`what` 1).
pub fn question(what: u32, n: usize) -> Option<String> {
    match what {
        0 => Some(text::delete_confirm(LANG, n)),
        1 => Some(text::forget_confirm(LANG, n)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_say_nothing_of_windows() {
        let mut app = App::new(None, None);
        let dictionary = app.dictionary(None, false);
        let spellings = app.learned(List::Spellings, None, false);
        for view in [&dictionary, &spellings] {
            for banned in [
                "&",
                "...",
                "：",
                " - tsubame",
                "*.txt",
                "Windows",
                "エクスプローラー",
            ] {
                assert!(!view.contains(banned), "{banned} in {view}");
            }
            // No label ends with a colon: the only `:"` are the JSON's own.
            assert!(!view.replace("\":\"", "").contains(":\""), "{view}");
        }
        assert!(
            dictionary.starts_with("{\"title\":\"辞書ツール\""),
            "{dictionary}"
        );
        assert!(dictionary.contains("\"add\":\"追加…\""), "{dictionary}");
        assert!(dictionary.contains("\"word\":\"単語\""), "{dictionary}");
        assert!(
            spellings.contains("\"title\":\"変換で覚えたこと\""),
            "{spellings}"
        );
        assert_eq!(
            question(0, 2).as_deref(),
            Some("選んだ 2 語を削除します。よろしいですか?")
        );
        assert_eq!(question(9, 2), None);
        assert_eq!(list(2), Some(List::History));
        assert_eq!(list(3), Some(List::Hidden));
        assert_eq!(list(4), None);
    }

    #[test]
    fn without_a_host_the_windows_say_so_and_change_nothing() {
        let mut app = App::new(None, None);
        let view = app.dictionary(None, true);
        assert!(view.contains("に接続できません"), "{view}");
        assert!(view.contains("\"failed\":true"), "{view}");
        let form = WordForm {
            word: "燕".into(),
            reading: "つばめ".into(),
            ..WordForm::default()
        };
        assert!(app.add_word(&form).contains("\"failed\":true"));
        // A form that is not filled in is refused before the host is asked.
        let view = app.add_word(&WordForm::default());
        assert!(view.contains("単語を入力してください。"), "{view}");
        let view = app.edit_word(0, &form);
        assert!(view.contains("もう辞書にありません"), "{view}");
        let view = app.learned(List::Words, None, true);
        assert!(view.contains("\"failed\":true"), "{view}");
        app.close_learned();
        assert_eq!(app.learned_view(), "");
    }
}
