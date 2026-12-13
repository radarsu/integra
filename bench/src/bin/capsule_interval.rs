//! Capsule height intervals for voxel terrain. The standalone manifest is in OPTIMIZATIONS.md.
use integra_kernel::math::{Vec3, closest_on_segment};
use integra_matter::{FULL, Shape, quantize, voxel};
use std::hint::black_box;

const CASES: [&str; 5] = ["horizontal", "sloped", "upright", "grazing", "mixed"];
const COUNTS: [usize; 3] = [1, 32, 4096];

#[derive(Clone, Copy, Debug)]
struct Query {
    a: Vec3,
    b: Vec3,
    radius: f32,
    scale: f32,
    x: f32,
    z: f32,
}

type Interval = Option<(f32, f32)>;
type Kernel = fn(Query) -> Interval;
const KERNELS: [(&str, Kernel); 3] = [("previous", previous), ("production", production), ("quadratic", quadratic)];

#[cfg(not(target_arch = "wasm32"))]
#[path = "capsule_interval/stamps.rs"]
mod stamps;

fn production(q: Query) -> Interval {
    Shape::Capsule { a: q.a, b: q.b, radius: q.radius }.interval(q.x, q.z, q.scale)
}

// Frozen search before stopping at rounded bounds or specializing horizontal segments.
fn previous(q: Query) -> Interval {
    let Query { a, b, radius, scale, x, z } = q;
    let r = radius * scale;
    let low = if b.y < a.y { b.y } else { a.y };
    let high = if b.y > a.y { b.y } else { a.y };
    let d2 = |y: f32| {
        let p = Vec3::new(x, y, z);
        (p - closest_on_segment(a, b, p).0).length_squared()
    };
    let (mut y0, mut y1) = (low - r, high + r);
    let r2 = r * r;
    for _ in 0..40 {
        let m0 = y0 + (y1 - y0) / 3.0;
        let m1 = y1 - (y1 - y0) / 3.0;
        if d2(m0) < d2(m1) {
            y1 = m1;
        } else {
            y0 = m0;
        }
    }
    let mid = (y0 + y1) * 0.5;
    if d2(mid) >= r2 {
        return None;
    }
    let edge = |mut inside: f32, mut outside: f32| {
        for _ in 0..24 {
            let m = (inside + outside) * 0.5;
            if d2(m) < r2 {
                inside = m;
            } else {
                outside = m;
            }
        }
        inside
    };
    Some((edge(mid, low - r - 1e-3), edge(mid, high + r + 1e-3)))
}

// Solve for the infinite cylinder and clip it to the cap planes. Each complete
// end sphere is already a subset of the capsule, so take the union with both.
fn quadratic(q: Query) -> Interval {
    let Query { a, b, radius, scale, x, z } = q;
    let [ax, ay, az] = a.into_array().map(f64::from);
    let [bx, by, bz] = b.into_array().map(f64::from);
    let (x, z, r) = (f64::from(x), f64::from(z), f64::from(radius * scale));
    let (dx, dy, dz) = (bx - ax, by - ay, bz - az);
    let horizontal = dx * dx + dz * dz;
    let length = horizontal + dy * dy;
    let r2 = r * r;
    let sphere = |cx: f64, cy: f64, cz: f64| {
        let (x, z) = (x - cx, z - cz);
        let h2 = r2 - (x * x + z * z);
        (h2 > 0.0).then(|| {
            let h = h2.sqrt();
            (cy - h, cy + h)
        })
    };
    let mut interval = sphere(ax, ay, az);
    if (b - a).length_squared() > 1e-9 {
        let mut include = |(lo, hi): (f64, f64)| {
            interval = Some(interval.map_or((lo, hi), |(a, b)| (a.min(lo), b.max(hi))));
        };
        if let Some(end) = sphere(bx, by, bz) {
            include(end);
        }
        if horizontal > 0.0 {
            let across = (x - ax) * dz - (z - az) * dx;
            let h2 = r2 - across * across / horizontal;
            if h2 > 0.0 {
                let t = ((x - ax) * dx + (z - az) * dz) / horizontal;
                let center = ay + dy * t;
                let half = (h2 * (length / horizontal)).sqrt();
                let (mut lo, mut hi) = (center - half, center + half);
                if dy != 0.0 {
                    let p0 = center - t * length / dy;
                    let p1 = center + (1.0 - t) * length / dy;
                    lo = lo.max(p0.min(p1));
                    hi = hi.min(p0.max(p1));
                }
                if lo < hi && (dy != 0.0 || (0.0..=1.0).contains(&t)) {
                    include((lo, hi));
                }
            }
        }
    }
    interval.map(|(lo, hi)| (lo as f32, hi as f32))
}

struct Rng(u32);

impl Rng {
    fn bits(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn unit(&mut self) -> f32 {
        (self.bits() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

fn fixture(case: usize, count: usize) -> Vec<Query> {
    let mut rng = Rng(0xa78fd36b);
    (0..count)
        .map(|i| {
            let case = if case == 4 { i % 4 } else { case };
            let (a, b, radius, size) = match case {
                // Ravine stream, fallen beam and side gate arch from the authored matter stamps.
                0 => (Vec3::new(30.0, -2.0, 51.0), Vec3::new(18.0, -2.0, 53.5), 1.3, 0.25),
                1 => (Vec3::new(-23.5, 4.228, -11.0), Vec3::new(-27.0, 4.328, -3.5), 0.228, 0.25),
                2 => (Vec3::new(-15.96, 6.175, 31.6), Vec3::new(-15.96, 10.012, 31.6), 1.975, 0.25),
                _ => {
                    let y = (i % 19) as f32 * 0.125;
                    let radius: f32 = [0.125, 0.375, 1.25][i % 3];
                    let edge = match (i / 3) % 4 {
                        0 => radius,
                        1 => radius.next_down(),
                        2 => radius.next_up(),
                        _ => 0.0,
                    };
                    return Query {
                        a: Vec3::new(-8.0, y, 0.0),
                        b: Vec3::new(8.0, y, 0.0),
                        radius,
                        scale: 1.0,
                        x: 0.0,
                        z: edge,
                    };
                }
            };
            let bounds = Shape::Capsule { a, b, radius }.bounds();
            let brick = 16.0 * size;
            let axis = |lo: f32, hi: f32, rng: &mut Rng| {
                let from = (lo / brick).floor() * 16.0;
                let end = ((hi / brick).floor() + 1.0) * 16.0;
                (from + (rng.unit() * (end - from)).floor() + 0.5) * size
            };
            Query {
                a,
                b,
                radius,
                scale: 1.0,
                x: axis(bounds.min.x, bounds.max.x, &mut rng),
                z: axis(bounds.min.z, bounds.max.z, &mut rng),
            }
        })
        .collect()
}

fn bits(interval: Interval) -> Option<[u32; 2]> {
    interval.map(|(a, b)| [a, b].map(|v| if v.is_nan() { f32::NAN.to_bits() } else { v.to_bits() }))
}

fn stamp_column(interval: Interval, start: i32, size: f32, material: Option<u8>) -> [u8; 16] {
    // The base stamp's rules on an empty fill column or a solid non-bedrock cut column.
    std::array::from_fn(|i| {
        let old = if material.is_some() { 0 } else { voxel(2, FULL) };
        let Some((bottom, top)) = interval else { return old };
        let y = (start + i as i32) as f32 * size;
        let middle = y + size * 0.5;
        if middle >= bottom && middle <= top {
            return material.map_or(0, |m| voxel(m, FULL));
        }
        if let Some(m) = material {
            if bottom <= y && top > y && top < y + size {
                return voxel(m, quantize((top - y) / size));
            }
        }
        old
    })
}

fn verify() -> u64 {
    let mut digest = 0xcbf29ce484222325u64;
    let mut checks = 0;
    let mut check = |q: Query| {
        let expected = previous(q);
        let actual = production(q);
        assert_eq!(bits(expected), bits(actual), "{q:?}");
        for value in bits(actual).unwrap_or([0xdeadbeef; 2]) {
            digest = (digest ^ u64::from(value)).wrapping_mul(0x100000001b3);
        }
        checks += 1;
        (expected, actual)
    };
    let mut rng = Rng(0x31d41b73);
    for i in 0..131_072 {
        let mut coord = || if i % 2 == 0 { rng.unit() * 1024.0 - 512.0 } else { f32::from_bits(rng.bits()) };
        let a = Vec3::new(coord(), coord(), coord());
        let b = Vec3::new(coord(), if i % 3 == 0 { a.y } else { coord() }, coord());
        check(Query { a, b, x: coord(), z: coord(), radius: coord().abs(), scale: [0.0, 0.37, 1.0][i % 3] });
    }
    for y in [0.0, -0.0, 5e17, 1e18, f32::MAX * 0.5, f32::INFINITY, f32::NAN] {
        for radius in [0.0, 1.0, -1.0, 1e18, f32::MAX * 0.5, f32::INFINITY, f32::NAN] {
            for end in [0.0, 1.0, y, f32::NAN] {
                let a = Vec3::new(-1.0, y, 0.0);
                let b = Vec3::new(7.0, end, 0.0);
                check(Query { a, b, radius, scale: 1.0, x: 5.0, z: 2.0 });
            }
        }
    }
    let mut roots_differ = 0;
    let mut hit_diffs = 0;
    let mut stamp_diffs = 0;
    let mut stamp_checks = 0;
    for case in 0..CASES.len() {
        for q in fixture(case, 4096) {
            let (expected, actual) = check(q);
            let closed = quadratic(q);
            roots_differ += usize::from(bits(expected) != bits(closed));
            hit_diffs += usize::from(expected.is_some() != closed.is_some());
            let size = 0.25;
            let start = (q.a.y.min(q.b.y) / size).floor() as i32 - 16;
            for dy in [0, 16, 32] {
                for material in [None, Some(3)] {
                    let stamp = |interval| stamp_column(interval, start + dy, size, material);
                    let baseline = stamp(expected);
                    assert_eq!(baseline, stamp(actual), "{q:?}");
                    stamp_diffs += usize::from(baseline != stamp(closed));
                    stamp_checks += 1;
                }
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!(
        "{checks} interval checks; {stamp_checks} stamped brick columns; quadratic: {roots_differ} different intervals, {hit_diffs} hit changes, {stamp_diffs} different column byte arrays; digest {digest:016x}"
    );
    black_box((checks, roots_differ, hit_diffs, stamp_diffs, stamp_checks));
    digest
}

fn run(input: &[Query], output: &mut [Interval], repeat: usize, kernel: Kernel) {
    for _ in 0..repeat {
        for (&query, dest) in black_box(input).iter().zip(output.iter_mut()) {
            *dest = kernel(query);
        }
        black_box(&output);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn median(mut values: [f64; 11]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use std::time::Instant;
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [flag, data, level] = args.as_slice()
        && flag == "--bake"
    {
        stamps::measure(data.as_ref(), level);
        return;
    }
    verify();
    if args.iter().any(|a| a == "--verify") {
        return;
    }
    let sample_ns = std::env::var("SAMPLE_MS").map_or(8.0, |ms| ms.parse::<f64>().unwrap()) * 1e6;
    println!("case,count,kernel,ns_per_query,mad");
    for (case, name) in CASES.into_iter().enumerate() {
        for count in COUNTS {
            let input = fixture(case, count);
            let mut output = vec![None; count];
            let mut samples = [[0.0; 11]; KERNELS.len()];
            let mut repeats = [1; KERNELS.len()];
            let mut time = |kernel, repeat| {
                let start = Instant::now();
                run(&input, &mut output, repeat, kernel);
                start.elapsed().as_nanos() as f64
            };
            for (i, (_, kernel)) in KERNELS.into_iter().enumerate() {
                while time(kernel, repeats[i]) < sample_ns {
                    repeats[i] *= 2;
                }
            }
            for sample in 0..11 {
                for offset in 0..KERNELS.len() {
                    let i = (sample + offset) % KERNELS.len();
                    samples[i][sample] = time(KERNELS[i].1, repeats[i]) / (repeats[i] * count) as f64;
                }
            }
            for (i, (kernel, _)) in KERNELS.into_iter().enumerate() {
                let med = median(samples[i]);
                let mad = median(samples[i].map(|value| (value - med).abs()));
                println!("{name},{count},{kernel},{med:.3},{mad:.3}");
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fixture {
        input: Vec<Query>,
        output: Vec<Interval>,
    }

    thread_local! {
        static FIXTURE: RefCell<Fixture> = RefCell::default();
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn verify_capsules() -> u64 {
        verify()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn setup_capsules(case: usize, count: usize) {
        assert!(CASES.get(case).is_some() && COUNTS.contains(&count));
        FIXTURE.replace(Fixture { input: fixture(case, count), output: vec![None; count] });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn run_capsules(kernel: usize, repeat: usize) {
        FIXTURE.with_borrow_mut(|Fixture { input, output }| run(input, output, repeat, KERNELS[kernel].1));
    }
}
