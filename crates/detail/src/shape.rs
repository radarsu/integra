//! What every generator builds with: flat faces, boxes, tubes, prisms and lofts (rings of points
//! joined into a surface, smooth or creased), each vertex in the town's format with where it is
//! on its face.

use std::collections::HashMap;

use integra_math::vec::*;
use integra_settlement::draw::face_frame;

use crate::{Mesh, SMOOTH, vertex};

/// How a [`Shaper::loft`] joins its rings.
#[derive(Clone, Debug, Default)]
pub struct Loft {
    /// The rings close on themselves (a tube's section, a lathe's turn).
    pub closed: bool,
    /// Per point of a ring: a crease runs along the loft there (empty: smooth everywhere).
    pub sharp_around: Vec<bool>,
    /// Per ring: a crease runs round the loft there (a mitre, a profile's corner).
    pub sharp_along: Vec<bool>,
    /// Patterns run round the rings (`u`) and up along the loft (`rise`), as round a post;
    /// else along the loft (`u`) and round the rings (`rise`), as along a rail.
    pub around_is_u: bool,
    /// Grain runs along the face's level direction.
    pub along_level: bool,
    /// Wind the other way: the surface faces the other side.
    pub flip: bool,
}

/// Builds into a mesh in one material.
pub struct Shaper<'m> {
    pub mesh: &'m mut Mesh,
    pub material: u16,
}

impl Shaper<'_> {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        position: [f32; 3],
        normal: [f32; 3],
        u: f32,
        rise: f32,
        along_level: bool,
        height: f32,
        ends: [f32; 2],
    ) -> u32 {
        self.mesh.vertices.push(vertex(position, normal, self.material, u, rise, along_level, height, ends));
        self.mesh.vertices.len() as u32 - 1
    }

    /// A flat polygon, counter-clockwise seen from the front (any simple outline: it is cut into
    /// ears). Grain along `along` (`None`: along the face's level direction).
    pub fn polygon(&mut self, points: &[[f32; 3]], along: Option<[f32; 3]>) {
        if points.len() < 3 {
            return;
        }
        // Newell's normal: robust for any planar outline.
        let mut n = [0.0f32; 3];
        for (k, a) in points.iter().enumerate() {
            let b = points[(k + 1) % points.len()];
            n[0] += (a[1] - b[1]) * (a[2] + b[2]);
            n[1] += (a[2] - b[2]) * (a[0] + b[0]);
            n[2] += (a[0] - b[0]) * (a[1] + b[1]);
        }
        if length(n) < 1e-10 {
            return;
        }
        let n = normalize_or(n, UP);
        let (t, b) = face_frame(n);
        let lowest = points.iter().map(|&p| -dot(p, b)).fold(f32::MAX, f32::min);
        let along_level = along.is_none_or(|d| dot(d, t).abs() >= dot(d, b).abs());
        let base = self.mesh.vertices.len() as u32;
        let (us, rises): (Vec<f32>, Vec<f32>) = points.iter().map(|&p| (dot(p, t), -dot(p, b) - lowest)).unzip();
        let (u0, u1) = us.iter().fold((f32::MAX, f32::MIN), |(a, b), &u| (a.min(u), b.max(u)));
        let r1 = rises.iter().copied().fold(f32::MIN, f32::max);
        for (k, &p) in points.iter().enumerate() {
            let (u, rise) = (us[k], rises[k]);
            self.push(p, n, u, rise, along_level, r1, [u - u0, u1 - u]);
        }
        let flat: Vec<[f32; 2]> = points.iter().map(|&p| [dot(p, t), -dot(p, b)]).collect();
        for [a, b, c] in triangulate(&flat) {
            self.mesh.indices.extend([base + a as u32, base + b as u32, base + c as u32]);
        }
    }

    pub fn quad(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], along: Option<[f32; 3]>) {
        self.polygon(&[a, b, c, d], along);
    }

    /// Eight corners (`c[0..4]` the bottom, `c[4..8]` the top, both counter-clockwise seen from
    /// above): six flat faces.
    pub fn hexahedron(&mut self, c: [[f32; 3]; 8], along: Option<[f32; 3]>) {
        let [a, b, cc, d, e, f, g, h] = c;
        self.polygon(&[e, f, g, h], along);
        self.polygon(&[a, d, cc, b], along);
        self.polygon(&[a, b, f, e], along);
        self.polygon(&[b, cc, g, f], along);
        self.polygon(&[cc, d, h, g], along);
        self.polygon(&[d, a, e, h], along);
    }

    /// An axis-aligned box.
    pub fn block(&mut self, lo: [f32; 3], hi: [f32; 3], along: Option<[f32; 3]>) {
        let c = |x: f32, y: f32, z: f32| [x, y, z];
        self.hexahedron(
            [
                c(lo[0], lo[1], hi[2]),
                c(hi[0], lo[1], hi[2]),
                c(hi[0], lo[1], lo[2]),
                c(lo[0], lo[1], lo[2]),
                c(lo[0], hi[1], hi[2]),
                c(hi[0], hi[1], hi[2]),
                c(hi[0], hi[1], lo[2]),
                c(lo[0], hi[1], lo[2]),
            ],
            along,
        );
    }

    /// A bar from `a` to `b` (the centres of its ends), `width` across along `side` and `height`
    /// along `up` (both square to the bar; made so).
    pub fn bar(&mut self, a: [f32; 3], b: [f32; 3], width: f32, height: f32, up: [f32; 3]) {
        let d = normalize_or(sub(b, a), UP);
        let side = normalize_or(cross(d, up), UP);
        let up = cross(side, d);
        let (w, h) = (width * 0.5, height * 0.5);
        let corner = |p: [f32; 3], x: f32, y: f32| on(p, side, x, up, y);
        // Bottom ring (−up) and top ring (+up), counter-clockwise seen from +up.
        let ring = |y: f32| [corner(a, -w, y), corner(a, w, y), corner(b, w, y), corner(b, -w, y)];
        let (lo, hi) = (ring(-h), ring(h));
        let mut c = [lo[0], lo[1], lo[2], lo[3], hi[0], hi[1], hi[2], hi[3]];
        // Counter-clockwise seen from +up: flip when (side, d) is turned the other way.
        if dot(cross(sub(c[1], c[0]), sub(c[2], c[0])), up) < 0.0 {
            c = [lo[3], lo[2], lo[1], lo[0], hi[3], hi[2], hi[1], hi[0]];
        }
        self.hexahedron(c, Some(d));
    }

    /// A round bar from `a` to `b`, `sides` round, smooth, its ends capped if `caps`.
    pub fn tube(&mut self, a: [f32; 3], b: [f32; 3], radius: f32, sides: u32, caps: bool) {
        let d = normalize_or(sub(b, a), UP);
        let x = perpendicular(d);
        let y = cross(d, x);
        let ring = |c: [f32; 3]| -> Vec<[f32; 3]> {
            (0..sides.max(3))
                .map(|k| {
                    let t = k as f32 / sides.max(3) as f32 * std::f32::consts::TAU;
                    on(c, x, radius * t.cos(), y, radius * t.sin())
                })
                .collect()
        };
        let rings = vec![ring(a), ring(b)];
        self.loft(&rings, &Loft { closed: true, sharp_along: vec![true, true], along_level: true, ..Loft::default() });
        if caps {
            let mut start = rings[0].clone();
            start.reverse();
            self.polygon(&start, Some(x));
            self.polygon(&rings[1], Some(x));
        }
    }

    /// An outline (counter-clockwise in `(ex, ey)`, metres) at `origin`, extruded `depth` along
    /// `ex × ey`: its faces, its sides creased at corners sharper than `crease` degrees.
    pub fn prism(
        &mut self,
        outline: &[[f32; 2]],
        origin: [f32; 3],
        ex: [f32; 3],
        ey: [f32; 3],
        depth: f32,
        crease: f32,
    ) {
        if outline.len() < 3 {
            return;
        }
        let ez = normalize_or(cross(ex, ey), UP);
        let at = |p: [f32; 2], z: f32| add(on(origin, ex, p[0], ey, p[1]), scale(ez, z));
        let back: Vec<[f32; 3]> = outline.iter().map(|&p| at(p, 0.0)).collect();
        let front: Vec<[f32; 3]> = outline.iter().map(|&p| at(p, depth)).collect();
        let sharp = corners(outline, true, crease);
        self.loft(
            &[back.clone(), front.clone()],
            &Loft { closed: true, sharp_around: sharp, sharp_along: vec![true, true], ..Loft::default() },
        );
        self.polygon(&front, None);
        let mut back = back;
        back.reverse();
        self.polygon(&back, None);
    }

    /// Rings of points (all the same length) joined into a surface, ring after ring: smooth but
    /// where `o` creases it. Normals are the faces' round each point, so they follow the
    /// winding: rings counter-clockwise seen from where the loft goes face outwards (`flip` for
    /// the other side).
    pub fn loft(&mut self, rings: &[Vec<[f32; 3]>], o: &Loft) {
        let n = rings.len();
        if n < 2 {
            return;
        }
        let m = rings[0].len();
        if m < 2 || rings.iter().any(|r| r.len() != m) {
            return;
        }
        let cols = if o.closed { m + 1 } else { m };
        let point = |i: usize, j: usize| rings[i][j % m];
        let sharp_j = |j: usize| o.sharp_around.get(j % m).copied().unwrap_or(false) && (o.closed || (j > 0 && j < m - 1));
        let sharp_i = |i: usize| o.sharp_along.get(i).copied().unwrap_or(false) && i > 0 && i < n - 1;
        // Arc lengths round each ring and along each column.
        let mut around = vec![vec![0.0f32; cols]; n];
        let mut along = vec![vec![0.0f32; cols]; n];
        for (i, row) in around.iter_mut().enumerate() {
            for j in 1..cols {
                row[j] = row[j - 1] + length(sub(point(i, j), point(i, j - 1)));
            }
        }
        for i in 1..n {
            let (done, rest) = along.split_at_mut(i);
            for (j, at) in rest[0].iter_mut().enumerate() {
                *at = done[i - 1][j] + length(sub(point(i, j), point(i - 1, j)));
            }
        }
        // A vertex per (ring, column, side along, side round) where creased; one otherwise. Its
        // normal is shared by every vertex at the same point and sides (the seam's included).
        let mut vertices: HashMap<(usize, usize, bool, bool), u32> = HashMap::new();
        let mut groups: HashMap<(usize, usize, bool, bool), usize> = HashMap::new();
        let mut normals: Vec<[f32; 3]> = Vec::new();
        let mut group_of: Vec<usize> = Vec::new();
        let base = self.mesh.vertices.len();
        let mut corner = |s: &mut Self, i: usize, j: usize, fi: bool, fj: bool| -> u32 {
            let fi = fi && sharp_i(i);
            let fj = fj && sharp_j(j);
            let key = (i, j, fi, fj);
            if let Some(&v) = vertices.get(&key) {
                return v;
            }
            let gkey = (i, j % m, fi, fj);
            let g = *groups.entry(gkey).or_insert_with(|| {
                normals.push([0.0; 3]);
                normals.len() - 1
            });
            let (u, rise) = if o.around_is_u { (around[i][j], along[i][j]) } else { (along[i][j], around[i][j]) };
            let v = s.push(point(i, j), [0.0, 1.0, 0.0], u, rise, o.along_level, SMOOTH, [SMOOTH; 2]);
            group_of.push(g);
            vertices.insert(key, v);
            v
        };
        let mut triangles: Vec<[u32; 3]> = Vec::new();
        for i in 0..n - 1 {
            for j in 0..cols - 1 {
                let a = corner(self, i, j, true, true);
                let b = corner(self, i, j + 1, true, false);
                let c = corner(self, i + 1, j + 1, false, false);
                let d = corner(self, i + 1, j, false, true);
                if o.flip {
                    triangles.push([a, c, b]);
                    triangles.push([a, d, c]);
                } else {
                    triangles.push([a, b, c]);
                    triangles.push([a, c, d]);
                }
            }
        }
        for t in &triangles {
            let p = t.map(|v| self.mesh.vertices[v as usize].position);
            let f = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            if length(f) < 1e-12 {
                continue;
            }
            for &v in t {
                let g = group_of[v as usize - base];
                normals[g] = add(normals[g], f);
            }
            self.mesh.indices.extend_from_slice(t);
        }
        for (k, v) in self.mesh.vertices[base..].iter_mut().enumerate() {
            v.normal = normalize_or(normals[group_of[k]], UP);
        }
    }
}

/// Which points of an outline are corners sharper than `crease` degrees (its turn there).
pub fn corners(outline: &[[f32; 2]], closed: bool, crease: f32) -> Vec<bool> {
    let n = outline.len();
    let limit = crease.to_radians().cos();
    (0..n)
        .map(|k| {
            if !closed && (k == 0 || k == n - 1) {
                return false;
            }
            let (a, b, c) = (outline[(k + n - 1) % n], outline[k], outline[(k + 1) % n]);
            let (d0, d1) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
            let (l0, l1) = ((d0[0] * d0[0] + d0[1] * d0[1]).sqrt(), (d1[0] * d1[0] + d1[1] * d1[1]).sqrt());
            if l0 < 1e-9 || l1 < 1e-9 {
                return true;
            }
            (d0[0] * d1[0] + d0[1] * d1[1]) / (l0 * l1) < limit
        })
        .collect()
}

/// Ear clipping: triangles (indices, counter-clockwise) covering a simple polygon given in either
/// winding, wound as the polygon is.
pub fn triangulate(points: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }

    let mut area = 0.0f32;
    for k in 0..n {
        let (a, b) = (points[k], points[(k + 1) % n]);
        area += a[0] * b[1] - b[0] * a[1];
    }
    if area.abs() < 1e-12 {
        return (1..n.saturating_sub(1)).map(|k| [0, k, k + 1]).collect();
    }
    let ccw = area > 0.0;
    let sign_y = if ccw { 1.0 } else { -1.0 };

    let mut nodes: Vec<Node> = (0..n)
        .map(|i| Node {
            orig: i,
            x: points[i][0],
            y: points[i][1] * sign_y,
            prev: (i + n - 1) % n,
            next: (i + 1) % n,
            z: 0,
            prev_z: None,
            next_z: None,
        })
        .collect();

    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;

    for node in &nodes {
        min_x = min_x.min(node.x);
        min_y = min_y.min(node.y);
        max_x = max_x.max(node.x);
        max_y = max_y.max(node.y);
    }

    let size = (max_x - min_x).max(max_y - min_y);
    let inv_size = if size > 0.0 { 32767.0 / size } else { 0.0 };
    let use_z = n > 80 && inv_size > 0.0;

    if use_z {
        for node in &mut nodes {
            let ix = ((node.x - min_x) * inv_size).clamp(0.0, 32767.0) as u32;
            let iy = ((node.y - min_y) * inv_size).clamp(0.0, 32767.0) as u32;
            node.z = z_order(ix, iy);
        }
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_unstable_by_key(|&idx| nodes[idx].z);
        for w in order.windows(2) {
            let (u, v) = (w[0], w[1]);
            nodes[u].next_z = Some(v);
            nodes[v].prev_z = Some(u);
        }
    }

    let mut out = Vec::with_capacity(n - 2);
    let mut ear = 0;
    let mut stop = 0;

    while nodes[ear].prev != nodes[ear].next {
        let prev = nodes[ear].prev;
        let next = nodes[ear].next;

        let clipped = if use_z {
            is_ear_hashed(&nodes, ear, min_x, min_y, inv_size)
        } else {
            is_ear(&nodes, ear)
        };

        if clipped {
            out.push([nodes[prev].orig, nodes[ear].orig, nodes[next].orig]);
            remove_node(&mut nodes, ear);
            ear = nodes[next].next;
            stop = ear;
            continue;
        }

        ear = next;
        if ear == stop {
            // No ear in a full pass: strip consecutive duplicates and flat
            // vertices, then look again; fan what is left if none strip.
            let mut doomed = Vec::new();
            let mut live = 0;
            let mut p = ear;
            loop {
                live += 1;
                let next_p = nodes[p].next;
                let prev_p = nodes[p].prev;
                let same_next = (nodes[p].x - nodes[next_p].x).abs() < 1e-9
                    && (nodes[p].y - nodes[next_p].y).abs() < 1e-9;
                let same_prev = (nodes[p].x - nodes[prev_p].x).abs() < 1e-9
                    && (nodes[p].y - nodes[prev_p].y).abs() < 1e-9;
                let is_flat = !same_prev
                    && !same_next
                    && cross2_2d(nodes[prev_p].pos(), nodes[p].pos(), nodes[next_p].pos()).abs() < 1e-9;
                if (same_next || is_flat) && prev_p != next_p {
                    doomed.push(p);
                }
                p = next_p;
                if p == ear {
                    break;
                }
            }
            if doomed.is_empty() || doomed.len() >= live {
                // Final fallback: fan the remaining vertices
                let mut curr = nodes[ear].next;
                while curr != nodes[ear].prev {
                    let next_curr = nodes[curr].next;
                    out.push([nodes[ear].orig, nodes[curr].orig, nodes[next_curr].orig]);
                    curr = next_curr;
                }
                break;
            }
            doomed.sort_unstable();
            let mut anchor = ear;
            while doomed.binary_search(&anchor).is_ok() {
                anchor = nodes[anchor].next;
            }
            for &d in &doomed {
                if nodes[d].prev != nodes[d].next {
                    remove_node(&mut nodes, d);
                }
            }
            ear = anchor;
            stop = anchor;
        }
    }

    out
}

#[derive(Clone, Copy, Debug)]
struct Node {
    orig: usize,
    x: f32,
    y: f32,
    prev: usize,
    next: usize,
    z: u32,
    prev_z: Option<usize>,
    next_z: Option<usize>,
}

impl Node {
    #[inline(always)]
    fn pos(&self) -> [f32; 2] {
        [self.x, self.y]
    }
}

#[inline(always)]
fn cross2_2d(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn spread_bits(mut x: u32) -> u32 {
    x &= 0x7fff;
    x = (x | (x << 8)) & 0x00FF00FF;
    x = (x | (x << 4)) & 0x0F0F0F0F;
    x = (x | (x << 2)) & 0x33333333;
    x = (x | (x << 1)) & 0x55555555;
    x
}

#[inline(always)]
fn z_order(x: u32, y: u32) -> u32 {
    spread_bits(x) | (spread_bits(y) << 1)
}

#[inline(always)]
fn point_in_triangle(a: [f32; 2], b: [f32; 2], c: [f32; 2], p: [f32; 2]) -> bool {
    let d0 = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let d1 = (c[0] - b[0]) * (p[1] - b[1]) - (c[1] - b[1]) * (p[0] - b[0]);
    let d2 = (a[0] - c[0]) * (p[1] - c[1]) - (a[1] - c[1]) * (p[0] - c[0]);
    let e = -1e-9;
    d0 >= e && d1 >= e && d2 >= e
}

#[inline(always)]
fn is_reflex(nodes: &[Node], i: usize) -> bool {
    let prev = nodes[i].prev;
    let next = nodes[i].next;
    cross2_2d(nodes[prev].pos(), nodes[i].pos(), nodes[next].pos()) <= 1e-12
}

fn remove_node(nodes: &mut [Node], i: usize) {
    let prev = nodes[i].prev;
    let next = nodes[i].next;
    nodes[prev].next = next;
    nodes[next].prev = prev;

    if let Some(pz) = nodes[i].prev_z {
        nodes[pz].next_z = nodes[i].next_z;
    }
    if let Some(nz) = nodes[i].next_z {
        nodes[nz].prev_z = nodes[i].prev_z;
    }
}

fn is_ear(nodes: &[Node], ear: usize) -> bool {
    let a = nodes[ear].prev;
    let b = ear;
    let c = nodes[ear].next;

    let (pa, pb, pc) = (nodes[a].pos(), nodes[b].pos(), nodes[c].pos());
    if cross2_2d(pa, pb, pc) <= 1e-12 {
        return false;
    }

    let x0 = pa[0].min(pb[0]).min(pc[0]);
    let y0 = pa[1].min(pb[1]).min(pc[1]);
    let x1 = pa[0].max(pb[0]).max(pc[0]);
    let y1 = pa[1].max(pb[1]).max(pc[1]);

    let mut p = nodes[c].next;
    while p != a {
        let pos = nodes[p].pos();
        if pos[0] >= x0 && pos[0] <= x1 && pos[1] >= y0 && pos[1] <= y1
            && pos != pa && pos != pb && pos != pc
            && is_reflex(nodes, p)
            && point_in_triangle(pa, pb, pc, pos)
        {
            return false;
        }
        p = nodes[p].next;
    }
    true
}

fn is_ear_hashed(nodes: &[Node], ear: usize, min_x: f32, min_y: f32, inv_size: f32) -> bool {
    let a = nodes[ear].prev;
    let b = ear;
    let c = nodes[ear].next;

    let (pa, pb, pc) = (nodes[a].pos(), nodes[b].pos(), nodes[c].pos());
    if cross2_2d(pa, pb, pc) <= 1e-12 {
        return false;
    }

    let x0 = pa[0].min(pb[0]).min(pc[0]);
    let y0 = pa[1].min(pb[1]).min(pc[1]);
    let x1 = pa[0].max(pb[0]).max(pc[0]);
    let y1 = pa[1].max(pb[1]).max(pc[1]);

    let ix0 = ((x0 - min_x) * inv_size).clamp(0.0, 32767.0) as u32;
    let iy0 = ((y0 - min_y) * inv_size).clamp(0.0, 32767.0) as u32;
    let ix1 = ((x1 - min_x) * inv_size).clamp(0.0, 32767.0) as u32;
    let iy1 = ((y1 - min_y) * inv_size).clamp(0.0, 32767.0) as u32;

    let min_z = z_order(ix0, iy0);
    let max_z = z_order(ix1, iy1);

    let mut p = nodes[b].prev_z;
    let mut n = nodes[b].next_z;

    while p.is_some_and(|idx| nodes[idx].z >= min_z) && n.is_some_and(|idx| nodes[idx].z <= max_z) {
        let p_idx = p.unwrap();
        let p_pos = nodes[p_idx].pos();
        if p_pos[0] >= x0 && p_pos[0] <= x1 && p_pos[1] >= y0 && p_pos[1] <= y1
            && p_pos != pa && p_pos != pb && p_pos != pc
            && p_idx != a && p_idx != c
            && is_reflex(nodes, p_idx)
            && point_in_triangle(pa, pb, pc, p_pos)
        {
            return false;
        }
        p = nodes[p_idx].prev_z;

        let n_idx = n.unwrap();
        let n_pos = nodes[n_idx].pos();
        if n_pos[0] >= x0 && n_pos[0] <= x1 && n_pos[1] >= y0 && n_pos[1] <= y1
            && n_pos != pa && n_pos != pb && n_pos != pc
            && n_idx != a && n_idx != c
            && is_reflex(nodes, n_idx)
            && point_in_triangle(pa, pb, pc, n_pos)
        {
            return false;
        }
        n = nodes[n_idx].next_z;
    }

    while let Some(p_idx) = p {
        if nodes[p_idx].z < min_z {
            break;
        }
        let p_pos = nodes[p_idx].pos();
        if p_pos[0] >= x0 && p_pos[0] <= x1 && p_pos[1] >= y0 && p_pos[1] <= y1
            && p_pos != pa && p_pos != pb && p_pos != pc
            && p_idx != a && p_idx != c
            && is_reflex(nodes, p_idx)
            && point_in_triangle(pa, pb, pc, p_pos)
        {
            return false;
        }
        p = nodes[p_idx].prev_z;
    }

    while let Some(n_idx) = n {
        if nodes[n_idx].z > max_z {
            break;
        }
        let n_pos = nodes[n_idx].pos();
        if n_pos[0] >= x0 && n_pos[0] <= x1 && n_pos[1] >= y0 && n_pos[1] <= y1
            && n_pos != pa && n_pos != pb && n_pos != pc
            && n_idx != a && n_idx != c
            && is_reflex(nodes, n_idx)
            && point_in_triangle(pa, pb, pc, n_pos)
        {
            return false;
        }
        n = nodes[n_idx].next_z;
    }

    true
}
