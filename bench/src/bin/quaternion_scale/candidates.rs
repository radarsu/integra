//! Candidate forms of `Quat::scale`, each with production's contract: the short way round, exact
//! angle scaling outside 0..=1 (the same rotation-vector round trip), within 1e-6 of the f64 power.

use std::hint::select_unpredictable;

use integra_model::Quat;

/// `Quat::scale` as rich-ember-sddi landed it (5b1a094a0), frozen: production must keep its bits.
#[inline]
pub fn rich_ember(q: Quat, t: f32) -> Quat {
    if (0.0..=1.0).contains(&t) {
        let d = q.w.abs();
        let signed = |weight: f32| if q.w < 0.0 { -weight } else { weight };
        if d > 0.9995 {
            near(q, t)
        } else {
            let (a, b) = weights(d, t);
            let b = signed(b);
            Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
        }
    } else {
        Quat::from_scaled_axis(q.to_scaled_axis() * t)
    }
}

/// Production's small-angle branch: normalized lerp from the identity.
#[inline(always)]
fn near(q: Quat, t: f32) -> Quat {
    let d = q.w.abs();
    let b = if q.w < 0.0 { -t } else { t };
    let q = Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: 1.0 + (d - 1.0) * t };
    let inverse = q.dot(q).sqrt().recip();
    Quat { x: q.x * inverse, y: q.y * inverse, z: q.z * inverse, w: q.w * inverse }
}

/// `interpolation_weights` of math.rs (Eberly's angle-reduced ratio polynomial), up to the
/// short weight and its unit-circle root: (short, root, one_plus_d).
#[inline(always)]
fn short_weight(d: f32, t: f32) -> (f32, f32) {
    let one_plus_d = 1.0 + d;
    let inv_length = 1.0 / (2.0 * one_plus_d).sqrt();
    let y = 1.0 - one_plus_d * inv_length;
    let u = 2.0 * t.min(1.0 - t);
    (u * ratio(u, y) * inv_length, one_plus_d)
}

/// Eberly's five-term ratio sin(uφ)/(u sin φ) for y = 1 - cos φ, φ <= π/4.
#[inline(always)]
fn ratio(u: f32, y: f32) -> f32 {
    let u2 = u * u;
    const MU: f32 = 1.146_802;
    let mut ratio = 1.0 + (25.0 - u2) * (MU / 55.0) * y;
    ratio = 1.0 + (16.0 - u2) * (1.0 / 36.0) * y * ratio;
    ratio = 1.0 + (9.0 - u2) * (1.0 / 21.0) * y * ratio;
    ratio = 1.0 + (4.0 - u2) * (1.0 / 10.0) * y * ratio;
    1.0 + (1.0 - u2) * (1.0 / 3.0) * y * ratio
}

#[inline(always)]
fn weights(d: f32, t: f32) -> (f32, f32) {
    let (short, one_plus_d) = short_weight(d, t);
    let long = (1.0 - (1.0 - d) * one_plus_d * short * short).sqrt() - d * short;
    if t > 0.5 { (short, long) } else { (long, short) }
}

/// Outside 0..=1: production's exact angle scaling, kept out of line so the interpolation
/// path is small enough for the compiler to inline at the call site.
#[cold]
#[inline(never)]
fn extrapolated(q: Quat, t: f32) -> Quat {
    Quat::from_scaled_axis(q.to_scaled_axis() * t)
}

/// Production's arithmetic, bit for bit, with the extrapolation out of line. Production is not
/// inlined (its rotation-vector round trip makes it too big), so every call stores its result
/// through memory as four scalars that the caller reloads as one vector: a failed store forward.
#[inline]
pub fn outlined(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near(q, t);
    }
    let (a, b) = weights(d, t);
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

/// `outlined` with the half of t chosen without a branch (t is uniform in the hot callers).
#[inline]
pub fn branchless(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near(q, t);
    }
    let (short, one_plus_d) = short_weight(d, t);
    let long = (1.0 - (1.0 - d) * one_plus_d * short * short).sqrt() - d * short;
    let upper = t > 0.5;
    let (a, b) = (select_unpredictable(upper, short, long), select_unpredictable(upper, long, short));
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

/// `branchless` without the small-angle lerp: the reduced polynomial is exact at d = 1
/// (y = 0, short = min(t, 1-t)) and loses nothing near it (y's absolute error enters the
/// ratio with a factor below 1/3).
#[inline]
pub fn unified(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    let (short, one_plus_d) = short_weight(d, t);
    let long = (1.0 - (1.0 - d) * one_plus_d * short * short).sqrt() - d * short;
    let upper = t > 0.5;
    let (a, b) = (select_unpredictable(upper, short, long), select_unpredictable(upper, long, short));
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

/// The identity start folded in: with m = min(t, 1-t), root = cos(mθ). For t <= 1/2 the scalar
/// part is root itself (cos tθ); for t > 1/2 it is d·root + sin²θ·short = cos((1-m)θ).
#[inline]
pub fn folded(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    let (short, one_plus_d) = short_weight(d, t);
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let upper = t > 0.5;
    let b = select_unpredictable(upper, root - d * short, short);
    let w = select_unpredictable(upper, d * root + sin2 * short, root);
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// `folded` with the half-angle cosine c = sqrt((1+d)/2) taken directly (one rounding fewer in
/// y = 1 - c, exact by Sterbenz) and the division 1/(2c) issued beside the polynomial, off the
/// dependency chain.
#[inline]
pub fn half_cosine(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    let one_plus_d = 1.0 + d;
    let c = (one_plus_d * 0.5).sqrt();
    let half_secant = 0.5 / c;
    let u = 2.0 * t.min(1.0 - t);
    let short = u * ratio(u, 1.0 - c) * half_secant;
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let upper = t > 0.5;
    let b = select_unpredictable(upper, root - d * short, short);
    let w = select_unpredictable(upper, d * root + sin2 * short, root);
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// Below a half-angle of acos(0.9995) (y = 1 - d <= 5e-4), two terms of each power series in y
/// replace the normalized lerp, with no square root or division: Eberly's ratio for the vector
/// weight, sin(tθ)/sinθ = t(1 + (1-t²)y/3·(1 + (4-t²)y/10)), and the hypergeometric series of
/// the scalar part, cos(tθ) = 1 - t²y(1 + (1-t²)y/6). The next terms are below 1e-11 there. At
/// t = 1 the result is exactly ±q, at t = 0 the identity (signed zeros as production).
#[inline(always)]
fn near_series(q: Quat, t: f32) -> Quat {
    let d = q.w.abs();
    let y = 1.0 - d;
    let t2 = t * t;
    let one_minus = 1.0 - t2;
    let b = t + t * (one_minus * (1.0 / 3.0) * y) * (1.0 + (4.0 - t2) * (1.0 / 10.0) * y);
    let w = 1.0 - t2 * y * (1.0 + one_minus * (1.0 / 6.0) * y);
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// `branchless` with `near_series` for the small-angle branch.
#[inline]
pub fn series(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near_series(q, t);
    }
    let (short, one_plus_d) = short_weight(d, t);
    let long = (1.0 - (1.0 - d) * one_plus_d * short * short).sqrt() - d * short;
    let upper = t > 0.5;
    let (a, b) = (select_unpredictable(upper, short, long), select_unpredictable(upper, long, short));
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

/// `series` with production's branch on the half of t (the compiler's choice).
#[inline]
pub fn series_branch(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near_series(q, t);
    }
    let (a, b) = weights(d, t);
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

/// `series` with the composition inlined rather than called (bigger code at every call site).
#[inline]
pub fn series_inline(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return Quat::from_scaled_axis(q.to_scaled_axis() * t);
    }
    series(q, t)
}

/// `near_series` without the second term of the vector weight: it is below 3.4e-8 of the weight
/// (and 1.1e-9 absolute, |v| <= 0.0316) for y <= 5e-4.
#[inline(always)]
fn near_short(q: Quat, t: f32) -> Quat {
    let y = 1.0 - q.w.abs();
    let t2 = t * t;
    let one_minus = 1.0 - t2;
    let b = t + t * one_minus * (y * (1.0 / 3.0));
    let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
    // |w| > 0.9995 here, so its sign bit is production's `w < 0` rule.
    let b = f32::from_bits(b.to_bits() ^ (q.w.to_bits() & 0x8000_0000));
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// Production's weights chosen by arithmetic, exactly: with k = 1 for t > 1/2 and 0 otherwise,
/// k·x + (1-k)·y is x or y bit for bit (the other product is +0). x86's SSE2 has no float
/// select: the compiler lowers `if` and `select_unpredictable` alike to a branch, which
/// mispredicts half the time on uniform t.
#[inline(always)]
fn masked_weights(d: f32, t: f32) -> (f32, f32) {
    let (short, one_plus_d) = short_weight(d, t);
    let long = (1.0 - (1.0 - d) * one_plus_d * short * short).sqrt() - d * short;
    let k = f32::from(u8::from(t > 0.5));
    let j = 1.0 - k;
    (k * short + j * long, k * long + j * short)
}

/// Production's bits: extrapolation out of line, weights chosen without a branch.
#[inline]
pub fn masked(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near(q, t);
    }
    let (a, b) = masked_weights(d, t);
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

/// `masked` with the short series for small angles.
#[inline]
pub fn series_masked(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near_short(q, t);
    }
    let (a, b) = masked_weights(d, t);
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w: a + q.w * b }
}

/// `folded` with its coefficients chosen by arithmetic and the short series for small angles:
/// b = k·root + ((1-k) - k·d)·short, w = ((1-k) + k·d)·root + k·sin²θ·short.
#[inline]
pub fn folded_masked(q: Quat, t: f32) -> Quat {
    if !(0.0..=1.0).contains(&t) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near_short(q, t);
    }
    let (short, one_plus_d) = short_weight(d, t);
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let k = f32::from(u8::from(t > 0.5));
    let j = 1.0 - k;
    let b = k * root + (j - k * d) * short;
    let w = (j + k * d) * root + (k * sin2) * short;
    let b = if q.w < 0.0 { -b } else { b };
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// `series_masked` extended to |t| <= 2 without the rotation-vector round trip: both series of
/// `near_series` hold for any such t (the vector weight is odd in t, the scalar part even), and
/// for larger angles q^(1+s) = q·q^s about the same axis gives sin((1+s)θ)/sinθ = a + 2d·b and
/// cos((1+s)θ) = d(a + d·b) - sin²θ·b from s = |t| - 1's weights (a, b); a negative t negates
/// the vector part. Larger |t| and non-finite t keep the round trip.
#[inline]
pub fn extended(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near_series(q, t);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (a, b) = masked_weights(d, s);
    let (b, w) = if over {
        let sin2 = (1.0 - d) * (1.0 + d);
        (a + 2.0 * d * b, d * (a + d * b) - sin2 * b)
    } else {
        (b, a + d * b)
    };
    // The vector part's sign: the hemisphere's (production's `w < 0` rule) times t's.
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    let b = f32::from_bits(b.to_bits() ^ flip);
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// The proposal: `folded_masked`'s kernels extended to |t| <= 2 as in `extended`. For t in 0..=1
/// its bits are `folded_masked`'s. `near_short` holds for |t| <= 2 (the dropped term of the vector
/// weight stays below 7.5e-8 of it); for larger angles and 1 < |t| <= 2 the coaxial product
/// q·q^s gives sin((1+s)θ)/sinθ = d·b + w and cos((1+s)θ) = d·w - sin²θ·b from s = |t| - 1.
#[inline(always)]
pub fn power(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated(q, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near_short(q, t);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (short, one_plus_d) = short_weight(d, s);
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let k = f32::from(u8::from(s > 0.5));
    let j = 1.0 - k;
    let b = k * root + (j - k * d) * short;
    let w = (j + k * d) * root + (k * sin2) * short;
    let (b, w) = if over { (d * b + w, d * w - sin2 * b) } else { (b, w) };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    let b = f32::from_bits(b.to_bits() ^ flip);
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// `extrapolated` taking the components in registers: with a `Quat` argument the compiler stores
/// every input to the stack before the range test, on the hot path too.
#[cold]
#[inline(never)]
fn extrapolated_parts(x: f32, y: f32, z: f32, w: f32, t: f32) -> Quat {
    Quat::from_scaled_axis(Quat { x, y, z, w }.to_scaled_axis() * t)
}

/// `power` with `extrapolated_parts`.
#[inline(always)]
pub fn power_parts(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated_parts(q.x, q.y, q.z, q.w, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        return near_short(q, t);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (short, one_plus_d) = short_weight(d, s);
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let k = f32::from(u8::from(s > 0.5));
    let j = 1.0 - k;
    let b = k * root + (j - k * d) * short;
    let w = (j + k * d) * root + (k * sin2) * short;
    let (b, w) = if over { (d * b + w, d * w - sin2 * b) } else { (b, w) };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    let b = f32::from_bits(b.to_bits() ^ flip);
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// The vector part of the result as one packed product, (x, y, z, w)·(b, b, b, 0) + (0, 0, 0, w):
/// one load and one store instead of three products and four scalar stores. The same IEEE
/// products (w·0 = ±0 and ±0 + w = w for the |w| >= 0.29 both paths produce), so the same bits.
#[inline(always)]
fn assemble(q: Quat, b: f32, w: f32) -> Quat {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86_64; loads and stores go through local arrays.
        unsafe {
            let v = _mm_loadu_ps([q.x, q.y, q.z, q.w].as_ptr());
            let weights = _mm_setr_ps(b, b, b, 0.0);
            let mut out = [0.0f32; 4];
            _mm_storeu_ps(out.as_mut_ptr(), _mm_add_ps(_mm_mul_ps(v, weights), _mm_setr_ps(0.0, 0.0, 0.0, w)));
            Quat { x: out[0], y: out[1], z: out[2], w: out[3] }
        }
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use std::arch::wasm32::*;
        let v = f32x4(q.x, q.y, q.z, q.w);
        let out = f32x4_add(f32x4_mul(v, f32x4(b, b, b, 0.0)), f32x4(0.0, 0.0, 0.0, w));
        Quat {
            x: f32x4_extract_lane::<0>(out),
            y: f32x4_extract_lane::<1>(out),
            z: f32x4_extract_lane::<2>(out),
            w: f32x4_extract_lane::<3>(out),
        }
    }
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// `power_parts` with both paths' results assembled packed.
#[inline(always)]
pub fn power_packed(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated_parts(q.x, q.y, q.z, q.w, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        let y = 1.0 - d;
        let t2 = t * t;
        let one_minus = 1.0 - t2;
        let b = t + t * one_minus * (y * (1.0 / 3.0));
        let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
        let b = f32::from_bits(b.to_bits() ^ (q.w.to_bits() & 0x8000_0000));
        return assemble(q, b, w);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (short, one_plus_d) = short_weight(d, s);
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let k = f32::from(u8::from(s > 0.5));
    let j = 1.0 - k;
    let b = k * root + (j - k * d) * short;
    let w = (j + k * d) * root + (k * sin2) * short;
    let (b, w) = if over { (d * b + w, d * w - sin2 * b) } else { (b, w) };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    let b = f32::from_bits(b.to_bits() ^ flip);
    assemble(q, b, w)
}

/// (x·b, y·b, z·b, w) as one packed product with the scalar part written into its last lane:
/// the products of `power_parts`, bit for bit.
#[inline(always)]
fn assemble_lane(q: Quat, b: f32, w: f32) -> Quat {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is baseline on x86_64; loads and stores go through local arrays.
        unsafe {
            let v = _mm_mul_ps(_mm_loadu_ps([q.x, q.y, q.z, q.w].as_ptr()), _mm_set1_ps(b));
            // (v2, v2, w, w), then (v0, v1, v2, w).
            let high = _mm_shuffle_ps::<0b00_00_10_10>(v, _mm_set1_ps(w));
            let mut out = [0.0f32; 4];
            _mm_storeu_ps(out.as_mut_ptr(), _mm_shuffle_ps::<0b10_00_01_00>(v, high));
            Quat { x: out[0], y: out[1], z: out[2], w: out[3] }
        }
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use std::arch::wasm32::*;
        let out = f32x4_replace_lane::<3>(f32x4_mul(f32x4(q.x, q.y, q.z, q.w), f32x4_splat(b)), w);
        Quat {
            x: f32x4_extract_lane::<0>(out),
            y: f32x4_extract_lane::<1>(out),
            z: f32x4_extract_lane::<2>(out),
            w: f32x4_extract_lane::<3>(out),
        }
    }
    #[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
}

/// `power_parts` with both paths' results assembled by `assemble_lane`.
#[inline(always)]
pub fn power_lane(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated_parts(q.x, q.y, q.z, q.w, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        let y = 1.0 - d;
        let t2 = t * t;
        let one_minus = 1.0 - t2;
        let b = t + t * one_minus * (y * (1.0 / 3.0));
        let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
        let b = f32::from_bits(b.to_bits() ^ (q.w.to_bits() & 0x8000_0000));
        return assemble_lane(q, b, w);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (short, one_plus_d) = short_weight(d, s);
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let k = f32::from(u8::from(s > 0.5));
    let j = 1.0 - k;
    let b = k * root + (j - k * d) * short;
    let w = (j + k * d) * root + (k * sin2) * short;
    let (b, w) = if over { (d * b + w, d * w - sin2 * b) } else { (b, w) };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    let b = f32::from_bits(b.to_bits() ^ flip);
    assemble_lane(q, b, w)
}

/// `power_parts` with the signs applied as WASM likes them: the bit operations of `to_bits` are
/// separate reinterpretations there, `copysign` and `select` single instructions. The vector
/// weights are computed for |t| and given the sign of t·w (near) or of t, then flipped for
/// `w < 0` (larger angles). Natively it is `power_parts`. The same bits on both targets.
#[inline(always)]
pub fn power_signs(q: Quat, t: f32) -> Quat {
    #[cfg(not(target_arch = "wasm32"))]
    {
        power_parts(q, t)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let m = t.abs();
        if !(m <= 2.0) {
            return extrapolated_parts(q.x, q.y, q.z, q.w, t);
        }
        let d = q.w.abs();
        if d > 0.9995 {
            let y = 1.0 - d;
            let t2 = t * t;
            let one_minus = 1.0 - t2;
            // |w| > 0.9995: t·w has the sign of t times the sign of w.
            let b = (m + m * one_minus * (y * (1.0 / 3.0))).copysign(t * q.w);
            let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
            return Quat { x: q.x * b, y: q.y * b, z: q.z * b, w };
        }
        let over = m > 1.0;
        let s = if over { m - 1.0 } else { m };
        let (short, one_plus_d) = short_weight(d, s);
        let sin2 = (1.0 - d) * one_plus_d;
        let root = (1.0 - sin2 * short * short).sqrt();
        let k = f32::from(u8::from(s > 0.5));
        let j = 1.0 - k;
        let b = k * root + (j - k * d) * short;
        let w = (j + k * d) * root + (k * sin2) * short;
        let (b, w) = if over { (d * b + w, d * w - sin2 * b) } else { (b, w) };
        let b = b.copysign(t);
        let b = if q.w < 0.0 { -b } else { b };
        Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
    }
}

/// The result from its weights: scalar products natively (what x86 schedules best), a packed
/// product with the scalar part written into the last lane in WASM. The same bits.
#[inline(always)]
fn assemble_target(q: Quat, b: f32, w: f32) -> Quat {
    #[cfg(target_arch = "wasm32")]
    {
        assemble_lane(q, b, w)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Quat { x: q.x * b, y: q.y * b, z: q.z * b, w }
    }
}

/// `power_parts` (`assemble_target`), and when |w| is exactly one (the identity, and every
/// rotation below about 4.9e-4 radians, whose w rounds to one), the series' value directly:
/// with y = 0 it is exactly (±t·v, 1), so the shortcut keeps the bits.
#[inline(always)]
pub fn proposal(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated_parts(q.x, q.y, q.z, q.w, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        let sign = q.w.to_bits() & 0x8000_0000;
        if d == 1.0 {
            return assemble_target(q, f32::from_bits(t.to_bits() ^ sign), 1.0);
        }
        let y = 1.0 - d;
        let t2 = t * t;
        let one_minus = 1.0 - t2;
        let b = t + t * one_minus * (y * (1.0 / 3.0));
        let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
        return assemble_target(q, f32::from_bits(b.to_bits() ^ sign), w);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (short, one_plus_d) = short_weight(d, s);
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let k = f32::from(u8::from(s > 0.5));
    let j = 1.0 - k;
    let b = k * root + (j - k * d) * short;
    let w = (j + k * d) * root + (k * sin2) * short;
    let (b, w) = if over { (d * b + w, d * w - sin2 * b) } else { (b, w) };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    assemble_target(q, f32::from_bits(b.to_bits() ^ flip), w)
}

/// `proposal` without the |w| = 1 shortcut.
#[inline(always)]
pub fn proposal_plain(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated_parts(q.x, q.y, q.z, q.w, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        let y = 1.0 - d;
        let t2 = t * t;
        let one_minus = 1.0 - t2;
        let b = t + t * one_minus * (y * (1.0 / 3.0));
        let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
        return assemble_target(q, f32::from_bits(b.to_bits() ^ (q.w.to_bits() & 0x8000_0000)), w);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (short, one_plus_d) = short_weight(d, s);
    let sin2 = (1.0 - d) * one_plus_d;
    let root = (1.0 - sin2 * short * short).sqrt();
    let k = f32::from(u8::from(s > 0.5));
    let j = 1.0 - k;
    let b = k * root + (j - k * d) * short;
    let w = (j + k * d) * root + (k * sin2) * short;
    let (b, w) = if over { (d * b + w, d * w - sin2 * b) } else { (b, w) };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    assemble_target(q, f32::from_bits(b.to_bits() ^ flip), w)
}

/// `proposal` with production's weights for larger angles (Eberly's (a, b) and a + w·b), so for t
/// in 0..=1 and |w| <= 0.9995 the bits are production's; only the small-angle branch, |t| in
/// (1, 2] and negative t change. The coaxial step uses sin((1+s)θ)/sinθ = a + 2d·b and
/// cos((1+s)θ) = d(a + d·b) - sin²θ·b.
#[inline(always)]
pub fn proposal_weights(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated_parts(q.x, q.y, q.z, q.w, t);
    }
    let d = q.w.abs();
    if d > 0.9995 {
        let sign = q.w.to_bits() & 0x8000_0000;
        if d == 1.0 {
            return assemble_target(q, f32::from_bits(t.to_bits() ^ sign), 1.0);
        }
        let y = 1.0 - d;
        let t2 = t * t;
        let one_minus = 1.0 - t2;
        let b = t + t * one_minus * (y * (1.0 / 3.0));
        let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
        return assemble_target(q, f32::from_bits(b.to_bits() ^ sign), w);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (a, b) = masked_weights(d, s);
    let (b, w) = if over {
        let sin2 = (1.0 - d) * (1.0 + d);
        (a + 2.0 * d * b, d * (a + d * b) - sin2 * b)
    } else {
        (b, a + d * b)
    };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    assemble_target(q, f32::from_bits(b.to_bits() ^ flip), w)
}

/// `proposal_weights` with the exact-unit test first and its result packed natively too: one
/// product of the loaded quaternion by ±t with w = 1 written into the last lane (`assemble_lane`,
/// the same bits). Aimed at the identity rows, where PlayCanvas's `|cos| >= 1` early-out copies
/// its start.
#[inline(always)]
pub fn proposal_unit(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated_parts(q.x, q.y, q.z, q.w, t);
    }
    let d = q.w.abs();
    let sign = q.w.to_bits() & 0x8000_0000;
    if d == 1.0 {
        return assemble_lane(q, f32::from_bits(t.to_bits() ^ sign), 1.0);
    }
    if d > 0.9995 {
        let y = 1.0 - d;
        let t2 = t * t;
        let one_minus = 1.0 - t2;
        let b = t + t * one_minus * (y * (1.0 / 3.0));
        let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
        return assemble_target(q, f32::from_bits(b.to_bits() ^ sign), w);
    }
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (a, b) = masked_weights(d, s);
    let (b, w) = if over {
        let sin2 = (1.0 - d) * (1.0 + d);
        (a + 2.0 * d * b, d * (a + d * b) - sin2 * b)
    } else {
        (b, a + d * b)
    };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    assemble_target(q, f32::from_bits(b.to_bits() ^ flip), w)
}

/// `proposal_unit` (production's bits) with the two short paths inline and Eberly's wide path out
/// of line, taking scalars (sub-phone-xvnq). `Quat::scale` is `#[inline]`, and LLVM declines to
/// inline it whole, so every caller passes and receives the quaternion through memory; the bench's
/// `proposal_*` copies are `#[inline(always)]`.
#[inline]
pub fn short_inline(q: Quat, t: f32) -> Quat {
    let m = t.abs();
    if !(m <= 2.0) {
        return extrapolated_parts(q.x, q.y, q.z, q.w, t);
    }
    let d = q.w.abs();
    let sign = q.w.to_bits() & 0x8000_0000;
    if d == 1.0 {
        return assemble_lane(q, f32::from_bits(t.to_bits() ^ sign), 1.0);
    }
    if d > 0.9995 {
        let y = 1.0 - d;
        let t2 = t * t;
        let one_minus = 1.0 - t2;
        let b = t + t * one_minus * (y * (1.0 / 3.0));
        let w = 1.0 - t2 * y * (1.0 + one_minus * (y * (1.0 / 6.0)));
        return assemble_target(q, f32::from_bits(b.to_bits() ^ sign), w);
    }
    wide_parts(q.x, q.y, q.z, q.w, t)
}

#[inline(never)]
fn wide_parts(x: f32, y: f32, z: f32, w: f32, t: f32) -> Quat {
    let q = Quat { x, y, z, w };
    let m = t.abs();
    let d = q.w.abs();
    let over = m > 1.0;
    let s = if over { m - 1.0 } else { m };
    let (a, b) = masked_weights(d, s);
    let (b, w) = if over {
        let sin2 = (1.0 - d) * (1.0 + d);
        (a + 2.0 * d * b, d * (a + d * b) - sin2 * b)
    } else {
        (b, a + d * b)
    };
    let flip = u32::from(q.w < 0.0) << 31 ^ (t.to_bits() & 0x8000_0000);
    assemble_target(q, f32::from_bits(b.to_bits() ^ flip), w)
}

/// Production as sub-moose-7z8m left it (`proposal_unit`'s code and bits) behind the call LLVM
/// actually made: whole, `#[inline]` was not enough to inline it, so the caller passed the
/// quaternion and took the result through memory (sub-phone-xvnq).
#[inline(never)]
pub fn sub_moose(q: Quat, t: f32) -> Quat {
    proposal_unit(q, t)
}
