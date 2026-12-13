use integra_math::trig::{sin_cos_polynomial_f32, sin_cos_reduced_f32};
use integra_model::{Quat, V3};

#[inline]
pub fn construct(axis: V3, (s, c): (f32, f32)) -> Quat {
    Quat { x: axis.x * s, y: axis.y * s, z: axis.z * s, w: c }
}

#[inline]
pub fn half_polynomial(angle: f32) -> (f32, f32) {
    if angle.abs() <= std::f32::consts::FRAC_PI_4 { sin_cos_polynomial_f32(f64::from(angle)) } else { angle.sin_cos() }
}

#[inline]
pub fn half_reduced(angle: f32) -> (f32, f32) {
    if angle.abs() <= std::f32::consts::FRAC_PI_4 {
        return sin_cos_polynomial_f32(f64::from(angle));
    }
    if angle.abs() < 8192.0 {
        return sin_cos_reduced_f32(angle);
    }
    angle.sin_cos()
}

#[inline]
pub fn half_tiny(angle: f32) -> (f32, f32) {
    if angle.abs() <= 1.0 / 4096.0 { (angle, 1.0) } else { angle.sin_cos() }
}

#[inline]
pub fn half_wide_polynomial(angle: f32) -> (f32, f32) {
    if angle.abs() <= std::f32::consts::FRAC_PI_2 {
        let a = f64::from(angle);
        let t = a * a;
        let s = a
            * (1.0
                + t * (-1.0 / 6.0
                    + t * (1.0 / 120.0
                        + t * (-1.0 / 5040.0
                            + t * (1.0 / 362880.0
                                + t * (-1.0 / 39916800.0 + t * (1.0 / 6227020800.0 - t / 1307674368000.0)))))));
        let c = 1.0
            + t * (-0.5
                + t * (1.0 / 24.0
                    + t * (-1.0 / 720.0
                        + t * (1.0 / 40320.0
                            + t * (-1.0 / 3628800.0
                                + t * (1.0 / 479001600.0 + t * (-1.0 / 87178291200.0 + t / 20922789888000.0)))))));
        (s as f32, c as f32)
    } else {
        angle.sin_cos()
    }
}

#[inline]
pub fn scaled_sinc(v: V3, _: f32) -> Quat {
    let angle = v.length();
    if angle < 1e-7 {
        return construct(v, (0.5, 1.0));
    }
    let (s, c) = (angle * 0.5).sin_cos();
    construct(v, (s / angle, c))
}

#[inline]
pub fn scaled_series(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    if square <= 2.5 {
        let t = f64::from(square) * 0.25;
        let scale =
            0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 + t * (-1.0 / 10080.0 + t * (1.0 / 725760.0 - t / 79833600.0))));
        let cosine = 1.0
            + t * (-0.5
                + t * (1.0 / 24.0
                    + t * (-1.0 / 720.0 + t * (1.0 / 40320.0 + t * (-1.0 / 3628800.0 + t / 479001600.0)))));
        return construct(v, (scale as f32, cosine as f32));
    }
    let angle = square.sqrt();
    let (s, c) = half_reduced(angle * 0.5);
    construct(v, (s / angle, c))
}

#[inline]
pub fn scaled_sophus(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    if square <= 0.015625 {
        let t = f64::from(square);
        let scale = 0.5 + t * (-1.0 / 48.0 + t / 3840.0);
        let cosine = 1.0 + t * (-1.0 / 8.0 + t / 384.0);
        return construct(v, (scale as f32, cosine as f32));
    }
    let angle = square.sqrt();
    let (s, c) = (angle * 0.5).sin_cos();
    construct(v, (s / angle, c))
}

#[inline]
pub fn half_combined(angle: f32) -> (f32, f32) {
    if angle.abs() <= 1.0 / 4096.0 {
        return (angle, 1.0);
    }
    #[cfg(target_arch = "wasm32")]
    return half_reduced(angle);
    #[cfg(not(target_arch = "wasm32"))]
    half_polynomial(angle)
}

#[inline]
pub fn half_always_reduce(angle: f32) -> (f32, f32) {
    if angle.abs() >= 8192.0 || !angle.is_finite() {
        return angle.sin_cos();
    }
    if angle.abs() <= 1.0 / 4096.0 {
        return (angle, 1.0);
    }
    sin_cos_reduced_f32(angle)
}

#[inline]
pub fn scaled_ordered(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    if square < f32::from_bits(0x2834_24dc) {
        return construct(v, (0.5, 1.0));
    }
    let angle = square.sqrt();
    let axis = V3::new(v.x / angle, v.y / angle, v.z / angle);
    construct(axis, half_combined(angle * 0.5))
}

#[inline]
pub fn scaled_series_f32(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    if square <= 2.5 {
        let t = square * 0.25;
        let t2 = t * t;
        let t4 = t2 * t2;
        let scale = (0.5 - t * (1.0 / 12.0)) + t2 * ((1.0 / 240.0 - t * (1.0 / 10080.0)) + t2 * (1.0 / 725760.0));
        let cosine =
            (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0)) + t4 * (1.0 / 40320.0 - t * (1.0 / 3628800.0));
        return construct(v, (scale, cosine));
    }
    let angle = square.sqrt();
    let (s, c) = half_combined(angle * 0.5);
    construct(v, (s / angle, c))
}

#[inline]
pub fn scaled_series_small(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let cosine = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        return construct(v, (scale, cosine));
    }
    let angle = square.sqrt();
    let (s, c) = half_combined(angle * 0.5);
    construct(v, (s / angle, c))
}

#[inline]
pub fn half_check_low_first(angle: f32) -> (f32, f32) {
    let magnitude = angle.abs();
    if magnitude <= std::f32::consts::FRAC_PI_4 {
        if magnitude <= 1.0 / 4096.0 {
            return (angle, 1.0);
        }
        return sin_cos_polynomial_f32(f64::from(angle));
    }
    if magnitude < 262_144.0 {
        return sin_cos_reduced_f32(angle);
    }
    angle.sin_cos()
}

// ---- Half-angle sine/cosine with a shorter dependency chain (sub-creek-h2bw) ----
// Arm optimized-routines sincosf coefficients, as in integra_math::trig.
const S1: f64 = f64::from_bits(0xbfc555545995a603);
const S2: f64 = f64::from_bits(0x3f81107605230bc4);
const S3: f64 = f64::from_bits(0xbf2994eb3774cf24);
const C1: f64 = f64::from_bits(0xbfdffffffd0c621c);
const C2: f64 = f64::from_bits(0x3fa55553e1068f19);
const C3: f64 = f64::from_bits(0xbf56c087e89a359d);
const C4: f64 = f64::from_bits(0x3ef99343027bf8c3);

/// The production half-angle pair, copied so candidates can be compared bit for bit.
#[inline]
pub fn half_production(half: f32) -> (f32, f32) {
    let magnitude = half.to_bits() & 0x7fff_ffff;
    if magnitude >= 262_144.0f32.to_bits() {
        return half.sin_cos();
    }
    if magnitude <= std::f32::consts::FRAC_PI_4.to_bits() {
        if magnitude <= (1.0f32 / 4096.0).to_bits() {
            return (half, 1.0);
        }
        return sin_cos_polynomial_f32(f64::from(half));
    }
    sin_cos_reduced_f32(half)
}

#[inline(always)]
fn reduce(x: f32) -> (f64, u32) {
    const BIAS: f64 = (3u64 << 51) as f64;
    let x = f64::from(x);
    let biased = x * std::f64::consts::FRAC_2_PI + BIAS;
    let quadrant = (biased.to_bits() & 3) as u32;
    let k = biased - BIAS;
    ((x - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11, quadrant)
}

/// Estrin evaluation of the same degree-7/8 pair: sin(r) and cos(r) before rounding.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn estrin_pair(r: f64) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    let t = r * r;
    unsafe {
        let tt = _mm_set1_pd(t);
        let a = _mm_add_pd(_mm_set_pd(C1, 1.0), _mm_mul_pd(tt, _mm_set_pd(C2, S1)));
        let b = _mm_add_pd(_mm_set_pd(C3, S2), _mm_mul_pd(tt, _mm_set_pd(C4, S3)));
        let p = _mm_add_pd(a, _mm_mul_pd(_mm_set1_pd(t * t), b));
        _mm_cvtpd_ps(_mm_add_pd(_mm_mul_pd(_mm_set_pd(t, r), p), _mm_set_pd(1.0, -0.0)))
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn horner_pair(r: f64) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    let t = r * r;
    unsafe {
        let squared = _mm_set1_pd(t);
        let mut p = _mm_set_pd(C4, S3);
        for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
            p = _mm_add_pd(_mm_set_pd(c, s), _mm_mul_pd(squared, p));
        }
        _mm_cvtpd_ps(_mm_add_pd(_mm_mul_pd(_mm_set_pd(t, r), p), _mm_set_pd(1.0, -0.0)))
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn in_quadrant(p: std::arch::x86_64::__m128, quadrant: u32) -> (f32, f32) {
    use std::arch::x86_64::*;
    unsafe {
        let swapped = _mm_shuffle_ps::<0xe1>(p, p);
        let mask = _mm_castsi128_ps(_mm_set1_epi32(-((quadrant & 1) as i32)));
        let p = _mm_xor_ps(p, _mm_and_ps(_mm_xor_ps(p, swapped), mask));
        let signs =
            _mm_castsi128_ps(_mm_setr_epi32(((quadrant & 2) << 30) as i32, (((quadrant + 1) & 2) << 30) as i32, 0, 0));
        let p = _mm_xor_ps(p, signs);
        (_mm_cvtss_f32(p), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(p, p)))
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn first_two(p: std::arch::x86_64::__m128) -> (f32, f32) {
    use std::arch::x86_64::*;
    unsafe { (_mm_cvtss_f32(p), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(p, p))) }
}

/// Production's branches with the Estrin pair.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn half_estrin(half: f32) -> (f32, f32) {
    let magnitude = half.to_bits() & 0x7fff_ffff;
    if magnitude >= 262_144.0f32.to_bits() {
        return half.sin_cos();
    }
    if magnitude <= std::f32::consts::FRAC_PI_4.to_bits() {
        if magnitude <= (1.0f32 / 4096.0).to_bits() {
            return (half, 1.0);
        }
        return first_two(estrin_pair(f64::from(half)));
    }
    let (r, q) = reduce(half);
    in_quadrant(estrin_pair(r), q)
}

/// One reduced path below 2^18: no tiny or first-octant branch.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn half_unified(half: f32) -> (f32, f32) {
    if half.to_bits() & 0x7fff_ffff >= 262_144.0f32.to_bits() {
        return half.sin_cos();
    }
    let (r, q) = reduce(half);
    in_quadrant(estrin_pair(r), q)
}

/// One reduced path below 2^18 with production's Horner pair.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn half_unified_horner(half: f32) -> (f32, f32) {
    if half.to_bits() & 0x7fff_ffff >= 262_144.0f32.to_bits() {
        return half.sin_cos();
    }
    let (r, q) = reduce(half);
    in_quadrant(horner_pair(r), q)
}

/// Swap masks and sign bits of the quadrant restore, one 32-byte row per quadrant.
#[cfg(target_arch = "x86_64")]
#[repr(C, align(16))]
struct QuadrantRestore([[u32; 4]; 8]);

#[cfg(target_arch = "x86_64")]
static RESTORE: QuadrantRestore = {
    const S: u32 = 0x8000_0000;
    const M: u32 = u32::MAX;
    QuadrantRestore([
        [0, 0, 0, 0],
        [0, 0, 0, 0],
        [M, M, 0, 0],
        [0, S, 0, 0],
        [0, 0, 0, 0],
        [S, S, 0, 0],
        [M, M, 0, 0],
        [S, 0, 0, 0],
    ])
};

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn restore_from_table(p: std::arch::x86_64::__m128, quadrant: usize) -> (f32, f32) {
    use std::arch::x86_64::*;
    unsafe {
        let row = RESTORE.0.as_ptr().add(2 * quadrant).cast::<__m128>();
        let swapped = _mm_shuffle_ps::<0xe1>(p, p);
        let p = _mm_xor_ps(p, _mm_and_ps(_mm_xor_ps(p, swapped), *row));
        let p = _mm_xor_ps(p, *row.add(1));
        (_mm_cvtss_f32(p), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(p, p)))
    }
}

/// Reduce the full angle: x/π with the biased rounding, and the remainder of x/2.
#[inline(always)]
fn reduce_angle(angle: f32) -> (f64, usize) {
    const BIAS: f64 = (3u64 << 51) as f64;
    let x = f64::from(angle);
    let biased = x * std::f64::consts::FRAC_1_PI + BIAS;
    let quadrant = (biased.to_bits() & 3) as usize;
    let k = biased - BIAS;
    ((x * 0.5 - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11, quadrant)
}

/// Production's branches on the full angle, the table restore, Horner pair.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn angle_table(angle: f32) -> (f32, f32) {
    let magnitude = angle.to_bits() & 0x7fff_ffff;
    if magnitude >= 524_288.0f32.to_bits() {
        return (angle * 0.5).sin_cos();
    }
    if magnitude <= std::f32::consts::FRAC_PI_2.to_bits() {
        if magnitude <= (1.0f32 / 2048.0).to_bits() {
            return (angle * 0.5, 1.0);
        }
        return first_two(horner_pair(f64::from(angle) * 0.5));
    }
    let (r, q) = reduce_angle(angle);
    restore_from_table(horner_pair(r), q)
}

/// As `angle_table` with the Estrin pair.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn angle_table_estrin(angle: f32) -> (f32, f32) {
    let magnitude = angle.to_bits() & 0x7fff_ffff;
    if magnitude >= 524_288.0f32.to_bits() {
        return (angle * 0.5).sin_cos();
    }
    if magnitude <= std::f32::consts::FRAC_PI_2.to_bits() {
        if magnitude <= (1.0f32 / 2048.0).to_bits() {
            return (angle * 0.5, 1.0);
        }
        return first_two(estrin_pair(f64::from(angle) * 0.5));
    }
    let (r, q) = reduce_angle(angle);
    restore_from_table(estrin_pair(r), q)
}

/// Branch-free below 2^19 radians with the table restore.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn angle_unified_table(angle: f32) -> (f32, f32) {
    if angle.to_bits() & 0x7fff_ffff >= 524_288.0f32.to_bits() {
        return (angle * 0.5).sin_cos();
    }
    let (r, q) = reduce_angle(angle);
    restore_from_table(estrin_pair(r), q)
}

#[cfg(target_arch = "x86_64")]
pub fn exhaustive_angle(name: &str, candidate: fn(f32) -> (f32, f32)) -> usize {
    exhaustive(name, 524_288.0f32.to_bits(), candidate, |angle| half_production(angle * 0.5))
}

#[cfg(target_arch = "x86_64")]
pub fn exhaustive(
    name: &str,
    limit: u32,
    candidate: fn(f32) -> (f32, f32),
    reference: fn(f32) -> (f32, f32),
) -> usize {
    let threads = 8u32;
    let differences = std::thread::scope(|scope| {
        (0..threads)
            .map(|i| {
                scope.spawn(move || {
                    let mut count = 0usize;
                    let mut first = None;
                    let mut bits = i;
                    while bits < limit {
                        for sign in [0, 0x8000_0000] {
                            let x = f32::from_bits(bits | sign);
                            let (a, b) = candidate(x);
                            let (c, d) = reference(x);
                            if a.to_bits() != c.to_bits() || b.to_bits() != d.to_bits() {
                                count += 1;
                                first.get_or_insert(x);
                            }
                        }
                        bits += threads;
                    }
                    (count, first)
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    let total = differences.iter().map(|d| d.0).sum();
    let first = differences.iter().filter_map(|d| d.1).collect::<Vec<_>>();
    println!("{name}: {total} differing inputs below {}; first {first:?}", f32::from_bits(limit));
    total
}

// π/2 = C1 + C2 + C3: 25 + 25 + 53 bits. k·C1 and k·C2 are exact below 2^28, and so are both
// subtractions: x - k·C1 is a multiple of 2^-24 below 8, and the next a multiple of 2^-50.
const C1_25: f64 = f64::from_bits(0x3FF9_21FB_5000_0000); // 0x1.921fb5p0
const C2_25: f64 = f64::from_bits(0x3E51_10B4_6000_0000); // 0x1.110b46p-26
const C3_53: f64 = f64::from_bits(0x3C91_A626_3314_5C07); // 0x1.1a62633145c07p-54

#[inline(always)]
fn reduce_angle3(angle: f32) -> (f64, usize) {
    const BIAS: f64 = (3u64 << 51) as f64;
    let x = f64::from(angle);
    let biased = x * std::f64::consts::FRAC_1_PI + BIAS;
    let quadrant = (biased.to_bits() & 3) as usize;
    let k = biased - BIAS;
    (((x * 0.5 - k * C1_25) - k * C2_25) - k * C3_53, quadrant)
}

/// Three-part reduction through |angle| < 2^29.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn angle_table3(angle: f32) -> (f32, f32) {
    let magnitude = angle.to_bits() & 0x7fff_ffff;
    if magnitude >= 536_870_912.0f32.to_bits() {
        return (angle * 0.5).sin_cos();
    }
    if magnitude <= std::f32::consts::FRAC_PI_2.to_bits() {
        if magnitude <= (1.0f32 / 2048.0).to_bits() {
            return (angle * 0.5, 1.0);
        }
        return first_two(horner_pair(f64::from(angle) * 0.5));
    }
    let (r, q) = reduce_angle3(angle);
    restore_from_table(horner_pair(r), q)
}

/// ULP distance between binary32 values of the same sign class.
fn ulps(a: f32, b: f32) -> u32 {
    let key = |v: f32| {
        let i = v.to_bits() as i32;
        if i < 0 { i32::MIN - i } else { i }
    };
    key(a).abs_diff(key(b))
}

/// Largest ULP error against the double-precision sine and cosine of the exact half-angle,
/// over every binary32 angle magnitude in `from..to` (both signs).
#[cfg(target_arch = "x86_64")]
pub fn accuracy(name: &str, from: f32, to: f32, candidate: fn(f32) -> (f32, f32)) -> (u32, usize) {
    let (from, to) = (from.to_bits(), to.to_bits());
    let threads = 8u32;
    let results = std::thread::scope(|scope| {
        (0..threads)
            .map(|i| {
                scope.spawn(move || {
                    let (mut worst, mut inexact) = (0u32, 0usize);
                    let mut bits = from + i;
                    while bits < to {
                        for sign in [0, 0x8000_0000] {
                            let angle = f32::from_bits(bits | sign);
                            let (s, c) = (f64::from(angle) * 0.5).sin_cos();
                            let (a, b) = candidate(angle);
                            let e = ulps(a, s as f32).max(ulps(b, c as f32));
                            worst = worst.max(e);
                            inexact += usize::from(e > 0);
                        }
                        bits += threads;
                    }
                    (worst, inexact)
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    let worst = results.iter().map(|r| r.0).max().unwrap();
    let inexact = results.iter().map(|r| r.1).sum();
    println!("{name}: max {worst} ULP, {inexact} not correctly rounded, angles in {}..{}", f32::from_bits(from), f32::from_bits(to));
    (worst, inexact)
}

/// Three-part reduction through |angle| < 2^29 with the Estrin pair.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn angle_table3_estrin(angle: f32) -> (f32, f32) {
    let magnitude = angle.to_bits() & 0x7fff_ffff;
    if magnitude >= 536_870_912.0f32.to_bits() {
        return (angle * 0.5).sin_cos();
    }
    if magnitude <= std::f32::consts::FRAC_PI_2.to_bits() {
        if magnitude <= (1.0f32 / 2048.0).to_bits() {
            return (angle * 0.5, 1.0);
        }
        return first_two(estrin_pair(f64::from(angle) * 0.5));
    }
    let (r, q) = reduce_angle3(angle);
    restore_from_table(estrin_pair(r), q)
}

/// Two-part reduction below 2^19 radians, three-part above.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn angle_table23(angle: f32) -> (f32, f32) {
    let magnitude = angle.to_bits() & 0x7fff_ffff;
    if magnitude <= std::f32::consts::FRAC_PI_2.to_bits() {
        if magnitude <= (1.0f32 / 2048.0).to_bits() {
            return (angle * 0.5, 1.0);
        }
        return first_two(horner_pair(f64::from(angle) * 0.5));
    }
    let (r, q) = if magnitude < 524_288.0f32.to_bits() {
        reduce_angle(angle)
    } else if magnitude < 536_870_912.0f32.to_bits() {
        reduce_angle3(angle)
    } else {
        return (angle * 0.5).sin_cos();
    };
    restore_from_table(horner_pair(r), q)
}

/// `Quat::from_axis_angle` as plane-abwz left it, for the baseline column.
#[inline]
pub fn axis_plane_abwz(axis: V3, angle: f32) -> Quat {
    construct(axis, half_production(angle * 0.5))
}

/// `Quat::from_scaled_axis` as plane-abwz left it, for the baseline column.
#[inline]
pub fn scaled_plane_abwz(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    let (scale, w) = if square <= 1.0 / 16_777_216.0 {
        (0.5, 1.0)
    } else if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else {
        let angle = square.sqrt();
        let (s, c) = half_production(angle * 0.5);
        (s / angle, c)
    };
    Quat { x: v.x * scale, y: v.y * scale, z: v.z * scale, w }
}

/// Production's half-angle pair through the public constructor.
#[inline]
pub fn production_pair(angle: f32) -> (f32, f32) {
    let q = Quat::from_axis_angle(V3::X, angle);
    (q.x, q.w)
}

/// Production with the tiny path returned early.
#[inline]
pub fn scaled_early(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    if square <= 1.0 / 16_777_216.0 {
        return Quat { x: v.x * 0.5, y: v.y * 0.5, z: v.z * 0.5, w: 1.0 };
    }
    let (scale, w) = if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else {
        let angle = square.sqrt();
        let q = Quat::from_axis_angle(V3::X, angle);
        (q.x / angle, q.w)
    };
    Quat { x: v.x * scale, y: v.y * scale, z: v.z * scale, w }
}

/// Production in SSE lanes: one packed square, scale and store.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_sse(v: V3, _: f32) -> Quat {
    use std::arch::x86_64::*;
    unsafe {
        let p = _mm_setr_ps(v.x, v.y, v.z, 0.0);
        let sq = _mm_mul_ps(p, p);
        let square = _mm_cvtss_f32(_mm_add_ss(_mm_add_ss(sq, _mm_shuffle_ps::<0x55>(sq, sq)), _mm_movehl_ps(sq, sq)));
        let (scale, w) = if square <= 1.0 / 16_777_216.0 {
            (0.5, 1.0)
        } else if square <= 0.25 {
            let t = square * 0.25;
            let t2 = t * t;
            let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
            let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
            (scale, w)
        } else {
            let angle = square.sqrt();
            let q = Quat::from_axis_angle(V3::X, angle);
            (q.x / angle, q.w)
        };
        let xyz = _mm_mul_ps(p, _mm_set1_ps(scale));
        // Lane 3 of p is +0: clear whatever sign the scale gave it, then place w.
        let out = _mm_or_ps(_mm_and_ps(xyz, _mm_castsi128_ps(_mm_setr_epi32(-1, -1, -1, 0))), _mm_setr_ps(0.0, 0.0, 0.0, w));
        let [x, y, z, w]: [f32; 4] = std::mem::transmute(out);
        Quat { x, y, z, w }
    }
}

/// Production's half-angle pair with the Estrin polynomial.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn angle_table23_estrin(angle: f32) -> (f32, f32) {
    let magnitude = angle.to_bits() & 0x7fff_ffff;
    if magnitude <= std::f32::consts::FRAC_PI_2.to_bits() {
        if magnitude <= (1.0f32 / 2048.0).to_bits() {
            return (angle * 0.5, 1.0);
        }
        return first_two(estrin_pair(f64::from(angle) * 0.5));
    }
    let (r, q) = if magnitude < 524_288.0f32.to_bits() {
        reduce_angle(angle)
    } else if magnitude < 536_870_912.0f32.to_bits() {
        reduce_angle3(angle)
    } else {
        return (angle * 0.5).sin_cos();
    };
    restore_from_table(estrin_pair(r), q)
}

/// Production's scaled-axis constructor with the Estrin pair.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_estrin(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    let (scale, w) = if square <= 1.0 / 16_777_216.0 {
        (0.5, 1.0)
    } else if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else {
        let angle = square.sqrt();
        let (s, c) = angle_table23_estrin(angle);
        (s / angle, c)
    };
    Quat { x: v.x * scale, y: v.y * scale, z: v.z * scale, w }
}

/// Production with the final product in SSE lanes: (x, y, z, 1)·(s, s, s, w).
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_packed_tail(v: V3, _: f32) -> Quat {
    use std::arch::x86_64::*;
    let square = v.dot(v);
    let (scale, w) = if square <= 1.0 / 16_777_216.0 {
        (0.5, 1.0)
    } else if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else {
        let angle = square.sqrt();
        let q = Quat::from_axis_angle(V3::X, angle);
        (q.x / angle, q.w)
    };
    unsafe {
        let q = _mm_mul_ps(_mm_setr_ps(v.x, v.y, v.z, 1.0), _mm_setr_ps(scale, scale, scale, w));
        let mut lanes = [0.0f32; 4];
        _mm_storeu_ps(lanes.as_mut_ptr(), q);
        Quat { x: lanes[0], y: lanes[1], z: lanes[2], w: lanes[3] }
    }
}

/// As `scaled_packed_tail`, the tiny path returned early with constant factors.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_packed_early(v: V3, _: f32) -> Quat {
    use std::arch::x86_64::*;
    let packed = |scale: f32, w: f32| unsafe {
        let q = _mm_mul_ps(_mm_setr_ps(v.x, v.y, v.z, 1.0), _mm_setr_ps(scale, scale, scale, w));
        let mut lanes = [0.0f32; 4];
        _mm_storeu_ps(lanes.as_mut_ptr(), q);
        Quat { x: lanes[0], y: lanes[1], z: lanes[2], w: lanes[3] }
    };
    let square = v.dot(v);
    if square <= 1.0 / 16_777_216.0 {
        return packed(0.5, 1.0);
    }
    let (scale, w) = if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else {
        let angle = square.sqrt();
        let q = Quat::from_axis_angle(V3::X, angle);
        (q.x / angle, q.w)
    };
    packed(scale, w)
}

/// The unrounded f64 pair (sin r, cos r) of production's degree-7/8 polynomial.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn pair_f64(r: f64) -> std::arch::x86_64::__m128d {
    use std::arch::x86_64::*;
    let t = r * r;
    unsafe {
        let squared = _mm_set1_pd(t);
        let mut p = _mm_set_pd(C4, S3);
        for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
            p = _mm_add_pd(_mm_set_pd(c, s), _mm_mul_pd(squared, p));
        }
        _mm_add_pd(_mm_mul_pd(_mm_set_pd(t, r), p), _mm_set_pd(1.0, -0.0))
    }
}

/// Quadrant restore on f64 lanes: odd quadrants swap, then the two sign masks.
#[cfg(target_arch = "x86_64")]
#[repr(C, align(16))]
struct Restore64([[u64; 2]; 8]);

#[cfg(target_arch = "x86_64")]
static RESTORE64: Restore64 = {
    const S: u64 = 1 << 63;
    const M: u64 = u64::MAX;
    Restore64([[0, 0], [0, 0], [M, M], [0, S], [0, 0], [S, S], [M, M], [S, 0]])
};

/// sin(x/2)/x and cos(x/2) for |x| > π/2 below 2^29, the division folded into f64 before the one rounding.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn scaled_reduced_fold(angle: f32) -> (f32, f32) {
    use std::arch::x86_64::*;
    let magnitude = angle.to_bits();
    let x = f64::from(angle);
    let inv = 1.0 / x;
    const BIAS: f64 = (3u64 << 51) as f64;
    let biased = x * std::f64::consts::FRAC_1_PI + BIAS;
    let quadrant = (biased.to_bits() & 3) as usize;
    let k = biased - BIAS;
    let r = if magnitude < 524_288.0f32.to_bits() {
        (x * 0.5 - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11
    } else {
        ((x * 0.5 - k * C1_25) - k * C2_25) - k * C3_53
    };
    unsafe {
        let p = pair_f64(r);
        let row = RESTORE64.0.as_ptr().add(2 * quadrant).cast::<__m128d>();
        let swapped = _mm_shuffle_pd::<1>(p, p);
        let p = _mm_xor_pd(p, _mm_and_pd(_mm_xor_pd(p, swapped), *row));
        let p = _mm_xor_pd(p, *row.add(1));
        let q = _mm_cvtpd_ps(_mm_mul_pd(p, _mm_set_pd(1.0, inv)));
        (_mm_cvtss_f32(q), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(q, q)))
    }
}

/// Production's tiny and small paths; through |v| = π/2 the f64 pair at t = |v|²/4 without a
/// square root or division (sin r / 2r is half the sine polynomial); beyond, the fold.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_octant_fold(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    let (scale, w) = if square <= 1.0 / 16_777_216.0 {
        (0.5, 1.0)
    } else if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else if square <= 2.467_401_1 {
        let t = f64::from(square) * 0.25;
        let scale = 0.5 * (1.0 + t * (S1 + t * (S2 + t * S3)));
        let w = 1.0 + t * (C1 + t * (C2 + t * (C3 + t * C4)));
        (scale as f32, w as f32)
    } else {
        let angle = square.sqrt();
        if angle.to_bits() < 536_870_912.0f32.to_bits() {
            scaled_reduced_fold(angle)
        } else {
            let (s, c) = (angle * 0.5).sin_cos();
            (s / angle, c)
        }
    };
    Quat { x: v.x * scale, y: v.y * scale, z: v.z * scale, w }
}

/// Production with only the octant change (reduced range unchanged).
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_octant(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    let (scale, w) = if square <= 1.0 / 16_777_216.0 {
        (0.5, 1.0)
    } else if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else if square <= 2.467_401_1 {
        let t = f64::from(square) * 0.25;
        let scale = 0.5 * (1.0 + t * (S1 + t * (S2 + t * S3)));
        let w = 1.0 + t * (C1 + t * (C2 + t * (C3 + t * C4)));
        (scale as f32, w as f32)
    } else {
        let angle = square.sqrt();
        let q = Quat::from_axis_angle(V3::X, angle);
        (q.x / angle, q.w)
    };
    Quat { x: v.x * scale, y: v.y * scale, z: v.z * scale, w }
}

/// Production's factors, then the quaternion as one packed product, (x, y, z, 1)·(s, s, s, w),
/// read back lane by lane instead of through a stack array (sub-phone-xvnq). The same IEEE
/// products: 1·w is w.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_lanes(v: V3, _: f32) -> Quat {
    use std::arch::x86_64::*;
    let square = v.dot(v);
    let (scale, w) = if square <= 1.0 / 16_777_216.0 {
        (0.5, 1.0)
    } else if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else {
        let angle = square.sqrt();
        let q = Quat::from_axis_angle(V3::X, angle);
        (q.x / angle, q.w)
    };
    // SAFETY: SSE is baseline on x86_64.
    unsafe { quat_lanes(_mm_mul_ps(_mm_setr_ps(v.x, v.y, v.z, 1.0), _mm_setr_ps(scale, scale, scale, w))) }
}

/// Production with the tiny result returned early as one packed product with constant factors.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_tiny_lanes(v: V3, _: f32) -> Quat {
    use std::arch::x86_64::*;
    let square = v.dot(v);
    if square <= 1.0 / 16_777_216.0 {
        // SAFETY: SSE is baseline on x86_64.
        return unsafe { quat_lanes(_mm_mul_ps(_mm_setr_ps(v.x, v.y, v.z, 1.0), _mm_setr_ps(0.5, 0.5, 0.5, 1.0))) };
    }
    Quat::from_scaled_axis(v)
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn quat_lanes(q: std::arch::x86_64::__m128) -> Quat {
    use std::arch::x86_64::*;
    unsafe {
        Quat {
            x: _mm_cvtss_f32(q),
            y: _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(q, q)),
            z: _mm_cvtss_f32(_mm_movehl_ps(q, q)),
            w: _mm_cvtss_f32(_mm_shuffle_ps::<0xff>(q, q)),
        }
    }
}

/// `tiny_lanes`'s early tiny return and `lanes`'s packed product on the other paths, written out so
/// that both stores are single packed ones (sub-phone-xvnq). `ESTRIN`: the bit-identical Estrin
/// pair (`angle_table23_estrin`), glibc's shorter polynomial chain, on the trigonometric path.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn scaled_lanes_tiny<const ESTRIN: bool>(v: V3, _: f32) -> Quat {
    use std::arch::x86_64::*;
    let square = v.dot(v);
    // SAFETY: SSE is baseline on x86_64.
    let packed = |scale: f32, w: f32| unsafe {
        quat_lanes(_mm_mul_ps(_mm_setr_ps(v.x, v.y, v.z, 1.0), _mm_setr_ps(scale, scale, scale, w)))
    };
    if square <= 1.0 / 16_777_216.0 {
        return packed(0.5, 1.0);
    }
    let (scale, w) = if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else {
        let angle = square.sqrt();
        let (s, c) = if ESTRIN {
            angle_table23_estrin(angle)
        } else {
            let q = Quat::from_axis_angle(V3::X, angle);
            (q.x, q.w)
        };
        (s / angle, c)
    };
    packed(scale, w)
}

/// Production before sub-phone-xvnq (sub-creek-h2bw): the tiny factors through the shared scalar
/// product, the full angle's sine and cosine from `half_angle_sin_cos` (here through
/// `from_axis_angle` about X, the same bits).
#[inline]
pub fn scaled_creek(v: V3, _: f32) -> Quat {
    let square = v.dot(v);
    let (scale, w) = if square <= 1.0 / 16_777_216.0 {
        (0.5, 1.0)
    } else if square <= 0.25 {
        let t = square * 0.25;
        let t2 = t * t;
        let scale = 0.5 + t * (-1.0 / 12.0 + t * (1.0 / 240.0 - t * (1.0 / 10080.0)));
        let w = (1.0 - t * 0.5) + t2 * (1.0 / 24.0 - t * (1.0 / 720.0));
        (scale, w)
    } else {
        let angle = square.sqrt();
        let q = Quat::from_axis_angle(V3::X, angle);
        (q.x / angle, q.w)
    };
    Quat { x: v.x * scale, y: v.y * scale, z: v.z * scale, w }
}
