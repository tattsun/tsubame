//! Statistics for the accuracy benchmark: confidence intervals and a paired
//! test.
//!
//! Small enough to keep here rather than pull in a statistics crate. Nothing
//! in this module is random from the caller's point of view: the bootstrap
//! uses a fixed seed, so the same results always print the same interval.

/// z for a two-sided 95% interval.
const Z95: f64 = 1.959_963_984_540_054;

/// Wilson score interval (95%) for `successes` out of `n`, as fractions.
///
/// Unlike the textbook `p ± 1.96 sqrt(p(1-p)/n)` it stays inside `0..=1` and
/// behaves for small `n` and for proportions near 0 or 1, which the
/// per-category rows need.
pub fn wilson(successes: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let n = n as f64;
    let p = successes as f64 / n;
    let z2 = Z95 * Z95;
    let denominator = 1.0 + z2 / n;
    let centre = (p + z2 / (2.0 * n)) / denominator;
    let half = Z95 * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / denominator;
    // The ends are exact, not a rounding error away from it.
    let lo = if successes == 0 {
        0.0
    } else {
        (centre - half).max(0.0)
    };
    let hi = if successes as f64 == n {
        1.0
    } else {
        (centre + half).min(1.0)
    };
    (lo, hi)
}

/// SplitMix64: a tiny deterministic generator, enough for resampling.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A value in `0..bound` (`bound` must not be zero).
    pub fn below(&mut self, bound: usize) -> usize {
        // The bias of the multiply-shift reduction is far below anything a
        // few thousand resamples could show.
        ((u128::from(self.next_u64()) * bound as u128) >> 64) as usize
    }
}

/// Number of bootstrap resamples; the interval's own noise is then well below
/// the first decimal that is printed.
pub const BOOTSTRAP_ROUNDS: usize = 4000;
const BOOTSTRAP_SEED: u64 = 0x0074_7375_6261_6d65;

/// Percentile-bootstrap 95% interval of `sum(numerator) / sum(denominator)`,
/// resampling whole clusters with replacement.
///
/// Each element is one cluster's `(numerator, denominator)`: for accuracy,
/// the correct and total items of one author or document. Sentences by the
/// same person share vocabulary and style, so they are not independent
/// trials; resampling clusters instead of items gives an interval that
/// reflects that. Returns `None` with fewer than two clusters.
pub fn cluster_bootstrap(clusters: &[(f64, f64)]) -> Option<(f64, f64)> {
    if clusters.len() < 2 {
        return None;
    }
    let mut rng = Rng::new(BOOTSTRAP_SEED);
    let mut ratios = Vec::with_capacity(BOOTSTRAP_ROUNDS);
    for _ in 0..BOOTSTRAP_ROUNDS {
        let (mut numerator, mut denominator) = (0.0, 0.0);
        for _ in 0..clusters.len() {
            let (n, d) = clusters[rng.below(clusters.len())];
            numerator += n;
            denominator += d;
        }
        if denominator > 0.0 {
            ratios.push(numerator / denominator);
        }
    }
    if ratios.is_empty() {
        return None;
    }
    ratios.sort_by(f64::total_cmp);
    let at = |q: f64| ratios[((ratios.len() - 1) as f64 * q).round() as usize];
    Some((at(0.025), at(0.975)))
}

/// Two-sided exact sign test: the probability, if a change were equally
/// likely to fix an item as to break one, of a split at least as uneven as
/// `wins` against `losses`.
///
/// This is McNemar's exact test for two runs over the same items. Items that
/// both runs get right or both get wrong carry no information and are not
/// counted, which is why a paired comparison detects much smaller differences
/// than comparing two confidence intervals.
pub fn sign_test(wins: usize, losses: usize) -> f64 {
    let n = wins + losses;
    if n == 0 {
        return 1.0;
    }
    // ln C(n, k), built up term by term.
    let mut ln_choose = vec![0.0f64; n + 1];
    for k in 1..=n {
        ln_choose[k] = ln_choose[k - 1] + ((n - k + 1) as f64).ln() - (k as f64).ln();
    }
    let ln_half_n = n as f64 * 0.5f64.ln();
    let tail: f64 = (0..=wins.min(losses))
        .map(|k| (ln_choose[k] + ln_half_n).exp())
        .sum();
    (2.0 * tail).min(1.0)
}

/// FNV-1a 64-bit hash. Used to recognise a derived evaluation set, not as a
/// security feature: the downloads themselves are checked with SHA-256 by
/// `scripts/fetch-data.sh`.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 5e-4
    }

    #[test]
    fn wilson_matches_reference_values() {
        // The closed form, evaluated separately by hand.
        let (lo, hi) = wilson(108, 200);
        assert!(close(lo, 0.4708) && close(hi, 0.6077), "{lo} {hi}");
        let (lo, hi) = wilson(0, 10);
        assert!(lo == 0.0 && close(hi, 0.2775), "{lo} {hi}");
        let (lo, hi) = wilson(10, 10);
        assert!(close(lo, 0.7225) && hi == 1.0, "{lo} {hi}");
        assert_eq!(wilson(0, 0), (0.0, 1.0));
        // More data, narrower interval.
        let (lo, hi) = wilson(1080, 2000);
        assert!(hi - lo < 0.045);
    }

    #[test]
    fn rng_is_deterministic_and_in_range() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        let mut seen = [false; 5];
        for _ in 0..200 {
            let value = a.below(5);
            assert_eq!(value, b.below(5));
            seen[value] = true;
        }
        assert!(seen.iter().all(|&s| s));
        // First output of SplitMix64 seeded with 0, from the reference
        // implementation.
        assert_eq!(Rng::new(0).next_u64(), 0xe220_a839_7b1d_cdaf);
    }

    #[test]
    fn bootstrap_reflects_clustering() {
        // 20 clusters of 50 items at 50%: either every cluster is half right,
        // or half the clusters are entirely right.
        let even: Vec<(f64, f64)> = (0..20).map(|_| (25.0, 50.0)).collect();
        let lumpy: Vec<(f64, f64)> = (0..20)
            .map(|i| (if i % 2 == 0 { 50.0 } else { 0.0 }, 50.0))
            .collect();
        let (lo, hi) = cluster_bootstrap(&even).unwrap();
        assert!(close(lo, 0.5) && close(hi, 0.5));
        let (lo, hi) = cluster_bootstrap(&lumpy).unwrap();
        assert!(lo < 0.32 && hi > 0.68, "{lo} {hi}");
        // Much wider than treating the 1000 items as independent.
        let (wlo, whi) = wilson(500, 1000);
        assert!(hi - lo > 3.0 * (whi - wlo));
        // Same input, same interval.
        assert_eq!(cluster_bootstrap(&lumpy), cluster_bootstrap(&lumpy));
        assert_eq!(cluster_bootstrap(&[(1.0, 2.0)]), None);
    }

    #[test]
    fn sign_test_matches_binomial_tails() {
        assert_eq!(sign_test(0, 0), 1.0);
        assert_eq!(sign_test(5, 5), 1.0);
        // 2 * P(X <= 1), X ~ Binomial(10, 1/2) = 2 * 11 / 1024.
        assert!(close(sign_test(9, 1), 22.0 / 1024.0));
        assert!(close(sign_test(1, 9), 22.0 / 1024.0));
        // 2 * P(X = 0) for n = 6.
        assert!(close(sign_test(6, 0), 2.0 / 64.0));
        // Large counts neither overflow nor underflow to nonsense.
        let p = sign_test(1200, 1000);
        assert!(p > 0.0 && p < 1e-3, "{p}");
        assert!(sign_test(1010, 1000) > 0.8);
    }

    #[test]
    fn fnv_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
