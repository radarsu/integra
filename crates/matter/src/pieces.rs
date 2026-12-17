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

/// A quad of the net: its four cells (as [`Net::index`] numbers them), wound to face out of the
/// lower of its edge's two voxels, and the cell (piece) each of the two is in.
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

/// The lump read for its net: its voxels (unseen matter read as empty) and their pieces.
struct Net<'a> {
    lump: &'a Lump,
    labels: &'a [u16],
    /// Materials drawn as nothing, by bit.
    unseen: u32,
    s: f32,
}

impl Net<'_> {
    /// The voxel at `(x, y, z)` of the lump's box (0 outside it, or unseen).
    #[inline]
    fn voxel(&self, x: i32, y: i32, z: i32) -> u8 {
        let v = self.lump.at(x, y, z);
        if self.unseen & 1 << material(v) != 0 { 0 } else { v }
    }

    /// The piece voxel `(x, y, z)` is in ([`EMPTY`]: none).
    #[inline]
    fn label(&self, x: i32, y: i32, z: i32) -> u16 {
        let [nx, ny, nz] = self.lump.size;
        if x < 0 || y < 0 || z < 0 || x >= nx || y >= ny || z >= nz {
            return EMPTY;
        }
        let i = ((z * nx + x) * ny + y) as usize;
        if fill(self.voxel(x, y, z)) < SOLID { EMPTY } else { self.labels[i] }
    }

    /// The net's cells along each side (one more than the voxels: a cell is named by its lowest
    /// voxel, from -1).
    fn cells(&self) -> [i32; 3] {
        self.lump.size.map(|n| n + 1)
    }

    #[inline]
    fn index(&self, c: [i32; 3]) -> u32 {
        let [cx, cy, _] = self.cells();
        (((c[2] + 1) * cx + (c[0] + 1)) * cy + (c[1] + 1)) as u32
    }

    #[inline]
    fn cell_of(&self, i: u32) -> [i32; 3] {
        let [cx, cy, _] = self.cells();
        let i = i as i32;
        [(i / cy) % cx - 1, i % cy - 1, i / (cy * cx) - 1]
    }

    /// The world voxel `(x, y, z)` of the lump's box is.
    #[inline]
    fn world(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        [self.lump.min[0] + x, self.lump.min[1] + y, self.lump.min[2] + z]
    }

    /// Where cell `c`'s vertex is (see the module docs), if any edge of it is a quad's.
    fn place(&self, c: [i32; 3]) -> Option<[f32; 3]> {
        let s = self.s;
        let (mut skin, mut skins) = ([0.0f32; 3], 0.0f32);
        let (mut inside, mut insides) = ([0.0f32; 3], 0.0f32);
        for &(axis, offset, _, _) in &EDGES {
            let p = [c[0] + offset[0], c[1] + offset[1], c[2] + offset[2]];
            let mut q = p;
            q[axis] += 1;
            let (la, lb) = (self.label(p[0], p[1], p[2]), self.label(q[0], q[1], q[2]));
            if la == lb {
                continue;
            }
            let w = self.world(p[0], p[1], p[2]);
            let mut at = w.map(|v| (v as f32 + 0.5) * s);
            if la == EMPTY || lb == EMPTY {
                let t = crossing(self.voxel(p[0], p[1], p[2]), self.voxel(q[0], q[1], q[2]), axis == 1);
                at[axis] += t * s;
                for e in 0..3 {
                    skin[e] += at[e];
                }
                skins += 1.0;
            } else {
                at[axis] += 0.5 * s;
                for e in 0..3 {
                    inside[e] += at[e];
                }
                insides += 1.0;
            }
        }
        if skins > 0.0 {
            Some(skin.map(|v| v / skins))
        } else if insides > 0.0 {
            Some(inside.map(|v| v / insides))
        } else {
            None
        }
    }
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
        for d in 0..8 {
            let v = net.voxel(c[0] + (d & 1), c[1] + ((d >> 1) & 1), c[2] + (d >> 2));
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

    /// A break's vertex at cell `c`, at `p` (its normal is the piece's: set after).
    fn broken(&self, net: &Net<'_>, c: [i32; 3], p: [f32; 3]) -> Vertex {
        let (color, mut params) = self.mixed(net, c);
        // Fresh: dug matter's shade, nothing grows on it.
        params[2] = 0.0;
        Vertex { position: p, normal: UP, color: color.map(|v| v * DUG_SHADE), occlusion: BREAK_OCCLUSION, sway: 0.0, params }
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
    let net = Net { lump, labels, unseen, s };
    let looks = Looks {
        materials: base.config.materials.iter().map(|m| (m.color, m.look.weights(m.wear))).collect(),
        base,
        look,
        rays: Rays::new(s),
    };
    let [nx, ny, nz] = lump.size;

    // Every quad, and how many each piece has.
    let mut quads: Vec<Quad> = Vec::new();
    let mut pieces = 0usize;
    for axis in 0..3 {
        let (ba, ca) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut lo = [0, 0, 0];
        lo[axis] = -1;
        for z in lo[2]..nz {
            for x in lo[0]..nx {
                for y in lo[1]..ny {
                    let p = [x, y, z];
                    let mut q = p;
                    q[axis] += 1;
                    let (lower, upper) = (net.label(x, y, z), net.label(q[0], q[1], q[2]));
                    if lower == upper {
                        continue;
                    }
                    let cell = |db: i32, dc: i32| {
                        let mut c = p;
                        c[ba] += db;
                        c[ca] += dc;
                        net.index(c)
                    };
                    quads.push(Quad { corners: [cell(-1, -1), cell(0, -1), cell(0, 0), cell(-1, 0)], lower, upper });
                    for l in [lower, upper] {
                        if l != EMPTY {
                            pieces = pieces.max(l as usize + 1);
                        }
                    }
                }
            }
        }
    }
    if quads.is_empty() {
        return out;
    }

    // Each cell of the net's vertex, once, for every piece.
    let [cx, cy, cz] = net.cells();
    let count = (cx * cy * cz) as usize;
    let mut place = vec![UNSET; count];
    let mut places: Vec<[f32; 3]> = Vec::new();
    let mut at = |i: u32| -> Option<[f32; 3]> {
        match place[i as usize] {
            UNSET => {
                let p = net.place(net.cell_of(i));
                place[i as usize] = match p {
                    Some(p) => {
                        places.push(p);
                        (places.len() - 1) as u32
                    }
                    None => UNSET - 1,
                };
                p
            }
            k if k == UNSET - 1 => None,
            k => Some(places[k as usize]),
        }
    };
    // Each quad's corners, placed (none: a quad whose cell has no vertex, which surface nets never
    // makes, is left out).
    let placed: Vec<Option<[[f32; 3]; 4]>> = quads
        .iter()
        .map(|q| {
            let p = q.corners.map(&mut at);
            Some([p[0]?, p[1]?, p[2]?, p[3]?])
        })
        .collect();
    // The skin's normals: each cell's from every skin quad round it (the whole's, whichever piece
    // draws it), facing out of the matter.
    let mut normals = vec![[0.0f32; 3]; count];
    for (q, p) in quads.iter().zip(&placed) {
        let (true, Some(p)) = (q.skin(), p) else { continue };
        let n = cross(sub(p[2], p[0]), sub(p[3], p[1]));
        let sign = if q.lower != EMPTY { 1.0 } else { -1.0 };
        for &c in &q.corners {
            for e in 0..3 {
                normals[c as usize][e] += n[e] * sign;
            }
        }
    }

    // The quads of each piece: their index, and whether it draws the quad turned round (it is
    // the upper voxel's).
    let mut by_piece: Vec<Vec<(u32, bool)>> = vec![Vec::new(); pieces];
    for (i, q) in quads.iter().enumerate() {
        if placed[i].is_none() {
            continue;
        }
        if q.lower != EMPTY {
            by_piece[q.lower as usize].push((i as u32, false));
        }
        if q.upper != EMPTY {
            by_piece[q.upper as usize].push((i as u32, true));
        }
    }

    // Each piece's mesh: a vertex per cell of the net and kind (skin, break) it uses.
    let mut skins: Vec<Option<Vertex>> = vec![None; count];
    let mut breaks: Vec<Option<Vertex>> = vec![None; count];
    let mut stamp = [vec![u32::MAX; count], vec![u32::MAX; count]];
    let mut local = [vec![0u32; count], vec![0u32; count]];
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut made: Vec<V> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for (k, list) in by_piece.iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        vertices.clear();
        indices.clear();
        for &(i, turned) in list {
            let q = &quads[i as usize];
            let Some(p) = placed[i as usize] else { continue };
            let (mut c, mut p) = (q.corners, p);
            if turned {
                c = [c[0], c[3], c[2], c[1]];
                p = [p[0], p[3], p[2], p[1]];
            }
            let kind = usize::from(!q.skin());
            let mut v = [0u32; 4];
            for (slot, (&cell, &at)) in v.iter_mut().zip(c.iter().zip(&p)) {
                let cell = cell as usize;
                if stamp[kind][cell] != k as u32 {
                    stamp[kind][cell] = k as u32;
                    local[kind][cell] = vertices.len() as u32;
                    let made = if kind == 0 {
                        *skins[cell].get_or_insert_with(|| {
                            let n = normalize_or(normals[cell], UP);
                            looks.skin(&net, net.cell_of(cell as u32), at, n)
                        })
                    } else {
                        let mut b = *breaks[cell].get_or_insert_with(|| looks.broken(&net, net.cell_of(cell as u32), at));
                        b.normal = [0.0; 3];
                        b
                    };
                    vertices.push(made);
                }
                *slot = local[kind][cell];
            }
            if kind == 1 {
                // A break is lit flat by its own faces: their normals summed at each corner.
                let n = cross(sub(p[2], p[0]), sub(p[3], p[1]));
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
