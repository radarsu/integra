//! A lump of matter in pieces (`lump`): what a falling mass is drawn as, whole while it falls and
//! breaking where it lands. The output is `integra_fracture`'s ([`Fractured`]: one mesh ordered by
//! piece, each piece measured), which `integra_render`'s shattered meshes draw.
//!
//! Presentation only: any float math is fine here, nothing feeds the simulation.
//!
//! **Cells** ([`cells`]). The lump's box is scattered with sites from a seed
//! (`integra_fracture::Sites::scatter`), gathered round the middle of its bottom, where it will
//! strike: small pieces there, big ones above. Each site off the matter is moved onto its nearest
//! solid voxel, and each solid voxel is in its nearest site's cell.
//!
//! **One surface net for all the pieces** ([`pieces`]). The matter's own surface nets
//! (`mesh`), with each cell a solid of its own: a quad across every voxel edge whose two voxels
//! are in different cells or one is empty, on each side of it a cell's. The vertex of a cell of
//! the net (the cube between eight voxel centres) is worked out once for every piece that has one
//! there: on the lump's outside, exactly where the matter's own surface nets put it (the mean of
//! its crossings with the air, at the matter's fill heights); inside, the middle of its break
//! edges. So the pieces' outsides are the lump's own skin cut along the cells, their breaks meet
//! face to face, and held whole they show no crack: every point two pieces share is the same
//! point in both.
//!
//! **Look.** The skin as the matter is drawn (`mesh`): colour and material weights from the
//! voxels round each vertex, darker where it was dug from under the land's surface, the land's
//! own look blended in where it faces up within ~0.3 m of the land's surface (the roof of a
//! tunnel caving in is grass on top), occlusion from short rays through the lump itself (it is
//! seen as it falls, alone), and every piece's normal on its skin the whole's. A break is fresh
//! matter: its materials' colour shaded as freshly dug, no grass on it, a little occluded, lit
//! flat by its own faces.
//!
//! **Cost** (natively, dev profile, one core: `a_lump_s_pieces_cost_little`): a microsecond or
//! two a vertex of skin (its occlusion rays) and a fraction of one a triangle of break, with
//! each voxel given its cell by the few sites that may be nearest it (`Sites::nearest`): a
//! 2 × 6 × 2 m pillar in 14 pieces (4,700 triangles) in one to two milliseconds, the largest
//! island the collapse finds (24,000 voxels) in 4 ms whole and 8 to 12 ms in 14 to 64 pieces
//! (30,000 to 49,000 triangles; `Job::Falling` makes it coarser to the preset's share).
//! Run on a worker, never on the page's thread.

use integra_fracture::{Attributes, Fractured, Region, Sites};
use integra_math::ease::smoothstep;
use integra_math::vec::{UP, cross, length, normalize_or, sub};
use integra_terrain::mesh::{GroundLook, Vertex, ground_params};

use crate::base::Base;
use crate::lump::Lump;
use crate::mesh::{DUG_DEPTH, DUG_SHADE, EDGES, Rays, SOLID, crossing, openness};
use crate::{fill, material};

/// No cell: a voxel that is not solid.
pub const EMPTY: u16 = u16::MAX;
/// The occlusion of a fresh break: a crack's inside, a little shaded.
const BREAK_OCCLUSION: f32 = 0.85;
/// Not worked out yet, in the per-cell lists.
const UNSET: u32 = u32::MAX;

/// Which piece each voxel of `lump` is in (see the module docs): `count` cells (fewer only if it
/// has fewer solid voxels), from `seed`; [`EMPTY`] for a voxel that is not solid. `voxel`: the
/// matter's voxel size, metres.
pub fn cells(lump: &Lump, voxel: f32, count: usize, seed: u64) -> Vec<u16> {
    let s = voxel * lump.step as f32;
    let [nx, ny, nz] = lump.size;
    let mut labels = vec![EMPTY; lump.voxels.len()];
    let centre = |x: i32, y: i32, z: i32| {
        [(lump.min[0] + x) as f32 + 0.5, (lump.min[1] + y) as f32 + 0.5, (lump.min[2] + z) as f32 + 0.5].map(|v| v * s)
    };
    let mut solid: Vec<(usize, [f32; 3])> = Vec::new();
    for z in 0..nz {
        for x in 0..nx {
            for y in 0..ny {
                let i = ((z * nx + x) * ny + y) as usize;
                if fill(lump.voxels[i]) >= SOLID {
                    solid.push((i, centre(x, y, z)));
                }
            }
        }
    }
    let count = count.clamp(1, solid.len().max(1)).min(EMPTY as usize);
    if count <= 1 {
        for &(i, _) in &solid {
            labels[i] = 0;
        }
        return labels;
    }
    let (lo, hi) = lump.bounds(voxel);
    let region = Region::of_box(lo, hi);
    let bottom = [(lo[0] + hi[0]) * 0.5, lo[1], (lo[2] + hi[2]) * 0.5];
    let mut points: Vec<[f32; 3]> = Vec::with_capacity(count);
    for p in Sites::scatter(&region, count, seed, Some(bottom)).iter() {
        let v = [0, 1, 2].map(|a| (((p[a] / s).floor() as i32) - lump.min[a]).clamp(0, lump.size[a] - 1));
        let on = if fill(lump.at(v[0], v[1], v[2])) >= SOLID {
            p
        } else {
            // Off the matter: onto its nearest solid voxel.
            let mut best = (f32::MAX, p);
            for &(_, c) in &solid {
                let d = length(sub(c, p));
                if d < best.0 {
                    best = (d, c);
                }
            }
            best.1
        };
        if !points.contains(&on) {
            points.push(on);
        }
    }
    let sites = Sites::of(points);
    let nearest = sites.nearest(&region);
    for (i, c) in solid {
        labels[i] = nearest.nearest(c) as u16;
    }
    labels
}

/// A quad of the net: its corners among the [`Knot`]s, wound to face out of the lower of its edge's two
/// voxels, and the cell (piece) each of the two is in.
#[derive(Clone, Copy)]
struct Quad {
    corners: [u32; 4],
    lower: u16,
    upper: u16,
}

impl Quad {
    /// Whether it is on the lump's outside (one of its voxels is not solid).
    fn skin(&self) -> bool {
        self.lower == EMPTY || self.upper == EMPTY
    }
}

/// A vertex of the net, for every piece that has one there. What there are two of is the skin's and then
/// the break's.
#[derive(Clone, Copy)]
struct Knot {
    /// The net's cell it is in, by its lowest voxel in the lump's box.
    cell: [i32; 3],
    at: [f32; 3],
    /// The skin's normal there (the whole's, whichever piece draws it), as its quads add up.
    normal: [f32; 3],
    /// Its vertices as drawn, once worked out.
    drawn: [u32; 2],
    /// The piece that last had a vertex of it, and which of the piece's it was.
    piece: [u32; 2],
    local: [u32; 2],
}

/// The lump read for its net, with an empty voxel all round it.
struct Net<'a> {
    lump: &'a Lump,
    s: f32,
    /// Voxels along each side of what is read.
    size: [i32; 3],
    /// As drawn (unseen matter is empty), a voxel column's together, bottom up, and the piece each is in.
    voxels: Vec<u8>,
    labels: Vec<u16>,
    /// The knot of each cell, by its lowest voxel.
    knot_at: Vec<u32>,
    knots: Vec<Knot>,
    quads: Vec<Quad>,
}

impl<'a> Net<'a> {
    /// `unseen`: the materials drawn as nothing, by bit.
    fn new(lump: &'a Lump, labels: &[u16], unseen: u32, s: f32) -> Net<'a> {
        let size = lump.size.map(|n| n + 2);
        let count = size.iter().map(|&n| n as usize).product();
        let mut net = Net {
            lump,
            s,
            size,
            voxels: vec![0; count],
            labels: vec![EMPTY; count],
            knot_at: vec![UNSET; count],
            knots: Vec::new(),
            quads: Vec::new(),
        };
        let height = lump.size[1].max(1) as usize;
        for (c, (voxels, labels)) in lump.voxels.chunks_exact(height).zip(labels.chunks_exact(height)).enumerate() {
            let (x, z) = (c as i32 % lump.size[0], c as i32 / lump.size[0]);
            let to = net.slot([x, 0, z]);
            for (k, (&v, &label)) in voxels.iter().zip(labels).enumerate() {
                if unseen & 1 << material(v) == 0 {
                    net.voxels[to + k] = v;
                    if fill(v) >= SOLID {
                        net.labels[to + k] = label;
                    }
                }
            }
        }
        net
    }

    /// Where a voxel of the lump's box (or the one round it) is in the lists.
    #[inline(always)]
    fn slot(&self, [x, y, z]: [i32; 3]) -> usize {
        (((z + 1) * self.size[0] + (x + 1)) * self.size[1] + (y + 1)) as usize
    }

    /// The voxel at `(x, y, z)` of the lump's box (0 outside it, or unseen).
    #[inline]
    fn voxel(&self, x: i32, y: i32, z: i32) -> u8 {
        let [nx, ny, nz] = self.lump.size;
        if x < 0 || y < 0 || z < 0 || x >= nx || y >= ny || z >= nz {
            return 0;
        }
        self.voxels[self.slot([x, y, z])]
    }

    /// The voxels at the corners of cell `c`.
    fn corners(&self, c: [i32; 3]) -> [u8; 8] {
        std::array::from_fn(|d| {
            let d = d as i32;
            self.voxels[self.slot([c[0] + (d & 1), c[1] + (d >> 1 & 1), c[2] + (d >> 2)])]
        })
    }

    /// Where the vertex of cell `c` is (see the module docs), which has a quad's edge.
    fn place(&self, c: [i32; 3]) -> [f32; 3] {
        let s = self.s;
        let (mut skin, mut skins) = ([0.0f32; 3], 0.0f32);
        let (mut inside, mut insides) = ([0.0f32; 3], 0.0f32);
        for &(axis, offset, _, _) in &EDGES {
            let p = [c[0] + offset[0], c[1] + offset[1], c[2] + offset[2]];
            let mut q = p;
            q[axis] += 1;
            let (a, b) = (self.slot(p), self.slot(q));
            let (la, lb) = (self.labels[a], self.labels[b]);
            if la == lb {
                continue;
            }
            let low = self.lump.min;
            let mut at = [low[0] + p[0], low[1] + p[1], low[2] + p[2]].map(|v| (v as f32 + 0.5) * s);
            let (sum, count) = if la == EMPTY || lb == EMPTY {
                at[axis] += crossing(self.voxels[a], self.voxels[b], axis == 1) * s;
                (&mut skin, &mut skins)
            } else {
                at[axis] += 0.5 * s;
                (&mut inside, &mut insides)
            };
            for e in 0..3 {
                sum[e] += at[e];
            }
            *count += 1.0;
        }
        if skins > 0.0 { skin.map(|v| v / skins) } else { inside.map(|v| v / insides) }
    }

    /// The knot of cell `c`, made when first asked for.
    #[inline]
    fn knot(&mut self, c: [i32; 3]) -> u32 {
        let slot = self.slot(c);
        if self.knot_at[slot] == UNSET {
            self.knot_at[slot] = self.knots.len() as u32;
            let at = self.place(c);
            let (unset, none) = ([UNSET; 2], [0; 2]);
            self.knots.push(Knot { cell: c, at, normal: [0.0; 3], drawn: unset, piece: unset, local: none });
        }
        self.knot_at[slot]
    }

    /// Where knots `corners` are.
    #[inline]
    fn places(&self, corners: [u32; 4]) -> [[f32; 3]; 4] {
        corners.map(|k| self.knots[k as usize].at)
    }

    /// Find every quad, its knots placed and their skin's normals added up: how many pieces there are.
    fn cut(&mut self) -> usize {
        let mut pieces = 0;
        let [nx, ny, nz] = self.lump.size;
        for axis in 0..3 {
            let (ba, ca) = ((axis + 1) % 3, (axis + 2) % 3);
            let mut lo = [0, 0, 0];
            lo[axis] = -1;
            let mut beyond = [0, 0, 0];
            beyond[axis] = 1;
            let on = self.slot(beyond) - self.slot([0; 3]);
            for z in lo[2]..nz {
                for x in lo[0]..nx {
                    let column = self.slot([x, 0, z]) as isize;
                    for y in lo[1]..ny {
                        let p = (column + y as isize) as usize;
                        let (lower, upper) = (self.labels[p], self.labels[p + on]);
                        if lower == upper {
                            continue;
                        }
                        let corners = [(-1, -1), (0, -1), (0, 0), (-1, 0)].map(|(db, dc)| {
                            let mut c = [x, y, z];
                            c[ba] += db;
                            c[ca] += dc;
                            self.knot(c)
                        });
                        let quad = Quad { corners, lower, upper };
                        if quad.skin() {
                            // Facing out of the matter.
                            let n = facing(self.places(corners));
                            let sign = if lower != EMPTY { 1.0 } else { -1.0 };
                            for k in corners {
                                let normal = &mut self.knots[k as usize].normal;
                                for e in 0..3 {
                                    normal[e] += n[e] * sign;
                                }
                            }
                        }
                        self.quads.push(quad);
                        for l in [lower, upper].into_iter().filter(|&l| l != EMPTY) {
                            pieces = pieces.max(l as usize + 1);
                        }
                    }
                }
            }
        }
        pieces
    }

    /// Every piece's quads in turn, each with whether the piece draws it turned round (it is the upper
    /// voxel's); and where each piece's begin, and the last one's end.
    fn by_piece(&self, pieces: usize) -> (Vec<(u32, bool)>, Vec<usize>) {
        let sides = |q: &Quad| [(q.lower, false), (q.upper, true)].into_iter().filter(|&(l, _)| l != EMPTY);
        let mut ends = vec![0; pieces + 1];
        for (l, _) in self.quads.iter().flat_map(sides) {
            ends[l as usize] += 1;
        }
        let mut sum = 0;
        for end in &mut ends {
            sum += *end;
            *end = sum;
        }
        // Filled from their ends back, which leaves where each begins.
        let mut own = vec![(0, false); sum];
        for (i, q) in self.quads.iter().enumerate().rev() {
            for (l, turned) in sides(q) {
                let at = &mut ends[l as usize];
                *at -= 1;
                own[*at] = (i as u32, turned);
            }
        }
        (own, ends)
    }
}

/// A quad's normal, as long as twice its area.
fn facing(p: [[f32; 3]; 4]) -> [f32; 3] {
    cross(sub(p[2], p[0]), sub(p[3], p[1]))
}

/// What the matter looks like where it is drawn: its materials, the land under it and its look.
struct Looks<'a> {
    /// Each material's colour and weights.
    materials: Vec<([f32; 3], [f32; 3])>,
    base: &'a Base,
    look: Option<&'a GroundLook>,
    rays: Rays,
}

impl Looks<'_> {
    /// The colour and weights of the voxels at cell `c`'s corners, mixed by how full they are.
    fn mixed(&self, net: &Net<'_>, c: [i32; 3]) -> ([f32; 3], [f32; 3]) {
        let (mut color, mut params, mut weight) = ([0.0f32; 3], [0.0f32; 3], 0.0f32);
        for v in net.corners(c) {
            let w = fill(v) as f32;
            if w == 0.0 {
                continue;
            }
            let (mc, mp) = self.materials.get(material(v) as usize).copied().unwrap_or(([0.3; 3], [0.0; 3]));
            for e in 0..3 {
                color[e] += mc[e] * w;
                params[e] += mp[e] * w;
            }
            weight += w;
        }
        let weight = weight.max(1.0);
        (color.map(|v| v / weight), params.map(|v| v / weight))
    }

    /// The skin's vertex at cell `c`, at `p`, facing `n`: as the matter's own (`mesh`).
    fn skin(&self, net: &Net<'_>, c: [i32; 3], p: [f32; 3], n: [f32; 3]) -> Vertex {
        let s = net.s;
        let (mut color, mut params) = self.mixed(net, c);
        let lump = net.lump;
        let solid = |x: i32, y: i32, z: i32| {
            let (lx, ly, lz) = (x - lump.min[0], y - lump.min[1], z - lump.min[2]);
            fill(net.voxel(lx, ly, lz)) >= SOLID
        };
        let mut occlusion = openness(solid, lump.min[1] + lump.size[1] - 1, &self.rays, p, n, s);
        let land = self.base.ground().height_at(p[0], p[2]);
        let dug = smoothstep(DUG_DEPTH[0], DUG_DEPTH[1], land - p[1]);
        color = color.map(|c| c * (1.0 - (1.0 - DUG_SHADE) * dug));
        let mut n = n;
        if let Some(look) = self.look {
            let near = 1.0 - smoothstep(0.15, 0.3, (p[1] - land).abs());
            // Open ground: the share of its cell's four voxel columns with nothing just above.
            let open = (0..4).filter(|d| fill(net.voxel(c[0] + (d & 1), c[1] + 2, c[2] + (d >> 1))) < SOLID).count()
                as f32
                / 4.0;
            let k = near * open * smoothstep(-0.2, 0.4, n[1]);
            if k > 0.0 {
                let g = look.at(p[0], p[2]);
                let land_params = ground_params(g.materials);
                for e in 0..3 {
                    color[e] += (g.color[e] - color[e]) * k;
                    params[e] += (land_params[e] - params[e]) * k;
                    n[e] += (g.normal[e] - n[e]) * k;
                }
                n = normalize_or(n, UP);
                occlusion *= 1.0 - k + k * g.occlusion;
            }
        }
        Vertex { position: p, normal: n, color, occlusion, sway: 0.0, params }
    }

    /// A break's vertex at cell `c`, at `p` (its normal is the piece's: added up after).
    fn broken(&self, net: &Net<'_>, c: [i32; 3], p: [f32; 3]) -> Vertex {
        let (color, mut params) = self.mixed(net, c);
        // Fresh: dug matter's shade, nothing grows on it.
        params[2] = 0.0;
        Vertex { position: p, normal: [0.0; 3], color: color.map(|v| v * DUG_SHADE), occlusion: BREAK_OCCLUSION, sway: 0.0, params }
    }
}

/// `lump` in pieces, one a cell of `labels` (as [`cells`] made them, an entry a voxel of its box;
/// cells with no voxels make none), meshed as the matter `base` is drawn, its land's look `look`
/// blended in where the land's surface was (see the module docs). Each vertex made by `vertex`
/// from the ground's own ([`Vertex`]), placed about `origin` (its world position is its
/// position plus `origin`): the pieces in order of their cells, as the renderer's shattered
/// meshes take them.
pub fn pieces<V: Attributes>(
    lump: &Lump,
    labels: &[u16],
    base: &Base,
    look: Option<&GroundLook>,
    origin: [f32; 3],
    mut vertex: impl FnMut(Vertex) -> V,
) -> Fractured<V> {
    assert_eq!(labels.len(), lump.voxels.len(), "a cell for every voxel of the lump");
    let mut out = Fractured::default();
    let s = base.voxel_size() * lump.step as f32;
    let unseen = base.config.materials.iter().enumerate().fold(0u32, |m, (i, k)| if k.unseen { m | 1 << i } else { m });
    let mut net = Net::new(lump, labels, unseen, s);
    let looks = Looks {
        materials: base.config.materials.iter().map(|m| (m.color, m.look.weights(m.wear))).collect(),
        base,
        look,
        rays: Rays::new(s),
    };
    let pieces = net.cut();
    let (own, starts) = net.by_piece(pieces);
    // Every vertex worked out, for whichever pieces have it, and a piece's own.
    let mut drawn: Vec<Vertex> = Vec::new();
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut made: Vec<V> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for piece in 0..pieces {
        let list = &own[starts[piece]..starts[piece + 1]];
        if list.is_empty() {
            continue;
        }
        vertices.clear();
        indices.clear();
        for &(i, turned) in list {
            let q = net.quads[i as usize];
            let c = if turned { [q.corners[0], q.corners[3], q.corners[2], q.corners[1]] } else { q.corners };
            let kind = usize::from(!q.skin());
            let v = c.map(|k| {
                let mut knot = net.knots[k as usize];
                if knot.piece[kind] != piece as u32 {
                    if knot.drawn[kind] == UNSET {
                        knot.drawn[kind] = drawn.len() as u32;
                        drawn.push(if kind == 0 {
                            looks.skin(&net, knot.cell, knot.at, normalize_or(knot.normal, UP))
                        } else {
                            looks.broken(&net, knot.cell, knot.at)
                        });
                    }
                    knot.piece[kind] = piece as u32;
                    knot.local[kind] = vertices.len() as u32;
                    vertices.push(drawn[knot.drawn[kind] as usize]);
                    net.knots[k as usize] = knot;
                }
                knot.local[kind]
            });
            let p = net.places(c);
            if kind == 1 {
                // A break is lit flat by its own faces: their normals summed at each corner.
                let n = facing(p);
                for &i in &v {
                    let nv = &mut vertices[i as usize].normal;
                    for e in 0..3 {
                        nv[e] += n[e];
                    }
                }
            }
            // Along the shorter diagonal (the same for the two pieces either side of a break).
            let tris = if length(sub(p[2], p[0])) <= length(sub(p[3], p[1])) {
                [[v[0], v[1], v[2]], [v[0], v[2], v[3]]]
            } else {
                [[v[0], v[1], v[3]], [v[1], v[2], v[3]]]
            };
            for t in tris {
                let at = t.map(|i| vertices[i as usize].position);
                if at[0] != at[1] && at[1] != at[2] && at[0] != at[2] {
                    indices.extend_from_slice(&t);
                }
            }
        }
        made.clear();
        for v in &vertices {
            let mut v = *v;
            v.normal = normalize_or(v.normal, UP);
            for e in 0..3 {
                v.position[e] -= origin[e];
            }
            made.push(vertex(v));
        }
        out.push(&made, &indices);
    }
    out
}

#[cfg(test)]
mod tests;
