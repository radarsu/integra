use integra_model::{Quat, Rigid, V3};

use super::common::{Case, Runner, Sample, run};

pub const RUNNERS: [(&str, Runner); 2] = [("scalar", scalar_run), ("scheduled", scheduled_run)];

#[inline]
fn scalar(a: &Rigid, p: V3) -> V3 {
    let q = a.rotation;
    let v = V3::new(q.x, q.y, q.z);
    let t = v.cross(p);
    let t = V3::new(t.x * 2.0, t.y * 2.0, t.z * 2.0);
    let c = v.cross(t);
    let d = a.translation;
    V3::new(((p.x + t.x * q.w) + c.x) + d.x, ((p.y + t.y * q.w) + c.y) + d.y, ((p.z + t.z * q.w) + c.z) + d.z)
}

#[inline(never)]
fn scalar_run(case: Case, input: &[Sample], output: &mut [f32], runs: usize) {
    run(case, input, output, runs, scalar, |a, b| Rigid {
        rotation: a.rotation * b.rotation,
        translation: scalar(a, b.translation),
    });
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn scheduled(a: &Rigid, p: V3) -> V3 {
    use std::arch::x86_64::*;

    // SAFETY: SSE2 is baseline on x86_64. Pack fields without relying on an object layout.
    unsafe {
        let Quat { x, y, z, w } = a.rotation;
        let q = _mm_setr_ps(x, y, z, w);
        let q1 = _mm_shuffle_ps::<0xc9>(q, q);
        let q2 = _mm_shuffle_ps::<0xd2>(q, q);
        let w = _mm_shuffle_ps::<0xff>(q, q);
        let v = _mm_setr_ps(p.x, p.y, p.z, 0.0);
        let v1 = _mm_shuffle_ps::<0xc9>(v, v);
        let cross = _mm_sub_ps(_mm_mul_ps(q, v1), _mm_mul_ps(q1, v));
        let t0 = _mm_add_ps(cross, cross);
        let t = _mm_shuffle_ps::<0xc9>(t0, t0);
        let t1 = _mm_shuffle_ps::<0xd2>(t0, t0);
        // The first cross product is in ZXY order. Form the second directly in XYZ order.
        let double = _mm_sub_ps(_mm_mul_ps(q1, t0), _mm_mul_ps(q2, t1));
        let d = a.translation;
        let out = _mm_add_ps(_mm_add_ps(_mm_add_ps(v, _mm_mul_ps(t, w)), double), _mm_setr_ps(d.x, d.y, d.z, 0.0));
        let mut lanes = [0.0; 4];
        _mm_storeu_ps(lanes.as_mut_ptr(), out);
        V3::new(lanes[0], lanes[1], lanes[2])
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn scheduled(a: &Rigid, p: V3) -> V3 {
    use std::arch::wasm32::*;

    let Quat { x, y, z, w } = a.rotation;
    let q = f32x4(x, y, z, w);
    let q1 = i32x4_shuffle::<1, 2, 0, 3>(q, q);
    let q2 = i32x4_shuffle::<2, 0, 1, 3>(q, q);
    let w = i32x4_shuffle::<3, 3, 3, 3>(q, q);
    let v = f32x4(p.x, p.y, p.z, 0.0);
    let v1 = i32x4_shuffle::<1, 2, 0, 3>(v, v);
    let cross = f32x4_sub(f32x4_mul(q, v1), f32x4_mul(q1, v));
    let t0 = f32x4_add(cross, cross);
    let t = i32x4_shuffle::<1, 2, 0, 3>(t0, t0);
    let t1 = i32x4_shuffle::<2, 0, 1, 3>(t0, t0);
    let double = f32x4_sub(f32x4_mul(q1, t0), f32x4_mul(q2, t1));
    let d = a.translation;
    let out = f32x4_add(f32x4_add(f32x4_add(v, f32x4_mul(t, w)), double), f32x4(d.x, d.y, d.z, 0.0));
    V3::new(f32x4_extract_lane::<0>(out), f32x4_extract_lane::<1>(out), f32x4_extract_lane::<2>(out))
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
use scalar as scheduled;

#[inline(never)]
fn scheduled_run(case: Case, input: &[Sample], output: &mut [f32], runs: usize) {
    run(case, input, output, runs, scheduled, |a, b| Rigid {
        rotation: a.rotation * b.rotation,
        translation: scheduled(a, b.translation),
    });
}
