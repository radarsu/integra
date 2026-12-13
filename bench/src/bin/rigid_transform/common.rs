use std::hint::black_box;

use integra_model::{Quat, Rigid, V3};

pub const MAX: usize = 4096;
pub const DATASETS: [&str; 4] = ["wide", "near_identity", "identity", "mixed"];
pub type Sample = [f32; 14];
pub type Runner = fn(Case, &[Sample], &mut [f32], usize);

#[derive(Clone, Copy)]
pub enum Case {
    Apply,
    Then,
    Chain,
}

impl Case {
    pub const ALL: [Self; 3] = [Self::Apply, Self::Then, Self::Chain];

    pub fn name(self) -> &'static str {
        match self {
            Self::Apply => "apply",
            Self::Then => "then",
            Self::Chain => "chain",
        }
    }

    pub fn counts(self) -> [usize; 3] {
        match self {
            Self::Apply | Self::Then => [1, 32, MAX],
            Self::Chain => [1, 32, 128],
        }
    }

    pub fn width(self) -> usize {
        match self {
            Self::Apply => 3,
            Self::Then | Self::Chain => 7,
        }
    }
}

#[inline]
fn read(a: [f32; 7]) -> Rigid {
    let [x, y, z, w, tx, ty, tz] = a;
    Rigid { rotation: Quat { x, y, z, w }, translation: V3::new(tx, ty, tz) }
}

fn random(state: &mut u64) -> u32 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    (state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
}

pub fn fixture(dataset: usize, input: &mut [Sample]) {
    let mut state = 0x89da_34b1_2371_57e3;
    for (i, sample) in input.iter_mut().enumerate() {
        let mut component = || f64::from(random(&mut state) as i32) * (1.0 / 2147483648.0);
        for (side, a) in sample.as_chunks_mut::<7>().0.iter_mut().enumerate() {
            let mut q = [component(), component(), component(), component()];
            let distribution = if dataset == 3 { (i + side) % 3 } else { dataset };
            match distribution {
                1 => q = [q[0] * 0.002, q[1] * 0.002, q[2] * 0.002, 1.0],
                2 => q = [0.0, 0.0, 0.0, 1.0],
                _ => {}
            }
            let len = q.iter().map(|x| x * x).sum::<f64>().sqrt();
            let [x, y, z, w] = q.map(|x| (x / len) as f32);
            let scale = if side == 0 { 28.0 } else { 0.6 };
            *a = [x, y, z, w, (component() * scale) as f32, (component() * scale) as f32, (component() * scale) as f32];
        }
    }
}

#[inline]
fn write(t: Rigid) -> [f32; 7] {
    let (q, p) = (t.rotation, t.translation);
    [q.x, q.y, q.z, q.w, p.x, p.y, p.z]
}

#[inline]
pub fn run(
    case: Case,
    input: &[Sample],
    output: &mut [f32],
    runs: usize,
    apply: impl Fn(&Rigid, V3) -> V3,
    then: impl Fn(&Rigid, &Rigid) -> Rigid,
) {
    for _ in 0..runs {
        let input = black_box(input);
        let output = black_box(&mut *output);
        match case {
            Case::Apply => {
                for (a, out) in input.iter().zip(output.as_chunks_mut::<3>().0) {
                    let [outer, point] = a.as_chunks::<7>().0 else { unreachable!() };
                    *out = apply(&read(*outer), V3::new(point[4], point[5], point[6])).to_array();
                }
            }
            Case::Then => {
                for (a, out) in input.iter().zip(output.as_chunks_mut::<7>().0) {
                    let [outer, inner] = a.as_chunks::<7>().0 else { unreachable!() };
                    *out = write(then(&read(*outer), &read(*inner)));
                }
            }
            Case::Chain => {
                let mut parent = read(input[0].as_chunks::<7>().0[0]);
                for (a, out) in input.iter().zip(output.as_chunks_mut::<7>().0) {
                    parent = then(&parent, &read(a.as_chunks::<7>().0[1]));
                    *out = write(parent);
                }
            }
        }
    }
}

#[inline(never)]
pub fn production(case: Case, input: &[Sample], output: &mut [f32], runs: usize) {
    run(case, input, output, runs, Rigid::apply, Rigid::then);
}

fn close(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

fn pair(input: &Sample) -> (Rigid, Rigid) {
    let [outer, inner] = input.as_chunks::<7>().0 else { unreachable!() };
    (read(*outer), read(*inner))
}

type Quaternion64 = [f64; 4];

fn apply64(a: Quaternion64, p: [f64; 3], translation: [f64; 3]) -> [f64; 3] {
    let [x, y, z, w] = a;
    let matrix = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ];
    std::array::from_fn(|i| matrix[i].into_iter().zip(p).map(|(a, b)| a * b).sum::<f64>() + translation[i])
}

fn mul64(a: Quaternion64, b: Quaternion64) -> Quaternion64 {
    let [x, y, z, w] = a;
    let [rx, ry, rz, rw] = b;
    [
        w * rx + x * rw + y * rz - z * ry,
        w * ry - x * rz + y * rw + z * rx,
        w * rz + x * ry - y * rx + z * rw,
        w * rw - x * rx - y * ry - z * rz,
    ]
}

fn split64(a: [f32; 7]) -> (Quaternion64, [f64; 3]) {
    let [x, y, z, w, tx, ty, tz] = a.map(f64::from);
    ([x, y, z, w], [tx, ty, tz])
}

pub fn validate(case: Case, input: &[Sample], output: &[f32]) {
    let mut parent = split64(pair(&input[0]).0.to_array());
    for (i, (sample, got)) in input.iter().zip(output.chunks_exact(case.width())).enumerate() {
        let (a, b) = pair(sample);
        let (a_q, a_t) = match case {
            Case::Chain => parent,
            _ => split64(a.to_array()),
        };
        let (b_q, b_t) = split64(b.to_array());
        let t = apply64(a_q, b_t, a_t);
        let q = mul64(a_q, b_q);
        let [x, y, z, w] = q;
        let [tx, ty, tz] = t;
        let expected = [x, y, z, w, tx, ty, tz];
        let (expected, tolerance) = match case {
            Case::Apply => (&expected[4..], 5e-6),
            Case::Then => (&expected[..], 5e-6),
            Case::Chain => (&expected[..], 5e-6 + (i as f64) * 5e-6),
        };
        for (&a, &b) in got.iter().zip(expected) {
            assert!((f64::from(a) - b).abs() <= tolerance, "{} item {i}: {got:?} vs {expected:?}", case.name());
        }
        parent = (q, t);
    }
}

#[inline(never)]
pub fn verify() -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut check = |outer: &Rigid, inner: &Rigid| {
        let got = outer.then(inner).to_array();
        let expected = previous_then(outer, inner).to_array();
        let point = outer.apply(inner.translation).to_array();
        for (&a, &b) in got.iter().zip(&expected).chain(point.iter().zip(&expected[4..])) {
            assert!(close(a, b), "{outer:?} {inner:?}: {a:?} vs {b:?}");
            let bits = if a.is_nan() { 0x7fc0_0000 } else { a.to_bits() };
            hash = (hash ^ u64::from(bits)).wrapping_mul(0x100_0000_01b3);
        }
    };
    let mut input = vec![[0.0; 14]; MAX];
    for dataset in 0..DATASETS.len() {
        fixture(dataset, &mut input);
        for a in &input {
            let (a, b) = pair(a);
            check(&a, &b);
        }
    }
    let mut state = 0x1cad_bee9_f572_efc4;
    for i in 0..(1 << 20) {
        let a = std::array::from_fn(|lane| {
            let bits = random(&mut state);
            if (i + lane) % 31 == 0 {
                [0.0, -0.0, f32::INFINITY, -f32::INFINITY, f32::NAN][bits as usize % 5]
            } else {
                f32::from_bits(bits)
            }
        });
        let (a, b) = pair(&a);
        check(&a, &b);
    }
    hash
}

#[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
#[inline]
fn previous_rotate(q: Quat, v: V3) -> V3 {
    let axis = V3::new(q.x, q.y, q.z);
    let t = axis.cross(v) * 2.0;
    v + t * q.w + axis.cross(t)
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn previous_rotate(q: Quat, v: V3) -> V3 {
    use std::arch::wasm32::*;

    let q = f32x4(q.x, q.y, q.z, q.w);
    let v = f32x4(v.x, v.y, v.z, 0.0);
    let yzx = |a| i32x4_shuffle::<1, 2, 0, 3>(a, a);
    let q_yzx = yzx(q);
    let cross = |a| yzx(f32x4_sub(f32x4_mul(q, yzx(a)), f32x4_mul(q_yzx, a)));
    let t = cross(v);
    let t = f32x4_add(t, t);
    let w = i32x4_shuffle::<3, 3, 3, 3>(q, q);
    let out = f32x4_add(f32x4_add(v, f32x4_mul(t, w)), cross(t));
    V3::new(f32x4_extract_lane::<0>(out), f32x4_extract_lane::<1>(out), f32x4_extract_lane::<2>(out))
}

#[inline]
fn previous_point(t: &Rigid, p: V3) -> V3 {
    previous_rotate(t.rotation, p) + t.translation
}

// `apply` and `then` were callable across crates but had no cross-crate inline annotations.
#[inline(never)]
fn previous_apply(t: &Rigid, p: V3) -> V3 {
    previous_point(t, p)
}

#[inline(never)]
fn previous_then(a: &Rigid, b: &Rigid) -> Rigid {
    Rigid { rotation: a.rotation * b.rotation, translation: previous_point(a, b.translation) }
}

#[inline(never)]
pub fn previous(case: Case, input: &[Sample], output: &mut [f32], runs: usize) {
    run(case, input, output, runs, previous_apply, previous_then);
}
