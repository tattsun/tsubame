//! The neural verification lane of **tsubame**.
//!
//! `tsubame-core` answers every keystroke in microseconds with a draft from
//! the dictionary. This crate lets a small local language model read that
//! draft afterwards, off the keystroke path, and correct it:
//!
//! 1. The model scores the draft in one forward pass ([`Scorer::score`]).
//! 2. Where the model would have written something else, its character
//!    becomes a constraint: "the result starts with the draft up to here,
//!    then this".
//! 3. The dictionary lattice is searched again under the constraint
//!    (`Session::candidates_with_prefix`), and the new draft goes back to
//!    step 1, until the model agrees or a limit on forward passes is reached.
//!
//! The model never writes text freely. Every result is a path through the
//! lattice of the reading that was typed, with one narrow exception
//! ([`admit`]): words whose reading can be derived mechanically, such as a
//! dictionary word voiced in a compound. (Digits for a spelled-out number
//! need no exception: the core's prefix search offers them.) A model that
//! drifts from the reading (`織田信長` for `おだのぶなる`) finds no path and
//! is ignored.
//!
//! # Layout
//!
//! * [`Verifier`] runs the loop for one request and carries what was
//!   confirmed from one keystroke to the next.
//! * [`Lane`] puts a verifier on its own thread: requests are handed over
//!   without waiting, a newer request interrupts an older one, and every
//!   result carries the [revision](VerifyRequest::revision) it answers so
//!   that a stale one is dropped by comparing two numbers.
//! * [`Scorer`] is all the loop needs from a model. Requests and answers are
//!   plain owned data that say everything the model needs (the scorer keeps
//!   caches, but no state a caller must keep in step), so the model can live
//!   in another process without changing the loop.
//! * [`RemoteScorer`] is the scorer of the engine host: its model runs in
//!   the inference process, `tsubame-infer`, at the other end of a pipe.
//!   That crate also has the scorer backed by llama.cpp, `LlamaScorer`.
//!   [`OracleScorer`] is a stand-in that needs no model, for tests and for
//!   measuring what the lattice allows.
//! * [`ModelSpec`] pins a model file by SHA-256. A file whose hash differs
//!   is not loaded.
//!
//! # No model runtime
//!
//! The crate is Rust only and depends on nothing but `tsubame-core` and
//! `tsubame-ipc`. llama.cpp is in the `tsubame-infer` crate alone, so that
//! the engine host can link this one without it. Nothing in this crate
//! touches the network.
//!
//! # Example
//!
//! ```no_run
//! use std::sync::Arc;
//! use tsubame_core::Dictionary;
//! use tsubame_neural::{Lane, OracleScorer, Verifier, VerifyOptions, VerifyRequest};
//!
//! let dict = Arc::new(Dictionary::open("data/tsubame.dic")?);
//! // With a real model: `tsubame_infer::LlamaScorer::load(path, &spec, options)?`.
//! let scorer = OracleScorer::new().with("きょうは", "今日は");
//! let lane = Lane::spawn(Verifier::new(dict, scorer, VerifyOptions::default()))?;
//!
//! // On a keystroke: hand the reading over and return at once.
//! let revision = 7;
//! lane.submit(VerifyRequest {
//!     revision,
//!     reading: "きょうは".to_string(),
//!     ..VerifyRequest::default()
//! });
//! // Later, from the event loop:
//! if let Some(result) = lane.try_recv() {
//!     if result.is_current(revision) {
//!         println!("{}", result.text());
//!     }
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![deny(unsafe_code)]

pub mod admit;
pub mod channel;
pub mod lane;
pub mod model;
pub mod oracle;
pub mod prompt;
pub mod remote;
#[cfg(test)]
mod remote_tests;
pub mod scorer;
pub mod serve;
pub mod sha256;
#[cfg(test)]
mod tests;
#[doc(hidden)]
pub mod testutil;
pub mod verify;
pub mod wire;

pub use lane::Lane;
pub use model::{DEFAULT_MODEL, ModelError, ModelSpec};
pub use oracle::OracleScorer;
pub use prompt::PromptFormat;
pub use remote::{Fault, Interrupter, RemoteOptions, RemoteScorer, StartError};
pub use scorer::{
    Canceller, CompleteRequest, Completion, Disagreement, Score, ScoreError, ScoreRequest, Scorer,
    Usage,
};
pub use verify::{
    AdmittedWord, Clock, Doubt, DoubtKind, DoubtOptions, Lattice, MoreTime, Status, Verified,
    Verifier, VerifyOptions, VerifyRequest,
};
