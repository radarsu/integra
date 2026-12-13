use std::hint::black_box;

use integra_kernel::Random;
use integra_kernel::math::{Aabb, Vec3};

pub const COUNTS: [usize; 3] = [1, 32, 4096];
pub const CASES: [&str; 8] = ["hit", "miss", "late", "inside", "axis_aligned", "grazing", "edge_tie", "mixed"];

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Query {
    pub bounds: Aabb,
    pub from: Vec3,
    pub to: Vec3,
    pub half: Vec3,
}

impl Query {
    #[inline]
    pub fn ray(&self) -> (Aabb, Vec3) {
        (Aabb { min: self.bounds.min - self.half, max: self.bounds.max + self.half }, self.to - self.from)
    }
}

pub type Hit = Option<(Vec3, Vec3)>;
pub type Output = [f32; 7];

#[inline]
pub fn write(hit: Hit) -> Output {
    hit.map_or([0.0; 7], |(point, normal)| [1.0, point.x, point.y, point.z, normal.x, normal.y, normal.z])
}

#[inline]
pub fn contact(q: &Query, dir: Vec3, axis: usize, t: f32) -> Hit {
    let mut normal = Vec3::ZERO;
    normal.set_axis(axis, if dir.axis(axis) > 0.0 { -1.0 } else { 1.0 });
    let centre = q.from + dir * t;
    Some((q.bounds.closest_point(centre - normal * q.half.axis(axis)), normal))
}

#[inline]
pub fn face_axis(grown: &Aabb, from: Vec3, dir: Vec3) -> usize {
    let mut best = (f32::NEG_INFINITY, 0usize);
    for axis in 0..3 {
        let d = dir.axis(axis);
        if d == 0.0 {
            continue;
        }
        let plane = if d > 0.0 { grown.min.axis(axis) } else { grown.max.axis(axis) };
        let t = (plane - from.axis(axis)) / d;
        if t > best.0 {
            best = (t, axis);
        }
    }
    best.1
}

#[inline(never)]
pub fn previous(q: &Query) -> Hit {
    let (grown, dir) = q.ray();
    if dir == Vec3::ZERO {
        return None;
    }
    let (enter, _) = grown.ray(q.from, dir)?;
    if enter > 1.0 {
        return None;
    }
    contact(q, dir, face_axis(&grown, q.from, dir), enter.clamp(0.0, 1.0))
}

fn production(q: &Query) -> Hit {
    integra_spatial::entry_face(&q.bounds, q.from, q.to, q.half)
}

// Independent scalar interval for the finite fixtures. Face selection uses the original f32 rule.
fn oracle(q: &Query) -> Hit {
    let (grown, dir) = q.ray();
    if dir == Vec3::ZERO {
        return None;
    }
    let (mut enter, mut exit) = (0.0f64, 1.0 + 0.5 * f32::EPSILON as f64);
    for axis in 0..3 {
        let origin = f64::from(q.from.axis(axis));
        let delta = f64::from(dir.axis(axis));
        let lo = f64::from(grown.min.axis(axis));
        let hi = f64::from(grown.max.axis(axis));
        if delta == 0.0 {
            if origin < lo || origin > hi {
                return None;
            }
            continue;
        }
        let a = (lo - origin) / delta;
        let b = (hi - origin) / delta;
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
        if enter > exit {
            return None;
        }
    }
    contact(q, dir, face_axis(&grown, q.from, dir), enter as f32 + 0.0)
}

fn query(case: usize, rng: &mut Random) -> Query {
    let case = if case == 7 { rng.below(7) as usize } else { case };
    let each = |rng: &mut Random| Vec3::from_array(std::array::from_fn(|_| rng.below(129) as f32 - 64.0));
    let centre = each(rng);
    let extent = Vec3::ONE * ((rng.below(8) + 2) as f32 * 0.25);
    let half = Vec3::ONE * ((rng.below(8) + 1) as f32 * 0.125);
    let bounds = Aabb::from_center(centre, extent);
    let axis = rng.below(3) as usize;
    let tangent = (axis + 1) % 3;
    let sign = if rng.below(2) == 0 { -1.0 } else { 1.0 };
    let gap = (rng.below(5) + 2) as f32 * 0.125;
    let border = (extent + half).axis(axis);
    let mut from = centre + each(rng) * (1.0 / 512.0);
    let mut delta = each(rng) * (1.0 / 512.0);
    from.set_axis(axis, centre.axis(axis) + sign * (border + gap));
    delta.set_axis(axis, -sign * (gap + 0.25));
    match case {
        1 => delta = -delta,
        2 => delta *= 0.25,
        3 => from = centre,
        4 => {
            delta = Vec3::ZERO;
            delta.set_axis(axis, -sign * (gap + 0.25));
        }
        5 => {
            from.set_axis(tangent, centre.axis(tangent) + border);
            delta.set_axis(tangent, 0.0);
        }
        6 => {
            from.set_axis(tangent, centre.axis(tangent) + sign * (border + gap));
            delta.set_axis(tangent, delta.axis(axis));
        }
        _ => {}
    }
    Query { bounds, from, to: from + delta, half }
}

pub fn fixture(case: usize, count: usize) -> Vec<Query> {
    let mut rng = Random::seeded(0x2007_1870);
    (0..count).map(|_| query(case, &mut rng)).collect()
}

pub fn verify() -> (usize, u64) {
    let mut rng = Random::seeded(0x77e6_2047);
    let mut digest: u64 = 0;
    let mut count = 0;
    let mut check = |q: Query, finite_fixture: bool| {
        let bits = |x: f32| if x.is_nan() { f32::NAN.to_bits() } else { x.to_bits() };
        let before = write(previous(&q)).map(bits);
        let after = write(production(&q)).map(bits);
        assert_eq!(before, after, "{q:?}");
        if finite_fixture {
            assert_eq!(write(oracle(&q)).map(bits), after, "scalar clip: {q:?}");
        }
        for lane in after {
            digest = digest.rotate_left(11).wrapping_add(lane.into());
        }
        count += 1;
    };
    for case in 0..CASES.len() {
        for _ in 0..16_384 {
            check(query(case, &mut rng), true);
        }
    }
    for _ in 0..262_144 {
        let mut raw = || Vec3::from_array(std::array::from_fn(|_| f32::from_bits(rng.next_u64() as u32)));
        check(Query { bounds: Aabb { min: raw(), max: raw() }, from: raw(), to: raw(), half: raw() }, false);
    }
    (count, digest)
}

#[inline(never)]
pub fn measure(input: &[Query], output: &mut [Output], repeat: usize, kernel: impl Fn(&Query) -> Hit) {
    for _ in 0..repeat {
        for (q, out) in black_box(input).iter().zip(black_box(&mut *output)) {
            *out = write(kernel(q));
        }
    }
}

pub fn run(input: &[Query], output: &mut [Output], repeat: usize, current: bool) {
    if current {
        measure(input, output, repeat, production);
    } else {
        measure(input, output, repeat, previous);
    }
}
