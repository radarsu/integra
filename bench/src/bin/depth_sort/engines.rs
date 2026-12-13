//! The sorts the arenas time, native and WASM alike, and the contract each one answers to.

use crate::common::{Key, Scratch, Sorter, same};
use crate::{kernels, lab, previous, production};
use bevy_math::FloatOrd;

#[derive(Clone, Copy, PartialEq)]
pub enum Contract {
    /// Must produce integra's order exactly.
    Exact,
    /// Stable, ordered by `FloatOrd` (NaN least, -0 = +0): integra's order where neither appears.
    StableFloatOrd,
    /// Unstable, ordered by `FloatOrd`: any order whose keys never rise under it.
    UnstableFloatOrd,
}

/// Bevy's phase sort: `sort_unstable_by_key` on a `FloatOrd` key (back to front, so negated, as
/// `Transparent3d::sort_key` does).
fn bevy_unstable(keys: &mut Vec<Key>, _: &mut Scratch) {
    keys.sort_unstable_by_key(|&(depth, _)| FloatOrd(-depth));
}

/// Bevy's key at integra's stability: `sort_by_key`.
fn bevy_stable(keys: &mut Vec<Key>, _: &mut Scratch) {
    keys.sort_by_key(|&(depth, _)| FloatOrd(-depth));
}

/// Bevy's unstable phase sort brought up to integra's stability: the index as a tiebreak in the key,
/// the cheapest change that makes the standard unstable sort keep equal depths in push order.
fn bevy_indexed(keys: &mut Vec<Key>, _: &mut Scratch) {
    keys.sort_unstable_by_key(|&(depth, index)| (FloatOrd(-depth), index));
}

/// The standard stable sort at integra's exact order (`total_cmp`).
fn bevy_total(keys: &mut Vec<Key>, _: &mut Scratch) {
    keys.sort_by(|a, b| b.0.total_cmp(&a.0));
}

fn radsort(keys: &mut Vec<Key>, _: &mut Scratch) {
    // Negation flips the sign bit, which reverses radsort's total float order exactly.
    radsort::sort_by_key(keys, |&(depth, _)| -depth);
}

fn previous(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    previous::stable_descending(keys, &mut scratch.pairs);
}

fn integra(keys: &mut Vec<Key>, scratch: &mut Scratch) {
    production::stable_descending(keys, &mut scratch.pairs);
}

/// The engines every run times, in the order the V8 harness names them.
pub const BASE: [(&str, Sorter, Contract); 7] = [
    ("integra", integra, Contract::Exact),
    ("previous", previous, Contract::Exact),
    ("bevy_unstable", bevy_unstable, Contract::UnstableFloatOrd),
    ("bevy_stable", bevy_stable, Contract::StableFloatOrd),
    ("bevy_total", bevy_total, Contract::Exact),
    ("radsort", radsort, Contract::Exact),
    ("bevy_indexed", bevy_indexed, Contract::StableFloatOrd),
];

/// Candidates kept so their numbers can be reproduced.
pub const RESEARCH: [(&str, Sorter, Contract); 38] = [
    ("tiny_pairs", kernels::tiny_pairs, Contract::Exact),
    ("tiny_packed", kernels::tiny_packed, Contract::Exact),
    ("tiny_fresh", kernels::tiny_fresh, Contract::Exact),
    ("tiny_signed", kernels::tiny_signed, Contract::Exact),
    ("tiny_float", kernels::tiny_float, Contract::Exact),
    ("tiny_parallel", kernels::tiny_parallel, Contract::Exact),
    ("packed_insertion", kernels::packed_insertion, Contract::Exact),
    ("packed_unstable", kernels::packed_unstable, Contract::Exact),
    ("packed_stable", kernels::packed_stable, Contract::Exact),
    ("radix8", kernels::radix::<256, 4>, Contract::Exact),
    ("radix11", kernels::radix::<2048, 3>, Contract::Exact),
    ("radix8_split", kernels::radix_split::<256, 4>, Contract::Exact),
    ("radix11_split", kernels::radix_split::<2048, 3>, Contract::Exact),
    ("small_stack", kernels::small_stack, Contract::Exact),
    ("tiny_network", kernels::tiny_network, Contract::Exact),
    ("tiny_network_scan", kernels::tiny_network_scan, Contract::Exact),
    ("tiny_words", kernels::tiny_words, Contract::Exact),
    ("tiny_word_insert", kernels::tiny_word_insert, Contract::Exact),
    ("tiny_word_carry", kernels::tiny_word_carry, Contract::Exact),
    ("lab8", lab::radix::<256, 4, 1, false>, Contract::Exact),
    ("lab8_pairs", lab::radix::<256, 4, 2, false>, Contract::Exact),
    ("lab8_quads", lab::radix::<256, 4, 4, false>, Contract::Exact),
    ("lab8_timed", lab::radix::<256, 4, 1, true>, Contract::Exact),
    ("lab11", lab::radix::<2048, 3, 1, false>, Contract::Exact),
    ("lab11_pairs", lab::radix::<2048, 3, 2, false>, Contract::Exact),
    ("lab11_quads", lab::radix::<2048, 3, 4, false>, Contract::Exact),
    ("lab8b", lab::radix2::<256, 4, 1, false, true>, Contract::Exact),
    ("lab8b_pairs", lab::radix2::<256, 4, 2, false, true>, Contract::Exact),
    ("lab8b_timed", lab::radix2::<256, 4, 1, true, true>, Contract::Exact),
    ("lab11b", lab::radix2::<2048, 3, 1, false, true>, Contract::Exact),
    ("lab11b_pairs", lab::radix2::<2048, 3, 2, false, true>, Contract::Exact),
    ("lab8c", lab::radix2::<256, 4, 1, false, false>, Contract::Exact),
    ("lab8c_pairs", lab::radix2::<256, 4, 2, false, false>, Contract::Exact),
    ("lab8d", lab::radix3::<256, 4, false, false>, Contract::Exact),
    ("lab11d", lab::radix3::<2048, 3, false, false>, Contract::Exact),
    ("lab8e", lab::radix3::<256, 4, false, true>, Contract::Exact),
    ("lab8e_timed", lab::radix3::<256, 4, true, true>, Contract::Exact),
    ("tiny_fused", kernels::tiny_fused, Contract::Exact),
];

/// Whether `got` honours `contract` for `input`, and whether it is integra's order exactly.
pub fn check(contract: Contract, input: &[Key], expected: &[Key], got: &[Key], special: bool) -> Result<bool, String> {
    if same(got, expected) {
        return Ok(true);
    }
    match contract {
        Contract::Exact => Err("differs from the stable total order".into()),
        Contract::StableFloatOrd => {
            let mut reference = input.to_vec();
            reference.sort_by_key(|&(depth, _)| FloatOrd(-depth));
            if special && same(got, &reference) { Ok(false) } else { Err("differs from stable FloatOrd".into()) }
        }
        Contract::UnstableFloatOrd => {
            let mut a: Vec<_> = got.iter().map(|k| (k.1, k.0.to_bits())).collect();
            let mut b: Vec<_> = input.iter().map(|k| (k.1, k.0.to_bits())).collect();
            a.sort_unstable();
            b.sort_unstable();
            let ordered = got.windows(2).all(|w| FloatOrd(-w[0].0) <= FloatOrd(-w[1].0));
            if a == b && ordered { Ok(false) } else { Err("not a FloatOrd ordering of the input".into()) }
        }
    }
}
