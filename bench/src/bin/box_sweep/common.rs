use integra_kernel::math::{Aabb, Vec3};
use std::hint::black_box;

pub const MAX: usize = 4096;
pub const DATASETS: &[&str] = &["hit", "miss", "late", "inside", "parallel", "grazing", "corner", "mixed"];
#[cfg(not(any(target_arch = "x86_64", target_arch = "wasm32")))]
pub const ENGINES: &[&str] = &["previous", "production"];
#[cfg(target_arch = "x86_64")]
pub const ENGINES: &[&str] = &["previous", "production", "before", "table"];
#[cfg(target_arch = "x86_64")]
#[path = "candidates.rs"]
mod candidates;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Query {
    pub from: Vec3,
    pub to: Vec3,
    pub half: Vec3,
    pub bounds: Aabb,
    pub other: Vec3,
}

impl Query {
    #[inline(always)]
    pub fn ray(&self) -> (Aabb, Vec3) {
        (
            Aabb { min: self.bounds.min - self.half, max: self.bounds.max + self.half },
            (self.to - self.from) - self.other,
        )
    }
}

#[inline(always)]
pub fn previous(q: &Query) -> Option<f32> {
    let (bounds, dir) = q.ray();
    let (enter, _) = bounds.ray(q.from, dir)?;
    (enter <= 1.0).then_some(enter.max(0.0))
}

#[inline(always)]
fn production(q: &Query) -> Option<f32> {
    integra_spatial::sweep(q.from, q.to, q.half, &q.bounds, q.other)
}

// Independent running interval with direct f64 division of both planes.
#[inline(always)]
fn oracle(q: &Query) -> Option<f32> {
    let (bounds, dir) = q.ray();
    let mut enter = 0.0f64;
    let mut exit = 1.0 + f32::EPSILON as f64 * 0.5;
    let (origin, low, high) = (q.from.into_array(), bounds.min.into_array(), bounds.max.into_array());
    for (axis, d) in dir.into_array().into_iter().enumerate() {
        let o = origin[axis];
        let low = low[axis];
        let high = high[axis];
        if d == 0.0 {
            if !(o >= low && o <= high) {
                return None;
            }
        } else {
            let a = (low as f64 - o as f64) / d as f64;
            let b = (high as f64 - o as f64) / d as f64;
            if a.is_nan() || b.is_nan() {
                return previous(q);
            }
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            if enter > exit {
                return None;
            }
        }
    }
    Some(enter.max(0.0) as f32)
}

pub type Runner = fn(&[Query], &mut [f32], usize);

pub fn runner(id: usize) -> Runner {
    match id {
        0 => run::<0>,
        1 => run::<1>,
        #[cfg(target_arch = "x86_64")]
        2 => run::<2>,
        #[cfg(target_arch = "x86_64")]
        3 => run::<3>,
        _ => unreachable!(),
    }
}

#[inline(never)]
fn run<const ENGINE: u8>(input: &[Query], output: &mut [f32], repeats: usize) {
    for _ in 0..repeats {
        for (q, out) in black_box(input).iter().zip(output.iter_mut()) {
            let hit = engine::<ENGINE>(q);
            *out = hit.unwrap_or(-1.0);
        }
        black_box(&mut *output);
    }
}

fn rng(state: &mut u64) -> u32 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
    (*state >> 32) as u32
}

fn unit(state: &mut u64) -> f32 {
    (rng(state) >> 8) as f32 * (1.0 / 16777216.0)
}

fn vector(state: &mut u64, scale: f32) -> Vec3 {
    let mut component = || (unit(state) * 2.0 - 1.0) * scale;
    Vec3::new(component(), component(), component())
}

fn query(kind: usize, state: &mut u64) -> Query {
    let kind = if kind == 7 { rng(state) as usize % 7 } else { kind };
    let center = vector(state, 64.0);
    let half = Vec3::ONE * (0.05 + unit(state) * 0.5);
    let bounds = Aabb::from_center(center, Vec3::ONE * (0.125 + unit(state) * 2.0));
    let axis = (rng(state) % 3) as usize;
    let sign = if rng(state) & 1 == 0 { -1.0 } else { 1.0 };
    let mut face = Vec3::ZERO;
    face.set_axis(axis, sign);
    let near = if sign > 0.0 { bounds.max + half } else { bounds.min - half };
    let gap = 0.125 + unit(state) * 0.375;
    let mut from = center + vector(state, 0.12);
    from.set_axis(axis, near.axis(axis) + sign * gap);
    let mut other = vector(state, 0.125);
    let mut delta = vector(state, 0.1) - face * (gap + 0.15);
    match kind {
        1 => delta = -delta,
        2 => delta *= 0.25,
        3 => from = center,
        4 => {
            delta = face * -(gap + 0.15);
            other = Vec3::ZERO;
        }
        5 => {
            let tangent = (axis + 1) % 3;
            from.set_axis(tangent, (bounds.max + half).axis(tangent));
            delta.set_axis(tangent, 0.0);
            other = Vec3::ZERO;
        }
        6 => {
            let second = (axis + 1) % 3;
            let exit = (axis + 2) % 3;
            let upper = bounds.max + half;
            from.set_axis(second, upper.axis(second) + gap);
            delta.set_axis(second, -(gap + unit(state) * 0.3));
            from.set_axis(exit, upper.axis(exit) - 0.1);
            delta.set_axis(exit, 0.1 + unit(state) * 0.18);
        }
        _ => {}
    }
    Query { from, to: from + (delta + other), half, bounds, other }
}

pub fn fixture(dataset: usize, output: &mut [Query]) {
    let mut state = 0xb13b_a91c_87e3_8f5e;
    for q in output {
        *q = query(dataset, &mut state);
        compare(q);
    }
}

fn compare(q: &Query) -> u32 {
    let expected = previous(q).map(f32::to_bits);
    assert_eq!(expected, production(q).map(f32::to_bits), "production: {q:?}");
    #[cfg(target_arch = "x86_64")]
    for (name, actual) in [("before", engine::<2>(q)), ("table", engine::<3>(q))] {
        assert_eq!(expected, actual.map(f32::to_bits), "{name}: {q:?}");
    }
    assert_eq!(expected, oracle(q).map(f32::to_bits), "oracle: {q:?}");
    expected.unwrap_or(u32::MAX)
}

pub fn verify() -> (usize, u64) {
    let mut state = 0x25d9_5427_cbe8_e059;
    let mut digest = 0u64;
    let mut count = 0;
    let mut check = |q: &Query| {
        digest = digest.rotate_left(7) ^ u64::from(compare(q));
        count += 1;
    };
    for dataset in 0..DATASETS.len() {
        for _ in 0..65_536 {
            check(&query(dataset, &mut state));
        }
    }
    // Full-domain bits stress overflow, underflow, reversed slabs, NaN and infinite bounds.
    for i in 0..262_144 {
        let mut bits = || {
            let mut next = || {
                let word = rng(&mut state);
                match word & 63 {
                    0 => 0.0,
                    1 => -0.0,
                    2 => f32::INFINITY,
                    3 => f32::NEG_INFINITY,
                    4 => f32::NAN,
                    _ => f32::from_bits(word),
                }
            };
            Vec3::new(next(), next(), next())
        };
        let from = if i & 1 == 0 { Vec3::ZERO } else { bits() };
        let to = bits();
        let min = bits();
        let max = bits();
        let half = if i & 2 == 0 { Vec3::ZERO } else { bits() };
        let other = if i & 4 == 0 { Vec3::ZERO } else { bits() };
        check(&Query { from, to, half, bounds: Aabb { min, max }, other });
    }
    // End of step: 1 + 2^-24 rounds down to 1. Use all three directions, both signs,
    // and adjacent representable origins on each side of the rounding boundary.
    let origin = -f32::EPSILON * 0.5;
    for x in [origin.next_down(), origin, origin.next_up(), 0.0] {
        for axis in 0..3 {
            for sign in [-1.0, 1.0] {
                let mut from = Vec3::ZERO;
                from.set_axis(axis, x * sign);
                let mut to = Vec3::ZERO;
                to.set_axis(axis, sign);
                let mut edge = Vec3::ZERO;
                edge.set_axis(axis, sign);
                check(&Query {
                    from,
                    to: from,
                    other: -to,
                    bounds: Aabb::from_center(edge * 2.0, Vec3::ONE),
                    ..Query::default()
                });
            }
        }
    }
    (count, digest)
}

#[inline(always)]
fn engine<const ENGINE: u8>(q: &Query) -> Option<f32> {
    match ENGINE {
        0 => previous(q),
        1 => production(q),
        #[cfg(target_arch = "x86_64")]
        2 => candidates::sweep::<{ candidates::BRANCHY }>(q.from, q.to, q.half, &q.bounds, q.other),
        #[cfg(target_arch = "x86_64")]
        3 => candidates::sweep::<{ candidates::TABLE }>(q.from, q.to, q.half, &q.bounds, q.other),
        _ => unreachable!(),
    }
}
