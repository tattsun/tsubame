//! What the core tells the Swift layer after each call: one JSON object,
//! which the Swift layer decodes with `JSONDecoder` (the workspace has no
//! JSON library, and needs none for this).
//!
//! ```json
//! {"eaten": true, "commit": "日本", "changed": true,
//!  "marked": {"text": "語を", "spans": [{"start": 0, "length": 2, "style": "focused"}],
//!             "caret": 2, "focus": [0, 1]},
//!  "candidates": {"items": ["語を", "後を"], "selected": 0, "position": 1, "total": 2, "more": false,
//!                 "labels": [null, null]},
//!  "suggestions": null, "mode": "com.apple.inputmethod.Japanese",
//!  "poll": 25, "retract": null, "reconvert": null, "replace": null,
//!  "direct": false, "said": null}
//! ```
//!
//! Offsets and lengths are in UTF-16 code units, as `NSString` counts.
//! `marked`, `candidates` and `suggestions` are what is to be shown now
//! (`null`: nothing); they matter only when `changed` is true. `replace`
//! is the range of the text given to a reconversion that the composition
//! now stands for. `labels` has one entry per item: the name of its form
//! for an entry of the block of character forms at the bottom of every
//! list (`すべてカタカナ`, `docs/candidate-list.md`), `null` for the others.
//! `suggestions` has, besides its items, what the line at the bottom of the
//! list says now (`hint`, `null` for nothing) and everything it can say
//! while the list is up (`hints`), so that the window can keep room for it:
//! `{"items": ["日本"], "selected": null, "hint": "tab 選択",
//! "hints": ["tab 選択", "⇧delete 削除"]}`.
//! `direct` says that the application is one where nothing is converted
//! (the input menu's このアプリでは直接入力); `said`, after an item of the
//! input menu, what to tell the user.

use std::fmt::Write;
use std::ops::Range;

use tsubame_frontend::{CandidatePage, Preedit, SpanStyle, SuggestionList};

/// The composition as the client is to mark it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked {
    /// Its text.
    pub text: String,
    /// The stretches of text with their style: start and length in UTF-16.
    pub spans: Vec<(usize, usize, SpanStyle)>,
    /// Where the cursor is.
    pub caret: usize,
    /// Where the focused phrase starts and ends: the candidate window goes
    /// under it.
    pub focus: (usize, usize),
}

impl Marked {
    /// The composition of a preedit.
    pub fn of(preedit: &Preedit) -> Marked {
        let mut spans = Vec::with_capacity(preedit.spans.len());
        let mut at = 0;
        for span in &preedit.spans {
            let len = span.text.encode_utf16().count();
            spans.push((at, len, span.style));
            at += len;
        }
        Marked {
            text: preedit.text(),
            spans,
            caret: preedit.caret_utf16(),
            focus: preedit.focus_utf16(),
        }
    }
}

/// Everything one call has to tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    /// For a key: whether the input method took it. Otherwise it goes to
    /// the application.
    pub eaten: bool,
    /// Text to insert, in place of the composition if there is one.
    pub commit: Option<String>,
    /// Whether the composition, the candidates or the suggestions may have
    /// changed: the client is to be brought up to date.
    pub changed: bool,
    /// The composition, if there is one.
    pub marked: Option<Marked>,
    /// The candidate window's page, if one is open.
    pub candidates: Option<CandidatePage>,
    /// The suggestions under the composition, if any are shown.
    pub suggestions: Option<SuggestionList>,
    /// The input mode now, as the mode identifier in `Info.plist`.
    pub mode: &'static str,
    /// Call the core's poll after this many milliseconds; `None`: no
    /// polling.
    pub poll: Option<u32>,
    /// The last commit is to be taken back: its text. If it is just before
    /// the cursor, the client replaces it with the composition; if not, the
    /// Swift layer calls `tsubame_terminated`.
    pub retract: Option<String>,
    /// A reconversion was asked for: read the document and call
    /// `tsubame_reconvert`. `"selection"`: only if something is selected;
    /// `"caret"`: the selection or the phrase at the cursor.
    pub reconvert: Option<&'static str>,
    /// After `tsubame_reconvert`: the range of the text it was given that
    /// the composition replaces.
    pub replace: Option<Range<usize>>,
    /// Whether the application typed into is one where nothing is
    /// converted (このアプリでは直接入力 in the input menu, `menu.rs`).
    pub direct: bool,
    /// After an item of the input menu: what to tell the user (done, or
    /// why it could not be), if anything.
    pub said: Option<&'static str>,
}

impl Reply {
    /// The JSON object.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(256);
        out.push('{');
        let _ = write!(out, "\"eaten\":{}", self.eaten);
        out.push_str(",\"commit\":");
        optional_string(&mut out, self.commit.as_deref());
        let _ = write!(out, ",\"changed\":{}", self.changed);
        out.push_str(",\"marked\":");
        match &self.marked {
            None => out.push_str("null"),
            Some(marked) => {
                out.push_str("{\"text\":");
                string(&mut out, &marked.text);
                out.push_str(",\"spans\":[");
                for (i, (start, length, style)) in marked.spans.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let _ = write!(
                        out,
                        "{{\"start\":{start},\"length\":{length},\"style\":\"{}\"}}",
                        style_name(*style)
                    );
                }
                let _ = write!(
                    out,
                    "],\"caret\":{},\"focus\":[{},{}]}}",
                    marked.caret, marked.focus.0, marked.focus.1
                );
            }
        }
        out.push_str(",\"candidates\":");
        match &self.candidates {
            None => out.push_str("null"),
            Some(page) => {
                out.push_str("{\"items\":");
                strings(&mut out, &page.items);
                let _ = write!(
                    out,
                    ",\"selected\":{},\"position\":{},\"total\":{},\"more\":{}",
                    page.selected, page.position, page.total, page.more
                );
                out.push_str(",\"labels\":[");
                for index in 0..page.items.len() {
                    if index > 0 {
                        out.push(',');
                    }
                    optional_string(&mut out, page.label(index));
                }
                out.push_str("]}");
            }
        }
        out.push_str(",\"suggestions\":");
        match &self.suggestions {
            None => out.push_str("null"),
            Some(list) => {
                out.push_str("{\"items\":");
                strings(&mut out, &list.items);
                out.push_str(",\"selected\":");
                match list.selected {
                    Some(index) => {
                        let _ = write!(out, "{index}");
                    }
                    None => out.push_str("null"),
                }
                out.push_str(",\"hint\":");
                optional_string(&mut out, list.hint());
                out.push_str(",\"hints\":");
                let hints = [&list.hints.choose, &list.hints.remove];
                strings(&mut out, hints.into_iter().flatten());
                out.push('}');
            }
        }
        out.push_str(",\"mode\":");
        string(&mut out, self.mode);
        out.push_str(",\"poll\":");
        match self.poll {
            Some(ms) => {
                let _ = write!(out, "{ms}");
            }
            None => out.push_str("null"),
        }
        out.push_str(",\"retract\":");
        optional_string(&mut out, self.retract.as_deref());
        out.push_str(",\"reconvert\":");
        optional_string(&mut out, self.reconvert);
        out.push_str(",\"replace\":");
        match &self.replace {
            Some(range) => {
                let _ = write!(out, "[{},{}]", range.start, range.end);
            }
            None => out.push_str("null"),
        }
        let _ = write!(out, ",\"direct\":{}", self.direct);
        out.push_str(",\"said\":");
        optional_string(&mut out, self.said);
        out.push('}');
        out
    }
}

/// The name of a style in the JSON.
fn style_name(style: SpanStyle) -> &'static str {
    match style {
        SpanStyle::Input => "input",
        SpanStyle::Converted => "converted",
        SpanStyle::Focused => "focused",
        SpanStyle::Unsure => "unsure",
    }
}

fn optional_string(out: &mut String, text: Option<&str>) {
    match text {
        Some(text) => string(out, text),
        None => out.push_str("null"),
    }
}

fn strings<'a>(out: &mut String, items: impl IntoIterator<Item = &'a String>) {
    out.push('[');
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        string(out, item);
    }
    out.push(']');
}

/// A JSON string: quotes, backslashes and control characters escaped,
/// everything else as it is (the text is UTF-8).
pub(crate) fn string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tsubame_frontend::{Hints, Span};

    #[test]
    fn nothing_to_tell_is_a_small_object() {
        let reply = Reply {
            mode: "com.apple.inputmethod.Roman",
            ..Reply::default()
        };
        assert_eq!(
            reply.to_json(),
            "{\"eaten\":false,\"commit\":null,\"changed\":false,\"marked\":null,\
             \"candidates\":null,\"suggestions\":null,\"mode\":\"com.apple.inputmethod.Roman\",\
             \"poll\":null,\"retract\":null,\"reconvert\":null,\"replace\":null,\
             \"direct\":false,\"said\":null}"
        );
    }

    #[test]
    fn a_conversion_is_described_in_utf16() {
        let preedit = Preedit {
            spans: vec![
                Span {
                    text: "𠮷野".to_string(),
                    style: SpanStyle::Converted,
                },
                Span {
                    text: "家に".to_string(),
                    style: SpanStyle::Focused,
                },
            ],
            caret: None,
        };
        let reply = Reply {
            eaten: true,
            changed: true,
            marked: Some(Marked::of(&preedit)),
            candidates: Some(CandidatePage {
                items: vec!["家に".to_string(), "\"\\\n".to_string()],
                selected: 1,
                position: 2,
                total: 2,
                more: false,
                labels: vec![None, Some("すべてひらがな")],
            }),
            poll: Some(25),
            mode: "com.apple.inputmethod.Japanese",
            ..Reply::default()
        };
        let json = reply.to_json();
        // 𠮷 is two UTF-16 units.
        assert!(
            json.contains(
                "\"marked\":{\"text\":\"𠮷野家に\",\"spans\":[{\"start\":0,\"length\":3,\"style\":\"converted\"},\
                 {\"start\":3,\"length\":2,\"style\":\"focused\"}],\"caret\":5,\"focus\":[3,5]}"
            ),
            "{json}"
        );
        assert!(
            json.contains(
                "\"candidates\":{\"items\":[\"家に\",\"\\\"\\\\\\n\"],\"selected\":1,\"position\":2,\"total\":2,\"more\":false,\
                 \"labels\":[null,\"すべてひらがな\"]}"
            ),
            "{json}"
        );
        assert!(json.contains("\"poll\":25"), "{json}");
    }

    /// The line under the suggestions, as the window is to draw it now and
    /// as it has to keep room for it.
    #[test]
    fn suggestions_come_with_the_line_under_them() {
        let json = |selected, removable: bool, hints: Hints| {
            let reply = Reply {
                suggestions: Some(SuggestionList {
                    items: vec!["日本".to_string()],
                    selected,
                    removable: vec![removable],
                    hints: Arc::new(hints),
                }),
                ..Reply::default()
            };
            let json = reply.to_json();
            let start = json.find("\"suggestions\":").unwrap();
            let end = json.find(",\"mode\"").unwrap();
            json[start..end].to_string()
        };
        let hints = Hints {
            choose: Some("tab 選択".to_string()),
            remove: Some("⇧delete 削除".to_string()),
        };
        assert_eq!(
            json(None, true, hints.clone()),
            "\"suggestions\":{\"items\":[\"日本\"],\"selected\":null,\"hint\":\"tab 選択\",\
             \"hints\":[\"tab 選択\",\"⇧delete 削除\"]}"
        );
        assert!(
            json(Some(0), true, hints.clone()).contains("\"hint\":\"⇧delete 削除\",\"hints\":[")
        );
        assert!(json(Some(0), false, hints).contains("\"hint\":null,\"hints\":[\"tab"));
        assert!(json(None, true, Hints::default()).ends_with("\"hint\":null,\"hints\":[]}"));
    }

    #[test]
    fn control_characters_are_escaped() {
        let mut out = String::new();
        string(&mut out, "a\u{1}b\u{2028}");
        assert_eq!(out, "\"a\\u0001b\\u2028\"");
    }
}
