//! Baking a model's imported meshes into its vertex list, next to its SDF surface.
//!
//! Per mesh: morph targets are applied, normals recomputed (welded across UV seams), joints bound
//! to the model's bones, and its images (one region per image, tinted where the recipe gave the
//! material a colour) handed to baking, which places them in the model's atlas with everything
//! else and remaps the UVs. Then the
//! recipe's parts act on it as they act on SDF surfaces:
//!
//! - **Culling** (clothes over skin): a triangle whose corners are all inside the parts' field is
//!   dropped, and what remains near or under the parts' surface is pulled inwards along its
//!   normal by the cull margin, so a tight garment never shows skin through it when both move.
//! - **Paint**: `paint` parts recolour the mesh where they cover it, cut along their boundary like
//!   SDF material edges (crisp lines, attributes interpolated); painted vertices take the paint's
//!   flat material instead of the texture.
//! - **Decals** project onto mesh vertices of the materials they name.

use std::collections::HashMap;

use integra_math::color::{linear_to_srgb8, srgb8_to_linear};
use integra_math::vec;
use integra_mesh::tangents::{Mapped, tangents};

use crate::bake::{FINE, NO_DECAL, TEXTURED, Vertex, decal_at, quantise_weights};
use crate::deform::{SkinPoint, centres_of_rotation};
use crate::gltf::Image;
use crate::math::V3;
use crate::recipe::{Material, MeshInstance, Model};
use crate::sdf::Field;
use crate::texture::{Region, rasterise};
use crate::tiers::Texels;

/// What the meshes add to a bake.
pub(crate) struct Imported {
    /// Textured vertices' `uv` is local to their image region (0..1 across it).
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Images to place in the model's atlas, and per vertex the one it samples (`u32::MAX`: none).
    pub regions: Vec<Region>,
    pub vertex_regions: Vec<u32>,
    /// Per vertex, the occlusion its mesh casts on it (1 open): for detail baked on untextured
    /// surfaces (a mesh's `occlusion`; textured ones carry it in their textures).
    pub occlusion: Vec<f32>,
    /// Triangles dropped under parts and gear.
    pub culled: usize,
    /// Colours of materials made from a mesh material: their textures' average (linear RGB).
    pub colors: Vec<(u8, [f32; 3])>,
    /// Per part, the mesh vertices it painted.
    pub painted: Vec<usize>,
    /// The meshes' surfaces before culling (positions and refined weights): what clothes over
    /// them take their weights from.
    pub skin: Vec<SkinPoint>,
}

/// A vertex while it is being worked on.
#[derive(Clone, Copy, Debug)]
struct W {
    p: V3,
    n: V3,
    /// The tangent its normal map is read along, and the bitangent's sign.
    t: V3,
    sign: f32,
    uv: [f32; 2],
    /// (model bone, weight), strongest first; unused slots have weight 0.
    bones: [(u8, f32); 4],
    material: u8,
    textured: bool,
    /// Its mesh has a grain ([`FINE`]).
    fine: bool,
    /// Texture region (when textured).
    region: u32,
    /// Centre of rotation (see [`crate::deform`]).
    c: V3,
}

impl W {
    fn key(&self) -> (u8, bool) {
        (self.material, self.textured)
    }

    fn lerp(&self, o: &W, t: f32) -> W {
        let mut bones: Vec<(u8, f32)> = Vec::with_capacity(8);
        for (src, f) in [(&self.bones, 1.0 - t), (&o.bones, t)] {
            for &(b, w) in src.iter().filter(|(_, w)| *w > 0.0) {
                match bones.iter_mut().find(|(x, _)| *x == b) {
                    Some(e) => e.1 += w * f,
                    None => bones.push((b, w * f)),
                }
            }
        }
        W {
            p: self.p.lerp(o.p, t),
            n: self.n.lerp(o.n, t).normalize(),
            t: self.t.lerp(o.t, t).normalize(),
            c: self.c.lerp(o.c, t),
            uv: [self.uv[0] + (o.uv[0] - self.uv[0]) * t, self.uv[1] + (o.uv[1] - self.uv[1]) * t],
            bones: top4(bones),
            ..*self
        }
    }
}

fn top4(mut bones: Vec<(u8, f32)>) -> [(u8, f32); 4] {
    bones.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let total: f32 = bones.iter().take(4).map(|b| b.1).sum::<f32>().max(1e-12);
    let mut out = [(0u8, 0.0f32); 4];
    for (slot, b) in bones.iter().take(4).enumerate() {
        out[slot] = (b.0, b.1 / total);
    }
    out
}

pub(crate) fn bake_meshes(model: &Model, field: &Field) -> Result<Imported, String> {
    let mut regions: Vec<Region> = Vec::new();
    let mut colors = Vec::new();
    // Per mesh, its vertices and triangles: morphed, textured, bound to the model's bones.
    let mut built: Vec<(Vec<W>, Vec<[u32; 3]>)> = Vec::with_capacity(model.meshes.len());
    for mesh in &model.meshes {
        let first_region = regions.len() as u32;
        let (mesh_regions, material_regions, mesh_colors) = textures(mesh, &model.materials)?;
        regions.extend(mesh_regions);
        colors.extend(mesh_colors);
        built.push(geometry(mesh, |m| material_regions[m].map(|r| r + first_region), false));
    }
    // Bodies first (their weights refined), then the gear worn on them, fitted to them as baked.
    for (mesh, (v, t)) in model.meshes.iter().zip(built.iter_mut()) {
        if mesh.worn.is_none() {
            refine_weights(model, v, t);
        }
    }
    for i in 0..model.meshes.len() {
        if let Some(body) = model.meshes[i].worn {
            let (rest, _) = geometry(&model.meshes[body], |_| None, true);
            let mut gear = std::mem::take(&mut built[i].0);
            fit(&mut gear, &rest, &built[body].0);
            built[i].0 = gear;
        }
    }
    // What the gear worn on each body covers of it.
    let covers: Vec<Option<Cover>> = (0..model.meshes.len())
        .map(|b| {
            let worn: Vec<usize> = (0..model.meshes.len()).filter(|&i| model.meshes[i].worn == Some(b)).collect();
            Cover::new(worn.iter().map(|&i| (&built[i].0[..], &built[i].1[..])))
        })
        .collect();
    // Occlusion from the meshes themselves, for the untextured surface of a mesh that asks for it
    // (its textured surface takes it in its textures): every mesh occludes.
    let occluders: Vec<crate::surface::Point> = built
        .iter()
        .flat_map(|(v, _)| v.iter().map(|w| crate::surface::Point { p: w.p, n: w.n, uv: w.uv, region: None }))
        .collect();
    let mut occluder_tris = Vec::new();
    let mut offset = 0;
    for (v, t) in &built {
        occluder_tris.extend(t.iter().map(|tri| tri.map(|i| i + offset)));
        offset += v.len() as u32;
    }

    let mut verts: Vec<W> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let mut occlusion: Vec<f32> = Vec::new();
    let mut culled = 0;
    let mut skin = Vec::new();
    let mut first_occluder = 0;
    for (i, mesh) in model.meshes.iter().enumerate() {
        let (mut v, t) = std::mem::take(&mut built[i]);
        let points: Vec<crate::surface::Point> = v
            .iter()
            .map(|w| crate::surface::Point { p: w.p, n: w.n, uv: w.uv, region: w.textured.then_some(w.region) })
            .collect();
        crate::surface::bake(mesh.surface, &points, &t, &mut regions);
        let mut ao = vec![1.0; v.len()];
        if mesh.surface.occlusion > 0.0 && v.iter().any(|w| !w.textured) {
            let untextured: Vec<usize> = (0..v.len()).filter(|&k| !v[k].textured).collect();
            let found = crate::surface::occlusion(&occluders, &occluder_tris, first_occluder, &untextured);
            for (&k, a) in untextured.iter().zip(found) {
                ao[k] = 1.0 - mesh.surface.occlusion * a;
            }
        }
        first_occluder += v.len();
        // Centres of rotation over the whole mesh, before parts cull it.
        let weights: Vec<Vec<(u8, f32)>> =
            v.iter().map(|w| w.bones.iter().copied().filter(|b| b.1 > 0.0).collect()).collect();
        let positions: Vec<V3> = v.iter().map(|w| w.p).collect();
        for (w, c) in v.iter_mut().zip(centres_of_rotation(&positions, &weights, &t)) {
            w.c = c;
        }
        skin.extend(v.iter().map(|w| SkinPoint { position: w.p, bones: w.bones, centre: w.c }));
        let mut t = t;
        if let (Some(cover), Some(margin)) = (&covers[i], mesh.cull) {
            let (kept, dropped) = cull(|p| cover.field.distance(p), cover.bounds, &mut v, t, margin);
            culled += dropped;
            t = kept;
        }
        let t = match mesh.cull {
            Some(margin) if field.has_surface() => {
                let bounds = field.bounds().unwrap_or((V3::ZERO, V3::ZERO));
                let (kept, dropped) = cull(|p| field.distance(p), bounds, &mut v, t, margin);
                culled += dropped;
                kept
            }
            _ => t,
        };
        let base = verts.len() as u32;
        // Gear keeps its own materials: paint is for the body.
        let (v, t) = if mesh.worn.is_some() { (v, t) } else { paint(field, v, t) };
        // Painting splits triangles: the new vertices are open (they are the body's, never gear's).
        ao.resize(v.len(), 1.0);
        occlusion.extend(ao);
        verts.extend(v);
        tris.extend(t.into_iter().map(|[a, b, c]| [a + base, b + base, c + base]));
    }

    let mut painted = vec![0; field.prims.len()];
    for w in &verts {
        if !w.textured
            && let Some((m, part)) = field.paint(w.p)
            && m == w.material
        {
            painted[part] += 1;
        }
    }
    let mut vertices = Vec::with_capacity(verts.len());
    let mut vertex_regions = Vec::with_capacity(verts.len());
    for w in &verts {
        let (joints, weights) =
            quantise_weights(&w.bones.iter().filter(|b| b.1 > 0.0).map(|&(b, x)| (b as usize, x)).collect::<Vec<_>>());
        let textured = w.textured && (w.region as usize) < regions.len();
        let uv = if textured { [w.uv[0].clamp(0.0, 1.0), w.uv[1].clamp(0.0, 1.0)] } else { [0.0, 0.0] };
        vertex_regions.push(if textured { w.region } else { u32::MAX });
        let maps = match (w.textured, w.fine) {
            (true, true) => TEXTURED | FINE,
            (true, false) => TEXTURED,
            _ => 0,
        };
        let mut vertex = Vertex {
            position: w.p.to_array(),
            normal: w.n.to_array(),
            tangent: if w.textured { square(w.t, w.n, w.sign) } else { [0.0; 4] },
            uv,
            joints,
            weights,
            decal_uv: [0.0, 0.0],
            decal_fade: 0.0,
            material: w.material as u32 | (NO_DECAL as u32) << 8 | maps,
            centre: w.c.to_array(),
        };
        if let Some((d, uv, fade)) = decal_at(model, w.p, w.n, w.material) {
            vertex.decal_uv = uv;
            vertex.decal_fade = fade;
            vertex.material = (vertex.material & !0xff00) | (d as u32) << 8;
        }
        vertices.push(vertex);
    }
    Ok(Imported {
        vertices,
        indices: tris.into_iter().flatten().collect(),
        regions,
        vertex_regions,
        occlusion,
        culled,
        colors,
        painted,
        skin,
    })
}

/// How far around a gear vertex the body's surface is averaged when fitting it (metres beyond
/// the nearest body vertex): wide enough to smooth over the body's polygons, narrow enough to
/// keep a toe's morph on the toe.
const FIT_SPREAD: f32 = 0.012;
/// Cell of the body's grid when fitting gear to it.
const FIT_CELL: f32 = 0.02;

/// Fit gear made for a body at rest (`rest`: the body unmorphed) to the body as baked (`body`,
/// vertex for vertex): each vertex moves as the body's surface nearest it moved under its
/// morphs, and takes the body's weights there, both averaged over the body's vertices within
/// [`FIT_SPREAD`] of the nearest.
fn fit(gear: &mut [W], rest: &[W], body: &[W]) {
    if rest.is_empty() {
        return;
    }
    let key =
        |p: V3| [(p.x / FIT_CELL).floor() as i32, (p.y / FIT_CELL).floor() as i32, (p.z / FIT_CELL).floor() as i32];
    let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
    for (i, w) in rest.iter().enumerate() {
        grid.entry(key(w.p)).or_default().push(i as u32);
    }
    let mut found: Vec<(u32, f32)> = Vec::new();
    for g in gear.iter_mut() {
        let c = key(g.p);
        let mut reach = 1;
        let nearest = loop {
            found.clear();
            for z in c[2] - reach..=c[2] + reach {
                for y in c[1] - reach..=c[1] + reach {
                    for x in c[0] - reach..=c[0] + reach {
                        for &i in grid.get(&[x, y, z]).into_iter().flatten() {
                            found.push((i, (rest[i as usize].p - g.p).length()));
                        }
                    }
                }
            }
            let nearest = found.iter().map(|f| f.1).fold(f32::INFINITY, f32::min);
            // Everything within the spread of the nearest is inside the cells searched.
            if nearest + FIT_SPREAD <= reach as f32 * FIT_CELL || reach >= 32 {
                break nearest;
            }
            reach += 1;
        };
        if !nearest.is_finite() {
            continue;
        }
        let (mut delta, mut total) = (V3::ZERO, 0.0f32);
        let mut bones: Vec<(u8, f32)> = Vec::with_capacity(8);
        for &(i, d) in &found {
            let t = (d - nearest) / FIT_SPREAD;
            if t >= 1.0 {
                continue;
            }
            let w = (1.0 - t * t).powi(3);
            let (now, then) = (&body[i as usize], &rest[i as usize]);
            delta += (now.p - then.p) * w;
            total += w;
            for &(b, x) in now.bones.iter().filter(|b| b.1 > 0.0) {
                match bones.iter_mut().find(|(k, _)| *k == b) {
                    Some(e) => e.1 += x * w,
                    None => bones.push((b, x * w)),
                }
            }
        }
        g.p += delta / total;
        g.bones = top4(bones);
    }
}

/// The volume gear worn on a body encloses, as a signed distance (negative inside): what of the
/// body it covers.
struct Cover {
    field: crate::skin::SkinField,
    bounds: (V3, V3),
}

/// Cell and exact band of a [`Cover`]'s field (its sign is carried beyond the band).
const COVER_CELL: f32 = 0.004;
const COVER_BAND: f32 = 0.008;

impl Cover {
    fn new<'a>(gear: impl Iterator<Item = (&'a [W], &'a [[u32; 3]])>) -> Option<Cover> {
        let mut surface = crate::skin::Surface { positions: Vec::new(), normals: Vec::new(), triangles: Vec::new() };
        for (v, t) in gear {
            let base = surface.positions.len() as u32;
            surface.positions.extend(v.iter().map(|w| w.p));
            surface.normals.extend(v.iter().map(|w| w.n));
            surface.triangles.extend(t.iter().map(|tri| tri.map(|i| i + base)));
        }
        if surface.triangles.is_empty() {
            return None;
        }
        let mut lo = V3::splat(f32::INFINITY);
        let mut hi = V3::splat(f32::NEG_INFINITY);
        for &p in &surface.positions {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let field = crate::skin::SkinField::new(&surface, lo, hi, COVER_CELL, COVER_BAND);
        Some(Cover { field, bounds: (lo, hi) })
    }
}

/// Smooth bands around the big joints ([`crate::weights`]).
fn refine_weights(model: &Model, verts: &mut [W], tris: &[[u32; 3]]) {
    let positions: Vec<V3> = verts.iter().map(|w| w.p).collect();
    let mut weights: Vec<Vec<(usize, f32)>> =
        verts.iter().map(|w| w.bones.iter().filter(|b| b.1 > 0.0).map(|&(b, x)| (b as usize, x)).collect()).collect();
    crate::weights::refine(&model.skeleton, &positions, tris, &mut weights);
    for (w, list) in verts.iter_mut().zip(weights) {
        w.bones = top4(list.into_iter().map(|(b, x)| (b as u8, x)).collect());
    }
}

// ---- geometry ------------------------------------------------------------------------------------

/// The meshes' visible, one-sided surface with morphs applied (what `skin` parts are worn on):
/// double-sided cards (lashes, brows) are no body to wear anything on, and neither is gear worn
/// over the body.
pub(crate) fn surface(meshes: &[MeshInstance]) -> crate::skin::Surface {
    let mut out = crate::skin::Surface { positions: Vec::new(), normals: Vec::new(), triangles: Vec::new() };
    for mesh in meshes.iter().filter(|m| m.worn.is_none()) {
        let one_sided: Vec<bool> = mesh.asset.materials.iter().map(|m| !m.double_sided).collect();
        let (verts, tris) = geometry(mesh, |_| None, false);
        // Back faces of double-sided materials are appended after their front faces: keep only
        // triangles of one-sided materials, recognised by their vertices' materials.
        let keep: Vec<bool> = verts
            .iter()
            .map(|w| {
                mesh.materials
                    .iter()
                    .enumerate()
                    .any(|(m, &mat)| mat == Some(w.material) && one_sided.get(m).copied().unwrap_or(true))
            })
            .collect();
        let base = out.positions.len() as u32;
        out.positions.extend(verts.iter().map(|w| w.p));
        out.normals.extend(verts.iter().map(|w| w.n));
        out.triangles
            .extend(tris.into_iter().filter(|t| t.iter().all(|&i| keep[i as usize])).map(|t| t.map(|i| i + base)));
    }
    out
}

/// The mesh's vertices and triangles with morphs applied (none: `rest`), welded normals and
/// bones bound (gear's are its body's, bound when it is fitted: [`fit`]); double-sided
/// materials get back faces of their own.
fn geometry(mesh: &MeshInstance, region_of: impl Fn(usize) -> Option<u32>, rest: bool) -> (Vec<W>, Vec<[u32; 3]>) {
    let asset = &mesh.asset;
    let morphing = !rest && mesh.morphs.iter().any(|&w| w != 0.0);
    let mut verts = Vec::new();
    let mut tris = Vec::new();
    for prim in &asset.primitives {
        let mut positions = prim.positions.clone();
        for (deltas, &w) in prim.morphs.iter().zip(&mesh.morphs) {
            if w != 0.0 && !rest {
                for &(i, d) in deltas {
                    positions[i as usize] += d * w;
                }
            }
        }
        let normals = match &prim.normals {
            Some(n) if !morphing => n.clone(),
            _ => vec::welded_vertex_normals(bytemuck::cast_slice(&positions), prim.indices.as_chunks::<3>().0)
                .into_iter()
                .map(V3::from)
                .collect(),
        };
        if mesh.hidden.get(prim.material).copied().unwrap_or(false) {
            continue;
        }
        let Some(material) = mesh.materials[prim.material] else { continue };
        let region = region_of(prim.material);
        let base = verts.len() as u32;
        // The frame its normal map was baked in: the whole mesh's, before parts cull any of it, and
        // split alike at rest and morphed (gear is fitted from one to the other, vertex by vertex).
        let mut corners = prim.indices.as_chunks::<3>().0.to_vec();
        let mapped = Mapped {
            positions: bytemuck::cast_slice(&positions),
            normals: bytemuck::cast_slice(&normals),
            uvs: &prim.uvs,
            rest: (bytemuck::cast_slice(&prim.positions), prim.normals.as_deref().map(bytemuck::cast_slice)),
        };
        let frames = tangents(mapped, &mut corners);
        let own = 0..positions.len();
        for (i, frame) in own.chain(frames.copies.iter().map(|&i| i as usize)).zip(&frames.tangents) {
            let (p, n) = (positions[i], normals[i]);
            let mut bones = Vec::with_capacity(4);
            for (&j, &w) in prim.joints[i].iter().zip(&prim.weights[i]) {
                if w > 0.0
                    && let Some(&b) = mesh.bones.get(j as usize)
                {
                    let b = b as u8;
                    match bones.iter_mut().find(|(x, _): &&mut (u8, f32)| *x == b) {
                        Some(e) => e.1 += w,
                        None => bones.push((b, w)),
                    }
                }
            }
            if bones.is_empty() {
                bones.push((mesh.bones.first().copied().unwrap_or(0) as u8, 1.0));
            }
            verts.push(W {
                p,
                n,
                t: V3::new(frame[0], frame[1], frame[2]),
                sign: frame[3],
                uv: prim.uvs[i],
                bones: top4(bones),
                material,
                textured: region.is_some(),
                fine: mesh.surface.grain.is_some(),
                region: region.unwrap_or(0),
                c: p,
            });
        }
        for t in &corners {
            tris.push([base + t[0], base + t[1], base + t[2]]);
        }
        if asset.materials[prim.material].double_sided {
            let back = verts.len() as u32;
            for i in base..back {
                let mut w = verts[i as usize];
                w.n = -w.n;
                // Its bitangent stays the way it is: up the image from behind too.
                w.sign = -w.sign;
                verts.push(w);
            }
            for t in &corners {
                tris.push([back + t[0], back + t[2], back + t[1]]);
            }
        }
    }
    (verts, tris)
}

/// Tangent `t` as a vertex of normal `n` keeps it: square to the normal, and unit.
fn square(t: V3, n: V3, sign: f32) -> [f32; 4] {
    let t = (t - n * n.dot(t)).normalize();
    [t.x, t.y, t.z, sign]
}

// ---- parts acting on the mesh --------------------------------------------------------------------

/// Drop triangles inside what covers them (`distance`, negative inside, all of it within
/// `(lo, hi)`: the parts' field, or the gear worn over them); pull what is left under (or just
/// outside) its surface inwards by `margin`, so it stays hidden when they bend differently.
fn cull(
    distance: impl Fn(V3) -> f32,
    (lo, hi): (V3, V3),
    verts: &mut [W],
    tris: Vec<[u32; 3]>,
    margin: f32,
) -> (Vec<[u32; 3]>, usize) {
    let reach = V3::splat(margin * 2.0);
    let distance: Vec<f32> = verts
        .iter()
        .map(|w| {
            let outside = w.p.min(lo - reach) != lo - reach || w.p.max(hi + reach) != hi + reach;
            if outside { f32::INFINITY } else { distance(w.p) }
        })
        .collect();
    let before = tris.len();
    let kept: Vec<[u32; 3]> = tris.into_iter().filter(|t| !t.iter().all(|&i| distance[i as usize] < 0.0)).collect();
    let dropped = before - kept.len();
    let mut used = vec![false; verts.len()];
    kept.iter().flatten().for_each(|&i| used[i as usize] = true);
    // Under the surface: the full margin. Just outside it (within `BAND`): fading out, so skin
    // next to a cuff dips under it without a visible crater.
    const BAND: f32 = 0.004;
    for (i, w) in verts.iter_mut().enumerate() {
        let d = distance[i];
        if used[i] && d < BAND {
            let push = if d <= 0.0 { margin } else { margin * (1.0 - d / BAND) };
            w.p = w.p - w.n * push;
        }
    }
    (kept, dropped)
}

/// Recolour the mesh where `paint` parts cover it, cutting triangles along the paint's edge.
fn paint(field: &Field, mut verts: Vec<W>, tris: Vec<[u32; 3]>) -> (Vec<W>, Vec<[u32; 3]>) {
    if !field.prims.iter().any(|p| p.part.op == crate::recipe::Op::Paint) {
        return (verts, tris);
    }
    let paint_of = |w: &W, p: V3| match field.paint(p) {
        Some((m, _)) => (m, false),
        None => w.key(),
    };
    // The unpainted state of each vertex is the reference along edges: painting is a function of
    // position over the mesh's own material.
    let original = verts.clone();
    for w in verts.iter_mut() {
        let (m, textured) = paint_of(w, w.p);
        w.material = m;
        w.textured = textured;
    }
    let mut splitter = Splitter { verts, original, crossings: HashMap::new(), sides: HashMap::new(), out: Vec::new() };
    for t in tris {
        splitter.triangle(t, &paint_of);
    }
    (splitter.verts, splitter.out)
}

struct Splitter {
    verts: Vec<W>,
    /// The vertices as they were before painting (only the first `original.len()` exist there).
    original: Vec<W>,
    /// Where the material changes along an edge: its parameter from the lower index.
    crossings: HashMap<(u32, u32), f32>,
    /// The crossing's vertex on one side: (edge, material key) → index.
    sides: HashMap<(u32, u32, (u8, bool)), u32>,
    out: Vec<[u32; 3]>,
}

impl Splitter {
    fn reference(&self, i: u32) -> W {
        self.original[i as usize]
    }

    fn crossing(&mut self, u: u32, v: u32, side: (u8, bool), paint_of: &impl Fn(&W, V3) -> (u8, bool)) -> u32 {
        let (a, b) = (u.min(v), u.max(v));
        if let Some(&i) = self.sides.get(&(a, b, side)) {
            return i;
        }
        let t = match self.crossings.get(&(a, b)) {
            Some(&t) => t,
            None => {
                let (from, to) = (self.reference(a), self.reference(b));
                let start = self.verts[a as usize].key();
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..14 {
                    let mid = (lo + hi) * 0.5;
                    if paint_of(&from, from.p.lerp(to.p, mid)) == start {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let t = (lo + hi) * 0.5;
                self.crossings.insert((a, b), t);
                t
            }
        };
        let (from, to) = (self.verts[a as usize], self.verts[b as usize]);
        let mut w = from.lerp(&to, t);
        w.material = side.0;
        w.textured = side.1;
        self.verts.push(w);
        let i = (self.verts.len() - 1) as u32;
        self.sides.insert((a, b, side), i);
        i
    }

    fn emit(&mut self, t: [u32; 3]) {
        let [a, b, c] = t.map(|i| self.verts[i as usize].p);
        let tiny = 1e-7;
        if (a - b).length() > tiny && (b - c).length() > tiny && (c - a).length() > tiny {
            self.out.push(t);
        }
    }

    fn triangle(&mut self, [a, b, c]: [u32; 3], paint_of: &impl Fn(&W, V3) -> (u8, bool)) {
        let k = |s: &Self, i: u32| s.verts[i as usize].key();
        let (ka, kb, kc) = (k(self, a), k(self, b), k(self, c));
        if ka == kb && kb == kc {
            self.out.push([a, b, c]);
            return;
        }
        if ka != kb && kb != kc && ka != kc {
            let centre_of = |s: &Self| {
                let [pa, pb, pc] = [a, b, c].map(|i| s.verts[i as usize]);
                pa.lerp(&pb, 0.5).lerp(&pc, 1.0 / 3.0)
            };
            for (v, next, prev) in [(a, b, c), (b, c, a), (c, a, b)] {
                let kv = k(self, v);
                let to_next = self.crossing(v, next, kv, paint_of);
                let to_prev = self.crossing(prev, v, kv, paint_of);
                let mut centre = centre_of(self);
                centre.material = kv.0;
                centre.textured = kv.1;
                self.verts.push(centre);
                let ci = (self.verts.len() - 1) as u32;
                self.emit([v, to_next, ci]);
                self.emit([v, ci, to_prev]);
            }
            return;
        }
        let (a, b, c) = if ka == kb {
            (a, b, c)
        } else if kb == kc {
            (b, c, a)
        } else {
            (c, a, b)
        };
        let (kab, kc) = (k(self, a), k(self, c));
        let (ca_ab, bc_ab) = (self.crossing(c, a, kab, paint_of), self.crossing(b, c, kab, paint_of));
        let (ca_c, bc_c) = (self.crossing(c, a, kc, paint_of), self.crossing(b, c, kc, paint_of));
        self.emit([a, b, bc_ab]);
        self.emit([a, bc_ab, ca_ab]);
        self.emit([ca_c, bc_c, c]);
    }
}

// ---- textures ------------------------------------------------------------------------------------

/// The mesh's texture regions (one per distinct base colour image), which region each asset
/// material samples, and the colours of materials made from the mesh.
#[allow(clippy::type_complexity)]
fn textures(
    mesh: &MeshInstance,
    model_materials: &[Material],
) -> Result<(Vec<Region>, Vec<Option<u32>>, Vec<(u8, [f32; 3])>), String> {
    let asset = &mesh.asset;
    // Surface factors per asset material: a material the recipe defines (it tints the texture)
    // brings its own roughness, metalness and subsurface; one made from the mesh keeps the mesh's.
    let factors = |m: usize| -> (f32, f32, f32) {
        let own = &asset.materials[m];
        match (mesh.tints[m], mesh.materials[m]) {
            (Some(_), Some(i)) => {
                let r = &model_materials[i as usize];
                (r.roughness, r.metalness, r.subsurface)
            }
            _ => (own.roughness, own.metallic, own.subsurface),
        }
    };
    // Source of each material's base colour: an override (by material) or an asset image.
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum Source {
        Override(usize),
        Asset(usize),
    }
    let source = |m: usize| match (&mesh.textures[m], asset.materials[m].base_color_texture) {
        (Some(_), _) => Some(Source::Override(m)),
        (None, Some(i)) => Some(Source::Asset(i)),
        (None, None) => None,
    };
    let mut sources: Vec<Source> = Vec::new();
    let mut material_regions = Vec::new();
    for m in 0..asset.materials.len() {
        material_regions.push(source(m).map(|s| match sources.iter().position(|x| *x == s) {
            Some(i) => i as u32,
            None => {
                sources.push(s);
                (sources.len() - 1) as u32
            }
        }));
    }
    let mut decoded: HashMap<usize, Image> = HashMap::new();
    for i in
        asset.materials.iter().enumerate().filter(|(m, _)| material_regions[*m].is_some()).flat_map(|(m, material)| {
            let base = if mesh.textures[m].is_some() { None } else { material.base_color_texture };
            [base, material.normal_texture, material.metallic_roughness_texture, material.occlusion_texture]
        })
    {
        if let Some(i) = i
            && let std::collections::hash_map::Entry::Vacant(e) = decoded.entry(i)
        {
            e.insert(asset.images[i].decode()?);
        }
    }
    let mut regions = Vec::new();
    let mut colors = Vec::new();
    for (r, s) in sources.iter().enumerate() {
        let users: Vec<usize> = (0..asset.materials.len()).filter(|&m| material_regions[m] == Some(r as u32)).collect();
        let base = match *s {
            Source::Override(m) => mesh.textures[m].as_ref().unwrap().decode()?,
            Source::Asset(i) => decoded[&i].clone(),
        };
        // As fine as the finest of its maps on either axis: none loses detail to another.
        let (w, h) = users
            .iter()
            .map(|&m| &asset.materials[m])
            .flat_map(|m| [m.normal_texture, m.metallic_roughness_texture, m.occlusion_texture])
            .flatten()
            .map(|i| (decoded[&i].width, decoded[&i].height))
            .fold((base.width, base.height), |(w, h), (iw, ih)| (w.max(iw), h.max(ih)));
        let map = |i: Option<usize>, holds: Texels| i.map(|i| decoded[&i].clone().grown(w, h, holds));
        let mut base = base.grown(w, h, Texels::Color);
        let mut normal = Image::filled(w, h, [128, 128, 255, 255]);
        let mut orm = Image::filled(w, h, orm_of(factors(users[0])));
        let masks: Vec<Vec<bool>> = users.iter().map(|&m| coverage(mesh, m, w, h)).collect();
        for (k, (&m, mask)) in users.iter().zip(&masks).enumerate() {
            let material = &asset.materials[m];
            // What no triangle covers is the first material's too: the padding its maps carry round their
            // islands, which coarser mips blend in.
            let its = |t: usize| mask[t] || k == 0 && !masks.iter().any(|m| m[t]);
            let normal_src = map(material.normal_texture, Texels::Normal);
            let rough_src = map(material.metallic_roughness_texture, Texels::Linear);
            let occl_src = map(material.occlusion_texture, Texels::Linear);
            let factor = material.base_color;
            // Alpha (opaque, or cut out at the cutoff) and the average colour in linear light.
            let mut sum = [0f64; 3];
            let mut count = 0u64;
            let (roughness, metallic, subsurface) = factors(m);
            let o = orm_of((roughness, metallic, subsurface));
            for (t, &covered) in mask.iter().enumerate() {
                if !its(t) {
                    continue;
                }
                let i = t * 4;
                let px = &mut base.rgba[i..i + 4];
                px[3] = match material.alpha_cutoff {
                    None => 255,
                    Some(cut) if px[3] as f32 / 255.0 * factor[3] >= cut => 255,
                    Some(_) => 0,
                };
                if covered && px[3] > 0 {
                    for c in 0..3 {
                        sum[c] += srgb8_to_linear(px[c]) as f64;
                    }
                    count += 1;
                }
                if let Some(n) = &normal_src {
                    normal.rgba[i..i + 4].copy_from_slice(&n.rgba[i..i + 4]);
                }
                let mut texel = o;
                if let Some(src) = &rough_src {
                    texel[1] = (src.rgba[i + 1] as f32 * roughness).round() as u8;
                    texel[2] = (src.rgba[i + 2] as f32 * metallic).round() as u8;
                }
                if let Some(src) = &occl_src {
                    texel[0] = src.rgba[i];
                }
                orm.rgba[i..i + 4].copy_from_slice(&texel);
            }
            let average: [f32; 3] = if count > 0 {
                std::array::from_fn(|c| sum[c] as f32 / count as f32 * factor[c])
            } else {
                [factor[0], factor[1], factor[2]]
            };
            // Colour: the factor, and the recipe's tint (scaled so the average becomes its colour).
            let scale: [f32; 3] = match mesh.tints[m] {
                Some(target) => std::array::from_fn(|c| factor[c] * (target[c] / average[c].max(1e-4)).clamp(0.0, 8.0)),
                None => [factor[0], factor[1], factor[2]],
            };
            if scale != [1.0; 3] {
                let table: [[u8; 256]; 3] = std::array::from_fn(|c| {
                    std::array::from_fn(|v| linear_to_srgb8(srgb8_to_linear(v as u8) * scale[c]))
                });
                for t in (0..mask.len()).filter(|&t| its(t)) {
                    let px = &mut base.rgba[t * 4..t * 4 + 3];
                    for c in 0..3 {
                        px[c] = table[c][px[c] as usize];
                    }
                }
            }
            if let (None, true, Some(i)) = (mesh.tints[m], mesh.derived[m], mesh.materials[m]) {
                colors.push((i, average));
            }
        }
        regions.push(Region { base_color: base, normal, orm }.fitted(mesh.texture_size));
    }
    Ok((regions, material_regions, colors))
}

/// The ORM texel surface factors (roughness, metalness, subsurface) make: occlusion 1.
fn orm_of((roughness, metallic, subsurface): (f32, f32, f32)) -> [u8; 4] {
    let q = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    [255, q(roughness), q(metallic), q(subsurface)]
}

/// Which texels of a `w`×`h` texture asset material `m`'s triangles cover.
fn coverage(mesh: &MeshInstance, m: usize, w: u32, h: u32) -> Vec<bool> {
    let mut mask = vec![false; (w * h) as usize];
    for prim in mesh.asset.primitives.iter().filter(|p| p.material == m) {
        for t in prim.indices.as_chunks::<3>().0 {
            let uv = [t[0], t[1], t[2]].map(|i| {
                let [u, v] = prim.uvs[i as usize];
                [u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)]
            });
            rasterise(uv, w, h, 1.5, |x, y| mask[(y * w + x) as usize] = true);
        }
    }
    mask
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::gltf::{MeshAsset, MeshMaterial, Primitive};

    /// A mesh of a triangle for each of `materials` (whether it is double-sided, and what of the
    /// model's it draws with: none, hidden), with one morph target, `wide`, of the group `face`.
    pub(crate) fn triangles(materials: &[(bool, Option<u8>)]) -> MeshInstance {
        let material = |i: usize| MeshMaterial {
            name: format!("material {i}"),
            base_color: [1.0; 4],
            base_color_texture: None,
            metallic_roughness_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            metallic: 0.0,
            roughness: 1.0,
            subsurface: 0.0,
            coat: 0.0,
            coat_roughness: 0.0,
            alpha_cutoff: None,
            double_sided: materials[i].0,
        };
        let primitive = |material: usize| Primitive {
            material,
            positions: vec![V3::ZERO, V3::X, V3::Y],
            normals: None,
            uvs: vec![[0.0; 2]; 3],
            joints: vec![[0; 4]; 3],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; 3],
            indices: vec![0, 1, 2],
            morphs: vec![Vec::new()],
        };
        let n = materials.len();
        MeshInstance {
            name: "triangles".into(),
            file: "triangles.glb".into(),
            asset: std::sync::Arc::new(MeshAsset {
                primitives: (0..n).map(primitive).collect(),
                joints: vec![crate::gltf::Joint { name: "root".into(), parent: None, at: V3::ZERO }],
                materials: (0..n).map(material).collect(),
                images: Vec::new(),
                morphs: vec!["wide".into()],
                joint_morphs: vec![vec![V3::ZERO]],
                groups: vec![("face".into(), vec!["wide".into()])],
                groom: None,
            }),
            morphs: vec![0.0],
            bones: vec![0],
            materials: materials.iter().map(|m| m.1).collect(),
            tints: vec![None; n],
            textures: vec![None; n],
            derived: vec![false; n],
            hidden: materials.iter().map(|m| m.1.is_none()).collect(),
            cull: None,
            worn: None,
            texture_size: None,
            surface: Default::default(),
        }
    }

    #[test]
    fn a_material_never_drawn_makes_no_other_a_body_to_wear_anything_on() {
        // Double-sided cards that draw with the model's first material, and a one-sided proxy left
        // out: neither is skin.
        let cards = surface(&[triangles(&[(true, Some(0)), (false, None)])]);
        assert_eq!((cards.positions.len(), cards.triangles.len()), (6, 0));
        // A one-sided material that is drawn is.
        assert_eq!(surface(&[triangles(&[(true, Some(0)), (false, Some(1))])]).triangles.len(), 1);
    }

    /// Materials that share one map each finish the texels their own triangles lie on, once; what none
    /// lies on is the first's.
    #[test]
    fn materials_that_share_a_map_leave_each_other_s_texels_alone() {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 32, 32);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[128, 128, 128, 100].repeat(32 * 32)).unwrap();
        }
        let mut mesh = triangles(&[(false, Some(0)), (false, Some(1))]);
        let asset = std::sync::Arc::get_mut(&mut mesh.asset).unwrap();
        asset.images.push(crate::gltf::EncodedImage { name: "shared".into(), bytes: png });
        for (m, u) in [0.0, 0.5].into_iter().enumerate() {
            asset.materials[m].base_color_texture = Some(0);
            asset.primitives[m].uvs = vec![[u + 0.1, 0.1], [u + 0.4, 0.1], [u + 0.1, 0.6]];
        }
        // The first is opaque and half as bright; the second's alpha is under its cutoff.
        asset.materials[0].base_color = [0.5, 0.5, 0.5, 1.0];
        asset.materials[1].alpha_cutoff = Some(0.5);
        let (regions, ..) = textures(&mesh, &[]).unwrap();
        let texel = |x: usize, y: usize| regions[0].base_color.rgba[(y * 32 + x) * 4..][..4].to_vec();
        let half = linear_to_srgb8(srgb8_to_linear(128) * 0.5);
        assert_eq!(texel(5, 5), [half, half, half, 255], "the first's");
        assert_eq!(texel(21, 5), [128, 128, 128, 0], "the second's: neither darkened nor made opaque");
        assert_eq!(texel(28, 28), [half, half, half, 255], "nobody's");
    }

    fn at(p: V3, n: V3, bone: u8) -> W {
        W {
            p,
            n,
            t: V3::X,
            sign: 1.0,
            uv: [0.0; 2],
            bones: [(bone, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)],
            material: 0,
            textured: false,
            fine: false,
            region: 0,
            c: p,
        }
    }

    #[test]
    fn worn_gear_moves_as_the_body_under_it_and_takes_its_weights() {
        // A body of two patches far apart, on bones 3 and 5; its morph lifts the first by 2 cm.
        let rest: Vec<W> = (0..9)
            .map(|i| at(V3::new((i % 3) as f32 * 0.01, 0.0, (i / 3) as f32 * 0.01), V3::Y, 3))
            .chain((0..9).map(|i| at(V3::new(0.5 + (i % 3) as f32 * 0.01, 0.0, (i / 3) as f32 * 0.01), V3::Y, 5)))
            .collect();
        let body: Vec<W> =
            rest.iter().map(|w| if w.p.x < 0.25 { W { p: w.p + V3::Y * 0.02, ..*w } } else { *w }).collect();
        let mut gear = vec![at(V3::new(0.01, 0.006, 0.01), V3::Y, 0), at(V3::new(0.51, 0.006, 0.01), V3::Y, 0)];
        fit(&mut gear, &rest, &body);
        assert!((gear[0].p.y - 0.026).abs() < 1e-5, "{:?}", gear[0].p);
        assert_eq!(gear[0].bones[0], (3, 1.0));
        assert!((gear[1].p.y - 0.006).abs() < 1e-6, "{:?}", gear[1].p);
        assert_eq!(gear[1].bones[0], (5, 1.0));
    }

    #[test]
    fn gear_covers_what_it_encloses_and_leaves_what_it_does_not() {
        // A closed box of gear, 4 cm a side.
        let corners: Vec<V3> =
            (0..8).map(|c| V3::new((c & 1) as f32, ((c >> 1) & 1) as f32, ((c >> 2) & 1) as f32) * 0.04).collect();
        let centre = V3::splat(0.02);
        let verts: Vec<W> = corners.iter().map(|&p| at(p, (p - centre).normalize(), 0)).collect();
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let tris: Vec<[u32; 3]> = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        let cover = Cover::new(std::iter::once((&verts[..], &tris[..]))).unwrap();
        // Skin: a triangle inside the box, and one well outside it.
        let mut skin = vec![
            at(V3::new(0.015, 0.02, 0.015), V3::Y, 0),
            at(V3::new(0.025, 0.02, 0.015), V3::Y, 0),
            at(V3::new(0.02, 0.02, 0.025), V3::Y, 0),
            at(V3::new(0.1, 0.02, 0.0), V3::Y, 0),
            at(V3::new(0.11, 0.02, 0.0), V3::Y, 0),
            at(V3::new(0.1, 0.02, 0.01), V3::Y, 0),
        ];
        let (kept, dropped) =
            cull(|p| cover.field.distance(p), cover.bounds, &mut skin, vec![[0, 2, 1], [3, 5, 4]], 0.01);
        assert_eq!(dropped, 1);
        assert_eq!(kept, vec![[3, 5, 4]]);
    }
}
