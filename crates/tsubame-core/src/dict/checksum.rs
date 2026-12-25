//! The two checksums of a compiled dictionary. They find damage (a copy cut
//! short, a bad disk); they are no protection against somebody who writes
//! the file, who can write them too.
//!
//! [`fnv1a64`] goes through the file byte by byte, each step waiting for the
//! one before it: about 1 GB/s, however wide the processor. The engine host
//! waits for the checksum before it converts, so files also have
//! [`file_checksum`], which takes 32 bytes a step in four chains that do not
//! wait for each other.
//!
//! What it finds: every step is a bijection of the chain's state for a given
//! word, and of the word for a given state, and so is every step that joins
//! the chains. So two files of one length that differ within a single 8-byte
//! word (counted from the start of the header, or of what follows it) never
//! have the same checksum: every flipped bit and every wrong byte is found
//! for certain. Damage in more places than one, blocks that changed places
//! and other lengths are missed about as often as two random 64-bit numbers
//! are equal.
//!
//! Words are read as little-endian and all arithmetic is on `u64`, so the
//! value is the same on every platform.

/// Odd, so that multiplying by them can be undone: the first two primes of
/// xxHash64, whose round [`step`] is.
const FIRST: u64 = 0x9e37_79b1_85eb_ca87;
const SECOND: u64 = 0xc2b2_ae3d_27d4_eb4f;

/// Where the chains start: apart from each other, so that a word counts
/// differently in each, and not at 0, which words of 0 would not change.
const CHAINS: [u64; 4] = [
    0x243f_6a88_85a3_08d3,
    0x1319_8a2e_0370_7344,
    0xa409_3822_299f_31d0,
    0x082e_fa98_ec4e_6c89,
];

const WORD: usize = size_of::<u64>();
const STRIPE: usize = WORD * CHAINS.len();

/// FNV-1a 64-bit hash, used as a corruption check (not a security feature).
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The checksum of a file with `header` (without the field that this
/// checksum is stored in) and `body`.
pub(crate) fn file_checksum(header: &[u8], body: &[u8]) -> u64 {
    chained(chained(0, header), body)
}

/// The checksum of `bytes`, going on from `before`.
fn chained(before: u64, bytes: &[u8]) -> u64 {
    let mut chains = CHAINS;
    let (stripes, rest) = bytes.as_chunks::<STRIPE>();
    for stripe in stripes {
        take(&mut chains, stripe);
    }
    if !rest.is_empty() {
        // Zeros fill the last stripe up; the length says how many.
        let mut last = [0; STRIPE];
        last[..rest.len()].copy_from_slice(rest);
        take(&mut chains, &last);
    }
    chains
        .into_iter()
        .fold(step(before, bytes.len() as u64), step)
}

/// Takes one stripe, a word for each chain.
#[inline(always)]
fn take(chains: &mut [u64; 4], stripe: &[u8; STRIPE]) {
    let (words, _) = stripe.as_chunks::<WORD>();
    for (chain, &word) in chains.iter_mut().zip(words) {
        *chain = step(*chain, u64::from_le_bytes(word));
    }
}

/// The state after `word`. The rotation brings the high bits, which a
/// multiplication does not spread, down to where the next one does.
#[inline(always)]
fn step(state: u64, word: u64) -> u64 {
    state
        .wrapping_add(word.wrapping_mul(SECOND))
        .rotate_left(31)
        .wrapping_mul(FIRST)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes without a pattern that a checksum could trip over.
    fn sample(len: usize) -> Vec<u8> {
        let mut state = 1u32;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8
            })
            .collect()
    }

    fn of(bytes: &[u8]) -> u64 {
        chained(0, bytes)
    }

    #[test]
    fn values_are_the_same_on_every_platform() {
        // Computed by a second implementation, in Python, written from the
        // description above. A change of any of them is a change of the file
        // format: files that are already built would be refused.
        for (len, expected) in [
            (0, 0xa3ab_1042_ac02_d9c9_u64),
            (1, 0x2a38_e2db_a07f_1c5e),
            (8, 0xacd6_96a6_3999_b244),
            (31, 0x5c17_158c_c2d0_25bb),
            (32, 0x86a3_9296_422d_b791),
            (33, 0x0da6_f170_5541_6744),
            (100, 0x34a6_57ef_84d0_5386),
            (4096, 0xac7b_18fe_6df4_8e7e),
        ] {
            assert_eq!(of(&sample(len)), expected, "{len} bytes");
        }
        let file = sample(96);
        assert_eq!(
            file_checksum(&file[..56], &file[56..]),
            0x167d_09ec_b1c4_f039
        );
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn every_damaged_word_is_found() {
        // Every bit, at every length up to three stripes: whole stripes, the
        // one that is filled up, and none.
        for len in 1..=3 * STRIPE {
            let good = sample(len);
            let expected = of(&good);
            for bit in 0..len * 8 {
                let mut damaged = good.clone();
                damaged[bit / 8] ^= 1 << (bit % 8);
                assert_ne!(of(&damaged), expected, "bit {bit} of {len} bytes");
            }
        }
        // Whole words: zeros, ones, the next value, the same word rotated.
        let good = sample(1024);
        let expected = of(&good);
        for at in (0..good.len()).step_by(WORD) {
            let word = u64::from_le_bytes(good[at..at + WORD].try_into().unwrap());
            for other in [0, u64::MAX, word + 1, word.rotate_left(8)] {
                let mut damaged = good.clone();
                damaged[at..at + WORD].copy_from_slice(&other.to_le_bytes());
                assert_ne!(of(&damaged), expected, "word at {at}: {other:x}");
            }
        }
    }

    #[test]
    fn two_flipped_bits_do_not_hide_each_other() {
        // In the same stripe, in neighbouring ones, and in the same chain:
        // every pair of bits of four stripes.
        let good = sample(4 * STRIPE);
        let expected = of(&good);
        let bits = good.len() * 8;
        let mut damaged = good.clone();
        for first in 0..bits {
            damaged[first / 8] ^= 1 << (first % 8);
            for second in first + 1..bits {
                damaged[second / 8] ^= 1 << (second % 8);
                assert_ne!(of(&damaged), expected, "bits {first} and {second}");
                damaged[second / 8] ^= 1 << (second % 8);
            }
            damaged[first / 8] ^= 1 << (first % 8);
        }
    }

    #[test]
    fn blocks_that_changed_places_are_found() {
        let good = sample(64 * 1024);
        let expected = of(&good);
        for block in [1, WORD, STRIPE, 512, 4096] {
            let blocks = good.len() / block;
            for (a, b) in [(0, 1), (0, blocks - 1), (blocks / 3, blocks / 2)] {
                let mut damaged = good.clone();
                for i in 0..block {
                    damaged.swap(a * block + i, b * block + i);
                }
                assert_ne!(damaged, good);
                assert_ne!(of(&damaged), expected, "blocks of {block}: {a} and {b}");
            }
            // Lost, and written twice.
            let mut damaged = good.clone();
            damaged.copy_within(block..2 * block, 0);
            assert_ne!(of(&damaged), expected, "block of {block} written twice");
            damaged[..block].fill(0);
            assert_ne!(of(&damaged), expected, "block of {block} not written");
        }
    }

    #[test]
    fn other_lengths_are_found() {
        // Zeros too, which look like what fills the last stripe up.
        for good in [sample(200), vec![0; 200]] {
            let mut seen = std::collections::HashSet::new();
            for len in 0..=good.len() {
                assert!(seen.insert(of(&good[..len])), "{len} bytes");
            }
        }
    }

    #[test]
    fn what_is_in_the_header_is_not_the_same_in_the_body() {
        let bytes = sample(96);
        let expected = file_checksum(&bytes[..56], &bytes[56..]);
        assert_ne!(file_checksum(&bytes[..48], &bytes[48..]), expected);
        assert_ne!(file_checksum(&bytes[56..], &bytes[..56]), expected);
        for at in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0x80;
            assert_ne!(file_checksum(&damaged[..56], &damaged[56..]), expected);
        }
    }
}
