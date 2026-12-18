//! Core engine of **tsubame**, a Japanese input method.
//!
//! This crate is the platform-independent part shared by every frontend. It
//! has no UI, no OS integration and performs no network access. It contains:
//!
//! * [`romaji`]: an incremental romaji-to-kana composer with a customisable
//!   table;
//! * [`dict`]: the compiled dictionary format, a memory-mapped reader, and a
//!   builder with pluggable sources (Mozc's open-source dictionary to start
//!   with);
//! * [`mod@convert`]: kana-kanji conversion over the dictionary (lattice +
//!   Viterbi, N-best, prefix-constrained search, incremental updates),
//!   commits, and phrase-by-phrase editing of a conversion;
//! * [`rewrite`]: the stage after the search that adds the candidates no
//!   dictionary can hold (forms of a number, dates, symbols, emoji);
//! * [`user`]: the user's own dictionary, what is learned from their
//!   commits, and the input history that suggestions while typing come
//!   from (with [`Session::suggest`]);
//! * [`reverse`]: reverse lookup, from written text back to its reading,
//!   for reconversion ([`Session::reconvert`]).
//!
//! This is the synchronous lane of tsubame's two-lane design: it answers every
//! keystroke immediately from the dictionary alone. The asynchronous lane, a
//! small neural model that checks the draft and sends back prefix constraints,
//! is built on top of [`Session::candidates_with_prefix`].

// The single exception is mapping the dictionary file, in `dict`. (A test
// in `user::cp932` also calls Windows' own decoder, to compare with it.)
#![deny(unsafe_code)]

pub mod convert;
pub mod dict;
pub mod kana;
pub mod live;
pub mod reverse;
pub mod rewrite;
pub mod romaji;
#[cfg(test)]
mod testutil;
pub mod user;

pub use convert::suggest::{SuggestOptions, Suggestion, SuggestionSource};
pub use convert::{
    AddedWord, Candidate, CommitReport, FixedPhrase, MAX_READING_CHARS, Phrase, Position,
    Reconversion, Request, Segment, Session, convert,
};
pub use dict::builder::{
    BuildError, BuildStats, build_to_file, build_to_file_with, compile, compile_with,
};
pub use dict::source::{DictionarySource, MozcSource, RawEntry, SourceData};
pub use dict::special::{Extras, PostalEntry, SpecialEntry};
pub use dict::{DictError, Dictionary, Entry, VerifyPart};
pub use rewrite::Rewriter;
pub use rewrite::date::{Clock, Date, DateTime, FixedClock};
pub use romaji::{Composer, RomajiTable};
pub use user::UserData;
pub use user::dictionary::{EntryError, ImportReport, PosKind, UserEntry};
pub use user::learning::{LearningFileError, LearningParams};

/// EXPERIMENT ONLY (not for main): whether `TSUBAME_EXPERIMENT`, a list
/// separated by commas, names `name`.
pub fn experiment(name: &str) -> bool {
    static LIST: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        std::env::var("TSUBAME_EXPERIMENT")
            .unwrap_or_default()
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect()
    })
    .iter()
    .any(|part| part == name)
}
