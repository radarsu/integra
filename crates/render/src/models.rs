//! Uploading what is drawn: baked models (their textures, block-compressed where the adapter
//! decodes them), meshes, impostors, decals, probes and ground cover.

use std::borrow::Cow;

use integra_math::vec::dot;

use super::*;

/// A block-compressed format model textures can be uploaded in ([`CompressedSurface`]): what the
/// adapter decodes ([`Renderer::compressed_formats`]), with RGBA8 maps the fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compressed {
    /// BC7 (desktop GPUs: `TEXTURE_COMPRESSION_BC`).
    Bc7,
    /// ASTC 4×4 (mobile GPUs: `TEXTURE_COMPRESSION_ASTC`).
    Astc4x4,
}

impl Compressed {
    pub(crate) const ALL: [Compressed; 2] = [Compressed::Bc7, Compressed::Astc4x4];
    pub(crate) const FEATURES: wgpu::Features =
        wgpu::Features::TEXTURE_COMPRESSION_BC.union(wgpu::Features::TEXTURE_COMPRESSION_ASTC);

    pub(crate) fn feature(self) -> wgpu::Features {
        match self {
            Compressed::Bc7 => wgpu::Features::TEXTURE_COMPRESSION_BC,
            Compressed::Astc4x4 => wgpu::Features::TEXTURE_COMPRESSION_ASTC,
        }
    }

    /// The formats of the base colour (sRGB), normal and ORM maps.
    pub(crate) fn formats(self) -> [wgpu::TextureFormat; 3] {
        use wgpu::{AstcBlock, AstcChannel, TextureFormat as F};
        match self {
            Compressed::Bc7 => [F::Bc7RgbaUnormSrgb, F::Bc7RgbaUnorm, F::Bc7RgbaUnorm],
            Compressed::Astc4x4 => [
                F::Astc { block: AstcBlock::B4x4, channel: AstcChannel::UnormSrgb },
                F::Astc { block: AstcBlock::B4x4, channel: AstcChannel::Unorm },
                F::Astc { block: AstcBlock::B4x4, channel: AstcChannel::Unorm },
            ],
        }
    }
}

/// A model's three surface maps block-compressed by the caller: each map's mip chain, largest
/// level first, each level its blocks row by row (the renderer filters nothing).
#[derive(Clone, Debug, PartialEq)]
pub struct CompressedSurface {
    pub format: Compressed,
    pub width: u32,
    pub height: u32,
    pub base_color: Vec<Vec<u8>>,
    pub normal: Vec<Vec<u8>>,
    pub orm: Vec<Vec<u8>>,
}

impl CompressedSurface {
    /// Whether every map has the same chain and each level the bytes its size takes.
    pub(crate) fn valid(&self) -> bool {
        let format = self.format.formats()[0];
        let (bw, bh) = format.block_dimensions();
        let block = format.block_copy_size(None).unwrap_or(16) as usize;
        let size = wgpu::Extent3d { width: self.width, height: self.height, depth_or_array_layers: 1 };
        let levels = self.base_color.len();
        self.width > 0
            && self.height > 0
            && self.width.is_multiple_of(bw)
            && self.height.is_multiple_of(bh)
            && levels > 0
            && levels as u32 <= size.max_mips(wgpu::TextureDimension::D2)
            && [&self.base_color, &self.normal, &self.orm].iter().all(|chain| {
                chain.len() == levels
                    && chain.iter().enumerate().all(|(level, bytes)| {
                        let s = size.mip_level_size(level as u32, wgpu::TextureDimension::D2);
                        bytes.len() == (s.width.div_ceil(bw) * s.height.div_ceil(bh)) as usize * block
                    })
            })
    }
}

/// `surface`'s three maps on the GPU, their levels over `most` texels left out.
pub(crate) fn upload_compressed(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    surface: &CompressedSurface,
    most: u32,
) -> [wgpu::TextureView; 3] {
    let full = wgpu::Extent3d { width: surface.width, height: surface.height, depth_or_array_layers: 1 };
    let levels = surface.base_color.len() as u32;
    // Whole blocks at the top level kept, as a compressed texture's size must be.
    let (bw, bh) = surface.format.formats()[0].block_dimensions();
    let whole = |level: u32| {
        let s = full.mip_level_size(level, wgpu::TextureDimension::D2);
        s.width.is_multiple_of(bw) && s.height.is_multiple_of(bh)
    };
    let mut dropped = 0;
    while dropped + 1 < levels && (surface.width.max(surface.height) >> dropped) > most && whole(dropped + 1) {
        dropped += 1;
    }
    let chains = [&surface.base_color, &surface.normal, &surface.orm];
    std::array::from_fn(|map| {
        let format = surface.format.formats()[map];
        let (bw, bh) = format.block_dimensions();
        let block = format.block_copy_size(None).unwrap_or(16);
        let size = full.mip_level_size(dropped, wgpu::TextureDimension::D2);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("compressed surface"),
            // Physical size: whole blocks (a level's own size is rounded up to them).
            size,
            mip_level_count: levels - dropped,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, bytes) in chains[map].iter().enumerate().skip(dropped as usize) {
            let s = full.mip_level_size(level as u32, wgpu::TextureDimension::D2);
            let (blocks_w, blocks_h) = (s.width.div_ceil(bw), s.height.div_ceil(bh));
            uploads::write_texture(
                queue,
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32 - dropped,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(blocks_w * block),
                    rows_per_image: Some(blocks_h),
                },
                wgpu::Extent3d { width: blocks_w * bw, height: blocks_h * bh, depth_or_array_layers: 1 },
            );
        }
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    })
}

/// A baked model's vertices as a static mesh's, in its rest pose, as
/// [`Renderer::upload_baked_mesh`] uploads them (with the bake's indices, [`Shading::Plain`]):
/// what a caller keeps to upload the same mesh again without keeping the whole bake.
pub fn baked_mesh(baked: &Baked) -> Vec<MeshVertex> {
    baked
        .vertices
        .iter()
        .map(|v| {
            let color = baked.materials.get(v.material_index() as usize).map_or([1.0, 0.0, 1.0], |m| m.color);
            MeshVertex::new(v.position, v.normal, color)
        })
        .collect()
}

/// What a model is made of on the GPU ([`Renderer::make_model`]): borrowed from the bake while it
/// is uploaded, owned where the renderer keeps it to put it on a new device (`keep.rs`).
pub(crate) struct ModelSource<'a> {
    name: Cow<'a, str>,
    vertices: Cow<'a, [ModelVertex]>,
    /// Its indices with the hair cards last ([`hair::partition`]), from `hair_start` on, then its
    /// far level's from `far_start` on.
    ordered: Vec<u32>,
    hair_start: u32,
    far_start: u32,
    /// How far its far level strays from its surface (metres) and the least share of its strands
    /// drawn (none: it has no far level).
    far: Option<(f32, Option<f32>)>,
    /// Its cloth's triangles (indices from its first vertex), its first vertex and how many.
    cloth: Option<(Vec<u32>, u32, u32)>,
    /// Its groom's strands and their material.
    strands: Option<(Cow<'a, integra_model::hair::Strands>, u8)>,
    /// Its own decal atlas (none: the shared transparent stand-in).
    atlas: Option<Cow<'a, integra_model::Atlas>>,
    maps: Option<SourceMaps<'a>>,
    materials: [[f32; 4]; MAX_MATERIALS * MATERIAL_VEC4S],
    decals: [[f32; 4]; MAX_DECALS],
    center: Vec3,
    radius: f32,
}

/// A model's surface maps, in the form the device takes them.
enum SourceMaps<'a> {
    Compressed(Cow<'a, CompressedSurface>),
    Surface(Cow<'a, integra_model::bake::Textures>),
}

impl<'a> ModelSource<'a> {
    /// `baked` and `prepared` as a device with `features` takes them (block-compressed maps where
    /// it decodes them, else the plain ones).
    fn of(baked: &'a Baked, prepared: Cow<'a, Prepared>, features: wgpu::Features) -> ModelSource<'a> {
        let (mut ordered, hair_start) = hair::partition(baked);
        let far_start = ordered.len() as u32;
        let far = baked.far.as_ref().filter(|f| !f.indices.is_empty()).map(|f| {
            ordered.extend_from_slice(&f.indices);
            (f.error, f.strands)
        });
        let cloth = baked.cloth.as_ref().filter(|c| !c.is_empty()).map(|c| {
            let local: Vec<u32> =
                baked.indices[c.first_index as usize..].iter().map(|&i| i.saturating_sub(c.first_vertex)).collect();
            (local, c.first_vertex, baked.vertices.len() as u32 - c.first_vertex)
        });
        let usable = |c: &CompressedSurface| features.contains(c.format.feature()) && c.valid();
        let (strands, maps) = match prepared {
            Cow::Borrowed(p) => (
                p.strands.as_ref().map(Cow::Borrowed),
                match &p.compressed {
                    Some(c) if usable(c) => Some(SourceMaps::Compressed(Cow::Borrowed(c))),
                    _ => p.surface.as_ref().filter(|t| textures::valid(t)).map(Cow::Borrowed).map(SourceMaps::Surface),
                },
            ),
            Cow::Owned(p) => (
                p.strands.map(Cow::Owned),
                match p.compressed {
                    Some(c) if usable(&c) => Some(SourceMaps::Compressed(Cow::Owned(c))),
                    _ => p.surface.filter(textures::valid).map(|t| SourceMaps::Surface(Cow::Owned(t))),
                },
            ),
        };
        let strands = baked.groom.as_ref().map(|g| g.material).zip(strands).map(|(material, s)| (s, material));
        let mut materials = [[0.0; 4]; MAX_MATERIALS * MATERIAL_VEC4S];
        for (i, m) in baked.materials.iter().enumerate().take(MAX_MATERIALS) {
            let at = i * MATERIAL_VEC4S;
            materials[at] = [m.color[0], m.color[1], m.color[2], m.roughness];
            materials[at + 1] = [m.outline[0], m.outline[1], m.outline[2], m.outline_width];
            materials[at + 2] = [m.metalness, m.subsurface, m.sheen, m.anisotropy];
            materials[at + 3] = [m.emissive, m.rim, m.coat, m.coat_roughness];
        }
        let mut decals = [[0.0; 4]; MAX_DECALS];
        for (slot, rect) in decals.iter_mut().zip(&baked.decal_rects) {
            *slot = *rect;
        }
        let (lo, hi) = baked.bounds;
        let center = [(lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5, (lo.z + hi.z) * 0.5];
        let half = [(hi.x - lo.x) * 0.5, (hi.y - lo.y) * 0.5, (hi.z - lo.z) * 0.5];
        ModelSource {
            name: Cow::Borrowed(&baked.name),
            vertices: Cow::Borrowed(&baked.vertices),
            ordered,
            hair_start,
            far_start,
            far,
            cloth,
            strands,
            // Most models have no decals: they share one transparent stand-in instead of an upload.
            atlas: (baked.atlas != integra_model::Atlas::empty()).then_some(Cow::Borrowed(&baked.atlas)),
            maps,
            materials,
            decals,
            center,
            // Posed limbs can reach past the rest-pose bounds; a third more covers any gait.
            radius: dot(half, half).sqrt() * 1.35 + 0.05,
        }
    }

    /// It owning what it borrowed: kept for a new device.
    pub(crate) fn kept(self) -> ModelSource<'static> {
        ModelSource {
            name: Cow::Owned(self.name.into_owned()),
            vertices: Cow::Owned(self.vertices.into_owned()),
            strands: self.strands.map(|(s, m)| (Cow::Owned(s.into_owned()), m)),
            atlas: self.atlas.map(|a| Cow::Owned(a.into_owned())),
            maps: self.maps.map(|m| match m {
                SourceMaps::Compressed(c) => SourceMaps::Compressed(Cow::Owned(c.into_owned())),
                SourceMaps::Surface(t) => SourceMaps::Surface(Cow::Owned(t.into_owned())),
            }),
            ..self
        }
    }

    /// The bytes it holds on the CPU.
    pub(crate) fn bytes(&self) -> u64 {
        let atlas = self.atlas.as_ref().map_or(0, |a| a.levels.iter().map(Vec::len).sum());
        let maps = match &self.maps {
            None => 0,
            Some(SourceMaps::Compressed(c)) => {
                [&c.base_color, &c.normal, &c.orm].iter().flat_map(|chain| chain.iter()).map(Vec::len).sum()
            }
            Some(SourceMaps::Surface(t)) => t.base_color.len() + t.normal.len() + t.orm.len(),
        };
        let strands = self.strands.as_ref().map_or(0, |(s, _)| size_of_val(s.points.as_slice()));
        let cloth = self.cloth.as_ref().map_or(0, |(c, _, _)| c.len() * 4);
        (size_of_val(&*self.vertices) + self.ordered.len() * 4 + cloth + strands + atlas + maps) as u64
    }
}

impl Renderer {
    /// Put a baked model on the GPU. Its id stays valid for this renderer's lifetime, or until
    /// it is [released](Self::release_model); the renderer keeps what it is made of (its mesh,
    /// atlas, maps and strands, not its skeleton) and puts it on a new device itself
    /// ([`Renderer::take_over`]).
    pub fn upload_model(&mut self, baked: &Baked) -> ModelId {
        let source = ModelSource::of(baked, Cow::Owned(Prepared::of(baked)), self.device.features());
        let model = self.make_model(&source);
        self.push_model(model, Some(source.kept()))
    }

    /// Release a model's GPU memory: drawing it draws nothing from now on.
    pub fn release_model(&mut self, id: ModelId) {
        if let Some(model) = self.models.get_mut(id.0).and_then(Option::take) {
            model.destroy();
        }
        if let Some(kept) = self.kept_models.get_mut(id.0) {
            *kept = None;
        }
        if let Some(skin) = &mut self.skin {
            skin.forget(id.0);
        }
    }

    /// [`Renderer::upload_model`] with its surface maps decoded and its strands made already
    /// (`baked`'s own textures and groom are not used for them): a model from files the caller
    /// can have again (a character's look). The renderer keeps none of it: with a lost device it
    /// is lost (drawn as nothing on the renderer that takes over, [`Renderer::take_over`]), for
    /// its caller to upload again (see [`Renderer::restores`]).
    pub fn upload_prepared(&mut self, baked: &Baked, prepared: &Prepared) -> ModelId {
        let source = ModelSource::of(baked, Cow::Borrowed(prepared), self.device.features());
        let model = self.make_model(&source);
        self.push_model(model, None)
    }

    fn push_model(&mut self, model: GpuModel, kept: Option<ModelSource<'static>>) -> ModelId {
        self.models.push(Some(model));
        self.kept_models.resize_with(self.models.len() - 1, || None);
        self.kept_models.push(kept);
        ModelId(self.models.len() - 1)
    }

    /// `source` on this renderer's device.
    pub(crate) fn make_model(&self, source: &ModelSource<'_>) -> GpuModel {
        let device = &self.device;
        let queue = &self.queue;
        let vertices = uploads::buffer_init(
            device,
            queue,
            &wgpu::util::BufferInitDescriptor {
                label: Some(&source.name),
                contents: bytemuck::cast_slice::<ModelVertex, u8>(&source.vertices),
                // At `High` compute skinning reads them too (skinning.rs).
                usage: wgpu::BufferUsages::VERTEX
                    | if self.caps.tier >= Tier::High { wgpu::BufferUsages::STORAGE } else { wgpu::BufferUsages::empty() },
            },
        );
        let indices = uploads::buffer_init(
            device,
            queue,
            &wgpu::util::BufferInitDescriptor {
                label: Some(&source.name),
                contents: bytemuck::cast_slice(&source.ordered),
                usage: wgpu::BufferUsages::INDEX,
            },
        );
        let strands = (source.strands.as_ref())
            .and_then(|(strands, material)| strands::GpuStrands::upload(device, queue, "strands", strands, *material));
        let cloth = source.cloth.as_ref().map(|(local, first_vertex, vertex_count)| GpuCloth {
            indices: uploads::buffer_init(
                device,
                queue,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("cloth"),
                    contents: bytemuck::cast_slice(local),
                    usage: wgpu::BufferUsages::INDEX,
                },
            ),
            index_count: local.len() as u32,
            first_vertex: *first_vertex,
            vertex_count: *vertex_count,
        });
        let own_atlas = source.atlas.as_ref().map(|atlas| {
            upload_texture(
                device,
                queue,
                "decal atlas",
                (atlas.width, atlas.height),
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &atlas.levels,
            )
        });
        let atlas_view = own_atlas.as_ref().unwrap_or(&self.no_decals);
        let maps = match &source.maps {
            // A new device that does not decode them draws the model untextured.
            Some(SourceMaps::Compressed(c)) => {
                let most = self.settings.texture_size;
                device.features().contains(c.format.feature()).then(|| upload_compressed(device, queue, c, most))
            }
            Some(SourceMaps::Surface(t)) => Some(
                self.mipmaps
                    .upload(device, queue, t, self.settings.texture_size)
                    .map(|texture| texture.create_view(&wgpu::TextureViewDescriptor::default())),
            ),
            None => None,
        };
        let (base, normal, orm) = match &maps {
            Some([b, n, o]) => (b, n, o),
            None => (&self.white, &self.flat_normal, &self.white),
        };
        let textures = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("model textures"),
            layout: &self.layouts.model_textures,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(atlas_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.atlas_sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(base) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(normal) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(orm) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.surface_sampler) },
            ],
        });
        GpuModel {
            vertices,
            indices,
            index_count: source.far_start,
            hair_start: source.hair_start,
            far: source.far.map(|(error, strands)| FarLevel {
                indices: source.far_start..source.ordered.len() as u32,
                error,
                strands,
            }),
            cloth,
            strands,
            textures,
            maps: own_atlas.into_iter().chain(maps.iter().flatten().cloned()).collect(),
            textured: maps.is_some(),
            materials: source.materials,
            decals: source.decals,
            center: source.center,
            radius: source.radius,
        }
    }

    /// Put a static mesh on the GPU, drawn with `shading`: `vertices` with linear RGB colours,
    /// `indices` listing triangles wound counter-clockwise seen from outside (back faces are
    /// culled, except for [`Shading::Foliage`], which is seen from both sides). Draw it by naming
    /// the id in a [`MeshBatch`]; the id stays valid until [`Renderer::remove_mesh`].
    pub fn upload_mesh(&mut self, vertices: &[MeshVertex], indices: &[u32], shading: Shading) -> MeshId {
        if shading == Shading::Foliage {
            self.ensure_leaf_cards();
        }
        self.meshes.upload(&self.device, &self.queue, vertices, indices, shading)
    }

    /// Put a building's mesh on the GPU ([`Shading::Built`]): drawn and removed as any static
    /// mesh is.
    pub fn upload_built(&mut self, vertices: &[BuiltVertex], indices: &[u32]) -> MeshId {
        self.meshes.upload_built(&self.device, &self.queue, vertices, indices)
    }

    /// The id boxes and building meshes weathered as `weathering` says are drawn with
    /// ([`Instance::with_weathering`], [`Built::weathering`]): interned, so the same weathering
    /// is always the same id. Panics past [`MAX_WEATHERINGS`] different ones.
    pub fn weathering(&mut self, weathering: &Weathering) -> WeatheringId {
        self.weatherings.intern(weathering)
    }

    /// Place decals on what is drawn (boxes, building meshes, the ground) until they are
    /// removed. Presentation only; drawn at [`Tier::High`] only.
    pub fn add_decals(&mut self, decals: &[Decal]) -> DecalsId {
        self.decals.add(decals)
    }

    /// Put `decals` in place of a set's: one that changes as it goes (prints laid, fading),
    /// without a new set each time. A set taken away stays away.
    pub fn replace_decals(&mut self, id: DecalsId, decals: &[Decal]) {
        self.decals.replace(id, decals);
    }

    /// Take a set of decals away.
    pub fn remove_decals(&mut self, id: DecalsId) {
        self.decals.remove(id);
    }

    /// Light what is near `set`'s probes by them (see [`ProbeSet`]) until they are removed:
    /// relit whenever the sun or the sky changes, read at [`Tier::High`] while
    /// [`Settings::probes`] is on. Presentation only.
    pub fn add_probes(&mut self, set: ProbeSet) -> ProbesId {
        self.indirect.add(set)
    }

    /// Take a set of probes away.
    pub fn remove_probes(&mut self, id: ProbesId) {
        self.indirect.remove(id);
    }

    /// What the renderer holds of probes, and how often it relit them.
    pub fn probe_stats(&self) -> ProbeStats {
        self.indirect.stats()
    }

    /// Put a baked model on the GPU as a static mesh, in its rest pose: what props and scenery
    /// that never animate are drawn with, instanced by the thousand. Every vertex takes its
    /// material's linear colour (textured vertices too); there is no skinning, no decals, no
    /// textures and no outlines, and the material's roughness, metalness and the like give way
    /// to each [`MeshInstance`]'s gloss. Positions and normals are the bake's own.
    pub fn upload_baked_mesh(&mut self, baked: &Baked) -> MeshId {
        self.upload_mesh(&baked_mesh(baked), &baked.indices, Shading::Plain)
    }

    /// Upload a retained placement set. Unchanged frames neither repack nor upload its transforms.
    pub fn upload_mesh_instances(&mut self, mesh: MeshId, instances: &[MeshInstance]) -> MeshInstancesId {
        self.meshes.retain(&self.device, &self.queue, mesh, instances)
    }

    /// Upload a retained placement set drawn at `lods`' levels of detail, each instance's level
    /// picked by the renderer every frame from the camera's eye (on the GPU where it culls; the
    /// static mesh module's *Levels of detail*): nothing to sort again as the camera moves. Its
    /// instances are changed as any set's ([`Renderer::set_mesh_instances`],
    /// [`Renderer::write_mesh_instances`]), its levels with [`Renderer::set_lods`].
    pub fn upload_lod_instances(&mut self, lods: &Lods, instances: &[MeshInstance]) -> MeshInstancesId {
        self.meshes.retain_lods(&self.device, &self.queue, lods, instances)
    }

    /// An LOD set's levels anew (other meshes, other distances: a level newly built, a new
    /// projection), its instances kept; the same levels do nothing. Nothing for another set.
    pub fn set_lods(&mut self, id: MeshInstancesId, lods: &Lods) {
        self.meshes.relevel(&self.device, &self.queue, id, lods);
    }

    /// Replace placements, resizing if necessary. Byte-identical snapshots do no GPU work.
    pub fn set_mesh_instances(&mut self, id: MeshInstancesId, instances: &[MeshInstance]) {
        self.meshes.replace(&self.device, &self.queue, id, instances);
    }

    /// Update a contiguous range without resizing; refits bounds and invalidates visibility.
    pub fn write_mesh_instances(&mut self, id: MeshInstancesId, first: usize, instances: &[MeshInstance]) {
        self.meshes.write(&self.device, &self.queue, id, first, instances);
    }

    /// Release a placement set. Its id subsequently draws nothing.
    pub fn remove_mesh_instances(&mut self, id: MeshInstancesId) {
        self.meshes.release(id);
    }

    /// Number of placements in a retained set, or zero after it or its mesh is released.
    pub fn mesh_instance_count(&self, id: MeshInstancesId) -> usize {
        self.meshes.count(id)
    }

    /// Whether a retained set is still held: not once released, nor once let go of with its mesh
    /// ([`Renderer::remove_mesh`]: a set goes with its mesh, an LOD set with the last of its).
    pub fn holds_mesh_instances(&self, id: MeshInstancesId) -> bool {
        self.meshes.holds(id)
    }

    /// Free a static mesh's GPU buffers; its id draws nothing afterwards (ids are never reused).
    pub fn remove_mesh(&mut self, mesh: MeshId) {
        if let Some(impostors) = &mut self.impostors {
            impostors.forget(mesh);
        }
        self.meshes.remove(mesh);
    }

    /// Bake an impostor of a prop made of `parts` (meshes uploaded with
    /// [`Renderer::upload_mesh`], drawn together with the same instances), on the GPU now
    /// (`impostor.rs`): a mesh drawn as any other, with the prop's own instances
    /// ([`MeshInstance`], the same transforms), as one card each that looks its baked frames up.
    /// Hand a prop over to it with [`MeshInstance::dissolved`]. None when no part is one a bake
    /// draws, or before the world's passes are in ([`Renderer::world_ready`]: a bake draws with
    /// them; a layered part's, [`Renderer::upload_layered_mesh`]); its atlas ([`IMPOSTOR_BYTES`])
    /// goes with [`Renderer::remove_mesh`].
    pub fn bake_impostor(&mut self, parts: &[MeshId]) -> Option<MeshId> {
        self.bake(parts, None)
    }

    /// [`Renderer::bake_impostor`], as mesh `at` (an impostor made again on a new device,
    /// `keep.rs`) or a new one.
    pub(crate) fn bake(&mut self, parts: &[MeshId], at: Option<MeshId>) -> Option<MeshId> {
        let parts: Vec<MeshId> = parts.iter().copied().filter(|&p| self.meshes.drawn_in_bakes(p)).collect();
        let (drawn, sphere) = self.meshes.parts(&parts);
        // A layered part waits for its pipelines too (`Renderer::upload_layered_mesh`).
        let unbuilt = drawn.iter().any(|part| !self.pipelines.impostor_bake.contains_key(&part.3));
        if drawn.is_empty() || !self.world_ready() || unbuilt {
            return None;
        }
        let scene_format =
            scene_format(self.pipelines.want.flat, self.output_format(self.pipelines.want.flat), self.caps.hdr);
        // What bakes hold (their views, their pipelines) is made with the first.
        let impostors =
            self.impostors.get_or_insert_with(|| impostor::Impostors::new(&self.device, self.layouts.impostor.clone()));
        let inputs = TargetInputs {
            output: (self.width, self.height),
            view_buffer: &self.view_buffer,
            scene_buffer: &self.scene_buffer,
            post_buffer: &self.post_buffer,
            shadow: &self.shadow_atlas.view,
            shadow_sampler: &self.shadow_sampler,
            linear_sampler: &self.linear_sampler,
            burns: &self.burns.view,
            shelter: &self.shelter.view,
            air: self.air.as_ref(),
            weathering: &self.weathering_buffer,
            decals: self.decal_buffer.as_deref(),
            indirect: self.indirect.gpu.as_ref(),
            lights: self.local.gpu.as_ref(),
            water: self.water.as_ref(),
            scene_format,
            view_b: (&self.pipelines.view_b, self.pipelines.want.variant(self.caps.tier)),
        };
        let group = targets::scene_group(
            &self.device,
            &inputs,
            &self.targets.ao_view,
            self.targets.air.as_ref(),
            impostors.views(),
            "impostor bake view",
        );
        let (atlas_group, atlas, bytes) = impostors.bake(
            &self.device,
            &self.queue,
            &self.mipmaps,
            &self.pipelines.impostor_bake,
            &group,
            &drawn,
            sphere,
        );
        let id = self.meshes.upload_impostor(&self.device, &self.queue, sphere, atlas_group, atlas, &parts, at);
        impostors.keep(id, bytes);
        Some(id)
    }

    /// How many impostors there are, and the bytes their atlases take on the GPU.
    pub fn impostor_stats(&self) -> ImpostorStats {
        self.impostors.as_ref().map_or_else(ImpostorStats::default, impostor::Impostors::stats)
    }

    /// Put a field of ground-cover blades on the GPU (a chunk of a map, say: the renderer culls
    /// and thins whole fields, so keep them compact). Draw it by naming the id in
    /// [`Frame::blades`]; the id stays valid until [`Renderer::remove_blades`].
    pub fn upload_blades(&mut self, blades: &[Blade]) -> BladesId {
        self.blades.upload(&self.device, &self.queue, blades)
    }

    /// Free a blade field's GPU buffer; its id draws nothing afterwards (ids are never reused).
    pub fn remove_blades(&mut self, blades: BladesId) {
        self.blades.remove(blades);
    }

    /// Blades the last frame drew (the farthest of them partly shrunk away).
    pub fn blades_drawn(&self) -> u32 {
        self.blades.drawn
    }
}
