//! Convex cells: a solid clipped plane by plane, and every Voronoi cell of a set of sites inside
//! a [`Region`].
//!
//! A polytope is its corners and its faces (loops of corners, counter-clockwise seen from
//! outside). A clip is done in place: the corners are sorted by side once; a face wholly behind
//! the plane is left as it is, one wholly in front dropped, and only the faces it crosses are
//! written again, each crossing edge cut at one new corner (found again by the face on its other
//! side); the cut is closed by chaining each crossed face's crossing into one loop. Corners cut
//! away are only marked, and the buffers squeezed when they hold more dead than live.
//!
//! A cell starts as the region's own solid (worked out once, when the region is made) and is cut
//! by its bisectors with its nearest sites only: the sites are binned in a grid of about one a
//! bin, and the bins visited ring by ring outward from the cell's own. A site `d` away can only
//! cut the cell if `d < 2 r`, `r` the farthest the cell reaches from its site, so the rings stop
//! once the next lies `2 r` away (Voro++'s rule). Every buffer is kept from cell to cell and
//! break to break: nothing is allocated once they have grown.

use integra_kernel::math::Vec3;
use integra_spatial::Plane;

use crate::Region;

/// A region of at most this many faces besides its box is where each cell starts; one of more
/// is cut last, only by its faces near the cell (unless the sites are few).
const FEW_FACES: usize = 8;
/// Cells of at most this many sites start from the region's solid whatever its faces: big cells
/// meet most of them anyway.
const FEW_SITES: usize = 16;

/// What a face of a cell is: a face of the region (the object's own outside), or the bisector
/// with another site (a break through the object).
pub(crate) const OUTSIDE: u32 = u32::MAX;

/// One face of a polytope: its corners (`start..start + len` of the polytope's loops), its plane
/// and what it is (the neighbour site it faces, or [`OUTSIDE`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Face {
    pub(crate) start: u32,
    pub(crate) len: u32,
    pub(crate) plane: Plane,
    pub(crate) tag: u32,
}

/// A convex solid as its corners and faces, squeezed (every corner used, every loop entry a
/// face's): what a region keeps and a cell starts from.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Solid {
    pub(crate) corners: Vec<Vec3>,
    pub(crate) loops: Vec<u32>,
    pub(crate) faces: Vec<Face>,
}

impl Solid {
    /// Its volume and centroid.
    pub(crate) fn measure(&self) -> (f32, Vec3) {
        measure(&self.corners, &self.loops, &self.faces)
    }

    /// Face `f`'s corners, in order.
    pub(crate) fn points(&self, f: &Face) -> impl Iterator<Item = Vec3> + '_ {
        self.loops[f.start as usize..(f.start + f.len) as usize].iter().map(|&c| self.corners[c as usize])
    }
}

/// A convex polytope being clipped: its corners (some cut away: not `alive`), its loops (some
/// no face's any more) and its faces.
#[derive(Default)]
pub(crate) struct Poly {
    corners: Vec<Vec3>,
    alive: Vec<bool>,
    loops: Vec<u32>,
    faces: Vec<Face>,
    /// Corners alive, and loop entries in use.
    live: usize,
    used: usize,
    distance: Vec<f32>,
    /// Edges cut (their lesser and greater corner) and the corner each was cut at.
    cut_edges: Vec<(u32, u32, u32)>,
    /// The cut's own face, edge by edge (from, to); a face's new loop.
    segments: Vec<(u32, u32)>,
    scratch: Vec<u32>,
    renumber: Vec<u32>,
    squeezed: Solid,
}

/// What a clip did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Clipped {
    Unchanged,
    Changed,
    Empty,
}

impl Poly {
    /// Start again from `solid`.
    pub(crate) fn load(&mut self, solid: &Solid) {
        self.corners.clear();
        self.corners.extend_from_slice(&solid.corners);
        self.alive.clear();
        self.alive.resize(solid.corners.len(), true);
        self.loops.clear();
        self.loops.extend_from_slice(&solid.loops);
        self.faces.clear();
        self.faces.extend_from_slice(&solid.faces);
        self.live = solid.corners.len();
        self.used = solid.loops.len();
    }

    /// Start again from the box `lo..hi`, its faces [`OUTSIDE`].
    pub(crate) fn load_box(&mut self, lo: Vec3, hi: Vec3) {
        self.corners.clear();
        self.loops.clear();
        self.faces.clear();
        // Corner k: x from bit 0, y from bit 1, z from bit 2.
        for k in 0..8u32 {
            let pick = |bit: u32, l: f32, h: f32| if k & bit != 0 { h } else { l };
            self.corners.push(Vec3::new(pick(1, lo.x, hi.x), pick(2, lo.y, hi.y), pick(4, lo.z, hi.z)));
        }
        // Each face counter-clockwise seen from outside (its normal by the right hand).
        let faces: [([u32; 4], Vec3, f32); 6] = [
            ([0, 4, 6, 2], Vec3::new(-1.0, 0.0, 0.0), -lo.x),
            ([1, 3, 7, 5], Vec3::new(1.0, 0.0, 0.0), hi.x),
            ([0, 1, 5, 4], Vec3::new(0.0, -1.0, 0.0), -lo.y),
            ([2, 6, 7, 3], Vec3::new(0.0, 1.0, 0.0), hi.y),
            ([0, 2, 3, 1], Vec3::new(0.0, 0.0, -1.0), -lo.z),
            ([4, 5, 7, 6], Vec3::new(0.0, 0.0, 1.0), hi.z),
        ];
        for (corners, normal, offset) in faces {
            let start = self.loops.len() as u32;
            self.loops.extend_from_slice(&corners);
            self.faces.push(Face { start, len: 4, plane: Plane { normal, offset }, tag: OUTSIDE });
        }
        self.alive.clear();
        self.alive.resize(8, true);
        self.live = 8;
        self.used = 24;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// The box round its live corners.
    pub(crate) fn bounds(&self) -> (Vec3, Vec3) {
        let (mut lo, mut hi) = (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN));
        for (p, &alive) in self.corners.iter().zip(&self.alive) {
            if alive {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
        }
        (lo, hi)
    }

    /// The farthest any corner lies from `from`, squared.
    pub(crate) fn reach_squared(&self, from: Vec3) -> f32 {
        let mut r = 0.0f32;
        for (p, &alive) in self.corners.iter().zip(&self.alive) {
            if alive {
                r = r.max((*p - from).length_squared());
            }
        }
        r
    }

    /// Keep what lies behind `plane` (to within `eps`), the cut closed by a face tagged `tag`.
    pub(crate) fn clip(&mut self, plane: Plane, tag: u32, eps: f32) -> Clipped {
        self.distance.clear();
        let (mut front, mut back) = (false, false);
        for (p, &alive) in self.corners.iter().zip(&self.alive) {
            let d = if alive { plane.distance(*p) } else { f32::NEG_INFINITY };
            front |= d > eps;
            back |= alive && d < -eps;
            self.distance.push(d);
        }
        if !front {
            return Clipped::Unchanged;
        }
        if !back {
            self.clear();
            return Clipped::Empty;
        }
        self.cut_edges.clear();
        self.segments.clear();
        let old = self.corners.len();
        let mut f = 0;
        while f < self.faces.len() {
            let face = self.faces[f];
            let (s, n) = (face.start as usize, face.len as usize);
            let (mut any_front, mut any_kept) = (false, false);
            for &c in &self.loops[s..s + n] {
                if self.distance[c as usize] > eps {
                    any_front = true;
                } else {
                    any_kept = true;
                }
            }
            if !any_front {
                f += 1;
                continue;
            }
            // Where its loop leaves the kept side and comes back to it.
            let (mut exit, mut entry) = (u32::MAX, u32::MAX);
            self.scratch.clear();
            if any_kept {
                for k in 0..n {
                    let (a, b) = (self.loops[s + k], self.loops[s + (k + 1) % n]);
                    let (da, db) = (self.distance[a as usize], self.distance[b as usize]);
                    let (a_kept, b_kept) = (da <= eps, db <= eps);
                    if a_kept {
                        self.scratch.push(a);
                    }
                    if a_kept == b_kept {
                        continue;
                    }
                    // Crossing the plane, or leaving or reaching it at a corner on it.
                    let at = if (da < -eps && db > eps) || (da > eps && db < -eps) {
                        let key = (a.min(b), a.max(b));
                        let at = match self.cut_edges.iter().find(|e| (e.0, e.1) == key) {
                            Some(e) => e.2,
                            None => {
                                let made = self.corners.len() as u32;
                                self.corners.push(cut(self.corners[a as usize], self.corners[b as usize], da, db));
                                self.alive.push(true);
                                self.distance.push(0.0);
                                self.live += 1;
                                self.cut_edges.push((key.0, key.1, made));
                                made
                            }
                        };
                        self.scratch.push(at);
                        at
                    } else if a_kept {
                        a
                    } else {
                        b
                    };
                    if a_kept {
                        exit = at;
                    } else {
                        entry = at;
                    }
                }
            }
            if exit != entry && exit != u32::MAX && entry != u32::MAX {
                // The cut's face runs this edge the other way: from where it came back to where
                // it left.
                self.segments.push((entry, exit));
            }
            self.used -= n;
            if self.scratch.len() >= 3 {
                let start = self.loops.len() as u32;
                self.loops.extend_from_slice(&self.scratch);
                self.used += self.scratch.len();
                self.faces[f] = Face { start, len: self.scratch.len() as u32, ..face };
                f += 1;
            } else {
                self.faces.swap_remove(f);
            }
        }
        for c in 0..old {
            if self.alive[c] && self.distance[c] > eps {
                self.alive[c] = false;
                self.live -= 1;
            }
        }
        // Chain the cut's edges into its face.
        self.scratch.clear();
        if let Some(&(first, mut at)) = self.segments.first() {
            self.scratch.push(first);
            while at != first && self.scratch.len() <= self.segments.len() {
                self.scratch.push(at);
                match self.segments.iter().find(|s| s.0 == at) {
                    Some(&(_, to)) => at = to,
                    None => break,
                }
            }
            if at == first && self.scratch.len() >= 3 {
                let start = self.loops.len() as u32;
                self.loops.extend_from_slice(&self.scratch);
                self.used += self.scratch.len();
                self.faces.push(Face { start, len: self.scratch.len() as u32, plane, tag });
            }
        }
        if self.faces.len() < 4 {
            self.clear();
            return Clipped::Empty;
        }
        if self.corners.len() > 2 * self.live + 16 || self.loops.len() > 2 * self.used + 32 {
            self.squeeze();
            self.load_squeezed();
        }
        Clipped::Changed
    }

    fn clear(&mut self) {
        self.corners.clear();
        self.alive.clear();
        self.loops.clear();
        self.faces.clear();
        self.live = 0;
        self.used = 0;
    }

    /// Its corners in use and its faces' loops, renumbered into [`Poly::squeezed`].
    fn squeeze(&mut self) {
        let out = &mut self.squeezed;
        out.corners.clear();
        out.loops.clear();
        out.faces.clear();
        self.renumber.clear();
        self.renumber.resize(self.corners.len(), u32::MAX);
        for face in &self.faces {
            let start = out.loops.len() as u32;
            for &c in &self.loops[face.start as usize..(face.start + face.len) as usize] {
                let slot = &mut self.renumber[c as usize];
                if *slot == u32::MAX {
                    *slot = out.corners.len() as u32;
                    out.corners.push(self.corners[c as usize]);
                }
                out.loops.push(*slot);
            }
            out.faces.push(Face { start, ..*face });
        }
    }

    fn load_squeezed(&mut self) {
        let squeezed = std::mem::take(&mut self.squeezed);
        self.load(&squeezed);
        self.squeezed = squeezed;
    }

    /// The polytope as it stands, squeezed: valid until the next clip or load.
    pub(crate) fn solid(&mut self) -> &Solid {
        self.squeeze();
        &self.squeezed
    }
}

/// The volume and centroid of a closed surface of convex faces (loops of `corners`,
/// counter-clockwise from outside), from tetrahedra on its first corner.
pub(crate) fn measure(corners: &[Vec3], loops: &[u32], faces: &[Face]) -> (f32, Vec3) {
    let Some(&origin) = corners.first() else { return (0.0, Vec3::ZERO) };
    let (mut volume, mut moment) = (0.0f32, Vec3::ZERO);
    for f in faces {
        let l = &loops[f.start as usize..(f.start + f.len) as usize];
        let a = corners[l[0] as usize] - origin;
        for k in 1..l.len() - 1 {
            let (b, c) = (corners[l[k] as usize] - origin, corners[l[k + 1] as usize] - origin);
            let v = a.dot(b.cross(c)) / 6.0;
            volume += v;
            moment += (a + b + c) * (v * 0.25);
        }
    }
    if volume > 0.0 { (volume, origin + moment * (1.0 / volume)) } else { (0.0, origin) }
}

/// Where the edge `a`–`b` meets a plane `da` and `db` from it: worked out from the lesser end
/// (by its coordinates), so an edge two faces share is cut at the very same point by both.
#[inline]
pub(crate) fn cut(a: Vec3, b: Vec3, da: f32, db: f32) -> Vec3 {
    if lesser(a, b) { a + (b - a) * (da / (da - db)) } else { b + (a - b) * (db / (db - da)) }
}

/// Whether `a` comes before `b` by x, then y, then z.
#[inline]
pub(crate) fn lesser(a: Vec3, b: Vec3) -> bool {
    (a.x, a.y, a.z) <= (b.x, b.y, b.z)
}

/// The plane halfway between sites `a` and `b`, facing `b` (each pair's worked out one way and
/// turned exactly about for the other, so both cells cut what lies on it alike).
pub(crate) fn bisector(sites: &[Vec3], a: usize, b: usize) -> Plane {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    let (p, q) = (sites[lo], sites[hi]);
    let normal = (q - p).normalize_or_zero();
    let plane = Plane { normal, offset: normal.dot((p + q) * 0.5) };
    if a == lo { plane } else { Plane { normal: -plane.normal, offset: -plane.offset } }
}

/// Sites binned in a grid of cubes, about one a cube, for nearest-site and neighbour queries.
#[derive(Default)]
pub(crate) struct Grid {
    lo: Vec3,
    side: f32,
    dims: [i32; 3],
    /// Each cube's sites: `items[start[c]..start[c + 1]]`.
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Grid {
    /// Bin `sites` over the box `lo..hi`, about one a cube.
    pub(crate) fn build(&mut self, sites: &[Vec3], lo: Vec3, hi: Vec3) {
        self.build_in(sites, lo, hi, sites.len());
    }

    /// Bin `sites` over the box `lo..hi` in about `cubes` cubes (at most 64 along a side).
    pub(crate) fn build_in(&mut self, sites: &[Vec3], lo: Vec3, hi: Vec3, cubes: usize) {
        let extent = (hi - lo).max(Vec3::ZERO);
        let n = cubes.max(1) as f32;
        let volume = extent.x * extent.y * extent.z;
        let longest = extent.x.max(extent.y).max(extent.z);
        self.side = cbrt(volume / n).max(longest / n).max(1e-6);
        self.lo = lo;
        let dim = |e: f32| ((e / self.side).ceil() as i32).clamp(1, 64);
        self.dims = [dim(extent.x), dim(extent.y), dim(extent.z)];
        let cubes = (self.dims[0] * self.dims[1] * self.dims[2]) as usize;
        self.start.clear();
        self.start.resize(cubes + 1, 0);
        for s in sites {
            let c = self.cube_index(self.cube_of(*s));
            self.start[c + 1] += 1;
        }
        for c in 0..cubes {
            self.start[c + 1] += self.start[c];
        }
        self.items.clear();
        self.items.resize(sites.len(), 0);
        // Fill each cube's run from its start, then shift the starts back.
        for (i, s) in sites.iter().enumerate() {
            let c = self.cube_index(self.cube_of(*s));
            self.items[self.start[c] as usize] = i as u32;
            self.start[c] += 1;
        }
        for c in (1..=cubes).rev() {
            self.start[c] = self.start[c - 1];
        }
        self.start[0] = 0;
    }

    #[inline]
    fn cube_of(&self, p: Vec3) -> [i32; 3] {
        let d = p - self.lo;
        let at = |v: f32, n: i32| ((v / self.side).floor() as i32).clamp(0, n - 1);
        [at(d.x, self.dims[0]), at(d.y, self.dims[1]), at(d.z, self.dims[2])]
    }

    #[inline]
    fn cube_index(&self, c: [i32; 3]) -> usize {
        ((c[2] * self.dims[1] + c[1]) * self.dims[0] + c[0]) as usize
    }

    /// The most rings round any cube.
    fn rings(&self) -> i32 {
        self.dims[0].max(self.dims[1]).max(self.dims[2])
    }

    /// Each site in ring `k` round `p`'s cube (the cubes `k` steps away, no nearer), to `f`.
    fn ring(&self, p: Vec3, k: i32, mut f: impl FnMut(u32)) {
        let c = self.cube_of(p);
        let lo = [(c[0] - k).max(0), (c[1] - k).max(0), (c[2] - k).max(0)];
        let hi = [(c[0] + k).min(self.dims[0] - 1), (c[1] + k).min(self.dims[1] - 1), (c[2] + k).min(self.dims[2] - 1)];
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    if (x - c[0]).abs() < k && (y - c[1]).abs() < k && (z - c[2]).abs() < k {
                        continue;
                    }
                    let cube = self.cube_index([x, y, z]);
                    for &i in &self.items[self.start[cube] as usize..self.start[cube + 1] as usize] {
                        f(i);
                    }
                }
            }
        }
    }

    /// The cube `p` lies in, if within the grid.
    #[inline]
    pub(crate) fn cube_within(&self, p: Vec3) -> Option<usize> {
        let d = p - self.lo;
        let at = |v: f32, n: i32| {
            let c = (v / self.side).floor();
            (c >= 0.0 && c < n as f32).then_some(c as i32)
        };
        Some(self.cube_index([at(d.x, self.dims[0])?, at(d.y, self.dims[1])?, at(d.z, self.dims[2])?]))
    }

    /// For every cube (in [`Grid::cube_index`] order), the sites that may be nearest to some
    /// point of it, in index order, into `start` and `items` as the grid keeps its own: those no
    /// farther from the cube than the nearest any site's farthest point of it is (the cube a hair
    /// larger, so rounding never leaves the nearest out).
    pub(crate) fn candidates(&self, sites: &[Vec3], start: &mut Vec<u32>, items: &mut Vec<u32>) {
        start.clear();
        items.clear();
        start.push(0);
        let pad = self.side * 1e-3;
        let span = self.side + 2.0 * pad;
        // Squared distance from `v` to `a..a + span` along one axis, nearest and farthest.
        let near = |v: f32, a: f32| {
            let d = (a - v).max(v - (a + span)).max(0.0);
            d * d
        };
        let far = |v: f32, a: f32| {
            let d = (v - a).abs().max((a + span - v).abs());
            d * d
        };
        for z in 0..self.dims[2] {
            for y in 0..self.dims[1] {
                for x in 0..self.dims[0] {
                    let a = self.lo + Vec3::new(x as f32, y as f32, z as f32) * self.side - Vec3::new(pad, pad, pad);
                    let bound = sites.iter().fold(f32::INFINITY, |b, s| b.min(far(s.x, a.x) + far(s.y, a.y) + far(s.z, a.z)));
                    for (i, s) in sites.iter().enumerate() {
                        if near(s.x, a.x) + near(s.y, a.y) + near(s.z, a.z) <= bound {
                            items.push(i as u32);
                        }
                    }
                    start.push(items.len() as u32);
                }
            }
        }
    }

    /// The site nearest `p` (the lowest index of those as near).
    pub(crate) fn nearest(&self, sites: &[Vec3], p: Vec3) -> usize {
        let (mut best, mut best_d) = (usize::MAX, f32::INFINITY);
        for k in 0..=self.rings() {
            // Every site in ring k lies at least (k - 1) cubes away.
            let bound = (k - 1).max(0) as f32 * self.side;
            if best != usize::MAX && bound * bound > best_d {
                break;
            }
            self.ring(p, k, |i| {
                let d = (sites[i as usize] - p).length_squared();
                if d < best_d || (d == best_d && (i as usize) < best) {
                    best = i as usize;
                    best_d = d;
                }
            });
        }
        best
    }
}

/// `x`'s cube root, `x >= 0`, by Newton's method from basic operations.
pub(crate) fn cbrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    // A first guess from the exponent, then Newton (each step doubles the digits).
    let bits = x.to_bits();
    let mut y = f32::from_bits(bits / 3 + 709_921_077);
    for _ in 0..4 {
        y = (2.0 * y + x / (y * y)) * (1.0 / 3.0);
    }
    y
}


/// The Voronoi cells of a set of sites within a region, every cell's solid kept one after
/// another.
#[derive(Default)]
pub(crate) struct Cells {
    poly: Poly,
    grid: Grid,
    near: Vec<(f32, u32)>,
    /// Every cell's corners, loops and faces (a loop's corners count from its cell's first
    /// corner, a face's start from its cell's first loop entry).
    corners: Vec<Vec3>,
    loops: Vec<u32>,
    faces: Vec<Face>,
    pub(crate) cells: Vec<Cell>,
}

/// One site's cell: its corners, loops and faces in [`Cells`], its box, volume and centroid. A
/// cell with no faces is empty (its site lies outside the region, or on another's).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cell {
    pub(crate) corners: (u32, u32),
    pub(crate) loops: (u32, u32),
    pub(crate) faces: (u32, u32),
    pub(crate) lo: Vec3,
    pub(crate) hi: Vec3,
    pub(crate) volume: f32,
    pub(crate) centroid: Vec3,
}

impl Cell {
    pub(crate) fn is_empty(&self) -> bool {
        self.faces.0 == self.faces.1
    }
}

/// A cell's faces, and the loops and corners they name.
pub(crate) struct CellFaces<'a> {
    pub(crate) faces: &'a [Face],
    loops: &'a [u32],
    corners: &'a [Vec3],
}

impl CellFaces<'_> {
    /// Face `f`'s corners, in order.
    pub(crate) fn points(&self, f: &Face) -> impl Iterator<Item = Vec3> + '_ {
        self.loops[f.start as usize..(f.start + f.len) as usize].iter().map(|&c| self.corners[c as usize])
    }

    /// Face `f`'s corners, as indices into the cell's ([`CellFaces::corner`]).
    pub(crate) fn ring(&self, f: &Face) -> &[u32] {
        &self.loops[f.start as usize..(f.start + f.len) as usize]
    }

    pub(crate) fn corner(&self, c: u32) -> Vec3 {
        self.corners[c as usize]
    }

    pub(crate) fn corner_count(&self) -> usize {
        self.corners.len()
    }
}

impl Cells {
    /// The cell of every site within `region`.
    pub(crate) fn build(&mut self, region: &Region, sites: &[Vec3]) {
        let eps = region.eps();
        self.corners.clear();
        self.loops.clear();
        self.faces.clear();
        self.cells.clear();
        self.grid.build(sites, region.lo, region.hi);
        for (i, &site) in sites.iter().enumerate() {
            // A region of few faces is where a cell starts; one of many (a mesh's hull) is cut
            // last, by the faces near the cell, once the bisectors have made it small.
            let few = region.faces.len() <= FEW_FACES || sites.len() <= FEW_SITES;
            if few {
                self.poly.load(&region.solid);
            } else {
                self.poly.load_box(region.lo, region.hi);
            }
            let mut reach = self.poly.reach_squared(site);
            let mut empty = self.poly.is_empty();
            'rings: for k in 0..=self.grid.rings() {
                if empty {
                    break;
                }
                let bound = (k - 1).max(0) as f32 * self.grid.side;
                if k > 0 && bound * bound >= 4.0 * reach {
                    break;
                }
                self.near.clear();
                let near = &mut self.near;
                self.grid.ring(site, k, |j| {
                    if j as usize != i {
                        near.push(((sites[j as usize] - site).length_squared(), j));
                    }
                });
                self.near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                for &(d, j) in &self.near {
                    // Past twice its reach a site's bisector misses the cell (as does every
                    // farther one in this ring).
                    if d >= 4.0 * reach {
                        break;
                    }
                    if d <= eps * eps {
                        // Two sites at one place: the lower keeps it.
                        if (j as usize) < i {
                            empty = true;
                            break 'rings;
                        }
                        continue;
                    }
                    match self.poly.clip(bisector(sites, i, j as usize), j, eps) {
                        Clipped::Changed => reach = self.poly.reach_squared(site),
                        Clipped::Unchanged => {}
                        Clipped::Empty => {
                            empty = true;
                            break 'rings;
                        }
                    }
                }
            }
            if !empty && !few {
                let (lo, hi) = self.poly.bounds();
                for face in &region.faces {
                    let apart = face.lo.x > hi.x + eps
                        || face.hi.x < lo.x - eps
                        || face.lo.y > hi.y + eps
                        || face.hi.y < lo.y - eps
                        || face.lo.z > hi.z + eps
                        || face.hi.z < lo.z - eps;
                    if !apart && self.poly.clip(face.plane, OUTSIDE, eps) == Clipped::Empty {
                        empty = true;
                        break;
                    }
                }
            }
            let (c0, l0, f0) = (self.corners.len() as u32, self.loops.len() as u32, self.faces.len() as u32);
            if empty {
                self.cells.push(Cell {
                    corners: (c0, c0),
                    loops: (l0, l0),
                    faces: (f0, f0),
                    lo: site,
                    hi: site,
                    volume: 0.0,
                    centroid: site,
                });
                continue;
            }
            let solid = self.poly.solid();
            let (volume, centroid) = solid.measure();
            let (mut lo, mut hi) = (solid.corners[0], solid.corners[0]);
            for p in &solid.corners {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
            self.corners.extend_from_slice(&solid.corners);
            self.loops.extend_from_slice(&solid.loops);
            self.faces.extend_from_slice(&solid.faces);
            self.cells.push(Cell {
                corners: (c0, self.corners.len() as u32),
                loops: (l0, self.loops.len() as u32),
                faces: (f0, self.faces.len() as u32),
                lo,
                hi,
                volume,
                centroid,
            });
        }
    }

    /// Cell `i`'s faces.
    pub(crate) fn faces_of(&self, i: usize) -> CellFaces<'_> {
        let c = &self.cells[i];
        CellFaces {
            faces: &self.faces[c.faces.0 as usize..c.faces.1 as usize],
            loops: &self.loops[c.loops.0 as usize..c.loops.1 as usize],
            corners: &self.corners[c.corners.0 as usize..c.corners.1 as usize],
        }
    }
}

impl Cells {
    /// The cell `p` lies in, walked to from cell `from` (none: the first with faces): across the
    /// bisector `p` lies farthest beyond, until it lies behind (within `eps` of) every bisector
    /// of a cell. `p` must lie within the region. None if the walk meets an empty cell or goes
    /// on too long (the caller asks the grid).
    pub(crate) fn walk(&self, from: u32, p: Vec3, eps: f32) -> Option<u32> {
        let mut at = if (from as usize) < self.cells.len() { from } else { self.cells.iter().position(|c| !c.is_empty())? as u32 };
        for _ in 0..self.cells.len() {
            let cell = &self.cells[at as usize];
            if cell.is_empty() {
                return None;
            }
            let (mut worst, mut next) = (eps, u32::MAX);
            for f in &self.faces[cell.faces.0 as usize..cell.faces.1 as usize] {
                if f.tag != OUTSIDE {
                    let d = f.plane.distance(p);
                    if d > worst {
                        worst = d;
                        next = f.tag;
                    }
                }
            }
            if next == u32::MAX {
                return Some(at);
            }
            at = next;
        }
        None
    }
}
