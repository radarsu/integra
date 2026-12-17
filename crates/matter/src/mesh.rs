//! Matter as drawn: a smooth surface over a brick column's voxels, in the form the land's own
//! meshes take (`integra_terrain::mesh::{Mesh, Vertex}`), so whatever draws the ground draws it.
//!
//! Presentation only: any float math is fine here, nothing feeds the simulation.
//!
//! **Where it is drawn.** Untouched ground is the land's heightfield and is drawn as one. Only a
//! **slow** brick column (one with an edited or stamped brick: [`is_slow`]) is meshed from its
//! voxels, over its whole footprint and every height its surfaces may be at; whoever draws the
//! heightfield leaves a hole there ([`slow_columns`]).
//!
//! **Surface nets.** One vertex per cell (the cube between eight voxel centres) where the cell's
//! voxels are not all solid or all empty (solid: at least half full), a quad across every edge
//! between a solid and an empty voxel. A crossing between voxels stacked one on another lies
//! where the matter's top is (a voxel fills from the bottom), so a dug floor is as smooth as its
//! fills; across columns it is interpolated. A vertex is the mean of its cell's crossings.
//!
//! **No cracks.** Every edge is drawn by exactly one mesh: the brick column holding its lower
//! voxel if that is slow, else the one holding its upper voxel. Vertices and normals are worked
//! out from voxels read through the matter around the column (an apron of [`APRON`] voxels, base
//! included), so two meshes compute a shared vertex alike. Where a slow column meets one drawn by
//! the heightfield, the vertices on that border (cells crossed by the land's own ground in the
//! fast column) are put on the heightfield's edge, at a cell middle — where the heightfield's
//! samples are too — so the two meet exactly.
//!
//! **Unseen matter** (a material that is `unseen`: what something else draws, a colossus's carved
//! body under its model) is read as empty: it is never meshed, and what is drawn meets it as it
//! meets the air.
//!
//! **Look.** Colour and material weights (`[rock, soil, grass]`, as the ground shader reads them)
//! come from the material (its `color`, and its `look` and `wear`: [`crate::Look::weights`]);
//! surfaces that face up and are within ~0.3 m of the land's original surface blend into the
//! land's own colour, weights (paving included, packed as `integra_terrain::mesh::ground_params`
//! packs them), occlusion and normal there, so an edit's rim shows no seam and untouched ground in a slow column looks as it did. Occlusion is the
//! share of a few short rays up and around the normal that leave the matter (crater floors and
//! tunnels darken).

use std::collections::BTreeSet;

use integra_math::ease::smoothstep;
use integra_math::vec::{UP, cross, length, normalize_or, sub};
use integra_terrain::Heightfield;
use integra_terrain::mesh::{GroundLook, Mesh, Vertex, ground_params};

use crate::base::floor;
use crate::state::Matter;
use crate::{BRICK, FULL, fill, material};

/// Voxels read around a brick column on every side.
pub const APRON: i32 = 11;
/// Fill from which a voxel counts as solid: the highest bit a fill has, so a voxel is solid exactly
/// when that bit is set (eight voxels are told at once).
pub(crate) const SOLID: u8 = 8;
const _: () = assert!(SOLID.is_power_of_two() && FULL < 2 * SOLID);
/// Steps an occlusion ray takes, and how long each is (voxels): it reaches `RAY × RAY_STEP`,
/// which with the cell a vertex is in stays inside the apron.
const RAY: i32 = 6;
const RAY_STEP: f32 = 1.5;
/// How much darker freshly dug matter is (broken, damp, its fines fallen in), fully from
/// [`DUG_DEPTH`] metres under the land's original surface.
pub(crate) const DUG_SHADE: f32 = 0.55;
pub(crate) const DUG_DEPTH: [f32; 2] = [0.3, 1.2];

/// Whether brick column `(bx, bz)` is drawn from its voxels (something in it was dug, filled or
/// stamped).
pub fn is_slow(matter: &Matter, bx: i32, bz: i32) -> bool {
    matter.base().is_stamped(bx, bz) || !matter.edited_column(bx, bz).is_empty()
}

/// Every brick column drawn from its voxels.
pub fn slow_columns(matter: &Matter) -> BTreeSet<[i32; 2]> {
    let mut out: BTreeSet<[i32; 2]> = matter.edited().map(|(c, _)| [c[0], c[2]]).collect();
    out.extend(matter.base().stamped_columns());
    out
}

/// The voxels around one brick column, read once.
struct Window {
    /// World voxel coordinates of the window's first voxel.
    x0: i32,
    z0: i32,
    y0: i32,
    w: i32,
    h: i32,
    voxels: Vec<u8>,
    /// The highest voxel (world `y`) anything solid in the window is at.
    top: i32,
    /// Whether each brick column the window covers (3×3 around the meshed one) is slow.
    slow: [[bool; 3]; 3],
    bx: i32,
    bz: i32,
}

// The apron reaches into the next brick column round, no further.
const _: () = assert!(APRON <= BRICK);

impl Window {
    /// Brick column `(bx, bz)`'s voxels and its apron's, heights `jlo - APRON ..= jhi + APRON`, read
    /// through the matter (edits, stamps, base).
    fn read(matter: &Matter, bx: i32, bz: i32, jlo: i32, jhi: i32, slow: [[bool; 3]; 3]) -> Window {
        let base = matter.base();
        let w = BRICK + 2 * APRON;
        let (x0, z0, y0) = (bx * BRICK - APRON, bz * BRICK - APRON, jlo - APRON);
        let h = jhi - jlo + 1 + 2 * APRON;
        // The edited and stamped bricks of each brick column the window covers, looked up once.
        let bricks: [[_; 3]; 3] = std::array::from_fn(|dx| {
            std::array::from_fn(|dz| {
                let (cx, cz) = (bx + dx as i32 - 1, bz + dz as i32 - 1);
                (matter.edited_column(cx, cz), base.stamped(cx, cz))
            })
        });
        let mut voxels = vec![0u8; (w * w * h) as usize];
        // Materials drawn as nothing, by bit.
        let unseen = base.config.materials.iter().enumerate().fold(0u32, |m, (i, k)| if k.unseen { m | 1 << i } else { m });
        // The highest solid voxel yet, as a height in the window (-1: none).
        let mut top = -1i32;
        for (lx, row) in voxels.chunks_exact_mut((w * h) as usize).enumerate() {
            let i = x0 + lx as i32;
            for (lz, out) in row.chunks_exact_mut(h as usize).enumerate() {
                let k = z0 + lz as i32;
                let (edited, stamped) =
                    bricks[(i.div_euclid(BRICK) - bx + 1) as usize][(k.div_euclid(BRICK) - bz + 1) as usize];
                matter.column_in(i, k, edited, stamped).voxels(y0, out);
                if unseen != 0 {
                    for v in out.iter_mut().filter(|v| unseen & 1 << material(**v) != 0) {
                        *v = 0;
                    }
                }
                let over = (top + 1) as usize;
                if let Some(at) = out[over..].iter().rposition(|&v| fill(v) >= SOLID) {
                    top = (over + at) as i32;
                }
            }
        }
        Window { x0, z0, y0, w, h, voxels, top: y0 + top, slow, bx, bz }
    }

    #[inline]
    fn voxel(&self, x: i32, y: i32, z: i32) -> u8 {
        let (lx, ly, lz) = (x - self.x0, y - self.y0, z - self.z0);
        if ly < 0 {
            return FULL;
        }
        if ly >= self.h {
            return 0;
        }
        let (lx, lz) = (lx.clamp(0, self.w - 1), lz.clamp(0, self.w - 1));
        self.voxels[((lx * self.w + lz) * self.h + ly) as usize]
    }

    #[inline]
    fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        fill(self.voxel(x, y, z)) >= SOLID
    }

    /// Where voxel `(x, y, z)`, inside the window, is in `voxels`.
    #[inline]
    fn at(&self, x: i32, y: i32, z: i32) -> usize {
        ((x - self.x0) * self.w + (z - self.z0)) as usize * self.h as usize + (y - self.y0) as usize
    }

    /// The voxels at cell `c`'s corners, numbered `x + 2y + 4z` (each 0 or 1 over the cell's
    /// lowest voxel); the cell is inside the window.
    #[inline]
    fn corners(&self, c: [i32; 3]) -> [u8; 8] {
        let at = self.at(c[0], c[1], c[2]);
        let (x, z) = ((self.w * self.h) as usize, self.h as usize);
        [0, x, 1, x + 1, z, x + z, 1 + z, x + 1 + z].map(|d| self.voxels[at + d])
    }

    /// Whether voxel column `(x, z)` is in a brick column drawn by the heightfield.
    #[inline]
    fn fast(&self, x: i32, z: i32) -> bool {
        let dx = (x.div_euclid(BRICK) - self.bx + 1).clamp(0, 2) as usize;
        let dz = (z.div_euclid(BRICK) - self.bz + 1).clamp(0, 2) as usize;
        !self.slow[dx][dz]
    }
}

/// Where along an edge from voxel `a` to the next voxel `b` (stacked on it when `vertical`) the
/// surface crosses, as a share of the way between their middles.
#[inline]
pub(crate) fn crossing(a: u8, b: u8, vertical: bool) -> f32 {
    let (fa, fb) = (fill(a) as f32 / FULL as f32, fill(b) as f32 / FULL as f32);
    if vertical {
        // Matter fills a voxel from the bottom: the crossing is at the top of what is solid.
        if fill(a) >= SOLID {
            // Solid below: its top, or the top of what lies in the voxel above if it is full.
            let top = if fill(a) == FULL { 1.0 + fb } else { fa };
            return (top - 0.5).clamp(0.0, 1.0);
        }
        // Solid above an air gap: the upper voxel's bottom.
        return 0.5;
    }
    ((fa - 0.5) / (fa - fb)).clamp(0.0, 1.0)
}

/// The mesh of brick column `(bx, bz)`'s matter: nothing for a column the heightfield draws. With
/// `look`, rims and untouched ground blend into the land's look (see the module docs).
pub fn column(matter: &Matter, bx: i32, bz: i32, look: Option<&GroundLook>) -> Mesh {
    if !is_slow(matter, bx, bz) {
        return Mesh::default();
    }
    let base = matter.base();
    let s = base.voxel_size();
    let heights = base.ground();

    // Heights to mesh: the ground's surface under every voxel column cells reach, and every slow
    // brick in and around the column.
    let mut slow = [[false; 3]; 3];
    let (mut jlo, mut jhi) = (i32::MAX, i32::MIN);
    for dx in -1..=1 {
        for dz in -1..=1 {
            let (cx, cz) = (bx + dx, bz + dz);
            slow[(dx + 1) as usize][(dz + 1) as usize] = is_slow(matter, cx, cz);
            for list in [matter.edited_column(cx, cz), base.stamped(cx, cz)] {
                for (by, _) in list {
                    jlo = jlo.min(by * BRICK - 1);
                    jhi = jhi.max(by * BRICK + BRICK - 1);
                }
            }
        }
    }
    for i in -2..=BRICK + 1 {
        for k in -2..=BRICK + 1 {
            let c = base.column(bx * BRICK + i, bz * BRICK + k);
            let top = base.ground_top(&c);
            jlo = jlo.min(top - 2);
            jhi = jhi.max(top + 2);
        }
    }
    let extent = base.extent;
    jlo = jlo.max(extent.min[1]);
    jhi = jhi.min(extent.max[1] - 1);

    let win = Window::read(matter, bx, bz, jlo, jhi, slow);

    // The edges this mesh draws, as quads of cells (a cell is named by its lowest voxel). Every
    // edge's voxels are inside the window: its lower one at most a voxel out of the column.
    let (gx, gz) = (bx * BRICK, bz * BRICK);
    let strides = [(win.w * win.h) as usize, 1, win.h as usize];
    let solid = |at: usize| fill(win.voxels[at]) >= SOLID;
    // Eight voxels at once: none of them differs from the next along the axis in being solid.
    let word = |at: usize| u64::from_le_bytes(win.voxels[at..at + 8].try_into().expect("eight voxels"));
    let same = |at: usize, next: usize| (word(at) ^ word(next)) & u64::from_le_bytes([SOLID; 8]) == 0;
    let mut quads: Vec<[[i32; 3]; 4]> = Vec::new();
    for (axis, &stride) in strides.iter().enumerate() {
        let (ilo, klo) = match axis {
            0 if win.fast(gx - 1, gz) => (-1, 0),
            2 if win.fast(gx, gz - 1) => (0, -1),
            _ => (0, 0),
        };
        let (ihi, khi) = (BRICK, BRICK);
        let (ba, ca) = ((axis + 1) % 3, (axis + 2) % 3);
        for i in ilo..ihi {
            for k in klo..khi {
                let first = win.at(gx + i, jlo, gz + k);
                let mut j = jlo;
                while j <= jhi {
                    let at = first + (j - jlo) as usize;
                    if j + 8 <= jhi + 1 && same(at, at + stride) {
                        j += 8;
                        continue;
                    }
                    let (a, b) = (solid(at), solid(at + stride));
                    if a != b {
                        let p = [gx + i, j, gz + k];
                        let cell = |db: i32, dc: i32| {
                            let mut c = p;
                            c[ba] += db;
                            c[ca] += dc;
                            c
                        };
                        let quad = [cell(-1, -1), cell(0, -1), cell(0, 0), cell(-1, 0)];
                        quads.push(if a { quad } else { [quad[0], quad[3], quad[2], quad[1]] });
                    }
                    j += 1;
                }
            }
        }
    }
    if quads.is_empty() {
        return Mesh::default();
    }

    let mut surface = Surface {
        win: &win,
        s,
        heights,
        look,
        materials: base.config.materials.iter().map(|m| (m.color, m.look.weights(m.wear))).collect(),
        rays: Rays::new(s),
        cells: Cells::around(gx, gz, jlo, jhi),
        // A vertex about every quad, two triangles each.
        mesh: Mesh {
            vertices: Vec::with_capacity(quads.len()),
            indices: Vec::with_capacity(quads.len() * 6),
            ..Mesh::default()
        },
    };
    for quad in quads {
        let mut v = [0u32; 4];
        let mut ok = true;
        for (slot, c) in v.iter_mut().zip(quad) {
            match surface.vertex(c) {
                Some(id) => *slot = id,
                None => ok = false,
            }
        }
        if !ok {
            continue;
        }
        let mesh = &mut surface.mesh;
        let p = v.map(|i| mesh.vertices[i as usize].position);
        // Along the shorter diagonal.
        if length(sub(p[2], p[0])) <= length(sub(p[3], p[1])) {
            push_triangle(mesh, [v[0], v[1], v[2]]);
            push_triangle(mesh, [v[0], v[2], v[3]]);
        } else {
            push_triangle(mesh, [v[0], v[1], v[3]]);
            push_triangle(mesh, [v[1], v[2], v[3]]);
        }
    }
    let mut mesh = surface.mesh;
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for v in &mesh.vertices {
        for a in 0..3 {
            lo[a] = lo[a].min(v.position[a]);
            hi[a] = hi[a].max(v.position[a]);
        }
    }
    mesh.bounds = (lo, hi);
    mesh
}

/// No cell, in [`Cells`].
const UNSET: u32 = u32::MAX;
/// A cell the surface does not pass through, in [`Cells::place`].
const NOWHERE: u32 = u32::MAX - 1;

/// Per cell of the box around a column that its quads' cells and their neighbours are in: where
/// its vertex is (worked out when first asked) and which vertex of the mesh it is.
struct Cells {
    min: [i32; 3],
    /// Cells along x (and z), along y.
    across: i32,
    tall: i32,
    /// Where its vertex is: an index into `places`, [`NOWHERE`] or [`UNSET`].
    place: Vec<u32>,
    places: Vec<[f32; 3]>,
    /// A vertex of the mesh, or [`UNSET`].
    vertex: Vec<u32>,
    /// How far each of [`RINGS`]' cells is from a cell's own slot.
    rings: [[isize; 4]; 12],
}

impl Cells {
    /// Quads' cells are at most a voxel out of brick column `(gx, gz)` (in voxels) and a voxel under
    /// `jlo`, their neighbours a voxel further; one more all round.
    fn around(gx: i32, gz: i32, jlo: i32, jhi: i32) -> Cells {
        const MARGIN: i32 = 3;
        let (across, tall) = (BRICK + 2 * MARGIN, jhi - jlo + 1 + 2 * MARGIN);
        let n = (across * across * tall) as usize;
        let rings = RINGS.map(|ring| ring.map(|d| ((d[0] * across + d[2]) * tall + d[1]) as isize));
        Cells {
            min: [gx - MARGIN, jlo - MARGIN, gz - MARGIN],
            across,
            tall,
            place: vec![UNSET; n],
            places: Vec::new(),
            vertex: vec![UNSET; n],
            rings,
        }
    }

    /// Where cell `c` is in the lists.
    #[inline]
    fn slot(&self, c: [i32; 3]) -> usize {
        let (x, y, z) = (c[0] - self.min[0], c[1] - self.min[1], c[2] - self.min[2]);
        assert!(
            (0..self.across).contains(&x) && (0..self.tall).contains(&y) && (0..self.across).contains(&z),
            "cell {c:?} outside the box around its column"
        );
        ((x * self.across + z) * self.tall + y) as usize
    }
}

/// One column's surface as it is built: its window of voxels, its cells and its mesh.
struct Surface<'a> {
    win: &'a Window,
    s: f32,
    heights: &'a Heightfield,
    look: Option<&'a GroundLook>,
    /// Each material's colour and weights.
    materials: Vec<([f32; 3], [f32; 3])>,
    rays: Rays,
    cells: Cells,
    mesh: Mesh,
}

impl Surface<'_> {
    /// Where cell `c` (at `slot`)'s vertex is ([`cell_vertex`]), once.
    fn place(&mut self, slot: usize, c: [i32; 3]) -> Option<[f32; 3]> {
        match self.cells.place[slot] {
            UNSET => {
                let p = cell_vertex(self.win, c, self.s, self.heights);
                self.cells.place[slot] = match p {
                    Some(p) => {
                        self.cells.places.push(p);
                        (self.cells.places.len() - 1) as u32
                    }
                    None => NOWHERE,
                };
                p
            }
            NOWHERE => None,
            i => Some(self.cells.places[i as usize]),
        }
    }

    /// Cell `c`'s vertex in the mesh, made when first asked for; `None` if the surface does not
    /// pass through it.
    fn vertex(&mut self, c: [i32; 3]) -> Option<u32> {
        let slot = self.cells.slot(c);
        if self.cells.vertex[slot] != UNSET {
            return Some(self.cells.vertex[slot]);
        }
        let p = self.place(slot, c)?;
        let (win, s) = (self.win, self.s);
        let corners = win.corners(c);
        // Normals: each vertex's from the quads around its cell (whoever draws them), so a
        // vertex two meshes share is lit alike.
        let mut normal = [0.0f32; 3];
        for (e, &(_, _, lower, upper)) in EDGES.iter().enumerate() {
            let (a, b) = (fill(corners[lower]) >= SOLID, fill(corners[upper]) >= SOLID);
            if a == b {
                continue;
            }
            let ring: [_; 4] = std::array::from_fn(|r| {
                let d = RINGS[e][r];
                let q = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
                let at = slot.wrapping_add_signed(self.cells.rings[e][r]);
                debug_assert_eq!(at, self.cells.slot(q));
                self.place(at, q)
            });
            let [Some(r0), Some(r1), Some(r2), Some(r3)] = ring else { continue };
            let n = cross(sub(r2, r0), sub(r3, r1));
            let sign = if a { 1.0 } else { -1.0 };
            for e in 0..3 {
                normal[e] += n[e] * sign;
            }
        }
        let mut n = normalize_or(normal, UP);
        // What it is made of: its cell's voxels mixed by how full they are (so where two
        // materials meet, at a wall's foot, the colour changes evenly instead of voxel by voxel).
        let (mut color, mut params, mut weight) = ([0.0f32; 3], [0.0f32; 3], 0.0f32);
        for v in corners {
            let w = fill(v) as f32;
            let (mc, mp) = self.materials.get(material(v) as usize).copied().unwrap_or(([0.3; 3], [0.0; 3]));
            for e in 0..3 {
                color[e] += mc[e] * w;
                params[e] += mp[e] * w;
            }
            weight += w;
        }
        let weight = weight.max(1.0);
        color = color.map(|v| v / weight);
        params = params.map(|v| v / weight);
        let mut occlusion = openness(|x, y, z| win.solid(x, y, z), win.top, &self.rays, p, n, s);
        let land = self.heights.height_at(p[0], p[2]);
        let dug = smoothstep(DUG_DEPTH[0], DUG_DEPTH[1], land - p[1]);
        color = color.map(|c| c * (1.0 - (1.0 - DUG_SHADE) * dug));
        if let Some(look) = self.look {
            let near = 1.0 - smoothstep(0.15, 0.3, (p[1] - land).abs());
            // How much it is open ground: the share of its cell's four voxel columns with nothing
            // just above (half along a wall's foot all the way round, where normals alternate
            // with the voxels' steps), and not facing down.
            let open = (0..4).filter(|d| !win.solid(c[0] + (d & 1), c[1] + 2, c[2] + (d >> 1))).count() as f32 / 4.0;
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
        self.mesh.vertices.push(Vertex { position: p, normal: n, color, occlusion, sway: 0.0, params });
        let v = (self.mesh.vertices.len() - 1) as u32;
        self.cells.vertex[slot] = v;
        Some(v)
    }
}

/// A triangle, unless two of its corners were put in the same place (on the heightfield's edge).
fn push_triangle(mesh: &mut Mesh, t: [u32; 3]) {
    let p = t.map(|i| mesh.vertices[i as usize].position);
    if p[0] == p[1] || p[1] == p[2] || p[0] == p[2] {
        return;
    }
    mesh.indices.extend_from_slice(&t);
}

/// The twelve edges of a cell, in the order its crossings are summed: `(axis, lower voxel's
/// offset from the cell's lowest, lower and upper voxel as corners of [`Window::corners`])`.
pub(crate) const EDGES: [(usize, [i32; 3], usize, usize); 12] = {
    let mut out = [(0, [0; 3], 0, 0); 12];
    let mut axis = 0;
    while axis < 3 {
        let (ba, ca) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut d = 0;
        while d < 4 {
            let mut p = [0i32; 3];
            p[ba] += d & 1;
            p[ca] += d >> 1;
            let mut q = p;
            q[axis] += 1;
            let (lower, upper) = (p[0] + 2 * p[1] + 4 * p[2], q[0] + 2 * q[1] + 4 * q[2]);
            out[axis * 4 + d as usize] = (axis, p, lower as usize, upper as usize);
            d += 1;
        }
        axis += 1;
    }
    out
};

/// The cells around each of [`EDGES`] (whose quad it is), as offsets from the cell's: in the
/// quad's order, wound as when its lower voxel is solid.
const RINGS: [[[i32; 3]; 4]; 12] = {
    let mut out = [[[0; 3]; 4]; 12];
    let mut e = 0;
    while e < 12 {
        let (axis, p, _, _) = EDGES[e];
        let (ba, ca) = ((axis + 1) % 3, (axis + 2) % 3);
        let around = [(-1, -1), (0, -1), (0, 0), (-1, 0)];
        let mut r = 0;
        while r < 4 {
            let mut q = p;
            q[ba] += around[r].0;
            q[ca] += around[r].1;
            out[e][r] = q;
            r += 1;
        }
        e += 1;
    }
    out
};

/// Where cell `c`'s vertex is, if the surface passes through it.
fn cell_vertex(win: &Window, c: [i32; 3], s: f32, heights: &Heightfield) -> Option<[f32; 3]> {
    let corners = win.corners(c);
    let mut sum = [0.0f32; 3];
    let mut count = 0.0;
    // Whether the land's own ground, in a column the heightfield draws, crosses this cell.
    let mut on_land = false;
    for &(axis, offset, lower, upper) in &EDGES {
        let (a, b) = (corners[lower], corners[upper]);
        if (fill(a) >= SOLID) == (fill(b) >= SOLID) {
            continue;
        }
        let p = [c[0] + offset[0], c[1] + offset[1], c[2] + offset[2]];
        let mut q = p;
        q[axis] += 1;
        if win.fast(p[0], p[2]) && win.fast(q[0], q[2]) {
            on_land = true;
        }
        let t = crossing(a, b, axis == 1);
        let mut at = [(p[0] as f32 + 0.5) * s, (p[1] as f32 + 0.5) * s, (p[2] as f32 + 0.5) * s];
        at[axis] += t * s;
        for e in 0..3 {
            sum[e] += at[e];
        }
        count += 1.0;
    }
    if count == 0.0 {
        return None;
    }
    if on_land {
        // On the border with the heightfield: onto its edge, at the cell's middle.
        let (x, z) = ((c[0] + 1) as f32 * s, (c[2] + 1) as f32 * s);
        return Some([x, heights.height_at(x, z), z]);
    }
    Some(sum.map(|v| v / count))
}

/// Rays around a point in [`openness`]: straight up, and [`Rays::AROUND`] at each of two
/// elevations. Every one rises.
pub(crate) struct Rays {
    /// Direction and weight (how much sky light comes from there).
    rays: [([f32; 3], f32); Rays::COUNT],
    /// Where each step of each ray is from its start.
    steps: [[[f32; 3]; RAY as usize]; Rays::COUNT],
    /// The weights' sum.
    total: f32,
}

impl Rays {
    const AROUND: usize = 8;
    const COUNT: usize = 1 + 2 * Rays::AROUND;

    /// For voxels `s` big.
    pub(crate) fn new(s: f32) -> Rays {
        // (elevation's sine, weight): low rays see walls, high rays the sky over a pit.
        const RINGS: [(f32, f32); 2] = [(0.5, 1.0), (0.87, 1.4)];
        let mut rays = [([0.0, 1.0, 0.0], 2.0); Rays::COUNT];
        for (ring, (sin, weight)) in RINGS.into_iter().enumerate() {
            let cos = (1.0 - sin * sin).sqrt();
            for r in 0..Rays::AROUND {
                let a = (r as f32 + 0.5) / Rays::AROUND as f32 * std::f32::consts::TAU;
                rays[1 + ring * Rays::AROUND + r] = ([a.cos() * cos, sin, a.sin() * cos], weight);
            }
        }
        let mut total = 0.0;
        for (_, weight) in rays {
            total += weight;
        }
        let steps = rays.map(|(dir, _)| {
            std::array::from_fn(|n| {
                let t = (n + 1) as f32 * RAY_STEP * s;
                dir.map(|d| d * t)
            })
        });
        Rays { rays, steps, total }
    }
}

/// How much of the sky a point sees past the matter around it, 0..1: rays straight up and around
/// it at two elevations, each counting for how far it gets before it meets matter (so the shade
/// fades in smoothly towards a wall), weighted by how much sky light comes from there. `solid`
/// reads the matter by voxel; nothing is solid over voxel height `top`.
pub(crate) fn openness(
    solid: impl Fn(i32, i32, i32) -> bool,
    top: i32,
    rays: &Rays,
    p: [f32; 3],
    n: [f32; 3],
    s: f32,
) -> f32 {
    let start = [p[0] + n[0] * s * 0.6, p[1] + n[1] * s * 0.6, p[2] + n[2] * s * 0.6];
    let mut open = 0.0;
    for (&(dir, weight), steps) in rays.rays.iter().zip(&rays.steps) {
        // Rays into the surface see nothing.
        if dir[0] * n[0] + dir[1] * n[1] + dir[2] * n[2] <= -0.2 {
            continue;
        }
        let mut reach = 1.0;
        for (step, d) in steps.iter().enumerate() {
            let q = [start[0] + d[0], start[1] + d[1], start[2] + d[2]];
            let y = floor(q[1] / s);
            // Over everything solid in the window: so is the rest of the ray, rising.
            if y > top {
                break;
            }
            if solid(floor(q[0] / s), y, floor(q[2] / s)) {
                reach = step as f32 / RAY as f32;
                break;
            }
        }
        open += weight * reach;
    }
    0.25 + 0.75 * open / rays.total
}

#[cfg(test)]
mod tests;
