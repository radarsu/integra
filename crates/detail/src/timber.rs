//! A squared timber between two points: a post, a beam, a rafter, a board, a bar, an iron strap.
//! Its arrises chamfered near; each end sawn square or snapped, the break a cluster of slivers of
//! its grain, uneven and splayed (from a seed); a row of studs or nail heads along one face.
//!
//! **Frame.** The kit's own, so it may lie at any angle: the timber runs from `from` to `to` (the
//! middles of its ends), its depth (`size[1]`) along `up` made square to it, its width
//! (`size[0]`) across both.

use integra_math::vec::*;
use serde::Deserialize;

use crate::math::hash01;
use crate::shape::{Loft, Shaper};
use crate::{Generator, Lod, Mesh};

/// A timber `size` across from `from` to `to` (see the module docs).
///
/// Levels: near, its section chamfered, a snapped end's slivers each a tapering splinter, its
/// studs; mid, square, a snapped end cut ragged (its corners at uneven lengths, out as far as the
/// slivers reach), no studs; far, as mid.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timber {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    pub from: [f32; 3],
    pub to: [f32; 3],
    /// Across, and along `up`, metres.
    pub size: [f32; 2],
    /// Which way its depth faces (default +y; a timber standing along it, +z).
    #[serde(default = "Timber::default_up")]
    pub up: [f32; 3],
    /// How far its arrises are cut back near, metres (default: 7% of its smaller side; at most
    /// under a quarter of it).
    #[serde(default)]
    pub chamfer: Option<f32>,
    /// Whether each end (at `from`, at `to`) is snapped off rather than sawn.
    #[serde(default)]
    pub snapped: [bool; 2],
    /// The longest sliver out of a snapped end, metres (default 0.45); at most a quarter of its
    /// length.
    #[serde(default)]
    pub splinter: Option<f32>,
    /// How many slivers a snapped end breaks into.
    #[serde(default = "Timber::default_slivers")]
    pub slivers: u32,
    /// Studs (round iron heads, nails) in a row down the middle of its face towards `up`, evenly,
    /// half a step in from its ends.
    #[serde(default)]
    pub studs: u32,
    /// A stud's radius, metres.
    #[serde(default = "Timber::default_stud")]
    pub stud: f32,
    #[serde(default)]
    pub seed: u32,
}

impl Timber {
    fn default_up() -> [f32; 3] {
        [0.0, 1.0, 0.0]
    }
    fn default_slivers() -> u32 {
        9
    }
    fn default_stud() -> f32 {
        0.018
    }

    /// A sawn timber from `from` to `to`, `size` across, with every default.
    pub fn between(from: [f32; 3], to: [f32; 3], size: [f32; 2]) -> Timber {
        Timber {
            note: None,
            from,
            to,
            size,
            up: Timber::default_up(),
            chamfer: None,
            snapped: [false; 2],
            splinter: None,
            slivers: Timber::default_slivers(),
            studs: 0,
            stud: Timber::default_stud(),
            seed: 0,
        }
    }

    /// Its axes: along it (from `from` to `to`), across, and along `up` made square; its length.
    fn axes(&self) -> ([f32; 3], [f32; 3], [f32; 3], f32) {
        let d = sub(self.to, self.from);
        let len = length(d);
        let t = normalize_or(d, UP);
        let x = cross(self.up, t);
        let x = if length(x) >= 1e-4 {
            normalize_or(x, UP)
        } else if t[2].abs() < 0.99 {
            normalize_or(cross([0.0, 0.0, 1.0], t), UP)
        } else {
            perpendicular(t)
        };
        (t, x, cross(t, x), len)
    }

    /// The longest sliver, metres.
    fn reach(&self, len: f32) -> f32 {
        self.splinter.unwrap_or(0.45).min(len * 0.25).max(0.0)
    }
}

/// A rectangle `hx` by `hy` round 0, its corners cut `c`, counter-clockwise.
fn section(hx: f32, hy: f32, c: f32) -> Vec<[f32; 2]> {
    if c <= 1e-4 {
        return vec![[hx, -hy], [hx, hy], [-hx, hy], [-hx, -hy]];
    }
    vec![
        [hx, -hy + c],
        [hx, hy - c],
        [hx - c, hy],
        [-hx + c, hy],
        [-hx, hy - c],
        [-hx, -hy + c],
        [-hx + c, -hy],
        [hx - c, -hy],
    ]
}

impl Generator for Timber {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let (t, x, y, len) = self.axes();
        let (w, d) = (self.size[0].max(1e-4), self.size[1].max(1e-4));
        if len < 1e-4 {
            return mesh;
        }
        let near = lod == Lod::Near;
        let chamfer = if near { self.chamfer.unwrap_or(0.07 * w.min(d)).clamp(0.0, 0.225 * w.min(d)) } else { 0.0 };
        let sec = section(w * 0.5, d * 0.5, chamfer);
        let reach = self.reach(len);
        let seed = self.seed;
        // An end's ring: sawn square, or (coarser than near) snapped ragged, out along `out`.
        let ring = |at: [f32; 3], end: usize, out: f32| -> Vec<[f32; 3]> {
            sec.iter()
                .enumerate()
                .map(|(k, &p)| {
                    let q = on(at, x, p[0], y, p[1]);
                    if !near && self.snapped[end] {
                        let h = hash01(k as i32, end as i32 + 11, seed);
                        add(q, scale(t, out * reach * 0.7 * h * h))
                    } else {
                        q
                    }
                })
                .collect()
        };
        let rings = vec![ring(self.from, 0, -1.0), ring(self.to, 1, 1.0)];
        let mut s = Shaper { mesh: &mut mesh, material };
        s.loft(
            &rings,
            &Loft {
                closed: true,
                sharp_around: vec![true; sec.len()],
                sharp_along: vec![true, true],
                around_is_u: false,
                along_level: true,
                flip: false,
            },
        );
        let mut start = rings[0].clone();
        start.reverse();
        s.polygon(&start, None);
        s.polygon(&rings[1], None);
        if near {
            for (end, at, ex, ez) in [(0, self.from, scale(x, -1.0), scale(t, -1.0)), (1, self.to, x, t)] {
                if self.snapped[end] && reach > 0.0 {
                    slivers(&mut s, at, ex, y, ez, w, d, self.slivers, reach, (seed, end as i32));
                }
            }
            if self.studs > 0 {
                let step = len / self.studs as f32;
                let r = self.stud;
                for k in 0..self.studs {
                    let c = on(self.from, t, step * (k as f32 + 0.5), y, d * 0.5);
                    let disc = |c: [f32; 3], radius: f32| -> Vec<[f32; 3]> {
                        (0..5)
                            .map(|i| {
                                let a = i as f32 / 5.0 * std::f32::consts::TAU;
                                on(c, t, radius * a.cos(), x, radius * a.sin())
                            })
                            .collect()
                    };
                    let head = vec![disc(add(c, scale(y, -0.002)), r), disc(add(c, scale(y, r * 0.8)), r * 0.72)];
                    s.loft(
                        &head,
                        &Loft { closed: true, sharp_along: vec![true, true], along_level: true, ..Loft::default() },
                    );
                    s.polygon(&head[1], None);
                }
            }
        }
        mesh
    }
}

/// A snapped end's slivers out of the end face at `at` (its section `w` across `ex`, `d` along
/// `ey`; out along `ez`): a grid of them, each a splinter tapering to its tip, of uneven lengths
/// up to `reach`, a little splayed.
#[allow(clippy::too_many_arguments)]
fn slivers(
    s: &mut Shaper,
    at: [f32; 3],
    ex: [f32; 3],
    ey: [f32; 3],
    ez: [f32; 3],
    w: f32,
    d: f32,
    n: u32,
    reach: f32,
    (seed, end): (u32, i32),
) {
    let n = n.max(1) as usize;
    let cols = ((n as f32 * w / d.max(1e-3)).sqrt().round() as usize).max(2);
    let rows = n.div_ceil(cols).max(1);
    let (sw, sd) = (w / cols as f32, d / rows as f32);
    let r = |k: usize, salt: i32| hash01(k as i32 + 97 * end, salt, seed);
    let mut k = 0;
    for i in 0..cols {
        for j in 0..rows {
            if k >= n {
                return;
            }
            let h = r(k, 1);
            let ln = reach * (0.25 + 0.75 * h * h);
            let x0 = -w * 0.5 + sw * (i as f32 + 0.5) + sw * 0.25 * (r(k, 2) - 0.5);
            let y0 = -d * 0.5 + sd * (j as f32 + 0.5) + sd * 0.25 * (r(k, 3) - 0.5);
            let splay = 0.18 * (r(k, 4) - 0.5);
            let (c, sn) = (splay.cos(), splay.sin());
            // Turned about the end's ey by the splay.
            let gx = sub(scale(ex, c), scale(ez, sn));
            let gz = add(scale(ez, c), scale(ex, sn));
            let (hw, hd) = (sw * (0.55 + 0.4 * r(k, 5)) * 0.5, sd * (0.6 + 0.35 * r(k, 6)) * 0.5);
            let base = add(on(at, ex, x0, ey, y0), scale(ez, -0.02));
            let tip = add(base, scale(gz, ln));
            let ring = |o: [f32; 3], a: f32, b: f32| -> Vec<[f32; 3]> {
                [[a, -b], [a, b], [-a, b], [-a, -b]].iter().map(|p| on(o, gx, p[0], ey, p[1])).collect()
            };
            let rings = vec![ring(base, hw, hd), ring(tip, hw * 0.4, hd * 0.7)];
            s.loft(
                &rings,
                &Loft {
                    closed: true,
                    sharp_around: vec![true; 4],
                    sharp_along: vec![true, true],
                    along_level: true,
                    ..Loft::default()
                },
            );
            s.polygon(&rings[1], None);
            k += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many of a mesh's triangles face the way their vertices' normals do.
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

    fn snapped() -> Timber {
        Timber {
            snapped: [true, false],
            studs: 4,
            seed: 3,
            up: [0.0, 0.0, 1.0],
            ..Timber::between([2.4, 0.2, 0.6], [1.5, 3.7, 1.1], [0.5, 0.5])
        }
    }

    #[test]
    fn a_timber_faces_out_and_is_coarser_away() {
        for timber in [snapped(), Timber::between([0.0, 0.0, 0.0], [0.0, 0.0, -2.0], [0.2, 0.05])] {
            let [near, mid, far] = timber.lods(0).0;
            for mesh in [&near, &mid, &far] {
                assert!(!mesh.is_empty());
                assert!(agreeing(mesh) > 0.97, "{}", agreeing(mesh));
                assert!(mesh.vertices.iter().all(|v| v.position.iter().chain(&v.normal).all(|c| c.is_finite())));
            }
            assert!(near.triangles() >= mid.triangles() && mid.triangles() >= far.triangles());
        }
    }

    #[test]
    fn a_square_timber_is_a_box_between_its_points() {
        let timber = Timber {
            chamfer: Some(0.0),
            up: [0.0, 0.0, 1.0],
            ..Timber::between([1.0, 0.0, 0.0], [1.0, 3.0, 0.0], [0.4, 0.2])
        };
        let mesh = timber.mesh(Lod::Near, 0);
        assert_eq!(mesh.triangles(), 12);
        let (lo, hi) = mesh.bounds();
        // Upright: its width across x, its depth along up (z).
        for (a, b) in lo.iter().zip([0.8, 0.0, -0.1]).chain(hi.iter().zip([1.2, 3.0, 0.1])) {
            assert!((a - b).abs() < 1e-4, "{lo:?} {hi:?}");
        }
    }

    #[test]
    fn a_snapped_end_splinters_out_beyond_it_and_a_sawn_one_does_not() {
        let timber = snapped();
        let (t, _, _, len) = timber.axes();
        let along = |m: &Mesh| {
            m.vertices
                .iter()
                .map(|v| dot(sub(v.position, timber.from), t))
                .fold((f32::MAX, f32::MIN), |(a, b), s| (a.min(s), b.max(s)))
        };
        let near = timber.mesh(Lod::Near, 0);
        let (lo, hi) = along(&near);
        assert!(lo < -0.1 && lo >= -0.45 - 1e-3, "slivers out of the snapped end: {lo}");
        assert!((hi - len).abs() < 0.02, "the sawn end stays: {hi} {len}");
        let far = timber.mesh(Lod::Far, 0);
        assert!(along(&far).0 <= 0.0 && along(&far).0 > lo - 1e-3, "the far end ragged, within the slivers");
        // Studs near only, on the face towards up.
        let plain = Timber { studs: 0, ..snapped() };
        assert_eq!(near.triangles() - plain.mesh(Lod::Near, 0).triangles(), 4 * 13);
        assert_eq!(timber.mesh(Lod::Mid, 0).triangles(), 12);
    }

    #[test]
    fn a_timber_reads_from_a_kit() {
        let kit = crate::Kit::from_json(
            r##"{"name":"t","slots":{"wood":{"preview":{"color":"#555555"}}},"lods":[10,30],"budget":[400,40,40],
            "parts":[{"slot":"wood","shape":{"timber":{"from":[0,0,0],"to":[0,2,0],"size":[0.3,0.3],"snapped":[false,true],"seed":4}}}]}"##,
        )
        .expect("parses");
        let lods = kit.build(&|_| None, crate::Parts::All).expect("builds");
        kit.check_budget(&lods).expect("within its budget");
    }
}
