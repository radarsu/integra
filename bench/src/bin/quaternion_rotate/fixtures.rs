use super::Input;
use integra_model::{Quat, V3};

pub(super) const DATASETS: [&str; 6] = ["wide", "near", "inverse", "half_turn", "parallel", "mixed"];

/// The wire fixture ends with arbitrary IEEE inputs for the frozen-output check.
pub(super) fn edge_fixture(count: usize) -> Vec<Input> {
    let edges = [0.0, -0.0, 1.0, -1.0, f32::from_bits(1), f32::MIN_POSITIVE, f32::MAX, f32::INFINITY, f32::NAN];
    let mut seed = 0xbe26_c34d_u32;
    let mut next = |index| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        if index % 2 == 0 { edges[(seed as usize >> 24) % edges.len()] } else { f32::from_bits(seed) }
    };
    (0..count)
        .map(|i| {
            let [x, y, z, w, vx, vy, vz] = std::array::from_fn(|j| next(i + j));
            Input { q: Quat { x, y, z, w }, v: V3::new(vx, vy, vz) }
        })
        .collect()
}

struct Random(u64);
impl Random {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 40) as f32 * (1.0 / 16777216.0)
    }
    fn quat(&mut self) -> Quat {
        let q: [f64; 4] = std::array::from_fn(|_| 2.0 * f64::from(self.unit()) - 1.0);
        let r = 1.0 / q.iter().map(|v| v * v).sum::<f64>().sqrt();
        let [x, y, z, w] = q.map(|v| (v * r) as f32);
        Quat { x, y, z, w }
    }
    fn vec(&mut self) -> V3 {
        V3::new((2.0 * self.unit() - 1.0) * 10.0, (2.0 * self.unit() - 1.0) * 10.0, (2.0 * self.unit() - 1.0) * 10.0)
    }
}

pub(super) fn fixture(n: usize, distribution: usize, seed: u64) -> Vec<Input> {
    let mut r = Random(seed);
    (0..n)
        .map(|index| {
            let q = match distribution {
                0 => r.quat(),
                1 => Quat::from_axis_angle(V3::Y, r.unit() * 0.05),
                2 => r.quat().conjugate(),
                3 => {
                    let q = r.quat();
                    let len = (f64::from(q.x).powi(2) + f64::from(q.y).powi(2) + f64::from(q.z).powi(2)).sqrt();
                    Quat {
                        x: (f64::from(q.x) / len) as f32,
                        y: (f64::from(q.y) / len) as f32,
                        z: (f64::from(q.z) / len) as f32,
                        w: 0.0,
                    }
                }
                4 => r.quat(),
                5 if index % 5 == 0 => Quat::IDENTITY,
                5 if index % 5 == 1 => Quat { w: -1.0, ..Quat::IDENTITY },
                5 => r.quat(),
                _ => unreachable!(),
            };
            let v = match distribution {
                4 => V3::new(q.x, q.y, q.z) * (r.unit() * 20.0 - 10.0),
                5 if index % 5 == 2 => V3::ZERO,
                _ => r.vec(),
            };
            Input { q, v }
        })
        .collect()
}
