//! Meshes and textures from data (integra-model): extracting a surface from a sampled field (how
//! every recipe's SDF becomes a mesh), importing a sculpted body from its `.glb`, and
//! packing many images into one texture atlas (detail charts, hair strands, glyphs).

use integra_model::bake::{Textures, surface_nets_grid};
use integra_model::gltf::{Image, parse_glb};
use integra_model::math::V3;
use integra_model::texture::{AtlasPlan, PADDING, Region};
use serde_json::{Value, json};

use crate::{Agree, Case, Rng, Workload, fixture, param};

/// A sculpted human body (the bench's fixture: Shinobi Society's base body, built from MakeHuman
/// data): a skinned mesh (9 primitives, 36 520 triangles, 28 joints, 45 morph targets) with six
/// embedded images.
pub const BODY: &str = "characters/body.glb";

pub fn cases() -> Vec<Case> {
    vec![
        Case {
            id: "mesh.isosurface",
            title: "extract the surface of 16 overlapping spheres sampled on a 64³ grid (check: triangles, within 2%)",
            mechanism: "integra-model bake::surface_nets_grid (surface nets)",
            params: json!({ "resolution": 64, "spheres": 16 }),
            // Surface nets (integra) and marching cubes (three) are different algorithms, but on a
            // closed surface both make two triangles per grid edge the surface crosses: surface
            // nets one quad per crossed edge, marching cubes one vertex per crossed edge and (by
            // Euler's formula) about twice as many triangles as vertices. So their triangle counts
            // agree to within a few percent on the same field (here 17 688 against 17 668).
            agree: Agree::Relative(0.02),
            integra: |p| Box::new(Isosurface::new(p)),
        },
        Case {
            id: "mesh.gltf",
            title: "import a sculpted body (body.glb, 3.7 MB: skinned, 45 morph targets) from its bytes, images left encoded",
            mechanism: "integra-model gltf::parse_glb",
            params: json!({}),
            agree: Agree::Exact,
            integra: |_| Box::new(Gltf { bytes: fixture::bytes(BODY) }),
        },
        Case {
            id: "mesh.atlas_pack",
            title: "place 500 regions of 8–96 texels (padded) in one texture atlas",
            mechanism: "integra-model texture::AtlasPlan::pack",
            params: json!({ "regions": 500, "min": 8, "max": 96, "max_side": 4096 }),
            agree: Agree::Exact,
            integra: |p| Box::new(AtlasPack { sizes: atlas_sizes(p), max_side: param(p, "max_side") as u32 }),
        },
        Case {
            id: "mesh.atlas",
            title: "build a texture atlas of 500 images of 8–96 texels: place them and copy their texels in",
            mechanism: "integra-model texture::AtlasPlan::pack + AtlasLayout::blit",
            params: json!({ "regions": 500, "min": 8, "max": 96, "max_side": 4096 }),
            agree: Agree::Exact,
            integra: |p| Box::new(Atlas::new(p)),
        },
    ]
}

pub fn fixture_json(name: &str) -> Option<String> {
    match name {
        // The field of `mesh.isosurface` (x fastest, negative inside), for three's marching cubes.
        "mesh.field" => {
            let case = cases().into_iter().find(|c| c.id == "mesh.isosurface")?;
            serde_json::to_string(&field(&case.params)).ok()
        }
        _ => None,
    }
}

// ---- isosurface ---------------------------------------------------------------------------------

/// The isosurface grid spans `[-1, 1)` on every axis, `resolution` points along each, as three's
/// `MarchingCubes` lays its field out (point `i` at `-1 + 2 i / resolution`).
pub fn grid(p: &Value) -> ([usize; 3], V3, f32) {
    let n = param(p, "resolution");
    ([n; 3], V3::splat(-1.0), 2.0 / n as f32)
}

/// The signed distance to a union of spheres (from [`Rng`], all well inside the grid, so neither
/// algorithm's border handling matters), sampled on [`grid`]: negative inside.
pub fn field(p: &Value) -> Vec<f32> {
    let (n, origin, res) = grid(p);
    let mut rng = Rng::new(7);
    let spheres: Vec<(V3, f32)> = (0..param(p, "spheres"))
        .map(|_| {
            let c = V3::new(rng.range(-0.5, 0.5) as f32, rng.range(-0.5, 0.5) as f32, rng.range(-0.5, 0.5) as f32);
            (c, rng.range(0.12, 0.28) as f32)
        })
        .collect();
    let mut values = Vec::with_capacity(n[0] * n[1] * n[2]);
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                let at = origin + V3::new(i as f32, j as f32, k as f32) * res;
                values.push(spheres.iter().map(|&(c, r)| (at - c).length() - r).fold(f32::MAX, f32::min));
            }
        }
    }
    values
}

/// Extraction only: the field is sampled once in setup, as three's side gets it.
struct Isosurface {
    grid: ([usize; 3], V3, f32),
    values: Vec<f32>,
}

impl Isosurface {
    fn new(p: &Value) -> Isosurface {
        Isosurface { grid: grid(p), values: field(p) }
    }
}

impl Workload for Isosurface {
    fn run(&mut self) -> f64 {
        let (n, origin, res) = self.grid;
        let (_, triangles) = surface_nets_grid(n, origin, res, &self.values);
        triangles.len() as f64
    }
}

// ---- glTF ---------------------------------------------------------------------------------------

/// The whole import: header, JSON, every accessor decoded (positions, UVs, joints, weights,
/// indices, morph targets), the skeleton and materials. Images are copied out still encoded
/// (integra decodes them only when a model's textures are built), so no engine decodes them.
struct Gltf {
    bytes: Vec<u8>,
}

impl Workload for Gltf {
    fn run(&mut self) -> f64 {
        parse_glb(&self.bytes).expect("body.glb parses").triangles() as f64
    }
}

// ---- atlas --------------------------------------------------------------------------------------

/// Region sizes, `min..=max` texels on each side, from [`Rng`] (`js/cases/mesh.mjs` draws the same).
pub fn atlas_sizes(p: &Value) -> Vec<[u32; 2]> {
    let (lo, hi) = (param(p, "min"), param(p, "max"));
    let mut rng = Rng::new(11);
    (0..param(p, "regions"))
        .map(|_| [lo + rng.below(hi - lo + 1), lo + rng.below(hi - lo + 1)].map(|v| v as u32))
        .collect()
}

/// A colour per region, so the copies are not all of one value.
pub fn atlas_colour(i: usize) -> [u8; 4] {
    [(i * 37) as u8, (i * 91) as u8, (i * 53) as u8, 255]
}

/// Regions of a packed atlas that lie wholly inside it, when it fits `max_side`.
fn placed(width: u32, height: u32, max_side: u32, rects: impl Iterator<Item = ([u32; 2], [u32; 2])>) -> f64 {
    if width.max(height) > max_side {
        return 0.0;
    }
    rects.filter(|([x, y], [w, h])| x + w + PADDING <= width && y + h + PADDING <= height).count() as f64
}

/// Placement only (skyline, tallest first, padding around each), against three's `potpack`.
struct AtlasPack {
    sizes: Vec<[u32; 2]>,
    max_side: u32,
}

impl Workload for AtlasPack {
    fn run(&mut self) -> f64 {
        let mut plan = AtlasPlan::default();
        let ids: Vec<_> = self.sizes.iter().map(|&[w, h]| plan.request(w, h)).collect();
        let layout = plan.pack(self.max_side);
        placed(layout.width, layout.height, self.max_side, ids.iter().map(|&id| (layout.origin(id), layout.size(id))))
    }
}

/// Placement and copying, against Bevy's `TextureAtlasBuilder`. integra's atlas is a model's
/// [`Textures`]: three maps (base colour, normal, occlusion-roughness-metal) per region, placed
/// once, each copied with its edge texels repeated into the padding; Bevy's side builds the same
/// three maps (one builder per map, as its atlases hold one image per region).
struct Atlas {
    regions: Vec<Region>,
    max_side: u32,
}

impl Atlas {
    fn new(p: &Value) -> Atlas {
        let regions = atlas_sizes(p)
            .into_iter()
            .enumerate()
            .map(|(i, [w, h])| Region {
                base_color: Image::filled(w, h, atlas_colour(i)),
                normal: Image::filled(w, h, [128, 128, 255, 255]),
                orm: Image::filled(w, h, [255, 200, 0, 255]),
            })
            .collect();
        Atlas { regions, max_side: param(p, "max_side") as u32 }
    }
}

impl Workload for Atlas {
    fn run(&mut self) -> f64 {
        let mut plan = AtlasPlan::default();
        let ids: Vec<_> = self.regions.iter().map(|r| plan.request(r.base_color.width, r.base_color.height)).collect();
        let layout = plan.pack(self.max_side);
        let mut textures: Textures = layout.blank();
        for (region, &id) in self.regions.iter().zip(&ids) {
            layout.blit(&mut textures, id, region);
        }
        placed(
            textures.width,
            textures.height,
            self.max_side,
            ids.iter().map(|&id| (layout.origin(id), layout.size(id))),
        )
    }
}
