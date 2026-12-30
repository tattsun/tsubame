//! What a frontend shows: the composition text with its styling, the
//! candidate window, and the list of suggestions while typing.
//!
//! These are plain descriptions. Drawing them, and putting the text into the
//! application's document, is the platform layer's job.
//!
//! Like the protocol types, these print the size of their text under
//! `Debug`, never the text: what they hold is what the user is typing.

use std::fmt;
use std::sync::Arc;

use crate::hints::Hints;

/// How a stretch of the composition is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanStyle {
    /// Typed, not converted yet.
    Input,
    /// Converted, not the segment being worked on.
    Converted,
    /// Converted, and the segment whose candidates are being chosen.
    Focused,
    /// Converted, and the language model was unsure of it: drawn with a
    /// faint mark of its own, unlike both the typed and the converted text.
    Unsure,
}

/// A stretch of the composition with one style.
#[derive(Clone, PartialEq, Eq)]
pub struct Span {
    /// The text.
    pub text: String,
    /// How to display it.
    pub style: SpanStyle,
}

impl fmt::Debug for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Span")
            .field("text", &Size(&self.text))
            .field("style", &self.style)
            .finish()
    }
}

/// The text of a composition in progress.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preedit {
    /// The text, in order. Never empty, and no span is empty.
    pub spans: Vec<Span>,
    /// Where the cursor is, in characters from the start of the
    /// composition; `None`: at the end.
    pub caret: Option<usize>,
}

impl Preedit {
    /// The whole text.
    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }

    /// Where the cursor is, in UTF-16 code units from the start of the
    /// composition.
    pub fn caret_utf16(&self) -> usize {
        let text = self.text();
        match self.caret {
            Some(caret) => text.chars().take(caret).map(char::len_utf16).sum(),
            None => text.encode_utf16().count(),
        }
    }

    /// Where the focused span starts and ends, in UTF-16 code units from
    /// the start of the composition; the whole composition if no span is
    /// focused. This is where a candidate window belongs.
    pub fn focus_utf16(&self) -> (usize, usize) {
        let mut at = 0;
        for span in &self.spans {
            let len = span.text.encode_utf16().count();
            if span.style == SpanStyle::Focused {
                return (at, at + len);
            }
            at += len;
        }
        (0, at)
    }
}

/// The whole list of candidates of the focused segment, for an
/// application that draws the list itself (Windows' UI-less mode).
#[derive(Clone, PartialEq, Eq)]
pub struct WholeList {
    /// Every candidate the machine has, in order.
    pub items: Vec<String>,
    /// Which of `items` is selected.
    pub selected: usize,
    /// The list goes on after those (protocol 8): turning the last page
    /// asks the engine for more.
    pub more: bool,
}

impl fmt::Debug for WholeList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WholeList")
            .field("items", &self.items.len())
            .field("selected", &self.selected)
            .field("more", &self.more)
            .finish()
    }
}

/// One page of candidates for the focused segment.
#[derive(Clone, PartialEq, Eq)]
pub struct CandidatePage {
    /// The candidates on this page, in order.
    pub items: Vec<String>,
    /// Which of `items` is selected.
    pub selected: usize,
    /// Position of the selected candidate among all of them, from 1.
    pub position: usize,
    /// Number of candidates on all pages the machine has.
    pub total: usize,
    /// The list goes on after those: moving past the last asks the engine
    /// for more (protocol 8).
    pub more: bool,
    /// What is shown beside each item, in the same order: the name of its
    /// form for an entry of the block at the bottom of the list
    /// ([`crate::kana::Form::label`]), `None` for every other candidate.
    pub labels: Vec<Option<&'static str>>,
}

impl CandidatePage {
    /// The label beside item `index`, if it has one.
    pub fn label(&self, index: usize) -> Option<&'static str> {
        self.labels.get(index).copied().flatten()
    }
}

impl fmt::Debug for CandidatePage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CandidatePage")
            .field("items", &self.items.len())
            .field("selected", &self.selected)
            .field("position", &self.position)
            .field("total", &self.total)
            .field("more", &self.more)
            .field("labels", &self.labels.iter().flatten().count())
            .finish()
    }
}

/// What the user may be about to type, offered under the composition while
/// they type it: a list of its own, apart from the candidate window and
/// from the composition.
#[derive(Clone, PartialEq, Eq)]
pub struct SuggestionList {
    /// The suggestions, best first; at most [`crate::machine::PAGE_SIZE`].
    pub items: Vec<String>,
    /// Which one is selected, once the user has entered the list (Tab, or
    /// Down); `None` while it is only shown.
    pub selected: Option<usize>,
    /// For each item, whether the key that takes an item off the list
    /// (Shift+Delete) can take this one: a word of a dictionary only where
    /// the host can keep it from being suggested again.
    pub removable: Vec<bool>,
    /// What the line at the bottom says, in its two states.
    pub hints: Arc<Hints>,
}

impl SuggestionList {
    /// What the line at the bottom of the list says now. `None`: nothing;
    /// the line is there all the same if there is anything in
    /// [`SuggestionList::hints`], so that the list keeps its size while the
    /// user goes through it.
    pub fn hint(&self) -> Option<&str> {
        match self.selected {
            None => self.hints.choose.as_deref(),
            Some(at) if self.removable.get(at) == Some(&true) => self.hints.remove.as_deref(),
            Some(_) => None,
        }
    }
}

impl fmt::Debug for SuggestionList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SuggestionList")
            .field("items", &self.items.len())
            .field("selected", &self.selected)
            .finish()
    }
}

/// Prints the length of a string instead of its contents.
pub(crate) struct Size<'a>(pub &'a str);

impl fmt::Debug for Size<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} bytes>", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(text: &str, style: SpanStyle) -> Span {
        Span {
            text: text.to_string(),
            style,
        }
    }

    #[test]
    fn focus_is_measured_in_utf16_units() {
        let preedit = Preedit {
            spans: vec![
                span("今日は", SpanStyle::Converted),
                // Outside the basic plane: two units per character.
                span("𠮷野家", SpanStyle::Focused),
                span("です", SpanStyle::Converted),
            ],
            caret: None,
        };
        assert_eq!(preedit.text(), "今日は𠮷野家です");
        assert_eq!(preedit.focus_utf16(), (3, 7));

        assert_eq!(preedit.caret_utf16(), 9);

        let typing = Preedit {
            spans: vec![span("にほんg", SpanStyle::Input)],
            caret: Some(2),
        };
        assert_eq!(typing.focus_utf16(), (0, 4));
        assert_eq!(typing.caret_utf16(), 2);
        let rare = Preedit {
            spans: vec![span("𠮷野家", SpanStyle::Input)],
            caret: Some(1),
        };
        assert_eq!(rare.caret_utf16(), 2);
    }

    #[test]
    fn debug_output_has_sizes_not_text() {
        let preedit = Preedit {
            spans: vec![span("ひみつ", SpanStyle::Input)],
            caret: None,
        };
        let page = CandidatePage {
            items: vec!["秘密".to_string()],
            selected: 0,
            position: 1,
            total: 1,
            more: false,
            labels: vec![None],
        };
        let list = SuggestionList {
            items: vec!["秘密基地".to_string()],
            selected: None,
            removable: vec![true],
            hints: Arc::default(),
        };
        let printed = format!("{preedit:?}{page:?}{list:?}");
        assert!(!printed.contains("ひみつ") && !printed.contains("秘密"));
        assert!(printed.contains("<9 bytes>"));
    }
}
