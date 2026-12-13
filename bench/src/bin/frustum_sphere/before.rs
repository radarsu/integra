//! The production `Frustum` as sub-park-qu5g left it (negated plane packets, four-sphere packets
//! broadcasting each coefficient from the packed table), frozen for the bench; tests removed.

//! Sphere/plane culling with four planes or four spheres per SIMD packet, prepared once per view.
//!
//! Boulos, Wald and Shirley, *Geometric and Arithmetic Culling Methods for Entire Ray
//! Packets* (2006), section 4: independent bounding-plane tests map to SIMD lanes.
//! https://graphics.stanford.edu/~boulos/papers/ia.pdf
//! Rejecting between packets avoids per-plane branches while saving the remaining tests on
//! coherent off-screen inputs. The retained-instance hierarchy already applies Assarsson and
//! Möller's plane masking; this kernel also serves transient particles, lights and models.
//!
//! The planes are stored negated. Negation commutes with every rounding step, so
//! `((-a x + -b y) + -c z) + -d` is exactly `-(((a x + b y) + c z) + d)` for every input, NaN
//! and infinities included, and `d >= -r` is tested as `-d <= r` without negating each radius.
//! Benchmarks and the rejected schedules: `bench/src/bin/frustum_sphere.rs`.

/// Six inward-facing, normalized planes, packed for repeated sphere tests. Prepare once for
/// each view; [`Self::planes`] returns the original plane order for GPU uniforms and masking.
/// Four-plane packets avoid horizontal dot-product reductions and per-plane branches.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C, align(16))]
pub struct Frustum {
    /// Each packet holds the negated x coefficients, y, z and offsets of four planes, each row
    /// 16-byte aligned and loaded whole. The last packet duplicates planes four and five in its
    /// spare lanes: no fictitious plane or special floating-point rules.
    negated: [[[f32; 4]; 4]; 2],
}

impl Frustum {
    pub fn new(planes: [[f32; 4]; 6]) -> Self {
        Self {
            negated: std::array::from_fn(|packet| {
                std::array::from_fn(|component| {
                    std::array::from_fn(|lane| -planes[[[0, 1, 2, 3], [4, 5, 4, 5]][packet][lane]][component])
                })
            }),
        }
    }

    /// The original six planes (a, b, c, d), inside where a·x + b·y + c·z + d ≥ 0.
    pub fn planes(&self) -> [[f32; 4]; 6] {
        std::array::from_fn(|i| self.plane(i))
    }

    pub(crate) fn plane(&self, i: usize) -> [f32; 4] {
        std::array::from_fn(|component| -self.negated[i / 4][component][i % 4])
    }

    /// Test four world-space spheres [x, y, z, radius] together. Bit i of the returned mask is
    /// set exactly when sphere i intersects. Transposes the four loads in registers; no SoA
    /// scratch or allocation. Once no sphere is left inside the first plane, or the first two
    /// (left and right: what rejects off-screen and behind-camera spheres), it skips the rest.
    #[inline]
    pub fn intersects_spheres4(&self, spheres: &[[f32; 4]; 4]) -> u8 {
        spheres4(self, spheres)
    }

    /// Whether a sphere reaches inside every plane. Tangency is visible; an unordered
    /// comparison (NaN in the sphere or a plane) rejects, just as the scalar ordered ≥ test.
    /// Multiplication/addition order is unchanged, without fused multiply-add rounding.
    #[inline]
    pub fn intersects_sphere(&self, center: [f32; 3], radius: f32) -> bool {
        if packet(&self.negated[0], center, radius) != 15 {
            return false;
        }
        packet(&self.negated[1], center, radius) == 15
    }
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn lanes(row: [f32; 4]) -> std::arch::x86_64::__m128 {
    // SAFETY: both are 16 plain bytes; a by-value move, not a pointer read, so it carries no
    // debug-build pointer checks and an aligned row folds into the arithmetic that uses it.
    unsafe { std::mem::transmute::<[f32; 4], std::arch::x86_64::__m128>(row) }
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn packet(planes: &[[f32; 4]; 4], c: [f32; 3], r: f32) -> u32 {
    use std::arch::x86_64::*;
    // SAFETY: SSE is baseline on x86-64.
    unsafe {
        let x = _mm_mul_ps(lanes(planes[0]), _mm_set1_ps(c[0]));
        let y = _mm_mul_ps(lanes(planes[1]), _mm_set1_ps(c[1]));
        let z = _mm_mul_ps(lanes(planes[2]), _mm_set1_ps(c[2]));
        let d = _mm_add_ps(_mm_add_ps(_mm_add_ps(x, y), z), lanes(planes[3]));
        _mm_movemask_ps(_mm_cmple_ps(d, _mm_set1_ps(r))) as u32
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline(always)]
fn lanes(row: [f32; 4]) -> std::arch::wasm32::v128 {
    // SAFETY: both are 16 plain bytes; a by-value move, not a pointer read.
    unsafe { std::mem::transmute::<[f32; 4], std::arch::wasm32::v128>(row) }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn packet(planes: &[[f32; 4]; 4], c: [f32; 3], r: f32) -> u32 {
    use std::arch::wasm32::*;
    let x = f32x4_mul(lanes(planes[0]), f32x4_splat(c[0]));
    let y = f32x4_mul(lanes(planes[1]), f32x4_splat(c[1]));
    let z = f32x4_mul(lanes(planes[2]), f32x4_splat(c[2]));
    let d = f32x4_add(f32x4_add(f32x4_add(x, y), z), lanes(planes[3]));
    u32::from(i32x4_bitmask(f32x4_le(d, f32x4_splat(r))))
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn packet(planes: &[[f32; 4]; 4], c: [f32; 3], r: f32) -> u32 {
    (0..4).fold(0, |mask, i| {
        let d = ((planes[0][i] * c[0] + planes[1][i] * c[1]) + planes[2][i] * c[2]) + planes[3][i];
        mask | (u32::from(d <= r) << i)
    })
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn spheres4(frustum: &Frustum, spheres: &[[f32; 4]; 4]) -> u8 {
    use std::arch::x86_64::*;
    // SAFETY: SSE is baseline on x86-64.
    unsafe {
        let [mut x, mut y, mut z, mut r] = spheres.map(lanes);
        _MM_TRANSPOSE4_PS(&mut x, &mut y, &mut z, &mut r);
        let test = |i: usize| {
            let p = |c: usize| _mm_set1_ps(frustum.negated[i / 4][c][i % 4]);
            let d = _mm_add_ps(_mm_add_ps(_mm_add_ps(_mm_mul_ps(x, p(0)), _mm_mul_ps(y, p(1))), _mm_mul_ps(z, p(2))), p(3));
            _mm_cmple_ps(d, r)
        };
        let mut mask = test(0);
        if _mm_movemask_ps(mask) == 0 {
            return 0;
        }
        mask = _mm_and_ps(mask, test(1));
        if _mm_movemask_ps(mask) == 0 {
            return 0;
        }
        for i in 2..6 {
            mask = _mm_and_ps(mask, test(i));
        }
        _mm_movemask_ps(mask) as u8
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn spheres4(frustum: &Frustum, spheres: &[[f32; 4]; 4]) -> u8 {
    use std::arch::wasm32::*;
    let [a, b, c, d] = spheres.map(lanes);
    let ab0 = i32x4_shuffle::<0, 4, 1, 5>(a, b);
    let ab1 = i32x4_shuffle::<2, 6, 3, 7>(a, b);
    let cd0 = i32x4_shuffle::<0, 4, 1, 5>(c, d);
    let cd1 = i32x4_shuffle::<2, 6, 3, 7>(c, d);
    let x = i32x4_shuffle::<0, 1, 4, 5>(ab0, cd0);
    let y = i32x4_shuffle::<2, 3, 6, 7>(ab0, cd0);
    let z = i32x4_shuffle::<0, 1, 4, 5>(ab1, cd1);
    let r = i32x4_shuffle::<2, 3, 6, 7>(ab1, cd1);
    let test = |i: usize| {
        let p = |c: usize| f32x4_splat(frustum.negated[i / 4][c][i % 4]);
        let d = f32x4_add(f32x4_add(f32x4_add(f32x4_mul(x, p(0)), f32x4_mul(y, p(1))), f32x4_mul(z, p(2))), p(3));
        f32x4_le(d, r)
    };
    let mut mask = test(0);
    if i32x4_bitmask(mask) == 0 {
        return 0;
    }
    mask = v128_and(mask, test(1));
    if i32x4_bitmask(mask) == 0 {
        return 0;
    }
    for i in 2..6 {
        mask = v128_and(mask, test(i));
    }
    i32x4_bitmask(mask)
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn spheres4(frustum: &Frustum, spheres: &[[f32; 4]; 4]) -> u8 {
    spheres
        .iter()
        .enumerate()
        .fold(0, |mask, (i, s)| mask | (u8::from(frustum.intersects_sphere([s[0], s[1], s[2]], s[3])) << i))
}
