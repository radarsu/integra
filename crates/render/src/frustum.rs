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
//! A list is tested four spheres a packet ([`Spheres`]), one sphere a lane, against
//! each plane's coefficients kept broadcast to four lanes: an aligned row each, read as an operand,
//! where a broadcast from the packed planes took a load and a shuffle per coefficient and packet.
//! Benchmarks and the rejected schedules: `bench/src/bin/frustum_sphere.rs`.

// By its path: the benchmarks take this file in from where they are.
#[path = "frustum/four.rs"]
mod four;

pub(crate) use four::Four;

/// Four world-space spheres as a packet is tested, one a lane: x, y, z and radius.
#[derive(Clone, Copy)]
pub struct Spheres(pub(crate) [Four; 4]);

impl Spheres {
    /// Of four [x, y, z, radius].
    #[inline(always)]
    pub fn of(rows: [[f32; 4]; 4]) -> Spheres {
        Spheres(Four::columns(rows.map(Four::of)))
    }
}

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
    /// Per plane, its negated x coefficient, y, z and offset, each in all four lanes: what a
    /// packet of four spheres multiplies its lanes by.
    broadcast: [[[f32; 4]; 4]; 6],
    /// The planes that bound anything (a bit each): those with a normal.
    bounding: u8,
}

impl Frustum {
    pub fn new(planes: [[f32; 4]; 6]) -> Self {
        Self {
            negated: std::array::from_fn(|packet| {
                std::array::from_fn(|component| {
                    std::array::from_fn(|lane| -planes[[[0, 1, 2, 3], [4, 5, 4, 5]][packet][lane]][component])
                })
            }),
            broadcast: planes.map(|plane| plane.map(|c| [-c; 4])),
            bounding: (0..6).fold(0, |bits, i| bits | u8::from(planes[i][..3] != [0.0; 3]) << i),
        }
    }

    /// The original six planes (a, b, c, d), inside where a·x + b·y + c·z + d ≥ 0.
    pub fn planes(&self) -> [[f32; 4]; 6] {
        std::array::from_fn(|i| std::array::from_fn(|component| -self.negated[i / 4][component][i % 4]))
    }

    /// How far four centres are behind plane `i` (their distances to it, negated).
    #[inline(always)]
    fn behind(&self, i: usize, &Spheres([x, y, z, _]): &Spheres) -> Four {
        let [a, b, c, d] = self.broadcast[i].map(Four::of);
        x.times(a).plus(y.times(b)).plus(z.times(c)).plus(d)
    }

    /// Whether a sphere reaches inside each of the four planes of packet `at`.
    #[inline(always)]
    fn packet(&self, at: usize, c: [f32; 3], r: f32) -> bool {
        let [x, y, z, d] = self.negated[at].map(Four::of);
        let [cx, cy, cz] = c.map(Four::splat);
        x.times(cx).plus(y.times(cy)).plus(z.times(cz)).plus(d).at_most(Four::splat(r)).bits() == 15
    }

    /// Test four world-space spheres [x, y, z, radius] together. Bit i of the returned mask is
    /// set exactly when sphere i intersects. Transposes the four loads in registers (no SoA
    /// scratch or allocation).
    #[inline]
    pub fn intersects_spheres4(&self, spheres: &[[f32; 4]; 4]) -> u8 {
        self.sees4(&Spheres::of(*spheres)) as u8
    }

    /// [`Self::intersects_spheres4`] of a packet: its lanes multiplied by the broadcast
    /// coefficient rows, read as operands. Once no sphere is left inside the first plane, or the
    /// first two (left and right: what rejects off-screen and behind-camera spheres), it skips
    /// the rest.
    #[inline(always)]
    pub(crate) fn sees4(&self, s: &Spheres) -> u32 {
        let within = |i| self.behind(i, s).at_most(s.0[3]);
        let mut seen = within(0);
        if seen.bits() == 0 {
            return 0;
        }
        seen = seen.and(within(1));
        if seen.bits() == 0 {
            return 0;
        }
        for i in 2..6 {
            seen = seen.and(within(i));
        }
        seen.bits()
    }

    /// Whether a sphere reaches inside every plane. Tangency is visible; an unordered
    /// comparison (NaN in the sphere or a plane) rejects, just as the scalar ordered ≥ test.
    /// Multiplication/addition order is unchanged, without fused multiply-add rounding.
    #[inline]
    pub fn intersects_sphere(&self, center: [f32; 3], radius: f32) -> bool {
        self.packet(0, center, radius) && self.packet(1, center, radius)
    }

    /// Where four spheres that each hold others lie: a bit for each that is wholly outside a
    /// plane, and a byte for each of the planes it crosses (none of either: it is wholly inside,
    /// and so is all it holds). A plane without a normal bounds nothing.
    #[inline]
    pub(crate) fn holders4(&self, spheres: &[[f32; 4]; 4]) -> (u32, u32) {
        let s = Spheres::of(*spheres);
        let radius = s.0[3];
        let inward = radius.times(Four::splat(-1.0));
        let (mut outside, mut crossed) = (0, 0);
        let mut planes = self.bounding;
        while planes != 0 && outside != 15 {
            let i = planes.trailing_zeros();
            planes &= planes - 1;
            let behind = self.behind(i as usize, &s);
            outside |= radius.under(behind).bits();
            // Lane k's bit to byte k.
            crossed |= (inward.under(behind).bits() * 0x0020_4081 & 0x0101_0101) << i;
        }
        (outside, crossed)
    }

    /// Which of `spheres` (at most 32) reach inside every one of `planes` (a bit each), a bit
    /// each.
    #[inline]
    pub(crate) fn inside(&self, spheres: &[[f32; 4]], planes: u8) -> u32 {
        in_fours(spheres, |s| {
            let mut seen = Four::splat(0.0).at_most(Four::splat(0.0));
            let mut left = planes;
            while left != 0 {
                seen = seen.and(self.behind(left.trailing_zeros() as usize, s).at_most(s.0[3]));
                left &= left - 1;
            }
            seen.bits()
        })
    }
}

/// What `tell` says of each of `spheres` (at most 32) in fours, a bit each.
#[inline(always)]
pub(crate) fn in_fours(spheres: &[[f32; 4]], tell: impl Fn(&Spheres) -> u32) -> u32 {
    let (fours, rest) = spheres.as_chunks::<4>();
    let told = fours.iter().enumerate().fold(0, |told, (k, four)| told | tell(&Spheres::of(*four)) << (4 * k));
    match padded(rest) {
        Some(four) => told | (tell(&Spheres::of(four.map(|s| *s))) & ((1 << rest.len()) - 1)) << (4 * fours.len()),
        None => told,
    }
}

/// The one to three items left over from a list told four at a time, as a packet of four: the last
/// again in the lanes to spare, whose answers are none.
pub(crate) fn padded<T>(rest: &[T]) -> Option<[&T; 4]> {
    let last = rest.last()?;
    Some(std::array::from_fn(|k| rest.get(k).unwrap_or(last)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar(planes: &[[f32; 4]; 6], c: [f32; 3], r: f32) -> bool {
        planes.iter().all(|p| p[0] * c[0] + p[1] * c[1] + p[2] * c[2] + p[3] >= -r)
    }

    #[test]
    fn preserves_planes_and_exact_decisions_including_float_exceptions() {
        let mut seed = 0x97ab_18e1u32;
        let mut bits = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        // Arbitrary bits exercise subnormals, huge coordinates, infinite intermediate products
        // and NaNs, as well as ordinary values. No normalization/reassociation is permitted.
        for _ in 0..100_000 {
            let planes = std::array::from_fn(|_| std::array::from_fn(|_| f32::from_bits(bits())));
            let frustum = Frustum::new(planes);
            assert_eq!(frustum.planes().map(|p| p.map(f32::to_bits)), planes.map(|p| p.map(f32::to_bits)));
            let c = std::array::from_fn(|_| f32::from_bits(bits()));
            let r = f32::from_bits(bits());
            assert_eq!(frustum.intersects_sphere(c, r), scalar(&planes, c, r));
        }
    }

    #[test]
    fn ordinary_spheres_cover_every_rejection_mask() {
        let planes = [
            [0.8, 0.0, -0.6, 0.0],
            [-0.8, 0.0, -0.6, 0.0],
            [0.0, 0.8, -0.6, 0.0],
            [0.0, -0.8, -0.6, 0.0],
            [0.0, 0.0, -1.0, -0.1],
            [0.0, 0.0, 1.0, 1000.0],
        ];
        let frustum = Frustum::new(planes);
        let mut seed = 47u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16777216.0
        };
        let mut visible = 0;
        for _ in 0..100_000 {
            let c = std::array::from_fn(|_| (next() - 0.5) * 2400.0);
            let r = next() * 50.0;
            let expected = scalar(&planes, c, r);
            assert_eq!(frustum.intersects_sphere(c, r), expected);
            visible += u32::from(expected);
        }
        assert!(visible > 1000 && visible < 99_000);
        // With zero normals, offsets encode all 64 possible plane rejection masks exactly.
        for mask in 0..64 {
            let p = std::array::from_fn(|i| [0.0, 0.0, 0.0, if mask >> i & 1 == 0 { 1.0 } else { -1.0 }]);
            assert_eq!(Frustum::new(p).intersects_sphere([0.0; 3], 0.0), mask == 0);
        }
        for i in 0..6 {
            let mut p = [[0.0, 0.0, 0.0, 1.0]; 6];
            p[i][3] = f32::NAN;
            assert!(!Frustum::new(p).intersects_sphere([0.0; 3], 1.0));
        }
    }

    #[test]
    fn sphere_packets_preserve_lane_order_and_scalar_float_decisions() {
        let mut seed = 83u32;
        let mut bits = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for k in 0..100_000 {
            let planes = std::array::from_fn(|_| {
                std::array::from_fn(|_| {
                    let b = bits();
                    if k < 50_000 { f32::from_bits(b) } else { (b >> 8) as f32 / 16777216.0 - 0.5 }
                })
            });
            let spheres = std::array::from_fn(|_| {
                std::array::from_fn(|_| {
                    let b = bits();
                    if k < 50_000 { f32::from_bits(b) } else { (b >> 8) as f32 / 16777216.0 - 0.5 }
                })
            });
            let expected = spheres.iter().enumerate().fold(0, |mask, (i, s): (_, &[f32; 4])| {
                mask | (u8::from(scalar(&planes, [s[0], s[1], s[2]], s[3])) << i)
            });
            assert_eq!(Frustum::new(planes).intersects_spheres4(&spheres), expected);
        }
        let f = Frustum::new([[0.0, 0.0, -1.0, 0.0]; 6]);
        for expected in 0..16 {
            let spheres = std::array::from_fn(|i| [0.0, 0.0, if expected >> i & 1 == 0 { 2.0 } else { -2.0 }, 1.0]);
            assert_eq!(f.intersects_spheres4(&spheres), expected);
        }
        let f = Frustum::new([[1.0, 0.0, 0.0, 0.0]; 6]);
        assert_eq!(
            f.intersects_spheres4(&[
                [-1.0, 0.0, 0.0, 1.0],
                [-f32::from_bits(1.0f32.to_bits() + 1), 0.0, 0.0, 1.0],
                [f32::NAN, 0.0, 0.0, 1.0],
                [0.0, 0.0, 0.0, 0.0],
            ]),
            0b1001
        );
    }

    #[test]
    fn every_rejecting_plane_in_every_lane_matches_scalar() {
        // An axis box: planes 2k and 2k+1 bound axis k from below and above. A sphere of radius
        // 0.5 at -1, 0 or 1 on an axis fails the lower plane, neither or the upper one, so the 27
        // centres reach every subset of planes a convex box can reject, and the 27^4 packets every
        // combination across lanes: each early exit, taken and not, in every lane position.
        let planes = [
            [1.0, 0.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
        ];
        let frustum = Frustum::new(planes);
        let centre = |k: usize| [0, 1, 2].map(|axis| [-1.0, 0.0, 1.0][k / 3usize.pow(axis as u32) % 3]);
        let sphere = |k: usize| {
            let c = centre(k);
            [c[0], c[1], c[2], 0.5]
        };
        for k in 0..27 {
            let c = centre(k);
            assert_eq!(frustum.intersects_sphere(c, 0.5), scalar(&planes, c, 0.5));
            assert_eq!(frustum.intersects_sphere(c, 0.5), c == [0.0; 3]);
        }
        for k in 0..27usize.pow(4) {
            let spheres: [[f32; 4]; 4] = std::array::from_fn(|lane| sphere(k / 27usize.pow(lane as u32) % 27));
            let expected = spheres
                .iter()
                .enumerate()
                .fold(0, |mask, (i, s)| mask | (u8::from(scalar(&planes, [s[0], s[1], s[2]], s[3])) << i));
            assert_eq!(frustum.intersects_spheres4(&spheres), expected, "{spheres:?}");
        }
    }

    #[test]
    fn tangency_each_plane_and_disabled_planes_match_scalar() {
        let planes = [
            [1.0, 0.0, 0.0, 1.0],
            [-1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, -1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, -1.0, 1.0],
        ];
        let frustum = Frustum::new(planes);
        for axis in 0..3 {
            for sign in [-1.0, 1.0] {
                for at in [f32::from_bits(2.0f32.to_bits() - 1), 2.0, f32::from_bits(2.0f32.to_bits() + 1)] {
                    let mut c = [0.0; 3];
                    c[axis] = sign * at;
                    assert_eq!(frustum.intersects_sphere(c, 1.0), at <= 2.0);
                    let s = [c[0], c[1], c[2], 1.0];
                    assert_eq!(frustum.intersects_spheres4(&[s; 4]), if at <= 2.0 { 15 } else { 0 });
                }
            }
        }
        for disabled in 0..6 {
            let mut p = planes;
            p[disabled] = [0.0; 4];
            let f = Frustum::new(p);
            for c in [[0.0; 3], [3.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 3.0], [f32::NAN; 3]] {
                assert_eq!(f.intersects_sphere(c, 1.0), scalar(&p, c, 1.0));
            }
        }
    }

    #[test]
    fn holders_and_what_they_hold_are_told_as_one_by_one() {
        // Clusters four at a time against every plane, and the members of one that crosses some of
        // them against those alone: ordinary boxes and arbitrary bits, some planes without a normal.
        let mut seed = 0x2f0a_91c3u32;
        let mut bits = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for k in 0..40_000 {
            let mut number = || {
                let b = bits();
                if k % 2 == 0 { f32::from_bits(b) } else { (b >> 8) as f32 / 16777216.0 * 2.0 - 1.0 }
            };
            let mut planes: [[f32; 4]; 6] = std::array::from_fn(|_| std::array::from_fn(|_| number()));
            let mut spheres: [[f32; 4]; 32] = std::array::from_fn(|_| std::array::from_fn(|_| number()));
            planes[k % 6] = [0.0, 0.0, 0.0, [0.0, 1.0, -1.0][k % 3]];
            if k % 2 == 1 {
                spheres.iter_mut().for_each(|s| s[3] = s[3].abs() * 0.5);
            }
            let frustum = Frustum::new(planes);
            let away = |p: &[f32; 4], s: &[f32; 4]| p[0] * s[0] + p[1] * s[1] + p[2] * s[2] + p[3];
            let (outside, crossed) = frustum.holders4(spheres.first_chunk().unwrap());
            for (lane, s) in spheres[..4].iter().enumerate() {
                let bounding = || planes.iter().enumerate().filter(|(_, p)| p[..3] != [0.0; 3]);
                let out = bounding().any(|(_, p)| away(p, s) < -s[3]);
                assert_eq!(outside >> lane & 1 == 1, out);
                if !out {
                    let crosses = bounding().fold(0, |bits, (i, p)| bits | u32::from(away(p, s) < s[3]) << i);
                    assert_eq!(crossed >> (8 * lane) & 0xff, crosses);
                }
            }
            let (n, asked) = (k % 33, (k * 7 % 64) as u8);
            let expected = spheres[..n].iter().enumerate().fold(0u32, |bits, (i, s)| {
                let inside = planes.iter().enumerate().all(|(p, plane)| asked >> p & 1 == 0 || away(plane, s) >= -s[3]);
                bits | u32::from(inside) << i
            });
            assert_eq!(frustum.inside(&spheres[..n], asked), expected, "{n} spheres, planes {asked:06b}");
        }
    }
}
