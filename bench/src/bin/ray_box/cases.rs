//! Rays and boxes of every kind, for checking the node test lane for lane against the frozen
//! previous one (`packet.rs`): rays random over all exponents, axis-parallel, with zero, NaN and
//! infinite components and non-finite origins; boxes grazing a corner at t = 0 and beyond, around
//! the origin, along the ray, inverted, with NaN and infinite bounds; starts and ends from NaN to
//! infinity; every subset of valid lanes. Its own generator, so the cases never move with the
//! engine's random streams.

use integra_kernel::math::{Aabb, Vec3};

pub struct Cases(u64);

pub struct Case {
    pub origin: Vec3,
    pub dir: Vec3,
    pub start: f32,
    pub end: f32,
    pub boxes: [Aabb; 4],
    pub valid: u8,
}

const SPECIAL: [f32; 14] = [
    0.0,
    -0.0,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NAN,
    f32::MAX,
    -f32::MAX,
    f32::MIN_POSITIVE,
    1e-45,
    -1e-45,
    1e-30,
    -1e-30,
    1e30,
    -1e30,
];
const STARTS: [f32; 10] = [0.0, 0.0, 1e-3, 0.1, -1.0, -0.0, f32::NAN, 1e-40, 5.0, f32::NEG_INFINITY];
const ENDS: [f32; 11] = [f32::INFINITY, 100.0, 4.0, 1.0, 0.0, -0.0, f32::NAN, -1.0, 1e-40, 1e38, f32::MAX];

impl Cases {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn word(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 32) as u32
    }

    fn below(&mut self, n: usize) -> usize {
        self.word() as usize % n
    }

    fn unit(&mut self) -> f32 {
        (self.word() >> 8) as f32 / (1u32 << 24) as f32
    }

    fn coordinate(&mut self, kind: usize) -> f32 {
        match kind {
            0 => -10.0 + 20.0 * self.unit(),
            // Any finite float, every exponent, subnormals included.
            1 => f32::from_bits(self.word() & 0xfeff_ffff),
            2 if self.below(8) == 0 => SPECIAL[self.below(SPECIAL.len())],
            2 => -10.0 + 20.0 * self.unit(),
            _ => -1e6 + 2e6 * self.unit(),
        }
    }

    fn vec(&mut self, kind: usize) -> Vec3 {
        Vec3::new(self.coordinate(kind), self.coordinate(kind), self.coordinate(kind))
    }

    pub fn next(&mut self) -> Case {
        let kind = self.below(4);
        let mut origin = self.vec(kind);
        let mut dir = self.vec(kind);
        let axis = self.below(3);
        match self.below(8) {
            0 => dir.set_axis(axis, if self.below(2) == 0 { 0.0 } else { -0.0 }),
            1 => {
                dir.set_axis(axis, 0.0);
                dir.set_axis((axis + 1) % 3, -0.0);
            }
            2 if self.below(4) == 0 => dir = Vec3::ZERO,
            2 => dir.set_axis(axis, f32::NAN),
            3 => origin.set_axis(axis, SPECIAL[self.below(SPECIAL.len())]),
            _ => {}
        }
        let start = STARTS[self.below(STARTS.len())];
        let end = ENDS[self.below(ENDS.len())];
        let boxes = std::array::from_fn(|_| match self.below(10) {
            // Grazing: a corner on the ray at t = 0, 1, a random distance, 1e-3 or 100.
            0 | 1 => {
                let t = [0.0, 1.0, 10.0 * self.unit(), 1e-3, 100.0][self.below(5)];
                let p = origin + dir * t;
                let e = Vec3::new(2.0 * self.unit(), 2.0 * self.unit(), 2.0 * self.unit());
                let (mut min, mut max) = (p, p + e);
                for a in 0..3 {
                    if self.below(2) == 0 {
                        min.set_axis(a, p.axis(a) - e.axis(a));
                        max.set_axis(a, p.axis(a));
                    }
                }
                Aabb { min, max }
            }
            // Around the origin.
            2 => Aabb { min: origin - Vec3::ONE * 3.0 * self.unit(), max: origin + Vec3::ONE * 3.0 * self.unit() },
            // Along the ray, on it or beside it.
            3..=5 => {
                let side = [0.0, 0.1, 1.0][self.below(3)];
                let along = -5.0 + 125.0 * self.unit();
                let c = origin + dir * along + self.vec(0) * side;
                Aabb::from_center(c, Vec3::ONE * 2.0 * self.unit())
            }
            // Inverted, NaN or infinite bounds.
            6 => Aabb { min: self.vec(2), max: self.vec(2) },
            _ => {
                let (a, b) = (self.vec(kind), self.vec(kind));
                Aabb { min: a.min(b), max: a.max(b) }
            }
        });
        Case { origin, dir, start, end, boxes, valid: self.below(16) as u8 }
    }
}

/// Production's packet (every subset of valid lanes) and single box against the frozen previous
/// packet on `count` cases, panicking at the first lane that differs. Returns the lanes compared,
/// their hits, and the rays with a parallel axis and with a component or origin not finite.
pub fn identity(count: usize) -> [usize; 4] {
    use super::{previous, production};
    let mut cases = Cases::new(0x5eed);
    let mut tally = [0; 4];
    for k in 0..count {
        let Case { origin, dir, start, end, boxes, valid } = cases.next();
        let expected = previous::Slabs::new(origin, dir, start, end).mask(&previous::Bounds4::new(boxes));
        let ray = production::Slabs::new(origin, dir, start, end);
        let one = production::Ray::new(origin, dir, start, end);
        let packet = production::Bounds4::new(boxes);
        assert_eq!(ray.mask(&packet, 15), expected, "case {k}: {origin:?} {dir:?} {start}..{end} {boxes:?}");
        assert_eq!(ray.mask(&packet, valid), expected & valid, "case {k}: lanes {valid:#06b}");
        for (lane, b) in boxes.iter().enumerate() {
            assert_eq!(ray.crosses(b), expected & (1 << lane) != 0, "case {k}: one box {b:?}");
            assert_eq!(one.crosses(b), expected & (1 << lane) != 0, "case {k}: one box alone {b:?}");
        }
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        tally[0] += 4;
        tally[1] += expected.count_ones() as usize;
        tally[2] += (dir.x == 0.0 || dir.y == 0.0 || dir.z == 0.0) as usize;
        tally[3] += !(finite(origin) && finite(dir)) as usize;
    }
    tally
}
