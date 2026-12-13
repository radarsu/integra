use std::hint::black_box;

use integra_math::{random::Rng, vec as math};
use integra_model::V3;

pub const MAX: usize = 4096;
pub const ZERO: [f32; 3] = [0.0; 3];
pub const MIN_SQUARE: f32 = f32::from_bits(0x2b8c_bcce);
pub type Input = [[f32; 3]; 2];
pub type Runner = fn(Op, &[Input], &mut [f32], usize);

#[derive(Clone, Copy)]
pub enum Op {
    Normalize,
    Length,
    Cross,
}

impl Op {
    pub fn width(self) -> usize {
        match self {
            Self::Length => 1,
            Self::Normalize | Self::Cross => 3,
        }
    }
}

pub const CASES: [(&str, Op); 8] = [
    ("normalize_wide", Op::Normalize),
    ("normalize_zero", Op::Normalize),
    ("normalize_cutoff", Op::Normalize),
    ("normalize_mixed", Op::Normalize),
    ("length_wide", Op::Length),
    ("length_scales", Op::Length),
    ("cross_wide", Op::Cross),
    ("cross_parallel", Op::Cross),
];

pub fn fixture(case: usize, inputs: &mut [Input]) {
    let mut rng = Rng::seeded(0xece4_0b50_b796_07da + case as u64);
    for (i, input) in inputs.iter_mut().enumerate() {
        let mut random = || std::array::from_fn(|_| rng.signed() * 8.0);
        let (mut a, mut b) = (random(), random());
        match case {
            1 => a = ZERO,
            2 => {
                // The one-item fixture starts below the cutoff; batches cover both sides.
                let offset = if i == 0 { -1 } else { rng.below(65) as i32 - 32 };
                a = [f32::from_bits(math::MIN_LENGTH.to_bits().wrapping_add_signed(offset)), -0.0, 0.0];
            }
            3 if rng.below(2) == 0 => a = a.map(|x| x * 1e-8),
            5 => {
                let scale = f32::from_bits((127 + rng.below(101) - 50) << 23);
                a = a.map(|x| x * scale);
            }
            7 => b = a.map(|x| x + rng.signed() * 1e-6),
            _ => {}
        }
        *input = [a, b];
    }
}

#[inline(always)]
fn previous_normalize(a: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len = math::length(a);
    if len > math::MIN_LENGTH && len.is_finite() { math::scale(a, 1.0 / len) } else { fallback }
}

#[inline(always)]
pub fn map<T: Copy>(input: &[Input], out: &mut [T], runs: usize, mut f: impl FnMut(Input) -> T) {
    // A single call is one call, not a one-trip loop: a loop the compiler vectorizes checks its
    // trip count before falling to the scalar code, which a lone call site never pays.
    if let ([one], [slot]) = (input, &mut *out) {
        for _ in 0..runs {
            *black_box(&mut *slot) = f(*black_box(one));
        }
        return;
    }
    for _ in 0..runs {
        for (&i, o) in black_box(input).iter().zip(black_box(&mut *out)) {
            *o = f(i);
        }
    }
}

#[inline(never)]
pub fn previous(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| previous_normalize(a, ZERO));
}

#[inline(never)]
pub fn production(op: Op, input: &[Input], out: &mut [f32], runs: usize) {
    match op {
        Op::Normalize => map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| V3::from(a).normalize().to_array()),
        Op::Length => map(input, out, runs, |[a, _]| V3::from(a).length()),
        Op::Cross => map(input, out.as_chunks_mut::<3>().0, runs, |[a, b]| V3::from(a).cross(V3::from(b)).to_array()),
    }
}

#[inline(never)]
pub fn float_guard(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| {
        let square = math::length_squared(a);
        if square >= MIN_SQUARE && square < f32::INFINITY { math::scale(a, 1.0 / square.sqrt()) } else { ZERO }
    });
}

#[cfg(target_arch = "wasm32")]
#[inline(never)]
pub fn square_guard(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| {
        let square = math::length_squared(a);
        let valid =
            square.to_bits().wrapping_sub(MIN_SQUARE.to_bits()) < f32::INFINITY.to_bits() - MIN_SQUARE.to_bits();
        if valid { math::scale(a, 1.0 / square.sqrt()) } else { ZERO }
    });
}

#[inline(never)]
pub fn branchless(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| {
        let square = math::length_squared(a);
        let result = math::scale(a, 1.0 / square.sqrt());
        let usable =
            square.to_bits().wrapping_sub(MIN_SQUARE.to_bits()) < f32::INFINITY.to_bits() - MIN_SQUARE.to_bits();
        let mask = 0u32.wrapping_sub(u32::from(usable));
        result.map(|v| f32::from_bits(v.to_bits() & mask))
    });
}

// The cross tolerance is based on the magnitudes of its two products, since they can nearly
// cancel. For normalization, the fallback interval is defined by the rounded f32 length.
pub fn reference(op: Op, [a, b]: Input) -> [(f64, f64); 3] {
    let rounded = math::length(a);
    let usable = rounded > math::MIN_LENGTH && rounded.is_finite();
    let [x, y, z] = a.map(f64::from);
    let [u, v, w] = b.map(f64::from);
    let len = (x * x + y * y + z * z).sqrt();
    match op {
        Op::Normalize if usable => [x, y, z].map(|c| (c / len, 3e-7)),
        Op::Normalize => [(0.0, 0.0); 3],
        Op::Length => [(len, len * 2e-7), (0.0, 0.0), (0.0, 0.0)],
        Op::Cross => [(y * w, z * v), (z * u, x * w), (x * v, y * u)].map(|(p, q)| (p - q, 2e-7 * (p.abs() + q.abs()))),
    }
}

pub fn verify() -> u64 {
    let mut rng = Rng::seeded(731);
    let mut checksum = 0u64;
    let fallback = [0.125, -0.0, -3.0];
    let mut check = |a: [f32; 3]| {
        let old = previous_normalize(a, fallback).map(f32::to_bits);
        let (len, direction) = math::length_and_direction_or(a, fallback);
        let bits = direction.map(f32::to_bits);
        assert_eq!(old, bits, "{a:?}");
        assert_eq!(V3::from(a).normalize_or(V3::from(fallback)).to_array().map(f32::to_bits), old, "{a:?}");
        let old_len = math::length(a);
        assert!(len.to_bits() == old_len.to_bits() || len.is_nan() && old_len.is_nan());
        for word in bits {
            checksum = (checksum ^ u64::from(word)).wrapping_mul(0x100_0000_01b3);
        }
    };
    for offset in -8192..=8192 {
        let x = f32::from_bits(math::MIN_LENGTH.to_bits().wrapping_add_signed(offset));
        check([x, -0.0, 0.0]);
        check([0.0, -x, -0.0]);
        check([x, x * 0.001, -x * 0.0001]);
    }
    for _ in 0..1_000_000 {
        check(std::array::from_fn(|_| f32::from_bits(rng.next_u64() as u32)));
    }
    let edges = [0.0, -0.0, f32::from_bits(1), f32::MIN_POSITIVE, f32::MAX, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];
    for x in edges {
        for y in edges {
            for z in edges {
                check([x, y, z]);
            }
        }
    }
    checksum
}

// Research floors for the native trade-off between vectorized and branching normalizers.
// Both keep the vectorized loop's AoS gather and scatter but drop the square root and guard
// (`floor_copy`) or keep only one packed division (`floor_div`); they are not normalizers.
#[inline(never)]
pub fn floor_copy(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| math::scale(a, 2.0));
}

#[inline(never)]
pub fn floor_div(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| math::scale(a, 1.0 / (math::length_squared(a) + 1.0)));
}

#[cold]
#[inline(never)]
fn cold_zero() -> [f32; 3] {
    ZERO
}

// The production guard with the fallback kept out of line, so the loop branches.
#[inline(never)]
pub fn int_branch(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| {
        let square = math::length_squared(a);
        let valid =
            square.to_bits().wrapping_sub(MIN_SQUARE.to_bits()) < f32::INFINITY.to_bits() - MIN_SQUARE.to_bits();
        if valid { math::scale(a, 1.0 / square.sqrt()) } else { cold_zero() }
    });
}

// Float comparisons on the square with the square root hoisted, so the division is speculated
// in vector code and the scalar remainder still branches.
#[inline(never)]
pub fn float_hoisted(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| {
        let square = math::length_squared(a);
        let len = square.sqrt();
        let usable = (square >= MIN_SQUARE) & (square < f32::INFINITY);
        if usable { math::scale(a, 1.0 / len) } else { ZERO }
    });
}

// The production integer guard with the square root inside the guarded branch.
#[cfg(not(target_arch = "wasm32"))]
#[inline(never)]
pub fn square_guard(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| {
        let square = math::length_squared(a);
        let valid =
            square.to_bits().wrapping_sub(MIN_SQUARE.to_bits()) < f32::INFINITY.to_bits() - MIN_SQUARE.to_bits();
        if valid { math::scale(a, 1.0 / square.sqrt()) } else { ZERO }
    });
}

// Signed-integer form: positive finite squares at or above the cutoff are exactly the bit
// patterns in [MIN_SQUARE, INFINITY), and negative zero/NaN patterns are negative as i32.
#[inline(never)]
pub fn signed_guard(_: Op, input: &[Input], out: &mut [f32], runs: usize) {
    map(input, out.as_chunks_mut::<3>().0, runs, |[a, _]| {
        let square = math::length_squared(a);
        let len = square.sqrt();
        let bits = square.to_bits() as i32;
        let usable = (bits >= MIN_SQUARE.to_bits() as i32) & (bits < f32::INFINITY.to_bits() as i32);
        if usable { math::scale(a, 1.0 / len) } else { ZERO }
    });
}
