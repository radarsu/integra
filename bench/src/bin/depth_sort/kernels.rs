//! Research candidates for the stable descending sort of (f32 key, u32 index) pairs. The winner
//! lives in `crates/render/src/sort.rs`; these stay so their numbers can be reproduced
//! (`DEPTH_RESEARCH=1`).

use super::common::{Key, Scratch};

/// Unsigned integers whose ascending order is `total_cmp`'s descending order (Herf's float flip,
/// inverted).
#[inline(always)]
pub fn order_bits(value: f32) -> u32 {
    let bits = value.to_bits();
    !(bits ^ (((bits as i32 >> 31) as u32) | 0x8000_0000))
}

#[inline(always)]
pub fn from_order_bits(order: u32) -> f32 {
    let t = !order;
    f32::from_bits(t ^ (!((t as i32 >> 31) as u32) | 0x8000_0000))
}

/// Keys packed as `order << 32 | index`, sorted as integers by `sort`. When the indices rise in
/// push order (every caller) the packed words are distinct and their order is the stable order;
/// otherwise positions stand in for the indices and the pairs are gathered afterwards.
#[inline(always)]
fn packed(keys: &mut [Key], scratch: &mut Scratch, sort: impl FnOnce(&mut [u64])) {
    let n = keys.len();
    if n < 2 {
        return;
    }
    let wide = &mut scratch.wide;
    wide.clear();
    let (mut sorted, mut rising) = (true, true);
    let (mut last_order, mut last_index) = (order_bits(keys[0].0), keys[0].1);
    wide.push(u64::from(last_order) << 32 | u64::from(last_index));
    for &(key, index) in &keys[1..] {
        let order = order_bits(key);
        sorted &= order >= last_order;
        rising &= index > last_index;
        (last_order, last_index) = (order, index);
        wide.push(u64::from(order) << 32 | u64::from(index));
    }
    if sorted {
        return;
    }
    if rising {
        sort(wide);
        for (key, &word) in keys.iter_mut().zip(wide.iter()) {
            *key = (from_order_bits((word >> 32) as u32), word as u32);
        }
    } else {
        for (position, word) in wide.iter_mut().enumerate() {
            *word = (*word & !0xffff_ffff) | position as u64;
        }
        sort(wide);
        scratch.pairs.clear();
        scratch.pairs.extend_from_slice(keys);
        for (key, &word) in keys.iter_mut().zip(wide.iter()) {
            *key = scratch.pairs[word as u32 as usize];
        }
    }
}

fn insertion(v: &mut [u64]) {
    for i in 1..v.len() {
        let x = v[i];
        let mut j = i;
        while j > 0 && v[j - 1] > x {
            v[j] = v[j - 1];
            j -= 1;
        }
        v[j] = x;
    }
}

pub fn packed_insertion(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    packed(keys, scratch, insertion);
}

pub fn packed_unstable(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    packed(keys, scratch, |v| v.sort_unstable());
}

pub fn packed_stable(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    packed(keys, scratch, |v| v.sort());
}

/// Whether the order words never fall: the pairs are already in stable descending order.
#[inline(always)]
fn presorted(keys: &[Key]) -> bool {
    keys.windows(2).all(|pair| order_bits(pair[0].0) <= order_bits(pair[1].0))
}

/// LSD radix over `DIGITS` digits of `BUCKETS` values, the key transformed while it is first
/// scattered and back while it is last scattered; constant digits skipped.
pub fn radix<const BUCKETS: usize, const DIGITS: usize>(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    let n = keys.len();
    if n < 2 || presorted(keys) {
        return;
    }
    let bits = BUCKETS.trailing_zeros();
    let mask = (BUCKETS - 1) as u32;
    let mut counts = [[0u32; BUCKETS]; DIGITS];
    for &(key, _) in keys.iter() {
        let order = order_bits(key);
        for (d, histogram) in counts.iter_mut().enumerate() {
            let count = &mut histogram[((order >> (d as u32 * bits)) & mask) as usize];
            *count = count.wrapping_add(1);
        }
    }
    let first = order_bits(keys[0].0);
    let mut active = [0usize; DIGITS];
    let mut steps = 0;
    for (d, histogram) in counts.iter().enumerate() {
        if histogram[((first >> (d as u32 * bits)) & mask) as usize] != n as u32 {
            active[steps] = d;
            steps += 1;
        }
    }
    scratch.pairs.resize(n, (0.0, 0));
    for (step, &d) in active[..steps].iter().enumerate() {
        let histogram = &mut counts[d];
        let mut offset = 0;
        for count in histogram.iter_mut() {
            let end = offset + *count;
            *count = offset;
            offset = end;
        }
        let shift = d as u32 * bits;
        let (raw_in, raw_out) = (step == 0, step == steps - 1);
        let src = &keys[..];
        let dst = &mut scratch.pairs[..];
        match (raw_in, raw_out) {
            (true, true) => scatter::<true, true>(src, dst, histogram, shift, mask),
            (true, false) => scatter::<true, false>(src, dst, histogram, shift, mask),
            (false, true) => scatter::<false, true>(src, dst, histogram, shift, mask),
            (false, false) => scatter::<false, false>(src, dst, histogram, shift, mask),
        }
        std::mem::swap(keys, &mut scratch.pairs);
    }
}

#[inline(always)]
fn scatter<const RAW_IN: bool, const RAW_OUT: bool>(
    src: &[Key],
    dst: &mut [Key],
    offsets: &mut [u32],
    shift: u32,
    mask: u32,
) {
    for &(key, index) in src {
        let order = if RAW_IN { order_bits(key) } else { key.to_bits() };
        let bucket = ((order >> shift) & mask) as usize;
        let at = offsets[bucket] as usize;
        offsets[bucket] = offsets[bucket].wrapping_add(1);
        dst[at] = if RAW_IN && RAW_OUT {
            (key, index)
        } else {
            (if RAW_OUT { from_order_bits(order) } else { f32::from_bits(order) }, index)
        };
    }
}

/// Tiny lists, insertion straight on the pairs: the inserted key's word computed once, and the
/// word of the greatest-so-far carried so ordered input costs one transform per key.
pub fn tiny_pairs(keys: &mut Vec<Key>, _: &mut Scratch) {
    let n = keys.len();
    if n < 2 {
        return;
    }
    let mut last = order_bits(keys[0].0);
    for i in 1..n {
        let key = keys[i];
        let word = order_bits(key.0);
        if word >= last {
            last = word;
            continue;
        }
        let mut j = i - 1;
        keys[i] = keys[j];
        while j > 0 && order_bits(keys[j - 1].0) > word {
            keys[j] = keys[j - 1];
            j -= 1;
        }
        keys[j] = key;
    }
}

/// Tiny lists packed as `order << 32 | index` in a stack buffer, ordered and strictly reversed
/// input caught while packing, else insertion on the words and unpacked.
pub fn tiny_packed(keys: &mut Vec<Key>, _: &mut Scratch) {
    let n = keys.len();
    if n < 2 {
        return;
    }
    assert!(n <= 64);
    let mut words = [0u64; 64];
    let (mut sorted, mut falling, mut rising_index) = (true, true, true);
    let mut last = order_bits(keys[0].0);
    let mut last_index = keys[0].1;
    words[0] = u64::from(last) << 32 | u64::from(last_index);
    for i in 1..n {
        let (key, index) = keys[i];
        let word = order_bits(key);
        sorted &= word >= last;
        falling &= word < last;
        rising_index &= index > last_index;
        (last, last_index) = (word, index);
        words[i] = u64::from(word) << 32 | u64::from(index);
    }
    if sorted {
        return;
    }
    if falling {
        keys.reverse();
        return;
    }
    if !rising_index {
        keys.sort_by_key(|&(key, _)| order_bits(key));
        return;
    }
    let words = &mut words[..n];
    for i in 1..n {
        let word = words[i];
        let mut j = i;
        while j > 0 && words[j - 1] > word {
            words[j] = words[j - 1];
            j -= 1;
        }
        words[j] = word;
    }
    for (key, &word) in keys.iter_mut().zip(words.iter()) {
        *key = (from_order_bits((word >> 32) as u32), word as u32);
    }
}

/// Tiny lists: the keys' words in a parallel stack array, insertion moving both, no unpacking.
pub fn tiny_parallel(keys: &mut Vec<Key>, _: &mut Scratch) {
    let n = keys.len();
    if n < 2 {
        return;
    }
    assert!(n <= 64);
    let mut words = [0u32; 64];
    let mut sorted = true;
    words[0] = order_bits(keys[0].0);
    for i in 1..n {
        words[i] = order_bits(keys[i].0);
        sorted &= words[i] >= words[i - 1];
    }
    if sorted {
        return;
    }
    for i in 1..n {
        let (word, key) = (words[i], keys[i]);
        let mut j = i;
        while j > 0 && words[j - 1] > word {
            words[j] = words[j - 1];
            keys[j] = keys[j - 1];
            j -= 1;
        }
        words[j] = word;
        keys[j] = key;
    }
}

/// `total_cmp`'s own key: signed integers in the float's total order (three operations).
#[inline(always)]
fn total_bits(value: f32) -> i32 {
    let bits = value.to_bits() as i32;
    bits ^ (((bits >> 31) as u32) >> 1) as i32
}

/// As `tiny_pairs`, each neighbour compared afresh (no carried word, so no dependency chain on
/// ordered input) with `order_bits`.
pub fn tiny_fresh(keys: &mut Vec<Key>, _: &mut Scratch) {
    for i in 1..keys.len() {
        let key = keys[i];
        let word = order_bits(key.0);
        if order_bits(keys[i - 1].0) <= word {
            continue;
        }
        let mut j = i - 1;
        keys[i] = keys[j];
        while j > 0 && order_bits(keys[j - 1].0) > word {
            keys[j] = keys[j - 1];
            j -= 1;
        }
        keys[j] = key;
    }
}

/// As `tiny_fresh` with `total_cmp`'s three-operation signed key, greatest first.
pub fn tiny_signed(keys: &mut Vec<Key>, _: &mut Scratch) {
    for i in 1..keys.len() {
        let key = keys[i];
        let word = total_bits(key.0);
        if total_bits(keys[i - 1].0) >= word {
            continue;
        }
        let mut j = i - 1;
        keys[i] = keys[j];
        while j > 0 && total_bits(keys[j - 1].0) < word {
            keys[j] = keys[j - 1];
            j -= 1;
        }
        keys[j] = key;
    }
}

/// Whether `a` sorts strictly before `b` (greater in `total_cmp` order): one float comparison
/// decides every pair that differs as ordinary numbers, the order words only ties, signed zeros
/// and NaNs.
#[inline(always)]
fn before(a: f32, b: f32) -> bool {
    if a > b {
        true
    } else if a < b {
        false
    } else {
        order_bits(a) < order_bits(b)
    }
}

/// As `tiny_fresh`, compared with `before`.
pub fn tiny_float(keys: &mut Vec<Key>, _: &mut Scratch) {
    for i in 1..keys.len() {
        let key = keys[i];
        if !before(key.0, keys[i - 1].0) {
            continue;
        }
        let mut j = i - 1;
        keys[i] = keys[j];
        while j > 0 && before(key.0, keys[j - 1].0) {
            keys[j] = keys[j - 1];
            j -= 1;
        }
        keys[j] = key;
    }
}

/// As `radix`, the digits counted into two sets of histograms (even and odd keys), summed before
/// the passes: runs of equal digits no longer wait on one counter's store (Herf's and Satish et
/// al.'s remedy for store-to-load forwarding stalls on skewed keys).
pub fn radix_split<const BUCKETS: usize, const DIGITS: usize>(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    let n = keys.len();
    if n < 2 || presorted(keys) {
        return;
    }
    let bits = BUCKETS.trailing_zeros();
    let mask = (BUCKETS - 1) as u32;
    let mut counts = [[[0u32; BUCKETS]; DIGITS]; 2];
    let (pairs, rest) = keys.as_chunks::<2>();
    for pair in pairs {
        for (copy, &(key, _)) in pair.iter().enumerate() {
            let order = order_bits(key);
            for (d, histogram) in counts[copy].iter_mut().enumerate() {
                let count = &mut histogram[((order >> (d as u32 * bits)) & mask) as usize];
                *count = count.wrapping_add(1);
            }
        }
    }
    for &(key, _) in rest {
        let order = order_bits(key);
        for (d, histogram) in counts[0].iter_mut().enumerate() {
            let count = &mut histogram[((order >> (d as u32 * bits)) & mask) as usize];
            *count = count.wrapping_add(1);
        }
    }
    let [mut counts, odd] = counts;
    for (histogram, other) in counts.iter_mut().zip(&odd) {
        for (count, &more) in histogram.iter_mut().zip(other) {
            *count = count.wrapping_add(more);
        }
    }
    let first = order_bits(keys[0].0);
    let mut active = [0usize; DIGITS];
    let mut steps = 0;
    for (d, histogram) in counts.iter().enumerate() {
        if histogram[((first >> (d as u32 * bits)) & mask) as usize] != n as u32 {
            active[steps] = d;
            steps += 1;
        }
    }
    scratch.pairs.resize(n, (0.0, 0));
    for (step, &d) in active[..steps].iter().enumerate() {
        let histogram = &mut counts[d];
        let mut offset = 0;
        for count in histogram.iter_mut() {
            let end = offset + *count;
            *count = offset;
            offset = end;
        }
        let shift = d as u32 * bits;
        let (raw_in, raw_out) = (step == 0, step == steps - 1);
        let src = &keys[..];
        let dst = &mut scratch.pairs[..];
        match (raw_in, raw_out) {
            (true, true) => scatter::<true, true>(src, dst, histogram, shift, mask),
            (true, false) => scatter::<true, false>(src, dst, histogram, shift, mask),
            (false, true) => scatter::<false, true>(src, dst, histogram, shift, mask),
            (false, false) => scatter::<false, false>(src, dst, histogram, shift, mask),
        }
        std::mem::swap(keys, &mut scratch.pairs);
    }
}

/// Integra's small path with its packed words on the stack, and the distance (mod 4 KiB) from the
/// keys to that buffer reported once per size (`DEPTH_ALIAS=1`): loads and stores 4 KiB apart
/// look dependent to the core (4K aliasing).
pub fn small_stack(keys: &mut Vec<Key>, _: &mut Scratch) {
    let n = keys.len();
    if n < 2 || n > 192 {
        return;
    }
    let mut buffer = [std::mem::MaybeUninit::<u64>::uninit(); 192];
    if std::env::var_os("DEPTH_ALIAS").is_some() {
        eprintln!("n={n} gap={}", (buffer.as_ptr() as usize).wrapping_sub(keys.as_ptr() as usize) & 4095);
    }
    let pack = |(key, index): (f32, u32)| u64::from(order_bits(key)) << 32 | u64::from(index);
    buffer[0].write(pack(keys[0]));
    for (slot, &pair) in buffer[1..].iter_mut().zip(&keys[1..]) {
        slot.write(pack(pair));
    }
    // SAFETY: the loop above wrote the first `n` ≤ 192 words.
    let words = unsafe { &mut *(&raw mut buffer[..n] as *mut [u64]) };
    words.sort_unstable();
    for (key, &word) in keys.iter_mut().zip(words.iter()) {
        *key = (from_order_bits((word >> 32) as u32), word as u32);
    }
}

/// Up to eight keys as `order << 32 | position` words (distinct, so their order is the stable
/// one whatever the indices), padded with `u64::MAX`, sorted by a branch-free network (Batcher's
/// odd-even merge, 19 compare-exchanges in six layers), and the pairs gathered back by position.
/// Longer lists: `tiny_signed`.
pub fn tiny_network(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    let n = keys.len();
    if n > 8 {
        return tiny_signed(keys, scratch);
    }
    network8(keys);
}

#[inline(always)]
fn network8(keys: &mut [Key]) {
    let n = keys.len();
    // Each pair as one 8-byte word (little-endian: the key's bits low), loaded and stored whole.
    let at = keys.as_mut_ptr().cast::<u64>();
    let mut pairs = [0u64; 8];
    let mut w = [u64::MAX; 8];
    for i in 0..8 {
        if i < n {
            // SAFETY: `i` < `n` pairs of 8 bytes each.
            pairs[i] = unsafe { at.add(i).read_unaligned() };
            w[i] = u64::from(order_bits(f32::from_bits(pairs[i] as u32))) << 32 | i as u64;
        }
    }
    macro_rules! exchange {
        ($($a:literal $b:literal),*) => { $( let (low, high) = (w[$a].min(w[$b]), w[$a].max(w[$b])); w[$a] = low; w[$b] = high; )* };
    }
    exchange!(0 1, 2 3, 4 5, 6 7, 0 2, 1 3, 4 6, 5 7, 1 2, 5 6, 0 4, 1 5, 2 6, 3 7, 2 4, 3 5, 1 2, 3 4, 5 6);
    for i in 0..8 {
        if i < n {
            // SAFETY: as above.
            unsafe { at.add(i).write_unaligned(pairs[(w[i] & 7) as usize]) };
        }
    }
}

/// `tiny_network` after a scan that ends ordered lists (the standard sorts' cheap case).
pub fn tiny_network_scan(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    let n = keys.len();
    if n > 8 {
        return tiny_signed(keys, scratch);
    }
    if keys.windows(2).all(|pair| total_bits(pair[0].0) >= total_bits(pair[1].0)) {
        return;
    }
    network8(keys);
}

/// Up to twenty keys as `order << 32 | position` words on the stack, insertion on the words
/// without a run scan, the pairs gathered back by position.
pub fn tiny_words(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    let n = keys.len();
    if n > 20 {
        return tiny_signed(keys, scratch);
    }
    let mut pairs = [(0.0f32, 0u32); 20];
    pairs[..n].copy_from_slice(keys);
    let mut words = [0u64; 20];
    for (i, (word, &(key, _))) in words.iter_mut().zip(&pairs[..n]).enumerate() {
        *word = u64::from(order_bits(key)) << 32 | i as u64;
    }
    let words = &mut words[..n];
    for i in 1..n {
        let word = words[i];
        let mut j = i;
        while j > 0 && words[j - 1] > word {
            words[j] = words[j - 1];
            j -= 1;
        }
        words[j] = word;
    }
    for (key, &word) in keys.iter_mut().zip(words.iter()) {
        *key = pairs[(word & 31) as usize];
    }
}

/// Insertion in place on the pairs as 8-byte words (one load and one store a move, as the
/// standard library's `copy_nonoverlapping` of a pair does), compared by `total_cmp`'s signed
/// key of the low half. Longer than twenty: `tiny_signed`.
pub fn tiny_word_insert(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    let n = keys.len();
    if n > 20 {
        return tiny_signed(keys, scratch);
    }
    let words = keys.as_mut_ptr().cast::<u64>();
    let key = |word: u64| total_bits(f32::from_bits(word as u32));
    for i in 1..n {
        // SAFETY: every index read or written is at most `i` < `n`, pairs of 8 bytes each.
        unsafe {
            let word = words.add(i).read_unaligned();
            let k = key(word);
            let mut before = words.add(i - 1).read_unaligned();
            if key(before) >= k {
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

/// `tiny_word_insert` with the least key of the sorted prefix carried in a register (inserting a
/// greater key leaves it last), so an ordered list costs one load and one transform a key.
pub fn tiny_word_carry(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    let n = keys.len();
    if n > 20 {
        return tiny_signed(keys, scratch);
    }
    if n < 2 {
        return;
    }
    let words = keys.as_mut_ptr().cast::<u64>();
    let key = |word: u64| total_bits(f32::from_bits(word as u32));
    // SAFETY: every index read or written is below `n`, pairs of 8 bytes each.
    unsafe {
        let mut last = key(words.read_unaligned());
        for i in 1..n {
            let word = words.add(i).read_unaligned();
            let k = key(word);
            if last >= k {
                last = k;
                continue;
            }
            let mut j = i;
            loop {
                words.add(j).write_unaligned(words.add(j - 1).read_unaligned());
                j -= 1;
                if j == 0 || key(words.add(j - 1).read_unaligned()) >= k {
                    break;
                }
            }
            words.add(j).write_unaligned(word);
        }
    }
}

/// Tiny lists without the separate leading-run scan: insertion on the pairs as 8-byte words whose
/// test for a key already in place is the scan's own (two integer comparisons for a non-negative
/// key, the order words otherwise), `total_cmp`'s signed key only once a key moves. Longer than
/// twenty: `tiny_signed`.
pub fn tiny_fused(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    let n = keys.len();
    if n > 20 {
        return tiny_signed(keys, scratch);
    }
    let words = keys.as_mut_ptr().cast::<u64>();
    let key = |word: u64| total_bits(f32::from_bits(word as u32));
    let in_order = |a: u64, b: u64| {
        let (x, y) = (a as u32 as i32, b as u32 as i32);
        (x >= y && x >= 0) || order_bits(f32::from_bits(a as u32)) <= order_bits(f32::from_bits(b as u32))
    };
    for i in 1..n {
        // SAFETY: every index read or written is at most `i` < `n`, pairs of 8 bytes each.
        unsafe {
            let word = words.add(i).read_unaligned();
            let mut before = words.add(i - 1).read_unaligned();
            if in_order(before, word) {
                continue;
            }
            let k = key(word);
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
