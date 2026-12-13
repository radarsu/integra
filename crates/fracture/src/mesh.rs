//! Breaking a closed mesh ([`Fracturer::mesh`]): each cell's piece is the mesh's skin within the
//! cell, closed by the cell's faces where they lie inside the mesh, cut exactly to it.
//!
//! **The skin.** A triangle whose three corners lie in one cell (behind or on each of its
//! bisectors: convex, so all of it does) goes to that cell whole. Every other triangle is
//! clipped against each cell whose box it meets, plane by plane in the cell's order, on exact
//! signs (in front: farther than 0); every corner it gains records the cell's faces it lies on.
//! An edge two triangles share is cut at the very same point from either side.
//!
//! **The inside.** Where a clipped triangle has an edge on a face of the cell (both its ends lie
//! on it), that edge, turned about, is a stretch of the outline where the face meets the mesh.
//! On each face the stretches are chained (by their ends, which are bit for bit the same) into
//! closed outlines, or into chains running from one edge of the face to another. Walking the
//! face's edges round from where a chain ends to where the next begins closes the outline along
//! the face's own edges, and marks the corners passed inside the mesh, the rest outside. A face
//! no chain reaches is wholly inside or outside: closed outlines say which (a hole in it means its
//! edges are inside), else its corners shared with faces already known. The outlines, holes and
//! all, are cut into triangles (`cap.rs`). A mesh in several parts (overlapping shells, as a
//! modelled prop often is) is outlined part by part, a part being the triangles joined by corners
//! at the same place.
//!
//! **Cells with no skin** lie wholly inside the mesh or wholly outside: as the faces they share
//! with cells that have skin say, or as their neighbours with no skin, or (none of them knowing)
//! as the mesh winds round the cell's centroid. Inside, each is a piece of its own, all inside.

use integra_kernel::math::Vec3;

use crate::cap::{self, Triangulator};
use crate::cell::{CellFaces, OUTSIDE, cut, lesser};
use crate::{Attributes, Fractured, Fracturer, Point, Region, Sites};

/// No cell: a vertex not shown behind every bisector of any (its triangles are clipped).
const NONE: u32 = u32::MAX;

/// A corner of a triangle being clipped: where, which vertex (below the mesh's count one of the
/// mesh's, above it one made by clipping), and the cell's faces it lies on (a bit each; faces
/// past the 64th are not recorded, and have no inside made).
#[derive(Clone, Copy, Debug)]
struct Corner {
    at: Vec3,
    vertex: usize,
    on: u64,
}

/// A stretch of a face's outline: on face `face` of the cell, of the mesh's part `part`, from
/// `from` to `to` (counter-clockwise round the inside, seen from outside the cell), with the faces
/// each end lies on.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    face: u32,
    part: u32,
    from: Vec3,
    to: Vec3,
    from_on: u64,
    to_on: u64,
}

/// A chain of stretches on one face: its points (`chain_points[start..end]`), whether it closes
/// on itself, and the faces its first and last point lie on.
#[derive(Clone, Copy, Debug)]
struct Chain {
    face: u32,
    part: u32,
    start: u32,
    end: u32,
    closed: bool,
    first_on: u64,
    last_on: u64,
}

/// What is known of a face of a cell: its outline crosses its edges, or its edges lie wholly
/// inside or outside the mesh, or not yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Unknown,
    Crossed,
    Inside,
    Outside,
}

/// A ring of points on a face (`ring_points[start..end]`): an outline round some of the inside,
/// or a hole in it.
#[derive(Clone, Copy, Debug)]
struct Ring {
    face: u32,
    start: u32,
    end: u32,
    hole: bool,
}

/// The mesh path's buffers, kept from break to break.
#[derive(Default)]
pub(crate) struct Scratch {
    owner: Vec<u32>,
    part: Vec<u32>,
    welded: Vec<u32>,
    order: Vec<u32>,
    parent: Vec<u32>,
    remap: Vec<u32>,
    touched: Vec<u32>,
    /// Each part's box; triangles (part, cell, triangle) whole in a cell or across cells.
    boxes: Vec<(Vec3, Vec3)>,
    whole: Vec<(u32, u32, u32)>,
    across: Vec<(u32, u32, u32)>,
    /// What was made, staged: (cell, vertices, indices) runs; cells with skin of the part,
    /// cells known inside (1) or outside (0) it.
    runs: Vec<(u32, u32, u32, u32, u32)>,
    skinned: Vec<bool>,
    known: Vec<i8>,
    polygon: Vec<Corner>,
    next: Vec<Corner>,
    corners: Vec<u32>,
    stretches: Vec<Stretch>,
    // One cell's inside.
    edges: Vec<(u32, u32, u32)>,
    across_edge: Vec<u32>,
    status: Vec<i8>,
    kinds: Vec<Kind>,
    used: Vec<bool>,
    next_of: Vec<u32>,
    has_prev: Vec<bool>,
    walked: Vec<bool>,
    broken: Vec<usize>,
    chains: Vec<Chain>,
    chain_points: Vec<Vec3>,
    ends: Vec<(f32, bool, u32)>,
    rings: Vec<Ring>,
    ring_points: Vec<Vec3>,
    /// A face's points, flat and in the face's own coordinates, its rings as indices into them.
    flat: Vec<[f32; 2]>,
    outer: Vec<(Vec<u32>, Vec<Vec<u32>>)>,
    triangles: Vec<u32>,
    triangulator: Triangulator,
    /// The inside's triangles as made: per face its points (`points[..]`) and triangles.
    points: Vec<Vec3>,
    caps: Vec<(u32, u32, u32, u32, u32)>,
    cap_triangles: Vec<u32>,
    /// Faces between a cell with skin and one without: (the one without, inside).
    facets: Vec<(u32, bool)>,
}

impl Fracturer {
    /// The closed mesh `vertices` and `indices` (triangles counter-clockwise from outside)
    /// broken round `sites`: each piece the mesh's skin in its cell, closed by the cell's faces
    /// cut exactly to the mesh, whose vertices `inside` makes (every [`Point`] `broken`; see the
    /// module docs, `mesh.rs`). A cell holding none of the mesh makes no piece. Pieces in the
    /// order of their sites.
    pub fn mesh<V: Attributes>(
        &mut self,
        sites: &Sites,
        vertices: &[V],
        indices: &[u32],
        mut inside: impl FnMut(Point) -> V,
    ) -> Fractured<V> {
        let mut out = Fractured::default();
        if vertices.is_empty() || indices.len() < 3 || sites.is_empty() {
            return out;
        }
        // The cells, within a box a little bigger than the mesh: the mesh never meets its faces.
        let (mut lo, mut hi) = (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN));
        for v in vertices {
            let p = Vec3::from_array(v.position());
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let margin = (hi - lo).length() * 0.01 + 1e-4;
        let region = Region::of_box((lo - Vec3::ONE * margin).into_array(), (hi + Vec3::ONE * margin).into_array());
        let eps = region.eps();
        self.cells.build(&region, &sites.points);
        let cells = &self.cells;
        let s = &mut self.mesh;
        let n = cells.cells.len();

        // Each vertex's cell: walked to from the last vertex's, behind or on every bisector of it.
        s.owner.clear();
        let mut hint = NONE;
        for v in vertices {
            let found = cells.walk(hint, Vec3::from_array(v.position()), 0.0);
            s.owner.push(found.unwrap_or(NONE));
            if let Some(c) = found {
                hint = c;
            }
        }
        let parts = s.parts(vertices, indices);
        // Each part's box, and its triangles by cell: whole in one, or across those whose boxes
        // they meet.
        s.boxes.clear();
        s.boxes.resize(parts, (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN)));
        s.whole.clear();
        s.across.clear();
        for (t, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
            let p = |i: u32| Vec3::from_array(vertices[i as usize].position());
            let (pa, pb, pc) = (p(tri[0]), p(tri[1]), p(tri[2]));
            let (tlo, thi) = (pa.min(pb).min(pc), pa.max(pb).max(pc));
            let part = s.part[t];
            let b = &mut s.boxes[part as usize];
            *b = (b.0.min(tlo), b.1.max(thi));
            let (a, b, c) = (s.owner[tri[0] as usize], s.owner[tri[1] as usize], s.owner[tri[2] as usize]);
            if a == b && b == c && a != NONE {
                s.whole.push((part, a, t as u32));
                continue;
            }
            for (k, cell) in cells.cells.iter().enumerate() {
                if !cell.is_empty() && meets(tlo, thi, cell.lo, cell.hi, eps) {
                    s.across.push((part, k as u32, t as u32));
                }
            }
        }
        s.whole.sort_unstable();
        s.across.sort_unstable();

        // Part by part, cell by cell: the skin and the inside, staged by cell.
        let mut staged: Vec<V> = Vec::new();
        let mut staged_indices: Vec<u32> = Vec::new();
        s.runs.clear();
        s.remap.clear();
        s.remap.resize(vertices.len(), u32::MAX);
        s.skinned.clear();
        s.skinned.resize(n, false);
        // Corners cut from triangles, one triangle at a time (one buffer the whole break).
        let mut made: Vec<V> = Vec::new();
        let (mut w, mut a) = (0, 0);
        for part in 0..parts as u32 {
            s.facets.clear();
            s.skinned.fill(false);
            loop {
                // The next cell holding this part's skin.
                let next_whole = s.whole.get(w).filter(|x| x.0 == part).map(|x| x.1);
                let next_across = s.across.get(a).filter(|x| x.0 == part).map(|x| x.1);
                let i = match (next_whole, next_across) {
                    (None, None) => break,
                    (Some(x), None) | (None, Some(x)) => x,
                    (Some(x), Some(y)) => x.min(y),
                };
                let (w0, a0) = (w, a);
                while w < s.whole.len() && s.whole[w].0 == part && s.whole[w].1 == i {
                    w += 1;
                }
                while a < s.across.len() && s.across[a].0 == part && s.across[a].1 == i {
                    a += 1;
                }
                let cell_faces = cells.faces_of(i as usize);
                let faces = cell_faces.faces;
                let (v0, i0) = (staged.len() as u32, staged_indices.len() as u32);
                // Its skin: whole triangles, their corners shared...
                for k in w0..w {
                    let t = s.whole[k].2 as usize;
                    for &corner in &indices[3 * t..3 * t + 3] {
                        let slot = &mut s.remap[corner as usize];
                        if *slot == u32::MAX {
                            *slot = staged.len() as u32;
                            staged.push(vertices[corner as usize]);
                            s.touched.push(corner);
                        }
                        staged_indices.push(*slot);
                    }
                }
                // ...and those across cells, cut to it, each edge one gains on a face a stretch
                // of that face's outline.
                s.stretches.clear();
                for k in a0..a {
                    let t = s.across[k].2 as usize;
                    s.polygon.clear();
                    s.polygon.extend(indices[3 * t..3 * t + 3].iter().map(|&c| Corner {
                        at: Vec3::from_array(vertices[c as usize].position()),
                        vertex: c as usize,
                        on: 0,
                    }));
                    made.clear();
                    let mut gone = false;
                    for (k, f) in faces.iter().enumerate() {
                        if f.tag != OUTSIDE && !clip(&mut s.polygon, &mut s.next, &mut made, vertices, f.plane, k) {
                            gone = true;
                            break;
                        }
                    }
                    if gone || s.polygon.len() < 3 {
                        continue;
                    }
                    let m = s.polygon.len();
                    for k in 0..m {
                        let (a, b) = (s.polygon[k], s.polygon[(k + 1) % m]);
                        let mut common = a.on & b.on;
                        while common != 0 {
                            let face = common.trailing_zeros();
                            common &= common - 1;
                            if a.at != b.at {
                                s.stretches.push(Stretch { face, part, from: b.at, to: a.at, from_on: b.on, to_on: a.on });
                            }
                        }
                    }
                    s.corners.clear();
                    for c in &s.polygon {
                        if c.vertex < vertices.len() {
                            let slot = &mut s.remap[c.vertex];
                            if *slot == u32::MAX {
                                *slot = staged.len() as u32;
                                staged.push(vertices[c.vertex]);
                                s.touched.push(c.vertex as u32);
                            }
                            s.corners.push(*slot);
                        } else {
                            s.corners.push(staged.len() as u32);
                            staged.push(made[c.vertex - vertices.len()]);
                        }
                    }
                    for k in 1..s.corners.len() - 1 {
                        staged_indices.extend_from_slice(&[s.corners[0], s.corners[k], s.corners[k + 1]]);
                    }
                }
                for &k in &s.touched {
                    s.remap[k as usize] = u32::MAX;
                }
                s.touched.clear();
                if staged_indices.len() as u32 == i0 {
                    staged.truncate(v0 as usize);
                    continue;
                }
                s.skinned[i as usize] = true;
                // Its inside: each face's outline, closed and cut into triangles.
                s.inside_of(&cell_faces, eps);
                for &(face, p0, p1, t0, t1) in &s.caps {
                    let normal = faces[face as usize].plane.normal.into_array();
                    let base = staged.len() as u32;
                    for p in &s.points[p0 as usize..p1 as usize] {
                        staged.push(inside(Point { position: p.into_array(), normal, broken: true }));
                    }
                    staged_indices.extend(s.cap_triangles[t0 as usize..t1 as usize].iter().map(|&c| base + c - p0));
                }
                s.runs.push((i, v0, staged.len() as u32, i0, staged_indices.len() as u32));
            }

            // Cells this part reaches but has no skin in: inside it or outside, as their
            // neighbours know (else as the part winds round them).
            let (plo, phi) = s.boxes[part as usize];
            s.known.clear();
            s.known.resize(n, -1);
            for &(j, is_inside) in &s.facets {
                if s.known[j as usize] < 1 {
                    s.known[j as usize] = is_inside as i8;
                }
            }
            let open = |i: usize, s: &Scratch| -> bool {
                let c = &cells.cells[i];
                !c.is_empty() && !s.skinned[i] && meets(plo, phi, c.lo, c.hi, eps)
            };
            loop {
                let mut changed = false;
                for i in 0..n {
                    if !open(i, s) || s.known[i] >= 0 {
                        continue;
                    }
                    let told = cells.faces_of(i).faces.iter().find_map(|f| {
                        let j = f.tag as usize;
                        (f.tag != OUTSIDE && s.known[j] >= 0 && !s.skinned[j]).then(|| s.known[j])
                    });
                    if let Some(k) = told {
                        s.known[i] = k;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
            for i in 0..n {
                if !open(i, s) {
                    continue;
                }
                if s.known[i] < 0 {
                    let wound = winding(vertices, indices, |t| s.part[t] == part, cells.cells[i].centroid);
                    s.known[i] = (wound >= 0.5) as i8;
                }
                if s.known[i] != 1 {
                    continue;
                }
                let cell_faces = cells.faces_of(i);
                let (v0, i0) = (staged.len() as u32, staged_indices.len() as u32);
                for f in cell_faces.faces.iter().filter(|f| f.tag != OUTSIDE) {
                    let normal = f.plane.normal.into_array();
                    let base = staged.len() as u32;
                    for p in cell_faces.points(f) {
                        staged.push(inside(Point { position: p.into_array(), normal, broken: true }));
                    }
                    for k in 1..f.len - 1 {
                        staged_indices.extend_from_slice(&[base, base + k, base + k + 1]);
                    }
                }
                s.runs.push((i as u32, v0, staged.len() as u32, i0, staged_indices.len() as u32));
            }
        }

        // Each cell's runs, every part's, one piece.
        s.runs.sort_by_key(|r| r.0);
        let mut r = 0;
        while r < s.runs.len() {
            let cell = s.runs[r].0;
            let (v0, i0) = (out.vertices.len() as u32, out.indices.len() as u32);
            while r < s.runs.len() && s.runs[r].0 == cell {
                let (_, sv0, sv1, si0, si1) = s.runs[r];
                let base = out.vertices.len() as u32;
                out.vertices.extend_from_slice(&staged[sv0 as usize..sv1 as usize]);
                out.indices.extend(staged_indices[si0 as usize..si1 as usize].iter().map(|&k| base + k - sv0));
                r += 1;
            }
            let c = &cells.cells[cell as usize];
            out.close(v0, i0, Some((c.volume, c.centroid)));
        }
        out
    }
}

/// Whether the boxes `alo..ahi` and `blo..bhi` meet (to within `eps`).
fn meets(alo: Vec3, ahi: Vec3, blo: Vec3, bhi: Vec3, eps: f32) -> bool {
    alo.x <= bhi.x + eps && ahi.x >= blo.x - eps && alo.y <= bhi.y + eps && ahi.y >= blo.y - eps && alo.z <= bhi.z + eps && ahi.z >= blo.z - eps
}

impl Scratch {
    /// Each triangle's part (`part`, numbered from 0): triangles joined by a corner at the same
    /// place are one. How many parts.
    fn parts<V: Attributes>(&mut self, vertices: &[V], indices: &[u32]) -> usize {
        // Corners at one place are one (a mesh splits its vertices along creases and seams).
        let bits = |i: u32| vertices[i as usize].position().map(f32::to_bits);
        self.order.clear();
        self.order.extend(0..vertices.len() as u32);
        self.order.sort_unstable_by_key(|&i| bits(i));
        self.welded.clear();
        self.welded.resize(vertices.len(), 0);
        let mut id = 0;
        for k in 0..self.order.len() {
            if k > 0 && bits(self.order[k]) != bits(self.order[k - 1]) {
                id += 1;
            }
            self.welded[self.order[k] as usize] = id;
        }
        self.parent.clear();
        self.parent.extend(0..=id);
        fn root(parent: &mut [u32], mut x: u32) -> u32 {
            while parent[x as usize] != x {
                parent[x as usize] = parent[parent[x as usize] as usize];
                x = parent[x as usize];
            }
            x
        }
        for tri in indices.as_chunks::<3>().0 {
            for &c in &tri[1..] {
                let (a, b) = (root(&mut self.parent, self.welded[tri[0] as usize]), root(&mut self.parent, self.welded[c as usize]));
                let (lo, hi) = (a.min(b), a.max(b));
                self.parent[hi as usize] = lo;
            }
        }
        // Parts numbered from 0 in the order their first triangle comes.
        self.order.clear();
        self.order.resize(id as usize + 1, u32::MAX);
        self.part.clear();
        let mut parts = 0;
        for tri in indices.as_chunks::<3>().0 {
            let r = root(&mut self.parent, self.welded[tri[0] as usize]) as usize;
            if self.order[r] == u32::MAX {
                self.order[r] = parts;
                parts += 1;
            }
            self.part.push(self.order[r]);
        }
        parts as usize
    }

    /// The inside of a cell (its faces `cell_faces`) from the stretches its skin left on them,
    /// into `points`, `caps` (per face: its points and its triangles) and `cap_triangles`; and
    /// what its faces wholly inside or outside say of the cells across them, into `facets`.
    fn inside_of(&mut self, cell_faces: &CellFaces<'_>, eps: f32) {
        let faces = cell_faces.faces;
        self.points.clear();
        self.caps.clear();
        self.cap_triangles.clear();
        // The face across each edge of each face (by its corners: an edge lies on two faces).
        self.edges.clear();
        for (k, f) in faces.iter().enumerate() {
            let ring = cell_faces.ring(f);
            for e in 0..ring.len() {
                self.edges.push((ring[e], ring[(e + 1) % ring.len()], k as u32));
            }
        }
        self.edges.sort_unstable();
        self.across_edge.clear();
        for f in faces {
            let ring = cell_faces.ring(f);
            for e in 0..ring.len() {
                let (a, b) = (ring[e], ring[(e + 1) % ring.len()]);
                let found = self.edges.binary_search_by(|x| (x.0, x.1).cmp(&(b, a))).map_or(u32::MAX, |at| self.edges[at].2);
                self.across_edge.push(found);
            }
        }
        // `across_edge` per face, in face order: where each face's run starts.
        let mut edge_start = Vec::with_capacity(faces.len());
        let mut at = 0;
        for f in faces {
            edge_start.push(at);
            at += f.len as usize;
        }

        // The stretches chained, face by face and part by part.
        self.stretches.sort_unstable_by_key(|s| (s.face, s.part, key(s.from)));
        self.chains.clear();
        self.chain_points.clear();
        let mut start = 0;
        while start < self.stretches.len() {
            let (face, part) = (self.stretches[start].face, self.stretches[start].part);
            let mut end = start;
            while end < self.stretches.len() && self.stretches[end].face == face && self.stretches[end].part == part {
                end += 1;
            }
            self.chain(start, end);
            start = end;
        }

        // Faces their outlines cross: walked round, their corners marked.
        self.status.clear();
        self.status.resize(cell_faces.corner_count(), -1);
        self.kinds.clear();
        self.kinds.resize(faces.len(), Kind::Unknown);
        self.rings.clear();
        self.ring_points.clear();
        let mut c = 0;
        while c < self.chains.len() {
            let (face, part) = (self.chains[c].face, self.chains[c].part);
            let mut d = c;
            while d < self.chains.len() && self.chains[d].face == face && self.chains[d].part == part {
                d += 1;
            }
            self.walk(cell_faces, face, c, d, edge_start[face as usize], eps);
            c = d;
        }
        for (k, f) in faces.iter().enumerate() {
            if self.kinds[k] == Kind::Crossed {
                for &corner in cell_faces.ring(f) {
                    if self.status[corner as usize] < 0 {
                        self.status[corner as usize] = 0;
                    }
                }
            }
        }
        // Faces none crosses: as their closed outlines say (a hole: its edges are inside), else as
        // their corners already known.
        for r in &self.rings {
            let k = r.face as usize;
            if self.kinds[k] == Kind::Unknown || (self.kinds[k] == Kind::Outside && r.hole) {
                self.kinds[k] = if r.hole { Kind::Inside } else { Kind::Outside };
            }
        }
        loop {
            let mut changed = false;
            for (k, f) in faces.iter().enumerate() {
                let ring = cell_faces.ring(f);
                match self.kinds[k] {
                    Kind::Inside | Kind::Outside => {
                        let v = (self.kinds[k] == Kind::Inside) as i8;
                        for &corner in ring {
                            if self.status[corner as usize] < 0 {
                                self.status[corner as usize] = v;
                                changed = true;
                            }
                        }
                    }
                    Kind::Unknown => {
                        if let Some(&v) = ring.iter().map(|&c| &self.status[c as usize]).find(|v| **v >= 0) {
                            self.kinds[k] = if v == 1 { Kind::Inside } else { Kind::Outside };
                            changed = true;
                        }
                    }
                    Kind::Crossed => {}
                }
            }
            if !changed {
                break;
            }
        }
        for (k, f) in faces.iter().enumerate() {
            // Still unknown: the skin closes within the cell, every face outside it.
            if self.kinds[k] == Kind::Unknown {
                self.kinds[k] = Kind::Outside;
            }
            if f.tag != OUTSIDE && self.kinds[k] != Kind::Crossed {
                self.facets.push((f.tag, self.kinds[k] == Kind::Inside));
            }
        }

        // Each face's rings cut into triangles.
        for (k, f) in faces.iter().enumerate() {
            if f.tag == OUTSIDE {
                continue;
            }
            self.cap(cell_faces, k);
        }
    }

    /// Chain the stretches `start..end` (one face, one part, sorted by where they begin).
    fn chain(&mut self, start: usize, end: usize) {
        let group = start..end;
        self.next_of.clear();
        self.has_prev.clear();
        self.has_prev.resize(end - start, false);
        for j in group.clone() {
            let to = key(self.stretches[j].to);
            let found = self.stretches[group.clone()].binary_search_by(|s| key(s.from).cmp(&to)).ok();
            let next = found.map_or(u32::MAX, |f| f as u32);
            if let Some(f) = found {
                self.has_prev[f] = true;
            }
            self.next_of.push(next);
        }
        self.used.clear();
        self.used.resize(end - start, false);
        let (face, part) = (self.stretches[start].face, self.stretches[start].part);
        // Open chains from their first stretch, then the closed ones.
        for pass in [false, true] {
            for j in 0..end - start {
                if self.used[j] || (!pass && self.has_prev[j]) {
                    continue;
                }
                let first = start + j;
                let p0 = self.chain_points.len() as u32;
                self.chain_points.push(self.stretches[first].from);
                let mut at = j;
                let mut last;
                let mut closed = false;
                loop {
                    self.used[at] = true;
                    last = start + at;
                    let next = self.next_of[at];
                    if next == u32::MAX {
                        self.chain_points.push(self.stretches[last].to);
                        break;
                    }
                    if next as usize == j {
                        closed = true;
                        break;
                    }
                    if self.used[next as usize] {
                        self.chain_points.push(self.stretches[last].to);
                        break;
                    }
                    self.chain_points.push(self.stretches[last].to);
                    at = next as usize;
                }
                self.chains.push(Chain {
                    face,
                    part,
                    start: p0,
                    end: self.chain_points.len() as u32,
                    closed,
                    first_on: self.stretches[first].from_on,
                    last_on: self.stretches[last].to_on,
                });
            }
        }
    }

    /// Where on face `face`'s edges a point lying on it and on the faces `on` is: its edge's
    /// index plus how far along it (0..1), counter-clockwise from its first corner.
    fn place(&self, cell_faces: &CellFaces<'_>, face: u32, edges: usize, p: Vec3, on: u64) -> Option<f32> {
        let others = on & !(1u64 << face);
        let f = &cell_faces.faces[face as usize];
        let ring = cell_faces.ring(f);
        let m = ring.len();
        for e in 0..m {
            let across = self.across_edge[edges + e];
            if across >= 64 || others & (1u64 << across) == 0 {
                continue;
            }
            let (a, b) = (cell_faces.corner(ring[e]), cell_faces.corner(ring[(e + 1) % m]));
            let along = b - a;
            let t = ((p - a).dot(along) / along.length_squared().max(1e-30)).clamp(0.0, 1.0);
            return Some((e as f32 + t) % m as f32);
        }
        None
    }

    /// The open chains `c..d` (one face, one part) joined round the face's edges into rings
    /// (outlines of the inside), marking the corners they pass inside; closed chains made rings
    /// as they are (counter-clockwise outlines, clockwise holes).
    fn walk(&mut self, cell_faces: &CellFaces<'_>, face: u32, c: usize, d: usize, edges: usize, eps: f32) {
        let f = &cell_faces.faces[face as usize];
        let ring = cell_faces.ring(f);
        let m = ring.len();
        self.ends.clear();
        self.broken.clear();
        for k in c..d {
            let chain = self.chains[k];
            if chain.closed {
                self.closed_ring(face, f.plane.normal, k);
                continue;
            }
            let first = self.chain_points[chain.start as usize];
            let last = self.chain_points[chain.end as usize - 1];
            match (self.place(cell_faces, face, edges, first, chain.first_on), self.place(cell_faces, face, edges, last, chain.last_on)) {
                (Some(s0), Some(s1)) => {
                    self.ends.push((s0, true, k as u32));
                    self.ends.push((s1, false, k as u32));
                }
                // Its ends not on the face's edges (rounding broke it): closed on itself.
                _ => self.broken.push(k),
            }
        }
        for b in 0..self.broken.len() {
            let k = self.broken[b];
            self.closed_ring(face, f.plane.normal, k);
        }
        if self.ends.is_empty() {
            return;
        }
        self.kinds[face as usize] = Kind::Crossed;
        self.ends.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let count = self.ends.len();
        self.walked.clear();
        self.walked.resize(d - c, false);
        let span = |from: f32, to: f32| (to - from).rem_euclid(m as f32);
        for e0 in 0..count {
            let (_, is_start, first) = self.ends[e0];
            if !is_start || self.walked[first as usize - c] {
                continue;
            }
            let r0 = self.ring_points.len() as u32;
            let mut chain = first as usize;
            loop {
                self.walked[chain - c] = true;
                let ch = self.chains[chain];
                for k in ch.start..ch.end {
                    push_distinct(&mut self.ring_points, r0 as usize, self.chain_points[k as usize], eps);
                }
                // From where it ends round the face's edges to where the next begins.
                let here = self.ends.iter().position(|e| !e.1 && e.2 as usize == chain).unwrap_or(0);
                let (s_end, _, _) = self.ends[here];
                let (s_next, next_starts, next) = self.ends[(here + 1) % count];
                let gap = span(s_end, s_next);
                let mut j = (s_end.floor() as usize + 1) % m;
                for _ in 0..m {
                    let to_corner = span(s_end, j as f32);
                    if to_corner <= 0.0 || to_corner >= gap {
                        break;
                    }
                    self.status[ring[j] as usize] = 1;
                    push_distinct(&mut self.ring_points, r0 as usize, cell_faces.corner(ring[j]), eps);
                    j = (j + 1) % m;
                }
                if !next_starts || next == first || self.walked[next as usize - c] {
                    break;
                }
                chain = next as usize;
            }
            let r1 = self.ring_points.len() as u32;
            if r1 - r0 >= 3 {
                self.rings.push(Ring { face, start: r0, end: r1, hole: false });
            } else {
                self.ring_points.truncate(r0 as usize);
            }
        }
    }

    /// Chain `k` (closed, or broken) as a ring of its face: an outline if it runs
    /// counter-clockwise seen from outside the cell, else a hole.
    fn closed_ring(&mut self, face: u32, normal: Vec3, k: usize) {
        let ch = self.chains[k];
        if ch.end - ch.start < 3 {
            return;
        }
        let r0 = self.ring_points.len() as u32;
        self.ring_points.extend_from_slice(&self.chain_points[ch.start as usize..ch.end as usize]);
        let r1 = self.ring_points.len() as u32;
        // Its turn about the face's normal (Newell's).
        let mut turn = Vec3::ZERO;
        let pts = &self.ring_points[r0 as usize..r1 as usize];
        for i in 0..pts.len() {
            turn += pts[i].cross(pts[(i + 1) % pts.len()]);
        }
        self.rings.push(Ring { face, start: r0, end: r1, hole: turn.dot(normal) < 0.0 });
    }

    /// Face `k`'s rings (and the face itself, where its edges are inside) cut into triangles.
    fn cap(&mut self, cell_faces: &CellFaces<'_>, k: usize) {
        let f = &cell_faces.faces[k];
        let n = f.plane.normal;
        let helper = if n.y.abs() < 0.9 { Vec3::UP } else { Vec3::new(1.0, 0.0, 0.0) };
        let u = helper.cross(n).normalize_or_zero();
        let v = n.cross(u);
        let p0 = self.points.len() as u32;
        let t0 = self.cap_triangles.len() as u32;
        self.flat.clear();
        self.outer.clear();
        let mut holes: Vec<Vec<u32>> = Vec::new();
        let flatten = |points: &mut Vec<Vec3>, flat: &mut Vec<[f32; 2]>, p: Vec3| {
            points.push(p);
            flat.push([p.dot(u), p.dot(v)]);
            (flat.len() - 1) as u32
        };
        if self.kinds[k] == Kind::Inside {
            let ring: Vec<u32> = cell_faces.points(f).map(|p| flatten(&mut self.points, &mut self.flat, p)).collect();
            self.outer.push((ring, Vec::new()));
        }
        for r in self.rings.iter().filter(|r| r.face as usize == k) {
            let ring: Vec<u32> = self.ring_points[r.start as usize..r.end as usize]
                .iter()
                .map(|&p| flatten(&mut self.points, &mut self.flat, p))
                .collect();
            if r.hole {
                holes.push(ring);
            } else {
                self.outer.push((ring, Vec::new()));
            }
        }
        // Each hole into the outline round it (the smallest that holds it).
        for hole in holes {
            let probe = self.flat[hole[0] as usize];
            let round = (0..self.outer.len())
                .filter(|&o| cap::contains(&self.flat, &self.outer[o].0, probe))
                .min_by(|&a, &b| cap::area(&self.flat, &self.outer[a].0).total_cmp(&cap::area(&self.flat, &self.outer[b].0)));
            if let Some(o) = round {
                self.outer[o].1.push(hole);
            }
        }
        for (ring, holes) in &mut self.outer {
            self.triangles.clear();
            self.triangulator.triangulate(&self.flat, ring, holes, &mut self.triangles);
            self.cap_triangles.extend(self.triangles.iter().map(|&i| p0 + i));
        }
        let (p1, t1) = (self.points.len() as u32, self.cap_triangles.len() as u32);
        if t1 > t0 {
            self.caps.push((k as u32, p0, p1, t0, t1));
        } else {
            self.points.truncate(p0 as usize);
        }
    }
}

/// A point's bits, to sort and find it by.
fn key(p: Vec3) -> (u32, u32, u32) {
    (p.x.to_bits(), p.y.to_bits(), p.z.to_bits())
}

/// Push `p` unless it is the ring's last point (to within `eps`).
fn push_distinct(points: &mut Vec<Vec3>, start: usize, p: Vec3, eps: f32) {
    if points.len() == start || (points[points.len() - 1] - p).length_squared() > eps * eps {
        points.push(p);
    }
}

/// Keep what of the convex polygon `polygon` lies behind or on `plane` (face `face` of the cell),
/// on exact signs. A corner it gains lies on `face` and on the faces both ends of its edge lie
/// on; its attributes interpolated from the lesser end of its edge, so an edge two triangles share
/// is cut alike from both. False if nothing is left.
fn clip<V: Attributes>(
    polygon: &mut Vec<Corner>,
    next: &mut Vec<Corner>,
    made: &mut Vec<V>,
    mesh: &[V],
    plane: integra_spatial::Plane,
    face: usize,
) -> bool {
    let (mut front, mut kept) = (false, false);
    for c in polygon.iter() {
        if plane.distance(c.at) > 0.0 {
            front = true;
        } else {
            kept = true;
        }
    }
    if !front {
        return true;
    }
    if !kept {
        polygon.clear();
        return false;
    }
    let bit = if face < 64 { 1u64 << face } else { 0 };
    let vertex = |k: usize, made: &Vec<V>| if k < mesh.len() { mesh[k] } else { made[k - mesh.len()] };
    next.clear();
    let n = polygon.len();
    for k in 0..n {
        let (a, b) = (polygon[k], polygon[(k + 1) % n]);
        let (da, db) = (plane.distance(a.at), plane.distance(b.at));
        if da <= 0.0 {
            next.push(a);
        }
        if (da <= 0.0) != (db <= 0.0) {
            let at = cut(a.at, b.at, da, db);
            let (va, vb) = (vertex(a.vertex, made), vertex(b.vertex, made));
            let v = if lesser(a.at, b.at) { va.lerp(&vb, da / (da - db)) } else { vb.lerp(&va, db / (db - da)) };
            made.push(v);
            next.push(Corner { at, vertex: mesh.len() + made.len() - 1, on: (a.on & b.on) | bit });
        }
    }
    std::mem::swap(polygon, next);
    polygon.len() >= 3
}

/// How many times the mesh's triangles `keep` keeps wind round `p` (1 inside a closed mesh, 0
/// outside; between for an open one): its triangles' solid angles seen from `p` over 4π (Van Oosterom and Strackee).
fn winding<V: Attributes>(vertices: &[V], indices: &[u32], keep: impl Fn(usize) -> bool, p: Vec3) -> f32 {
    let mut total = 0.0f32;
    for (k, t) in indices.as_chunks::<3>().0.iter().enumerate() {
        if !keep(k) {
            continue;
        }
        let at = |i: u32| Vec3::from_array(vertices[i as usize].position()) - p;
        let (a, b, c) = (at(t[0]), at(t[1]), at(t[2]));
        let (la, lb, lc) = (a.length(), b.length(), c.length());
        let det = a.dot(b.cross(c));
        let div = la * lb * lc + a.dot(b) * lc + a.dot(c) * lb + b.dot(c) * la;
        total += 2.0 * integra_kernel::math::atan2(det, div);
    }
    total / (4.0 * std::f32::consts::PI)
}
