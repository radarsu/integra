//! A foundation stone (礎石): a rough boulder sunk in the ground, its top dressed flat where a post
//! stood (a low round seat on some), a second lump of it out to one side on others, so no two
//! outlines match (from a seed).
//!
//! **Frame.** Round the origin, sunk 0.15 m below y = 0, its dressed top 0.16 to 0.22 m above it.

use integra_math::vec::*;
use serde::Deserialize;

use crate::lathe::Lathe;
use crate::math::hash01;
use crate::{Generator, Lod, Mesh};

/// A foundation stone (see the module docs).
///
/// Levels: near, seven flat faces round, its seat and its lump; mid, five faces, no seat or lump;
/// far, a squat four-sided block.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Footstone {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Across its corners, metres.
    #[serde(default = "Footstone::default_size")]
    pub size: f32,
    #[serde(default)]
    pub seed: u32,
}

impl Footstone {
    fn default_size() -> f32 {
        0.72
    }

    /// A stone `size` across with its other fields from `seed`.
    pub fn of(size: f32, seed: u32) -> Footstone {
        Footstone { note: None, size, seed }
    }
}

fn moved(mut mesh: Mesh, by: [f32; 3]) -> Mesh {
    for v in &mut mesh.vertices {
        v.position = add(v.position, by);
    }
    mesh
}

impl Generator for Footstone {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        if self.size <= 0.0 {
            return Mesh::default();
        }
        let r = |key: i32| hash01(key, 0, self.seed);
        let s = self.size / 2.0;
        if lod == Lod::Far {
            let block = vec![[0.0, -0.05], [s, -0.05], [s * 0.84, 0.2], [0.0, 0.24]];
            return Lathe { facets: Some(4), phase: 45.0, ..Lathe::of(block) }.mesh(lod, material);
        }
        let (k, top, phase) = (0.8 + 0.2 * r(0), 0.16 + 0.06 * r(1), 360.0 * r(2));
        // Its rough sides, the dressed top's edge and the top.
        let mut profile = vec![
            [0.0, -0.15],
            [s * k, -0.15],
            [s, top * 0.35],
            [s * 0.97, top * 0.72],
            [s * 0.84, top],
            [s * 0.5, top + 0.01],
        ];
        if lod == Lod::Mid {
            profile.truncate(5);
            profile.push([0.0, top]);
            return Lathe { facets: Some(5), phase, ..Lathe::of(profile) }.mesh(lod, material);
        }
        if r(3) < 0.5 {
            // The low round seat the post stood on.
            profile.extend([[s * 0.46, top + 0.01], [s * 0.44, top + 0.04], [0.0, top + 0.04]]);
        } else {
            profile.push([0.0, top + 0.012]);
        }
        let mut mesh = Lathe { facets: Some(7), phase, ..Lathe::of(profile) }.mesh(lod, material);
        if r(4) >= 0.45 {
            let a = std::f32::consts::TAU * r(5);
            let d = s * (0.45 + 0.2 * r(6));
            let lump = s * (0.55 + 0.2 * r(7));
            let profile = vec![
                [0.0, -0.12],
                [lump, -0.12],
                [lump * 0.9, top * 0.5],
                [lump * 0.45, top * 0.82],
                [0.0, top * 0.85],
            ];
            let lathe = Lathe { sides: [7, 5, 4], phase: 360.0 * r(8), ..Lathe::of(profile) };
            mesh.append(&moved(lathe.mesh(lod, material), [d * a.sin(), 0.0, d * a.cos()]));
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_footstone_sits_round_its_origin_and_is_coarser_away() {
        for seed in 0..12 {
            let stone = Footstone::of(0.76, seed);
            let [near, mid, far] = stone.lods(0).0;
            assert!(near.triangles() > mid.triangles() && mid.triangles() > far.triangles() && !far.is_empty());
            for mesh in [&near, &mid, &far] {
                let (lo, hi) = mesh.bounds();
                assert!(lo[1] >= -0.151 && hi[1] < 0.27, "{seed}: {lo:?} {hi:?}");
                assert!(
                    lo[0] > -0.38 * 1.45 && hi[0] < 0.38 * 1.45 && lo[2] > -0.38 * 1.45 && hi[2] < 0.38 * 1.45,
                    "{seed}: {lo:?} {hi:?}"
                );
            }
        }
        // Other seeds, other stones.
        assert_ne!(
            Footstone::of(0.76, 1).mesh(Lod::Near, 0).bounds(),
            Footstone::of(0.76, 2).mesh(Lod::Near, 0).bounds()
        );
    }
}
