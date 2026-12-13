//! Frozen production before the folded quadrant table: the small-angle polynomial up to 1/2,
//! then a split π/2 reduction and packed exchange and sign restoration of the f32 pair.
use std::f64::consts::{FRAC_PI_2, PI};

const S1: f64 = f64::from_bits(0xbfc555545995a603);
const S2: f64 = f64::from_bits(0x3f81107605230bc4);
const S3: f64 = f64::from_bits(0xbf2994eb3774cf24);
const C1: f64 = f64::from_bits(0xbfdffffffd0c621c);
const C2: f64 = f64::from_bits(0x3fa55553e1068f19);
const C3: f64 = f64::from_bits(0xbf56c087e89a359d);
const C4: f64 = f64::from_bits(0x3ef99343027bf8c3);

#[inline]
pub fn sin_cos(x: f32) -> (f32, f32) {
    if x.to_bits() & 0x7fff_ffff <= 0x3f00_0000 {
        return integra_math::trig::sin_cos_polynomial_f32(f64::from(x) + 0.0);
    }
    if x.to_bits() & 0x7fff_ffff < 0x4600_0000 {
        const BIAS: f64 = (3u64 << 51) as f64;
        let x = f64::from(x);
        let biased = x * std::f64::consts::FRAC_2_PI + BIAS;
        let quadrant = (biased.to_bits() & 3) as u32;
        let k = biased - BIAS;
        let r = (x - k * 1.570_796_326_734_125_6) - k * 6.077_100_506_506_192e-11;
        return in_quadrant(r, quadrant);
    }
    #[cfg(target_arch = "wasm32")]
    return large(x);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (s, c) = sin_cos_f64(f64::from(x));
        (s as f32, c as f32)
    }
}

#[cfg(target_arch = "wasm32")]
#[cold]
#[inline(never)]
fn large(x: f32) -> (f32, f32) {
    let (s, c) = sin_cos_f64(f64::from(x));
    (s as f32, c as f32)
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn in_quadrant(r: f64, quadrant: u32) -> (f32, f32) {
    use std::arch::x86_64::*;
    let t = r * r;
    // SAFETY: SSE2 is baseline on x86_64; all operands are register values.
    unsafe {
        let squared = _mm_set1_pd(t);
        let mut p = _mm_set_pd(C4, S3);
        for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
            p = _mm_add_pd(_mm_set_pd(c, s), _mm_mul_pd(squared, p));
        }
        let p = _mm_cvtpd_ps(_mm_add_pd(_mm_mul_pd(_mm_set_pd(t, r), p), _mm_set_pd(1.0, -0.0)));
        let swapped = _mm_shuffle_ps::<0xe1>(p, p);
        let mask = _mm_castsi128_ps(_mm_set1_epi32(-((quadrant & 1) as i32)));
        let p = _mm_xor_ps(p, _mm_and_ps(_mm_xor_ps(p, swapped), mask));
        let signs =
            _mm_castsi128_ps(_mm_setr_epi32(((quadrant & 2) << 30) as i32, (((quadrant + 1) & 2) << 30) as i32, 0, 0));
        let p = _mm_xor_ps(p, signs);
        (_mm_cvtss_f32(p), _mm_cvtss_f32(_mm_shuffle_ps::<0x55>(p, p)))
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn in_quadrant(r: f64, quadrant: u32) -> (f32, f32) {
    use std::arch::wasm32::*;
    let t = r * r;
    let squared = f64x2_splat(t);
    let mut p = f64x2(S3, C4);
    for [s, c] in [[S2, C3], [S1, C2], [1.0, C1]] {
        p = f64x2_add(f64x2(s, c), f64x2_mul(squared, p));
    }
    let p = f32x4_demote_f64x2_zero(f64x2_add(f64x2_mul(f64x2(r, t), p), f64x2(-0.0, 1.0)));
    let swapped = i32x4_shuffle::<1, 0, 2, 3>(p, p);
    let mask = i32x4_splat(-((quadrant & 1) as i32));
    let p = v128_bitselect(swapped, p, mask);
    let signs = i32x4(((quadrant & 2) << 30) as i32, (((quadrant + 1) & 2) << 30) as i32, 0, 0);
    let p = v128_xor(p, signs);
    (f32x4_extract_lane::<0>(p), f32x4_extract_lane::<1>(p))
}

fn sin_cos_f64(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    let (k, quadrant) = nearest_quarter_turn(x * (2.0 / PI));
    integra_math::trig::sin_cos_polynomial_in_quadrant(x - k * FRAC_PI_2, quadrant)
}

#[inline]
fn nearest_quarter_turn(scaled: f64) -> (f64, u32) {
    if scaled.abs() < (1u64 << 51) as f64 {
        const BIAS: f64 = (3u64 << 51) as f64;
        let biased = scaled + BIAS;
        ((biased - BIAS).copysign(scaled), (biased.to_bits() & 3) as u32)
    } else {
        let k = scaled.round_ties_even();
        let quadrant = if k.abs() < (1u64 << 54) as f64 { (k as i64 & 3) as u32 } else { 0 };
        (k, quadrant)
    }
}
