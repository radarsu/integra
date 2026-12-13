//! One curved roof slope with its tiles as geometry: the sori of a temple's roof, the lifted
//! corners of its eaves, a hip's slope under a short ridge, round cap-and-pan tiles in courses or
//! slates, round end tiles along the eave, a ridge of stacked tiles and ornamental ridge ends.
//!
//! **Frame.** The eave line runs along x, centred on 0, at z = 0 and y = 0; the slope rises
//! inwards, towards −z, to its ridge at `e = depth()` (e: metres in from the eave line,
//! horizontally). Placed per slope ([`crate::Placement`]): a gable is two, a hip four.
//!
//! **Its top is the reference.** [`Roof::surface`] is the highest the slope reaches at a point
//! (its tiles' tops); every tile, pan and slate lies under it, and the slab's underside
//! `thickness` under that. A rules roof whose top plane is the section a `Roof` is given
//! (`section`) therefore holds every tile within it, and the ridge on top stands on it.

use integra_math::vec::*;
use serde::Deserialize;

use crate::math::*;
use crate::shape::{Loft, Shaper};
use crate::sweep::{Path, Sweep};
use crate::{Generator, Lod, Mesh};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TileKind {
    /// Concave pans with a round cap over every joint, in courses (hon-gawara).
    #[default]
    Round,
    /// Flat slates in staggered courses, each lapping the one below.
    Slate,
    /// None: the slab alone, its pattern drawn by its material (thatch, plain tiles).
    None,
}

/// How a slope is tiled.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tiles {
    #[serde(default)]
    pub kind: TileKind,
    /// From one cap (or one slate's edge) to the next along the eave, metres (fitted to the
    /// width).
    #[serde(default = "Tiles::default_pitch")]
    pub pitch: f32,
    /// How far up the slope one course reaches, metres (fitted to the slope).
    #[serde(default = "Tiles::default_course")]
    pub course: f32,
    /// Whether the eave ends of the caps carry round end tiles.
    #[serde(default = "yes")]
    pub end_tiles: bool,
}

fn yes() -> bool {
    true
}

impl Tiles {
    fn default_pitch() -> f32 {
        0.3
    }
    fn default_course() -> f32 {
        0.32
    }
}

impl Default for Tiles {
    fn default() -> Tiles {
        Tiles { kind: TileKind::Round, pitch: Tiles::default_pitch(), course: Tiles::default_course(), end_tiles: true }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RidgeEnd {
    #[default]
    None,
    /// A round end tile on the ridge's cap.
    Round,
    /// An upright plaque with an arched top and two horns (an ogre tile, onigawara).
    Ogre,
    /// A fin curling up and in (a shibi).
    Curl,
}

/// The ridge along a slope's top: stacked tiles under a round cap.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ridge {
    #[serde(default = "Ridge::default_height")]
    pub height: f32,
    #[serde(default = "Ridge::default_width")]
    pub width: f32,
    /// Courses of flat tiles stacked under the cap.
    #[serde(default = "Ridge::default_layers")]
    pub layers: u32,
    #[serde(default)]
    pub ends: RidgeEnd,
    /// How tall an ornamental end stands over the ridge's top, metres.
    #[serde(default = "Ridge::default_end_height")]
    pub end_height: f32,
}

impl Ridge {
    fn default_height() -> f32 {
        0.32
    }
    fn default_width() -> f32 {
        0.3
    }
    fn default_layers() -> u32 {
        3
    }
    fn default_end_height() -> f32 {
        0.45
    }
}

/// One roof slope (see the module docs).
///
/// Levels: near, every tile (pans and caps in courses, each cap its own with its butt end, or
/// every slate a lapping plate) and a round end tile under each cap; mid, cap columns running
/// the slope unbroken over a smooth slab, end tiles coarser; far, the curved slab alone (the
/// material's pattern draws its tiles), with its eave, ridge and ends: the same silhouette.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roof {
    #[serde(default, skip_serializing)]
    pub note: Option<String>,
    /// Length of the eave line, metres.
    pub width: f32,
    /// How far in from the eave line the ridge is, metres, and how high over it.
    #[serde(default)]
    pub run: f32,
    #[serde(default)]
    pub rise: f32,
    /// How far under the straight slope its middle sags (sori), metres.
    #[serde(default)]
    pub sag: f32,
    /// The slope's section instead of run, rise and sag: `(e, rise)` points from the eave line
    /// inwards (a rules roof's: an overhang's points may start at negative e), interpolated
    /// without overshoot (Fritsch–Carlson).
    #[serde(default)]
    pub section: Option<Vec<[f32; 2]>>,
    /// How far the eave's corners lift (hane), metres; they swing out half as far.
    #[serde(default)]
    pub lift: f32,
    /// How far in from the eave's ends the ridge's ends are, metres (−x end, +x end): a hip's
    /// slope narrows to its ridge (half the width each: to a point).
    #[serde(default)]
    pub inset: [f32; 2],
    /// From the tiles' tops to the slab's underside, metres.
    #[serde(default = "Roof::default_thickness")]
    pub thickness: f32,
    #[serde(default)]
    pub tiles: Tiles,
    #[serde(default)]
    pub ridge: Option<Ridge>,
}

impl Roof {
    fn default_thickness() -> f32 {
        0.16
    }

    /// A plain slope `width` wide, `run` in and `rise` up, with every default.
    pub fn slope(width: f32, run: f32, rise: f32) -> Roof {
        Roof {
            note: None,
            width,
            run,
            rise,
            sag: 0.0,
            section: None,
            lift: 0.0,
            inset: [0.0; 2],
            thickness: Roof::default_thickness(),
            tiles: Tiles::default(),
            ridge: None,
        }
    }

    /// Where its section starts and ends, e (metres in from the eave line).
    pub fn span(&self) -> (f32, f32) {
        match &self.section {
            Some(s) if s.len() >= 2 => (s[0][0], s[s.len() - 1][0]),
            _ => (0.0, self.run),
        }
    }

    /// How far in the ridge is, metres.
    pub fn depth(&self) -> f32 {
        self.span().1
    }

    /// The section's rise at `e`, before the corners lift.
    pub fn rise_at(&self, e: f32) -> f32 {
        match &self.section {
            Some(s) if s.len() >= 2 => monotone(s, e),
            _ => {
                let run = self.run.max(1e-4);
                self.rise * e / run - self.sag * (std::f32::consts::PI * (e / run).clamp(0.0, 1.0)).sin()
            }
        }
    }

    /// The slope's extent along x at `e`: `(left, right)`.
    pub fn extent(&self, e: f32) -> (f32, f32) {
        let (e0, e1) = self.span();
        let f = ((e - e0) / (e1 - e0).max(1e-4)).clamp(0.0, 1.0);
        (-self.width * 0.5 + self.inset[0] * f, self.width * 0.5 - self.inset[1] * f)
    }

    /// How much of the corner lift a point has: 0 in the middle and at the ridge, 1 at an
    /// eave's corner.
    fn lifted(&self, x: f32, e: f32) -> f32 {
        if self.lift == 0.0 {
            return 0.0;
        }
        let (e0, e1) = self.span();
        let half = self.width * 0.5;
        let edge = ((x.abs() - half * 0.35) / (half * 0.65)).clamp(0.0, 1.0);
        let down = 1.0 - ((e - e0) / (e1 - e0).max(1e-4)).clamp(0.0, 1.0);
        edge.powf(2.2) * down * down
    }

    /// The top of the slope (its tiles' tops) over `(x, e)`.
    pub fn surface(&self, x: f32, e: f32) -> [f32; 3] {
        let c = self.lifted(x, e);
        [x, self.rise_at(e) + self.lift * c, -e + self.lift * 0.5 * c]
    }

    /// The slope's outward normal at `(x, e)` (up, towards the eave).
    pub fn normal(&self, x: f32, e: f32) -> [f32; 3] {
        let h = 0.01;
        let dx = sub(self.surface(x + h, e), self.surface(x - h, e));
        let de = sub(self.surface(x, e + h), self.surface(x, e - h));
        normalize_or(cross(dx, de), UP)
    }

    /// Courses up the slope: their lower edges' e, from the eave, and the ridge's.
    fn courses(&self) -> Vec<f32> {
        let (e0, e1) = self.span();
        let slope = (self.rise_at(e1) - self.rise_at(e0)) / (e1 - e0).max(1e-4);
        let along = self.tiles.course.max(0.05) / (1.0 + slope * slope).sqrt();
        let n = (((e1 - e0) / along).round() as usize).max(1);
        (0..=n).map(|k| e0 + (e1 - e0) * k as f32 / n as f32).collect()
    }

    /// Cap columns (or slate joints) along the eave.
    fn columns(&self) -> Vec<f32> {
        let n = ((self.width / self.tiles.pitch.max(0.05)).round() as usize).max(1);
        (0..=n).map(|k| -self.width * 0.5 + self.width * k as f32 / n as f32).collect()
    }

    /// Radius of a cap, metres.
    fn cap(&self) -> f32 {
        self.tiles.pitch * 0.2
    }

    /// How far the lower edge of a course stands over its upper edge, metres.
    fn step(&self) -> f32 {
        match self.tiles.kind {
            TileKind::Round => self.tiles.pitch * 0.07,
            TileKind::Slate => 0.018,
            TileKind::None => 0.0,
        }
    }

    /// How far under the surface the pans (or slates) lie, at a course's top.
    fn base(&self) -> f32 {
        match self.tiles.kind {
            TileKind::Round => -(self.cap() * 0.9 + self.step()),
            TileKind::Slate => -self.step() - 0.004,
            TileKind::None => 0.0,
        }
    }
}

/// A point `off` metres along the slope's normal from its surface.
fn lifted_point(r: &Roof, x: f32, e: f32, off: f32) -> [f32; 3] {
    add(r.surface(x, e), scale(r.normal(x, e), off))
}

impl Generator for Roof {
    fn mesh(&self, lod: Lod, material: u16) -> Mesh {
        let mut mesh = Mesh::default();
        let (e0, e1) = self.span();
        if self.width <= 0.0 || e1 <= e0 {
            return mesh;
        }
        let kind = if lod == Lod::Far { TileKind::None } else { self.tiles.kind };
        let courses = self.courses();
        let columns = self.columns();
        let step = self.step();
        let pitch = self.width / (columns.len() - 1) as f32;
        // Rows up the slope: e, and how far the tile at that row stands over the course's top.
        let mut rows: Vec<(f32, f32, bool)> = Vec::new();
        let near_courses = lod == Lod::Near || (lod == Lod::Mid && kind == TileKind::Slate);
        if near_courses && kind != TileKind::None {
            for w in courses.windows(2) {
                let (a, b) = (w[0], w[1]);
                let eps = ((b - a) * 0.04).min(0.012);
                rows.push((a, step, true));
                rows.push((a + (b - a) * 0.5, step * 0.5, false));
                rows.push((b - eps, 0.0, true));
            }
            rows.push((e1, 0.0, true));
        } else {
            let n = lod.pick([12, 8, if self.sag != 0.0 || self.section.is_some() { 6 } else { 2 }]);
            let n = if self.lift != 0.0 { n.max(lod.pick([5, 4, 3])) } else { n };
            rows.extend((0..=n).map(|k| (e0 + (e1 - e0) * k as f32 / n as f32, step * 0.5, false)));
        }
        let base = if lod == Lod::Far { self.base() * 0.5 } else { self.base() };
        // Columns across, as shares of the extent at each row.
        let across = match (lod, kind) {
            (Lod::Near, TileKind::Round) => (columns.len() - 1) * 4,
            _ => {
                let n = (self.width / lod.pick([0.5, 0.75, 1.5])).ceil() as usize;
                if self.lift != 0.0 { n.max(lod.pick([8, 6, 4])) } else { n.max(1) }
            }
        };
        let pan = |x: f32| {
            if kind == TileKind::Round && lod == Lod::Near {
                let k = ((x - columns[0]) / pitch).fract();
                -self.tiles.pitch * 0.12 * (std::f32::consts::PI * k).sin().powi(2)
            } else {
                0.0
            }
        };
        let top_at = |x: f32, e: f32, course: f32| lifted_point(self, x, e, base + course + pan(x));
        let xs = |e: f32| -> Vec<f32> {
            let (l, r) = self.extent(e);
            (0..=across).map(|j| l + (r - l) * j as f32 / across as f32).collect()
        };
        let top: Vec<Vec<[f32; 3]>> =
            rows.iter().map(|&(e, c, _)| xs(e).into_iter().map(|x| top_at(x, e, c)).collect()).collect();
        let below = |x: f32, e: f32| lifted_point(self, x, e, -self.thickness);
        let bottom: Vec<Vec<[f32; 3]>> =
            rows.iter().map(|&(e, _, _)| xs(e).into_iter().map(|x| below(x, e)).collect()).collect();
        let mut s = Shaper { mesh: &mut mesh, material };
        s.loft(
            &top,
            &Loft {
                sharp_along: rows.iter().map(|r| r.2).collect(),
                around_is_u: true,
                along_level: true,
                ..Loft::default()
            },
        );
        // The underside, coarser.
        let under_rows: Vec<f32> = {
            let n = 6;
            (0..=n).map(|k| e0 + (e1 - e0) * k as f32 / n as f32).collect()
        };
        let under_across = (self.width / 1.5).ceil().max(1.0) as usize;
        let under: Vec<Vec<[f32; 3]>> = under_rows
            .iter()
            .map(|&e| {
                let (l, r) = self.extent(e);
                (0..=under_across).map(|j| below(l + (r - l) * j as f32 / under_across as f32, e)).collect()
            })
            .collect();
        s.loft(&under, &Loft { around_is_u: true, along_level: true, flip: true, ..Loft::default() });
        // The eave's front, the verges and the back, closing the slab.
        let first = top.len() - 1;
        s.loft(&[bottom[0].clone(), top[0].clone()], &Loft { around_is_u: true, along_level: true, ..Loft::default() });
        let mut back_top = top[first].clone();
        back_top.reverse();
        let mut back_bottom = bottom[first].clone();
        back_bottom.reverse();
        s.loft(&[back_bottom, back_top], &Loft { around_is_u: true, along_level: true, ..Loft::default() });
        let left: Vec<Vec<[f32; 3]>> = (0..rows.len()).map(|i| vec![bottom[i][0], top[i][0]]).collect();
        let right: Vec<Vec<[f32; 3]>> = (0..rows.len()).map(|i| vec![top[i][across], bottom[i][across]]).collect();
        s.loft(&left, &Loft { along_level: true, ..Loft::default() });
        s.loft(&right, &Loft { along_level: true, ..Loft::default() });

        match kind {
            TileKind::Round => self.caps(&mut s, lod, &courses, &columns, &rows),
            TileKind::Slate if lod == Lod::Near => self.slates(&mut s, &courses, &columns),
            _ => {}
        }
        if let Some(ridge) = &self.ridge {
            self.ridge(&mut s, lod, ridge);
        }
        mesh
    }
}

impl Roof {
    /// The round caps over the pans' joints, and their end tiles.
    fn caps(&self, s: &mut Shaper, lod: Lod, courses: &[f32], columns: &[f32], rows: &[(f32, f32, bool)]) {
        let rc = self.cap() * 0.9;
        let base = self.base();
        let segments = lod.pick([6, 3, 2]);
        let section = |x: f32, e: f32, course: f32, grow: f32| -> Vec<[f32; 3]> {
            let n = self.normal(x, e);
            let c = lifted_point(self, x, e, base + course);
            (0..=segments)
                .map(|k| {
                    let t = k as f32 / segments as f32 * std::f32::consts::PI;
                    on(c, [1.0, 0.0, 0.0], rc * grow * t.cos(), n, rc * grow * t.sin())
                })
                .collect()
        };
        // The furthest in a column at x reaches before a hip's edge cuts it.
        let reach = |x: f32| {
            let (e0, e1) = self.span();
            let mut e = e1;
            for (inset, side) in [(self.inset[0], -1.0f32), (self.inset[1], 1.0)] {
                if inset > 1e-4 {
                    let from_end = self.width * 0.5 - side * x;
                    e = e.min(e0 + (e1 - e0) * (from_end - rc) / inset);
                }
            }
            e
        };
        let tile = Loft { around_is_u: false, along_level: true, flip: true, ..Loft::default() };
        for &x in columns {
            let top = reach(x);
            if top <= courses[0] + 0.05 {
                continue;
            }
            if lod == Lod::Near {
                for w in courses.windows(2) {
                    let (a, b) = (w[0], w[1].min(top));
                    if b <= a + 0.02 {
                        break;
                    }
                    let eps = ((b - a) * 0.04).min(0.012);
                    let rings = vec![
                        section(x, a, self.step(), 1.06),
                        section(x, (a + b) * 0.5, self.step() * 0.5, 1.03),
                        section(x, b - eps, 0.0, 1.0),
                    ];
                    s.loft(&rings, &tile);
                    s.polygon(&rings[0], None);
                }
            } else {
                let rings: Vec<Vec<[f32; 3]>> =
                    rows.iter().filter(|r| r.0 <= top).map(|&(e, c, _)| section(x, e, c, 1.0)).collect();
                if rings.len() >= 2 {
                    s.polygon(&rings[0], None);
                    s.loft(&rings, &tile);
                }
            }
            if self.tiles.end_tiles && lod != Lod::Far {
                // A round end tile facing down the slope, under the cap's end.
                let e = courses[0];
                let n = self.normal(x, e);
                let down = normalize_or(sub(self.surface(x, e), self.surface(x, e + 0.05)), UP);
                let c = lifted_point(self, x, e, base + self.step());
                let r = rc * 1.15;
                let c = add(c, scale(n, -r * 0.15));
                s.tube(sub(c, scale(down, 0.01)), add(c, scale(down, 0.03)), r, lod.pick([12, 6, 6]), true);
                if lod == Lod::Near {
                    let boss = add(c, scale(down, 0.03));
                    s.tube(boss, add(boss, scale(down, 0.012)), r * 0.45, 8, true);
                }
            }
        }
    }

    /// Every slate a plate lapping the course below, staggered by half a slate.
    fn slates(&self, s: &mut Shaper, courses: &[f32], columns: &[f32]) {
        let pitch = self.width / (columns.len() - 1) as f32;
        let gap = 0.006;
        let base = self.base();
        for (k, w) in courses.windows(2).enumerate() {
            let (a, b) = (w[0], w[1]);
            let shift = if k % 2 == 0 { 0.0 } else { pitch * 0.5 };
            let (l, r) = self.extent(b);
            let (l0, r0) = self.extent(a);
            let (l, r) = (l.max(l0), r.min(r0));
            let mut x = -self.width * 0.5 - shift;
            let mut i = 0;
            while x < self.width * 0.5 {
                let (x0, x1) = ((x + gap * 0.5).max(l), (x + pitch - gap * 0.5).min(r));
                x += pitch;
                i += 1;
                if x1 - x0 < pitch * 0.25 {
                    continue;
                }
                let jitter = hash01(k as i32, i, 7);
                let top_lift = self.step() * (0.8 + 0.4 * jitter);
                let lo = |x: f32, e: f32, off: f32| lifted_point(self, x, e, base + off);
                // Its lower edge rests on the course below (lifted), its upper edge on the slab.
                let corners = [
                    lo(x0, a, top_lift - 0.008),
                    lo(x1, a, top_lift - 0.008),
                    lo(x1, b, -0.006),
                    lo(x0, b, -0.006),
                    lo(x0, a, top_lift),
                    lo(x1, a, top_lift),
                    lo(x1, b, 0.0),
                    lo(x0, b, 0.0),
                ];
                // Counter-clockwise seen from above (the slope's normal): along +x, then up the
                // slope (−z).
                s.hexahedron(corners, Some([1.0, 0.0, 0.0]));
            }
        }
    }

    /// The ridge on the slope's top, and its ends.
    fn ridge(&self, s: &mut Shaper, lod: Lod, ridge: &Ridge) {
        let (_, e1) = self.span();
        let (l, r) = self.extent(e1);
        if r - l < 0.05 {
            return;
        }
        let y = self.surface(0.0, e1)[1];
        let (w, h) = (ridge.width * 0.5, ridge.height);
        let cap = w * 0.7;
        // The section's right half, bottom to top: stacked flat tiles (each a little in from the
        // one under it), a round cap on top; then its mirror down the left: counter-clockwise.
        let mut right: Vec<[f32; 2]> = vec![[w, -0.06]];
        let layers = ridge.layers.max(1);
        let stack = (h - cap).max(0.02);
        for k in 0..layers {
            let (y0, y1) = (stack * k as f32 / layers as f32, stack * (k + 1) as f32 / layers as f32);
            let inset = w * 0.05 * k as f32;
            right.push([w - inset, y0]);
            right.push([w - inset + 0.008, y0 + 0.006]);
            right.push([w - inset + 0.008, y1 - 0.004]);
            right.push([w - inset, y1]);
        }
        let quarter = lod.pick([4, 3, 2]);
        for k in 0..=quarter {
            let t = k as f32 / quarter as f32 * std::f32::consts::FRAC_PI_2;
            right.push([if k == quarter { 0.0 } else { cap * t.cos() }, stack + cap * t.sin()]);
        }
        let mut full = right.clone();
        full.extend(right.iter().rev().skip(1).map(|p| [-p[0], p[1]]));
        let path = Path::Points(vec![[l, y, -e1], [r, y, -e1]]);
        let sweep = Sweep::of(full, path);
        s.mesh.append(&sweep.mesh(lod, s.material));
        let top = y + stack + cap;
        for (x, out) in [(l, -1.0f32), (r, 1.0)] {
            match ridge.ends {
                RidgeEnd::None => {}
                RidgeEnd::Round => {
                    let c = [x, y + stack, -e1];
                    s.tube(c, add(c, [out * 0.03, 0.0, 0.0]), cap * 1.1, lod.pick([14, 8, 6]), true);
                }
                RidgeEnd::Ogre => {
                    // An upright plaque at the ridge's end, square to the ridge.
                    let (hw, hh) = (w * 1.35, (top - y) + ridge.end_height);
                    let n = lod.pick([10, 6, 3]);
                    let mut outline: Vec<[f32; 2]> = vec![[-hw, -0.06], [hw, -0.06], [hw, hh * 0.55]];
                    // A horn up and out at each top corner, an arch between them.
                    outline.push([hw * 1.12, hh * 0.92]);
                    outline.push([hw * 0.78, hh * 0.86]);
                    for k in 1..n {
                        let t = k as f32 / n as f32 * std::f32::consts::PI;
                        outline.push([hw * 0.72 * t.cos(), hh * 0.72 + hh * 0.26 * t.sin()]);
                    }
                    outline.push([-hw * 0.78, hh * 0.86]);
                    outline.push([-hw * 1.12, hh * 0.92]);
                    outline.push([-hw, hh * 0.55]);
                    // In the ridge's end plane: lateral along −z, up along y; extruded outward.
                    let depth = 0.08;
                    let origin = [x - out * depth * 0.5, y, -e1];
                    let (ex, ey) = if out > 0.0 { ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]) } else { ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]) };
                    let origin = add(origin, scale([out, 0.0, 0.0], -depth * 0.5));
                    s.prism(&outline, origin, ex, ey, depth * 1.5, 40.0);
                    if lod == Lod::Near {
                        let c = [x + out * depth * 0.75, y + hh * 0.42, -e1];
                        s.tube(c, add(c, [out * 0.025, 0.0, 0.0]), hw * 0.32, 12, true);
                    }
                }
                RidgeEnd::Curl => {
                    // A fin rising from the ridge's end, curling up and back in.
                    let up = ridge.end_height + (top - y) * 0.5;
                    let pts = vec![
                        [x - out * 0.05, top - 0.05, -e1],
                        [x + out * 0.02, top + up * 0.45, -e1],
                        [x - out * up * 0.15, top + up * 0.9, -e1],
                        [x - out * up * 0.45, top + up, -e1],
                    ];
                    let fin = vec![[0.05, -0.08], [0.05, 0.08], [-0.05, 0.08], [-0.05, -0.08]];
                    let curl = Sweep { up: [0.0, 0.0, 1.0], ..Sweep::of(fin, Path::Curve(pts)) };
                    s.mesh.append(&curl.mesh(lod, s.material));
                }
            }
        }
    }
}
