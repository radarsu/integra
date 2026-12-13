//! Stable ordering of compact (key, index) pairs, greatest key first, with retained scratch
//! storage. See `bench/optimizations/sorting.md` for the candidates measured against it.

use std::mem::{MaybeUninit, swap};

/// Up to this many keys insertion sort wins: few moves, and no setup.
const TINY: usize = 20;
/// Up to this many keys no block of sixteen neighbours fits after the first pair. In WASM such a
/// list goes straight to insertion, which V8 runs faster than the scan and an insertion after it;
/// natively the scan's loop is the faster on ordered lists.
const SCALAR: usize = 17;
/// Up to this many keys a comparison sort of packed words beats the radix passes' fixed costs on
/// every distribution (the crossover lies between 224 and 256 keys on both targets). Past it the
/// radix is the faster on keys of both signs and the packed words on spread positive depths, the
/// radix ahead of every competitor on both.
const SMALL: usize = 240;
/// The most keys `small` packs (its stack buffer): the spread keys `frequent` sets aside sort
/// faster packed up to here.
const PACKED: usize = 384;
/// From this many keys a radix digit is up to 11 bits wide (three passes cover any key), below
/// it 8 (the histograms' prefix sums cost less than the pass they save).
const WIDE: usize = 2048;
/// Above this many keys a list with few distinct keys is counted instead (`few`).
const FEW: usize = 128;
/// How many neighbours, at the end of the list, the radix sort counts descents among first.
const PROBE: usize = 256;

/// Sort greatest float first, preserving insertion order for equal keys, in `f32::total_cmp`
/// order (signed zeros and NaNs ordered). Allocates nothing once `keys` and `scratch` are warm.
///
/// Every key becomes an unsigned word whose ascending order is that order (Herf's float flip,
/// inverted: <https://stereopsis.com/radix.html>). The leading run is found first, sixteen
/// neighbours at a time in vector registers: ordered lists end there, and so do reversed ones,
/// turned round. Tiny lists are finished by insertion from the run's end (in WASM, lists too short
/// for a block of the scan, `SCALAR`, by insertion alone). Above `FEW` keys a list
/// of at most `DISTINCT` distinct keys is counted (two passes). Up to `SMALL` keys the key packed
/// above the index sorts as one integer when the indices rise in list order, as every caller
/// pushes them, so the packed words are distinct and their order is the stable one. Larger lists
/// take an LSD radix sort, four 8-bit digits or, from `WIDE` keys, three 11-bit ones, skipping
/// the digits all keys share, each digit's pass a loop of its own, moving each pair as one 8-byte
/// word, the key flipped while it is first scattered and back (the same flip) while it is last
/// scattered; below `APART` keys its second list starts 2 KiB from the keys modulo 4 KiB, so up to
/// 256 keys the two lists share no page offsets (`apart`). A list with few descents among its last
/// `PROBE` neighbours (counted in vector registers; last frame's order, keyed again) is finished by
/// insertion while that stays cheap.
#[inline]
pub(crate) fn stable_descending(keys: &mut Vec<(f32, u32)>, scratch: &mut Vec<(f32, u32)>) {
    if cfg!(target_arch = "wasm32") && keys.len() <= SCALAR {
        insert_from::<true>(keys, 1);
        return;
    }
    let ordered = ordered_prefix(keys);
    if ordered == keys.len() {
    } else if keys.len() <= TINY {
        insert_from::<false>(keys, ordered);
    } else {
        sort_from(keys, scratch, ordered);
    }
}

/// The rest of `stable_descending`, out of line so the ordered case stays a lean loop.
#[inline(never)]
fn sort_from(keys: &mut Vec<(f32, u32)>, scratch: &mut Vec<(f32, u32)>, ordered: usize) {
    let n = keys.len();
    // A reversed prefix is turned round only when that finishes the list: the packed sort needs the
    // indices rising.
    if let Some((reversed, ties)) = reversed_run(keys, ordered)
        && reversed == n
    {
        keys.reverse();
        if let Some((first, last)) = ties {
            restore_ties(&mut keys[n - 1 - last..n - first]);
        }
        return;
    }
    if n > FEW && counted(keys, scratch) {
    } else if nearly(keys) && insertion(keys, 2 * n) {
    } else if n <= SMALL {
        small(keys);
    } else if n < APART {
        let skew = apart(keys, scratch);
        let tmp = &mut scratch[skew..skew + n];
        if radix::<256, 4>(keys, tmp) {
            keys.copy_from_slice(tmp);
        }
    } else {
        scratch.resize(n, (0.0, 0));
        if (n < WIDE && radix::<256, 4>(keys, scratch)) || (n >= WIDE && radix::<2048, 3>(keys, scratch)) {
            swap(keys, scratch);
        }
    }
}

/// Below this many keys (4 KiB of pairs) the radix places its second list itself (`apart`).
const APART: usize = 512;

/// Where in `scratch` (grown to `keys.len() + APART` pairs) the radix's second list starts: the
/// slot 2 KiB past the keys modulo 4 KiB, so the two lists share no page offsets up to 256 keys
/// and only `16n - 4096` bytes at their ends beyond. A pass's loads that match older stores to the
/// other list in their low 12 address bits wait on them, and on some pairs of physical pages (5–9%
/// of placements) that wait costs 35–45 cycles a key: 2.8× the sort on the Core Ultra 9 275HX and
/// the i9-11900H alike, for as long as the lists keep their pages. Two allocations of 4 KiB side by
/// side start 16 bytes apart modulo 4 KiB, so the list's speed was a draw of the pages. See
/// `bench/optimizations/sorting.md`.
fn apart(keys: &[(f32, u32)], scratch: &mut Vec<(f32, u32)>) -> usize {
    scratch.resize(keys.len() + APART, (0.0, 0));
    let gap = (keys.as_ptr() as usize + 2048).wrapping_sub(scratch.as_ptr() as usize) % 4096;
    gap / size_of::<(f32, u32)>()
}

/// An unsigned word whose ascending order is the descending `total_cmp` order of `value`: the bits
/// of a key with its sign bit clear with every other bit flipped, those of a negative key as they
/// are. The sign bit is kept, so the same three operations turn a word back into its key
/// (`from_order`).
#[inline(always)]
fn order(value: f32) -> u32 {
    flip(value.to_bits())
}

#[inline(always)]
fn from_order(word: u32) -> f32 {
    f32::from_bits(flip(word))
}

/// Every bit but the sign flipped when the sign bit is clear: its own inverse.
#[inline(always)]
fn flip(bits: u32) -> u32 {
    bits ^ ((((bits as i32 >> 31) as u32) >> 1) ^ 0x7fff_ffff)
}

/// A pair read as one word with its key turned into its order word, or back (`flip`), the index
/// untouched.
#[inline(always)]
fn flip_pair(word: u64) -> u64 {
    let mask = flip(key_bits(word)) ^ key_bits(word);
    word ^ if cfg!(target_endian = "little") { u64::from(mask) } else { u64::from(mask) << 32 }
}

/// `total_cmp`'s own key: signed integers in the float's total order (three operations, no
/// branch, ties included).
#[inline(always)]
fn total(value: f32) -> i32 {
    let bits = value.to_bits() as i32;
    bits ^ (((bits >> 31) as u32) >> 1) as i32
}

/// The pairs as their 4-byte words, key first, for the vector registers to load four at a time.
#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[inline(always)]
fn words(pairs: &[(f32, u32)]) -> &[f32] {
    const { assert!(size_of::<(f32, u32)>() == 8 && std::mem::offset_of!((f32, u32), 0) == 0) };
    // SAFETY: a pair is two 4-byte fields, the key first, without padding (asserted above), so the
    // pairs are `2 * len` aligned words, and any bits read as an f32 are a valid one.
    unsafe { std::slice::from_raw_parts(pairs.as_ptr().cast::<f32>(), 2 * pairs.len()) }
}

/// Neighbours four to a vector register, decided without the order words: in order (each key
/// greater than the next as a float, or the same bits), or rising (each key less than the next as
/// a float). The words are loaded by value (`transmute`), not through a pointer copy, which the
/// dev profile's checks would test on every load.
#[cfg(target_arch = "x86_64")]
mod lanes {
    use std::arch::x86_64::*;

    /// Whether every pair of neighbours in `pairs[at..at + 4 * BLOCKS + 1]` passes.
    #[inline(always)]
    pub fn run<const RISING: bool, const BLOCKS: usize>(pairs: &[(f32, u32)], at: usize) -> bool {
        let words = super::words(&pairs[at..at + 4 * BLOCKS + 1]);
        let load = |at: usize| {
            let four: [f32; 4] = words[at..at + 4].try_into().unwrap();
            // SAFETY: the same 16 bytes, every bit pattern valid either way.
            unsafe { std::mem::transmute::<[f32; 4], __m128>(four) }
        };
        // SAFETY: SSE2 is baseline on x86-64; registers only.
        unsafe {
            let mut ok = _mm_castsi128_ps(_mm_set1_epi32(-1));
            for block in 0..BLOCKS {
                let at = block * 8;
                let a = _mm_shuffle_ps::<0b10_00_10_00>(load(at), load(at + 4));
                let b = _mm_shuffle_ps::<0b10_00_10_00>(load(at + 2), load(at + 6));
                let pass = if RISING {
                    _mm_cmplt_ps(a, b)
                } else {
                    let same = _mm_cmpeq_epi32(_mm_castps_si128(a), _mm_castps_si128(b));
                    _mm_or_ps(_mm_cmpgt_ps(a, b), _mm_castsi128_ps(same))
                };
                ok = _mm_and_ps(ok, pass);
            }
            _mm_movemask_ps(ok) == 0xf
        }
    }

    /// How many of the `4 * blocks` neighbours in `pairs[..4 * blocks + 1]` are out of order (the
    /// later key greater): `total_cmp`'s signed key of each (three operations), one signed
    /// comparison, the masks summed.
    #[inline(always)]
    pub fn descents(pairs: &[(f32, u32)], blocks: usize) -> usize {
        let words = super::words(&pairs[..4 * blocks + 1]);
        let load = |at: usize| {
            let four: [f32; 4] = words[at..at + 4].try_into().unwrap();
            // SAFETY: the same 16 bytes, every bit pattern valid either way.
            unsafe { std::mem::transmute::<[f32; 4], __m128>(four) }
        };
        // SAFETY: SSE2 is baseline on x86-64; registers only.
        unsafe {
            let total = |x: __m128| {
                let x = _mm_castps_si128(x);
                _mm_xor_si128(x, _mm_srli_epi32::<1>(_mm_srai_epi32::<31>(x)))
            };
            let mut sum = _mm_setzero_si128();
            for block in 0..blocks {
                let at = block * 8;
                let a = _mm_shuffle_ps::<0b10_00_10_00>(load(at), load(at + 4));
                let b = _mm_shuffle_ps::<0b10_00_10_00>(load(at + 2), load(at + 6));
                sum = _mm_sub_epi32(sum, _mm_cmpgt_epi32(total(b), total(a)));
            }
            std::mem::transmute::<__m128i, [u32; 4]>(sum).iter().sum::<u32>() as usize
        }
    }
}

/// Neighbours four to a vector register, decided without the order words: in order (each key
/// greater than the next as a float, or the same bits), or rising (each key less than the next as
/// a float). The words are loaded by value (`transmute`), not through a pointer copy, which the
/// dev profile's checks would test on every load.
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod lanes {
    use std::arch::wasm32::*;

    /// Whether every pair of neighbours in `pairs[at..at + 4 * BLOCKS + 1]` passes.
    #[inline(always)]
    pub fn run<const RISING: bool, const BLOCKS: usize>(pairs: &[(f32, u32)], at: usize) -> bool {
        let words = super::words(&pairs[at..at + 4 * BLOCKS + 1]);
        let load = |at: usize| {
            let four: [f32; 4] = words[at..at + 4].try_into().unwrap();
            // SAFETY: the same 16 bytes, every bit pattern valid either way.
            unsafe { std::mem::transmute::<[f32; 4], v128>(four) }
        };
        let mut ok = u32x4_splat(!0);
        for block in 0..BLOCKS {
            let at = block * 8;
            let a = i32x4_shuffle::<0, 2, 4, 6>(load(at), load(at + 4));
            let b = i32x4_shuffle::<0, 2, 4, 6>(load(at + 2), load(at + 6));
            let pass = if RISING { f32x4_lt(a, b) } else { v128_or(f32x4_gt(a, b), i32x4_eq(a, b)) };
            ok = v128_and(ok, pass);
        }
        i32x4_all_true(ok)
    }

    /// How many of the `4 * blocks` neighbours in `pairs[..4 * blocks + 1]` are out of order (the
    /// later key greater): `total_cmp`'s signed key of each (three operations), one signed
    /// comparison, the masks summed.
    #[inline(always)]
    pub fn descents(pairs: &[(f32, u32)], blocks: usize) -> usize {
        let words = super::words(&pairs[..4 * blocks + 1]);
        let load = |at: usize| {
            let four: [f32; 4] = words[at..at + 4].try_into().unwrap();
            // SAFETY: the same 16 bytes, every bit pattern valid either way.
            unsafe { std::mem::transmute::<[f32; 4], v128>(four) }
        };
        let total = |x: v128| v128_xor(x, u32x4_shr(i32x4_shr(x, 31), 1));
        let mut sum = u32x4_splat(0);
        for block in 0..blocks {
            let at = block * 8;
            let a = i32x4_shuffle::<0, 2, 4, 6>(load(at), load(at + 4));
            let b = i32x4_shuffle::<0, 2, 4, 6>(load(at + 2), load(at + 6));
            sum = i32x4_sub(sum, i32x4_gt(total(b), total(a)));
        }
        let lanes = [
            u32x4_extract_lane::<0>(sum),
            u32x4_extract_lane::<1>(sum),
            u32x4_extract_lane::<2>(sum),
            u32x4_extract_lane::<3>(sum),
        ];
        lanes.iter().sum::<u32>() as usize
    }
}

/// Whether the `4 * BLOCKS` neighbours from `at` pass `lanes::run`; false where there are no lanes.
#[inline(always)]
fn lanes_pass<const RISING: bool, const BLOCKS: usize>(keys: &[(f32, u32)], at: usize) -> bool {
    #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
    return at + 4 * BLOCKS < keys.len() && lanes::run::<RISING, BLOCKS>(keys, at);
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    return false;
}

/// How many neighbours in `keys` are out of order (the later key greater), four to a vector
/// register where there are any.
#[inline(always)]
fn descents(keys: &[(f32, u32)]) -> usize {
    #[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
    let (blocks, counted) = {
        let blocks = keys.len().saturating_sub(1) / 4;
        (blocks, if blocks > 0 { lanes::descents(keys, blocks) } else { 0 })
    };
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    let (blocks, counted) = (0, 0);
    counted + keys[4 * blocks..].windows(2).filter(|pair| order(pair[1].0) < order(pair[0].0)).count()
}

/// Whether `b` may follow `a` in the total order. Two integer comparisons decide every pair whose
/// first key has its sign bit clear (no greater bits after it is in order: the bits of non-negative
/// floats order as their values, and a negative key's bits as a signed integer are negative); the
/// order words decide the rest.
#[inline(always)]
fn in_order(a: f32, b: f32) -> bool {
    let (x, y) = (a.to_bits() as i32, b.to_bits() as i32);
    (x >= y && x >= 0) || order(a) <= order(b)
}

/// How many keys from the start are in order. The first pair is compared alone (most lists that
/// are not in order fail there), the rest sixteen neighbours at a time in vector registers where
/// there are any, a block that fails them checked exactly.
#[inline(always)]
fn ordered_prefix(keys: &[(f32, u32)]) -> usize {
    let n = keys.len();
    if n < 2 || !in_order(keys[0].0, keys[1].0) {
        return n.min(1);
    }
    let mut i = 2;
    while i < n {
        if lanes_pass::<false, 4>(keys, i - 1) {
            i += 16;
            continue;
        }
        let end = n.min(i + 16);
        while i < end {
            if !in_order(keys[i - 1].0, keys[i].0) {
                return i;
            }
            i += 1;
        }
    }
    n
}

/// When the keys rise at `rise` after a prefix of one key, how far they go on never falling and
/// the first and last positions of equal neighbours, as the standard sorts find a reversed first
/// run (but this one may hold ties, which `restore_ties` puts back in order after reversing, only
/// between those positions). Sixteen strictly rising neighbours at a time in vector registers
/// where there are any.
fn reversed_run(keys: &[(f32, u32)], rise: usize) -> Option<(usize, Option<(usize, usize)>)> {
    if order(keys[0].0) != order(keys[rise - 1].0) {
        return None;
    }
    let n = keys.len();
    let mut ties = (rise > 1).then_some((0, rise - 1));
    let mut i = rise + 1;
    while i < n {
        if lanes_pass::<true, 4>(keys, i - 1) {
            i += 16;
            continue;
        }
        let end = n.min(i + 16);
        while i < end {
            let (a, b) = (keys[i - 1].0, keys[i].0);
            match b.partial_cmp(&a) {
                Some(std::cmp::Ordering::Less) => return Some((i, ties)),
                Some(std::cmp::Ordering::Greater) => {}
                // Equal as numbers, or a NaN: the order words decide.
                _ => {
                    let (a, b) = (order(a), order(b));
                    if a < b {
                        return Some((i, ties));
                    }
                    if a == b {
                        ties = Some((ties.map_or(i - 1, |(first, _)| first), i));
                    }
                }
            }
            i += 1;
        }
    }
    Some((n, ties))
}

/// After reversing keys that never fell: each run of equal keys back in the order it came in.
fn restore_ties(keys: &mut [(f32, u32)]) {
    let mut start = 0;
    while start < keys.len() {
        let bits = keys[start].0.to_bits();
        let run = keys[start..].iter().take_while(|key| key.0.to_bits() == bits).count();
        keys[start..start + run].reverse();
        start += run;
    }
}

/// Insertion sort of a handful of keys whose first `sorted` are in order, each pair moved as one
/// 8-byte word (as the standard library's insertion sort copies a pair) and compared by `total`.
/// `SCREEN` (the leading run, when no scan found it): whether a key is already in place is decided
/// on the bits, two integer comparisons, and a key that is not moves without being compared again.
/// No reversed-run check: a reversed tiny list costs its quadratic moves, still under the standard
/// sorts' cost for it.
fn insert_from<const SCREEN: bool>(keys: &mut [(f32, u32)], sorted: usize) {
    let n = keys.len();
    let words = pair_words(keys);
    let key = |word: u64| total(f32::from_bits(key_bits(word)));
    for i in sorted.max(1)..n {
        // SAFETY: `words` holds `n` pairs as 8-byte words (see `pair_words`), and every index read
        // or written is at most `i` < `n`.
        unsafe {
            let word = words.add(i).read_unaligned();
            let mut before = words.add(i - 1).read_unaligned();
            let k = key(word);
            if SCREEN {
                // In order exactly when `total(before) >= k`, decided on the bits: a key with
                // its sign bit clear orders as a signed integer above every negative one, two
                // negative keys in reverse of their magnitudes, so of their bits.
                let (x, y) = (key_bits(before) as i32, key_bits(word) as i32);
                if if x >= 0 { x >= y } else { y < 0 && x <= y } {
                    continue;
                }
            } else if key(before) >= k {
                continue;
            }
            let mut j = i;
            loop {
                words.add(j).write_unaligned(before);
                j -= 1;
                if j == 0 {
                    break;
                }
                before = words.add(j - 1).read_unaligned();
                if key(before) >= k {
                    break;
                }
            }
            words.add(j).write_unaligned(word);
        }
    }
}

/// The pairs as 8-byte words, for moving a pair with one load and one store (unaligned: a pair
/// is aligned to 4).
#[inline(always)]
fn pair_words(keys: &mut [(f32, u32)]) -> *mut u64 {
    const { assert!(size_of::<(f32, u32)>() == 8 && std::mem::offset_of!((f32, u32), 0) == 0) };
    keys.as_mut_ptr().cast()
}

/// The key's bits in a pair read as one native-endian word.
#[inline(always)]
fn key_bits(word: u64) -> u32 {
    if cfg!(target_endian = "little") { word as u32 } else { (word >> 32) as u32 }
}

/// A comparison sort of up to `PACKED` keys packed as `order << 32 | index` on the stack: one
/// integer comparison a pair, and distinct words whose order is the stable one while the indices
/// rise in list order (else the standard stable sort).
fn small(keys: &mut [(f32, u32)]) {
    let n = keys.len();
    let mut buffer = [MaybeUninit::<u64>::uninit(); PACKED];
    let pack = |(key, index): (f32, u32)| u64::from(order(key)) << 32 | u64::from(index);
    buffer[0].write(pack(keys[0]));
    let mut rising = true;
    for (slot, pair) in buffer[1..].iter_mut().zip(keys.windows(2)) {
        rising &= pair[1].1 > pair[0].1;
        slot.write(pack(pair[1]));
    }
    if !rising {
        keys.sort_by_key(|&(key, _)| order(key));
        return;
    }
    // SAFETY: the loop above wrote the first `n` ≤ `PACKED` words.
    let words = unsafe { &mut *(&raw mut buffer[..n] as *mut [u64]) };
    words.sort_unstable();
    for (key, &word) in keys.iter_mut().zip(words.iter()) {
        *key = (from_order((word >> 32) as u32), word as u32);
    }
}

/// At most this many distinct keys (bit patterns) are sorted by counting them: two passes.
const DISTINCT: usize = 16;
/// Slots of the hash table that finds each key's count (8 times `DISTINCT`, so a multiplier that
/// puts every distinct key in a slot of its own is quick to find).
const SLOTS: usize = 128;
/// The keys `frequent` counts (the first this many distinct ones it meets), and its table's slots.
const FREQUENT: usize = 32;
const FREQUENT_SLOTS: usize = 512;
/// `frequent` checks every this many keys whether more than half were set aside.
const CHUNK: usize = 64;
/// A slot holding no key: its count index is out of range.
const EMPTY: u64 = u64::MAX;

/// Up to `KEYS` distinct keys of a list, each with a count, found by a multiplicative hash that
/// has no collisions among them (Knuth's multiplicative hashing, a new multiplier tried on a
/// collision).
struct Distinct<const KEYS: usize, const SLOTS: usize> {
    /// The key's bits in the low half, its index in `keys` in the high half.
    slots: [u64; SLOTS],
    keys: [u32; KEYS],
    counts: [u32; KEYS],
    len: usize,
    multiplier: u32,
}

impl<const KEYS: usize, const SLOTS: usize> Distinct<KEYS, SLOTS> {
    fn new() -> Self {
        Distinct { slots: [EMPTY; SLOTS], keys: [0; KEYS], counts: [0; KEYS], len: 0, multiplier: 0x9e37_79b1 }
    }

    #[inline(always)]
    fn slot(&self, bits: u32) -> usize {
        (bits.wrapping_mul(self.multiplier) >> (32 - SLOTS.trailing_zeros())) as usize
    }

    /// The index of `bits` in `keys`, if it is there.
    #[inline(always)]
    fn find(&self, bits: u32) -> Option<usize> {
        let index = self.index(bits);
        (index < KEYS).then_some(index)
    }

    /// The index of `bits` in `keys`, or `KEYS` when it is not there.
    #[inline(always)]
    fn index(&self, bits: u32) -> usize {
        let entry = self.slots[self.slot(bits)];
        let index = (entry >> 32) as usize;
        // A select, not a branch: in `frequent` the misses are scattered through the list.
        std::hint::select_unpredictable((entry as u32 == bits) & (index < KEYS), index, KEYS)
    }

    /// Adds `bits` (not yet there) with `count`; false when the table is full or no multiplier
    /// among those tried separates the keys.
    #[cold]
    fn insert(&mut self, bits: u32, count: u32) -> bool {
        if self.len == KEYS {
            return false;
        }
        let index = self.len;
        self.keys[index] = bits;
        self.counts[index] = count;
        self.len += 1;
        let slot = self.slot(bits);
        if self.slots[slot] == EMPTY {
            self.slots[slot] = u64::from(bits) | (index as u64) << 32;
            return true;
        }
        for _ in 0..64 {
            self.multiplier = self.multiplier.wrapping_add(0x6a09_e668);
            if self.place() {
                return true;
            }
        }
        false
    }

    /// Every key into the slot of its hash; false on a collision.
    fn place(&mut self) -> bool {
        self.slots = [EMPTY; SLOTS];
        for (index, &bits) in self.keys[..self.len].iter().enumerate() {
            let slot = self.slot(bits);
            if self.slots[slot] != EMPTY {
                return false;
            }
            self.slots[slot] = u64::from(bits) | (index as u64) << 32;
        }
        true
    }

    /// The indices of the keys in output order (ascending order words).
    fn ranked(&self) -> [usize; KEYS] {
        let mut ranked: [usize; KEYS] = std::array::from_fn(|index| index);
        ranked[..self.len].sort_unstable_by_key(|&index| order(f32::from_bits(self.keys[index])));
        ranked
    }
}

/// Lists that repeat keys, sorted by counting them. Sixteen keys sampled across the list decide,
/// so other lists pay only the sample (compared without a branch): at most eight distinct among
/// them take `few`, two repeats or more `frequent`. False, with the keys untouched, otherwise.
fn counted(keys: &mut Vec<(f32, u32)>, scratch: &mut Vec<(f32, u32)>) -> bool {
    let n = keys.len();
    let sample: [u32; 16] = std::array::from_fn(|i| keys[i * n / 16].0.to_bits());
    // Samples equal to an earlier one, compared without a branch.
    let mut repeats = 0;
    for i in 1..16 {
        let mut seen = false;
        for j in 0..i {
            seen |= sample[i] == sample[j];
        }
        repeats += usize::from(seen);
    }
    if 16 - repeats <= DISTINCT / 2 { few(keys, scratch) } else { repeats >= 2 && frequent(keys, scratch) }
}

/// Stable counting sort of lists that hold at most `DISTINCT` distinct keys (layers, a few
/// emitters at one depth each): one pass counts each key, one scatters. False, with the keys
/// untouched, on a seventeenth distinct key.
fn few(keys: &mut Vec<(f32, u32)>, scratch: &mut Vec<(f32, u32)>) -> bool {
    let n = keys.len();
    let mut table = Distinct::<DISTINCT, SLOTS>::new();
    for &(key, _) in keys.iter() {
        let bits = key.to_bits();
        match table.find(bits) {
            Some(index) => table.counts[index] = table.counts[index].wrapping_add(1),
            None if table.insert(bits, 1) => {}
            None => return false,
        }
    }
    // Each key's first slot in the output: the counts of the keys before it in the order.
    let mut offsets = [0u32; DISTINCT];
    let mut offset = 0u32;
    for &index in &table.ranked()[..table.len] {
        offsets[index] = offset;
        offset = offset.wrapping_add(table.counts[index]);
    }
    scratch.resize(n, (0.0, 0));
    for &pair in keys.iter() {
        let index = table.index(pair.0.to_bits()) % DISTINCT;
        let at = offsets[index];
        offsets[index] = at.wrapping_add(1);
        scratch[at as usize] = pair;
    }
    swap(keys, scratch);
    true
}

/// Stable sort of lists where a few keys repeat often and the rest are spread (particles at their
/// emitter's depth and around it). The first `FREQUENT` distinct keys met are counted, as `few`
/// counts; the keys met after that table is full are set aside, sorted on their own (insertion,
/// packed words or radix) and merged in where the counted keys leave room. The table usually fills
/// within the first hundred keys, after which each key is classified without a branch. False,
/// with the keys untouched, once more than half the keys seen (checked every `CHUNK`) were set
/// aside.
fn frequent(keys: &mut Vec<(f32, u32)>, scratch: &mut Vec<(f32, u32)>) -> bool {
    let n = keys.len();
    let most = n / 2;
    // `scratch`: the output in [0, n), the keys set aside from n (with room for one chunk past
    // `most`, and a slot to spare), then each key's table index as a byte, eight to a pair.
    let room = most + CHUNK + 1;
    scratch.resize(n + room + n.div_ceil(8), (0.0, 0));
    let (head, tail) = scratch.split_at_mut(n + room);
    // SAFETY: the pairs are 8 bytes each without padding (see `pair_words`), so the tail holds at
    // least `n` bytes, and any bytes are a valid `u8` (and, written back, a valid pair).
    let indices = unsafe { std::slice::from_raw_parts_mut(tail.as_mut_ptr().cast::<u8>(), n) };
    let mut table = Distinct::<FREQUENT, FREQUENT_SLOTS>::new();
    // Counts by table index, the last for keys set aside.
    let mut counts = [0u32; FREQUENT + 1];
    let mut first = 0;
    while first < n && table.len < FREQUENT {
        let bits = keys[first].0.to_bits();
        let index = match table.find(bits) {
            Some(index) => index,
            None if table.insert(bits, 0) => table.len - 1,
            None => return false,
        };
        counts[index] = counts[index].wrapping_add(1);
        indices[first] = index as u8;
        first += 1;
    }
    // The table filled almost at once: the keys are mostly distinct.
    if table.len == FREQUENT && first < FREQUENT + FREQUENT / 4 {
        return false;
    }
    let (out, aside) = head.split_at_mut(n);
    let (mut rest, mut seen) = (0, first);
    for (chunk, slots) in keys[first..].chunks(CHUNK).zip(indices[first..].chunks_mut(CHUNK)) {
        for (&pair, slot) in chunk.iter().zip(slots) {
            let index = table.index(pair.0.to_bits());
            counts[index] = counts[index].wrapping_add(1);
            *slot = index as u8;
            aside[rest] = pair;
            rest += usize::from(index == FREQUENT);
        }
        // Mostly spread keys after all: give up while that is cheap.
        seen += chunk.len();
        if rest * 2 > seen {
            return false;
        }
    }
    let rest_keys = &mut aside[..rest];
    if rest <= TINY {
        insert_from::<false>(rest_keys, 1);
    } else if rest <= PACKED {
        small(rest_keys);
    } else if nearly(rest_keys) && insertion(rest_keys, 2 * rest) {
    } else if (rest < WIDE && radix::<256, 4>(rest_keys, &mut out[..rest]))
        || (rest >= WIDE && radix::<2048, 3>(rest_keys, &mut out[..rest]))
    {
        rest_keys.copy_from_slice(&out[..rest]);
    }
    // The set-aside keys into their places, each counted key's first slot between them.
    let mut offsets = [0u32; FREQUENT + 1];
    let (mut at, mut next) = (0, 0);
    for &index in &table.ranked()[..table.len] {
        let word = order(f32::from_bits(table.keys[index]));
        while next < rest && order(rest_keys[next].0) < word {
            out[at] = rest_keys[next];
            (at, next) = (at + 1, next + 1);
        }
        offsets[index] = at as u32;
        at += counts[index] as usize;
    }
    out[at..].copy_from_slice(&rest_keys[next..]);
    // Keys set aside go to the spare slot `n`, already placed.
    offsets[FREQUENT] = n as u32;
    for (&pair, &index) in keys.iter().zip(indices.iter()) {
        let index = index as usize % (FREQUENT + 1);
        let at = offsets[index];
        offsets[index] = at.wrapping_add(u32::from(index < FREQUENT));
        head[at as usize] = pair;
    }
    swap(keys, scratch);
    keys.truncate(n);
    true
}

/// Whether at most one in four of the last `PROBE` neighbours descend (past any leading run; last
/// frame's order, keyed again), so insertion is worth trying.
fn nearly(keys: &[(f32, u32)]) -> bool {
    let probe = keys.len().min(PROBE);
    descents(&keys[keys.len() - probe..]) * 4 <= probe
}

/// Stable insertion sort that gives up (leaving a permutation in which equal keys keep their
/// order) once it has moved more than `budget` keys.
fn insertion(keys: &mut [(f32, u32)], budget: usize) -> bool {
    let mut moved = 0;
    for i in 1..keys.len() {
        let key = keys[i];
        let word = order(key.0);
        let mut j = i;
        while j > 0 && order(keys[j - 1].0) > word {
            keys[j] = keys[j - 1];
            j -= 1;
        }
        keys[j] = key;
        moved += i - j;
        if moved > budget {
            return false;
        }
    }
    true
}

/// LSD radix sort over `DIGITS` digits of `log2(BUCKETS)` bits of the order words, skipping
/// digits every key shares. The passes alternate between `keys` and `tmp` (at least as long); true
/// when the sorted list ends in `tmp`.
fn radix<const BUCKETS: usize, const DIGITS: usize>(keys: &mut [(f32, u32)], tmp: &mut [(f32, u32)]) -> bool {
    let n = keys.len();
    let bits = BUCKETS.trailing_zeros();
    let mask = BUCKETS as u32 - 1;
    let mut counts = [[0u32; BUCKETS]; DIGITS];
    // The most significant digit of every other key is counted apart: in an ordered or nearly
    // ordered list neighbours share it, and one counter would make each increment wait on the last.
    let mut odd = [0u32; BUCKETS];
    let top = (DIGITS as u32 - 1) * bits;
    let (pairs, last) = keys.as_chunks::<2>();
    // Wrapping: no count exceeds `n` (indices are u32), and the dev profile checks overflow.
    for [(a, _), (b, _)] in pairs {
        let (a, b) = (order(*a), order(*b));
        for (d, histogram) in counts.iter_mut().enumerate() {
            let count = &mut histogram[((a >> (d as u32 * bits)) & mask) as usize];
            *count = count.wrapping_add(1);
        }
        for (d, histogram) in counts[..DIGITS - 1].iter_mut().enumerate() {
            let count = &mut histogram[((b >> (d as u32 * bits)) & mask) as usize];
            *count = count.wrapping_add(1);
        }
        let count = &mut odd[((b >> top) & mask) as usize];
        *count = count.wrapping_add(1);
    }
    for &(key, _) in last {
        let word = order(key);
        for (d, histogram) in counts.iter_mut().enumerate() {
            let count = &mut histogram[((word >> (d as u32 * bits)) & mask) as usize];
            *count = count.wrapping_add(1);
        }
    }
    let first = order(keys[0].0);
    let mut active = [0usize; DIGITS];
    let mut steps = 0;
    for (d, histogram) in counts.iter().enumerate() {
        let bucket = ((first >> (d as u32 * bits)) & mask) as usize;
        let more = if d == DIGITS - 1 { odd[bucket] } else { 0 };
        if histogram[bucket].wrapping_add(more) != n as u32 {
            active[steps] = d;
            steps += 1;
        }
    }
    // Every digit's prefix sums in one loop: a chain of additions each, side by side, where one
    // digit after another would wait on each addition in turn.
    let mut sums = [0u32; DIGITS];
    for bucket in 0..BUCKETS {
        for (d, histogram) in counts.iter_mut().enumerate() {
            let more = if d == DIGITS - 1 { odd[bucket] } else { 0 };
            let count = histogram[bucket].wrapping_add(more);
            histogram[bucket] = sums[d];
            sums[d] = sums[d].wrapping_add(count);
        }
    }
    let (mut src, mut dst) = (keys, &mut tmp[..n]);
    for (step, &d) in active[..steps].iter().enumerate() {
        let offsets = &mut counts[d];
        // Each digit its own loop, shifted by a constant.
        macro_rules! pass {
            ($digit:literal) => {
                match (step == 0, step == steps - 1) {
                    (true, true) => scatter::<true, true, BUCKETS, $digit>(src, dst, offsets),
                    (true, false) => scatter::<true, false, BUCKETS, $digit>(src, dst, offsets),
                    (false, true) => scatter::<false, true, BUCKETS, $digit>(src, dst, offsets),
                    (false, false) => scatter::<false, false, BUCKETS, $digit>(src, dst, offsets),
                }
            };
        }
        match d {
            0 => pass!(0),
            1 => pass!(1),
            2 => pass!(2),
            _ => pass!(3),
        }
        swap(&mut src, &mut dst);
    }
    steps % 2 == 1
}

/// One counting pass on digit `DIGIT`: each pair to the next slot of its digit's bucket, moved as
/// one 8-byte word. `RAW_IN`: the keys are floats, turned into order words here (`flip_pair`);
/// `RAW_OUT`: turned back.
#[inline(never)]
fn scatter<const RAW_IN: bool, const RAW_OUT: bool, const BUCKETS: usize, const DIGIT: u32>(
    src: &[(f32, u32)],
    dst: &mut [(f32, u32)],
    offsets: &mut [u32; BUCKETS],
) {
    let (shift, mask) = (DIGIT * BUCKETS.trailing_zeros(), BUCKETS as u32 - 1);
    assert!(dst.len() >= src.len() && shift < 32);
    let (from, to) = (src.as_ptr().cast::<u64>(), pair_words(dst));
    for i in 0..src.len() {
        // SAFETY: a pair is 8 bytes without padding (see `pair_words`), so pair `i` < `src.len()`
        // is one unaligned word in bounds.
        let mut word = unsafe { from.add(i).read_unaligned() };
        if RAW_IN {
            word = flip_pair(word);
        }
        let bucket = ((key_bits(word) >> shift) & mask) as usize;
        if RAW_OUT {
            word = flip_pair(word);
        }
        // SAFETY: `bucket` ≤ `mask` < `BUCKETS`. The offsets are the prefix sums of this digit's
        // histogram of these very keys, so each bucket's slots stay below its end and every slot
        // is below `src.len()` ≤ `dst.len()`, one unaligned word in bounds.
        unsafe {
            let slot = offsets.get_unchecked_mut(bucket);
            let at = *slot as usize;
            *slot = slot.wrapping_add(1);
            to.add(at).write_unaligned(word);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_stable_total_order_for_float_bits_ties_and_changing_sizes() {
        let (mut keys, mut scratch) = (Vec::new(), Vec::new());
        let mut rng = 7u32;
        let special = [0, 0x8000_0000, 0x7f80_0000, 0xff80_0000, 0x7fc0_0000, 0xffc0_0000, 1, 0x8000_0001];
        for n in [0, 1, 32, 255, 256, 257, 5000, 50_000, 257, 1, 0] {
            keys.clear();
            for i in 0..n {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let bits = if i % 3 == 0 { special[i % special.len()] } else { rng };
                keys.push((f32::from_bits(bits), i as u32));
            }
            let mut reference = keys.clone();
            reference.sort_by(|a, b| b.0.total_cmp(&a.0));
            stable_descending(&mut keys, &mut scratch);
            assert!(keys.iter().zip(&reference).all(|(a, b)| (a.0.to_bits(), a.1) == (b.0.to_bits(), b.1)));
            // Sorted and reversed inputs exercise the same order and stability contract.
            stable_descending(&mut keys, &mut scratch);
            keys.reverse();
            reference = keys.clone();
            reference.sort_by(|a, b| b.0.total_cmp(&a.0));
            stable_descending(&mut keys, &mut scratch);
            assert!(keys.iter().zip(&reference).all(|(a, b)| (a.0.to_bits(), a.1) == (b.0.to_bits(), b.1)));
        }
    }

    #[test]
    fn equal_keys_keep_insertion_order_and_reuse_storage() {
        let mut keys: Vec<_> = (0..5000).map(|i| (3.0, i)).collect();
        let reference = keys.clone();
        let mut scratch = Vec::new();
        stable_descending(&mut keys, &mut scratch);
        let capacities = (keys.capacity(), scratch.capacity());
        stable_descending(&mut keys, &mut scratch);
        assert_eq!(keys, reference);
        assert_eq!((keys.capacity(), scratch.capacity()), capacities);
    }

    #[test]
    fn every_path_matches_the_stable_total_order_from_tiny_to_wide() {
        let (mut keys, mut scratch) = (Vec::new(), Vec::new());
        let mut rng = 0x9e37_79b9u32;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng
        };
        let zeros = [0.0f32, -0.0, 1.0, -1.0, f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        for n in (0..300usize).chain([3000]) {
            for pattern in 0..8 {
                keys.clear();
                for i in 0..n {
                    let key = match pattern {
                        // Distinct, then few values (ties everywhere), then signed zeros and NaNs.
                        0 => f32::from_bits(next()),
                        1 => (next() % 4) as f32 - 1.5,
                        2 => zeros[next() as usize % zeros.len()],
                        // In order, reversed, reversed with ties, nearly in order (insertion finishes it),
                        // and in order but for a tail that belongs in front (insertion gives up).
                        3 => (n - i) as f32,
                        4 => i as f32 - 100.0,
                        5 => (i / 3) as f32,
                        6 => (n - i) as f32 + if next() % 8 == 0 { 1.5 } else { 0.0 },
                        _ => {
                            if i < n - n / 8 {
                                (n - i) as f32
                            } else {
                                (n + i) as f32
                            }
                        }
                    };
                    keys.push((key, i as u32));
                }
                let mut reference = keys.clone();
                reference.sort_by(|a, b| b.0.total_cmp(&a.0));
                stable_descending(&mut keys, &mut scratch);
                let same = keys.iter().zip(&reference).all(|(a, b)| (a.0.to_bits(), a.1) == (b.0.to_bits(), b.1));
                assert!(same, "{n} keys, pattern {pattern}");
            }
        }
    }

    #[test]
    fn counting_path_keeps_order_through_collisions_and_gives_up_past_sixteen_keys() {
        let (mut keys, mut scratch) = (Vec::new(), Vec::new());
        // Keys only NaN payloads, signs or one ulp apart among ordinary ones; the sampled slots all
        // hold the first, so the sample always lets the counting path try.
        let bits = [0x3f80_0000, 0x7fc0_0001, 0x7fc0_0002, 0xffc0_0000, 0, 0x8000_0000, 0x7f80_0000, 0xff80_0000, 1];
        let values: Vec<f32> =
            bits.iter().map(|&b| f32::from_bits(b)).chain((0..40).map(|i| i as f32 * 0.5 - 7.0)).collect();
        for n in [129, 200, 256, 257, 1000, 5000] {
            let sampled: Vec<usize> = (0..16).map(|i| i * n / 16).collect();
            // Up to sixteen distinct keys are counted (the hash rehashed on collisions); past that the
            // path gives up, at the last key at worst, and the packed or radix sort takes the list it
            // left untouched.
            for distinct in [2, 9, 16, 17, 40] {
                keys.clear();
                keys.extend((0..n).map(|i| {
                    let key = match i {
                        _ if sampled.contains(&i) => values[0],
                        _ if i == n - 1 => values[distinct - 1],
                        _ => values[i * 7 % (distinct - 1)],
                    };
                    (key, i as u32)
                }));
                let mut reference = keys.clone();
                reference.sort_by(|a, b| b.0.total_cmp(&a.0));
                stable_descending(&mut keys, &mut scratch);
                let same = keys.iter().zip(&reference).all(|(a, b)| (a.0.to_bits(), a.1) == (b.0.to_bits(), b.1));
                assert!(same, "{n} keys, {distinct} distinct");
            }
        }
    }

    #[test]
    fn frequent_keys_are_counted_and_the_spread_merged_between_them() {
        let (mut keys, mut scratch) = (Vec::new(), Vec::new());
        let mut rng = 0x2545_f491u32;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng
        };
        // Emitter depths (NaN payloads, signed zeros and infinities among them) holding most keys,
        // the rest spread round them: set-aside lists from a handful (insertion) through packed
        // words to both radix layouts; past half spread the path gives up.
        let centres: Vec<f32> = [0x7fc0_0001, 0xffc0_0000, 0, 0x8000_0000, 0x7f80_0000, 0xff80_0000]
            .into_iter()
            .map(f32::from_bits)
            .chain((0..14).map(|i| i as f32 * 3.0 - 20.0))
            .collect();
        for n in [129, 300, 1000, 3000, 20_000] {
            for spread in [1, 4, 10, 16] {
                keys.clear();
                keys.extend((0..n).map(|i| {
                    let centre = centres[next() as usize % centres.len()];
                    let key = if next() % 16 < spread { centre + (next() >> 8) as f32 * 1e-6 } else { centre };
                    (key, i as u32)
                }));
                let mut reference = keys.clone();
                reference.sort_by(|a, b| b.0.total_cmp(&a.0));
                stable_descending(&mut keys, &mut scratch);
                let same = keys.iter().zip(&reference).all(|(a, b)| (a.0.to_bits(), a.1) == (b.0.to_bits(), b.1));
                assert!(same && keys.len() == n, "{n} keys, {spread} in 16 spread");
            }
        }
    }

    #[test]
    fn radix_below_apart_keeps_its_lists_2_kib_apart_and_the_result_in_keys() {
        let (mut keys, mut scratch) = (Vec::new(), Vec::new());
        let mut rng = 0x1b87_3593u32;
        for round in 0..2 {
            for n in [241, 256, 257, 300, 511] {
                // Any bits (every digit active: four passes, the result back in `keys`) and keys in
                // [2, 4), one top byte (three passes, the result copied back from the second list).
                for narrow in [false, true] {
                    keys.clear();
                    keys.extend((0..n).map(|i| {
                        rng ^= rng << 13;
                        rng ^= rng >> 17;
                        rng ^= rng << 5;
                        let key = if narrow { 2.0 + (rng >> 8) as f32 / 8_388_608.0 } else { f32::from_bits(rng) };
                        (key, i as u32)
                    }));
                    let mut reference = keys.clone();
                    reference.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let (at, capacities) = (keys.as_ptr(), (keys.capacity(), scratch.capacity()));
                    stable_descending(&mut keys, &mut scratch);
                    let same = keys.iter().zip(&reference).all(|(a, b)| (a.0.to_bits(), a.1) == (b.0.to_bits(), b.1));
                    assert!(same && keys.as_ptr() == at, "{n} keys, narrow {narrow}");
                    if round == 1 {
                        assert_eq!((keys.capacity(), scratch.capacity()), capacities, "{n} keys: storage reused");
                    }
                    let skew = apart(&keys, &mut scratch);
                    let gap = (scratch[skew..].as_ptr() as usize).wrapping_sub(keys.as_ptr() as usize) % 4096;
                    assert!((2041..=2048).contains(&gap), "{n} keys: second list {gap} bytes on modulo 4 KiB");
                }
            }
        }
    }

    #[test]
    fn descents_counted_in_lanes_match_the_order_words() {
        let mut rng = 0x5bd1_e995u32;
        let special = [0, 0x8000_0000, 0x7f80_0000, 0xff80_0000, 0x7fc0_0000, 0xffc0_0001, 1, 0x8000_0001];
        for n in 0..300usize {
            let keys: Vec<(f32, u32)> = (0..n)
                .map(|i| {
                    rng ^= rng << 13;
                    rng ^= rng >> 17;
                    rng ^= rng << 5;
                    let bits = if rng % 4 == 0 { special[(rng >> 8) as usize % special.len()] } else { rng };
                    (f32::from_bits(bits), i as u32)
                })
                .collect();
            let scalar = keys.windows(2).filter(|pair| order(pair[1].0) < order(pair[0].0)).count();
            assert_eq!(descents(&keys), scalar, "{n} keys");
        }
    }

    #[test]
    fn screened_insertion_matches_the_stable_total_order() {
        // The path WASM takes up to `SCALAR` keys, run natively: keys of both signs, signed
        // zeros, infinities, NaNs of both signs and subnormals, with ties.
        let mut rng = 0x68e3_1da4u32;
        let special = [0, 0x8000_0000, 0x7f80_0000, 0xff80_0000, 0x7fc0_0000, 0xffc0_0001, 1, 0x8000_0001];
        for n in 0..=TINY {
            for trial in 0..500 {
                let mut keys: Vec<(f32, u32)> = (0..n)
                    .map(|i| {
                        rng ^= rng << 13;
                        rng ^= rng >> 17;
                        rng ^= rng << 5;
                        let bits = match (trial % 3, rng % 4) {
                            (0, _) => rng,
                            (1, _) => special[(rng >> 8) as usize % special.len()],
                            (_, 0) => special[(rng >> 8) as usize % special.len()],
                            _ => (((rng >> 16) % 5) as f32).to_bits() ^ (rng & 0x8000_0000),
                        };
                        (f32::from_bits(bits), i as u32)
                    })
                    .collect();
                let mut reference = keys.clone();
                reference.sort_by(|a, b| b.0.total_cmp(&a.0));
                insert_from::<true>(&mut keys, 1);
                let same = keys.iter().zip(&reference).all(|(a, b)| (a.0.to_bits(), a.1) == (b.0.to_bits(), b.1));
                assert!(same, "{n} keys, trial {trial}");
            }
        }
    }
}
