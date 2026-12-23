//! A town as drawn: boxes (box pieces and box decor, each with its material's look, for a
//! renderer's patterned boxes) and triangle meshes of every other piece (its hull's faces:
//! roofs, round walls, cones, decks, braces) and decor shape (beams, tubes), each vertex with
//! its material and where it is on its face ([`MeshVertex`]: metres along the face's level
//! direction and up it from its lowest edge), so a renderer lays the material's pattern out on
//! a mesh as on a box, roof tiles in courses from the eaves. Plain CPU data, in chunks a client
//! can cull and rebuild one at a time: each chunk's buildings dressed ([`crate::Settlement::dress`])
//! and drawn from their pieces and that [`Dressed`]. Presentation: any float math is fine here.
//! Nothing drawn z-fights: dressing settles what would ([`fights`]). The bays of a run standing
//! side by side ([`crate::Piece::joined`]) are drawn as the one solid they were cut from, in one
//! variation ([`Variation`]): no seam, no faces between them, nothing more to draw than the piece.

use integra_kernel::math::{Aabb, Vec3};
use integra_kernel::{Pattern, Weathering};
use integra_math::color::{MISSING, hex_linear};
use integra_math::vec::{UP, add, cross, dot, face_normal, normalize_or, perpendicular, scale, sub};

use crate::{Decor, Dressed, Hull, Plane, Settlement, Shape};

mod fights;
pub use fights::{APART, COPLANAR, Drawn, Fight, LEAST_OVERLAP, Shared, fights, settle_mesh, shared, told_apart};
pub(crate) use fights::settle;

/// How a material is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Linear RGB.
    pub color: [f32; 3],
    /// What its faces are dressed as.
    pub pattern: Pattern,
    pub scale: f32,
    pub roughness: f32,
    pub emissive: f32,
    /// How it has aged where the town stands.
    pub weathering: Weathering,
}

impl Look {
    /// Whether it glows as a lamp does (`emissive` at least 1: lamps, embers, candles), rather
    /// than not at all or as a screen lit from behind.
    pub fn lamp(&self) -> bool {
        self.emissive >= 1.0
    }
}

/// Every material's look, in index order.
pub fn looks(town: &Settlement) -> Vec<Look> {
    town.recipe
        .materials
        .values()
        .map(|m| Look {
            color: hex_linear(&m.color).unwrap_or(MISSING),
            pattern: m.pattern,
            scale: m.scale,
            roughness: m.roughness,
            emissive: m.emissive,
            weathering: town.recipe.weathering_of(m),
        })
        .collect()
}

/// What tells one building's pieces from another's in how they are drawn (each house its own
/// shade and age within its materials' colours): the building's index in the high 16 bits, the
/// piece's (or decor's, past the pieces) within it in the low 16.
pub fn seed(building: u32, part: u32) -> u32 {
    (building & 0xffff) << 16 | (part & 0xffff)
}

/// The parts of a building's variation ([`seed`]): each piece its own place among its pieces,
/// but the bays of a run ([`crate::Piece::joined`]) all their first's, so a run has the one
/// variation the piece it was cut from had; its decor after them, each its place among its decor.
/// Built only of what is planned, so it reads back the piece or the decor a seed is of
/// ([`Variation::of`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Variation {
    building: u32,
    /// Its first piece (an index into the town's pieces).
    start: u32,
    /// Each of its pieces' part, in order.
    parts: Vec<u32>,
    /// Each part's first piece (an index within the building).
    firsts: Vec<u32>,
}

/// What a part of a building's variation is of ([`Variation::of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    /// A piece (an index into the town's pieces): a run's first.
    Piece(u32),
    /// A decor shape (its place among its building's decor).
    Decor(u32),
}

impl Variation {
    pub fn of_building(town: &Settlement, b: u32) -> Variation {
        let building = &town.buildings[b as usize];
        let (mut parts, mut firsts) = (Vec::with_capacity(building.pieces.len()), Vec::new());
        for (k, piece) in building.pieces(town).iter().enumerate() {
            if !piece.joined || firsts.is_empty() {
                firsts.push(k as u32);
            }
            parts.push(firsts.len() as u32 - 1);
        }
        Variation { building: b, start: building.pieces.start, parts, firsts }
    }

    /// The seed piece `p` (an index into the town's pieces, of this building) is drawn with.
    pub fn piece(&self, p: u32) -> u32 {
        seed(self.building, self.parts[(p - self.start) as usize])
    }

    /// The seed the `j`th of the building's decor is drawn with.
    pub fn decor(&self, j: u32) -> u32 {
        seed(self.building, self.firsts.len() as u32 + j)
    }

    /// What a `seed` of this building's is of.
    pub fn of(&self, seed: u32) -> Of {
        let part = seed & 0xffff;
        match self.firsts.get(part as usize) {
            Some(&k) => Of::Piece(self.start + k),
            None => Of::Decor(part - self.firsts.len() as u32),
        }
    }
}

/// A solid drawn of a building: a piece, or bays of one run standing side by side
/// ([`crate::Piece::joined`]) drawn as the one piece they were cut from.
#[derive(Clone, Copy, Debug)]
struct Solid {
    /// Its first piece (an index into the town's pieces), what it is drawn as.
    piece: u32,
    hull: Hull,
    /// Whether its pieces' own hulls are boxes (drawn as boxes).
    boxed: bool,
}

/// What of building `b` is drawn, solid by solid: each piece `drawn` says to draw, with the hull
/// `hull` gives it, the bays of a run drawn side by side merged into one (in the hull the pieces
/// were cut from), so a run whole is drawn as the piece it was, and broken, each stretch of it
/// still standing as one; a piece `alone` says (a wall open through a window) never merged.
fn solids(
    town: &Settlement,
    b: u32,
    drawn: &dyn Fn(u32) -> bool,
    alone: &dyn Fn(u32) -> bool,
    hull: &dyn Fn(u32) -> Hull,
) -> Vec<Solid> {
    let mut out: Vec<Solid> = Vec::new();
    let mut last: Option<u32> = None;
    for p in town.buildings[b as usize].pieces.clone() {
        if !drawn(p) {
            last = None;
            continue;
        }
        let piece = &town.pieces[p as usize];
        let h = hull(p);
        let lone = alone(p);
        if piece.joined
            && !lone
            && last == Some(p - 1)
            && let Some(prev) = out.last_mut()
            && prev.boxed == piece.hull.is_box()
            && let Some(merged) = merged(&prev.hull, &h)
        {
            prev.hull = merged;
        } else {
            out.push(Solid { piece: p, hull: h, boxed: piece.hull.is_box() });
        }
        last = (!lone).then_some(p);
    }
    out
}

/// Two bays of a run drawn as one: the hull they were cut from (their boxes' and cuts' together),
/// if they are side by side (it holds what both do and no more).
fn merged(a: &Hull, b: &Hull) -> Option<Hull> {
    let mut cuts: Vec<Plane> = a.cuts().to_vec();
    for c in b.cuts() {
        if !cuts.contains(c) {
            cuts.push(*c);
        }
    }
    if cuts.len() > Hull::CUTS {
        return None;
    }
    // Their boxes together; but a side of it neither has a face on (its cuts meet it only along
    // an edge: a slab's underside) is left to its cuts, so where each bay's box was shrunk to
    // it a hair apart leaves no sliver of a face.
    let (mut lo, mut hi) = (a.bounds.min.min(b.bounds.min), a.bounds.max.max(b.bounds.max));
    let faces = [a.faces(), b.faces()];
    for axis in 0..3 {
        for (high, at) in [(false, lo.axis(axis)), (true, hi.axis(axis))] {
            let faced = faces.iter().flatten().any(|f| {
                let n = f.plane.normal.axis(axis);
                let side = if high { n > 0.999 } else { n < -0.999 };
                side && (f.points[0].axis(axis) - at).abs() < 1e-4 && face_area(&f.points) > 1e-6
            });
            if !faced {
                if high {
                    hi.set_axis(axis, at + 0.05);
                } else {
                    lo.set_axis(axis, at - 0.05);
                }
            }
        }
    }
    let hull = Hull::cut(Aabb { min: lo, max: hi }, &cuts)?;
    let (whole, parts) = (hull.volume(), a.volume() + b.volume());
    ((whole - parts).abs() <= 0.01 * parts.max(1e-3)).then_some(hull)
}

/// The area of a flat polygon (its corners in order round it).
fn face_area(points: &[Vec3]) -> f32 {
    let mut sum = Vec3::ZERO;
    for k in 1..points.len().saturating_sub(1) {
        sum += (points[k] - points[0]).cross(points[k + 1] - points[0]);
    }
    sum.length() * 0.5
}

/// Where soot darkens a wall over a window: a plume rising from the opening's head on the
/// wall's outer face, as strong as the wall's material soots (`Weathering::soot`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Soot {
    /// The middle of the plume, on the wall's outer face.
    pub center: [f32; 3],
    /// Out of the wall, level.
    pub out: [f32; 3],
    pub width: f32,
    pub height: f32,
    pub strength: f32,
}

/// Soot over the town's windows in walls whose material soots.
pub fn soot(town: &Settlement, looks: &[Look]) -> Vec<Soot> {
    town.windows
        .iter()
        .filter_map(|w| {
            let piece = town.pieces.get(w.piece as usize)?;
            // A held form's walls are drawn only once a game stands it: no soot is laid for them.
            if !town.planned(piece.building) {
                return None;
            }
            let strength = looks[piece.material as usize].weathering.soot;
            let (o, out) = (w.opening, w.out);
            let size = o.max - o.min;
            let width = (size.x * out.z.abs() + size.z * out.x.abs()).max(0.2) * 1.4;
            let reach = size.x * out.x.abs() + size.z * out.z.abs();
            let height = size.y * 0.9;
            let c = o.center();
            let center = [c.x + out.x * reach * 0.5, o.max.y + height * 0.5, c.z + out.z * reach * 0.5];
            (strength > 0.0).then_some(Soot { center, out: [out.x, 0.0, out.z], width, height, strength })
        })
        .collect()
}

/// A box to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawBox {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub material: u16,
    /// How much light it is drawn in: 1 in its material's own look, less for what is seen in
    /// the shade (the room through a window held open).
    pub shade: f32,
    /// The piece it is (or is part of), [`Decor::ALWAYS`] for none.
    pub piece: u32,
    /// Its variation ([`seed`]).
    pub seed: u32,
    /// The height of the ground its building stands on, metres.
    pub ground: f32,
    /// In a room of its building ([`indoors`]): a room's lamp, lit at every hour, where one
    /// outdoors is lit of an evening.
    pub indoors: bool,
}

/// How far round a room's box a point still counts as in it, metres.
const ROOM_MARGIN: f32 = 0.05;

/// The rooms of building `b` of `town`: each storey's box ([`crate::Storey::room`]).
pub fn rooms(town: &Settlement, b: u32) -> Vec<([f32; 3], [f32; 3])> {
    town.buildings[b as usize].storeys(town).iter().map(|s| (s.room.min.into_array(), s.room.max.into_array())).collect()
}

/// Whether `p` is in one of `rooms` ([`rooms`]): inside its walls, between its floor and its
/// ceiling.
pub fn indoors(rooms: &[([f32; 3], [f32; 3])], p: [f32; 3]) -> bool {
    rooms.iter().any(|(lo, hi)| (0..3).all(|k| p[k] > lo[k] - ROOM_MARGIN && p[k] < hi[k] + ROOM_MARGIN))
}

fn centre(lo: [f32; 3], hi: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5)
}

/// The extent of a shape: `(min, max)`.
pub fn shape_bounds(shape: &Shape) -> ([f32; 3], [f32; 3]) {
    match *shape {
        Shape::Box { min, max } => (min, max),
        Shape::Beam { a, b, width, height, .. } => {
            let r = width.max(height);
            (
                [a[0].min(b[0]) - r, a[1].min(b[1]) - height, a[2].min(b[2]) - r],
                [a[0].max(b[0]) + r, a[1].max(b[1]) + 0.01, a[2].max(b[2]) + r],
            )
        }
        Shape::Tube { a, b, radius } => (
            [a[0].min(b[0]) - radius, a[1].min(b[1]) - radius, a[2].min(b[2]) - radius],
            [a[0].max(b[0]) + radius, a[1].max(b[1]) + radius, a[2].max(b[2]) + radius],
        ),
    }
}

/// The corners of a shape as it is drawn (a tube's rims, ten points each): what a check that
/// decor stays on its pieces ([`crate::PROUD`]) samples.
pub fn shape_points(shape: &Shape) -> Vec<[f32; 3]> {
    match *shape {
        Shape::Box { min, max } => (0..8)
            .map(|k| [if k & 1 == 0 { min[0] } else { max[0] }, if k & 2 == 0 { min[1] } else { max[1] }, if k & 4 == 0 { min[2] } else { max[2] }])
            .collect(),
        Shape::Beam { a, b, width, height, mitre } => beam_corners(a, b, width, height, mitre).to_vec(),
        Shape::Tube { a, b, radius } => {
            let d = normalize_or(sub(b, a), UP);
            let u = perpendicular(d);
            let v = cross(d, u);
            let mut out = Vec::with_capacity(20);
            for at in [a, b] {
                for k in 0..TUBE_SIDES {
                    let t = k as f32 / TUBE_SIDES as f32 * std::f32::consts::TAU;
                    out.push(add(at, add(scale(u, radius * t.cos()), scale(v, radius * t.sin()))));
                }
            }
            out
        }
    }
}

/// Sides round a tube.
const TUBE_SIDES: usize = 10;

/// A beam's eight corners: the bottom four counter-clockwise seen from above, then the top.
fn beam_corners(a: [f32; 3], b: [f32; 3], width: f32, height: f32, mitre: [f32; 2]) -> [[f32; 3]; 8] {
    let d = sub(b, a);
    let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
    if flat < 1e-3 {
        // Upright: a post `width` by `height` in section.
        let (hx, hz) = (width * 0.5, height * 0.5);
        let (lo, hi) = if a[1] < b[1] { (a, b) } else { (b, a) };
        let c = |x: f32, y: f32, z: f32| [lo[0] + x, y, lo[2] + z];
        return [
            c(-hx, lo[1], -hz),
            c(hx, lo[1], -hz),
            c(hx, lo[1], hz),
            c(-hx, lo[1], hz),
            c(-hx, hi[1], -hz),
            c(hx, hi[1], -hz),
            c(hx, hi[1], hz),
            c(-hx, hi[1], hz),
        ];
    }
    let s = scale([-d[2] / flat, 0.0, d[0] / flat], width * 0.5);
    let down = [0.0, -height, 0.0];
    // Each end's corners where its cut crosses the side lines: along the beam (sloping as it
    // does) by its mitre for every metre across.
    let [sa, sb] = mitre.map(|m| add(s, scale(d, m * width * 0.5 / flat)));
    let (a0, a1) = (sub(a, sa), add(a, sa));
    let (b0, b1) = (sub(b, sb), add(b, sb));
    // Wind the bottom counter-clockwise from above whichever way the beam runs.
    let mut ring = [add(a0, down), add(b0, down), add(b1, down), add(a1, down)];
    let mut top = [a0, b0, b1, a1];
    let n = cross(sub(ring[1], ring[0]), sub(ring[2], ring[0]));
    if n[1] > 0.0 {
        ring.reverse();
        top.reverse();
    }
    [ring[0], ring[1], ring[2], ring[3], top[0], top[1], top[2], top[3]]
}

/// A coarse stand-in for some buildings, for a client to draw them by from far off (a town's
/// chunk beyond the distance it is drawn in full at): their pieces as the plan has them, without
/// decor, kits or detail meshes, each face in its material as [`mesh`] draws it, for pieces
/// `shown` says are there. A box piece less than `least` metres across in every direction is
/// left out (a sill, a step, a post); the rest are whole, so walls keep their outline and roofs
/// their pitch and their eaves. Building it needs no dressing: it can be made for every chunk
/// of a town at once.
pub fn proxy(
    town: &Settlement,
    buildings: &[u32],
    looks: &[Look],
    least: f32,
    shown: &dyn Fn(u32) -> bool,
) -> (Vec<MeshVertex>, Vec<u32>) {
    let mut m = MeshBuilder::default();
    for &b in buildings {
        let building = &town.buildings[b as usize];
        m.ground = building.origin[1];
        let variation = Variation::of_building(town, b);
        let drawn = |p: u32| !town.pieces[p as usize].hidden && shown(p);
        for s in solids(town, b, &drawn, &|_| false, &|p| town.pieces[p as usize].hull) {
            let piece = &town.pieces[s.piece as usize];
            if s.boxed {
                let bounds = s.hull.bounds;
                let across = (bounds.max - bounds.min).into_array().into_iter().fold(0.0, f32::max);
                if across < least {
                    continue;
                }
            }
            m.seed = variation.piece(s.piece);
            m.hull(piece, &s.hull, looks);
        }
    }
    (m.vertices, m.indices)
}

/// Buildings grouped into square chunks of `size` metres by where they stand: `(chunk centre,
/// buildings)`, in row order. The town as planned, its held forms ([`crate::Held`]) left out,
/// unless `held`: then they are in their chunks too, for a game that stands some of them to draw
/// those (and hide the rest).
pub fn chunks(town: &Settlement, size: f32, held: bool) -> Vec<([f32; 2], Vec<u32>)> {
    let mut keyed: Vec<((i32, i32), u32)> = town
        .buildings
        .iter()
        .enumerate()
        .filter(|(i, _)| held || town.planned(*i as u32))
        .map(|(i, b)| {
            let c = b.bounds.center();
            (((c.z / size).floor() as i32, (c.x / size).floor() as i32), i as u32)
        })
        .collect();
    keyed.sort_unstable();
    let mut out: Vec<([f32; 2], Vec<u32>)> = Vec::new();
    let mut last = None;
    for ((r, c), b) in keyed {
        if last != Some((r, c)) {
            out.push(([(c as f32 + 0.5) * size, (r as f32 + 0.5) * size], Vec::new()));
            last = Some((r, c));
        }
        out.last_mut().expect("pushed").1.push(b);
    }
    out
}

/// Something of a town that glows as a lamp does ([`lamps`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    /// Its centre, and its size across, metres.
    pub at: [f32; 3],
    pub size: f32,
    /// In a room of its building ([`indoors`]): a room's lamp, hearth or candle, lit at every
    /// hour; else a lantern of the street, lit of an evening.
    pub indoors: bool,
}

/// Where some dressed buildings glow: every piece and decor shape of theirs in a material that
/// glows as a lamp does ([`Look::lamp`]), for pieces `shown` says
/// are there, but for buildings nobody keeps a light in ([`Settlement::unlit`]). What a renderer
/// lights rooms and streets by.
pub fn lamps(town: &Settlement, dressed: &Dressed, looks: &[Look], shown: &dyn Fn(u32) -> bool) -> Vec<Glow> {
    let glows = |m: u16| looks[m as usize].lamp();
    let mut out = Vec::new();
    for (k, &(b, _)) in dressed.buildings.iter().enumerate() {
        if town.unlit(b) {
            continue;
        }
        let building = &town.buildings[b as usize];
        let rooms = rooms(town, b);
        let mut glow = |lo: [f32; 3], hi: [f32; 3]| {
            let at = centre(lo, hi);
            let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max);
            out.push(Glow { at, size, indoors: indoors(&rooms, at) });
        };
        for p in building.pieces.clone() {
            let piece = &town.pieces[p as usize];
            if glows(piece.material) && shown(p) {
                let bounds = piece.hull.bounds;
                glow(bounds.min.into_array(), bounds.max.into_array());
            }
        }
        for decor in dressed.decor_of(k) {
            if glows(decor.material) && decor.drawn(shown) {
                let (lo, hi) = shape_bounds(&decor.shape);
                glow(lo, hi);
            }
        }
    }
    out
}

/// What of some dressed buildings is drawn as boxes: their pieces not drawn by decor (nor by a
/// kit or a detail mesh, [`Dressed::covers`]), nor open through their windows (drawn in the
/// [`mesh`]), and their box decor; `shown` says which pieces are there to draw (a game hides
/// what broke).
pub fn boxes(town: &Settlement, dressed: &Dressed, shown: &dyn Fn(u32) -> bool) -> Vec<DrawBox> {
    let mut out = Vec::new();
    for (k, &(b, _)) in dressed.buildings.iter().enumerate() {
        let building = &town.buildings[b as usize];
        let rooms = rooms(town, b);
        let glazed = glazed(town, dressed, b);
        let variation = Variation::of_building(town, b);
        let holed = |p: u32| glazed.iter().any(|w| w.piece == p);
        let drawn = |p: u32| !town.pieces[p as usize].hidden && shown(p) && !dressed.covers(p);
        for s in solids(town, b, &drawn, &holed, &|p| *dressed.hull(town, p)) {
            if s.boxed && !holed(s.piece) {
                let (min, max) = (s.hull.bounds.min.into_array(), s.hull.bounds.max.into_array());
                out.push(DrawBox {
                    min,
                    max,
                    material: town.pieces[s.piece as usize].material,
                    shade: 1.0,
                    piece: s.piece,
                    seed: variation.piece(s.piece),
                    ground: building.origin[1],
                    indoors: indoors(&rooms, centre(min, max)),
                });
            }
        }
        for (j, decor) in dressed.decor_of(k).iter().enumerate() {
            if !decor.drawn(shown) {
                continue;
            }
            if let Shape::Box { min, max } = decor.shape {
                let (seed, ground) = (variation.decor(j as u32), building.origin[1]);
                let indoors = indoors(&rooms, centre(min, max));
                out.push(DrawBox { min, max, material: decor.material, shade: 1.0, piece: decor.piece, seed, ground, indoors });
            }
        }
    }
    out
}

/// The windows of building `b` among `dressed` that have sashes ([`Dressed::sashes`]): those
/// drawn open through their walls.
fn glazed<'a>(town: &'a Settlement, dressed: &Dressed, b: u32) -> Vec<&'a crate::Window> {
    let ours = &town.buildings[b as usize].windows;
    dressed.sashes.iter().filter(|(w, _)| ours.contains(w)).map(|(w, _)| &town.windows[*w as usize]).collect()
}

/// The boxes window `window` (an index into the town's windows) is drawn closed with, if its
/// building is among `dressed`: its left sash's and its right one's ([`Dressed::sashes`]), as
/// [`boxes`] draws them.
pub fn window_sashes(town: &Settlement, dressed: &Dressed, window: u32) -> Option<[Vec<DrawBox>; 2]> {
    let w = town.windows.get(window as usize)?;
    let piece = town.pieces.get(w.piece as usize)?;
    let b = piece.building;
    let building = &town.buildings[b as usize];
    let k = dressed.buildings.iter().position(|&(d, _)| d == b)?;
    let first = dressed.buildings[k].1.start;
    let (_, ranges) = dressed.sashes.iter().find(|(s, _)| *s == window)?;
    let rooms = rooms(town, b);
    let variation = Variation::of_building(town, b);
    Some(ranges.clone().map(|range| {
        range
            .filter_map(|j| {
                let decor = &dressed.decor[j as usize];
                let Shape::Box { min, max } = decor.shape else { return None };
                // Its variation as `boxes` gives it: by its place among its building's decor.
                let indoors = indoors(&rooms, centre(min, max));
                let (seed, ground) = (variation.decor(j - first), building.origin[1]);
                Some(DrawBox { min, max, material: decor.material, shade: 1.0, piece: decor.piece, seed, ground, indoors })
            })
            .collect()
    }))
}

/// Window `window`, whose closed sashes are `sashes` ([`window_sashes`]), drawn `how` open (0:
/// shut, 1: wide open): its left sash slid to the left along the wall and its right one to the
/// right (seen from outside), each that share of its own width (wide open, into the wall beside
/// the opening, as into a pocket), leaving the opening clear.
pub fn open_window(town: &Settlement, window: u32, sashes: &[Vec<DrawBox>; 2], how: f32) -> Vec<DrawBox> {
    let out = town.windows[window as usize].out.into_array();
    // To the right, seen from outside (looking along -out).
    let right = [out[2], 0.0, -out[0]];
    let how = how.clamp(0.0, 1.0);
    let mut drawn = Vec::new();
    for (sash, side) in sashes.iter().zip([-1.0f32, 1.0]) {
        let (lo, hi) = sash.iter().fold((f32::MAX, f32::MIN), |(lo, hi), b| {
            let along = |p: [f32; 3]| dot(p, right);
            (lo.min(along(b.min).min(along(b.max))), hi.max(along(b.min).max(along(b.max))))
        });
        let shift = scale(right, side * (hi - lo).max(0.0) * how);
        drawn.extend(sash.iter().map(|b| DrawBox { min: add(b.min, shift), max: add(b.max, shift), ..*b }));
    }
    drawn
}

/// A vertex of a building's mesh ([`mesh`]): where it is, its colour and material, and where it is
/// on its face (what a renderer lays the material's pattern out by: roof tiles from the eaves).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Linear RGB.
    pub color: [f32; 3],
    /// The material its face is drawn in (its colour is that material's, or darker).
    pub material: u16,
    /// Metres along its face's level direction ([`face_frame`]'s `t`; round a round wall,
    /// unrolled), and metres up the face (along `-b`) from the face's lowest edge.
    pub u: f32,
    pub rise: f32,
    /// Metres up its face from the face's lowest edge to its highest, the same for every vertex of
    /// the face (what courses are fitted to: a renderer counts them from it), where they are
    /// arrises (worn); [`SMOOTH`] where the surface runs on round past them (round a tube).
    pub height: f32,
    /// Metres to its face's ends where they are arrises (worn): back along `u` to its first, on
    /// along `u` to its last; [`SMOOTH`] for one where the surface runs on round into the next face
    /// (round a round wall).
    pub ends: [f32; 2],
    /// Grain runs along the face's level direction (boards along the eaves, along a beam lying
    /// down); else down the face (a post).
    pub along_level: bool,
    /// Its variation ([`seed`]).
    pub seed: u32,
    /// The height of the ground its building stands on, metres.
    pub ground: f32,
    /// Its shape is in a room of its building ([`indoors`], as [`DrawBox::indoors`]).
    pub indoors: bool,
}

/// How far from its centre a face's corners may lie, at most, for the face to be lit once, at its
/// centre, rather than corner by corner, metres: what light changes by across it is too little to
/// see, and a town's small decor (the setts of a paved deck, trims) is most of its vertices.
pub const LIT_WHOLE: f32 = 0.45;

/// Where each vertex's light (its ambient occlusion, the sky it sees) is best sampled: a little
/// inside its face (towards the middle of its triangles), a hair out along its normal, so a
/// corner reads its own face's light rather than what is inside the faces it meets. Every
/// vertex of a face no wider than [`LIT_WHOLE`] round its centre is sampled at that centre, so
/// a face's vertices (in order, as [`mesh`] makes them) with the same sample and normal as the
/// one before them share its light.
pub fn light_samples(vertices: &[MeshVertex], indices: &[u32]) -> Vec<[f32; 3]> {
    // Per vertex: the sum of the centres of its triangles, and how many.
    let mut centres = vec![([0.0f32; 3], 0u32); vertices.len()];
    // Its face: the vertices its triangles join it to (each face has vertices of its own).
    let mut face: Vec<u32> = (0..vertices.len() as u32).collect();
    fn root(face: &mut [u32], mut i: u32) -> u32 {
        while face[i as usize] != i {
            face[i as usize] = face[face[i as usize] as usize];
            i = face[i as usize];
        }
        i
    }
    for t in indices.chunks_exact(3) {
        let corners = [0, 1, 2].map(|k| vertices[t[k] as usize].position);
        let c = scale(add(add(corners[0], corners[1]), corners[2]), 1.0 / 3.0);
        for &i in t {
            let (sum, n) = &mut centres[i as usize];
            *sum = add(*sum, c);
            *n += 1;
        }
        let a = root(&mut face, t[0]);
        for &i in &t[1..] {
            let b = root(&mut face, i);
            face[b as usize] = a;
        }
    }
    // Per face: the mean of its corners, and the farthest of them from it.
    let roots: Vec<u32> = (0..vertices.len() as u32).map(|i| root(&mut face, i)).collect();
    let mut middles = vec![([0.0f32; 3], 0u32); vertices.len()];
    for (v, &r) in vertices.iter().zip(&roots) {
        let (sum, n) = &mut middles[r as usize];
        *sum = add(*sum, v.position);
        *n += 1;
    }
    for (sum, n) in &mut middles {
        *sum = scale(*sum, 1.0 / (*n).max(1) as f32);
    }
    let mut widths = vec![0.0f32; vertices.len()];
    for (v, &r) in vertices.iter().zip(&roots) {
        let d = sub(v.position, middles[r as usize].0);
        widths[r as usize] = widths[r as usize].max(dot(d, d).sqrt());
    }
    vertices
        .iter()
        .zip(centres)
        .zip(&roots)
        .map(|((v, (sum, n)), &r)| {
            if n > 0 && widths[r as usize] <= LIT_WHOLE {
                return add(middles[r as usize].0, scale(v.normal, 0.02));
            }
            let inward = if n == 0 { [0.0; 3] } else { sub(scale(sum, 1.0 / n as f32), v.position) };
            let reach = dot(inward, inward).sqrt();
            let step = if reach > 1e-6 { scale(inward, reach.min(0.2).min(reach * 0.3) / reach) } else { [0.0; 3] };
            add(add(v.position, step), scale(v.normal, 0.02))
        })
        .collect()
}

/// An edge of a face that is not an arris ([`MeshVertex::height`], [`MeshVertex::ends`]).
pub const SMOOTH: f32 = 1.0e4;

/// The frame a face with unit normal `n` is laid out in: `t` level along it (along a roof's eaves;
/// x on a level face), `b` down it (down a wall, down a roof's slope; z on a level face). The
/// same frame a renderer takes from the normal.
pub fn face_frame(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let level = [n[2], 0.0, -n[0]];
    let l = (level[0] * level[0] + level[2] * level[2]).sqrt();
    let t = if l > 1e-3 { scale(level, 1.0 / l) } else { [1.0, 0.0, 0.0] };
    (t, cross(t, n))
}

/// A triangle mesh of some dressed buildings' pieces that are not boxes (each its hull's faces:
/// the surface collision meets), of their walls open through their glazed windows (a box's faces
/// round each opening, its pattern laid out over the whole face as a box's would be, and the
/// opening's sides; to the rules the wall is whole) and of their decor's shapes that are not
/// boxes, coloured by their materials (`looks`), for pieces `shown` says are there and the decor
/// of those.
pub fn mesh(
    town: &Settlement,
    dressed: &Dressed,
    looks: &[Look],
    shown: &dyn Fn(u32) -> bool,
) -> (Vec<MeshVertex>, Vec<u32>) {
    let mut m = MeshBuilder::default();
    for (k, &(b, _)) in dressed.buildings.iter().enumerate() {
        let building = &town.buildings[b as usize];
        let rooms = rooms(town, b);
        m.ground = building.origin[1];
        let glazed = glazed(town, dressed, b);
        let variation = Variation::of_building(town, b);
        let holed = |p: u32| glazed.iter().any(|w| w.piece == p);
        let drawn = |p: u32| !town.pieces[p as usize].hidden && shown(p) && !dressed.covers(p);
        for s in solids(town, b, &drawn, &holed, &|p| *dressed.hull(town, p)) {
            let piece = &town.pieces[s.piece as usize];
            let holes: Vec<&crate::Window> = glazed.iter().copied().filter(|w| w.piece == s.piece).collect();
            if s.boxed && holes.is_empty() {
                continue;
            }
            m.seed = variation.piece(s.piece);
            m.indoors = indoors(&rooms, centre(s.hull.bounds.min.into_array(), s.hull.bounds.max.into_array()));
            if s.boxed {
                m.holed(piece, &s.hull, &holes, looks);
            } else {
                m.hull(piece, &s.hull, looks);
            }
        }
        for (j, decor) in dressed.decor_of(k).iter().enumerate() {
            if !decor.drawn(shown) {
                continue;
            }
            m.seed = variation.decor(j as u32);
            let (lo, hi) = shape_bounds(&decor.shape);
            m.indoors = indoors(&rooms, centre(lo, hi));
            m.shape(&decor.shape, decor.material, looks[decor.material as usize].color);
        }
    }
    (m.vertices, m.indices)
}

#[derive(Default)]
struct MeshBuilder {
    vertices: Vec<MeshVertex>,
    indices: Vec<u32>,
    /// What the faces added now are of: their variation, their ground and whether they are in
    /// a room.
    seed: u32,
    ground: f32,
    indoors: bool,
}

/// One flat face to add: its corners (counter-clockwise seen from the front), the normal each is
/// shaded with, its own flat normal (its frame's), and how it is drawn.
struct FaceSpec<'a> {
    points: &'a [[f32; 3]],
    normals: &'a [[f32; 3]],
    flat: [f32; 3],
    color: [f32; 3],
    material: u16,
    /// A round piece's centre (x, z): an upright face of it is unrolled round it.
    round: Option<[f32; 2]>,
    /// Grain along the face's level direction; `None`: decide by the face (along it).
    along: Option<[f32; 3]>,
    /// Whether its edges across `u` (its first and last along it) and across its rise (its
    /// lowest and highest) are arrises; not where it runs on round into the next face.
    arrises: [bool; 2],
}

impl MeshBuilder {
    fn face(&mut self, f: FaceSpec) {
        self.face_of(f, None);
    }

    /// A face that is part of a larger one, `whole` (its corners): laid out, and its arrises worn,
    /// as that face's (what a wall's faces round its openings are).
    fn face_of(&mut self, f: FaceSpec, whole: Option<&[[f32; 3]]>) {
        let (t, b) = face_frame(f.flat);
        let outline = whole.unwrap_or(f.points);
        let lowest = outline.iter().map(|&p| -dot(p, b)).fold(f32::MAX, f32::min);
        let along_level = f.along.is_none_or(|d| dot(d, t).abs() >= dot(d, b).abs());
        let first_angle = f.round.map(|c| (f.points[0][2] - c[1]).atan2(f.points[0][0] - c[0]));
        let base = self.vertices.len() as u32;
        let frame: Vec<(f32, f32)> = f.points.iter().map(|&position| {
            let u = match (f.round, first_angle) {
                (Some(c), Some(a0)) if f.flat[1].abs() < 1e-3 => {
                    // Unrolled round the centre, against the angle (as `t` runs), without a seam
                    // inside the face.
                    let (dx, dz) = (position[0] - c[0], position[2] - c[1]);
                    let mut a = dz.atan2(dx) - a0;
                    a -= (a / std::f32::consts::TAU).round() * std::f32::consts::TAU;
                    -(a0 + a) * (dx * dx + dz * dz).sqrt()
                }
                _ => dot(position, t),
            };
            (u, -dot(position, b) - lowest)
        }).collect();
        let (u_min, u_max, top) = match whole {
            // (A round piece is never cut.)
            Some(whole) => whole.iter().fold((f32::MAX, f32::MIN, 0.0f32), |(lo, hi, top), &p| {
                let u = dot(p, t);
                (lo.min(u), hi.max(u), top.max(-dot(p, b) - lowest))
            }),
            None => {
                let (lo, hi) = frame.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &(u, _)| (lo.min(u), hi.max(u)));
                (lo, hi, frame.iter().map(|&(_, rise)| rise).fold(0.0, f32::max))
            }
        };
        let [across_u, across_rise] = f.arrises;
        let height = if across_rise { top } else { SMOOTH };
        for ((&position, &normal), &(u, rise)) in f.points.iter().zip(f.normals).zip(&frame) {
            let ends = if across_u { [u - u_min, u_max - u] } else { [SMOOTH; 2] };
            let (color, material, seed, ground, indoors) = (f.color, f.material, self.seed, self.ground, self.indoors);
            self.vertices.push(MeshVertex { position, normal, color, material, u, rise, height, ends, along_level, seed, ground, indoors });
        }
        for k in 1..f.points.len() as u32 - 1 {
            self.indices.extend([base, base + k, base + k + 1]);
        }
    }

    /// A piece's hull, face by face: faces that do not face up in its `trim` (a roof's
    /// undersides and verges in timber under its tiles), the rest in its material, and so is an
    /// eave's front (an upright face turned the way a slope of it runs down: the ends of its
    /// tiles, its thatch's cut butts); a round piece's upright faces shaded as the round surface
    /// they are part of (normals turned about its centre).
    fn hull(&mut self, piece: &crate::Piece, hull: &crate::Hull, looks: &[Look]) {
        let faces = hull.faces();
        // Which way each slope of it runs down, level.
        let downhill: Vec<[f32; 2]> = faces
            .iter()
            .map(|f| f.plane.normal.into_array())
            .filter(|n| n[1] > 0.25 && n[1] < 0.999)
            .map(|n| {
                let l = (n[0] * n[0] + n[2] * n[2]).sqrt();
                [n[0] / l, n[2] / l]
            })
            .collect();
        for face in faces {
            let n = face.plane.normal.into_array();
            let upright = n[1].abs() < 1e-3;
            let eave = upright && downhill.iter().any(|d| d[0] * n[0] + d[1] * n[2] > 0.95);
            let trimmed = n[1] < 1e-3 && !eave && !piece.hull.is_box() && piece.trim != piece.material;
            let material = if trimmed { piece.trim } else { piece.material };
            let points: Vec<[f32; 3]> = face.points.iter().map(|p| p.into_array()).collect();
            let normals: Vec<[f32; 3]> = points
                .iter()
                .map(|&position| match piece.round {
                    Some(centre) if upright => {
                        normalize_or([position[0] - centre[0], 0.0, position[2] - centre[1]], UP)
                    }
                    _ => n,
                })
                .collect();
            self.face(FaceSpec {
                points: &points,
                normals: &normals,
                flat: n,
                color: looks[material as usize].color,
                material,
                round: piece.round,
                along: None,
                // A round piece's upright faces run on into each other.
                arrises: [!(upright && piece.round.is_some()), true],
            });
        }
    }

    /// A box piece's faces with its windows' openings (`holes`) cut through it: each face the
    /// openings pierce as the parts of it round them, laid out as the whole face, and each
    /// opening's four sides through the wall, in the piece's material.
    fn holed(&mut self, piece: &crate::Piece, hull: &crate::Hull, holes: &[&crate::Window], looks: &[Look]) {
        let (lo, hi) = (hull.bounds.min.into_array(), hull.bounds.max.into_array());
        let (material, color) = (piece.material, looks[piece.material as usize].color);
        let emit = |m: &mut MeshBuilder, corners: [[f32; 3]; 4], n: [f32; 3], whole: Option<&[[f32; 3]]>| {
            // Counter-clockwise seen from the front.
            let mut points = corners.to_vec();
            if dot(face_normal(points[0], points[1], points[2]), n) < 0.0 {
                points.reverse();
            }
            let normals = [n; 4];
            let spec = FaceSpec {
                points: &points,
                normals: &normals,
                flat: n,
                color,
                material,
                round: None,
                along: None,
                arrises: [true, true],
            };
            m.face_of(spec, whole);
        };
        // The point at `va` along axis `a`, `vu` along `u` and `vv` along `v`.
        let at = |a: usize, va: f32, u: usize, vu: f32, v: usize, vv: f32| {
            let mut p = [0.0f32; 3];
            p[a] = va;
            p[u] = vu;
            p[v] = vv;
            p
        };
        for a in 0..3 {
            // The faces' two axes.
            let (u, v) = match a {
                0 => (2, 1),
                1 => (0, 2),
                _ => (0, 1),
            };
            // The openings through this pair of faces, as rectangles in them.
            let cuts: Vec<[f32; 4]> = holes
                .iter()
                .filter(|w| w.out.into_array()[a].abs() > 0.5)
                .map(|w| {
                    let (o0, o1) = (w.opening.min.into_array(), w.opening.max.into_array());
                    [o0[u].max(lo[u]), o1[u].min(hi[u]), o0[v].max(lo[v]), o1[v].min(hi[v])]
                })
                .filter(|c| c[1] - c[0] > 1e-3 && c[3] - c[2] > 1e-3)
                .collect();
            for (side, va) in [(-1.0f32, lo[a]), (1.0, hi[a])] {
                let mut n = [0.0f32; 3];
                n[a] = side;
                let whole = [
                    at(a, va, u, lo[u], v, lo[v]),
                    at(a, va, u, hi[u], v, lo[v]),
                    at(a, va, u, hi[u], v, hi[v]),
                    at(a, va, u, lo[u], v, hi[v]),
                ];
                if cuts.is_empty() {
                    emit(self, whole, n, None);
                    continue;
                }
                // In columns between the openings' sides: each column's spans clear of the
                // openings across it.
                let mut breaks: Vec<f32> = vec![lo[u], hi[u]];
                breaks.extend(cuts.iter().flat_map(|c| [c[0], c[1]]));
                breaks.sort_by(f32::total_cmp);
                breaks.dedup_by(|x, y| (*x - *y).abs() < 1e-4);
                for pair in breaks.windows(2) {
                    let (u0, u1) = (pair[0], pair[1]);
                    let mut spans: Vec<[f32; 2]> = cuts
                        .iter()
                        .filter(|c| c[0] <= u0 + 1e-4 && c[1] >= u1 - 1e-4)
                        .map(|c| [c[2], c[3]])
                        .collect();
                    spans.sort_by(|x, y| x[0].total_cmp(&y[0]));
                    let mut from = lo[v];
                    for [s0, s1] in spans.into_iter().chain([[hi[v], hi[v]]]) {
                        if s0 > from + 1e-4 {
                            let corners = [
                                at(a, va, u, u0, v, from),
                                at(a, va, u, u1, v, from),
                                at(a, va, u, u1, v, s0),
                                at(a, va, u, u0, v, s0),
                            ];
                            emit(self, corners, n, Some(&whole));
                        }
                        from = from.max(s1);
                    }
                }
            }
            // Each opening's sides, through the wall.
            for c in &cuts {
                let (a0, a1) = (lo[a], hi[a]);
                for (k, value, sign) in [(u, c[0], 1.0f32), (u, c[1], -1.0), (v, c[2], 1.0), (v, c[3], -1.0)] {
                    let (other, r0, r1) = if k == u { (v, c[2], c[3]) } else { (u, c[0], c[1]) };
                    let mut n = [0.0f32; 3];
                    n[k] = sign;
                    let corners = [
                        at(a, a0, k, value, other, r0),
                        at(a, a1, k, value, other, r0),
                        at(a, a1, k, value, other, r1),
                        at(a, a0, k, value, other, r1),
                    ];
                    emit(self, corners, n, None);
                }
            }
        }
    }

    /// A flat polygon (a fan), its normal from its winding (counter-clockwise seen from the
    /// front); `both` adds its back face. Grain runs along `along`.
    fn polygon(&mut self, points: &[[f32; 3]], material: u16, color: [f32; 3], both: bool, along: [f32; 3]) {
        if points.len() < 3 {
            return;
        }
        let n = face_normal(points[0], points[1], points[2]);
        let normals = vec![n; points.len()];
        let arrises = [true; 2];
        self.face(FaceSpec { points, normals: &normals, flat: n, color, material, round: None, along: Some(along), arrises });
        if both {
            // Undersides are in shadow anyway; a little darker reads as depth.
            let back: Vec<[f32; 3]> = points.iter().rev().copied().collect();
            let normals = vec![scale(n, -1.0); points.len()];
            let color = scale(color, 0.8);
            let (flat, along) = (scale(n, -1.0), Some(along));
            self.face(FaceSpec { points: &back, normals: &normals, flat, color, material, round: None, along, arrises });
        }
    }

    /// A box of eight corners (`c[0..4]` the bottom, `c[4..8]` the top, both counter-clockwise
    /// seen from above), its grain along `along`.
    fn hexahedron(&mut self, c: [[f32; 3]; 8], material: u16, color: [f32; 3], along: [f32; 3]) {
        let [a, b, cc, d, e, f, g, h] = c;
        self.polygon(&[e, h, g, f], material, color, false, along); // top
        self.polygon(&[a, b, cc, d], material, color, false, along); // bottom
        self.polygon(&[a, e, f, b], material, color, false, along);
        self.polygon(&[b, f, g, cc], material, color, false, along);
        self.polygon(&[cc, g, h, d], material, color, false, along);
        self.polygon(&[d, h, e, a], material, color, false, along);
    }

    fn shape(&mut self, shape: &Shape, material: u16, color: [f32; 3]) {
        match *shape {
            Shape::Box { .. } => {}
            Shape::Beam { a, b, width, height, mitre } => {
                self.hexahedron(beam_corners(a, b, width, height, mitre), material, color, normalize_or(sub(b, a), UP))
            }
            Shape::Tube { a, b, radius } => {
                let d = normalize_or(sub(b, a), UP);
                let u = perpendicular(d);
                let v = cross(d, u);
                let n = TUBE_SIDES;
                let ring = |k: usize, at: [f32; 3]| {
                    let t = k as f32 / n as f32 * std::f32::consts::TAU;
                    add(at, add(scale(u, radius * t.cos()), scale(v, radius * t.sin())))
                };
                let round = |k: usize| {
                    let t = k as f32 / n as f32 * std::f32::consts::TAU;
                    add(scale(u, t.cos()), scale(v, t.sin()))
                };
                for k in 0..n {
                    let quad = [ring(k, a), ring(k + 1, a), ring(k + 1, b), ring(k, b)];
                    let normals = [round(k), round(k + 1), round(k + 1), round(k)];
                    let flat = normalize_or(add(round(k), round(k + 1)), UP);
                    let along = Some(d);
                    // Round a tube, its sides run on into each other; its rims are on its caps.
                    let arrises = [false; 2];
                    self.face(FaceSpec { points: &quad, normals: &normals, flat, color, material, round: None, along, arrises });
                }
                let cap_a: Vec<[f32; 3]> = (0..n).rev().map(|k| ring(k, a)).collect();
                let cap_b: Vec<[f32; 3]> = (0..n).map(|k| ring(k, b)).collect();
                self.polygon(&cap_a, material, color, false, u);
                self.polygon(&cap_b, material, color, false, u);
            }
        }
    }
}
