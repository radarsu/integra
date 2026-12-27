//! Baking: a [`Model`] becomes a skinned triangle mesh, its decal atlas and a report.
//!
//! 1. **Sample** the field on a grid `resolution` metres apart, region by region, each region
//!    evaluating only the parts that can reach it.
//! 2. **Surface nets**: one vertex per grid cell the surface crosses, then pulled onto the true
//!    surface along the gradient; one quad per grid edge the surface crosses.
//! 3. **Split along material boundaries**: a triangle whose corners have different materials is cut
//!    where the material changes (found by bisection on the field), so colour edges are crisp
//!    lines on the surface rather than smears or stair-steps.
//! 4. **Attributes** from the field at each final vertex: normal (gradient), bone weights (which
//!    parts' surfaces are near), and decal coordinates (projection into each decal's box).
//! 5. **Imported meshes** join (see `imported`), then **textures**: every image region and, with
//!    detail on, every UV chart of the untextured surface ([`crate::unwrap`]) is placed in one
//!    atlas ([`crate::texture::AtlasPlan`]) and the charts' detail is baked ([`crate::detail`]).
//! 6. **Drawing order** (integra-detail's `order`): the triangles ordered for the GPU's vertex cache, the
//!    vertices numbered by first use, each within its run (the parts' surface first, cloth last),
//!    so nothing that counts on those runs moves out of them.
//!
//! The [`Report`] is the feedback loop for authors: counts, and warnings about parts nobody can
//! see and decals that land on nothing.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

use integra_math::ease::smoothstep;

use crate::decal::{self, Atlas};
use crate::math::V3;
use crate::recipe::{Material, Model, Op, Skeleton};
use crate::sdf::{FAR, Field, Prim};

/// No decal on this vertex.
pub const NO_DECAL: u8 = u8::MAX;
/// Bit of [`Vertex::material`]: sample the model's [`Textures`] at [`Vertex::uv`].
pub const TEXTURED: u32 = 1 << 16;
/// Bit of [`Vertex::material`] (with [`TEXTURED`]): baked detail. The base colour texture
/// multiplies the material's colour (×[`crate::detail::COLOR_RANGE`]) instead of replacing it.
pub const DETAIL: u32 = 1 << 18;
/// Bit of [`Vertex::material`] (with [`TEXTURED`]): a surface with a grain, whose relief goes on below
/// its maps' texels where they are drawn larger than a pixel (`finer_than_map`, surface/mapped.wgsl). See
/// [`crate::surface::grainy`].
pub const FINE: u32 = 1 << 20;
/// Largest atlas side detail baking aims for (texels are coarsened to fit).
pub const MAX_ATLAS: u32 = 4096;
/// Bit of [`Vertex::material`]: a hair card (see [`crate::hair`]).
pub use crate::hair::HAIR;
use integra_mesh::order;

/// The most grid samples one bake may take (about a 2 m model at 5 mm).
pub const MAX_SAMPLES: usize = 24_000_000;

/// One vertex of a baked model, laid out for the GPU.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    /// Rest-pose position, model space.
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Tangent (xyz) and bitangent sign (w), for normal maps; zero when the vertex has no `uv`.
    pub tangent: [f32; 4],
    /// Where the vertex is in the model's [`Textures`] (meaningful when [`TEXTURED`] is set).
    pub uv: [f32; 2],
    /// Bone indices into the skeleton.
    pub joints: [u8; 4],
    /// Bone weights, summing to 255.
    pub weights: [u8; 4],
    /// Position in the decal's image, 0..1 inside it (may lie outside near its edges).
    pub decal_uv: [f32; 2],
    /// How much the decal shows here (fades out where the surface turns away from it).
    pub decal_fade: f32,
    /// Material index in the low byte, decal index (or [`NO_DECAL`]) in the next, [`TEXTURED`]
    /// in bit 16, [`HAIR`] in bit 17 (then `decal_uv` and `decal_fade` hold strand data),
    /// [`DETAIL`] in bit 18, [`crate::cloth`]'s flag in bit 19. Higher bits are reserved.
    pub material: u32,
    /// Where the vertex turns about when its bones blend (rest pose, model space): its optimised
    /// centre of rotation, see [`crate::deform`].
    pub centre: [f32; 3],
}

/// Per-model surface textures, all the same size and addressed by [`Vertex::uv`]: what baked
/// detail (from the SDF at a finer resolution) and imported meshes (skin) bring. Level 0 only;
/// the renderer builds mip chains. RGBA8 each.
#[derive(Clone, Debug, PartialEq)]
pub struct Textures {
    pub width: u32,
    pub height: u32,
    /// sRGB colour; alpha is coverage (cut-out where 0).
    pub base_color: Vec<u8>,
    /// Linear tangent-space normal, xyz encoded as `n * 0.5 + 0.5`; alpha unused.
    pub normal: Vec<u8>,
    /// Linear: R occlusion, G roughness, B metalness, A subsurface (how much light passes in).
    pub orm: Vec<u8>,
}

impl Vertex {
    pub fn material_index(&self) -> u8 {
        self.material as u8
    }

    pub fn decal_index(&self) -> u8 {
        (self.material >> 8) as u8
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub vertices: usize,
    pub triangles: usize,
    /// Grid samples per axis.
    pub grid: [usize; 3],
    /// Surface vertices each part decided the material of, by part name (a mirrored pair counts
    /// together).
    pub coverage: Vec<(String, usize)>,
    /// Vertices each decal shows on.
    pub decal_coverage: Vec<(String, usize)>,
    /// Imported mesh triangles dropped because parts cover them.
    pub culled: usize,
    /// The vertices made from parts: the first this many of [`Baked::vertices`] (imported meshes'
    /// follow).
    pub part_vertices: usize,
    /// Detail baking: UV charts, texels baked, the texel size used (metres), seam segments.
    pub charts: usize,
    pub texels: usize,
    pub texel: f32,
    pub seams: usize,
    /// Hair cards generated (strips, the scalp cap's included).
    pub hair_cards: usize,
    /// Hair strands the model's groom grows (strand hair).
    pub hair_strands: usize,
    /// Cloth particles simulated, and how many of them are pinned.
    pub cloth_particles: usize,
    pub cloth_pins: usize,
    pub warnings: Vec<String>,
}

/// A model ready to draw: mesh, skeleton, palette and decal atlas.
#[derive(Clone, Debug)]
pub struct Baked {
    pub name: String,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub skeleton: Skeleton,
    pub materials: Vec<Material>,
    pub atlas: Atlas,
    /// Surface textures for vertices flagged [`TEXTURED`].
    pub textures: Option<Textures>,
    /// The same block-compressed, in their place (a model that came so: an asset's, or one
    /// compressed where it was fetched, [`crate::encode`]).
    pub blocks: Option<crate::tiers::Blocks>,
    /// Where each decal is in the atlas: `[u0, v0, u1, v1]`.
    pub decal_rects: Vec<[f32; 4]>,
    /// Rest-pose bounds of the mesh, (min, max).
    pub bounds: (V3, V3),
    /// Simulated garment pieces: [`crate::cloth`]. Their vertices and triangles are the last of
    /// [`Baked::vertices`] and [`Baked::indices`].
    pub cloth: Option<crate::cloth::Cloth>,
    /// Strand hair: the locks [`crate::hair::Groom::strands`] grows strands around when the
    /// model is drawn (its cards are then only the scalp cap).
    pub groom: Option<crate::hair::Groom>,
    /// Its slung bones' gear and what keeps it out of the body ([`crate::sling`]).
    pub slings: Vec<crate::sling::Sling>,
    /// Its levels of detail ([`crate::far`]), finest first: its surface (not its hair cards or
    /// cloth) simplified, over the same vertices.
    pub levels: Vec<crate::far::Level>,
    /// The least share of its strands drawn (`Model::least_strands`).
    pub least_strands: Option<f32>,
    pub report: Report,
}

impl Baked {
    /// A model of `skeleton` alone, with nothing to draw: what a model made without a recipe
    /// starts from.
    pub fn bare(name: impl Into<String>, skeleton: Skeleton) -> Baked {
        Baked {
            name: name.into(),
            vertices: Vec::new(),
            indices: Vec::new(),
            skeleton,
            materials: Vec::new(),
            atlas: Atlas::empty(),
            textures: None,
            blocks: None,
            decal_rects: Vec::new(),
            bounds: (V3::ZERO, V3::ZERO),
            cloth: None,
            groom: None,
            slings: Vec::new(),
            levels: Vec::new(),
            least_strands: None,
            report: Report::default(),
        }
    }
}

pub fn bake(model: &Model) -> Result<Baked, String> {
    let field = Field::new(model);
    // Slung gear moves on its own (`sling`): it is meshed apart from the rest, so it never merges
    // with the body it rests on, and the rest is meshed (and the skin culled under it) as if the
    // gear were not there.
    let on_slung = |p: &Prim| model.slung.contains(&p.part.bone);
    let layers: Vec<Field> =
        if model.slung.is_empty() { Vec::new() } else { vec![field.only(|p| !on_slung(p)), field.only(on_slung)] };
    let body = layers.first().unwrap_or(&field);
    let rasterised = decal::rasterise(&model.decals)?;
    let mut report = Report::default();
    let mut coverage = vec![0usize; field.prims.len()];
    let (mut vertices, mut indices, mut owners) = (Vec::new(), Vec::new(), Vec::new());
    let mut meshed = false;
    for layer in if layers.is_empty() { std::slice::from_ref(&field) } else { &layers[..] } {
        let Some(surface) = layer_surface(model, layer)? else { continue };
        if !meshed {
            report.grid = surface.grid;
            meshed = true;
        }
        let base = vertices.len() as u32;
        indices.extend(surface.indices.iter().map(|i| i + base));
        vertices.extend(surface.vertices);
        owners.extend(surface.owners);
    }
    if !meshed && model.meshes.is_empty() {
        return Err("the model has no `add` parts and no meshes: nothing to bake".into());
    }
    for &owner in &owners {
        if let Some(c) = coverage.get_mut(owner) {
            *c += 1;
        }
    }
    let part_indices = indices.len();

    // Imported meshes join the SDF surface (after it, so its indices stay as they are).
    let imported = crate::imported::bake_meshes(model, body)?;
    let mut sdf_count = vertices.len();
    let base = vertices.len() as u32;
    vertices.extend(imported.vertices);
    indices.extend(imported.indices.iter().map(|i| i + base));
    let mut regions_of = vec![u32::MAX; sdf_count];
    regions_of.extend(imported.vertex_regions);
    // What the meshes cast on their own untextured surface, beside the vertices (1: open).
    let mut occlusion = vec![1.0; sdf_count];
    occlusion.extend(imported.occlusion);
    report.culled = imported.culled;
    report.part_vertices = owners.len();
    // Skinning: clothes follow the skin they are worn on; centres of rotation.
    crate::deform::finish_parts(
        &model.skeleton,
        &mut vertices[..owners.len()],
        &indices[..part_indices],
        &owners,
        &imported.skin,
    );
    // Slung gear moves on its own (`sling`): rigid on its bone, which nothing else follows (not
    // the garment it touches, nor the skin under it).
    if !model.slung.is_empty() {
        for (v, &owner) in vertices.iter_mut().zip(&owners) {
            crate::sling::separate(v, field.prims.get(owner).map(|p| p.part.bone), &model.slung);
        }
    }
    // Hair cards join last; their strand textures are images like the meshes', so they share the
    // atlas and never get detail charts.
    let mut images = imported.regions;
    let mut groom = None;
    let keep = model.keep.as_ref();
    if let Some(hair) = model.hair.as_ref().filter(|_| keep.is_none_or(|k| k.hair)) {
        // What the model wears on the hair's bone (a headband, a mask, a hood) presses the hair
        // under it; what it wears elsewhere (a collar, a scarf) the hair rests on. A part holding
        // the scalp's crown is the head itself (a skull of parts), not something worn, unless it
        // is worn on the body (`skin`: a hood over the whole head).
        let crown = hair.scalp.c + V3::Y * (hair.scalp.r.y * 0.8);
        let worn = |on_head: bool| -> Vec<usize> {
            (0..field.prims.len())
                .filter(|&i| (field.prims[i].part.bone == hair.bone) == on_head)
                .filter(|&i| !on_head || field.prims[i].part.skin.is_some() || field.prims[i].eval(crown) > 0.0)
                .collect()
        };
        let (on_head, elsewhere) = (worn(true), worn(false));
        // A hood (worn on the body over the crown) covers the whole head: nothing passes over it.
        let hooded =
            on_head.iter().any(|&i| field.prims[i].part.skin.is_some() && field.prims[i].eval(crown) < 0.0);
        let distance = |list: &[usize], p: V3| {
            if list.is_empty() { f32::INFINITY } else { field.with_candidates(p, list).distance }
        };
        let gear = |p: V3| distance(&on_head, p);
        let other = |p: V3| distance(&elsewhere, p);
        let cards = crate::hair::bake(hair, &vertices[sdf_count..], &gear, &other, hooded);
        report.hair_cards = cards.stats.cards;
        report.hair_strands = cards.stats.strands;
        groom = cards.groom;
        report.warnings.extend(cards.stats.warnings);
        let base = vertices.len() as u32;
        let first = images.len() as u32;
        vertices.extend(cards.vertices);
        indices.extend(cards.indices.iter().map(|i| i + base));
        regions_of.extend(cards.vertex_regions.iter().map(|r| r + first));
        occlusion.resize(vertices.len(), 1.0);
        images.extend(cards.regions);
    }
    // A beast's coat, carried by its imported mesh (`gltf::MeshGroom`).
    if keep.is_none_or(|k| k.hair) {
        for mesh in model.meshes.iter().filter(|m| m.worn.is_none()) {
            let Some(coat) = &mesh.asset.groom else { continue };
            if groom.is_some() {
                return Err(format!("mesh `{}` carries a coat, and the model has hair already: one groom a model", mesh.name));
            }
            let coat = crate::hair::coat::resolve(coat, &mesh.bones, &mesh.materials)
                .map_err(|e| format!("mesh `{}`: {e}", mesh.name))?;
            report.hair_strands = coat.strand_count();
            groom = Some(coat);
        }
    }
    // The visible surface (not the skin culled under parts, nor hair): what cloth is pinned to and
    // collides with, and what slung gear rests on. An attachment has neither.
    let body: Vec<Vertex> = if (!model.cloth.is_empty() || !model.slung.is_empty()) && keep.is_none() {
        let mut used = vec![false; vertices.len()];
        indices.iter().for_each(|&i| used[i as usize] = true);
        vertices.iter().zip(&used).filter(|(v, u)| **u && v.material & HAIR == 0).map(|(v, _)| *v).collect()
    } else {
        Vec::new()
    };
    let mut slings = Vec::new();
    if !model.slung.is_empty() && keep.is_none() {
        let built = crate::sling::build(model, &body)?;
        report.warnings.extend(built.warnings);
        slings = built.slings;
    }
    // Cloth joins after the hair: panels pinned to the surface baked so far.
    let mut cloth = None;
    if !model.cloth.is_empty() && keep.is_none() {
        let built = crate::cloth::build(model, &body);
        report.warnings.extend(built.warnings);
        let base = vertices.len() as u32;
        regions_of.extend(std::iter::repeat_n(u32::MAX, built.vertices.len()));
        vertices.extend(built.vertices);
        occlusion.resize(vertices.len(), 1.0);
        indices.extend(built.indices.iter().map(|i| i + base));
        cloth = Some(built.cloth);
    }
    for (c, painted) in coverage.iter_mut().zip(&imported.painted) {
        *c += painted;
    }
    let mut materials = model.materials.clone();
    for (m, color) in imported.colors {
        if let Some(material) = materials.get_mut(m as usize) {
            material.color = color;
            material.outline = color.map(|c| c * 0.22);
        }
    }
    // An attachment: only what it keeps (its hair cards, the parts it names) is left, with the
    // images those use; the rest shaped it and goes.
    let mut decals = model.decals.clone();
    let mut atlas = rasterised.atlas;
    let mut decal_rects = rasterised.rects;
    if let Some(keep) = keep {
        let kept: Vec<bool> = (0..vertices.len())
            .map(|i| match owners.get(i) {
                Some(&prim) => field.prims.get(prim).is_some_and(|p| keep.part(&p.part.name)),
                None => keep.hair && vertices[i].material & HAIR != 0,
            })
            .collect();
        let triangles: Vec<u32> =
            indices.chunks_exact(3).filter(|t| t.iter().all(|&i| kept[i as usize])).flatten().copied().collect();
        indices = triangles;
        report.part_vertices = compact(&mut vertices, &mut indices, &mut regions_of, owners.len());
        sdf_count = report.part_vertices;
        // What is kept (parts, hair) is no mesh's surface: open.
        occlusion = vec![1.0; vertices.len()];
        let mut used = vec![false; images.len()];
        regions_of.iter().filter(|&&r| r != u32::MAX).for_each(|&r| used[r as usize] = true);
        let mut renumber = vec![u32::MAX; images.len()];
        let mut left = Vec::new();
        for (i, image) in images.into_iter().enumerate() {
            if used[i] {
                renumber[i] = left.len() as u32;
                left.push(image);
            }
        }
        images = left;
        regions_of.iter_mut().filter(|r| **r != u32::MAX).for_each(|r| *r = renumber[*r as usize]);
        // Decals that land on nothing kept are left out of its atlas.
        let mut shown = vec![false; decals.len()];
        vertices.iter().filter(|v| v.decal_index() != NO_DECAL).for_each(|v| shown[v.decal_index() as usize] = true);
        if shown.iter().any(|s| !s) {
            let mut renumber = vec![NO_DECAL; decals.len()];
            let mut left = Vec::new();
            for (i, decal) in decals.into_iter().enumerate() {
                if shown[i] {
                    renumber[i] = left.len() as u8;
                    left.push(decal);
                }
            }
            decals = left;
            for v in &mut vertices {
                let d = v.decal_index();
                if d != NO_DECAL {
                    v.material = (v.material & !(0xff << 8)) | (renumber[d as usize] as u32) << 8;
                }
            }
            let again = decal::rasterise(&decals)?;
            (atlas, decal_rects) = (again.atlas, again.rects);
        }
    }
    let textures = surface_textures(
        model,
        &field,
        &mut vertices,
        &mut indices,
        &regions_of,
        &occlusion,
        sdf_count,
        &images,
        &mut report,
    );
    if let Some(cloth) = &mut cloth {
        crate::cloth::finish(cloth, &mut vertices, &mut indices);
        report.cloth_particles = cloth.particles.len();
        report.cloth_pins = cloth.pins();
    }
    draw_order(&mut vertices, &mut indices, report.part_vertices, cloth.as_mut());
    let surface: Vec<u32> = indices[..cloth.as_ref().map_or(indices.len(), |c| c.first_index as usize)]
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|t| vertices[t[0] as usize].material & HAIR == 0)
        .flatten()
        .copied()
        .collect();
    let mut levels = crate::far::build(&vertices, &surface);
    // Made bigger as a whole (`Model::scale`): everything here measured in metres is the scale's.
    let mut skeleton = model.skeleton.clone();
    if model.scale != 1.0 {
        if groom.is_some() {
            return Err("`scale` cannot make strand hair bigger: its strands keep lengths of their own".into());
        }
        let s = model.scale;
        for v in &mut vertices {
            v.position = v.position.map(|c| c * s);
            v.centre = v.centre.map(|c| c * s);
        }
        for bone in &mut skeleton.bones {
            bone.at = bone.at * s;
        }
        levels.iter_mut().for_each(|level| level.error *= s);
    }

    let mut decal_coverage = vec![0usize; decals.len()];
    let (mut min, mut max) = (V3::splat(FAR), V3::splat(-FAR));
    for v in &vertices {
        let p = V3::from(v.position);
        min = min.min(p);
        max = max.max(p);
        let d = v.decal_index();
        let [u, w] = v.decal_uv;
        if d != NO_DECAL && (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&w) && v.decal_fade > 0.5 {
            decal_coverage[d as usize] += 1;
        }
    }
    if vertices.is_empty() {
        (min, max) = (V3::ZERO, V3::ZERO);
    }

    // Coverage by part name: a part and its mirrored copy count together. Only the recipe's own
    // parts warn: an outfit covering parts of an included body is the point of including it.
    let mut own = Vec::new();
    for (i, prim) in field.prims.iter().enumerate() {
        let name = prim.part.name.trim_end_matches(" (mirrored)").to_string();
        let counts = prim.part.material.is_some() && prim.part.op != Op::Intersect;
        match report.coverage.iter_mut().find(|(n, _)| *n == name) {
            Some(entry) => entry.1 += coverage[i],
            None if counts => {
                report.coverage.push((name.clone(), coverage[i]));
                if prim.part.file == model.file {
                    own.push(name);
                }
            }
            None => {}
        }
    }
    for (name, count) in &report.coverage {
        if *count == 0 && own.contains(name) {
            report.warnings.push(format!(
                "part `{name}` decides no visible surface: hidden inside other parts, painted over, or (paint) not touching the surface"
            ));
        }
    }
    for (decal, count) in decals.iter().zip(&decal_coverage) {
        report.decal_coverage.push((decal.name.clone(), *count));
        if *count == 0 {
            report.warnings.push(format!(
                "decal `{}` shows on no surface: check `at`, `facing`, `depth` and `materials`",
                decal.name
            ));
        }
    }
    report.vertices = vertices.len();
    report.triangles = indices.len() / 3;

    Ok(Baked {
        name: model.name.clone(),
        vertices,
        indices,
        skeleton,
        materials,
        atlas,
        textures,
        blocks: None,
        decal_rects,
        bounds: (min, max),
        cloth,
        groom,
        slings,
        levels,
        least_strands: model.least_strands,
        report,
    })
}

/// The SDF surface one field makes (a model's parts, or a layer of them: [`Field::only`]).
struct LayerSurface {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    /// Per vertex, the part that decided it (its index in the field's prims).
    owners: Vec<usize>,
    /// The sampling grid's size.
    grid: [usize; 3],
}

/// Steps 1 to 4 of baking for `field`: sample it, mesh its surface, split along materials, give
/// each vertex its attributes. `None` if nothing in it adds material.
fn layer_surface(model: &Model, field: &Field) -> Result<Option<LayerSurface>, String> {
    let res = model.resolution;
    let Some((lo, hi)) = field.bounds() else { return Ok(None) };
    let origin = lo - V3::splat(res * 2.0);
    let size = hi + V3::splat(res * 2.0) - origin;
    // (Saturating: a big part at a fine resolution has more than an integer holds.)
    let n = [size.x, size.y, size.z].map(|s| ((s / res).ceil() as usize).saturating_add(1));
    if n[0].saturating_mul(n[1]).saturating_mul(n[2]) > MAX_SAMPLES {
        return Err(format!(
            "{}×{}×{} grid samples at resolution {res} m is too many; use a coarser resolution",
            n[0], n[1], n[2]
        ));
    }
    let grid = Grid { origin, res, n };
    let values = sample_grid(field, &grid);
    let (mut positions, triangles) = surface_nets(&grid, &values);
    for p in &mut positions {
        *p = project(field, *p, res);
    }

    let mut mesh = MaterialMesh::new(field, positions);
    for [a, b, c] in triangles {
        mesh.add_triangle(a, b, c);
    }

    let mut vertices = Vec::with_capacity(mesh.positions.len());
    let mut owners = Vec::with_capacity(mesh.positions.len());
    for (i, &p) in mesh.positions.iter().enumerate() {
        owners.push(field.sample(p).dominant);
        let material = mesh.materials[i];
        let normal = field.gradient(p, res * 0.25).normalize();
        let normal = if normal == V3::ZERO { V3::Y } else { normal };
        let (joints, weights) = quantise_weights(&field.weights(p));
        let mut vertex = Vertex {
            position: p.to_array(),
            normal: normal.to_array(),
            tangent: [0.0; 4],
            uv: [0.0; 2],
            joints,
            weights,
            decal_uv: [0.0, 0.0],
            decal_fade: 0.0,
            material: material as u32 | (NO_DECAL as u32) << 8,
            centre: p.to_array(),
        };
        if let Some((d, uv, fade)) = decal_at(model, p, normal, material) {
            vertex.decal_uv = uv;
            vertex.decal_fade = fade;
            vertex.material = material as u32 | (d as u32) << 8;
        }
        vertices.push(vertex);
    }
    Ok(Some(LayerSurface { vertices, indices: mesh.indices, owners, grid: n }))
}

/// Load the recipe at `path` and bake it.
pub fn bake_file(path: &str, files: &dyn crate::Files) -> Result<Baked, String> {
    let model = crate::recipe::load(path, files).map_err(|e| e.to_string())?;
    bake(&model).map_err(|e| format!("{path}: {e}"))
}

/// The mesh in drawing order: the triangles before the cloth's and the cloth's each ordered for
/// the vertex cache, every vertex renumbered by first use within its run (the first `parts`, as
/// [`Report::part_vertices`] promises; the rest; the cloth's, from [`crate::cloth::Cloth`]'s
/// first vertex, its render entries moved with them).
fn draw_order(vertices: &mut Vec<Vertex>, indices: &mut [u32], parts: usize, cloth: Option<&mut crate::cloth::Cloth>) {
    let n = vertices.len();
    let (first_vertex, first_index) =
        cloth.as_ref().map_or((n, indices.len()), |c| (c.first_vertex as usize, c.first_index as usize));
    let spans = [parts.min(first_vertex), first_vertex, n];
    let Some(remap) = order::order(indices, &[first_index, indices.len()], n, &spans) else { return };
    order::permute(vertices, &remap);
    if let Some(cloth) = cloth {
        let first = first_vertex as u32;
        let mut render = cloth.render.clone();
        for (k, r) in cloth.render.iter().enumerate() {
            render[(remap[first_vertex + k] - first) as usize] = *r;
        }
        cloth.render = render;
    }
}

/// Drop the vertices no triangle uses, keeping their order (and `regions_of` beside them); the
/// first `parts` are the parts' surface: returns how many of those are left.
fn compact(vertices: &mut Vec<Vertex>, indices: &mut [u32], regions_of: &mut Vec<u32>, parts: usize) -> usize {
    let mut used = vec![false; vertices.len()];
    indices.iter().for_each(|&i| used[i as usize] = true);
    let mut remap = vec![u32::MAX; vertices.len()];
    let mut kept = 0;
    let mut parts_left = 0;
    for i in 0..vertices.len() {
        if used[i] {
            remap[i] = kept as u32;
            vertices[kept] = vertices[i];
            regions_of[kept] = regions_of[i];
            kept += 1;
            if i < parts {
                parts_left = kept;
            }
        }
    }
    vertices.truncate(kept);
    regions_of.truncate(kept);
    indices.iter_mut().for_each(|i| *i = remap[*i as usize]);
    parts_left
}

// ---- 5. textures ---------------------------------------------------------------------------------

/// Place image regions and detail charts in one atlas, bake the charts, and point vertices at
/// them (detail vertices split along chart borders; unused vertices dropped).
#[allow(clippy::too_many_arguments)]
fn surface_textures(
    model: &Model,
    field: &Field,
    vertices: &mut Vec<Vertex>,
    indices: &mut [u32],
    regions_of: &[u32],
    occlusion: &[f32],
    sdf_count: usize,
    images: &[crate::texture::Region],
    report: &mut Report,
) -> Option<Textures> {
    use crate::texture::AtlasPlan;
    let mut plan = AtlasPlan::default();
    let image_ids: Vec<_> = images.iter().map(|r| plan.request(r.base_color.width, r.base_color.height)).collect();

    // The untextured surface, if detail is on.
    let detail = model.detail.filter(|_| field.has_surface() || !model.meshes.is_empty());
    let mut chosen: Vec<usize> = Vec::new();
    if detail.is_some() {
        chosen = (0..indices.len() / 3)
            .filter(|&t| (0..3).all(|k| regions_of[indices[t * 3 + k] as usize] == u32::MAX))
            .collect();
    }
    let positions: Vec<V3> = vertices.iter().map(|v| V3::from(v.position)).collect();
    let triangles: Vec<[u32; 3]> =
        chosen.iter().map(|&t| [indices[t * 3], indices[t * 3 + 1], indices[t * 3 + 2]]).collect();
    let mut texel = detail.map_or(0.0, |d| d.texel);
    let (layout, unwrap, chart_ids) = loop {
        let unwrap = crate::unwrap::unwrap(&positions, &triangles, texel.max(1e-4));
        let mut plan = plan.clone();
        let ids: Vec<_> = unwrap.charts.iter().map(|c| plan.request(c.size[0], c.size[1])).collect();
        if plan.is_empty() {
            return None;
        }
        let layout = plan.pack(MAX_ATLAS);
        let side = layout.width.max(layout.height);
        if side <= MAX_ATLAS || unwrap.charts.is_empty() || texel >= 0.02 {
            break (layout, unwrap, ids);
        }
        texel *= (side as f32 / MAX_ATLAS as f32) * 1.03;
    };
    let mut textures = layout.blank();
    for (region, &id) in images.iter().zip(&image_ids) {
        layout.blit(&mut textures, id, region);
    }
    for (v, &r) in vertices.iter_mut().zip(regions_of) {
        if r != u32::MAX {
            v.uv = layout.uv(image_ids[r as usize], v.uv);
        }
    }
    if let Some(settings) = detail
        && !unwrap.charts.is_empty()
    {
        let normals: Vec<V3> = vertices.iter().map(|v| V3::from(v.normal)).collect();
        let materials: Vec<u8> = vertices.iter().map(|v| v.material_index()).collect();
        let sdf: Vec<bool> = (0..vertices.len()).map(|i| i < sdf_count).collect();
        let surface = crate::detail::Surface {
            positions: &positions,
            normals: &normals,
            materials: &materials,
            sdf: &sdf,
            occlusion,
            triangles: &triangles,
        };
        let (texels, seams) =
            crate::detail::bake(model, field, &surface, &unwrap, texel, &settings, &layout, &chart_ids, &mut textures);
        report.charts = unwrap.charts.len();
        report.texels = texels;
        report.texel = texel;
        report.seams = seams;

        // Chart vertices: copies of their source with atlas UVs and the chart's tangent.
        let grainy: Vec<bool> = model.materials.iter().map(|m| crate::surface::grainy(&m.detail)).collect();
        let first = vertices.len() as u32;
        for cv in &unwrap.vertices {
            let chart = &unwrap.charts[cv.chart as usize];
            let mut v = vertices[cv.source as usize];
            let local = [cv.uv[0] / chart.size[0] as f32, cv.uv[1] / chart.size[1] as f32];
            v.uv = layout.uv(chart_ids[cv.chart as usize], local);
            let tangent = chart.tangent(V3::from(v.normal));
            v.tangent = [tangent.x, tangent.y, tangent.z, 1.0];
            let fine = if grainy.get((v.material & 0xff) as usize) == Some(&true) { FINE } else { 0 };
            v.material |= TEXTURED | DETAIL | fine;
            vertices.push(v);
        }
        for (k, &t) in chosen.iter().enumerate() {
            for c in 0..3 {
                indices[t * 3 + c] = first + unwrap.triangles[k][c];
            }
        }
        // Drop vertices nothing uses any more, keeping order, but the parts' surface (its chart
        // copies included) first, as [`Report::part_vertices`] promises.
        let mut used = vec![false; vertices.len()];
        indices.iter().for_each(|&i| used[i as usize] = true);
        let is_part = |i: usize| match i.checked_sub(first as usize) {
            Some(k) => (unwrap.vertices[k].source as usize) < sdf_count,
            None => i < sdf_count,
        };
        let mut remap = vec![u32::MAX; vertices.len()];
        let mut kept = Vec::with_capacity(vertices.len());
        for part in [true, false] {
            for (i, v) in vertices.iter().enumerate() {
                if used[i] && is_part(i) == part {
                    remap[i] = kept.len() as u32;
                    kept.push(*v);
                }
            }
            if part {
                report.part_vertices = kept.len();
            }
        }
        *vertices = kept;
        indices.iter_mut().for_each(|i| *i = remap[*i as usize]);
    }
    Some(textures)
}

// ---- 1. sampling --------------------------------------------------------------------------------

struct Grid {
    origin: V3,
    res: f32,
    n: [usize; 3],
}

impl Grid {
    fn point(&self, i: usize, j: usize, k: usize) -> V3 {
        self.origin + V3::new(i as f32, j as f32, k as f32) * self.res
    }

    fn index(&self, i: usize, j: usize, k: usize) -> usize {
        (k * self.n[1] + j) * self.n[0] + i
    }
}

const BLOCK: usize = 8;

fn sample_grid(field: &Field, grid: &Grid) -> Vec<f32> {
    let mut values = vec![FAR; grid.n[0] * grid.n[1] * grid.n[2]];
    let blocks = grid.n.map(|n| n.div_ceil(BLOCK));
    for bk in 0..blocks[2] {
        for bj in 0..blocks[1] {
            for bi in 0..blocks[0] {
                let start = [bi * BLOCK, bj * BLOCK, bk * BLOCK];
                let end = [0, 1, 2].map(|a| (start[a] + BLOCK).min(grid.n[a]));
                let lo = grid.point(start[0], start[1], start[2]);
                let hi = grid.point(end[0] - 1, end[1] - 1, end[2] - 1);
                let centre = (lo + hi) * 0.5;
                let candidates = field.candidates(centre, (hi - lo).length() * 0.5);
                if !candidates.iter().any(|&c| field.prims[c].part.op == Op::Add) {
                    continue;
                }
                for k in start[2]..end[2] {
                    for j in start[1]..end[1] {
                        for i in start[0]..end[0] {
                            let d = field.with_candidates(grid.point(i, j, k), &candidates).distance;
                            // A sample exactly on the surface makes the cells on both sides
                            // project to one point (a zero-area fold): nudge it outside.
                            let nudge = grid.res * 1e-3;
                            values[grid.index(i, j, k)] = if d.abs() < nudge { nudge } else { d };
                        }
                    }
                }
            }
        }
    }
    values
}

// ---- 2. surface nets ----------------------------------------------------------------------------

/// The surface-nets step of [`bake`] on its own, for the performance guards (`bench/`): `values`
/// samples a field on an `n[0]`×`n[1]`×`n[2]` grid of points `origin + (i, j, k) * res`, x
/// fastest, negative inside. Returns the vertices (one per cell the surface crosses) and the
/// outward-facing triangles (two per grid edge the surface crosses).
pub fn surface_nets_grid(n: [usize; 3], origin: V3, res: f32, values: &[f32]) -> (Vec<V3>, Vec<[u32; 3]>) {
    surface_nets(&Grid { origin, res, n }, values)
}

fn surface_nets(grid: &Grid, values: &[f32]) -> (Vec<V3>, Vec<[u32; 3]>) {
    let [nx, ny, nz] = grid.n;
    let cells = [nx - 1, ny - 1, nz - 1];
    let cell_index = |i: usize, j: usize, k: usize| (k * cells[1] + j) * cells[0] + i;
    let mut cell_vertex = vec![u32::MAX; cells[0] * cells[1] * cells[2]];
    let mut positions = Vec::new();
    let value = |i: usize, j: usize, k: usize| values[grid.index(i, j, k)];

    for k in 0..cells[2] {
        for j in 0..cells[1] {
            for i in 0..cells[0] {
                let corner = |c: usize| (i + (c & 1), j + ((c >> 1) & 1), k + ((c >> 2) & 1));
                let v: [f32; 8] = std::array::from_fn(|c| {
                    let (a, b, cc) = corner(c);
                    value(a, b, cc)
                });
                let inside = v.iter().filter(|x| **x < 0.0).count();
                if inside == 0 || inside == 8 {
                    continue;
                }
                let mut sum = V3::ZERO;
                let mut count = 0.0;
                for c0 in 0..8 {
                    for bit in [1, 2, 4] {
                        let c1 = c0 | bit;
                        if c0 & bit != 0 || (v[c0] < 0.0) == (v[c1] < 0.0) {
                            continue;
                        }
                        let t = v[c0] / (v[c0] - v[c1]);
                        let (a0, b0, d0) = corner(c0);
                        let (a1, b1, d1) = corner(c1);
                        sum += grid.point(a0, b0, d0).lerp(grid.point(a1, b1, d1), t);
                        count += 1.0;
                    }
                }
                cell_vertex[cell_index(i, j, k)] = positions.len() as u32;
                positions.push(sum / count);
            }
        }
    }

    let mut triangles = Vec::new();
    let vertex = |i: usize, j: usize, k: usize| cell_vertex[cell_index(i, j, k)];
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let inside = value(i, j, k) < 0.0;
                // Edge along +x: the four cells around it, counter-clockwise seen from +x.
                if i + 1 < nx
                    && j >= 1
                    && k >= 1
                    && j < cells[1]
                    && k < cells[2]
                    && inside != (value(i + 1, j, k) < 0.0)
                {
                    let quad = [vertex(i, j - 1, k - 1), vertex(i, j, k - 1), vertex(i, j, k), vertex(i, j - 1, k)];
                    emit_quad(&positions, quad, inside, &mut triangles);
                }
                // Edge along +y, counter-clockwise seen from +y.
                if j + 1 < ny
                    && i >= 1
                    && k >= 1
                    && i < cells[0]
                    && k < cells[2]
                    && inside != (value(i, j + 1, k) < 0.0)
                {
                    let quad = [vertex(i - 1, j, k - 1), vertex(i - 1, j, k), vertex(i, j, k), vertex(i, j, k - 1)];
                    emit_quad(&positions, quad, inside, &mut triangles);
                }
                // Edge along +z, counter-clockwise seen from +z.
                if k + 1 < nz
                    && i >= 1
                    && j >= 1
                    && i < cells[0]
                    && j < cells[1]
                    && inside != (value(i, j, k + 1) < 0.0)
                {
                    let quad = [vertex(i - 1, j - 1, k), vertex(i, j - 1, k), vertex(i, j, k), vertex(i - 1, j, k)];
                    emit_quad(&positions, quad, inside, &mut triangles);
                }
            }
        }
    }
    (positions, triangles)
}

/// Two triangles for a quad, split along its shorter diagonal. `forward`: the quad's listed order
/// faces outwards (the edge starts inside).
fn emit_quad(positions: &[V3], quad: [u32; 4], forward: bool, out: &mut Vec<[u32; 3]>) {
    if quad.contains(&u32::MAX) {
        return;
    }
    let [a, b, c, d] = if forward { quad } else { [quad[3], quad[2], quad[1], quad[0]] };
    let p = |i: u32| positions[i as usize];
    if (p(a) - p(c)).length() <= (p(b) - p(d)).length() {
        out.push([a, b, c]);
        out.push([a, c, d]);
    } else {
        out.push([a, b, d]);
        out.push([b, c, d]);
    }
}

/// Pull a vertex onto the surface (Newton steps along the gradient), at most one cell away.
fn project(field: &Field, start: V3, res: f32) -> V3 {
    let mut p = start;
    for _ in 0..3 {
        let d = field.distance(p);
        if d.abs() < res * 1e-3 {
            break;
        }
        let g = field.gradient(p, res * 0.25);
        let g2 = g.dot(g);
        if g2 < 1e-8 {
            break;
        }
        p = p - g * (d / g2);
    }
    let moved = p - start;
    if moved.length() > res { start + moved.normalize() * res } else { p }
}

// ---- 3. material boundaries ---------------------------------------------------------------------

struct MaterialMesh<'a> {
    field: &'a Field,
    positions: Vec<V3>,
    materials: Vec<u8>,
    indices: Vec<u32>,
    /// Where the material changes along an edge (keyed by its sorted vertex pair).
    crossings: HashMap<(u32, u32), V3>,
    /// The vertex for a crossing on one side: (edge, material) → index.
    split_vertices: HashMap<(u32, u32, u8), u32>,
}

impl<'a> MaterialMesh<'a> {
    fn new(field: &'a Field, positions: Vec<V3>) -> Self {
        let materials = positions.iter().map(|&p| material(field, p)).collect();
        MaterialMesh {
            field,
            positions,
            materials,
            indices: Vec::new(),
            crossings: HashMap::new(),
            split_vertices: HashMap::new(),
        }
    }

    fn push_vertex(&mut self, p: V3, m: u8) -> u32 {
        self.positions.push(p);
        self.materials.push(m);
        (self.positions.len() - 1) as u32
    }

    /// The vertex where the material changes on edge `u`–`v`, on the side of material `m`.
    fn crossing(&mut self, u: u32, v: u32, m: u8) -> u32 {
        let key = (u.min(v), u.max(v));
        if let Some(&i) = self.split_vertices.get(&(key.0, key.1, m)) {
            return i;
        }
        let point = match self.crossings.get(&key) {
            Some(&p) => p,
            None => {
                let (from, to) = (self.positions[key.0 as usize], self.positions[key.1 as usize]);
                let start = self.materials[key.0 as usize];
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..14 {
                    let mid = (lo + hi) * 0.5;
                    if material(self.field, from.lerp(to, mid)) == start {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let p = from.lerp(to, (lo + hi) * 0.5);
                self.crossings.insert(key, p);
                p
            }
        };
        let i = self.push_vertex(point, m);
        self.split_vertices.insert((key.0, key.1, m), i);
        i
    }

    /// Append a triangle unless two of its corners coincide (a crossing that landed on a corner).
    fn emit(&mut self, t: [u32; 3]) {
        let p = |i: u32| self.positions[i as usize];
        let [a, b, c] = t.map(p);
        let tiny = 1e-7;
        if (a - b).length() > tiny && (b - c).length() > tiny && (c - a).length() > tiny {
            self.indices.extend_from_slice(&t);
        }
    }

    fn add_triangle(&mut self, a: u32, b: u32, c: u32) {
        let m = |s: &Self, i: u32| s.materials[i as usize];
        let (ma, mb, mc) = (m(self, a), m(self, b), m(self, c));
        if ma == mb && mb == mc {
            self.emit([a, b, c]);
            return;
        }
        if ma != mb && mb != mc && ma != mc {
            let g = (self.positions[a as usize] + self.positions[b as usize] + self.positions[c as usize]) / 3.0;
            for (v, next, prev) in [(a, b, c), (b, c, a), (c, a, b)] {
                let mv = m(self, v);
                let to_next = self.crossing(v, next, mv);
                let to_prev = self.crossing(prev, v, mv);
                let centre = self.push_vertex(g, mv);
                self.emit([v, to_next, centre]);
                self.emit([v, centre, to_prev]);
            }
            return;
        }
        // Two corners share a material: rotate so they are `a` and `b`, the odd one `c`.
        let (a, b, c) = if ma == mb {
            (a, b, c)
        } else if mb == mc {
            (b, c, a)
        } else {
            (c, a, b)
        };
        let (mab, mc) = (m(self, a), m(self, c));
        let (ca_ab, bc_ab) = (self.crossing(c, a, mab), self.crossing(b, c, mab));
        let (ca_c, bc_c) = (self.crossing(c, a, mc), self.crossing(b, c, mc));
        self.emit([a, b, bc_ab]);
        self.emit([a, bc_ab, ca_ab]);
        self.emit([ca_c, bc_c, c]);
    }
}

fn material(field: &Field, p: V3) -> u8 {
    let m = field.sample(p).material;
    if m == u8::MAX { 0 } else { m }
}

// ---- 4. attributes ------------------------------------------------------------------------------

pub(crate) fn quantise_weights(weights: &[(usize, f32)]) -> ([u8; 4], [u8; 4]) {
    let mut joints = [0u8; 4];
    let mut quantised = [0u8; 4];
    let mut total = 0u32;
    for (slot, &(bone, w)) in weights.iter().take(4).enumerate() {
        joints[slot] = bone as u8;
        quantised[slot] = (w * 255.0).round() as u8;
        total += quantised[slot] as u32;
    }
    // Make them sum to exactly 255, adjusting the largest.
    quantised[0] = (quantised[0] as i32 + 255 - total as i32).clamp(0, 255) as u8;
    (joints, quantised)
}

/// The decal covering `p` (on a surface of `material` facing `normal`): index, image coordinates
/// and fade. Where several could, the one `p` is most inside of wins.
pub(crate) fn decal_at(model: &Model, p: V3, normal: V3, material: u8) -> Option<(u8, [f32; 2], f32)> {
    let mut best: Option<(u8, [f32; 2], f32, f32)> = None;
    for (i, d) in model.decals.iter().enumerate() {
        if d.materials & (1 << material) == 0 {
            continue;
        }
        let local = p - d.origin;
        if local.dot(d.facing).abs() > d.depth {
            continue;
        }
        let u = local.dot(d.right) / d.size[0] + 0.5;
        let v = 0.5 - local.dot(d.up) / d.size[1];
        if !(-0.25..=1.25).contains(&u) || !(-0.25..=1.25).contains(&v) {
            continue;
        }
        let fade = smoothstep(0.05, 0.4, normal.dot(d.facing));
        // An edge-on or back-facing projector must not displace a visible one merely
        // because this vertex lies closer to its image's centre (e.g. adjacent crate faces).
        if fade <= 0.0 {
            continue;
        }
        // How far inside the image (negative: outside it).
        let inside = u.min(1.0 - u).min(v).min(1.0 - v);
        if best.is_none_or(|b| inside > b.3) {
            best = Some((i as u8, [u, v], fade, inside));
        }
    }
    best.map(|(i, uv, fade, _)| (i, uv, fade))
}

#[cfg(test)]
mod tests;
