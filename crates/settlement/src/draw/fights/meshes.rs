//! Z-fighting within one mesh made of closed shapes (a kit's parts, a detail mesh's stones): the
//! faces drawn twice in it, found ([`shared`]), and those two of its parts share settled
//! ([`settle_mesh`]) as a town's pieces and decor are ([`super`]).
//!
//! A mesh names no solids, only triangles, so a shape is what its triangles make by meeting at
//! corners, and a shared face is hidden where a point just in front of it is inside another shape:
//! where a line out of it leaves more shapes than it enters.
//!
//! A part is of one material, so where its own shapes cross each other in a plane either draws alike,
//! and it is left as it was made.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use integra_math::vec::{add, cross, dot, scale, sub};

use super::{
    APART, COPLANAR, LAYERS, LEAST_OVERLAP, PASSES, SAME_WAY, THINNEST, bounds, ccw, clip, face_frame, signed_area,
};
use crate::dress::Mesh;

/// How near each other two faces in one plane are one to a depth buffer `away` metres from the eye:
/// a step of a 24-bit one there (its near plane at 0.1 m), at least what positions round to, at most
/// [`COPLANAR`]. What is only drawn close to may keep its thin sheets a millimetre apart.
pub fn told_apart(away: f32) -> f32 {
    (away * away / (0.1 * 16_777_216.0)).clamp(2e-4, COPLANAR)
}

/// A surface drawn twice in one mesh ([`shared`]): two faces facing the same way in one plane, seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shared {
    pub materials: [u16; 2],
    pub normal: [f32; 3],
    /// The middle of the largest of it.
    pub at: [f32; 3],
    /// How much of the two overlaps, square metres.
    pub area: f32,
}

struct Triangle {
    /// Its corners' vertices, and the part of the mesh they are of.
    corners: [u32; 3],
    part: u32,
    /// [`way`] of its normal.
    way: [i32; 3],
    normal: [f32; 3],
    offset: f32,
    points: [[f32; 3]; 3],
    lo: [f32; 3],
    hi: [f32; 3],
}

/// Two triangles in one plane that overlap where they are seen.
struct Pair {
    of: [usize; 2],
    at: [f32; 3],
    area: f32,
}

/// Which way a face faces, near enough that all in one plane share it, and its plane's place that way.
type Facing = ([i32; 3], i32);

fn way(normal: [f32; 3]) -> [i32; 3] {
    normal.map(|c| (c * 256.0).round() as i32)
}

fn facing(normal: [f32; 3], offset: f32, within: f32) -> Facing {
    (way(normal), (offset / within).round() as i32)
}

/// A position's bits, nought and minus nought alike.
fn place(p: [f32; 3]) -> [u32; 3] {
    p.map(|c| (c + 0.0).to_bits())
}

impl Triangle {
    /// Put it where its corners are now.
    fn stand(&mut self, mesh: &Mesh) {
        self.points = self.corners.map(|v| mesh.vertices[v as usize].position);
        let n = cross(sub(self.points[1], self.points[0]), sub(self.points[2], self.points[0]));
        self.normal = scale(n, 1.0 / dot(n, n).sqrt().max(1e-12));
        self.way = way(self.normal);
        self.offset = dot(self.normal, self.points[0]);
        (self.lo, self.hi) = bounds(&self.points);
    }

    /// Whether it is of a size two faces are said to share.
    fn counts(&self) -> bool {
        let n = cross(sub(self.points[1], self.points[0]), sub(self.points[2], self.points[0]));
        dot(n, n) >= (2.0 * LEAST_OVERLAP) * (2.0 * LEAST_OVERLAP)
    }
}

/// The mesh's triangles, less those smaller than anything two faces are said to share; `part` says
/// which part a vertex is of.
fn triangles(mesh: &Mesh, part: &dyn Fn(u32) -> u32) -> Vec<Triangle> {
    let of = |&corners: &[u32; 3]| {
        let zero = [0.0; 3];
        let mut t = Triangle {
            corners,
            part: part(corners[0]),
            way: [0; 3],
            normal: zero,
            offset: 0.0,
            points: [zero; 3],
            lo: zero,
            hi: zero,
        };
        t.stand(mesh);
        t
    };
    mesh.indices.as_chunks::<3>().0.iter().map(of).filter(Triangle::counts).collect()
}

/// Every surface drawn twice in `mesh` and seen (see the module docs), the two less than `within`
/// apart ([`told_apart`]), the largest first.
pub fn shared(mesh: &Mesh, within: f32) -> Vec<Shared> {
    let triangles = triangles(mesh, &|_| 0);
    let mut look = Look::new(&triangles);
    let mut out: Vec<(Facing, Shared, f32)> = Vec::new();
    for pair in look.pairs(&triangles, within, |_, _| true) {
        let [a, b] = pair.of.map(|i| &triangles[i]);
        let mut materials = [a, b].map(|t| mesh.vertices[t.corners[0] as usize].material);
        materials.sort_unstable();
        let face = facing(a.normal, a.offset, within);
        let known = out.iter().position(|(f, s, _)| *f == face && s.materials == materials);
        let k = known.unwrap_or_else(|| {
            out.push((face, Shared { materials, normal: a.normal, at: pair.at, area: 0.0 }, 0.0));
            out.len() - 1
        });
        let (_, all, largest) = &mut out[k];
        all.area += pair.area;
        if pair.area > *largest {
            (*largest, all.at) = (pair.area, pair.at);
        }
    }
    out.sort_by(|(_, a, _), (_, b, _)| b.area.total_cmp(&a.area));
    out.into_iter().map(|(_, s, _)| s).collect()
}

/// What is kept of a mesh's triangles from one look at them to the next: their order, by the way they
/// face and then by their planes, and where they are, once a face is to be told hidden or not.
struct Look {
    order: Vec<u32>,
    boxes: Option<Boxes>,
}

impl Look {
    fn new(triangles: &[Triangle]) -> Look {
        Look { order: (0..triangles.len() as u32).collect(), boxes: None }
    }

    /// Every two of `triangles` that share a surface seen, of those `asked` says to look at.
    fn pairs(
        &mut self,
        triangles: &[Triangle],
        within: f32,
        asked: impl Fn(&Triangle, &Triangle) -> bool,
    ) -> Vec<Pair> {
        let at = |i: u32| &triangles[i as usize];
        // In order but for what moved since the last look.
        self.order.sort_by(|&i, &j| {
            let (a, b) = (at(i), at(j));
            a.way.cmp(&b.way).then(a.offset.total_cmp(&b.offset)).then(i.cmp(&j))
        });
        let mut out = Vec::new();
        let mut standing = false;
        for alike in self.order.chunk_by(|&i, &j| at(i).way == at(j).way) {
            let mut met = Vec::new();
            for (x, &i) in alike.iter().enumerate() {
                let a = at(i);
                for &j in &alike[x + 1..] {
                    let b = at(j);
                    if b.offset - a.offset > within {
                        break;
                    }
                    if !boxes_meet(a, b) || !asked(a, b) {
                        continue;
                    }
                    if let Some((at, area)) = overlap(a, b) {
                        met.push(Pair { of: [i as usize, j as usize], at, area });
                    }
                }
            }
            if met.is_empty() {
                continue;
            }
            let n = at(alike[0]).normal;
            let boxes = self.boxes.get_or_insert_with(|| Boxes::new(triangles));
            if !standing {
                boxes.stand(triangles);
                standing = true;
            }
            met.retain(|pair| !boxes.hide(triangles, front(pair.at, n, within), n));
            out.append(&mut met);
        }
        out
    }
}

/// Just in front of `at` on faces facing `n`, off the diagonals and seams a middle is likely to lie on.
fn front(at: [f32; 3], n: [f32; 3], within: f32) -> [f32; 3] {
    let (t, u) = face_frame(n);
    add(add(at, scale(n, within)), add(scale(t, 1.3e-4), scale(u, 0.7e-4)))
}

fn boxes_meet(a: &Triangle, b: &Triangle) -> bool {
    (0..3).all(|k| a.lo[k] <= b.hi[k] + COPLANAR && b.lo[k] <= a.hi[k] + COPLANAR)
}

/// The middle of what two triangles in one plane share, on the one further out, and its area.
fn overlap(a: &Triangle, b: &Triangle) -> Option<([f32; 3], f32)> {
    if dot(a.normal, b.normal) < SAME_WAY {
        return None;
    }
    let (t, u) = face_frame(a.normal);
    let flat = |points: &[[f32; 3]; 3]| ccw(points.iter().map(|p| [dot(*p, t), dot(*p, u)]).collect());
    let polygon = clip(&flat(&a.points), &flat(&b.points));
    let area = signed_area(&polygon);
    if area < LEAST_OVERLAP {
        return None;
    }
    let middle = polygon.iter().fold([0.0f32; 2], |s, q| [s[0] + q[0], s[1] + q[1]]);
    let [x, y] = middle.map(|c| c / polygon.len() as f32);
    let out = a.offset.max(b.offset);
    Some((add(add(scale(t, x), scale(u, y)), scale(a.normal, out)), area))
}

/// A mesh's triangles by where they are: a box round them all, halved and halved again, for which of
/// them a line crosses, whichever way it goes.
struct Boxes {
    /// The triangles, those near each other together.
    order: Vec<u32>,
    /// Each box's least and greatest corner: the whole's at 1, the halves of the one at `k` at `2k` and
    /// `2k + 1`, and the last half of them hold [`Boxes::LEAF`] triangles each, in order.
    round: Vec<([f32; 3], [f32; 3])>,
}

impl Boxes {
    const LEAF: usize = 4;

    /// How far outside its triangles a box reaches, metres: further than a line is rounded by.
    const ROUND: f32 = 1e-3;

    /// A box nothing is in, which no line crosses.
    const EMPTY: ([f32; 3], [f32; 3]) = ([f32::MAX; 3], [f32::MIN; 3]);

    /// Those boxes round nothing yet ([`Boxes::stand`]).
    fn new(triangles: &[Triangle]) -> Boxes {
        let (lo, hi) = triangles.iter().fold(Self::EMPTY, |b, t| joined(b, (t.lo, t.hi)));
        // Which of 1024 steps across the whole its middle is at, each way, their digits taken in turn: near
        // in that number is near in space.
        let place = |t: &Triangle| {
            (0..3).fold(0u32, |place, k| {
                let step = ((t.lo[k] + t.hi[k]) * 0.5 - lo[k]) / (hi[k] - lo[k]).max(1e-6) * 1023.0;
                (0..10).fold(place, |place, bit| place | (step as u32 >> bit & 1) << (3 * bit + k as u32))
            })
        };
        let mut order: Vec<u32> = (0..triangles.len() as u32).collect();
        order.sort_by_cached_key(|&i| (place(&triangles[i as usize]), i));
        let leaves = order.len().div_ceil(Self::LEAF).next_power_of_two();
        Boxes { order, round: vec![Self::EMPTY; 2 * leaves] }
    }

    /// Put each box round its triangles where they are now.
    fn stand(&mut self, triangles: &[Triangle]) {
        let leaves = self.round.len() / 2;
        for (held, round) in self.order.chunks(Self::LEAF).zip(&mut self.round[leaves..]) {
            let (lo, hi) =
                held.iter().map(|&i| &triangles[i as usize]).fold(Self::EMPTY, |b, t| joined(b, (t.lo, t.hi)));
            *round = (lo.map(|c| c - Self::ROUND), hi.map(|c| c + Self::ROUND));
        }
        for k in (1..leaves).rev() {
            self.round[k] = joined(self.round[2 * k], self.round[2 * k + 1]);
        }
    }

    /// Whether a line from `from` along `n` leaves more shapes than it enters, of those `triangles` make.
    fn hide(&self, triangles: &[Triangle], from: [f32; 3], n: [f32; 3]) -> bool {
        // (A line along a side of a box stays by it, near enough, however far it goes.)
        let per = n.map(|c| 1.0 / if c.abs() < 1e-6 { 1e-6 } else { c });
        let leaves = self.round.len() / 2;
        let (mut left, mut at) = (0, 1);
        loop {
            if meets(&self.round[at], from, per) {
                if at < leaves {
                    at *= 2;
                    continue;
                }
                let first = (at - leaves) * Self::LEAF;
                let held = &self.order[first..self.order.len().min(first + Self::LEAF)];
                left += held.iter().map(|&i| crossing(&triangles[i as usize], from, n)).sum::<i32>();
            }
            // The one after it, of those not inside one already passed.
            at += 1;
            at >>= at.trailing_zeros();
            if at == 1 {
                return left > 0;
            }
        }
    }
}

fn joined((lo, hi): ([f32; 3], [f32; 3]), (l, h): ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    ([0, 1, 2].map(|k| lo[k].min(l[k])), [0, 1, 2].map(|k| hi[k].max(h[k])))
}

/// Whether a line on from `from` crosses a box; `per`, how far along it goes a metre each way.
fn meets((lo, hi): &([f32; 3], [f32; 3]), from: [f32; 3], per: [f32; 3]) -> bool {
    let (mut enters, mut leaves) = (0.0f32, f32::MAX);
    for k in 0..3 {
        let (near, far) = if per[k] > 0.0 { (lo[k], hi[k]) } else { (hi[k], lo[k]) };
        enters = enters.max((near - from[k]) * per[k]);
        leaves = leaves.min((far - from[k]) * per[k]);
    }
    enters <= leaves
}

/// What a line from `from` along `n` does at a triangle: 1 it leaves a shape there, -1 it enters one, 0 it
/// misses it.
fn crossing(t: &Triangle, from: [f32; 3], n: [f32; 3]) -> i32 {
    let facing = dot(t.normal, n);
    let along = (t.offset - dot(t.normal, from)) / facing;
    if facing.abs() < 1e-4 || along < 0.0 {
        return 0;
    }
    let hit = add(from, scale(n, along));
    let inside = (0..3).all(|k| {
        let (p, q) = (t.points[k], t.points[(k + 1) % 3]);
        dot(cross(sub(q, p), sub(hit, p)), t.normal) >= 0.0
    });
    if !inside {
        0
    } else if facing > 0.0 {
        1
    } else {
        -1
    }
}

/// The parts of a mesh: each one's vertices, and what shapes they make.
struct Parts<'a> {
    firsts: &'a [u32],
    /// Each part's vertices' shapes, by their first vertex, once they are asked for.
    shapes: HashMap<u32, Vec<u32>>,
}

impl Parts<'_> {
    fn of(&self, vertex: u32) -> u32 {
        self.firsts.partition_point(|&first| first <= vertex) as u32
    }

    fn vertices(&self, mesh: &Mesh, part: u32) -> Range<usize> {
        let at = |k: u32| {
            if k == 0 { 0 } else { self.firsts.get(k as usize - 1).map_or(mesh.vertices.len(), |&f| f as usize) }
        };
        at(part)..at(part + 1)
    }

    /// The shape of `part` that `vertex` is of: the first vertex of all those of the part its triangles
    /// reach by corners in one place.
    fn shape(&mut self, mesh: &Mesh, part: u32, vertex: u32) -> u32 {
        let range = self.vertices(mesh, part);
        let base = range.start as u32;
        self.shapes.entry(part).or_insert_with(|| {
            let mut of: Vec<u32> = (0..range.len() as u32).collect();
            fn root(of: &mut [u32], mut v: u32) -> u32 {
                while of[v as usize] != v {
                    of[v as usize] = of[of[v as usize] as usize];
                    v = of[v as usize];
                }
                v
            }
            let mut join = |a: u32, b: u32| {
                let (a, b) = (root(&mut of, a), root(&mut of, b));
                of[a.max(b) as usize] = a.min(b);
            };
            let mut at: HashMap<[u32; 3], u32> = HashMap::with_capacity(range.len());
            for (v, vertex) in mesh.vertices[range.clone()].iter().enumerate() {
                join(*at.entry(place(vertex.position)).or_insert(v as u32), v as u32);
            }
            for t in mesh.indices.as_chunks::<3>().0.iter().filter(|t| range.contains(&(t[0] as usize))) {
                join(t[0] - base, t[1] - base);
                join(t[0] - base, t[2] - base);
            }
            (0..of.len() as u32).map(|v| base + root(&mut of, v)).collect()
        })[(vertex - base) as usize]
    }
}

/// A face two parts share, on one of them: the part, the shape of it, and where it faces.
type Face = (u32, u32, Facing);

/// How far a face is set back (forward if less than nought), and its plane.
struct Back {
    normal: [f32; 3],
    offset: f32,
    by: f32,
}

/// Settle `mesh` so no two of its parts share a face that is seen, less than `within` apart
/// ([`told_apart`]): of two that do, the face of the one made first is set back behind the other's, by
/// what clears every face it lies under (what is made later lies over what was made before, as in a
/// town). A face moves with every corner of its shape in it, so its shape stays closed; a shape too
/// thin to give way is given way to, and of two such the later comes forward. `firsts`: the first
/// vertex of each part, in order, their triangles in the same order.
pub fn settle_mesh(mesh: &mut Mesh, firsts: &[u32], within: f32) {
    let mut parts = Parts { firsts, shapes: HashMap::new() };
    // How far apart the two are left.
    let step = within * (APART / COPLANAR);
    // The parts the last pass moved something of: what they meet now is what is left to look at.
    let mut moved: Option<Vec<u32>> = None;
    let mut triangles = triangles(mesh, &|v| parts.of(v));
    let mut look = Look::new(&triangles);
    for _ in 0..PASSES {
        let looked = |p: u32| moved.as_ref().is_none_or(|m| m.binary_search(&p).is_ok());
        let mut found = look.pairs(&triangles, within, |a, b| a.part != b.part && (looked(a.part) || looked(b.part)));
        // What moved may have uncovered others: once nothing it meets fights, all is looked at again.
        if found.is_empty() && moved.take().is_some() {
            found = look.pairs(&triangles, within, |a, b| a.part != b.part);
        }
        if found.is_empty() {
            return;
        }
        // The later a face's part was made, the sooner it is settled: what lies under it then clears
        // where it ends up.
        for pair in &mut found {
            pair.of.sort_unstable_by_key(|&i| triangles[i].corners[0]);
        }
        found.sort_by_key(|p| std::cmp::Reverse(p.of.map(|i| triangles[i].corners[0])[1]));
        let mut back: BTreeMap<Face, Back> = BTreeMap::new();
        for pair in &found {
            let two = pair.of.map(|i| &triangles[i]);
            let faces: [Face; 2] =
                two.map(|t| (t.part, parts.shape(mesh, t.part, t.corners[0]), facing(t.normal, t.offset, within)));
            let set = |k: usize| back.get(&faces[k]).map_or(0.0, |b| b.by);
            // Nothing to do where what else they fight has already set them apart.
            let apart = (two[1].offset - set(1)) - (two[0].offset - set(0));
            if apart.abs() >= step * 0.999 {
                continue;
            }
            // The first gives way, unless it is too thin to: then the later one does; and of two such the
            // later comes forward, which no sheet is too thin for.
            let gives = [0, 1].into_iter().find_map(|k| {
                let by = (two[k].offset - (two[1 - k].offset - set(1 - k)) + step).max(set(k));
                let (part, shape, _) = faces[k];
                let range = parts.vertices(mesh, part);
                let of = &parts.shapes[&part];
                let deep = mesh.vertices[range].iter().zip(of).filter(|(_, s)| **s == shape);
                let far = deep.map(|(v, _)| dot(two[k].normal, v.position)).fold(two[k].offset, f32::min);
                let room = two[k].offset - far - THINNEST.min(within);
                (by <= room.min(LAYERS as f32 * step)).then_some((k, by))
            });
            let (k, by) = gives.unwrap_or_else(|| (1, two[1].offset - (two[0].offset - set(0) + step)));
            back.insert(faces[k], Back { normal: two[k].normal, offset: two[k].offset, by });
        }
        // Each face moves with its own corners, and with them whatever of its shape meets it there.
        let mut faces: HashMap<u32, Vec<(u32, &Back)>> = HashMap::new();
        for ((part, shape, _), b) in &back {
            faces.entry(*part).or_default().push((*shape, b));
        }
        let mut moves: HashMap<(u32, [u32; 3]), Vec<&Back>> = HashMap::new();
        for t in &triangles {
            for (shape, b) in faces.get(&t.part).into_iter().flatten() {
                let on = dot(b.normal, t.normal) >= SAME_WAY && (b.offset - t.offset).abs() < within;
                if on && parts.shape(mesh, t.part, t.corners[0]) == *shape {
                    for p in t.points {
                        let at = moves.entry((*shape, place(p))).or_default();
                        if !at.iter().any(|had| std::ptr::eq(*had, *b)) {
                            at.push(b);
                        }
                    }
                }
            }
        }
        let mut now: Vec<u32> = faces.keys().copied().collect();
        now.sort_unstable();
        for &part in &now {
            let range = parts.vertices(mesh, part);
            for (vertex, shape) in mesh.vertices[range].iter_mut().zip(&parts.shapes[&part]) {
                for b in moves.get(&(*shape, place(vertex.position))).into_iter().flatten() {
                    vertex.position = sub(vertex.position, scale(b.normal, b.by));
                }
            }
        }
        for t in triangles.iter_mut().filter(|t| now.binary_search(&t.part).is_ok()) {
            t.stand(mesh);
        }
        moved = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::{MeshVertex, SMOOTH};

    /// Add a box's six faces to `mesh`, its corners all its own.
    fn add_box(mesh: &mut Mesh, material: u16, min: [f32; 3], max: [f32; 3]) {
        for (normal, _, points) in super::super::box_faces(min, max) {
            let base = mesh.vertices.len() as u32;
            mesh.vertices.extend(points.iter().map(|&position| MeshVertex {
                position,
                normal,
                color: [1.0; 3],
                material,
                u: 0.0,
                rise: 0.0,
                height: SMOOTH,
                ends: [SMOOTH; 2],
                along_level: true,
                seed: 0,
                ground: 0.0,
                indoors: false,
            }));
            // Wound to face the way `normal` says.
            let turned = dot(cross(sub(points[1], points[0]), sub(points[2], points[0])), normal) < 0.0;
            let [b, c, d] = if turned { [3, 2, 1] } else { [1, 2, 3] };
            mesh.indices.extend([base, base + b, base + c, base, base + c, base + d]);
        }
    }

    fn boxes(of: &[([f32; 3], [f32; 3])]) -> (Mesh, Vec<u32>) {
        let (mut mesh, mut firsts) = (Mesh::default(), Vec::new());
        for (k, &(min, max)) in of.iter().enumerate() {
            firsts.push(mesh.vertices.len() as u32);
            add_box(&mut mesh, k as u16, min, max);
        }
        (mesh, firsts)
    }

    #[test]
    fn a_face_two_parts_share_goes_behind_the_later_one() {
        // A board and a rail across it, flush in front (z = 0.1): 1 m by 0.2 m drawn twice.
        let (mut mesh, firsts) = boxes(&[([0.0, 0.0, 0.0], [1.0, 2.0, 0.1]), ([-0.2, 0.9, 0.0], [1.2, 1.1, 0.1])]);
        let found = shared(&mesh, COPLANAR);
        assert_eq!(found.len(), 2, "in front and behind: {found:?}");
        assert!(found.iter().all(|s| (s.area - 0.2).abs() < 1e-4 && s.materials == [0, 1]), "{found:?}");
        let rail = mesh.vertices[24..].to_vec();
        settle_mesh(&mut mesh, &firsts, COPLANAR);
        assert_eq!(shared(&mesh, COPLANAR), []);
        assert_eq!(mesh.vertices[24..], rail, "what was made later stays");
        let (lo, hi) = bounds(&mesh.vertices[..24].iter().map(|v| v.position).collect::<Vec<_>>());
        assert!((hi[2] - (0.1 - APART)).abs() < 1e-6 && (lo[2] - APART).abs() < 1e-6, "{lo:?} {hi:?}");
        assert_eq!((lo[0], hi[0], lo[1], hi[1]), (0.0, 1.0, 0.0, 2.0), "and no other face moved");
    }

    #[test]
    fn three_in_one_plane_lie_one_behind_another() {
        let slab = |x: f32| ([x, 0.0, 0.0], [x + 1.0, 1.0, 0.1]);
        let (mut mesh, firsts) = boxes(&[slab(0.0), slab(0.25), slab(0.5)]);
        settle_mesh(&mut mesh, &firsts, COPLANAR);
        assert_eq!(shared(&mesh, COPLANAR), []);
        let front =
            |k: usize| bounds(&mesh.vertices[k * 24..][..24].iter().map(|v| v.position).collect::<Vec<_>>()).1[2];
        assert!(front(0) < front(1) - COPLANAR && front(1) < front(2) - COPLANAR && front(2) == 0.1);
    }

    #[test]
    fn what_only_meets_or_is_hidden_is_left() {
        // Two blocks side by side, corners touching.
        let (beside, _) = boxes(&[([0.0; 3], [1.0; 3]), ([1.0, 0.0, 0.0], [2.0, 1.0, 1.0])]);
        assert_eq!(shared(&beside, COPLANAR), []);
        // Two flush inside a third.
        let (inside, _) = boxes(&[([0.0; 3], [1.0; 3]), ([0.5, 0.0, 0.0], [1.5, 1.0, 1.0]), ([-1.0; 3], [3.0; 3])]);
        assert_eq!(shared(&inside, COPLANAR), []);
    }

    #[test]
    fn a_sheet_too_thin_to_give_way_is_given_way_to() {
        // A sheet of paper 1 mm thick laid with its top in a board's: the board goes down round it.
        let (mut mesh, firsts) = boxes(&[([0.2, 0.099, 0.2], [0.4, 0.1, 0.4]), ([0.0; 3], [1.0, 0.1, 1.0])]);
        let sheet = mesh.vertices[..24].to_vec();
        settle_mesh(&mut mesh, &firsts, COPLANAR);
        assert_eq!(mesh.vertices[..24], sheet);
        assert_eq!(shared(&mesh, COPLANAR), []);
        // Of two such sheets, crossed, the later comes forward over the first.
        let (mut mesh, firsts) = boxes(&[([0.0; 3], [1.0, 0.001, 0.2]), ([0.1, 0.0, -0.1], [0.3, 0.001, 0.9])]);
        let first = mesh.vertices[..24].to_vec();
        settle_mesh(&mut mesh, &firsts, COPLANAR);
        assert_eq!(mesh.vertices[..24], first);
        assert_eq!(shared(&mesh, COPLANAR), []);
        let top = mesh.vertices[24..].iter().map(|v| v.position[1]).fold(0.0, f32::max);
        assert!((top - 0.001 - APART).abs() < 1e-6, "{top}");
    }
}
