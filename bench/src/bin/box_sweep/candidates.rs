//! Native step-sweep candidates for rays with zero direction axes, beside production. Every
//! candidate returns production's bits; the shared exceptional path (NaN quotients) calls
//! production, which these fixtures never time. Directions without zero axes take production's
//! own (unchanged) path.
//! `BRANCHY`: production before this pass, one branch per zero axis.
//! `TABLE`: a table on the zero mask picks two active axes (one active axis runs its slab
//! twice), with no branch on which or how many axes are idle.
use integra_kernel::math::{Aabb, Vec3};
use std::arch::x86_64::*;

pub const BRANCHY: u8 = 0;
pub const TABLE: u8 = 1;

#[inline(always)]
pub fn sweep<const MODE: u8>(from: Vec3, to: Vec3, half: Vec3, bounds: &Aabb, other: Vec3) -> Option<f32> {
    let grown = Aabb { min: bounds.min - half, max: bounds.max + half };
    step::<MODE>(grown.min.into_array(), grown.max.into_array(), from.into_array(), ((to - from) - other).into_array())
}

#[inline(always)]
fn step<const MODE: u8>(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<f32> {
    // SAFETY: SSE2 is guaranteed on x86-64; register-only intrinsics.
    let zero_mask = unsafe {
        let xyz = _mm_setr_ps(dir[0], dir[1], dir[2], dir[2]);
        _mm_movemask_ps(_mm_cmpeq_ps(xyz, _mm_setzero_ps())) & 7
    };
    if zero_mask == 0 {
        // Unchanged in this pass: production's own packed path, inlined.
        return unchanged(minimum, maximum, origin, dir);
    }
    let outside =
        |axis: usize| (dir[axis] == 0.0) & !((origin[axis] >= minimum[axis]) & (origin[axis] <= maximum[axis]));
    if outside(0) | outside(1) | outside(2) {
        return None;
    }
    let step_end = 1.0 + f32::EPSILON as f64 * 0.5;
    unsafe {
        let mut interval = _mm_set_pd(-step_end, 0.0);
        let mut invalid = _mm_setzero_pd();
        match MODE {
            BRANCHY => {
                for axis in 0..2 {
                    if dir[axis] != 0.0 {
                        interval = slab(interval, &mut invalid, minimum[axis], maximum[axis], origin[axis], dir[axis]);
                    }
                }
                let enter = _mm_cvtsd_f64(interval);
                let exit = -_mm_cvtsd_f64(_mm_unpackhi_pd(interval, interval));
                if enter > exit {
                    if _mm_movemask_pd(invalid) == 0 {
                        return None;
                    }
                } else if dir[2] != 0.0 {
                    interval = slab(interval, &mut invalid, minimum[2], maximum[2], origin[2], dir[2]);
                }
            }
            _ => {
                if zero_mask == 7 {
                    return Some(0.0);
                }
                // Active axes for each zero mask; one active axis runs twice (max is idempotent).
                const ACTIVE: [[u8; 2]; 8] = [[0, 0], [1, 2], [0, 2], [2, 2], [0, 1], [1, 1], [0, 0], [0, 0]];
                let [a, b] = ACTIVE[zero_mask as usize];
                let (a, b) = (a as usize, b as usize);
                interval = slab(interval, &mut invalid, minimum[a], maximum[a], origin[a], dir[a]);
                interval = slab(interval, &mut invalid, minimum[b], maximum[b], origin[b], dir[b]);
            }
        }
        if _mm_movemask_pd(invalid) != 0 {
            return production(minimum, maximum, origin, dir);
        }
        let enter = _mm_cvtsd_f64(interval);
        let exit = -_mm_cvtsd_f64(_mm_unpackhi_pd(interval, interval));
        (enter <= exit).then_some((enter as f32) + 0.0)
    }
}

#[inline(always)]
unsafe fn slab(interval: __m128d, invalid: &mut __m128d, low: f32, high: f32, origin: f32, dir: f32) -> __m128d {
    unsafe {
        let d = dir as f64;
        let t = _mm_div_pd(_mm_sub_pd(_mm_set_pd(high as f64, low as f64), _mm_set1_pd(origin as f64)), _mm_set_pd(-d, d));
        *invalid = _mm_or_pd(*invalid, _mm_cmpunord_pd(t, t));
        _mm_max_pd(interval, _mm_min_pd(t, _mm_xor_pd(_mm_shuffle_pd(t, t, 1), _mm_set1_pd(-0.0))))
    }
}


#[inline(always)]
fn unchanged(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<f32> {
    let v = |a: [f32; 3]| Vec3::new(a[0], a[1], a[2]);
    Aabb { min: v(minimum), max: v(maximum) }.ray_step(v(origin), v(dir))
}

#[cold]
#[inline(never)]
fn production(minimum: [f32; 3], maximum: [f32; 3], origin: [f32; 3], dir: [f32; 3]) -> Option<f32> {
    let v = |a: [f32; 3]| Vec3::new(a[0], a[1], a[2]);
    Aabb { min: v(minimum), max: v(maximum) }.ray_step(v(origin), v(dir))
}
