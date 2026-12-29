//! The shapes a thing is made of, each a few lines of a recipe: a sheet of points, a section swept along a
//! path, a turned profile, a block, or another thing whole; copied, placed, bent and mirrored by expressions.

use std::collections::BTreeMap;

use integra_model::math::{Quat, V3};
use serde::Deserialize;

use crate::expr::Told;
use crate::skin::{CARRIED, Skin};

/// One shape. Its expressions may name `t` (0..1 along it), `s` (0..1 across or around), `i` (which copy, from 0),
/// `n` (how many) and the lines before; once made, `x y z` too.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    /// What it is covered in; `thing` brings its own.
    #[serde(default)]
    pub surface: String,
    /// The model's material it goes in, by name: what a game sets apart (a glow, a lid); else the thing's one.
    #[serde(default)]
    pub material: Option<String>,
    #[serde(default)]
    pub lines: Vec<String>,
    #[serde(default = "one")]
    pub times: u32,
    /// Its copies lie on one place of the map, each as the first would: links, rivets, lashings, all as finely
    /// told as one alone could be.
    #[serde(default)]
    pub shared: bool,
    /// How finely its part of the map is wanted, against the rest.
    #[serde(default = "as_it_is")]
    pub fine: f32,
    /// How many times smaller its surface is laid on it than on a thing of its own size: a lath of a beam's wood.
    #[serde(default = "as_it_is")]
    pub grain: f32,
    /// How worn it is at a point (0..1), its own chance value, how dusty.
    #[serde(default)]
    pub wear: Option<String>,
    #[serde(default)]
    pub rand: Option<String>,
    #[serde(default)]
    pub dust: Option<String>,
    /// Where a made point goes instead: `[x, y, z]` over its own `x y z`.
    #[serde(default)]
    pub bend: Option<String>,
    /// Turned about x, then y, then z (degrees), then moved, metres.
    #[serde(default)]
    pub turn: Option<String>,
    #[serde(default)]
    pub at: Option<String>,
    /// Where it is while it is baked, from where it goes: a lid off its box, so neither has the other's shade.
    #[serde(default)]
    pub apart: [f32; 3],
    /// And the same again across this axis: x, y or z.
    #[serde(default)]
    pub mirror: Option<Axis>,
    /// Per joint, by its name as the recipe tells it, how much of a point rides it (one told many times over: each,
    /// by `j`); what is left rides the first.
    #[serde(default)]
    pub rides: BTreeMap<String, String>,
    #[serde(default)]
    pub sheet: Option<Sheet>,
    #[serde(default)]
    pub sweep: Option<Sweep>,
    #[serde(default)]
    pub lathe: Option<Lathe>,
    #[serde(default)]
    pub block: Option<Block>,
    /// Another recipe's shapes: its file, beside this one.
    #[serde(default)]
    pub thing: Option<String>,
}

pub(crate) fn one() -> u32 {
    1
}

fn as_it_is() -> f32 {
    1.0
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    Z,
}

/// Where along or across a shape its points are: so many even steps, or each of these.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Steps {
    Even(u32),
    At(Vec<f32>),
}

impl Steps {
    fn all(&self) -> Vec<f32> {
        match self {
            Steps::Even(n) => (0..=*n).map(|i| i as f32 / (*n).max(1) as f32).collect(),
            Steps::At(all) => all.clone(),
        }
    }
}

/// A sheet of points `[x, y, z]` over `s` and `t`. It faces where `s` turned towards `t` points.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    pub across: Steps,
    pub along: Steps,
    pub point: String,
    /// Metres along the surface photographs are laid by, `[u, v]`; else the sheet's own lengths.
    #[serde(default)]
    pub uv: Option<String>,
    /// Charts it is cut into along `t`: a long thing in pieces fills a square map.
    #[serde(default = "one")]
    pub cut: u32,
    /// Facing the other way.
    #[serde(default)]
    pub over: bool,
}

/// A section `[a, b]` over `s` (and `t`), round and closed, carried along the path `[x, y, z]` over `t`: `a` the way
/// `up` points, `b` to its side.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sweep {
    pub path: String,
    pub steps: Steps,
    pub section: String,
    pub sides: Steps,
    #[serde(default = "upright")]
    pub up: String,
    /// Closed at its start and its end.
    #[serde(default = "both")]
    pub caps: [bool; 2],
    #[serde(default = "one")]
    pub cut: u32,
}

fn upright() -> String {
    "[1, 0, 0]".into()
}

fn both() -> [bool; 2] {
    [true; 2]
}

/// A profile turned about +y: `[height, radius, wear]` from its foot up.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lathe {
    pub profile: Profile,
    #[serde(default = "round")]
    pub sides: u32,
    /// How much of the radius lies along x and along z.
    #[serde(default = "even")]
    pub oval: [f32; 2],
    #[serde(default = "one")]
    pub cut: u32,
}

/// Its points (wear may be left out), or an expression over `t` worked out at each of `steps`.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Profile {
    Points(Vec<Vec<f32>>),
    Over { over: String, steps: Steps },
}

fn round() -> u32 {
    24
}

fn even() -> [f32; 2] {
    [1.0; 2]
}

/// A block `[x, y, z]` metres about the origin, its edges cut back by `chamfer`; photographs run along its longest side.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub size: String,
    #[serde(default)]
    pub chamfer: f32,
    /// Pieces along each side, for what bends.
    #[serde(default = "whole")]
    pub steps: [u32; 3],
}

fn whole() -> [u32; 3] {
    [1; 3]
}

/// What a shape's expressions may name, and after them what only its rides and the joints may: which of a joint's own.
const GIVEN: [&str; 7] = ["s", "t", "i", "n", "x", "y", "z"];
pub(crate) const RIDING: [&str; 8] = ["s", "t", "i", "n", "x", "y", "z", "j"];

/// A grid of points being laid: `(across, along)`, its photographs' metres and its chart's.
struct Patch {
    wide: usize,
    points: Vec<V3>,
    /// Where on the shape each is.
    on: Vec<[f32; 2]>,
    uv: Vec<[f32; 2]>,
    /// Told, not measured: worn there.
    wear: Vec<f32>,
}

/// One copy of a shape's surface as it is made, before it is placed.
struct Making<'a> {
    skin: &'a mut Skin,
    surface: u32,
    fine: f32,
    first: usize,
    on: Vec<[f32; 2]>,
    wear: Vec<f32>,
    /// Its points' own chance values and dust, where another thing has said.
    told: Vec<[f32; 2]>,
}

impl Making<'_> {
    fn point(&mut self, p: V3, on: [f32; 2], wear: f32) -> u32 {
        self.skin.points.push(p);
        self.on.push(on);
        self.wear.push(wear);
        self.skin.points.len() as u32 - 1
    }

    fn triangle(&mut self, of: [u32; 3], uv: [[f32; 2]; 3], flat: [[f32; 2]; 3], chart: u32) {
        self.skin.triangles.push(of);
        self.skin.along.push(uv);
        self.skin.flat.push(flat.map(|p| p.map(|v| v * self.fine)));
        self.skin.surface.push(self.surface);
        self.skin.chart.push(chart);
    }

    fn chart(&self) -> u32 {
        self.skin.chart.iter().max().map_or(0, |c| c + 1)
    }

    /// A patch's cells as triangles, `cut` along into charts laid by its own lengths; it faces across × along.
    fn patch(&mut self, patch: &Patch, cut: u32) {
        let (wide, long) = (patch.wide, patch.points.len() / patch.wide);
        let first = self.skin.points.len() as u32;
        for ((p, on), wear) in patch.points.iter().zip(&patch.on).zip(&patch.wear) {
            self.point(*p, *on, *wear);
        }
        let flat = lengths(&patch.points, wide);
        let cut = (cut as usize).clamp(1, (long - 1).max(1));
        for piece in 0..cut {
            let chart = self.chart();
            for j in piece * (long - 1) / cut..(piece + 1) * (long - 1) / cut {
                for i in 0..wide - 1 {
                    let [a, b, c, d] = [j * wide + i, j * wide + i + 1, (j + 1) * wide + i + 1, (j + 1) * wide + i];
                    // Along the shorter way across it; of two alike the one that goes up `s` with `t`, so that a
                    // sheet and its back an offset away never cut through each other.
                    let across = |a: usize, b: usize| (patch.points[a] - patch.points[b]).length();
                    let longer = across(a, c) / across(b, d).max(f32::MIN_POSITIVE);
                    let halves = if longer < 0.99 || (longer <= 1.01 && patch.on[a][0] <= patch.on[c][0]) { [[a, b, c], [a, c, d]] } else { [[a, b, d], [b, c, d]] };
                    for t in halves {
                        self.triangle(t.map(|k| first + k as u32), t.map(|k| patch.uv[k]), t.map(|k| flat[k]), chart);
                    }
                }
            }
        }
    }

    /// The ring `of` points filled from its middle, facing `out`.
    fn cap(&mut self, of: &[(V3, [f32; 2])], out: V3, wear: f32) {
        let middle = of.iter().fold(V3::ZERO, |sum, (p, _)| sum + *p) * (1.0 / of.len() as f32);
        if of.iter().all(|(p, _)| (*p - middle).length() < 1e-6) {
            return;
        }
        let (across, side) = crate::rays::square(out);
        let flat = |p: V3| [(p - middle).dot(across), (p - middle).dot(side)];
        let chart = self.chart();
        let centre = self.point(middle, [0.5, of[0].1[1]], wear);
        let ring: Vec<u32> = of.iter().map(|(p, on)| self.point(*p, *on, wear)).collect();
        for (k, j) in (0..of.len()).map(|k| (k, (k + 1) % of.len())) {
            let (a, b) = (of[k].0, of[j].0);
            let way = (a - middle).cross(b - middle).dot(out);
            if way == 0.0 {
                continue;
            }
            let (p, q) = if way > 0.0 { ((ring[k], a), (ring[j], b)) } else { ((ring[j], b), (ring[k], a)) };
            let uv = [flat(middle), flat(p.1), flat(q.1)];
            self.triangle([centre, p.0, q.0], uv, uv, chart);
        }
    }
}

/// Where a grid's points lie laid flat by their own lengths: each row as long as it is, about one middle.
fn lengths(points: &[V3], wide: usize) -> Vec<[f32; 2]> {
    let rows: Vec<&[V3]> = points.chunks(wide).collect();
    let mut out = Vec::with_capacity(points.len());
    let mut up = 0.0;
    for (j, row) in rows.iter().enumerate() {
        if j > 0 {
            up += row.iter().zip(rows[j - 1]).map(|(a, b)| (*a - *b).length()).sum::<f32>() / wide as f32;
        }
        let whole: f32 = row.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        let mut across = -0.5 * whole;
        for (i, p) in row.iter().enumerate() {
            across += if i > 0 { (*p - row[i - 1]).length() } else { 0.0 };
            out.push([across, up]);
        }
    }
    out
}

/// What a shape is covered in and the material that goes in.
pub type Worn = (String, Option<String>);

/// What a recipe's shapes are made with.
pub struct Shop<'a> {
    /// The recipe's own lines, before every shape's.
    pub lines: &'a [String],
    /// The numbers of what its shapes wear, and of its joints by the name they are told by.
    pub surfaces: &'a BTreeMap<Worn, u32>,
    pub joints: &'a BTreeMap<String, Vec<u16>>,
    /// The other things its shapes are, made, by their files.
    pub things: &'a BTreeMap<String, Skin>,
}

impl Shape {
    pub fn worn(&self) -> Worn {
        (self.surface.clone(), self.material.clone())
    }

    /// Its copies laid into `skin`; `which` shape it is.
    pub fn lay(&self, shop: &Shop, which: u32, skin: &mut Skin) -> Result<(), String> {
        let surface = match self.thing {
            Some(_) => 0,
            None => *shop.surfaces.get(&self.worn()).ok_or_else(|| format!("nothing says what `{}` is", self.surface))?,
        };
        let told = |given: &[&str], text: &str| Told::new(given, shop.lines.iter().chain(&self.lines), text);
        let of = |text: &Option<String>| text.as_ref().map(|t| told(&GIVEN, t)).transpose();
        let (wear, rand, dust, bend, turn, at) = (of(&self.wear)?, of(&self.rand)?, of(&self.dust)?, of(&self.bend)?, of(&self.turn)?, of(&self.at)?);
        let rides = self
            .rides
            .iter()
            .map(|(joint, of)| {
                let joints = shop.joints.get(joint).ok_or_else(|| format!("there is no joint `{joint}`"))?;
                Ok((joints, told(&RIDING, of)?))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let maker = match &self.thing {
            Some(file) => Maker::Thing(shop.things.get(file).ok_or_else(|| format!("`{file}` is not at hand"))?),
            None => Maker::new(self, shop.lines)?,
        };
        if skin.carried.is_empty() {
            skin.carried = CARRIED.map(|name| (name.to_string(), Vec::new())).to_vec();
        }
        // Where the first copy's points and triangles start, and how many it has of each.
        let mut one: Option<[usize; 4]> = None;
        for i in 0..self.times {
            for mirrored in [false, true] {
                if mirrored && self.mirror.is_none() {
                    break;
                }
                let copy = [i as f32, self.times as f32];
                let first = skin.points.len();
                let started = skin.triangles.len();
                let mut making = Making { skin, surface, fine: self.fine, first, on: Vec::new(), wear: Vec::new(), told: Vec::new() };
                maker.make(&mut making, copy)?;
                let Making { on, wear: worn, told, .. } = making;
                let own = chance(which, i);
                for (k, ([s, t], worn)) in on.into_iter().zip(worn).enumerate() {
                    let given = |p: V3| [s, t, copy[0], copy[1], p.x, p.y, p.z];
                    let mut p = skin.points[first + k];
                    if let Some(bend) = &bend {
                        p = V3::from(bend.at(&given(p)));
                    }
                    if let Some(turn) = &turn {
                        let [x, y, z] = turn.at(&given(p)).map(f32::to_radians);
                        p = Quat::from_rotation_z(z).rotate(Quat::from_rotation_y(y).rotate(Quat::from_rotation_x(x).rotate(p)));
                    }
                    if let Some(at) = &at {
                        p = p + V3::from(at.at(&given(p)));
                    }
                    if let Some(axis) = self.mirror.filter(|_| mirrored) {
                        match axis {
                            Axis::X => p.x = -p.x,
                            Axis::Y => p.y = -p.y,
                            Axis::Z => p.z = -p.z,
                        }
                    }
                    if !(p.x + p.y + p.z).is_finite() {
                        return Err(format!("a point of `{}` is nowhere (s {s}, t {t}, copy {i})", self.surface));
                    }
                    skin.points[first + k] = p + self.apart.into();
                    skin.apart.push(self.apart.into());
                    let here = |of: &Option<Told>, or: f32| of.as_ref().map_or(or, |o| o.at(&given(p))[0]);
                    let [was, dusty] = told.get(k).copied().unwrap_or([own, 0.0]);
                    let values = [here(&wear, worn).clamp(0.0, 1.0), here(&rand, was), here(&dust, dusty)];
                    skin.carried.iter_mut().zip(values).for_each(|((_, all), v)| all.push(v));
                    if !rides.is_empty() {
                        let [s, t, i, n, x, y, z] = given(p);
                        let each = rides.iter().flat_map(|(joints, of)| joints.iter().enumerate().map(move |(j, joint)| (*joint, of.at(&[s, t, i, n, x, y, z, j as f32])[0])));
                        let mut on: Vec<(u16, f32)> = each.map(|(joint, w)| (joint, w.clamp(0.0, 1.0))).filter(|(_, w)| *w > 0.0).collect();
                        let left = 1.0 - on.iter().map(|(_, w)| w).sum::<f32>();
                        if left > 1e-4 {
                            on.push((0, left));
                        }
                        skin.rides.resize(first + k, vec![(0, 1.0)]);
                        skin.rides.push(on);
                    }
                }
                skin.along[started..].iter_mut().flatten().flatten().for_each(|v| *v *= self.grain);
                let has = [first, started, skin.points.len() - first, skin.triangles.len() - started];
                let shares = self.shared && one.is_some();
                if let Some(one) = one.filter(|_| self.shared) {
                    if one[2..] != has[2..] {
                        return Err(format!("copy {i} of `{}` is not made as the first is, and cannot lie where it does", self.surface));
                    }
                    for t in 0..has[3] {
                        let (from, to) = (one[1] + t, started + t);
                        skin.triangles[to] = skin.triangles[from].map(|p| p + (first - one[0]) as u32);
                        (skin.along[to], skin.flat[to], skin.chart[to]) = (skin.along[from], skin.flat[from], skin.chart[from]);
                    }
                }
                one = one.or(Some(has));
                if mirrored {
                    for t in started..skin.triangles.len() {
                        skin.triangles[t].swap(1, 2);
                        skin.along[t].swap(1, 2);
                        skin.flat[t].swap(1, 2);
                        // Laid the right way round on the map all the same, unless it lies where another does.
                        if !shares {
                            skin.flat[t].iter_mut().for_each(|p| p[0] = -p[0]);
                        }
                    }
                }
            }
        }
        if !skin.rides.is_empty() {
            skin.rides.resize(skin.points.len(), vec![(0, 1.0)]);
        }
        Ok(())
    }
}

/// A number 0..1 of a shape's copy's own.
fn chance(which: u32, copy: u32) -> f32 {
    let h = (which.wrapping_mul(0x9e37_79b1) ^ copy.wrapping_mul(0x85eb_ca77)).wrapping_mul(0x2c1b_3c6d);
    ((h ^ (h >> 15)) & 0xffff) as f32 / 65535.0
}

/// A shape's form with its expressions ready.
enum Maker<'a> {
    Sheet(&'a Sheet, Told, Option<Told>),
    Sweep(&'a Sweep, [Told; 3]),
    Lathe(&'a Lathe, Option<Told>),
    Block(&'a Block, Told, u32),
    Thing(&'a Skin),
}

impl<'a> Maker<'a> {
    fn new(shape: &'a Shape, before: &[String]) -> Result<Maker<'a>, String> {
        let of = |text: &str| Told::new(&GIVEN, before.iter().chain(&shape.lines), text);
        match (&shape.sheet, &shape.sweep, &shape.lathe, &shape.block) {
            (Some(s), None, None, None) => Ok(Maker::Sheet(s, of(&s.point)?, s.uv.as_ref().map(|t| of(t)).transpose()?)),
            (None, Some(s), None, None) => Ok(Maker::Sweep(s, [of(&s.path)?, of(&s.section)?, of(&s.up)?])),
            (None, None, Some(l), None) => {
                let over = match &l.profile {
                    Profile::Points(all) if all.len() < 2 || all.iter().any(|p| !(2..=3).contains(&p.len())) || l.sides < 3 => {
                        return Err("a lathe turns a profile of two or more [height, radius] (and wear) over three sides or more".into());
                    }
                    Profile::Points(_) => None,
                    Profile::Over { over, .. } => Some(of(over)?),
                };
                Ok(Maker::Lathe(l, over))
            }
            (None, None, None, Some(b)) => Ok(Maker::Block(b, of(&b.size)?, shape.times)),
            _ => Err(format!("a shape of `{}` is one of sheet, sweep, lathe, block or thing", shape.surface)),
        }
    }

    fn make(&self, out: &mut Making, copy: [f32; 2]) -> Result<(), String> {
        let given = |s: f32, t: f32| [s, t, copy[0], copy[1], 0.0, 0.0, 0.0];
        match self {
            Maker::Sheet(sheet, point, uv) => {
                let (mut across, along) = (sheet.across.all(), sheet.along.all());
                if across.len() < 2 || along.len() < 2 {
                    return Err("a sheet is two points or more each way".into());
                }
                if sheet.over {
                    across.reverse();
                }
                let on: Vec<[f32; 2]> = along.iter().flat_map(|t| across.iter().map(|s| [*s, *t])).collect();
                let points: Vec<V3> = on.iter().map(|[s, t]| V3::from(point.at(&given(*s, *t)))).collect();
                let uv = match uv {
                    Some(uv) => on.iter().map(|[s, t]| uv.at(&given(*s, *t))).map(|[u, v, _]| [u, v]).collect(),
                    None => lengths(&points, across.len()),
                };
                let wear = vec![0.0; points.len()];
                out.patch(&Patch { wide: across.len(), points, on, uv, wear }, sheet.cut);
            }
            Maker::Sweep(sweep, [path, section, up]) => {
                let (steps, sides) = (sweep.steps.all(), sweep.sides.all());
                let at: Vec<V3> = steps.iter().map(|t| V3::from(path.at(&given(0.0, *t)))).collect();
                let (mut points, mut on) = (Vec::new(), Vec::new());
                let mut ways = Vec::new();
                // A path that comes back to where it set out goes on round: its ends face the same way and meet.
                let last = at.len() - 1;
                let closed = last > 2 && (at[last] - at[0]).length() < 1e-5;
                for (k, t) in steps.iter().enumerate() {
                    let (before, after) = match k {
                        0 if closed => (last - 1, 1),
                        k if closed && k == last => (last - 1, 1),
                        k => (k.saturating_sub(1), (k + 1).min(last)),
                    };
                    let way = (at[after] - at[before]).normalize();
                    let up = V3::from(up.at(&given(0.0, *t)));
                    let a = (up - way * up.dot(way)).normalize_or(crate::rays::square(way).0);
                    let b = way.cross(a);
                    ways.push(way);
                    for s in &sides {
                        let [p, q, _] = section.at(&given(*s, *t));
                        points.push(at[k] + a * p + b * q);
                        on.push([*s, *t]);
                    }
                }
                let wide = sides.len();
                // A section told the other way round would have the whole of it face in.
                let around: f32 = points
                    .chunks(wide)
                    .zip(&ways)
                    .map(|(ring, way)| ring.windows(2).fold(V3::ZERO, |sum, p| sum + (p[0] - ring[0]).cross(p[1] - ring[0])).dot(*way))
                    .sum();
                if around < 0.0 {
                    points.chunks_mut(wide).for_each(|ring| ring.reverse());
                    on.chunks_mut(wide).for_each(|ring| ring.reverse());
                }
                let uv = lengths(&points, wide);
                let ends = [(0, -ways[0]), (steps.len() - 1, ways[ways.len() - 1])];
                let rings: Vec<(Vec<(V3, [f32; 2])>, V3)> =
                    ends.iter().map(|(k, way)| ((0..wide - 1).map(|i| (points[k * wide + i], on[k * wide + i])).collect(), *way)).collect();
                let wear = vec![0.0; points.len()];
                out.patch(&Patch { wide, points, on, uv, wear }, sweep.cut);
                for ((ring, way), capped) in rings.iter().zip(sweep.caps) {
                    if capped && !closed {
                        out.cap(ring, *way, 0.0);
                    }
                }
            }
            Maker::Lathe(lathe, over) => {
                // Height, radius, wear and how far along it is.
                let profile: Vec<[f32; 4]> = match (&lathe.profile, over) {
                    (Profile::Over { steps, .. }, Some(over)) => steps
                        .all()
                        .into_iter()
                        .map(|t| {
                            let [h, r, wear] = over.at(&given(0.0, t));
                            [h, r.max(0.0), wear, t]
                        })
                        .collect(),
                    (Profile::Points(all), _) => {
                        let last = (all.len() - 1) as f32;
                        all.iter().enumerate().map(|(k, p)| [p[0], p[1], p.get(2).copied().unwrap_or(0.0), k as f32 / last]).collect()
                    }
                    (Profile::Over { .. }, None) => unreachable!("made with its expression"),
                };
                let (mut points, mut on, mut wear) = (Vec::new(), Vec::new(), Vec::new());
                for p in &profile {
                    for i in 0..=lathe.sides {
                        // Round the way that faces out.
                        let angle = -std::f32::consts::TAU * (i % lathe.sides) as f32 / lathe.sides as f32;
                        points.push(V3::new(p[1] * lathe.oval[0] * angle.cos(), p[0], p[1] * lathe.oval[1] * angle.sin()));
                        on.push([i as f32 / lathe.sides as f32, p[3]]);
                        wear.push(p[2]);
                    }
                }
                // Flat ends lie round on the map and not as a ring drawn out: cut off where they turn flat.
                let wide = lathe.sides as usize + 1;
                let flat = |a: usize, b: usize| {
                    let (a, b) = (&profile[a], &profile[b]);
                    (b[0] - a[0]).abs() < 0.35 * (b[1] - a[1]).abs()
                };
                let mut from = 0;
                while from + 1 < profile.len() {
                    let disc = flat(from, from + 1);
                    let mut to = from + 1;
                    while to + 1 < profile.len() && flat(to, to + 1) == disc {
                        to += 1;
                    }
                    let of = from * wide..(to + 1) * wide;
                    let part = Patch {
                        wide,
                        points: points[of.clone()].to_vec(),
                        on: on[of.clone()].to_vec(),
                        uv: if disc { points[of.clone()].iter().map(|p| [p.x, -p.z]).collect() } else { lengths(&points[of.clone()], wide) },
                        wear: wear[of].to_vec(),
                    };
                    if disc { out.disc(&part) } else { out.patch(&part, lathe.cut) }
                    from = to;
                }
            }
            Maker::Thing(thing) => {
                let (first, chart) = (out.skin.points.len() as u32, out.chart());
                let [wear, rand, dust] = std::array::from_fn(|k| &thing.carried[k].1);
                for (k, p) in thing.points.iter().enumerate() {
                    out.point(*p, [0.0; 2], wear[k]);
                    out.told.push([rand[k], dust[k]]);
                }
                for t in 0..thing.triangles.len() {
                    out.surface = thing.surface[t];
                    out.triangle(thing.triangles[t].map(|i| i + first), thing.along[t], thing.flat[t], thing.chart[t] + chart);
                }
            }
            Maker::Block(block, size, times) => {
                let size = size.at(&given(0.0, 0.0));
                if size.iter().any(|v| *v <= 0.0) {
                    return Err(format!("a block of {size:?} is nothing"));
                }
                out.block(block, size, chance(out.surface + 101, copy[0] as u32 * 7 + times) * 9.0);
            }
        }
        Ok(())
    }
}

impl Making<'_> {
    /// Rings about +y laid as they are seen from over them.
    fn disc(&mut self, patch: &Patch) {
        let before = self.skin.triangles.len();
        self.patch(patch, 1);
        // Seen from below, it is turned over to lie the right way round.
        for t in before..self.skin.triangles.len() {
            let up = self.skin.face(t).y;
            let points = self.skin.corners(t);
            self.skin.flat[t] = points.map(|p| [p.x * if up > 0.0 { 1.0 } else { -1.0 }, -p.z].map(|v| v * self.fine));
        }
    }

    fn block(&mut self, block: &Block, size: [f32; 3], offset: f32) {
        let half = size.map(|v| v * 0.5);
        let cut = block.chamfer.min(half[0].min(half[1]).min(half[2]) * 0.9);
        let longest = (0..3).max_by(|a, b| size[*a].total_cmp(&size[*b])).expect("three");
        // Each side a grid whose border is folded back over its edges to the chamfer's middle.
        for (axis, sign) in [(0, 1.0f32), (0, -1.0), (1, 1.0), (1, -1.0), (2, 1.0), (2, -1.0)] {
            let (mut a, mut b) = ((axis + 1) % 3, (axis + 2) % 3);
            // `b` runs the way of the photographs.
            if a == longest {
                (a, b) = (b, a);
            }
            let along = |k: usize| -> Vec<(f32, bool)> {
                let inner = half[k] - cut;
                let steps = block.steps[k].max(1);
                let mut all: Vec<(f32, bool)> = (0..=steps).map(|i| (inner * (2.0 * i as f32 / steps as f32 - 1.0), false)).collect();
                if cut > 0.0 {
                    let out = half[k] - 0.5 * cut;
                    all.insert(0, (-out, true));
                    all.push((out, true));
                }
                all
            };
            let (mut across, rows) = (along(a), along(b));
            // Facing out of the block.
            let unit = |k: usize| V3::from(std::array::from_fn::<f32, 3, _>(|j| if j == k { 1.0 } else { 0.0 }));
            if unit(a).cross(unit(b)).dot(unit(axis)) * sign < 0.0 {
                across.reverse();
            }
            let (mut points, mut uv, mut on, mut wear) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for (q, folded_b) in &rows {
                for (p, folded_a) in &across {
                    let mut at = [0.0; 3];
                    (at[a], at[b]) = (*p, *q);
                    let folds = u32::from(*folded_a) + u32::from(*folded_b);
                    // One fold is the middle of a chamfer, two the middle of a corner's three.
                    at[axis] = sign * (half[axis] - [0.0, 0.5, 2.0 / 3.0][folds as usize] * cut);
                    if folds == 2 {
                        at[a] = p.signum() * (half[a] - cut * 2.0 / 3.0);
                        at[b] = q.signum() * (half[b] - cut * 2.0 / 3.0);
                    }
                    points.push(V3::from(at));
                    uv.push([p + offset * (1.0 + axis as f32), q + offset * sign]);
                    on.push([p / size[a] + 0.5, q / size[b] + 0.5]);
                    wear.push(if folds > 0 { 1.0 } else { 0.0 });
                }
            }
            self.patch(&Patch { wide: across.len(), points, on, uv, wear }, 1);
        }
        debug_assert!(self.first <= self.skin.points.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laid(shape: &str) -> Skin {
        let shape: Shape = serde_json::from_str(shape).unwrap();
        let shop = Shop { lines: &[], things: &BTreeMap::new(), surfaces: &BTreeMap::from([(("a".into(), None), 0)]), joints: &BTreeMap::from([("root".into(), vec![0]), ("tip".into(), vec![1]), ("link".into(), vec![2, 3, 4])]) };
        let mut skin = Skin::default();
        shape.lay(&shop, 0, &mut skin).unwrap();
        skin.shade(0.9, &[]);
        skin
    }

    /// How much room a closed surface holds: less than nothing if it faces in.
    fn holds(skin: &Skin) -> f32 {
        (0..skin.triangles.len()).map(|t| { let [a, b, c] = skin.corners(t); a.dot(b.cross(c)) / 6.0 }).sum()
    }

    fn sane(skin: &Skin) {
        for t in 0..skin.triangles.len() {
            let [a, b, c] = skin.flat[t];
            assert!((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) >= -1e-9, "{t} lies turned over: {:?}", skin.flat[t]);
        }
        assert!(skin.carried.iter().all(|(_, v)| v.len() == skin.points.len()));
        assert_eq!(skin.chart.len(), skin.triangles.len());
    }

    #[test]
    fn closed_shapes_face_out_and_hold_what_they_should() {
        let block = laid(r#"{"surface": "a", "block": {"size": "[0.2, 0.1, 0.4]", "chamfer": 0.004}}"#);
        assert!((holds(&block) - 0.008).abs() < 2e-4, "{}", holds(&block));
        let turned = laid(r#"{"surface": "a", "lathe": {"profile": [[0, 0], [0, 0.1], [0.5, 0.1], [0.5, 0]], "sides": 64}}"#);
        assert!((holds(&turned) - 0.0157).abs() < 2e-4, "{}", holds(&turned));
        let told = laid(r#"{"surface": "a", "lathe": {"profile": {"over": "[0.5 * t, 0.1, 0]", "steps": 5}, "sides": 64}}"#);
        assert_eq!((told.points.len(), told.triangles.len()), (6 * 65, 5 * 64 * 2));
        let swept = laid(r#"{"surface": "a", "sweep": {"path": "[0, t, 0]", "steps": 4, "section": "[0.1 * cos(2 * pi * s), 0.1 * sin(2 * pi * s)]", "sides": 64}}"#);
        assert!((holds(&swept) - 0.0314).abs() < 3e-4, "{}", holds(&swept));
        let backwards = laid(
            r#"{"surface": "a", "sweep": {"path": "[0, 0, 1 - t]", "steps": 1, "sides": 64, "section": "[0.1 * cos(2 * pi * s), 0 - 0.1 * sin(2 * pi * s), 0]"}}"#,
        );
        assert!((holds(&backwards) - 0.0314).abs() < 3e-4, "{}", holds(&backwards));
        sane(&backwards);
        // Its ends meet and are left open: a ring, however few steps it is told in.
        let ring = laid(r#"{"surface": "a", "sweep": {"path": "[cos(2 * pi * t), 0, sin(2 * pi * t)]", "up": "[0, 1, 0]", "steps": 64, "section": "[0.1 * cos(2 * pi * s), 0.1 * sin(2 * pi * s)]", "sides": 32}}"#);
        assert!((holds(&ring) - 0.1974).abs() < 3e-3, "{}", holds(&ring));
        assert_eq!(ring.triangles.len(), 64 * 32 * 2);
        let mirrored = laid(r#"{"surface": "a", "at": "[1, 0, 0]", "mirror": "x", "block": {"size": "[0.2, 0.1, 0.4]"}}"#);
        assert!((holds(&mirrored) - 0.016).abs() < 1e-5, "{}", holds(&mirrored));
        [&block, &turned, &swept, &ring, &mirrored].into_iter().for_each(sane);
    }

    #[test]
    fn a_sheet_faces_across_towards_along() {
        let sheet = laid(r#"{"surface": "a", "sheet": {"across": 2, "along": [0, 0.3, 1], "point": "[s, t, 0]", "uv": "[t, s]"}}"#);
        assert_eq!(sheet.triangles.len(), 8);
        assert!(sheet.normals.iter().flatten().all(|n| n.z > 0.99));
        assert!(laid(r#"{"surface": "a", "sheet": {"across": 1, "along": 1, "point": "[s, t, 0]", "over": true}}"#).normals[0][0].z < -0.99);
        sane(&sheet);
    }

    #[test]
    fn a_sheet_and_its_back_are_split_alike() {
        let split = |back: &str| {
            let skin = laid(&format!(r#"{{"surface": "a", "sheet": {{"across": 4, "along": 4, "point": "[s, t, 0.1 * sin(pi * s) * sin(pi * t)]"{back}}}}}"#));
            let mut of: Vec<_> = (0..skin.triangles.len()).map(|t| { let mut c = skin.corners(t).map(|p| [p.x, p.y].map(f32::to_bits)); c.sort_unstable(); c }).collect();
            of.sort_unstable();
            of
        };
        assert_eq!(split(""), split(r#", "over": true"#));
    }

    #[test]
    fn copies_are_placed_worn_and_carried_by_their_expressions() {
        let skin = laid(r#"{"surface": "a", "times": 3, "at": "[i, 0, 0]", "wear": "from(x, 1.5)", "rides": {"tip": "remap(x, 1, 2)"}, "block": {"size": "[0.1, 0.1, 0.1]"}}"#);
        let of = |x: f32| (0..skin.points.len()).filter(|i| (skin.points[*i].x - x).abs() < 0.2).collect::<Vec<_>>();
        assert_eq!(of(0.0).len(), of(2.0).len());
        assert!(of(2.0).iter().all(|i| skin.carried[0].1[*i] == 1.0));
        assert!(of(0.0).iter().all(|i| skin.carried[0].1[*i] == 0.0 && skin.rides[*i] == [(0, 1.0)]));
        let whole = of(2.05).into_iter().find(|i| skin.points[*i].x >= 2.0).unwrap();
        assert_eq!(skin.rides[whole], [(1, 1.0)]);
    }

    #[test]
    fn a_point_rides_each_joint_of_a_chain_by_its_own_share() {
        let skin = laid(r#"{"surface": "a", "rides": {"link": "max(0, 1 - abs(4 * t - j - 1))"}, "sheet": {"across": 1, "along": 8, "point": "[s, t, 0]"}}"#);
        let at = |t: f32| skin.rides[skin.points.iter().position(|p| p.y == t).unwrap()].clone();
        assert_eq!((at(0.0), at(0.25)), (vec![(0, 1.0)], vec![(2, 1.0)]));
        assert_eq!((at(0.375), at(0.875)), (vec![(2, 0.5), (3, 0.5)], vec![(4, 0.5), (0, 0.5)]));
    }

    #[test]
    fn copies_that_share_the_map_lie_where_the_first_does() {
        let own = laid(r#"{"surface": "a", "times": 3, "at": "[2 * i + 1, 0, 0]", "mirror": "x", "block": {"size": "[0.2 + 0.1 * i, 0.1, 0.4]"}}"#);
        let skin = laid(r#"{"surface": "a", "times": 3, "shared": true, "at": "[2 * i + 1, 0, 0]", "mirror": "x", "block": {"size": "[0.2 + 0.1 * i, 0.1, 0.4]"}}"#);
        assert_eq!(skin.points, own.points);
        assert!((holds(&skin) - holds(&own)).abs() < 1e-5 && holds(&skin) > 0.0, "{}", holds(&skin));
        let each = skin.triangles.len() / 6;
        let sorted = |t: usize| { let mut c = skin.flat[t].map(|p| p.map(f32::to_bits)); c.sort_unstable(); c };
        assert!((0..skin.triangles.len()).all(|t| sorted(t) == sorted(t % each) && skin.chart[t] == skin.chart[t % each]));
        assert_eq!(own.chart.iter().max().unwrap() + 1, 6 * (skin.chart.iter().max().unwrap() + 1));
    }
}
