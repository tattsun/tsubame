//! Benchmarks: conversion accuracy and latency, and the derivation of the
//! evaluation set from the KNB corpus.

pub mod accuracy;
pub mod habits;
pub mod hosted;
pub mod hosted_live;
pub mod ipc;
pub mod knbc;
pub mod latency;
pub mod learning;
pub mod live;
pub mod machine;
pub mod neural;
pub mod recovery;
pub mod reverse;
pub mod simmodel;
pub mod spelling;
pub mod stats;
pub mod suggest;
pub mod typing;
pub mod unsure;

use crate::json;
use tsubame_core::kana::to_hiragana;

/// One evaluation item, in AJIMEE-Bench's layout.
#[derive(Debug, Clone)]
pub struct Item {
    pub index: String,
    /// The input reading, converted from the benchmark's katakana to hiragana.
    pub reading: String,
    /// Text to the left of the input, possibly empty.
    pub context: String,
    /// Every acceptable conversion.
    pub expected: Vec<String>,
    /// A label to break results down by (the topic, for the KNB corpus).
    /// Empty for AJIMEE-Bench, which has no such field.
    pub category: String,
    /// What the item was sampled with: its author or document. Items of one
    /// cluster are not independent, which the confidence interval accounts
    /// for. Empty if unknown.
    pub cluster: String,
}

/// Loads AJIMEE-Bench's `evaluation_items.json`, or a file derived by
/// [`knbc`] in the same layout.
pub fn load_items(path: &str) -> Result<Vec<Item>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("reading {path}: {e}"))?;
    parse_items(&text).map_err(|e| format!("{path}: {e}"))
}

pub(crate) fn parse_items(text: &str) -> Result<Vec<Item>, String> {
    let document = json::parse(text).map_err(|e| e.to_string())?;
    let array = document
        .as_array()
        .ok_or("expected a JSON array of items")?;
    let mut items = Vec::with_capacity(array.len());
    for (n, value) in array.iter().enumerate() {
        let field = |name: &str| {
            value
                .get(name)
                .and_then(json::Value::as_str)
                .ok_or_else(|| format!("item {n}: missing string field `{name}`"))
        };
        let optional = |name: &str| {
            value
                .get(name)
                .and_then(json::Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let expected: Vec<String> = value
            .get("expected_output")
            .and_then(json::Value::as_array)
            .ok_or_else(|| format!("item {n}: missing array field `expected_output`"))?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if expected.is_empty() || expected.iter().any(String::is_empty) {
            return Err(format!("item {n}: no expected output, or an empty one"));
        }
        if field("input")?.is_empty() {
            return Err(format!("item {n}: empty `input`"));
        }
        items.push(Item {
            index: field("index")?.to_string(),
            reading: to_hiragana(field("input")?),
            context: optional("context_text"),
            expected,
            category: optional("category"),
            cluster: optional("cluster"),
        });
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_benchmark_items() {
        let items = parse_items(
            r#"[{"index": "7", "context_text": "左", "input": "カケイヲ、",
                 "expected_output": ["家計を、"], "original_text": "x",
                 "splitted_input_for_limited_input_length": []}]"#,
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].index, "7");
        assert_eq!(items[0].reading, "かけいを、");
        assert_eq!(items[0].context, "左");
        assert_eq!(items[0].expected, ["家計を、"]);
        assert_eq!(items[0].category, "");
        assert_eq!(items[0].cluster, "");
        assert!(parse_items(r#"[{"index": "1"}]"#).is_err());
        assert!(parse_items("{}").is_err());
        // Nothing to type, or nothing to compare with.
        for broken in [
            r#"[{"index": "1", "input": "", "expected_output": ["x"]}]"#,
            r#"[{"index": "1", "input": "ア", "expected_output": []}]"#,
            r#"[{"index": "1", "input": "ア", "expected_output": ["x", ""]}]"#,
        ] {
            assert!(parse_items(broken).is_err(), "{broken}");
        }
    }
}
