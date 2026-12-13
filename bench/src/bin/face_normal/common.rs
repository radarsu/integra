//! Fixtures, kernels and checks shared by the native and SIMD128 face-normal arenas.

use std::hint::black_box;

use integra_math::{random::Rng, vec as math};

pub const MAX: usize = 4096;
pub type Input = [[f32; 3]; 3];
pub type Runner = fn(&[Input], &mut [[f32; 3]], usize);
/// The first f32 square whose rounded root exceeds `MIN_LENGTH` (`vec::normalize_or`'s cutoff).
pub const MIN_SQUARE: f32 = f32::from_bits(0x2b8c_bcce);

/// `mixed`: ordinary triangles in a ±8 box. `degenerate`: coincident corners (exact zero
/// cross, the fallback). `tiny`: millimetre triangles whose doubled area straddles the cutoff.
/// `scales`: coordinates from 2⁻⁴⁰ to 2⁴⁰, squares underflowing and overflowing.
pub const CASES: [&str; 4] = ["mixed", "degenerate", "tiny", "scales"];

pub fn fixture(case: usize, inputs: &mut [Input]) {
    let mut rng = Rng::seeded(0xface_0000 + case as u64);
    for (i, input) in inputs.iter_mut().enumerate() {
        let mut point = |scale: f32| -> [f32; 3] { std::array::from_fn(|_| rng.signed() * scale) };
        let (a, b, c) = (point(8.0), point(8.0), point(8.0));
        *input = match case {
            0 => [a, b, c],
            1 => [[a, a, c], [a, b, b], [c, a, c]][i % 3],
            2 => {
                // The one-item fixture starts below the cutoff; batches cover both sides.
                let step = if i == 0 { 13 } else { 8 + rng.below(6) as i32 };
                let s = f32::from_bits(((127 - step) as u32) << 23);
                let o = a.map(|x| x / 8.0);
                [o, math::add(o, math::scale(b, s / 8.0)), math::add(o, math::scale(c, s / 8.0))]
            }
            _ => {
                let s = f32::from_bits((127 + rng.below(81) - 40) << 23);
                [a, b, c].map(|p| math::scale(p, s))
            }
        };
    }
}

#[inline(always)]
pub fn map(input: &[Input], out: &mut [[f32; 3]], runs: usize, mut f: impl FnMut(Input) -> [f32; 3]) {
    // A single call is one call, not a one-trip loop (see vector_math/common.rs).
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
pub fn production(input: &[Input], out: &mut [[f32; 3]], runs: usize) {
    map(input, out, runs, |[a, b, c]| math::face_normal(a, b, c));
}

/// `face_normal` as it was before this session: `normalize_or(cross(b - a, c - a), UP)`, with
/// the guard each target compiled.
#[inline(always)]
pub fn previous_face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let n = math::cross(math::sub(b, a), math::sub(c, a));
    let square = math::length_squared(n);
    let len = square.sqrt();
    let usable = if cfg!(target_arch = "wasm32") {
        len > math::MIN_LENGTH && len.is_finite()
    } else {
        square.to_bits().wrapping_sub(MIN_SQUARE.to_bits()) < f32::INFINITY.to_bits() - MIN_SQUARE.to_bits()
    };
    if usable { math::scale(n, 1.0 / len) } else { math::UP }
}

#[inline(never)]
pub fn previous(input: &[Input], out: &mut [[f32; 3]], runs: usize) {
    map(input, out, runs, |[a, b, c]| previous_face_normal(a, b, c));
}

/// What a correct answer is: `None` where the fallback and a direction are both right (the
/// rounded square sits within rounding of the cutoff or of overflow), else the unit normal of
/// the f32 triangle's rounded edges in f64 with a per-component tolerance, or `UP`.
pub fn reference([a, b, c]: Input) -> Option<[(f64, f64); 3]> {
    let u = math::sub(b, a).map(f64::from);
    let v = math::sub(c, a).map(f64::from);
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let square = n.iter().map(|x| x * x).sum::<f64>();
    let (low, high) = (f64::from(MIN_SQUARE), f64::from(f32::MAX));
    if (square - low).abs() < low * 1e-3 || (square - high).abs() < high * 1e-3 {
        return None;
    }
    if !(low..high).contains(&square) {
        return Some(math::UP.map(|x| (f64::from(x), 0.0)));
    }
    let len = square.sqrt();
    let spread = u.iter().map(|x| x * x).sum::<f64>().sqrt() * v.iter().map(|x| x * x).sum::<f64>().sqrt();
    // Rounding in the f32 edges and cross products, relative to the area: wide for slivers.
    let tolerance = 3e-7 + 4.0 * f64::from(f32::EPSILON) * spread / len;
    Some(n.map(|x| (x / len, tolerance)))
}

pub fn agrees(got: [f32; 3], expected: Option<[(f64, f64); 3]>) -> bool {
    expected.is_none_or(|e| got.iter().zip(e).all(|(&g, (x, t))| (f64::from(g) - x).abs() <= t))
}

/// Production against the frozen previous kernel, bit for bit, on edge and random triangles.
pub fn verify() -> u64 {
    let mut rng = Rng::seeded(9_731);
    let mut checksum = 0u64;
    let mut check = |t: Input| {
        let new = math::face_normal(t[0], t[1], t[2]).map(f32::to_bits);
        assert_eq!(previous_face_normal(t[0], t[1], t[2]).map(f32::to_bits), new, "{t:?}");
        for word in new {
            checksum = (checksum ^ u64::from(word)).wrapping_mul(0x100_0000_01b3);
        }
    };
    for _ in 0..1_000_000 {
        check(std::array::from_fn(|_| std::array::from_fn(|_| f32::from_bits(rng.next_u64() as u32))));
        let s = f32::from_bits((127 + rng.below(161) - 80) << 23);
        check(std::array::from_fn(|_| std::array::from_fn(|_| rng.signed() * s)));
    }
    let edges = [0.0, -0.0, f32::from_bits(1), 1e-3, 1.0, f32::MAX, f32::INFINITY, f32::NAN];
    for x in edges {
        for y in edges {
            check([[0.0; 3], [x, 0.0, y], [y, x, 0.0]]);
        }
    }
    checksum
}
