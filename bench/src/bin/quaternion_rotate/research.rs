//! Rotation formulas screened against the scalar baseline; JavaScript is timed separately.
use super::Input;
use integra_model::V3;

#[inline]
pub(super) fn three(i: Input) -> V3 {
    // refs/three.js/src/math/Vector3.js: applyQuaternion
    let (vx, vy, vz) = (i.v.x, i.v.y, i.v.z);
    let (qx, qy, qz, qw) = (i.q.x, i.q.y, i.q.z, i.q.w);
    let tx = 2.0 * (qy * vz - qz * vy);
    let ty = 2.0 * (qz * vx - qx * vz);
    let tz = 2.0 * (qx * vy - qy * vx);
    V3 { x: vx + qw * tx + qy * tz - qz * ty, y: vy + qw * ty + qz * tx - qx * tz, z: vz + qw * tz + qx * ty - qy * tx }
}

#[inline]
pub(super) fn playcanvas(i: Input) -> V3 {
    // refs/engine/src/core/math/quat.js: transformVector
    let (x, y, z) = (i.v.x, i.v.y, i.v.z);
    let (qx, qy, qz, qw) = (i.q.x, i.q.y, i.q.z, i.q.w);
    let ix = qw * x + qy * z - qz * y;
    let iy = qw * y + qz * x - qx * z;
    let iz = qw * z + qx * y - qy * x;
    let iw = -qx * x - qy * y - qz * z;
    V3 {
        x: ix * qw + iw * -qx + iy * -qz - iz * -qy,
        y: iy * qw + iw * -qy + iz * -qx - ix * -qz,
        z: iz * qw + iw * -qz + ix * -qy - iy * -qx,
    }
}

#[inline]
pub(super) fn outer_cross(i: Input) -> V3 {
    // Regroup Rodrigues as V + 2 * (q_v × (q_v × V + w * V)).
    let (vx, vy, vz) = (i.v.x, i.v.y, i.v.z);
    let (qx, qy, qz, qw) = (i.q.x, i.q.y, i.q.z, i.q.w);
    let ax = (qy * vz - qz * vy) + qw * vx;
    let ay = (qz * vx - qx * vz) + qw * vy;
    let az = (qx * vy - qy * vx) + qw * vz;
    V3 { x: vx + 2.0 * (qy * az - qz * ay), y: vy + 2.0 * (qz * ax - qx * az), z: vz + 2.0 * (qx * ay - qy * ax) }
}

#[inline]
pub(super) fn doubled_outer_axis(i: Input) -> V3 {
    let (vx, vy, vz) = (i.v.x, i.v.y, i.v.z);
    let (qx, qy, qz, qw) = (i.q.x, i.q.y, i.q.z, i.q.w);
    let ax = (qy * vz - qz * vy) + qw * vx;
    let ay = (qz * vx - qx * vz) + qw * vy;
    let az = (qx * vy - qy * vx) + qw * vz;
    let qx2 = qx + qx;
    let qy2 = qy + qy;
    let qz2 = qz + qz;
    V3 { x: vx + (qy2 * az - qz2 * ay), y: vy + (qz2 * ax - qx2 * az), z: vz + (qx2 * ay - qy2 * ax) }
}

#[inline]
pub(super) fn doubled_inner_axis(i: Input) -> V3 {
    let (vx, vy, vz) = (i.v.x, i.v.y, i.v.z);
    let (qx, qy, qz, qw) = (i.q.x, i.q.y, i.q.z, i.q.w);
    let qx2 = qx + qx;
    let qy2 = qy + qy;
    let qz2 = qz + qz;
    let w2 = qw + qw;
    let tx = qy2 * vz - qz2 * vy + w2 * vx;
    let ty = qz2 * vx - qx2 * vz + w2 * vy;
    let tz = qx2 * vy - qy2 * vx + w2 * vz;
    V3 { x: vx + (qy * tz - qz * ty), y: vy + (qz * tx - qx * tz), z: vz + (qx * ty - qy * tx) }
}

#[inline]
pub(super) fn doubled_axis(i: Input) -> V3 {
    let (vx, vy, vz) = (i.v.x, i.v.y, i.v.z);
    let (qx, qy, qz, qw) = (i.q.x, i.q.y, i.q.z, i.q.w);
    let qx2 = qx + qx;
    let qy2 = qy + qy;
    let qz2 = qz + qz;
    let tx = qy2 * vz - qz2 * vy;
    let ty = qz2 * vx - qx2 * vz;
    let tz = qx2 * vy - qy2 * vx;
    V3 {
        x: vx + qw * tx + (qy * tz - qz * ty),
        y: vy + qw * ty + (qz * tx - qx * tz),
        z: vz + qw * tz + (qx * ty - qy * tx),
    }
}

#[cfg(target_arch = "x86_64")]
mod sse2 {
    use super::Input;
    use integra_model::V3;
    use std::arch::x86_64::*;

    #[inline(always)]
    pub(crate) fn packed<const MODE: usize>(Input { q, v }: Input) -> V3 {
        // SAFETY: SSE2 is baseline on x86-64. The operations only touch registers.
        unsafe {
            let q = _mm_setr_ps(q.x, q.y, q.z, q.w);
            let v = _mm_setr_ps(v.x, v.y, v.z, 0.0);
            let yzx = |v| _mm_shuffle_ps::<0xc9>(v, v);
            let zxy = |v| _mm_shuffle_ps::<0xd2>(v, v);
            let left = yzx(q);
            let w = _mm_shuffle_ps::<0xff>(q, q);
            let cross = |v| {
                if MODE == 0 || MODE == 1 {
                    _mm_sub_ps(_mm_mul_ps(left, zxy(v)), _mm_mul_ps(zxy(q), yzx(v)))
                } else {
                    yzx(_mm_sub_ps(_mm_mul_ps(q, yzx(v)), _mm_mul_ps(left, v)))
                }
            };
            let t = cross(v);
            let result = if MODE == 2 {
                let c = _mm_add_ps(_mm_mul_ps(w, t), cross(t));
                _mm_add_ps(v, _mm_add_ps(c, c))
            } else if MODE == 4 {
                let c = _mm_add_ps(t, _mm_mul_ps(w, v));
                let c = cross(c);
                _mm_add_ps(v, _mm_add_ps(c, c))
            } else {
                let t = _mm_add_ps(t, t);
                let c = cross(t);
                let w = _mm_mul_ps(w, t);
                if MODE == 0 { _mm_add_ps(v, _mm_add_ps(w, c)) } else { _mm_add_ps(_mm_add_ps(v, w), c) }
            };
            V3::new(_mm_cvtss_f32(result), _mm_cvtss_f32(yzx(result)), _mm_cvtss_f32(zxy(result)))
        }
    }
}

#[cfg(target_arch = "x86_64")]
pub(super) use sse2::packed;
