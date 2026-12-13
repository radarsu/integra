//! Vectors as `[f32; 3]` and the small kit of operations on them, normalising a zero vector
//! included; and what meshes make of them, each rule once: a triangle's normal, area-weighted
//! vertex normals, the key positions weld by, directions on the octahedron (what stored normals
//! quantise), and the point of a triangle nearest a point (in `f64`, for distance measures).
//!
//! Only IEEE-754 basic operations and `sqrt` appear here (correctly rounded on every target), so
//! the simulation may use the kit as freely as presentation. The typed vectors elsewhere
//! (`integra_kernel::math::Vec3`, the model's and the props' `V3`) normalise through
//! [`normalize_or`] too: one rule, one [`MIN_LENGTH`], and a fallback every caller names.

mod grid_normals;

#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[cfg_attr(target_arch = "x86_64", path = "vec/aabb_x86.rs")]
pub mod aabb;

pub use grid_normals::grid_vertex_normals;

pub const ZERO: [f32; 3] = [0.0; 3];
pub const UP: [f32; 3] = [0.0, 1.0, 0.0];
pub const X: [f32; 3] = [1.0, 0.0, 0.0];

/// The shortest vector that has a direction (in the vector's own unit): anything shorter
/// normalises to the caller's fallback. Well below anything drawn or simulated that is meant to
/// point somewhere, and above the rounding left in a vector meant to be zero (the level part of
/// a vertical unit vector, a velocity damped to rest), which would otherwise point anywhere.
pub const MIN_LENGTH: f32 = 1e-6;

// First f32 square whose rounded square root is strictly greater than MIN_LENGTH.
const MIN_DIRECTION_SQUARE_BITS: u32 = 0x2b8c_bcce;

#[inline]
pub fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
pub fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// Component by component.
#[inline]
pub fn mul(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

#[inline]
pub fn neg(a: [f32; 3]) -> [f32; 3] {
    [-a[0], -a[1], -a[2]]
}

#[inline]
pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Right-handed: `cross(X, UP)` is +Z.
#[inline]
pub fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[inline]
pub fn length_squared(a: [f32; 3]) -> f32 {
    dot(a, a)
}

#[inline]
pub fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

#[inline]
pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    length(sub(a, b))
}

/// `a` at `t` = 0, `b` at 1.
#[inline]
pub fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// The point of the segment `a`–`b` nearest `p`, and how far along it that is (0 at `a`, 1 at
/// `b`). A segment whose squared length is at most `1e-9` (shorter than about 3·10⁻⁵) is its point
/// `a`. The arithmetic of `integra_kernel::math::closest_on_segment`, to the bit.
#[inline]
pub fn closest_on_segment(a: [f32; 3], b: [f32; 3], p: [f32; 3]) -> ([f32; 3], f32) {
    let ab = sub(b, a);
    let len2 = dot(ab, ab);
    let t = if len2 > 1e-9 { (dot(sub(p, a), ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (add(a, scale(ab, t)), t)
}

/// The point of triangle `abc` nearest `p`, and its barycentric weights over `a`, `b`, `c`
/// (non-negative, summing to 1): Ericson's Voronoi-region walk (*Real-Time Collision Detection*,
/// 5.1.5), in `f64` so a caller measuring distances in `f64` keeps them and an `f32` caller loses
/// nothing to the walk's products. The one closest-point-on-triangle rule.
///
/// A degenerate triangle (coincident or collinear corners: a sine of its angle at `a` within
/// rounding of zero) has no regions to walk; its nearest point is on its longest edge, which
/// covers every corner, or is its single point when all three coincide. Every answer is finite
/// for finite input.
pub fn closest_on_triangle(p: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let sub = |u: [f64; 3], v: [f64; 3]| [u[0] - v[0], u[1] - v[1], u[2] - v[2]];
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let at = |w: [f64; 3]| std::array::from_fn(|k| a[k] * w[0] + b[k] * w[1] + c[k] * w[2]);
    // `n / d` for the walk's edge parameters: `n ≥ 0` there and `d` is the edge's squared length
    // up to rounding, which can only reach zero (or below) through rounding on a tiny edge.
    let ratio = |n: f64, d: f64| if d > 0.0 { (n / d).min(1.0) } else { 0.0 };
    let (ab, ac, bc) = (sub(b, a), sub(c, a), sub(c, b));
    let (ab2, ac2) = (dot(ab, ab), dot(ac, ac));
    let cross = [ab[1] * ac[2] - ab[2] * ac[1], ab[2] * ac[0] - ab[0] * ac[2], ab[0] * ac[1] - ab[1] * ac[0]];
    let longest = || {
        let bc2 = dot(bc, bc);
        let (from, edge, len2, ends) = if ab2 >= ac2 && ab2 >= bc2 {
            (a, ab, ab2, [0, 1])
        } else if ac2 >= bc2 {
            (a, ac, ac2, [0, 2])
        } else {
            (b, bc, bc2, [1, 2])
        };
        let t = if len2 > 0.0 { (dot(sub(p, from), edge) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let mut w = [0.0; 3];
        w[ends[0]] = 1.0 - t;
        w[ends[1]] = t;
        (at(w), w)
    };
    if dot(cross, cross) <= f64::EPSILON * ab2 * ac2 {
        return longest();
    }
    let ap = sub(p, a);
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = ratio(d1, d1 - d3);
        let w = [1.0 - v, v, 0.0];
        return (at(w), w);
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let v = ratio(d2, d2 - d6);
        let w = [1.0 - v, 0.0, v];
        return (at(w), w);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let v = ratio(d4 - d3, (d4 - d3) + (d5 - d6));
        let w = [0.0, 1.0 - v, v];
        return (at(w), w);
    }
    // Inside: the weights are the sub-triangle areas, which only rounding can leave below zero.
    let (va, vb, vc) = (va.max(0.0), vb.max(0.0), vc.max(0.0));
    let sum = va + vb + vc;
    if sum <= 0.0 {
        return longest();
    }
    let (v, w) = (vb / sum, vc / sum);
    let weights = [(1.0 - v - w).max(0.0), v, w];
    (at(weights), weights)
}

/// `a + x·u + y·v`: a point of the plane through `a` spanned by `x` and `y`.
#[inline]
pub fn on(a: [f32; 3], x: [f32; 3], u: f32, y: [f32; 3], v: f32) -> [f32; 3] {
    [a[0] + x[0] * u + y[0] * v, a[1] + x[1] * u + y[1] * v, a[2] + x[2] * u + y[2] * v]
}

/// The unit vector along `a`, or `fallback` when its rounded length is at most [`MIN_LENGTH`]
/// or non-finite. The only normalising rule.
#[inline]
pub fn normalize_or(a: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    length_and_direction_or(a, fallback).1
}

/// The length of `a` and [`normalize_or`] of it, with one square root.
#[inline]
pub fn length_and_direction_or(a: [f32; 3], fallback: [f32; 3]) -> (f32, [f32; 3]) {
    let square = length_squared(a);
    let len = square.sqrt();
    let usable = if cfg!(target_arch = "wasm32") {
        // V8 handles the length check faster at the cutoff.
        len > MIN_LENGTH && len.is_finite()
    } else {
        // One unsigned comparison rejects small squares, infinity and all NaNs.
        square.to_bits().wrapping_sub(MIN_DIRECTION_SQUARE_BITS) < f32::INFINITY.to_bits() - MIN_DIRECTION_SQUARE_BITS
    };
    (len, if usable { scale(a, 1.0 / len) } else { fallback })
}

/// [`normalize_or`] falling back to zero: for directions whose absence the caller checks for.
#[inline]
pub fn normalize_or_zero(a: [f32; 3]) -> [f32; 3] {
    normalize_or(a, ZERO)
}

/// The unit normal of the triangle `a b c`, counter-clockwise seen from the side it faces;
/// [`UP`] for a degenerate triangle (collinear or coincident corners). Every mesh vertex needs a
/// unit normal (a zero one lights as NaN), and up is how the world's light falls, so a sliver
/// lights like the ground rather than black. The one rule for a triangle's normal.
#[inline]
pub fn face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    normalize_or(cross(sub(b, a), sub(c, a)), UP)
}

/// An arbitrary unit vector perpendicular to the unit vector `d`; [`UP`] for a zero `d`.
/// Its roll around `d` is unspecified. Nonzero inputs must be unit length.
#[inline]
pub fn perpendicular(d: [f32; 3]) -> [f32; 3] {
    // The single tangent of the two-pole Frisvad/Duff construction, factored as in
    // Reynolds: https://marc-b-reynolds.github.io/quaternions/2016/07/06/Orthonormal.html
    // https://jcgt.org/published/0006/01/01/ explains the stable choice of hemisphere.
    // The denominator's magnitude is in [1, 2], even at either pole. Dividing y directly saves
    // two products over computing a reciprocal and multiplying it into x*y and y*y. The tangent
    // is `[-x*a, 1 - y*a, -sign(z)*y]` for `a = y / (1 + |z|)`, with sign(z) applied to y without
    // losing y's own sign (copysign would replace it).
    let [x, y, z] = d;
    if cfg!(target_arch = "wasm32") {
        // V8 runs the float abs and negations faster than the sign-bit form below.
        let a = y / (1.0 + z.abs());
        let signed_y = f32::from_bits(y.to_bits() ^ (z.to_bits() & 0x8000_0000));
        [-x * a, 1.0 - y * a, -signed_y]
    } else {
        // Dividing by -(1 + |z|) (the sign bit set, then -1: both exact) carries both negations,
        // the same bits with none left to do: x*a and 1 + y*a pack into one product and one sum.
        let a = y / (f32::from_bits(z.to_bits() | 0x8000_0000) - 1.0);
        [x * a, 1.0 + y * a, f32::from_bits(y.to_bits() ^ (!z.to_bits() & 0x8000_0000))]
    }
}

/// A direction on the octahedron, `-1..1` each way: `v` projected onto `|x| + |y| + |z| = 1` (it
/// need not be unit length) and the half below `z = 0` folded over the half above. A zero (or
/// not finite) `v` lands on `+Z`, `[0, 0]`; a zero component counts as positive in the fold, as
/// the shaders' decode reads it. Every stored normal is a quantisation of this.
#[inline]
pub fn octahedral(v: [f32; 3]) -> [f32; 2] {
    let l1 = v[0].abs() + v[1].abs() + v[2].abs();
    // In IEEE-754, positive finite floats have bit patterns in 1..=0x7f7fffff.
    // Subtracting 1 maps 0.0 and negative values to >= 0x7f7fffff, matching 0.0 < l1 <= f32::MAX
    // in a single integer instruction without branches or SSE roundtrips.
    if l1.to_bits().wrapping_sub(1) >= 0x7f7f_ffff {
        return [0.0; 2];
    }
    let t = (-v[2]).max(0.0);
    // 2⁶⁴ and more (compared as bits, the comparison above already has them): binary64 quotients.
    #[cfg(target_arch = "x86_64")]
    if l1.to_bits() >= 0x5f80_0000 {
        core::hint::cold_path();
        return octahedral_far(v[0], v[1], t, l1);
    }
    // Divided, not multiplied by `1 / l1`: that reciprocal overflows at norms at or below 2⁻¹²⁸
    // and is subnormal (fewer bits, and a microcode assist per product) at or above 2¹²⁶.
    octahedral_fold(v[0], v[1], t, l1)
}

/// `[x ± t, y ± t] / l1`, `-t` where the coordinate is below zero (a zero folds as positive),
/// each quotient correctly rounded: both coordinates in two lanes on x86-64, the same operations
/// per coordinate elsewhere, so the same bits on every target.
#[inline(always)]
fn octahedral_fold(x: f32, y: f32, t: f32, l1: f32) -> [f32; 2] {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let xy = _mm_setr_ps(x, y, 0.0, 0.0);
            let negative = _mm_and_ps(_mm_cmplt_ps(xy, _mm_setzero_ps()), _mm_set1_ps(-0.0));
            let at = _mm_div_ps(_mm_add_ps(xy, _mm_xor_ps(_mm_set1_ps(t), negative)), _mm_set1_ps(l1));
            let [u, v, _, _] = core::mem::transmute::<__m128, [f32; 4]>(at);
            [u, v]
        }
    }
    // WebAssembly keeps the binary32 division at every norm: under V8 a binary64 quotient (what
    // `octahedral_far` does on x86-64), even behind a branch for huge norms only, costs ordinary
    // batches 1.25 to 2.8 times their time, for norms near `f32::MAX` that no mesh has.
    #[cfg(not(target_arch = "x86_64"))]
    [(x + if x >= 0.0 { t } else { -t }) / l1, (y + if y >= 0.0 { t } else { -t }) / l1]
}

/// [`octahedral_fold`] for a norm of 2⁶⁴ or more, where the quotient of any coordinate 2¹²⁶ times
/// smaller is subnormal, and a binary32 division with a subnormal result takes a microcode assist
/// on x86 (60–76 ns on a Core Ultra 9 275HX). Here each quotient is taken in binary64 and rounded
/// once to binary32, which is the correctly rounded binary32 quotient (binary64 holds more than
/// twice binary32's precision plus two bits, so the double rounding is innocuous, subnormal
/// results included): the same bits, from a normal binary64 quotient whose rounding takes no
/// assist. Kept off the common path, where a binary64 division takes 1.75 times a binary32 one.
/// (Below 2⁶⁴ a quotient is subnormal only for a coordinate under 2⁻⁶²; those still divide in
/// binary32: the same bits, at the slower pace.)
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn octahedral_far(x: f32, y: f32, t: f32, l1: f32) -> [f32; 2] {
    use core::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
    unsafe {
        let xy = _mm_setr_ps(x, y, 0.0, 0.0);
        let negative = _mm_and_ps(_mm_cmplt_ps(xy, _mm_setzero_ps()), _mm_set1_ps(-0.0));
        let sum = _mm_cvtps_pd(_mm_add_ps(xy, _mm_xor_ps(_mm_set1_ps(t), negative)));
        let at = _mm_cvtpd_ps(_mm_div_pd(sum, _mm_set1_pd(f64::from(l1))));
        let [u, v, _, _] = core::mem::transmute::<__m128, [f32; 4]>(at);
        [u, v]
    }
}

/// The unit direction at `e` on the octahedron (`-1..1` each way, clamped): [`octahedral`]
/// undone.
#[inline]
pub fn from_octahedral(e: [f32; 2]) -> [f32; 3] {
    // NaN first: on the clamped octahedron the length is at least a third of a unit, so the
    // normalization needs no guard of its own.
    if e[0].is_nan() || e[1].is_nan() {
        return [0.0, 0.0, 1.0];
    }
    // The lower half folds over (`t = -z`). In the upper half the fold adds a zero, which leaves
    // every coordinate as it is, so it is skipped.
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::*;
        // x and y in two lanes: one clamp, one abs, one fold and one product for both, and the
        // result leaves as an 8-byte pair and z (the `+Z` above too: one store fewer). The same
        // operations per coordinate in the same order as below, so the same bits.
        // SAFETY: SSE2 is baseline on x86-64; the lane casts preserve every bit.
        unsafe {
            let xy = _mm_min_ps(_mm_max_ps(_mm_setr_ps(e[0], e[1], 0.0, 0.0), _mm_set1_ps(-1.0)), _mm_set1_ps(1.0));
            let abs = _mm_andnot_ps(_mm_set1_ps(-0.0), xy);
            let z = _mm_sub_ss(_mm_sub_ss(_mm_set_ss(1.0), abs), _mm_shuffle_ps::<0x55>(abs, abs));
            let xy = if _mm_cvtss_f32(z) < 0.0 {
                let negative = _mm_and_ps(_mm_cmplt_ps(xy, _mm_setzero_ps()), _mm_set1_ps(-0.0));
                _mm_add_ps(xy, _mm_xor_ps(_mm_shuffle_ps::<0>(z, z), negative))
            } else {
                xy
            };
            let square = _mm_mul_ps(xy, xy);
            let square = _mm_add_ss(_mm_add_ss(square, _mm_shuffle_ps::<0x55>(square, square)), _mm_mul_ss(z, z));
            let inverse = _mm_div_ss(_mm_set_ss(1.0), _mm_sqrt_ss(square));
            let [x, y, _, _] =
                core::mem::transmute::<__m128, [f32; 4]>(_mm_mul_ps(xy, _mm_shuffle_ps::<0>(inverse, inverse)));
            [x, y, _mm_cvtss_f32(_mm_mul_ss(z, inverse))]
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let (x, y) = (e[0].clamp(-1.0, 1.0), e[1].clamp(-1.0, 1.0));
        let z = 1.0 - x.abs() - y.abs();
        let (x, y) =
            if z < 0.0 { (x + if x >= 0.0 { z } else { -z }, y + if y >= 0.0 { z } else { -z }) } else { (x, y) };
        let n = [x, y, z];
        scale(n, 1.0 / length(n))
    }
}

/// Positions this close (in a hundred-thousandth of their unit) are one when a mesh is welded.
const WELD: f32 = 1e5;

/// The key a position welds by: positions with the same key are one point of the surface (UV
/// seams and doubled back faces split vertices that are not split in the surface).
#[inline]
pub fn weld_key(p: [f32; 3]) -> [i64; 3] {
    p.map(|c| (c * WELD).round() as i64)
}

/// Area-weighted vertex normals of a triangle mesh into `out` (one per position): each
/// triangle's [`cross`] (its doubled area along its normal) summed at its corners, then
/// normalised; a vertex whose triangles are all degenerate faces [`UP`], as [`face_normal`] has a
/// degenerate triangle.
// Inline: a small mesh's pass costs about as much as the call's setup (zeroing, bounds).
#[inline]
pub fn vertex_normals(positions: &[[f32; 3]], triangles: &[[u32; 3]], out: &mut [[f32; 3]]) {
    // The padded stack rows serve the small meshes of targets without the lane pass: on x86-64
    // the lane pass is faster at every size (6, 24 and 84 vertices included), and V8 gains nothing
    // from the padded rows on the smallest meshes and loses on the larger ones (zeroing the 2 KiB
    // array).
    const PADDED: bool = !cfg!(any(target_arch = "wasm32", target_arch = "x86_64"));
    match out.len() {
        0..=16 if PADDED => padded_vertex_normals::<16>(positions, triangles, out),
        17..=128 if PADDED => padded_vertex_normals::<128>(positions, triangles, out),
        _ => wide_vertex_normals(positions, triangles, out),
    }
}

/// [`vertex_normals`] of a mesh of at most `N` vertices, summed in a stack array of `[x, y, z, 0]`
/// rows: a corner's update is one packed load, add and store instead of three scalar ones through
/// the 12-byte output (the scatter's chain of read-after-write updates is its critical path). The
/// same sums in the same order, so the same bits.
#[inline]
fn padded_vertex_normals<const N: usize>(positions: &[[f32; 3]], triangles: &[[u32; 3]], out: &mut [[f32; 3]]) {
    let mut sums = [[0.0f32; 4]; N];
    let sums = &mut sums[..out.len()];
    for t in triangles {
        let [a, b, c] = t.map(|k| k as usize);
        let [n0, n1, n2] = cross(sub(positions[b], positions[a]), sub(positions[c], positions[a]));
        let n = [n0, n1, n2, 0.0];
        for k in [a, b, c] {
            let sum = &mut sums[k];
            *sum = std::array::from_fn(|i| sum[i] + n[i]);
        }
    }
    for (normal, &[x, y, z, _]) in out.iter_mut().zip(&*sums) {
        *normal = normalize_or([x, y, z], UP);
    }
}

/// [`vertex_normals`] of a mesh of any size, summed in `out`. On x86-64 a triangle's cross product
/// is taken in lanes and a corner's update is one 8-byte load, add and store for `x, y` and one
/// scalar for `z`, instead of three scalar ones.
#[inline]
fn wide_vertex_normals(positions: &[[f32; 3]], triangles: &[[u32; 3]], out: &mut [[f32; 3]]) {
    out.fill(ZERO);
    for t in triangles {
        let [a, b, c] = t.map(|k| k as usize);
        #[cfg(target_arch = "x86_64")]
        {
            let n = lanes::triangle_cross(&positions[a], &positions[b], &positions[c]);
            for k in [a, b, c] {
                lanes::add_to(&mut out[k], n);
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            let n = cross(sub(positions[b], positions[a]), sub(positions[c], positions[a]));
            for k in [a, b, c] {
                out[k] = add(out[k], n);
            }
        }
    }
    for n in out.iter_mut() {
        *n = normalize_or(*n, UP);
    }
}

/// A triangle's [`cross`] in SSE2 lanes and a corner's update of the 12-byte sums, for
/// [`wide_vertex_normals`]: the same operations per component as [`cross`] and [`add`], so the same
/// bits as the scalar pass.
#[cfg(target_arch = "x86_64")]
mod lanes {
    use core::arch::x86_64::*;

    /// `[x, y, z, 0]` from 12 bytes: an 8-byte and a 4-byte load and one shuffle.
    #[inline(always)]
    fn row(p: &[f32; 3]) -> __m128 {
        // SAFETY: `p` is 12 valid bytes; its first 8 are read as one unaligned 64-bit word (a move).
        unsafe { _mm_movelh_ps(_mm_castpd_ps(_mm_set_sd(p.as_ptr().cast::<f64>().read_unaligned())), _mm_set_ss(p[2])) }
    }

    /// `cross(b - a, c - a)` as `[x, y, z, 0]`: the same products and differences per component.
    #[inline(always)]
    pub fn triangle_cross(a: &[f32; 3], b: &[f32; 3], c: &[f32; 3]) -> __m128 {
        // SAFETY: SSE2 is baseline on x86-64.
        unsafe {
            let (a, b, c) = (row(a), row(b), row(c));
            let (u, v) = (_mm_sub_ps(b, a), _mm_sub_ps(c, a));
            // Lane i of `u * v.yzx - u.yzx * v` is `u[i] v[i+1] - u[i+1] v[i]`, the cross product's
            // lane i - 1: one more `yzx` rotation puts it in place (lane 3 stays zero). Three
            // shuffles where the rotations of both factors take four.
            let (u_yzx, v_yzx) = (_mm_shuffle_ps::<0b11_00_10_01>(u, u), _mm_shuffle_ps::<0b11_00_10_01>(v, v));
            let w = _mm_sub_ps(_mm_mul_ps(u, v_yzx), _mm_mul_ps(u_yzx, v));
            _mm_shuffle_ps::<0b11_00_10_01>(w, w)
        }
    }

    /// `*sum = add(*sum, n)`: `x, y` as one 8-byte load, add and store, then `z`.
    #[inline(always)]
    pub fn add_to(sum: &mut [f32; 3], n: __m128) {
        let p = sum.as_mut_ptr();
        // SAFETY: `sum` is 12 valid bytes; its first 8 are read and written as one unaligned 64-bit
        // word (a move: no arithmetic on it, so every bit stays).
        unsafe {
            let xy = _mm_add_ps(_mm_castpd_ps(_mm_set_sd(p.cast::<f64>().read_unaligned())), n);
            p.cast::<f64>().write_unaligned(_mm_cvtsd_f64(_mm_castps_pd(xy)));
            *p.add(2) += _mm_cvtss_f32(_mm_movehl_ps(n, n));
        }
    }
}

/// [`vertex_normals`] shared across the mesh's seams: vertices with the same [`weld_key`] sum
/// together and get one normal, so the surface shades smoothly across a split. A vertex remap
/// keeps quantization and hashing out of triangle accumulation: expected O(V + T) time, O(V) scratch.
pub fn welded_vertex_normals(positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<[f32; 3]> {
    // Slots and the remap hold 32-bit vertex numbers, as triangles name them.
    assert!(positions.len() < u32::MAX as usize, "more vertices than 32-bit indices name");
    if triangles.is_empty() {
        return vec![UP; positions.len()];
    }
    // Weld once per vertex, not once per incident triangle corner. Slots name the first vertex
    // with a key, plus one (0 is an empty slot, so the table is allocated zeroed, not filled);
    // equality always checks all 192 bits, including coordinates beyond i32.
    let keys: Vec<_> = positions.iter().copied().map(weld_key).collect();
    let buckets = (positions.len() * 2).next_power_of_two();
    let mask = buckets - 1;
    let mut table = vec![0u32; buckets];
    let mut remap: Vec<u32> = Vec::with_capacity(positions.len());
    for (i, &[x, y, z]) in keys.iter().enumerate() {
        let hash = crate::random::mix(x as u64 ^ (y as u64).rotate_left(21) ^ (z as u64).rotate_left(42));
        let mut slot = hash as usize & mask;
        let mut step = 1;
        loop {
            let first = table[slot];
            if first == 0 {
                table[slot] = i as u32 + 1;
                remap.push(i as u32);
                break;
            }
            if keys[first as usize - 1] == keys[i] {
                remap.push(first - 1);
                break;
            }
            // meshoptimizer's triangular probe sequence visits every slot of a power-of-two
            // table. It has room for every input vertex, so insertion always finds a slot.
            slot = (slot + step) & mask;
            step += 1;
        }
    }
    drop(table);
    drop(keys);

    let mut out = vec![ZERO; positions.len()];
    for t in triangles {
        let [a, b, c] = t.map(|k| k as usize);
        let n = cross(sub(positions[b], positions[a]), sub(positions[c], positions[a]));
        // Preserve the original triangle/corner order: even a degenerate triangle whose corners
        // weld together adds each corner separately, exactly as the previous hash accumulation.
        for k in [a, b, c] {
            let sum = &mut out[remap[k] as usize];
            *sum = add(*sum, n);
        }
    }
    // Representatives precede their duplicates: normalise once per welded vertex and scatter
    // in place, with no extra output buffer or hash lookups.
    for (i, &first) in remap.iter().enumerate() {
        out[i] = if first as usize == i { normalize_or(out[i], UP) } else { out[first as usize] };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_keeps_the_rounded_length_cutoff() {
        assert_eq!(f32::from_bits(MIN_DIRECTION_SQUARE_BITS - 1).sqrt(), MIN_LENGTH);
        assert_eq!(f32::from_bits(MIN_DIRECTION_SQUARE_BITS).sqrt().to_bits(), MIN_LENGTH.to_bits() + 1);
        let fallback = [0.0, 1.0, -0.0];
        assert_eq!(normalize_or([MIN_LENGTH, -0.0, 0.0], fallback).map(f32::to_bits), fallback.map(f32::to_bits));
        let longer = f32::from_bits(MIN_LENGTH.to_bits() + 1);
        assert_eq!(normalize_or([longer, -0.0, 0.0], fallback).map(f32::to_bits), [1.0, -0.0, 0.0].map(f32::to_bits));
        for x in [f32::MAX, f32::INFINITY, f32::NAN, -f32::NAN] {
            assert_eq!(normalize_or([x, 0.0, 0.0], fallback).map(f32::to_bits), fallback.map(f32::to_bits));
        }
    }

    #[test]
    fn closest_on_a_segment() {
        let (a, b) = ([0.0, 1.0, 0.0], [4.0, 1.0, 0.0]);
        assert_eq!(closest_on_segment(a, b, [2.0, 3.0, 5.0]), ([2.0, 1.0, 0.0], 0.5));
        assert_eq!(closest_on_segment(a, b, [-2.0, 1.0, 0.0]), (a, 0.0));
        assert_eq!(closest_on_segment(a, b, [9.0, 0.0, 0.0]), (b, 1.0));
        // Of no length (or next to none): its point `a`.
        assert_eq!(closest_on_segment(a, a, [9.0, 1.0, 0.0]), (a, 0.0));
        assert_eq!(closest_on_segment(a, [1e-5, 1.0, 0.0], [9.0, 1.0, 0.0]), (a, 0.0));
    }

    /// The nearest point is finite and the weights valid and the point's own.
    fn assert_valid(p: [f64; 3], t: [[f64; 3]; 3]) -> ([f64; 3], [f64; 3]) {
        let (q, w) = closest_on_triangle(p, t[0], t[1], t[2]);
        assert!(q.iter().chain(&w).all(|v| v.is_finite()), "{p:?} on {t:?}: {q:?} {w:?}");
        assert!(w.iter().all(|&v| v >= 0.0), "{p:?} on {t:?}: {w:?}");
        assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12, "{p:?} on {t:?}: {w:?}");
        for k in 0..3 {
            let at = t[0][k] * w[0] + t[1][k] * w[1] + t[2][k] * w[2];
            assert!((at - q[k]).abs() < 1e-9, "{p:?} on {t:?}: {q:?} is not {w:?}");
        }
        (q, w)
    }

    fn assert_point(got: [f64; 3], point: [f64; 3]) {
        assert!(got.iter().zip(&point).all(|(a, b)| (a - b).abs() < 1e-12), "{got:?}, not {point:?}");
    }

    fn assert_near(got: ([f64; 3], [f64; 3]), point: [f64; 3], weights: [f64; 3]) {
        let close = |x: [f64; 3], y: [f64; 3]| x.iter().zip(&y).all(|(a, b)| (a - b).abs() < 1e-12);
        assert!(close(got.0, point) && close(got.1, weights), "{got:?}, not {point:?} {weights:?}");
    }

    #[test]
    fn closest_on_a_triangle_in_each_region() {
        let t = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let z = 0.5;
        let cases = [
            ([-1.0, -1.0, z], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            ([2.0, -0.5, z], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([-0.5, 2.0, z], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.25, -1.0, z], [0.25, 0.0, 0.0], [0.75, 0.25, 0.0]),
            ([-1.0, 0.75, z], [0.0, 0.75, 0.0], [0.25, 0.0, 0.75]),
            ([1.0, 1.0, z], [0.5, 0.5, 0.0], [0.0, 0.5, 0.5]),
            ([0.25, 0.25, z], [0.25, 0.25, 0.0], [0.5, 0.25, 0.25]),
            ([0.25, 0.25, -z], [0.25, 0.25, 0.0], [0.5, 0.25, 0.25]),
        ];
        for (p, point, weights) in cases {
            assert_near(assert_valid(p, t), point, weights);
        }
    }

    #[test]
    fn closest_on_a_triangle_is_no_farther_than_any_point_of_it() {
        let mut rng = crate::random::Rng::seeded(0x7a1);
        let mut v = || std::array::from_fn(|_| f64::from(rng.signed()) * 2.0);
        let d2 = |x: [f64; 3], y: [f64; 3]| (0..3).map(|k| (x[k] - y[k]).powi(2)).sum::<f64>();
        for _ in 0..500 {
            let (t, p) = ([v(), v(), v()], v());
            let (q, _) = assert_valid(p, t);
            for i in 0..=16 {
                for j in 0..=16 - i {
                    let (u, w) = (i as f64 / 16.0, j as f64 / 16.0);
                    let s = std::array::from_fn(|k| t[0][k] * (1.0 - u - w) + t[1][k] * u + t[2][k] * w);
                    assert!(d2(p, q) <= d2(p, s) + 1e-12, "{p:?} on {t:?}: {q:?} is farther than {s:?}");
                }
            }
        }
    }

    #[test]
    fn closest_on_a_degenerate_triangle_is_finite() {
        let (o, x, x3) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [3.0, 0.0, 0.0]);
        // a == b, the point beside the middle of what is left: on that edge, not at a corner.
        let (q, _) = assert_valid([1.5, 1.0, 0.0], [o, o, x3]);
        assert_point(q, [1.5, 0.0, 0.0]);
        assert_valid([-1.0, 1.0, 0.0], [o, o, x3]);
        // a == c, b == c.
        assert_near(assert_valid([1.5, 1.0, 0.0], [o, x3, o]), [1.5, 0.0, 0.0], [0.5, 0.5, 0.0]);
        assert_near(assert_valid([1.5, 1.0, 0.0], [o, x3, x3]), [1.5, 0.0, 0.0], [0.5, 0.5, 0.0]);
        // a == b == c: its one point.
        for p in [[2.0, 1.0, 0.0], o, [-1.0, -1.0, -1.0]] {
            assert_near(assert_valid(p, [x, x, x]), x, [1.0, 0.0, 0.0]);
        }
        // Collinear, in every order: on the longest edge, which spans all three.
        for t in [[o, x, x3], [x, o, x3], [x3, x, o], [o, x3, x]] {
            for (p, near) in [([2.0, 1.0, 0.0], [2.0, 0.0, 0.0]), ([-1.0, 0.0, 0.0], o), ([5.0, 2.0, 0.0], x3)] {
                assert_point(assert_valid(p, t).0, near);
            }
        }
        // Collinear up to rounding.
        let (q, _) = assert_valid([2.0, 1.0, 0.0], [o, x, [3.0, 1e-17, 0.0]]);
        assert_point(q, [2.0, 0.0, 0.0]);
    }

    #[test]
    fn octahedral_round_trips() {
        for v in [UP, X, [0.0, 0.0, -1.0], [0.3, -0.5, -0.8], [-0.0, 0.6, -0.8], [-1.0, -1.0, -1.0]] {
            let back = from_octahedral(octahedral(v));
            let unit = normalize_or(v, UP);
            assert!(distance(back, unit) < 1e-6, "{v:?} -> {back:?}");
        }
        // A zero vector, or one not finite: +Z.
        assert_eq!(octahedral(ZERO), [0.0, 0.0]);
        assert_eq!(octahedral([f32::NAN, 0.0, 1.0]), [0.0, 0.0]);
        assert_eq!(from_octahedral([0.0, 0.0]), [0.0, 0.0, 1.0]);
        // -0.0 folds as +0.0 does.
        assert_eq!(octahedral([-0.0, 0.5, -0.5]), octahedral([0.0, 0.5, -0.5]));
    }

    #[test]
    fn vertex_normals_weigh_by_area_and_weld() {
        // Two triangles of a tent sharing an edge, the second twice the size.
        let p = [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0], [-2.0, 2.0, 0.0]];
        let tris = [[0, 1, 2], [1, 0, 3]];
        let mut out = [ZERO; 4];
        vertex_normals(&p, &tris, &mut out);
        let along =
            normalize_or(add(cross(sub(p[1], p[0]), sub(p[2], p[0])), cross(sub(p[0], p[1]), sub(p[3], p[1]))), UP);
        assert!(distance(out[0], along) < 1e-6);
        // A vertex only degenerate triangles touch faces up.
        let mut lone = [ZERO; 3];
        vertex_normals(&[[1.0; 3]; 3], &[[0, 1, 2]], &mut lone);
        assert_eq!(lone, [UP; 3]);
        // Split at a seam (vertex 4 is vertex 0 again): welded, both get the shared normal.
        let seam = [p[0], p[1], p[2], p[3], p[0]];
        let welded = welded_vertex_normals(&seam, &[[0, 1, 2], [1, 4, 3]]);
        assert_eq!(welded[0], welded[4]);
        assert!(distance(welded[0], along) < 1e-6);
    }

    #[test]
    fn every_pass_sums_to_the_scalar_bits() {
        // The scalar pass: each corner's three components updated one at a time through `out`.
        fn scalar(positions: &[[f32; 3]], triangles: &[[u32; 3]], out: &mut [[f32; 3]]) {
            out.fill(ZERO);
            for t in triangles {
                let [a, b, c] = t.map(|k| k as usize);
                let n = cross(sub(positions[b], positions[a]), sub(positions[c], positions[a]));
                for k in [a, b, c] {
                    out[k] = add(out[k], n);
                }
            }
            for n in out.iter_mut() {
                *n = normalize_or(*n, UP);
            }
        }
        let mut rng = crate::random::Rng::seeded(0x5eed);
        let specials = [0.0, -0.0, 1e-30, f32::MAX, f32::INFINITY, f32::NAN];
        for vertices in (1..=160).chain([1000, 4099]) {
            for round in 0..4 {
                let positions: Vec<[f32; 3]> = (0..vertices)
                    .map(|_| {
                        std::array::from_fn(|_| match round {
                            // Coincident and extreme corners: degenerate, overflowing, non-finite.
                            3 if rng.below(4) == 0 => specials[rng.below(specials.len() as u32) as usize],
                            2 => (rng.below(3) as f32 - 1.0) * 1e-4,
                            _ => rng.signed() * 4.0,
                        })
                    })
                    .collect();
                let triangles: Vec<[u32; 3]> =
                    (0..vertices * 2).map(|_| std::array::from_fn(|_| rng.below(vertices as u32))).collect();
                let bits = |v: &[[f32; 3]]| v.iter().flatten().map(|x| x.to_bits()).collect::<Vec<_>>();
                let mut wide = vec![ZERO; vertices];
                scalar(&positions, &triangles, &mut wide);
                let mut padded = vec![ZERO; vertices];
                wide_vertex_normals(&positions, &triangles, &mut padded);
                assert_eq!(bits(&padded), bits(&wide), "{vertices} vertices, round {round}");
                if vertices <= 128 {
                    padded_vertex_normals::<128>(&positions, &triangles, &mut padded);
                    assert_eq!(bits(&padded), bits(&wide), "{vertices} vertices, round {round}");
                }
                if vertices <= 16 {
                    padded_vertex_normals::<16>(&positions, &triangles, &mut padded);
                    assert_eq!(bits(&padded), bits(&wide), "{vertices} vertices, round {round}");
                }
                vertex_normals(&positions, &triangles, &mut padded);
                assert_eq!(bits(&padded), bits(&wide), "{vertices} vertices, round {round}");
            }
        }
    }

    // Independent exhaustive oracle: no spatial index or vertex remap. Keep the corner order
    // because an algebraically equivalent regrouping can change floating-point shading.
    fn welded_reference(p: &[[f32; 3]], t: &[[u32; 3]]) -> Vec<[f32; 3]> {
        p.iter()
            .map(|&point| {
                let mut sum = ZERO;
                for triangle in t {
                    let [a, b, c] = triangle.map(|k| p[k as usize]);
                    let n = cross(sub(b, a), sub(c, a));
                    for corner in [a, b, c] {
                        if weld_key(corner) == weld_key(point) {
                            sum = add(sum, n);
                        }
                    }
                }
                normalize_or(sum, UP)
            })
            .collect()
    }

    fn check_welded(p: &[[f32; 3]], t: &[[u32; 3]]) {
        let bits = |normals: Vec<[f32; 3]>| normals.into_iter().map(|n| n.map(f32::to_bits)).collect::<Vec<_>>();
        assert_eq!(bits(welded_vertex_normals(p, t)), bits(welded_reference(p, t)));
    }

    #[test]
    fn welded_normals_match_corner_order_for_indexed_and_split_meshes() {
        let mut rng = crate::random::Rng::seeded(17);
        for _ in 0..32 {
            let mut p: Vec<_> =
                (0..32).map(|_| [rng.signed() * 10.0, rng.signed() * 10.0, rng.signed() * 10.0]).collect();
            // Seams, including an unreferenced representative and a quantized near-duplicate.
            p.extend_from_within(0..16);
            p[0][0] += 1e-7;
            let t: Vec<_> = (0..96).map(|_| std::array::from_fn(|_| rng.below(p.len() as u32))).collect();
            check_welded(&p, &t);
        }
    }

    #[test]
    fn welded_normals_keep_quantization_and_degenerate_fallbacks() {
        let p = [
            [-0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.49e-5, 0.0, 0.0],
            [-0.49e-5, 0.0, 0.0],
            [0.51e-5, 0.0, 0.0],
            [-0.51e-5, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1e8, 0.0, 0.0],
            [1e8, 1.0, 0.0],
            [1e8, 0.0, 1.0],
            [9.0; 3],
        ];
        let t = [[1, 6, 7], [2, 7, 6], [3, 6, 7], [4, 6, 7], [5, 7, 6], [8, 9, 10], [6, 6, 7]];
        check_welded(&p, &t);
        assert_eq!(welded_vertex_normals(&p, &[]), vec![UP; p.len()]);
        assert!(welded_vertex_normals(&[], &[]).is_empty());
        assert_eq!(welded_vertex_normals(&[[1.0; 3]; 3], &[[0, 1, 2]]), vec![UP; 3]);
    }

    #[test]
    fn welded_normals_resolve_hash_collisions_with_full_key_equality() {
        let mut p = Vec::new();
        // Force every position into the same initial slot in the 64-slot table.
        for i in 0..100_000 {
            let point = [i as f32, (i % 3) as f32 * 0.25, (i % 7) as f32];
            let [x, y, z] = weld_key(point);
            let hash = crate::random::mix(x as u64 ^ (y as u64).rotate_left(21) ^ (z as u64).rotate_left(42));
            if hash & 63 == 0 {
                p.push(point);
            }
            if p.len() == 32 {
                break;
            }
        }
        assert_eq!(p.len(), 32);
        let t: Vec<_> = (0..30).map(|i| [i, i + 1, i + 2]).collect();
        check_welded(&p, &t);
    }

    #[test]
    fn normalising_names_its_fallback() {
        assert_eq!(normalize_or([3.0, 0.0, 4.0], UP), [0.6, 0.0, 0.8]);
        assert_eq!(normalize_or(ZERO, UP), UP);
        assert_eq!(normalize_or_zero(ZERO), ZERO);
        // Shorter than the threshold: rounding, not a direction.
        assert_eq!(normalize_or_zero([MIN_LENGTH * 0.5, 0.0, 0.0]), ZERO);
        assert_eq!(normalize_or_zero([MIN_LENGTH * 2.0, 0.0, 0.0]), X);
        // No finite length: no direction either.
        assert_eq!(normalize_or([f32::NAN, 1.0, 0.0], UP), UP);
        assert_eq!(normalize_or([f32::INFINITY, 0.0, 0.0], UP), UP);
    }

    #[test]
    fn degenerate_triangles_face_up() {
        assert_eq!(face_normal([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]), UP);
        let flipped = face_normal([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        assert_eq!(flipped, [0.0, -1.0, 0.0]);
        // Collinear and coincident corners.
        assert_eq!(face_normal([0.0; 3], [1.0, 1.0, 1.0], [2.0, 2.0, 2.0]), UP);
        assert_eq!(face_normal([5.0; 3], [5.0; 3], [5.0; 3]), UP);
    }

    #[test]
    fn perpendicular_is_square_and_unit() {
        for d in [UP, X, [0.0, 0.0, 1.0], normalize_or([1.0, 2.0, 3.0], UP), [0.0, -1.0, 0.0]] {
            let p = perpendicular(d);
            assert!(dot(p, d).abs() < 1e-6, "{d:?} -> {p:?}");
            assert!((length(p) - 1.0).abs() < 1e-6);
        }
        assert_eq!(perpendicular(ZERO), UP);
    }

    #[test]
    fn perpendicular_stays_orthonormal_at_poles_equator_and_random_directions() {
        let check = |d: [f32; 3]| {
            let p = perpendicular(d);
            // Check in f64 so the measurement does not round away the f32 result's error.
            let dot64 = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| f64::from(a[k]) * f64::from(b[k])).sum::<f64>();
            let q = cross(d, p);
            for v in [p, q] {
                assert!((dot64(v, v) - 1.0).abs() < 1e-6, "length: {d:?} -> {v:?}");
                assert!(dot64(d, v).abs() < 1e-6, "orthogonality: {d:?} -> {v:?}");
            }
            assert!(dot64(p, q).abs() < 1e-6, "basis: {d:?} -> {p:?}, {q:?}");
            assert!(dot64(cross(p, q), d) > 1.0 - 2e-6, "handedness: {d:?}");
        };
        // Duff et al.'s cancellation examples for the original Frisvad construction.
        for d in [[0.00038527316, 0.00038460016, -0.99999988079], [-0.00019813581, -0.00008946839, -0.99999988079]] {
            check(d);
        }
        for sign in [-1.0f64, 1.0] {
            for exponent in 1..=70 {
                let r = 2.0f64.powi(-exponent);
                for angle in 0..32 {
                    let angle = angle as f64 * std::f64::consts::TAU / 32.0;
                    let d = [r * angle.cos(), r * angle.sin(), sign * (1.0 - r * r).sqrt()].map(|v| v as f32);
                    for d in [d, [d[2], d[0], d[1]], [d[1], d[2], d[0]]] {
                        check(d);
                    }
                }
            }
            for z in [0.0, -0.0] {
                check([0.6, (sign * 0.8) as f32, z]);
            }
        }
        let mut rng = crate::random::Rng::seeded(0xa15e_f031);
        for _ in 0..100_000 {
            let d: [f64; 3] = std::array::from_fn(|_| f64::from(rng.signed()));
            let length = d.iter().map(|v| v * v).sum::<f64>().sqrt();
            check(d.map(|v| (v / length) as f32));
        }
    }

    #[test]
    fn perpendicular_signed_zeros_face_up() {
        for bits in 0..8 {
            let zero = std::array::from_fn(|k| if bits & (1 << k) == 0 { 0.0 } else { -0.0 });
            assert_eq!(perpendicular(zero), UP);
        }
    }
}
