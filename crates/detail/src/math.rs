//! Small numeric helpers of the generators: a stateless hash and value noise, and monotone
//! interpolation (presentation: any float math). Vectors are `integra_math::vec`'s.

/// A stable hash of integers to 0..1: noise that needs no state.
pub fn hash01(a: i32, b: i32, seed: u32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x9E37_79B1) ^ (b as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth value noise over a 2-D lattice of cell 1, 0..1.
pub fn noise2(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (xi, yi) = (xi as i32, yi as i32);
    let a = hash01(xi, yi, seed);
    let b = hash01(xi + 1, yi, seed);
    let c = hash01(xi, yi + 1, seed);
    let d = hash01(xi + 1, yi + 1, seed);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sy
}

/// Monotone cubic interpolation (Fritsch–Carlson) through `points` (x increasing): `y` at `x`,
/// never overshooting the points either side.
pub fn monotone(points: &[[f32; 2]], x: f32) -> f32 {
    let n = points.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 || x <= points[0][0] {
        return points[0][1];
    }
    if x >= points[n - 1][0] {
        return points[n - 1][1];
    }
    let k = points.windows(2).position(|w| x <= w[1][0]).unwrap_or(n - 2);
    let secant = |i: usize| {
        let (a, b) = (points[i], points[i + 1]);
        (b[1] - a[1]) / (b[0] - a[0]).max(1e-9)
    };
    let tangent = |i: usize| {
        if i == 0 {
            secant(0)
        } else if i == n - 1 {
            secant(n - 2)
        } else {
            let (a, b) = (secant(i - 1), secant(i));
            if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
        }
    };
    let (a, b) = (points[k], points[k + 1]);
    let h = b[0] - a[0];
    let t = (x - a[0]) / h;
    let (t2, t3) = (t * t, t * t * t);
    let (m0, m1) = (tangent(k) * h, tangent(k + 1) * h);
    (2.0 * t3 - 3.0 * t2 + 1.0) * a[1] + (t3 - 2.0 * t2 + t) * m0 + (-2.0 * t3 + 3.0 * t2) * b[1] + (t3 - t2) * m1
}
