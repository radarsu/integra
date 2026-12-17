//! A tiled coping along a wall's top (a dobei's, a garden or temple wall's): two short slopes of
//! pan tiles lapping in courses, round caps over their joints down to the eaves on both faces,
//! each ending in its round end, a ridge of stacked flat tiles under a round cap.
//!
//! **Frame.** Along x, centred on 0, `length` long; across z, centred; y = 0 the top of the wall
//! it sits on (`wall` thick), its eaves out to `width` / 2 either side, a little below it.
//! Neighbours edge to edge read as one coping: the caps are fitted to the length, so their pitch
//! runs on across the join.

use integra_math::vec::*;
use serde::Deserialize;

use crate::math::hash01;
use crate::shape::{Loft, Shaper, corners};
use crate::sweep::{Path, Sweep};
use crate::{Generator, Lod, Mesh};

/// A coping (see the module docs).
///
/// Levels: near, the slopes stepping at each course, the ridge's tiles and cap, every cap tile;
/// mid and far, its silhouette alone (slopes, ridge), the caps left to the material's pattern.
///
/// A few caps in a paler tile: a second coping over the same length in that material, with the
/// same `seed`, `caps_only` and the `share` the first leaves out.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coping {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub length: f32,
    /// From eave to eave, metres.
    #[serde(default = "Coping::default_width")]
    pub width: f32,
    /// The thickness of the wall under it, metres.
    #[serde(default = "Coping::default_wall")]
    pub wall: f32,
    /// The eave's front: its foot and its top, y.
    #[serde(default = "Coping::default_eave")]
    pub eave: [f32; 2],
    /// How far each slope rises from its eave to the ridge, metres.
    #[serde(default = "Coping::default_rise")]
    pub rise: f32,
    /// Courses of pans up each slope.
    #[serde(default = "Coping::default_courses")]
    pub courses: u32,
    /// The ridge's width, metres.
    #[serde(default = "Coping::default_ridge")]
    pub ridge: f32,
    /// A cap tile's radius, and the pitch they are laid at (fitted to the length), metres.
    #[serde(default = "Coping::default_cap")]
    pub cap: f32,
    #[serde(default = "Coping::default_pitch")]
    pub pitch: f32,
    /// Which cap tiles it lays: those whose random number (from `seed`) falls in [from, to).
    #[serde(default = "Coping::default_share")]
    pub share: [f32; 2],
    /// Its caps alone, near, without slopes or ridge (another coping's paler caps).
    #[serde(default)]
    pub caps_only: bool,
    #[serde(default)]
    pub seed: u32,
}

impl Coping {
    fn default_width() -> f32 {
        1.1
    }
    fn default_wall() -> f32 {
        0.6
    }
    fn default_eave() -> [f32; 2] {
        [-0.045, 0.01]
    }
    fn default_rise() -> f32 {
        0.225
    }
    fn default_courses() -> u32 {
        3
    }
    fn default_ridge() -> f32 {
        0.3
    }
    fn default_cap() -> f32 {
        0.062
    }
    fn default_pitch() -> f32 {
        0.25
    }
    fn default_share() -> [f32; 2] {
        [0.0, 1.0]
    }

    /// A coping `length` long with every default.
    pub fn along(length: f32) -> Coping {
        Coping {
            note: None,
            length,
            width: Coping::default_width(),
            wall: Coping::default_wall(),
            eave: Coping::default_eave(),
            rise: Coping::default_rise(),
            courses: Coping::default_courses(),
            ridge: Coping::default_ridge(),
            cap: Coping::default_cap(),
            pitch: Coping::default_pitch(),
            share: Coping::default_share(),
            caps_only: false,
            seed: 0,
        }
    }

    /// Its measures: the eave's reach, the slopes' top (where the ridge stands), the ridge's
    /// foot's height, the slope (rise per metre in), a course's step.
    fn measures(&self) -> (f32, f32, f32, f32, f32) {
        let eave = (self.width * 0.5).max(self.wall * 0.5 + 0.02);
        let top = (self.ridge * 0.47).min(eave - 0.05);
        let slope = self.rise / (eave - top);
        (eave, top, self.eave[1] + self.rise, slope, 0.022)
    }

    /// The slab's height at `z` out from the middle (one slope's plane, before its courses step).
    fn plane(&self, z: f32) -> f32 {
        let (eave, _, _, slope, _) = self.measures();
        self.eave[1] + (eave - z.abs()) * slope
    }

    /// The near slab's section `(z, y)`: the +z slope from the ridge down in its courses to its
    /// eave and in under it to the wall's face; then the −z slope's, mirrored.
    fn slab(&self) -> Vec<[f32; 2]> {
        let (eave, top, ridge_y, _, st) = self.measures();
        let c = self.courses.max(1);
        let mut side = vec![[top, ridge_y + (c - 1) as f32 * st]];
        for k in (1..c).rev() {
            let z = eave - k as f32 * (eave - top) / c as f32;
            side.push([z, self.plane(z) + k as f32 * st]);
            side.push([z, self.plane(z) + (k - 1) as f32 * st]);
        }
        side.extend([[eave, self.eave[1]], [eave, self.eave[0]], [self.wall * 0.5, 0.0]]);
        let mut out = side.clone();
        out.extend(side.iter().rev().map(|p| [-p[0], p[1]]));
        out
    }

    /// The ridge's section `(z, y)` near: stacked flat tiles under a round cap.
    fn ridge_section(&self) -> Vec<[f32; 2]> {
        let (_, _, ridge_y, _, st) = self.measures();
        let foot = ridge_y + (self.courses.max(1) - 1) as f32 * st - 0.01;
        let (hw, r) = (self.ridge * 0.5, self.ridge * 0.24);
        let base = foot + 0.039;
        let mut side = vec![[hw, foot], [hw, foot + 0.045], [hw - 0.02, foot + 0.05], [hw - 0.02, base]];
        side.extend([0.0f32, 45.0].map(|a| [r * a.to_radians().cos(), base + r * a.to_radians().sin()]));
        let mut out = side.clone();
        out.push([0.0, base + r]);
        out.extend(side.iter().rev().map(|p| [-p[0], p[1]]));
        out
    }

    /// Its silhouette's section `(z, y)`, slopes and ridge as one.
    fn silhouette(&self) -> Vec<[f32; 2]> {
        let (eave, _, ridge_y, _, _) = self.measures();
        let (hw, top) = (self.ridge * 0.5, self.ridge_section().iter().fold(0.0f32, |m, p| m.max(p[1])));
        let side = [[eave + 0.01, self.eave[0]], [eave + 0.01, self.eave[1]], [hw, ridge_y + 0.02], [hw, top - 0.09]];
        let mut out: Vec<[f32; 2]> = side.to_vec();
        out.push([0.0, top]);
        out.extend(side.iter().rev().map(|p| [-p[0], p[1]]));
        out.push([0.0, 0.0]);
        out
    }

    /// A section `(z, y)` swept along its length.
    fn along_x(&self, section: &[[f32; 2]], crease: f32, lod: Lod, material: u16) -> Mesh {
        // The sweep's section x lies along −z (up × along x); counter-clockwise there.
        let mut sec: Vec<[f32; 2]> = section.iter().map(|p| [-p[0], p[1]]).collect();
        let area: f32 = (0..sec.len())
            .map(|k| {
                let (a, b) = (sec[k], sec[(k + 1) % sec.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum();
        if area < 0.0 {
            sec.reverse();
        }
        let half = self.length * 0.5;
        let sweep = Sweep { crease, ..Sweep::of(sec, Path::Points(vec![[-half, 0.0, 0.0], [half, 0.0, 0.0]])) };
        sweep.mesh(lod, material)
    }
}

impl Generator for Coping {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        if self.length <= 0.0 || (self.caps_only && lod != Lod::Near) {
            return mesh;
        }
        if lod != Lod::Near {
            return self.along_x(&self.silhouette(), 20.0, lod, material);
        }
        if !self.caps_only {
            mesh.append(&self.along_x(&self.slab(), 20.0, lod, material));
            mesh.append(&self.along_x(&self.ridge_section(), 50.0, lod, material));
        }
        // The caps, from under the ridge down both slopes to a little past the eaves (where their
        // round ends show), fitted to the length.
        let (eave, top, _, slope, st) = self.measures();
        let r = self.cap;
        let section: Vec<[f32; 2]> = [-50.0f32, 10.0, 65.0, 115.0, 170.0, 230.0]
            .iter()
            .map(|a| [r * a.to_radians().cos(), r * a.to_radians().sin()])
            .collect();
        let sharp = corners(&section, true, 80.0);
        let n = ((self.length / self.pitch.max(0.05)).round() as usize).max(1);
        let pitch = self.length / n as f32;
        let hyp = (1.0 + slope * slope).sqrt();
        let z0 = (top - 0.04).max(0.0);
        let y0 = self.plane(z0) + (self.courses.max(1) - 1) as f32 * st;
        let mut s = Shaper { mesh: &mut mesh, material };
        for j in 0..n {
            let x = -self.length * 0.5 + pitch * (j as f32 + 0.5);
            for (k, side) in [1.0f32, -1.0].into_iter().enumerate() {
                let h = hash01(j as i32, k as i32, self.seed);
                if h < self.share[0] || h >= self.share[1] {
                    continue;
                }
                let a = [x, y0, side * z0];
                let b = [x, self.eave[1] + 0.014 - 0.035 * slope / hyp, side * (eave + 0.035 / hyp)];
                let t = normalize_or(sub(b, a), UP);
                let ex = normalize_or(cross(UP, t), [1.0, 0.0, 0.0]);
                let ey = cross(t, ex);
                let ring =
                    |o: [f32; 3]| -> Vec<[f32; 3]> { section.iter().map(|p| on(o, ex, p[0], ey, p[1])).collect() };
                let rings = vec![ring(a), ring(b)];
                s.loft(
                    &rings,
                    &Loft {
                        closed: true,
                        sharp_around: sharp.clone(),
                        sharp_along: vec![true, true],
                        around_is_u: false,
                        along_level: true,
                        flip: false,
                    },
                );
                s.polygon(&rings[1], None);
            }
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
    fn a_coping_faces_out_keeps_its_silhouette_and_is_coarser_away() {
        let coping = Coping::along(3.1);
        let [near, mid, far] = coping.lods(0).0;
        for mesh in [&near, &mid, &far] {
            assert!(agreeing(mesh) > 0.97, "{}", agreeing(mesh));
        }
        assert!(near.triangles() > mid.triangles() && mid.triangles() >= far.triangles());
        let (a, b) = (near.bounds(), far.bounds());
        for k in 0..3 {
            assert!((a.0[k] - b.0[k]).abs() < 0.06 && (a.1[k] - b.1[k]).abs() < 0.06, "far {b:?} near {a:?}");
        }
        // On a wall 0.6 thick, out to its eaves, 0.38 m over its top.
        assert!((a.1[1] - 0.38).abs() < 0.01 && a.0[1] > -0.06 && (a.1[2] - 0.59).abs() < 0.03, "{a:?}");
        // Its caps fitted to its length, two to each pitch along it (one down each slope).
        let bare = Coping::along(3.1).along_x(&coping.slab(), 20.0, Lod::Near, 0).triangles()
            + coping.along_x(&coping.ridge_section(), 50.0, Lod::Near, 0).triangles();
        assert_eq!(near.triangles() - bare, 12 * 2 * 16);
        // A share of its caps paler: the two copings lay every cap between them, once.
        let tiled = Coping { share: [0.15, 1.0], seed: 7, ..coping.clone() }.mesh(Lod::Near, 0);
        let pale = Coping { share: [0.0, 0.15], caps_only: true, seed: 7, ..coping.clone() };
        let [pale_near, pale_mid, _] = pale.lods(0).0;
        assert!(pale_near.triangles() > 0 && pale_mid.is_empty());
        assert_eq!(tiled.triangles() + pale_near.triangles(), near.triangles());
    }
}
