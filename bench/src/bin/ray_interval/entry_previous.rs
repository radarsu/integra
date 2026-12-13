//! Frozen f32 entry before the SIMD reduction/validation experiments.

#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[inline(always)]
pub(super) fn intersect(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<f32> {
    use lanes::*;
    // Duplicate z in the fourth lane: it is neutral in both reductions and avoids
    // inserting a different constant into each input vector.
    let d = triple(dir);
    let o = triple(origin);
    let lo = triple(minimum);
    let hi = triple(maximum);
    let inv = divide(splat(1.0), d);
    let a = multiply(subtract(lo, o), inv);
    let b = multiply(subtract(hi, o), inv);
    // Zero axes deliberately produce infinities. On active axes, overflow (including a
    // reciprocal overflowing for a subnormal direction) must retry in f64. A zero axis on
    // its boundary produces 0*infinity: retry that too, as well as NaN inputs/bounds.
    let overflow = and(nonzero(d), equal(max(abs(a), abs(b)), splat(f32::INFINITY)));
    if any3(or(unordered(a, b), overflow)) {
        return retry(lo, hi, o, d);
    }
    let near = maximum3(min(a, b)).max(0.0).abs();
    let far = minimum3(max(a, b));
    // A +infinity entry here can only be an outside zero-direction slab: all active-axis
    // infinities were caught above. This also handles a stationary point outside the box.
    std::hint::select_unpredictable(near <= far && near != f32::INFINITY, Some(near), None)
}

// Pass the already packed inputs, so the ordinary path need not spill four temporary arrays
// merely to prepare for a rare call. The unpacking stays entirely on the cold path.
#[cfg(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))]
#[cold]
fn retry(minimum: lanes::Lanes, maximum: lanes::Lanes, origin: lanes::Lanes, dir: lanes::Lanes) -> Option<f32> {
    super::intersect(lanes::unpack(minimum), lanes::unpack(maximum), lanes::unpack(origin), lanes::unpack(dir))
        .map(|(near, _)| near.max(0.0))
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
pub(super) fn intersect(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<f32> {
    let mut near = 0.0f32;
    let mut far = f32::INFINITY;
    for k in 0..3 {
        let inv = 1.0 / dir[k];
        let a = (minimum[k] - origin[k]) * inv;
        let b = (maximum[k] - origin[k]) * inv;
        if a.is_nan() || b.is_nan() || (dir[k] != 0.0 && (!a.is_finite() || !b.is_finite())) {
            return super::intersect(minimum, maximum, origin, dir).map(|(near, _)| near.max(0.0));
        }
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    (near <= far && near != f32::INFINITY).then_some(if near == 0.0 { 0.0 } else { near })
}

#[cfg(target_arch = "x86_64")]
mod lanes {
    use std::arch::x86_64::*;
    pub(super) type Lanes = __m128;
    // SAFETY: SSE2 is guaranteed on x86_64. These operations only touch registers.
    #[inline]
    pub(super) fn triple(v: [f32; 3]) -> Lanes {
        unsafe { _mm_set_ps(v[2], v[2], v[1], v[0]) }
    }
    #[inline]
    pub(super) fn splat(v: f32) -> Lanes {
        unsafe { _mm_set1_ps(v) }
    }
    #[inline]
    pub(super) fn subtract(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_sub_ps(a, b) }
    }
    #[inline]
    pub(super) fn divide(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_div_ps(a, b) }
    }
    #[inline]
    pub(super) fn multiply(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_mul_ps(a, b) }
    }
    #[inline]
    pub(super) fn min(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_min_ps(a, b) }
    }
    #[inline]
    pub(super) fn max(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_max_ps(a, b) }
    }
    #[inline]
    pub(super) fn abs(a: Lanes) -> Lanes {
        unsafe { _mm_and_ps(a, _mm_set1_ps(f32::from_bits(0x7fff_ffff))) }
    }
    #[inline]
    pub(super) fn equal(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_cmpeq_ps(a, b) }
    }
    #[inline]
    pub(super) fn nonzero(a: Lanes) -> Lanes {
        unsafe { _mm_cmpneq_ps(a, _mm_setzero_ps()) }
    }
    #[inline]
    pub(super) fn unordered(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_cmpunord_ps(a, b) }
    }
    #[inline]
    pub(super) fn and(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_and_ps(a, b) }
    }
    #[inline]
    pub(super) fn or(a: Lanes, b: Lanes) -> Lanes {
        unsafe { _mm_or_ps(a, b) }
    }
    #[inline]
    pub(super) fn any3(a: Lanes) -> bool {
        unsafe { _mm_movemask_ps(a) & 7 != 0 }
    }
    #[inline]
    pub(super) fn maximum3(a: Lanes) -> f32 {
        unsafe {
            let a = _mm_max_ps(a, _mm_movehl_ps(a, a));
            _mm_cvtss_f32(_mm_max_ss(a, _mm_shuffle_ps(a, a, 0x55)))
        }
    }
    #[inline]
    pub(super) fn minimum3(a: Lanes) -> f32 {
        unsafe {
            let a = _mm_min_ps(a, _mm_movehl_ps(a, a));
            _mm_cvtss_f32(_mm_min_ss(a, _mm_shuffle_ps(a, a, 0x55)))
        }
    }
    #[inline]
    pub(super) fn unpack(a: Lanes) -> [f32; 3] {
        // SAFETY: __m128 and [f32; 4] have the same size; every lane holds an f32 bit pattern.
        let a: [f32; 4] = unsafe { std::mem::transmute(a) };
        [a[0], a[1], a[2]]
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod lanes {
    use std::arch::wasm32::*;
    pub(super) type Lanes = v128;
    #[inline]
    pub(super) fn triple(v: [f32; 3]) -> Lanes {
        f32x4(v[0], v[1], v[2], v[2])
    }
    #[inline]
    pub(super) fn splat(v: f32) -> Lanes {
        f32x4_splat(v)
    }
    #[inline]
    pub(super) fn subtract(a: Lanes, b: Lanes) -> Lanes {
        f32x4_sub(a, b)
    }
    #[inline]
    pub(super) fn divide(a: Lanes, b: Lanes) -> Lanes {
        f32x4_div(a, b)
    }
    #[inline]
    pub(super) fn multiply(a: Lanes, b: Lanes) -> Lanes {
        f32x4_mul(a, b)
    }
    #[inline]
    pub(super) fn min(a: Lanes, b: Lanes) -> Lanes {
        f32x4_pmin(a, b)
    }
    #[inline]
    pub(super) fn max(a: Lanes, b: Lanes) -> Lanes {
        f32x4_pmax(a, b)
    }
    #[inline]
    pub(super) fn abs(a: Lanes) -> Lanes {
        f32x4_abs(a)
    }
    #[inline]
    pub(super) fn equal(a: Lanes, b: Lanes) -> Lanes {
        f32x4_eq(a, b)
    }
    #[inline]
    pub(super) fn nonzero(a: Lanes) -> Lanes {
        f32x4_ne(a, f32x4_splat(0.0))
    }
    #[inline]
    pub(super) fn unordered(a: Lanes, b: Lanes) -> Lanes {
        v128_or(f32x4_ne(a, a), f32x4_ne(b, b))
    }
    #[inline]
    pub(super) fn and(a: Lanes, b: Lanes) -> Lanes {
        v128_and(a, b)
    }
    #[inline]
    pub(super) fn or(a: Lanes, b: Lanes) -> Lanes {
        v128_or(a, b)
    }
    #[inline]
    pub(super) fn any3(a: Lanes) -> bool {
        i32x4_bitmask(a) & 7 != 0
    }
    #[inline]
    pub(super) fn maximum3(a: Lanes) -> f32 {
        let a = f32x4_pmax(a, i32x4_shuffle::<2, 3, 2, 3>(a, a));
        f32x4_extract_lane::<0>(f32x4_pmax(a, i32x4_shuffle::<1, 1, 1, 1>(a, a)))
    }
    #[inline]
    pub(super) fn minimum3(a: Lanes) -> f32 {
        let a = f32x4_pmin(a, i32x4_shuffle::<2, 3, 2, 3>(a, a));
        f32x4_extract_lane::<0>(f32x4_pmin(a, i32x4_shuffle::<1, 1, 1, 1>(a, a)))
    }
    #[inline]
    pub(super) fn unpack(a: Lanes) -> [f32; 3] {
        [f32x4_extract_lane::<0>(a), f32x4_extract_lane::<1>(a), f32x4_extract_lane::<2>(a)]
    }
}
