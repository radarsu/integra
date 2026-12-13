//! Paired sine/cosine polynomials used after deterministic quadrant reduction, and angles brought
//! into one turn.

use std::f32::consts::{PI, TAU};

/// The angle `a` (radians) brought into `-π..π`: the same direction, the short way round. Basic
/// operations only (an exact remainder), so rules may use it.
#[inline]
pub fn wrap_angle(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}

const INITIAL: [f64; 2] = [-1.0 / 39_916_800.0, 1.0 / 479_001_600.0];
const COEFFICIENTS: [[f64; 2]; 5] = [
    [1.0 / 362_880.0, -1.0 / 3_628_800.0],
    [-1.0 / 5040.0, 1.0 / 40_320.0],
    [1.0 / 120.0, -1.0 / 720.0],
    [-1.0 / 6.0, 1.0 / 24.0],
    [1.0, -0.5],
];

/// Evaluate the degree-11 sine and degree-12 cosine Taylor polynomials at `r`.
/// For a quadrant-reduced angle |r| <= pi/4, their absolute errors are below 1e-11.
/// This performs no range reduction. Each lane retains the scalar Horner order and f64 precision;
/// callers choose when to round to f32. SIMD uses basic operations without fused multiply-add.
#[inline]
pub fn sin_cos_polynomial(r: f64) -> (f64, f64) {
    polynomial(r)
}

/// Evaluate the reduced sine/cosine polynomials and restore their quarter-turn quadrant.
/// The exchange and sign changes preserve the polynomial results' bits, including signed zeros.
#[inline]
pub fn sin_cos_polynomial_in_quadrant(r: f64, quadrant: u32) -> (f64, f64) {
    let (s, c) = sin_cos_polynomial(r);
    // Odd quadrants exchange the polynomials. Bit 1 of this and the next quadrant gives
    // the sine and cosine signs, respectively.
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // Keep the polynomial pair packed through the exchange and sign changes.
        // SAFETY: SSE2 is guaranteed on x86_64; all operations use register values.
        return unsafe {
            let pair = _mm_set_pd(c, s);
            let exchanged = _mm_shuffle_pd::<1>(pair, pair);
            let mask = _mm_castsi128_pd(_mm_set1_epi64x(-i64::from(quadrant & 1)));
            let pair = _mm_xor_pd(pair, _mm_and_pd(_mm_xor_pd(pair, exchanged), mask));
            let signs =
                _mm_castsi128_pd(_mm_set_epi64x(i64::from((quadrant + 1) & 2) << 62, i64::from(quadrant & 2) << 62));
            let pair = _mm_xor_pd(pair, signs);
            (_mm_cvtsd_f64(pair), _mm_cvtsd_f64(_mm_unpackhi_pd(pair, pair)))
        };
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let (s, c) = if quadrant & 1 == 0 { (s, c) } else { (c, s) };
        (
            f64::from_bits(s.to_bits() ^ (u64::from(quadrant & 2) << 62)),
            f64::from_bits(c.to_bits() ^ (u64::from((quadrant + 1) & 2) << 62)),
        )
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn polynomial(r: f64) -> (f64, f64) {
    use std::arch::x86_64::*;
    let t = r * r;
    // SAFETY: SSE2 is baseline on x86-64. These intrinsics operate only on register values.
    unsafe {
        let squared = _mm_set1_pd(t);
        let mut p = _mm_set_pd(INITIAL[1], INITIAL[0]);
        for [s, c] in COEFFICIENTS {
            p = _mm_add_pd(_mm_set_pd(c, s), _mm_mul_pd(squared, p));
        }
        // -0 preserves the sine's zero sign, while the cosine receives its final +1.
        let p = _mm_add_pd(_mm_mul_pd(_mm_set_pd(t, r), p), _mm_set_pd(1.0, -0.0));
        (_mm_cvtsd_f64(p), _mm_cvtsd_f64(_mm_unpackhi_pd(p, p)))
    }
}

#[cfg(not(target_arch = "x86_64"))]
#[inline]
fn polynomial(r: f64) -> (f64, f64) {
    let t = r * r;
    let s = r
        * (COEFFICIENTS[4][0]
            + t * (COEFFICIENTS[3][0]
                + t * (COEFFICIENTS[2][0] + t * (COEFFICIENTS[1][0] + t * (COEFFICIENTS[0][0] + t * INITIAL[0])))));
    let c = 1.0
        + t * (COEFFICIENTS[4][1]
            + t * (COEFFICIENTS[3][1]
                + t * (COEFFICIENTS[2][1] + t * (COEFFICIENTS[1][1] + t * (COEFFICIENTS[0][1] + t * INITIAL[1])))));
    (s, c)
}

// Small-angle coefficients adapted from Arm optimized-routines math/sincosf_data.c.
// Copyright (c) 2018-2026, Arm Limited. Adapted here to paired Horner evaluation.
// https://github.com/ARM-software/optimized-routines/blob/master/math/sincosf_data.c
/*
MIT License
-----------

Copyright (c) 1999-2022, Arm Limited.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/
const S1: f64 = f64::from_bits(0xbfc555545995a603); // -0x1.555545995a603p-3
const S2: f64 = f64::from_bits(0x3f81107605230bc4); // 0x1.1107605230bc4p-7
const S3: f64 = f64::from_bits(0xbf2994eb3774cf24); // -0x1.994eb3774cf24p-13
const C1: f64 = f64::from_bits(0xbfdffffffd0c621c); // -0x1.ffffffd0c621cp-2
const C2: f64 = f64::from_bits(0x3fa55553e1068f19); // 0x1.55553e1068f19p-5
const C3: f64 = f64::from_bits(0xbf56c087e89a359d); // -0x1.6c087e89a359dp-10
const C4: f64 = f64::from_bits(0x3ef99343027bf8c3); // 0x1.99343027bf8c3p-16

/// Evaluate a degree-7/8 sine/cosine approximation for |r| <= pi/4, rounded to f32.
/// Inputs are quadrant-reduced by the caller. Accuracy is within one f32 ULP; the packed and
/// scalar paths use the same non-fused f64 operations and round only at the result.
#[inline]
pub fn sin_cos_polynomial_f32(r: f64) -> (f32, f32) {
    short_polynomial(r)
}

/// Sine and cosine using one split π/2 reduction. Callers ensure `|x| < 2^18`.
#[inline]
pub fn sin_cos_reduced_f32(x: f32) -> (f32, f32) {
    const BIAS: f64 = (3u64 << 51) as f64;
    let x = f64::from(x);
    let biased = x * std::f64::consts::FRAC_2_PI + BIAS;
    let quadrant = (biased.to_bits() & 3) as u32;
    let k = biased - BIAS;
    // The 33-bit high product is exact over this range. Subtract the tail
    // separately to keep the remainder's low bits near multiples of π/2.
    let r = (x - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11;
    folded(r, quadrant)
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn short_polynomial(r: f64) -> (f32, f32) {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86_64; these instructions use only register values.
    unsafe {
        let p = short_pair(r);
        (_mm_cvtss_f32(p), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(p, p)))
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn short_pair(r: f64) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    let t = r * r;
    // SAFETY: SSE2 is baseline on x86-64; these instructions use only register values.
    unsafe {
        let squared = _mm_set1_pd(t);
        let mut p = _mm_set_pd(C4, S3);
        for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
            p = _mm_add_pd(_mm_set_pd(c, s), _mm_mul_pd(squared, p));
        }
        let p = _mm_add_pd(_mm_mul_pd(_mm_set_pd(t, r), p), _mm_set_pd(1.0, -0.0));
        _mm_cvtpd_ps(p)
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn short_polynomial(r: f64) -> (f32, f32) {
    use std::arch::wasm32::*;
    let p = short_pair(r);
    (f32x4_extract_lane::<0>(p), f32x4_extract_lane::<1>(p))
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn short_pair(r: f64) -> std::arch::wasm32::v128 {
    use std::arch::wasm32::*;
    let t = r * r;
    let squared = f64x2_splat(t);
    let mut p = f64x2(S3, C4);
    for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
        p = f64x2_add(f64x2(s, c), f64x2_mul(squared, p));
    }
    let p = f64x2_add(f64x2_mul(f64x2(r, t), p), f64x2(-0.0, 1.0));
    f32x4_demote_f64x2_zero(p)
}

/// Per-quadrant coefficients of the reduced pair, folded with the quadrant's exchange and signs.
/// Lane 0 yields the sine of the angle and lane 1 its cosine. A lane carrying the sine polynomial
/// has `e = 0, f = 1`, so `r * (r * e + f)` is `r`; a lane carrying the cosine polynomial has
/// `e = 1, f = 0`, giving `r²`. Each lane then evaluates `a + b * (k0 + t * (k1 + t * (k2 + t * k3)))`.
/// Negating every coefficient and the constant term negates the result exactly, so this returns
/// the bits of evaluating the pair and then exchanging and negating it.
#[repr(C, align(16))]
struct Quadrant {
    e: [f64; 2],
    f: [f64; 2],
    k3: [f64; 2],
    k2: [f64; 2],
    k1: [f64; 2],
    k0: [f64; 2],
    a: [f64; 2],
}

/// One lane's `[e, f, k3, k2, k1, k0, a]`.
const fn lane(cosine: bool, negative: bool) -> [f64; 7] {
    let s = if negative { -1.0 } else { 1.0 };
    if cosine {
        [1.0, 0.0, s * C4, s * C3, s * C2, s * C1, s]
    } else {
        // -0 keeps the sine's zero sign; +0 after negation, as an exclusive-or of the sign would.
        [0.0, 1.0, s * S3, s * S2, s * S1, s, if negative { 0.0 } else { -0.0 }]
    }
}

const fn quadrant(q: u32) -> Quadrant {
    // Odd quadrants exchange the polynomials. Bit 1 of this and the next quadrant gives
    // the sine and cosine signs, respectively.
    let odd = q & 1 == 1;
    let sine = lane(odd, q & 2 != 0);
    let cosine = lane(!odd, (q + 1) & 2 != 0);
    Quadrant {
        e: [sine[0], cosine[0]],
        f: [sine[1], cosine[1]],
        k3: [sine[2], cosine[2]],
        k2: [sine[3], cosine[3]],
        k1: [sine[4], cosine[4]],
        k0: [sine[5], cosine[5]],
        a: [sine[6], cosine[6]],
    }
}

static QUADRANTS: [Quadrant; 4] = [quadrant(0), quadrant(1), quadrant(2), quadrant(3)];

/// Evaluate the reduced f32 pair in its quadrant. The table load depends only on the quadrant,
/// so it overlaps the polynomial, which ends in one multiply-add per lane. The same non-fused
/// f64 operations run on every target.
#[cfg(target_arch = "x86_64")]
#[inline]
fn folded(r: f64, quadrant: u32) -> (f32, f32) {
    use std::arch::x86_64::*;
    let c = &QUADRANTS[quadrant as usize & 3];
    let t = r * r;
    // SAFETY: SSE2 is baseline on x86_64. The table rows are 16-byte aligned.
    unsafe {
        let rr = _mm_set1_pd(r);
        let squared = _mm_set1_pd(t);
        let m = _mm_add_pd(_mm_mul_pd(rr, _mm_load_pd(c.e.as_ptr())), _mm_load_pd(c.f.as_ptr()));
        let b = _mm_mul_pd(rr, m);
        let mut p = _mm_load_pd(c.k3.as_ptr());
        p = _mm_add_pd(_mm_load_pd(c.k2.as_ptr()), _mm_mul_pd(squared, p));
        p = _mm_add_pd(_mm_load_pd(c.k1.as_ptr()), _mm_mul_pd(squared, p));
        p = _mm_add_pd(_mm_load_pd(c.k0.as_ptr()), _mm_mul_pd(squared, p));
        let v = _mm_cvtpd_ps(_mm_add_pd(_mm_mul_pd(b, p), _mm_load_pd(c.a.as_ptr())));
        (_mm_cvtss_f32(v), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(v, v)))
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn folded(r: f64, quadrant: u32) -> (f32, f32) {
    use std::arch::wasm32::*;
    let c = &QUADRANTS[quadrant as usize & 3];
    let t = r * r;
    // SAFETY: each row is two f64 lanes; v128_load has no alignment requirement.
    let load = |row: &[f64; 2]| unsafe { v128_load(row.as_ptr().cast()) };
    let rr = f64x2_splat(r);
    let squared = f64x2_splat(t);
    let m = f64x2_add(f64x2_mul(rr, load(&c.e)), load(&c.f));
    let b = f64x2_mul(rr, m);
    let mut p = load(&c.k3);
    p = f64x2_add(load(&c.k2), f64x2_mul(squared, p));
    p = f64x2_add(load(&c.k1), f64x2_mul(squared, p));
    p = f64x2_add(load(&c.k0), f64x2_mul(squared, p));
    let v = f32x4_demote_f64x2_zero(f64x2_add(f64x2_mul(b, p), load(&c.a)));
    (f32x4_extract_lane::<0>(v), f32x4_extract_lane::<1>(v))
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn folded(r: f64, quadrant: u32) -> (f32, f32) {
    let c = &QUADRANTS[quadrant as usize & 3];
    let t = r * r;
    let lane = |i: usize| {
        let b = r * (r * c.e[i] + c.f[i]);
        let p = c.k0[i] + t * (c.k1[i] + t * (c.k2[i] + t * c.k3[i]));
        (b * p + c.a[i]) as f32
    };
    (lane(0), lane(1))
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn short_polynomial(r: f64) -> (f32, f32) {
    let t = r * r;
    ((r * (1.0 + t * (S1 + t * (S2 + t * S3)))) as f32, (1.0 + t * (C1 + t * (C2 + t * (C3 + t * C4)))) as f32)
}
