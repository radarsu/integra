use integra_kernel::math::{Aabb, Vec3};
use std::hint::black_box;

pub const MAX: usize = 4096;
pub const DATASETS: &[&str] = &["overlap", "vertical", "horizontal", "touching", "corner", "degenerate", "mixed"];
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const ENGINES: &[&str] = &["previous", "production", "inlined", "select", "packed"];

/// One upright cylinder against one box, as `structures::placement` asks it: twelve floats, so
/// JavaScript reads the fixture straight out of WASM memory.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Query {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub bottom: f32,
    pub top: f32,
    pub pad: f32,
}

impl Query {
    #[inline(always)]
    pub fn bounds(&self) -> Aabb {
        Aabb { min: Vec3::from_array(self.min), max: Vec3::from_array(self.max) }
    }
}

/// The kernel before this pass, frozen.
#[inline(always)]
pub fn previous(q: &Query) -> bool {
    let b = q.bounds();
    let (x, z, radius, bottom, top) = (q.x, q.z, q.radius, q.bottom, q.top);
    if top <= b.min.y || bottom >= b.max.y {
        return false;
    }
    let cx = x.clamp(b.min.x, b.max.x);
    let cz = z.clamp(b.min.z, b.max.z);
    let (dx, dz) = (cx - x, cz - z);
    dx * dx + dz * dz < radius * radius
}

/// The frozen kernel as it shipped: `cylinder_overlaps` had no `#[inline]`, so callers in other
/// crates (the game's placement) made a call.
#[inline(never)]
pub fn previous_call(q: &Query) -> bool {
    previous(q)
}

/// Candidates, all on the same footprint arithmetic as production.
/// `inlined`: the frozen kernel, which inlines here and is otherwise unchanged.
/// `minmax`: `max` then `min` instead of `clamp`, whose `min <= max` assertion is two more
/// compares and branches; `x - x` style NaN propagation comes from the subtraction.
/// `flat`: `minmax` with the vertical test folded into the result instead of returning early.
#[inline(always)]
pub fn minmax(q: &Query) -> bool {
    let b = q.bounds();
    if q.top <= b.min.y || q.bottom >= b.max.y {
        return false;
    }
    let dx = q.x.max(b.min.x).min(b.max.x) - q.x;
    let dz = q.z.max(b.min.z).min(b.max.z) - q.z;
    dx * dx + dz * dz < q.radius * q.radius
}

/// `select`: `clamp` without its assertion: `x < lo ? lo : x` is one `maxss` that keeps a NaN
/// `x` (as `clamp` does), and likewise `minss`. Bits are `clamp`'s wherever it does not panic.
#[inline(always)]
pub fn select(q: &Query) -> bool {
    let b = q.bounds();
    if q.top <= b.min.y || q.bottom >= b.max.y {
        return false;
    }
    let clamp = |p: f32, lo: f32, hi: f32| {
        let p = if p < lo { lo } else { p };
        if p > hi { hi } else { p }
    };
    let dx = clamp(q.x, b.min.x, b.max.x) - q.x;
    let dz = clamp(q.z, b.min.z, b.max.z) - q.z;
    dx * dx + dz * dz < q.radius * q.radius
}

#[inline(always)]
pub fn flat(q: &Query) -> bool {
    let b = q.bounds();
    let dx = q.x.max(b.min.x).min(b.max.x) - q.x;
    let dz = q.z.max(b.min.z).min(b.max.z) - q.z;
    !(q.top <= b.min.y) & !(q.bottom >= b.max.y) & (dx * dx + dz * dz < q.radius * q.radius)
}

/// `packed`: the footprint gaps of both axes in one vector. Two unaligned loads read the six
/// bounds as [min.x, min.y, min.z, max.x] and [min.z, max.x, max.y, max.z]; against
/// [x, x, z, z], lanes 0 and 2 hold min - p and lanes 1 and 3 hold p - max. `max(0, v)` keeps a
/// NaN `v` (SSE returns its second operand), so a NaN or infinite-minus-infinite gap still
/// fails the final compare. At most one of the two gaps per axis is positive, so their sum is
/// exact and the squares and their sum round as `dx * dx + dz * dz` does.
#[inline(always)]
pub fn packed(q: &Query) -> bool {
    if q.top <= q.min[1] || q.bottom >= q.max[1] {
        return false;
    }
    // SAFETY: `Query` is `repr(C)` and starts with the six bounds; reading them in place (as
    // production reads an `Aabb`) avoids a store-forwarding stall on a rebuilt array.
    let bounds = unsafe { &*(q as *const Query).cast::<[f32; 6]>() };
    packed_gap(bounds, q.x, q.z) < q.radius * q.radius
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn packed_gap(bounds: &[f32; 6], x: f32, z: f32) -> f32 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64; both loads read four floats inside the six.
    unsafe {
        let p = bounds.as_ptr();
        let (low, high) = (_mm_loadu_ps(p), _mm_loadu_ps(p.add(2)));
        let point = _mm_setr_ps(x, x, z, z);
        let zero = _mm_setzero_ps();
        let below = _mm_max_ps(zero, _mm_sub_ps(low, point));
        let above = _mm_max_ps(zero, _mm_sub_ps(point, high));
        let gap = _mm_add_ps(below, _mm_castsi128_ps(_mm_srli_si128::<4>(_mm_castps_si128(above))));
        let square = _mm_mul_ps(gap, gap);
        _mm_cvtss_f32(_mm_add_ss(square, _mm_movehl_ps(square, square)))
    }
}

#[cfg(target_arch = "wasm32")]
#[inline(always)]
fn packed_gap(bounds: &[f32; 6], x: f32, z: f32) -> f32 {
    use std::arch::wasm32::*;
    // SAFETY: both loads read four floats inside the six.
    unsafe {
        let p = bounds.as_ptr();
        let (low, high) = (v128_load(p.cast()), v128_load(p.add(2).cast()));
        let point = f32x4(x, x, z, z);
        let zero = f32x4_splat(0.0);
        // pmax(v, 0) is `v < 0 ? 0 : v`: SSE's max(0, v), NaN kept, on both targets.
        let below = f32x4_pmax(f32x4_sub(low, point), zero);
        let above = f32x4_pmax(f32x4_sub(point, high), zero);
        let gap = f32x4_add(below, i32x4_shuffle::<1, 0, 3, 0>(above, above));
        let square = f32x4_mul(gap, gap);
        f32x4_extract_lane::<0>(square) + f32x4_extract_lane::<2>(square)
    }
}

#[inline(always)]
pub fn production(q: &Query) -> bool {
    integra_spatial::cylinder_overlaps(&q.bounds(), q.x, q.z, q.radius, q.bottom, q.top)
}

/// The same question in f64 from the definition: the squared horizontal distance from the axis
/// to the box's footprint, against the squared radius, after the strict vertical test. It agrees
/// with the f32 kernels except where f32 rounding decides a near-tangent query (`ulps`).
pub fn oracle(q: &Query) -> (bool, bool) {
    let f = |v: f32| v as f64;
    // The documented vertical rule: separated only when one interval ends where the other
    // starts or before (so a NaN end never separates).
    let vertical = !(f(q.top) <= f(q.min[1])) && !(f(q.bottom) >= f(q.max[1]));
    let gap = |p: f32, lo: f32, hi: f32| {
        let (p, lo, hi) = (f(p), f(lo), f(hi));
        if p.is_nan() { p } else if p < lo { lo - p } else if p > hi { p - hi } else { 0.0 }
    };
    let (dx, dz) = (gap(q.x, q.min[0], q.max[0]), gap(q.z, q.min[2], q.max[2]));
    let distance = dx * dx + dz * dz;
    let reach = f(q.radius) * f(q.radius);
    // Within a few f32 ulps of tangency, or where an f32 square overflows or leaves the normal
    // range, rounding may decide either way.
    let normal = |v: f64| v == 0.0 || (f32::MIN_POSITIVE as f64..=f32::MAX as f64).contains(&v);
    let squares = [dx * dx, dz * dz, reach];
    let close = (distance - reach).abs() <= 8.0 * f32::EPSILON as f64 * reach.max(distance)
        || squares.iter().any(|&v| !v.is_nan() && !normal(v))
        || !normal(distance) && !distance.is_nan();
    (vertical && distance < reach, vertical && close)
}

pub type Runner = fn(&[Query], &mut [u8], usize);

pub fn runner(id: usize) -> Runner {
    match id {
        0 => run::<0>,
        1 => run::<1>,
        2 => run::<2>,
        3 => run::<3>,
        4 => run::<4>,
        _ => unreachable!(),
    }
}

#[inline(never)]
fn run<const ENGINE: u8>(input: &[Query], output: &mut [u8], repeats: usize) {
    for _ in 0..repeats {
        for (q, out) in black_box(input).iter().zip(output.iter_mut()) {
            *out = engine::<ENGINE>(q) as u8;
        }
        black_box(&mut *output);
    }
}

#[inline(always)]
pub fn engine<const ENGINE: u8>(q: &Query) -> bool {
    match ENGINE {
        0 => previous_call(q),
        1 => production(q),
        2 => previous(q),
        3 => select(q),
        4 => packed(q),
        _ => unreachable!(),
    }
}

fn rng(state: &mut u64) -> u32 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
    (*state >> 32) as u32
}
fn unit(state: &mut u64) -> f32 {
    (rng(state) >> 8) as f32 * (1.0 / 16777216.0)
}
/// A multiple of 1/8 in [-range, range]: exact sums, so tangency can be set up exactly.
fn eighth(state: &mut u64, range: f32) -> f32 {
    ((rng(state) % (16 * range as u32 + 1)) as f32 - 8.0 * range) * 0.125
}

fn query(kind: usize, state: &mut u64) -> Query {
    let kind = if kind == 6 { rng(state) as usize % 6 } else { kind };
    // Tree and boulder sizes from the overlay; piece boxes up to a few metres.
    let c = [eighth(state, 64.0), eighth(state, 8.0), eighth(state, 64.0)];
    let h = [0.5 + eighth(state, 2.0).abs(), 0.5 + eighth(state, 2.0).abs(), 0.5 + eighth(state, 2.0).abs()];
    let min = [c[0] - h[0], c[1] - h[1], c[2] - h[2]];
    let max = [c[0] + h[0], c[1] + h[1], c[2] + h[2]];
    let radius = 0.25 + unit(state) * 1.5;
    let height = 1.0 + unit(state) * 6.0;
    let inside = |state: &mut u64, k: usize| min[k] + unit(state) * (max[k] - min[k]);
    let mut q = Query { min, max, radius, ..Query::default() };
    // Default: a column through the box's height.
    q.bottom = min[1] - unit(state) * 2.0;
    q.top = q.bottom.max(min[1]) + 0.1 + height;
    let side = (rng(state) & 1) as f32 * 2.0 - 1.0;
    let axis = if rng(state) & 1 == 0 { 0 } else { 2 };
    match kind {
        // Overlapping: the axis within the radius of the footprint.
        0 => {
            q.x = inside(state, 0);
            q.z = inside(state, 2);
            let edge = if side > 0.0 { max[axis] } else { min[axis] };
            let past = unit(state) * 0.9 * radius;
            if axis == 0 { q.x = edge + side * past } else { q.z = edge + side * past }
        }
        // Over or under the box.
        1 => {
            q.x = inside(state, 0);
            q.z = inside(state, 2);
            if side > 0.0 {
                q.bottom = max[1] + 0.01 + unit(state) * 2.0;
                q.top = q.bottom + height;
            } else {
                q.top = min[1] - 0.01 - unit(state) * 2.0;
                q.bottom = q.top - height;
            }
        }
        // Beside it, farther than the radius.
        2 => {
            q.x = inside(state, 0);
            q.z = inside(state, 2);
            let edge = if side > 0.0 { max[axis] } else { min[axis] };
            let past = radius * (1.01 + unit(state) * 2.0);
            if axis == 0 { q.x = edge + side * past } else { q.z = edge + side * past }
        }
        // Exactly touching a face (side, top or bottom): not an overlap.
        3 => {
            q.radius = 0.25 + (rng(state) % 12) as f32 * 0.125;
            let p = [c[0] + eighth(state, 1.0) * h[0].min(1.0), c[2] + eighth(state, 1.0) * h[2].min(1.0)];
            q.x = p[0];
            q.z = p[1];
            match rng(state) % 3 {
                0 => {
                    let edge = if side > 0.0 { max[axis] } else { min[axis] };
                    if axis == 0 { q.x = edge + side * q.radius } else { q.z = edge + side * q.radius }
                }
                1 => {
                    q.bottom = max[1];
                    q.top = max[1] + 2.0;
                }
                _ => {
                    q.top = min[1];
                    q.bottom = min[1] - 2.0;
                }
            }
        }
        // The axis off a corner, inside or outside the radius.
        4 => {
            let angle = unit(state) * std::f32::consts::FRAC_PI_2;
            let distance = radius * (0.8 + unit(state) * 0.4);
            let sx = (rng(state) & 1) as f32 * 2.0 - 1.0;
            let corner_x = if side > 0.0 { max[0] } else { min[0] };
            let corner_z = if sx > 0.0 { max[2] } else { min[2] };
            q.x = corner_x + side * distance * angle.cos();
            q.z = corner_z + sx * distance * angle.sin();
        }
        // Zero radius, zero height, an inverted interval, a flat box.
        _ => {
            q.x = inside(state, 0);
            q.z = inside(state, 2);
            match rng(state) % 4 {
                0 => q.radius = if rng(state) & 1 == 0 { 0.0 } else { -0.0 },
                1 => q.top = q.bottom,
                2 => std::mem::swap(&mut q.bottom, &mut q.top),
                _ => {
                    q.max[1] = q.min[1];
                    q.bottom = q.min[1] - 1.0;
                }
            }
        }
    }
    q
}

pub fn fixture(dataset: usize, output: &mut [Query]) {
    let mut state = 0x9e37_79b9_7f4a_7c15 ^ dataset as u64;
    for q in output {
        *q = query(dataset, &mut state);
        compare(q);
    }
}

/// Production against the frozen kernel bit for bit, and both against the f64 oracle away from
/// tangency. Returns the answer and whether rounding decided it.
fn compare(q: &Query) -> (bool, bool) {
    let expected = previous(q);
    assert_eq!(expected, production(q), "production: {q:?}");
    assert_eq!(expected, minmax(q), "minmax: {q:?}");
    assert_eq!(expected, select(q), "select: {q:?}");
    assert_eq!(expected, flat(q), "flat: {q:?}");
    assert_eq!(expected, packed(q), "packed: {q:?}");
    let (exact, close) = oracle(q);
    assert!(close || exact == expected, "oracle: {q:?}");
    (expected, close)
}

/// Every dataset, then full-domain bit patterns for the cylinder (finite boxes: the frozen kernel
/// panics on reversed or NaN bounds), then tangency on exact eighths in every direction.
pub fn verify() -> (usize, usize, u64) {
    let mut state = 0x51ed_270b_27a3_0b5f;
    let (mut count, mut close, mut digest) = (0usize, 0usize, 0u64);
    let mut check = |q: &Query| {
        let (hit, near) = compare(q);
        digest = digest.rotate_left(5) ^ (hit as u64) ^ ((count as u64) << 1);
        count += 1;
        close += near as usize;
    };
    for dataset in 0..DATASETS.len() {
        for _ in 0..65_536 {
            check(&query(dataset, &mut state));
        }
    }
    for _ in 0..262_144 {
        let mut q = query(6, &mut state);
        let next = |state: &mut u64| {
            let word = rng(state);
            match word & 31 {
                0 => 0.0,
                1 => -0.0,
                2 => f32::INFINITY,
                3 => f32::NEG_INFINITY,
                4 => f32::NAN,
                5..=15 => f32::from_bits(word),
                _ => (unit(state) * 2.0 - 1.0) * 80.0,
            }
        };
        match rng(&mut state) % 3 {
            0 => {
                q.x = next(&mut state);
                q.z = next(&mut state);
            }
            1 => {
                q.radius = next(&mut state);
                q.bottom = next(&mut state);
                q.top = next(&mut state);
            }
            _ => {
                for v in [&mut q.x, &mut q.z, &mut q.radius, &mut q.bottom, &mut q.top] {
                    *v = next(&mut state);
                }
            }
        }
        check(&q);
    }
    for axis in [0, 2] {
        for side in [-1.0f32, 1.0] {
            for offset in [-1.0f32, 0.0, 1.0] {
                let mut q = Query { min: [-1.0; 3], max: [1.0; 3], radius: 0.5, bottom: -2.0, top: 2.0, ..Query::default() };
                let p = side * 1.5 + offset * f32::EPSILON;
                if axis == 0 { q.x = p } else { q.z = p }
                check(&q);
            }
        }
    }
    (count, close, digest)
}
