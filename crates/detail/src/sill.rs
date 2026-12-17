//! A row of dressed stones along a wall's foot (a sill, a kerb): each stone its own length (from a
//! seed), its top edges chamfered, a little lower or off the line than its neighbours, a joint
//! between each. A row in several stone tones is a part per tone, each drawing its `share` of the
//! row's stones (by a number each stone draws from the seed), all from the same seed.
//!
//! **Frame.** Along x, centred on 0, `length` long; across z, centred, `width` wide; from y = 0 up
//! to `height`.

use serde::Deserialize;

use crate::math::hash01;
use crate::sweep::{Path, Sweep};
use crate::{Generator, Lod, Mesh};

/// A row of stones (see the module docs).
///
/// Levels: near, each stone of its share chamfered; mid and far, the whole row as one plain box
/// (whatever its share: a kit draws it from one of its parts).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sill {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub length: f32,
    #[serde(default = "Sill::default_width")]
    pub width: f32,
    #[serde(default = "Sill::default_height")]
    pub height: f32,
    /// A stone's length, shortest and longest, metres (the row's last takes what is left).
    #[serde(default = "Sill::default_stones")]
    pub stones: [f32; 2],
    /// How far its top edges are cut back, metres.
    #[serde(default = "Sill::default_chamfer")]
    pub chamfer: f32,
    /// How much lower a stone may sit, and how far off the line it may stand, metres at most.
    #[serde(default = "Sill::default_uneven")]
    pub uneven: [f32; 2],
    /// Which stones it draws: those whose number (0 to 1, from the seed) is from the first up to
    /// the second.
    #[serde(default = "Sill::default_share")]
    pub share: [f32; 2],
    #[serde(default)]
    pub seed: u32,
}

impl Sill {
    fn default_width() -> f32 {
        0.67
    }
    fn default_height() -> f32 {
        0.3
    }
    fn default_stones() -> [f32; 2] {
        [0.75, 1.2]
    }
    fn default_chamfer() -> f32 {
        0.025
    }
    fn default_uneven() -> [f32; 2] {
        [0.012, 0.005]
    }
    fn default_share() -> [f32; 2] {
        [0.0, 1.0]
    }

    /// A row `length` long with every default.
    pub fn along(length: f32) -> Sill {
        Sill {
            note: None,
            length,
            width: Sill::default_width(),
            height: Sill::default_height(),
            stones: Sill::default_stones(),
            chamfer: Sill::default_chamfer(),
            uneven: Sill::default_uneven(),
            share: Sill::default_share(),
            seed: 0,
        }
    }

    /// Each stone: where it starts and ends along x, and its own number.
    fn stones(&self) -> Vec<(f32, f32, i32)> {
        let half = self.length * 0.5;
        let [short, long] = self.stones;
        let mut out = Vec::new();
        let (mut x, mut k) = (-half, 0);
        while x < half - 0.05 {
            let end = x + short + (long - short) * hash01(k, 0, self.seed);
            let end = if half - end > short * 0.5 { end } else { half };
            out.push((x, end, k));
            x = end;
            k += 1;
        }
        out
    }
}

impl Generator for Sill {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let (hw, h) = (self.width * 0.5, self.height);
        if self.length <= 0.0 || hw <= 0.0 || h <= 0.0 {
            return mesh;
        }
        // A section (z, y) along x: the sweep's section x lies along -z.
        let along = |section: Vec<[f32; 2]>, x0: f32, x1: f32| {
            let section: Vec<[f32; 2]> = section.iter().rev().map(|p| [-p[0], p[1]]).collect();
            Sweep::of(section, Path::Points(vec![[x0, 0.0, 0.0], [x1, 0.0, 0.0]])).mesh(lod, material)
        };
        if lod != Lod::Near {
            let half = self.length * 0.5;
            return along(vec![[-hw, 0.0], [hw, 0.0], [hw, h], [-hw, h]], -half, half);
        }
        let c = self.chamfer.min(hw * 0.4).min(h * 0.4);
        for (x0, x1, k) in self.stones() {
            let n = hash01(k, 1, self.seed);
            if n < self.share[0] || n >= self.share[1] {
                continue;
            }
            let top = h - self.uneven[0] * hash01(k, 2, self.seed);
            let dz = self.uneven[1] * (2.0 * hash01(k, 3, self.seed) - 1.0);
            let section = vec![
                [-hw + dz, 0.0],
                [hw + dz, 0.0],
                [hw + dz, top - c],
                [hw - c + dz, top],
                [-hw + c + dz, top],
                [-hw + dz, top - c],
            ];
            mesh.append(&along(section, x0 + 0.004, x1 - 0.004));
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use integra_math::vec::*;

    use super::*;

    fn agreeing(mesh: &Mesh) -> f32 {
        let mut good = 0;
        for t in mesh.indices.as_chunks::<3>().0 {
            let v = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize]);
            let f = cross(sub(v[1].position, v[0].position), sub(v[2].position, v[0].position));
            let n = [0, 1, 2].map(|k| v[0].normal[k] + v[1].normal[k] + v[2].normal[k]);
            if dot(f, n) > 0.0 {
                good += 1;
            }
        }
        good as f32 / mesh.triangles().max(1) as f32
    }

    #[test]
    fn a_row_fills_its_length_and_its_shares_draw_each_stone_once() {
        let row = Sill { seed: 4, ..Sill::along(9.9) };
        let [near, mid, far] = row.lods(0).0;
        for mesh in [&near, &mid, &far] {
            assert!(agreeing(mesh) > 0.97, "{}", agreeing(mesh));
            let (lo, hi) = mesh.bounds();
            assert!(lo[0] > -4.96 && lo[0] < -4.94 && hi[0] < 4.96 && hi[0] > 4.94, "{lo:?} {hi:?}");
            assert!(lo[1].abs() < 1e-4 && hi[1] <= 0.3 + 1e-4 && (hi[2] - 0.335).abs() < 0.006, "{lo:?} {hi:?}");
        }
        assert!(near.triangles() > mid.triangles() && mid.triangles() == far.triangles());
        // Its stones each 0.75 to 1.2 long, drawn by exactly one of three shares.
        let stones = row.stones();
        assert!(stones[..stones.len() - 1].iter().all(|(a, b, _)| (0.75..=1.2).contains(&(b - a))));
        let shares = [[0.0, 0.45], [0.45, 0.8], [0.8, 1.0]]
            .map(|share| Sill { share, ..row.clone() }.mesh(Lod::Near, 0).triangles());
        assert_eq!(shares.iter().sum::<usize>(), near.triangles());
        assert_eq!(near.triangles(), stones.len() * 20);
    }
}
