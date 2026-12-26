//! A [`Scorer`] backed by llama.cpp.
//!
//! One request is one prompt: the layout the model was trained on (see
//! [`PromptFormat`]) followed by the draft. A single forward pass gives the
//! model's next-token distribution after every draft token, which is all
//! that scoring needs.
//!
//! # Cache reuse
//!
//! The scorer remembers the token sequence whose state is in llama.cpp's
//! key-value cache, together with the distributions it has already computed
//! for it. A new request is evaluated from about the first token that
//! differs from that sequence: a few tokens before it if that is what makes
//! the answer independent of what was cached ([`crate::batches`]). What
//! reuse buys depends on where requests differ:
//!
//! * between passes for the same reading (the verification loop's second and
//!   later drafts) everything up to the corrected character is reused;
//! * between keystrokes, the left context and the unchanged start of the
//!   reading are reused. The draft has to be evaluated again, because in the
//!   zenz prompt the reading comes before the conversion and every draft
//!   token attends to it.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::batches::{BatchRule, Cached};
use crate::llama::{Context, EvalError, Model};
use crate::threads::{Outcome, ThreadPlan};
use tsubame_neural::model::{ModelError, ModelSpec};
use tsubame_neural::prompt::{PromptFormat, tail_chars};
use tsubame_neural::scorer::{
    Canceller, CompleteRequest, Completion, Disagreement, Score, ScoreError, ScoreRequest, Scorer,
    Usage,
};

/// How a [`LlamaScorer`] runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamaOptions {
    /// Inference threads.
    pub threads: usize,
    /// Layers to offload to a GPU backend, if one was compiled in: negative
    /// for all, 0 for CPU only.
    pub gpu_layers: i32,
    /// Room in the context, in tokens. Longer requests are refused with
    /// [`ScoreError::TooLong`].
    pub context_tokens: usize,
    /// How many characters before the cursor the model is shown.
    pub left_context_chars: usize,
    /// Reuse cached state between requests. Only benchmarks turn this off.
    pub reuse_cache: bool,
    /// Run each forward pass on as many of `threads` as are fast right now
    /// (`crate::threads`). Off, every pass runs on `threads`; the
    /// inference process turns it on.
    pub adapt_threads: bool,
}

impl Default for LlamaOptions {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        LlamaOptions {
            threads: cores.min(4),
            gpu_layers: 0,
            context_tokens: 512,
            left_context_chars: 40,
            reuse_cache: true,
            adapt_threads: false,
        }
    }
}

/// Characters a partial proposal may take to complete, in tokens.
const MAX_COMPLETION_TOKENS: usize = 4;

#[derive(Debug)]
pub struct LlamaScorer {
    format: PromptFormat,
    options: LlamaOptions,
    model: Arc<Model>,
    context: Context,
    canceller: Canceller,
    /// Bytes of every token.
    pieces: Vec<Vec<u8>>,
    /// The token that ends a conversion.
    end: Option<i32>,
    /// Tokens that are never text (unknown, padding, start markers).
    not_text: Vec<bool>,
    /// What batches a pass is made of.
    batches: BatchRule,
    /// The tokens whose state is in the key-value cache.
    cached: Vec<i32>,
    /// `cached` is all of a request, not the beginning of one that was
    /// stopped.
    ended: bool,
    /// `rows[p]`: log-probabilities of the token after `cached[..=p]`, where
    /// they have been computed.
    rows: Vec<Option<Box<[f32]>>>,
    /// With [`LlamaOptions::adapt_threads`]: how many threads the next pass
    /// runs on.
    plan: Option<ThreadPlan>,
    /// The thread count the context is set to.
    threads: usize,
    /// While `calibrate` runs: every evaluation, as tokens evaluated and
    /// time taken.
    timed: Option<Vec<(usize, Duration)>>,
}

impl LlamaScorer {
    /// Loads the model at `path` if, and only if, it is the file `spec`
    /// names.
    pub fn load(
        path: &Path,
        spec: &ModelSpec,
        options: LlamaOptions,
    ) -> Result<LlamaScorer, ModelError> {
        let model = Arc::new(Model::load(path, spec, options.gpu_layers)?);
        Self::with_model(model, spec.format, options)
    }

    /// A scorer with its own state on a model that is already loaded (and
    /// so already checked).
    pub fn with_model(
        model: Arc<Model>,
        format: PromptFormat,
        options: LlamaOptions,
    ) -> Result<LlamaScorer, ModelError> {
        let canceller = Canceller::new();
        let capacity = options.context_tokens.min(model.context_length().max(1));
        let context = Context::new(
            Arc::clone(&model),
            capacity,
            options.threads,
            Arc::clone(canceller.flag()),
        )?;

        let pieces: Vec<Vec<u8>> = (0..model.vocab_size())
            .map(|token| model.token_bytes(token as i32))
            .collect();
        // The zenz files declare their special tokens inconsistently (the
        // "end" id they name is the start marker), so special tokens are
        // found by their text.
        let find = |text: &[u8]| pieces.iter().position(|p| p == text).map(|i| i as i32);
        let end = find(b"</s>").or(model.eos());
        let mut not_text = vec![false; pieces.len()];
        for (token, piece) in pieces.iter().enumerate() {
            let special = [&b"[UNK]"[..], b"[PAD]", b"<s>", b"</s>"].contains(&piece.as_slice());
            not_text[token] = special || piece.is_empty() || Some(token as i32) == end;
        }
        let plan = options
            .adapt_threads
            .then(|| ThreadPlan::new(options.threads));
        let threads = options.threads.max(1);
        Ok(LlamaScorer {
            format,
            options,
            model,
            context,
            canceller,
            pieces,
            end,
            not_text,
            batches: BatchRule::HERE,
            cached: Vec::new(),
            ended: false,
            rows: Vec::new(),
            plan,
            threads,
            timed: None,
        })
    }

    /// Times one pass over `request`, with nothing cached, on every thread
    /// count the scorer may use (after one pass on the configured count
    /// that pages the weights in), and starts on the fastest. Returns that
    /// pass's time. Without [`LlamaOptions::adapt_threads`] there is one
    /// count, the configured one.
    ///
    /// What this is for: the time a pass takes on this machine right now,
    /// which the host compares with the time a verification may take; and
    /// with adapted threads, the first choice of thread count and the times
    /// later passes are compared with.
    pub fn calibrate(&mut self, request: &ScoreRequest) -> Result<Duration, ScoreError> {
        // The plan is set aside, so that these passes run on the counts
        // given here and are not taken for ordinary ones.
        let plan = self.plan.take();
        let counts = plan
            .as_ref()
            .map_or_else(|| vec![self.options.threads], |plan| plan.counts().to_vec());
        let mut passes = Vec::new();
        let mut fastest = Duration::MAX;
        let mut outcome = Ok(());
        for (index, &threads) in std::iter::once(&counts[0]).chain(&counts).enumerate() {
            self.clear_cache();
            self.set_threads(threads);
            self.timed = Some(Vec::new());
            let started = Instant::now();
            let scored = self.score(request);
            let took = started.elapsed();
            let timed = self.timed.take().unwrap_or_default();
            if let Err(error) = scored {
                outcome = Err(error);
                break;
            }
            // The first pass reads the weights from the file.
            if index > 0 {
                passes.extend(
                    timed
                        .into_iter()
                        .map(|(tokens, took)| (threads, tokens, took)),
                );
                fastest = fastest.min(took);
            }
        }
        self.clear_cache();
        match plan {
            Some(plan) => {
                let plan = ThreadPlan::calibrated(plan.counts()[0], &passes);
                self.set_threads(plan.threads());
                self.plan = Some(plan);
            }
            None => self.set_threads(self.options.threads),
        }
        outcome.map(|()| fastest)
    }

    /// The thread count passes run on now.
    pub fn threads(&self) -> usize {
        self.threads
    }

    fn set_threads(&mut self, threads: usize) {
        let threads = threads.max(1);
        if threads != self.threads {
            self.context.set_threads(threads);
            self.threads = threads;
        }
    }

    pub fn options(&self) -> &LlamaOptions {
        &self.options
    }

    /// Forgets all cached state.
    pub fn clear_cache(&mut self) {
        self.forget_from(0);
    }

    /// Forgets the state of the tokens from `position` on.
    fn forget_from(&mut self, position: usize) {
        let short = self.ended && self.cached.len() < self.batches.min;
        // What is left of a request that was too short for a batch of the
        // usual size is not the beginning of a longer one.
        let keep = if short && position < self.cached.len() {
            0
        } else {
            position
        };
        self.cached.truncate(keep);
        self.rows.truncate(keep);
        self.ended = false;
    }

    /// The loaded model.
    pub fn model(&self) -> &Arc<Model> {
        &self.model
    }

    fn prompt_tokens(&self, left_context: &str, reading: &str) -> Vec<i32> {
        let context = tail_chars(left_context, self.options.left_context_chars);
        self.model.tokenize(&self.format.prompt(context, reading))
    }

    /// Makes `tokens` the cached sequence and makes sure the distributions
    /// after positions `need_from..tokens.len()` are available.
    fn ensure(&mut self, tokens: &[i32], need_from: usize) -> Result<Usage, ScoreError> {
        if tokens.is_empty() || tokens.len() > self.context.capacity() {
            return Err(ScoreError::TooLong);
        }
        let shared = self
            .cached
            .iter()
            .zip(tokens)
            .take_while(|(a, b)| a == b)
            .count();
        let cached = Cached {
            tokens: self.cached.len(),
            ended: self.ended,
        };
        let reusable = if self.options.reuse_cache {
            self.batches.reusable(cached, shared, tokens.len())
        } else {
            0
        };

        // Evaluate from the first position that is new or lacks a needed row.
        let first_missing =
            (need_from..tokens.len()).find(|&p| p >= reusable || self.rows[p].is_none());
        let from = match first_missing {
            Some(position) => position.min(reusable),
            None if reusable == tokens.len() => {
                self.forget_from(tokens.len());
                self.ended = true;
                return Ok(Usage {
                    evaluated: 0,
                    reused: tokens.len() as u32,
                    passes: 0,
                });
            }
            // Nothing needed, but the cache should still hold the sequence.
            None => reusable,
        };
        let pass = self.batches.pass(from, need_from, tokens.len());
        self.forget_from(pass.start);
        if let Some(threads) = self.plan.as_mut().map(ThreadPlan::choose) {
            self.set_threads(threads);
        }
        let evaluated = tokens.len() - pass.start;
        let began = Instant::now();
        let result = pass
            .ends
            .iter()
            .try_for_each(|&end| self.evaluate(tokens, end, pass.rows_from));
        let took = began.elapsed();
        if let (Some(timed), Ok(())) = (self.timed.as_mut(), &result) {
            timed.push((evaluated, took));
        }
        let outcome = match &result {
            Ok(()) => Some(Outcome::Finished),
            Err(EvalError::Cancelled) => Some(Outcome::Stopped),
            Err(_) => None,
        };
        if let (Some(plan), Some(outcome)) = (self.plan.as_mut(), outcome) {
            plan.record(evaluated, took, outcome, Instant::now());
        }
        match result {
            Ok(()) => {
                self.ended = true;
                Ok(Usage {
                    evaluated: evaluated as u32,
                    reused: pass.start as u32,
                    passes: 1,
                })
            }
            // What was cached before the batch that was stopped is still
            // there: the next request, which usually shares it, does not
            // evaluate it again.
            Err(EvalError::Cancelled) => Err(ScoreError::Cancelled),
            Err(error) => {
                self.clear_cache();
                Err(backend_error(&error))
            }
        }
    }

    /// Evaluates one batch: the tokens after the cached ones, up to `end`.
    /// Keeps the distributions after those from `rows_from` on.
    fn evaluate(&mut self, tokens: &[i32], end: usize, rows_from: usize) -> Result<(), EvalError> {
        let begin = self.cached.len();
        let first_row = rows_from.clamp(begin, end);
        let logits = self
            .context
            .eval(begin, &tokens[begin..end], first_row - begin)?;
        self.cached.extend_from_slice(&tokens[begin..end]);
        self.rows.resize(first_row, None);
        let vocab = self.model.vocab_size();
        self.rows
            .extend(logits.chunks_exact(vocab).map(|row| Some(log_softmax(row))));
        Ok(())
    }

    fn row(&self, position: usize) -> &[f32] {
        self.rows[position]
            .as_deref()
            .expect("`ensure` computed this row")
    }

    /// The most likely token that is text.
    fn best_text_token(&self, row: &[f32]) -> Option<i32> {
        let mut best = None;
        let mut best_value = f32::NEG_INFINITY;
        for (token, &value) in row.iter().enumerate() {
            if value > best_value && !self.not_text[token] {
                best_value = value;
                best = Some(token as i32);
            }
        }
        best
    }

    /// The distribution after the last of `tokens`, when the state of all
    /// before it is there: cached, or left by this function just before.
    ///
    /// The batch has one token, whatever [`BatchRule`] says, because that is
    /// several times faster than one of the usual size. The answer is still
    /// always the same: it is always computed this way. But the state it
    /// leaves is not what a usual batch leaves, so it is not kept.
    fn step(&mut self, tokens: &[i32], usage: &mut Usage) -> Result<Box<[f32]>, ScoreError> {
        let before = tokens.len() - 1;
        // The batch overwrites what is cached after `before`.
        if before < self.cached.len() {
            self.forget_from(before);
        }
        match self.context.eval(before, &tokens[before..], 0) {
            Ok(logits) => {
                usage.add(Usage {
                    evaluated: 1,
                    reused: before as u32,
                    passes: 1,
                });
                Ok(log_softmax(&logits))
            }
            Err(EvalError::Cancelled) => Err(ScoreError::Cancelled),
            Err(error) => {
                self.clear_cache();
                Err(backend_error(&error))
            }
        }
    }

    /// Extends `tokens + [first]` greedily until the bytes after `partial`
    /// form whole characters. Returns the completed bytes. The state of
    /// `tokens` is cached.
    fn complete_character(
        &mut self,
        tokens: &[i32],
        first: i32,
        mut partial: Vec<u8>,
        usage: &mut Usage,
    ) -> Result<Option<String>, ScoreError> {
        let mut sequence = tokens.to_vec();
        sequence.push(first);
        for _ in 0..MAX_COMPLETION_TOKENS {
            let row = self.step(&sequence, usage)?;
            let Some(next) = self.best_text_token(&row) else {
                return Ok(None);
            };
            partial.extend_from_slice(&self.pieces[next as usize]);
            sequence.push(next);
            match String::from_utf8(partial) {
                Ok(text) => return Ok(Some(text)),
                Err(error) => partial = error.into_bytes(),
            }
        }
        Ok(None)
    }
}

fn backend_error(error: &EvalError) -> ScoreError {
    match error {
        EvalError::NoRoom => ScoreError::TooLong,
        _ => ScoreError::Backend("evaluation failed".to_string()),
    }
}

fn log_softmax(logits: &[f32]) -> Box<[f32]> {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = logits.iter().map(|&x| (x - max).exp()).sum();
    let log_sum = max + sum.ln();
    logits.iter().map(|&x| x - log_sum).collect()
}

/// A disagreement found during the walk, before partial characters are
/// completed.
struct Pending {
    /// Index into the draft's tokens.
    index: usize,
    at: usize,
    token: i32,
    bytes: Vec<u8>,
    margin: f32,
}

impl Scorer for LlamaScorer {
    fn score(&mut self, request: &ScoreRequest) -> Result<Score, ScoreError> {
        let mut tokens = self.prompt_tokens(&request.left_context, &request.reading);
        let start = tokens.len();
        if start == 0 {
            return Err(ScoreError::Backend("empty prompt".to_string()));
        }
        // The draft as the model sees it, and where each of its characters
        // starts in the draft as given: (offset in `view`, offset in draft).
        let mut view = String::with_capacity(request.draft.len());
        let mut starts = Vec::with_capacity(request.draft.len() / 3 + 1);
        for (at, c) in request.draft.char_indices() {
            if let Some(shown) = self.format.model_char(c) {
                starts.push((view.len(), at));
                view.push(shown);
            }
        }
        let draft = self.model.tokenize(&view);
        tokens.extend_from_slice(&draft);
        let mut usage = self.ensure(&tokens, start - 1)?;

        let mut pending = Vec::new();
        let mut log_prob = 0.0f32;
        let mut offset = 0usize;
        // Start of the character the current token belongs to.
        let mut char_start = 0usize;
        let text = view.as_bytes();
        for (index, &token) in draft.iter().enumerate() {
            if view.is_char_boundary(offset) {
                char_start = offset;
            }
            let row = self.row(start - 1 + index);
            log_prob += row[token as usize];
            if let Some(best) = self.best_text_token(row)
                && best != token
            {
                // What the draft has of this character so far, then the
                // model's token.
                let mut bytes = text[char_start..offset.min(text.len())].to_vec();
                bytes.extend_from_slice(&self.pieces[best as usize]);
                pending.push(Pending {
                    index,
                    at: char_start,
                    token: best,
                    bytes,
                    margin: row[best as usize] - row[token as usize],
                });
            }
            offset += self.pieces[token as usize].len();
        }

        if offset != text.len() {
            // Offsets into the draft would be wrong.
            return Err(ScoreError::Backend(
                "the draft does not survive tokenization".to_string(),
            ));
        }

        // One report per character.
        pending.dedup_by_key(|item| item.at);
        let mut disagreements = Vec::with_capacity(pending.len());
        // From the last to the first: completing a character overwrites the
        // cached state of the draft after it, which those before it do not
        // need.
        for item in pending.into_iter().rev() {
            let proposal = match String::from_utf8(item.bytes) {
                Ok(text) => Some(text),
                Err(error) => self.complete_character(
                    &tokens[..start + item.index],
                    item.token,
                    error.into_bytes(),
                    &mut usage,
                )?,
            };
            if let Some(proposal) = proposal
                && !proposal.is_empty()
            {
                // Back to an offset in the draft as it was given.
                let at = match starts.binary_search_by_key(&item.at, |&(shown, _)| shown) {
                    Ok(index) => starts[index].1,
                    Err(_) => continue,
                };
                disagreements.push(Disagreement {
                    at,
                    proposal,
                    margin: item.margin,
                });
            }
        }
        disagreements.reverse();
        Ok(Score {
            disagreements,
            log_prob,
            usage,
        })
    }

    fn complete(&mut self, request: &CompleteRequest) -> Result<Completion, ScoreError> {
        let mut tokens = self.prompt_tokens(&request.left_context, &request.reading);
        tokens.extend(
            self.model
                .tokenize(&self.format.model_text(&request.prefix)),
        );
        let mut usage = self.ensure(&tokens, tokens.len().saturating_sub(1))?;
        let mut row: Box<[f32]> = self.row(tokens.len() - 1).into();
        let mut bytes: Vec<u8> = Vec::new();
        let mut finished = false;
        // A character is at most a few tokens.
        for _ in 0..request.max_chars.saturating_mul(MAX_COMPLETION_TOKENS) {
            let best_text = self.best_text_token(&row);
            let end_wins = match (self.end, best_text) {
                (Some(end), Some(best)) => row[end as usize] >= row[best as usize],
                (_, None) => true,
                (None, Some(_)) => false,
            };
            if end_wins {
                finished = true;
                break;
            }
            let best = best_text.expect("checked above");
            bytes.extend_from_slice(&self.pieces[best as usize]);
            tokens.push(best);
            if let Ok(text) = std::str::from_utf8(&bytes)
                && text.chars().count() >= request.max_chars
            {
                break;
            }
            row = self.step(&tokens, &mut usage)?;
        }
        // Drop a trailing partial character.
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => {
                let valid = error.utf8_error().valid_up_to();
                let mut bytes = error.into_bytes();
                bytes.truncate(valid);
                String::from_utf8(bytes).expect("valid prefix")
            }
        };
        Ok(Completion {
            text,
            finished,
            usage,
        })
    }

    fn canceller(&self) -> Canceller {
        self.canceller.clone()
    }

    fn set_cache_reuse(&mut self, reuse: bool) {
        self.options.reuse_cache = reuse;
        if !reuse {
            self.clear_cache();
        }
    }
}
