//! The interface between the verification loop and a model.
//!
//! A [`Scorer`] answers two questions: reading this draft from left to right,
//! where would the model have written something else, and how would it go on
//! from a given start? It knows nothing about dictionaries or lattices, and
//! the loop knows nothing about tokens.
//!
//! Requests and answers are owned plain data (strings and numbers, no
//! handles, no borrowed engine state), and a request is self-contained: the
//! answer depends only on the request, never on earlier ones. Whatever a
//! scorer remembers between calls (the key-value cache) is an optimisation
//! it manages itself. Both properties are what allow the model to live in
//! another, less privileged process: the trait can be implemented by a stub
//! that sends the request over a pipe.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

/// A draft to judge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreRequest {
    /// Text before the cursor (raw text; the scorer cuts it to the length it
    /// uses).
    pub left_context: String,
    /// The reading, in hiragana.
    pub reading: String,
    /// The conversion of the whole reading to judge.
    pub draft: String,
}

/// One place where the model would have written something else.
#[derive(Debug, Clone, PartialEq)]
pub struct Disagreement {
    /// Byte offset into the draft, on a character boundary: the model was
    /// given the draft up to here.
    pub at: usize,
    /// What the model would write next instead: one or more whole
    /// characters, never empty.
    pub proposal: String,
    /// How much more likely the model finds its proposal than the draft's
    /// continuation, as a difference of log-probabilities (natural log,
    /// always positive).
    pub margin: f32,
}

/// The model's opinion of a draft.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Score {
    /// Every position where the model's most likely continuation is not the
    /// draft's, in order. Each is conditioned on the draft up to that
    /// position, so a later entry says nothing about what the model would
    /// want after an earlier one is fixed. Empty: the model agrees.
    pub disagreements: Vec<Disagreement>,
    /// Log-probability of the whole draft under the model.
    pub log_prob: f32,
    pub usage: Usage,
}

/// What an answer cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    /// Tokens the model had to evaluate.
    pub evaluated: u32,
    /// Tokens whose state was reused from the cache.
    pub reused: u32,
    /// Forward passes.
    pub passes: u32,
}

impl Usage {
    pub fn add(&mut self, other: Usage) {
        self.evaluated += other.evaluated;
        self.reused += other.reused;
        self.passes += other.passes;
    }
}

/// A request for the model's own conversion, continuing a given start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompleteRequest {
    pub left_context: String,
    pub reading: String,
    /// The start of the conversion, which the model must continue.
    pub prefix: String,
    /// Stop after this many characters.
    pub max_chars: usize,
}

/// The model's continuation of a prefix.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Completion {
    /// The text after the prefix.
    pub text: String,
    /// True if the model ended the conversion itself, false if `max_chars`
    /// cut it short.
    pub finished: bool,
    pub usage: Usage,
}

/// Why a scorer gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScoreError {
    /// A newer request made this one pointless; see [`Canceller`].
    Cancelled,
    /// The answer did not come within the time the caller allowed. Unlike
    /// [`ScoreError::Cancelled`] the question is still worth asking: the
    /// machine was too slow or too busy this time.
    TimedOut,
    /// The request does not fit in the model's context.
    TooLong,
    /// The backend failed.
    Backend(String),
}

impl fmt::Display for ScoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScoreError::Cancelled => f.write_str("cancelled"),
            ScoreError::TimedOut => f.write_str("timed out"),
            ScoreError::TooLong => f.write_str("the request does not fit in the model's context"),
            ScoreError::Backend(message) => write!(f, "inference backend: {message}"),
        }
    }
}

impl std::error::Error for ScoreError {}

/// Stops a scorer's running call from another thread.
///
/// Raising it makes the call in progress return [`ScoreError::Cancelled`] as
/// soon as the backend notices; the owner of the scorer lowers it again
/// before the next request (see [`crate::Lane`]).
#[derive(Debug, Clone, Default)]
pub struct Canceller(Arc<AtomicI32>);

impl Canceller {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(1, Ordering::Relaxed);
    }

    pub fn reset(&self) {
        self.0.store(0, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed) != 0
    }

    /// The flag itself, for backends that poll it from native code.
    pub fn flag(&self) -> &Arc<AtomicI32> {
        &self.0
    }
}

/// A model that can judge drafts.
pub trait Scorer {
    /// Reads the draft once and reports where the model disagrees.
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError>;

    /// Lets the model write the conversion itself, greedily, from `prefix`.
    /// Costs one forward pass per character, so callers bound it.
    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError>;

    /// The handle that interrupts this scorer.
    fn canceller(&self) -> Canceller;

    /// Turns reuse of cached state between calls on or off. Answers never
    /// depend on it; benchmarks use it to measure what the cache saves.
    /// Scorers without a cache ignore it.
    fn set_cache_reuse(&mut self, _reuse: bool) {}

    /// The moment after which a call gives up with
    /// [`ScoreError::TimedOut`] instead of running on; `None` lifts it.
    ///
    /// This is not how a verification is given its time: that is
    /// `VerifyOptions::time_budget`, after which the loop starts no further
    /// pass. A budget cannot end a pass that is already running, though,
    /// and on a machine that is busy with something else one pass can take
    /// many times its usual time. Whoever owns a scorer that can be
    /// interrupted (the host, for the inference process) sets this around
    /// a request, as the outer limit on an answer that is in flight. The
    /// loop keeps what earlier passes established. Scorers that cannot
    /// interrupt themselves ignore it.
    fn set_deadline(&mut self, _deadline: Option<Instant>) {}

    /// How long the next forward pass is expected to take, judging by the
    /// last one, for scorers that keep track (the host's, of the inference
    /// process). A verification does not start a further pass that is
    /// expected to end after its time budget: on a machine that is busy
    /// with something else, such a pass would only be abandoned at the
    /// deadline, after using the processor for nothing. `None`, the
    /// default: no expectation, and a pass is started whenever the budget
    /// is not spent.
    fn expected_pass(&self) -> Option<Duration> {
        None
    }
}

impl<S: Scorer + ?Sized> Scorer for Box<S> {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        (**self).score(request)
    }

    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
        (**self).complete(request)
    }

    fn canceller(&self) -> Canceller {
        (**self).canceller()
    }

    fn set_cache_reuse(&mut self, reuse: bool) {
        (**self).set_cache_reuse(reuse);
    }

    fn set_deadline(&mut self, deadline: Option<Instant>) {
        (**self).set_deadline(deadline);
    }

    fn expected_pass(&self) -> Option<Duration> {
        (**self).expected_pass()
    }
}
