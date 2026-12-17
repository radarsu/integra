//! A roof slope's round cap tiles (marugawara) alone, over a slab drawn without them (a `roof`
//! slope untiled): columns of caps from the ridge down to the eave, each course lapping the one
//! below, a round end tile under each at the eave; some slipped off with the years, or stripped
//! from the eave up where a roof is falling in.
//!
//! **Frame.** A [`crate::roof::Roof`] slope's: the eave line along x, centred on 0, at z = 0 and
//! y = 0, rising inwards (towards −z) `rise` over `run` and sagging `sag` in its middle, so a part
//! placed as its slab is (`at`, `yaw`) lies on it.

use integra_math::vec::*;
use serde::Deserialize;

use crate::math::hash01;
use crate::shape::Shaper;
use crate::sweep::{Path, Sweep};
use crate::{Generator, Lod, Mesh};

/// Cap tiles down one slope (see the module docs).
///
/// Levels: near, each column's caps course by course, each lapping the one below, and a round end
/// tile under its eave cap; mid, each column's run of caps unbroken, its end tile coarser; far,
/// none (the slab's pattern draws them).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caps {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Length of the eave line, metres.
    pub width: f32,
    /// How far in from the eave the ridge is, and how high over it, metres.
    pub run: f32,
    pub rise: f32,
    /// How far under the straight slope its middle sags (sori), metres.
    #[serde(default)]
    pub sag: f32,
    /// From one column to the next along the eave, metres (fitted to the width).
    #[serde(default = "Caps::default_pitch")]
    pub pitch: f32,
    /// How far up the slope one course reaches, metres (fitted to the slope).
    #[serde(default = "Caps::default_course")]
    pub course: f32,
    /// A cap's radius, metres.
    #[serde(default = "Caps::default_radius")]
    pub radius: f32,
    /// Whether the eave's caps close in round end tiles.
    #[serde(default = "yes")]
    pub end_tiles: bool,
    /// The share of caps slipped off, each on its own.
    #[serde(default)]
    pub missing: f32,
    /// The share of columns stripped from the eave up (tiles slide off from their eaves first):
    /// a course or more, up to half the slope.
    #[serde(default)]
    pub slid: f32,
    #[serde(default)]
    pub seed: u32,
}

fn yes() -> bool {
    true
}

impl Caps {
    fn default_pitch() -> f32 {
        0.3
    }
    fn default_course() -> f32 {
        0.36
    }
    fn default_radius() -> f32 {
        0.068
    }

    /// Caps over a slope `width` wide, `run` in and `rise` up, with every default.
    pub fn slope(width: f32, run: f32, rise: f32) -> Caps {
        Caps {
            note: None,
            width,
            run,
            rise,
            sag: 0.0,
            pitch: Caps::default_pitch(),
            course: Caps::default_course(),
            radius: Caps::default_radius(),
            end_tiles: true,
            missing: 0.0,
            slid: 0.0,
            seed: 0,
        }
    }

    /// The slope's rise at `e` metres in from the eave (a `roof` slope's, untiled).
    fn rise_at(&self, e: f32) -> f32 {
        let run = self.run.max(1e-4);
        self.rise * e / run - self.sag * (std::f32::consts::PI * (e / run).clamp(0.0, 1.0)).sin()
    }

    /// A point on the slope at `x`, `e` in, `up` over it.
    fn at(&self, x: f32, e: f32, up: f32) -> [f32; 3] {
        [x, self.rise_at(e) + up, -e]
    }

    /// Courses up the slope, and columns along the eave.
    fn layout(&self) -> (usize, Vec<f32>) {
        let courses = ((self.run.hypot(self.rise) / self.course.max(0.05)).round() as usize).max(1);
        let cols = ((self.width / self.pitch.max(0.05)).round() as usize).max(1);
        let half = self.width * 0.5;
        let xs = (0..=cols)
            .map(|j| {
                let x = -half + self.width * j as f32 / cols as f32;
                if x.abs() > half - 0.05 { (half - 0.07).max(0.0).copysign(x) } else { x }
            })
            .collect();
        (courses, xs)
    }

    /// Whether column `j`'s cap in course `c` (from the eave) is still there.
    fn there(&self, j: usize, c: usize, courses: usize) -> bool {
        let (j, c) = (j as i32, c as i32);
        let stripped =
            hash01(j, -1, self.seed) < self.slid && c < 1 + (hash01(j, -2, self.seed) * courses as f32 * 0.5) as i32;
        !stripped && hash01(j, c, self.seed ^ 0x5a5a) >= self.missing
    }
}

impl Generator for Caps {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        if lod == Lod::Far || self.width <= 0.0 || self.run <= 0.0 {
            return mesh;
        }
        let near = lod == Lod::Near;
        let (courses, xs) = self.layout();
        let rc = self.radius;
        let step = rc * 0.32;
        let arc = |segments: usize| -> Vec<[f32; 2]> {
            (0..=segments)
                .map(|k| {
                    let a = std::f32::consts::PI * k as f32 / segments as f32;
                    [rc * a.cos(), rc * a.sin() - rc * 0.3]
                })
                .collect()
        };
        // Mid, a cap is two faces round its top, shaded round.
        let (section, crease) = if near { (arc(4), 75.0) } else { (arc(2), 100.0) };
        let edge = |k: usize| self.run * k as f32 / courses as f32;
        let mut s = Shaper { mesh: &mut mesh, material };
        for (j, &x) in xs.iter().enumerate() {
            let there: Vec<bool> = (0..courses).map(|c| self.there(j, c, courses)).collect();
            let mut c = 0;
            while c < courses {
                if !there[c] {
                    c += 1;
                    continue;
                }
                let mut c1 = c;
                while c1 < courses && there[c1] {
                    c1 += 1;
                }
                let points = if near {
                    (c..c1)
                        .flat_map(|k| [self.at(x, edge(k) + 0.004, step), self.at(x, edge(k + 1) - 0.012, 0.0)])
                        .collect()
                } else {
                    vec![
                        self.at(x, edge(c) + 0.004, step * 0.5),
                        self.at(x, (edge(c) + edge(c1)) * 0.5, step * 0.25),
                        self.at(x, edge(c1) - 0.01, 0.0),
                    ]
                };
                let caps = Sweep { closed: false, crease, ..Sweep::of(section.clone(), Path::Points(points)) };
                s.mesh.append(&caps.mesh(lod, material));
                if c == 0 && self.end_tiles {
                    // The round end tile closing the eave's cap.
                    let down = normalize_or(sub(self.at(x, 0.0, 0.0), self.at(x, 0.1, 0.0)), UP);
                    let centre = add(self.at(x, 0.0, rc * 0.25), scale(down, 0.005));
                    let (r, sides) = if near { (rc * 1.12, 8) } else { (rc * 1.1, 4) };
                    s.tube(sub(centre, scale(down, 0.02)), add(centre, scale(down, 0.012)), r, sides, true);
                }
                c = c1;
            }
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roof::{Roof, TileKind, Tiles};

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

    fn gate() -> Caps {
        Caps { sag: 0.07, pitch: 0.31, course: 0.37, ..Caps::slope(6.4, 1.3, 0.78) }
    }

    #[test]
    fn caps_face_out_lie_on_their_slab_and_are_coarser_away() {
        let caps = gate();
        let [near, mid, far] = caps.lods(0).0;
        assert!(near.triangles() > mid.triangles() && mid.triangles() > 0 && far.is_empty());
        for mesh in [&near, &mid] {
            assert!(agreeing(mesh) > 0.97, "{}", agreeing(mesh));
        }
        // Every cap stands on the untiled slab of the same slope, within its own height.
        let slab = Roof {
            sag: 0.07,
            tiles: Tiles { kind: TileKind::None, ..Tiles::default() },
            ..Roof::slope(6.4, 1.3, 0.78)
        };
        for v in &near.vertices {
            let e = -v.position[2];
            let top = slab.surface(v.position[0], e.clamp(0.0, 1.3))[1];
            let over = v.position[1] - top;
            assert!((-0.08..=0.1).contains(&over), "{:?} is {over} over the slab", v.position);
        }
    }

    #[test]
    fn slipped_and_stripped_caps_leave_the_slab_bare() {
        let whole = gate().mesh(Lod::Near, 0).triangles();
        let slipped = Caps { missing: 0.2, seed: 5, ..gate() }.mesh(Lod::Near, 0).triangles();
        let stripped = Caps { slid: 0.6, seed: 5, ..gate() }.mesh(Lod::Near, 0).triangles();
        assert!(slipped < whole && stripped < whole, "{whole} {slipped} {stripped}");
        assert!(Caps { missing: 1.0, ..gate() }.mesh(Lod::Near, 0).is_empty());
    }
}
