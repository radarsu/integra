//! A plastered wall's coat: a flat plate pierced by openings (loopholes, square or triangular),
//! where its plaster has fallen holed raggedly, and its end broken off if the wall is. A wall
//! plastered in coats is a part per coat, all from the same seed so they agree: the finish coat
//! (its fallen patches whole, its openings' edges cut back), the coat under it (`under`: a
//! smaller, deeper hole inside some of the patches) and the core through the wall (`faces`:
//! both; openings only).
//!
//! **Frame.** The plate runs along x, centred on 0, from `height[0]` up to `height[1]`, and from
//! `depth[0]` to `depth[1]` along z, facing +z (`faces`: its back, the side lying on the wall, is
//! not drawn). A coat on the wall's other face is the same coat facing -z (`"faces": "back"`,
//! its depth negative), its openings and patches where they are given, so openings through the
//! wall are the same list in every coat.

use serde::Deserialize;

use crate::math::hash01;
use crate::shape::{Loft, Shaper, corners};
use crate::{Generator, Lod, Mesh};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Opening {
    /// A square, `size` from its middle to each side.
    Square,
    /// A triangle standing on its base, `size` from its middle to its apex.
    Triangle,
}

/// Which of a plate's two broad faces are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Faces {
    /// Its face at `depth[1]`, towards +z (a coat on a wall's front).
    #[default]
    Front,
    /// Its face at `depth[0]`, towards -z (a coat on a wall's back).
    Back,
    /// Both (a core seen from either side of the wall).
    Both,
}

/// A row of openings, `count` of them `step` apart along x from the first at `at` (x, y).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Openings {
    pub shape: Opening,
    pub size: f32,
    pub at: [f32; 2],
    #[serde(default)]
    pub step: f32,
    #[serde(default = "one")]
    pub count: u32,
}

fn one() -> u32 {
    1
}

/// A coat of plaster (see the module docs).
///
/// Levels: near, every opening and each fallen patch's ragged outline; mid, the same holes in
/// coarser outlines; far, the plate whole (its end still broken), no holes.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plaster {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Along x, centred on 0, metres.
    pub length: f32,
    /// Its foot and its top, y.
    pub height: [f32; 2],
    /// Its back and its face, z.
    pub depth: [f32; 2],
    #[serde(default)]
    pub openings: Vec<Openings>,
    /// How much further this coat's edge stands back round each opening, metres.
    #[serde(default)]
    pub flare: f32,
    /// Where the plaster has fallen: `[x, y, half width, half height]` of each patch, a ragged
    /// hole round it (apart from each other and the openings, within the plate).
    #[serde(default)]
    pub fallen: Vec<[f32; 4]>,
    /// The coat under the finish: each fallen patch's deeper hole, smaller, in most of them.
    #[serde(default)]
    pub under: bool,
    /// Its +x end broken off, raggedly, along a line `[x, y, x, y]` from its foot up to its top
    /// (in the plate's own x and y; above and below it the break stands upright): every coat of
    /// one wall given the same line and seed breaks along the same ragged edge.
    #[serde(default)]
    pub broken: Option<[f32; 4]>,
    /// How much further back from the break this coat has fallen, metres (more at random).
    #[serde(default)]
    pub back: f32,
    #[serde(default)]
    pub faces: Faces,
    #[serde(default)]
    pub seed: u32,
}

/// A hole: its top and its bottom edges as chains of points along x, from its left end to its
/// right.
struct Hole {
    top: Vec<[f32; 2]>,
    bottom: Vec<[f32; 2]>,
}

impl Hole {
    /// Its outline, counter-clockwise, its ends' shared points once.
    fn outline(&self) -> Vec<[f32; 2]> {
        let mut out: Vec<[f32; 2]> = self.bottom.clone();
        out.extend(self.top.iter().rev());
        dedupe(out)
    }
}

/// The chain's height at `x`.
fn chain_at(chain: &[[f32; 2]], x: f32) -> f32 {
    for w in chain.windows(2) {
        let ([x0, y0], [x1, y1]) = (w[0], w[1]);
        if x0 <= x && x <= x1 {
            return y0 + (y1 - y0) * if x1 > x0 { (x - x0) / (x1 - x0) } else { 0.0 };
        }
    }
    if x < chain[0][0] { chain[0][1] } else { chain[chain.len() - 1][1] }
}

fn dedupe(points: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    for p in points {
        if out.last().is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > 1e-4) {
            out.push(p);
        }
    }
    while out.len() > 1 && (out[0][0] - out[out.len() - 1][0]).hypot(out[0][1] - out[out.len() - 1][1]) <= 1e-4 {
        out.pop();
    }
    out
}

impl Plaster {
    /// Its openings, each grown by the flare.
    fn openings(&self) -> Vec<Hole> {
        let mut out = Vec::new();
        for row in &self.openings {
            for k in 0..row.count.max(1) {
                let (x, y) = (row.at[0] + row.step * k as f32, row.at[1]);
                let s = row.size + self.flare;
                out.push(match row.shape {
                    Opening::Square => {
                        Hole { top: vec![[x - s, y + s], [x + s, y + s]], bottom: vec![[x - s, y - s], [x + s, y - s]] }
                    }
                    Opening::Triangle => Hole {
                        top: vec![[x - s, y - 0.8 * s], [x, y + s], [x + s, y - 0.8 * s]],
                        bottom: vec![[x - s, y - 0.8 * s], [x + s, y - 0.8 * s]],
                    },
                });
            }
        }
        out
    }

    /// Its fallen patches' holes at `lod` (none far): ragged, broad, their sides broken off
    /// upright-ish; under the finish, a smaller one inside most of them.
    fn patches(&self, lod: Lod) -> Vec<Hole> {
        let m = match (lod, self.under) {
            (Lod::Far, _) => return Vec::new(),
            (Lod::Near, false) => 14,
            (Lod::Near, true) => 10,
            (Lod::Mid, _) => 6,
        };
        let (lo, hi) = (self.height[0] + 0.012, self.height[1] - 0.012);
        let mut out = Vec::new();
        for (k, &[cx, cy, w, h]) in self.fallen.iter().enumerate() {
            let r = |key: i32, i: i32| hash01(k as i32 * 64 + key, i, self.seed);
            let (cx, cy, w, h) = if self.under {
                if r(1, 0) >= 0.7 {
                    continue;
                }
                (cx + 0.1 * w * (r(2, 0) - 0.5), cy - 0.1 * h, w * 0.6, h * 0.6)
            } else {
                (cx, cy, w, h)
            };
            let salt = if self.under { 20 } else { 10 };
            let q = |key: i32, i: i32| r(salt + key, i);
            // The outline's slow wander: a few random values along it, eased between.
            let slow = |key: i32, u: f32| {
                let f = u * 2.999;
                let i = f as i32;
                q(key, i) + (q(key, i + 1) - q(key, i)) * f.fract()
            };
            let (mut top, mut bottom) = (Vec::with_capacity(m + 1), Vec::with_capacity(m + 1));
            for i in 0..=m {
                let u = i as f32 / m as f32;
                let inner = i > 0 && i < m;
                let x = cx - w + 2.0 * w * u + if inner { 0.4 * w / m as f32 * (q(0, i as i32) - 0.5) } else { 0.0 };
                let e = if inner {
                    (1.0 - (2.0 * u - 1.0).abs().powi(3)).max(0.0).sqrt()
                } else {
                    0.35 + 0.4 * q(1, i as i32)
                };
                let t = cy + h * e * (0.55 + 0.6 * slow(2, u)) + 0.045 * (q(3, i as i32) - 0.5);
                let b = cy - h * e * (0.55 + 0.6 * slow(4, u)) + 0.045 * (q(5, i as i32) - 0.5);
                let b = b.clamp(lo, hi - 0.01);
                top.push([x, t.clamp(b + 0.01, hi)]);
                bottom.push([x, b]);
            }
            out.push(Hole { top, bottom });
        }
        out
    }

    /// Its +x end, from its foot up to its top: straight, or broken.
    fn end(&self, lod: Lod) -> Vec<[f32; 2]> {
        let (x0, x1) = (-self.length * 0.5, self.length * 0.5);
        let [y0, y1] = self.height;
        let Some([foot, foot_y, top, top_y]) = self.broken else {
            return vec![[x1, y0], [x1, y1]];
        };
        let n = lod.pick([10, 5, 3]);
        (0..=n)
            .map(|k| {
                let y = y0 + (y1 - y0) * k as f32 / n as f32;
                let t = ((y - foot_y) / (top_y - foot_y).max(1e-3)).clamp(0.0, 1.0);
                // The same break at every level and in every coat (its points sampled from one
                // ragged line), each coat cut back from it.
                let at = |t: f32| {
                    let f = t * 9.0;
                    let i = f as i32;
                    let jag = |i: i32| if i <= 0 || i >= 9 { 0.0 } else { 0.16 * (hash01(i, 3, self.seed) - 0.5) };
                    jag(i) + (jag(i + 1) - jag(i)) * f.fract()
                };
                let x = foot + (top - foot) * t.powf(0.8) + at(t)
                    - self.back * (0.5 + hash01(k as i32, n as i32 + 5, self.seed));
                [x.clamp(x0 + 0.05, x1), y]
            })
            .collect()
    }
}

impl Generator for Plaster {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let x0 = -self.length * 0.5;
        let [y0, y1] = self.height;
        let [z0, z1] = self.depth;
        if self.length <= 0.0 || y1 <= y0 || z1 <= z0 {
            return mesh;
        }
        let mut holes = if lod == Lod::Far { Vec::new() } else { self.openings() };
        holes.extend(self.patches(lod));
        let end = self.end(lod);
        // The rim, counter-clockwise: its foot, its end up, its top back.
        let mut rim = vec![[x0, y0]];
        rim.extend(end.iter().copied());
        rim.push([x0, y1]);
        let rim = dedupe(rim);
        // Its face, one outline: along the top from its end, down a slit to each hole, round it
        // (clockwise) and back up.
        let mut face = vec![[x0, y0]];
        face.extend(end.iter().copied());
        holes.sort_by(|a, b| b.top[0][0].total_cmp(&a.top[0][0]));
        for hole in &holes {
            let xm = (hole.top[0][0] + hole.top[hole.top.len() - 1][0]) * 0.5;
            let ym = chain_at(&hole.top, xm);
            face.extend([[xm, y1], [xm, ym]]);
            face.extend(hole.top.iter().filter(|p| p[0] > xm));
            face.extend(hole.bottom.iter().rev());
            face.extend(hole.top.iter().filter(|p| p[0] < xm));
            face.extend([[xm, ym], [xm, y1]]);
        }
        face.push([x0, y1]);
        let face = dedupe(face);
        let at = |p: [f32; 2], z: f32| [p[0], p[1], z];
        let mut s = Shaper { mesh: &mut mesh, material };
        if self.faces != Faces::Back {
            s.polygon(&face.iter().map(|&p| at(p, z1)).collect::<Vec<_>>(), Some([1.0, 0.0, 0.0]));
        }
        if self.faces != Faces::Front {
            s.polygon(&face.iter().rev().map(|&p| at(p, z0)).collect::<Vec<_>>(), Some([1.0, 0.0, 0.0]));
        }
        // Its edges: the rim facing out, each hole's facing in.
        let edge = |s: &mut Shaper, outline: &[[f32; 2]], inward: bool| {
            let rings =
                vec![outline.iter().map(|&p| at(p, z0)).collect(), outline.iter().map(|&p| at(p, z1)).collect()];
            s.loft(
                &rings,
                &Loft {
                    closed: true,
                    sharp_around: corners(outline, true, 25.0),
                    sharp_along: vec![true, true],
                    around_is_u: true,
                    along_level: true,
                    flip: inward,
                },
            );
        };
        edge(&mut s, &rim, false);
        for hole in &holes {
            edge(&mut s, &hole.outline(), true);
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

    fn wall() -> Plaster {
        Plaster {
            note: None,
            length: 9.0,
            height: [0.3, 2.0],
            depth: [0.27, 0.3],
            openings: vec![
                Openings { shape: Opening::Square, size: 0.1, at: [-3.0, 1.4], step: 3.0, count: 3 },
                Openings { shape: Opening::Triangle, size: 0.13, at: [-1.5, 1.4], step: 3.0, count: 2 },
            ],
            flare: 0.012,
            fallen: vec![[-2.2, 1.7, 0.4, 0.2], [2.2, 1.0, 0.3, 0.25]],
            under: false,
            broken: None,
            back: 0.0,
            faces: Faces::Front,
            seed: 7,
        }
    }

    /// The area of a level's faces facing +z (or -z where `toward` is negative).
    fn facing(mesh: &Mesh, toward: f32) -> f32 {
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = t.map(|i| mesh.vertices[i as usize].position);
                let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
                if n[2] * toward > 0.0 && n[2].abs() > 0.9 * length(n) { n[2].abs() * 0.5 } else { 0.0 }
            })
            .sum()
    }

    #[test]
    fn a_coat_faces_out_and_its_holes_take_its_face_away() {
        let back = Plaster { faces: Faces::Back, depth: [-0.3, -0.27], ..wall() };
        for plaster in [
            wall(),
            Plaster { under: true, ..wall() },
            Plaster { faces: Faces::Both, fallen: vec![], ..wall() },
            back.clone(),
        ] {
            let [near, mid, far] = plaster.lods(0).0;
            let toward = if plaster.faces == Faces::Back { -1.0 } else { 1.0 };
            let face_area = |mesh: &Mesh| facing(mesh, toward);
            for mesh in [&near, &mid, &far] {
                assert!(agreeing(mesh) > 0.97, "{}", agreeing(mesh));
            }
            assert!(near.triangles() >= mid.triangles() && mid.triangles() > far.triangles());
            let whole = 9.0 * 1.7;
            assert!((face_area(&far) - whole).abs() < 1e-2, "far whole: {}", face_area(&far));
            let open = 3.0 * 0.224f32.powi(2) + 2.0 * 0.5 * 0.284 * 0.255;
            assert!(face_area(&near) < whole - open + 1e-3, "{}", face_area(&near));
        }
        // The finish loses more to its patches than the coat under it, which loses more than the
        // core.
        let finish = facing(&wall().mesh(Lod::Near, 0), 1.0);
        let under = facing(&Plaster { under: true, ..wall() }.mesh(Lod::Near, 0), 1.0);
        let core = facing(&Plaster { fallen: vec![], flare: 0.0, ..wall() }.mesh(Lod::Near, 0), 1.0);
        assert!(finish < under && under < core, "{finish} {under} {core}");
        // A back coat faces -z alone, its holes where the front's are.
        assert!(
            facing(&back.mesh(Lod::Near, 0), 1.0) < 1e-6
                && (facing(&back.mesh(Lod::Near, 0), -1.0) - finish).abs() < 1e-3
        );
    }

    #[test]
    fn a_hole_s_edges_face_into_it() {
        let plaster = Plaster {
            fallen: vec![],
            openings: vec![Openings { shape: Opening::Square, size: 0.2, at: [0.0, 1.0], step: 0.0, count: 1 }],
            ..wall()
        };
        let mesh = plaster.mesh(Lod::Near, 0);
        let mut inside = 0;
        for v in &mesh.vertices {
            let p = v.position;
            if p[0].abs() <= 0.22 && (p[1] - 1.0).abs() <= 0.22 && v.normal[2].abs() < 0.5 {
                inside += 1;
                assert!(dot(v.normal, [-p[0], 1.0 - p[1], 0.0]) > 0.0, "{p:?} faces {:?}", v.normal);
            }
        }
        assert!(inside >= 8);
    }

    #[test]
    fn a_broken_end_steps_back_coat_by_coat() {
        let broken = |back: f32| Plaster {
            broken: Some([4.2, 0.3, 3.0, 2.0]),
            back,
            fallen: vec![],
            openings: vec![],
            ..wall()
        };
        let reach = |p: &Plaster| p.mesh(Lod::Near, 0).bounds().1[0];
        assert!(reach(&broken(0.12)) < reach(&broken(0.0)) && reach(&broken(0.0)) < 4.5);
        assert!(broken(0.0).mesh(Lod::Far, 0).bounds().1[0] > 4.0);
    }
}
