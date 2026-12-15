//! How a request is written out for a model.

use tsubame_core::kana::to_katakana;

/// Marks the reading (in katakana) in every zenz format.
const READING: char = '\u{ee00}';
/// Marks the start of the converted text.
const OUTPUT: char = '\u{ee01}';
/// Marks the text before the cursor.
const CONTEXT: char = '\u{ee02}';

/// The prompt layouts of the zenz model family, as documented by the azooKey
/// project (`Docs/zenzai.md` in AzooKeyKanaKanjiConverter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptFormat {
    /// zenz-v1: reading, output. No left context.
    ZenzV1,
    /// zenz-v2: reading, left context, output.
    ZenzV2,
    /// zenz-v3 (including v3.1 and v3.2): left context, reading, output.
    /// Putting the context first keeps it in the key-value cache while the
    /// reading grows.
    ZenzV3,
}

impl PromptFormat {
    pub fn from_name(name: &str) -> Option<PromptFormat> {
        match name {
            "zenz-v1" => Some(PromptFormat::ZenzV1),
            "zenz-v2" => Some(PromptFormat::ZenzV2),
            "zenz-v3" => Some(PromptFormat::ZenzV3),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PromptFormat::ZenzV1 => "zenz-v1",
            PromptFormat::ZenzV2 => "zenz-v2",
            PromptFormat::ZenzV3 => "zenz-v3",
        }
    }

    /// The value to load the model's `tokenizer.ggml.pre` metadata as, if
    /// not the one in the file.
    ///
    /// The zenz files name a pre-tokenizer, `gpt2-small-japanese-char`, that
    /// llama.cpp does not know (azooKey runs them on its own fork of
    /// llama.cpp), so unmodified llama.cpp refuses to load them. A
    /// pre-tokenizer only decides where text is cut into words before
    /// byte-pair merges are applied, and every token of this vocabulary is at
    /// most one character long, so no merge can cross such a cut: any
    /// pre-tokenizer gives the same tokens. tsubame therefore loads these
    /// models as `default` rather than patching llama.cpp. An integration
    /// test checks the resulting tokenizer against the vocabulary.
    pub fn pre_tokenizer_override(self) -> Option<&'static str> {
        match self {
            PromptFormat::ZenzV1 | PromptFormat::ZenzV2 | PromptFormat::ZenzV3 => Some("default"),
        }
    }

    /// `text` as the model is shown it. The result has the same number of
    /// characters as `text` unless `text` contains prompt markers.
    ///
    /// The zenz vocabulary has no ASCII space (the tokenizer drops it
    /// silently, which would shift every offset after it), but it has the
    /// full-width space, so that stands in for it. The marker characters are
    /// removed so that typed text cannot rearrange the prompt.
    pub fn model_text(self, text: &str) -> String {
        text.chars().filter_map(|c| self.model_char(c)).collect()
    }

    /// One character as the model is shown it; `None` for the markers.
    pub fn model_char(self, c: char) -> Option<char> {
        match c {
            '\u{ee00}'..='\u{ee0f}' => None,
            ' ' => Some('\u{3000}'),
            other => Some(other),
        }
    }

    /// The text the model is given before the conversion it should judge:
    /// everything up to and including the output marker.
    ///
    /// `left_context` should already be cut to the length the caller wants to
    /// spend on it. Both inputs go through [`PromptFormat::model_text`].
    pub fn prompt(self, left_context: &str, reading: &str) -> String {
        let reading = to_katakana(&self.model_text(reading));
        let context = self.model_text(left_context);
        let mut out = String::with_capacity(context.len() + reading.len() + 12);
        match self {
            PromptFormat::ZenzV1 => {
                out.push(READING);
                out.push_str(&reading);
            }
            PromptFormat::ZenzV2 => {
                out.push(READING);
                out.push_str(&reading);
                if !context.is_empty() {
                    out.push(CONTEXT);
                    out.push_str(&context);
                }
            }
            PromptFormat::ZenzV3 => {
                // Experiment (TSU-76, route B): a style condition in front,
                // as the format's reference implementation places it.
                if let Some(style) = experiment_style() {
                    out.push('\u{ee05}');
                    out.push_str(&self.model_text(style));
                }
                if !context.is_empty() {
                    out.push(CONTEXT);
                    out.push_str(&context);
                }
                out.push(READING);
                out.push_str(&reading);
            }
        }
        out.push(OUTPUT);
        out
    }
}

/// The style condition of an experiment, from `TSUBAME_EXPERIMENT_STYLE`
/// (TSU-76, route B; not for use).
fn experiment_style() -> Option<&'static str> {
    static STYLE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    STYLE
        .get_or_init(|| {
            std::env::var("TSUBAME_EXPERIMENT_STYLE")
                .ok()
                .filter(|style| !style.is_empty())
        })
        .as_deref()
}

/// The last `max_chars` characters of `text`.
pub fn tail_chars(text: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match text.char_indices().rev().nth(max_chars - 1) {
        Some((start, _)) => &text[start..],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        assert_eq!(
            PromptFormat::ZenzV1.prompt("左", "かな"),
            "\u{ee00}カナ\u{ee01}"
        );
        assert_eq!(
            PromptFormat::ZenzV2.prompt("左", "かな"),
            "\u{ee00}カナ\u{ee02}左\u{ee01}"
        );
        assert_eq!(
            PromptFormat::ZenzV3.prompt("左", "かな"),
            "\u{ee02}左\u{ee00}カナ\u{ee01}"
        );
        assert_eq!(
            PromptFormat::ZenzV3.prompt("", "かな"),
            "\u{ee00}カナ\u{ee01}"
        );
    }

    #[test]
    fn markers_in_the_input_are_dropped() {
        assert_eq!(
            PromptFormat::ZenzV3.prompt("a\u{ee01}b", "か\u{ee00}な"),
            "\u{ee02}ab\u{ee00}カナ\u{ee01}"
        );
    }

    #[test]
    fn spaces_are_shown_full_width() {
        assert_eq!(
            PromptFormat::ZenzV3.prompt("a b", "か な"),
            "\u{ee02}a\u{3000}b\u{ee00}カ\u{3000}ナ\u{ee01}"
        );
        assert_eq!(PromptFormat::ZenzV3.model_text("a b"), "a\u{3000}b");
    }

    #[test]
    fn names_round_trip() {
        for format in [
            PromptFormat::ZenzV1,
            PromptFormat::ZenzV2,
            PromptFormat::ZenzV3,
        ] {
            assert_eq!(PromptFormat::from_name(format.name()), Some(format));
        }
        assert_eq!(PromptFormat::from_name("gpt"), None);
    }

    #[test]
    fn tails() {
        assert_eq!(tail_chars("あいうえお", 2), "えお");
        assert_eq!(tail_chars("あい", 5), "あい");
        assert_eq!(tail_chars("あい", 0), "");
    }
}
