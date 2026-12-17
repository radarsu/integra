//! Roof tiles fallen loose on the ground (from a roof that slid or burned): concave pan tiles and
//! round cap tiles lying every which way, some broken short, some on their backs, some on others
//! (from a seed).
//!
//! **Frame.** Scattered over a disc `radius` metres round the origin, lying on y = 0 (up to
//! `lift` above it).

use integra_math::vec::*;
use serde::Deserialize;

use crate::math::hash01;
use crate::sweep::{Path, Sweep};
use crate::{Generator, Lod, Mesh};

/// Loose tiles (see the module docs).
///
/// Levels: near, each tile's curve in four facets; mid, in two; far, none (too small to see).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loose {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub count: u32,
    pub radius: f32,
    /// The share of them that are round caps (the rest pans).
    #[serde(default = "Loose::default_caps")]
    pub caps: f32,
    /// The share of them broken short.
    #[serde(default = "Loose::default_broken")]
    pub broken: f32,
    /// The share of them lying on their backs.
    #[serde(default = "Loose::default_flipped")]
    pub flipped: f32,
    /// How far over each may lie, degrees at most.
    #[serde(default = "Loose::default_tilt")]
    pub tilt: f32,
    /// How high above the ground some lie (on rubble, on each other), metres at most.
    #[serde(default)]
    pub lift: f32,
    /// A pan's width and a tile's length, metres.
    #[serde(default = "Loose::default_tile")]
    pub tile: [f32; 2],
    /// A cap's radius, metres.
    #[serde(default = "Loose::default_cap")]
    pub cap: f32,
    #[serde(default)]
    pub seed: u32,
}

impl Loose {
    fn default_caps() -> f32 {
        0.35
    }
    fn default_broken() -> f32 {
        0.4
    }
    fn default_flipped() -> f32 {
        0.3
    }
    fn default_tilt() -> f32 {
        14.0
    }
    fn default_tile() -> [f32; 2] {
        [0.27, 0.3]
    }
    fn default_cap() -> f32 {
        0.075
    }

    /// `count` tiles over a disc `radius` round with every default.
    pub fn scattered(count: u32, radius: f32) -> Loose {
        Loose {
            note: None,
            count,
            radius,
            caps: Loose::default_caps(),
            broken: Loose::default_broken(),
            flipped: Loose::default_flipped(),
            tilt: Loose::default_tilt(),
            lift: 0.0,
            tile: Loose::default_tile(),
            cap: Loose::default_cap(),
            seed: 0,
        }
    }

    /// A tile's section `(x, y)`, counter-clockwise, its hollow up: a pan's shallow curve or a
    /// cap's half round, `n` facets, 16 mm thick.
    fn section(&self, cap: bool, n: usize) -> Vec<[f32; 2]> {
        let th = 0.016;
        let mut out = Vec::with_capacity(2 * n + 2);
        if cap {
            let r = self.cap;
            for k in 0..=n {
                let a = std::f32::consts::PI * k as f32 / n as f32;
                out.push([r * a.cos(), r * a.sin()]);
            }
            for k in (0..=n).rev() {
                let a = std::f32::consts::PI * k as f32 / n as f32;
                out.push([(r - th) * a.cos(), (r - th) * a.sin()]);
            }
        } else {
            let (hw, sag) = (self.tile[0] * 0.5, 0.035);
            let top: Vec<[f32; 2]> = (0..=n)
                .map(|k| {
                    let u = 2.0 * k as f32 / n as f32 - 1.0;
                    [hw * u, sag * u * u]
                })
                .collect();
            out.extend(top.iter().map(|p| [p[0], p[1] - th]));
            out.extend(top.iter().rev());
        }
        out
    }
}

impl Generator for Loose {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        if lod == Lod::Far {
            return mesh;
        }
        let n = if lod == Lod::Near { 4 } else { 2 };
        let (pan, cap) = (self.section(false, n), self.section(true, n));
        for k in 0..self.count as i32 {
            let r = |key: i32| hash01(k, key, self.seed);
            let (a, d) = (std::f32::consts::TAU * r(0), self.radius * r(1).sqrt());
            let is_cap = r(2) < self.caps;
            let length = self.tile[1] * if r(3) < self.broken { 0.45 + 0.4 * r(4) } else { 1.0 };
            let heading = r(5) * std::f32::consts::TAU;
            let t = [heading.sin(), 0.0, heading.cos()];
            // Tilted about its length and across it, at most `tilt`; on its back if flipped.
            let (roll, pitch) =
                ((2.0 * r(6) - 1.0) * self.tilt.to_radians(), (2.0 * r(7) - 1.0) * self.tilt.to_radians());
            let side = cross(UP, t);
            let mut up = add(scale(UP, roll.cos()), scale(side, roll.sin()));
            if r(8) < self.flipped {
                up = scale(up, -1.0);
            }
            let t = normalize_or(add(scale(t, pitch.cos()), scale(UP, pitch.sin())), t);
            // On its back a cap's crown and a pan's hollow lie on the ground.
            let rest = match (is_cap, r(8) < self.flipped) {
                (true, true) => self.cap,
                (true, false) => 0.0,
                (false, _) => 0.016,
            };
            let lift = self.lift * r(9) * r(9);
            let mid = [a.sin() * d, rest + lift + 0.004, a.cos() * d];
            let half = scale(t, length * 0.5);
            let sweep = Sweep {
                up,
                ..Sweep::of(
                    if is_cap { cap.clone() } else { pan.clone() },
                    Path::Points(vec![sub(mid, half), add(mid, half)]),
                )
            };
            mesh.append(&sweep.mesh(lod, material));
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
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
    fn loose_tiles_lie_on_the_ground_round_their_origin_and_face_out() {
        let tiles = Loose { seed: 5, lift: 0.1, ..Loose::scattered(12, 1.3) };
        let [near, mid, far] = tiles.lods(0).0;
        assert!(near.triangles() > mid.triangles() && mid.triangles() > 0 && far.is_empty());
        for mesh in [&near, &mid] {
            assert!(agreeing(mesh) > 0.97, "{}", agreeing(mesh));
            let (lo, hi) = mesh.bounds();
            assert!(lo[1] > -0.1 && hi[1] < 0.35, "{lo:?} {hi:?}");
            assert!(lo[0] > -1.5 && hi[0] < 1.5 && lo[2] > -1.5 && hi[2] < 1.5, "{lo:?} {hi:?}");
        }
        // Each tile its own closed piece: a pan or a cap, its section swept and capped.
        assert_eq!(near.triangles(), 12 * (10 * 2 + 2 * 8));
    }
}
