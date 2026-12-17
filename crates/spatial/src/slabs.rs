use integra_kernel::math::{Aabb, Vec3};

/// Conservative forward-ray bounds for BVH traversal. The exact leaf test owns the hit.
/// Ray bounds are padded once; each SIMD lane tests one of four child boxes.
/// Ize, Robust BVH Ray Traversal (2013, corrected 2015):
/// https://jcgt.org/published/0002/02/02/
///
/// A [`Ray`] (what one box needs) with the packet's per-axis broadcasts after it, so a packet
/// loads each as a memory operand. Every field is written by one store of its full width, so a
/// load right after setup forwards.
#[repr(C, align(64))]
pub(super) struct Slabs {
    ray: Ray,
    /// The ray's start and end bounds in all four lanes.
    start: Quad,
    end: Quad,
    /// Per axis, the origin coordinate and the inverse direction in all four lanes.
    origin4: [Quad; 3],
    inv4: [Quad; 3],
}

/// The node test for one box at a time ([`Ray::crosses`]), in one cache line: set up with one
/// packed reciprocal and a branch-free classification, without the packet's lane broadcasts
/// (Bevy's `RayCast3d::new`, the reciprocal alone, held to this contract). Each of its four
/// 16-byte rows is written by one vector store, so whatever width a load right after setup
/// takes inside a row, it forwards; each bound a box is compared with leads its row.
#[repr(C, align(64))]
pub(super) struct Ray {
    /// The origin and the inverse direction as (x, y, z, ·): lane 3 is a still axis at 0, which no
    /// reduction reads. The inverse is NaN in every lane when a moving axis's inverse is not normal
    /// or the origin is not finite: every distance is then NaN, so every box retries (a ray with no
    /// direction gets infinite distances alike). Every box takes the exact test on those rays.
    origin: Quad,
    inv: Quad,
    upper: Upper,
    lower: Lower,
}

/// A box's near distance may be at most `end`: the largest float below the padded end. Then the
/// interval as asked (for the exact test) and the axes the ray runs parallel to (bits).
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Upper {
    end: f32,
    interval: [f32; 2],
    parallel: u8,
    rest: [u8; 3],
}

/// A box's far distance must exceed `start`: the padded start, or zero below it. Then the
/// direction as given, for the exact test.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Lower {
    start: f32,
    dir: Vec3,
}

/// Four lanes, aligned for one vector load or store.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Quad([f32; 4]);

// Larger than the accumulated rounding of subtraction, reciprocal, padding and multiplication.
const SLACK: f32 = 1e-5;
const FAR_PAD: f32 = (1.0 + SLACK) / (1.0 - SLACK);

impl Slabs {
    pub(super) fn new(from: Vec3, dir: Vec3, start: f32, end: f32) -> Self {
        let ray = Ray::new(from, dir, start, end);
        let lanes = |v: f32| Quad([v; 4]);
        Self {
            start: lanes(ray.lower.start),
            end: lanes(ray.upper.end),
            origin4: [lanes(ray.origin.0[0]), lanes(ray.origin.0[1]), lanes(ray.origin.0[2])],
            inv4: [lanes(ray.inv.0[0]), lanes(ray.inv.0[1]), lanes(ray.inv.0[2])],
            ray,
        }
    }

    /// The `valid` lanes of `boxes` the ray may cross.
    #[inline]
    pub(super) fn mask(&self, boxes: &Bounds4, valid: u8) -> u8 {
        let (hit, special) =
            if self.ray.upper.parallel == 0 { packet::<false>(boxes, self) } else { packet::<true>(boxes, self) };
        // A relative bound does not cover underflow/overflow or a contact at t=0. Retry only
        // those lanes with the exact leaf arithmetic (every lane, on a ray that takes every box
        // to the exact test). Ordinary packets take no scalar path.
        let retry = special & valid;
        if retry == 0 { hit & valid } else { self.retry(boxes, hit & valid, retry) }
    }

    /// One box: the decision a lane of [`Slabs::mask`] holding `b` gets ([`Ray::crosses`]).
    #[inline]
    pub(super) fn crosses(&self, b: &Aabb) -> bool {
        self.ray.crosses(b)
    }

    /// Whether a leaf's box hulls are worth [`Slabs::crosses`] before their exact tests: the ray
    /// runs along no axis (along one, the line's own box culls as well), takes no box straight to
    /// the exact test (its inverse is not NaN), and the target has the one-box kernel in SSE2. In
    /// WASM, V8's NaN-keeping minimum and maximum make the box test cost about what it saves.
    #[inline]
    pub(super) fn screens(&self) -> bool {
        cfg!(target_arch = "x86_64") && self.ray.upper.parallel == 0 && !self.ray.inv.0[0].is_nan()
    }

    #[cold]
    #[inline(never)]
    fn retry(&self, boxes: &Bounds4, mut hit: u8, mut lanes: u8) -> u8 {
        while lanes != 0 {
            let lane = lanes.trailing_zeros() as usize;
            lanes &= lanes - 1;
            hit = (hit & !(1 << lane)) | ((self.ray.exact_cross(&boxes.at(lane)) as u8) << lane);
        }
        hit
    }

    #[cfg(test)]
    fn may_cross(&self, b: &Aabb) -> bool {
        self.mask(&Bounds4::new([*b; 4]), 1) != 0
    }
}

impl Ray {
    pub(super) fn new(from: Vec3, dir: Vec3, start: f32, end: f32) -> Self {
        // Only positive distances can bound a forward intersection. Move the ray's interval
        // outward once; move the box's far bound after reducing all three axes. A box that is
        // not retried has normal near and far distances, so `far >= 0 && far > start` is
        // `far > start` with a negative start raised to zero; and `near < end` is
        // `near <= end.next_down()`, so one minimum takes both of a near distance's upper bounds.
        let low = if start > 0.0 {
            start * (1.0 - SLACK)
        } else if start < 0.0 {
            0.0
        } else {
            start
        };
        let high = (if end > 0.0 { end * (1.0 + SLACK) } else { end }).next_down();
        prepare(from, dir, [low, high, start, end])
    }

    /// One box: the decision a lane of [`Slabs::mask`] holding `b` gets, at a fraction of a
    /// packet's cost.
    #[inline]
    pub(super) fn crosses(&self, b: &Aabb) -> bool {
        let (hit, special) = if self.upper.parallel == 0 { single::<false>(b, self) } else { single::<true>(b, self) };
        // A lane the packet retries (every box of a ray that takes them all to the exact test):
        // the packet decides it by the exact interval.
        if special { self.exact_cross(b) } else { hit }
    }

    fn exact_cross(&self, b: &Aabb) -> bool {
        let [x, y, z, _] = self.origin.0;
        let [start, end] = self.upper.interval;
        exact_cross(b, Vec3::new(x, y, z), self.lower.dir, start, end)
    }
}

/// The exact leaf test on `(start, end)`: what a retried lane decides.
#[cold]
#[inline(never)]
fn exact_cross(b: &Aabb, from: Vec3, dir: Vec3, start: f32, end: f32) -> bool {
    b.ray(from, dir).is_some_and(|(enter, exit)| enter < end && exit > start)
}

/// The ray's four rows from one division for all three axes, as one vector, and a classification
/// in vectors: the parallel axes, and whether a moving axis's inverse is not normal or the origin
/// not finite (the inverse is then NaN). Each row leaves as one vector store.
#[cfg(target_arch = "x86_64")]
#[inline]
fn prepare(from: Vec3, dir: Vec3, [low, high, start, end]: [f32; 4]) -> Ray {
    use core::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64. Every row is 16 bytes, aligned for its store, and every
    // bit pattern is a valid row.
    unsafe {
        let row = |v: __m128| {
            let mut q = core::mem::MaybeUninit::<Quad>::uninit();
            _mm_store_ps(q.as_mut_ptr().cast(), v);
            q.assume_init()
        };
        let d = _mm_setr_ps(dir.x, dir.y, dir.z, 0.0);
        let o = _mm_setr_ps(from.x, from.y, from.z, 0.0);
        let inv = _mm_div_ps(_mm_set1_ps(1.0), d);
        let still = _mm_cmpeq_ps(d, _mm_setzero_ps());
        let finite = _mm_cmple_ps(_mm_and_ps(o, _mm_castsi128_ps(_mm_set1_epi32(0x7fff_ffff))), _mm_set1_ps(f32::MAX));
        let regular = _mm_and_si128(
            _mm_or_si128(_mm_castps_si128(still), normal(_mm_castps_si128(inv))),
            _mm_castps_si128(finite),
        );
        // Every lane set where every lane is (lane 3, a still axis at 0, always is), in vectors.
        let all = _mm_and_si128(regular, _mm_shuffle_epi32::<0b01_00_11_10>(regular));
        let all = _mm_and_si128(all, _mm_shuffle_epi32::<0b10_11_00_01>(all));
        let inv = _mm_or_ps(inv, _mm_castsi128_ps(_mm_xor_si128(all, _mm_set1_epi32(-1))));
        let parallel = _mm_movemask_ps(still) & 7;
        let upper = _mm_insert_epi16::<6>(_mm_castps_si128(_mm_setr_ps(high, start, end, 0.0)), parallel);
        let lower = _mm_move_ss(_mm_shuffle_ps::<0b10_01_00_00>(d, d), _mm_set_ss(low));
        let rows = [row(o), row(inv), row(_mm_castsi128_ps(upper)), row(lower)];
        core::mem::transmute::<[Quad; 4], Ray>(rows)
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn prepare(from: Vec3, dir: Vec3, [low, high, start, end]: [f32; 4]) -> Ray {
    use core::arch::wasm32::*;
    let row = |v: v128| {
        let mut q = core::mem::MaybeUninit::<Quad>::uninit();
        // SAFETY: a `Quad` holds 16 writable bytes; every bit pattern is one.
        unsafe {
            v128_store(q.as_mut_ptr().cast(), v);
            q.assume_init()
        }
    };
    let d = f32x4(dir.x, dir.y, dir.z, 0.0);
    let o = f32x4(from.x, from.y, from.z, 0.0);
    let inv = f32x4_div(f32x4_splat(1.0), d);
    let still = f32x4_eq(d, f32x4_splat(0.0));
    let finite = f32x4_le(f32x4_abs(o), f32x4_splat(f32::MAX));
    let regular = v128_and(v128_or(still, normal(inv)), finite);
    // Lane 3, a still axis at 0, is always regular.
    let inv = v128_or(inv, i32x4_splat(-(!i32x4_all_true(regular) as i32)));
    let parallel = i32x4_bitmask(still) & 7;
    let upper = i16x8_replace_lane::<6>(f32x4(high, start, end, 0.0), parallel as i16);
    let lower = f32x4_replace_lane::<0>(i32x4_shuffle::<0, 0, 1, 2>(d, d), low);
    // SAFETY: the rows are the ray's 64 bytes in order, and every bit pattern is a valid row.
    unsafe { core::mem::transmute::<[Quad; 4], Ray>([row(o), row(inv), row(upper), row(lower)]) }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn prepare(from: Vec3, dir: Vec3, [low, high, start, end]: [f32; 4]) -> Ray {
    let (o, d) = (from.into_array(), dir.into_array());
    let inv = d.map(|d| 1.0 / d);
    let irregular = (0..3).any(|a| d[a] != 0.0 && !inv[a].is_normal()) || !o.into_iter().all(f32::is_finite);
    let inv = if irregular { [f32::NAN; 4] } else { [inv[0], inv[1], inv[2], f32::INFINITY] };
    let parallel = (0..3).fold(0, |p, a| p | (((d[a] == 0.0) as u8) << a));
    Ray {
        origin: Quad([o[0], o[1], o[2], 0.0]),
        inv: Quad(inv),
        upper: Upper { end: high, interval: [start, end], parallel, rest: [0; 3] },
        lower: Lower { start: low, dir },
    }
}

/// Lanes whose float is normal (not zero, subnormal, infinite or NaN): the exponent, shifted
/// past the sign and offset so that 1..=254 is the signed range below 0x7e00_0000.
#[cfg(target_arch = "x86_64")]
#[inline]
fn normal(bits: core::arch::x86_64::__m128i) -> core::arch::x86_64::__m128i {
    use core::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64.
    unsafe {
        _mm_cmpgt_epi32(
            _mm_set1_epi32(0x7e00_0000),
            _mm_add_epi32(_mm_slli_epi32(bits, 1), _mm_set1_epi32(0x7f00_0000)),
        )
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn normal(bits: core::arch::wasm32::v128) -> core::arch::wasm32::v128 {
    use core::arch::wasm32::*;
    i32x4_lt(i32x4_add(i32x4_shl(bits, 1), i32x4_splat(0x7f00_0000)), i32x4_splat(0x7e00_0000))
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

    #[inline]
    pub(super) fn overlapping(&self, region: &Aabb) -> u8 {
        overlap_packet(self, region)
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn overlap_packet(b: &Bounds4, region: &Aabb) -> u8 {
    use core::arch::x86_64::*;
    // SAFETY: SSE is baseline on x86-64. Each unaligned load reads one complete four-float row.
    unsafe {
        let mut hit = _mm_castsi128_ps(_mm_set1_epi32(-1));
        for a in 0..3 {
            hit = _mm_and_ps(
                hit,
                _mm_and_ps(
                    _mm_cmplt_ps(_mm_loadu_ps(b.min[a].as_ptr()), _mm_set1_ps(region.max.axis(a))),
                    _mm_cmpgt_ps(_mm_loadu_ps(b.max[a].as_ptr()), _mm_set1_ps(region.min.axis(a))),
                ),
            );
        }
        _mm_movemask_ps(hit) as u8
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn overlap_packet(b: &Bounds4, region: &Aabb) -> u8 {
    use core::arch::wasm32::*;
    let mut hit = i32x4_splat(-1);
    for a in 0..3 {
        // SAFETY: SIMD128 is enabled and each row contains 16 readable bytes.
        let (lo, hi) = unsafe { (v128_load(b.min[a].as_ptr().cast()), v128_load(b.max[a].as_ptr().cast())) };
        hit = v128_and(
            hit,
            v128_and(f32x4_lt(lo, f32x4_splat(region.max.axis(a))), f32x4_gt(hi, f32x4_splat(region.min.axis(a)))),
        );
    }
    i32x4_bitmask(hit) as u8
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn overlap_packet(b: &Bounds4, region: &Aabb) -> u8 {
    (0..4).fold(0, |mask, lane| mask | ((b.at(lane).overlaps(region) as u8) << lane))
}

// No FMA or approximate reciprocal: the simulation uses the same basic IEEE operations on
// every target. These functions return the hit mask and the lanes requiring exact arithmetic:
// those whose near or far distance is not normal.
#[cfg(target_arch = "x86_64")]
#[inline]
fn packet<const PARALLEL: bool>(b: &Bounds4, s: &Slabs) -> (u8, u8) {
    use core::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64. Every row contains four readable floats; unaligned
    // loads are permitted, and `Quad` is aligned. No intrinsic uses an optional ISA.
    unsafe {
        let ray = |q: &Quad| _mm_load_ps(q.0.as_ptr());
        let slab = |a: usize| {
            let (o, r) = (ray(&s.origin4[a]), ray(&s.inv4[a]));
            let lo = _mm_mul_ps(_mm_sub_ps(_mm_loadu_ps(b.min[a].as_ptr()), o), r);
            let hi = _mm_mul_ps(_mm_sub_ps(_mm_loadu_ps(b.max[a].as_ptr()), o), r);
            (_mm_min_ps(lo, hi), _mm_max_ps(lo, hi))
        };
        let mut inside = _mm_castsi128_ps(_mm_set1_epi32(-1));
        let (mut near, mut far);
        if PARALLEL {
            near = _mm_set1_ps(f32::NEG_INFINITY);
            far = _mm_set1_ps(f32::INFINITY);
            for a in 0..3 {
                if s.ray.upper.parallel & (1 << a) != 0 {
                    let o = ray(&s.origin4[a]);
                    inside = _mm_and_ps(
                        inside,
                        _mm_and_ps(
                            _mm_cmpge_ps(o, _mm_loadu_ps(b.min[a].as_ptr())),
                            _mm_cmple_ps(o, _mm_loadu_ps(b.max[a].as_ptr())),
                        ),
                    );
                    continue;
                }
                let (n, f) = slab(a);
                near = _mm_max_ps(near, n);
                far = _mm_min_ps(far, f);
            }
        } else {
            // max(-inf, x) is x and min(+inf, x) is x, NaN included: start from the x slab.
            (near, far) = slab(0);
            for a in 1..3 {
                let (n, f) = slab(a);
                near = _mm_max_ps(near, n);
                far = _mm_min_ps(far, f);
            }
        }
        let regular = _mm_and_si128(normal(_mm_castps_si128(near)), normal(_mm_castps_si128(far)));
        let hit = _mm_and_ps(
            _mm_cmple_ps(near, _mm_min_ps(_mm_mul_ps(far, _mm_set1_ps(FAR_PAD)), ray(&s.end))),
            _mm_cmpgt_ps(far, ray(&s.start)),
        );
        (_mm_movemask_ps(_mm_and_ps(hit, inside)) as u8, (_mm_movemask_ps(_mm_castsi128_ps(regular)) ^ 15) as u8)
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn packet<const PARALLEL: bool>(b: &Bounds4, s: &Slabs) -> (u8, u8) {
    use core::arch::wasm32::*;
    // SAFETY: SIMD128 is enabled; `Quad` and each row hold 16 readable bytes.
    let load = |p: *const f32| unsafe { v128_load(p.cast()) };
    let ray = |q: &Quad| load(q.0.as_ptr());
    let slab = |a: usize| {
        let (o, r) = (ray(&s.origin4[a]), ray(&s.inv4[a]));
        let lo = f32x4_mul(f32x4_sub(load(b.min[a].as_ptr()), o), r);
        let hi = f32x4_mul(f32x4_sub(load(b.max[a].as_ptr()), o), r);
        (f32x4_min(lo, hi), f32x4_max(lo, hi))
    };
    let mut inside = i32x4_splat(-1);
    let (mut near, mut far);
    if PARALLEL {
        near = f32x4_splat(f32::NEG_INFINITY);
        far = f32x4_splat(f32::INFINITY);
        for a in 0..3 {
            if s.ray.upper.parallel & (1 << a) != 0 {
                let o = ray(&s.origin4[a]);
                inside = v128_and(
                    inside,
                    v128_and(f32x4_ge(o, load(b.min[a].as_ptr())), f32x4_le(o, load(b.max[a].as_ptr()))),
                );
                continue;
            }
            let (n, f) = slab(a);
            near = f32x4_max(near, n);
            far = f32x4_min(far, f);
        }
    } else {
        // max(-inf, x) is x and min(+inf, x) is x, NaN included: start from the x slab.
        (near, far) = slab(0);
        for a in 1..3 {
            let (n, f) = slab(a);
            near = f32x4_max(near, n);
            far = f32x4_min(far, f);
        }
    }
    let regular = v128_and(normal(near), normal(far));
    // `pmin(end, x)` is `minps(x, end)` as natively (`end` where either is NaN): V8 lowers
    // `f32x4.min`, which also orders signed zeros, to eight instructions and `pmin` to one.
    let hit = v128_and(
        f32x4_le(near, f32x4_pmin(ray(&s.end), f32x4_mul(far, f32x4_splat(FAR_PAD)))),
        f32x4_gt(far, ray(&s.start)),
    );
    (i32x4_bitmask(v128_and(hit, inside)) as u8, (i32x4_bitmask(regular) ^ 15) as u8)
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn packet<const PARALLEL: bool>(b: &Bounds4, s: &Slabs) -> (u8, u8) {
    scalar_packet::<PARALLEL>(b, &s.ray)
}

#[cfg(any(test, not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128")))))]
#[inline]
fn scalar_packet<const PARALLEL: bool>(b: &Bounds4, s: &Ray) -> (u8, u8) {
    let (mut hit, mut exceptional) = (0, 0);
    for lane in 0..4 {
        let (mut near, mut far, mut inside) = (f32::NEG_INFINITY, f32::INFINITY, true);
        for a in 0..3 {
            let o = s.origin.0[a];
            if PARALLEL && s.upper.parallel & (1 << a) != 0 {
                inside &= o >= b.min[a][lane] && o <= b.max[a][lane];
                continue;
            }
            let lo = (b.min[a][lane] - o) * s.inv.0[a];
            let hi = (b.max[a][lane] - o) * s.inv.0[a];
            near = near.max(lo.min(hi));
            far = far.min(lo.max(hi));
        }
        // The vector minimum: its second operand where either is NaN.
        let bound = far * FAR_PAD;
        let bound = if bound < s.upper.end { bound } else { s.upper.end };
        hit |= ((inside && near <= bound && far > s.lower.start) as u8) << lane;
        exceptional |= ((!near.is_normal() || !far.is_normal()) as u8) << lane;
    }
    (hit, exceptional)
}

/// The packet's arithmetic for one box, its axes in lanes: the hit and whether to retry it.
/// The reductions keep the packet's operand order, and a parallel axis enters them as the
/// packet's starting bound, so NaN, signed zeros and retried lanes come out alike.
#[cfg(target_arch = "x86_64")]
#[inline]
fn single<const PARALLEL: bool>(b: &Aabb, s: &Ray) -> (bool, bool) {
    use core::arch::x86_64::*;
    // SAFETY: SSE2 is baseline on x86-64. Both box loads read 16 bytes inside its 24, and
    // `Quad` is aligned.
    unsafe {
        let min = _mm_loadu_ps(&b.min.x);
        let max = _mm_loadu_ps(&b.min.z);
        let max = _mm_shuffle_ps(max, max, 0b01_11_10_01);
        let (o, r) = (_mm_load_ps(s.origin.0.as_ptr()), _mm_load_ps(s.inv.0.as_ptr()));
        let lo = _mm_mul_ps(_mm_sub_ps(min, o), r);
        let hi = _mm_mul_ps(_mm_sub_ps(max, o), r);
        let (mut n, mut f) = (_mm_min_ps(lo, hi), _mm_max_ps(lo, hi));
        let mut inside = true;
        if PARALLEL {
            // On a ray no box takes to the exact test, the axes whose inverse is infinite.
            let still =
                _mm_cmpeq_ps(_mm_and_ps(r, _mm_castsi128_ps(_mm_set1_epi32(0x7fff_ffff))), _mm_set1_ps(f32::INFINITY));
            let select = |bound: f32, v| _mm_or_ps(_mm_and_ps(still, _mm_set1_ps(bound)), _mm_andnot_ps(still, v));
            (n, f) = (select(f32::NEG_INFINITY, n), select(f32::INFINITY, f));
            let between = _mm_movemask_ps(_mm_and_ps(_mm_cmpge_ps(o, min), _mm_cmple_ps(o, max))) as u8;
            inside = between & s.upper.parallel == s.upper.parallel;
        }
        let (n, f) = (_mm_castps_si128(n), _mm_castps_si128(f));
        let (y, z) = (|v| _mm_castsi128_ps(_mm_shuffle_epi32(v, 1)), |v| _mm_castsi128_ps(_mm_shuffle_epi32(v, 2)));
        let near = _mm_max_ss(_mm_max_ss(_mm_castsi128_ps(n), y(n)), z(n));
        let far = _mm_min_ss(_mm_min_ss(_mm_castsi128_ps(f), y(f)), z(f));
        let bound = _mm_min_ss(_mm_mul_ss(far, _mm_set_ss(FAR_PAD)), _mm_load_ss(&s.upper.end));
        let hit = _mm_comile_ss(near, bound) & _mm_comigt_ss(far, _mm_load_ss(&s.lower.start)) != 0;
        let normal = |v: __m128| (_mm_cvtsi128_si32(_mm_castps_si128(v)) << 1).wrapping_add(0x7f00_0000) < 0x7e00_0000;
        (hit & inside, !(normal(near) & normal(far)))
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn single<const PARALLEL: bool>(b: &Aabb, s: &Ray) -> (bool, bool) {
    use core::arch::wasm32::*;
    // SAFETY: SIMD128 is enabled. Both box loads read 16 bytes inside its 24, and `Quad` holds
    // 16 readable bytes.
    let load = |p: *const f32| unsafe { v128_load(p.cast()) };
    let (min, max) = (load(&b.min.x), load(&b.min.z));
    let max = i32x4_shuffle::<1, 2, 3, 1>(max, max);
    let (o, r) = (load(s.origin.0.as_ptr()), load(s.inv.0.as_ptr()));
    let lo = f32x4_mul(f32x4_sub(min, o), r);
    let hi = f32x4_mul(f32x4_sub(max, o), r);
    let (mut n, mut f) = (f32x4_min(lo, hi), f32x4_max(lo, hi));
    let mut inside = true;
    if PARALLEL {
        // On a ray no box takes to the exact test, the axes whose inverse is infinite.
        let still = f32x4_eq(f32x4_abs(r), f32x4_splat(f32::INFINITY));
        n = v128_bitselect(f32x4_splat(f32::NEG_INFINITY), n, still);
        f = v128_bitselect(f32x4_splat(f32::INFINITY), f, still);
        let between = i32x4_bitmask(v128_and(f32x4_ge(o, min), f32x4_le(o, max))) as u8;
        inside = between & s.upper.parallel == s.upper.parallel;
    }
    let near = f32x4_max(f32x4_max(n, i32x4_shuffle::<1, 1, 1, 1>(n, n)), i32x4_shuffle::<2, 2, 2, 2>(n, n));
    let far = f32x4_min(f32x4_min(f, i32x4_shuffle::<1, 1, 1, 1>(f, f)), i32x4_shuffle::<2, 2, 2, 2>(f, f));
    let hit = v128_and(
        f32x4_le(near, f32x4_pmin(f32x4_splat(s.upper.end), f32x4_mul(far, f32x4_splat(FAR_PAD)))),
        f32x4_gt(far, f32x4_splat(s.lower.start)),
    );
    let regular = v128_and(normal(near), normal(far));
    (i32x4_bitmask(hit) & 1 != 0 && inside, i32x4_bitmask(regular) & 1 == 0)
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
#[inline]
fn single<const PARALLEL: bool>(b: &Aabb, s: &Ray) -> (bool, bool) {
    let (hit, special) = scalar_packet::<PARALLEL>(&Bounds4::new([*b; 4]), s);
    (hit & 1 != 0, special & 1 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use integra_kernel::Random;

    fn check(b: Aabb, origin: Vec3, dir: Vec3, start: f32, end: f32) {
        if b.ray(origin, dir).is_some_and(|(a, b)| a < end && b > start) {
            let ray = Slabs::new(origin, dir, start, end);
            assert!(ray.may_cross(&b), "culled a leaf hit: {b:?}, {origin:?}, {dir:?}, {start}..{end}");
            assert!(ray.crosses(&b), "one box culled a leaf hit: {b:?}, {origin:?}, {dir:?}, {start}..{end}");
        }
    }

    #[test]
    fn grazing_corners_survive_every_direction_sign_and_coordinate_scale() {
        let mut rng = Random::seeded(1729);
        for exponent in [-120, -60, -1, 0, 20, 60, 120] {
            let scale = f32::from_bits(((127 + exponent) as u32) << 23);
            for _ in 0..2000 {
                let p = Vec3::new(rng.range(1.0, 10.0), rng.range(-10.0, -1.0), rng.range(1.0, 10.0)) * scale;
                for signs in 0..8 {
                    let sign = Vec3::new(
                        if signs & 1 == 0 { 1.0 } else { -1.0 },
                        if signs & 2 == 0 { 1.0 } else { -1.0 },
                        if signs & 4 == 0 { 1.0 } else { -1.0 },
                    );
                    let q = Vec3::new(p.x * sign.x, p.y * sign.y, p.z * sign.z);
                    let b = Aabb { min: q, max: q + Vec3::ONE * scale };
                    check(b, Vec3::ZERO, q, 0.0, 2.0);
                    check(b, Vec3::ZERO, q, 0.99, 1.01);
                }
            }
        }
    }

    #[test]
    fn exceptional_and_random_float_intervals_never_hide_a_leaf_hit() {
        let unit = Aabb { min: Vec3::ZERO, max: Vec3::ONE };
        for d in [0.0, -0.0, f32::from_bits(1), -f32::from_bits(1), f32::MIN_POSITIVE, f32::MAX, -f32::MAX] {
            for axis in 0..3 {
                for o in [-1.0, 0.0, 0.5, 1.0, 2.0] {
                    let mut origin = Vec3::ONE * 0.5;
                    origin.set_axis(axis, o);
                    let mut dir = Vec3::ZERO;
                    dir.set_axis(axis, d);
                    check(unit, origin, dir, 0.0, f32::INFINITY);
                }
            }
        }
        let mut state = 42u32;
        let mut draw = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            // Finite IEEE-754 values across all exponents, including subnormals.
            f32::from_bits(state & 0xfeff_ffff)
        };
        for _ in 0..100_000 {
            let a = Vec3::new(draw(), draw(), draw());
            let b = Vec3::new(draw(), draw(), draw());
            let origin = Vec3::new(draw(), draw(), draw());
            let dir = Vec3::new(draw(), draw(), draw());
            check(Aabb { min: a.min(b), max: a.max(b) }, origin, dir, 0.0, 100.0);
        }
    }

    #[test]
    fn packet_lanes_single_boxes_and_strict_region_boundaries_match_individual_boxes() {
        let mut rng = Random::seeded(81);
        for k in 0..10_000 {
            let point = |r: &mut Random| Vec3::new(r.range(-8.0, 8.0), r.range(-8.0, 8.0), r.range(-8.0, 8.0));
            let boxes = std::array::from_fn(|_| Aabb::from_center(point(&mut rng), Vec3::ONE));
            let packet = Bounds4::new(boxes);
            let origin = point(&mut rng);
            let mut direction = point(&mut rng);
            if k % 3 == 0 {
                direction.set_axis((k / 3) % 3, 0.0);
            }
            let ray = Slabs::new(origin, direction, 0.1, 4.0);
            let mask = ray.mask(&packet, 15);
            let vector = super::packet::<true>(&packet, &ray);
            let scalar = scalar_packet::<true>(&packet, &ray.ray);
            assert_eq!(vector, scalar, "SIMD and scalar interval masks");
            for (lane, b) in boxes.iter().enumerate() {
                assert_eq!(ray.crosses(b), mask & (1 << lane) != 0, "one box and its lane");
                if b.ray(origin, direction).is_some_and(|(enter, exit)| enter < 4.0 && exit > 0.1) {
                    assert_ne!(mask & (1 << lane), 0, "lane {lane}, {b:?}, {origin:?}, {direction:?}");
                }
            }
            let region = if k % 2 == 0 {
                boxes[0].translated(Vec3::new(2.0, 0.0, 0.0))
            } else {
                Aabb::from_center(point(&mut rng), Vec3::ONE * 2.0)
            };
            let expected =
                boxes.iter().enumerate().fold(0, |mask, (lane, b)| mask | ((b.overlaps(&region) as u8) << lane));
            assert_eq!(packet.overlapping(&region), expected);
        }
    }

    #[test]
    fn exceptional_lanes_and_bounds_decide_as_the_exact_test_or_the_padded_interval() {
        // Lanes the packet retries (a contact at t = 0, infinite or NaN distances) and rays that
        // take every box to the exact test: a single box decides as its packet lane does.
        let corner = Aabb { min: Vec3::ZERO, max: Vec3::ONE };
        let cases = [
            (Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0), corner),
            (Vec3::new(1.0, 0.5, 0.5), Vec3::new(1.0, 0.0, 0.0), corner),
            (Vec3::new(-1.0, 0.5, 0.5), Vec3::new(1.0, 0.0, 0.0), corner),
            (Vec3::new(0.5, 0.5, 0.5), Vec3::ZERO, corner),
            (Vec3::new(f32::NAN, 0.5, 0.5), Vec3::new(1.0, 0.0, 0.0), corner),
            (Vec3::new(0.5, 0.5, -1.0), Vec3::new(0.0, 0.0, f32::from_bits(1)), corner),
            (
                Vec3::new(0.5, 0.5, -1.0),
                Vec3::new(0.0, 0.0, 1.0),
                Aabb { min: Vec3::ZERO, max: Vec3::ONE * f32::INFINITY },
            ),
            (Vec3::new(0.5, 0.5, -1.0), Vec3::new(0.3, 0.2, 1.0), Aabb { min: Vec3::ONE * f32::NAN, max: Vec3::ONE }),
            (Vec3::new(2.0, 2.0, 2.0), Vec3::new(-1.0, -1.0, -1.0), Aabb { min: Vec3::ONE, max: Vec3::ZERO }),
        ];
        for (origin, dir, b) in cases {
            for (start, end) in
                [(0.0, 10.0), (-1.0, 10.0), (0.5, f32::INFINITY), (f32::NAN, 1.0), (0.0, f32::NAN), (0.0, 0.0)]
            {
                let ray = Slabs::new(origin, dir, start, end);
                let lane = ray.mask(&Bounds4::new([b; 4]), 15);
                assert!(lane == 0 || lane == 15, "a replicated box decides alike in every lane");
                assert_eq!(ray.crosses(&b), lane != 0, "{origin:?} {dir:?} {b:?} {start}..{end}");
            }
        }
    }

    #[test]
    fn every_box_of_a_ray_with_an_origin_not_finite_or_an_inverse_not_normal_takes_the_exact_test() {
        let unit = Aabb { min: Vec3::ZERO, max: Vec3::ONE };
        let rays = [
            // The origin is not finite: the padded interval of the other axes would keep the box.
            (Vec3::new(f32::NAN, 0.5, -3.0), Vec3::new(0.6, 0.0, 0.8)),
            (Vec3::new(f32::INFINITY, 0.5, 0.5), Vec3::new(-1.0, 0.0, 0.0)),
            // A direction past 2^126 (a subnormal inverse) and a subnormal one (an infinite inverse).
            (Vec3::new(0.5, 0.5, -1.0), Vec3::new(3e38, 1.0, 1.0)),
            (Vec3::new(0.5, 0.5, -1.0), Vec3::new(1e-40, 0.3, 1.0)),
        ];
        for (origin, dir) in rays {
            let exact = unit.ray(origin, dir).is_some_and(|(enter, exit)| enter < 10.0 && exit > 0.0);
            let slabs = Slabs::new(origin, dir, 0.0, 10.0);
            assert!(slabs.ray.inv.0.iter().all(|v| v.is_nan()), "{origin:?} {dir:?}");
            assert!(!slabs.screens());
            assert_eq!(slabs.mask(&Bounds4::new([unit; 4]), 15), if exact { 15 } else { 0 });
            assert_eq!(slabs.crosses(&unit), exact);
            assert_eq!(Ray::new(origin, dir, 0.0, 10.0).crosses(&unit), exact, "{origin:?} {dir:?}");
        }
        let regular = Slabs::new(Vec3::new(0.5, 0.5, -1.0), Vec3::new(0.3, 0.2, 1.0), 0.0, 10.0);
        assert_eq!(regular.screens(), cfg!(target_arch = "x86_64"));
        assert!(regular.ray.inv.0[..3].iter().all(|v| v.is_normal()));
    }
}
