//! Frozen kernels and competitor ports for the product bench (x86-64).
use super::Matrix;
use core::arch::x86_64::*;

/// The previous production kernel (bear-vm43): SSE2 lane shuffles, the same products and
/// left-to-right sums as `Mat4::mul`, so the same bits.
#[inline]
pub(super) fn lanes(a: &Matrix, b: &Matrix) -> Matrix {
    // SAFETY: SSE2 is baseline on x86-64; every column holds four floats.
    unsafe {
        let [a0, a1, a2, a3] = a.map(|c| _mm_loadu_ps(c.as_ptr()));
        b.map(|c| {
            let v = _mm_loadu_ps(c.as_ptr());
            let sum = _mm_add_ps(
                _mm_add_ps(
                    _mm_add_ps(_mm_mul_ps(a0, _mm_shuffle_ps::<0x00>(v, v)), _mm_mul_ps(a1, _mm_shuffle_ps::<0x55>(v, v))),
                    _mm_mul_ps(a2, _mm_shuffle_ps::<0xaa>(v, v)),
                ),
                _mm_mul_ps(a3, _mm_shuffle_ps::<0xff>(v, v)),
            );
            let mut out = [0.0; 4];
            _mm_storeu_ps(out.as_mut_ptr(), sum);
            out
        })
    }
}

/// DirectXMath's `XMMatrixMultiply(M1, M2)`, `_XM_SSE_INTRINSICS_` path without AVX
/// (Inc/DirectXMathMatrix.inl): row `i` of the result is `M1[i][0..4]` splatted by
/// `XM_PERMUTE_PS` times `M2.r[0..4]`, summed as a binary tree `(x + z) + (y + w)`. Its row
/// vectors are integra's columns: `M1 = b`, `M2 = a`. The tree sum rounds differently, so its
/// bits differ from integra's (checked against the same error bound instead).
#[inline]
pub(super) fn dxmath(a: &Matrix, b: &Matrix) -> Matrix {
    // SAFETY: SSE2 is baseline on x86-64; every column holds four floats.
    unsafe {
        let [m0, m1, m2, m3] = a.map(|c| _mm_loadu_ps(c.as_ptr()));
        b.map(|c| {
            let w = _mm_loadu_ps(c.as_ptr());
            let x = _mm_mul_ps(_mm_shuffle_ps::<0x00>(w, w), m0);
            let y = _mm_mul_ps(_mm_shuffle_ps::<0x55>(w, w), m1);
            let z = _mm_mul_ps(_mm_shuffle_ps::<0xaa>(w, w), m2);
            let w = _mm_mul_ps(_mm_shuffle_ps::<0xff>(w, w), m3);
            let mut out = [0.0; 4];
            _mm_storeu_ps(out.as_mut_ptr(), _mm_add_ps(_mm_add_ps(x, z), _mm_add_ps(y, w)));
            out
        })
    }
}

/// The same with `_XM_AVX_INTRINSICS_`: the splats are `_mm_broadcast_ss` from memory. Only
/// callable from code built for AVX, as DirectXMath is under `/arch:AVX`.
#[inline]
#[target_feature(enable = "avx")]
pub(super) fn dxmath_avx(a: &Matrix, b: &Matrix) -> Matrix {
    let [m0, m1, m2, m3] = a.map(|c| unsafe { _mm_loadu_ps(c.as_ptr()) });
    b.each_ref().map(|c| {
        let x = _mm_mul_ps(_mm_broadcast_ss(&c[0]), m0);
        let y = _mm_mul_ps(_mm_broadcast_ss(&c[1]), m1);
        let z = _mm_mul_ps(_mm_broadcast_ss(&c[2]), m2);
        let w = _mm_mul_ps(_mm_broadcast_ss(&c[3]), m3);
        let mut out = [0.0; 4];
        unsafe { _mm_storeu_ps(out.as_mut_ptr(), _mm_add_ps(_mm_add_ps(x, z), _mm_add_ps(y, w))) };
        out
    })
}
