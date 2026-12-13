// Frozen exact-interval baseline, before optimization.
use integra_kernel::math::{Aabb, Vec3};
#[inline]
pub fn ray(bounds: &Aabb, origin: Vec3, dir: Vec3) -> Option<(f32, f32)> {
    if dir.x.is_nan() || dir.y.is_nan() || dir.z.is_nan() || origin.x.is_nan() || origin.y.is_nan() || origin.z.is_nan()
    {
        return None;
    }

    let (tmin_x, tmax_x) = if dir.x == 0.0 {
        if !(origin.x >= bounds.min.x && origin.x <= bounds.max.x) {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let dx = dir.x as f64;
        let ox = origin.x as f64;
        ((bounds.min.x as f64 - ox) / dx, (bounds.max.x as f64 - ox) / dx)
    };

    let (tmin_y, tmax_y) = if dir.y == 0.0 {
        if !(origin.y >= bounds.min.y && origin.y <= bounds.max.y) {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let dy = dir.y as f64;
        let oy = origin.y as f64;
        ((bounds.min.y as f64 - oy) / dy, (bounds.max.y as f64 - oy) / dy)
    };

    let (tmin_z, tmax_z) = if dir.z == 0.0 {
        if !(origin.z >= bounds.min.z && origin.z <= bounds.max.z) {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let dz = dir.z as f64;
        let oz = origin.z as f64;
        ((bounds.min.z as f64 - oz) / dz, (bounds.max.z as f64 - oz) / dz)
    };

    let enter = tmin_x.min(tmax_x).max(tmin_y.min(tmax_y)).max(tmin_z.min(tmax_z));
    let exit = tmin_x.max(tmax_x).min(tmin_y.max(tmax_y)).min(tmin_z.max(tmax_z));

    (enter <= exit && exit >= 0.0).then_some((enter as f32, exit as f32))
}
