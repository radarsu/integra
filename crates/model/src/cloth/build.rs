//! Cloth at bake: panels of particles from the recipe's pieces, their constraints, their pins'
//! skinning (from the body under them), colliders (derived from the skeleton and the body, and
//! the recipe's gear) with the sides of thin ones each particle keeps to, and the render vertices
//! (two sides) that join the model's mesh.

use std::collections::HashMap;

use integra_math::vec;

use super::{
    BODY_SLOTS, CLOTH, Cloth, Collider, ColliderShape, Constraint, MAX_BODY_COLLIDERS, MAX_COLLIDERS, MAX_PARTICLES,
    NONE, Panel, Particle, Piece, PieceInfo, SLOTS,
};
use crate::bake::{NO_DECAL, Vertex};
use crate::math::{Quat, V3};
use crate::recipe::{Model, Part, Shape, Skeleton};

/// Body surface this close to gear (metres) is the gear's: it does not size the body capsules.
const GEAR_SURFACE: f32 = 0.012;

/// Cloth for a model, before it joins the mesh.
pub(crate) struct Built {
    /// Everything but `first_vertex`, `first_index` and `render` (set by [`finish`]).
    pub cloth: Cloth,
    /// Render vertices (flag [`CLOTH`]; their `centre` temporarily tags their particle, see
    /// [`finish`]).
    pub vertices: Vec<Vertex>,
    /// Triangles, indices into [`Built::vertices`].
    pub indices: Vec<u32>,
    pub warnings: Vec<String>,
}

/// One piece's grid: rows of `columns` particles from `start`, `closed` around.
struct Grid {
    start: u32,
    columns: usize,
    closed: bool,
}

impl Grid {
    fn at(&self, i: usize, j: usize) -> u32 {
        let j = if self.closed { j % self.columns } else { j };
        self.start + (i * self.columns + j) as u32
    }
}

/// Build the cloth of `model` over `body` (the baked surface so far: parts and imported meshes,
/// no hair).
pub(crate) fn build(model: &Model, body: &[Vertex]) -> Built {
    let mut cloth = Cloth::default();
    let mut warnings = Vec::new();
    let mut rest_normals: Vec<V3> = Vec::new();
    let mut materials = Vec::new();
    let mut grids = Vec::new();
    let skin = SkinLookup::new(body);
    for piece in &model.cloth {
        let (points, rows, columns, closed, distances) = panel_points(piece);
        if cloth.particles.len() + points.len() > MAX_PARTICLES {
            warnings.push(format!(
                "cloth `{}`: over {MAX_PARTICLES} particles in all; dropped (raise its `spacing`)",
                piece.name
            ));
            continue;
        }
        let start = cloth.particles.len() as u32;
        let grid = Grid { start, columns, closed };
        // Pins: the rows within `pin` of the attached edge (the first row at least).
        let pinned_rows = distances.iter().take_while(|&&d| d <= piece.pin.max(1e-4)).count().max(1);
        let pin_distance = distances[pinned_rows - 1];
        let (du, dv) = (spacing_around(&points, &grid), (distances[rows - 1] / (rows - 1).max(1) as f32).max(1e-3));
        let inv_mass = 1.0 / (piece.params.mass * du * dv).max(1e-6);
        for i in 0..rows {
            for j in 0..columns {
                let p = points[i * columns + j];
                let (joints, weights, centre) = skin.at(&model.skeleton, piece.bone, p);
                let pinned = i < pinned_rows;
                let (frame, frame_sign) =
                    if j + 1 < columns || closed { (grid.at(i, j + 1), 1.0) } else { (grid.at(i, j - 1), -1.0) };
                let anchor_row = i.min(pinned_rows - 1);
                let mut anchor_length = 0.0;
                for k in anchor_row..i {
                    anchor_length += (points[(k + 1) * columns + j] - points[k * columns + j]).length();
                }
                cloth.particles.push(Particle {
                    anchor: grid.at(anchor_row, j),
                    anchor_length,
                    rest: p,
                    joints,
                    weights,
                    centre,
                    inv_mass: if pinned { 0.0 } else { inv_mass },
                    reach: piece.params.reach * (distances[i] - pin_distance).max(0.0),
                    frame,
                    frame_sign,
                    piece: cloth.pieces.len() as u16,
                    colliders: [NONE; SLOTS],
                    sides: 0,
                });
            }
        }
        // Constraints, row by row from the pins outwards (Gauss-Seidel carries corrections down).
        let p = &piece.params;
        let add = |cloth: &mut Cloth, a: u32, b: u32, stiffness: f32| {
            let (pa, pb) = (&cloth.particles[a as usize], &cloth.particles[b as usize]);
            if (pa.inv_mass == 0.0 && pb.inv_mass == 0.0) || stiffness <= 0.0 {
                return;
            }
            let rest = (pa.rest - pb.rest).length();
            cloth.constraints.push(Constraint { a, b, rest, stiffness });
        };
        let wrap = if closed { columns } else { columns - 1 };
        for i in 0..rows {
            for j in 0..wrap {
                add(&mut cloth, grid.at(i, j), grid.at(i, j + 1), p.stiffness);
            }
            if i > 0 {
                for j in 0..columns {
                    add(&mut cloth, grid.at(i - 1, j), grid.at(i, j), p.stiffness);
                }
                for j in 0..wrap {
                    add(&mut cloth, grid.at(i - 1, j), grid.at(i, j + 1), p.shear);
                    add(&mut cloth, grid.at(i - 1, j + 1), grid.at(i, j), p.shear);
                }
            }
            let skip = if closed { columns } else { columns.saturating_sub(2) };
            if columns >= 3 {
                for j in 0..skip {
                    add(&mut cloth, grid.at(i, j), grid.at(i, j + 2), p.bend);
                }
            }
            if i > 1 {
                for j in 0..columns {
                    add(&mut cloth, grid.at(i - 2, j), grid.at(i, j), p.bend);
                }
            }
        }
        // Triangles, wound outwards (away from a tube's axis, towards a strip's facing).
        let first = cloth.triangles.len();
        for i in 0..rows - 1 {
            for j in 0..wrap {
                let (a, b, c, d) = (grid.at(i, j), grid.at(i, j + 1), grid.at(i + 1, j + 1), grid.at(i + 1, j));
                cloth.triangles.push([a, b, c]);
                cloth.triangles.push([a, c, d]);
            }
        }
        let outward = |t: &[u32; 3]| {
            let q = t.map(|k| cloth.particles[k as usize].rest);
            let n = (q[1] - q[0]).cross(q[2] - q[0]);
            let centre = (q[0] + q[1] + q[2]) / 3.0;
            let out = match &piece.panel {
                Panel::Tube { a, b, .. } => {
                    let axis = (*b - *a).normalize();
                    let rel = centre - *a;
                    rel - axis * rel.dot(axis)
                }
                Panel::Strip { facing, .. } => *facing,
            };
            n.dot(out)
        };
        let score: f32 = cloth.triangles[first..].iter().map(|t| outward(t).signum()).sum();
        if score < 0.0 {
            for t in &mut cloth.triangles[first..] {
                t.swap(1, 2);
            }
        }
        cloth.pieces.push(PieceInfo {
            name: piece.name.clone(),
            start,
            end: cloth.particles.len() as u32,
            params: piece.params,
        });
        materials.push(piece.material);
        grids.push((grid, rows));
    }
    cloth.prepare_normals();
    rest_normals.resize(cloth.particles.len(), V3::ZERO);
    let positions: Vec<V3> = cloth.particles.iter().map(|p| p.rest).collect();
    vec::vertex_normals(
        bytemuck::cast_slice(&positions),
        &cloth.triangles,
        bytemuck::cast_slice_mut(&mut rest_normals),
    );

    // Colliders: gear (the recipe's parts flagged `collider`), and capsules derived from the
    // body around it (the gear's own surface left out).
    let mut gear = gear(model);
    let near_gear = |v: &Vertex| {
        let p = V3::from(v.position);
        gear.iter().any(|(c, _)| c.shape.distance(p) < GEAR_SURFACE)
    };
    cloth.colliders = colliders(&model.skeleton, body, |v| gear.is_empty() || !near_gear(v));
    let room = MAX_COLLIDERS - cloth.colliders.len();
    if gear.len() > room {
        let dropped: Vec<_> = gear.drain(room..).map(|(_, name)| name).collect();
        warnings.push(format!("over {MAX_COLLIDERS} colliders: parts `{}` do not collide", dropped.join("`, `")));
    }
    let first_gear = cloth.colliders.len();
    cloth.colliders.extend(gear.iter().map(|(c, _)| *c));
    let sides = thin_sides(&cloth, &grids, &gear, &mut warnings);

    // The few colliders each particle can meet as the body moves under it. Body capsules: those
    // within its reach (at most a quarter metre: a limb swinging further through it is rare),
    // but none it starts inside of (the author's rest shape wins over a rough capsule). Gear
    // after them (resolved last, so it wins): within its reach and a little more (gear rides
    // another bone than the cloth, often), and thin boxes whichever side of them it is on; a
    // particle starting inside solid gear ignores it (a recipe error, reported).
    let (n, pieces) = (cloth.particles.len(), cloth.pieces.len());
    let mut inside = vec![0usize; gear.len() * pieces];
    for (i, p) in cloth.particles.iter_mut().enumerate() {
        if p.inv_mass == 0.0 {
            continue;
        }
        let thickness = cloth.pieces[p.piece as usize].params.thickness;
        let mut near: Vec<(f32, usize)> = cloth.colliders[..first_gear]
            .iter()
            .enumerate()
            .map(|(k, c)| (c.shape.distance(p.rest), k))
            .filter(|&(d, _)| d >= thickness * 0.5 && d < p.reach.min(0.25) + 0.06)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(BODY_SLOTS);
        let body = near.len();
        for (k, c) in cloth.colliders.iter().enumerate().skip(first_gear) {
            let d = c.shape.distance(p.rest);
            if !c.shape.thin() && d < thickness * 0.5 {
                inside[(k - first_gear) * pieces + p.piece as usize] += 1;
            } else if d.abs() < p.reach.min(0.3) + 0.12 {
                near.push((d.abs(), k));
            }
        }
        near[body..].sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(SLOTS);
        for (slot, &(_, k)) in near.iter().enumerate() {
            p.colliders[slot] = k as u8;
            if k >= first_gear && sides[(k - first_gear) * n + i] {
                p.sides |= 1 << slot;
            }
        }
    }
    for (k, (_, name)) in gear.iter().enumerate() {
        for (piece, &n) in cloth.pieces.iter().zip(&inside[k * pieces..]) {
            if n > 0 {
                warnings.push(format!(
                    "cloth `{}`: {n} particles start inside collider `{name}` and pass through it",
                    piece.name
                ));
            }
        }
    }

    // Render vertices: an outer side over each particle and an inner side behind it.
    let n = cloth.particles.len() as u32;
    let mut vertices = Vec::with_capacity(n as usize * 2);
    for inner in [false, true] {
        for (k, p) in cloth.particles.iter().enumerate() {
            let material = materials[p.piece as usize];
            let half = cloth.pieces[p.piece as usize].params.thickness * 0.5;
            let normal = if inner { -rest_normals[k] } else { rest_normals[k] };
            let position = p.rest + normal * half;
            let decal = if inner { None } else { crate::bake::decal_at(model, position, normal, material) };
            let (d, decal_uv, decal_fade) = decal.unwrap_or((NO_DECAL, [0.0; 2], 0.0));
            vertices.push(Vertex {
                position: position.to_array(),
                normal: normal.to_array(),
                tangent: [0.0; 4],
                uv: [0.0; 2],
                joints: p.joints,
                weights: p.weights,
                decal_uv,
                decal_fade,
                material: material as u32 | (d as u32) << 8 | CLOTH,
                centre: [k as f32, inner as u32 as f32, TAG],
            });
        }
    }
    let mut indices = Vec::with_capacity(cloth.triangles.len() * 6);
    for t in &cloth.triangles {
        indices.extend_from_slice(t);
    }
    for t in &cloth.triangles {
        indices.extend_from_slice(&[t[0] + n, t[2] + n, t[1] + n]);
    }
    Built { cloth, vertices, indices, warnings }
}

/// Marks a cloth vertex's `centre` as holding its particle (x) and side (y) until [`finish`].
const TAG: f32 = -12345.0;

/// After the model's textures are made (which may split, copy and reorder vertices): move the
/// cloth vertices and triangles to the end, record which particle each vertex shows, express
/// its tangent in the particle's frame and give it its particle's centre of rotation.
pub(crate) fn finish(cloth: &mut Cloth, vertices: &mut Vec<Vertex>, indices: &mut Vec<u32>) {
    let is_cloth = |v: &Vertex| v.material & CLOTH != 0 && v.centre[2] == TAG;
    let mut remap = vec![0u32; vertices.len()];
    let mut ordered = Vec::with_capacity(vertices.len());
    for pass in [false, true] {
        for (i, v) in vertices.iter().enumerate() {
            if is_cloth(v) == pass {
                remap[i] = ordered.len() as u32;
                ordered.push(*v);
            }
        }
    }
    let first_vertex = vertices.len() - vertices.iter().filter(|v| is_cloth(v)).count();
    *vertices = ordered;
    indices.iter_mut().for_each(|i| *i = remap[*i as usize]);
    let mut body = Vec::with_capacity(indices.len());
    let mut cloth_tris = Vec::new();
    for t in indices.chunks(3) {
        if t[0] as usize >= first_vertex { cloth_tris.extend_from_slice(t) } else { body.extend_from_slice(t) }
    }
    cloth.first_index = body.len() as u32;
    body.extend(cloth_tris);
    *indices = body;
    cloth.first_vertex = first_vertex as u32;

    let positions: Vec<V3> = cloth.particles.iter().map(|p| p.rest).collect();
    let mut normals = vec![V3::ZERO; positions.len()];
    vec::vertex_normals(bytemuck::cast_slice(&positions), &cloth.triangles, bytemuck::cast_slice_mut(&mut normals));
    cloth.render.clear();
    for v in &mut vertices[first_vertex..] {
        let particle = v.centre[0] as u32;
        let inner = v.centre[1] > 0.5;
        let p = &cloth.particles[particle as usize];
        let (x, y, z) = super::sim::frame(&positions, &normals, particle as usize, p);
        let t = V3::new(v.tangent[0], v.tangent[1], v.tangent[2]);
        cloth.render.push(super::RenderVertex { particle, inner, tangent: [t.dot(x), t.dot(y), t.dot(z)] });
        v.centre = p.centre.to_array();
    }
}

/// A piece's rest particles, row by row from its attached edge: (points, rows, columns, closed,
/// distance of each row from the attached edge).
fn panel_points(piece: &Piece) -> (Vec<V3>, usize, usize, bool, Vec<f32>) {
    let spacing = piece.spacing;
    match &piece.panel {
        Panel::Tube { a, b, r, rb, arc, facing } => {
            let d = *b - *a;
            let length = d.length().max(1e-4);
            let axis = d / length;
            let mut front = (*facing - axis * facing.dot(axis)).normalize();
            if front == V3::ZERO {
                front = (V3::Y - axis * axis.y).normalize();
            }
            let side = front.cross(axis);
            let (t0, t1, closed) = match arc {
                Some([from, to]) => (*from, *to, false),
                None => (-std::f32::consts::PI, std::f32::consts::PI, true),
            };
            // Ellipse perimeter (Ramanujan), averaged over the two ends, for the arc covered.
            let perimeter = |[x, z]: [f32; 2]| {
                let h = ((x - z) / (x + z).max(1e-6)).powi(2);
                std::f32::consts::PI * (x + z) * (1.0 + 3.0 * h / (10.0 + (4.0 - 3.0 * h).sqrt()))
            };
            let span = (perimeter(*r) + perimeter(*rb)) * 0.5 * (t1 - t0).abs() / std::f32::consts::TAU;
            let columns = if closed {
                ((span / spacing).round() as usize).max(6)
            } else {
                ((span / spacing).round() as usize + 1).max(2)
            };
            let rows = ((length / spacing).round() as usize + 1).max(2);
            let mut points = Vec::with_capacity(rows * columns);
            let mut distances = Vec::with_capacity(rows);
            for i in 0..rows {
                let u = i as f32 / (rows - 1) as f32;
                let c = *a + d * u;
                let (rx, rz) = (r[0] + (rb[0] - r[0]) * u, r[1] + (rb[1] - r[1]) * u);
                distances.push(length * u);
                for j in 0..columns {
                    let t = if closed {
                        t0 + std::f32::consts::TAU * j as f32 / columns as f32
                    } else {
                        t0 + (t1 - t0) * j as f32 / (columns - 1) as f32
                    };
                    points.push(c + side * (rx * t.sin()) + front * (rz * t.cos()));
                }
            }
            (points, rows, columns, closed, distances)
        }
        Panel::Strip { along, width, width_end, facing } => {
            // Resample the curve evenly by arc length.
            let mut lengths = vec![0.0f32];
            for w in along.windows(2) {
                lengths.push(lengths.last().unwrap() + (w[1] - w[0]).length());
            }
            let total = lengths.last().copied().unwrap_or(0.0).max(1e-4);
            let rows = ((total / spacing).round() as usize + 1).max(2);
            let at = |s: f32| {
                let k = lengths.iter().position(|&l| l >= s).unwrap_or(lengths.len() - 1).max(1);
                let span = (lengths[k] - lengths[k - 1]).max(1e-6);
                along[k - 1].lerp(along[k], ((s - lengths[k - 1]) / span).clamp(0.0, 1.0))
            };
            let mut points = Vec::new();
            let mut distances = Vec::with_capacity(rows);
            let columns = ((width.max(*width_end) / spacing).round() as usize + 1).max(2);
            for i in 0..rows {
                let u = i as f32 / (rows - 1) as f32;
                let s = total * u;
                let c = at(s);
                let h = total / (rows - 1) as f32 * 0.5;
                let tangent = (at((s + h).min(total)) - at((s - h).max(0.0))).normalize();
                let mut across = tangent.cross(*facing).normalize();
                if across == V3::ZERO {
                    across = tangent.cross(V3::Z).normalize();
                }
                let w = width + (width_end - width) * u;
                distances.push(s);
                for j in 0..columns {
                    points.push(c + across * (w * (j as f32 / (columns - 1) as f32 - 0.5)));
                }
            }
            (points, rows, columns, false, distances)
        }
    }
}

/// Mean spacing between neighbours around a grid's first row.
fn spacing_around(points: &[V3], grid: &Grid) -> f32 {
    let n = if grid.closed { grid.columns } else { grid.columns - 1 };
    let mut sum = 0.0;
    for j in 0..n {
        let (a, b) = ((grid.at(0, j) - grid.start) as usize, (grid.at(0, j + 1) - grid.start) as usize);
        sum += (points[a] - points[b]).length();
    }
    (sum / n.max(1) as f32).max(1e-3)
}

/// The strongest bone of a vertex.
fn dominant(v: &Vertex) -> u8 {
    let k = (0..4).max_by_key(|&k| v.weights[k]).unwrap_or(0);
    v.joints[k]
}

/// Nearest body vertex lookup (a hash of 4 cm cells).
struct SkinLookup<'a> {
    body: &'a [Vertex],
    cells: HashMap<[i32; 3], Vec<u32>>,
}

const CELL: f32 = 0.04;

impl<'a> SkinLookup<'a> {
    fn new(body: &'a [Vertex]) -> Self {
        let mut cells: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for (i, v) in body.iter().enumerate() {
            cells.entry(cell(V3::from(v.position))).or_default().push(i as u32);
        }
        SkinLookup { body, cells }
    }

    /// Skinning for a point near the body: the nearest surface on `bone`'s line moves it (its
    /// weights and centre of rotation); with none within half a metre, `bone` alone.
    fn at(&self, skeleton: &Skeleton, bone: usize, p: V3) -> ([u8; 4], [u8; 4], V3) {
        let c = cell(p);
        let mut best: Option<(f32, u32)> = None;
        for ring in 0..=12i32 {
            for x in -ring..=ring {
                for y in -ring..=ring {
                    for z in -ring..=ring {
                        if x.abs().max(y.abs()).max(z.abs()) != ring {
                            continue;
                        }
                        let Some(list) = self.cells.get(&[c[0] + x, c[1] + y, c[2] + z]) else { continue };
                        for &i in list {
                            let v = &self.body[i as usize];
                            if !crate::deform::lineal(skeleton, dominant(v) as usize, bone) {
                                continue;
                            }
                            let d = (V3::from(v.position) - p).length();
                            if best.is_none_or(|(b, _)| d < b) {
                                best = Some((d, i));
                            }
                        }
                    }
                }
            }
            // Anything in a further ring is at least `ring` cells away.
            if best.is_some_and(|(d, _)| d < ring as f32 * CELL) {
                break;
            }
        }
        match best {
            Some((_, i)) => {
                // Strongest bone first: the solver's cheap goals use it alone.
                let v = &self.body[i as usize];
                let mut order = [0usize, 1, 2, 3];
                order.sort_by_key(|&k| std::cmp::Reverse(v.weights[k]));
                (order.map(|k| v.joints[k]), order.map(|k| v.weights[k]), V3::from(v.centre))
            }
            None => ([bone as u8, 0, 0, 0], [255, 0, 0, 0], p),
        }
    }
}

fn cell(p: V3) -> [i32; 3] {
    [(p.x / CELL).floor() as i32, (p.y / CELL).floor() as i32, (p.z / CELL).floor() as i32]
}

/// Capsules on the skeleton's bone segments (a sphere on bones without children), sized from the
/// body surface skinned to each bone (the vertices `keep` keeps): its 30th-percentile distance
/// from the segment, so they sit just inside the surface.
fn colliders(skeleton: &Skeleton, body: &[Vertex], keep: impl Fn(&Vertex) -> bool) -> Vec<Collider> {
    let bones = &skeleton.bones;
    let mut by_bone: Vec<Vec<V3>> = vec![Vec::new(); bones.len()];
    for v in body.iter().filter(|v| keep(v)) {
        let b = dominant(v) as usize;
        if b < bones.len() {
            by_bone[b].push(V3::from(v.position));
        }
    }
    let mut found: Vec<(usize, Collider)> = Vec::new();
    for (i, bone) in bones.iter().enumerate() {
        let points = &by_bone[i];
        if points.len() < 24 {
            continue;
        }
        let children: Vec<V3> = bones
            .iter()
            .filter(|b| b.parent == Some(i))
            .map(|b| b.at)
            .filter(|&at| (at - bone.at).length() > 0.03)
            .collect();
        if children.is_empty() {
            let centre = points.iter().fold(V3::ZERO, |s, &p| s + p) / points.len() as f32;
            let mut d: Vec<f32> = points.iter().map(|&p| (p - centre).length()).collect();
            d.sort_by(f32::total_cmp);
            let r = d[d.len() * 6 / 10];
            if r >= 0.02 {
                found.push((points.len(), capsule(i, centre, centre, r.min(0.25))));
            }
            continue;
        }
        let mut distances: Vec<Vec<f32>> = vec![Vec::new(); children.len()];
        for &p in points {
            let mut best: Option<(f32, usize, f32)> = None;
            for (k, &end) in children.iter().enumerate() {
                let (d, t) = segment_distance(p, bone.at, end);
                if best.is_none_or(|(b, _, _)| d < b) {
                    best = Some((d, k, t));
                }
            }
            if let Some((d, k, t)) = best
                && (0.1..=0.9).contains(&t)
                && d < 0.3
            {
                distances[k].push(d);
            }
        }
        for (k, mut d) in distances.into_iter().enumerate() {
            if d.len() < 12 {
                continue;
            }
            d.sort_by(f32::total_cmp);
            let r = d[d.len() * 6 / 10];
            if r >= 0.02 {
                found.push((d.len(), capsule(i, bone.at, children[k], r.min(0.25))));
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.truncate(MAX_BODY_COLLIDERS);
    found.into_iter().map(|(_, c)| c).collect()
}

fn capsule(bone: usize, a: V3, b: V3, r: f32) -> Collider {
    Collider { bone: bone as u8, gear: false, shape: ColliderShape::Capsule { a, b, ra: r, rb: r } }
}

/// The recipe's gear: its parts flagged `collider`, as collider shapes in their rest place, with
/// their names.
fn gear(model: &Model) -> Vec<(Collider, String)> {
    let parts = model.parts.iter().filter(|p| p.collider);
    parts
        .filter_map(|p| Some((Collider { bone: p.bone as u8, gear: true, shape: part_shape(p)? }, p.name.clone())))
        .collect()
}

/// A part's shape as a collider: spheres, capsules and cylinders longer than they are wide as
/// capsules, boxes (their thinnest side made z) and discs (short cylinders) as rounded boxes,
/// ellipsoids as they are; `None` for a torus.
pub(crate) fn part_shape(part: &Part) -> Option<ColliderShape> {
    let (pivot, _) = part.shape.bounding_sphere();
    let turn = |p: V3| part.rotation.rotate(p - pivot) + pivot;
    Some(match part.shape {
        Shape::Sphere { c, r } => ColliderShape::Capsule { a: c, b: c, ra: r, rb: r },
        Shape::Ellipsoid { c, r } => ColliderShape::Ellipsoid { c, rotation: part.rotation, r },
        Shape::RoundCone { a, b, ra, rb } => ColliderShape::Capsule { a: turn(a), b: turn(b), ra, rb },
        Shape::Box { c, half, round } => {
            let round = round.clamp(0.0, half.x.min(half.y).min(half.z));
            let core = half - V3::splat(round);
            // Turn the thinnest side to z: x→y→z→x is a third of a turn about (1, 1, 1).
            let (turned, core) = if half.x <= half.y && half.x <= half.z {
                (Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, V3::new(core.y, core.z, core.x))
            } else if half.y <= half.z {
                (Quat { x: -0.5, y: -0.5, z: -0.5, w: 0.5 }, V3::new(core.z, core.x, core.y))
            } else {
                (Quat::IDENTITY, core)
            };
            ColliderShape::Box { c, rotation: part.rotation * turned, core, round }
        }
        Shape::Cylinder { a, b, r, .. } => {
            let (a, b) = (turn(a), turn(b));
            let length = (b - a).length();
            let axis = (b - a) / length.max(1e-9);
            if length >= 2.0 * r {
                ColliderShape::Capsule { a: a + axis * r, b: b - axis * r, ra: r, rb: r }
            } else {
                let h = length * 0.5;
                let rotation = Quat::from_rotation_arc(V3::Z, axis);
                ColliderShape::Box { c: (a + b) * 0.5, rotation, core: V3::new(r - h, r - h, 0.0), round: h }
            }
        }
        Shape::Torus { .. } => return None,
    })
}

/// Which side of each thin gear box every particle keeps to (`[gear * particles + particle]`:
/// true for its −z side). Down each column from the pins, the side is the one the cloth is on,
/// and it changes only where the column passes the box's plane off its outline (round an edge or
/// the tip); a column passing through the box (or a particle inside it) keeps the side it came
/// from, and the bake reports the piece.
fn thin_sides(
    cloth: &Cloth,
    grids: &[(Grid, usize)],
    gear: &[(Collider, String)],
    warnings: &mut Vec<String>,
) -> Vec<bool> {
    let n = cloth.particles.len();
    let mut sides = vec![false; gear.len() * n];
    for (g, (collider, name)) in gear.iter().enumerate() {
        let ColliderShape::Box { c, rotation, core, round } = collider.shape else { continue };
        if !collider.shape.thin() {
            continue;
        }
        let local = |p: V3| rotation.conjugate().rotate(p - c);
        for (piece, (grid, rows)) in cloth.pieces.iter().zip(grids) {
            let r = round + piece.params.thickness;
            let over = |q: V3| q.x.abs() < core.x + r && q.y.abs() < core.y + r;
            let mut through = 0;
            for j in 0..grid.columns {
                let mut previous: Option<V3> = None;
                let mut negative = false;
                for i in 0..*rows {
                    let k = grid.at(i, j) as usize;
                    let q = local(cloth.particles[k].rest);
                    match previous {
                        None => negative = q.z < 0.0,
                        Some(before) if (before.z < 0.0) != (q.z < 0.0) && q.z != 0.0 => {
                            let at = before.lerp(q, before.z / (before.z - q.z));
                            if !over(at) {
                                negative = q.z < 0.0;
                            }
                        }
                        _ => {}
                    }
                    let wrong = (q.z < 0.0) != negative || q.z.abs() < core.z + r;
                    if wrong && over(q) && cloth.particles[k].inv_mass > 0.0 {
                        through += 1;
                    }
                    sides[g * n + k] = negative;
                    previous = Some(q);
                }
            }
            if through > 0 {
                warnings.push(format!(
                    "cloth `{}` passes through collider `{name}` at rest: {through} particles are kept to the \
                     side of its pins",
                    piece.name
                ));
            }
        }
    }
    sides
}

/// Distance from `p` to the segment `a`–`b`, and where along it (0..1) the nearest point is
/// (`vec::closest_on_segment`).
pub(crate) fn segment_distance(p: V3, a: V3, b: V3) -> (f32, f32) {
    let (q, t) = vec::closest_on_segment(a.to_array(), b.to_array(), p.to_array());
    (vec::distance(p.to_array(), q), t)
}
