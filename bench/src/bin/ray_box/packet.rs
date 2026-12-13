//! The node test as production shipped it before 2026-11-25 (the four-box packet of rug-pzd4's
//! audit), frozen: scalar reciprocals and branches in setup, the exact rays dispatched first.
use integra_kernel::math::{Aabb, Vec3};

/// Conservative forward-ray bounds for BVH traversal. The exact leaf test owns the hit.
/// Ray bounds are padded once; each SIMD lane tests one of four child boxes.
/// Ize, Robust BVH Ray Traversal (2013, corrected 2015):
/// https://jcgt.org/published/0002/02/02/
pub(super) struct Slabs {
    from: Vec3,
    dir: Vec3,
    inv: [f32; 4],
    origin: [f32; 4],
    exact: bool,
    parallel: u8,
    start: f32,
    end: f32,
    original: [f32; 2],
}

// Larger than the accumulated rounding of subtraction, reciprocal, padding and multiplication.
const SLACK: f32 = 1e-5;

impl Slabs {
    pub(super) fn new(from: Vec3, dir: Vec3, start: f32, end: f32) -> Self {
        let inv = Vec3::new(1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z);
        let parallel = (dir.x == 0.0) as u8 | (((dir.y == 0.0) as u8) << 1) | (((dir.z == 0.0) as u8) << 2);
        let exact = parallel == 7
            || (dir.x != 0.0 && !inv.x.is_normal())
            || (dir.y != 0.0 && !inv.y.is_normal())
            || (dir.z != 0.0 && !inv.z.is_normal())
            || !from.x.is_finite()
            || !from.y.is_finite()
            || !from.z.is_finite();
        Self {
            from,
            dir,
            inv: [inv.x, inv.y, inv.z, inv.x],
            origin: [from.x, from.y, from.z, from.x],
            exact,
            parallel,
            original: [start, end],
            // Only positive distances can bound a forward intersection. Move the ray's
            // interval outward once; move the box's far bound after reducing all three axes.
            start: if start > 0.0 { start * (1.0 - SLACK) } else { start },
            end: if end > 0.0 { end * (1.0 + SLACK) } else { end },
        }
    }

    #[inline]
    pub(super) fn mask(&self, boxes: &Bounds4) -> u8 {
        if self.exact {
            return (0..4).fold(0, |mask, lane| mask | ((self.exact_cross(&boxes.at(lane)) as u8) << lane));
        }
        let (mut hit, mut exceptional) = if self.parallel == 0 {
            packet::<false>(boxes, &self.origin, &self.inv, self.start, self.end, 0)
        } else {
            packet::<true>(boxes, &self.origin, &self.inv, self.start, self.end, self.parallel)
        };
        // A relative bound does not cover underflow/overflow or a contact at t=0. Retry only
        // those lanes with the exact leaf arithmetic. Ordinary packets take no scalar path.
        while exceptional != 0 {
            let lane = exceptional.trailing_zeros() as usize;
            exceptional &= exceptional - 1;
            let bit = 1 << lane;
            hit = (hit & !bit) | ((self.exact_cross(&boxes.at(lane)) as u8) << lane);
        }
        hit
    }

    #[cold]
    fn exact_cross(&self, b: &Aabb) -> bool {
        b.ray(self.from, self.dir).is_some_and(|(enter, exit)| enter < self.original[1] && exit > self.original[0])
    }
}

/// Four boxes, one lane per child. No quantization: the stored bounds remain exact f32s.
pub(super) struct Bounds4 {
    min: [[f32; 4]; 3],
    max: [[f32; 4]; 3],
}

impl Bounds4 {
    pub(super) fn new(boxes: [Aabb; 4]) -> Self {
        Self {
            min: std::array::from_fn(|a| std::array::from_fn(|k| boxes[k].min.axis(a))),
            max: std::array::from_fn(|a| std::array::from_fn(|k| boxes[k].max.axis(a))),
        }
    }

    #[inline]
    pub(super) fn at(&self, lane: usize) -> Aabb {
        Aabb {
            min: Vec3::new(self.min[0][lane], self.min[1][lane], self.min[2][lane]),
            max: Vec3::new(self.max[0][lane], self.max[1][lane], self.max[2][lane]),
        }
    }
}

const FAR_PAD: f32 = (1.0 + SLACK) / (1.0 - SLACK);

// No FMA or approximate reciprocal: the simulation uses the same basic IEEE operations on
// every target. These functions return the hit mask and the lanes requiring exact arithmetic.
#[cfg(target_arch = "x86_64")]
#[inline]
fn packet<const PARALLEL: bool>(
    b: &Bounds4,
    origin: &[f32; 4],
    inv: &[f32; 4],
    start: f32,
    end: f32,
    parallel: u8,
) -> (u8, u8) {
    use core::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64. Every row contains four readable floats; unaligned
    // loads are permitted. No load reaches past a row and no intrinsic uses an optional ISA.
    unsafe {
        let mut near = _mm_set1_ps(f32::NEG_INFINITY);
        let mut far = _mm_set1_ps(f32::INFINITY);
        let mut inside = _mm_castsi128_ps(_mm_set1_epi32(-1));
        for a in 0..3 {
            let o = _mm_set1_ps(origin[a]);
            if PARALLEL && parallel & (1 << a) != 0 {
                inside = _mm_and_ps(
                    inside,
                    _mm_and_ps(
                        _mm_cmpge_ps(o, _mm_loadu_ps(b.min[a].as_ptr())),
                        _mm_cmple_ps(o, _mm_loadu_ps(b.max[a].as_ptr())),
                    ),
                );
                continue;
            }
            let r = _mm_set1_ps(inv[a]);
            let lo = _mm_mul_ps(_mm_sub_ps(_mm_loadu_ps(b.min[a].as_ptr()), o), r);
            let hi = _mm_mul_ps(_mm_sub_ps(_mm_loadu_ps(b.max[a].as_ptr()), o), r);
            near = _mm_max_ps(near, _mm_min_ps(lo, hi));
            far = _mm_min_ps(far, _mm_max_ps(lo, hi));
        }
        let hit = _mm_and_ps(
            _mm_and_ps(_mm_cmple_ps(near, _mm_mul_ps(far, _mm_set1_ps(FAR_PAD))), _mm_cmpge_ps(far, _mm_setzero_ps())),
            _mm_and_ps(_mm_cmplt_ps(near, _mm_set1_ps(end)), _mm_cmpgt_ps(far, _mm_set1_ps(start))),
        );
        let exponent = _mm_set1_epi32(0x7f800000);
        let n = _mm_and_si128(_mm_castps_si128(near), exponent);
        let f = _mm_and_si128(_mm_castps_si128(far), exponent);
        let special = _mm_or_si128(
            _mm_or_si128(_mm_cmpeq_epi32(n, _mm_setzero_si128()), _mm_cmpeq_epi32(n, exponent)),
            _mm_or_si128(_mm_cmpeq_epi32(f, _mm_setzero_si128()), _mm_cmpeq_epi32(f, exponent)),
        );
        (_mm_movemask_ps(_mm_and_ps(hit, inside)) as u8, _mm_movemask_ps(_mm_castsi128_ps(special)) as u8)
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn packet<const PARALLEL: bool>(
    b: &Bounds4,
    origin: &[f32; 4],
    inv: &[f32; 4],
    start: f32,
    end: f32,
    parallel: u8,
) -> (u8, u8) {
    use core::arch::wasm32::*;
    let mut near = f32x4_splat(f32::NEG_INFINITY);
    let mut far = f32x4_splat(f32::INFINITY);
    let mut inside = i32x4_splat(-1);
    for a in 0..3 {
        let o = f32x4_splat(origin[a]);
        let r = f32x4_splat(inv[a]);
        // SAFETY: SIMD128 is enabled, and each row contains 16 readable bytes.
        let (lo, hi) = unsafe { (v128_load(b.min[a].as_ptr().cast()), v128_load(b.max[a].as_ptr().cast())) };
        if PARALLEL && parallel & (1 << a) != 0 {
            inside = v128_and(inside, v128_and(f32x4_ge(o, lo), f32x4_le(o, hi)));
            continue;
        }
        let lo = f32x4_mul(f32x4_sub(lo, o), r);
        let hi = f32x4_mul(f32x4_sub(hi, o), r);
        near = f32x4_max(near, f32x4_min(lo, hi));
        far = f32x4_min(far, f32x4_max(lo, hi));
    }
    let hit = v128_and(
        v128_and(f32x4_le(near, f32x4_mul(far, f32x4_splat(FAR_PAD))), f32x4_ge(far, f32x4_splat(0.0))),
        v128_and(f32x4_lt(near, f32x4_splat(end)), f32x4_gt(far, f32x4_splat(start))),
    );
    let exponent = i32x4_splat(0x7f800000);
    let n = v128_and(near, exponent);
    let f = v128_and(far, exponent);
    let special = v128_or(
        v128_or(i32x4_eq(n, i32x4_splat(0)), i32x4_eq(n, exponent)),
        v128_or(i32x4_eq(f, i32x4_splat(0)), i32x4_eq(f, exponent)),
    );
    (i32x4_bitmask(v128_and(hit, inside)) as u8, i32x4_bitmask(special) as u8)
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn packet<const PARALLEL: bool>(
    b: &Bounds4,
    origin: &[f32; 4],
    inv: &[f32; 4],
    start: f32,
    end: f32,
    parallel: u8,
) -> (u8, u8) {
    scalar_packet::<PARALLEL>(b, origin, inv, start, end, parallel)
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn scalar_packet<const PARALLEL: bool>(
    b: &Bounds4,
    origin: &[f32; 4],
    inv: &[f32; 4],
    start: f32,
    end: f32,
    parallel: u8,
) -> (u8, u8) {
    let mut hit = 0;
    let mut exceptional = 0;
    for lane in 0..4 {
        let mut near = f32::NEG_INFINITY;
        let mut far = f32::INFINITY;
        let mut inside = true;
        for a in 0..3 {
            if PARALLEL && parallel & (1 << a) != 0 {
                inside &= origin[a] >= b.min[a][lane] && origin[a] <= b.max[a][lane];
                continue;
            }
            let lo = (b.min[a][lane] - origin[a]) * inv[a];
            let hi = (b.max[a][lane] - origin[a]) * inv[a];
            near = near.max(lo.min(hi));
            far = far.min(lo.max(hi));
        }
        hit |= ((inside && near <= far * FAR_PAD && far >= 0.0 && near < end && far > start) as u8) << lane;
        exceptional |= ((!near.is_normal() || !far.is_normal()) as u8) << lane;
    }
    (hit, exceptional)
}
