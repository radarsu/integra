//! Textured scenery: scanned meshes (photogrammetry rocks, logs, stumps) drawn as static meshes
//! with surface maps of their own ([`Shading::Textured`]).
//!
//! - **The maps** ([`Renderer::upload_surface_maps`]) are a model's ([`Prepared`]: base colour,
//!   tangent-space normal, occlusion-roughness-metalness), uploaded as baked models' are: the
//!   block-compressed chain where the adapter decodes its format, else RGBA8 with its mip chain
//!   made on the GPU (`mipmaps.rs`), in both cases without the levels over
//!   [`Settings::texture_size`] (the graphics preset's), so a weaker preset holds smaller maps.
//!   They count as [`GpuUse::Meshes`](crate::GpuUse::Meshes) in [`Renderer::gpu_memory`].
//! - **The meshes** ([`Renderer::upload_textured_mesh`]) are [`MeshVertex`] lists like any static
//!   mesh's, their texture coordinates in `params`, sampling one or two sets of maps: a scan's levels
//!   of detail share theirs. They are drawn instanced from retained or transient placements,
//!   culled per view (on the GPU at `High`), into the shadow cascades and the prepass (as plain
//!   meshes: depth needs no maps) and the scene (static_mesh.wgsl `fs_textured`, the maps bound as
//!   group 1), lit, shadowed and weathered as everything else; and baked into impostors with
//!   their maps ([`Renderer::bake_impostor`]), which take over far off as they do for procedural
//!   props. WebGL2 (`Fallback`) draws them the same way, culled on the CPU, without impostors.
//! - **Layered meshes** ([`Renderer::upload_layered_mesh`], [`Shading::Layered`](crate::Shading::Layered))
//!   are rigid scans with a second set of maps laid over their own by its alpha, at texture
//!   coordinates of their own carried in the vertex's sway slot (its occlusion moved: static_mesh.rs,
//!   *Vertex formats*). They have a group layout (`pipelines/layouts.rs` `scan_entries`), entry
//!   points (`vs_layered`, `vs_layered_depth`, `vs_layered_shadow`, `fs_layered`, sharing
//!   `fs_textured`'s lighting through `scan_shaded`) and pipelines of their own, built only once
//!   the first one is uploaded (`Renderer::build_layered`): a single-layer scan binds,
//!   interpolates and compiles exactly what it did before they existed.
//!
//! Decoding is the caller's (on a worker, in a browser): the renderer takes the maps decoded or
//! compressed and uploads them level by level, holding no copy.

use crate::static_mesh::{SurfaceMaps, SurfaceMapsId};
use crate::{MeshId, MeshVertex, Prepared, Renderer, textures};

/// A scan's levels of detail (`integra_model::scan`, finest first) as textured static meshes'
/// vertices (white: the maps' own colour) and indices, for [`Renderer::upload_textured_mesh`].
pub fn scan_levels(baked: &integra_model::Baked) -> Vec<(Vec<MeshVertex>, Vec<u32>)> {
    integra_model::scan::levels(baked)
        .into_iter()
        .map(|(vertices, indices)| {
            let start = vertices.start as u32;
            let mesh = baked.vertices[vertices]
                .iter()
                .map(|v| MeshVertex { params: [v.uv[0], v.uv[1], 0.0], ..MeshVertex::new(v.position, v.normal, [1.0; 3]) })
                .collect();
            (mesh, baked.indices[indices].iter().map(|i| i - start).collect())
        })
        .collect()
}

impl Renderer {
    /// Put surface maps on the GPU for textured static meshes to sample: `prepared`'s
    /// block-compressed maps where the adapter takes their format, else its RGBA8 maps (their
    /// mip chains made here). None if it has neither (or they are malformed). `prepared`'s
    /// strands are not used.
    pub fn upload_surface_maps(&mut self, prepared: &Prepared) -> Option<SurfaceMapsId> {
        let device = &self.device;
        let compressed =
            (prepared.compressed.as_ref()).filter(|c| device.features().contains(crate::models::block_feature(c.format)) && c.valid());
        let views: [wgpu::TextureView; 3] = match compressed {
            Some(c) => crate::models::upload_compressed(device, &self.queue, c, self.settings.texture_size),
            None => {
                let maps = prepared.surface.as_ref().filter(|t| textures::valid(t))?;
                self.mipmaps
                    .upload(device, &self.queue, maps, self.settings.texture_size)
                    .map(|texture| texture.create_view(&wgpu::TextureViewDescriptor::default()))
            }
        };
        Some(self.meshes.add_maps(SurfaceMaps {
            sampler: self.surface_sampler.clone(),
            views: views.to_vec(),
        }))
    }

    /// Let surface maps go: no mesh can be made with them from now on, and their GPU memory is
    /// freed once the meshes made with them are removed.
    pub fn remove_surface_maps(&mut self, maps: SurfaceMapsId) {
        self.meshes.remove_maps(maps);
    }

    /// Put a static mesh on the GPU drawn with `maps` ([`Shading::Textured`](crate::Shading::Textured)):
    /// `vertices` with their texture coordinates in `params[0..2]` and the tint of the base colour
    /// in `color` (white for the maps' own); `params[2]` is unused. `indices` are triangles wound counter-clockwise seen from
    /// outside. Drawn, culled, given impostors and removed as any static mesh is
    /// ([`Renderer::upload_mesh`]). None if `maps` were removed.
    pub fn upload_textured_mesh(&mut self, vertices: &[MeshVertex], indices: &[u32], maps: SurfaceMapsId) -> Option<MeshId> {
        self.meshes.upload_textured(&self.device, &self.queue, &self.layouts.textured, vertices, indices, maps)
    }

    /// As [`Renderer::upload_textured_mesh`], with an overlay using independent texture coordinates
    /// ([`Shading::Layered`](crate::Shading::Layered)): `uv2`, one pair per vertex. The overlay's
    /// base-colour alpha blends its colour, world-space normal and ORM over the base. The surface
    /// itself stays opaque. Both sets of maps are shared with other meshes.
    ///
    /// For rigid scenery only. Returns `None` if either set of maps is missing, any vertex
    /// sways, or there is not one finite, half-float-range UV pair per vertex.
    ///
    /// Layered meshes draw with pipelines of their own, built with the first one uploaded
    /// (natively at once; in a browser in the background, compiled ahead as any build, until
    /// which they are not drawn nor baked into impostors and [`Renderer::world_whole`] answers
    /// false) and with the world's passes from then on: a world without one compiles none.
    pub fn upload_layered_mesh(
        &mut self,
        vertices: &[MeshVertex],
        indices: &[u32],
        base: SurfaceMapsId,
        overlay: SurfaceMapsId,
        uv2: &[[f32; 2]],
    ) -> Option<MeshId> {
        if uv2.len() != vertices.len()
            || uv2.iter().flatten().any(|v| !v.is_finite() || v.abs() > 65504.0)
            || vertices.iter().any(|v| v.sway != 0.0)
        {
            return None;
        }
        let layout = &self.layouts.layered;
        let mesh = self.meshes.upload_layered(&self.device, &self.queue, layout, vertices, indices, [base, overlay], uv2)?;
        if !self.layered {
            self.layered = true;
            self.build_layered();
        }
        Some(mesh)
    }

    /// Build the layered pipelines the installed world's passes lack (`Want::layered`), unless a
    /// build is running (installed, it is followed by this: [`Renderer::install_pipelines`]) or
    /// the world's passes are not in yet (their build holds them). Natively at once (only those
    /// compile: every other pipeline is the installed one); in a browser in the background,
    /// compiled ahead as any build (`startup`), installed with the first frame after it is done.
    pub(crate) fn build_layered(&mut self) {
        let want = self.wanted();
        // Only where they alone are missing: any other build wanted is the client's, and holds them.
        let lacking = crate::pipelines::Want { layered: false, ..want };
        if !want.layered || self.building.is_some() || self.pipelines.want != lacking {
            return;
        }
        let Some(build) = self.pipeline_build(want) else { return };
        #[cfg(not(target_arch = "wasm32"))]
        self.install_pipelines(crate::startup::now(build.build()));
        #[cfg(target_arch = "wasm32")]
        {
            let done = self.layered_build.clone();
            wasm_bindgen_futures::spawn_local(async move { *done.borrow_mut() = Some(build.build().await) });
        }
    }

    /// In a browser, install [`Renderer::build_layered`]'s build once it is done.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn install_layered_build(&mut self) {
        let done = self.layered_build.borrow_mut().take();
        if let Some(set) = done {
            self.install_pipelines(set);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use integra_model::bake::Textures;

    use crate::{GpuUse, MeshVertex, Prepared, Renderer, Settings};

    /// Maps of `side` texels across: a base colour of `rgb`, a flat normal, rough and open.
    pub(crate) fn maps(side: u32, rgb: [u8; 3]) -> Prepared {
        let texels = (side * side) as usize;
        let fill = |px: [u8; 4]| px.iter().copied().cycle().take(texels * 4).collect::<Vec<u8>>();
        Prepared {
            surface: Some(Textures {
                width: side,
                height: side,
                base_color: fill([rgb[0], rgb[1], rgb[2], 255]),
                normal: fill([128, 128, 255, 255]),
                orm: fill([255, 230, 0, 0]),
            }),
            compressed: None,
            strands: None,
        }
    }

    fn renderer(texture_size: u32) -> Option<Renderer> {
        let settings = Settings { shadow_resolution: 64, image_samples: 1, texture_size, ..Settings::default() };
        pollster::block_on(Renderer::headless(8, 8, settings)).ok()
    }

    #[test]
    fn surface_maps_are_counted_and_held_to_the_presets_texture_size() {
        let mut sizes = Vec::new();
        // One renderer at a time (each holds its own pipelines), the bigger texture size first.
        for texture_size in [256, 64] {
            let Some(mut renderer) = renderer(texture_size) else { return };
            let renderer = &mut renderer;
            let before = renderer.gpu_memory().part(GpuUse::Meshes).texture_bytes;
            let id = renderer.upload_surface_maps(&maps(256, [120, 110, 100])).expect("maps");
            let held = renderer.gpu_memory().part(GpuUse::Meshes).texture_bytes - before;
            assert!(held > 0, "the maps are counted");
            let vertex = |x: f32, y: f32| MeshVertex { params: [x, y, 0.0], ..MeshVertex::new([x, y, 0.0], [0.0, 0.0, 1.0], [1.0; 3]) };
            let (vertices, indices) = ([vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(0.0, 1.0)], [0, 1, 2]);
            let buffers_before = renderer.gpu_memory().part(GpuUse::Meshes).buffer_bytes;
            let mesh = renderer.upload_textured_mesh(&vertices, &indices, id).expect("a mesh");
            let stride = if renderer.settings().packed_vertices { 24 } else { size_of::<MeshVertex>() as u64 };
            assert_eq!(
                renderer.gpu_memory().part(GpuUse::Meshes).buffer_bytes - buffers_before,
                3 * stride + 8 + 48, // Three u16 indices padded to a whole GPU word.
                "vertex and index buffers plus the per-mesh decode uniform"
            );
            // The mesh holds its maps after they are let go, and they are still counted.
            renderer.remove_surface_maps(id);
            assert!(renderer.upload_textured_mesh(&vertices, &indices, id).is_none());
            assert_eq!(renderer.gpu_memory().part(GpuUse::Meshes).texture_bytes - before, held);
            renderer.remove_mesh(mesh);
            assert_eq!(renderer.gpu_memory().part(GpuUse::Meshes).texture_bytes, before, "freed with their last mesh");
            sizes.push(held);
        }
        // Three maps, each its chain: a smaller texture size holds a sixteenth or so.
        assert!(sizes[1] * 8 < sizes[0], "{sizes:?}");
    }

    /// WebGL2 (`Fallback`, integra-webgl) draws through naga's GLSL ES 3.00 writer: the textured
    /// and the layered shading's entry points translate there (derivatives and all), each binding
    /// given a slot as integra-webgl gives it one, in either vertex format, its overrides processed as
    /// integra-webgl processes them: as they are, and for solid draws.
    #[test]
    fn the_textured_shading_translates_for_webgl2() {
        for packed in [true, false] {
            let variant = crate::Variant { packed, ..crate::Variant::FULL };
            let (_, wgsl) = crate::tier::shaders(crate::Tier::Fallback, variant)
                .into_iter()
                .find(|(label, _)| *label == "static mesh")
                .expect("the static mesh module");
            let module = naga::front::wgsl::parse_str(&wgsl).expect("parses");
            let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
                .validate(&module)
                .expect("validates");
            let mut binding_map = naga::back::glsl::BindingMap::default();
            for (slot, (_, var)) in module.global_variables.iter().filter(|(_, v)| v.binding.is_some()).enumerate() {
                binding_map.insert(var.binding.clone().unwrap(), slot as u8);
            }
            let options = naga::back::glsl::Options {
                version: naga::back::glsl::Version::Embedded { version: 300, is_webgl: true },
                writer_flags: naga::back::glsl::WriterFlags::ADJUST_COORDINATE_SPACE,
                binding_map,
                zero_initialize_workgroup_memory: true,
            };
            let (vertex, fragment) = (naga::ShaderStage::Vertex, naga::ShaderStage::Fragment);
            for (stage, entry, solid) in [
                (vertex, "vs_textured", false),
                (vertex, "vs_textured_first", false),
                (vertex, "vs_textured_shadow", false),
                (fragment, "fs_textured", false),
                (fragment, "fs_textured", true),
                (vertex, "vs_layered", false),
                (vertex, "vs_layered_depth", false),
                (vertex, "vs_layered_shadow", false),
                (fragment, "fs_layered", false),
                (fragment, "fs_layered", true),
            ] {
                let constants = solid.then(|| ("SOLID".to_string(), 1.0)).into_iter().collect();
                let (module, info) =
                    naga::back::pipeline_constants::process_overrides(&module, &info, Some((stage, entry)), &constants)
                        .expect("overrides");
                let pipeline = naga::back::glsl::PipelineOptions {
                    shader_stage: stage,
                    entry_point: entry.into(),
                    multiview: None,
                };
                let mut glsl = String::new();
                naga::back::glsl::Writer::new(
                    &mut glsl,
                    &module,
                    &info,
                    &options,
                    &pipeline,
                    naga::proc::BoundsCheckPolicies::default(),
                )
                .and_then(|mut writer| writer.write())
                .unwrap_or_else(|e| panic!("{entry} (packed {packed}): {e}"));
                assert!(!glsl.is_empty());
            }
        }
    }

    /// The layered pipelines' fragment stage sees at most 16 sampled textures in either tier:
    /// exactly 16 at `High` with every feature on (the scene's group's ten, its own six), WebGPU's
    /// default `maxSampledTexturesPerShaderStage`, which `Tier::of` takes for `High`'s floor; at
    /// `Fallback` within WebGL2's 16 texture units (integra-webgl's `MAX_TEXTURE_SLOTS`). A
    /// single-layer scan's sees three fewer, as it did before there were layered ones.
    #[test]
    fn the_layered_pipelines_fit_the_sampled_texture_limit() {
        use crate::pipelines::{scan_entries, view_b_entries};
        let fragment_textures = |entries: &[wgpu::BindGroupLayoutEntry]| {
            entries
                .iter()
                .filter(|e| e.visibility.contains(wgpu::ShaderStages::FRAGMENT))
                .filter(|e| matches!(e.ty, wgpu::BindingType::Texture { .. }))
                .count()
        };
        let limit = wgpu::Limits::default().max_sampled_textures_per_shader_stage as usize;
        assert_eq!(limit, 16);
        let (textured, layered) = (fragment_textures(&scan_entries(false)), fragment_textures(&scan_entries(true)));
        assert_eq!((textured, layered), (3, 6));
        let high = fragment_textures(&view_b_entries(crate::Tier::High, crate::Variant::FULL));
        assert_eq!((high + textured, high + layered), (13, 16), "at High");
        let fallback = fragment_textures(&view_b_entries(crate::Tier::Fallback, crate::Variant::FULL));
        assert!(fallback + layered <= 16, "at Fallback: {fallback} + {layered}");
    }
}
