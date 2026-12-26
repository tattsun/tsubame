//! The inference process of **tsubame**, and the llama.cpp binding it is
//! made of.
//!
//! The language model is the one part of tsubame that is a large body of
//! code written elsewhere, in C++, reading a file format of its own and
//! whatever text is in front of the cursor. It therefore does not live in
//! the engine host. This crate is the other process:
//!
//! * [`process`] is its `main`: take the pipe and the model file that the
//!   host passed down (`tsubame_ipc::worker`), give up every right that is
//!   not needed, check the model's hash, load it, and then answer the
//!   host's questions (`tsubame_neural::wire`) until the pipe closes.
//! * [`threads`] decides how many threads each forward pass runs on, from
//!   how fast the passes ran: fewer when the processors are wanted
//!   elsewhere.
//! * `llama` and `LlamaScorer` (feature `llama`) are the binding to the
//!   pinned llama.cpp and the scorer built on it. The command-line tool
//!   links them directly for its in-process `--neural` mode and for the
//!   benchmarks; the engine host must not (CI checks its dependency tree).
//!
//! Without the `llama` feature the crate has no native code and the
//! program tells the host that it was built without a runtime.
//!
//! Nothing here touches the network, and nothing here writes anything
//! anywhere: the process has no log, its standard error is the null device
//! and its failures travel as numbers.
#![deny(unsafe_code)]

#[cfg(feature = "llama")]
mod batches;
#[cfg(feature = "llama")]
pub mod llama;
#[cfg(feature = "llama")]
mod llama_scorer;
#[cfg(all(test, feature = "llama"))]
mod llama_tests;
pub mod process;
pub mod threads;

#[cfg(feature = "llama")]
pub use llama_scorer::{LlamaOptions, LlamaScorer};
