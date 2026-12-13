//! Small vector math and props' seeded random stream (the shared generator, salted). Presentation
//! only: any float math is fine.

use std::ops::{Add, Mul, Neg, Sub};

use integra_math::random::Rng;
use integra_math::vec;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

pub const UP: V3 = v3(0.0, 1.0, 0.0);

impl V3 {
    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: V3) -> V3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    /// The unit vector in this direction, or `fallback` when it has none
    /// ([`integra_math::vec::normalize_or`], the one rule).
    pub fn normalize_or(self, fallback: V3) -> V3 {
        V3::from(vec::normalize_or(self.array(), fallback.array()))
    }

    /// Its length, and [`V3::normalize_or`] of it, with one square root.
    pub fn length_and_direction_or(self, fallback: V3) -> (f32, V3) {
        let (length, direction) = vec::length_and_direction_or(self.array(), fallback.array());
        (length, V3::from(direction))
    }

    pub fn lerp(self, o: V3, t: f32) -> V3 {
        self + (o - self) * t
    }

    pub fn mul_each(self, o: V3) -> V3 {
        v3(self.x * o.x, self.y * o.y, self.z * o.z)
    }

    pub fn array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    /// Any unit vector perpendicular to this one (which must be unit): [`vec::perpendicular`].
    pub fn any_perpendicular(self) -> V3 {
        V3::from(vec::perpendicular(self.array()))
    }

    /// This vector turned by `angle` radians about the unit `axis` (Rodrigues).
    pub fn rotate(self, axis: V3, angle: f32) -> V3 {
        let (s, c) = sin_cos(angle);
        self.rotate_by(axis, s, c)
    }

    /// [`V3::rotate`] by an angle given as its sine and cosine.
    pub fn rotate_by(self, axis: V3, sin: f32, cos: f32) -> V3 {
        self * cos + axis.cross(self) * sin + axis * (axis.dot(self) * (1.0 - cos))
    }
}

impl From<[f32; 3]> for V3 {
    fn from(a: [f32; 3]) -> V3 {
        v3(a[0], a[1], a[2])
    }
}

impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for V3 {
    type Output = V3;
    fn mul(self, k: f32) -> V3 {
        v3(self.x * k, self.y * k, self.z * k)
    }
}

impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}

/// Sine and cosine of `x` radians: the same values as `f32::sin_cos` to within an ulp (a
/// quadrant reduction and Taylor series in f64, rounded once), without its library call, which
/// in WebAssembly is a software routine many times slower. Plants make tens of thousands of them.
#[inline(always)]
pub fn sin_cos(x: f32) -> (f32, f32) {
    use std::f64::consts::{FRAC_2_PI, FRAC_PI_2};
    let x = x as f64;
    let k = (x * FRAC_2_PI).round_ties_even();
    // |r| ≤ π/4 (plus rounding): the series below are within 1e-11 there.
    let r = x - k * FRAC_PI_2;
    let r2 = r * r;
    let sin = r
        * (1.0
            + r2 * (-1.0 / 6.0
                + r2 * (1.0 / 120.0 + r2 * (-1.0 / 5040.0 + r2 * (1.0 / 362_880.0 + r2 * (-1.0 / 39_916_800.0))))));
    let cos = 1.0
        + r2 * (-0.5
            + r2 * (1.0 / 24.0
                + r2 * (-1.0 / 720.0
                    + r2 * (1.0 / 40_320.0 + r2 * (-1.0 / 3_628_800.0 + r2 * (1.0 / 479_001_600.0))))));
    // Into the quadrant without a branch (angles come in at random, so a branch mispredicts):
    // odd quadrants swap the two, and the sign bits flip by quadrant.
    let (sin, cos) = ((sin as f32).to_bits(), (cos as f32).to_bits());
    let q = k as i32 as u32;
    let odd = (q & 1).wrapping_neg();
    let s = ((sin & !odd) | (cos & odd)) ^ ((q & 2) << 30);
    let c = ((cos & !odd) | (sin & odd)) ^ ((q.wrapping_add(1) & 2) << 30);
    (f32::from_bits(s), f32::from_bits(c))
}

/// The smaller of two numbers that are not NaN: a compare and select. (`f32::min` also
/// orders NaN, which WebAssembly's own `min` does not, so there it costs a sequence of checks.)
pub fn min(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

/// The larger of two numbers that are not NaN (see [`min`]).
pub fn max(a: f32, b: f32) -> f32 {
    if b > a { b } else { a }
}

/// [`sin_cos`] for angles that are mostly within a right angle of 0 (a lean, a tilt): those
/// skip the quadrant reduction, with a longer series (within 1e-11 out to ±π/2). Others take
/// [`sin_cos`].
#[inline(always)]
pub fn sin_cos_near(x: f32) -> (f32, f32) {
    if x.abs() > std::f32::consts::FRAC_PI_2 {
        return sin_cos(x);
    }
    let r = x as f64;
    let r2 = r * r;
    let sin = r
        * (1.0
            + r2 * (-1.0 / 6.0
                + r2 * (1.0 / 120.0
                    + r2 * (-1.0 / 5040.0
                        + r2 * (1.0 / 362_880.0
                            + r2 * (-1.0 / 39_916_800.0
                                + r2 * (1.0 / 6_227_020_800.0 + r2 * (-1.0 / 1_307_674_368_000.0))))))));
    let cos = 1.0
        + r2 * (-0.5
            + r2 * (1.0 / 24.0
                + r2 * (-1.0 / 720.0
                    + r2 * (1.0 / 40_320.0
                        + r2 * (-1.0 / 3_628_800.0
                            + r2 * (1.0 / 479_001_600.0
                                + r2 * (-1.0 / 87_178_291_200.0 + r2 * (1.0 / 20_922_789_888_000.0))))))));
    (sin as f32, cos as f32)
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The stream a prop grows from for `seed` (the shared generator, [`Rng`]), salted with props'
/// own constant so nothing else seeded alike draws the same numbers: the same seed gives the
/// same plant everywhere.
pub fn seeded(seed: u64) -> Rng {
    Rng::seeded(seed ^ 0xF43E_9FDE_8CF6_B51C)
}

/// Smooth value noise in 3D, -1..1 (for rock surfaces and colour variation).
pub fn noise3(p: V3, seed: u32) -> f32 {
    let (xi, yi, zi) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (fx, fy, fz) = (p.x - xi, p.y - yi, p.z - zi);
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let corner = |dx: i32, dy: i32, dz: i32| {
        let mut h = seed.wrapping_mul(0x27d4_eb2d);
        for c in [xi as i32 + dx, yi as i32 + dy, zi as i32 + dz] {
            h = (h ^ c as u32).wrapping_mul(0x8576_0e3b);
            h ^= h >> 15;
        }
        h = h.wrapping_mul(0x2c1b_3c6d);
        h ^= h >> 12;
        (h >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    };
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), u);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), u);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), u);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w)
}

/// Fractal sum of [`noise3`].
pub fn fbm3(p: V3, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amplitude, mut q) = (0.0, 0.5, p);
    for i in 0..octaves {
        sum += noise3(q, seed.wrapping_add(i * 101)) * amplitude;
        amplitude *= 0.5;
        q = q * 2.03 + v3(1.7, 9.2, 4.1);
    }
    sum
}
