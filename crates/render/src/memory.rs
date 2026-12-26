//! What the renderer holds on the GPU, by what it is for ([`Renderer::gpu_memory`]).
//!
//! The renderer walks what it owns and adds up every texture (every mip level, layer and sample)
//! and every buffer once, under the first use it is found for. A browser's GPU process holds
//! more than this: the canvas's own swap chain, its staging for `writeBuffer`/`writeTexture`
//! and the driver's own copies are the browser's, not the renderer's, and are left out.

use std::collections::HashSet;

use super::*;

/// What a GPU allocation is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GpuUse {
    /// Sized to the output: the scene, its depth, multisampling, the prepass, ambient
    /// occlusion, bloom, the render scale's pictures, the water's copies and depth pyramids, the
    /// atmosphere's volume.
    Targets,
    /// The sun's shadow atlas, the hero shadows' atlas and the shelter map.
    Shadows,
    /// Baked models (characters, props, monsters): vertices, indices, cloth, strands, decal
    /// atlases and surface maps.
    Models,
    /// Static meshes (terrain, plants, rocks, buildings, water): vertices and indices, merged
    /// placements, retained instances and GPU culling's buffers.
    Meshes,
    /// Impostors' atlases.
    Impostors,
    /// Grass blade fields.
    Blades,
    /// Lookup tables and stand-ins: the atmosphere's tables, the look table, the probe volume,
    /// burnt grass, the one-texel stand-ins; the VFX library's ramps and its array of layers, as
    /// many slots as it has (a resident library's: those its layers written in took, `vfx_slots.rs`).
    Tables,
    /// What every frame rewrites: uniforms, per-draw blocks, transient instances, particles,
    /// guides, effects, posed cloth, the lights' grid, the interface's quads, timestamps.
    Frame,
    /// The interface's glyph and icon atlas.
    Interface,
}

impl GpuUse {
    pub const ALL: [GpuUse; 9] = [
        GpuUse::Targets,
        GpuUse::Shadows,
        GpuUse::Models,
        GpuUse::Meshes,
        GpuUse::Impostors,
        GpuUse::Blades,
        GpuUse::Tables,
        GpuUse::Frame,
        GpuUse::Interface,
    ];

    /// Its name in reports (the flight log's `gpu_memory`).
    pub fn name(self) -> &'static str {
        match self {
            GpuUse::Targets => "targets",
            GpuUse::Shadows => "shadows",
            GpuUse::Models => "models",
            GpuUse::Meshes => "meshes",
            GpuUse::Impostors => "impostors",
            GpuUse::Blades => "blades",
            GpuUse::Tables => "tables",
            GpuUse::Frame => "frame",
            GpuUse::Interface => "interface",
        }
    }
}

/// One use's share: bytes in textures and in buffers, and how many of each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuPart {
    pub texture_bytes: u64,
    pub textures: u32,
    pub buffer_bytes: u64,
    pub buffers: u32,
}

impl GpuPart {
    pub fn bytes(&self) -> u64 {
        self.texture_bytes + self.buffer_bytes
    }
}

/// What the renderer holds on the GPU, per [`GpuUse`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuMemory {
    parts: [GpuPart; GpuUse::ALL.len()],
}

impl GpuMemory {
    pub fn part(&self, use_: GpuUse) -> GpuPart {
        self.parts[use_ as usize]
    }

    /// Every use with its share, in [`GpuUse::ALL`]'s order.
    pub fn parts(&self) -> impl Iterator<Item = (GpuUse, GpuPart)> + '_ {
        GpuUse::ALL.into_iter().map(|u| (u, self.part(u)))
    }

    pub fn total(&self) -> u64 {
        self.parts.iter().map(GpuPart::bytes).sum()
    }
}

/// A walk over what the renderer owns, counting each texture and buffer once.
pub(crate) struct Walk {
    textures: HashSet<wgpu::Texture>,
    buffers: HashSet<wgpu::Buffer>,
    memory: GpuMemory,
}

impl Walk {
    pub(crate) fn new() -> Walk {
        Walk { textures: HashSet::new(), buffers: HashSet::new(), memory: GpuMemory::default() }
    }

    pub(crate) fn texture(&mut self, use_: GpuUse, texture: &wgpu::Texture) {
        if self.textures.insert(texture.clone()) {
            let part = &mut self.memory.parts[use_ as usize];
            part.texture_bytes += texture_bytes(texture);
            part.textures += 1;
        }
    }

    pub(crate) fn view(&mut self, use_: GpuUse, view: &wgpu::TextureView) {
        self.texture(use_, view.texture());
    }

    pub(crate) fn buffer(&mut self, use_: GpuUse, buffer: &wgpu::Buffer) {
        if self.buffers.insert(buffer.clone()) {
            let part = &mut self.memory.parts[use_ as usize];
            part.buffer_bytes += buffer.size();
            part.buffers += 1;
        }
    }

    /// Bytes that are known only as a count (textures held only through a bind group).
    pub(crate) fn counted(&mut self, use_: GpuUse, bytes: u64, count: u32) {
        let part = &mut self.memory.parts[use_ as usize];
        part.texture_bytes += bytes;
        part.textures += count;
    }

    pub(crate) fn finish(self) -> GpuMemory {
        self.memory
    }
}

/// The bytes `texture` takes, every sample, layer and mip level.
pub(crate) fn texture_bytes(texture: &wgpu::Texture) -> u64 {
    let format = texture.format();
    let texel =
        format.block_copy_size(None).or(format.block_copy_size(Some(wgpu::TextureAspect::DepthOnly))).unwrap_or(4);
    let (block_w, block_h) = format.block_dimensions();
    (0..texture.mip_level_count())
        .map(|level| {
            let size = texture.size().mip_level_size(level, texture.dimension());
            let blocks = size.width.div_ceil(block_w) as u64 * size.height.div_ceil(block_h) as u64;
            blocks * size.depth_or_array_layers as u64 * texel as u64
        })
        .sum::<u64>()
        * texture.sample_count() as u64
}

impl Renderer {
    /// What this renderer holds on the GPU, by what it is for. Walks every resource it owns:
    /// read it now and then (the flight log reads it with the page's memory), not every frame.
    pub fn gpu_memory(&self) -> GpuMemory {
        let mut walk = Walk::new();
        // Most specific owners first: a texture is counted under the first use it is found for.
        for model in self.models.iter().flatten() {
            model.walk(&mut walk);
        }
        self.meshes.walk(&mut walk);
        self.shatters.walk(&mut walk);
        if let Some(impostors) = &self.impostors {
            impostors.walk(&mut walk);
        }
        self.blades.walk(&mut walk);
        walk.texture(GpuUse::Shadows, &self.shadow_atlas.texture);
        if let Some(cache) = &self.shadow_cache {
            walk.texture(GpuUse::Shadows, &cache.atlas.texture);
        }
        walk.texture(GpuUse::Shadows, &self.shelter.texture);
        self.local.walk(&mut walk);
        self.targets.walk(&mut walk);
        if let Output::Image { texture } = &self.output {
            walk.texture(GpuUse::Targets, texture);
        }
        if let Some(water) = &self.water {
            water.walk(&mut walk);
        }
        if let Some(air) = &self.air {
            air.walk(&mut walk);
        }
        if let Some(gpu) = &self.indirect.gpu {
            gpu.walk(&mut walk);
        }
        if let Some(lens) = &self.lens {
            lens.walk(&mut walk);
        }
        if let Some(cache) = &self.ground_cache {
            cache.textures().for_each(|texture| walk.texture(GpuUse::Tables, texture));
            cache.buffers().for_each(|buffer| walk.buffer(GpuUse::Tables, buffer));
        }
        walk.texture(GpuUse::Tables, &self.burns.texture);
        walk.view(GpuUse::Tables, &self.white);
        walk.view(GpuUse::Tables, &self.flat_normal);
        walk.view(GpuUse::Tables, &self.no_decals);
        for uniform in [&self.view_buffer, &self.scene_buffer, &self.post_buffer, &self.weathering_buffer]
            .into_iter()
            .chain(&self.decal_buffer)
        {
            walk.buffer(GpuUse::Frame, uniform);
        }
        walk.buffer(GpuUse::Frame, &self.draws.buffer);
        for mesh in [&self.cube, &self.sphere] {
            walk.buffer(GpuUse::Tables, &mesh.vertices);
            walk.buffer(GpuUse::Tables, &mesh.indices);
        }
        walk.buffer(GpuUse::Frame, &self.box_instances.gpu.buffer);
        walk.buffer(GpuUse::Frame, &self.sphere_instances.gpu.buffer);
        walk.buffer(GpuUse::Frame, &self.glass_instances.gpu.buffer);
        self.box_sets.walk(&mut walk);
        for (buffer, _, _) in &self.cloth.buffers {
            walk.buffer(GpuUse::Frame, buffer);
        }
        self.guides.walk(&mut walk);
        self.particles.walk(&mut walk);
        self.effects.walk(&mut walk);
        self.vfx.walk(&mut walk);
        self.volumes.walk(&mut walk);
        self.trails.walk(&mut walk);
        self.ui.walk(&mut walk);
        self.profiler.walk(&mut walk);
        walk.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::static_mesh::{MeshVertex, Shading};

    fn renderer() -> Option<Renderer> {
        let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
        match pollster::block_on(Renderer::headless(32, 32, settings)) {
            Ok(renderer) => Some(renderer),
            Err(error) => {
                eprintln!("skipped: {error}");
                None
            }
        }
    }

    #[test]
    fn a_texture_counts_every_level() {
        let Some(renderer) = renderer() else { return };
        let texture = renderer.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 16, height: 8, depth_or_array_layers: 1 },
            mip_level_count: 3,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        assert_eq!(texture_bytes(&texture), (16 * 8 + 8 * 4 + 4 * 2) * 4);
    }

    #[test]
    fn each_resource_is_counted_once() {
        let Some(renderer) = renderer() else { return };
        let buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256,
            usage: wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        });
        let mut walk = Walk::new();
        walk.buffer(GpuUse::Meshes, &buffer);
        walk.buffer(GpuUse::Frame, &buffer.clone());
        let memory = walk.finish();
        assert_eq!(memory.part(GpuUse::Meshes).buffer_bytes, 256);
        assert_eq!(memory.part(GpuUse::Frame), GpuPart::default());
        assert_eq!(memory.total(), 256);
    }

    #[test]
    fn a_mesh_is_counted_while_it_is_uploaded() {
        let Some(mut renderer) = renderer() else { return };
        let before = renderer.gpu_memory();
        assert!(before.part(GpuUse::Targets).texture_bytes > 0, "the scene's targets: {before:?}");
        assert!(before.part(GpuUse::Frame).buffer_bytes > 0, "the uniforms: {before:?}");
        let vertex = MeshVertex::zeroed();
        let mesh = renderer.upload_mesh(&[vertex; 3], &[0, 1, 2], Shading::Stone);
        let uploaded = renderer.gpu_memory().part(GpuUse::Meshes).buffer_bytes;
        // (Three 16-bit indices, padded to a whole word.)
        let added = 3 * renderer.meshes.vertex_bytes() as u64 + 8;
        assert_eq!(uploaded, before.part(GpuUse::Meshes).buffer_bytes + added);
        renderer.remove_mesh(mesh);
        assert_eq!(renderer.gpu_memory(), before, "removed, the mesh holds nothing");
    }

    /// The probes' volume and the uniform that places it are both counted.
    #[test]
    fn the_probes_are_counted_whole() {
        let Some(mut renderer) = renderer() else { return };
        let before = renderer.gpu_memory();
        let Some(probes) = renderer.indirect.gpu.take() else { return };
        let after = renderer.gpu_memory();
        let less = |use_| {
            let (before, after) = (before.part(use_), after.part(use_));
            (before.texture_bytes - after.texture_bytes, before.buffer_bytes - after.buffer_bytes)
        };
        let mut walk = Walk::new();
        probes.walk(&mut walk);
        let volume = walk.finish().part(GpuUse::Tables).texture_bytes;
        assert!(volume > 0);
        assert_eq!(less(GpuUse::Tables), (volume, 0));
        assert_eq!(less(GpuUse::Frame), (0, 48), "the uniform that places it");
    }
}
