//! Bevy's side of the `mesh.*` cases: `bevy_gltf` importing the sculpted body through the asset
//! server (from memory, so no disk is read), and `bevy_image`'s `TextureAtlasBuilder`. Bevy has no
//! isosurface extraction and its builder does not expose placement alone, so it has no
//! `mesh.isosurface` and no `mesh.atlas_pack`.

use std::path::{Path, PathBuf};

use bevy_app::{App, TaskPoolOptions, TaskPoolPlugin};
use bevy_asset::io::memory::{Dir, MemoryAssetReader};
use bevy_asset::io::{AssetSourceBuilder, AssetSourceId};
use bevy_asset::{AssetApp, AssetPlugin, AssetServer, Assets, Handle, LoadState};
use bevy_gltf::{Gltf, GltfLoaderSettings, GltfMesh, GltfPlugin};
use bevy_image::{Image, TextureAtlasBuilder};
use bevy_math::UVec2;
use bevy_mesh::{Mesh, MeshPlugin};
use bevy_world_serialization::WorldSerializationPlugin;
use serde_json::Value;
use wgpu_types::{Extent3d, TextureDimension, TextureFormat};

use crate::cases::mesh::{BODY, atlas_colour, atlas_sizes};
use crate::{Workload, fixture, param};

pub fn workload(id: &str, p: &Value) -> Option<Box<dyn Workload>> {
    Some(match id {
        "mesh.gltf" => Box::new(Gltf3d::new()),
        "mesh.atlas" => Box::new(Atlas::new(p)),
        _ => return None,
    })
}

// ---- glTF ---------------------------------------------------------------------------------------

/// The asset server loading a `.glb` (Bevy's only way to import one): read from an in-memory
/// source, parsed by `GltfLoader` with its default settings (meshes, materials, skins, morph
/// targets, scenes), single-threaded, until the asset is loaded. Every run loads a new path (loads
/// are cached by path) and drops it when done, so its memory is freed inside the run, as integra's
/// is.
///
/// Validation is off: the body uses `KHR_mesh_quantization` (morph targets as normalised 16-bit
/// integers), which the `gltf` crate's validator refuses as unsupported; Bevy's loader reads the
/// accessors all the same.
///
/// The body has no normals, so Bevy computes flat ones, which unindexes its meshes
/// (`duplicate_vertices`): triangles are counted from vertices then. integra imports without
/// normals (it welds them later, in `imported`, once morphs are applied).
///
/// Images: `bevy_gltf` always decodes a glTF's textures (`load_image` in its loader), so the file it
/// is given has its texture references removed (`textures`, `images`, `samplers` and the
/// materials' texture slots; the image bytes stay in the binary chunk, unread), the counterpart of
/// stubbing the texture loader in three.js and PlayCanvas. integra still copies its six images out
/// encoded.
struct Gltf3d {
    app: App,
    dir: Dir,
    bytes: &'static [u8],
    pending: Vec<PathBuf>,
    next: usize,
}

impl Gltf3d {
    fn new() -> Gltf3d {
        let dir = Dir::default();
        let reader = MemoryAssetReader { root: dir.clone() };
        let mut app = App::new();
        app.register_asset_source(AssetSourceId::Default, AssetSourceBuilder::new(move || Box::new(reader.clone())))
            .add_plugins((
                TaskPoolPlugin { task_pool_options: TaskPoolOptions::with_num_threads(1) },
                AssetPlugin::default(),
                WorldSerializationPlugin,
                MeshPlugin,
                GltfPlugin::default(),
            ))
            .init_asset::<Image>();
        app.finish();
        app.cleanup();
        app.update();
        let bytes = Box::leak(without_textures(&fixture::bytes(BODY)).into_boxed_slice());
        Gltf3d { app, dir, bytes, pending: Vec::new(), next: 0 }
    }
}

impl Workload for Gltf3d {
    fn prepare(&mut self, runs: usize) {
        for _ in 0..runs {
            let path = PathBuf::from(format!("body-{}.glb", self.next));
            self.next += 1;
            self.dir.insert_asset(&path, self.bytes);
            self.pending.push(path);
        }
    }

    fn run(&mut self) -> f64 {
        let path = self.pending.pop().expect("prepared");
        let server = self.app.world().resource::<AssetServer>().clone();
        let handle: Handle<Gltf> =
            server.load_builder().with_settings(|s: &mut GltfLoaderSettings| s.validate = false).load(path.clone());
        loop {
            self.app.update();
            match server.load_state(&handle) {
                LoadState::Loaded => break,
                LoadState::Failed(e) => panic!("body.glb: {e}"),
                _ => {}
            }
        }
        let world = self.app.world();
        let (gltfs, meshes, gltf_meshes) =
            (world.resource::<Assets<Gltf>>(), world.resource::<Assets<Mesh>>(), world.resource::<Assets<GltfMesh>>());
        let triangles: usize = gltfs
            .get(&handle)
            .expect("loaded")
            .meshes
            .iter()
            .flat_map(|m| &gltf_meshes.get(m).expect("a mesh").primitives)
            .map(|p| meshes.get(&p.mesh).expect("a primitive"))
            .map(|m| m.indices().map_or(m.count_vertices(), |i| i.len()) / 3)
            .sum();
        drop(handle);
        self.app.update();
        self.dir.remove_asset(Path::new(&path));
        triangles as f64
    }
}

/// `glb` with no textures: the JSON chunk rewritten without them, the binary chunk as it was.
fn without_textures(glb: &[u8]) -> Vec<u8> {
    let u32_at = |o: usize| u32::from_le_bytes(glb[o..o + 4].try_into().unwrap()) as usize;
    let json_len = u32_at(12);
    let mut doc: Value = serde_json::from_slice(&glb[20..20 + json_len]).expect("glTF JSON");
    let root = doc.as_object_mut().expect("a JSON object");
    for key in ["textures", "images", "samplers"] {
        root.remove(key);
    }
    for material in root.get_mut("materials").and_then(Value::as_array_mut).into_iter().flatten() {
        let m = material.as_object_mut().expect("a material");
        for slot in ["normalTexture", "occlusionTexture", "emissiveTexture"] {
            m.remove(slot);
        }
        if let Some(pbr) = m.get_mut("pbrMetallicRoughness").and_then(Value::as_object_mut) {
            pbr.remove("baseColorTexture");
            pbr.remove("metallicRoughnessTexture");
        }
    }
    let mut json = serde_json::to_vec(&doc).expect("JSON");
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let rest = &glb[20 + json_len..];
    let mut out = Vec::with_capacity(20 + json.len() + rest.len());
    out.extend_from_slice(&glb[0..8]);
    out.extend_from_slice(&((20 + json.len() + rest.len()) as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&glb[16..20]);
    out.extend_from_slice(&json);
    out.extend_from_slice(rest);
    out
}

// ---- atlas --------------------------------------------------------------------------------------

/// `TextureAtlasBuilder` building the same atlas as integra's side: three maps (base colour,
/// normal, occlusion-roughness-metal) of the same 500 regions. A Bevy atlas holds one image per
/// region and a layout cannot be reused to fill another, so that is three builds, each placing and
/// copying. Padded by 8 texels (Bevy pads right and bottom, integra 4 on every side, so every
/// rectangle placed is the same size), up to 4096² texels, otherwise as it comes (its default
/// initial size, doubled until everything fits).
struct Atlas {
    maps: [Vec<Image>; 3],
    max_side: u32,
}

impl Atlas {
    fn new(p: &Value) -> Atlas {
        let sizes = atlas_sizes(p);
        let map = |colour: &dyn Fn(usize) -> [u8; 4]| -> Vec<Image> {
            sizes
                .iter()
                .enumerate()
                .map(|(i, &[w, h])| {
                    Image::new_fill(
                        Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                        TextureDimension::D2,
                        &colour(i),
                        TextureFormat::Rgba8UnormSrgb,
                        Default::default(),
                    )
                })
                .collect()
        };
        let maps = [map(&atlas_colour), map(&|_| [128, 128, 255, 255]), map(&|_| [255, 200, 0, 255])];
        Atlas { maps, max_side: param(p, "max_side") as u32 }
    }
}

impl Workload for Atlas {
    fn run(&mut self) -> f64 {
        let mut placed = usize::MAX;
        for images in &self.maps {
            let mut builder = TextureAtlasBuilder::default();
            builder.max_size(UVec2::splat(self.max_side)).padding(UVec2::splat(8));
            for image in images {
                builder.add_texture(None, image);
            }
            let (layout, _, atlas) = builder.build().expect("the atlas fits");
            let (w, h) = (atlas.width(), atlas.height());
            placed = placed.min(layout.textures.iter().filter(|r| r.max.x <= w && r.max.y <= h).count());
        }
        placed as f64
    }
}
