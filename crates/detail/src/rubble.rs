//! A heap of a fallen wall's stones: big angular stones round its foot, smaller ones up its
//! middle and on its top, leaning the way they fell, small stuff spilled round it (from a seed).
//!
//! **Frame.** On the ground (y = 0) round the origin, `radius` metres round and `height` tall.

use integra_math::vec::*;
use serde::Deserialize;

use crate::lathe::Lathe;
use crate::math::hash01;
use crate::soft::Litter;
use crate::{Generator, Lod, Mesh};

/// A heap of stones (see the module docs).
///
/// Levels: near, every stone (each a rough block of a few faces) and the spilled stones; mid, the
/// bigger stones (over 0.38 of its radius across); far, the heap as one rough mound.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rubble {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub radius: f32,
    pub height: f32,
    /// How many big stones (about half round its foot, the rest up its middle and on its top).
    #[serde(default = "Rubble::default_stones")]
    pub stones: u32,
    /// How far its upper stones lean over (x, z), metres: the way the wall fell.
    #[serde(default)]
    pub lean: [f32; 2],
    /// How many small stones spilled round it, near.
    #[serde(default = "Rubble::default_spill")]
    pub spill: u32,
    #[serde(default)]
    pub seed: u32,
}

impl Rubble {
    fn default_stones() -> u32 {
        14
    }
    fn default_spill() -> u32 {
        40
    }

    /// A heap `radius` round and `height` tall with every default.
    pub fn heap(radius: f32, height: f32) -> Rubble {
        Rubble {
            note: None,
            radius,
            height,
            stones: Rubble::default_stones(),
            lean: [0.0; 2],
            spill: Rubble::default_spill(),
            seed: 0,
        }
    }

    /// Each big stone: where it stands, how wide and tall it is, and its own random numbers.
    fn stones(&self) -> Vec<([f32; 3], f32, f32, u32)> {
        let mut out = Vec::new();
        let n = self.stones as f32;
        // Its layers: how high up the heap (a share of its height), how far out (of its
        // radius), how big (of its radius), how many (of all).
        let mut k = 0;
        for (yf, rf, sf, share) in [(0.0f32, 1.0f32, 0.5f32, 0.55f32), (0.36, 0.62, 0.42, 0.3), (0.68, 0.3, 0.34, 0.15)]
        {
            let m = ((n * share) as u32).max(1);
            for i in 0..m {
                let r = |key: i32| hash01(k as i32, key, self.seed);
                let a = std::f32::consts::TAU * (i as f32 + 0.6 * r(0)) / m as f32;
                let rr = self.radius * rf * (0.35 + 0.65 * r(1).sqrt());
                let size = (0.45 + 0.5 * r(2)) * sf * self.radius * 1.6;
                let tall = size * (0.45 + 0.35 * r(3));
                let y = self.height * yf * (1.0 - 0.5 * rr / self.radius) - 0.06;
                let at = [rr * a.sin() + self.lean[0] * yf, y, rr * a.cos() + self.lean[1] * yf];
                out.push((at, size, tall, k));
                k += 1;
            }
        }
        out
    }

    /// A stone `size` across and `tall`: an angular block, a few faces round.
    fn stone(&self, size: f32, tall: f32, k: u32, lod: Lod, material: u16) -> Mesh {
        let r = |key: i32| hash01(k as i32, key + 10, self.seed);
        let s = size * 0.5;
        let (round, top) = (0.75 + 0.25 * r(0), 0.3 + 0.4 * r(1));
        let profile = vec![
            [0.0, 0.0],
            [s * 0.85, 0.0],
            [s, tall * 0.35],
            [s * round, tall * 0.8],
            [s * top, tall],
            [0.0, tall * 1.01],
        ];
        Lathe { facets: Some(5 + (3.0 * r(2)) as u32), phase: 360.0 * r(3), ..Lathe::of(profile) }.mesh(lod, material)
    }
}

fn moved(mut mesh: Mesh, by: [f32; 3]) -> Mesh {
    for v in &mut mesh.vertices {
        v.position = add(v.position, by);
    }
    mesh
}

impl Generator for Rubble {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        if self.radius <= 0.0 || self.height <= 0.0 {
            return mesh;
        }
        let (rad, h) = (self.radius, self.height);
        if lod == Lod::Far {
            // The heap as one rough mound.
            let mound = Lathe {
                facets: Some(7),
                phase: 360.0 * hash01(-1, 0, self.seed),
                ..Lathe::of(vec![[0.0, 0.0], [rad * 1.05, 0.0], [rad * 0.7, h * 0.55], [rad * 0.25, h], [0.0, h]])
            };
            return moved(mound.mesh(lod, material), [self.lean[0] * 0.3, 0.0, self.lean[1] * 0.3]);
        }
        for (at, size, tall, k) in self.stones() {
            if lod == Lod::Near || size > rad * 0.38 {
                mesh.append(&moved(self.stone(size, tall, k, lod, material), at));
            }
        }
        if lod == Lod::Near && self.spill > 0 {
            let spill = Litter {
                note: None,
                count: self.spill,
                radius: rad * 1.25,
                size: [0.08, 0.22],
                height: 0.5,
                curl: 0.0,
                seed: self.seed as u64 ^ 0x7275_6262,
            };
            mesh.append(&spill.mesh(lod, material));
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_heap_stands_round_its_origin_and_keeps_its_mound_away() {
        let heap = Rubble { stones: 16, lean: [0.3, 0.4], seed: 3, ..Rubble::heap(1.6, 1.7) };
        let [near, mid, far] = heap.lods(0).0;
        assert!(near.triangles() > mid.triangles() && mid.triangles() > far.triangles() && !far.is_empty());
        for mesh in [&near, &mid, &far] {
            let (lo, hi) = mesh.bounds();
            assert!(lo[1] > -0.1 && hi[1] < 1.7 * 1.2, "{lo:?} {hi:?}");
            assert!(
                lo[0] > -1.6 * 1.6 && hi[0] < 1.6 * 1.6 && lo[2] > -1.6 * 1.6 && hi[2] < 1.6 * 1.6,
                "{lo:?} {hi:?}"
            );
        }
        // Other seeds, other heaps.
        let other = Rubble { seed: 4, ..heap.clone() }.mesh(Lod::Near, 0);
        assert_ne!(other.bounds(), near.bounds());
    }
}
