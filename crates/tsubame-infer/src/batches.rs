//! Which tokens a forward pass evaluates, and in batches of how many.
//!
//! llama.cpp has several kernels for the same operation and picks one by the
//! number of tokens in the batch. They compute the same sums in different
//! orders, so the last bits of the result differ, and the layers after them
//! make more of the difference: up to a few per cent of a margin. A prefix
//! that was cached by an earlier request was computed in another batch than
//! it would have been in a pass over everything, so without care the answer
//! to a request would depend on the requests before it, and with it, now and
//! then, a conversion on what was typed before.
//!
//! [`BatchRule`] is the care: every batch whose state the scorer keeps has a
//! size for which llama.cpp picks the same kernels. Then a token's cached
//! state depends on the tokens up to it and on nothing else, and an answer
//! is the same bits whatever is cached.
//!
//! The sizes are those of the pinned llama.cpp, not something it promises.
//! The tests `batches_within_the_rule_agree_to_the_bit` and
//! `batches_outside_the_rule_do_not` (`llama_tests.rs`) fail when another
//! version picks its kernels at other sizes.

/// The batch sizes for which llama.cpp picks the same kernels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BatchRule {
    /// The fewest tokens of a batch, and the fewest tokens of it whose
    /// distributions are asked for (the last layer computes only those).
    /// Only a request that is itself shorter gets a smaller batch.
    pub min: usize,
    /// The most tokens of a batch.
    pub max: usize,
    /// Batches start, and the tokens whose distributions are asked for
    /// begin, at multiples of this.
    pub step: usize,
    /// How many tokens go into a batch that others follow in the same pass;
    /// a multiple of `step`, and at least `min` below `max`.
    pub cut: usize,
}

impl BatchRule {
    /// Any batch at all: each request is evaluated from the first token that
    /// is not cached, in one batch.
    pub const ANY: BatchRule = BatchRule {
        min: 1,
        max: usize::MAX,
        step: 1,
        cut: usize::MAX,
    };

    /// x86-64: matrices with quantized weights are multiplied tile by tile
    /// from 8 rows on (`ggml_tiled_min_batch` in ggml-cpu/tiled/tiled.cpp),
    /// and attention is computed tile by tile from 64 on (`GGML_FA_TILE_Q`
    /// in ggml-cpu/common.h). A tile is 16 rows and costs nearly the same
    /// when it is not full, so longer passes are cut at a multiple of 16.
    pub const X86_64: BatchRule = BatchRule {
        min: 8,
        max: 63,
        step: 1,
        cut: 48,
    };

    /// AArch64: matrices with quantized weights are multiplied four rows at
    /// a time and what is left over row by row (`forward_mul_mat_one_chunk`
    /// in ggml-cpu/repack.cpp); attention as on x86-64. So only the last
    /// one to three tokens of a request are computed row by row, and they
    /// are computed again when a longer request goes on from them.
    pub const AARCH64: BatchRule = BatchRule {
        min: 1,
        max: 63,
        step: 4,
        cut: 48,
    };

    /// The rule for the processor this is built for.
    pub const HERE: BatchRule = if cfg!(target_arch = "x86_64") {
        BatchRule::X86_64
    } else if cfg!(target_arch = "aarch64") {
        BatchRule::AARCH64
    } else {
        BatchRule::ANY
    };

    /// How many of the cached tokens a request may build on. `shared` of
    /// them are the request's first ones; the request has `tokens`.
    pub fn reusable(&self, cached: Cached, shared: usize, tokens: usize) -> usize {
        let ended = cached.ended.then_some(cached.tokens);
        if shared == tokens && ended == Some(tokens) {
            // The same request.
            tokens
        } else if tokens < self.min || ended.is_some_and(|ended| ended < self.min) {
            // One of the two is too short for a batch of the usual size.
            0
        } else {
            shared / self.step * self.step
        }
    }

    /// The pass over a request of `tokens` tokens (at least one) that has to
    /// begin at `from` or earlier and has to give the distributions after
    /// the tokens from `need` on.
    pub fn pass(&self, from: usize, need: usize, tokens: usize) -> Pass {
        let down = |position: usize| position / self.step * self.step;
        if tokens < self.min {
            return Pass {
                start: 0,
                ends: vec![tokens],
                rows_from: 0,
            };
        }
        let start = down(from.min(tokens - self.min));
        let mut ends = Vec::new();
        let mut at = start;
        while tokens - at > self.max {
            at += self.cut;
            ends.push(at);
        }
        ends.push(tokens);
        // The batch with the first distribution that is needed gives at
        // least `min` of them.
        let need = need.clamp(start, tokens - 1);
        let (mut begin, mut end) = (start, tokens);
        for &next in &ends {
            if need < next {
                end = next;
                break;
            }
            begin = next;
        }
        Pass {
            start,
            ends,
            rows_from: down(need.min(end - self.min)).max(begin),
        }
    }
}

/// What is in the key-value cache, as far as [`BatchRule::reusable`] needs
/// to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cached {
    pub tokens: usize,
    /// They are all the tokens of one request. Not so after a pass that was
    /// stopped: what it leaves is the beginning of longer ones.
    pub ended: bool,
}

/// One forward pass, in one batch or several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pass {
    /// The first token to evaluate; those before it are cached.
    pub start: usize,
    /// Where each batch ends; the last one at the request's last token.
    pub ends: Vec<usize>,
    /// The first token whose distribution is asked for, and with it those
    /// of all after it.
    pub rows_from: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: [BatchRule; 3] = [BatchRule::ANY, BatchRule::X86_64, BatchRule::AARCH64];

    #[test]
    fn every_batch_of_every_pass_follows_the_rule() {
        for rule in RULES {
            for tokens in 1..=260 {
                for from in 0..=tokens {
                    for need in (0..tokens).step_by(3).chain([tokens - 1]) {
                        let pass = rule.pass(from, need, tokens);
                        let what = format!("{rule:?} {from} {need} {tokens}: {pass:?}");
                        assert!(pass.start <= from && pass.start < tokens, "{what}");
                        assert!(pass.rows_from <= need.max(pass.start), "{what}");
                        assert!(pass.rows_from >= pass.start, "{what}");
                        assert_eq!(pass.ends.last(), Some(&tokens), "{what}");
                        if tokens < rule.min {
                            // Always the same pass.
                            assert_eq!((pass.start, pass.rows_from), (0, 0), "{what}");
                            assert_eq!(pass.ends.len(), 1, "{what}");
                            continue;
                        }
                        assert_eq!(pass.rows_from % rule.step, 0, "{what}");
                        let mut begin = pass.start;
                        for &end in &pass.ends {
                            assert_eq!(begin % rule.step, 0, "{what}");
                            assert!((rule.min..=rule.max).contains(&(end - begin)), "{what}");
                            // Distributions are asked for of none of a
                            // batch's tokens, or of enough.
                            let rows = end - pass.rows_from.clamp(begin, end);
                            assert!(rows == 0 || rows >= rule.min, "{what}");
                            begin = end;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_pass_begins_where_the_cache_ends_if_that_leaves_enough_tokens() {
        let pass = |from, need, tokens| BatchRule::X86_64.pass(from, need, tokens);
        assert_eq!(
            pass(20, 30, 40),
            Pass {
                start: 20,
                ends: vec![40],
                rows_from: 30
            }
        );
        // Three new tokens: five cached ones are evaluated again.
        assert_eq!(
            pass(37, 37, 40),
            Pass {
                start: 32,
                ends: vec![40],
                rows_from: 32
            }
        );
        // Too long for one batch.
        assert_eq!(
            pass(0, 60, 100),
            Pass {
                start: 0,
                ends: vec![48, 100],
                rows_from: 60
            }
        );
        // The first distribution needed is near the end of a batch.
        assert_eq!(pass(0, 45, 100).rows_from, 40);
    }

    #[test]
    fn without_a_rule_a_pass_is_what_is_not_cached() {
        for (from, need, tokens) in [(20, 30, 40), (37, 37, 40), (0, 60, 100), (0, 2, 3)] {
            assert_eq!(
                BatchRule::ANY.pass(from, need, tokens),
                Pass {
                    start: from,
                    ends: vec![tokens],
                    rows_from: need
                }
            );
            let cached = Cached {
                tokens: 50,
                ended: true,
            };
            assert_eq!(BatchRule::ANY.reusable(cached, from, tokens), from);
        }
    }

    #[test]
    fn cached_tokens_are_reused_only_where_a_batch_of_the_request_would_end() {
        let ended = |tokens| Cached {
            tokens,
            ended: true,
        };
        let stopped = |tokens| Cached {
            tokens,
            ended: false,
        };
        let x86 = BatchRule::X86_64;
        assert_eq!(x86.reusable(ended(40), 33, 45), 33);
        assert_eq!(x86.reusable(ended(40), 30, 30), 30);
        // Too short for a batch: only for the very same request, and for no
        // longer one.
        assert_eq!(x86.reusable(ended(5), 5, 5), 5);
        assert_eq!(x86.reusable(ended(5), 5, 20), 0);
        assert_eq!(x86.reusable(ended(20), 5, 5), 0);
        // The beginning of a stopped pass is short, but was not computed as
        // a short request.
        assert_eq!(x86.reusable(stopped(5), 5, 20), 5);
        assert_eq!(x86.reusable(stopped(5), 5, 5), 0);
        // Four by four: the last tokens of a request are computed one by
        // one, in the middle of a longer one they are not.
        let arm = BatchRule::AARCH64;
        assert_eq!(arm.reusable(ended(42), 42, 42), 42);
        assert_eq!(arm.reusable(ended(42), 42, 50), 40);
        assert_eq!(arm.reusable(ended(50), 42, 42), 40);
        assert_eq!(arm.reusable(ended(50), 40, 40), 40);
    }
}
