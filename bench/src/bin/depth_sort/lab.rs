//! Research copies of the production radix path (`crates/render/src/sort.rs`) with one thing
//! changed each (`DEPTH_RESEARCH=1`): the scatter's offset updates unrolled so a run of keys in one
//! bucket waits on one store per group instead of one per key, and the passes timed by phase
//! (`DEPTH_PHASES=1`, the time-stamp counter). See `bench/optimizations/sorting.md`.

use super::common::{Key, Scratch};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Ticks of the time-stamp counter spent in each phase of the `TIMED` variants, summed over their
/// calls.
pub static PHASES: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// The phases, and last the keys sorted.
pub const PHASE_NAMES: [&str; 5] = ["probe", "histogram", "prefix", "scatter", "keys"];

#[inline(always)]
fn ticks() -> u64 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: `rdtsc` reads the time-stamp counter, unprivileged on every x86-64 OS the bench runs.
    return unsafe { std::arch::x86_64::_rdtsc() };
    #[cfg(not(target_arch = "x86_64"))]
    return 0;
}

#[inline(always)]
fn order(value: f32) -> u32 {
    let bits = value.to_bits();
    !(bits ^ (((bits as i32 >> 31) as u32) | 0x8000_0000))
}

#[inline(always)]
fn from_order(word: u32) -> f32 {
    let flipped = !word;
    f32::from_bits(flipped ^ (!((flipped as i32 >> 31) as u32) | 0x8000_0000))
}

fn nearly(keys: &[Key]) -> bool {
    let probe = keys.len().min(256);
    let descents = keys[keys.len() - probe..].windows(2).filter(|pair| order(pair[1].0) < order(pair[0].0)).count();
    descents * 4 <= probe
}

fn insertion(keys: &mut [Key], budget: usize) -> bool {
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

/// The production radix (`radix::<BUCKETS, DIGITS>` in sort.rs) with the scatter's offsets updated
/// `UNROLL` keys at a time, and its phases timed when `TIMED`.
pub fn radix<const BUCKETS: usize, const DIGITS: usize, const UNROLL: usize, const TIMED: bool>(
    keys: &mut Vec<Key>,
    scratch: &mut Scratch,
) {
    let n = keys.len();
    if n < 2 {
        return;
    }
    scratch.pairs.resize(n, (0.0, 0));
    let start = if TIMED { ticks() } else { 0 };
    if nearly(keys) && insertion(keys, 2 * n) {
        return;
    }
    let probed = if TIMED { ticks() } else { 0 };
    let bits = BUCKETS.trailing_zeros();
    let mask = BUCKETS as u32 - 1;
    let mut counts = [[0u32; BUCKETS]; DIGITS];
    let mut odd = [0u32; BUCKETS];
    let top = (DIGITS as u32 - 1) * bits;
    let (pairs, last) = keys.as_chunks::<2>();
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
    for (count, &more) in counts[DIGITS - 1].iter_mut().zip(&odd) {
        *count = count.wrapping_add(more);
    }
    let counted = if TIMED { ticks() } else { 0 };
    let first = order(keys[0].0);
    let mut active = [0u32; DIGITS];
    let mut steps = 0;
    for (d, histogram) in counts.iter().enumerate() {
        if histogram[((first >> (d as u32 * bits)) & mask) as usize] != n as u32 {
            active[steps] = d as u32;
            steps += 1;
        }
    }
    let mut prefix = 0;
    let mut scattering = 0;
    let (mut src, mut dst) = (&mut keys[..], &mut scratch.pairs[..n]);
    for (step, &d) in active[..steps].iter().enumerate() {
        let before = if TIMED { ticks() } else { 0 };
        let offsets = &mut counts[d as usize];
        let mut offset = 0u32;
        for count in offsets.iter_mut() {
            let end = offset.wrapping_add(*count);
            *count = offset;
            offset = end;
        }
        let summed = if TIMED { ticks() } else { 0 };
        let shift = d * bits;
        match (step == 0, step == steps - 1) {
            (true, true) => scatter::<true, true, UNROLL>(src, dst, offsets, shift, mask),
            (true, false) => scatter::<true, false, UNROLL>(src, dst, offsets, shift, mask),
            (false, true) => scatter::<false, true, UNROLL>(src, dst, offsets, shift, mask),
            (false, false) => scatter::<false, false, UNROLL>(src, dst, offsets, shift, mask),
        }
        if TIMED {
            let after = ticks();
            prefix += summed - before;
            scattering += after - summed;
        }
        std::mem::swap(&mut src, &mut dst);
    }
    if TIMED {
        PHASES[0].fetch_add(probed - start, Relaxed);
        PHASES[1].fetch_add(counted - probed, Relaxed);
        PHASES[2].fetch_add(prefix, Relaxed);
        PHASES[3].fetch_add(scattering, Relaxed);
        PHASES[4].fetch_add(n as u64, Relaxed);
    }
    if steps % 2 == 1 {
        std::mem::swap(keys, &mut scratch.pairs);
    }
}

#[inline(always)]
fn word_key<const RAW_IN: bool>(word: u64) -> u32 {
    if RAW_IN { order(f32::from_bits(word as u32)) } else { word as u32 }
}

#[inline(always)]
fn word_out<const RAW_IN: bool, const RAW_OUT: bool>(word: u64, key: u32) -> u64 {
    match (RAW_IN, RAW_OUT) {
        (true, true) => word,
        (false, true) => word & !0xffff_ffff | u64::from(from_order(key).to_bits()),
        _ => word & !0xffff_ffff | u64::from(key),
    }
}

/// One counting pass. `UNROLL` 1 is production's loop; 2 and 4 load every offset of a group before
/// storing any, the later keys of a bucket met earlier in the group adding the earlier ones, so a
/// run of keys in one bucket waits on one store-to-load forward per group.
#[inline(never)]
fn scatter<const RAW_IN: bool, const RAW_OUT: bool, const UNROLL: usize>(
    src: &[Key],
    dst: &mut [Key],
    offsets: &mut [u32],
    shift: u32,
    mask: u32,
) {
    assert!(dst.len() >= src.len() && offsets.len() > mask as usize);
    let n = src.len();
    let (from, to) = (src.as_ptr().cast::<u64>(), dst.as_mut_ptr().cast::<u64>());
    let mut i = 0;
    // SAFETY: pairs are 8 bytes without padding; every slot is below `n` ≤ `dst.len()` because the
    // offsets are this digit's prefix sums of these keys; buckets are at most `mask`.
    unsafe {
        if UNROLL == 2 {
            while i + 2 <= n {
                let (w0, w1) = (from.add(i).read_unaligned(), from.add(i + 1).read_unaligned());
                let (k0, k1) = (word_key::<RAW_IN>(w0), word_key::<RAW_IN>(w1));
                let (b0, b1) = (((k0 >> shift) & mask) as usize, ((k1 >> shift) & mask) as usize);
                let o0 = *offsets.get_unchecked(b0);
                let o1 = offsets.get_unchecked(b1).wrapping_add(u32::from(b0 == b1));
                *offsets.get_unchecked_mut(b0) = o0.wrapping_add(1);
                *offsets.get_unchecked_mut(b1) = o1.wrapping_add(1);
                to.add(o0 as usize).write_unaligned(word_out::<RAW_IN, RAW_OUT>(w0, k0));
                to.add(o1 as usize).write_unaligned(word_out::<RAW_IN, RAW_OUT>(w1, k1));
                i += 2;
            }
        } else if UNROLL == 4 {
            while i + 4 <= n {
                let w: [u64; 4] = std::array::from_fn(|j| from.add(i + j).read_unaligned());
                let k: [u32; 4] = std::array::from_fn(|j| word_key::<RAW_IN>(w[j]));
                let b: [usize; 4] = std::array::from_fn(|j| ((k[j] >> shift) & mask) as usize);
                let o0 = *offsets.get_unchecked(b[0]);
                let o1 = offsets.get_unchecked(b[1]).wrapping_add(u32::from(b[0] == b[1]));
                let o2 = offsets.get_unchecked(b[2]).wrapping_add(u32::from(b[0] == b[2]) + u32::from(b[1] == b[2]));
                let o3 = offsets
                    .get_unchecked(b[3])
                    .wrapping_add(u32::from(b[0] == b[3]) + u32::from(b[1] == b[3]) + u32::from(b[2] == b[3]));
                *offsets.get_unchecked_mut(b[0]) = o0.wrapping_add(1);
                *offsets.get_unchecked_mut(b[1]) = o1.wrapping_add(1);
                *offsets.get_unchecked_mut(b[2]) = o2.wrapping_add(1);
                *offsets.get_unchecked_mut(b[3]) = o3.wrapping_add(1);
                for (j, o) in [o0, o1, o2, o3].into_iter().enumerate() {
                    to.add(o as usize).write_unaligned(word_out::<RAW_IN, RAW_OUT>(w[j], k[j]));
                }
                i += 4;
            }
        }
        while i < n {
            let word = from.add(i).read_unaligned();
            let key = word_key::<RAW_IN>(word);
            let slot = offsets.get_unchecked_mut(((key >> shift) & mask) as usize);
            let at = *slot;
            *slot = at.wrapping_add(1);
            to.add(at as usize).write_unaligned(word_out::<RAW_IN, RAW_OUT>(word, key));
            i += 1;
        }
    }
}

/// The order word's flip applied to a pair read as one little-endian word: `order` is an
/// involution (`x ^ 0x7fff_ffff` for a clear sign bit, `x` for a set one), so the same three
/// operations turn a key into its word and back, and the index half is left alone.
#[inline(always)]
fn flip(word: u64) -> u64 {
    const { assert!(cfg!(target_endian = "little")) };
    word ^ u64::from(((word as u32 as i32 >> 31) as u32 >> 1) ^ 0x7fff_ffff)
}

/// `radix` reworked: histograms bucket-major (`counts[bucket][digit]`, four lanes) so the prefix
/// sums of every digit run as one vector loop; each pass monomorphised on its digit (shift by a
/// constant); keys flipped on the whole 8-byte word (`flip`).
pub fn radix2<const BUCKETS: usize, const DIGITS: usize, const UNROLL: usize, const TIMED: bool, const SPLIT: bool>(
    keys: &mut Vec<Key>,
    scratch: &mut Scratch,
) {
    let bits = BUCKETS.trailing_zeros();
    let n = keys.len();
    if n < 2 {
        return;
    }
    scratch.pairs.resize(n, (0.0, 0));
    let start = if TIMED { ticks() } else { 0 };
    if nearly(keys) && insertion(keys, 2 * n) {
        return;
    }
    let probed = if TIMED { ticks() } else { 0 };
    let mask = BUCKETS as u32 - 1;
    let mut counts = [[0u32; 4]; BUCKETS];
    // With three digits the top digit of every other key is counted in the spare lane; with four,
    // apart.
    let mut odd = [0u32; BUCKETS];
    let top = (DIGITS as u32 - 1) * bits;
    let (pairs, last) = keys.as_chunks::<2>();
    for [(a, _), (b, _)] in pairs {
        let (a, b) = (order(*a), order(*b));
        for d in 0..DIGITS {
            let count = &mut counts[((a >> (d as u32 * bits)) & mask) as usize][d];
            *count = count.wrapping_add(1);
        }
        for d in 0..DIGITS - 1 {
            let count = &mut counts[((b >> (d as u32 * bits)) & mask) as usize][d];
            *count = count.wrapping_add(1);
        }
        let bucket = ((b >> top) & mask) as usize;
        let count = match (DIGITS < 4, SPLIT) {
            (true, _) => &mut counts[bucket][3],
            (false, true) => &mut odd[bucket],
            (false, false) => &mut counts[bucket][DIGITS - 1],
        };
        *count = count.wrapping_add(1);
    }
    for &(key, _) in last {
        let word = order(key);
        for d in 0..DIGITS {
            let count = &mut counts[((word >> (d as u32 * bits)) & mask) as usize][d];
            *count = count.wrapping_add(1);
        }
    }
    let counted = if TIMED { ticks() } else { 0 };
    let first = order(keys[0].0);
    let mut active = [0usize; 4];
    let mut steps = 0;
    for d in 0..DIGITS {
        let bucket = ((first >> (d as u32 * bits)) & mask) as usize;
        let more = match d == DIGITS - 1 {
            true if DIGITS < 4 => counts[bucket][3],
            true if SPLIT => odd[bucket],
            _ => 0,
        };
        if counts[bucket][d].wrapping_add(more) != n as u32 {
            active[steps] = d;
            steps += 1;
        }
    }
    // Every digit's prefix sums at once, four lanes a bucket.
    let add = |a: [u32; 4], b: [u32; 4]| -> [u32; 4] { std::array::from_fn(|lane| a[lane].wrapping_add(b[lane])) };
    // The odd keys' top-digit counts folded in first, in a loop of their own: folded inside the
    // prefix loop LLVM moves the fold onto the sums' dependency chain.
    if DIGITS == 4 && SPLIT {
        for (bucket, &more) in counts.iter_mut().zip(&odd) {
            bucket[3] = bucket[3].wrapping_add(more);
        }
    }
    let mut sum = [0u32; 4];
    for bucket in counts.iter_mut() {
        let count = *bucket;
        let count = if DIGITS < 4 { add(count, [0, 0, count[3], 0]) } else { count };
        *bucket = sum;
        sum = add(sum, count);
    }
    let summed = if TIMED { ticks() } else { 0 };
    let offsets = counts.as_flattened_mut();
    let (mut src, mut dst) = (&mut keys[..], &mut scratch.pairs[..n]);
    for (step, &d) in active[..steps].iter().enumerate() {
        let (raw_in, raw_out) = (step == 0, step == steps - 1);
        macro_rules! pass {
            ($d:literal) => {
                match (raw_in, raw_out) {
                    (true, true) => scatter2::<true, true, BUCKETS, $d, UNROLL>(src, dst, offsets),
                    (true, false) => scatter2::<true, false, BUCKETS, $d, UNROLL>(src, dst, offsets),
                    (false, true) => scatter2::<false, true, BUCKETS, $d, UNROLL>(src, dst, offsets),
                    (false, false) => scatter2::<false, false, BUCKETS, $d, UNROLL>(src, dst, offsets),
                }
            };
        }
        match d {
            0 => pass!(0),
            1 => pass!(1),
            2 => pass!(2),
            _ => pass!(3),
        }
        std::mem::swap(&mut src, &mut dst);
    }
    if TIMED {
        let after = ticks();
        PHASES[0].fetch_add(probed - start, Relaxed);
        PHASES[1].fetch_add(counted - probed, Relaxed);
        PHASES[2].fetch_add(summed - counted, Relaxed);
        PHASES[3].fetch_add(after - summed, Relaxed);
        PHASES[4].fetch_add(n as u64, Relaxed);
    }
    if steps % 2 == 1 {
        std::mem::swap(keys, &mut scratch.pairs);
    }
}

/// One counting pass on digit `D` (offsets `offsets[bucket * 4 + D]`), each pair one 8-byte word,
/// flipped into its order word on the way in (`RAW_IN`) or back on the way out (`RAW_OUT`).
#[inline(never)]
fn scatter2<const RAW_IN: bool, const RAW_OUT: bool, const BUCKETS: usize, const D: usize, const UNROLL: usize>(
    src: &[Key],
    dst: &mut [Key],
    offsets: &mut [u32],
) {
    let (bits, mask) = (BUCKETS.trailing_zeros(), BUCKETS as u32 - 1);
    assert!(dst.len() >= src.len() && offsets.len() >= 4 * BUCKETS);
    let n = src.len();
    let (from, to) = (src.as_ptr().cast::<u64>(), dst.as_mut_ptr().cast::<u64>());
    let slot = |word: u64| (((word as u32) >> (D as u32 * bits)) & mask) as usize * 4 + D;
    let mut i = 0;
    // SAFETY: as `scatter`; the slot of a bucket ≤ `mask` is below `4 * BUCKETS` ≤ `offsets.len()`.
    unsafe {
        if UNROLL == 2 {
            while i + 2 <= n {
                let (mut w0, mut w1) = (from.add(i).read_unaligned(), from.add(i + 1).read_unaligned());
                if RAW_IN {
                    (w0, w1) = (flip(w0), flip(w1));
                }
                let (s0, s1) = (slot(w0), slot(w1));
                let o0 = *offsets.get_unchecked(s0);
                let o1 = offsets.get_unchecked(s1).wrapping_add(u32::from(s0 == s1));
                *offsets.get_unchecked_mut(s0) = o0.wrapping_add(1);
                *offsets.get_unchecked_mut(s1) = o1.wrapping_add(1);
                if RAW_OUT {
                    (w0, w1) = (flip(w0), flip(w1));
                }
                to.add(o0 as usize).write_unaligned(w0);
                to.add(o1 as usize).write_unaligned(w1);
                i += 2;
            }
        }
        while i < n {
            let mut word = from.add(i).read_unaligned();
            if RAW_IN {
                word = flip(word);
            }
            let slot = offsets.get_unchecked_mut(slot(word));
            let at = *slot;
            *slot = at.wrapping_add(1);
            if RAW_OUT {
                word = flip(word);
            }
            to.add(at as usize).write_unaligned(word);
            i += 1;
        }
    }
}

/// `radix` with `radix2`'s word flip and per-digit passes but production's digit-major histograms
/// (a pass's offsets contiguous: 2,048 of them are 8 KB, where `radix2`'s bucket-major rows spread
/// them over 32 KB), every digit's prefix sums interleaved in one loop.
pub fn radix3<const BUCKETS: usize, const DIGITS: usize, const TIMED: bool, const PROBE_LANES: bool>(
    keys: &mut Vec<Key>,
    scratch: &mut Scratch,
) {
    let bits = BUCKETS.trailing_zeros();
    let n = keys.len();
    if n < 2 {
        return;
    }
    scratch.pairs.resize(n, (0.0, 0));
    let start = if TIMED { ticks() } else { 0 };
    let few_descents = if PROBE_LANES { nearly_lanes(keys) } else { nearly(keys) };
    if few_descents && insertion(keys, 2 * n) {
        return;
    }
    let probed = if TIMED { ticks() } else { 0 };
    let mask = BUCKETS as u32 - 1;
    let mut counts = [[0u32; BUCKETS]; DIGITS];
    let mut odd = [0u32; BUCKETS];
    let top = (DIGITS as u32 - 1) * bits;
    let (pairs, last) = keys.as_chunks::<2>();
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
    let counted = if TIMED { ticks() } else { 0 };
    let first = order(keys[0].0);
    let mut active = [0usize; DIGITS];
    let mut steps = 0;
    for d in 0..DIGITS {
        let bucket = ((first >> (d as u32 * bits)) & mask) as usize;
        let more = if d == DIGITS - 1 { odd[bucket] } else { 0 };
        if counts[d][bucket].wrapping_add(more) != n as u32 {
            active[steps] = d;
            steps += 1;
        }
    }
    let mut sums = [0u32; DIGITS];
    for bucket in 0..BUCKETS {
        for d in 0..DIGITS {
            let more = if d == DIGITS - 1 { odd[bucket] } else { 0 };
            let count = counts[d][bucket].wrapping_add(more);
            counts[d][bucket] = sums[d];
            sums[d] = sums[d].wrapping_add(count);
        }
    }
    let summed = if TIMED { ticks() } else { 0 };
    let (mut src, mut dst) = (&mut keys[..], &mut scratch.pairs[..n]);
    for (step, &d) in active[..steps].iter().enumerate() {
        let (raw_in, raw_out) = (step == 0, step == steps - 1);
        let offsets = &mut counts[d];
        macro_rules! pass {
            ($d:literal) => {
                match (raw_in, raw_out) {
                    (true, true) => scatter3::<true, true, BUCKETS, $d>(src, dst, offsets),
                    (true, false) => scatter3::<true, false, BUCKETS, $d>(src, dst, offsets),
                    (false, true) => scatter3::<false, true, BUCKETS, $d>(src, dst, offsets),
                    (false, false) => scatter3::<false, false, BUCKETS, $d>(src, dst, offsets),
                }
            };
        }
        match d {
            0 => pass!(0),
            1 => pass!(1),
            2 => pass!(2),
            _ => pass!(3),
        }
        std::mem::swap(&mut src, &mut dst);
    }
    if TIMED {
        let after = ticks();
        PHASES[0].fetch_add(probed - start, Relaxed);
        PHASES[1].fetch_add(counted - probed, Relaxed);
        PHASES[2].fetch_add(summed - counted, Relaxed);
        PHASES[3].fetch_add(after - summed, Relaxed);
        PHASES[4].fetch_add(n as u64, Relaxed);
    }
    if steps % 2 == 1 {
        std::mem::swap(keys, &mut scratch.pairs);
    }
}

/// `scatter2` on one digit-major histogram.
#[inline(never)]
fn scatter3<const RAW_IN: bool, const RAW_OUT: bool, const BUCKETS: usize, const D: usize>(
    src: &[Key],
    dst: &mut [Key],
    offsets: &mut [u32; BUCKETS],
) {
    let (bits, mask) = (BUCKETS.trailing_zeros(), BUCKETS as u32 - 1);
    assert!(dst.len() >= src.len());
    let (from, to) = (src.as_ptr().cast::<u64>(), dst.as_mut_ptr().cast::<u64>());
    for i in 0..src.len() {
        // SAFETY: as `scatter`.
        unsafe {
            let mut word = from.add(i).read_unaligned();
            if RAW_IN {
                word = flip(word);
            }
            let slot = offsets.get_unchecked_mut((((word as u32) >> (D as u32 * bits)) & mask) as usize);
            let at = *slot;
            *slot = at.wrapping_add(1);
            if RAW_OUT {
                word = flip(word);
            }
            to.add(at as usize).write_unaligned(word);
        }
    }
}

/// `nearly` with the descents counted four neighbours to a register: `total_cmp`'s signed key of
/// each (three operations), one signed comparison, the masks summed.
fn nearly_lanes(keys: &[Key]) -> bool {
    let probe = keys.len().min(256);
    let tail = &keys[keys.len() - probe..];
    #[cfg(target_arch = "x86_64")]
    let (at, counted) = {
        let blocks = tail.len().saturating_sub(1) / 4;
        // SAFETY: SSE2 is baseline on x86-64; block `b` reads 16-byte groups of pairs below
        // `4 * b + 5` ≤ `tail.len()`.
        let counted = unsafe {
            use std::arch::x86_64::*;
            let words = tail.as_ptr().cast::<f32>();
            let total = |x: __m128i| _mm_xor_si128(x, _mm_srli_epi32::<1>(_mm_srai_epi32::<31>(x)));
            let mut sum = _mm_setzero_si128();
            for block in 0..blocks {
                let w = words.add(8 * block);
                let a = _mm_shuffle_ps::<0b10_00_10_00>(_mm_loadu_ps(w), _mm_loadu_ps(w.add(4)));
                let b = _mm_shuffle_ps::<0b10_00_10_00>(_mm_loadu_ps(w.add(2)), _mm_loadu_ps(w.add(6)));
                let rises = _mm_cmpgt_epi32(total(_mm_castps_si128(b)), total(_mm_castps_si128(a)));
                sum = _mm_sub_epi32(sum, rises);
            }
            std::mem::transmute::<__m128i, [u32; 4]>(sum).iter().sum::<u32>() as usize
        };
        (4 * blocks, counted)
    };
    #[cfg(not(target_arch = "x86_64"))]
    let (at, counted) = (0, 0);
    let descents = counted + tail[at..].windows(2).filter(|pair| order(pair[1].0) < order(pair[0].0)).count();
    descents * 4 <= probe
}
