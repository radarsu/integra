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
//! A list ([`Frustum::cull_spheres`]) is tested four spheres a packet, one sphere a lane, against
//! each plane's coefficients kept broadcast to four lanes: an aligned row each, read as an operand,
//! where a broadcast from the packed planes took a load and a shuffle per coefficient and packet.
//! Benchmarks and the rejected schedules: `bench/src/bin/frustum_sphere.rs`.

/// Lists from this many spheres are tested four at a time ([`Frustum::intersects_spheres4`]);
/// shorter ones, sphere by sphere ([`Frustum::intersects_sphere`]). Packets lead from four
/// spheres on every distribution: `bench/frustum_sphere`.
const PACKETS_FROM: usize = 4;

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
    /// set exactly when sphere i intersects. Transposes the four loads in registers (no SoA
    /// scratch or allocation) and multiplies them by the broadcast coefficient rows, read as
    /// operands. Once no sphere is left inside the first plane, or the first two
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

    /// Call `mark(&mut out[i], visible)` for each of `spheres` ([x, y, z, radius]; `out` holds a
    /// slot for each) with [`Self::intersects_sphere`]'s decision. From [`PACKETS_FROM`] spheres
    /// the list is tested four at a time; a last sphere left over is tested alone, two or three in
    /// a last packet overlapping the one before it, so the spheres they share are marked a second
    /// time with the same decision: `mark` sets a bit or a flag. Shorter lists are tested sphere
    /// by sphere. Inlined into its caller's loop over lists.
    #[inline(always)]
    pub fn cull_spheres<T>(&self, spheres: &[[f32; 4]], out: &mut [T], mark: impl Fn(&mut T, bool)) {
        let n = spheres.len().min(out.len());
        if n < PACKETS_FROM {
            for (s, o) in spheres.iter().zip(out) {
                mark(o, self.intersects_sphere([s[0], s[1], s[2]], s[3]));
            }
            return;
        }
        let spread = |visible: u8, marks: &mut [T; 4]| {
            for (i, o) in marks.iter_mut().enumerate() {
                mark(o, visible >> i & 1 != 0);
            }
        };
        let (packets, _) = spheres[..n].as_chunks::<4>();
        let (marks, _) = out[..n].as_chunks_mut::<4>();
        for (s, m) in packets.iter().zip(marks) {
            spread(self.intersects_spheres4(s), m);
        }
        match n % 4 {
            0 => {}
            1 => {
                let s = &spheres[n - 1];
                mark(&mut out[n - 1], self.intersects_sphere([s[0], s[1], s[2]], s[3]));
            }
            _ => {
                let last: &[[f32; 4]; 4] = spheres[n - 4..n].try_into().unwrap();
                spread(self.intersects_spheres4(last), (&mut out[n - 4..n]).try_into().unwrap());
            }
        }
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
            let p = |c: usize| lanes(frustum.broadcast[i][c]);
            let d =
                _mm_add_ps(_mm_add_ps(_mm_add_ps(_mm_mul_ps(x, p(0)), _mm_mul_ps(y, p(1))), _mm_mul_ps(z, p(2))), p(3));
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
        let p = |c: usize| lanes(frustum.broadcast[i][c]);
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
    fn lists_mark_each_sphere_once_with_its_own_decision() {
        // cull_spheres: sphere by sphere below four, then packets, a last sphere left over alone
        // and two or three in a last packet overlapping the one before. Every length from 0 to 70
        // (each packet boundary), started at many places in a pool of ordinary, tangent,
        // arbitrary-bit and non-finite spheres, under a camera frustum and arbitrary-bit planes:
        // each sphere marked with the single-sphere decision, once, or twice with the same
        // decision where the last packet overlaps.
        let mut seed = 0x51ed_270bu32;
        let mut bits = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let camera = [
            [0.8, 0.0, -0.6, 0.0],
            [-0.8, 0.0, -0.6, 0.0],
            [0.0, 0.8, -0.6, 0.0],
            [0.0, -0.8, -0.6, 0.0],
            [0.0, 0.0, -1.0, -0.1],
            [0.0, 0.0, 1.0, 1000.0],
        ];
        let arbitrary: [[f32; 4]; 6] = std::array::from_fn(|_| std::array::from_fn(|_| f32::from_bits(bits())));
        let mut pool: Vec<[f32; 4]> = (0..600)
            .map(|k| {
                let u = |b: u32| (b >> 8) as f32 / 16_777_216.0 * 2.0 - 1.0;
                match k % 4 {
                    0 => std::array::from_fn(|_| f32::from_bits(bits())),
                    1 => [u(bits()) * 120.0, u(bits()) * 120.0, u(bits()) * 120.0, (u(bits()) + 1.0) * 4.0],
                    2 => [200.0 + u(bits()) * 10.0, u(bits()) * 10.0, -100.0, 1.0],
                    _ => [u(bits()) * 10.0, u(bits()) * 10.0, 100.0, 1.0],
                }
            })
            .collect();
        pool.extend([
            [0.0, 0.0, -0.1, 0.0],
            [0.0, 0.0, -1000.0, 0.0],
            [0.0, 0.0, 0.5, 0.4],
            [f32::NAN, 0.0, -5.0, 1.0],
            [0.0, 0.0, -5.0, f32::NAN],
            [f32::INFINITY, 0.0, -5.0, 1.0],
            [0.0, 0.0, -5.0, f32::INFINITY],
            [0.0, 0.0, -5.0, f32::NEG_INFINITY],
            [-0.0, -0.0, -0.0, -0.0],
        ]);
        for planes in [camera, arbitrary] {
            let frustum = Frustum::new(planes);
            for len in 0..=70 {
                for start in (0..pool.len() - len).step_by(13) {
                    let list = &pool[start..start + len];
                    let mut out = vec![(0u32, false); len];
                    frustum.cull_spheres(list, &mut out, |o, seen| {
                        assert!(o.0 == 0 || o.1 == seen, "a second mark with another decision");
                        *o = (o.0 + 1, seen);
                    });
                    let overlap = if len >= 4 && len % 4 > 1 { len - 4..len / 4 * 4 } else { 0..0 };
                    for (i, (s, o)) in list.iter().zip(&out).enumerate() {
                        let marks = 1 + u32::from(overlap.contains(&i));
                        assert_eq!(
                            *o,
                            (marks, frustum.intersects_sphere([s[0], s[1], s[2]], s[3])),
                            "{len} from {start}: {s:?}"
                        );
                        assert_eq!(o.1, scalar(&planes, [s[0], s[1], s[2]], s[3]));
                    }
                }
            }
        }
    }
}
