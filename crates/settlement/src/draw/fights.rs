//! Z-fighting: two drawn faces that face the same way, lie in one plane (nearer each other than
//! [`COPLANAR`]) and overlap. A depth buffer cannot tell which of the two is in front, so which one
//! is seen changes from pixel to pixel and from frame to frame as the camera moves: a flicker.
//!
//! - **Found** ([`fights`]) on the data a renderer is handed ([`super::boxes`] and
//!   [`super::mesh`]: every piece and every decor shape drawn). Faces only meeting along an edge
//!   do not fight, nor do faces back to back (a face turned away is never drawn), nor an overlap
//!   a third solid hides (it lies inside that solid, just in front of the plane). A tube's round
//!   side lies in no plane, so tubes are left out.
//! - **Settled** ([`settle`]) as a town is dressed, so a style never has to keep its faces apart
//!   by hand: of two faces that fight, one is set back a few millimetres (steps of [`APART`]),
//!   never brought forward, so decor never stands further out of its pieces than it was made.
//!   A piece gives way to decor lying flush with it (drawn with that face set back,
//!   [`Dressed::drawn`]: pieces are rules data, their hulls never change); of two decor shapes
//!   the one dressed first gives way (what is dressed later lies over what was dressed before,
//!   as layers do), and of two pieces the one built first.
//!
//! What is built as one mesh of many shapes (a kit) is settled the same way as it is built
//! ([`settle_mesh`]), its faces found from its triangles ([`shared`]).

use std::collections::HashMap;

use integra_kernel::math::Vec3;
use integra_math::vec::{add, cross, dot, scale, sub};
use integra_spatial::{Hull, Plane};

use super::{beam_corners, face_frame};
use crate::{Dressed, Settlement, Shape};

mod meshes;
pub use meshes::{Shared, settle_mesh, shared, told_apart};

/// Two faces facing the same way nearer each other than this, metres, are one surface to a depth
/// buffer, and fight: a 24-bit buffer's step (the least precise depth a renderer draws a town
/// in) is about this far out where a town is drawn in full.
pub const COPLANAR: f32 = 0.002;

/// How far behind the other a face [`settle`] moves is left, metres: clear of [`COPLANAR`].
pub const APART: f32 = COPLANAR + 0.001;

/// An overlap of less than this, square metres, is where two faces only meet (an edge, a corner,
/// rounding), not a surface they share.
pub const LEAST_OVERLAP: f32 = 1e-4;

/// How far apart, as the cosine of the angle between their normals, two faces may turn and still
/// face the same way.
const SAME_WAY: f32 = 0.9999;

/// The thinnest a solid [`settle`] moves a face of is left, metres.
const THINNEST: f32 = 0.002;

/// How far a point may lie out of a solid, or a box out of a box, and still be in it, metres:
/// rounding, in coordinates a few hundred metres out (well under [`COPLANAR`]).
const ROUNDING: f32 = 5e-4;

/// How many times [`settle`] looks again (a face moved may meet another).
const PASSES: usize = 8;

/// The most steps of [`APART`] [`settle`] sets a face back.
const LAYERS: usize = 8;

/// One of the two things a fight is between: a piece of a building, or a decor shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drawn {
    /// The building (an index into the town's buildings).
    pub building: u32,
    /// The piece it is or goes with (an index into the town's pieces), [`Decor::ALWAYS`] for
    /// decor of no piece.
    pub piece: u32,
    /// The decor it is (an index into [`Dressed::decor`]), `None` for the piece itself.
    pub decor: Option<u32>,
    pub material: u16,
}

/// Two drawn faces that z-fight ([`fights`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fight {
    pub between: [Drawn; 2],
    /// Their planes, each its face's (outward normal, unit length).
    pub planes: [Plane; 2],
    /// The middle of where they overlap.
    pub at: [f32; 3],
    /// How much of them overlaps, square metres.
    pub area: f32,
    /// How far apart they are there, metres (less than [`COPLANAR`]).
    pub gap: f32,
}

/// A convex solid drawn: its outward planes (unit normal, offset) and its box.
struct Solid {
    drawn: Drawn,
    planes: Vec<([f32; 3], f32)>,
    lo: [f32; 3],
    hi: [f32; 3],
}

impl Solid {
    /// Whether `p` is inside it or on its surface, to rounding: what lies flush against a solid
    /// (a slab's end against the next slab along a wall) is as hidden as what lies within it.
    fn holds(&self, p: [f32; 3]) -> bool {
        self.planes.iter().all(|&(n, offset)| dot(n, p) - offset < ROUNDING)
    }
}

/// A face of a solid: its plane and its corners (convex, in order round it).
struct Face {
    /// Its solid (an index into [`Scene::solids`]).
    solid: usize,
    normal: [f32; 3],
    offset: f32,
    points: Vec<[f32; 3]>,
}

/// A face where it is in the order they are looked at, with what tells most pairs apart.
struct Ranked {
    /// By the way it faces (exactly, for the axes most of a town faces), then by its plane's
    /// offset.
    rank: u64,
    offset: f32,
    /// An index into [`Scene::faces`].
    face: usize,
    solid: usize,
    lo: [f32; 3],
    hi: [f32; 3],
}

impl Ranked {
    fn new(faces: &[Face], face: usize) -> Ranked {
        let Face { solid, normal, offset, ref points } = faces[face];
        let way = normal.iter().fold(0, |way, c| way << 10 | ((c * 256.0).round() as i32 + 256) as u64);
        // As `f32::total_cmp` has it.
        let bits = offset.to_bits() as i32;
        let rank = way << 32 | u64::from((bits ^ (((bits >> 31) as u32) >> 1) as i32) as u32 ^ 1 << 31);
        let (lo, hi) = bounds(points);
        Ranked { rank, offset, face, solid, lo, hi }
    }

    /// Whether `next`, after it in the order, may lie in one plane with it (nor may any after that,
    /// if not).
    fn near(&self, next: &Ranked) -> bool {
        self.rank >> 32 == next.rank >> 32 && next.offset - self.offset <= COPLANAR
    }
}

/// What some dressed buildings draw, as convex solids and their faces.
struct Scene {
    solids: Vec<Solid>,
    faces: Vec<Face>,
    /// Each solid by what it is: (decor or not, its decor's or piece's index).
    of: HashMap<(bool, u32), usize>,
    /// The solids' faces, by [`Ranked::rank`]: what may fight is near in it.
    order: Vec<Ranked>,
    /// Solids are only ever cut back, so it holds of them as they were first shaped.
    index: Grid,
}

impl Scene {
    /// What `dressed` draws of the pieces `shown` says are there.
    fn new(town: &Settlement, dressed: &Dressed, shown: &dyn Fn(u32) -> bool) -> Scene {
        let mut scene = Scene {
            solids: Vec::new(),
            faces: Vec::new(),
            of: HashMap::new(),
            order: Vec::new(),
            index: Grid { cells: HashMap::new() },
        };
        for (k, (b, range)) in dressed.buildings.iter().enumerate() {
            let building = &town.buildings[*b as usize];
            for p in building.pieces.clone() {
                let piece = &town.pieces[p as usize];
                if !piece.hidden && shown(p) && !dressed.covers(p) {
                    scene.add(town, dressed, Drawn { building: *b, piece: p, decor: None, material: piece.material });
                }
            }
            for (j, decor) in dressed.decor_of(k).iter().enumerate() {
                if decor.drawn(shown) {
                    let d = range.start + j as u32;
                    scene.add(
                        town,
                        dressed,
                        Drawn { building: *b, piece: decor.piece, decor: Some(d), material: decor.material },
                    );
                }
            }
        }
        scene.rank(0, &[]);
        scene.index = Grid::new(&scene.solids);
        scene
    }

    /// Take the faces the solids `moved` marks had out of the order, and put the ones they have
    /// (from `from` on) in it.
    fn rank(&mut self, from: usize, moved: &[bool]) {
        self.order.retain(|r| !moved[r.solid]);
        self.order.extend((from..self.faces.len()).map(|f| Ranked::new(&self.faces, f)));
        // (Almost in order: a merge.)
        self.order.sort_by_key(|r| (r.rank, r.face));
    }

    fn add(&mut self, town: &Settlement, dressed: &Dressed, drawn: Drawn) {
        let s = self.solids.len();
        self.solids.push(Solid { drawn, planes: Vec::new(), lo: [0.0; 3], hi: [0.0; 3] });
        self.of.insert(key(&drawn), s);
        self.shape(town, dressed, s);
    }

    /// Solid `s`'s planes and faces as `dressed` draws it now.
    fn shape(&mut self, town: &Settlement, dressed: &Dressed, s: usize) {
        let drawn = self.solids[s].drawn;
        let polys: Vec<([f32; 3], f32, Vec<[f32; 3]>)> = match drawn.decor {
            None => hull_faces(dressed.hull(town, drawn.piece)),
            Some(d) => match dressed.decor[d as usize].shape {
                Shape::Box { min, max } => box_faces(min, max),
                Shape::Beam { a, b, width, height, mitre } => corner_faces(&beam_corners(a, b, width, height, mitre)),
                Shape::Tube { .. } => Vec::new(),
            },
        };
        let mut all = Vec::new();
        let mut planes = Vec::new();
        for (normal, offset, points) in polys {
            all.extend_from_slice(&points);
            planes.push((normal, offset));
            self.faces.push(Face { solid: s, normal, offset, points });
        }
        let (lo, hi) = if all.is_empty() { ([0.0; 3], [0.0; 3]) } else { bounds(&all) };
        let solid = &mut self.solids[s];
        // A hull's planes are all of its own, faces or not (what holds a point).
        if drawn.decor.is_none() {
            planes = dressed.hull(town, drawn.piece).planes().map(|p| (p.normal.into_array(), p.offset)).collect();
        }
        (solid.planes, solid.lo, solid.hi) = (planes, lo, hi);
    }

    /// The fights among its faces, the largest overlaps first; with `focus`, only those of a
    /// solid it marks.
    fn fights(&self, focus: Option<&[bool]>) -> Vec<Fight> {
        let mut out = Vec::new();
        let mut look = |x: usize, y: usize| {
            let (a, b) = (&self.order[x], &self.order[y]);
            if a.solid == b.solid || !boxes_meet(a, b) {
                return;
            }
            let (a, b) = (&self.faces[a.face], &self.faces[b.face]);
            if dot(a.normal, b.normal) >= SAME_WAY
                && let Some(fight) = fight(a, b, &self.solids, &self.index)
            {
                out.push((x, y, fight));
            }
        };
        for (x, a) in self.order.iter().enumerate() {
            if let Some(focus) = focus {
                if !focus[a.solid] {
                    continue;
                }
                // Of two marked, the pair is the first's.
                for y in (0..x).rev().take_while(|&y| self.order[y].near(a)) {
                    if !focus[self.order[y].solid] {
                        look(y, x);
                    }
                }
            }
            for y in (x + 1..self.order.len()).take_while(|&y| a.near(&self.order[y])) {
                look(x, y);
            }
        }
        out.sort_by(|(x, y, a), (v, w, b)| b.area.total_cmp(&a.area).then((x, y).cmp(&(v, w))));
        out.into_iter().map(|(_, _, fight)| fight).collect()
    }
}

/// What a solid is, as [`Scene::of`] knows it.
fn key(drawn: &Drawn) -> (bool, u32) {
    match drawn.decor {
        Some(d) => (true, d),
        None => (false, drawn.piece),
    }
}

/// Every pair of drawn faces of some dressed buildings that z-fight (see the module docs): their
/// pieces not hidden, not drawn by a kit or a detail mesh ([`Dressed::covers`]) and that `shown`
/// says are there (each with the hull it is drawn with, [`Dressed::hull`]), and the decor of
/// those, as [`super::boxes`] and [`super::mesh`] draw them. The largest overlaps first.
pub fn fights(town: &Settlement, dressed: &Dressed, shown: &dyn Fn(u32) -> bool) -> Vec<Fight> {
    Scene::new(town, dressed, shown).fights(None)
}

/// Settle what was dressed so nothing drawn of it z-fights (see the module docs): of every
/// fight [`fights`] finds among all of its pieces and decor, the face that gives way set back
/// behind the other, looked for again among what moved while a move made a new one. Faces only
/// ever go back, each to the first step of [`APART`] behind its own plane that clears every face
/// it fought that stays before it, so a run of faces in one plane is set back in a few layers,
/// not one behind another. What cannot move without vanishing (thinner than the step) stays, and
/// the other gives way; two such faces stay fighting.
pub(crate) fn settle(town: &Settlement, dressed: &mut Dressed) {
    let mut scene = Scene::new(town, dressed, &|_| true);
    let mut focus: Option<Vec<bool>> = None;
    for _ in 0..PASSES {
        // What moved meets what it did not before; and what it hid may show: once nothing it
        // meets fights, everything is looked at again.
        let mut found = scene.fights(focus.as_deref());
        if found.is_empty() && focus.take().is_some() {
            found = scene.fights(None);
        }
        if found.is_empty() {
            return;
        }
        // Every face that fights (what it is of, its plane) and those it fights.
        let mut faces: Vec<(Drawn, Plane)> = Vec::new();
        let mut partners: Vec<Vec<usize>> = Vec::new();
        let mut ids: HashMap<(u32, u32, u32, [u32; 4]), usize> = HashMap::new();
        for f in &found {
            let [a, b] = [0, 1].map(|s| {
                let (who, plane) = (f.between[s], f.planes[s]);
                let n = plane.normal.into_array();
                let key = (
                    who.building,
                    who.piece,
                    who.decor.unwrap_or(u32::MAX),
                    [n[0].to_bits(), n[1].to_bits(), n[2].to_bits(), plane.offset.to_bits()],
                );
                *ids.entry(key).or_insert_with(|| {
                    faces.push((who, plane));
                    partners.push(Vec::new());
                    faces.len() - 1
                })
            });
            partners[a].push(b);
            partners[b].push(a);
        }
        // Who stays before whom: what cannot move at all, then decor before pieces (decor lies
        // on them), then what was dressed (or built) later before what was before it.
        let fixed: Vec<bool> =
            faces.iter().map(|(who, plane)| !movable(town, dressed, who, plane, plane.offset - APART)).collect();
        let mut order: Vec<usize> = (0..faces.len()).collect();
        let rank = |k: usize| {
            let (who, _) = &faces[k];
            (fixed[k], who.decor.is_some(), who.decor.unwrap_or(0), who.piece)
        };
        order.sort_by_key(|&k| std::cmp::Reverse(rank(k)));
        let mut placed: Vec<Option<f32>> = vec![None; faces.len()];
        let mut moves: Vec<(Drawn, Plane, f32)> = Vec::new();
        for k in order {
            let (who, plane) = faces[k];
            let clear = |to: f32| partners[k].iter().all(|&o| placed[o].is_none_or(|at| (to - at).abs() >= COPLANAR));
            let step = (0..=LAYERS)
                .map(|j| plane.offset - j as f32 * APART)
                .enumerate()
                .find(|&(j, to)| clear(to) && (j == 0 || !fixed[k] && movable(town, dressed, &who, &plane, to)));
            let to = match step {
                Some((0, to)) => to,
                Some((_, to)) => {
                    moves.push((who, plane, to));
                    to
                }
                None => plane.offset,
            };
            placed[k] = Some(to);
        }
        if moves.is_empty() {
            return;
        }
        let mut moved = vec![false; scene.solids.len()];
        for (who, plane, to) in moves {
            shift(town, dressed, &who, &plane, to);
            moved[scene.of[&key(&who)]] = true;
        }
        let from = scene.faces.len();
        for s in (0..moved.len()).filter(|&s| moved[s]) {
            scene.shape(town, dressed, s);
        }
        scene.rank(from, &moved);
        focus = Some(moved);
    }
}

/// Whether `who`'s face on `plane` can move to offset `to` and leave it a solid.
fn movable(town: &Settlement, dressed: &Dressed, who: &Drawn, plane: &Plane, to: f32) -> bool {
    match who.decor {
        Some(d) => moved_shape(&dressed.decor[d as usize].shape, plane, to).is_some(),
        None => moved_hull(dressed.hull(town, who.piece), plane, to).is_some(),
    }
}

/// Move `who`'s face on `plane` to offset `to`, if that leaves it a solid.
fn shift(town: &Settlement, dressed: &mut Dressed, who: &Drawn, plane: &Plane, to: f32) {
    match who.decor {
        Some(d) => {
            if let Some(shape) = moved_shape(&dressed.decor[d as usize].shape, plane, to) {
                dressed.decor[d as usize].shape = shape;
            }
        }
        None => {
            if let Some(hull) = moved_hull(dressed.hull(town, who.piece), plane, to) {
                match dressed.drawn.binary_search_by_key(&who.piece, |(p, _)| *p) {
                    Ok(at) => dressed.drawn[at].1 = hull,
                    Err(at) => dressed.drawn.insert(at, (who.piece, hull)),
                }
            }
        }
    }
}

/// `hull` with its face on `plane` moved to offset `to` (its other planes kept), if it is still
/// a solid at least [`THINNEST`] through.
fn moved_hull(hull: &Hull, plane: &Plane, to: f32) -> Option<Hull> {
    let planes: Vec<Plane> = hull.planes().collect();
    let k =
        planes.iter().position(|p| p.normal.dot(plane.normal) > SAME_WAY && (p.offset - plane.offset).abs() < 1e-4)?;
    let mut bounds = hull.bounds;
    let mut cuts: Vec<Plane> = planes[6..].to_vec();
    let by = to - plane.offset;
    if k < 6 {
        let axis = k / 2;
        if k % 2 == 0 {
            bounds.min.set_axis(axis, bounds.min.axis(axis) - by);
        } else {
            bounds.max.set_axis(axis, bounds.max.axis(axis) + by);
        }
        if bounds.max.axis(axis) - bounds.min.axis(axis) < THINNEST {
            return None;
        }
    } else {
        cuts[k - 6].offset = to;
    }
    let moved = Hull::cut(bounds, &cuts)?;
    // Through it along the face's normal: what is left behind the face.
    let through = moved
        .planes()
        .filter(|p| p.normal.dot(plane.normal) < -SAME_WAY)
        .map(|p| to + p.offset)
        .fold(f32::MAX, f32::min);
    (through == f32::MAX || through >= THINNEST).then_some(moved)
}

/// `shape` with its face on `plane` moved to offset `to`, if it is still a solid at least
/// [`THINNEST`] through. Boxes and beams (tubes are never moved).
fn moved_shape(shape: &Shape, plane: &Plane, to: f32) -> Option<Shape> {
    let n = plane.normal.into_array();
    let by = to - plane.offset;
    match *shape {
        Shape::Box { mut min, mut max } => {
            let axis = (0..3).find(|&k| n[k].abs() > SAME_WAY)?;
            if n[axis] > 0.0 {
                max[axis] += by;
            } else {
                min[axis] -= by;
            }
            (max[axis] - min[axis] >= THINNEST).then_some(Shape::Box { min, max })
        }
        Shape::Beam { mut a, mut b, mut width, mut height, mitre } => {
            let d = sub(b, a);
            let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
            if flat < 1e-3 {
                // Upright: `width` across x, `height` across z, its ends up and down.
                if n[0].abs() > SAME_WAY {
                    width += by;
                    let shift = n[0].signum() * by * 0.5;
                    a[0] += shift;
                    b[0] += shift;
                } else if n[2].abs() > SAME_WAY {
                    height += by;
                    let shift = n[2].signum() * by * 0.5;
                    a[2] += shift;
                    b[2] += shift;
                } else if n[1].abs() > SAME_WAY {
                    let end = if (a[1] > b[1]) == (n[1] > 0.0) { &mut a } else { &mut b };
                    end[1] += n[1].signum() * by;
                    if (a[1] - b[1]).abs() < THINNEST {
                        return None;
                    }
                } else {
                    return None;
                }
            } else {
                let side = [-d[2] / flat, 0.0, d[0] / flat];
                let level = [d[0] / flat, 0.0, d[2] / flat];
                let up = {
                    let t = cross(side, d);
                    let t = scale(t, 1.0 / dot(t, t).sqrt());
                    if t[1] < 0.0 { scale(t, -1.0) } else { t }
                };
                if dot(n, side).abs() > SAME_WAY {
                    // Its middle line follows the side half the way, each end along its cut,
                    // so the side kept and both ends stay where they were.
                    width += by;
                    let sign = dot(n, side).signum() * by * 0.5;
                    a = add(a, add(scale(side, sign), scale(d, sign * mitre[0] / flat)));
                    b = add(b, add(scale(side, sign), scale(d, sign * mitre[1] / flat)));
                } else if let Some(k) = (0..2).find(|&k| dot(n, end_normal(level, side, mitre, k)) > SAME_WAY) {
                    // An end, cut as its mitre says: its middle along the beam's line until its
                    // cut has moved `by`.
                    let along = scale(d, by / dot(d, end_normal(level, side, mitre, k)));
                    if k == 0 {
                        a = add(a, along);
                    } else {
                        b = add(b, along);
                    }
                    if dot(sub(b, a), d) <= 0.0 {
                        return None;
                    }
                } else if dot(n, up).abs() > SAME_WAY {
                    // The top (the line a–b runs along it) or the bottom, `height` under it.
                    let rise = by / up[1];
                    height += rise;
                    if dot(n, up) > 0.0 {
                        a[1] += rise;
                        b[1] += rise;
                    }
                } else {
                    return None;
                }
            }
            (width >= THINNEST && height >= THINNEST).then_some(Shape::Beam { a, b, width, height, mitre })
        }
        Shape::Tube { .. } => None,
    }
}

/// The outward normal of a level beam's end `k` (0 at `a`, 1 at `b`) cut as `mitre` says
/// ([`Shape::Beam`]), the beam running `level` with its side `side` (both level and unit).
fn end_normal(level: [f32; 3], side: [f32; 3], mitre: [f32; 2], k: usize) -> [f32; 3] {
    let n = sub(level, scale(side, mitre[k]));
    scale(n, if k == 0 { -1.0 } else { 1.0 } / dot(n, n).sqrt())
}

/// Whether `a` and `b` fight, and how: their overlap on `a`'s plane, where they are within
/// [`COPLANAR`] of each other and no other solid hides it.
fn fight(a: &Face, b: &Face, solids: &[Solid], index: &Grid) -> Option<Fight> {
    let (t, u) = face_frame(a.normal);
    let flat = |p: &[f32; 3]| [dot(*p, t), dot(*p, u)];
    let pa = ccw(a.points.iter().map(flat).collect());
    let pb = ccw(b.points.iter().map(flat).collect());
    let overlap = clip(&pa, &pb);
    let area = signed_area(&overlap);
    if area < LEAST_OVERLAP {
        return None;
    }
    let lift = |q: [f32; 2]| add(add(scale(t, q[0]), scale(u, q[1])), scale(a.normal, a.offset));
    let corners: Vec<[f32; 3]> = overlap.iter().map(|&q| lift(q)).collect();
    let gap = corners.iter().map(|&p| (dot(b.normal, p) - b.offset).abs()).fold(0.0f32, f32::max);
    if gap >= COPLANAR {
        return None;
    }
    // Hidden if one solid holds all of it (on its surface counts: what lies flush against a
    // solid, a slab's end against the next slab along a wall, is as hidden as what lies within
    // it) and lies before it: a convex solid holding a convex polygon's corners holds the polygon,
    // and one holding a point just in front of its middle lies before it, not behind it. (Not its
    // corners just in front: where the solid's side meets the plane at a slant, a mitred joint,
    // they would leave it by the slant.)
    let lead = (b.offset - a.offset).max(0.0);
    let front: Vec<[f32; 3]> = corners.iter().map(|&p| add(p, scale(a.normal, lead))).collect();
    let centre = scale(corners.iter().fold([0.0; 3], |s, &p| add(s, p)), 1.0 / corners.len() as f32);
    let probe = add(centre, scale(a.normal, lead + COPLANAR));
    let (lo, hi) = bounds(&front);
    let hidden = index.near(lo).any(|s| {
        s != a.solid && s != b.solid && {
            let solid = &solids[s];
            inside_box(lo, hi, solid.lo, solid.hi)
                && Grid::reaches(solid, lo)
                && solid.holds(probe)
                && front.iter().all(|&p| solid.holds(p))
        }
    });
    if hidden {
        return None;
    }
    let plane = |f: &Face| Plane { normal: Vec3::from_array(f.normal), offset: f.offset };
    Some(Fight {
        between: [solids[a.solid].drawn, solids[b.solid].drawn],
        planes: [plane(a), plane(b)],
        at: centre,
        area,
        gap,
    })
}

/// A face: its outward normal, its plane's offset and its corners in order round it.
type Poly = ([f32; 3], f32, Vec<[f32; 3]>);

fn hull_faces(hull: &Hull) -> Vec<Poly> {
    if hull.is_box() {
        return box_faces(hull.bounds.min.into_array(), hull.bounds.max.into_array());
    }
    hull.faces()
        .into_iter()
        .map(|f| (f.plane.normal.into_array(), f.plane.offset, f.points.iter().map(|p| p.into_array()).collect()))
        .collect()
}

/// A box's faces with any area ([`crate::draw`]'s boxes: what most of a town is).
fn box_faces(min: [f32; 3], max: [f32; 3]) -> Vec<Poly> {
    let mut out = Vec::with_capacity(6);
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        if max[u] - min[u] <= 0.0 || max[v] - min[v] <= 0.0 {
            continue;
        }
        for (sign, at) in [(-1.0f32, min[axis]), (1.0, max[axis])] {
            let corner = |cu: f32, cv: f32| {
                let mut p = [0.0; 3];
                (p[axis], p[u], p[v]) = (at, cu, cv);
                p
            };
            let points =
                vec![corner(min[u], min[v]), corner(max[u], min[v]), corner(max[u], max[v]), corner(min[u], max[v])];
            let mut normal = [0.0; 3];
            normal[axis] = sign;
            out.push((normal, sign * at, points));
        }
    }
    out
}

/// The faces of a solid of eight corners: the bottom four in order round it, then the top four
/// above them.
fn corner_faces(c: &[[f32; 3]; 8]) -> Vec<Poly> {
    let centre = scale(c.iter().fold([0.0; 3], |s, &p| add(s, p)), 0.125);
    let quads = [[0, 1, 2, 3], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    let mut out = Vec::with_capacity(6);
    for q in quads {
        let mut points: Vec<[f32; 3]> = q.iter().map(|&k| c[k]).collect();
        // Newell's normal, turned outward.
        let mut n = [0.0f32; 3];
        for k in 0..4 {
            let (p, r) = (points[k], points[(k + 1) % 4]);
            n = add(n, [(p[1] - r[1]) * (p[2] + r[2]), (p[2] - r[2]) * (p[0] + r[0]), (p[0] - r[0]) * (p[1] + r[1])]);
        }
        let len = dot(n, n).sqrt();
        if len < 1e-8 {
            continue; // a beam with no width or no height: no face here
        }
        let mut n = scale(n, 1.0 / len);
        if dot(n, sub(points[0], centre)) < 0.0 {
            n = scale(n, -1.0);
            points.reverse();
        }
        let offset = points.iter().map(|&p| dot(n, p)).sum::<f32>() * 0.25;
        out.push((n, offset, points));
    }
    out
}

/// The solids by the cells of a grid their boxes reach into: which may hold a point.
struct Grid {
    cells: HashMap<[i32; 3], Vec<usize>>,
}

impl Grid {
    /// Metres across a cell.
    const CELL: f32 = 4.0;

    fn new(solids: &[Solid]) -> Grid {
        let mut cells: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
        for (s, solid) in solids.iter().enumerate() {
            let (lo, hi) = (Grid::cell(solid.lo), Grid::cell(solid.hi));
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        cells.entry([x, y, z]).or_default().push(s);
                    }
                }
            }
        }
        Grid { cells }
    }

    fn cell(p: [f32; 3]) -> [i32; 3] {
        p.map(|c| (c / Grid::CELL).floor() as i32)
    }

    /// Whether `solid`'s box, as it is now, reaches into the cell of `p`.
    fn reaches(solid: &Solid, p: [f32; 3]) -> bool {
        let (at, lo, hi) = (Grid::cell(p), Grid::cell(solid.lo), Grid::cell(solid.hi));
        (0..3).all(|k| (lo[k]..=hi[k]).contains(&at[k]))
    }

    /// The solids in the cell of `lo`: among them every one whose box holds a box from `lo`.
    fn near(&self, lo: [f32; 3]) -> impl Iterator<Item = usize> + '_ {
        self.cells.get(&Grid::cell(lo)).into_iter().flatten().copied()
    }
}

/// Whether two faces' boxes meet (grown by [`COPLANAR`]).
fn boxes_meet(a: &Ranked, b: &Ranked) -> bool {
    (0..3).all(|k| a.lo[k] <= b.hi[k] + COPLANAR && b.lo[k] <= a.hi[k] + COPLANAR)
}

fn inside_box(lo: [f32; 3], hi: [f32; 3], blo: [f32; 3], bhi: [f32; 3]) -> bool {
    (0..3).all(|k| lo[k] >= blo[k] - ROUNDING && hi[k] <= bhi[k] + ROUNDING)
}

fn bounds(points: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// Measured from its first corner: the shoelace's products of coordinates a hundred metres out
/// round to a few square millimetres, which a sliver along a shared edge would read as overlap.
fn signed_area(poly: &[[f32; 2]]) -> f32 {
    let Some(&o) = poly.first() else { return 0.0 };
    let n = poly.len();
    (1..n.saturating_sub(1))
        .map(|k| {
            let (p, q) = ([poly[k][0] - o[0], poly[k][1] - o[1]], [poly[k + 1][0] - o[0], poly[k + 1][1] - o[1]]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum::<f32>()
        * 0.5
}

/// `poly` counter-clockwise.
fn ccw(mut poly: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    if signed_area(&poly) < 0.0 {
        poly.reverse();
    }
    poly
}

/// What of convex polygon `subject` lies inside convex polygon `by` (both counter-clockwise):
/// Sutherland–Hodgman.
fn clip(subject: &[[f32; 2]], by: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut out = subject.to_vec();
    for k in 0..by.len() {
        if out.len() < 3 {
            return Vec::new();
        }
        let (a, b) = (by[k], by[(k + 1) % by.len()]);
        let side = |p: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        let input = std::mem::take(&mut out);
        for i in 0..input.len() {
            let (p, q) = (input[i], input[(i + 1) % input.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                let t = sp / (sp - sq);
                out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How much of two faces on one plane overlaps, as [`fight`] measures it.
    fn overlap(normal: [f32; 3], a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
        let (t, u) = face_frame(normal);
        let flat = |p: &[f32; 3]| [dot(*p, t), dot(*p, u)];
        let pa = ccw(a.iter().map(flat).collect());
        let pb = ccw(b.iter().map(flat).collect());
        signed_area(&clip(&pa, &pb))
    }

    #[test]
    fn faces_meeting_along_an_edge_far_out_do_not_overlap() {
        // The tops of two deck slices of a water-valley bridge, mitred one to the next a hundred
        // metres out: they meet along their shared edge (to rounding), and share no surface.
        let normal = [-0.0055061462, 0.9999242, -0.0110122925];
        let a = [
            [-56.45734, 3.8962202, 129.284],
            [-56.899326, 3.8840513, 128.40002],
            [-59.94038, 3.884051, 129.92055],
            [-59.49839, 3.8962204, 130.80453],
        ];
        let b = [
            [-56.899326, 3.8840513, 128.40002],
            [-57.316647, 3.8725612, 127.56538],
            [-60.407024, 3.8712034, 128.98726],
            [-59.940384, 3.8840513, 129.92056],
        ];
        let area = overlap(normal, &a, &b);
        assert!(area < LEAST_OVERLAP, "faces meeting along an edge overlap by {area} m2");
        // Slid 0.1 m along the deck into the other, the same face overlaps it by that strip.
        let along = scale(sub(a[0], a[1]), 0.1 / dot(sub(a[0], a[1]), sub(a[0], a[1])).sqrt());
        let into: Vec<[f32; 3]> = b.iter().map(|&p| add(p, along)).collect();
        let strip = overlap(normal, &a, &into);
        let edge = dot(sub(a[2], a[1]), sub(a[2], a[1])).sqrt();
        let across = dot(along, sub(a[0], a[1])) / dot(sub(a[0], a[1]), sub(a[0], a[1])).sqrt();
        // The mitre is at a slant to the deck: the strip is its edge times how far across it moved.
        let mitre = [-0.44721362f32, 0.0, -0.89442724];
        let expected = edge * across * dot(scale(sub(a[0], a[1]), 1.0 / dot(sub(a[0], a[1]), sub(a[0], a[1])).sqrt()), mitre).abs();
        assert!((strip - expected).abs() < 0.01 * expected, "a strip of {expected} m2 measures {strip} m2");
    }
}
