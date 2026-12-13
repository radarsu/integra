//! Coarser levels of a mesh nobody generated level by level (a baked SDF model's): edges
//! collapsed in order of the error they cause, measured by quadrics (Garland and Heckbert): each
//! vertex sums the squared distances to the planes of its triangles, so collapsing it onto a
//! neighbour costs how far that neighbour lies off its surface. The normals are weighed the same
//! way (Hoppe's attribute quadrics), so a crease is kept before a flat stretch.
//! [`simplify`] follows meshoptimizer's simplifier (Kapoulkine):
//!
//! - **Vertex-restricted.** A vertex collapses onto a neighbour, never onto a new point: every
//!   vertex of a coarser level is one of the mesh's own, normal and pattern coordinates included.
//! - **Kinds.** Vertices are classified by their open edges. One no open edge touches can go
//!   anywhere; one on a border (an open edge loop: the rim of an open surface) only slides along
//!   its border, and border edges weigh [`BORDER_WEIGHT`] extra, so an outline holds; one on a
//!   seam (two vertices at one point, e.g. where materials meet or normals split) only slides
//!   along its seam, both sides together; any other vertex (where loops meet, where materials
//!   meet on one vertex, where more than two vertices share a point) stays.
//! - **No flips.** A collapse that would turn one of the triangles left round the vertex further
//!   than [`FLIP`] from its facing is not made.
//! - **Passes.** Each pass ranks every collapsible edge, then makes the cheapest ones that touch
//!   no vertex already moved in the pass, until the pass has removed its share of triangles or
//!   the errors climb well past the pass's typical one; then the next pass ranks again.
//!
//! Positions are measured in the mesh's extent (its largest side is 1), so errors are shares of
//! its size. Index-based, sorted with ties broken by vertex, only basic float operations and
//! square roots: the same mesh on every target.

use integra_math::vec::{cross, dot, length, sub};

use crate::{Mesh, MeshVertex};

/// How much a change in normal costs against a change in position (a unit change in a normal
/// across an edge costs as much as moving by that edge's length, at 1).
const NORMAL_WEIGHT: f32 = 0.5;

/// How much more a border edge's plane weighs than a triangle's: a border is an outline.
const BORDER_WEIGHT: f32 = 10.0;

/// How much a seam edge's plane weighs (applied from both sides of the seam).
const SEAM_WEIGHT: f32 = 0.5;

/// A vertex's pull towards where it is, as a share of its quadric's weight: keeps the quadrics
/// solvable on flat stretches without moving the error.
const REGULARISE: f32 = 1e-7;

/// The least cosine between a triangle's facing before and after a collapse (one turning it
/// further counts as a flip, so no series of steep turns flips it by steps).
const FLIP: f32 = 0.25;

/// How far past its typical error (the error of the collapse its count of collapses would end
/// at) a pass goes on making collapses before it ranks again.
const SLACK: f32 = 1.5;

/// About how many collapses each collapse made blocks for the rest of its pass (they share a
/// vertex): a pass makes at least its goal's share by this before it may stop at [`SLACK`].
const BLOCKED: usize = 6;

/// Attributes weighed per vertex (its normal).
const ATTRIBUTES: usize = 3;

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Manifold,
    Border,
    Seam,
    Locked,
}

impl Kind {
    /// Whether a vertex of this kind may collapse onto one of `to`'s (the target keeps its kind).
    fn onto(self, to: Kind) -> bool {
        match self {
            Kind::Manifold => true,
            Kind::Border => matches!(to, Kind::Border | Kind::Locked),
            Kind::Seam => matches!(to, Kind::Seam | Kind::Locked),
            Kind::Locked => false,
        }
    }

    /// Whether an edge between kinds `self` and `other` comes with its opposite half-edge
    /// (manifold and seam edges do, if only by position), so it is ranked once.
    fn paired(self, other: Kind) -> bool {
        match self {
            Kind::Manifold | Kind::Seam => true,
            Kind::Border | Kind::Locked => matches!(other, Kind::Manifold | Kind::Seam),
        }
    }
}

/// A quadric: `a00 x² + a11 y² + a22 z² + 2 a10 xy + 2 a20 xz + 2 a21 yz + 2 b·p + c`, and the
/// weight it gathered.
#[derive(Clone, Copy, Debug, Default)]
struct Quadric {
    a00: f32,
    a11: f32,
    a22: f32,
    a10: f32,
    a20: f32,
    a21: f32,
    b0: f32,
    b1: f32,
    b2: f32,
    c: f32,
    w: f32,
}

/// An attribute's gradient over a triangle, weighted: `gx x + gy y + gz z + gw`.
#[derive(Clone, Copy, Debug, Default)]
struct Grad {
    gx: f32,
    gy: f32,
    gz: f32,
    gw: f32,
}

/// `v` made unit length (unchanged if zero); returns its length before. Not the shared rule
/// (`integra_math::vec::normalize_or`): what is normalised here is a triangle's doubled area or an
/// edge's cube in the mesh's own scale, so any length short of zero still has its direction.
fn normalise(v: &mut [f32; 3]) -> f32 {
    let len = length(*v);
    if len > 0.0 {
        *v = [v[0] / len, v[1] / len, v[2] / len];
    }
    len
}

impl Quadric {
    fn add(&mut self, r: &Quadric) {
        self.a00 += r.a00;
        self.a11 += r.a11;
        self.a22 += r.a22;
        self.a10 += r.a10;
        self.a20 += r.a20;
        self.a21 += r.a21;
        self.b0 += r.b0;
        self.b1 += r.b1;
        self.b2 += r.b2;
        self.c += r.c;
        self.w += r.w;
    }

    fn plane(n: [f32; 3], d: f32, w: f32) -> Quadric {
        let [a, b, c] = n;
        let (aw, bw, cw, dw) = (a * w, b * w, c * w, d * w);
        Quadric {
            a00: a * aw,
            a11: b * bw,
            a22: c * cw,
            a10: a * bw,
            a20: a * cw,
            a21: b * cw,
            b0: a * dw,
            b1: b * dw,
            b2: c * dw,
            c: d * dw,
            w,
        }
    }

    fn point(p: [f32; 3], w: f32) -> Quadric {
        Quadric {
            a00: w,
            a11: w,
            a22: w,
            b0: -p[0] * w,
            b1: -p[1] * w,
            b2: -p[2] * w,
            c: dot(p, p) * w,
            w,
            ..Quadric::default()
        }
    }

    /// The plane of a triangle, weighted by the square root of its area (error then grows
    /// linearly with size, which keeps silhouettes).
    fn triangle(p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], weight: f32) -> Quadric {
        let mut n = cross(sub(p1, p0), sub(p2, p0));
        let area = normalise(&mut n);
        Quadric::plane(n, -dot(n, p0), area.sqrt() * weight)
    }

    /// The plane through edge `p0 p1` square to triangle `p0 p1 p2`, weighted by the edge's
    /// length: keeps a border's edge where it is.
    fn edge(p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], weight: f32) -> Quadric {
        let p10 = sub(p1, p0);
        let lengthsq = dot(p10, p10);
        let length = lengthsq.sqrt();
        let p20 = sub(p2, p0);
        let along = dot(p20, p10);
        let mut perp = [0, 1, 2].map(|k| p20[k] * lengthsq - p10[k] * along);
        normalise(&mut perp);
        Quadric::plane(perp, -dot(perp, p0), length * weight)
    }

    fn eval(&self, v: [f32; 3]) -> f32 {
        let rx = (self.b0 + self.a10 * v[1]) * 2.0 + self.a00 * v[0];
        let ry = (self.b1 + self.a21 * v[2]) * 2.0 + self.a11 * v[1];
        let rz = (self.b2 + self.a20 * v[0]) * 2.0 + self.a22 * v[2];
        self.c + rx * v[0] + ry * v[1] + rz * v[2]
    }

    /// The squared distance error at `v` (normalised by weight).
    fn error(&self, v: [f32; 3]) -> f32 {
        let s = if self.w == 0.0 { 0.0 } else { 1.0 / self.w };
        self.eval(v).abs() * s
    }

    /// The attribute error at `v` with attributes `va`, gradients `g` (area-weighted, not
    /// normalised: a change of an attribute over a distance costs as a move by that distance).
    fn attribute_error(&self, g: &[Grad], v: [f32; 3], va: &[f32]) -> f32 {
        let mut r = self.eval(v);
        for (a, g) in va.iter().zip(g) {
            let at = v[0] * g.gx + v[1] * g.gy + v[2] * g.gz + g.gw;
            r += a * (a * self.w - 2.0 * at);
        }
        r.abs()
    }

    /// `(eval(p) - attribute)²` over a triangle, for each attribute, as one quadric and the
    /// attributes' gradients.
    fn attributes(p: [[f32; 3]; 3], va: [&[f32]; 3], g: &mut [Grad]) -> Quadric {
        let (v0, v1) = (sub(p[1], p[0]), sub(p[2], p[0]));
        let area = dot(cross(v0, v1), cross(v0, v1)).sqrt() * 0.5;
        let w = area;
        let (d00, d01, d11) = (dot(v0, v0), dot(v0, v1), dot(v1, v1));
        let denom = d00 * d11 - d01 * d01;
        let denomr = if denom == 0.0 { 0.0 } else { 1.0 / denom };
        let g1 = [0, 1, 2].map(|k| (d11 * v0[k] - d01 * v1[k]) * denomr);
        let g2 = [0, 1, 2].map(|k| (d00 * v1[k] - d01 * v0[k]) * denomr);
        let mut q = Quadric { w, ..Quadric::default() };
        for (k, out) in g.iter_mut().enumerate() {
            let (a0, a1, a2) = (va[0][k], va[1][k], va[2][k]);
            let [gx, gy, gz] = [0, 1, 2].map(|c| g1[c] * (a1 - a0) + g2[c] * (a2 - a0));
            let gw = a0 - p[0][0] * gx - p[0][1] * gy - p[0][2] * gz;
            q.a00 += w * (gx * gx);
            q.a11 += w * (gy * gy);
            q.a22 += w * (gz * gz);
            q.a10 += w * (gy * gx);
            q.a20 += w * (gz * gx);
            q.a21 += w * (gz * gy);
            q.b0 += w * (gx * gw);
            q.b1 += w * (gy * gw);
            q.b2 += w * (gz * gw);
            q.c += w * (gw * gw);
            *out = Grad { gx: w * gx, gy: w * gy, gz: w * gz, gw: w * gw };
        }
        q
    }
}

fn add_grads(to: &mut [Grad], from: &[Grad]) {
    for (t, f) in to.iter_mut().zip(from) {
        t.gx += f.gx;
        t.gy += f.gy;
        t.gz += f.gz;
        t.gw += f.gw;
    }
}

/// Half-edges by their start vertex: each with the triangle's next and previous vertex.
struct Adjacency {
    offsets: Vec<u32>,
    edges: Vec<[u32; 2]>,
}

impl Adjacency {
    /// Of `indices`' triangles, each vertex taken through `remap` if given (by position).
    fn new(indices: &[u32], vertex_count: usize, remap: Option<&[u32]>) -> Adjacency {
        let at = |i: u32| remap.map_or(i, |r| r[i as usize]);
        let mut offsets = vec![0u32; vertex_count + 1];
        for &i in indices {
            offsets[at(i) as usize + 1] += 1;
        }
        for v in 0..vertex_count {
            offsets[v + 1] += offsets[v];
        }
        let mut fill = offsets.clone();
        let mut edges = vec![[0u32; 2]; indices.len()];
        for t in indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(at);
            for (v, next, prev) in [(a, b, c), (b, c, a), (c, a, b)] {
                edges[fill[v as usize] as usize] = [next, prev];
                fill[v as usize] += 1;
            }
        }
        Adjacency { offsets, edges }
    }

    fn of(&self, v: u32) -> &[[u32; 2]] {
        &self.edges[self.offsets[v as usize] as usize..self.offsets[v as usize + 1] as usize]
    }

    fn has(&self, a: u32, b: u32) -> bool {
        self.of(a).iter().any(|e| e[0] == b)
    }
}

/// Each vertex's first vertex at the same position (`remap`) and the next one there, round in a
/// ring (`wedge`).
fn positions_shared(vertices: &[MeshVertex]) -> (Vec<u32>, Vec<u32>) {
    // Visit in index order so every ring has the same first vertex and winding as a sort
    // by (position bits, index). A slot stores the tail plus one, whose successor is the head.
    let buckets = (vertices.len() * 2).next_power_of_two();
    let mut tails = vec![0u32; buckets];
    let mut remap = Vec::with_capacity(vertices.len());
    let mut wedge = Vec::with_capacity(vertices.len());
    for (i, vertex) in vertices.iter().enumerate() {
        let key = vertex.position.map(f32::to_bits);
        let [x, y, z] = key.map(u64::from);
        let mut slot = integra_math::random::mix(x ^ (y << 21) ^ z.rotate_left(42)) as usize & (buckets - 1);
        let mut step = 1;
        let first = loop {
            let tail = tails[slot];
            if tail == 0 {
                break i as u32;
            }
            let last = tail as usize - 1;
            if vertices[last].position.map(f32::to_bits) == key {
                break std::mem::replace(&mut wedge[last], i as u32);
            }
            // Triangular probing visits every slot of a power-of-two table.
            slot = (slot + step) & (buckets - 1);
            step += 1;
        };
        tails[slot] = i as u32 + 1;
        remap.push(first);
        wedge.push(first);
    }
    (remap, wedge)
}

#[test]
fn shared_positions_keep_exact_bits_and_wedge_order() {
    let positions = [0.0, 3.0, -0.0, 3.0, 0.0, 1.0, 3.0, -0.0];
    let vertices = positions.map(|x| crate::vertex([x, 0.0, 0.0], [0.0, 1.0, 0.0], 0, x, 0.0, true, crate::SMOOTH));
    let (first, next) = positions_shared(&vertices);
    assert_eq!(first, [0, 1, 2, 1, 0, 5, 1, 2]);
    assert_eq!(next, [4, 3, 7, 6, 0, 5, 1, 2]);
}

/// Each vertex's kind and, for border and seam vertices, the next (`loop`) and previous
/// (`loopback`) vertex along its open edge.
fn classify(vertices: &[MeshVertex], indices: &[u32], remap: &[u32], wedge: &[u32]) -> (Vec<Kind>, Vec<u32>, Vec<u32>) {
    let n = vertices.len();
    let adjacency = Adjacency::new(indices, n, None);
    // Open half-edges into and out of each vertex: NONE if none, the vertex itself if several.
    let mut into = vec![NONE; n];
    let mut out = vec![NONE; n];
    for v in 0..n as u32 {
        for &[next, _] in adjacency.of(v) {
            if next == v {
                // A degenerate triangle's self edge would close an open edge: count it as several.
                into[v as usize] = v;
                out[v as usize] = v;
            } else if !adjacency.has(next, v) {
                into[next as usize] = if into[next as usize] == NONE { v } else { next };
                out[v as usize] = if out[v as usize] == NONE { next } else { v };
            }
        }
    }
    let mut kind = vec![Kind::Locked; n];
    for i in 0..n {
        let v = i as u32;
        if remap[i] != v {
            kind[i] = kind[remap[i] as usize];
            continue;
        }
        let w = wedge[i];
        kind[i] = if w == v {
            let (oi, oo) = (into[i], out[i]);
            if oi == NONE && oo == NONE {
                Kind::Manifold
            } else if oi != NONE && oo != NONE && remap[oi as usize] == remap[oo as usize] {
                // Half a seam (one vertex against a seam's two): no pair to slide with.
                Kind::Locked
            } else if oi != v && oo != v {
                Kind::Border
            } else {
                Kind::Locked
            }
        } else if wedge[w as usize] == v {
            let (iv, ov, iw, ow) = (into[i], out[i], into[w as usize], out[w as usize]);
            let open = |e: u32, own: u32| e != NONE && e != own;
            let seam = open(iv, v) && open(ov, v) && open(iw, w) && open(ow, w);
            if seam
                && remap[iv as usize] == remap[ow as usize]
                && remap[ov as usize] == remap[iw as usize]
                && remap[iv as usize] != remap[ov as usize]
            {
                Kind::Seam
            } else {
                Kind::Locked
            }
        } else {
            Kind::Locked
        };
    }
    // Where materials meet on one vertex: stays (a collapse would move the boundary).
    let mut locked = vec![false; n];
    for t in indices.as_chunks::<3>().0 {
        let m = t.map(|i| vertices[i as usize].material);
        if m[0] != m[1] || m[1] != m[2] {
            t.iter().for_each(|&i| locked[remap[i as usize] as usize] = true);
        }
    }
    for i in 0..n {
        if locked[remap[i] as usize] {
            kind[i] = Kind::Locked;
        }
    }
    (kind, out, into)
}

#[derive(Clone, Copy, Debug)]
struct Collapse {
    from: u32,
    to: u32,
    both: bool,
    error: f32,
}

/// Coarser versions of `mesh`, one per `levels` entry `(triangles, error)`: at most that many
/// triangles, as far as its borders, seams and materials allow and no collapse costs more than
/// `error` (a distance, the normals' change counted in, as a share of the mesh's largest side).
/// Each level goes on from the one before (its triangle count no higher), so the quadrics are
/// gathered once. Each comes with the error it reached (the distance alone, the same share);
/// unused vertices are dropped, the rest kept in order.
pub fn simplify(mesh: &Mesh, levels: &[(usize, f32)]) -> Vec<(Mesh, f32)> {
    let n = mesh.vertices.len();
    if n == 0 {
        return levels.iter().map(|_| (mesh.clone(), 0.0)).collect();
    }
    let (remap, wedge) = positions_shared(&mesh.vertices);
    let (kind, mut forward, mut back) = classify(&mesh.vertices, &mesh.indices, &remap, &wedge);

    // Positions in the mesh's extent.
    let (lo, hi) = mesh.bounds();
    let extent = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max);
    let scale = if extent == 0.0 { 0.0 } else { 1.0 / extent };
    let positions: Vec<[f32; 3]> =
        mesh.vertices.iter().map(|v| [0, 1, 2].map(|k| (v.position[k] - lo[k]) * scale)).collect();
    let attributes: Vec<f32> = mesh.vertices.iter().flat_map(|v| v.normal.map(|c| c * NORMAL_WEIGHT)).collect();
    let attrs = |i: u32| &attributes[i as usize * ATTRIBUTES..(i as usize + 1) * ATTRIBUTES];

    let mut indices = mesh.indices.clone();
    let mut quadrics = vec![Quadric::default(); n];
    let mut attribute_quadrics = vec![Quadric::default(); n];
    let mut grads = vec![Grad::default(); n * ATTRIBUTES];
    for t in indices.as_chunks::<3>().0 {
        let p = t.map(|i| positions[i as usize]);
        let q = Quadric::triangle(p[0], p[1], p[2], 1.0);
        t.iter().for_each(|&i| quadrics[remap[i as usize] as usize].add(&q));
        let mut g = [Grad::default(); ATTRIBUTES];
        let qa = Quadric::attributes(p, t.map(attrs), &mut g);
        for &i in t {
            attribute_quadrics[i as usize].add(&qa);
            add_grads(&mut grads[i as usize * ATTRIBUTES..(i as usize + 1) * ATTRIBUTES], &g);
        }
    }
    for i in 0..n {
        if remap[i] == i as u32 {
            let q = Quadric::point(positions[i], quadrics[i].w * REGULARISE);
            quadrics[i].add(&q);
        }
    }
    // Border and seam edges hold their line.
    for t in indices.as_chunks::<3>().0 {
        for e in 0..3 {
            let (i0, i1, i2) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
            let (k0, k1) = (kind[i0 as usize], kind[i1 as usize]);
            if k0 == Kind::Manifold || k1 == Kind::Manifold {
                continue;
            }
            let open = |k: Kind| matches!(k, Kind::Border | Kind::Seam);
            if !open(k0) && !open(k1) {
                continue;
            }
            if (open(k0) && forward[i0 as usize] != i1) || (open(k1) && back[i1 as usize] != i0) {
                continue;
            }
            let weight = if k0 == Kind::Seam || k1 == Kind::Seam { SEAM_WEIGHT } else { BORDER_WEIGHT };
            let [p0, p1, p2] = [i0, i1, i2].map(|i| positions[i as usize]);
            let mut q = Quadric::edge(p0, p1, p2, weight);
            q.add(&Quadric { w: 0.0, ..Quadric::triangle(p0, p1, p2, weight) });
            quadrics[remap[i0 as usize] as usize].add(&q);
            quadrics[remap[i1 as usize] as usize].add(&q);
        }
    }

    let mut result_error = 0.0f32;
    let mut vertex_error = 0.0f32;
    let mut collapse_remap: Vec<u32> = (0..n as u32).collect();
    let mut moved = vec![false; n];
    let mut out = Vec::with_capacity(levels.len());
    for &(triangles, error) in levels {
        let (target, limit) = (triangles * 3, error * error);
        while indices.len() > target {
            let adjacency = Adjacency::new(&indices, n, Some(&remap));
            let mut collapses = pick(&indices, &remap, &kind, &forward, &back);
            if collapses.is_empty() {
                break;
            }
            // The seam pair moving with a seam collapse: `from`'s other wedge and the target's.
            let pair = |from: u32, to: u32| -> Option<(u32, u32)> {
                let s0 = wedge[from as usize];
                let s1 = if forward[from as usize] == to { back[s0 as usize] } else { forward[s0 as usize] };
                (s1 != NONE && remap[s1 as usize] == remap[to as usize]).then_some((s0, s1))
            };
            for c in &mut collapses {
                let cost = |from: u32, to: u32| -> f32 {
                    let mut e = quadrics[remap[from as usize] as usize].error(positions[to as usize]);
                    let g = |i: u32| &grads[i as usize * ATTRIBUTES..(i as usize + 1) * ATTRIBUTES];
                    e += attribute_quadrics[from as usize].attribute_error(g(from), positions[to as usize], attrs(to));
                    if kind[from as usize] == Kind::Seam {
                        let Some((s0, s1)) = pair(from, to) else { return f32::INFINITY };
                        e += attribute_quadrics[s0 as usize].attribute_error(g(s0), positions[s1 as usize], attrs(s1));
                    }
                    e
                };
                let ei = cost(c.from, c.to);
                let ej = if c.both { cost(c.to, c.from) } else { f32::INFINITY };
                if ej < ei {
                    (c.from, c.to) = (c.to, c.from);
                }
                c.error = ei.min(ej);
            }
            // Ties already name the same directed edge. No scratch buffer or stable order needed.
            collapses
                .sort_unstable_by(|a, b| a.error.total_cmp(&b.error).then(a.from.cmp(&b.from)).then(a.to.cmp(&b.to)));

            let goal = (indices.len() - target) / 3;
            collapse_remap.iter_mut().enumerate().for_each(|(i, r)| *r = i as u32);
            moved.iter_mut().for_each(|m| *m = false);
            let mut edge_goal = goal / 2;
            let mut removed = 0;
            let mut made = 0;
            for c in &collapses {
                if c.error > limit || removed >= goal || !c.error.is_finite() {
                    break;
                }
                // Many collapses are blocked by ones made before them in the pass: allow somewhat
                // more than the pass's typical error, then rank again.
                let typical = collapses.get(edge_goal).map_or(f32::INFINITY, |t| t.error * SLACK);
                if c.error > typical && c.error > result_error && removed > goal / BLOCKED {
                    break;
                }
                let (i0, i1) = (c.from, c.to);
                let (r0, r1) = (remap[i0 as usize], remap[i1 as usize]);
                if moved[r0 as usize] || moved[r1 as usize] {
                    continue;
                }
                if flips(&adjacency, &positions, &collapse_remap, &remap, r0, r1) {
                    edge_goal += 1;
                    continue;
                }
                let k = kind[i0 as usize];
                if k == Kind::Seam {
                    let Some((s0, s1)) = pair(i0, i1) else { continue };
                    collapse_remap[i0 as usize] = i1;
                    collapse_remap[s0 as usize] = s1;
                } else {
                    collapse_remap[i0 as usize] = i1;
                }
                moved[r0 as usize] = true;
                moved[r1 as usize] = true;
                removed += if k == Kind::Border { 1 } else { 2 };
                made += 1;
                result_error = result_error.max(c.error);
            }
            if made == 0 {
                break;
            }
            // The moved vertices' quadrics join their targets'.
            for i0 in 0..n {
                let i1 = collapse_remap[i0] as usize;
                if i1 == i0 {
                    continue;
                }
                let (r0, r1) = (remap[i0] as usize, remap[i1] as usize);
                if i0 == r0 {
                    let q = quadrics[r0];
                    quadrics[r1].add(&q);
                    vertex_error = vertex_error.max(quadrics[r0].error(positions[r1]));
                }
                let q = attribute_quadrics[i0];
                attribute_quadrics[i1].add(&q);
                let g: Vec<Grad> = grads[i0 * ATTRIBUTES..(i0 + 1) * ATTRIBUTES].to_vec();
                add_grads(&mut grads[i1 * ATTRIBUTES..(i1 + 1) * ATTRIBUTES], &g);
            }
            for list in [&mut forward, &mut back] {
                for i in 0..n {
                    let l = list[i];
                    if l == NONE {
                        continue;
                    }
                    let r = collapse_remap[l as usize];
                    // The loop's edge collapsed towards this vertex: it now runs to the one after.
                    list[i] = if r == i as u32 {
                        if list[l as usize] != NONE { collapse_remap[list[l as usize] as usize] } else { NONE }
                    } else {
                        r
                    };
                }
            }
            let mut kept = 0;
            for t in 0..indices.len() / 3 {
                let v = [0, 1, 2].map(|k| collapse_remap[indices[t * 3 + k] as usize]);
                let r = v.map(|i| remap[i as usize]);
                if r[0] != r[1] && r[1] != r[2] && r[0] != r[2] {
                    indices[kept * 3..kept * 3 + 3].copy_from_slice(&v);
                    kept += 1;
                }
            }
            indices.truncate(kept * 3);
        }

        out.push((compact(mesh, &indices), vertex_error.sqrt()));
    }
    out
}

/// `indices` over `mesh`'s vertices as a mesh of the vertices they use, in order.
fn compact(mesh: &Mesh, indices: &[u32]) -> Mesh {
    let mut used = vec![false; mesh.vertices.len()];
    indices.iter().for_each(|&i| used[i as usize] = true);
    let mut new = vec![NONE; mesh.vertices.len()];
    let mut vertices = Vec::new();
    for (i, v) in mesh.vertices.iter().enumerate() {
        if used[i] {
            new[i] = vertices.len() as u32;
            vertices.push(*v);
        }
    }
    let indices = indices.iter().map(|&i| new[i as usize]).collect();
    Mesh { vertices, indices }
}

/// Every edge that may collapse in some direction (once per edge where it has an opposite).
fn pick(indices: &[u32], remap: &[u32], kind: &[Kind], forward: &[u32], back: &[u32]) -> Vec<Collapse> {
    let mut collapses = Vec::new();
    for t in indices.as_chunks::<3>().0 {
        for e in 0..3 {
            let (i0, i1) = (t[e], t[(e + 1) % 3]);
            if remap[i0 as usize] == remap[i1 as usize] {
                continue;
            }
            let (k0, k1) = (kind[i0 as usize], kind[i1 as usize]);
            if !(k0.onto(k1) || k1.onto(k0)) {
                continue;
            }
            if k0.paired(k1) && remap[i1 as usize] > remap[i0 as usize] {
                continue;
            }
            // Border or seam vertices on different loops.
            let open = |k: Kind| matches!(k, Kind::Border | Kind::Seam);
            if open(k0) && k1 != Kind::Manifold && forward[i0 as usize] != i1 {
                continue;
            }
            if open(k1) && k0 != Kind::Manifold && back[i1 as usize] != i0 {
                continue;
            }
            let both = k0.onto(k1) && k1.onto(k0);
            let (from, to) = if k0.onto(k1) { (i0, i1) } else { (i1, i0) };
            collapses.push(Collapse { from, to, both, error: 0.0 });
        }
    }
    collapses
}

/// Whether moving `r0` onto `r1` (both by position) turns any triangle left round `r0` too far.
fn flips(
    adjacency: &Adjacency,
    positions: &[[f32; 3]],
    collapse_remap: &[u32],
    remap: &[u32],
    r0: u32,
    r1: u32,
) -> bool {
    let (v0, v1) = (positions[r0 as usize], positions[r1 as usize]);
    adjacency.of(r0).iter().any(|&[next, prev]| {
        let (a, b) = (collapse_remap[next as usize], collapse_remap[prev as usize]);
        let (ra, rb) = (remap[a as usize], remap[b as usize]);
        if ra == r1 || rb == r1 || ra == rb {
            return false;
        }
        let (pa, pb) = (positions[a as usize], positions[b as usize]);
        let eb = sub(pb, pa);
        let before = cross(eb, sub(v0, pa));
        let after = cross(eb, sub(v1, pa));
        dot(before, after) <= FLIP * (dot(before, before) * dot(after, after)).sqrt()
    })
}
