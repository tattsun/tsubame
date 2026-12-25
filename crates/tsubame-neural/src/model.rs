//! Which models may be loaded, and how they are identified.
//!
//! A model file is never loaded by path alone: the caller names a
//! [`ModelSpec`], which carries the SHA-256 the file must have, and loading
//! fails if the file differs. The models tsubame ships support for are listed
//! in `models.lock` (also read by `scripts/fetch-model.sh`); another model
//! can be used by building a `ModelSpec` for it, which makes its digest an
//! explicit decision of whoever configures it.

use std::fmt;

use crate::prompt::PromptFormat;
use crate::sha256::{Digest, from_hex};

/// A model the neural lane can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSpec {
    /// Short name, e.g. `zenz-v3.2-small`.
    pub name: String,
    /// How requests are laid out for this model.
    pub format: PromptFormat,
    /// Exact size of the model file in bytes, if recorded (a quick first
    /// check; the digest is what identifies the file).
    pub size: Option<u64>,
    /// SHA-256 of the model file.
    pub sha256: Digest,
    /// Where `scripts/fetch-model.sh` downloads it from (informational; the
    /// engine itself never downloads anything).
    pub source: String,
}

const LOCK: &str = include_str!("../models.lock");

/// Name of the model used when none is requested.
pub const DEFAULT_MODEL: &str = "zenz-v3.2-small";

impl ModelSpec {
    /// The models listed in `models.lock`.
    pub fn known() -> Vec<ModelSpec> {
        parse_lock(LOCK).expect("models.lock is valid (checked by a test)")
    }

    /// A model from `models.lock` by name.
    pub fn named(name: &str) -> Option<ModelSpec> {
        Self::known().into_iter().find(|m| m.name == name)
    }

    /// A model that is not in `models.lock`, identified by its digest.
    pub fn custom(
        name: &str,
        format: PromptFormat,
        sha256_hex: &str,
    ) -> Result<ModelSpec, ModelError> {
        let sha256 = from_hex(sha256_hex)
            .ok_or_else(|| ModelError::Spec("a SHA-256 is 64 hexadecimal digits".to_string()))?;
        Ok(ModelSpec {
            name: name.to_string(),
            format,
            size: None,
            sha256,
            source: String::new(),
        })
    }

    /// The file name `scripts/fetch-model.sh` stores the model under.
    pub fn file_name(&self) -> String {
        format!("{}.gguf", self.name)
    }
}

fn parse_lock(text: &str) -> Result<Vec<ModelSpec>, String> {
    let mut models = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [name, format, size, sha256, source] = fields[..] else {
            return Err(format!("line {}: expected 5 fields", number + 1));
        };
        models.push(ModelSpec {
            name: name.to_string(),
            format: PromptFormat::from_name(format)
                .ok_or_else(|| format!("line {}: unknown prompt format", number + 1))?,
            size: Some(
                size.parse()
                    .map_err(|_| format!("line {}: bad size", number + 1))?,
            ),
            sha256: from_hex(sha256).ok_or_else(|| format!("line {}: bad sha256", number + 1))?,
            source: source.to_string(),
        });
    }
    Ok(models)
}

/// Why a model could not be made ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// The file could not be opened or read.
    Open(String),
    /// The file is not the one the spec names. It was not loaded.
    HashMismatch {
        model: String,
        expected: String,
        actual: String,
    },
    /// The spec itself is malformed.
    Spec(String),
    /// The inference backend rejected the model or could not start.
    Backend(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::Open(message) | ModelError::Spec(message) => f.write_str(message),
            ModelError::HashMismatch {
                model,
                expected,
                actual,
            } => write!(
                f,
                "the file is not {model}: its SHA-256 is {actual}, expected {expected}; \
                 refusing to load it"
            ),
            ModelError::Backend(message) => write!(f, "inference backend: {message}"),
        }
    }
}

impl std::error::Error for ModelError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256::to_hex;

    #[test]
    fn lock_file_is_valid() {
        let models = parse_lock(LOCK).unwrap();
        assert!(!models.is_empty());
        let default = ModelSpec::named(DEFAULT_MODEL).expect("the default model is listed");
        assert_eq!(default.format, PromptFormat::ZenzV3);
        assert_eq!(default.file_name(), "zenz-v3.2-small.gguf");
        for model in &models {
            assert!(model.size.is_some_and(|size| size > 0));
            // Immutable revision, HTTPS only.
            assert!(model.source.starts_with("https://"), "{}", model.source);
            assert!(model.source.contains("/resolve/"), "{}", model.source);
            assert!(!model.source.contains("/resolve/main/"), "{}", model.source);
            assert_eq!(to_hex(&model.sha256).len(), 64);
        }
    }

    #[test]
    fn rejects_malformed_lines() {
        assert!(parse_lock("name zenz-v3 12").is_err());
        assert!(parse_lock("name nope 12 00 https://x").is_err());
        assert!(parse_lock(&format!("n zenz-v3 x {} https://x", "0".repeat(64))).is_err());
        assert!(parse_lock("# only a comment\n\n").unwrap().is_empty());
    }

    #[test]
    fn custom_models_need_a_digest() {
        assert!(ModelSpec::custom("m", PromptFormat::ZenzV3, "abc").is_err());
        let spec = ModelSpec::custom("m", PromptFormat::ZenzV3, &"ab".repeat(32)).unwrap();
        assert_eq!(spec.sha256, [0xab; 32]);
    }
}
